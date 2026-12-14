// Lock-free sharded audience & Streamer-vs-100k PvP race coordinator.
// Each shard updates only its own cache-line-padded [AtomicU32; 256] histogram
// with plain Relaxed stores (zero atomic RMW / zero mutex on the hot path).
// A triple-buffered L1-resident RankSnapshot provides O(1) 1-ns rank lookups
// and a 32-bin crowd wave histogram for all 100,000 racers + OBS overlay.
use crate::{
    MAX_AUTH_FAILS, NOTICE_PASSWORD_REQUIRED, NOTICE_RATE_LIMITED, NOTICE_WRONG_PASSWORD,
    PasswordLock,
};
use anyhow::{Result, ensure};
use rustc_hash::FxHashMap;
use std::{
    cell::UnsafeCell,
    env,
    net::IpAddr,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU8, AtomicU32, AtomicU64, AtomicUsize, Ordering},
    },
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

pub const MAX: usize = 100_000;
pub const WINDOW: Duration = Duration::from_secs(300);
pub const ROUND: Duration = Duration::from_secs(180);
pub const TETRIS_ROUND: Duration = Duration::from_secs(300);
pub const COUNTDOWN: Duration = Duration::from_millis(3500);
pub const MAX_SHARDS: usize = 64;
pub const TETRIS_MAX_POS: u8 = 250;
pub const OP_TETRIS_ATTACK: u8 = 0xFB;
pub const OP_TETRIS_TOPOUT: u8 = 0xFC;
pub const OP_ROOM_TETRIS_ATTACK: u8 = 8;

/// Cache-line-aligned per-shard position histogram so cores never false-share.
#[repr(align(64))]
struct ShardCounts {
    // Only the owning shard mutates its entries; the aggregator reads with Relaxed.
    counts: [AtomicU32; 256],
}

impl ShardCounts {
    fn new() -> Self {
        Self {
            counts: std::array::from_fn(|_| AtomicU32::new(0)),
        }
    }

    fn clear(&self) {
        for c in &self.counts {
            c.store(0, Ordering::Relaxed);
        }
    }
}

/// Immutable L1-cache-resident ranking & Streamer PvP snapshot (~1.1 KiB).
#[derive(Clone)]
pub struct RankSnapshot {
    /// `ranks[pos]` = 1 + number of racers strictly ahead of `pos`.
    pub ranks: [u32; 256],
    pub leader: u8,
    pub median: u8,
    pub streamer_pos: u8,
    pub streamer_finish: u32,
    pub streamer_rank: u32,
    pub beating_streamer: u32,
    pub crowd: u32,
    pub finished: u32,
    pub wave: [u8; 32],
}

impl Default for RankSnapshot {
    fn default() -> Self {
        Self {
            ranks: [1; 256],
            leader: 0,
            median: 0,
            streamer_pos: 0,
            streamer_finish: 0,
            streamer_rank: 1,
            beating_streamer: 0,
            crowd: 0,
            finished: 0,
            wave: [0; 32],
        }
    }
}

/// Triple-buffered wait-free snapshot publisher.
/// Single-writer (protected by `publish_lock`), unlimited lock-free concurrent readers.
struct SnapshotRing {
    slots: [UnsafeCell<RankSnapshot>; 3],
    active: AtomicUsize,
    publish_lock: Mutex<usize>, // stores next write slot index
    last_publish_ms: AtomicU64,
}

// SAFETY: Readers only read `slots[active]`; writer writes only to a non-active slot
// under `publish_lock` and publishes with Release ordering; readers load with Acquire.
// With 3 slots and a ~2ms publish cadence, any reader finishes in nanoseconds long before
// the slot wraps around twice.
unsafe impl Sync for SnapshotRing {}

impl SnapshotRing {
    fn new() -> Self {
        Self {
            slots: [
                UnsafeCell::new(RankSnapshot::default()),
                UnsafeCell::new(RankSnapshot::default()),
                UnsafeCell::new(RankSnapshot::default()),
            ],
            active: AtomicUsize::new(0),
            publish_lock: Mutex::new(1),
            last_publish_ms: AtomicU64::new(0),
        }
    }

    #[inline]
    fn read(&self) -> &RankSnapshot {
        let idx = self.active.load(Ordering::Acquire);
        unsafe { &*self.slots[idx].get() }
    }

    fn publish_with<F: FnOnce(&mut RankSnapshot)>(&self, f: F) {
        let Ok(mut next) = self.publish_lock.try_lock() else {
            return;
        };
        let slot = *next;
        unsafe {
            f(&mut *self.slots[slot].get());
        }
        self.active.store(slot, Ordering::Release);
        *next = (slot + 1) % 3;
    }

    fn force_publish_with<F: FnOnce(&mut RankSnapshot)>(&self, f: F) {
        let mut next = self.publish_lock.lock().unwrap();
        let slot = *next;
        unsafe {
            f(&mut *self.slots[slot].get());
        }
        self.active.store(slot, Ordering::Release);
        *next = (slot + 1) % 3;
    }
}

/// Local region state exported at 20 Hz to the cluster coordinator.
#[derive(Clone, Debug)]
pub struct LocalRegionState {
    pub counts: [u32; 256],
    pub crowd: u32,
    pub finished: u32,
    pub has_streamer: bool,
    pub streamer_pos: u8,
    pub streamer_finish: u32,
    pub garbage_seq: u32,
    pub round_gen: u32,
    pub is_tetris: bool,
    pub text_len: u16,
}

/// Compute exact ranking, leader, median, streamer PvP counters, and normalized 32-bin crowd wave
/// from a 256-bucket position histogram. Shared by single-node `Event` and `ClusterCoordinator`.
pub fn compute_rank_snapshot(
    total: &[u32; 256],
    crowd: u32,
    finished: u32,
    with_wave: bool,
    streamer_pos: u8,
    streamer_finish: u32,
    is_tetris: bool,
    text_len: usize,
    snap: &mut RankSnapshot,
) {
    let mut above = 0u32;
    let mut leader = 0u8;
    for p in (0..256).rev() {
        if p > 0 && leader == 0 && total[p] > 0 {
            leader = p as u8;
        }
        snap.ranks[p] = 1 + above;
        if p > 0 {
            above += total[p];
        }
    }
    let srank = snap.ranks[streamer_pos as usize];

    if with_wave {
        // Compute median position + 32-bin normalized crowd wave histogram.
        let mut wave_raw = [0u32; 32];
        let len = if is_tetris {
            (leader as usize).max(32)
        } else {
            text_len.max(1)
        };
        let at_start = crowd.saturating_sub(above);
        wave_raw[0] = at_start;
        let mut cum = at_start;
        let half = crowd / 2;
        let mut median = 0u8;
        let mut found_median = cum >= half;
        for p in 1..=len.min(255) {
            let c = total[p];
            if c > 0 {
                let bin = ((p * 31) / len).min(31);
                wave_raw[bin] += c;
                cum += c;
                if !found_median && cum >= half {
                    median = p as u8;
                    found_median = true;
                }
            }
        }
        let peak = wave_raw.iter().copied().max().unwrap_or(1).max(1);
        for i in 0..32 {
            snap.wave[i] = if wave_raw[i] == 0 {
                0
            } else {
                (((wave_raw[i] as u64 * 255) / peak as u64).max(1)) as u8
            };
        }
        snap.median = median;
    } else {
        snap.wave = [0; 32];
        snap.median = 0;
    }

    snap.leader = leader;
    snap.streamer_pos = streamer_pos;
    snap.streamer_finish = streamer_finish;
    snap.streamer_rank = srank;
    snap.beating_streamer = srank.saturating_sub(1);
    snap.crowd = crowd;
    snap.finished = finished;
}

pub struct RoundState {
    pub round: u8,
    pub text: &'static str,
    pub start: Option<Instant>,
    pub ended: bool,
    pub rgen: u32,
}

pub struct Event {
    pub path: String,
    pub is_live_stream: bool,
    pub is_tetris: bool,
    pub host_key: Option<String>,
    pub cap: usize,
    /// Per-slot last recorded position (for finish / test verification).
    pub slots: Box<[AtomicU8]>,
    pub joined: AtomicU32,
    pub finished: AtomicU32,
    /// Streamer live state (atomic for instant zero-lock read on every viewer echo!).
    pub has_streamer: AtomicBool,
    pub streamer_pos: AtomicU8,
    pub streamer_finish: AtomicU32,
    pub garbage_seq: AtomicU32,
    pub round_gen: AtomicU32,
    /// True once a streamer actually connects/acts locally on this edge node.
    local_streamer: AtomicBool,
    /// Optional multi-region cluster overrides (inactive in single-node mode).
    cluster_active: AtomicBool,
    cluster_crowd: AtomicU32,
    cluster_finished: AtomicU32,
    counts_dirty: AtomicBool,
    round_state: Mutex<RoundState>,
    password: Mutex<Option<PasswordLock>>,
    auth_fails: Mutex<FxHashMap<IpAddr, u8>>,
    shard_counts: Box<[ShardCounts]>,
    ring: SnapshotRing,
}

impl Event {
    pub fn schedule(cap: usize, num_shards: usize) -> Result<Option<Arc<Self>>> {
        let Ok(stamp) = env::var("KAYBER_EVENT_START") else {
            return Ok(None);
        };
        let host_key = env::var("KAYBER_STREAM_KEY").ok().filter(|s| !s.is_empty());
        Self::at(cap, stamp.parse()?, num_shards, host_key).map(Some)
    }

    pub fn at(
        cap: usize,
        seconds: u64,
        num_shards: usize,
        host_key: Option<String>,
    ) -> Result<Arc<Self>> {
        let wait = Duration::from_secs(seconds)
            .checked_sub(SystemTime::now().duration_since(UNIX_EPOCH)?)
            .ok_or_else(|| anyhow::anyhow!("Event must be in the future"))?;
        ensure!(wait <= Duration::from_secs(86400) && cap <= MAX && num_shards >= 1 && num_shards <= MAX_SHARDS);
        let text = passage_at(seconds as usize);
        ensure!(text.is_ascii() && (3..255).contains(&text.len()));
        Ok(Arc::new(Self {
            path: format!("event/{seconds}"),
            is_live_stream: false,
            is_tetris: false,
            host_key,
            cap,
            slots: (0..cap).map(|_| AtomicU8::new(0)).collect(),
            joined: AtomicU32::new(0),
            finished: AtomicU32::new(0),
            has_streamer: AtomicBool::new(false),
            streamer_pos: AtomicU8::new(0),
            streamer_finish: AtomicU32::new(0),
            garbage_seq: AtomicU32::new(0),
            round_gen: AtomicU32::new(1),
            local_streamer: AtomicBool::new(false),
            cluster_active: AtomicBool::new(false),
            cluster_crowd: AtomicU32::new(0),
            cluster_finished: AtomicU32::new(0),
            counts_dirty: AtomicBool::new(false),
            round_state: Mutex::new(RoundState {
                round: 1,
                text,
                start: Some(Instant::now() + wait),
                ended: false,
                rgen: 1,
            }),
            password: Mutex::new(None),
            auth_fails: Mutex::new(FxHashMap::default()),
            shard_counts: (0..num_shards).map(|_| ShardCounts::new()).collect(),
            ring: SnapshotRing::new(),
        }))
    }

    /// Create an on-demand Live Streamer-vs-Crowd PvP event (multi-round, rematch-capable).
    pub fn live_stream(
        id: String,
        cap: usize,
        num_shards: usize,
        host_key: Option<String>,
    ) -> Result<Arc<Self>> {
        Self::live_event(format!("stream/{id}"), false, cap, num_shards, host_key)
    }

    /// Create an on-demand 100k Live Tetris Battle Royale / Streamer-vs-Chat event.
    pub fn live_tetris(
        id: String,
        cap: usize,
        num_shards: usize,
        host_key: Option<String>,
    ) -> Result<Arc<Self>> {
        Self::live_event(format!("tetris/{id}"), true, cap, num_shards, host_key)
    }

    fn live_event(
        path: String,
        is_tetris: bool,
        cap: usize,
        num_shards: usize,
        host_key: Option<String>,
    ) -> Result<Arc<Self>> {
        ensure!(cap >= 1 && cap <= MAX && num_shards >= 1 && num_shards <= MAX_SHARDS);
        Ok(Arc::new(Self {
            path,
            is_live_stream: true,
            is_tetris,
            host_key,
            cap,
            slots: (0..cap).map(|_| AtomicU8::new(0)).collect(),
            joined: AtomicU32::new(0),
            finished: AtomicU32::new(0),
            has_streamer: AtomicBool::new(true),
            streamer_pos: AtomicU8::new(0),
            streamer_finish: AtomicU32::new(0),
            garbage_seq: AtomicU32::new(0),
            round_gen: AtomicU32::new(0),
            local_streamer: AtomicBool::new(false),
            cluster_active: AtomicBool::new(false),
            cluster_crowd: AtomicU32::new(0),
            cluster_finished: AtomicU32::new(0),
            counts_dirty: AtomicBool::new(false),
            round_state: Mutex::new(RoundState {
                round: 0,
                text: "",
                start: None,
                ended: false,
                rgen: 0,
            }),
            password: Mutex::new(None),
            auth_fails: Mutex::new(FxHashMap::default()),
            shard_counts: (0..num_shards).map(|_| ShardCounts::new()).collect(),
            ring: SnapshotRing::new(),
        }))
    }

    #[inline]
    pub fn round_duration(&self) -> Duration {
        if self.is_tetris { TETRIS_ROUND } else { ROUND }
    }

    #[inline]
    pub fn record_garbage_attack(&self) -> u32 {
        self.local_streamer.store(true, Ordering::Relaxed);
        self.garbage_seq.fetch_add(1, Ordering::Relaxed).wrapping_add(1)
    }

    #[inline]
    pub fn has_local_streamer(&self) -> bool {
        self.local_streamer.load(Ordering::Relaxed) && self.has_streamer.load(Ordering::Relaxed)
    }

    #[inline]
    pub fn effective_crowd(&self) -> u32 {
        if self.cluster_active.load(Ordering::Acquire) {
            self.cluster_crowd.load(Ordering::Relaxed)
        } else {
            self.joined.load(Ordering::Relaxed)
        }
    }

    #[inline]
    pub fn effective_finished(&self) -> u32 {
        if self.cluster_active.load(Ordering::Acquire) {
            self.cluster_finished.load(Ordering::Relaxed)
        } else {
            self.finished.load(Ordering::Relaxed)
        }
    }

    /// Snapshot this edge node's local sharded histogram + metadata for 20 Hz coordinator fanout.
    pub fn local_region_report(&self) -> LocalRegionState {
        let mut counts = [0u32; 256];
        for sc in self.shard_counts.iter() {
            for p in 1..256 {
                counts[p] += sc.counts[p].load(Ordering::Relaxed);
            }
        }
        let has_local_streamer = self.has_local_streamer();
        let text_len = self
            .round_state
            .lock()
            .unwrap()
            .text
            .len()
            .min(u16::MAX as usize) as u16;
        LocalRegionState {
            counts,
            crowd: self.joined.load(Ordering::Relaxed),
            finished: self.finished.load(Ordering::Relaxed),
            has_streamer: has_local_streamer,
            streamer_pos: if has_local_streamer {
                self.streamer_pos.load(Ordering::Relaxed)
            } else {
                0
            },
            streamer_finish: if has_local_streamer {
                self.streamer_finish.load(Ordering::Relaxed)
            } else {
                0
            },
            garbage_seq: if has_local_streamer {
                self.garbage_seq.load(Ordering::Relaxed)
            } else {
                0
            },
            round_gen: self.round_gen.load(Ordering::Relaxed),
            is_tetris: self.is_tetris,
            text_len,
        }
    }

    /// Publish a global `RankSnapshot` received from the cluster coordinator into the triple-buffered
    /// ring so all local viewers and OBS telemetry seamlessly serve global ranks, crowd & streamer state.
    pub fn apply_cluster_snapshot(&self, snap: RankSnapshot, global_garbage_seq: u32) {
        self.cluster_crowd.store(snap.crowd, Ordering::Relaxed);
        self.cluster_finished.store(snap.finished, Ordering::Relaxed);
        if !self.has_local_streamer() {
            self.streamer_pos.store(snap.streamer_pos, Ordering::Relaxed);
            self.streamer_finish
                .store(snap.streamer_finish, Ordering::Relaxed);
            self.garbage_seq.store(global_garbage_seq, Ordering::Relaxed);
        }
        let now_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_millis() as u64);
        self.ring.last_publish_ms.store(now_ms, Ordering::Relaxed);
        self.ring.force_publish_with(|dst| *dst = snap);
        self.cluster_active.store(true, Ordering::Release);
    }

    pub fn is_locked(&self) -> bool {
        self.password.lock().unwrap().is_some()
    }

    pub fn set_password(&self, password: &[u8]) {
        if !self.is_live_stream {
            return;
        }
        *self.password.lock().unwrap() = PasswordLock::new(password);
        self.auth_fails.lock().unwrap().clear();
    }

    pub fn check_join_password(
        &self,
        is_streamer: bool,
        ip: Option<IpAddr>,
        password: &[u8],
    ) -> Result<(), (u8, &'static str)> {
        if !self.is_live_stream {
            return Ok(());
        }
        if is_streamer {
            if !password.is_empty() {
                self.set_password(password);
            }
            return Ok(());
        }
        let guard = self.password.lock().unwrap();
        let Some(ref lock) = *guard else {
            return Ok(());
        };
        if let Some(ip) = ip {
            let fails = self.auth_fails.lock().unwrap();
            if fails.get(&ip).copied().unwrap_or(0) >= MAX_AUTH_FAILS {
                return Err((
                    NOTICE_RATE_LIMITED,
                    "Too many wrong password attempts. Try again later.",
                ));
            }
        }
        if password.is_empty() {
            return Err((NOTICE_PASSWORD_REQUIRED, "This room requires a password."));
        }
        if !lock.verify(password) {
            if let Some(ip) = ip {
                let mut fails = self.auth_fails.lock().unwrap();
                if fails.len() < 4096 || fails.contains_key(&ip) {
                    let c = fails.entry(ip).or_insert(0);
                    *c = c.saturating_add(1);
                }
            }
            return Err((NOTICE_WRONG_PASSWORD, "Wrong password. Try again."));
        }
        Ok(())
    }

    pub fn start_time(&self) -> Option<Instant> {
        self.round_state.lock().unwrap().start
    }

    pub fn text(&self) -> &'static str {
        self.round_state.lock().unwrap().text
    }

    pub fn round_snapshot(&self) -> (u8, &'static str, Option<Instant>, bool, u32) {
        let mut rs = self.round_state.lock().unwrap();
        if !rs.ended {
            if let Some(start) = rs.start {
                if start.elapsed() >= self.round_duration() {
                    rs.ended = true;
                }
            }
        }
        (rs.round, rs.text, rs.start, rs.ended, rs.rgen)
    }

    /// Streamer starts a new round or rematch in a Live Stream Race.
    pub fn start_new_round(&self) -> Option<(u8, &'static str, Instant, u32)> {
        if !self.is_live_stream {
            return None;
        }
        let mut rs = self.round_state.lock().unwrap();
        if let Some(start) = rs.start {
            let streamer_done = self.streamer_finish.load(Ordering::Relaxed) > 0;
            if !self.is_tetris && !rs.ended && !streamer_done && start.elapsed() < ROUND {
                return None;
            }
        }
        let next_round = rs.round.wrapping_add(1).max(1);
        let text = if self.is_tetris {
            tetris_seed_at(next_round as usize)
        } else {
            passage_at(next_round as usize)
        };
        let start = Instant::now() + COUNTDOWN;
        rs.round = next_round;
        rs.text = text;
        rs.start = Some(start);
        rs.ended = false;
        rs.rgen = rs.rgen.wrapping_add(1);

        // Reset race progress cleanly for the rematch.
        let n = (self.joined.load(Ordering::Relaxed) as usize).min(self.slots.len());
        for s in &self.slots[..n] {
            s.store(0, Ordering::Relaxed);
        }
        for sc in self.shard_counts.iter() {
            sc.clear();
        }
        self.finished.store(0, Ordering::Relaxed);
        self.cluster_finished.store(0, Ordering::Relaxed);
        self.streamer_pos.store(0, Ordering::Relaxed);
        self.streamer_finish.store(0, Ordering::Relaxed);
        self.garbage_seq.store(0, Ordering::Relaxed);
        self.round_gen.store(rs.rgen, Ordering::Release);
        let crowd = self.effective_crowd();
        self.ring.force_publish_with(|snap| {
            *snap = RankSnapshot {
                crowd,
                ..RankSnapshot::default()
            };
        });
        Some((rs.round, rs.text, start, rs.rgen))
    }

    pub fn admit(&self, is_streamer: bool) -> Result<usize, &'static [u8]> {
        let now = Instant::now();
        if !self.is_live_stream {
            let start = self.start_time().unwrap();
            if now >= start || start - now > WINDOW {
                return Err(b"Join during the five minutes before the event.");
            }
        }
        if is_streamer {
            self.has_streamer.store(true, Ordering::Relaxed);
            self.local_streamer.store(true, Ordering::Relaxed);
        }
        let Ok(index) = self
            .joined
            .try_update(Ordering::Relaxed, Ordering::Relaxed, |n| {
                ((n as usize) < self.cap).then_some(n + 1)
            })
        else {
            return Err(b"Event full");
        };
        self.counts_dirty.store(true, Ordering::Relaxed);
        Ok(index as usize)
    }

    /// Hot-path position update called by shard `shard_id` for `slot_index`.
    /// Zero mutexes, zero atomic RMW on histogram!
    #[inline]
    pub fn record_progress(
        &self,
        shard_id: usize,
        slot_index: usize,
        old_pos: u8,
        new_pos: u8,
        is_streamer: bool,
        now_ms: u64,
        text_len: usize,
    ) {
        if old_pos != new_pos {
            let sc = &self.shard_counts[shard_id];
            if old_pos != 0 {
                let prev = sc.counts[old_pos as usize].load(Ordering::Relaxed);
                sc.counts[old_pos as usize].store(prev.saturating_sub(1), Ordering::Relaxed);
            }
            if new_pos != 0 {
                let prev = sc.counts[new_pos as usize].load(Ordering::Relaxed);
                sc.counts[new_pos as usize].store(prev + 1, Ordering::Relaxed);
            }
            self.slots[slot_index].store(new_pos, Ordering::Relaxed);
            self.counts_dirty.store(true, Ordering::Relaxed);
        }
        if is_streamer {
            self.has_streamer.store(true, Ordering::Relaxed);
            self.local_streamer.store(true, Ordering::Relaxed);
            self.streamer_pos.store(new_pos, Ordering::Relaxed);
        }
        if self.cluster_active.load(Ordering::Relaxed) {
            return;
        }
        // Keep exact 0 ms freshness for small crowds (<= 512) and 10 ms (100 Hz)
        // lock-free batching for massive crowds up to 100,000.
        let crowd = self.joined.load(Ordering::Relaxed);
        if crowd <= 512 {
            self.refresh_snapshot(now_ms, text_len, true);
        } else {
            let last = self.ring.last_publish_ms.load(Ordering::Relaxed);
            if now_ms >= last.saturating_add(10) {
                self.refresh_snapshot(now_ms, text_len, false);
            }
        }
    }

    #[inline]
    pub fn record_finish(&self, is_streamer: bool, finish_ms: u32) -> u32 {
        let place = self.finished.fetch_add(1, Ordering::Relaxed) + 1;
        if is_streamer {
            self.has_streamer.store(true, Ordering::Relaxed);
            self.local_streamer.store(true, Ordering::Relaxed);
            self.streamer_finish.store(finish_ms, Ordering::Relaxed);
        }
        place
    }

    pub fn refresh_snapshot(&self, now_ms: u64, text_len: usize, force: bool) {
        if self.cluster_active.load(Ordering::Relaxed) {
            return;
        }
        if !force && !self.counts_dirty.swap(false, Ordering::Relaxed) {
            return;
        }
        let with_wave = self.has_streamer.load(Ordering::Relaxed);
        let compute = |snap: &mut RankSnapshot| {
            let mut total = [0u32; 256];
            for sc in self.shard_counts.iter() {
                for p in 1..256 {
                    total[p] += sc.counts[p].load(Ordering::Relaxed);
                }
            }
            let crowd = self.joined.load(Ordering::Relaxed);
            let finished = self.finished.load(Ordering::Relaxed);
            let spos = self.streamer_pos.load(Ordering::Relaxed);
            let sfin = self.streamer_finish.load(Ordering::Relaxed);
            compute_rank_snapshot(
                &total,
                crowd,
                finished,
                with_wave,
                spos,
                sfin,
                self.is_tetris,
                text_len,
                snap,
            );
        };

        self.ring.last_publish_ms.store(now_ms, Ordering::Relaxed);
        if force {
            self.ring.force_publish_with(compute);
        } else {
            self.ring.publish_with(compute);
        }
    }

    #[inline]
    pub fn snapshot(&self) -> &RankSnapshot {
        self.ring.read()
    }

    /// Build a 10-byte v3 reliable stream progress reply in O(1) (~1 ns rank lookup!).
    #[inline]
    pub fn build_v3_reply(&self, pos: u8, serial: u16) -> ([u8; 10], [u8; 8]) {
        let snap = self.snapshot();
        let crowd = self.effective_crowd();
        let leader = snap.leader.max(pos);
        let rank = snap.ranks[pos as usize];
        let body = pack_compact(serial, pos, leader, rank, crowd);
        let mut frame = [0u8; 10];
        frame[0] = 8;
        frame[2..].copy_from_slice(&body);
        (frame, body)
    }

    /// Build a 12-byte v4 reliable Streamer-vs-Crowd PvP reply in O(1)!
    #[inline]
    pub fn build_v4_reply(&self, pos: u8, serial: u16, ended: bool) -> ([u8; 12], [u8; 10]) {
        let snap = self.snapshot();
        let crowd = self.effective_crowd();
        let leader = snap.leader.max(pos);
        let rank = snap.ranks[pos as usize];
        let spos = self.streamer_pos.load(Ordering::Relaxed);
        let sfin = self.streamer_finish.load(Ordering::Relaxed);
        let compact = pack_compact(serial, pos, leader, rank, crowd);
        let mut pvp_flags = u8::from(sfin > 0)
            | (u8::from(pos > spos) << 1)
            | (u8::from(ended) << 2);
        if self.is_tetris {
            let gseq = self.garbage_seq.load(Ordering::Relaxed);
            pvp_flags |= ((gseq & 0x0f) as u8) << 4;
        }
        let mut body = [0u8; 10];
        body[..8].copy_from_slice(&compact);
        body[8] = spos;
        body[9] = pvp_flags;
        let mut frame = [0u8; 12];
        frame[0] = 10;
        frame[2..].copy_from_slice(&body);
        (frame, body)
    }

    /// Build a 50-byte Streamer Crowd Telemetry frame (48-byte body + 2-byte len)
    /// for the 100k OBS Crowd Wave & Beat-the-Streamer scoreboard.
    pub fn build_streamer_telemetry(&self, ended: bool) -> [u8; 50] {
        let snap = self.snapshot();
        let crowd = self.effective_crowd();
        let finished = self.effective_finished();
        let mut frame = [0u8; 50];
        frame[0] = 48;
        frame[1] = 0;
        frame[2] = 0xFE; // Telemetry sentinel (normal rounds are 0..=200)
        frame[3] = u8::from(ended) | (u8::from(snap.streamer_finish > 0) << 1);
        frame[4..8].copy_from_slice(&crowd.to_le_bytes());
        frame[8..12].copy_from_slice(&finished.to_le_bytes());
        frame[12..16].copy_from_slice(&snap.beating_streamer.to_le_bytes());
        frame[16] = snap.leader;
        frame[17] = snap.median;
        frame[18..50].copy_from_slice(&snap.wave);
        frame
    }
}

pub fn passage_at(index: usize) -> &'static str {
    static PASSAGES: std::sync::OnceLock<Vec<&'static str>> = std::sync::OnceLock::new();
    let list = PASSAGES.get_or_init(|| {
        serde_json::from_str(include_str!("../../passages.json")).expect("valid passages.json")
    });
    list[index % list.len()]
}

/// Deterministic 16-hex shared 7-bag Tetris piece seed strings cycled by round.
pub fn tetris_seed_at(index: usize) -> &'static str {
    const SEEDS: [&str; 16] = [
        "9e3779b97f4a7c15",
        "c2b2ae3d27d4eb4f",
        "165667b19e3779f9",
        "85ebca77c2b2ae63",
        "27d4eb2f165667c5",
        "a24baed4963ee407",
        "9fb21c651e98df25",
        "d1b54a32d192ed03",
        "6c62272e07bb0142",
        "bf58476d1ce4e5b9",
        "94d049bb133111eb",
        "ff51afd7ed558ccd",
        "c4ceb9fe1a85ec53",
        "3c79ac492ba7b653",
        "1c69b3f74ac4ae35",
        "7e75eed1a2b3c4d5",
    ];
    SEEDS[index % SEEDS.len()]
}

/// Pack compact 8-byte audience standings directly without intermediate 13-byte array.
/// Rank and crowd each use 17 bits (up to 131,071); serial uses 14 bits.
#[inline]
pub fn pack_compact(serial: u16, pos: u8, leader: u8, rank: u32, crowd: u32) -> [u8; 8] {
    let s = serial.to_le_bytes();
    let r = rank.to_le_bytes();
    let c = crowd.to_le_bytes();
    [
        s[0],
        (s[1] & 0x3f) | ((r[2] & 1) << 6) | ((c[2] & 1) << 7),
        pos,
        leader,
        r[0],
        r[1],
        c[0],
        c[1],
    ]
}

/// Legacy v1 13-byte standings packet encoder (kept for v1 clients & unit tests).
#[inline]
pub fn pack_v1(serial: u16, pos: u8, leader: u8, rank: u32, crowd: u32) -> [u8; 13] {
    let mut data = [0u8; 13];
    data[0] = 1;
    data[1..3].copy_from_slice(&serial.to_le_bytes());
    data[3] = pos;
    data[4] = leader;
    data[5..9].copy_from_slice(&rank.to_le_bytes());
    data[9..].copy_from_slice(&crowd.to_le_bytes());
    data
}

#[cfg(test)]
pub fn compact(p: &[u8; 13]) -> [u8; 8] {
    [
        p[1],
        (p[2] & 0x3f) | ((p[7] & 1) << 6) | ((p[11] & 1) << 7),
        p[3],
        p[4],
        p[5],
        p[6],
        p[9],
        p[10],
    ]
}

/// Standalone Board preserved for deterministic single-threaded ranking verification.
#[cfg(test)]
pub struct Board {
    pub counts: [u32; 256],
    pub leader: u8,
}

#[cfg(test)]
impl Board {
    pub fn new() -> Self {
        Self {
            counts: [0; 256],
            leader: 0,
        }
    }

    pub fn update(&mut self, old: u8, new: u8) {
        if old == new {
            return;
        }
        if old != 0 {
            self.counts[old as usize] -= 1;
        }
        if new != 0 {
            self.counts[new as usize] += 1;
        }
        self.leader = self.leader.max(new);
        while self.leader > 0 && self.counts[self.leader as usize] == 0 {
            self.leader -= 1;
        }
    }

    pub fn packet(&self, pos: u8, crowd: u32, serial: u16) -> [u8; 13] {
        let rank = 1 + self.counts[pos as usize + 1..=self.leader as usize]
            .iter()
            .sum::<u32>();
        pack_v1(serial, pos, self.leader, rank, crowd)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn live_ranks_follow_ties_backspaces_and_leader_changes() {
        let mut board = Board::new();
        let mut slots = [0; 5];
        for (i, pos) in [
            (0, 3),
            (1, 1),
            (2, 3),
            (4, 2),
            (2, 255),
            (2, 0),
            (0, 1),
            (4, 0),
            (1, 0),
            (0, 0),
        ] {
            board.update(slots[i], pos);
            slots[i] = pos;
            for &p in &slots {
                let rank = 1 + slots.iter().filter(|&&s| s > p).count() as u32;
                let data = board.packet(p, 5, 42);
                assert_eq!(&data[..5], &[1, 42, 0, p, *slots.iter().max().unwrap()]);
                assert_eq!(&data[5..9], &rank.to_le_bytes());
                assert_eq!(&data[9..], &5u32.to_le_bytes());
            }
        }
    }

    #[test]
    fn compact_rank_encodes_high_bits_and_serial() {
        let mut board = Board::new();
        board.counts[1] = 99_999;
        board.leader = 1;
        assert_eq!(
            compact(&board.packet(0, 100_000, 0x3fff)),
            [255, 255, 0, 1, 160, 134, 160, 134]
        );
        assert_eq!(
            pack_compact(0x3fff, 0, 1, 100_000, 100_000),
            [255, 255, 0, 1, 160, 134, 160, 134]
        );
        assert_eq!(
            compact(&board.packet(0, 100_000, 485)),
            [229, 193, 0, 1, 160, 134, 160, 134]
        );
        assert_eq!(
            compact(&board.packet(1, 100_000, 485)),
            [229, 129, 1, 1, 1, 0, 160, 134]
        );
    }

    #[test]
    fn sharded_event_ranks_and_streamer_pvp_wave() -> Result<()> {
        let event = Event::live_stream("test1234".into(), 100_000, 8, None)?;
        let (round, text, _start, _gen) = event.start_new_round().unwrap();
        assert_eq!(round, 1);
        assert!(text.len() > 20);
        // Admit streamer + 1000 viewers across 8 shards.
        let s_slot = event.admit(true).unwrap();
        event.record_progress(0, s_slot, 0, 50, true, 10, text.len());
        for i in 0..1000 {
            let slot = event.admit(false).unwrap();
            let pos = if i < 200 { 60 } else { 30 };
            event.record_progress(i % 8, slot, 0, pos, false, 10, text.len());
        }
        event.refresh_snapshot(20, text.len(), true);
        let snap = event.snapshot();
        assert_eq!(snap.crowd, 1001);
        assert_eq!(snap.leader, 60);
        assert_eq!(snap.streamer_pos, 50);
        assert_eq!(snap.beating_streamer, 200);
        assert_eq!(snap.streamer_rank, 201);
        assert_eq!(snap.ranks[60], 1);
        assert_eq!(snap.ranks[30], 202);
        let (v4, _) = event.build_v4_reply(60, 1, false);
        assert_eq!(v4[0], 10);
        assert_eq!(v4[10], 50); // streamer pos
        assert_eq!(v4[11] & 2, 2); // ahead of streamer
        let telem = event.build_streamer_telemetry(false);
        assert_eq!(telem[0], 48);
        assert_eq!(telem[2], 0xFE);
        assert_eq!(u32::from_le_bytes(telem[12..16].try_into().unwrap()), 200);
        Ok(())
    }

    #[test]
    fn live_tetris_seeds_garbage_nibble_and_rematch() -> Result<()> {
        let ev = Event::live_tetris("0123456789abcdef".into(), 100_000, 8, None)?;
        assert!(ev.is_live_stream);
        assert!(ev.is_tetris);
        assert_eq!(ev.path, "tetris/0123456789abcdef");
        assert_eq!(ev.round_duration(), TETRIS_ROUND);

        // Solo streamer can start immediately (1 player).
        let s_slot = ev.admit(true).unwrap();
        let (r1, seed1, _, g1) = ev.start_new_round().unwrap();
        assert_eq!(r1, 1);
        assert_eq!(g1, 1);
        assert_eq!(seed1.len(), 16);
        assert!(seed1.bytes().all(|b| b.is_ascii_hexdigit()));
        assert_eq!(ev.round_snapshot().1, seed1);

        let v_slot = ev.admit(false).unwrap();
        ev.record_progress(0, s_slot, 0, 42, true, 10, seed1.len());
        ev.record_progress(1, v_slot, 0, 120, false, 10, seed1.len());
        ev.refresh_snapshot(20, seed1.len(), true);
        let snap = ev.snapshot();
        assert_eq!(snap.leader, 120);
        assert_eq!(snap.ranks[120], 1);
        assert_eq!(snap.ranks[42], 2);
        // Crowd wave spans up to leader (120), not truncated at 16-byte seed length.
        assert!(snap.wave[31] > 0);

        // Initial garbage nibble is 0.
        let (_, body0) = ev.build_v4_reply(120, 1, false);
        assert_eq!(body0[9] >> 4, 0);
        assert_eq!(body0[9] & 2, 2); // beating streamer

        // Streamer garbage attacks increment low 4-bit nibble in reply[9] >> 4.
        for expected in 1u32..=18 {
            assert_eq!(ev.record_garbage_attack(), expected);
            let (frame, body) = ev.build_v4_reply(120, expected as u16 + 1, false);
            assert_eq!(frame[0], 10);
            assert_eq!(body[9] >> 4, (expected & 0x0f) as u8);
            assert_eq!(frame[11] >> 4, (expected & 0x0f) as u8);
        }

        // Streamer can start rematch anytime in Tetris; resets garbage_seq & advances seed.
        let (r2, seed2, _, g2) = ev.start_new_round().unwrap();
        assert_eq!(r2, 2);
        assert_eq!(g2, 2);
        assert_ne!(seed1, seed2);
        assert_eq!(ev.garbage_seq.load(Ordering::Relaxed), 0);
        let (_, body_r2) = ev.build_v4_reply(0, 1, false);
        assert_eq!(body_r2[9] >> 4, 0);

        // Non-tetris stream leaves upper nibble of reply[9] at 0.
        let typing = Event::live_stream("fedcba9876543210".into(), 64, 2, None)?;
        typing.record_garbage_attack();
        let (_, tbody) = typing.build_v4_reply(5, 1, false);
        assert_eq!(tbody[9] >> 4, 0);
        Ok(())
    }

    #[test]
    fn audience_capacity() {
        for n in [50_000, 100_000] {
            let event = Event::live_stream("cap".into(), n, 8, None).unwrap();
            let (_, text, _, _) = event.start_new_round().unwrap();
            for _ in 0..n {
                event.admit(false).unwrap();
            }
            let mut pos_arr = vec![0u8; n];
            let start = Instant::now();
            for tick in 1..=180u16 {
                for i in 0..n {
                    let old = pos_arr[i];
                    let pos = ((i + tick as usize) % 100) as u8;
                    event.record_progress(i % 8, i, old, pos, false, tick as u64 * 1000, text.len());
                    pos_arr[i] = pos;
                }
                event.refresh_snapshot(tick as u64 * 1000 + 5, text.len(), true);
                let snap = event.snapshot();
                for i in 0..n {
                    let pos = pos_arr[i];
                    let p = pack_compact(tick, pos, snap.leader, snap.ranks[pos as usize], n as u32);
                    let rank = u16::from_le_bytes([p[4], p[5]]) as usize
                        | ((p[1] as usize & 64) << 10);
                    let crowd = u16::from_le_bytes([p[6], p[7]]) as usize
                        | ((p[1] as usize & 128) << 9);
                    assert_eq!(rank, 1 + (99 - pos as usize) * (n / 100));
                    assert_eq!(crowd, n);
                }
            }
            eprintln!(
                "{n} players, 180 sharded O(1) ranking passes: {:?}",
                start.elapsed()
            );
        }
    }
}
