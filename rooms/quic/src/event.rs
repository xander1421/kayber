// A scheduled audience race. One fixed roster, no per-player fan-out or database.
use super::*;
use std::sync::atomic::{AtomicU8, AtomicU32, Ordering::Relaxed};
use std::time::{SystemTime, UNIX_EPOCH};
use tokio::sync::watch;

const MAX: usize = 100_000;
const WINDOW: Duration = Duration::from_secs(300);
pub struct Event {
    pub path: String,
    start: Instant,
    text: &'static str,
    slots: Box<[AtomicU8]>,
    joined: AtomicU32,
    finished: AtomicU32,
    boards: Box<[watch::Sender<Arc<Board>>]>,
}
struct Board {
    positions: Box<[u8]>,
    packets: [[u8; 13]; 256],
    compact: [[u8; 8]; 256],
    leader: u8,
    tick: u16,
}
impl Board {
    fn scan(slots: &[AtomicU8], tick: u16) -> Self {
        let mut counts = [0u32; 256];
        let mut leader = 0;
        // Rank and position must refer to the same tick, even for the last cohort.
        let positions = slots
            .iter()
            .map(|slot| {
                let pos = slot.load(Relaxed);
                counts[pos as usize] += 1;
                leader = leader.max(pos);
                pos
            })
            .collect();
        // Tied racers share a packet. Encode each possible position once per tick.
        let mut packets = [[0u8; 13]; 256];
        let mut compact = [[0; 8]; 256];
        let mut rank = 1u32;
        for (pos, data) in packets.iter_mut().enumerate().rev() {
            data[0] = 1;
            data[1..3].copy_from_slice(&tick.to_le_bytes());
            data[3] = pos as u8;
            data[4] = leader;
            data[5..9].copy_from_slice(&rank.to_le_bytes());
            data[9..].copy_from_slice(&(slots.len() as u32).to_le_bytes());
            // Two high bits of the serial carry bit 16 of rank and attendance.
            // At most 485 ticks and 100,000 entrants per scheduled race.
            let tag = tick | ((rank >> 16) as u16) << 14 | ((slots.len() >> 16) as u16) << 15;
            let b = &mut compact[pos];
            b[..2].copy_from_slice(&tag.to_le_bytes());
            b[2] = pos as u8;
            b[3] = leader;
            b[4..6].copy_from_slice(&(rank as u16).to_le_bytes());
            b[6..8].copy_from_slice(&(slots.len() as u16).to_le_bytes());
            rank += counts[pos];
        }
        Self {
            positions,
            compact,
            packets,
            leader,
            tick,
        }
    }
    fn packet(&self, pos: u8) -> [u8; 13] {
        self.packets[pos as usize]
    }
}

// Bytes 1 and 2 are the snapshot serial. Refresh unchanged standings
// periodically so a lost datagram cannot leave a client stale indefinitely.
fn needs_update(previous: &[u8; 13], packet: &[u8; 13]) -> bool {
    let tick = |p: &[u8; 13]| u16::from_le_bytes([p[1], p[2]]);
    previous[3..] != packet[3..] || tick(packet).wrapping_sub(tick(previous)) >= 3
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
        let empty = Arc::new(Board::scan(&[], 0));
        let e = Arc::new(Self {
            path: format!("event/{seconds}"),
            start: Instant::now() + wait,
            text,
            slots: (0..cap).map(|_| AtomicU8::new(0)).collect(),
            joined: AtomicU32::new(0),
            finished: AtomicU32::new(0),
            boards: (0..cap.div_ceil(256).clamp(1, 80))
                .map(|_| watch::channel(empty.clone()).0)
                .collect(),
        });
        let event = e.clone();
        tokio::spawn(async move {
            // Align snapshots to race seconds even when the server starts mid-lobby.
            let remaining = event.start.saturating_duration_since(Instant::now());
            let first = event.start - WINDOW.min(Duration::from_secs(remaining.as_secs()));
            let mut cadence = tokio::time::interval_at(first.into(), Duration::from_secs(1));
            let mut last_count = 0;
            cadence.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            for tick in 1..=485 {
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
                if now.into_std() >= event.start && event.finished.load(Relaxed) as usize == n {
                    break;
                }
                if n > 0 {
                    // One shared ranking. Pace fan-out to avoid a burst of simultaneous QUIC ACKs.
                    let board = Arc::new(Board::scan(&event.slots[..n], tick));
                    for (group, tx) in event.boards.iter().enumerate() {
                        if group > 0 && !ended {
                            tokio::time::sleep_until(
                                now + Duration::from_millis(10 * group as u64),
                            )
                            .await;
                        }
                        tx.send_replace(board.clone());
                    }
                }
                if ended {
                    break;
                }
            }
        });
        Ok(e)
    }

    pub async fn join(&self, conn: Connection) -> Result<()> {
        let (mut tx, mut rx) = timeout(Duration::from_secs(8), conn.accept_bi()).await??;
        let binary = binary_client(&mut rx).await?;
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
        let slot = &self.slots[index as usize];
        let mut updates = self.boards[index as usize % self.boards.len()].subscribe();
        let mut last_sent = [0; 13];
        let mut seq = 0;
        let mut count = 0;
        let mut window = Instant::now();
        let mut place = 0;
        let mut finish = 0;
        let mut publish = true;
        loop {
            if publish {
                let (tick, leader) = {
                    let board = updates.borrow_and_update();
                    (board.tick, board.leader)
                };
                let ended = self.start.elapsed() >= ROUND || finish > 0;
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
                _=conn.closed()=>break,
                changed=updates.changed()=>{
                    changed?;
                    if self.start.elapsed()>=ROUND {publish=true;continue}
                    let (packet, compact) = {
                        let board = updates.borrow_and_update();
                        // A connection can join after this snapshot was taken.
                        let Some(&pos) = board.positions.get(index as usize) else { continue };
                        (board.packet(pos), board.compact[pos as usize])
                    };
                    if needs_update(&last_sent, &packet) {
                        conn.send_datagram(if binary { &compact[..] } else { &packet[..] })?;
                        last_sent = packet;
                    }
                    continue
                }
                op=rx.read_u8()=>{
                    ensure!(op?==3);
                    let mut packet=[0;4];
                    rx.read_exact(&mut packet).await?;
                    (packet,true)
                }
                d=conn.receive_datagram()=>{
                    let d=d?;
                    if binary {
                        let [lo,hi,pos] = <[u8;3]>::try_from(&d[..])?;
                        ([1,lo,hi,pos],false)
                    } else {
                        (<[u8;4]>::try_from(&d[..])?,false)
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
            slot.store(pos, Relaxed);
            seq = serial;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn ranks_ties_and_packet_size() {
        let slots = [3, 1, 3, 0, 2].map(AtomicU8::new);
        let b = Board::scan(&slots, 42);
        assert_eq!(b.leader, 3);
        assert_eq!([0, 1, 2, 3].map(|pos| b.packet(pos)[5]), [5, 4, 3, 1]);
        assert_eq!(b.packet(1), [1, 42, 0, 1, 3, 4, 0, 0, 0, 5, 0, 0, 0]);
    }
    #[test]
    fn compact_rank_encodes_high_bits_and_serial() {
        let slots: Vec<_> = (0..MAX).map(|i| AtomicU8::new(u8::from(i > 0))).collect();
        let board = Board::scan(&slots, 485);
        assert_eq!(board.compact[0], [229, 193, 0, 1, 160, 134, 160, 134]);
        assert_eq!(board.compact[1], [229, 129, 1, 1, 1, 0, 160, 134]);
    }

    #[test]
    fn unchanged_standings_refresh_after_three_ticks() {
        let previous = [1, 255, 0, 3, 9, 4, 0, 0, 0, 8, 0, 0, 0];
        let mut next = previous;
        next[1..3].copy_from_slice(&256u16.to_le_bytes());
        assert!(!needs_update(&previous, &next));
        for i in 3..13 {
            next[i] += 1;
            assert!(needs_update(&previous, &next));
            next[i] -= 1;
        }
        next[1] = 2;
        assert!(needs_update(&previous, &next));
    }

    #[test]
    fn delayed_sends_use_the_position_that_was_ranked() {
        let slots = [3, 1].map(AtomicU8::new);
        let board = Board::scan(&slots, 1);
        slots[1].store(4, Relaxed);
        assert_eq!(board.positions[1], 1);
        assert_eq!(board.packet(board.positions[1])[5], 2);
        let next = Board::scan(&slots, 2);
        assert_eq!(next.packet(next.positions[1])[5], 1);
    }

    #[test]
    fn cached_packets_match_naive_rank_for_every_position() {
        let slots = [0, 0, 13, 13, 180, 254, 255].map(AtomicU8::new);
        let board = Board::scan(&slots, 513);
        for pos in 0..=u8::MAX {
            let p = board.packet(pos);
            let rank = 1 + slots.iter().filter(|s| s.load(Relaxed) > pos).count() as u32;
            assert_eq!(&p[..5], &[1, 1, 2, pos, 255]);
            assert_eq!(&p[5..9], &rank.to_le_bytes());
            assert_eq!(&p[9..], &7u32.to_le_bytes());
        }
    }

    #[test]
    fn hundred_thousand_racers() {
        let slots: Vec<_> = (0..MAX).map(|_| AtomicU8::new(0)).collect();
        let start = Instant::now();
        for tick in 1..=180 {
            for (i, s) in slots.iter().enumerate() {
                s.store(((i + tick) % 100) as u8, Relaxed)
            }
            let b = Board::scan(&slots, tick as u16);
            assert_eq!(&b.packet(1)[5..9], &98_001u32.to_le_bytes());
            for s in &slots {
                std::hint::black_box(b.packet(s.load(Relaxed)));
            }
        }
        eprintln!(
            "180 ticks, 100k players, including packet construction: {:?}",
            start.elapsed()
        );
    }
}

#[cfg(test)]
#[path = "load.rs"]
mod load;
