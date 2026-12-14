// Zero-dependency Linux io_uring backend for kayber-rooms WSS shards.
// Uses IORING_SETUP_SINGLE_ISSUER | IORING_SETUP_COOP_TASKRUN | IORING_SETUP_DEFER_TASKRUN,
// provided buffer rings (IORING_REGISTER_PBUF_RING), multishot recv (IORING_RECV_MULTISHOT +
// IOSQE_BUFFER_SELECT), and batched IORING_OP_SEND submissions flushed in a single io_uring_enter.

#![allow(dead_code)]

use anyhow::{Result, bail};
use std::{
    io,
    os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd},
    ptr,
    sync::atomic::{AtomicU16, AtomicU32, Ordering},
};

const SQ_ENTRIES: u32 = 1024;
const CQ_ENTRIES: u32 = 4096;
pub const PBUF_BGID: u16 = 0;
pub const PBUF_COUNT: u32 = 2048;
pub const PBUF_LEN: usize = 128;
pub const TX_SLOTS: usize = 2048;
pub const TX_SLOT_LEN: usize = 128;

// io_uring_setup flags (/usr/include/linux/io_uring.h)
const IORING_SETUP_CQSIZE: u32 = 1 << 3;
const IORING_SETUP_COOP_TASKRUN: u32 = 1 << 8;
const IORING_SETUP_SINGLE_ISSUER: u32 = 1 << 12;
const IORING_SETUP_DEFER_TASKRUN: u32 = 1 << 13;

// io_uring_params features
const IORING_FEAT_SINGLE_MMAP: u32 = 1 << 0;
const IORING_FEAT_MIN_TIMEOUT: u32 = 1 << 15;

// mmap offsets
const IORING_OFF_SQ_RING: i64 = 0;
const IORING_OFF_CQ_RING: i64 = 0x0800_0000;
const IORING_OFF_SQES: i64 = 0x1000_0000;

// io_uring_enter flags
const IORING_ENTER_GETEVENTS: u32 = 1 << 0;
const IORING_ENTER_EXT_ARG: u32 = 1 << 3;

// io_uring_register opcodes
const IORING_REGISTER_PBUF_RING: u32 = 22;

// SQE opcodes
const IORING_OP_POLL_ADD: u8 = 6;
const IORING_OP_ASYNC_CANCEL: u8 = 14;
const IORING_OP_SEND: u8 = 26;
const IORING_OP_RECV: u8 = 27;

// SQE flags
const IOSQE_BUFFER_SELECT: u8 = 1 << 5;

// Poll / recv / cancel flags
const IORING_POLL_ADD_MULTI: u32 = 1 << 0;
const IORING_RECV_MULTISHOT: u16 = 1 << 1;
const IORING_ASYNC_CANCEL_ALL: u32 = 1 << 0;
const IORING_ASYNC_CANCEL_FD: u32 = 1 << 1;

// CQE flags
pub const IORING_CQE_F_BUFFER: u32 = 1 << 0;
pub const IORING_CQE_F_MORE: u32 = 1 << 1;
pub const IORING_CQE_BUFFER_SHIFT: u32 = 16;

// user_data tag bits (top 4 bits)
pub const TAG_LISTEN: u64 = 1 << 60;
pub const TAG_WAKE: u64 = 2 << 60;
pub const TAG_HS_POLL: u64 = 3 << 60;
pub const TAG_LIVE_RECV: u64 = 4 << 60;
pub const TAG_SEND: u64 = 5 << 60;
pub const TAG_CANCEL: u64 = 6 << 60;
pub const TAG_MASK: u64 = 0xF << 60;

#[inline]
pub fn pack_fd_ud(tag: u64, epoch: u16, fd: RawFd) -> u64 {
    tag | ((epoch as u64) << 32) | (fd as u32 as u64)
}

#[inline]
pub fn unpack_fd_ud(ud: u64) -> (u64, u16, RawFd) {
    let tag = ud & TAG_MASK;
    let epoch = ((ud >> 32) & 0xFFFF) as u16;
    let fd = (ud & 0xFFFF_FFFF) as u32 as RawFd;
    (tag, epoch, fd)
}

#[inline]
pub fn pack_send_ud(epoch: u16, slot: u16, fd: RawFd) -> u64 {
    TAG_SEND | ((epoch as u64) << 44) | ((slot as u64) << 28) | ((fd as u32 as u64) & 0x0FFF_FFFF)
}

#[inline]
pub fn unpack_send_ud(ud: u64) -> (u16, u16, RawFd) {
    let epoch = ((ud >> 44) & 0xFFFF) as u16;
    let slot = ((ud >> 28) & 0xFFFF) as u16;
    let fd = (ud & 0x0FFF_FFFF) as RawFd;
    (epoch, slot, fd)
}

#[repr(C)]
#[derive(Copy, Clone)]
struct IoSqringOffsets {
    head: u32,
    tail: u32,
    ring_mask: u32,
    ring_entries: u32,
    flags: u32,
    dropped: u32,
    array: u32,
    resv1: u32,
    user_addr: u64,
}

#[repr(C)]
#[derive(Copy, Clone)]
struct IoCqringOffsets {
    head: u32,
    tail: u32,
    ring_mask: u32,
    ring_entries: u32,
    overflow: u32,
    cqes: u32,
    flags: u32,
    resv1: u32,
    user_addr: u64,
}

#[repr(C)]
#[derive(Copy, Clone)]
struct IoUringParams {
    sq_entries: u32,
    cq_entries: u32,
    flags: u32,
    sq_thread_cpu: u32,
    sq_thread_idle: u32,
    features: u32,
    wq_fd: u32,
    resv: [u32; 3],
    sq_off: IoSqringOffsets,
    cq_off: IoCqringOffsets,
}

#[repr(C)]
#[derive(Copy, Clone)]
struct IoUringSqe {
    opcode: u8,
    flags: u8,
    ioprio: u16,
    fd: i32,
    off_or_addr2: u64,
    addr: u64,
    len: u32,
    op_flags: u32,
    user_data: u64,
    buf_index_or_group: u16,
    personality: u16,
    splice_fd_in: i32,
    addr3: u64,
    pad2: u64,
}

impl IoUringSqe {
    #[inline]
    fn zeroed() -> Self {
        Self {
            opcode: 0,
            flags: 0,
            ioprio: 0,
            fd: -1,
            off_or_addr2: 0,
            addr: 0,
            len: 0,
            op_flags: 0,
            user_data: 0,
            buf_index_or_group: 0,
            personality: 0,
            splice_fd_in: 0,
            addr3: 0,
            pad2: 0,
        }
    }
}

#[repr(C)]
#[derive(Copy, Clone, Debug)]
pub struct IoUringCqe {
    pub user_data: u64,
    pub res: i32,
    pub flags: u32,
}

#[repr(C)]
#[derive(Copy, Clone)]
struct IoUringBuf {
    addr: u64,
    len: u32,
    bid: u16,
    resv: u16,
}

#[repr(C)]
struct IoUringBufReg {
    ring_addr: u64,
    ring_entries: u32,
    bgid: u16,
    flags: u16,
    resv: [u64; 3],
}

#[repr(C)]
struct KernelTimespec {
    tv_sec: i64,
    tv_nsec: i64,
}

#[repr(C)]
struct IoUringGeteventsArg {
    sigmask: u64,
    sigmask_sz: u32,
    min_wait_usec: u32,
    ts: u64,
}

pub struct UringStats {
    pub enter_calls: u64,
    pub rx_cqes: u64,
    pub tx_sqes: u64,
    pub tx_fallbacks: u64,
    pub enobufs: u64,
}

pub struct ShardUring {
    ring_fd: OwnedFd,
    sq_ptr: *mut u8,
    sq_map_len: usize,
    cq_ptr: *mut u8,
    cq_map_len: usize,
    single_mmap: bool,
    sqes_ptr: *mut IoUringSqe,
    sqes_map_len: usize,

    sq_head: *const AtomicU32,
    sq_tail: *const AtomicU32,
    sq_mask: u32,
    sq_entries: u32,
    sq_array: *mut u32,
    local_sq_tail: u32,
    pending_sqes: u32,

    cq_head: *const AtomicU32,
    cq_tail: *const AtomicU32,
    cq_mask: u32,
    cqes: *const IoUringCqe,
    has_min_timeout: bool,

    // Provided buffer ring for zero-per-FD multishot recv
    pbuf_ring_ptr: *mut IoUringBuf,
    pbuf_ring_len: usize,
    pbuf_slab_ptr: *mut u8,
    pbuf_slab_len: usize,
    pbuf_tail: u16,

    // Batched TX slab for IORING_OP_SEND
    tx_slab: Box<[[u8; TX_SLOT_LEN]; TX_SLOTS]>,
    tx_free: Vec<u16>,

    pub stats: UringStats,
}

impl ShardUring {
    pub fn new() -> Result<Self> {
        let mut params: IoUringParams = unsafe { std::mem::zeroed() };
        params.cq_entries = CQ_ENTRIES;
        params.flags = IORING_SETUP_CQSIZE
            | IORING_SETUP_SINGLE_ISSUER
            | IORING_SETUP_COOP_TASKRUN
            | IORING_SETUP_DEFER_TASKRUN;

        let mut fd = unsafe {
            libc::syscall(
                libc::SYS_io_uring_setup,
                SQ_ENTRIES as libc::c_uint,
                &mut params as *mut IoUringParams,
            )
        };
        if fd < 0 {
            // Fallback for older kernels without DEFER_TASKRUN / SINGLE_ISSUER.
            params = unsafe { std::mem::zeroed() };
            params.cq_entries = CQ_ENTRIES;
            params.flags = IORING_SETUP_CQSIZE;
            fd = unsafe {
                libc::syscall(
                    libc::SYS_io_uring_setup,
                    SQ_ENTRIES as libc::c_uint,
                    &mut params as *mut IoUringParams,
                )
            };
        }
        if fd < 0 {
            bail!("io_uring_setup failed: {}", io::Error::last_os_error());
        }
        let ring_fd = unsafe { OwnedFd::from_raw_fd(fd as RawFd) };
        let raw_fd = ring_fd.as_raw_fd();

        let sq_ring_sz = params.sq_off.array as usize + params.sq_entries as usize * 4;
        let cq_ring_sz = params.cq_off.cqes as usize + params.cq_entries as usize * 16;
        let single_mmap = (params.features & IORING_FEAT_SINGLE_MMAP) != 0;
        let sq_map_len = if single_mmap {
            sq_ring_sz.max(cq_ring_sz)
        } else {
            sq_ring_sz
        };

        let sq_ptr = unsafe {
            libc::mmap(
                ptr::null_mut(),
                sq_map_len,
                libc::PROT_READ | libc::PROT_WRITE,
                libc::MAP_SHARED | libc::MAP_POPULATE,
                raw_fd,
                IORING_OFF_SQ_RING,
            )
        };
        if sq_ptr == libc::MAP_FAILED {
            bail!("mmap SQ ring failed: {}", io::Error::last_os_error());
        }
        let sq_ptr = sq_ptr as *mut u8;

        let (cq_ptr, cq_map_len) = if single_mmap {
            (sq_ptr, 0usize)
        } else {
            let p = unsafe {
                libc::mmap(
                    ptr::null_mut(),
                    cq_ring_sz,
                    libc::PROT_READ | libc::PROT_WRITE,
                    libc::MAP_SHARED | libc::MAP_POPULATE,
                    raw_fd,
                    IORING_OFF_CQ_RING,
                )
            };
            if p == libc::MAP_FAILED {
                unsafe {
                    libc::munmap(sq_ptr as *mut libc::c_void, sq_map_len);
                }
                bail!("mmap CQ ring failed: {}", io::Error::last_os_error());
            }
            (p as *mut u8, cq_ring_sz)
        };

        let sqes_map_len = params.sq_entries as usize * std::mem::size_of::<IoUringSqe>();
        let sqes_ptr = unsafe {
            libc::mmap(
                ptr::null_mut(),
                sqes_map_len,
                libc::PROT_READ | libc::PROT_WRITE,
                libc::MAP_SHARED | libc::MAP_POPULATE,
                raw_fd,
                IORING_OFF_SQES,
            )
        };
        if sqes_ptr == libc::MAP_FAILED {
            unsafe {
                if !single_mmap {
                    libc::munmap(cq_ptr as *mut libc::c_void, cq_map_len);
                }
                libc::munmap(sq_ptr as *mut libc::c_void, sq_map_len);
            }
            bail!("mmap SQEs failed: {}", io::Error::last_os_error());
        }
        let sqes_ptr = sqes_ptr as *mut IoUringSqe;

        let sq_head = unsafe { sq_ptr.add(params.sq_off.head as usize) as *const AtomicU32 };
        let sq_tail = unsafe { sq_ptr.add(params.sq_off.tail as usize) as *const AtomicU32 };
        let sq_mask = unsafe { *(sq_ptr.add(params.sq_off.ring_mask as usize) as *const u32) };
        let sq_entries = unsafe { *(sq_ptr.add(params.sq_off.ring_entries as usize) as *const u32) };
        let sq_array = unsafe { sq_ptr.add(params.sq_off.array as usize) as *mut u32 };
        let local_sq_tail = unsafe { (*sq_tail).load(Ordering::Relaxed) };

        // 1:1 identity mapping in sq_array so submitting SQE index `idx` is O(1).
        for i in 0..sq_entries {
            unsafe {
                *sq_array.add(i as usize) = i;
            }
        }

        let cq_head = unsafe { cq_ptr.add(params.cq_off.head as usize) as *const AtomicU32 };
        let cq_tail = unsafe { cq_ptr.add(params.cq_off.tail as usize) as *const AtomicU32 };
        let cq_mask = unsafe { *(cq_ptr.add(params.cq_off.ring_mask as usize) as *const u32) };
        let cqes = unsafe { cq_ptr.add(params.cq_off.cqes as usize) as *const IoUringCqe };
        let has_min_timeout = (params.features & IORING_FEAT_MIN_TIMEOUT) != 0;

        // Allocate page-aligned provided buffer ring + backing slab.
        let pbuf_ring_len = (PBUF_COUNT as usize) * std::mem::size_of::<IoUringBuf>();
        let pbuf_ring_raw = unsafe {
            libc::mmap(
                ptr::null_mut(),
                pbuf_ring_len,
                libc::PROT_READ | libc::PROT_WRITE,
                libc::MAP_PRIVATE | libc::MAP_ANONYMOUS,
                -1,
                0,
            )
        };
        if pbuf_ring_raw == libc::MAP_FAILED {
            bail!("mmap pbuf ring failed: {}", io::Error::last_os_error());
        }
        let pbuf_ring_ptr = pbuf_ring_raw as *mut IoUringBuf;

        let pbuf_slab_len = (PBUF_COUNT as usize) * PBUF_LEN;
        let pbuf_slab_raw = unsafe {
            libc::mmap(
                ptr::null_mut(),
                pbuf_slab_len,
                libc::PROT_READ | libc::PROT_WRITE,
                libc::MAP_PRIVATE | libc::MAP_ANONYMOUS,
                -1,
                0,
            )
        };
        if pbuf_slab_raw == libc::MAP_FAILED {
            unsafe {
                libc::munmap(pbuf_ring_raw, pbuf_ring_len);
            }
            bail!("mmap pbuf slab failed: {}", io::Error::last_os_error());
        }
        let pbuf_slab_ptr = pbuf_slab_raw as *mut u8;

        let reg = IoUringBufReg {
            ring_addr: pbuf_ring_ptr as u64,
            ring_entries: PBUF_COUNT,
            bgid: PBUF_BGID,
            flags: 0,
            resv: [0; 3],
        };
        let rc = unsafe {
            libc::syscall(
                libc::SYS_io_uring_register,
                raw_fd,
                IORING_REGISTER_PBUF_RING,
                &reg as *const IoUringBufReg,
                1u32,
            )
        };
        if rc < 0 {
            let err = io::Error::last_os_error();
            unsafe {
                libc::munmap(pbuf_slab_raw, pbuf_slab_len);
                libc::munmap(pbuf_ring_raw, pbuf_ring_len);
                libc::munmap(sqes_ptr as *mut libc::c_void, sqes_map_len);
                if !single_mmap {
                    libc::munmap(cq_ptr as *mut libc::c_void, cq_map_len);
                }
                libc::munmap(sq_ptr as *mut libc::c_void, sq_map_len);
            }
            bail!("IORING_REGISTER_PBUF_RING failed: {err}");
        }

        // Seed all PBUF_COUNT buffers into the provided buffer ring.
        let mask = (PBUF_COUNT - 1) as usize;
        for bid in 0..(PBUF_COUNT as u16) {
            unsafe {
                let entry = pbuf_ring_ptr.add((bid as usize) & mask);
                (*entry).addr = pbuf_slab_ptr.add((bid as usize) * PBUF_LEN) as u64;
                (*entry).len = PBUF_LEN as u32;
                (*entry).bid = bid;
            }
        }
        let pbuf_tail = PBUF_COUNT as u16;
        unsafe {
            let tail_ptr = (pbuf_ring_ptr as *const u8).add(14) as *const AtomicU16;
            (*tail_ptr).store(pbuf_tail, Ordering::Release);
        }

        let tx_vec = vec![[0u8; TX_SLOT_LEN]; TX_SLOTS].into_boxed_slice();
        let tx_slab: Box<[[u8; TX_SLOT_LEN]; TX_SLOTS]> = tx_vec.try_into().unwrap();
        let tx_free = (0..TX_SLOTS as u16).rev().collect();

        Ok(Self {
            ring_fd,
            sq_ptr,
            sq_map_len,
            cq_ptr,
            cq_map_len,
            single_mmap,
            sqes_ptr,
            sqes_map_len,
            sq_head,
            sq_tail,
            sq_mask,
            sq_entries,
            sq_array,
            local_sq_tail,
            pending_sqes: 0,
            cq_head,
            cq_tail,
            cq_mask,
            cqes,
            has_min_timeout,
            pbuf_ring_ptr,
            pbuf_ring_len,
            pbuf_slab_ptr,
            pbuf_slab_len,
            pbuf_tail,
            tx_slab,
            tx_free,
            stats: UringStats {
                enter_calls: 0,
                rx_cqes: 0,
                tx_sqes: 0,
                tx_fallbacks: 0,
                enobufs: 0,
            },
        })
    }

    #[inline]
    fn get_sqe(&mut self) -> &mut IoUringSqe {
        // Auto-flush if the submission queue is nearly full.
        let head = unsafe { (*self.sq_head).load(Ordering::Acquire) };
        if self.local_sq_tail.wrapping_sub(head) >= self.sq_entries.saturating_sub(32) {
            let _ = self.submit_nowait();
        }
        let idx = (self.local_sq_tail & self.sq_mask) as usize;
        self.local_sq_tail = self.local_sq_tail.wrapping_add(1);
        self.pending_sqes += 1;
        unsafe {
            let sqe = &mut *self.sqes_ptr.add(idx);
            *sqe = IoUringSqe::zeroed();
            sqe
        }
    }

    #[inline]
    pub fn push_poll_multi(&mut self, fd: RawFd, user_data: u64) {
        let sqe = self.get_sqe();
        sqe.opcode = IORING_OP_POLL_ADD;
        sqe.fd = fd;
        sqe.len = IORING_POLL_ADD_MULTI;
        sqe.op_flags = libc::POLLIN as u32;
        sqe.user_data = user_data;
    }

    #[inline]
    pub fn push_poll_oneshot(&mut self, fd: RawFd, events: u32, user_data: u64) {
        let sqe = self.get_sqe();
        sqe.opcode = IORING_OP_POLL_ADD;
        sqe.fd = fd;
        sqe.len = 0;
        sqe.op_flags = events;
        sqe.user_data = user_data;
    }

    #[inline]
    pub fn push_recv_multishot(&mut self, fd: RawFd, epoch: u16) {
        let sqe = self.get_sqe();
        sqe.opcode = IORING_OP_RECV;
        sqe.flags = IOSQE_BUFFER_SELECT;
        sqe.ioprio = IORING_RECV_MULTISHOT;
        sqe.fd = fd;
        sqe.len = 0; // multishot uses provided buffer length
        sqe.op_flags = 0;
        sqe.buf_index_or_group = PBUF_BGID;
        sqe.user_data = pack_fd_ud(TAG_LIVE_RECV, epoch, fd);
    }

    #[inline]
    pub fn push_cancel_fd(&mut self, fd: RawFd) {
        let sqe = self.get_sqe();
        sqe.opcode = IORING_OP_ASYNC_CANCEL;
        sqe.fd = fd;
        sqe.op_flags = IORING_ASYNC_CANCEL_FD | IORING_ASYNC_CANCEL_ALL;
        sqe.user_data = TAG_CANCEL;
    }

    /// Queue a non-blocking TLS record into the batched TX slab + IORING_OP_SEND SQE.
    /// Returns `true` if queued to io_uring; `false` if caller should fall back to `libc::send`.
    #[inline]
    pub fn try_push_send(&mut self, fd: RawFd, epoch: u16, data: &[u8]) -> bool {
        if data.is_empty() || data.len() > TX_SLOT_LEN {
            self.stats.tx_fallbacks += 1;
            return false;
        }
        let Some(slot) = self.tx_free.pop() else {
            self.stats.tx_fallbacks += 1;
            return false;
        };
        self.tx_slab[slot as usize][..data.len()].copy_from_slice(data);
        let ptr = self.tx_slab[slot as usize].as_ptr() as u64;
        let sqe = self.get_sqe();
        sqe.opcode = IORING_OP_SEND;
        sqe.fd = fd;
        sqe.addr = ptr;
        sqe.len = data.len() as u32;
        sqe.op_flags = (libc::MSG_NOSIGNAL | libc::MSG_DONTWAIT) as u32;
        sqe.user_data = pack_send_ud(epoch, slot, fd);
        self.stats.tx_sqes += 1;
        true
    }

    #[inline]
    pub fn release_tx_slot(&mut self, slot: u16) {
        self.tx_free.push(slot);
    }

    #[inline]
    pub fn pbuf_slice(&self, bid: u16, len: usize) -> &[u8] {
        let n = len.min(PBUF_LEN);
        unsafe { std::slice::from_raw_parts(self.pbuf_slab_ptr.add((bid as usize) * PBUF_LEN), n) }
    }

    #[inline]
    pub fn pbuf_slice_mut(&mut self, bid: u16, len: usize) -> &mut [u8] {
        let n = len.min(PBUF_LEN);
        unsafe {
            std::slice::from_raw_parts_mut(self.pbuf_slab_ptr.add((bid as usize) * PBUF_LEN), n)
        }
    }

    /// Stage a consumed buffer ID back into the provided buffer ring (call `commit_pbufs()` after batch).
    #[inline]
    pub fn recycle_pbuf(&mut self, bid: u16) {
        let mask = (PBUF_COUNT - 1) as usize;
        let idx = (self.pbuf_tail as usize) & mask;
        unsafe {
            let entry = self.pbuf_ring_ptr.add(idx);
            (*entry).addr = self.pbuf_slab_ptr.add((bid as usize) * PBUF_LEN) as u64;
            (*entry).len = PBUF_LEN as u32;
            (*entry).bid = bid;
        }
        self.pbuf_tail = self.pbuf_tail.wrapping_add(1);
    }

    #[inline]
    pub fn commit_pbufs(&self) {
        unsafe {
            let tail_ptr = (self.pbuf_ring_ptr as *const u8).add(14) as *const AtomicU16;
            (*tail_ptr).store(self.pbuf_tail, Ordering::Release);
        }
    }

    pub fn submit_nowait(&mut self) -> io::Result<()> {
        if self.pending_sqes == 0 {
            return Ok(());
        }
        unsafe {
            (*self.sq_tail).store(self.local_sq_tail, Ordering::Release);
        }
        let to_submit = self.pending_sqes;
        self.pending_sqes = 0;
        self.stats.enter_calls += 1;
        loop {
            let rc = unsafe {
                libc::syscall(
                    libc::SYS_io_uring_enter,
                    self.ring_fd.as_raw_fd(),
                    to_submit,
                    0u32,
                    0u32,
                    ptr::null::<libc::c_void>(),
                    0usize,
                )
            };
            if rc >= 0 {
                return Ok(());
            }
            let err = io::Error::last_os_error();
            if err.kind() == io::ErrorKind::Interrupted {
                continue;
            }
            return Err(err);
        }
    }

    /// Submit all queued SQEs and wait up to `timeout_ms` for at least 1 CQE (1 syscall total!).
    pub fn submit_and_wait(&mut self, timeout_ms: u64) -> io::Result<()> {
        if self.pending_sqes > 0 {
            unsafe {
                (*self.sq_tail).store(self.local_sq_tail, Ordering::Release);
            }
        }
        let to_submit = self.pending_sqes;
        self.pending_sqes = 0;

        // If CQEs are already ready in userspace and nothing to submit, skip syscall!
        let cq_head = unsafe { (*self.cq_head).load(Ordering::Relaxed) };
        let cq_tail = unsafe { (*self.cq_tail).load(Ordering::Acquire) };
        if to_submit == 0 && cq_head != cq_tail {
            return Ok(());
        }

        let (min_complete, min_wait_usec) = (1u32, 0u32);
        let ts = KernelTimespec {
            tv_sec: (timeout_ms / 1000) as i64,
            tv_nsec: ((timeout_ms % 1000) * 1_000_000) as i64,
        };
        let arg = IoUringGeteventsArg {
            sigmask: 0,
            sigmask_sz: 0,
            min_wait_usec,
            ts: &ts as *const KernelTimespec as u64,
        };
        self.stats.enter_calls += 1;
        loop {
            let rc = unsafe {
                libc::syscall(
                    libc::SYS_io_uring_enter,
                    self.ring_fd.as_raw_fd(),
                    to_submit,
                    min_complete,
                    IORING_ENTER_GETEVENTS | IORING_ENTER_EXT_ARG,
                    &arg as *const IoUringGeteventsArg,
                    std::mem::size_of::<IoUringGeteventsArg>(),
                )
            };
            if rc >= 0 {
                return Ok(());
            }
            let err = io::Error::last_os_error();
            if err.kind() == io::ErrorKind::Interrupted {
                continue;
            }
            if err.raw_os_error() == Some(libc::ETIME) {
                return Ok(());
            }
            return Err(err);
        }
    }

    /// Drain up to `out.len()` ready CQEs from userspace ring memory (zero syscalls!).
    #[inline]
    pub fn drain_cqes(&mut self, out: &mut [IoUringCqe]) -> usize {
        let mut head = unsafe { (*self.cq_head).load(Ordering::Relaxed) };
        let tail = unsafe { (*self.cq_tail).load(Ordering::Acquire) };
        let mut n = 0usize;
        while head != tail && n < out.len() {
            let idx = (head & self.cq_mask) as usize;
            out[n] = unsafe { *self.cqes.add(idx) };
            head = head.wrapping_add(1);
            n += 1;
        }
        if n > 0 {
            unsafe {
                (*self.cq_head).store(head, Ordering::Release);
            }
        }
        n
    }
}

impl Drop for ShardUring {
    fn drop(&mut self) {
        unsafe {
            libc::munmap(self.pbuf_slab_ptr as *mut libc::c_void, self.pbuf_slab_len);
            libc::munmap(self.pbuf_ring_ptr as *mut libc::c_void, self.pbuf_ring_len);
            libc::munmap(self.sqes_ptr as *mut libc::c_void, self.sqes_map_len);
            if !self.single_mmap && self.cq_map_len > 0 {
                libc::munmap(self.cq_ptr as *mut libc::c_void, self.cq_map_len);
            }
            libc::munmap(self.sq_ptr as *mut libc::c_void, self.sq_map_len);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::{TcpListener, TcpStream};

    #[test]
    fn uring_abi_sizes_match_linux_uapi() {
        assert_eq!(std::mem::size_of::<IoUringSqe>(), 64);
        assert_eq!(std::mem::size_of::<IoUringCqe>(), 16);
        assert_eq!(std::mem::size_of::<IoUringBuf>(), 16);
        assert_eq!(std::mem::size_of::<IoUringBufReg>(), 40);
        assert_eq!(std::mem::size_of::<IoUringGeteventsArg>(), 24);
    }

    #[test]
    fn uring_multishot_recv_and_batched_send_roundtrip() -> Result<()> {
        let mut ring = ShardUring::new()?;
        let listener = TcpListener::bind("127.0.0.1:0")?;
        let addr = listener.local_addr()?;
        let mut client = TcpStream::connect(addr)?;
        let (server, _) = listener.accept()?;
        server.set_nonblocking(true)?;
        let sfd = server.as_raw_fd();

        ring.push_recv_multishot(sfd, 1);
        ring.submit_nowait()?;

        client.write_all(b"ping-100k")?;
        ring.submit_and_wait(200)?;

        let mut cqes = [IoUringCqe {
            user_data: 0,
            res: 0,
            flags: 0,
        }; 16];
        let n = ring.drain_cqes(&mut cqes);
        assert!(n >= 1);
        let c = cqes[0];
        let (tag, epoch, fd) = unpack_fd_ud(c.user_data);
        assert_eq!(tag, TAG_LIVE_RECV);
        assert_eq!(epoch, 1);
        assert_eq!(fd, sfd);
        assert_eq!(c.res, 9);
        assert_ne!(c.flags & IORING_CQE_F_BUFFER, 0);
        assert_ne!(c.flags & IORING_CQE_F_MORE, 0);
        let bid = (c.flags >> IORING_CQE_BUFFER_SHIFT) as u16;
        assert_eq!(ring.pbuf_slice(bid, c.res as usize), b"ping-100k");
        ring.recycle_pbuf(bid);
        ring.commit_pbufs();

        // Now test batched IORING_OP_SEND back to client!
        assert!(ring.try_push_send(sfd, 1, b"pong-uring"));
        ring.submit_and_wait(200)?;
        let n2 = ring.drain_cqes(&mut cqes);
        assert!(n2 >= 1);
        assert_eq!(cqes[0].user_data & TAG_MASK, TAG_SEND);
        assert_eq!(cqes[0].res, 10);
        let (_, slot, _) = unpack_send_ud(cqes[0].user_data);
        ring.release_tx_slot(slot);

        let mut buf = [0u8; 10];
        client.read_exact(&mut buf)?;
        assert_eq!(&buf, b"pong-uring");
        Ok(())
    }
}
