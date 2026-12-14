// A scheduled audience race. One fixed roster, no per-player fan-out or database.
use super::*;
use std::sync::Weak;
use std::sync::atomic::{AtomicU8, AtomicU32, Ordering::Relaxed};
use std::time::{SystemTime, UNIX_EPOCH};

pub(super) const MAX: usize = 100_000;
const WINDOW: Duration = Duration::from_secs(300);
pub struct Event {
    pub path: String,
    start: Instant,
    text: &'static str,
    slots: Box<[AtomicU8]>,
    joined: AtomicU32,
    finished: AtomicU32,
    broadcast: Mutex<Broadcast>,
}

#[derive(Default)]
struct Recipient {
    conn: Weak<Connection>,
    binary: bool,
    serial: u16,
    sent_ms: Option<u32>,
    last: [u8; 13],
}

struct Broadcast {
    board: Board,
    recipients: Box<[Recipient]>,
}

const GROUP_MS: u64 = 10;
fn group_count(cap: usize) -> usize {
    cap.div_ceil(256).clamp(1, 80)
}

impl Broadcast {
    fn send(&mut self, index: usize, pos: u8, crowd: u32, ms: u32, fallback: bool) {
        let r = &mut self.recipients[index];
        // Leave a little jitter allowance for the next 1 Hz input. Idle
        // players still receive standings even when they stop sending.
        if fallback && r.sent_ms.is_some_and(|last| ms.saturating_sub(last) < 1050) {
            return;
        }
        let Some(conn) = r.conn.upgrade() else { return };
        let serial = r.serial + 1;
        let packet = self.board.packet(pos, crowd, serial);
        if packet[3..] == r.last[3..]
            && r.sent_ms.is_some_and(|last| ms.saturating_sub(last) < 3000)
        {
            return;
        }
        let result = if r.binary {
            conn.send_datagram(compact(&packet))
        } else {
            conn.send_datagram(packet)
        };
        if result.is_ok() {
            r.last = packet;
            r.serial = serial;
            r.sent_ms = Some(ms);
        }
    }
}

// Counts above a position determine its rank. Zero never contributes,
// so joining or leaving the starting line needs no roster-wide update.
struct Board {
    counts: [u32; 256],
    leader: u8,
}
impl Board {
    fn new() -> Self {
        Self {
            counts: [0; 256],
            leader: 0,
        }
    }

    fn update(&mut self, old: u8, new: u8) {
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

    fn packet(&self, pos: u8, crowd: u32, serial: u16) -> [u8; 13] {
        let rank = 1 + self.counts[pos as usize + 1..=self.leader as usize]
            .iter()
            .sum::<u32>();
        let mut data = [0; 13];
        data[0] = 1;
        data[1..3].copy_from_slice(&serial.to_le_bytes());
        data[3] = pos;
        data[4] = self.leader;
        data[5..9].copy_from_slice(&rank.to_le_bytes());
        data[9..].copy_from_slice(&crowd.to_le_bytes());
        data
    }
}

// Rank and crowd each use 17 bits. The 14-bit per-player serial fits
// even at eight inputs/second plus fallback sends for the whole event.
fn compact(p: &[u8; 13]) -> [u8; 8] {
    [
        p[1],
        p[2] | (p[7] << 6) | (p[11] << 7),
        p[3],
        p[4],
        p[5],
        p[6],
        p[9],
        p[10],
    ]
}

impl Event {
    pub fn schedule(cap: usize) -> Result<Option<Arc<Self>>> {
        let Ok(stamp) = env::var("KAYBER_EVENT_START") else {
            return Ok(None);
        };
        Self::at(cap, stamp.parse()?).map(Some)
    }

    fn at(cap: usize, seconds: u64) -> Result<Arc<Self>> {
        let wait = Duration::from_secs(seconds)
            .checked_sub(SystemTime::now().duration_since(UNIX_EPOCH)?)
            .ok_or_else(|| anyhow::anyhow!("Event must be in the future"))?;
        ensure!(wait <= Duration::from_secs(86400) && cap <= MAX);
        let passages: Vec<&str> = serde_json::from_str(include_str!("../../passages.json"))?;
        let text = passages[seconds as usize % passages.len()];
        ensure!(text.is_ascii() && (3..256).contains(&text.len()));
        let groups = group_count(cap);
        let e = Arc::new(Self {
            path: format!("event/{seconds}"),
            start: Instant::now() + wait,
            text,
            slots: (0..cap).map(|_| AtomicU8::new(0)).collect(),
            joined: AtomicU32::new(0),
            finished: AtomicU32::new(0),
            broadcast: Mutex::new(Broadcast {
                board: Board::new(),
                recipients: (0..cap).map(|_| Recipient::default()).collect(),
            }),
        });
        let event = e.clone();
        tokio::spawn(async move {
            // Align snapshots to race seconds even when the server starts mid-lobby.
            let remaining = event.start.saturating_duration_since(Instant::now());
            let first = event.start - WINDOW.min(Duration::from_secs(remaining.as_secs()));
            let mut cadence = tokio::time::interval_at(first.into(), Duration::from_secs(1));
            let mut last_count = 0;
            cadence.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            for _ in 1..=485 {
                let now = cadence.tick().await;
                let ended = event.start.elapsed() >= ROUND;
                let n = event.joined.load(Relaxed) as usize;
                // Clients count down locally. Only refresh changed attendance every
                // five seconds in the lobby. QUIC keeps quiet connections alive.
                if now.into_std() < event.start {
                    let left = event.start.duration_since(now.into()).as_secs();
                    if n == last_count || !left.is_multiple_of(5) {
                        continue;
                    }
                    last_count = n;
                }
                if ended
                    || (now.into_std() >= event.start && event.finished.load(Relaxed) as usize == n)
                {
                    break;
                }
                for group in 0..groups.min(n) {
                    if group > 0 {
                        tokio::time::sleep_until(
                            now + Duration::from_millis(GROUP_MS * group as u64),
                        )
                        .await;
                    }
                    let ms = event.start.elapsed().as_millis() as u32;
                    let mut broadcast = event.broadcast.lock().unwrap();
                    for i in (group..n).step_by(groups) {
                        broadcast.send(i, event.slots[i].load(Relaxed), n as u32, ms, ms > 0);
                    }
                }
            }
        });
        Ok(e)
    }

    pub async fn join(&self, conn: Connection) -> Result<()> {
        let (mut tx, mut rx) = timeout(Duration::from_secs(8), conn.accept_bi()).await??;
        let version = client_version(&mut rx, true).await?;
        let binary = version >= BINARY;
        let stream = version == STREAM_EVENT;
        let now = Instant::now();
        if now >= self.start || self.start - now > WINDOW {
            conn.close(
                1u32.into(),
                b"Join during the five minutes before the event.",
            );
            return Ok(());
        }
        let Ok(index) = self.joined.try_update(Relaxed, Relaxed, |n| {
            ((n as usize) < self.slots.len()).then_some(n + 1)
        }) else {
            conn.close(1u32.into(), b"Event full");
            return Ok(());
        };
        let index = index as usize;
        let slot = &self.slots[index];
        // The roster must not keep disconnected players' QUIC connections alive.
        let conn = Arc::new(conn);
        self.broadcast.lock().unwrap().recipients[index] = Recipient {
            conn: Arc::downgrade(&conn),
            binary,
            ..Recipient::default()
        };
        let deadline = (self.start + ROUND).into();
        let timer = tokio::time::sleep_until(deadline);
        tokio::pin!(timer);
        let mut seq = 0;
        let mut count = 0;
        let mut window = Instant::now();
        let mut place = 0;
        let mut finish = 0;
        let mut publish = true;
        loop {
            if publish {
                let ended = self.start.elapsed() >= ROUND || finish > 0;
                let (tick, leader) = {
                    let mut broadcast = self.broadcast.lock().unwrap();
                    if ended {
                        broadcast.recipients[index].conn = Weak::new();
                    }
                    (broadcast.recipients[index].serial, broadcast.board.leader)
                };
                let elapsed = if self.start > Instant::now() {
                    -(self
                        .start
                        .saturating_duration_since(Instant::now())
                        .as_millis() as i64)
                } else {
                    self.start.elapsed().as_millis() as i64
                };
                let state = Snapshot {
                    round: 1,
                    me: 1,
                    serial: tick,
                    crowd: Some(self.joined.load(Relaxed)),
                    place: Some(place),
                    elapsed,
                    text: self.text,
                    ended,
                    players: &[
                        PlayerState {
                            id: 1,
                            pos: slot.load(Relaxed),
                            finish,
                        },
                        PlayerState {
                            id: 2,
                            pos: leader,
                            finish: 0,
                        },
                    ],
                };
                tx.write_all(&state.encode(binary, !ended)).await?;
                if ended {
                    tx.finish().await?;
                    return Ok(());
                }
                publish = false;
            }
            let (data, reliable) = tokio::select! {
                biased;
                _ = &mut timer => {
                    publish = true;
                    continue;
                }
                d = conn.receive_datagram(), if !stream => {
                    let d = d?;
                    if binary {
                        let [lo, hi, pos] = <[u8; 3]>::try_from(&d[..])?;
                        ([1, lo, hi, pos], false)
                    } else {
                        (<[u8; 4]>::try_from(&d[..])?, false)
                    }
                }
                op = rx.read_u8() => {
                    let op = op?;
                    if stream {
                        // A scheduled event has one round. QUIC provides ordering.
                        let [lo, hi] = (seq + 1u16).to_le_bytes();
                        ([1, lo, hi, op], true)
                    } else {
                        ensure!(op == 3);
                        let mut packet = [0; 4];
                        match tokio::time::timeout_at(deadline, rx.read_exact(&mut packet)).await {
                            Ok(result) => { result?; }
                            Err(_) => { publish = true; continue; }
                        }
                        (packet, true)
                    }
                }
            };
            if window.elapsed().as_secs() > 0 {
                window = Instant::now();
                count = 0
            }
            count += 1;
            ensure!(count <= 8);
            let [round, lo, hi, pos] = data;
            let serial = u16::from_le_bytes([lo, hi]);
            let Some(elapsed) = Instant::now().checked_duration_since(self.start) else {
                continue;
            };
            if elapsed >= ROUND
                || round != 1
                || serial <= seq
                || pos as usize > self.text.len()
                || pos as u128 > 2 + elapsed.as_millis() / 30
            {
                continue;
            }
            if pos as usize == self.text.len() {
                if !reliable {
                    continue;
                }
                place = self.finished.fetch_add(1, Relaxed) + 1;
                finish = elapsed.as_millis() as u32;
                publish = true;
            }
            seq = serial;
            let reply = {
                let mut broadcast = self.broadcast.lock().unwrap();
                broadcast.board.update(slot.swap(pos, Relaxed), pos);
                let crowd = self.joined.load(Relaxed);
                let ms = elapsed.as_millis() as u32;
                if stream && !publish {
                    let next = broadcast.recipients[index].serial + 1;
                    let packet = broadcast.board.packet(pos, crowd, next);
                    let r = &mut broadcast.recipients[index];
                    r.serial = next;
                    r.sent_ms = Some(ms);
                    r.last = packet;
                    let mut frame = [0; 10];
                    frame[0] = 8;
                    frame[2..].copy_from_slice(&compact(&packet));
                    Some(frame)
                } else {
                    if !reliable {
                        broadcast.send(index, pos, crowd, ms, false);
                    }
                    None
                }
            };
            // Never hold the shared ranking lock while waiting on a slow peer.
            if let Some(frame) = reply {
                tokio::time::timeout_at(deadline, tx.write_all(&frame)).await??;
            }
        }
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
        // Serial numbers can now exceed the original 485 snapshot ticks.
        assert_eq!(
            compact(&board.packet(0, 100_000, 0x3fff)),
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
    fn audience_capacity() {
        for n in [50_000, 100_000] {
            let mut board = Board::new();
            let mut slots = vec![0; n];
            let start = Instant::now();
            for tick in 1..=180u16 {
                for (i, old) in slots.iter_mut().enumerate() {
                    let pos = ((i + tick as usize) % 100) as u8;
                    board.update(*old, pos);
                    *old = pos;
                    std::hint::black_box(compact(&board.packet(pos, n as u32, tick)));
                }
                let groups = group_count(n);
                let mut count = 0;
                for group in 0..groups {
                    for i in (group..n).step_by(groups) {
                        count += 1;
                        let pos = slots[i];
                        let p = compact(&board.packet(pos, n as u32, tick));
                        let rank = u16::from_le_bytes([p[4], p[5]]) as usize
                            | ((p[1] as usize & 64) << 10);
                        let crowd = u16::from_le_bytes([p[6], p[7]]) as usize
                            | ((p[1] as usize & 128) << 9);
                        assert_eq!(rank, 1 + (99 - pos as usize) * (n / 100));
                        assert_eq!(crowd, n);
                    }
                }
                assert_eq!(count, n);
            }
            eprintln!(
                "{n} players, 180 live ranking and fallback passes: {:?}",
                start.elapsed()
            );
        }
    }
}

#[cfg(test)]
#[path = "load.rs"]
mod load;
