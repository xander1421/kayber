// 1-KiB Regional Histogram Fanout Coordinator & Edge Relay.
// Each regional edge node compresses up to 100k+ local racers into a 1,024-byte
// [u32; 256] position histogram + 44-byte header (~1,084 B signed) and sends it
// over UDP at 20 Hz to a lightweight Coordinator. The Coordinator aggregates all
// active regions into one exact global RankSnapshot (~1,116 B signed, fitting in
// a single 1,500-byte Ethernet MTU) and fans it back at 20 Hz to every region.

#![allow(dead_code)]

use crate::event::{Event, LocalRegionState, RankSnapshot, compute_rank_snapshot};
use anyhow::Result;
use aws_lc_rs::{constant_time, hmac};
use rustc_hash::FxHashMap;
use socket2::SockRef;
use std::{
    io::ErrorKind,
    net::{SocketAddr, UdpSocket},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

/// Edge -> Coordinator packet magic ("KCR1").
pub const MAGIC_REGION_DELTA: u32 = 0x4B435231;
/// Coordinator -> Edge packet magic ("KCG1").
pub const MAGIC_GLOBAL_SNAPSHOT: u32 = 0x4B434731;

/// RegionDeltaFrame header flags.
pub const FLAG_HAS_STREAMER: u16 = 1 << 0;
pub const FLAG_IS_TETRIS: u16 = 1 << 1;

/// GlobalSnapshotFrame header flags.
pub const GLOBAL_FLAG_HAS_STREAMER: u8 = 1 << 0;

/// Truncated 128-bit HMAC-SHA256 authentication tag length.
pub const HMAC_TAG_LEN: usize = 16;
pub const HISTOGRAM_BYTES: usize = 256 * 4;
pub const WAVE_BYTES: usize = 32;

pub const REGION_DELTA_HEADER_LEN: usize = 44;
pub const REGION_DELTA_LEN: usize = REGION_DELTA_HEADER_LEN + HISTOGRAM_BYTES; // 1,068 B
pub const REGION_DELTA_SIGNED_LEN: usize = REGION_DELTA_LEN + HMAC_TAG_LEN; // 1,084 B

pub const GLOBAL_SNAPSHOT_HEADER_LEN: usize = 44;
pub const GLOBAL_SNAPSHOT_LEN: usize =
    GLOBAL_SNAPSHOT_HEADER_LEN + HISTOGRAM_BYTES + WAVE_BYTES; // 1,100 B
pub const GLOBAL_SNAPSHOT_SIGNED_LEN: usize = GLOBAL_SNAPSHOT_LEN + HMAC_TAG_LEN; // 1,116 B

/// Default 20 Hz regional sync cadence (50 ms).
pub const TICK_INTERVAL: Duration = Duration::from_millis(50);
/// Default stale region eviction timeout (5 s of silence).
pub const REGION_TIMEOUT: Duration = Duration::from_secs(5);

const UDP_READ_TIMEOUT: Duration = Duration::from_millis(5);
const SOCKET_BUF_BYTES: usize = 2 * 1024 * 1024;
const SEQ_RESET_IDLE: Duration = Duration::from_secs(1);

// Guarantee both signed wire frames fit cleanly inside one standard 1,500-byte Ethernet MTU
// (1,452-byte IPv6 UDP / 1,472-byte IPv4 UDP payload) with zero IP fragmentation.
const _: () = assert!(REGION_DELTA_SIGNED_LEN <= 1452);
const _: () = assert!(GLOBAL_SNAPSHOT_SIGNED_LEN <= 1452);

/// Deterministic 64-bit FNV-1a hash of an event path (stable across hosts and restarts).
#[inline]
pub fn hash_event_path(path: &str) -> u64 {
    const FNV_OFFSET: u64 = 0xcbf2_9ce4_8422_2325;
    const FNV_PRIME: u64 = 0x0000_0100_0000_01b3;
    let mut h = FNV_OFFSET;
    for &b in path.as_bytes() {
        h ^= u64::from(b);
        h = h.wrapping_mul(FNV_PRIME);
    }
    h
}

/// Read optional cluster HMAC-SHA256 PSK from `KAYBER_CLUSTER_KEY`.
pub fn cluster_key_from_env() -> Option<Vec<u8>> {
    std::env::var("KAYBER_CLUSTER_KEY")
        .ok()
        .filter(|s| !s.is_empty())
        .map(String::into_bytes)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DecodeError {
    AuthFailed,
    Malformed,
}

#[inline]
fn make_hmac_key(psk: Option<&[u8]>) -> Option<hmac::Key> {
    psk.map(|k| hmac::Key::new(hmac::HMAC_SHA256, k))
}

#[inline]
fn sign_frame(buf: &mut [u8], payload_len: usize, key: Option<&hmac::Key>) -> usize {
    if let Some(k) = key {
        let tag = hmac::sign(k, &buf[..payload_len]);
        buf[payload_len..payload_len + HMAC_TAG_LEN]
            .copy_from_slice(&tag.as_ref()[..HMAC_TAG_LEN]);
        payload_len + HMAC_TAG_LEN
    } else {
        payload_len
    }
}

#[inline]
fn verify_frame<'a>(
    pkt: &'a [u8],
    payload_len: usize,
    key: Option<&hmac::Key>,
) -> Result<&'a [u8], DecodeError> {
    if let Some(k) = key {
        if pkt.len() != payload_len + HMAC_TAG_LEN {
            return Err(DecodeError::AuthFailed);
        }
        let expected = hmac::sign(k, &pkt[..payload_len]);
        let received = &pkt[payload_len..payload_len + HMAC_TAG_LEN];
        if constant_time::verify_slices_are_equal(&expected.as_ref()[..HMAC_TAG_LEN], received)
            .is_err()
        {
            return Err(DecodeError::AuthFailed);
        }
        Ok(&pkt[..payload_len])
    } else {
        if pkt.len() != payload_len {
            return Err(DecodeError::Malformed);
        }
        Ok(pkt)
    }
}

/// Edge -> Coordinator regional delta packet (1,068 B unsigned / 1,084 B signed).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RegionDeltaFrame {
    pub region_id: u16,
    pub flags: u16,
    pub event_hash: u64,
    pub seq: u32,
    pub round_gen: u32,
    pub crowd: u32,
    pub finished: u32,
    pub streamer_pos: u8,
    pub text_len: u16,
    pub streamer_finish: u32,
    pub garbage_seq: u32,
    pub counts: [u32; 256],
}

impl RegionDeltaFrame {
    pub fn from_report(
        region_id: u16,
        event_hash: u64,
        seq: u32,
        report: LocalRegionState,
    ) -> Self {
        let mut flags = 0u16;
        if report.has_streamer {
            flags |= FLAG_HAS_STREAMER;
        }
        if report.is_tetris {
            flags |= FLAG_IS_TETRIS;
        }
        Self {
            region_id,
            flags,
            event_hash,
            seq,
            round_gen: report.round_gen,
            crowd: report.crowd,
            finished: report.finished,
            streamer_pos: report.streamer_pos,
            text_len: report.text_len,
            streamer_finish: report.streamer_finish,
            garbage_seq: report.garbage_seq,
            counts: report.counts,
        }
    }

    #[inline]
    pub fn has_streamer(&self) -> bool {
        (self.flags & FLAG_HAS_STREAMER) != 0
    }

    #[inline]
    pub fn is_tetris(&self) -> bool {
        (self.flags & FLAG_IS_TETRIS) != 0
    }

    pub fn encode(&self, out: &mut [u8; REGION_DELTA_SIGNED_LEN], key: Option<&hmac::Key>) -> usize {
        out[0..4].copy_from_slice(&MAGIC_REGION_DELTA.to_be_bytes());
        out[4..6].copy_from_slice(&self.region_id.to_le_bytes());
        out[6..8].copy_from_slice(&self.flags.to_le_bytes());
        out[8..16].copy_from_slice(&self.event_hash.to_le_bytes());
        out[16..20].copy_from_slice(&self.seq.to_le_bytes());
        out[20..24].copy_from_slice(&self.round_gen.to_le_bytes());
        out[24..28].copy_from_slice(&self.crowd.to_le_bytes());
        out[28..32].copy_from_slice(&self.finished.to_le_bytes());
        out[32] = self.streamer_pos;
        out[33] = 0; // pad
        out[34..36].copy_from_slice(&self.text_len.to_le_bytes());
        out[36..40].copy_from_slice(&self.streamer_finish.to_le_bytes());
        out[40..44].copy_from_slice(&self.garbage_seq.to_le_bytes());
        for (i, &c) in self.counts.iter().enumerate() {
            let off = REGION_DELTA_HEADER_LEN + i * 4;
            out[off..off + 4].copy_from_slice(&c.to_le_bytes());
        }
        sign_frame(out, REGION_DELTA_LEN, key)
    }

    pub fn decode(pkt: &[u8], key: Option<&hmac::Key>) -> Result<Self, DecodeError> {
        let body = verify_frame(pkt, REGION_DELTA_LEN, key)?;
        if u32::from_be_bytes(body[0..4].try_into().unwrap()) != MAGIC_REGION_DELTA {
            return Err(DecodeError::Malformed);
        }
        let mut counts = [0u32; 256];
        for (i, slot) in counts.iter_mut().enumerate() {
            let off = REGION_DELTA_HEADER_LEN + i * 4;
            *slot = u32::from_le_bytes(body[off..off + 4].try_into().unwrap());
        }
        Ok(Self {
            region_id: u16::from_le_bytes(body[4..6].try_into().unwrap()),
            flags: u16::from_le_bytes(body[6..8].try_into().unwrap()),
            event_hash: u64::from_le_bytes(body[8..16].try_into().unwrap()),
            seq: u32::from_le_bytes(body[16..20].try_into().unwrap()),
            round_gen: u32::from_le_bytes(body[20..24].try_into().unwrap()),
            crowd: u32::from_le_bytes(body[24..28].try_into().unwrap()),
            finished: u32::from_le_bytes(body[28..32].try_into().unwrap()),
            streamer_pos: body[32],
            text_len: u16::from_le_bytes(body[34..36].try_into().unwrap()),
            streamer_finish: u32::from_le_bytes(body[36..40].try_into().unwrap()),
            garbage_seq: u32::from_le_bytes(body[40..44].try_into().unwrap()),
            counts,
        })
    }
}

/// Coordinator -> Edge global snapshot packet (1,100 B unsigned / 1,116 B signed).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GlobalSnapshotFrame {
    pub event_hash: u64,
    pub seq: u32,
    pub crowd: u32,
    pub finished: u32,
    pub streamer_rank: u32,
    pub beating_streamer: u32,
    pub streamer_finish: u32,
    pub garbage_seq: u32,
    pub leader: u8,
    pub median: u8,
    pub streamer_pos: u8,
    pub flags: u8,
    pub ranks: [u32; 256],
    pub wave: [u8; 32],
}

impl GlobalSnapshotFrame {
    pub fn from_snapshot(
        event_hash: u64,
        seq: u32,
        has_streamer: bool,
        garbage_seq: u32,
        snap: &RankSnapshot,
    ) -> Self {
        Self {
            event_hash,
            seq,
            crowd: snap.crowd,
            finished: snap.finished,
            streamer_rank: snap.streamer_rank,
            beating_streamer: snap.beating_streamer,
            streamer_finish: snap.streamer_finish,
            garbage_seq,
            leader: snap.leader,
            median: snap.median,
            streamer_pos: snap.streamer_pos,
            flags: if has_streamer {
                GLOBAL_FLAG_HAS_STREAMER
            } else {
                0
            },
            ranks: snap.ranks,
            wave: snap.wave,
        }
    }

    #[inline]
    pub fn has_streamer(&self) -> bool {
        (self.flags & GLOBAL_FLAG_HAS_STREAMER) != 0
    }

    pub fn to_rank_snapshot(&self) -> RankSnapshot {
        RankSnapshot {
            ranks: self.ranks,
            leader: self.leader,
            median: self.median,
            streamer_pos: self.streamer_pos,
            streamer_finish: self.streamer_finish,
            streamer_rank: self.streamer_rank,
            beating_streamer: self.beating_streamer,
            crowd: self.crowd,
            finished: self.finished,
            wave: self.wave,
        }
    }

    pub fn encode(
        &self,
        out: &mut [u8; GLOBAL_SNAPSHOT_SIGNED_LEN],
        key: Option<&hmac::Key>,
    ) -> usize {
        out[0..4].copy_from_slice(&MAGIC_GLOBAL_SNAPSHOT.to_be_bytes());
        out[4..12].copy_from_slice(&self.event_hash.to_le_bytes());
        out[12..16].copy_from_slice(&self.seq.to_le_bytes());
        out[16..20].copy_from_slice(&self.crowd.to_le_bytes());
        out[20..24].copy_from_slice(&self.finished.to_le_bytes());
        out[24..28].copy_from_slice(&self.streamer_rank.to_le_bytes());
        out[28..32].copy_from_slice(&self.beating_streamer.to_le_bytes());
        out[32..36].copy_from_slice(&self.streamer_finish.to_le_bytes());
        out[36..40].copy_from_slice(&self.garbage_seq.to_le_bytes());
        out[40] = self.leader;
        out[41] = self.median;
        out[42] = self.streamer_pos;
        out[43] = self.flags;
        for (i, &r) in self.ranks.iter().enumerate() {
            let off = GLOBAL_SNAPSHOT_HEADER_LEN + i * 4;
            out[off..off + 4].copy_from_slice(&r.to_le_bytes());
        }
        let wave_off = GLOBAL_SNAPSHOT_HEADER_LEN + HISTOGRAM_BYTES;
        out[wave_off..wave_off + WAVE_BYTES].copy_from_slice(&self.wave);
        sign_frame(out, GLOBAL_SNAPSHOT_LEN, key)
    }

    pub fn decode(pkt: &[u8], key: Option<&hmac::Key>) -> Result<Self, DecodeError> {
        let body = verify_frame(pkt, GLOBAL_SNAPSHOT_LEN, key)?;
        if u32::from_be_bytes(body[0..4].try_into().unwrap()) != MAGIC_GLOBAL_SNAPSHOT {
            return Err(DecodeError::Malformed);
        }
        let mut ranks = [0u32; 256];
        for (i, slot) in ranks.iter_mut().enumerate() {
            let off = GLOBAL_SNAPSHOT_HEADER_LEN + i * 4;
            *slot = u32::from_le_bytes(body[off..off + 4].try_into().unwrap());
        }
        let wave_off = GLOBAL_SNAPSHOT_HEADER_LEN + HISTOGRAM_BYTES;
        let mut wave = [0u8; 32];
        wave.copy_from_slice(&body[wave_off..wave_off + WAVE_BYTES]);
        Ok(Self {
            event_hash: u64::from_le_bytes(body[4..12].try_into().unwrap()),
            seq: u32::from_le_bytes(body[12..16].try_into().unwrap()),
            crowd: u32::from_le_bytes(body[16..20].try_into().unwrap()),
            finished: u32::from_le_bytes(body[20..24].try_into().unwrap()),
            streamer_rank: u32::from_le_bytes(body[24..28].try_into().unwrap()),
            beating_streamer: u32::from_le_bytes(body[28..32].try_into().unwrap()),
            streamer_finish: u32::from_le_bytes(body[32..36].try_into().unwrap()),
            garbage_seq: u32::from_le_bytes(body[36..40].try_into().unwrap()),
            leader: body[40],
            median: body[41],
            streamer_pos: body[42],
            flags: body[43],
            ranks,
            wave,
        })
    }
}

/// Live atomic packet/byte counters for inter-region bandwidth measurement & auth telemetry.
#[derive(Default)]
pub struct ClusterStats {
    pub rx_packets: AtomicU64,
    pub tx_packets: AtomicU64,
    pub rx_bytes: AtomicU64,
    pub tx_bytes: AtomicU64,
    pub auth_failures: AtomicU64,
}

fn configure_udp_socket(socket: &UdpSocket) -> Result<()> {
    socket.set_read_timeout(Some(UDP_READ_TIMEOUT))?;
    let sock_ref = SockRef::from(socket);
    let _ = sock_ref.set_recv_buffer_size(SOCKET_BUF_BYTES);
    let _ = sock_ref.set_send_buffer_size(SOCKET_BUF_BYTES);
    Ok(())
}

struct RegionEntry {
    addr: SocketAddr,
    last_seen: Instant,
    report: RegionDeltaFrame,
}

#[derive(Default)]
struct EventClusterState {
    regions: FxHashMap<u16, RegionEntry>,
    dirty: bool,
    out_seq: u32,
}

pub struct CoordinatorHandle {
    addr: SocketAddr,
    stop_flag: Arc<AtomicBool>,
    pub stats: Arc<ClusterStats>,
    thread: Mutex<Option<JoinHandle<()>>>,
}

impl CoordinatorHandle {
    #[inline]
    pub fn local_addr(&self) -> SocketAddr {
        self.addr
    }

    #[inline]
    pub fn rx_packets(&self) -> u64 {
        self.stats.rx_packets.load(Ordering::Relaxed)
    }

    #[inline]
    pub fn tx_packets(&self) -> u64 {
        self.stats.tx_packets.load(Ordering::Relaxed)
    }

    #[inline]
    pub fn rx_bytes(&self) -> u64 {
        self.stats.rx_bytes.load(Ordering::Relaxed)
    }

    #[inline]
    pub fn tx_bytes(&self) -> u64 {
        self.stats.tx_bytes.load(Ordering::Relaxed)
    }

    #[inline]
    pub fn auth_failures(&self) -> u64 {
        self.stats.auth_failures.load(Ordering::Relaxed)
    }

    pub fn stop(&self) {
        self.stop_flag.store(true, Ordering::Release);
        if let Some(handle) = self.thread.lock().unwrap().take() {
            let _ = handle.join();
        }
    }
}

impl Drop for CoordinatorHandle {
    fn drop(&mut self) {
        self.stop();
    }
}

pub struct ClusterCoordinator;

impl ClusterCoordinator {
    pub fn start(bind_addr: &str, psk: Option<Vec<u8>>) -> Result<CoordinatorHandle> {
        Self::start_with_config(bind_addr, psk, TICK_INTERVAL, REGION_TIMEOUT)
    }

    pub fn start_with_config(
        bind_addr: &str,
        psk: Option<Vec<u8>>,
        tick_interval: Duration,
        region_timeout: Duration,
    ) -> Result<CoordinatorHandle> {
        let socket = UdpSocket::bind(bind_addr)?;
        configure_udp_socket(&socket)?;
        let addr = socket.local_addr()?;
        let stop_flag = Arc::new(AtomicBool::new(false));
        let stats = Arc::new(ClusterStats::default());

        let stop_clone = stop_flag.clone();
        let stats_clone = stats.clone();
        let thread = thread::Builder::new()
            .name("cluster-coord".into())
            .spawn(move || {
                run_coordinator(
                    socket,
                    psk,
                    tick_interval,
                    region_timeout,
                    stop_clone,
                    stats_clone,
                );
            })?;

        Ok(CoordinatorHandle {
            addr,
            stop_flag,
            stats,
            thread: Mutex::new(Some(thread)),
        })
    }
}

fn run_coordinator(
    socket: UdpSocket,
    psk: Option<Vec<u8>>,
    tick_interval: Duration,
    region_timeout: Duration,
    stop_flag: Arc<AtomicBool>,
    stats: Arc<ClusterStats>,
) {
    let hmac_key = make_hmac_key(psk.as_deref());
    let mut events: FxHashMap<u64, EventClusterState> = FxHashMap::default();
    let mut rx_buf = [0u8; 1500];
    let mut tx_buf = [0u8; GLOBAL_SNAPSHOT_SIGNED_LEN];
    let mut next_tick = Instant::now() + tick_interval;

    while !stop_flag.load(Ordering::Acquire) {
        match socket.recv_from(&mut rx_buf) {
            Ok((n, src)) => {
                stats.rx_packets.fetch_add(1, Ordering::Relaxed);
                stats.rx_bytes.fetch_add(n as u64, Ordering::Relaxed);
                match RegionDeltaFrame::decode(&rx_buf[..n], hmac_key.as_ref()) {
                    Ok(frame) => {
                        let now = Instant::now();
                        let ev_state = events.entry(frame.event_hash).or_default();
                        let accept = match ev_state.regions.get(&frame.region_id) {
                            None => true,
                            Some(existing) => {
                                existing.addr != src
                                    || now.duration_since(existing.last_seen) > SEQ_RESET_IDLE
                                    || (frame.seq.wrapping_sub(existing.report.seq) as i32) > 0
                            }
                        };
                        if accept {
                            ev_state.regions.insert(
                                frame.region_id,
                                RegionEntry {
                                    addr: src,
                                    last_seen: now,
                                    report: frame,
                                },
                            );
                            ev_state.dirty = true;
                        }
                    }
                    Err(DecodeError::AuthFailed) => {
                        stats.auth_failures.fetch_add(1, Ordering::Relaxed);
                    }
                    Err(DecodeError::Malformed) => {}
                }
            }
            Err(e)
                if e.kind() == ErrorKind::WouldBlock
                    || e.kind() == ErrorKind::TimedOut
                    || e.kind() == ErrorKind::Interrupted => {}
            Err(_) => break,
        }

        let now = Instant::now();
        if now >= next_tick {
            next_tick = now + tick_interval;
            coordinator_tick(
                now,
                region_timeout,
                &mut events,
                &socket,
                hmac_key.as_ref(),
                &stats,
                &mut tx_buf,
            );
        }
    }
}

fn coordinator_tick(
    now: Instant,
    region_timeout: Duration,
    events: &mut FxHashMap<u64, EventClusterState>,
    socket: &UdpSocket,
    hmac_key: Option<&hmac::Key>,
    stats: &ClusterStats,
    tx_buf: &mut [u8; GLOBAL_SNAPSHOT_SIGNED_LEN],
) {
    let mut snap = RankSnapshot::default();
    for (&event_hash, ev_state) in events.iter_mut() {
        let before = ev_state.regions.len();
        ev_state
            .regions
            .retain(|_, entry| now.duration_since(entry.last_seen) <= region_timeout);
        if ev_state.regions.len() != before {
            ev_state.dirty = true;
        }
        if ev_state.regions.is_empty() || !ev_state.dirty {
            continue;
        }

        let mut total = [0u32; 256];
        let mut global_crowd = 0u32;
        let mut global_finished = 0u32;
        let mut has_streamer = false;
        let mut best_streamer_rgen = 0u32;
        let mut best_streamer_region = u16::MAX;
        let mut streamer_pos = 0u8;
        let mut streamer_finish = 0u32;
        let mut garbage_seq = 0u32;
        let mut is_tetris = false;
        let mut max_text_len = 0u16;

        for (&region_id, entry) in &ev_state.regions {
            let r = &entry.report;
            for p in 1..256 {
                total[p] = total[p].saturating_add(r.counts[p]);
            }
            global_crowd = global_crowd.saturating_add(r.crowd);
            global_finished = global_finished.saturating_add(r.finished);
            is_tetris |= r.is_tetris();
            max_text_len = max_text_len.max(r.text_len);
            if r.has_streamer()
                && (!has_streamer
                    || r.round_gen > best_streamer_rgen
                    || (r.round_gen == best_streamer_rgen && region_id < best_streamer_region))
            {
                has_streamer = true;
                best_streamer_rgen = r.round_gen;
                best_streamer_region = region_id;
                streamer_pos = r.streamer_pos;
                streamer_finish = r.streamer_finish;
                garbage_seq = r.garbage_seq;
            }
        }

        let text_len = if max_text_len > 0 {
            max_text_len as usize
        } else {
            total.iter().rposition(|&c| c > 0).unwrap_or(1).max(1)
        };

        compute_rank_snapshot(
            &total,
            global_crowd,
            global_finished,
            true,
            streamer_pos,
            streamer_finish,
            is_tetris,
            text_len,
            &mut snap,
        );

        ev_state.out_seq = ev_state.out_seq.wrapping_add(1).max(1);
        let frame = GlobalSnapshotFrame::from_snapshot(
            event_hash,
            ev_state.out_seq,
            has_streamer,
            garbage_seq,
            &snap,
        );
        let wire_len = frame.encode(tx_buf, hmac_key);

        for entry in ev_state.regions.values() {
            if let Ok(sent) = socket.send_to(&tx_buf[..wire_len], entry.addr) {
                stats.tx_packets.fetch_add(1, Ordering::Relaxed);
                stats.tx_bytes.fetch_add(sent as u64, Ordering::Relaxed);
            }
        }
        ev_state.dirty = false;
    }

    events.retain(|_, ev_state| !ev_state.regions.is_empty());
}

pub struct EdgeHandle {
    addr: SocketAddr,
    stop_flag: Arc<AtomicBool>,
    pub stats: Arc<ClusterStats>,
    thread: Mutex<Option<JoinHandle<()>>>,
}

impl EdgeHandle {
    #[inline]
    pub fn local_addr(&self) -> SocketAddr {
        self.addr
    }

    #[inline]
    pub fn rx_packets(&self) -> u64 {
        self.stats.rx_packets.load(Ordering::Relaxed)
    }

    #[inline]
    pub fn tx_packets(&self) -> u64 {
        self.stats.tx_packets.load(Ordering::Relaxed)
    }

    #[inline]
    pub fn rx_bytes(&self) -> u64 {
        self.stats.rx_bytes.load(Ordering::Relaxed)
    }

    #[inline]
    pub fn tx_bytes(&self) -> u64 {
        self.stats.tx_bytes.load(Ordering::Relaxed)
    }

    #[inline]
    pub fn auth_failures(&self) -> u64 {
        self.stats.auth_failures.load(Ordering::Relaxed)
    }

    pub fn stop(&self) {
        self.stop_flag.store(true, Ordering::Release);
        if let Some(handle) = self.thread.lock().unwrap().take() {
            let _ = handle.join();
        }
    }
}

impl Drop for EdgeHandle {
    fn drop(&mut self) {
        self.stop();
    }
}

pub struct ClusterEdgeClient;

impl ClusterEdgeClient {
    pub fn start(
        upstream_addr: SocketAddr,
        region_id: u16,
        event: Arc<Event>,
        psk: Option<Vec<u8>>,
    ) -> Result<EdgeHandle> {
        Self::start_with_interval(upstream_addr, region_id, event, psk, TICK_INTERVAL)
    }

    pub fn start_with_interval(
        upstream_addr: SocketAddr,
        region_id: u16,
        event: Arc<Event>,
        psk: Option<Vec<u8>>,
        tick_interval: Duration,
    ) -> Result<EdgeHandle> {
        let bind_addr = if upstream_addr.is_ipv6() {
            "[::]:0"
        } else {
            "0.0.0.0:0"
        };
        let socket = UdpSocket::bind(bind_addr)?;
        configure_udp_socket(&socket)?;
        let addr = socket.local_addr()?;
        let stop_flag = Arc::new(AtomicBool::new(false));
        let stats = Arc::new(ClusterStats::default());

        let stop_clone = stop_flag.clone();
        let stats_clone = stats.clone();
        let thread = thread::Builder::new()
            .name(format!("cluster-edge-{region_id}"))
            .spawn(move || {
                run_edge_client(
                    socket,
                    upstream_addr,
                    region_id,
                    event,
                    psk,
                    tick_interval,
                    stop_clone,
                    stats_clone,
                );
            })?;

        Ok(EdgeHandle {
            addr,
            stop_flag,
            stats,
            thread: Mutex::new(Some(thread)),
        })
    }
}

#[allow(clippy::too_many_arguments)]
fn run_edge_client(
    socket: UdpSocket,
    upstream_addr: SocketAddr,
    region_id: u16,
    event: Arc<Event>,
    psk: Option<Vec<u8>>,
    tick_interval: Duration,
    stop_flag: Arc<AtomicBool>,
    stats: Arc<ClusterStats>,
) {
    let hmac_key = make_hmac_key(psk.as_deref());
    let event_hash = hash_event_path(&event.path);
    let mut tx_buf = [0u8; REGION_DELTA_SIGNED_LEN];
    let mut rx_buf = [0u8; 1500];
    let mut tx_seq: u32 = 0;
    let mut last_rx_seq: u32 = 0;
    let mut last_rx_at = Instant::now();
    // Send the first regional histogram immediately on startup, then every 50 ms.
    let mut next_send = Instant::now();

    while !stop_flag.load(Ordering::Acquire) {
        let now = Instant::now();
        if now >= next_send {
            next_send = now + tick_interval;
            tx_seq = tx_seq.wrapping_add(1).max(1);
            let report = event.local_region_report();
            let frame = RegionDeltaFrame::from_report(region_id, event_hash, tx_seq, report);
            let wire_len = frame.encode(&mut tx_buf, hmac_key.as_ref());
            if let Ok(sent) = socket.send_to(&tx_buf[..wire_len], upstream_addr) {
                stats.tx_packets.fetch_add(1, Ordering::Relaxed);
                stats.tx_bytes.fetch_add(sent as u64, Ordering::Relaxed);
            }
        }

        match socket.recv_from(&mut rx_buf) {
            Ok((n, _src)) => {
                stats.rx_packets.fetch_add(1, Ordering::Relaxed);
                stats.rx_bytes.fetch_add(n as u64, Ordering::Relaxed);
                match GlobalSnapshotFrame::decode(&rx_buf[..n], hmac_key.as_ref()) {
                    Ok(frame) => {
                        if frame.event_hash != event_hash {
                            continue;
                        }
                        let rx_now = Instant::now();
                        let fresh = last_rx_seq == 0
                            || rx_now.duration_since(last_rx_at) > SEQ_RESET_IDLE
                            || (frame.seq.wrapping_sub(last_rx_seq) as i32) > 0;
                        if fresh {
                            last_rx_seq = frame.seq;
                            last_rx_at = rx_now;
                            let snap = frame.to_rank_snapshot();
                            event.apply_cluster_snapshot(snap, frame.garbage_seq);
                        }
                    }
                    Err(DecodeError::AuthFailed) => {
                        stats.auth_failures.fetch_add(1, Ordering::Relaxed);
                    }
                    Err(DecodeError::Malformed) => {}
                }
            }
            Err(e)
                if e.kind() == ErrorKind::WouldBlock
                    || e.kind() == ErrorKind::TimedOut
                    || e.kind() == ErrorKind::Interrupted => {}
            Err(_) => break,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::event::Event;

    #[test]
    fn frame_roundtrip_and_hmac_tamper_rejection() {
        let psk = b"kayber-cluster-secret-2026";
        let key = make_hmac_key(Some(psk)).unwrap();
        let wrong_key = make_hmac_key(Some(b"wrong-cluster-secret-9999")).unwrap();

        let mut counts = [0u32; 256];
        counts[1] = 12_345;
        counts[128] = 67_890;
        counts[255] = 42;
        let delta = RegionDeltaFrame {
            region_id: 3,
            flags: FLAG_HAS_STREAMER | FLAG_IS_TETRIS,
            event_hash: hash_event_path("tetris/abcdef0123456789"),
            seq: 99,
            round_gen: 4,
            crowd: 80_277,
            finished: 42,
            streamer_pos: 128,
            text_len: 16,
            streamer_finish: 54_321,
            garbage_seq: 11,
            counts,
        };

        let mut buf = [0u8; REGION_DELTA_SIGNED_LEN];
        let unsigned_len = delta.encode(&mut buf, None);
        assert_eq!(unsigned_len, REGION_DELTA_LEN);
        assert_eq!(unsigned_len, 1068);
        assert_eq!(RegionDeltaFrame::decode(&buf[..unsigned_len], None), Ok(delta.clone()));
        assert_eq!(
            RegionDeltaFrame::decode(&buf[..unsigned_len], Some(&key)),
            Err(DecodeError::AuthFailed)
        );

        let signed_len = delta.encode(&mut buf, Some(&key));
        assert_eq!(signed_len, REGION_DELTA_SIGNED_LEN);
        assert_eq!(signed_len, 1084);
        assert_eq!(
            RegionDeltaFrame::decode(&buf[..signed_len], Some(&key)),
            Ok(delta.clone())
        );
        assert_eq!(
            RegionDeltaFrame::decode(&buf[..signed_len], Some(&wrong_key)),
            Err(DecodeError::AuthFailed)
        );

        // Flip 1 bit inside the histogram payload -> must fail HMAC verification.
        let mut tampered = buf;
        tampered[REGION_DELTA_HEADER_LEN + 100] ^= 0x01;
        assert_eq!(
            RegionDeltaFrame::decode(&tampered[..signed_len], Some(&key)),
            Err(DecodeError::AuthFailed)
        );

        // GlobalSnapshotFrame roundtrip & tamper rejection.
        let mut ranks = [1u32; 256];
        ranks[0] = 100_000;
        ranks[200] = 1;
        let mut wave = [0u8; 32];
        wave[0] = 255;
        wave[31] = 12;
        let global = GlobalSnapshotFrame {
            event_hash: delta.event_hash,
            seq: 777,
            crowd: 100_000,
            finished: 650,
            streamer_rank: 13_501,
            beating_streamer: 13_500,
            streamer_finish: 0,
            garbage_seq: 7,
            leader: 200,
            median: 50,
            streamer_pos: 80,
            flags: GLOBAL_FLAG_HAS_STREAMER,
            ranks,
            wave,
        };

        let mut gbuf = [0u8; GLOBAL_SNAPSHOT_SIGNED_LEN];
        let g_unsigned = global.encode(&mut gbuf, None);
        assert_eq!(g_unsigned, GLOBAL_SNAPSHOT_LEN);
        assert_eq!(g_unsigned, 1100);
        assert_eq!(
            GlobalSnapshotFrame::decode(&gbuf[..g_unsigned], None),
            Ok(global.clone())
        );

        let g_signed = global.encode(&mut gbuf, Some(&key));
        assert_eq!(g_signed, GLOBAL_SNAPSHOT_SIGNED_LEN);
        assert_eq!(g_signed, 1116);
        assert_eq!(
            GlobalSnapshotFrame::decode(&gbuf[..g_signed], Some(&key)),
            Ok(global.clone())
        );
        assert_eq!(
            GlobalSnapshotFrame::decode(&gbuf[..g_signed], Some(&wrong_key)),
            Err(DecodeError::AuthFailed)
        );
        let mut g_tampered = gbuf;
        g_tampered[16] ^= 0x80;
        assert_eq!(
            GlobalSnapshotFrame::decode(&g_tampered[..g_signed], Some(&key)),
            Err(DecodeError::AuthFailed)
        );
    }

    fn populate_viewers(
        ev: &Event,
        num_shards: usize,
        text_len: usize,
        batches: &[(usize, u8)],
        finishes: usize,
    ) {
        for &(count, pos) in batches {
            for i in 0..count {
                let slot = ev.admit(false).unwrap();
                if pos > 0 {
                    ev.record_progress(i % num_shards, slot, 0, pos, false, 10, text_len);
                }
            }
        }
        for _ in 0..finishes {
            ev.record_finish(false, 45_000);
        }
    }

    fn unpack_compact_crowd_rank_leader(body: &[u8]) -> (u32, u32, u8) {
        let leader = body[3];
        let rank = u16::from_le_bytes([body[4], body[5]]) as u32
            | (((body[1] as u32) & 0x40) << 10);
        let crowd = u16::from_le_bytes([body[6], body[7]]) as u32
            | (((body[1] as u32) & 0x80) << 9);
        (crowd, rank, leader)
    }

    #[test]
    fn multiregion_global_ranking_and_bandwidth() -> Result<()> {
        let psk = b"kayber-prod-cluster-hmac-key-v1".to_vec();
        let stream_id = "global100k000001";

        // 1. Start 1 real ClusterCoordinator on 127.0.0.1:0 with HMAC-SHA256 PSK.
        let coord = ClusterCoordinator::start("127.0.0.1:0", Some(psk.clone()))?;
        let coord_addr = coord.local_addr();

        // 2. Create 4 independent continental Edge Events (25,000 players each = 100,000 global).
        //    Region 0: eu-central (hosts the Streamer + Tetris garbage attacks)
        //    Region 1: us-east (viewer-only)
        //    Region 2: ap-northeast (viewer-only, hosts the global leader at pos=200)
        //    Region 3: sa-east (viewer-only)
        let r0 = Event::live_tetris(stream_id.into(), 100_000, 8, None)?;
        let r1 = Event::live_tetris(stream_id.into(), 100_000, 8, None)?;
        let r2 = Event::live_tetris(stream_id.into(), 100_000, 8, None)?;
        let r3 = Event::live_tetris(stream_id.into(), 100_000, 8, None)?;

        let (_, seed, _, _) = r0.start_new_round().unwrap();
        r1.start_new_round().unwrap();
        r2.start_new_round().unwrap();
        r3.start_new_round().unwrap();

        // Also build a genuine monolithic 100,000-player Event on the identical input
        // as an independent ground-truth oracle for byte-level verification.
        let mono = Event::live_tetris(stream_id.into(), 100_000, 8, None)?;
        mono.start_new_round().unwrap();

        // Streamer in Region 0 (eu-central): pos = 80, fires 7 Tetris garbage attacks.
        let s_slot = r0.admit(true).unwrap();
        r0.record_progress(0, s_slot, 0, 80, true, 10, seed.len());
        let mono_s_slot = mono.admit(true).unwrap();
        mono.record_progress(0, mono_s_slot, 0, 80, true, 10, seed.len());
        for _ in 0..7 {
            r0.record_garbage_attack();
            mono.record_garbage_attack();
        }

        // Populate 24,999 viewers in Region 0 + 25,000 viewers in each of Regions 1, 2, 3.
        let r0_batches = [(5_000, 120), (10_000, 60), (9_999, 20)];
        let r1_batches = [(3_000, 150), (12_000, 75), (10_000, 40)];
        let r2_batches = [(1_000, 200), (4_000, 90), (20_000, 50)];
        let r3_batches = [(500, 110), (14_500, 30), (10_000, 0)];

        populate_viewers(&r0, 8, seed.len(), &r0_batches, 100);
        populate_viewers(&r1, 8, seed.len(), &r1_batches, 200);
        populate_viewers(&r2, 8, seed.len(), &r2_batches, 300);
        populate_viewers(&r3, 8, seed.len(), &r3_batches, 50);

        populate_viewers(&mono, 8, seed.len(), &r0_batches, 100);
        populate_viewers(&mono, 8, seed.len(), &r1_batches, 200);
        populate_viewers(&mono, 8, seed.len(), &r2_batches, 300);
        populate_viewers(&mono, 8, seed.len(), &r3_batches, 50);
        mono.refresh_snapshot(20, seed.len(), true);
        let mono_snap = mono.snapshot().clone();

        // 3. Inject forged/unauthenticated/tampered packets from rogue region_id=99 BEFORE & DURING sync.
        let attacker_sock = UdpSocket::bind("127.0.0.1:0")?;
        let mut fake_counts = [0u32; 256];
        fake_counts[250] = 50_000;
        let rogue_frame = RegionDeltaFrame {
            region_id: 99,
            flags: FLAG_IS_TETRIS | FLAG_HAS_STREAMER,
            event_hash: hash_event_path(&r0.path),
            seq: 1,
            round_gen: 99,
            crowd: 777_777,
            finished: 99_999,
            streamer_pos: 250,
            text_len: 16,
            streamer_finish: 1234,
            garbage_seq: 15,
            counts: fake_counts,
        };
        let mut rogue_buf = [0u8; REGION_DELTA_SIGNED_LEN];
        // (a) Unsigned packet when coordinator requires PSK -> must be dropped.
        let ulen = rogue_frame.encode(&mut rogue_buf, None);
        attacker_sock.send_to(&rogue_buf[..ulen], coord_addr)?;
        // (b) Wrong-PSK signed packet -> must be dropped.
        let wrong_key = make_hmac_key(Some(b"attacker-wrong-psk")).unwrap();
        let wlen = rogue_frame.encode(&mut rogue_buf, Some(&wrong_key));
        attacker_sock.send_to(&rogue_buf[..wlen], coord_addr)?;
        // (c) Valid-PSK packet with 1 bit tampered in payload -> must be dropped.
        let real_key = make_hmac_key(Some(&psk)).unwrap();
        let tlen = rogue_frame.encode(&mut rogue_buf, Some(&real_key));
        rogue_buf[REGION_DELTA_HEADER_LEN + 250 * 4] ^= 0x01;
        attacker_sock.send_to(&rogue_buf[..tlen], coord_addr)?;

        // 4. Start 4 real ClusterEdgeClients (eu-central, us-east, ap-northeast, sa-east).
        let t_start = Instant::now();
        let e0 = ClusterEdgeClient::start(coord_addr, 0, r0.clone(), Some(psk.clone()))?;
        let e1 = ClusterEdgeClient::start(coord_addr, 1, r1.clone(), Some(psk.clone()))?;
        let e2 = ClusterEdgeClient::start(coord_addr, 2, r2.clone(), Some(psk.clone()))?;
        let e3 = ClusterEdgeClient::start(coord_addr, 3, r3.clone(), Some(psk.clone()))?;

        // Wait until Region 3 receives the converged 100,000-player global snapshot (typically ~55 ms).
        let deadline = Instant::now() + Duration::from_secs(2);
        while r3.effective_crowd() != 100_000 {
            assert!(
                Instant::now() < deadline,
                "timed out waiting for global sync (r3 crowd={}, coord rx={}, tx={})",
                r3.effective_crowd(),
                coord.rx_packets(),
                coord.tx_packets(),
            );
            thread::sleep(Duration::from_millis(5));
        }
        let converge_ms = t_start.elapsed().as_secs_f64() * 1000.0;

        // Run a few more 50 ms cycles (~250 ms total) so we measure real multi-tick 20 Hz bandwidth.
        thread::sleep(Duration::from_millis(200));

        // Verify all 3 forged packets were rejected and NEVER polluted global state.
        assert!(
            coord.auth_failures() >= 3,
            "expected >= 3 HMAC auth failures, got {}",
            coord.auth_failures()
        );

        // 5. Verify Region 3 (sa-east) exact global state + byte-level equality with monolithic 100k Event.
        let r3_snap = r3.snapshot().clone();
        assert_eq!(r3.effective_crowd(), 100_000);
        assert_eq!(r3.effective_finished(), 650);
        assert_eq!(r3_snap.crowd, 100_000);
        assert_eq!(r3_snap.finished, 650);
        assert_eq!(r3_snap.leader, 200);
        assert_eq!(r3_snap.median, 50);
        assert_eq!(r3_snap.streamer_pos, 80);
        assert_eq!(r3_snap.beating_streamer, 13_500);
        assert_eq!(r3_snap.streamer_rank, 13_501);
        assert_eq!(r3_snap.ranks[200], 1);
        assert_eq!(r3_snap.ranks[150], 1_001);
        assert_eq!(r3_snap.ranks[120], 4_001);
        assert_eq!(r3_snap.ranks[110], 9_001);
        assert_eq!(r3_snap.ranks[90], 9_501);
        assert_eq!(r3_snap.ranks[80], 13_501);
        assert_eq!(r3_snap.ranks[30], 65_502);
        assert_eq!(r3_snap.ranks[0], 90_001);
        assert!(r3_snap.wave.iter().any(|&w| w > 0), "wave must be non-zero");

        // Exact equality against genuine monolithic 100,000-player Event!
        assert_eq!(r3_snap.ranks, mono_snap.ranks);
        assert_eq!(r3_snap.leader, mono_snap.leader);
        assert_eq!(r3_snap.median, mono_snap.median);
        assert_eq!(r3_snap.streamer_pos, mono_snap.streamer_pos);
        assert_eq!(r3_snap.streamer_finish, mono_snap.streamer_finish);
        assert_eq!(r3_snap.streamer_rank, mono_snap.streamer_rank);
        assert_eq!(r3_snap.beating_streamer, mono_snap.beating_streamer);
        assert_eq!(r3_snap.crowd, mono_snap.crowd);
        assert_eq!(r3_snap.finished, mono_snap.finished);
        assert_eq!(r3_snap.wave, mono_snap.wave);

        // Verify Region 3 build_v4_reply matches monolithic byte-for-byte (incl. 4-bit garbage_seq nibble!).
        let (r3_v4_frame, r3_v4_body) = r3.build_v4_reply(110, 42, false);
        let (mono_v4_frame, mono_v4_body) = mono.build_v4_reply(110, 42, false);
        assert_eq!(r3_v4_frame, mono_v4_frame);
        assert_eq!(r3_v4_body, mono_v4_body);
        assert_eq!(r3_v4_body[8], 80); // streamer_pos from Region 0
        assert_eq!(r3_v4_body[9] & 2, 2); // beating streamer (110 > 80)
        assert_eq!(r3_v4_body[9] >> 4, 7); // exact 4-bit garbage_seq nibble from Region 0
        let (unpacked_crowd, unpacked_rank, unpacked_leader) =
            unpack_compact_crowd_rank_leader(&r3_v4_body);
        assert_eq!(unpacked_crowd, 100_000);
        assert_eq!(unpacked_rank, 9_001);
        assert_eq!(unpacked_leader, 200);

        // Verify Region 3 build_v3_reply matches monolithic byte-for-byte.
        assert_eq!(r3.build_v3_reply(30, 7), mono.build_v3_reply(30, 7));

        // Verify Region 0 (eu-central, streamer host) OBS telemetry matches monolithic byte-for-byte!
        assert_eq!(
            r0.build_streamer_telemetry(false),
            mono.build_streamer_telemetry(false)
        );

        // Verify local refresh_snapshot on Region 3 does NOT overwrite global snapshot.
        r3.refresh_snapshot(999_999, seed.len(), true);
        assert_eq!(r3.snapshot().crowd, 100_000);
        assert_eq!(r3.snapshot().leader, 200);

        // Clean shutdown & bandwidth summary.
        let elapsed_s = t_start.elapsed().as_secs_f64();
        e0.stop();
        e1.stop();
        e2.stop();
        e3.stop();
        coord.stop();

        let coord_rx_pkts = coord.rx_packets();
        let coord_tx_pkts = coord.tx_packets();
        let coord_rx_bytes = coord.rx_bytes();
        let coord_tx_bytes = coord.tx_bytes();
        let region3_tx_kbps = (e3.tx_bytes() as f64 / elapsed_s) / 1000.0;
        let region3_rx_kbps = (e3.rx_bytes() as f64 / elapsed_s) / 1000.0;
        let steady_up_kbps_per_region = (REGION_DELTA_SIGNED_LEN as f64 * 20.0) / 1000.0;
        let steady_down_kbps_per_region = (GLOBAL_SNAPSHOT_SIGNED_LEN as f64 * 20.0) / 1000.0;

        eprintln!(
            "[cluster] 4 continents x 25k = 100,000 global players | converged in {:.1} ms | window={:.3}s\n\
             [cluster] wire frame sizes: RegionDelta={}B unsigned / {}B HMAC-signed | GlobalSnapshot={}B unsigned / {}B HMAC-signed\n\
             [cluster] coordinator measured: rx={} pkts ({} B), tx={} pkts ({} B), auth_failures={}\n\
             [cluster] per-region measured (sa-east): up={:.2} KB/s ({} pkts), down={:.2} KB/s ({} pkts)\n\
             [cluster] steady-state 20 Hz per-region: up={:.2} KB/s, down={:.2} KB/s, total={:.2} KB/s ({:.2} KB/s coord aggregate for 4 regions)",
            converge_ms,
            elapsed_s,
            REGION_DELTA_LEN,
            REGION_DELTA_SIGNED_LEN,
            GLOBAL_SNAPSHOT_LEN,
            GLOBAL_SNAPSHOT_SIGNED_LEN,
            coord_rx_pkts,
            coord_rx_bytes,
            coord_tx_pkts,
            coord_tx_bytes,
            coord.auth_failures(),
            region3_tx_kbps,
            e3.tx_packets(),
            region3_rx_kbps,
            e3.rx_packets(),
            steady_up_kbps_per_region,
            steady_down_kbps_per_region,
            steady_up_kbps_per_region + steady_down_kbps_per_region,
            4.0 * (steady_up_kbps_per_region + steady_down_kbps_per_region),
        );

        assert!(coord_rx_pkts >= 16);
        assert!(coord_tx_pkts >= 12);
        Ok(())
    }

    #[test]
    fn stale_region_eviction_and_garbage_update() -> Result<()> {
        // Fast config: 25 ms ticks, 150 ms stale region eviction.
        let coord = ClusterCoordinator::start_with_config(
            "127.0.0.1:0",
            None,
            Duration::from_millis(25),
            Duration::from_millis(150),
        )?;
        let addr = coord.local_addr();

        let r0 = Event::live_tetris("evict0123456789a".into(), 1000, 2, None)?;
        let r1 = Event::live_tetris("evict0123456789a".into(), 1000, 2, None)?;
        let (_, seed, _, _) = r0.start_new_round().unwrap();
        r1.start_new_round().unwrap();

        let s_slot = r0.admit(true).unwrap();
        r0.record_progress(0, s_slot, 0, 50, true, 10, seed.len());
        populate_viewers(&r0, 2, seed.len(), &[(99, 40)], 0);
        populate_viewers(&r1, 2, seed.len(), &[(200, 120)], 0);

        let e0 = ClusterEdgeClient::start_with_interval(
            addr,
            0,
            r0.clone(),
            None,
            Duration::from_millis(25),
        )?;
        let e1 = ClusterEdgeClient::start_with_interval(
            addr,
            1,
            r1.clone(),
            None,
            Duration::from_millis(25),
        )?;

        let deadline = Instant::now() + Duration::from_secs(2);
        while r1.effective_crowd() != 300 || r0.effective_crowd() != 300 {
            assert!(Instant::now() < deadline, "failed to converge to 300");
            thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(r0.snapshot().leader, 120);

        // Fire 17 garbage attacks on Region 0 -> wraps 4-bit nibble to 17 & 0x0f == 1 on Region 1!
        for _ in 0..17 {
            r0.record_garbage_attack();
        }
        let deadline = Instant::now() + Duration::from_secs(2);
        while r1.garbage_seq.load(Ordering::Relaxed) != 17 {
            assert!(Instant::now() < deadline, "garbage_seq did not propagate");
            thread::sleep(Duration::from_millis(5));
        }
        let (_, body) = r1.build_v4_reply(120, 1, false);
        assert_eq!(body[9] >> 4, 1);

        // Streamer rematch resets garbage_seq back to 0 on Region 1 too.
        r0.start_new_round().unwrap();
        let deadline = Instant::now() + Duration::from_secs(2);
        while r1.garbage_seq.load(Ordering::Relaxed) != 0 {
            assert!(Instant::now() < deadline, "rematch garbage_seq reset did not propagate");
            thread::sleep(Duration::from_millis(5));
        }
        r0.record_progress(0, s_slot, 0, 50, true, 20, seed.len());

        // Stop Region 1 -> after 150 ms silence, Coordinator evicts Region 1 and Region 0 drops to 100!
        e1.stop();
        let deadline = Instant::now() + Duration::from_secs(2);
        while r0.effective_crowd() != 100 {
            assert!(
                Instant::now() < deadline,
                "stale Region 1 was not evicted (r0 crowd={})",
                r0.effective_crowd()
            );
            thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(r0.snapshot().leader, 50);

        e0.stop();
        coord.stop();
        Ok(())
    }
}
