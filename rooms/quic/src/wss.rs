// Ultra-compact (< 20 MiB process RSS for 100,000 real encrypted users)
// Thread-per-core io_uring (multishot recv + provided buffer rings + batched send,
// with epoll fallback) + TLS 1.3 (rustls handshake -> dangerous_extract_secrets ->
// zero rustls state retained) + RFC 6455 binary WebSocket server.
//
// Each live encrypted player occupies exactly 80 bytes in a contiguous shard-local Vec:
//   - Cache line 0 (64 B): RFC 8446 AES-128-GCM keys/IVs + u32 seq counters (guard @ 2^31)
//   - 16 B packed fd, slot, serial, place, round_gen, version, flags, rate-limit/finish, pos
// Zero Tokio tasks, zero per-connection heap buffers, zero mutexes on the progress hot path.

use crate::{
    HELLO_AUTH, LiveStreamMap, MAX_PASSWORD_LEN, NOTICE_ROOM_UNAVAILABLE, OP_STREAM_PASSWORD,
    OP_STREAM_START, PlayerState, STREAM_EVENT, STREAM_PVP, Snapshot, encode_notice,
    event::{Event, OP_TETRIS_ATTACK, OP_TETRIS_TOPOUT, TETRIS_MAX_POS},
    net::{Epoll, EventFd, pin_thread_to_core},
    tls::CertIdentity,
    uring::{
        IORING_CQE_BUFFER_SHIFT, IORING_CQE_F_BUFFER, IORING_CQE_F_MORE, IoUringCqe, ShardUring,
        TAG_CANCEL, TAG_HS_POLL, TAG_LISTEN, TAG_LIVE_RECV, TAG_MASK, TAG_SEND, TAG_WAKE,
        pack_fd_ud, unpack_fd_ud, unpack_send_ud,
    },
};
use anyhow::{Result, anyhow, bail, ensure};
use aws_lc_rs::{aead, digest};
use rustc_hash::FxHashMap;
use rustls::{ConnectionTrafficSecrets, ServerConfig, ServerConnection, server::NoServerSessionStorage};
use socket2::{Domain, Protocol, SockAddr, Socket, Type};
use std::{
    io::{self, Read, Write},
    net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, TcpListener},
    os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd},
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU16, AtomicU32, AtomicU64, AtomicUsize, Ordering},
    },
    thread,
    time::{Duration, Instant},
};
#[cfg(test)]
use std::thread::JoinHandle;

const MAX_TLS_RECORD: usize = 16_384;
const MAX_TLS_SEQ_U32: u32 = 1u32 << 31;
const WS_GUID: &[u8] = b"258EAFA5-E914-47DA-95CA-C5AB0DC85B11";
const IDLE_GROUPS: usize = 80;

/// Raise soft RLIMIT_NOFILE up to hard limit (unprivileged) so 100k+ TCP FDs work.
pub fn raise_nofile(target: u64) {
    let mut rl = libc::rlimit {
        rlim_cur: 0,
        rlim_max: 0,
    };
    unsafe {
        if libc::getrlimit(libc::RLIMIT_NOFILE, &mut rl) == 0 {
            let desired = target.min(rl.rlim_max);
            if desired > rl.rlim_cur {
                rl.rlim_cur = desired;
                let _ = libc::setrlimit(libc::RLIMIT_NOFILE, &rl);
            }
        }
    }
}

/// Build a TLS 1.3 AES-128-GCM-only rustls ServerConfig with secret extraction enabled.
/// Every modern browser (Chrome, Firefox, Safari) and TLS 1.3 client supports TLS13_AES_128_GCM_SHA256.
pub fn build_wss_tls_config(identity: CertIdentity) -> Result<Arc<ServerConfig>> {
    let mut provider = rustls::crypto::aws_lc_rs::default_provider();
    provider.cipher_suites = vec![rustls::crypto::aws_lc_rs::cipher_suite::TLS13_AES_128_GCM_SHA256];
    provider.kx_groups = vec![
        rustls::crypto::aws_lc_rs::kx_group::X25519,
        rustls::crypto::aws_lc_rs::kx_group::SECP256R1,
    ];
    let mut cfg = ServerConfig::builder_with_provider(Arc::new(provider))
        .with_protocol_versions(&[&rustls::version::TLS13])?
        .with_no_client_auth()
        .with_single_cert(identity.certs, identity.key)?;
    cfg.send_tls13_tickets = 0;
    cfg.max_early_data_size = 0;
    cfg.enable_secret_extraction = true;
    cfg.session_storage = Arc::new(NoServerSessionStorage {});
    Ok(Arc::new(cfg))
}

const SLOT_UNASSIGNED: u32 = 0x1_FFFF;
const FLAG_STREAMER: u8 = 1;
const FLAG_FINISHED: u8 = 2;
const FLAG_PARTIAL: u8 = 4;

/// Exactly 80 bytes per live encrypted TLS 1.3 + WebSocket player (100k = 7.63 MiB).
/// - Bytes 0..64 (exact L1 cache line): AES-128-GCM tx/rx keys, IVs, and 32-bit record seqs
///   (with explicit close guard at 2^31 records).
/// - Bytes 64..80: fd + bit-packed slot/serial/ended/place/round_gen/version/flags/pos/rate-or-finish.
#[repr(C)]
struct LiveConn {
    tx_key: [u8; 16],
    rx_key: [u8; 16],
    tx_iv: [u8; 12],
    rx_iv: [u8; 12],
    tx_seq: u32,
    rx_seq: u32,
    fd: i32,
    /// bits 0..17: slot (0..131071, 0x1FFFF = unassigned)
    /// bits 17..31: serial (14-bit reply sequence)
    /// bit 31: ended
    slot_serial_end: u32,
    /// bits 0..17: place (0..131071)
    /// bits 17..25: round_gen low 8 bits
    /// bits 25..28: version (0..7)
    /// bits 28..32: flags (FLAG_STREAMER | FLAG_FINISHED | FLAG_PARTIAL)
    place_meta: u32,
    /// bits 24..32: pos (0..255, always valid)
    /// bits 0..24:
    ///   - when FLAG_FINISHED == 0: window_sec (bits 0..16) | window_count (bits 16..24)
    ///   - when FLAG_FINISHED == 1: finish_ms (bits 0..24, up to 16.7M ms = 4.6 hours)
    rate_or_fin_pos: u32,
}

impl LiveConn {
    #[inline]
    fn new(
        fd: i32,
        tx_seq: u32,
        rx_seq: u32,
        tx_key: [u8; 16],
        rx_key: [u8; 16],
        tx_iv: [u8; 12],
        rx_iv: [u8; 12],
        round_gen: u32,
        is_streamer: bool,
    ) -> Self {
        let mut c = Self {
            tx_key,
            rx_key,
            tx_iv,
            rx_iv,
            tx_seq,
            rx_seq,
            fd,
            slot_serial_end: SLOT_UNASSIGNED,
            place_meta: 0,
            rate_or_fin_pos: 0,
        };
        c.set_round_gen(round_gen);
        if is_streamer {
            c.set_flag(FLAG_STREAMER);
        }
        c
    }

    #[inline]
    fn slot(&self) -> u32 {
        self.slot_serial_end & 0x1_FFFF
    }
    #[inline]
    fn set_slot(&mut self, slot: u32) {
        self.slot_serial_end = (self.slot_serial_end & !0x1_FFFF) | (slot & 0x1_FFFF);
    }

    #[inline]
    fn serial(&self) -> u16 {
        ((self.slot_serial_end >> 17) & 0x3FFF) as u16
    }
    #[inline]
    fn set_serial(&mut self, serial: u16) {
        self.slot_serial_end =
            (self.slot_serial_end & !(0x3FFF << 17)) | (((serial as u32) & 0x3FFF) << 17);
    }

    #[inline]
    fn ended(&self) -> bool {
        (self.slot_serial_end >> 31) != 0
    }
    #[inline]
    fn set_ended(&mut self, v: bool) {
        if v {
            self.slot_serial_end |= 1u32 << 31;
        } else {
            self.slot_serial_end &= !(1u32 << 31);
        }
    }

    #[inline]
    fn place(&self) -> u32 {
        self.place_meta & 0x1_FFFF
    }
    #[inline]
    fn set_place(&mut self, place: u32) {
        self.place_meta = (self.place_meta & !0x1_FFFF) | (place & 0x1_FFFF);
    }

    #[inline]
    fn round_gen8(&self) -> u8 {
        ((self.place_meta >> 17) & 0xFF) as u8
    }
    #[inline]
    fn set_round_gen(&mut self, rgen: u32) {
        self.place_meta = (self.place_meta & !(0xFF << 17)) | ((rgen & 0xFF) << 17);
    }

    #[inline]
    fn version(&self) -> u8 {
        ((self.place_meta >> 25) & 0x07) as u8
    }
    #[inline]
    fn set_version(&mut self, ver: u8) {
        self.place_meta = (self.place_meta & !(0x07 << 25)) | (((ver as u32) & 0x07) << 25);
    }

    #[inline]
    fn flags(&self) -> u8 {
        ((self.place_meta >> 28) & 0x0F) as u8
    }
    #[inline]
    fn has_flag(&self, bit: u8) -> bool {
        (self.flags() & bit) != 0
    }
    #[inline]
    fn set_flag(&mut self, bit: u8) {
        self.place_meta |= ((bit as u32) & 0x0F) << 28;
    }
    #[inline]
    fn clear_flag(&mut self, bit: u8) {
        self.place_meta &= !(((bit as u32) & 0x0F) << 28);
    }

    #[inline]
    fn pos(&self) -> u8 {
        (self.rate_or_fin_pos >> 24) as u8
    }
    #[inline]
    fn set_pos(&mut self, pos: u8) {
        self.rate_or_fin_pos = (self.rate_or_fin_pos & 0x00FF_FFFF) | ((pos as u32) << 24);
    }

    #[inline]
    fn finish(&self) -> u32 {
        if self.has_flag(FLAG_FINISHED) {
            self.rate_or_fin_pos & 0x00FF_FFFF
        } else {
            0
        }
    }
    #[inline]
    fn set_finish(&mut self, ms: u32) {
        self.set_flag(FLAG_FINISHED);
        let pos_bits = self.rate_or_fin_pos & 0xFF00_0000;
        self.rate_or_fin_pos = pos_bits | (ms.clamp(1, 0x00FF_FFFF));
    }

    #[inline]
    fn check_rate_limit(&mut self, sec: u16, limit: u8) -> bool {
        if self.has_flag(FLAG_FINISHED) {
            return true;
        }
        let cur_sec = (self.rate_or_fin_pos & 0xFFFF) as u16;
        let mut count = ((self.rate_or_fin_pos >> 16) & 0xFF) as u8;
        if sec != cur_sec {
            count = 0;
        }
        count = count.saturating_add(1);
        let pos_bits = self.rate_or_fin_pos & 0xFF00_0000;
        self.rate_or_fin_pos = pos_bits | ((count as u32) << 16) | (sec as u32);
        count <= limit
    }

    #[inline]
    fn reset_round(&mut self, rgen: u32) {
        self.set_round_gen(rgen);
        self.set_serial(0);
        self.set_place(0);
        self.set_ended(false);
        self.clear_flag(FLAG_FINISHED);
        self.rate_or_fin_pos = 0;
    }
}

/// Optional shard-local direct-mapped cache of expanded AES-128-GCM key schedules
/// (`KAYBER_KEY_CACHE_BITS`, default 0 = disabled for minimal RAM; e.g. 12 = 4,096 slots for
/// high-Hz burst workloads where hot connections repeatedly encrypt/decrypt).
struct KeyCache {
    mask: usize,
    entries: Vec<Option<([u8; 16], aead::LessSafeKey)>>,
    hits: u64,
    misses: u64,
}

impl KeyCache {
    fn from_env() -> Self {
        let bits = std::env::var("KAYBER_KEY_CACHE_BITS")
            .ok()
            .and_then(|v| v.parse::<usize>().ok())
            .unwrap_or(0)
            .min(16);
        if bits == 0 {
            return Self {
                mask: 0,
                entries: Vec::new(),
                hits: 0,
                misses: 0,
            };
        }
        let len = 1usize << bits;
        let mut entries = Vec::with_capacity(len);
        entries.resize_with(len, || None);
        Self {
            mask: len - 1,
            entries,
            hits: 0,
            misses: 0,
        }
    }

    #[inline]
    fn with_key<R, F: FnOnce(&aead::LessSafeKey) -> Result<R>>(
        &mut self,
        key_bytes: &[u8; 16],
        f: F,
    ) -> Result<R> {
        if self.entries.is_empty() {
            let key = aead::LessSafeKey::new(
                aead::UnboundKey::new(&aead::AES_128_GCM, key_bytes)
                    .map_err(|_| anyhow!("bad aes128 key"))?,
            );
            return f(&key);
        }
        let hash = u64::from_ne_bytes(key_bytes[..8].try_into().unwrap())
            ^ u64::from_ne_bytes(key_bytes[8..16].try_into().unwrap());
        let idx = (hash as usize) & self.mask;
        let hit = self.entries[idx]
            .as_ref()
            .is_some_and(|(k, _)| k == key_bytes);
        if hit {
            self.hits += 1;
            let (_, key) = self.entries[idx].as_ref().unwrap();
            return f(key);
        }
        self.misses += 1;
        let key = aead::LessSafeKey::new(
            aead::UnboundKey::new(&aead::AES_128_GCM, key_bytes)
                .map_err(|_| anyhow!("bad aes128 key"))?,
        );
        self.entries[idx] = Some((*key_bytes, key));
        let (_, kref) = self.entries[idx].as_ref().unwrap();
        f(kref)
    }
}

enum TxSink<'a> {
    Direct,
    Uring {
        ring: &'a mut ShardUring,
        fd_gen: &'a [AtomicU16],
    },
}

struct HandshakeConn {
    fd: OwnedFd,
    tls: ServerConnection,
    http_buf: Vec<u8>,
    upgraded: bool,
    is_streamer: bool,
    event: Option<Arc<Event>>,
    out_buf: Vec<u8>,
    out_off: usize,
}

pub struct WssShared {
    pub local: bool,
    pub uncapped_bench: bool,
    pub cap: usize,
    pub num_shards: usize,
    pub active_conns: AtomicUsize,
    pub scheduled_event: Option<Arc<Event>>,
    pub stream_key: Option<String>,
    pub live_streams: LiveStreamMap,
    /// Flat O(1) fd -> shard-local live index table (4 B * max_fds ~= 0.45 MiB total across all shards).
    fd_to_live: Box<[AtomicU32]>,
    /// Shared per-FD epoch counter (2 B * max_fds ~= 0.22 MiB total) to guard io_uring against FD reuse.
    fd_gen: Box<[AtomicU16]>,
    shard_wakes: Vec<Arc<EventFd>>,
    stop: AtomicBool,
    pub io_engine_uring: AtomicBool,
    pub uring_enters: AtomicU64,
    pub uring_rx_cqes: AtomicU64,
    pub uring_tx_sqes: AtomicU64,
    pub uring_tx_fallbacks: AtomicU64,
    pub uring_enobufs: AtomicU64,
    pub key_cache_hits: AtomicU64,
    pub key_cache_misses: AtomicU64,
}

const INVALID_IDX: u32 = u32::MAX;

impl WssShared {
    #[cfg(test)]
    pub fn active_connections(&self) -> usize {
        self.active_conns.load(Ordering::Relaxed)
    }

    #[cfg(test)]
    pub fn shutdown(&self) {
        self.stop.store(true, Ordering::Release);
        for w in &self.shard_wakes {
            w.wake();
        }
    }

    fn wake_all(&self) {
        for w in &self.shard_wakes {
            w.wake();
        }
    }
}

pub struct WssHandle {
    #[cfg(test)]
    pub addr: SocketAddr,
    #[cfg(test)]
    pub shared: Arc<WssShared>,
    #[cfg(test)]
    threads: Vec<JoinHandle<()>>,
}

impl WssHandle {
    #[cfg(test)]
    pub fn stop(mut self) {
        self.shared.shutdown();
        for t in self.threads.drain(..) {
            let _ = t.join();
        }
    }
}

pub fn start_wss_server(
    bind_addr: &str,
    identity: CertIdentity,
    local: bool,
    cap: usize,
    num_shards: usize,
    scheduled_event: Option<Arc<Event>>,
    stream_key: Option<String>,
    live_streams: LiveStreamMap,
) -> Result<WssHandle> {
    raise_nofile((cap as u64) + 16_384);
    let tls_cfg = build_wss_tls_config(identity)?;
    let (listeners, _addr) = bind_reuseport_tcp(bind_addr, num_shards)?;
    let fd_table_len = (cap + 16_384).min(524_288);
    let fd_to_live = (0..fd_table_len)
        .map(|_| AtomicU32::new(INVALID_IDX))
        .collect::<Vec<_>>()
        .into_boxed_slice();
    let fd_gen = (0..fd_table_len)
        .map(|_| AtomicU16::new(0))
        .collect::<Vec<_>>()
        .into_boxed_slice();
    let mut wakes = Vec::with_capacity(num_shards);
    for _ in 0..num_shards {
        wakes.push(Arc::new(EventFd::new()?));
    }
    let uncapped_bench = local && std::env::var_os("KAYBER_BENCH_UNCAPPED").is_some();
    let shared = Arc::new(WssShared {
        local,
        uncapped_bench,
        cap,
        num_shards,
        active_conns: AtomicUsize::new(0),
        scheduled_event,
        stream_key,
        live_streams,
        fd_to_live,
        fd_gen,
        shard_wakes: wakes,
        stop: AtomicBool::new(false),
        io_engine_uring: AtomicBool::new(false),
        uring_enters: AtomicU64::new(0),
        uring_rx_cqes: AtomicU64::new(0),
        uring_tx_sqes: AtomicU64::new(0),
        uring_tx_fallbacks: AtomicU64::new(0),
        uring_enobufs: AtomicU64::new(0),
        key_cache_hits: AtomicU64::new(0),
        key_cache_misses: AtomicU64::new(0),
    });

    let mut _threads = Vec::with_capacity(num_shards);
    for (shard_id, listener) in listeners.into_iter().enumerate() {
        let shared = shared.clone();
        let tls_cfg = tls_cfg.clone();
        _threads.push(
            thread::Builder::new()
                .name(format!("kayber-wss-{shard_id}"))
                .spawn(move || {
                    if let Err(err) = run_wss_shard(shard_id, listener, tls_cfg, shared) {
                        eprintln!("wss shard {shard_id} error: {err:?}");
                    }
                })?,
        );
    }

    Ok(WssHandle {
        #[cfg(test)]
        addr: _addr,
        #[cfg(test)]
        shared,
        #[cfg(test)]
        threads: _threads,
    })
}

fn bind_reuseport_tcp(addr: &str, shards: usize) -> Result<(Vec<TcpListener>, SocketAddr)> {
    let target: SocketAddr = addr.parse()?;
    let mut out = Vec::with_capacity(shards);
    let mut bound = target;
    for i in 0..shards {
        let domain = match bound {
            SocketAddr::V4(_) => Domain::IPV4,
            SocketAddr::V6(_) => Domain::IPV6,
        };
        let sock = Socket::new(domain, Type::STREAM, Some(Protocol::TCP))?;
        sock.set_reuse_address(true)?;
        if shards > 1 {
            let one: libc::c_int = 1;
            let rc = unsafe {
                libc::setsockopt(
                    sock.as_raw_fd(),
                    libc::SOL_SOCKET,
                    libc::SO_REUSEPORT,
                    &one as *const _ as *const libc::c_void,
                    std::mem::size_of::<libc::c_int>() as libc::socklen_t,
                )
            };
            if rc != 0 {
                bail!("TCP SO_REUSEPORT failed: {}", io::Error::last_os_error());
            }
        }
        sock.set_nonblocking(true)?;
        sock.bind(&SockAddr::from(bound))?;
        sock.listen(4096)?;
        let listener: TcpListener = sock.into();
        if i == 0 {
            bound = listener.local_addr()?;
        }
        out.push(listener);
    }
    Ok((out, bound))
}

#[inline]
fn tune_accepted_socket(fd: RawFd) {
    let one: libc::c_int = 1;
    let buf_sz: libc::c_int = 4096;
    unsafe {
        libc::setsockopt(
            fd,
            libc::IPPROTO_TCP,
            libc::TCP_NODELAY,
            &one as *const _ as *const libc::c_void,
            std::mem::size_of::<libc::c_int>() as libc::socklen_t,
        );
        // Keep per-socket kernel buffer ceilings tiny; idle sockets hold 0 sk_buff pages.
        libc::setsockopt(
            fd,
            libc::SOL_SOCKET,
            libc::SO_RCVBUF,
            &buf_sz as *const _ as *const libc::c_void,
            std::mem::size_of::<libc::c_int>() as libc::socklen_t,
        );
        libc::setsockopt(
            fd,
            libc::SOL_SOCKET,
            libc::SO_SNDBUF,
            &buf_sz as *const _ as *const libc::c_void,
            std::mem::size_of::<libc::c_int>() as libc::socklen_t,
        );
    }
}

/// RFC 8446 §5.3 per-record nonce: IV XORed with big-endian 64-bit sequence number.
#[inline]
fn tls13_nonce(iv: &[u8; 12], seq: u64) -> aead::Nonce {
    let mut n = *iv;
    let s = seq.to_be_bytes();
    for i in 0..8 {
        n[4 + i] ^= s[i];
    }
    aead::Nonce::assume_unique_for_key(n)
}

/// Encrypt one RFC 8446 TLS 1.3 ApplicationData record into `out`, returning total length.
/// Zero heap allocation: expands AES-128-GCM key schedule on the stack via aws-lc-rs AES-NI.
#[cfg(test)]
#[inline]
pub fn tls13_encrypt_record(
    key_bytes: &[u8; 16],
    iv: &[u8; 12],
    seq: &mut u64,
    plaintext: &[u8],
    out: &mut [u8],
) -> Result<usize> {
    let cipher_len = plaintext.len() + 1 + 16; // inner content type (0x17) + 16B GCM tag
    ensure!(out.len() >= 5 + cipher_len && cipher_len <= 16_640);
    out[0] = 0x17; // TLSCiphertext opaque_type = application_data
    out[1] = 0x03;
    out[2] = 0x03;
    out[3] = (cipher_len >> 8) as u8;
    out[4] = (cipher_len & 0xff) as u8;
    let aad = [out[0], out[1], out[2], out[3], out[4]];
    let body_end = 5 + plaintext.len() + 1;
    out[5..5 + plaintext.len()].copy_from_slice(plaintext);
    out[5 + plaintext.len()] = 0x17; // TLSInnerPlaintext content_type = application_data

    let key = aead::LessSafeKey::new(
        aead::UnboundKey::new(&aead::AES_128_GCM, key_bytes)
            .map_err(|_| anyhow!("bad aes128 key"))?,
    );
    let nonce = tls13_nonce(iv, *seq);
    let tag = key
        .seal_in_place_separate_tag(nonce, aead::Aad::from(aad), &mut out[5..body_end])
        .map_err(|_| anyhow!("aead seal failed"))?;
    out[body_end..body_end + 16].copy_from_slice(tag.as_ref());
    *seq = seq.wrapping_add(1);
    Ok(5 + cipher_len)
}

/// Decrypt one RFC 8446 TLS 1.3 record in place.
/// Returns `(inner_content_type, plaintext_len)` where plaintext lives in `rec[5..5+plaintext_len]`.
#[cfg(test)]
#[inline]
pub fn tls13_decrypt_record(
    key_bytes: &[u8; 16],
    iv: &[u8; 12],
    seq: &mut u64,
    rec: &mut [u8],
) -> Result<(u8, usize)> {
    ensure!(rec.len() >= 5 + 17);
    let aad = [rec[0], rec[1], rec[2], rec[3], rec[4]];
    let key = aead::LessSafeKey::new(
        aead::UnboundKey::new(&aead::AES_128_GCM, key_bytes)
            .map_err(|_| anyhow!("bad aes128 key"))?,
    );
    let nonce = tls13_nonce(iv, *seq);
    let plain = key
        .open_in_place(nonce, aead::Aad::from(aad), &mut rec[5..])
        .map_err(|_| anyhow!("aead open failed"))?;
    *seq = seq.wrapping_add(1);
    // Strip zero padding and read trailing TLSInnerPlaintext content type byte.
    let mut end = plain.len();
    while end > 0 && plain[end - 1] == 0 {
        end -= 1;
    }
    ensure!(end > 0, "empty TLS 1.3 inner plaintext");
    let ctype = plain[end - 1];
    Ok((ctype, end - 1))
}

/// Encode an unmasked RFC 6455 binary WebSocket frame (server -> client) into `out`.
#[inline]
fn ws_encode_server_binary(payload: &[u8], out: &mut [u8]) -> usize {
    out[0] = 0x82; // FIN + Binary opcode
    if payload.len() < 126 {
        out[1] = payload.len() as u8;
        out[2..2 + payload.len()].copy_from_slice(payload);
        2 + payload.len()
    } else {
        out[1] = 126;
        out[2] = (payload.len() >> 8) as u8;
        out[3] = (payload.len() & 0xff) as u8;
        out[4..4 + payload.len()].copy_from_slice(payload);
        4 + payload.len()
    }
}

/// Encrypt one RFC 8446 TLS 1.3 record using a 32-bit sequence counter (explicit close guard @ 2^31)
/// and an optional shard-local KeyCache.
#[inline]
fn tls13_encrypt_record_u32(
    key_bytes: &[u8; 16],
    iv: &[u8; 12],
    seq: &mut u32,
    plaintext: &[u8],
    out: &mut [u8],
    key_cache: &mut KeyCache,
) -> Result<usize> {
    ensure!(*seq < MAX_TLS_SEQ_U32, "TLS 1.3 u32 record sequence guard hit");
    let cipher_len = plaintext.len() + 1 + 16;
    ensure!(out.len() >= 5 + cipher_len && cipher_len <= 16_640);
    out[0] = 0x17;
    out[1] = 0x03;
    out[2] = 0x03;
    out[3] = (cipher_len >> 8) as u8;
    out[4] = (cipher_len & 0xff) as u8;
    let aad = [out[0], out[1], out[2], out[3], out[4]];
    let body_end = 5 + plaintext.len() + 1;
    out[5..5 + plaintext.len()].copy_from_slice(plaintext);
    out[5 + plaintext.len()] = 0x17;
    let nonce = tls13_nonce(iv, *seq as u64);
    let tag = key_cache.with_key(key_bytes, |key| {
        key.seal_in_place_separate_tag(nonce, aead::Aad::from(aad), &mut out[5..body_end])
            .map_err(|_| anyhow!("aead seal failed"))
    })?;
    out[body_end..body_end + 16].copy_from_slice(tag.as_ref());
    *seq += 1;
    Ok(5 + cipher_len)
}

#[inline]
fn tls13_decrypt_record_u32(
    key_bytes: &[u8; 16],
    iv: &[u8; 12],
    seq: &mut u32,
    rec: &mut [u8],
    key_cache: &mut KeyCache,
) -> Result<(u8, usize)> {
    ensure!(*seq < MAX_TLS_SEQ_U32 && rec.len() >= 5 + 17);
    let aad = [rec[0], rec[1], rec[2], rec[3], rec[4]];
    let nonce = tls13_nonce(iv, *seq as u64);
    let plain_len = key_cache.with_key(key_bytes, |key| {
        let plain = key
            .open_in_place(nonce, aead::Aad::from(aad), &mut rec[5..])
            .map_err(|_| anyhow!("aead open failed"))?;
        Ok(plain.len())
    })?;
    *seq += 1;
    let mut end = plain_len;
    while end > 0 && rec[5 + end - 1] == 0 {
        end -= 1;
    }
    ensure!(end > 0, "empty TLS 1.3 inner plaintext");
    let ctype = rec[5 + end - 1];
    Ok((ctype, end - 1))
}

/// Write a WebSocket binary payload encrypted in one TLS 1.3 record via io_uring batched send or direct send.
#[inline]
fn write_wss_binary(
    c: &mut LiveConn,
    payload: &[u8],
    scratch: &mut [u8],
    key_cache: &mut KeyCache,
    tx_sink: &mut TxSink<'_>,
) -> bool {
    let mut ws_buf = [0u8; 512];
    if payload.len() + 4 > ws_buf.len() {
        return false;
    }
    let ws_len = ws_encode_server_binary(payload, &mut ws_buf);
    let Ok(tls_len) = tls13_encrypt_record_u32(
        &c.tx_key,
        &c.tx_iv,
        &mut c.tx_seq,
        &ws_buf[..ws_len],
        scratch,
        key_cache,
    ) else {
        return false;
    };
    if let TxSink::Uring { ring, fd_gen } = tx_sink {
        let epoch = fd_gen[c.fd as usize].load(Ordering::Relaxed);
        if ring.try_push_send(c.fd, epoch, &scratch[..tls_len]) {
            return true;
        }
    }
    let mut written = 0usize;
    while written < tls_len {
        let rc = unsafe {
            libc::send(
                c.fd,
                scratch[written..tls_len].as_ptr() as *const libc::c_void,
                tls_len - written,
                libc::MSG_NOSIGNAL | libc::MSG_DONTWAIT,
            )
        };
        if rc > 0 {
            written += rc as usize;
        } else {
            let err = io::Error::last_os_error();
            if err.kind() == io::ErrorKind::Interrupted {
                continue;
            }
            return false;
        }
    }
    true
}

fn ws_accept_key(client_key: &str) -> String {
    let mut ctx = digest::Context::new(&digest::SHA1_FOR_LEGACY_USE_ONLY);
    ctx.update(client_key.trim().as_bytes());
    ctx.update(WS_GUID);
    let d = ctx.finish();
    base64_encode(d.as_ref())
}

fn base64_encode(input: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = if chunk.len() > 1 { chunk[1] as u32 } else { 0 };
        let b2 = if chunk.len() > 2 { chunk[2] as u32 } else { 0 };
        let n = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[((n >> 18) & 63) as usize] as char);
        out.push(TABLE[((n >> 12) & 63) as usize] as char);
        out.push(if chunk.len() > 1 {
            TABLE[((n >> 6) & 63) as usize] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            TABLE[(n & 63) as usize] as char
        } else {
            '='
        });
    }
    out
}

fn epoll_del(ep: RawFd, fd: RawFd) {
    unsafe {
        libc::epoll_ctl(ep, libc::EPOLL_CTL_DEL, fd, std::ptr::null_mut());
    }
}

fn encode_wss_snapshot(
    c: &LiveConn,
    ev: &Event,
    round: u8,
    text: &str,
    start: Option<Instant>,
    ended: bool,
    now: Instant,
    send_text: bool,
) -> Vec<u8> {
    let snap = ev.snapshot();
    let crowd = ev.joined.load(Ordering::Relaxed);
    let elapsed = start.map_or(0, |st| {
        if st > now {
            -(st.saturating_duration_since(now).as_millis() as i64)
        } else {
            st.elapsed().as_millis() as i64
        }
    });
    let has_streamer = ev.has_streamer.load(Ordering::Relaxed);
    let spos = ev.streamer_pos.load(Ordering::Relaxed);
    let sfin = ev.streamer_finish.load(Ordering::Relaxed);
    let is_streamer = c.has_flag(FLAG_STREAMER);
    let payload_text = if ev.is_live_stream && round == 0 {
        ev.path
            .strip_prefix("stream/")
            .or_else(|| ev.path.strip_prefix("tetris/"))
            .unwrap_or("")
    } else {
        text
    };
    let mut players_buf = [
        PlayerState { id: 1, pos: c.pos(), finish: c.finish() },
        PlayerState { id: 2, pos: snap.leader.max(c.pos()), finish: 0 },
        PlayerState { id: 3, pos: spos, finish: sfin },
    ];
    let (me, players): (u8, &[PlayerState]) = if c.version() >= STREAM_PVP && has_streamer {
        if is_streamer {
            players_buf[0] = PlayerState { id: 3, pos: c.pos(), finish: c.finish() };
            players_buf[1] = PlayerState { id: 2, pos: snap.leader.max(c.pos()), finish: 0 };
            (3, &players_buf[..2])
        } else {
            (1, &players_buf[..3])
        }
    } else {
        (1, &players_buf[..2])
    };
    let state = Snapshot {
        players,
        me,
        round,
        text: payload_text,
        elapsed,
        ended,
        serial: c.serial(),
        crowd: Some(crowd),
        place: Some(c.place()),
        locked: ev.is_locked(),
    };
    state.encode(true, send_text || (ev.is_live_stream && round == 0))
}

type RoundMetaCache = FxHashMap<usize, (u32, u8, &'static str, Option<Instant>)>;

/// Lock-free shard-local cache for live stream/tetris round metadata, avoiding
/// per-packet `Event::round_state` mutex contention at 100k concurrent players.
#[inline]
fn cached_round_meta(
    ev: &Event,
    cache: &mut RoundMetaCache,
) -> (u8, &'static str, Option<Instant>, u32) {
    let key = ev as *const Event as usize;
    let cur_gen = ev.round_gen.load(Ordering::Acquire);
    if let Some(&(g, r, t, s)) = cache.get(&key) {
        if g == cur_gen {
            return (r, t, s, g);
        }
    }
    if cache.len() >= 64 {
        cache.clear();
    }
    let (r, t, s, _, rgen) = ev.round_snapshot();
    cache.insert(key, (rgen, r, t, s));
    (r, t, s, rgen)
}

fn push_wss_live_rounds(
    live: &mut [LiveConn],
    live_events: &[Option<Arc<Event>>],
    round_cache: &mut RoundMetaCache,
    tx_scratch: &mut [u8],
    key_cache: &mut KeyCache,
    tx_sink: &mut TxSink<'_>,
    now: Instant,
) {
    let mut sent = 0usize;
    for idx in 0..live.len() {
        if sent >= 512 {
            break;
        }
        let Some(ev) = live_events.get(idx).and_then(|o| o.as_deref()) else {
            continue;
        };
        let cur_gen = ev.round_gen.load(Ordering::Acquire);
        if (cur_gen & 0xFF) as u8 != live[idx].round_gen8() && live[idx].version() >= STREAM_EVENT {
            let (r, t, s, rgen) = cached_round_meta(ev, round_cache);
            let ended = s.is_some_and(|st| st.elapsed() >= ev.round_duration());
            live[idx].reset_round(rgen);
            let snap = encode_wss_snapshot(&live[idx], ev, r, t, s, ended, now, true);
            let _ = write_wss_binary(&mut live[idx], &snap, tx_scratch, key_cache, tx_sink);
            sent += 1;
        }
    }
}

fn want_io_uring() -> bool {
    match std::env::var("KAYBER_IO_ENGINE").ok().as_deref() {
        Some("epoll") => false,
        Some("uring") => true,
        _ => true,
    }
}

fn run_wss_shard(
    shard_id: usize,
    listener: TcpListener,
    tls_cfg: Arc<ServerConfig>,
    shared: Arc<WssShared>,
) -> Result<()> {
    let _ = pin_thread_to_core(shard_id);
    if want_io_uring() {
        match ShardUring::new() {
            Ok(ring) => {
                shared.io_engine_uring.store(true, Ordering::Relaxed);
                return run_wss_shard_uring(shard_id, listener, tls_cfg, shared, ring);
            }
            Err(err) => {
                if shard_id == 0 {
                    eprintln!("io_uring unavailable ({err}), falling back to epoll");
                }
            }
        }
    }
    run_wss_shard_epoll(shard_id, listener, tls_cfg, shared)
}

fn run_wss_shard_uring(
    shard_id: usize,
    listener: TcpListener,
    tls_cfg: Arc<ServerConfig>,
    shared: Arc<WssShared>,
    mut ring: ShardUring,
) -> Result<()> {
    let listen_fd = listener.as_raw_fd();
    let wake_fd = shared.shard_wakes[shard_id].raw();
    ring.push_poll_multi(listen_fd, TAG_LISTEN);
    ring.push_poll_multi(wake_fd, TAG_WAKE);
    ring.submit_nowait()?;

    let per_shard = shared.cap.div_ceil(shared.num_shards);
    let init_cap = (per_shard + per_shard / 10 + 64).min(shared.cap + 64);
    let mut live: Vec<LiveConn> = Vec::with_capacity(init_cap);
    let mut live_events: Vec<Option<Arc<Event>>> = if shared.scheduled_event.is_some() {
        Vec::new()
    } else {
        Vec::with_capacity(init_cap)
    };
    let mut hs: FxHashMap<i32, HandshakeConn> = FxHashMap::default();
    let mut partials: FxHashMap<i32, Vec<u8>> = FxHashMap::default();
    let mut streamer_fds: Vec<i32> = Vec::new();
    let mut round_cache: RoundMetaCache = FxHashMap::default();
    let mut key_cache = KeyCache::from_env();

    let mut cqes = [IoUringCqe { user_data: 0, res: 0, flags: 0 }; 256];
    let mut rx_scratch = [0u8; 8192];
    let mut tx_scratch = [0u8; 1024];

    let boot = Instant::now();
    let mut last_tick = boot;
    let mut last_trim = boot;
    let mut tick_seq = 0u64;

    let sched_ev = shared.scheduled_event.clone();
    let (mut sched_round, mut sched_text, mut sched_start) = sched_ev
        .as_ref()
        .map_or((0u8, "", None), |e| {
            let (r, t, s, _, _) = e.round_snapshot();
            (r, t, s)
        });

    while !shared.stop.load(Ordering::Acquire) {
        let _ = ring.submit_and_wait(10);
        let now = Instant::now();
        let mut woke = false;

        loop {
            let n = ring.drain_cqes(&mut cqes);
            if n == 0 {
                break;
            }
            let mut recycled_any = false;
            for cqe in &cqes[..n] {
                let tag = cqe.user_data & TAG_MASK;
                match tag {
                    TAG_SEND => {
                        let (_gen, slot, _fd) = unpack_send_ud(cqe.user_data);
                        ring.release_tx_slot(slot);
                    }
                    TAG_CANCEL => {}
                    TAG_LISTEN => {
                        if (cqe.flags & IORING_CQE_F_MORE) == 0 {
                            ring.push_poll_multi(listen_fd, TAG_LISTEN);
                        }
                        loop {
                            let fd = unsafe {
                                libc::accept4(
                                    listen_fd,
                                    std::ptr::null_mut(),
                                    std::ptr::null_mut(),
                                    libc::SOCK_NONBLOCK | libc::SOCK_CLOEXEC,
                                )
                            };
                            if fd < 0 {
                                break;
                            }
                            let owned = unsafe { OwnedFd::from_raw_fd(fd) };
                            if (fd as usize) >= shared.fd_to_live.len() {
                                drop(owned);
                                continue;
                            }
                            let admitted = shared
                                .active_conns
                                .try_update(Ordering::Relaxed, Ordering::Relaxed, |cur| {
                                    (cur < shared.cap).then_some(cur + 1)
                                })
                                .is_ok();
                            if !admitted {
                                drop(owned);
                                continue;
                            }
                            tune_accepted_socket(fd);
                            let Ok(tls) = ServerConnection::new(tls_cfg.clone()) else {
                                shared.active_conns.fetch_sub(1, Ordering::Relaxed);
                                drop(owned);
                                continue;
                            };
                            let g = shared.fd_gen[fd as usize]
                                .fetch_add(1, Ordering::Relaxed)
                                .wrapping_add(1);
                            ring.push_poll_oneshot(fd, libc::POLLIN as u32, pack_fd_ud(TAG_HS_POLL, g, fd));
                            hs.insert(
                                fd,
                                HandshakeConn {
                                    fd: owned,
                                    tls,
                                    http_buf: Vec::new(),
                                    upgraded: false,
                                    is_streamer: false,
                                    event: None,
                                    out_buf: Vec::new(),
                                    out_off: 0,
                                },
                            );
                        }
                    }
                    TAG_WAKE => {
                        if (cqe.flags & IORING_CQE_F_MORE) == 0 {
                            ring.push_poll_multi(wake_fd, TAG_WAKE);
                        }
                        shared.shard_wakes[shard_id].drain();
                        woke = true;
                    }
                    TAG_HS_POLL => {
                        let (_, g, fd) = unpack_fd_ud(cqe.user_data);
                        if (fd as usize) >= shared.fd_gen.len()
                            || shared.fd_gen[fd as usize].load(Ordering::Relaxed) != g
                        {
                            continue;
                        }
                        if !hs.contains_key(&fd) {
                            continue;
                        }
                        let outcome = drive_handshake_fd(fd, &mut hs, &shared, &mut rx_scratch);
                        match outcome {
                            HsOutcome::Pending => {
                                // Re-arm one-shot poll; watch POLLOUT too if TLS output buffer blocked!
                                let want_out = hs.get(&fd).is_some_and(|h| {
                                    h.out_off < h.out_buf.len() || h.tls.wants_write()
                                });
                                let evs = if want_out {
                                    (libc::POLLIN | libc::POLLOUT) as u32
                                } else {
                                    libc::POLLIN as u32
                                };
                                ring.push_poll_oneshot(fd, evs, pack_fd_ud(TAG_HS_POLL, g, fd));
                            }
                            HsOutcome::Close => {
                                shared.fd_gen[fd as usize].fetch_add(1, Ordering::Relaxed);
                                hs.remove(&fd);
                                shared.active_conns.fetch_sub(1, Ordering::Relaxed);
                            }
                            HsOutcome::Promoted {
                                fd_raw,
                                conn,
                                event,
                                extra_plain,
                            } => {
                                // One-shot handshake poll already completed — zero cancel race!
                                let new_gen = shared.fd_gen[fd_raw as usize]
                                    .fetch_add(1, Ordering::Relaxed)
                                    .wrapping_add(1);
                                let new_idx = live.len();
                                let is_streamer = conn.has_flag(FLAG_STREAMER);
                                live.push(conn);
                                if sched_ev.is_none() {
                                    live_events.push(Some(event));
                                }
                                shared.fd_to_live[fd_raw as usize]
                                    .store(new_idx as u32, Ordering::Relaxed);
                                if is_streamer {
                                    streamer_fds.push(fd_raw);
                                }
                                let mut closed = false;
                                if !extra_plain.is_empty() {
                                    let mut sink = TxSink::Uring {
                                        ring: &mut ring,
                                        fd_gen: &shared.fd_gen,
                                    };
                                    closed = process_ws_plaintext(
                                        shard_id,
                                        new_idx,
                                        &mut live,
                                        &live_events,
                                        sched_ev.as_deref(),
                                        sched_round,
                                        sched_text,
                                        sched_start,
                                        &mut round_cache,
                                        &extra_plain,
                                        &mut tx_scratch,
                                        &mut key_cache,
                                        &mut sink,
                                        &shared,
                                        now,
                                        boot,
                                    );
                                }
                                if closed {
                                    close_live_conn_uring(
                                        &mut ring,
                                        new_idx,
                                        &mut live,
                                        &mut live_events,
                                        &mut partials,
                                        &mut streamer_fds,
                                        &shared,
                                    );
                                } else {
                                    ring.push_recv_multishot(fd_raw, new_gen);
                                }
                            }
                        }
                    }
                    TAG_LIVE_RECV => {
                        ring.stats.rx_cqes += 1;
                        let (_, g, fd) = unpack_fd_ud(cqe.user_data);
                        let has_buf = (cqe.flags & IORING_CQE_F_BUFFER) != 0;
                        let bid = (cqe.flags >> IORING_CQE_BUFFER_SHIFT) as u16;
                        let more = (cqe.flags & IORING_CQE_F_MORE) != 0;

                        if (fd as usize) >= shared.fd_gen.len()
                            || shared.fd_gen[fd as usize].load(Ordering::Relaxed) != g
                        {
                            if has_buf {
                                ring.recycle_pbuf(bid);
                                recycled_any = true;
                            }
                            continue;
                        }
                        let live_idx = shared.fd_to_live[fd as usize].load(Ordering::Relaxed);
                        if live_idx == INVALID_IDX {
                            if has_buf {
                                ring.recycle_pbuf(bid);
                                recycled_any = true;
                            }
                            continue;
                        }
                        let idx = live_idx as usize;

                        if cqe.res < 0 {
                            if has_buf {
                                ring.recycle_pbuf(bid);
                                recycled_any = true;
                            }
                            if cqe.res == -libc::ENOBUFS {
                                ring.stats.enobufs += 1;
                                ring.push_recv_multishot(fd, g);
                            } else if cqe.res != -libc::ECANCELED {
                                close_live_conn_uring(
                                    &mut ring,
                                    idx,
                                    &mut live,
                                    &mut live_events,
                                    &mut partials,
                                    &mut streamer_fds,
                                    &shared,
                                );
                            }
                            continue;
                        }
                        if cqe.res == 0 {
                            if has_buf {
                                ring.recycle_pbuf(bid);
                                recycled_any = true;
                            }
                            close_live_conn_uring(
                                &mut ring,
                                idx,
                                &mut live,
                                &mut live_events,
                                &mut partials,
                                &mut streamer_fds,
                                &shared,
                            );
                            continue;
                        }

                        // Copy incoming ciphertext out of the provided buffer ring into rx_scratch or partials,
                        // recycle the PBUF slot immediately, then decrypt + reply via batched IORING_OP_SEND!
                        let rlen = cqe.res as usize;
                        let had_partial = live[idx].has_flag(FLAG_PARTIAL);
                        let mut heap_buf: Option<Vec<u8>> = if had_partial {
                            partials.remove(&fd)
                        } else {
                            None
                        };
                        if let Some(ref mut hb) = heap_buf {
                            if hb.len() + rlen > MAX_TLS_RECORD + 256 {
                                if has_buf {
                                    ring.recycle_pbuf(bid);
                                    recycled_any = true;
                                }
                                close_live_conn_uring(
                                    &mut ring,
                                    idx,
                                    &mut live,
                                    &mut live_events,
                                    &mut partials,
                                    &mut streamer_fds,
                                    &shared,
                                );
                                continue;
                            }
                            if has_buf {
                                hb.extend_from_slice(ring.pbuf_slice(bid, rlen));
                                ring.recycle_pbuf(bid);
                                recycled_any = true;
                            }
                        } else if has_buf {
                            let s = ring.pbuf_slice(bid, rlen);
                            rx_scratch[..s.len()].copy_from_slice(s);
                            ring.recycle_pbuf(bid);
                            recycled_any = true;
                        }

                        let take = rlen.min(rx_scratch.len());
                        let data_slice: &mut [u8] = if let Some(ref mut hb) = heap_buf {
                            hb.as_mut_slice()
                        } else {
                            &mut rx_scratch[..take]
                        };

                        let mut sink = TxSink::Uring {
                            ring: &mut ring,
                            fd_gen: &shared.fd_gen,
                        };
                        let close = process_live_ciphertext(
                            shard_id,
                            idx,
                            fd,
                            data_slice,
                            false,
                            &mut live,
                            &live_events,
                            sched_ev.as_deref(),
                            sched_round,
                            sched_text,
                            sched_start,
                            &mut round_cache,
                            &mut partials,
                            &mut tx_scratch,
                            &mut key_cache,
                            &mut sink,
                            &shared,
                            now,
                            boot,
                        );
                        if close {
                            close_live_conn_uring(
                                &mut ring,
                                idx,
                                &mut live,
                                &mut live_events,
                                &mut partials,
                                &mut streamer_fds,
                                &shared,
                            );
                        } else if !more {
                            ring.push_recv_multishot(fd, g);
                        }
                    }
                    _ => {}
                }
            }
            if recycled_any {
                ring.commit_pbufs();
            }
            // Flush queued batched IORING_OP_SENDs promptly after each batch when CQ is still busy.
            if n == cqes.len() {
                let _ = ring.submit_nowait();
            } else {
                break;
            }
        }

        if woke && sched_ev.is_none() && !live.is_empty() {
            let mut sink = TxSink::Uring {
                ring: &mut ring,
                fd_gen: &shared.fd_gen,
            };
            push_wss_live_rounds(
                &mut live,
                &live_events,
                &mut round_cache,
                &mut tx_scratch,
                &mut key_cache,
                &mut sink,
                now,
            );
        }

        // Periodic 10 ms maintenance.
        if now.duration_since(last_tick) >= Duration::from_millis(10) {
            last_tick = now;
            tick_seq = tick_seq.wrapping_add(1);
            let now_ms = now.saturating_duration_since(boot).as_millis() as u64;

            if shard_id == 0 {
                if let Some(ref ev) = sched_ev {
                    ev.refresh_snapshot(now_ms, sched_text.len(), false);
                }
            }
            if let Some(ref ev) = sched_ev {
                if sched_round == 0 {
                    let (r, t, s, _, _) = ev.round_snapshot();
                    sched_round = r;
                    sched_text = t;
                    sched_start = s;
                }
            }

            if !streamer_fds.is_empty() && tick_seq % 10 == 0 {
                let mut sink = TxSink::Uring {
                    ring: &mut ring,
                    fd_gen: &shared.fd_gen,
                };
                for &sfd in &streamer_fds {
                    let lidx = shared.fd_to_live[sfd as usize].load(Ordering::Relaxed);
                    if lidx == INVALID_IDX {
                        continue;
                    }
                    let idx = lidx as usize;
                    let ev_ref = sched_ev
                        .as_deref()
                        .or_else(|| live_events.get(idx).and_then(|o| o.as_deref()));
                    if let Some(ev) = ev_ref {
                        if live[idx].version() >= STREAM_PVP {
                            ev.refresh_snapshot(now_ms, ev.text().len(), false);
                            let ended = live[idx].ended();
                            let telem = ev.build_streamer_telemetry(ended);
                            let _ = write_wss_binary(
                                &mut live[idx],
                                &telem,
                                &mut tx_scratch,
                                &mut key_cache,
                                &mut sink,
                            );
                        }
                    }
                }
            }

            if sched_ev.is_none() && !live.is_empty() {
                let mut sink = TxSink::Uring {
                    ring: &mut ring,
                    fd_gen: &shared.fd_gen,
                };
                push_wss_live_rounds(
                    &mut live,
                    &live_events,
                    &mut round_cache,
                    &mut tx_scratch,
                    &mut key_cache,
                    &mut sink,
                    now,
                );
            }

            // Round expiration staggered across 80 groups.
            if let Some(ev) = sched_ev.as_deref() {
                if let Some(st) = sched_start {
                    if st.elapsed() >= ev.round_duration() && !live.is_empty() {
                        let mut sink = TxSink::Uring {
                            ring: &mut ring,
                            fd_gen: &shared.fd_gen,
                        };
                        let group = (tick_seq as usize) % IDLE_GROUPS;
                        let mut idx = group;
                        while idx < live.len() {
                            if !live[idx].ended() && live[idx].version() >= STREAM_EVENT {
                                live[idx].set_ended(true);
                                let snap = encode_wss_snapshot(
                                    &live[idx],
                                    ev,
                                    sched_round,
                                    sched_text,
                                    sched_start,
                                    true,
                                    now,
                                    false,
                                );
                                let _ = write_wss_binary(
                                    &mut live[idx],
                                    &snap,
                                    &mut tx_scratch,
                                    &mut key_cache,
                                    &mut sink,
                                );
                            }
                            idx += IDLE_GROUPS;
                        }
                    }
                }
            } else if !live.is_empty() {
                let mut sink = TxSink::Uring {
                    ring: &mut ring,
                    fd_gen: &shared.fd_gen,
                };
                let group = (tick_seq as usize) % IDLE_GROUPS;
                let mut idx = group;
                while idx < live.len() {
                    if !live[idx].ended() && live[idx].version() >= STREAM_EVENT {
                        if let Some(ev) = live_events.get(idx).and_then(|o| o.as_deref()) {
                            let (r, t, st_opt, _) = cached_round_meta(ev, &mut round_cache);
                            if let Some(st) = st_opt {
                                if st.elapsed() >= ev.round_duration() {
                                    live[idx].set_ended(true);
                                    let snap = encode_wss_snapshot(
                                        &live[idx],
                                        ev,
                                        r,
                                        t,
                                        Some(st),
                                        true,
                                        now,
                                        false,
                                    );
                                    let _ = write_wss_binary(
                                        &mut live[idx],
                                        &snap,
                                        &mut tx_scratch,
                                        &mut key_cache,
                                        &mut sink,
                                    );
                                }
                            }
                        }
                    }
                    idx += IDLE_GROUPS;
                }
            }

            if shard_id == 0
                && hs.is_empty()
                && now.duration_since(last_trim) >= Duration::from_secs(1)
            {
                last_trim = now;
                unsafe {
                    libc::malloc_trim(0);
                }
            }
        }
    }

    shared.uring_enters.fetch_add(ring.stats.enter_calls, Ordering::Relaxed);
    shared.uring_rx_cqes.fetch_add(ring.stats.rx_cqes, Ordering::Relaxed);
    shared.uring_tx_sqes.fetch_add(ring.stats.tx_sqes, Ordering::Relaxed);
    shared.uring_tx_fallbacks.fetch_add(ring.stats.tx_fallbacks, Ordering::Relaxed);
    shared.uring_enobufs.fetch_add(ring.stats.enobufs, Ordering::Relaxed);
    shared.key_cache_hits.fetch_add(key_cache.hits, Ordering::Relaxed);
    shared.key_cache_misses.fetch_add(key_cache.misses, Ordering::Relaxed);

    for c in live.drain(..) {
        shared.fd_to_live[c.fd as usize].store(INVALID_IDX, Ordering::Relaxed);
        unsafe {
            libc::close(c.fd);
        }
    }
    hs.clear();
    Ok(())
}

fn close_live_conn_uring(
    ring: &mut ShardUring,
    idx: usize,
    live: &mut Vec<LiveConn>,
    live_events: &mut Vec<Option<Arc<Event>>>,
    partials: &mut FxHashMap<i32, Vec<u8>>,
    streamer_fds: &mut Vec<i32>,
    shared: &WssShared,
) {
    let fd = live[idx].fd;
    let was_streamer = live[idx].has_flag(FLAG_STREAMER);
    let had_partial = live[idx].has_flag(FLAG_PARTIAL);
    shared.fd_gen[fd as usize].fetch_add(1, Ordering::Relaxed);
    ring.push_cancel_fd(fd);
    shared.fd_to_live[fd as usize].store(INVALID_IDX, Ordering::Relaxed);
    unsafe {
        libc::close(fd);
    }
    if had_partial {
        partials.remove(&fd);
    }
    if was_streamer {
        streamer_fds.retain(|&s| s != fd);
    }
    live.swap_remove(idx);
    if !live_events.is_empty() {
        live_events.swap_remove(idx);
    }
    if idx < live.len() {
        let moved_fd = live[idx].fd;
        shared.fd_to_live[moved_fd as usize].store(idx as u32, Ordering::Relaxed);
    }
    shared.active_conns.fetch_sub(1, Ordering::Relaxed);
}

fn run_wss_shard_epoll(
    shard_id: usize,
    listener: TcpListener,
    tls_cfg: Arc<ServerConfig>,
    shared: Arc<WssShared>,
) -> Result<()> {
    let epoll = Epoll::new()?;
    let listen_fd = listener.as_raw_fd();
    let wake_fd = shared.shard_wakes[shard_id].raw();
    epoll.add_read(listen_fd, 0)?;
    epoll.add_read(wake_fd, 1)?;

    // Exact capacity (+10% headroom) so `live` never doubles!
    let per_shard = shared.cap.div_ceil(shared.num_shards);
    let init_cap = (per_shard + per_shard / 10 + 64).min(shared.cap + 64);
    let mut live: Vec<LiveConn> = Vec::with_capacity(init_cap);
    // Keep separate Vec<Arc<Event>> ONLY if multi-event; for single scheduled event, zero Arc per conn!
    let mut live_events: Vec<Option<Arc<Event>>> = if shared.scheduled_event.is_some() {
        Vec::new()
    } else {
        Vec::with_capacity(init_cap)
    };
    let mut hs: FxHashMap<i32, HandshakeConn> = FxHashMap::default();
    let mut partials: FxHashMap<i32, Vec<u8>> = FxHashMap::default();
    let mut streamer_fds: Vec<i32> = Vec::new();
    let mut round_cache: RoundMetaCache = FxHashMap::default();

    let mut events = [libc::epoll_event { events: 0, u64: 0 }; 256];
    let mut rx_scratch = [0u8; 8192];
    let mut tx_scratch = [0u8; 1024];
    let mut key_cache = KeyCache::from_env();

    let boot = Instant::now();
    let mut last_tick = boot;
    let mut last_trim = boot;
    let mut tick_seq = 0u64;

    // Cache scheduled event round metadata locally (zero mutex on hot path!).
    let sched_ev = shared.scheduled_event.clone();
    let (mut sched_round, mut sched_text, mut sched_start) = sched_ev
        .as_ref()
        .map_or((0u8, "", None), |e| {
            let (r, t, s, _, _) = e.round_snapshot();
            (r, t, s)
        });

    while !shared.stop.load(Ordering::Acquire) {
        let n = epoll.wait(&mut events, 10)?;
        let now = Instant::now();
        let mut woke = false;

        for ev in &events[..n] {
            let tok = ev.u64;
            if tok == 0 {
                // Accept incoming TCP connections in a tight non-blocking burst.
                loop {
                    let fd = unsafe {
                        libc::accept4(
                            listen_fd,
                            std::ptr::null_mut(),
                            std::ptr::null_mut(),
                            libc::SOCK_NONBLOCK | libc::SOCK_CLOEXEC,
                        )
                    };
                    if fd < 0 {
                        break;
                    }
                    let owned = unsafe { OwnedFd::from_raw_fd(fd) };
                    if (fd as usize) >= shared.fd_to_live.len() {
                        drop(owned);
                        continue;
                    }
                    let admitted = shared
                        .active_conns
                        .try_update(Ordering::Relaxed, Ordering::Relaxed, |cur| {
                            (cur < shared.cap).then_some(cur + 1)
                        })
                        .is_ok();
                    if !admitted {
                        drop(owned);
                        continue;
                    }
                    tune_accepted_socket(fd);
                    let Ok(tls) = ServerConnection::new(tls_cfg.clone()) else {
                        shared.active_conns.fetch_sub(1, Ordering::Relaxed);
                        drop(owned);
                        continue;
                    };
                    if epoll.add_read(fd, fd as u64 + 2).is_err() {
                        shared.active_conns.fetch_sub(1, Ordering::Relaxed);
                        drop(owned);
                        continue;
                    }
                    hs.insert(
                        fd,
                        HandshakeConn {
                            fd: owned,
                            tls,
                            http_buf: Vec::new(),
                            upgraded: false,
                            is_streamer: false,
                            event: None,
                            out_buf: Vec::new(),
                            out_off: 0,
                        },
                    );
                }
                continue;
            }
            if tok == 1 {
                shared.shard_wakes[shard_id].drain();
                woke = true;
                continue;
            }

            let fd = (tok - 2) as RawFd;
            let live_idx = shared.fd_to_live[fd as usize].load(Ordering::Relaxed);

            if live_idx != INVALID_IDX {
                let idx = live_idx as usize;
                let close = drive_live_fd(
                    shard_id,
                    idx,
                    &mut live,
                    &live_events,
                    sched_ev.as_deref(),
                    sched_round,
                    sched_text,
                    sched_start,
                    &mut round_cache,
                    &mut partials,
                    &mut rx_scratch,
                    &mut tx_scratch,
                    &mut key_cache,
                    &shared,
                    now,
                    boot,
                );
                if close {
                    close_live_conn(
                        epoll.raw_fd(),
                        idx,
                        &mut live,
                        &mut live_events,
                        &mut partials,
                        &mut streamer_fds,
                        &shared,
                    );
                }
            } else if hs.contains_key(&fd) {
                let outcome = drive_handshake_fd(fd, &mut hs, &shared, &mut rx_scratch);
                match outcome {
                    HsOutcome::Pending => {}
                    HsOutcome::Close => {
                        epoll_del(epoll.raw_fd(), fd);
                        hs.remove(&fd);
                        shared.active_conns.fetch_sub(1, Ordering::Relaxed);
                    }
                    HsOutcome::Promoted {
                        fd_raw,
                        conn,
                        event,
                        extra_plain,
                    } => {
                        let new_idx = live.len();
                        let is_streamer = conn.has_flag(FLAG_STREAMER);
                        live.push(conn);
                        if sched_ev.is_none() {
                            live_events.push(Some(event));
                        }
                        shared.fd_to_live[fd_raw as usize].store(new_idx as u32, Ordering::Relaxed);
                        if is_streamer {
                            streamer_fds.push(fd_raw);
                        }
                        // Process any pipelined WebSocket bytes that arrived inside the TLS handshake flight.
                        if !extra_plain.is_empty() {
                            let mut sink = TxSink::Direct;
                            let close = process_ws_plaintext(
                                shard_id,
                                new_idx,
                                &mut live,
                                &live_events,
                                sched_ev.as_deref(),
                                sched_round,
                                sched_text,
                                sched_start,
                                &mut round_cache,
                                &extra_plain,
                                &mut tx_scratch,
                                &mut key_cache,
                                &mut sink,
                                &shared,
                                now,
                                boot,
                            );
                            if close {
                                close_live_conn(
                                    epoll.raw_fd(),
                                    new_idx,
                                    &mut live,
                                    &mut live_events,
                                    &mut partials,
                                    &mut streamer_fds,
                                    &shared,
                                );
                            }
                        }
                    }
                }
            }
        }

        if woke && sched_ev.is_none() && !live.is_empty() {
            let mut sink = TxSink::Direct;
            push_wss_live_rounds(
                &mut live,
                &live_events,
                &mut round_cache,
                &mut tx_scratch,
                &mut key_cache,
                &mut sink,
                now,
            );
        }

        // Periodic 10 ms maintenance (snapshot publish, streamer 10 Hz telemetry, deadlines, malloc_trim).
        if now.duration_since(last_tick) >= Duration::from_millis(10) {
            last_tick = now;
            tick_seq = tick_seq.wrapping_add(1);
            let now_ms = now.saturating_duration_since(boot).as_millis() as u64;

            if shard_id == 0 {
                if let Some(ref ev) = sched_ev {
                    ev.refresh_snapshot(now_ms, sched_text.len(), false);
                }
            }
            if let Some(ref ev) = sched_ev {
                if sched_round == 0 {
                    let (r, t, s, _, _) = ev.round_snapshot();
                    sched_round = r;
                    sched_text = t;
                    sched_start = s;
                }
            }

            // Streamer 10 Hz crowd wave telemetry.
            if !streamer_fds.is_empty() && tick_seq % 10 == 0 {
                let mut sink = TxSink::Direct;
                for &sfd in &streamer_fds {
                    let lidx = shared.fd_to_live[sfd as usize].load(Ordering::Relaxed);
                    if lidx == INVALID_IDX {
                        continue;
                    }
                    let idx = lidx as usize;
                    let ev_ref = sched_ev
                        .as_deref()
                        .or_else(|| live_events.get(idx).and_then(|o| o.as_deref()));
                    if let Some(ev) = ev_ref {
                        if live[idx].version() >= STREAM_PVP {
                            ev.refresh_snapshot(now_ms, ev.text().len(), false);
                            let ended = live[idx].ended();
                            let telem = ev.build_streamer_telemetry(ended);
                            let _ = write_wss_binary(
                                &mut live[idx],
                                &telem,
                                &mut tx_scratch,
                                &mut key_cache,
                                &mut sink,
                            );
                        }
                    }
                }
            }

            // Live stream multi-round push (if any live stream started a new round).
            if sched_ev.is_none() && !live.is_empty() {
                let mut sink = TxSink::Direct;
                push_wss_live_rounds(
                    &mut live,
                    &live_events,
                    &mut round_cache,
                    &mut tx_scratch,
                    &mut key_cache,
                    &mut sink,
                    now,
                );
            }

            // Check round expiration in staggered groups (1/80th per 10 ms).
            if let Some(ev) = sched_ev.as_deref() {
                if let Some(st) = sched_start {
                    if st.elapsed() >= ev.round_duration() && !live.is_empty() {
                        let mut sink = TxSink::Direct;
                        let group = (tick_seq as usize) % IDLE_GROUPS;
                        let mut idx = group;
                        while idx < live.len() {
                            if !live[idx].ended() && live[idx].version() >= STREAM_EVENT {
                                live[idx].set_ended(true);
                                let snap = encode_wss_snapshot(
                                    &live[idx],
                                    ev,
                                    sched_round,
                                    sched_text,
                                    sched_start,
                                    true,
                                    now,
                                    false,
                                );
                                let _ = write_wss_binary(
                                    &mut live[idx],
                                    &snap,
                                    &mut tx_scratch,
                                    &mut key_cache,
                                    &mut sink,
                                );
                            }
                            idx += IDLE_GROUPS;
                        }
                    }
                }
            } else if !live.is_empty() {
                let mut sink = TxSink::Direct;
                let group = (tick_seq as usize) % IDLE_GROUPS;
                let mut idx = group;
                while idx < live.len() {
                    if !live[idx].ended() && live[idx].version() >= STREAM_EVENT {
                        if let Some(ev) = live_events.get(idx).and_then(|o| o.as_deref()) {
                            let (r, t, st_opt, _) = cached_round_meta(ev, &mut round_cache);
                            if let Some(st) = st_opt {
                                if st.elapsed() >= ev.round_duration() {
                                    live[idx].set_ended(true);
                                    let snap = encode_wss_snapshot(
                                        &live[idx],
                                        ev,
                                        r,
                                        t,
                                        Some(st),
                                        true,
                                        now,
                                        false,
                                    );
                                    let _ = write_wss_binary(
                                        &mut live[idx],
                                        &snap,
                                        &mut tx_scratch,
                                        &mut key_cache,
                                        &mut sink,
                                    );
                                }
                            }
                        }
                    }
                    idx += IDLE_GROUPS;
                }
            }

            // Trim glibc arenas once per second when handshake backlog is empty so VmRSS stays minimal.
            if shard_id == 0
                && hs.is_empty()
                && now.duration_since(last_trim) >= Duration::from_secs(1)
            {
                last_trim = now;
                unsafe {
                    libc::malloc_trim(0);
                }
            }
        }
    }

    shared.key_cache_hits.fetch_add(key_cache.hits, Ordering::Relaxed);
    shared.key_cache_misses.fetch_add(key_cache.misses, Ordering::Relaxed);

    // Close all FDs cleanly on shutdown.
    for c in live.drain(..) {
        shared.fd_to_live[c.fd as usize].store(INVALID_IDX, Ordering::Relaxed);
        unsafe {
            libc::close(c.fd);
        }
    }
    hs.clear();
    Ok(())
}

impl Epoll {
    pub fn raw_fd(&self) -> RawFd {
        // Use small helper on net::Epoll? Added cleanly via AsRawFd below.
        self.as_raw_fd()
    }
}

fn close_live_conn(
    ep_fd: RawFd,
    idx: usize,
    live: &mut Vec<LiveConn>,
    live_events: &mut Vec<Option<Arc<Event>>>,
    partials: &mut FxHashMap<i32, Vec<u8>>,
    streamer_fds: &mut Vec<i32>,
    shared: &WssShared,
) {
    let fd = live[idx].fd;
    let was_streamer = live[idx].has_flag(FLAG_STREAMER);
    let had_partial = live[idx].has_flag(FLAG_PARTIAL);
    epoll_del(ep_fd, fd);
    shared.fd_to_live[fd as usize].store(INVALID_IDX, Ordering::Relaxed);
    unsafe {
        libc::close(fd);
    }
    if had_partial {
        partials.remove(&fd);
    }
    if was_streamer {
        streamer_fds.retain(|&s| s != fd);
    }
    live.swap_remove(idx);
    if !live_events.is_empty() {
        live_events.swap_remove(idx);
    }
    if idx < live.len() {
        let moved_fd = live[idx].fd;
        shared.fd_to_live[moved_fd as usize].store(idx as u32, Ordering::Relaxed);
    }
    shared.active_conns.fetch_sub(1, Ordering::Relaxed);
}

enum HsOutcome {
    Pending,
    Close,
    Promoted {
        fd_raw: RawFd,
        conn: LiveConn,
        event: Arc<Event>,
        extra_plain: Vec<u8>,
    },
}

fn drive_handshake_fd(
    fd: RawFd,
    hs_map: &mut FxHashMap<i32, HandshakeConn>,
    shared: &WssShared,
    rx_scratch: &mut [u8],
) -> HsOutcome {
    let Some(h) = hs_map.get_mut(&fd) else {
        return HsOutcome::Close;
    };

    // 1. Read incoming ciphertext from TCP socket into rustls.
    let mut eof = false;
    loop {
        let n = unsafe {
            libc::recv(
                fd,
                rx_scratch.as_mut_ptr() as *mut libc::c_void,
                rx_scratch.len(),
                libc::MSG_DONTWAIT,
            )
        };
        if n > 0 {
            let mut slice = &rx_scratch[..n as usize];
            while !slice.is_empty() {
                match h.tls.read_tls(&mut slice) {
                    Ok(0) => break,
                    Ok(_) => {
                        if h.tls.process_new_packets().is_err() {
                            return HsOutcome::Close;
                        }
                    }
                    Err(_) => return HsOutcome::Close,
                }
            }
        } else if n == 0 {
            eof = true;
            break;
        } else {
            let err = io::Error::last_os_error();
            if err.kind() == io::ErrorKind::WouldBlock {
                break;
            }
            if err.kind() == io::ErrorKind::Interrupted {
                continue;
            }
            return HsOutcome::Close;
        }
    }

    // 2. Drain any decrypted HTTP Upgrade bytes once handshake finishes.
    if !h.tls.is_handshaking() && !h.upgraded {
        let mut pbuf = [0u8; 2048];
        loop {
            match h.tls.reader().read(&mut pbuf) {
                Ok(0) => break,
                Ok(k) => {
                    h.http_buf.extend_from_slice(&pbuf[..k]);
                    if h.http_buf.len() > 4096 {
                        return HsOutcome::Close;
                    }
                }
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => break,
                Err(_) => return HsOutcome::Close,
            }
        }
        if let Some(hdr_end) = find_http_end(&h.http_buf) {
            let Ok(req_str) = std::str::from_utf8(&h.http_buf[..hdr_end]) else {
                return HsOutcome::Close;
            };
            let Some((path, origin, ws_key)) = parse_ws_upgrade(req_str) else {
                return HsOutcome::Close;
            };
            let origin_ok = origin.is_empty()
                || matches!(
                    origin,
                    "https://www.alexpruteanu.cloud"
                        | "https://kayber.vercel.app"
                        | "https://www.kayker.alexpruteanu.cloud"
                )
                || (shared.local
                    && matches!(
                        origin,
                        "http://localhost:8080"
                            | "http://127.0.0.1:8080"
                            | "http://localhost:18793"
                    ));
            if !origin_ok {
                return HsOutcome::Close;
            }
            let (base_path, query) = path.trim_start_matches('/').split_once('?').unwrap_or((path.trim_start_matches('/'), ""));
            let resolved = if let Some(ref ev) = shared.scheduled_event {
                if base_path == ev.path {
                    let is_streamer = query.strip_prefix("host=").is_some_and(|k| {
                        ev.host_key
                            .as_deref()
                            .map_or(shared.local, |exp| k == exp)
                    });
                    Some((ev.clone(), is_streamer))
                } else {
                    None
                }
            } else if base_path == "stream/host" {
                let auth_ok = shared
                    .stream_key
                    .as_deref()
                    .map_or(shared.local, |exp| query.strip_prefix("key=") == Some(exp));
                if auth_ok {
                    let mut raw = [0u8; 8];
                    rand::Rng::fill_bytes(&mut rand::rng(), &mut raw);
                    let id: String = raw.iter().map(|b| format!("{b:02x}")).collect();
                    Event::live_stream(id.clone(), shared.cap, shared.num_shards, shared.stream_key.clone())
                        .ok()
                        .map(|ev| {
                            shared.live_streams.lock().unwrap().insert(id, ev.clone());
                            (ev, true)
                        })
                } else {
                    None
                }
            } else if let Some(sid) = base_path.strip_prefix("stream/") {
                shared
                    .live_streams
                    .lock()
                    .unwrap()
                    .get(sid)
                    .filter(|ev| !ev.is_tetris)
                    .cloned()
                    .map(|ev| (ev, false))
            } else if base_path == "tetris/host" {
                let auth_ok = shared
                    .stream_key
                    .as_deref()
                    .map_or(shared.local, |exp| query.strip_prefix("key=") == Some(exp));
                if auth_ok {
                    let mut raw = [0u8; 8];
                    rand::Rng::fill_bytes(&mut rand::rng(), &mut raw);
                    let id: String = raw.iter().map(|b| format!("{b:02x}")).collect();
                    Event::live_tetris(
                        id.clone(),
                        shared.cap,
                        shared.num_shards,
                        shared.stream_key.clone(),
                    )
                    .ok()
                    .map(|ev| {
                        shared
                            .live_streams
                            .lock()
                            .unwrap()
                            .insert(format!("tetris/{id}"), ev.clone());
                        (ev, true)
                    })
                } else {
                    None
                }
            } else if let Some(tid) = base_path.strip_prefix("tetris/") {
                if tid.len() == 16 && tid.bytes().all(|c| c.is_ascii_hexdigit()) {
                    let streams = shared.live_streams.lock().unwrap();
                    streams
                        .get(base_path)
                        .or_else(|| streams.get(tid))
                        .filter(|ev| ev.is_tetris)
                        .cloned()
                        .map(|ev| (ev, false))
                } else {
                    None
                }
            } else {
                None
            };

            let Some((ev, is_streamer)) = resolved else {
                let _ = h.tls.writer().write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n");
                let _ = flush_hs_tls(fd, h);
                return HsOutcome::Close;
            };

            let accept = ws_accept_key(ws_key);
            let resp = format!(
                "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {accept}\r\n\r\n"
            );
            if h.tls.writer().write_all(resp.as_bytes()).is_err() {
                return HsOutcome::Close;
            }
            h.http_buf.drain(..hdr_end + 4);
            h.upgraded = true;
            h.is_streamer = is_streamer;
            h.event = Some(ev);
        }
    }

    // 3. Flush any pending rustls ciphertext (ServerHello/Finished or 101 Switching Protocols).
    let flushed = match flush_hs_tls(fd, h) {
        Ok(done) => done,
        Err(_) => return HsOutcome::Close,
    };

    if eof && !h.upgraded {
        return HsOutcome::Close;
    }

    // 4. Promote to 104-byte LiveConn and DROP rustls::ServerConnection completely!
    if h.upgraded && flushed && !h.tls.is_handshaking() && !h.tls.wants_write() {
        let mut h = hs_map.remove(&fd).unwrap();
        let ev = h.event.take().unwrap();
        let mut extra_plain = h.http_buf;
        let mut pbuf = [0u8; 512];
        while let Ok(k) = h.tls.reader().read(&mut pbuf) {
            if k == 0 {
                break;
            }
            extra_plain.extend_from_slice(&pbuf[..k]);
        }
        let Ok(secrets) = h.tls.dangerous_extract_secrets() else {
            return HsOutcome::Close;
        };
        let (tx_seq, tx_key, tx_iv) = match secrets.tx {
            (seq, ConnectionTrafficSecrets::Aes128Gcm { key, iv }) => {
                let mut k = [0u8; 16];
                k.copy_from_slice(key.as_ref());
                let mut v = [0u8; 12];
                v.copy_from_slice(iv.as_ref());
                (seq, k, v)
            }
            _ => return HsOutcome::Close,
        };
        let (rx_seq, rx_key, rx_iv) = match secrets.rx {
            (seq, ConnectionTrafficSecrets::Aes128Gcm { key, iv }) => {
                let mut k = [0u8; 16];
                k.copy_from_slice(key.as_ref());
                let mut v = [0u8; 12];
                v.copy_from_slice(iv.as_ref());
                (seq, k, v)
            }
            _ => return HsOutcome::Close,
        };
        if tx_seq >= MAX_TLS_SEQ_U32 as u64 || rx_seq >= MAX_TLS_SEQ_U32 as u64 {
            return HsOutcome::Close;
        }
        let fd_raw = std::os::fd::IntoRawFd::into_raw_fd(h.fd);
        let round_gen = ev.round_gen.load(Ordering::Acquire);
        let conn = LiveConn::new(
            fd_raw,
            tx_seq as u32,
            rx_seq as u32,
            tx_key,
            rx_key,
            tx_iv,
            rx_iv,
            round_gen,
            h.is_streamer,
        );
        return HsOutcome::Promoted {
            fd_raw,
            conn,
            event: ev,
            extra_plain,
        };
    }

    HsOutcome::Pending
}

fn flush_hs_tls(fd: RawFd, h: &mut HandshakeConn) -> Result<bool> {
    while h.tls.wants_write() {
        h.tls.write_tls(&mut h.out_buf)?;
    }
    while h.out_off < h.out_buf.len() {
        let rc = unsafe {
            libc::send(
                fd,
                h.out_buf[h.out_off..].as_ptr() as *const libc::c_void,
                h.out_buf.len() - h.out_off,
                libc::MSG_NOSIGNAL | libc::MSG_DONTWAIT,
            )
        };
        if rc > 0 {
            h.out_off += rc as usize;
        } else {
            let err = io::Error::last_os_error();
            if err.kind() == io::ErrorKind::WouldBlock {
                return Ok(false);
            }
            if err.kind() == io::ErrorKind::Interrupted {
                continue;
            }
            bail!("hs write error: {err}");
        }
    }
    h.out_buf.clear();
    h.out_off = 0;
    Ok(true)
}

fn find_http_end(buf: &[u8]) -> Option<usize> {
    buf.windows(4).position(|w| w == b"\r\n\r\n")
}

fn parse_ws_upgrade(req: &str) -> Option<(&str, &str, &str)> {
    let mut lines = req.split("\r\n");
    let first = lines.next()?;
    let mut parts = first.split_whitespace();
    if parts.next()? != "GET" {
        return None;
    }
    let path = parts.next()?;
    let mut origin = "";
    let mut ws_key = None;
    for line in lines {
        if let Some((k, v)) = line.split_once(':') {
            if k.eq_ignore_ascii_case("origin") {
                origin = v.trim();
            } else if k.eq_ignore_ascii_case("sec-websocket-key") {
                ws_key = Some(v.trim());
            }
        }
    }
    Some((path, origin, ws_key?))
}

#[allow(clippy::too_many_arguments)]
fn drive_live_fd(
    shard_id: usize,
    idx: usize,
    live: &mut [LiveConn],
    live_events: &[Option<Arc<Event>>],
    sched_ev: Option<&Event>,
    sched_round: u8,
    sched_text: &'static str,
    sched_start: Option<Instant>,
    round_cache: &mut RoundMetaCache,
    partials: &mut FxHashMap<i32, Vec<u8>>,
    rx_scratch: &mut [u8],
    tx_scratch: &mut [u8],
    key_cache: &mut KeyCache,
    shared: &WssShared,
    now: Instant,
    boot: Instant,
) -> bool {
    let fd = live[idx].fd;
    let had_partial = live[idx].has_flag(FLAG_PARTIAL);
    let mut offset = 0usize;
    let mut heap_buf: Option<Vec<u8>> = if had_partial {
        partials.remove(&fd)
    } else {
        None
    };

    let mut eof = false;
    loop {
        let dst = if let Some(ref mut hb) = heap_buf {
            let old_len = hb.len();
            if old_len >= MAX_TLS_RECORD + 64 {
                return true;
            }
            hb.resize(old_len + 1024, 0);
            let n = unsafe {
                libc::recv(
                    fd,
                    hb[old_len..].as_mut_ptr() as *mut libc::c_void,
                    1024,
                    libc::MSG_DONTWAIT,
                )
            };
            if n > 0 {
                hb.truncate(old_len + n as usize);
                continue;
            }
            hb.truncate(old_len);
            if n == 0 {
                eof = true;
            } else {
                let err = io::Error::last_os_error();
                if err.kind() == io::ErrorKind::Interrupted {
                    continue;
                }
                if err.kind() != io::ErrorKind::WouldBlock {
                    return true;
                }
            }
            break;
        } else {
            &mut rx_scratch[offset..]
        };

        if dst.is_empty() {
            let mut hb = Vec::with_capacity(offset + 2048);
            hb.extend_from_slice(&rx_scratch[..offset]);
            heap_buf = Some(hb);
            continue;
        }
        let n = unsafe {
            libc::recv(
                fd,
                dst.as_mut_ptr() as *mut libc::c_void,
                dst.len(),
                libc::MSG_DONTWAIT,
            )
        };
        if n > 0 {
            offset += n as usize;
        } else if n == 0 {
            eof = true;
            break;
        } else {
            let err = io::Error::last_os_error();
            if err.kind() == io::ErrorKind::WouldBlock {
                break;
            }
            if err.kind() == io::ErrorKind::Interrupted {
                continue;
            }
            return true;
        }
    }

    let data: &mut [u8] = if let Some(ref mut hb) = heap_buf {
        hb.as_mut_slice()
    } else {
        &mut rx_scratch[..offset]
    };

    let mut sink = TxSink::Direct;
    process_live_ciphertext(
        shard_id,
        idx,
        fd,
        data,
        eof,
        live,
        live_events,
        sched_ev,
        sched_round,
        sched_text,
        sched_start,
        round_cache,
        partials,
        tx_scratch,
        key_cache,
        &mut sink,
        shared,
        now,
        boot,
    )
}

#[allow(clippy::too_many_arguments)]
fn process_live_ciphertext(
    shard_id: usize,
    idx: usize,
    fd: RawFd,
    data: &mut [u8],
    eof: bool,
    live: &mut [LiveConn],
    live_events: &[Option<Arc<Event>>],
    sched_ev: Option<&Event>,
    sched_round: u8,
    sched_text: &'static str,
    sched_start: Option<Instant>,
    round_cache: &mut RoundMetaCache,
    partials: &mut FxHashMap<i32, Vec<u8>>,
    tx_scratch: &mut [u8],
    key_cache: &mut KeyCache,
    tx_sink: &mut TxSink<'_>,
    shared: &WssShared,
    now: Instant,
    boot: Instant,
) -> bool {
    let mut pos = 0usize;
    let mut should_close = false;
    while data.len() - pos >= 5 {
        let rec_type = data[pos];
        let rec_len = ((data[pos + 3] as usize) << 8) | (data[pos + 4] as usize);
        if rec_len > MAX_TLS_RECORD + 256 || (rec_type != 0x17 && rec_type != 0x14) {
            should_close = true;
            break;
        }
        if data.len() - pos < 5 + rec_len {
            break;
        }
        if rec_type == 0x14 {
            // Ignore TLS 1.3 middlebox compatibility ChangeCipherSpec.
            pos += 5 + rec_len;
            continue;
        }
        let rec_slice = &mut data[pos..pos + 5 + rec_len];
        let Ok((ctype, plen)) = tls13_decrypt_record_u32(
            &live[idx].rx_key,
            &live[idx].rx_iv,
            &mut live[idx].rx_seq,
            rec_slice,
            key_cache,
        ) else {
            should_close = true;
            break;
        };
        pos += 5 + rec_len;

        match ctype {
            0x17 => {
                // Application data -> RFC 6455 WebSocket frames!
                let plain = &rec_slice[5..5 + plen];
                if process_ws_plaintext(
                    shard_id,
                    idx,
                    live,
                    live_events,
                    sched_ev,
                    sched_round,
                    sched_text,
                    sched_start,
                    round_cache,
                    plain,
                    tx_scratch,
                    key_cache,
                    tx_sink,
                    shared,
                    now,
                    boot,
                ) {
                    should_close = true;
                    break;
                }
            }
            0x15 => {
                // TLS Alert (close_notify etc.)
                should_close = true;
                break;
            }
            0x16 => {
                // Ignore post-handshake handshake record (e.g. KeyUpdate not expected here)
            }
            _ => {
                should_close = true;
                break;
            }
        }
    }

    if should_close || eof {
        return true;
    }

    let rem = data.len() - pos;
    if rem > 0 {
        let mut leftover = Vec::with_capacity(rem);
        leftover.extend_from_slice(&data[pos..]);
        partials.insert(fd, leftover);
        live[idx].set_flag(FLAG_PARTIAL);
    } else {
        live[idx].clear_flag(FLAG_PARTIAL);
    }
    false
}

#[allow(clippy::too_many_arguments)]
fn process_ws_plaintext(
    shard_id: usize,
    idx: usize,
    live: &mut [LiveConn],
    live_events: &[Option<Arc<Event>>],
    sched_ev: Option<&Event>,
    sched_round: u8,
    sched_text: &'static str,
    sched_start: Option<Instant>,
    round_cache: &mut RoundMetaCache,
    plain: &[u8],
    tx_scratch: &mut [u8],
    key_cache: &mut KeyCache,
    tx_sink: &mut TxSink<'_>,
    shared: &WssShared,
    now: Instant,
    boot: Instant,
) -> bool {
    let mut off = 0usize;
    let mut wake_all = false;
    while plain.len() - off >= 2 {
        let opcode = plain[off] & 0x0f;
        let masked = (plain[off + 1] & 0x80) != 0;
        let mut plen = (plain[off + 1] & 0x7f) as usize;
        let mut hdr = 2usize;
        if plen == 126 {
            if plain.len() - off < 4 {
                break;
            }
            plen = ((plain[off + 2] as usize) << 8) | (plain[off + 3] as usize);
            hdr = 4;
        } else if plen == 127 {
            return true;
        }
        let mask_off = hdr;
        if masked {
            hdr += 4;
        }
        if plain.len() - off < hdr + plen {
            break;
        }
        let mut payload_buf = [0u8; 128];
        if plen > payload_buf.len() {
            return true;
        }
        for i in 0..plen {
            let b = plain[off + hdr + i];
            payload_buf[i] = if masked {
                b ^ plain[off + mask_off + (i & 3)]
            } else {
                b
            };
        }
        off += hdr + plen;

        match opcode {
            0x08 => return true, // Close
            0x09 => {
                // Ping -> Pong
                let mut pong = [0u8; 68];
                pong[0] = 0x8a;
                pong[1] = plen as u8;
                pong[2..2 + plen].copy_from_slice(&payload_buf[..plen]);
                if let Ok(tlen) = tls13_encrypt_record_u32(
                    &live[idx].tx_key,
                    &live[idx].tx_iv,
                    &mut live[idx].tx_seq,
                    &pong[..2 + plen],
                    tx_scratch,
                    key_cache,
                ) {
                    let queued = if let TxSink::Uring { ring, fd_gen } = tx_sink {
                        let epoch = fd_gen[live[idx].fd as usize].load(Ordering::Relaxed);
                        ring.try_push_send(live[idx].fd, epoch, &tx_scratch[..tlen])
                    } else {
                        false
                    };
                    if !queued {
                        unsafe {
                            libc::send(
                                live[idx].fd,
                                tx_scratch.as_ptr() as *const libc::c_void,
                                tlen,
                                libc::MSG_NOSIGNAL | libc::MSG_DONTWAIT,
                            );
                        }
                    }
                }
            }
            0x0a => {} // Pong
            0x02 => {
                // Binary game payload!
                let ev = match sched_ev.or_else(|| live_events.get(idx).and_then(|o| o.as_deref())) {
                    Some(e) => e,
                    None => return true,
                };
                let mut payload = &payload_buf[..plen];
                let is_streamer = live[idx].has_flag(FLAG_STREAMER);
                if live[idx].version() == 0 {
                    if payload.is_empty() {
                        continue;
                    }
                    let (ver, pw): (u8, &[u8]) = if payload[0] == HELLO_AUTH {
                        if payload.len() < 19 {
                            return true;
                        }
                        let pw_len = payload[18] as usize;
                        if pw_len > MAX_PASSWORD_LEN || payload.len() < 19 + pw_len {
                            return true;
                        }
                        let ver = payload[1];
                        let pw = &payload[19..19 + pw_len];
                        payload = &payload[19 + pw_len..];
                        (ver, pw)
                    } else {
                        let ver = payload[0];
                        payload = &payload[1..];
                        (ver, &[][..])
                    };
                    if !matches!(ver, STREAM_EVENT | STREAM_PVP) {
                        return true;
                    }
                    let ip = peer_ip_of(live[idx].fd);
                    if let Err((code, reason)) = ev.check_join_password(is_streamer, ip, pw) {
                        let notice = encode_notice(code, reason);
                        let _ = write_wss_binary(&mut live[idx], &notice, tx_scratch, key_cache, tx_sink);
                        return true;
                    }
                    let slot = match ev.admit(is_streamer) {
                        Ok(s) => s,
                        Err(reason) => {
                            let msg = std::str::from_utf8(reason).unwrap_or("Room unavailable.");
                            let notice = encode_notice(NOTICE_ROOM_UNAVAILABLE, msg);
                            let _ = write_wss_binary(&mut live[idx], &notice, tx_scratch, key_cache, tx_sink);
                            return true;
                        }
                    };
                    live[idx].set_slot(slot as u32);
                    live[idx].set_version(ver);
                    let (r, t, s, ended, rgen) = if sched_ev.is_some() {
                        (sched_round, sched_text, sched_start, false, 1)
                    } else {
                        ev.round_snapshot()
                    };
                    live[idx].set_round_gen(rgen);
                    let init = encode_wss_snapshot(&live[idx], ev, r, t, s, ended, now, true);
                    if !write_wss_binary(&mut live[idx], &init, tx_scratch, key_cache, tx_sink) {
                        return true;
                    }
                    if payload.is_empty() {
                        continue;
                    }
                }
                if is_streamer
                    && ev.is_live_stream
                    && payload.first() == Some(&OP_STREAM_PASSWORD)
                {
                    if payload.len() < 2 {
                        return true;
                    }
                    let pw_len = payload[1] as usize;
                    if pw_len > MAX_PASSWORD_LEN || payload.len() != 2 + pw_len {
                        return true;
                    }
                    ev.set_password(&payload[2..2 + pw_len]);
                    let (r, t, s, ended, _) = ev.round_snapshot();
                    let snap = encode_wss_snapshot(&live[idx], ev, r, t, s, ended, now, false);
                    if !write_wss_binary(&mut live[idx], &snap, tx_scratch, key_cache, tx_sink) {
                        return true;
                    }
                    continue;
                }
                for &byte in payload {
                    if byte == OP_STREAM_START && is_streamer && ev.is_live_stream {
                        if ev.start_new_round().is_some() {
                            wake_all = true;
                        }
                        continue;
                    }

                    let sec = (now.saturating_duration_since(boot).as_secs() & 0xffff) as u16;
                    let limit = if shared.uncapped_bench { 128 } else { 16 };
                    if !live[idx].check_rate_limit(sec, limit) {
                        return true;
                    }

                    let (round, text, start_opt) = if sched_ev.is_some() {
                        (sched_round, sched_text, sched_start)
                    } else {
                        let (r, t, s, _) = cached_round_meta(ev, round_cache);
                        (r, t, s)
                    };
                    if live[idx].ended() || live[idx].finish() > 0 || round == 0 {
                        continue;
                    }
                    let Some(start) = start_opt else {
                        continue;
                    };
                    let Some(elapsed) = now.checked_duration_since(start) else {
                        continue;
                    };
                    if elapsed >= ev.round_duration() {
                        continue;
                    }
                    if ev.is_tetris {
                        if byte == OP_TETRIS_ATTACK {
                            if is_streamer {
                                ev.record_garbage_attack();
                            }
                            continue;
                        }
                        if byte == OP_TETRIS_TOPOUT {
                            let ms = (elapsed.as_millis() as u32).max(1);
                            live[idx].set_place(ev.record_finish(is_streamer, ms));
                            live[idx].set_finish(ms);
                            live[idx].set_ended(true);
                            let fin = encode_wss_snapshot(
                                &live[idx],
                                ev,
                                round,
                                text,
                                Some(start),
                                true,
                                now,
                                false,
                            );
                            if !write_wss_binary(&mut live[idx], &fin, tx_scratch, key_cache, tx_sink) {
                                return true;
                            }
                            continue;
                        }
                        if byte > TETRIS_MAX_POS {
                            continue;
                        }
                    } else if byte as usize > text.len()
                        || (!shared.uncapped_bench && byte as u128 > 2 + elapsed.as_millis() / 30)
                    {
                        continue;
                    }

                    let now_ms = now.saturating_duration_since(boot).as_millis() as u64;
                    let ms = elapsed.as_millis() as u32;
                    let old_pos = live[idx].pos();
                    live[idx].set_pos(byte);
                    ev.record_progress(
                        shard_id,
                        live[idx].slot() as usize,
                        old_pos,
                        byte,
                        is_streamer,
                        now_ms,
                        text.len(),
                    );

                    if !ev.is_tetris && byte as usize == text.len() {
                        let fin_ms = ms.max(1);
                        live[idx].set_place(ev.record_finish(is_streamer, fin_ms));
                        live[idx].set_finish(fin_ms);
                        live[idx].set_ended(true);
                        let fin = encode_wss_snapshot(
                            &live[idx],
                            ev,
                            round,
                            text,
                            Some(start),
                            true,
                            now,
                            false,
                        );
                        if !write_wss_binary(&mut live[idx], &fin, tx_scratch, key_cache, tx_sink) {
                            return true;
                        }
                    } else {
                        let next_serial = live[idx].serial().wrapping_add(1) & 0x3FFF;
                        live[idx].set_serial(next_serial);
                        if live[idx].version() == STREAM_PVP {
                            let (frame, _) = ev.build_v4_reply(byte, next_serial, false);
                            if !write_wss_binary(&mut live[idx], &frame, tx_scratch, key_cache, tx_sink) {
                                return true;
                            }
                        } else {
                            let (frame, _) = ev.build_v3_reply(byte, next_serial);
                            if !write_wss_binary(&mut live[idx], &frame, tx_scratch, key_cache, tx_sink) {
                                return true;
                            }
                        }
                    }
                }
            }
            _ => {}
        }
    }
    if wake_all {
        shared.wake_all();
    }
    false
}

fn peer_ip_of(fd: RawFd) -> Option<IpAddr> {
    let mut storage: libc::sockaddr_storage = unsafe { std::mem::zeroed() };
    let mut len = std::mem::size_of::<libc::sockaddr_storage>() as libc::socklen_t;
    let rc = unsafe {
        libc::getpeername(
            fd,
            &mut storage as *mut _ as *mut libc::sockaddr,
            &mut len,
        )
    };
    if rc != 0 {
        return None;
    }
    match storage.ss_family as i32 {
        libc::AF_INET => {
            let sa = unsafe { &*(&storage as *const _ as *const libc::sockaddr_in) };
            Some(IpAddr::V4(Ipv4Addr::from(u32::from_be(sa.sin_addr.s_addr))))
        }
        libc::AF_INET6 => {
            let sa = unsafe { &*(&storage as *const _ as *const libc::sockaddr_in6) };
            Some(IpAddr::V6(Ipv6Addr::from(sa.sin6_addr.s6_addr)))
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{default_shards, event::MAX};
    use rustls::{
        ClientConfig, ClientConnection, DigitallySignedStruct, SignatureScheme,
        client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier},
        crypto::verify_tls13_signature,
    };
    use rustls_pki_types::{CertificateDer, ServerName, UnixTime};
    use std::{
        cmp::Reverse,
        collections::BinaryHeap,
        env,
        net::{Ipv4Addr, SocketAddrV4},
        time::{SystemTime, UNIX_EPOCH},
    };

    #[test]
    fn live_conn_fits_in_80_bytes() {
        let sz = std::mem::size_of::<LiveConn>();
        eprintln!(
            "size_of::<WssLiveConn>() = {sz} bytes (100k = {:.2} MiB)",
            (sz * 100_000) as f64 / (1024.0 * 1024.0)
        );
        assert_eq!(sz, 80);
        // Verify bit-packed accessors preserve full 100k ranges without aliasing.
        let mut c = LiveConn::new(42, 7, 9, [1; 16], [2; 16], [3; 12], [4; 12], 300, true);
        c.set_slot(99_999);
        c.set_serial(16_383);
        c.set_place(100_000);
        c.set_version(STREAM_PVP);
        c.set_pos(250);
        assert_eq!(c.slot(), 99_999);
        assert_eq!(c.serial(), 16_383);
        assert_eq!(c.place(), 100_000);
        assert_eq!(c.round_gen8(), (300 & 0xFF) as u8);
        assert_eq!(c.version(), STREAM_PVP);
        assert_eq!(c.pos(), 250);
        assert!(c.has_flag(FLAG_STREAMER));
        assert!(!c.ended());
        assert_eq!(c.finish(), 0);
        assert!(c.check_rate_limit(1234, 16));
        c.set_finish(299_999);
        c.set_ended(true);
        assert_eq!(c.finish(), 299_999);
        assert_eq!(c.pos(), 250);
        assert!(c.ended());
        c.reset_round(301);
        assert_eq!(c.round_gen8(), (301 & 0xFF) as u8);
        assert_eq!(c.finish(), 0);
        assert_eq!(c.pos(), 0);
        assert_eq!(c.place(), 0);
        assert!(!c.ended());
    }

    #[derive(Debug)]
    struct PinVerifier {
        pin: [u8; 32],
        provider: Arc<rustls::crypto::CryptoProvider>,
    }

    impl ServerCertVerifier for PinVerifier {
        fn verify_server_cert(
            &self,
            end_entity: &CertificateDer<'_>,
            _: &[CertificateDer<'_>],
            _: &ServerName<'_>,
            _: &[u8],
            _: UnixTime,
        ) -> Result<ServerCertVerified, rustls::Error> {
            if crate::tls::sha256_der(end_entity.as_ref()) == self.pin {
                Ok(ServerCertVerified::assertion())
            } else {
                Err(rustls::Error::InvalidCertificate(
                    rustls::CertificateError::UnknownIssuer,
                ))
            }
        }
        fn verify_tls12_signature(
            &self,
            _: &[u8],
            _: &CertificateDer<'_>,
            _: &DigitallySignedStruct,
        ) -> Result<HandshakeSignatureValid, rustls::Error> {
            Err(rustls::Error::PeerIncompatible(
                rustls::PeerIncompatible::Tls12NotOfferedOrEnabled,
            ))
        }
        fn verify_tls13_signature(
            &self,
            msg: &[u8],
            cert: &CertificateDer<'_>,
            dss: &DigitallySignedStruct,
        ) -> Result<HandshakeSignatureValid, rustls::Error> {
            verify_tls13_signature(msg, cert, dss, &self.provider.signature_verification_algorithms)
        }
        fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
            self.provider.signature_verification_algorithms.supported_schemes()
        }
    }

    fn kernel_slab_kib() -> Option<u64> {
        let txt = std::fs::read_to_string("/proc/meminfo").ok()?;
        for line in txt.lines() {
            if let Some(rest) = line.strip_prefix("SUnreclaim:") {
                return rest.split_whitespace().next()?.parse().ok();
            }
        }
        None
    }

    fn proc_rss_hwm() -> (u64, u64) {
        let txt = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
        let parse = |prefix: &str| -> u64 {
            txt.lines()
                .find_map(|l| l.strip_prefix(prefix))
                .and_then(|s| s.split_whitespace().next())
                .and_then(|n| n.parse().ok())
                .unwrap_or(0)
        };
        (parse("VmRSS:"), parse("VmHWM:"))
    }

    fn cpu_time() -> Option<f64> {
        let stat = std::fs::read_to_string("/proc/self/stat").ok()?;
        let mut fields = stat.rsplit_once(')')?.1.split_whitespace().skip(11);
        let user = fields.next()?.parse::<u64>().ok()?;
        let system = fields.next()?.parse::<u64>().ok()?;
        let hz = unsafe { libc::sysconf(libc::_SC_CLK_TCK) };
        (hz > 0).then_some((user + system) as f64 / hz as f64)
    }

    /// 100% REAL encrypted TLS 1.3 + WebSocket loopback test (up to 100,000 users in < 50 MiB server RSS!).
    #[test]
    #[ignore = "manual local WSS load test"]
    fn loopback_wss_audience() -> Result<()> {
        let n: usize = env::var("RACERS")
            .unwrap_or_else(|_| "5000".into())
            .parse()?;
        ensure!((1..=MAX).contains(&n));
        let updates: usize = env::var("RACE_UPDATES")
            .unwrap_or_else(|_| "10".into())
            .parse()?;
        let hz: usize = env::var("RACE_HZ")
            .unwrap_or_else(|_| "1".into())
            .parse()?;
        ensure!((1..=10).contains(&hz));
        let race_secs = updates.div_ceil(hz) as u64;
        let pvp = env::var("STREAMER_PVP").ok().as_deref() == Some("1");
        let shards = default_shards();
        let slab_before = kernel_slab_kib();

        let identity = CertIdentity::self_signed(&["127.0.0.1"])?;
        let pin = identity.sha256;
        let delay = env::var("RACE_DELAY")
            .ok()
            .and_then(|v| v.parse::<u64>().ok())
            .unwrap_or_else(|| 8 + (n as u64 / 4000).max(1) + if n >= 50_000 { 10 } else { 0 });
        let start_epoch = SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs() + delay;
        let event = Event::at(n, start_epoch, shards, None)?;
        let race_start = event.start_time().unwrap();

        let server = start_wss_server(
            "127.0.0.1:0",
            identity,
            true,
            n,
            shards,
            Some(event.clone()),
            None,
            Arc::new(std::sync::Mutex::new(FxHashMap::default())),
        )?;
        let port = server.addr.port();
        eprintln!(
            "WSS extracted-AEAD TLS 1.3 ({shards} shards, {} B/conn, io_engine={}): {n} racers, {updates} updates @ {hz} Hz ({} upd/s, delay={delay}s)",
            std::mem::size_of::<LiveConn>(),
            if want_io_uring() { "uring" } else { "epoll" },
            n * hz
        );

        let mut child = std::process::Command::new(std::env::current_exe()?)
            .args([
                "--ignored",
                "--exact",
                "wss::tests::wss_audience_clients",
                "--nocapture",
            ])
            .env("RACERS", n.to_string())
            .env("RACE_UPDATES", updates.to_string())
            .env("RACE_HZ", hz.to_string())
            .env("STREAMER_PVP", if pvp { "1" } else { "0" })
            .env("TEST_PORT", port.to_string())
            .env("TEST_PIN", serde_json::to_string(&pin)?)
            .env("TEST_START", start_epoch.to_string())
            .spawn()?;

        let now = Instant::now();
        if race_start > now {
            thread::sleep(race_start - now);
        }
        let cpu0 = cpu_time();
        let end_race = race_start + Duration::from_secs(race_secs);
        if end_race > Instant::now() {
            thread::sleep(end_race - Instant::now());
        }
        let simultaneous = server.shared.active_connections();
        let admitted = event.joined.load(Ordering::Relaxed) as usize;
        let (rss_kib, hwm_kib) = proc_rss_hwm();
        let slab_during = kernel_slab_kib();
        if let (Some(b), Some(a)) = (cpu0, cpu_time()) {
            eprintln!(
                "WSS server CPU during {race_secs}s race ({} upd/s): {:.3} s ({:.2} cores)",
                n * hz,
                a - b,
                (a - b) / race_secs as f64
            );
        }

        let success = loop {
            if let Some(st) = child.try_wait()? {
                break st.success();
            }
            if race_start.elapsed() > Duration::from_secs(race_secs + 35) {
                let _ = child.kill();
                let _ = child.wait();
                bail!("wss client timeout");
            }
            thread::sleep(Duration::from_millis(50));
        };
        let finished = event.finished.load(Ordering::Relaxed) as usize;
        let (rss_end, hwm_end) = proc_rss_hwm();
        let slab_delta_mib = match (slab_before, slab_during) {
            (Some(b), Some(d)) => format!("{:.1} MiB (server+client 2x sockets)", d.saturating_sub(b) as f64 / 1024.0),
            _ => "n/a".into(),
        };
        let shared_ref = server.shared.clone();
        server.stop();
        let used_uring = shared_ref.io_engine_uring.load(Ordering::Relaxed);
        let enters = shared_ref.uring_enters.load(Ordering::Relaxed);
        let rx_cqes = shared_ref.uring_rx_cqes.load(Ordering::Relaxed);
        let tx_sqes = shared_ref.uring_tx_sqes.load(Ordering::Relaxed);
        let tx_fb = shared_ref.uring_tx_fallbacks.load(Ordering::Relaxed);
        let enobufs = shared_ref.uring_enobufs.load(Ordering::Relaxed);
        let kc_hits = shared_ref.key_cache_hits.load(Ordering::Relaxed);
        let kc_misses = shared_ref.key_cache_misses.load(Ordering::Relaxed);
        eprintln!(
            "WSS requested={n} admitted={admitted} active={simultaneous} finished={finished} | server VmRSS={:.2} MiB VmHWM={:.2} MiB (at_end RSS={:.2} MiB HWM={:.2} MiB) | kernel SUnreclaim delta={slab_delta_mib}",
            rss_kib as f64 / 1024.0,
            hwm_kib as f64 / 1024.0,
            rss_end as f64 / 1024.0,
            hwm_end as f64 / 1024.0,
        );
        if used_uring {
            let ops = rx_cqes + tx_sqes;
            let ops_per_enter = if enters > 0 { ops as f64 / enters as f64 } else { 0.0 };
            eprintln!(
                "io_uring stats: enter_syscalls={enters} rx_cqes={rx_cqes} tx_sqes={tx_sqes} tx_fallbacks={tx_fb} enobufs={enobufs} ({ops_per_enter:.1} I/O ops per io_uring_enter)"
            );
        }
        if kc_hits + kc_misses > 0 {
            let rate = 100.0 * kc_hits as f64 / (kc_hits + kc_misses) as f64;
            eprintln!("KeyCache stats: hits={kc_hits} misses={kc_misses} hit_rate={rate:.1}%");
        }
        ensure!(success && admitted == n && simultaneous == n && finished == n);
        Ok(())
    }

    struct WssSimClient {
        fd: i32,
        global_idx: usize,
        tx_seq: u64,
        rx_seq: u64,
        tx_key: [u8; 16],
        rx_key: [u8; 16],
        tx_iv: [u8; 12],
        rx_iv: [u8; 12],
        phase: u8, // 0=init, 1=racing, 2=await_finish, 3=done
        finish_pos: u8,
        send_at: Instant,
        sent: usize,
        received: usize,
        prev_serial: u16,
        joined_at: Duration,
    }

    struct WssHsClient {
        fd: OwnedFd,
        global_idx: usize,
        is_streamer: bool,
        tls: ClientConnection,
        out_buf: Vec<u8>,
        out_off: usize,
        req_sent: bool,
        resp_buf: Vec<u8>,
    }

    #[test]
    #[ignore = "spawned by loopback_wss_audience"]
    fn wss_audience_clients() -> Result<()> {
        let n: usize = env::var("RACERS")?.parse()?;
        let updates: usize = env::var("RACE_UPDATES")?.parse()?;
        let hz: usize = env::var("RACE_HZ")
            .unwrap_or_else(|_| "1".into())
            .parse()?;
        let pvp = env::var("STREAMER_PVP").ok().as_deref() == Some("1");
        let port: u16 = env::var("TEST_PORT")?.parse()?;
        let seconds: u64 = env::var("TEST_START")?.parse()?;
        let pin: [u8; 32] = serde_json::from_str(&env::var("TEST_PIN")?)?;
        raise_nofile((n as u64) + 16_384);

        let start = Instant::now()
            + (UNIX_EPOCH + Duration::from_secs(seconds)).duration_since(SystemTime::now())?;
        let mut provider = rustls::crypto::aws_lc_rs::default_provider();
        provider.cipher_suites = vec![rustls::crypto::aws_lc_rs::cipher_suite::TLS13_AES_128_GCM_SHA256];
        provider.kx_groups = vec![rustls::crypto::aws_lc_rs::kx_group::X25519];
        let provider = Arc::new(provider);
        let verifier = Arc::new(PinVerifier {
            pin,
            provider: provider.clone(),
        });
        let mut cfg = ClientConfig::builder_with_provider(provider)
            .with_protocol_versions(&[&rustls::version::TLS13])?
            .dangerous()
            .with_custom_certificate_verifier(verifier)
            .with_no_client_auth();
        cfg.enable_secret_extraction = true;
        let tls_cfg = Arc::new(cfg);

        let num_workers = n.min(8).max(1);
        let began = Instant::now();
        let mut handles = Vec::with_capacity(num_workers);
        for wid in 0..num_workers {
            let count = n / num_workers + usize::from(wid < n % num_workers);
            let offset = (n / num_workers) * wid + wid.min(n % num_workers);
            let tls_cfg = tls_cfg.clone();
            handles.push(thread::Builder::new().name(format!("wcli-{wid}")).spawn(move || {
                run_wss_client_worker(wid, offset, count, port, seconds, tls_cfg, began, start, updates, hz, pvp)
            })?);
        }

        let mut places = vec![false; n];
        let mut joins = Vec::with_capacity(n);
        let mut lats = Vec::new();
        let mut total_rx = 0usize;
        let mut failures = 0usize;
        let mut first_err = None;
        for h in handles {
            let (p, j, l, rx, f, err) = h.join().expect("wss client worker panicked")?;
            failures += f;
            if first_err.is_none() {
                first_err = err;
            }
            total_rx += rx;
            joins.extend(j);
            lats.extend(l);
            for pl in p {
                assert!((1..=n).contains(&pl) && !places[pl - 1]);
                places[pl - 1] = true;
            }
        }
        if let Some(e) = first_err {
            eprintln!("first wss client error: {e}");
        }
        joins.sort_unstable();
        lats.sort_unstable();
        let mean_ms = if lats.is_empty() {
            0.0
        } else {
            lats.iter().map(|&x| x as f64).sum::<f64>() / (lats.len() as f64 * 1000.0)
        };
        let p50 = lats.get(lats.len() / 2).copied().unwrap_or(0) as f64 / 1000.0;
        let p95 = lats.get(lats.len() * 95 / 100).copied().unwrap_or(0) as f64 / 1000.0;
        let p99 = lats.get(lats.len() * 99 / 100).copied().unwrap_or(0) as f64 / 1000.0;
        let (crss, chwm) = proc_rss_hwm();
        eprintln!(
            "WSS echo latency: mean={mean_ms:.2} ms p50={p50:.2} ms p95={p95:.2} ms p99={p99:.2} ms"
        );
        eprintln!(
            "WSS requested={n} confirmed_finishes={} failures={failures} ordered_echoes={total_rx}/{} p95_join={:?} client RSS={:.2} MiB HWM={:.2} MiB",
            joins.len(),
            n * updates,
            joins.get(joins.len() * 95 / 100),
            crss as f64 / 1024.0,
            chwm as f64 / 1024.0,
        );
        ensure!(joins.len() == n && total_rx == n * updates && failures == 0);
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn run_wss_client_worker(
        wid: usize,
        offset: usize,
        count: usize,
        port: u16,
        seconds: u64,
        tls_cfg: Arc<ClientConfig>,
        began: Instant,
        start: Instant,
        updates: usize,
        hz: usize,
        pvp: bool,
    ) -> Result<(Vec<usize>, Vec<Duration>, Vec<u32>, usize, usize, Option<String>)> {
        let epoll = Epoll::new()?;
        let server_addr = SocketAddr::V4(SocketAddrV4::new(Ipv4Addr::LOCALHOST, port));
        let mut hs: FxHashMap<i32, WssHsClient> = FxHashMap::default();
        let mut live: Vec<WssSimClient> = Vec::with_capacity(count);
        let mut fd_map: FxHashMap<i32, usize> = FxHashMap::with_capacity_and_hasher(count, Default::default());
        let mut partials: FxHashMap<i32, Vec<u8>> = FxHashMap::default();
        let mut send_heap: BinaryHeap<Reverse<(Instant, usize)>> = BinaryHeap::with_capacity(count);

        let mut next_launch = 0usize;
        let max_in_flight = 64usize;
        let mut done = 0usize;
        let mut failures = 0usize;
        let mut first_err: Option<String> = None;
        let mut places = Vec::with_capacity(count);
        let mut joins = Vec::with_capacity(count);
        let mut lats = Vec::with_capacity(count * updates);
        let mut total_rx = 0usize;

        let step = Duration::from_millis((1000 / hz as u64).max(1));
        let race_secs = updates.div_ceil(hz) as u64;
        let finish_at = start + Duration::from_secs(race_secs + 2);
        let hard_deadline = start + Duration::from_secs(race_secs + 28);
        let version = if pvp { STREAM_PVP } else { STREAM_EVENT };
        let expected_echo_len = if pvp { 10usize } else { 8usize };

        let mut evs = [libc::epoll_event { events: 0, u64: 0 }; 256];
        let mut rx_buf = [0u8; 8192];
        let mut tx_buf = [0u8; 512];

        let send_client_ws_byte = |c: &mut WssSimClient, b: u8, tx: &mut [u8]| -> bool {
            // Masked 1-byte client binary WebSocket frame (RFC 6455).
            let ws = [0x82u8, 0x81, 0x12, 0x34, 0x56, 0x78, b ^ 0x12];
            let Ok(len) = tls13_encrypt_record(&c.tx_key, &c.tx_iv, &mut c.tx_seq, &ws, tx) else {
                return false;
            };
            let rc = unsafe {
                libc::send(c.fd, tx.as_ptr() as *const libc::c_void, len, libc::MSG_NOSIGNAL | libc::MSG_DONTWAIT)
            };
            rc == len as isize
        };

        while done + failures < count && Instant::now() < hard_deadline {
            // 1. Launch handshakes across distinct loopback IPs (127.0.1.<wid+1>, 127.0.2.<wid+1>, ...)
            // so we never exhaust the 28k ephemeral port range per IP.
            while next_launch < count && hs.len() < max_in_flight {
                let gidx = offset + next_launch;
                let ip_octet2 = 1 + ((next_launch / 15_000) as u8);
                let local_ip = Ipv4Addr::new(127, ip_octet2, (wid + 1) as u8, 1);
                next_launch += 1;

                let sock = Socket::new(Domain::IPV4, Type::STREAM, Some(Protocol::TCP))?;
                sock.set_nonblocking(true)?;
                let one: libc::c_int = 1;
                unsafe {
                    libc::setsockopt(
                        sock.as_raw_fd(),
                        libc::SOL_SOCKET,
                        libc::SO_REUSEADDR,
                        &one as *const _ as *const libc::c_void,
                        4,
                    );
                }
                sock.bind(&SockAddr::from(SocketAddr::V4(SocketAddrV4::new(local_ip, 0))))?;
                let _ = sock.connect(&SockAddr::from(server_addr));
                let fd_raw = sock.as_raw_fd();
                tune_accepted_socket(fd_raw);
                let owned: OwnedFd = sock.into();
                let mut ev = libc::epoll_event {
                    events: (libc::EPOLLIN | libc::EPOLLOUT) as u32,
                    u64: fd_raw as u64,
                };
                unsafe {
                    libc::epoll_ctl(epoll.as_raw_fd(), libc::EPOLL_CTL_ADD, fd_raw, &mut ev);
                }
                let sni = ServerName::try_from("127.0.0.1").unwrap().to_owned();
                let tls = ClientConnection::new(tls_cfg.clone(), sni)?;
                hs.insert(
                    fd_raw,
                    WssHsClient {
                        fd: owned,
                        global_idx: gidx,
                        is_streamer: pvp && gidx == 0,
                        tls,
                        out_buf: Vec::new(),
                        out_off: 0,
                        req_sent: false,
                        resp_buf: Vec::new(),
                    },
                );
            }

            // 2. Fire scheduled writes.
            let now = Instant::now();
            while let Some(&Reverse((due, lidx))) = send_heap.peek() {
                if due > now {
                    break;
                }
                send_heap.pop();
                let c = &mut live[lidx];
                if c.phase == 1 {
                    if c.sent < updates {
                        c.sent += 1;
                        if !send_client_ws_byte(c, c.sent as u8, &mut tx_buf) {
                            failures += 1;
                            c.phase = 3;
                            continue;
                        }
                        let next_due = if c.sent < updates {
                            c.send_at + step * (c.sent as u32)
                        } else {
                            finish_at + Duration::from_millis((c.global_idx % 200) as u64)
                        };
                        send_heap.push(Reverse((next_due, lidx)));
                    } else if c.received == updates {
                        c.phase = 2;
                        if !send_client_ws_byte(c, c.finish_pos, &mut tx_buf) {
                            failures += 1;
                            c.phase = 3;
                        }
                    } else if now < finish_at + Duration::from_secs(4) {
                        send_heap.push(Reverse((now + Duration::from_millis(20), lidx)));
                    } else {
                        if first_err.is_none() {
                            first_err = Some(format!("client {} missing echoes {}/{updates}", c.global_idx, c.received));
                        }
                        failures += 1;
                        c.phase = 3;
                    }
                }
            }

            let wait_ms = if next_launch < count && hs.len() < max_in_flight {
                0
            } else {
                send_heap
                    .peek()
                    .map_or(5, |&Reverse((t, _))| {
                        (t.saturating_duration_since(now).as_millis() as i32).clamp(1, 10)
                    })
            };
            let nev = epoll.wait(&mut evs, wait_ms)?;
            let now = Instant::now();

            for ev in &evs[..nev] {
                let fd = ev.u64 as RawFd;
                if let Some(&lidx) = fd_map.get(&fd) {
                    // Read live encrypted TLS 1.3 records.
                    let mut hb = partials.remove(&fd);
                    let mut off = 0usize;
                    let mut eof = false;
                    loop {
                        if let Some(ref mut v) = hb {
                            let old = v.len();
                            v.resize(old + 1024, 0);
                            let n = unsafe {
                                libc::recv(fd, v[old..].as_mut_ptr() as *mut libc::c_void, 1024, libc::MSG_DONTWAIT)
                            };
                            if n > 0 {
                                v.truncate(old + n as usize);
                                continue;
                            }
                            v.truncate(old);
                            if n == 0 { eof = true; }
                            break;
                        } else {
                            let n = unsafe {
                                libc::recv(
                                    fd,
                                    rx_buf[off..].as_mut_ptr() as *mut libc::c_void,
                                    rx_buf.len() - off,
                                    libc::MSG_DONTWAIT,
                                )
                            };
                            if n > 0 {
                                off += n as usize;
                                if off == rx_buf.len() {
                                    let mut v = Vec::with_capacity(off + 2048);
                                    v.extend_from_slice(&rx_buf);
                                    hb = Some(v);
                                }
                            } else {
                                if n == 0 { eof = true; }
                                break;
                            }
                        }
                    }
                    let data = if let Some(ref mut v) = hb {
                        v.as_mut_slice()
                    } else {
                        &mut rx_buf[..off]
                    };
                    let mut p = 0usize;
                    let c = &mut live[lidx];
                    let mut err_hit = false;
                    while data.len() - p >= 5 {
                        let rlen = ((data[p + 3] as usize) << 8) | (data[p + 4] as usize);
                        if data.len() - p < 5 + rlen {
                            break;
                        }
                        let rtype = data[p];
                        let rec = &mut data[p..p + 5 + rlen];
                        p += 5 + rlen;
                        if rtype == 0x14 {
                            continue;
                        }
                        let Ok((ctype, plen)) = tls13_decrypt_record(&c.rx_key, &c.rx_iv, &mut c.rx_seq, rec) else {
                            err_hit = true;
                            break;
                        };
                        if ctype != 0x17 {
                            continue;
                        }
                        let plain = &rec[5..5 + plen];
                        let mut woff = 0usize;
                        while plain.len() - woff >= 2 {
                            let mut wlen = (plain[woff + 1] & 0x7f) as usize;
                            let mut whdr = 2usize;
                            if wlen == 126 {
                                if plain.len() - woff < 4 { break; }
                                wlen = ((plain[woff + 2] as usize) << 8) | (plain[woff + 3] as usize);
                                whdr = 4;
                            }
                            if plain.len() - woff < whdr + wlen { break; }
                            let payload = &plain[woff + whdr..woff + whdr + wlen];
                            woff += whdr + wlen;
                            if payload.len() < 2 { continue; }
                            let flen = u16::from_le_bytes([payload[0], payload[1]]) as usize;
                            if payload.len() < flen + 2 { continue; }
                            let body = &payload[2..2 + flen];
                            if flen == 48 && body[0] == 0xFE { continue; }
                            match c.phase {
                                0 => {
                                    let pcount = body[3] as usize;
                                    c.finish_pos = (flen - (18 + pcount * 6)) as u8;
                                    c.joined_at = began.elapsed();
                                    c.phase = 1;
                                    send_heap.push(Reverse((c.send_at, lidx)));
                                }
                                1 => {
                                    if flen != expected_echo_len {
                                        err_hit = true;
                                        break;
                                    }
                                    let serial = u16::from_le_bytes([body[0], body[1]]) & 0x3fff;
                                    let pos = body[2] as usize;
                                    if serial <= c.prev_serial || pos != c.received + 1 {
                                        err_hit = true;
                                        break;
                                    }
                                    let sched = c.send_at + step * (c.received as u32);
                                    lats.push(now.saturating_duration_since(sched).as_micros() as u32);
                                    c.prev_serial = serial;
                                    c.received += 1;
                                    total_rx += 1;
                                }
                                2 => {
                                    let place = u32::from_le_bytes(body[14..18].try_into().unwrap()) as usize;
                                    places.push(place);
                                    joins.push(c.joined_at);
                                    c.phase = 3;
                                    done += 1;
                                    epoll_del(epoll.as_raw_fd(), fd);
                                    fd_map.remove(&fd);
                                    unsafe { libc::close(fd); }
                                }
                                _ => {}
                            }
                        }
                    }
                    if err_hit || (eof && c.phase != 3) {
                        if first_err.is_none() {
                            first_err = Some(format!("client {} live err/eof phase={}", c.global_idx, c.phase));
                        }
                        if c.phase != 3 {
                            failures += 1;
                            c.phase = 3;
                        }
                        epoll_del(epoll.as_raw_fd(), fd);
                        fd_map.remove(&fd);
                        unsafe { libc::close(fd); }
                    } else if data.len() > p && c.phase != 3 {
                        partials.insert(fd, data[p..].to_vec());
                    }
                } else if let Some(h) = hs.get_mut(&fd) {
                    // Drive client TLS 1.3 handshake + HTTP Upgrade.
                    let mut failed = false;
                    // Write pending TLS bytes.
                    while h.tls.wants_write() {
                        if h.tls.write_tls(&mut h.out_buf).is_err() {
                            failed = true;
                            break;
                        }
                    }
                    while !failed && h.out_off < h.out_buf.len() {
                        let rc = unsafe {
                            libc::send(
                                fd,
                                h.out_buf[h.out_off..].as_ptr() as *const libc::c_void,
                                h.out_buf.len() - h.out_off,
                                libc::MSG_NOSIGNAL | libc::MSG_DONTWAIT,
                            )
                        };
                        if rc > 0 {
                            h.out_off += rc as usize;
                        } else {
                            let err = io::Error::last_os_error();
                            if err.kind() == io::ErrorKind::WouldBlock {
                                break;
                            }
                            if err.kind() != io::ErrorKind::Interrupted {
                                failed = true;
                                break;
                            }
                        }
                    }
                    if h.out_off == h.out_buf.len() {
                        h.out_buf.clear();
                        h.out_off = 0;
                    }
                    // Read incoming TLS bytes.
                    if !failed {
                        loop {
                            let n = unsafe {
                                libc::recv(fd, rx_buf.as_mut_ptr() as *mut libc::c_void, rx_buf.len(), libc::MSG_DONTWAIT)
                            };
                            if n > 0 {
                                let mut s = &rx_buf[..n as usize];
                                while !s.is_empty() {
                                    match h.tls.read_tls(&mut s) {
                                        Ok(0) => break,
                                        Ok(_) => {
                                            if h.tls.process_new_packets().is_err() {
                                                failed = true;
                                                break;
                                            }
                                        }
                                        Err(_) => {
                                            failed = true;
                                            break;
                                        }
                                    }
                                }
                                if failed { break; }
                            } else if n == 0 {
                                failed = true;
                                break;
                            } else {
                                let err = io::Error::last_os_error();
                                if err.kind() == io::ErrorKind::WouldBlock {
                                    break;
                                }
                                if err.kind() != io::ErrorKind::Interrupted {
                                    failed = true;
                                    break;
                                }
                            }
                        }
                    }
                    // Send HTTP Upgrade as soon as TLS handshake finishes.
                    if !failed && !h.tls.is_handshaking() && !h.req_sent {
                        let path = if h.is_streamer {
                            format!("/event/{seconds}?host=local")
                        } else {
                            format!("/event/{seconds}")
                        };
                        let req = format!(
                            "GET {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nOrigin: http://localhost:18793\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nSec-WebSocket-Version: 13\r\n\r\n"
                        );
                        if h.tls.writer().write_all(req.as_bytes()).is_err() {
                            failed = true;
                        }
                        h.req_sent = true;
                    }
                    // Flush again after handshake/upgrade write.
                    while !failed && h.tls.wants_write() {
                        if h.tls.write_tls(&mut h.out_buf).is_err() {
                            failed = true;
                            break;
                        }
                    }
                    while !failed && h.out_off < h.out_buf.len() {
                        let rc = unsafe {
                            libc::send(
                                fd,
                                h.out_buf[h.out_off..].as_ptr() as *const libc::c_void,
                                h.out_buf.len() - h.out_off,
                                libc::MSG_NOSIGNAL | libc::MSG_DONTWAIT,
                            )
                        };
                        if rc > 0 {
                            h.out_off += rc as usize;
                        } else {
                            let err = io::Error::last_os_error();
                            if err.kind() == io::ErrorKind::WouldBlock { break; }
                            if err.kind() != io::ErrorKind::Interrupted { failed = true; break; }
                        }
                    }
                    if h.out_off == h.out_buf.len() {
                        h.out_buf.clear();
                        h.out_off = 0;
                    }
                    // Read HTTP 101 Switching Protocols response.
                    let mut promoted = false;
                    if !failed && h.req_sent {
                        let mut pbuf = [0u8; 512];
                        loop {
                            match h.tls.reader().read(&mut pbuf) {
                                Ok(0) => break,
                                Ok(k) => h.resp_buf.extend_from_slice(&pbuf[..k]),
                                Err(e) if e.kind() == io::ErrorKind::WouldBlock => break,
                                Err(_) => { failed = true; break; }
                            }
                        }
                        if find_http_end(&h.resp_buf).is_some()
                            && h.resp_buf.starts_with(b"HTTP/1.1 101")
                            && h.out_buf.is_empty()
                            && !h.tls.wants_write()
                        {
                            promoted = true;
                        }
                    }

                    if failed {
                        if first_err.is_none() {
                            first_err = Some(format!("client {} handshake failed", h.global_idx));
                        }
                        epoll_del(epoll.as_raw_fd(), fd);
                        hs.remove(&fd);
                        failures += 1;
                    } else if promoted {
                        let h = hs.remove(&fd).unwrap();
                        let Ok(secrets) = h.tls.dangerous_extract_secrets() else {
                            failures += 1;
                            continue;
                        };
                        let (tx_seq, tx_key, tx_iv) = match secrets.tx {
                            (s, ConnectionTrafficSecrets::Aes128Gcm { key, iv }) => {
                                let mut k = [0u8; 16]; k.copy_from_slice(key.as_ref());
                                let mut v = [0u8; 12]; v.copy_from_slice(iv.as_ref());
                                (s, k, v)
                            }
                            _ => { failures += 1; continue; }
                        };
                        let (rx_seq, rx_key, rx_iv) = match secrets.rx {
                            (s, ConnectionTrafficSecrets::Aes128Gcm { key, iv }) => {
                                let mut k = [0u8; 16]; k.copy_from_slice(key.as_ref());
                                let mut v = [0u8; 12]; v.copy_from_slice(iv.as_ref());
                                (s, k, v)
                            }
                            _ => { failures += 1; continue; }
                        };
                        // Switch epoll from EPOLLIN|EPOLLOUT to EPOLLIN only!
                        let mut mev = libc::epoll_event {
                            events: libc::EPOLLIN as u32,
                            u64: fd as u64,
                        };
                        unsafe {
                            libc::epoll_ctl(epoll.as_raw_fd(), libc::EPOLL_CTL_MOD, fd, &mut mev);
                        }
                        let fd_raw = std::os::fd::IntoRawFd::into_raw_fd(h.fd);
                        let spread_window = (1000 / hz).max(1) as u64;
                        let spread_ms = 200 + (h.global_idx as u64 % spread_window);
                        let mut sim = WssSimClient {
                            fd: fd_raw,
                            global_idx: h.global_idx,
                            tx_seq,
                            rx_seq,
                            tx_key,
                            rx_key,
                            tx_iv,
                            rx_iv,
                            phase: 0,
                            finish_pos: 0,
                            send_at: start + Duration::from_millis(spread_ms),
                            sent: 0,
                            received: 0,
                            prev_serial: 0,
                            joined_at: Duration::ZERO,
                        };
                        // Send 1-byte version hello (v3 or v4 PvP) right after 101!
                        if !send_client_ws_byte(&mut sim, version, &mut tx_buf) {
                            failures += 1;
                            unsafe { libc::close(fd_raw); }
                            continue;
                        }
                        let lidx = live.len();
                        live.push(sim);
                        fd_map.insert(fd_raw, lidx);
                    }
                }
            }
        }

        for c in live {
            if c.phase != 3 {
                failures += 1;
                unsafe { libc::close(c.fd); }
            }
        }
        Ok((places, joins, lats, total_rx, failures, first_err))
    }

    /// 100% REAL encrypted TLS 1.3 + WebSocket 100k Tetris Battle Royale loopback test!
    /// Exercises dynamic `/tetris/host` + `/tetris/<16-hex>`, deterministic 7-bag seeds,
    /// streamer `0xFF` start, live line clears, streamer `0xFB` garbage attacks propagating
    /// via `v4 reply[9] >> 4`, `0xFC` topout survival/place, and server `VmRSS < 50 MiB`.
    #[test]
    #[ignore = "manual local 100k Tetris WSS load test"]
    fn loopback_tetris_wss_100k() -> Result<()> {
        let n: usize = env::var("RACERS")
            .unwrap_or_else(|_| "100000".into())
            .parse()?;
        ensure!((2..=MAX).contains(&n));
        let updates: usize = env::var("RACE_UPDATES")
            .unwrap_or_else(|_| "5".into())
            .parse()?;
        ensure!((2..=TETRIS_MAX_POS as usize).contains(&updates));
        let shards = default_shards();
        let slab_before = kernel_slab_kib();

        let identity = CertIdentity::self_signed(&["127.0.0.1"])?;
        let pin = identity.sha256;
        let live_streams: LiveStreamMap = Arc::new(std::sync::Mutex::new(FxHashMap::default()));

        let server = start_wss_server(
            "127.0.0.1:0",
            identity,
            true,
            n,
            shards,
            None,
            None,
            live_streams.clone(),
        )?;
        let port = server.addr.port();
        eprintln!(
            "Tetris WSS extracted-AEAD TLS 1.3 ({shards} shards, {} B/conn): {n} players (1 streamer + {} viewers), {updates} updates",
            std::mem::size_of::<LiveConn>(),
            n - 1,
        );

        let mut child = std::process::Command::new(std::env::current_exe()?)
            .args([
                "--ignored",
                "--exact",
                "wss::tests::wss_tetris_clients",
                "--nocapture",
            ])
            .env("RACERS", n.to_string())
            .env("RACE_UPDATES", updates.to_string())
            .env("TEST_PORT", port.to_string())
            .env("TEST_PIN", serde_json::to_string(&pin)?)
            .spawn()?;

        // Wait for streamer to host `/tetris/host`, viewers to join `/tetris/<16-hex>`,
        // and streamer to fire `0xFF` round start.
        let wait_start = Instant::now();
        let event = loop {
            if let Some(st) = child.try_wait()? {
                server.stop();
                bail!("tetris client exited early before round start: {st}");
            }
            if wait_start.elapsed() > Duration::from_secs(120) {
                let _ = child.kill();
                let _ = child.wait();
                server.stop();
                bail!("tetris server timed out waiting for round start");
            }
            let maybe_ev = {
                let map = live_streams.lock().unwrap();
                map.values().find(|e| e.is_tetris).cloned()
            };
            if let Some(ev) = maybe_ev {
                if ev.round_gen.load(Ordering::Acquire) >= 1 {
                    break ev;
                }
            }
            thread::sleep(Duration::from_millis(25));
        };

        let race_start = event.start_time().expect("round 1 has start instant");
        let now = Instant::now();
        if race_start > now {
            thread::sleep(race_start - now);
        }
        let cpu0 = cpu_time();
        let sample_at = race_start + Duration::from_secs(updates as u64);
        if sample_at > Instant::now() {
            thread::sleep(sample_at - Instant::now());
        }
        let simultaneous = server.shared.active_connections();
        let admitted = event.joined.load(Ordering::Relaxed) as usize;
        let (rss_kib, hwm_kib) = proc_rss_hwm();
        let slab_during = kernel_slab_kib();
        if let (Some(b), Some(a)) = (cpu0, cpu_time()) {
            eprintln!(
                "Tetris WSS server CPU during {updates}s battle: {:.3} s ({:.2} cores)",
                a - b,
                (a - b) / updates as f64
            );
        }

        let success = loop {
            if let Some(st) = child.try_wait()? {
                break st.success();
            }
            if race_start.elapsed() > Duration::from_secs(updates as u64 + 45) {
                let _ = child.kill();
                let _ = child.wait();
                bail!("tetris wss client timeout");
            }
            thread::sleep(Duration::from_millis(50));
        };
        let finished = event.finished.load(Ordering::Relaxed) as usize;
        let gseq = event.garbage_seq.load(Ordering::Relaxed);
        let (rss_end, hwm_end) = proc_rss_hwm();
        let slab_delta_mib = match (slab_before, slab_during) {
            (Some(b), Some(d)) => format!(
                "{:.1} MiB (server+client 2x sockets)",
                d.saturating_sub(b) as f64 / 1024.0
            ),
            _ => "n/a".into(),
        };
        eprintln!(
            "Tetris WSS requested={n} admitted={admitted} active={simultaneous} finished={finished} garbage_attacks={gseq} | server VmRSS={:.2} MiB VmHWM={:.2} MiB (at_end RSS={:.2} MiB HWM={:.2} MiB) | kernel SUnreclaim delta={slab_delta_mib}",
            rss_kib as f64 / 1024.0,
            hwm_kib as f64 / 1024.0,
            rss_end as f64 / 1024.0,
            hwm_end as f64 / 1024.0,
        );
        server.stop();
        ensure!(
            rss_kib < 50 * 1024,
            "server VmRSS {:.2} MiB exceeded 50 MiB limit",
            rss_kib as f64 / 1024.0
        );
        ensure!(success && admitted == n && simultaneous == n && finished == n && gseq >= 2);
        Ok(())
    }

    struct WssTetrisClient {
        fd: i32,
        global_idx: usize,
        tx_seq: u64,
        rx_seq: u64,
        tx_key: [u8; 16],
        rx_key: [u8; 16],
        tx_iv: [u8; 12],
        rx_iv: [u8; 12],
        phase: u8, // 0=lobby, 1=await_round1, 2=playing, 3=await_topout, 4=done
        send_at: Instant,
        finish_at: Instant,
        sent: usize,
        received: usize,
        prev_serial: u16,
        max_gseq: u8,
        joined_at: Duration,
    }

    fn send_masked_ws_byte(
        fd: i32,
        tx_key: &[u8; 16],
        tx_iv: &[u8; 12],
        tx_seq: &mut u64,
        b: u8,
        tx: &mut [u8],
    ) -> bool {
        let ws = [0x82u8, 0x81, 0x12, 0x34, 0x56, 0x78, b ^ 0x12];
        let Ok(len) = tls13_encrypt_record(tx_key, tx_iv, tx_seq, &ws, tx) else {
            return false;
        };
        let mut off = 0usize;
        while off < len {
            let rc = unsafe {
                libc::send(
                    fd,
                    tx[off..len].as_ptr() as *const libc::c_void,
                    len - off,
                    libc::MSG_NOSIGNAL | libc::MSG_DONTWAIT,
                )
            };
            if rc > 0 {
                off += rc as usize;
            } else {
                let err = io::Error::last_os_error();
                if err.kind() == io::ErrorKind::Interrupted {
                    continue;
                }
                return false;
            }
        }
        true
    }

    struct SingleWssConn {
        fd: RawFd,
        tx_seq: u64,
        rx_seq: u64,
        tx_key: [u8; 16],
        rx_key: [u8; 16],
        tx_iv: [u8; 12],
        rx_iv: [u8; 12],
        partial: Vec<u8>,
        frames: Vec<Vec<u8>>,
    }

    impl SingleWssConn {
        fn connect(port: u16, path: &str, tls_cfg: Arc<ClientConfig>) -> Result<Self> {
            let mut stream = std::net::TcpStream::connect(("127.0.0.1", port))?;
            stream.set_nodelay(true)?;
            stream.set_read_timeout(Some(Duration::from_secs(10)))?;
            stream.set_write_timeout(Some(Duration::from_secs(10)))?;
            let sni = ServerName::try_from("127.0.0.1").unwrap().to_owned();
            let mut tls = ClientConnection::new(tls_cfg, sni)?;
            while tls.is_handshaking() {
                tls.complete_io(&mut stream)?;
            }
            let req = format!(
                "GET {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nOrigin: http://localhost:18793\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nSec-WebSocket-Version: 13\r\n\r\n"
            );
            tls.writer().write_all(req.as_bytes())?;
            while tls.wants_write() {
                tls.write_tls(&mut stream)?;
            }
            let mut resp = Vec::new();
            let mut tmp = [0u8; 512];
            loop {
                let n = tls.read_tls(&mut stream)?;
                ensure!(n > 0, "streamer EOF during WS upgrade");
                tls.process_new_packets()?;
                loop {
                    match tls.reader().read(&mut tmp) {
                        Ok(0) => break,
                        Ok(k) => resp.extend_from_slice(&tmp[..k]),
                        Err(e) if e.kind() == io::ErrorKind::WouldBlock => break,
                        Err(e) => return Err(e.into()),
                    }
                }
                if find_http_end(&resp).is_some()
                    && resp.starts_with(b"HTTP/1.1 101")
                    && !tls.wants_write()
                {
                    break;
                }
            }
            let secrets = tls.dangerous_extract_secrets()?;
            let (tx_seq, tx_key, tx_iv) = match secrets.tx {
                (s, ConnectionTrafficSecrets::Aes128Gcm { key, iv }) => {
                    let mut k = [0u8; 16];
                    k.copy_from_slice(key.as_ref());
                    let mut v = [0u8; 12];
                    v.copy_from_slice(iv.as_ref());
                    (s, k, v)
                }
                _ => bail!("unexpected tx suite"),
            };
            let (rx_seq, rx_key, rx_iv) = match secrets.rx {
                (s, ConnectionTrafficSecrets::Aes128Gcm { key, iv }) => {
                    let mut k = [0u8; 16];
                    k.copy_from_slice(key.as_ref());
                    let mut v = [0u8; 12];
                    v.copy_from_slice(iv.as_ref());
                    (s, k, v)
                }
                _ => bail!("unexpected rx suite"),
            };
            stream.set_nonblocking(true)?;
            let fd = std::os::fd::IntoRawFd::into_raw_fd(stream);
            let mut tx_buf = [0u8; 256];
            let mut conn = Self {
                fd,
                tx_seq,
                rx_seq,
                tx_key,
                rx_key,
                tx_iv,
                rx_iv,
                partial: Vec::new(),
                frames: Vec::new(),
            };
            ensure!(conn.send_byte(STREAM_PVP, &mut tx_buf), "streamer hello failed");
            Ok(conn)
        }

        fn send_byte(&mut self, b: u8, tx: &mut [u8]) -> bool {
            send_masked_ws_byte(self.fd, &self.tx_key, &self.tx_iv, &mut self.tx_seq, b, tx)
        }

        fn poll_frames(&mut self) -> Result<()> {
            let mut buf = [0u8; 4096];
            loop {
                let n = unsafe {
                    libc::recv(
                        self.fd,
                        buf.as_mut_ptr() as *mut libc::c_void,
                        buf.len(),
                        libc::MSG_DONTWAIT,
                    )
                };
                if n > 0 {
                    self.partial.extend_from_slice(&buf[..n as usize]);
                } else if n == 0 {
                    bail!("streamer connection closed unexpectedly");
                } else {
                    let err = io::Error::last_os_error();
                    if err.kind() == io::ErrorKind::WouldBlock {
                        break;
                    }
                    if err.kind() == io::ErrorKind::Interrupted {
                        continue;
                    }
                    bail!("streamer recv error: {err}");
                }
            }
            let mut p = 0usize;
            while self.partial.len() - p >= 5 {
                let rlen = ((self.partial[p + 3] as usize) << 8) | (self.partial[p + 4] as usize);
                if self.partial.len() - p < 5 + rlen {
                    break;
                }
                let rtype = self.partial[p];
                let rec = &mut self.partial[p..p + 5 + rlen];
                p += 5 + rlen;
                if rtype == 0x14 {
                    continue;
                }
                let (ctype, plen) =
                    tls13_decrypt_record(&self.rx_key, &self.rx_iv, &mut self.rx_seq, rec)?;
                if ctype != 0x17 {
                    continue;
                }
                let plain = &rec[5..5 + plen];
                let mut woff = 0usize;
                while plain.len() - woff >= 2 {
                    let mut wlen = (plain[woff + 1] & 0x7f) as usize;
                    let mut whdr = 2usize;
                    if wlen == 126 {
                        if plain.len() - woff < 4 {
                            break;
                        }
                        wlen = ((plain[woff + 2] as usize) << 8) | (plain[woff + 3] as usize);
                        whdr = 4;
                    }
                    if plain.len() - woff < whdr + wlen {
                        break;
                    }
                    let payload = &plain[woff + whdr..woff + whdr + wlen];
                    woff += whdr + wlen;
                    if payload.len() < 2 {
                        continue;
                    }
                    let flen = u16::from_le_bytes([payload[0], payload[1]]) as usize;
                    if payload.len() < flen + 2 {
                        continue;
                    }
                    let body = &payload[2..2 + flen];
                    // Ignore 48-byte 0xFE crowd telemetry frames.
                    if flen == 48 && body[0] == 0xFE {
                        continue;
                    }
                    self.frames.push(body.to_vec());
                }
            }
            if p > 0 {
                self.partial.drain(..p);
            }
            Ok(())
        }

        fn next_frame(&mut self, deadline: Instant) -> Result<Vec<u8>> {
            loop {
                if !self.frames.is_empty() {
                    return Ok(self.frames.remove(0));
                }
                ensure!(Instant::now() < deadline, "streamer timed out waiting for frame");
                self.poll_frames()?;
                if self.frames.is_empty() {
                    thread::sleep(Duration::from_millis(2));
                }
            }
        }
    }

    impl Drop for SingleWssConn {
        fn drop(&mut self) {
            unsafe {
                libc::close(self.fd);
            }
        }
    }

    #[test]
    #[ignore = "spawned by loopback_tetris_wss_100k"]
    fn wss_tetris_clients() -> Result<()> {
        let n: usize = env::var("RACERS")?.parse()?;
        let updates: usize = env::var("RACE_UPDATES")?.parse()?;
        let port: u16 = env::var("TEST_PORT")?.parse()?;
        let pin: [u8; 32] = serde_json::from_str(&env::var("TEST_PIN")?)?;
        raise_nofile((n as u64) + 16_384);

        let mut provider = rustls::crypto::aws_lc_rs::default_provider();
        provider.cipher_suites =
            vec![rustls::crypto::aws_lc_rs::cipher_suite::TLS13_AES_128_GCM_SHA256];
        provider.kx_groups = vec![rustls::crypto::aws_lc_rs::kx_group::X25519];
        let provider = Arc::new(provider);
        let verifier = Arc::new(PinVerifier {
            pin,
            provider: provider.clone(),
        });
        let mut cfg = ClientConfig::builder_with_provider(provider)
            .with_protocol_versions(&[&rustls::version::TLS13])?
            .dangerous()
            .with_custom_certificate_verifier(verifier)
            .with_no_client_auth();
        cfg.enable_secret_extraction = true;
        let tls_cfg = Arc::new(cfg);

        let began = Instant::now();
        // 1. Streamer creates live 100k Tetris Battle Royale via `/tetris/host`.
        let mut streamer = SingleWssConn::connect(port, "/tetris/host", tls_cfg.clone())?;
        let lobby_body = streamer.next_frame(Instant::now() + Duration::from_secs(10))?;
        ensure!(lobby_body[0] == 0, "expected lobby round 0");
        let pcount = lobby_body[3] as usize;
        let tetris_id = std::str::from_utf8(&lobby_body[18 + pcount * 6..])?.to_owned();
        ensure!(
            tetris_id.len() == 16 && tetris_id.bytes().all(|b| b.is_ascii_hexdigit()),
            "invalid tetris stream id: {tetris_id:?}"
        );

        let viewers = n - 1;
        let joined_viewers = Arc::new(AtomicUsize::new(0));
        let round_started = Arc::new(AtomicBool::new(false));
        let abort = Arc::new(AtomicBool::new(false));

        // 2. Spawn encrypted viewer workers joining `/tetris/<16-hex>`.
        let num_workers = viewers.min(8).max(1);
        let mut handles = Vec::with_capacity(num_workers);
        for wid in 0..num_workers {
            let count = viewers / num_workers + usize::from(wid < viewers % num_workers);
            let offset = 1 + (viewers / num_workers) * wid + wid.min(viewers % num_workers);
            let tls_cfg = tls_cfg.clone();
            let tid = tetris_id.clone();
            let joined = joined_viewers.clone();
            let started = round_started.clone();
            let abort_flag = abort.clone();
            handles.push(
                thread::Builder::new()
                    .name(format!("wtet-{wid}"))
                    .spawn(move || {
                        run_wss_tetris_viewer_worker(
                            wid,
                            offset,
                            count,
                            port,
                            tid,
                            tls_cfg,
                            began,
                            updates,
                            joined,
                            started,
                            abort_flag,
                        )
                    })?,
            );
        }

        // 3. Streamer waits until all viewers are admitted, then sends `0xFF` to start Round 1!
        let join_deadline = Instant::now() + Duration::from_secs(120);
        while joined_viewers.load(Ordering::Acquire) < viewers {
            if abort.load(Ordering::Acquire) {
                bail!("viewer worker aborted during join");
            }
            ensure!(
                Instant::now() < join_deadline,
                "timed out waiting for viewers to join ({}/{viewers})",
                joined_viewers.load(Ordering::Relaxed)
            );
            let _ = streamer.poll_frames();
            thread::sleep(Duration::from_millis(5));
        }

        let mut tx_buf = [0u8; 256];
        ensure!(streamer.send_byte(OP_STREAM_START, &mut tx_buf));
        round_started.store(true, Ordering::Release);

        // 4. Streamer receives Round 1 snapshot with deterministic 16-hex seed.
        let r1_body = streamer.next_frame(Instant::now() + Duration::from_secs(10))?;
        ensure!(r1_body[0] == 1, "expected round 1");
        let r1_pcount = r1_body[3] as usize;
        let seed = std::str::from_utf8(&r1_body[18 + r1_pcount * 6..])?;
        ensure!(seed == crate::event::tetris_seed_at(1), "unexpected tetris seed {seed}");
        let elapsed_ms = i32::from_le_bytes(r1_body[6..10].try_into().unwrap());
        let race_start = Instant::now() + Duration::from_millis((-elapsed_ms).max(0) as u64 + 150);

        // 5. Streamer plays `updates` line clears AND sends `0xFB` garbage attacks on steps 1 & 2!
        let mut streamer_serial = 0u16;
        let mut streamer_rx = 0usize;
        let mut lats = Vec::with_capacity(n * updates);
        for step in 1..=updates {
            let due = race_start + Duration::from_secs((step - 1) as u64);
            while Instant::now() < due {
                let _ = streamer.poll_frames();
                thread::sleep(Duration::from_millis(2));
            }
            let sent_at = Instant::now();
            ensure!(streamer.send_byte(step as u8, &mut tx_buf));
            if step <= 2 {
                ensure!(streamer.send_byte(OP_TETRIS_ATTACK, &mut tx_buf));
            }
            let echo = streamer.next_frame(Instant::now() + Duration::from_secs(10))?;
            ensure!(echo.len() == 10, "expected 10-byte v4 reply for streamer, got {}", echo.len());
            let serial = u16::from_le_bytes([echo[0], echo[1]]) & 0x3fff;
            ensure!(serial > streamer_serial && echo[2] == step as u8);
            streamer_serial = serial;
            streamer_rx += 1;
            lats.push(sent_at.elapsed().as_micros() as u32);
        }

        // Wait until all live progress completes, then top out with `0xFC`.
        let topout_at = race_start + Duration::from_secs(updates as u64 + 2);
        while Instant::now() < topout_at {
            let _ = streamer.poll_frames();
            thread::sleep(Duration::from_millis(5));
        }
        ensure!(streamer.send_byte(OP_TETRIS_TOPOUT, &mut tx_buf));
        let fin_body = streamer.next_frame(Instant::now() + Duration::from_secs(10))?;
        ensure!(fin_body.len() >= 24 && (fin_body[1] & 1) == 1);
        ensure!(fin_body[19] == updates as u8, "streamer lines must be preserved on topout");
        ensure!(u32::from_le_bytes(fin_body[20..24].try_into().unwrap()) > 0);
        let streamer_place = u32::from_le_bytes(fin_body[14..18].try_into().unwrap()) as usize;
        drop(streamer);

        // 6. Collect & verify all viewer worker results.
        let mut places = vec![false; n];
        assert!((1..=n).contains(&streamer_place));
        places[streamer_place - 1] = true;
        let mut joins = Vec::with_capacity(n);
        joins.push(Duration::ZERO);
        let mut total_rx = streamer_rx;
        let mut total_saw_garbage = 0usize;
        let mut failures = 0usize;
        let mut first_err = None;
        for h in handles {
            let (p, j, l, rx, saw_g, f, err) = h.join().expect("tetris viewer worker panicked")?;
            failures += f;
            if first_err.is_none() {
                first_err = err;
            }
            total_rx += rx;
            total_saw_garbage += saw_g;
            joins.extend(j);
            lats.extend(l);
            for pl in p {
                assert!((1..=n).contains(&pl) && !places[pl - 1]);
                places[pl - 1] = true;
            }
        }
        if let Some(e) = first_err {
            eprintln!("first tetris wss client error: {e}");
        }
        joins.sort_unstable();
        lats.sort_unstable();
        let mean_ms = if lats.is_empty() {
            0.0
        } else {
            lats.iter().map(|&x| x as f64).sum::<f64>() / (lats.len() as f64 * 1000.0)
        };
        let p50 = lats.get(lats.len() / 2).copied().unwrap_or(0) as f64 / 1000.0;
        let p95 = lats.get(lats.len() * 95 / 100).copied().unwrap_or(0) as f64 / 1000.0;
        let p99 = lats.get(lats.len() * 99 / 100).copied().unwrap_or(0) as f64 / 1000.0;
        let (crss, chwm) = proc_rss_hwm();
        eprintln!(
            "Tetris WSS echo latency: mean={mean_ms:.2} ms p50={p50:.2} ms p95={p95:.2} ms p99={p99:.2} ms"
        );
        eprintln!(
            "Tetris WSS requested={n} confirmed_topouts={} failures={failures} ordered_v4_echoes={total_rx}/{} viewers_saw_garbage={total_saw_garbage}/{viewers} p95_join={:?} client RSS={:.2} MiB HWM={:.2} MiB",
            joins.len(),
            n * updates,
            joins.get(joins.len() * 95 / 100),
            crss as f64 / 1024.0,
            chwm as f64 / 1024.0,
        );
        ensure!(
            joins.len() == n
                && total_rx == n * updates
                && total_saw_garbage == viewers
                && failures == 0
        );
        Ok(())
    }

    #[allow(clippy::too_many_arguments, clippy::type_complexity)]
    fn run_wss_tetris_viewer_worker(
        wid: usize,
        offset: usize,
        count: usize,
        port: u16,
        tetris_id: String,
        tls_cfg: Arc<ClientConfig>,
        began: Instant,
        updates: usize,
        joined_viewers: Arc<AtomicUsize>,
        round_started: Arc<AtomicBool>,
        abort: Arc<AtomicBool>,
    ) -> Result<(
        Vec<usize>,
        Vec<Duration>,
        Vec<u32>,
        usize,
        usize,
        usize,
        Option<String>,
    )> {
        let epoll = Epoll::new()?;
        let server_addr = SocketAddr::V4(SocketAddrV4::new(Ipv4Addr::LOCALHOST, port));
        let mut hs: FxHashMap<i32, WssHsClient> = FxHashMap::default();
        let mut live: Vec<WssTetrisClient> = Vec::with_capacity(count);
        let mut fd_map: FxHashMap<i32, usize> =
            FxHashMap::with_capacity_and_hasher(count, Default::default());
        let mut partials: FxHashMap<i32, Vec<u8>> = FxHashMap::default();
        let mut send_heap: BinaryHeap<Reverse<(Instant, usize)>> = BinaryHeap::with_capacity(count);

        let expected_seed = crate::event::tetris_seed_at(1).as_bytes();
        let path = format!("/tetris/{tetris_id}");

        let mut next_launch = 0usize;
        let max_in_flight = 64usize;
        let mut done = 0usize;
        let mut failures = 0usize;
        let mut first_err: Option<String> = None;
        let mut places = Vec::with_capacity(count);
        let mut joins = Vec::with_capacity(count);
        let mut lats = Vec::with_capacity(count * updates);
        let mut total_rx = 0usize;
        let mut saw_garbage = 0usize;

        let mut round_deadline: Option<Instant> = None;
        let join_deadline = began + Duration::from_secs(120);

        let mut evs = [libc::epoll_event { events: 0, u64: 0 }; 256];
        let mut rx_buf = [0u8; 8192];
        let mut tx_buf = [0u8; 512];

        while done + failures < count {
            let now = Instant::now();
            if round_deadline.is_none() && round_started.load(Ordering::Acquire) {
                round_deadline = Some(now + Duration::from_secs(updates as u64 + 45));
            }
            let hard_deadline = round_deadline.unwrap_or(join_deadline);
            if now >= hard_deadline {
                break;
            }

            // 1. Launch encrypted viewer handshakes across distinct loopback IPs.
            while next_launch < count && hs.len() < max_in_flight {
                let gidx = offset + next_launch;
                let ip_octet2 = 1 + ((next_launch / 15_000) as u8);
                let local_ip = Ipv4Addr::new(127, ip_octet2, (wid + 1) as u8, 1);
                next_launch += 1;

                let sock = Socket::new(Domain::IPV4, Type::STREAM, Some(Protocol::TCP))?;
                sock.set_nonblocking(true)?;
                let one: libc::c_int = 1;
                unsafe {
                    libc::setsockopt(
                        sock.as_raw_fd(),
                        libc::SOL_SOCKET,
                        libc::SO_REUSEADDR,
                        &one as *const _ as *const libc::c_void,
                        4,
                    );
                }
                sock.bind(&SockAddr::from(SocketAddr::V4(SocketAddrV4::new(
                    local_ip, 0,
                ))))?;
                let _ = sock.connect(&SockAddr::from(server_addr));
                let fd_raw = sock.as_raw_fd();
                tune_accepted_socket(fd_raw);
                let owned: OwnedFd = sock.into();
                let mut ev = libc::epoll_event {
                    events: (libc::EPOLLIN | libc::EPOLLOUT) as u32,
                    u64: fd_raw as u64,
                };
                unsafe {
                    libc::epoll_ctl(epoll.as_raw_fd(), libc::EPOLL_CTL_ADD, fd_raw, &mut ev);
                }
                let sni = ServerName::try_from("127.0.0.1").unwrap().to_owned();
                let tls = ClientConnection::new(tls_cfg.clone(), sni)?;
                hs.insert(
                    fd_raw,
                    WssHsClient {
                        fd: owned,
                        global_idx: gidx,
                        is_streamer: false,
                        tls,
                        out_buf: Vec::new(),
                        out_off: 0,
                        req_sent: false,
                        resp_buf: Vec::new(),
                    },
                );
            }

            // 2. Fire scheduled Tetris progress / topout writes.
            let now = Instant::now();
            while let Some(&Reverse((due, lidx))) = send_heap.peek() {
                if due > now {
                    break;
                }
                send_heap.pop();
                let c = &mut live[lidx];
                if c.phase == 2 {
                    if c.sent < updates {
                        c.sent += 1;
                        if !send_masked_ws_byte(
                            c.fd,
                            &c.tx_key,
                            &c.tx_iv,
                            &mut c.tx_seq,
                            c.sent as u8,
                            &mut tx_buf,
                        ) {
                            failures += 1;
                            c.phase = 4;
                            continue;
                        }
                        let next_due = if c.sent < updates {
                            c.send_at + Duration::from_secs(c.sent as u64)
                        } else {
                            c.finish_at
                        };
                        send_heap.push(Reverse((next_due, lidx)));
                    } else if c.received == updates {
                        c.phase = 3;
                        if !send_masked_ws_byte(
                            c.fd,
                            &c.tx_key,
                            &c.tx_iv,
                            &mut c.tx_seq,
                            OP_TETRIS_TOPOUT,
                            &mut tx_buf,
                        ) {
                            failures += 1;
                            c.phase = 4;
                        }
                    } else if now < c.finish_at + Duration::from_secs(6) {
                        send_heap.push(Reverse((now + Duration::from_millis(20), lidx)));
                    } else {
                        if first_err.is_none() {
                            first_err = Some(format!(
                                "tetris viewer {} missing v4 echoes {}/{updates}",
                                c.global_idx, c.received
                            ));
                        }
                        failures += 1;
                        c.phase = 4;
                    }
                }
            }

            let wait_ms = if next_launch < count && hs.len() < max_in_flight {
                0
            } else {
                send_heap
                    .peek()
                    .map_or(5, |&Reverse((t, _))| {
                        (t.saturating_duration_since(now).as_millis() as i32).clamp(1, 10)
                    })
            };
            let nev = epoll.wait(&mut evs, wait_ms)?;
            let now = Instant::now();

            for ev in &evs[..nev] {
                let fd = ev.u64 as RawFd;
                if let Some(&lidx) = fd_map.get(&fd) {
                    let mut hb = partials.remove(&fd);
                    let mut off = 0usize;
                    let mut eof = false;
                    loop {
                        if let Some(ref mut v) = hb {
                            let old = v.len();
                            v.resize(old + 1024, 0);
                            let n = unsafe {
                                libc::recv(
                                    fd,
                                    v[old..].as_mut_ptr() as *mut libc::c_void,
                                    1024,
                                    libc::MSG_DONTWAIT,
                                )
                            };
                            if n > 0 {
                                v.truncate(old + n as usize);
                                continue;
                            }
                            v.truncate(old);
                            if n == 0 {
                                eof = true;
                                break;
                            }
                            let err = io::Error::last_os_error();
                            if err.kind() == io::ErrorKind::Interrupted {
                                continue;
                            }
                            break;
                        } else {
                            let n = unsafe {
                                libc::recv(
                                    fd,
                                    rx_buf[off..].as_mut_ptr() as *mut libc::c_void,
                                    rx_buf.len() - off,
                                    libc::MSG_DONTWAIT,
                                )
                            };
                            if n > 0 {
                                off += n as usize;
                                if off == rx_buf.len() {
                                    let mut v = Vec::with_capacity(off + 2048);
                                    v.extend_from_slice(&rx_buf);
                                    hb = Some(v);
                                }
                            } else if n == 0 {
                                eof = true;
                                break;
                            } else {
                                let err = io::Error::last_os_error();
                                if err.kind() == io::ErrorKind::Interrupted {
                                    continue;
                                }
                                break;
                            }
                        }
                    }
                    let data = if let Some(ref mut v) = hb {
                        v.as_mut_slice()
                    } else {
                        &mut rx_buf[..off]
                    };
                    let mut p = 0usize;
                    let c = &mut live[lidx];
                    let mut err_hit = false;
                    while data.len() - p >= 5 {
                        let rlen = ((data[p + 3] as usize) << 8) | (data[p + 4] as usize);
                        if data.len() - p < 5 + rlen {
                            break;
                        }
                        let rtype = data[p];
                        let rec = &mut data[p..p + 5 + rlen];
                        p += 5 + rlen;
                        if rtype == 0x14 {
                            continue;
                        }
                        let Ok((ctype, plen)) =
                            tls13_decrypt_record(&c.rx_key, &c.rx_iv, &mut c.rx_seq, rec)
                        else {
                            err_hit = true;
                            break;
                        };
                        if ctype != 0x17 {
                            continue;
                        }
                        let plain = &rec[5..5 + plen];
                        let mut woff = 0usize;
                        while plain.len() - woff >= 2 {
                            let mut wlen = (plain[woff + 1] & 0x7f) as usize;
                            let mut whdr = 2usize;
                            if wlen == 126 {
                                if plain.len() - woff < 4 {
                                    break;
                                }
                                wlen = ((plain[woff + 2] as usize) << 8)
                                    | (plain[woff + 3] as usize);
                                whdr = 4;
                            }
                            if plain.len() - woff < whdr + wlen {
                                break;
                            }
                            let payload = &plain[woff + whdr..woff + whdr + wlen];
                            woff += whdr + wlen;
                            if payload.len() < 2 {
                                continue;
                            }
                            let flen = u16::from_le_bytes([payload[0], payload[1]]) as usize;
                            if payload.len() < flen + 2 {
                                continue;
                            }
                            let body = &payload[2..2 + flen];
                            if flen == 48 && body[0] == 0xFE {
                                continue;
                            }
                            match c.phase {
                                0 => {
                                    let pcount = body[3] as usize;
                                    let text_off = 18 + pcount * 6;
                                    if body[0] != 0
                                        || text_off > flen
                                        || &body[text_off..flen] != tetris_id.as_bytes()
                                    {
                                        err_hit = true;
                                        break;
                                    }
                                    c.joined_at = began.elapsed();
                                    c.phase = 1;
                                    joined_viewers.fetch_add(1, Ordering::Release);
                                }
                                1 => {
                                    let pcount = body[3] as usize;
                                    let text_off = 18 + pcount * 6;
                                    if body[0] != 1
                                        || text_off > flen
                                        || &body[text_off..flen] != expected_seed
                                    {
                                        err_hit = true;
                                        break;
                                    }
                                    let elapsed =
                                        i32::from_le_bytes(body[6..10].try_into().unwrap());
                                    let base_start = now
                                        + Duration::from_millis((-elapsed).max(0) as u64 + 250);
                                    let spread_ms = 300 + (c.global_idx % 500) as u64;
                                    c.send_at = base_start + Duration::from_millis(spread_ms);
                                    c.finish_at = base_start
                                        + Duration::from_secs(updates as u64 + 2)
                                        + Duration::from_millis((c.global_idx % 200) as u64);
                                    c.phase = 2;
                                    send_heap.push(Reverse((c.send_at, lidx)));
                                }
                                2 => {
                                    if flen != 10 {
                                        err_hit = true;
                                        break;
                                    }
                                    let serial = u16::from_le_bytes([body[0], body[1]]) & 0x3fff;
                                    let pos = body[2] as usize;
                                    if serial <= c.prev_serial || pos != c.received + 1 {
                                        err_hit = true;
                                        break;
                                    }
                                    let gseq_nibble = body[9] >> 4;
                                    if gseq_nibble > c.max_gseq {
                                        c.max_gseq = gseq_nibble;
                                    }
                                    let sched = c.send_at + Duration::from_secs(c.received as u64);
                                    lats.push(
                                        now.saturating_duration_since(sched).as_micros() as u32,
                                    );
                                    c.prev_serial = serial;
                                    c.received += 1;
                                    total_rx += 1;
                                }
                                3 => {
                                    if flen < 24
                                        || (body[1] & 1) == 0
                                        || body[19] != updates as u8
                                        || u32::from_le_bytes(body[20..24].try_into().unwrap()) == 0
                                    {
                                        err_hit = true;
                                        break;
                                    }
                                    let place =
                                        u32::from_le_bytes(body[14..18].try_into().unwrap())
                                            as usize;
                                    if c.max_gseq > 0 {
                                        saw_garbage += 1;
                                    }
                                    places.push(place);
                                    joins.push(c.joined_at);
                                    c.phase = 4;
                                    done += 1;
                                    epoll_del(epoll.as_raw_fd(), fd);
                                    fd_map.remove(&fd);
                                    unsafe {
                                        libc::close(fd);
                                    }
                                }
                                _ => {}
                            }
                        }
                    }
                    if err_hit || (eof && c.phase != 4) {
                        if first_err.is_none() {
                            first_err = Some(format!(
                                "tetris viewer {} err/eof phase={}",
                                c.global_idx, c.phase
                            ));
                        }
                        if c.phase == 0 {
                            abort.store(true, Ordering::Release);
                        }
                        if c.phase != 4 {
                            failures += 1;
                            c.phase = 4;
                        }
                        epoll_del(epoll.as_raw_fd(), fd);
                        fd_map.remove(&fd);
                        unsafe {
                            libc::close(fd);
                        }
                    } else if data.len() > p && c.phase != 4 {
                        partials.insert(fd, data[p..].to_vec());
                    }
                } else if let Some(h) = hs.get_mut(&fd) {
                    let mut failed = false;
                    while h.tls.wants_write() {
                        if h.tls.write_tls(&mut h.out_buf).is_err() {
                            failed = true;
                            break;
                        }
                    }
                    while !failed && h.out_off < h.out_buf.len() {
                        let rc = unsafe {
                            libc::send(
                                fd,
                                h.out_buf[h.out_off..].as_ptr() as *const libc::c_void,
                                h.out_buf.len() - h.out_off,
                                libc::MSG_NOSIGNAL | libc::MSG_DONTWAIT,
                            )
                        };
                        if rc > 0 {
                            h.out_off += rc as usize;
                        } else {
                            let err = io::Error::last_os_error();
                            if err.kind() == io::ErrorKind::WouldBlock {
                                break;
                            }
                            if err.kind() != io::ErrorKind::Interrupted {
                                failed = true;
                                break;
                            }
                        }
                    }
                    if h.out_off == h.out_buf.len() {
                        h.out_buf.clear();
                        h.out_off = 0;
                    }
                    if !failed {
                        loop {
                            let n = unsafe {
                                libc::recv(
                                    fd,
                                    rx_buf.as_mut_ptr() as *mut libc::c_void,
                                    rx_buf.len(),
                                    libc::MSG_DONTWAIT,
                                )
                            };
                            if n > 0 {
                                let mut s = &rx_buf[..n as usize];
                                while !s.is_empty() {
                                    match h.tls.read_tls(&mut s) {
                                        Ok(0) => break,
                                        Ok(_) => {
                                            if h.tls.process_new_packets().is_err() {
                                                failed = true;
                                                break;
                                            }
                                        }
                                        Err(_) => {
                                            failed = true;
                                            break;
                                        }
                                    }
                                }
                                if failed {
                                    break;
                                }
                            } else if n == 0 {
                                failed = true;
                                break;
                            } else {
                                let err = io::Error::last_os_error();
                                if err.kind() == io::ErrorKind::WouldBlock {
                                    break;
                                }
                                if err.kind() != io::ErrorKind::Interrupted {
                                    failed = true;
                                    break;
                                }
                            }
                        }
                    }
                    if !failed && !h.tls.is_handshaking() && !h.req_sent {
                        let req = format!(
                            "GET {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nOrigin: http://localhost:18793\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nSec-WebSocket-Version: 13\r\n\r\n"
                        );
                        if h.tls.writer().write_all(req.as_bytes()).is_err() {
                            failed = true;
                        }
                        h.req_sent = true;
                    }
                    while !failed && h.tls.wants_write() {
                        if h.tls.write_tls(&mut h.out_buf).is_err() {
                            failed = true;
                            break;
                        }
                    }
                    while !failed && h.out_off < h.out_buf.len() {
                        let rc = unsafe {
                            libc::send(
                                fd,
                                h.out_buf[h.out_off..].as_ptr() as *const libc::c_void,
                                h.out_buf.len() - h.out_off,
                                libc::MSG_NOSIGNAL | libc::MSG_DONTWAIT,
                            )
                        };
                        if rc > 0 {
                            h.out_off += rc as usize;
                        } else {
                            let err = io::Error::last_os_error();
                            if err.kind() == io::ErrorKind::WouldBlock {
                                break;
                            }
                            if err.kind() != io::ErrorKind::Interrupted {
                                failed = true;
                                break;
                            }
                        }
                    }
                    if h.out_off == h.out_buf.len() {
                        h.out_buf.clear();
                        h.out_off = 0;
                    }
                    let mut promoted = false;
                    if !failed && h.req_sent {
                        let mut pbuf = [0u8; 512];
                        loop {
                            match h.tls.reader().read(&mut pbuf) {
                                Ok(0) => break,
                                Ok(k) => h.resp_buf.extend_from_slice(&pbuf[..k]),
                                Err(e) if e.kind() == io::ErrorKind::WouldBlock => break,
                                Err(_) => {
                                    failed = true;
                                    break;
                                }
                            }
                        }
                        if find_http_end(&h.resp_buf).is_some()
                            && h.resp_buf.starts_with(b"HTTP/1.1 101")
                            && h.out_buf.is_empty()
                            && !h.tls.wants_write()
                        {
                            promoted = true;
                        }
                    }

                    if failed {
                        if first_err.is_none() {
                            first_err =
                                Some(format!("tetris viewer {} handshake failed", h.global_idx));
                        }
                        abort.store(true, Ordering::Release);
                        epoll_del(epoll.as_raw_fd(), fd);
                        hs.remove(&fd);
                        failures += 1;
                    } else if promoted {
                        let h = hs.remove(&fd).unwrap();
                        let Ok(secrets) = h.tls.dangerous_extract_secrets() else {
                            abort.store(true, Ordering::Release);
                            failures += 1;
                            continue;
                        };
                        let (tx_seq, tx_key, tx_iv) = match secrets.tx {
                            (s, ConnectionTrafficSecrets::Aes128Gcm { key, iv }) => {
                                let mut k = [0u8; 16];
                                k.copy_from_slice(key.as_ref());
                                let mut v = [0u8; 12];
                                v.copy_from_slice(iv.as_ref());
                                (s, k, v)
                            }
                            _ => {
                                abort.store(true, Ordering::Release);
                                failures += 1;
                                continue;
                            }
                        };
                        let (rx_seq, rx_key, rx_iv) = match secrets.rx {
                            (s, ConnectionTrafficSecrets::Aes128Gcm { key, iv }) => {
                                let mut k = [0u8; 16];
                                k.copy_from_slice(key.as_ref());
                                let mut v = [0u8; 12];
                                v.copy_from_slice(iv.as_ref());
                                (s, k, v)
                            }
                            _ => {
                                abort.store(true, Ordering::Release);
                                failures += 1;
                                continue;
                            }
                        };
                        let mut mev = libc::epoll_event {
                            events: libc::EPOLLIN as u32,
                            u64: fd as u64,
                        };
                        unsafe {
                            libc::epoll_ctl(
                                epoll.as_raw_fd(),
                                libc::EPOLL_CTL_MOD,
                                fd,
                                &mut mev,
                            );
                        }
                        let fd_raw = std::os::fd::IntoRawFd::into_raw_fd(h.fd);
                        let mut sim = WssTetrisClient {
                            fd: fd_raw,
                            global_idx: h.global_idx,
                            tx_seq,
                            rx_seq,
                            tx_key,
                            rx_key,
                            tx_iv,
                            rx_iv,
                            phase: 0,
                            send_at: now,
                            finish_at: now,
                            sent: 0,
                            received: 0,
                            prev_serial: 0,
                            max_gseq: 0,
                            joined_at: Duration::ZERO,
                        };
                        if !send_masked_ws_byte(
                            sim.fd,
                            &sim.tx_key,
                            &sim.tx_iv,
                            &mut sim.tx_seq,
                            STREAM_PVP,
                            &mut tx_buf,
                        ) {
                            abort.store(true, Ordering::Release);
                            failures += 1;
                            unsafe {
                                libc::close(fd_raw);
                            }
                            continue;
                        }
                        let lidx = live.len();
                        live.push(sim);
                        fd_map.insert(fd_raw, lidx);
                    }
                }
            }
        }

        for c in live {
            if c.phase != 4 {
                failures += 1;
                unsafe {
                    libc::close(c.fd);
                }
            }
        }
        Ok((
            places,
            joins,
            lats,
            total_rx,
            saw_garbage,
            failures,
            first_err,
        ))
    }
}
