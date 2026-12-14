use anyhow::{Result, bail};
use quinn_proto::{ConnectionId, ConnectionIdGenerator, InvalidCid};
use rand::Rng;
use socket2::{Domain, Protocol, SockAddr, Socket, Type};
use std::{
    io,
    mem::MaybeUninit,
    net::{Ipv4Addr, Ipv6Addr, SocketAddr, SocketAddrV4, SocketAddrV6, UdpSocket},
    os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd},
    time::Duration,
};

pub const BATCH: usize = 64;
pub const MAX_PKT: usize = 1536;

/// Pin the calling shard thread 1:1 to physical CPU `shard_id` via `sched_setaffinity`
/// so NIC RSS softirqs and shard state remain hot in the same L2 cache slice.
/// Opt out with `KAYBER_NO_PIN=1`. Fails silently if restricted by cgroups/containers.
pub fn pin_thread_to_core(shard_id: usize) -> bool {
    if std::env::var_os("KAYBER_NO_PIN").is_some() {
        return false;
    }
    let cpus = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(1);
    if cpus <= 1 {
        return false;
    }
    // Spread across physical cores first (0..cpus/2 on SMT hosts, wrapping if more shards).
    let target = shard_id % cpus;
    unsafe {
        let mut set: libc::cpu_set_t = std::mem::zeroed();
        libc::CPU_ZERO(&mut set);
        libc::CPU_SET(target, &mut set);
        libc::sched_setaffinity(0, std::mem::size_of::<libc::cpu_set_t>(), &set) == 0
    }
}

/// Best-effort enable Linux UDP Generic Receive Offload (`UDP_GRO`) on a UDP socket.
pub fn try_enable_udp_gro(fd: RawFd) -> bool {
    const SOL_UDP: libc::c_int = 17;
    const UDP_GRO: libc::c_int = 104;
    let one: libc::c_int = 1;
    unsafe {
        libc::setsockopt(
            fd,
            SOL_UDP,
            UDP_GRO,
            &one as *const _ as *const libc::c_void,
            std::mem::size_of::<libc::c_int>() as libc::socklen_t,
        ) == 0
    }
}

/// Generates 8-byte QUIC Connection IDs whose first byte modulo `num_shards`
/// equals `shard_id`, allowing the Linux kernel `SO_ATTACH_REUSEPORT_CBPF`
/// filter to route every QUIC short-header, handshake, and migrated packet
/// straight to the owning shard thread with zero locks.
pub struct ShardCidGenerator {
    shard_id: u8,
    num_shards: u8,
}

impl ShardCidGenerator {
    pub fn new(shard_id: usize, num_shards: usize) -> Self {
        assert!(num_shards >= 1 && num_shards <= 64 && shard_id < num_shards);
        Self {
            shard_id: shard_id as u8,
            num_shards: num_shards as u8,
        }
    }
}

impl ConnectionIdGenerator for ShardCidGenerator {
    fn generate_cid(&mut self) -> ConnectionId {
        let mut bytes = [0u8; 8];
        rand::rng().fill_bytes(&mut bytes);
        let n = self.num_shards as u16;
        let buckets = 256 / n;
        let bucket = (bytes[0] as u16) % buckets;
        bytes[0] = (bucket * n + self.shard_id as u16) as u8;
        ConnectionId::new(&bytes)
    }

    fn validate(&self, cid: &ConnectionId) -> Result<(), InvalidCid> {
        if cid.len() == 8 && cid[0] % self.num_shards == self.shard_id {
            Ok(())
        } else {
            Err(InvalidCid)
        }
    }

    fn cid_len(&self) -> usize {
        8
    }

    fn cid_lifetime(&self) -> Option<Duration> {
        // Race sessions last at most ~10 minutes; skip periodic CID churn.
        None
    }
}

pub fn bind_shard_sockets(addr: &str, shards: usize) -> Result<(Vec<UdpSocket>, SocketAddr)> {
    let target: SocketAddr = addr.parse()?;
    let mut sockets = Vec::with_capacity(shards);
    let mut bound_addr = target;
    for i in 0..shards {
        let domain = match bound_addr {
            SocketAddr::V4(_) => Domain::IPV4,
            SocketAddr::V6(_) => Domain::IPV6,
        };
        let sock = Socket::new(domain, Type::DGRAM, Some(Protocol::UDP))?;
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
                bail!("SO_REUSEPORT failed: {}", io::Error::last_os_error());
            }
        }
        let _ = sock.set_recv_buffer_size(4 * 1024 * 1024);
        let _ = sock.set_send_buffer_size(4 * 1024 * 1024);
        if std::env::var_os("KAYBER_UDP_GRO").is_some() {
            let _ = try_enable_udp_gro(sock.as_raw_fd());
        }
        sock.set_nonblocking(true)?;
        sock.bind(&SockAddr::from(bound_addr))?;
        let udp: UdpSocket = sock.into();
        if i == 0 {
            bound_addr = udp.local_addr()?;
        }
        sockets.push(udp);
    }
    if shards > 1 {
        attach_quic_cbpf(sockets[0].as_raw_fd(), shards as u32)?;
    }
    Ok((sockets, bound_addr))
}

#[cfg(test)]
pub fn bind_client_socket(addr: &str) -> Result<UdpSocket> {
    let target: SocketAddr = addr.parse()?;
    let domain = match target {
        SocketAddr::V4(_) => Domain::IPV4,
        SocketAddr::V6(_) => Domain::IPV6,
    };
    let sock = Socket::new(domain, Type::DGRAM, Some(Protocol::UDP))?;
    let _ = sock.set_recv_buffer_size(4 * 1024 * 1024);
    let _ = sock.set_send_buffer_size(4 * 1024 * 1024);
    sock.set_nonblocking(true)?;
    sock.bind(&SockAddr::from(target))?;
    Ok(sock.into())
}

fn attach_quic_cbpf(fd: RawFd, shards: u32) -> Result<()> {
    // Linux's reuseport_select_sock pulls the 8-byte UDP header before running
    // SO_ATTACH_REUSEPORT_CBPF, so offset 0 is byte 0 of the QUIC UDP payload.
    const UDP_HDR: u32 = 0;
    const BPF_LD: u16 = 0x00;
    const BPF_ALU: u16 = 0x04;
    const BPF_JMP: u16 = 0x05;
    const BPF_RET: u16 = 0x06;
    const BPF_W: u16 = 0x00;
    const BPF_B: u16 = 0x10;
    const BPF_ABS: u16 = 0x20;
    const BPF_LEN: u16 = 0x80;
    const BPF_K: u16 = 0x00;
    const BPF_A: u16 = 0x10;
    const BPF_MOD: u16 = 0x90;
    const BPF_JA: u16 = 0x00;
    const BPF_JEQ: u16 = 0x10;
    const BPF_JGE: u16 = 0x30;
    const BPF_JSET: u16 = 0x40;

    let prog = [
        // 0: A = skb->len (UDP header + payload)
        libc::sock_filter { code: BPF_LD | BPF_W | BPF_LEN, jt: 0, jf: 0, k: 0 },
        // 1: if len >= 15 goto 3 else fall to 2
        libc::sock_filter { code: BPF_JMP | BPF_JGE | BPF_K, jt: 1, jf: 0, k: UDP_HDR + 7 },
        // 2: return shard 0
        libc::sock_filter { code: BPF_RET | BPF_K, jt: 0, jf: 0, k: 0 },
        // 3: A = quic_pkt[0] (flags)
        libc::sock_filter { code: BPF_LD | BPF_B | BPF_ABS, jt: 0, jf: 0, k: UDP_HDR },
        // 4: if flags & 0x80 (Long Header) goto 7 else fall to 5
        libc::sock_filter { code: BPF_JMP | BPF_JSET | BPF_K, jt: 2, jf: 0, k: 0x80 },
        // 5: Short Header (1-RTT): A = quic_pkt[1] (DCID[0])
        libc::sock_filter { code: BPF_LD | BPF_B | BPF_ABS, jt: 0, jf: 0, k: UDP_HDR + 1 },
        // 6: goto 11
        libc::sock_filter { code: BPF_JMP | BPF_JA, jt: 0, jf: 0, k: 4 },
        // 7: Long Header: A = quic_pkt[5] (DCID len)
        libc::sock_filter { code: BPF_LD | BPF_B | BPF_ABS, jt: 0, jf: 0, k: UDP_HDR + 5 },
        // 8: if dcid_len == 0 fall to 9 else goto 10
        libc::sock_filter { code: BPF_JMP | BPF_JEQ | BPF_K, jt: 0, jf: 1, k: 0 },
        // 9: return shard 0
        libc::sock_filter { code: BPF_RET | BPF_K, jt: 0, jf: 0, k: 0 },
        // 10: Long Header: A = quic_pkt[6] (DCID[0])
        libc::sock_filter { code: BPF_LD | BPF_B | BPF_ABS, jt: 0, jf: 0, k: UDP_HDR + 6 },
        // 11: A %= shards
        libc::sock_filter { code: BPF_ALU | BPF_MOD | BPF_K, jt: 0, jf: 0, k: shards },
        // 12: return A
        libc::sock_filter { code: BPF_RET | BPF_A, jt: 0, jf: 0, k: 0 },
    ];
    let fprog = libc::sock_fprog {
        len: prog.len() as u16,
        filter: prog.as_ptr() as *mut libc::sock_filter,
    };
    let rc = unsafe {
        libc::setsockopt(
            fd,
            libc::SOL_SOCKET,
            libc::SO_ATTACH_REUSEPORT_CBPF,
            &fprog as *const _ as *const libc::c_void,
            std::mem::size_of::<libc::sock_fprog>() as libc::socklen_t,
        )
    };
    if rc != 0 {
        bail!(
            "SO_ATTACH_REUSEPORT_CBPF failed: {}",
            io::Error::last_os_error()
        );
    }
    Ok(())
}

pub struct EventFd(OwnedFd);

impl EventFd {
    pub fn new() -> Result<Self> {
        let fd = unsafe { libc::eventfd(0, libc::EFD_NONBLOCK | libc::EFD_CLOEXEC) };
        if fd < 0 {
            bail!("eventfd failed: {}", io::Error::last_os_error());
        }
        Ok(Self(unsafe { OwnedFd::from_raw_fd(fd) }))
    }

    pub fn raw(&self) -> RawFd {
        self.0.as_raw_fd()
    }

    pub fn wake(&self) {
        let val: u64 = 1;
        unsafe {
            libc::write(
                self.0.as_raw_fd(),
                &val as *const u64 as *const libc::c_void,
                8,
            );
        }
    }

    pub fn drain(&self) {
        let mut val: u64 = 0;
        unsafe {
            libc::read(
                self.0.as_raw_fd(),
                &mut val as *mut u64 as *mut libc::c_void,
                8,
            );
        }
    }
}

pub struct Epoll(OwnedFd);

impl AsRawFd for Epoll {
    fn as_raw_fd(&self) -> RawFd {
        self.0.as_raw_fd()
    }
}

impl Epoll {
    pub fn new() -> Result<Self> {
        let fd = unsafe { libc::epoll_create1(libc::EPOLL_CLOEXEC) };
        if fd < 0 {
            bail!("epoll_create1 failed: {}", io::Error::last_os_error());
        }
        Ok(Self(unsafe { OwnedFd::from_raw_fd(fd) }))
    }

    pub fn add_read(&self, fd: RawFd, token: u64) -> Result<()> {
        let mut ev = libc::epoll_event {
            events: libc::EPOLLIN as u32,
            u64: token,
        };
        let rc = unsafe { libc::epoll_ctl(self.0.as_raw_fd(), libc::EPOLL_CTL_ADD, fd, &mut ev) };
        if rc < 0 {
            bail!("epoll_ctl ADD failed: {}", io::Error::last_os_error());
        }
        Ok(())
    }

    pub fn wait(&self, events: &mut [libc::epoll_event], timeout_ms: i32) -> io::Result<usize> {
        loop {
            let n = unsafe {
                libc::epoll_wait(
                    self.0.as_raw_fd(),
                    events.as_mut_ptr(),
                    events.len() as i32,
                    timeout_ms,
                )
            };
            if n >= 0 {
                return Ok(n as usize);
            }
            let err = io::Error::last_os_error();
            if err.kind() == io::ErrorKind::Interrupted {
                continue;
            }
            return Err(err);
        }
    }
}

/// Reusable `recvmmsg` / `sendmmsg` batching buffers for one shard thread.
pub struct UdpBatch {
    rx_data: Box<[[u8; MAX_PKT]; BATCH]>,
    rx_addrs: Box<[libc::sockaddr_storage; BATCH]>,
    rx_iovs: Box<[libc::iovec; BATCH]>,
    rx_hdrs: Box<[libc::mmsghdr; BATCH]>,

    tx_data: Box<[[u8; MAX_PKT]; BATCH]>,
    tx_lens: [usize; BATCH],
    tx_addrs: Box<[libc::sockaddr_storage; BATCH]>,
    tx_addr_lens: [libc::socklen_t; BATCH],
    tx_iovs: Box<[libc::iovec; BATCH]>,
    tx_hdrs: Box<[libc::mmsghdr; BATCH]>,
    tx_count: usize,
}

impl UdpBatch {
    pub fn new() -> Self {
        let zero_rx = vec![[0u8; MAX_PKT]; BATCH].into_boxed_slice();
        let rx_data: Box<[[u8; MAX_PKT]; BATCH]> = zero_rx.try_into().unwrap();
        let zero_tx = vec![[0u8; MAX_PKT]; BATCH].into_boxed_slice();
        let tx_data: Box<[[u8; MAX_PKT]; BATCH]> = zero_tx.try_into().unwrap();
        let rx_addrs: Box<[libc::sockaddr_storage; BATCH]> =
            Box::new(unsafe { MaybeUninit::zeroed().assume_init() });
        let tx_addrs: Box<[libc::sockaddr_storage; BATCH]> =
            Box::new(unsafe { MaybeUninit::zeroed().assume_init() });
        let rx_iovs: Box<[libc::iovec; BATCH]> =
            Box::new(unsafe { MaybeUninit::zeroed().assume_init() });
        let tx_iovs: Box<[libc::iovec; BATCH]> =
            Box::new(unsafe { MaybeUninit::zeroed().assume_init() });
        let rx_hdrs: Box<[libc::mmsghdr; BATCH]> =
            Box::new(unsafe { MaybeUninit::zeroed().assume_init() });
        let tx_hdrs: Box<[libc::mmsghdr; BATCH]> =
            Box::new(unsafe { MaybeUninit::zeroed().assume_init() });
        Self {
            rx_data,
            rx_addrs,
            rx_iovs,
            rx_hdrs,
            tx_data,
            tx_lens: [0; BATCH],
            tx_addrs,
            tx_addr_lens: [0; BATCH],
            tx_iovs,
            tx_hdrs,
            tx_count: 0,
        }
    }

    pub fn recv(&mut self, fd: RawFd) -> usize {
        for i in 0..BATCH {
            self.rx_iovs[i].iov_base = self.rx_data[i].as_mut_ptr() as *mut libc::c_void;
            self.rx_iovs[i].iov_len = MAX_PKT;
            let hdr = &mut self.rx_hdrs[i].msg_hdr;
            hdr.msg_name = &mut self.rx_addrs[i] as *mut _ as *mut libc::c_void;
            hdr.msg_namelen = std::mem::size_of::<libc::sockaddr_storage>() as libc::socklen_t;
            hdr.msg_iov = &mut self.rx_iovs[i] as *mut libc::iovec;
            hdr.msg_iovlen = 1;
            hdr.msg_control = std::ptr::null_mut();
            hdr.msg_controllen = 0;
            hdr.msg_flags = 0;
            self.rx_hdrs[i].msg_len = 0;
        }
        let n = unsafe {
            libc::recvmmsg(
                fd,
                self.rx_hdrs.as_mut_ptr(),
                BATCH as libc::c_uint,
                libc::MSG_DONTWAIT,
                std::ptr::null_mut(),
            )
        };
        if n <= 0 { 0 } else { n as usize }
    }

    #[inline]
    pub fn rx_packet(&self, i: usize) -> Option<(SocketAddr, &[u8])> {
        let len = (self.rx_hdrs[i].msg_len as usize).min(MAX_PKT);
        let addr = sockaddr_to_std(&self.rx_addrs[i])?;
        Some((addr, &self.rx_data[i][..len]))
    }

    #[inline]
    pub fn queue_tx(&mut self, fd: RawFd, dest: SocketAddr, payload: &[u8]) {
        if payload.len() > MAX_PKT {
            return;
        }
        if self.tx_count == BATCH {
            self.flush_tx(fd);
        }
        let i = self.tx_count;
        self.tx_data[i][..payload.len()].copy_from_slice(payload);
        self.tx_lens[i] = payload.len();
        self.tx_addr_lens[i] = std_to_sockaddr(dest, &mut self.tx_addrs[i]);
        self.tx_count += 1;
    }

    /// Send a single coalesced GSO burst (`UDP_SEGMENT`) of equal-sized segments to one peer.
    /// Falls back cleanly to standard `queue_tx` if kernel/NIC does not support `UDP_SEGMENT`.
    #[allow(dead_code)]
    pub fn send_gso(&mut self, fd: RawFd, dest: SocketAddr, coalesced: &[u8], gso_size: u16) -> bool {
        if coalesced.is_empty() || gso_size == 0 || coalesced.len() <= gso_size as usize {
            self.queue_tx(fd, dest, coalesced);
            return true;
        }
        const SOL_UDP: libc::c_int = 17;
        const UDP_SEGMENT: libc::c_int = 103;
        let mut storage: libc::sockaddr_storage = unsafe { MaybeUninit::zeroed().assume_init() };
        let addr_len = std_to_sockaddr(dest, &mut storage);
        let mut iov = libc::iovec {
            iov_base: coalesced.as_ptr() as *mut libc::c_void,
            iov_len: coalesced.len(),
        };
        #[repr(C, align(8))]
        struct CmsgBuf([u8; 64]);
        let mut cbuf = CmsgBuf([0u8; 64]);
        let mut hdr: libc::msghdr = unsafe { MaybeUninit::zeroed().assume_init() };
        hdr.msg_name = &mut storage as *mut _ as *mut libc::c_void;
        hdr.msg_namelen = addr_len;
        hdr.msg_iov = &mut iov as *mut libc::iovec;
        hdr.msg_iovlen = 1;
        hdr.msg_control = cbuf.0.as_mut_ptr() as *mut libc::c_void;
        hdr.msg_controllen = unsafe { libc::CMSG_SPACE(std::mem::size_of::<u16>() as u32) as usize };
        unsafe {
            let cmsg = libc::CMSG_FIRSTHDR(&hdr);
            if !cmsg.is_null() {
                (*cmsg).cmsg_level = SOL_UDP;
                (*cmsg).cmsg_type = UDP_SEGMENT;
                (*cmsg).cmsg_len = libc::CMSG_LEN(std::mem::size_of::<u16>() as u32) as usize;
                std::ptr::copy_nonoverlapping(
                    &gso_size as *const u16 as *const u8,
                    libc::CMSG_DATA(cmsg),
                    std::mem::size_of::<u16>(),
                );
            }
            let n = libc::sendmsg(fd, &hdr, libc::MSG_DONTWAIT);
            if n > 0 {
                return true;
            }
        }
        for chunk in coalesced.chunks(gso_size as usize) {
            self.queue_tx(fd, dest, chunk);
        }
        false
    }

    pub fn flush_tx(&mut self, fd: RawFd) {
        if self.tx_count == 0 {
            return;
        }
        for i in 0..self.tx_count {
            self.tx_iovs[i].iov_base = self.tx_data[i].as_mut_ptr() as *mut libc::c_void;
            self.tx_iovs[i].iov_len = self.tx_lens[i];
            let hdr = &mut self.tx_hdrs[i].msg_hdr;
            hdr.msg_name = &mut self.tx_addrs[i] as *mut _ as *mut libc::c_void;
            hdr.msg_namelen = self.tx_addr_lens[i];
            hdr.msg_iov = &mut self.tx_iovs[i] as *mut libc::iovec;
            hdr.msg_iovlen = 1;
            hdr.msg_control = std::ptr::null_mut();
            hdr.msg_controllen = 0;
            hdr.msg_flags = 0;
            self.tx_hdrs[i].msg_len = 0;
        }
        let mut sent = 0;
        while sent < self.tx_count {
            let n = unsafe {
                libc::sendmmsg(
                    fd,
                    self.tx_hdrs[sent..].as_mut_ptr(),
                    (self.tx_count - sent) as libc::c_uint,
                    libc::MSG_DONTWAIT,
                )
            };
            if n <= 0 {
                // On EAGAIN/ENOBUFS drop remainder; QUIC will pace/retransmit if needed.
                break;
            }
            sent += n as usize;
        }
        self.tx_count = 0;
    }
}

fn sockaddr_to_std(storage: &libc::sockaddr_storage) -> Option<SocketAddr> {
    match storage.ss_family as i32 {
        libc::AF_INET => {
            let s = unsafe { &*(storage as *const _ as *const libc::sockaddr_in) };
            let ip = Ipv4Addr::from(u32::from_be(s.sin_addr.s_addr));
            let port = u16::from_be(s.sin_port);
            Some(SocketAddr::V4(SocketAddrV4::new(ip, port)))
        }
        libc::AF_INET6 => {
            let s = unsafe { &*(storage as *const _ as *const libc::sockaddr_in6) };
            let ip = Ipv6Addr::from(s.sin6_addr.s6_addr);
            let port = u16::from_be(s.sin6_port);
            Some(SocketAddr::V6(SocketAddrV6::new(
                ip,
                port,
                s.sin6_flowinfo,
                s.sin6_scope_id,
            )))
        }
        _ => None,
    }
}

fn std_to_sockaddr(addr: SocketAddr, storage: &mut libc::sockaddr_storage) -> libc::socklen_t {
    unsafe {
        std::ptr::write_bytes(storage as *mut _ as *mut u8, 0, std::mem::size_of_val(storage));
    }
    match addr {
        SocketAddr::V4(v4) => {
            let s = unsafe { &mut *(storage as *mut _ as *mut libc::sockaddr_in) };
            s.sin_family = libc::AF_INET as libc::sa_family_t;
            s.sin_port = v4.port().to_be();
            s.sin_addr.s_addr = u32::from_ne_bytes(v4.ip().octets());
            std::mem::size_of::<libc::sockaddr_in>() as libc::socklen_t
        }
        SocketAddr::V6(v6) => {
            let s = unsafe { &mut *(storage as *mut _ as *mut libc::sockaddr_in6) };
            s.sin6_family = libc::AF_INET6 as libc::sa_family_t;
            s.sin6_port = v6.port().to_be();
            s.sin6_flowinfo = v6.flowinfo();
            s.sin6_addr.s6_addr = v6.ip().octets();
            s.sin6_scope_id = v6.scope_id();
            std::mem::size_of::<libc::sockaddr_in6>() as libc::socklen_t
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cbpf_routes_quic_short_and_long_headers_to_exact_shard() -> Result<()> {
        const N: usize = 8;
        let (sockets, addr) = bind_shard_sockets("127.0.0.1:0", N)?;
        let sender = UdpSocket::bind("127.0.0.1:0")?;
        let mut buf = [0u8; 64];

        for expected in 0..N {
            let mut cid_gen = ShardCidGenerator::new(expected, N);
            let cid = cid_gen.generate_cid();
            assert!(cid_gen.validate(&cid).is_ok());

            // Short header (1-RTT): bit 7 == 0, DCID starts at byte 1
            let mut short_pkt = [0u8; 24];
            short_pkt[0] = 0x43;
            short_pkt[1..9].copy_from_slice(&cid);
            sender.send_to(&short_pkt, addr)?;
            let mut hits = 0;
            for (i, s) in sockets.iter().enumerate() {
                match s.recv_from(&mut buf) {
                    Ok((len, _)) => {
                        assert_eq!(len, short_pkt.len());
                        assert_eq!(i, expected, "short header misrouted to shard {i}");
                        hits += 1;
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {}
                    Err(e) => panic!("unexpected recv_from error on shard {i}: {e}"),
                }
            }
            assert_eq!(hits, 1);

            // Long header (Initial/Handshake): bit 7 == 1, version 1..5, dcid_len at 5, DCID at 6..
            let mut long_pkt = [0u8; 32];
            long_pkt[0] = 0xc3;
            long_pkt[1..5].copy_from_slice(&1u32.to_be_bytes());
            long_pkt[5] = 8;
            long_pkt[6..14].copy_from_slice(&cid);
            sender.send_to(&long_pkt, addr)?;
            let mut hits = 0;
            for (i, s) in sockets.iter().enumerate() {
                match s.recv_from(&mut buf) {
                    Ok((len, _)) => {
                        assert_eq!(len, long_pkt.len());
                        assert_eq!(i, expected, "long header misrouted to shard {i}");
                        hits += 1;
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {}
                    Err(e) => panic!("unexpected recv_from error on shard {i}: {e}"),
                }
            }
            assert_eq!(hits, 1);
        }
        Ok(())
    }
}
