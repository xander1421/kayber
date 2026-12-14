use crate::{
    BINARY, HELLO_AUTH, LIMIT, LiveStreamMap, MAX_AUTH_FAILS, MAX_PASSWORD_LEN, NOTICE_BANNED,
    NOTICE_KICKED, NOTICE_PASSWORD_REQUIRED, NOTICE_RATE_LIMITED, NOTICE_ROOM_UNAVAILABLE,
    NOTICE_WRONG_PASSWORD, OP_BAN, OP_KICK, OP_SET_PASSWORD, OP_STREAM_PASSWORD, OP_STREAM_START,
    OP_UNBAN, PasswordLock, PlayerState, STREAM_EVENT, STREAM_PVP, Snapshot, encode_ban_list,
    encode_notice,
    event::{
        COUNTDOWN, Event, OP_ROOM_TETRIS_ATTACK, OP_TETRIS_ATTACK, OP_TETRIS_TOPOUT, ROUND,
        TETRIS_MAX_POS, TETRIS_ROUND, passage_at, tetris_seed_at,
    },
    h3::{H3Conn, H3Event, H3Static},
    net::{Epoll, EventFd, ShardCidGenerator, UdpBatch, bind_shard_sockets},
    slim_quic::{
        MIN_SHORT_RX_LEN, OverflowTx, SLIM_FLAG_ENDED, SLIM_FLAG_FIN_QUEUED, SlimQuicConn,
        TxFrames, encode_retransmit, encode_short_header, process_short_header,
        send_reliable_stream,
    },
    tls::{CertIdentity, SlimServerConfig, connection_tap},
};
use anyhow::Result;
use bytes::{Bytes, BytesMut};
use quinn_proto::{
    Connection, ConnectionHandle, DatagramEvent, Endpoint, EndpointConfig, Event as QuicEvent,
    ServerConfig as QuinnServerConfig, StreamEvent, TransportConfig, VarInt,
    congestion::NewRenoConfig,
};
use rand::Rng;
use rustc_hash::FxHashMap;
use slab::Slab;
use std::{
    cmp::Reverse,
    collections::BinaryHeap,
    net::{IpAddr, UdpSocket},
    os::fd::AsRawFd,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

const EVENT_IDLE_GROUP_COUNT: usize = 80;
const SLIM_PTO_GROUPS: usize = 20;
const MAX_ROOM_BANS: usize = 64;

pub enum ShardCmd {
    SendStream {
        slab_idx: usize,
        conn_seq: u64,
        data: Vec<u8>,
    },
    SendDatagram {
        slab_idx: usize,
        conn_seq: u64,
        data: [u8; 13],
    },
    CloseConn {
        slab_idx: usize,
        conn_seq: u64,
        notice_code: u8,
        reason: &'static str,
    },
    WakeBroadcast,
}

struct Racer {
    shard_id: usize,
    slab_idx: usize,
    conn_seq: u64,
    client_id: [u8; 16],
    remote_ip: IpAddr,
    binary: bool,
    sent_round: Option<u8>,
    id: u8,
    pos: u8,
    finish: u32,
    seq: u16,
}

struct BanEntry {
    ban_id: u8,
    seat_id: u8,
    client_id: [u8; 16],
    ip: Option<IpAddr>,
}

#[derive(Default)]
struct Room {
    players: Vec<Racer>,
    is_tetris: bool,
    round: u8,
    text: String,
    start: Option<Instant>,
    ended: bool,
    dirty: bool,
    serial: u16,
    password: Option<PasswordLock>,
    bans: Vec<BanEntry>,
    next_ban_id: u8,
    auth_fails: FxHashMap<IpAddr, u8>,
    last_host_id: u8,
}

impl Room {
    #[inline]
    fn round_duration(&self) -> Duration {
        if self.is_tetris { TETRIS_ROUND } else { ROUND }
    }
    fn is_banned(&self, client_id: &[u8; 16], ip: IpAddr) -> bool {
        self.bans.iter().any(|b| {
            (b.client_id != [0u8; 16] && b.client_id == *client_id) || b.ip == Some(ip)
        })
    }

    fn check_password(&mut self, ip: IpAddr, password: &[u8]) -> std::result::Result<(), (u8, &'static str)> {
        let Some(ref lock) = self.password else {
            return Ok(());
        };
        if self.auth_fails.get(&ip).copied().unwrap_or(0) >= MAX_AUTH_FAILS {
            return Err((
                NOTICE_RATE_LIMITED,
                "Too many wrong password attempts. Try again later.",
            ));
        }
        if password.is_empty() {
            return Err((NOTICE_PASSWORD_REQUIRED, "This room requires a password."));
        }
        if !lock.verify(password) {
            if self.auth_fails.len() < 256 || self.auth_fails.contains_key(&ip) {
                let c = self.auth_fails.entry(ip).or_insert(0);
                *c = c.saturating_add(1);
            }
            return Err((NOTICE_WRONG_PASSWORD, "Wrong password. Try again."));
        }
        Ok(())
    }

    fn send_bans_to_host(&self, shared: &SharedServer) {
        let Some(host) = self.players.first() else {
            return;
        };
        if !host.binary {
            return;
        }
        let entries: Vec<(u8, u8)> = self.bans.iter().map(|b| (b.ban_id, b.seat_id)).collect();
        shared.send_cmd(
            host.shard_id,
            ShardCmd::SendStream {
                slab_idx: host.slab_idx,
                conn_seq: host.conn_seq,
                data: encode_ban_list(&entries),
            },
        );
    }

    fn allocate_ban_id(&mut self) -> u8 {
        for _ in 0..255 {
            self.next_ban_id = self.next_ban_id.wrapping_add(1);
            if self.next_ban_id == 0 {
                self.next_ban_id = 1;
            }
            if self.bans.iter().all(|b| b.ban_id != self.next_ban_id) {
                return self.next_ban_id;
            }
        }
        1
    }

    fn kick(&mut self, sender_id: u8, target_id: u8, shared: &SharedServer) -> bool {
        if self.players.first().map(|p| p.id) != Some(sender_id) || target_id == sender_id {
            return false;
        }
        let Some(idx) = self.players.iter().position(|p| p.id == target_id) else {
            return false;
        };
        let target = self.players.remove(idx);
        shared.send_cmd(
            target.shard_id,
            ShardCmd::CloseConn {
                slab_idx: target.slab_idx,
                conn_seq: target.conn_seq,
                notice_code: NOTICE_KICKED,
                reason: "You were removed from the room by the host.",
            },
        );
        self.state(shared);
        true
    }

    fn ban(&mut self, sender_id: u8, target_id: u8, shared: &SharedServer) -> bool {
        if self.players.first().map(|p| p.id) != Some(sender_id) || target_id == sender_id {
            return false;
        }
        let Some(idx) = self.players.iter().position(|p| p.id == target_id) else {
            return false;
        };
        let target = self.players.remove(idx);
        let ban_ip = (!target.remote_ip.is_loopback()).then_some(target.remote_ip);
        if target.client_id != [0u8; 16] || ban_ip.is_some() {
            self.bans.retain(|b| {
                !((target.client_id != [0u8; 16] && b.client_id == target.client_id)
                    || (ban_ip.is_some() && b.ip == ban_ip))
            });
            if self.bans.len() >= MAX_ROOM_BANS {
                self.bans.remove(0);
            }
            let ban_id = self.allocate_ban_id();
            self.bans.push(BanEntry {
                ban_id,
                seat_id: target.id,
                client_id: target.client_id,
                ip: ban_ip,
            });
        }
        shared.send_cmd(
            target.shard_id,
            ShardCmd::CloseConn {
                slab_idx: target.slab_idx,
                conn_seq: target.conn_seq,
                notice_code: NOTICE_BANNED,
                reason: "You are banned from this room.",
            },
        );
        self.state(shared);
        self.send_bans_to_host(shared);
        true
    }

    fn unban(&mut self, sender_id: u8, ban_id: u8, shared: &SharedServer) -> bool {
        if self.players.first().map(|p| p.id) != Some(sender_id) {
            return false;
        }
        if ban_id == 0 {
            self.bans.clear();
        } else {
            let before = self.bans.len();
            self.bans.retain(|b| b.ban_id != ban_id);
            if self.bans.len() == before {
                return false;
            }
        }
        self.send_bans_to_host(shared);
        true
    }

    fn set_password(&mut self, sender_id: u8, password: &[u8], shared: &SharedServer) -> bool {
        if self.players.first().map(|p| p.id) != Some(sender_id) || password.len() > MAX_PASSWORD_LEN {
            return false;
        }
        self.password = PasswordLock::new(password);
        self.auth_fails.clear();
        self.state(shared);
        true
    }

    fn state(&mut self, shared: &SharedServer) {
        self.ended = self.start.is_some()
            && (if self.is_tetris {
                self.players.iter().filter(|p| p.finish == 0).count() <= 1
            } else {
                self.players.iter().all(|p| p.finish > 0)
            } || self.start.unwrap().elapsed() >= self.round_duration());
        let now = Instant::now();
        let elapsed = self.start.map_or(0, |t| {
            if t > now {
                -(t.saturating_duration_since(now).as_millis() as i64)
            } else {
                t.elapsed().as_millis() as i64
            }
        });
        let players: Vec<PlayerState> = self
            .players
            .iter()
            .map(|p| PlayerState {
                id: p.id,
                pos: p.pos,
                finish: p.finish,
            })
            .collect();
        let locked = self.password.is_some();
        for p in &mut self.players {
            let msg = Snapshot {
                players: &players,
                me: p.id,
                round: self.round,
                text: &self.text,
                elapsed,
                ended: self.ended,
                serial: self.serial,
                crowd: None,
                place: None,
                locked,
            };
            let bytes = msg.encode(p.binary, p.sent_round != Some(self.round));
            shared.send_cmd(
                p.shard_id,
                ShardCmd::SendStream {
                    slab_idx: p.slab_idx,
                    conn_seq: p.conn_seq,
                    data: bytes,
                },
            );
            p.sent_round = Some(self.round);
        }
        if let Some(host) = self.players.first() {
            let host_id = host.id;
            if host_id != self.last_host_id {
                self.last_host_id = host_id;
                if !self.bans.is_empty() {
                    self.send_bans_to_host(shared);
                }
            }
        }
    }

    fn start(&mut self, id: u8, shared: &SharedServer) {
        if self.players.first().map(|p| p.id) != Some(id)
            || self.players.len() < 2
            || (self.start.is_some() && !self.ended)
        {
            return;
        }
        let next_round = self.round.wrapping_add(1).max(1);
        self.text = if self.is_tetris {
            tetris_seed_at(next_round as usize).into()
        } else {
            passage_at(self.round as usize).into()
        };
        self.round = next_round;
        self.serial = 0;
        self.start = Some(Instant::now() + COUNTDOWN);
        self.ended = false;
        self.dirty = false;
        for p in &mut self.players {
            p.pos = 0;
            p.finish = 0;
            p.seq = 0;
        }
        self.state(shared);
    }

    fn tetris_attack(&self, sender_id: u8, lines: u8, shared: &SharedServer) -> bool {
        if !self.is_tetris || !(1..=4).contains(&lines) || self.ended {
            return false;
        }
        let Some(start) = self.start else {
            return false;
        };
        let Some(elapsed) = Instant::now().checked_duration_since(start) else {
            return false;
        };
        if elapsed >= self.round_duration() {
            return false;
        }
        if !self.players.iter().any(|p| p.id == sender_id && p.finish == 0) {
            return false;
        }
        let mut sent = false;
        for p in &self.players {
            if p.id == sender_id || p.finish > 0 {
                continue;
            }
            let data = if p.binary {
                vec![4, 0, 0xFD, OP_TETRIS_ATTACK, sender_id, lines]
            } else {
                format!("{{\"attack\":{lines},\"from\":{sender_id}}}\n").into_bytes()
            };
            shared.send_cmd(
                p.shard_id,
                ShardCmd::SendStream {
                    slab_idx: p.slab_idx,
                    conn_seq: p.conn_seq,
                    data,
                },
            );
            sent = true;
        }
        sent
    }

    fn progress(
        &mut self,
        id: u8,
        [round, lo, hi, pos]: [u8; 4],
        reliable: bool,
        shared: &SharedServer,
    ) {
        let Some(start) = self.start else { return };
        let Some(elapsed) = Instant::now().checked_duration_since(start) else {
            return;
        };
        let seq = u16::from_le_bytes([lo, hi]);
        if self.round != round || self.ended || elapsed >= self.round_duration() {
            return;
        }
        if self.is_tetris {
            if pos != OP_TETRIS_TOPOUT && pos > TETRIS_MAX_POS {
                return;
            }
        } else if pos as usize > self.text.len() || pos as u128 > 2 + elapsed.as_millis() / 30 {
            return;
        }
        let Some(p) = self.players.iter_mut().find(|p| p.id == id) else {
            return;
        };
        if seq <= p.seq || p.finish > 0 {
            return;
        }
        if self.is_tetris {
            if pos == OP_TETRIS_TOPOUT {
                if !reliable {
                    return;
                }
                p.seq = seq;
                p.finish = (elapsed.as_millis() as u32).max(1);
                self.state(shared);
            } else {
                p.seq = seq;
                p.pos = pos;
                self.dirty = true;
            }
        } else if pos as usize == self.text.len() {
            if !reliable {
                return;
            }
            p.pos = pos;
            p.finish = (elapsed.as_millis() as u32).max(1);
            self.state(shared);
        } else {
            p.seq = seq;
            p.pos = pos;
            self.dirty = true;
        }
    }

    fn flush(&mut self, shared: &SharedServer) {
        if self.ended {
            return;
        }
        if self.start.is_some_and(|s| s.elapsed() >= self.round_duration()) {
            self.state(shared);
            return;
        }
        if !self.dirty {
            return;
        }
        self.dirty = false;
        self.serial = self.serial.wrapping_add(1);
        let mut packet = [0u8; 3 + LIMIT];
        packet[0] = self.round;
        packet[1..3].copy_from_slice(&self.serial.to_le_bytes());
        for p in &self.players {
            packet[2 + p.id as usize] = p.pos;
        }
        for p in &self.players {
            shared.send_cmd(
                p.shard_id,
                ShardCmd::SendDatagram {
                    slab_idx: p.slab_idx,
                    conn_seq: p.conn_seq,
                    data: packet,
                },
            );
        }
    }
}

#[derive(Default)]
struct Lobby {
    rooms: FxHashMap<String, Room>,
    waiting: Option<String>,
    pair_seq: u64,
}

pub struct SharedServer {
    pub local: bool,
    pub cap: usize,
    pub num_shards: usize,
    pub slim_enabled: bool,
    pub active_conns: AtomicUsize,
    pub quinn_conns: AtomicUsize,
    pub slim_conns: AtomicUsize,
    pub scheduled_event: Option<Arc<Event>>,
    pub stream_key: Option<String>,
    live_streams: LiveStreamMap,
    lobby: Mutex<Lobby>,
    shard_wakes: Vec<Arc<EventFd>>,
    shard_inboxes: Vec<Mutex<Vec<ShardCmd>>>,
    stop: AtomicBool,
}

impl SharedServer {
    fn send_cmd(&self, shard_id: usize, cmd: ShardCmd) {
        self.shard_inboxes[shard_id].lock().unwrap().push(cmd);
        self.shard_wakes[shard_id].wake();
    }

    fn wake_all_shards(&self) {
        for (i, w) in self.shard_wakes.iter().enumerate() {
            self.shard_inboxes[i]
                .lock()
                .unwrap()
                .push(ShardCmd::WakeBroadcast);
            w.wake();
        }
    }

    #[cfg(test)]
    pub fn active_connections(&self) -> usize {
        self.active_conns.load(Ordering::Relaxed)
    }

    #[cfg(test)]
    pub fn print_mem_diag(&self) {
        let live_tls = crate::tls::LIVE_RUSTLS_CONNS.load(Ordering::Relaxed);
        let quinn_n = self.quinn_conns.load(Ordering::Relaxed);
        let slim_n = self.slim_conns.load(Ordering::Relaxed);
        eprintln!(
            "diag: size_of SlimQuicConn={} ConnEntry={} quinn::Connection={} H3Conn={} AppRole={} EventConn={} quinn_conns={quinn_n} slim_quic={slim_n} live_rustls_after_hs={live_tls} rx_dec_fail={} rx_gap={} rx_dup={} rtx_sent={}",
            std::mem::size_of::<SlimQuicConn>(),
            std::mem::size_of::<ConnEntry>(),
            std::mem::size_of::<Connection>(),
            std::mem::size_of::<H3Conn>(),
            std::mem::size_of::<AppRole>(),
            std::mem::size_of::<EventConn>(),
            crate::slim_quic::DIAG_RX_DEC_FAIL.load(Ordering::Relaxed),
            crate::slim_quic::DIAG_RX_GAP.load(Ordering::Relaxed),
            crate::slim_quic::DIAG_RX_DUP.load(Ordering::Relaxed),
            crate::slim_quic::DIAG_RTX_SENT.load(Ordering::Relaxed),
        );
        unsafe {
            let mi = libc::mallinfo2();
            eprintln!(
                "diag: glibc uordblks={} KiB (live) fordblks={} KiB (free-in-arenas) hblkhd={} KiB (mmap)",
                mi.uordblks / 1024,
                mi.fordblks / 1024,
                mi.hblkhd / 1024,
            );
        }
    }

    #[cfg(test)]
    pub fn shutdown(&self) {
        self.stop.store(true, Ordering::Release);
        for w in &self.shard_wakes {
            w.wake();
        }
    }
}

pub struct ServerHandle {
    #[cfg(test)]
    pub addr: std::net::SocketAddr,
    #[cfg(test)]
    pub shared: Arc<SharedServer>,
    threads: Vec<JoinHandle<()>>,
}

impl ServerHandle {
    #[cfg(test)]
    pub fn stop(mut self) {
        self.shared.shutdown();
        for t in self.threads.drain(..) {
            let _ = t.join();
        }
    }

    pub fn wait_forever(mut self) {
        for t in self.threads.drain(..) {
            let _ = t.join();
        }
    }
}

pub fn build_transport_config() -> Arc<TransportConfig> {
    let mut t = TransportConfig::default();
    t.max_concurrent_bidi_streams(4u32.into())
        .max_concurrent_uni_streams(4u32.into())
        .stream_receive_window(4096u32.into())
        .receive_window(16_384u32.into())
        .send_window(16_384)
        .crypto_buffer_size(4096)
        .datagram_receive_buffer_size(Some(512))
        .datagram_send_buffer_size(512)
        .enable_segmentation_offload(false)
        .mtu_discovery_config(None)
        .initial_mtu(1200)
        .min_mtu(1200)
        .allow_spin(false)
        .congestion_controller_factory(Arc::new(NewRenoConfig::default()))
        .initial_rtt(Duration::from_millis(50))
        .max_idle_timeout(Some(VarInt::from_u32(60_000).into()))
        .keep_alive_interval(Some(Duration::from_secs(20)));
    Arc::new(t)
}

pub fn start_server(
    bind_addr: &str,
    identity: CertIdentity,
    local: bool,
    cap: usize,
    num_shards: usize,
    scheduled_event: Option<Arc<Event>>,
    stream_key: Option<String>,
    live_streams: LiveStreamMap,
) -> Result<ServerHandle> {
    let _ = H3Static::get();
    let (sockets, _addr) = bind_shard_sockets(bind_addr, num_shards)?;
    let slim_tls = SlimServerConfig::new(identity)?;
    let transport = build_transport_config();
    let mut quinn_server = QuinnServerConfig::with_crypto(slim_tls);
    quinn_server.transport_config(transport);
    quinn_server.incoming_buffer_size(16_384);
    quinn_server.incoming_buffer_size_total(8 * 1024 * 1024);
    quinn_server.max_incoming(8192);
    let quinn_server = Arc::new(quinn_server);

    let mut wakes = Vec::with_capacity(num_shards);
    let mut inboxes = Vec::with_capacity(num_shards);
    for _ in 0..num_shards {
        wakes.push(Arc::new(EventFd::new()?));
        inboxes.push(Mutex::new(Vec::new()));
    }
    let slim_enabled = std::env::var_os("KAYBER_NO_SLIM_QUIC").is_none();
    let shared = Arc::new(SharedServer {
        local,
        cap,
        num_shards,
        slim_enabled,
        active_conns: AtomicUsize::new(0),
        quinn_conns: AtomicUsize::new(0),
        slim_conns: AtomicUsize::new(0),
        scheduled_event,
        stream_key,
        live_streams,
        lobby: Mutex::new(Lobby::default()),
        shard_wakes: wakes,
        shard_inboxes: inboxes,
        stop: AtomicBool::new(false),
    });

    let mut threads = Vec::with_capacity(num_shards);
    for (shard_id, socket) in sockets.into_iter().enumerate() {
        let shared = shared.clone();
        let quinn_server = quinn_server.clone();
        let handle = thread::Builder::new()
            .name(format!("kayber-s{shard_id}"))
            .spawn(move || {
                if let Err(err) = run_shard(shard_id, socket, quinn_server, shared) {
                    eprintln!("shard {shard_id} exited with error: {err:?}");
                }
            })?;
        threads.push(handle);
    }
    Ok(ServerHandle {
        #[cfg(test)]
        addr: _addr,
        #[cfg(test)]
        shared,
        threads,
    })
}

enum RouteTarget {
    Private { room: String },
    Event { event: Arc<Event>, is_streamer: bool },
}

enum AppRole {
    /// Connected via QUIC/H3, waiting for CONNECT headers.
    AwaitConnect,
    /// CONNECT accepted, waiting for game stream & hello (1-byte legacy or 0x05 auth hello).
    AwaitHello {
        target: RouteTarget,
        buf: [u8; 19 + MAX_PASSWORD_LEN],
        len: u8,
    },
    /// Active private 2..10-player room racer.
    Private {
        room: String,
        id: u8,
        rx_buf: [u8; 2 + MAX_PASSWORD_LEN],
        rx_len: u8,
        window_sec: u32,
        window_count: u8,
    },
    /// Active scheduled event or 100k Streamer-vs-Crowd PvP racer.
    Event(EventConn),
    /// Rejected or terminating.
    Closing,
}

struct EventConn {
    event: Arc<Event>,
    slot: usize,
    event_vec_idx: usize,
    version: u8,
    is_streamer: bool,
    round_gen: u32,
    cached_round: u8,
    cached_text: &'static str,
    cached_start: Option<Instant>,
    pos: u8,
    seq: u16,
    serial: u16,
    place: u32,
    finish: u32,
    ended: bool,
    last_sent_ms: u32,
    last_telem_ms: u32,
    last_body: [u8; 10],
    rx_buf: [u8; 5],
    rx_len: u8,
    window_sec: u32,
    window_count: u8,
    init_written_tx_pn: u64,
    init_last_tx_pn: u64,
    init_sent_at: Option<Instant>,
}

struct SlimEventEntry {
    event: Arc<Event>,
    round_gen: u32,
    round: u8,
    text: &'static str,
    start: Option<Instant>,
}

impl SlimEventEntry {
    fn new(event: Arc<Event>) -> Self {
        let (round, text, start, _, round_gen) = event.round_snapshot();
        Self {
            event,
            round_gen,
            round,
            text,
            start,
        }
    }

    #[inline]
    fn refresh(&mut self) {
        let cur = self.event.round_gen.load(Ordering::Acquire);
        if cur != self.round_gen {
            let (round, text, start, _, round_gen) = self.event.round_snapshot();
            self.round = round;
            self.text = text;
            self.start = start;
            self.round_gen = round_gen;
        }
    }
}

struct ConnEntry {
    handle: ConnectionHandle,
    conn: Connection,
    h3: H3Conn,
    app: AppRole,
    conn_seq: u64,
    remote_ip: IpAddr,
    next_timeout: Option<Instant>,
    timer_gen: u64,
    in_dirty: bool,
}

struct Shard {
    id: usize,
    socket: UdpSocket,
    endpoint: Endpoint,
    shared: Arc<SharedServer>,
    conns: Slab<ConnEntry>,
    handle_map: FxHashMap<ConnectionHandle, usize>,
    event_conns: Vec<usize>,
    streamer_slabs: Vec<usize>,
    streamer_pw_buf: FxHashMap<usize, Vec<u8>>,
    slim_quic: Vec<SlimQuicConn>,
    slim_cid_map: FxHashMap<u64, usize>,
    slim_events: Vec<SlimEventEntry>,
    slim_streamer_cids: Vec<u64>,
    slim_tx_overflow: FxHashMap<u64, OverflowTx>,
    slim_streamer_pw_buf: FxHashMap<u64, Vec<u8>>,
    slim_tx_buf: [u8; 1280],
    closing: Vec<(usize, u64, Instant)>,
    next_conn_seq: u64,
    timers: BinaryHeap<Reverse<(Instant, usize, u64)>>,
    dirty: Vec<usize>,
    batch: UdpBatch,
    tx_scratch: Vec<u8>,
    resp_scratch: Vec<u8>,
    boot: Instant,
    tick_seq: u64,
    last_tick: Instant,
    last_trim: Instant,
    last_lobby_flush: Instant,
    last_lobby_crowd: u32,
}

impl Shard {
    fn new(
        id: usize,
        socket: UdpSocket,
        quinn_server: Arc<QuinnServerConfig>,
        shared: Arc<SharedServer>,
    ) -> Self {
        let num_shards = shared.num_shards;
        let mut ep_cfg = EndpointConfig::default();
        ep_cfg.cid_generator(move || Box::new(ShardCidGenerator::new(id, num_shards)));
        let endpoint = Endpoint::new(Arc::new(ep_cfg), Some(quinn_server), false, None);
        let now = Instant::now();
        let per_shard = shared.cap.div_ceil(num_shards);
        // Add small statistical variance headroom (+10% + 64) so storage never doubles
        // when random CIDs skew slightly above exact mean.
        let initial_cap = (per_shard + per_shard / 10 + 64).min(shared.cap + 64);
        // When SlimQuicConn promotion is active, quinn-proto only holds brief in-flight
        // handshakes; reserve full capacity in compact slim_quic instead of giant Slab<ConnEntry>.
        let quinn_cap = if shared.slim_enabled {
            initial_cap.min(64)
        } else {
            initial_cap
        };
        let slim_cap = if shared.slim_enabled { initial_cap } else { 0 };
        let mut slim_events = Vec::new();
        if let Some(ref ev) = shared.scheduled_event {
            slim_events.push(SlimEventEntry::new(ev.clone()));
        }
        Self {
            id,
            socket,
            endpoint,
            shared,
            conns: Slab::with_capacity(quinn_cap),
            handle_map: FxHashMap::with_capacity_and_hasher(quinn_cap, Default::default()),
            event_conns: Vec::with_capacity(quinn_cap),
            streamer_slabs: Vec::new(),
            streamer_pw_buf: FxHashMap::default(),
            slim_quic: Vec::with_capacity(slim_cap),
            slim_cid_map: FxHashMap::with_capacity_and_hasher(slim_cap, Default::default()),
            slim_events,
            slim_streamer_cids: Vec::new(),
            slim_tx_overflow: FxHashMap::default(),
            slim_streamer_pw_buf: FxHashMap::default(),
            slim_tx_buf: [0u8; 1280],
            closing: Vec::new(),
            next_conn_seq: 1,
            timers: BinaryHeap::with_capacity(quinn_cap),
            dirty: Vec::with_capacity(256),
            batch: UdpBatch::new(),
            tx_scratch: Vec::with_capacity(2048),
            resp_scratch: Vec::with_capacity(2048),
            boot: now,
            tick_seq: 0,
            last_tick: now,
            last_trim: now,
            last_lobby_flush: now,
            last_lobby_crowd: 0,
        }
    }

    fn intern_slim_event(&mut self, ev: &Arc<Event>) -> u16 {
        for (i, e) in self.slim_events.iter().enumerate() {
            if Arc::ptr_eq(&e.event, ev) {
                return i as u16;
            }
        }
        let idx = self.slim_events.len() as u16;
        self.slim_events.push(SlimEventEntry::new(ev.clone()));
        idx
    }

    fn remove_slim_conn(&mut self, slim_idx: usize) {
        if slim_idx >= self.slim_quic.len() {
            return;
        }
        let removed = self.slim_quic.swap_remove(slim_idx);
        self.slim_cid_map.remove(&removed.local_cid);
        self.slim_tx_overflow.remove(&removed.local_cid);
        self.slim_streamer_pw_buf.remove(&removed.local_cid);
        if removed.is_streamer() {
            self.slim_streamer_cids.retain(|&cid| cid != removed.local_cid);
        }
        if let Some(moved) = self.slim_quic.get(slim_idx) {
            self.slim_cid_map.insert(moved.local_cid, slim_idx);
        }
        self.shared.slim_conns.fetch_sub(1, Ordering::Relaxed);
        self.shared.active_conns.fetch_sub(1, Ordering::Relaxed);
    }

    fn try_promote_conn(&mut self, slab_idx: usize, now: Instant) -> bool {
        if !self.shared.slim_enabled {
            return false;
        }
        let (cap, peer, game_sid, conn_sid, tx_off, rx_off, datagrams_ok) = {
            let Some(entry) = self.conns.get_mut(slab_idx) else {
                return false;
            };
            let AppRole::Event(ref mut ec) = entry.app else {
                return false;
            };
            if ec.version < STREAM_EVENT || ec.ended || ec.finish > 0 {
                return false;
            }
            if self.streamer_pw_buf.contains_key(&slab_idx) {
                return false;
            }
            if entry.conn.is_handshaking()
                || entry.conn.is_closed()
                || entry.conn.has_pending_retransmits()
            {
                return false;
            }
            let Some(gs) = entry.h3.game_stream() else {
                return false;
            };
            let Some(tap) = connection_tap(&entry.conn) else {
                return false;
            };
            let tx_next = tap.tx_pn_next();
            if ec.init_sent_at.is_none() {
                if tx_next > ec.init_written_tx_pn {
                    ec.init_sent_at = Some(now);
                    ec.init_last_tx_pn = tx_next - 1;
                } else {
                    return false;
                }
            }
            if !tap.ready_for_promotion(ec.init_last_tx_pn, ec.init_sent_at, now) {
                return false;
            }
            let Some(cap) = tap.snapshot() else {
                return false;
            };
            let gs_u64 = u64::from(gs);
            let cs_u64 = entry.h3.session_id();
            let tx_off = entry.h3.game_tx_off();
            let rx_off = entry.h3.game_rx_off();
            if gs_u64 > u32::MAX as u64
                || cs_u64 > u32::MAX as u64
                || tx_off > (u32::MAX as u64 / 2)
                || rx_off > (u32::MAX as u64 / 2)
            {
                return false;
            }
            let peer = entry.conn.remote_address();
            let datagrams_ok = entry.conn.datagrams().max_size().is_some();
            (
                cap,
                peer,
                gs_u64 as u32,
                cs_u64 as u32,
                tx_off as u32,
                rx_off as u32,
                datagrams_ok,
            )
        };

        if self.slim_cid_map.contains_key(&cap.local_cid) {
            return false;
        }

        // Evict ConnEntry from quinn-proto and Endpoint WITHOUT decrementing active_conns.
        let entry = self.conns.remove(slab_idx);
        self.handle_map.remove(&entry.handle);
        self.streamer_pw_buf.remove(&slab_idx);
        self.shared.quinn_conns.fetch_sub(1, Ordering::Relaxed);
        let _ = self
            .endpoint
            .handle_event(entry.handle, quinn_proto::EndpointEvent::drained());

        let AppRole::Event(ec) = entry.app else {
            return false;
        };
        let pos = ec.event_vec_idx;
        let last_idx = self.event_conns.len().saturating_sub(1);
        if pos <= last_idx && self.event_conns.get(pos) == Some(&slab_idx) {
            self.event_conns.swap_remove(pos);
            if let Some(&moved_slab) = self.event_conns.get(pos) {
                if let Some(moved) = self.conns.get_mut(moved_slab) {
                    if let AppRole::Event(ref mut mec) = moved.app {
                        mec.event_vec_idx = pos;
                    }
                }
            }
        }
        if ec.is_streamer {
            self.streamer_slabs.retain(|&s| s != slab_idx);
        }

        let event_idx = self.intern_slim_event(&ec.event);
        let now_ms = now.saturating_duration_since(self.boot).as_millis() as u32;
        let mut last_body = [0u8; 8];
        last_body.copy_from_slice(&ec.last_body[..8]);

        let slim = SlimQuicConn::from_captured(
            cap,
            peer,
            game_sid,
            conn_sid,
            tx_off,
            rx_off,
            event_idx,
            ec.slot as u32,
            ec.round_gen,
            ec.version,
            ec.is_streamer,
            ec.ended,
            datagrams_ok,
            ec.pos,
            ec.seq,
            ec.serial,
            ec.place,
            ec.finish,
            ec.last_sent_ms,
            last_body,
            now_ms,
        );
        let slim_idx = self.slim_quic.len();
        let local_cid = slim.local_cid;
        let is_streamer = slim.is_streamer();
        self.slim_quic.push(slim);
        self.slim_cid_map.insert(local_cid, slim_idx);
        if is_streamer {
            self.slim_streamer_cids.push(local_cid);
        }
        self.shared.slim_conns.fetch_add(1, Ordering::Relaxed);
        true
    }

    #[inline]
    fn mark_dirty(&mut self, slab_idx: usize) {
        if let Some(entry) = self.conns.get_mut(slab_idx) {
            if !entry.in_dirty {
                entry.in_dirty = true;
                self.dirty.push(slab_idx);
            }
        }
    }

    #[inline]
    fn update_timer(&mut self, slab_idx: usize) {
        let Some(entry) = self.conns.get_mut(slab_idx) else {
            return;
        };
        let next = entry.conn.poll_timeout();
        if next != entry.next_timeout {
            entry.next_timeout = next;
            entry.timer_gen = entry.timer_gen.wrapping_add(1);
            if let Some(t) = next {
                self.timers.push(Reverse((t, slab_idx, entry.timer_gen)));
            }
        }
    }

    fn flush_dirty(&mut self, now: Instant) {
        let fd = self.socket.as_raw_fd();
        let mut idx = 0;
        while idx < self.dirty.len() {
            let slab_idx = self.dirty[idx];
            idx += 1;
            let mut drained = false;
            if let Some(entry) = self.conns.get_mut(slab_idx) {
                entry.in_dirty = false;
                loop {
                    self.tx_scratch.clear();
                    match entry.conn.poll_transmit(now, 1, &mut self.tx_scratch) {
                        Some(t) => {
                            self.batch
                                .queue_tx(fd, t.destination, &self.tx_scratch[..t.size]);
                        }
                        None => break,
                    }
                }
                while let Some(ep_ev) = entry.conn.poll_endpoint_events() {
                    if ep_ev.is_drained() {
                        drained = true;
                    }
                    if let Some(conn_ev) = self.endpoint.handle_event(entry.handle, ep_ev) {
                        entry.conn.handle_event(conn_ev);
                        // Re-transmit if endpoint event produced packets.
                        loop {
                            self.tx_scratch.clear();
                            match entry.conn.poll_transmit(now, 1, &mut self.tx_scratch) {
                                Some(t) => {
                                    self.batch.queue_tx(
                                        fd,
                                        t.destination,
                                        &self.tx_scratch[..t.size],
                                    );
                                }
                                None => break,
                            }
                        }
                    }
                }
            }
            if drained {
                self.remove_conn(slab_idx);
            } else if !self.try_promote_conn(slab_idx, now) {
                self.update_timer(slab_idx);
            }
        }
        self.dirty.clear();
        self.batch.flush_tx(fd);
    }

    fn reject_with_notice(&mut self, slab_idx: usize, code: u8, message: &str, now: Instant) {
        if let Some(entry) = self.conns.get_mut(slab_idx) {
            let frame = encode_notice(code, message);
            entry.h3.write_game(&mut entry.conn, &frame);
            entry.h3.finish_game(&mut entry.conn);
            entry.app = AppRole::Closing;
            self.closing
                .push((slab_idx, entry.conn_seq, now + Duration::from_secs(2)));
        }
        self.mark_dirty(slab_idx);
    }

    fn remove_conn(&mut self, slab_idx: usize) {
        if !self.conns.contains(slab_idx) {
            return;
        }
        let entry = self.conns.remove(slab_idx);
        self.handle_map.remove(&entry.handle);
        self.streamer_pw_buf.remove(&slab_idx);
        self.shared.quinn_conns.fetch_sub(1, Ordering::Relaxed);
        self.shared.active_conns.fetch_sub(1, Ordering::Relaxed);
        match entry.app {
            AppRole::Private { room, id, .. } => {
                let mut lobby = self.shared.lobby.lock().unwrap();
                if let Some(r) = lobby.rooms.get_mut(&room) {
                    r.players.retain(|p| p.id != id);
                    if r.players.is_empty() {
                        lobby.rooms.remove(&room);
                        if lobby.waiting.as_ref() == Some(&room) {
                            lobby.waiting = None;
                        }
                    } else {
                        r.state(&self.shared);
                    }
                }
            }
            AppRole::Event(ec) => {
                let pos = ec.event_vec_idx;
                let last_idx = self.event_conns.len().saturating_sub(1);
                if pos <= last_idx && self.event_conns.get(pos) == Some(&slab_idx) {
                    self.event_conns.swap_remove(pos);
                    if let Some(&moved_slab) = self.event_conns.get(pos) {
                        if let Some(moved) = self.conns.get_mut(moved_slab) {
                            if let AppRole::Event(ref mut mec) = moved.app {
                                mec.event_vec_idx = pos;
                            }
                        }
                    }
                }
                if ec.is_streamer {
                    self.streamer_slabs.retain(|&s| s != slab_idx);
                }
            }
            _ => {}
        }
    }

    fn process_incoming(&mut self, now: Instant) {
        let fd = self.socket.as_raw_fd();
        let mut slim_pkt_buf = [0u8; crate::net::MAX_PKT];
        loop {
            let count = self.batch.recv(fd);
            if count == 0 {
                break;
            }
            for i in 0..count {
                let Some((remote, slice)) = self.batch.rx_packet(i) else {
                    continue;
                };
                // Fast path: intercept 1-RTT Short Header packets for promoted SlimQuicConns
                // before quinn-proto Endpoint ever sees them.
                if !self.slim_cid_map.is_empty()
                    && slice.len() >= MIN_SHORT_RX_LEN
                    && (slice[0] & 0x80) == 0
                {
                    let dcid = u64::from_ne_bytes(slice[1..9].try_into().unwrap());
                    if let Some(&slim_idx) = self.slim_cid_map.get(&dcid) {
                        let pkt_len = slice.len();
                        slim_pkt_buf[..pkt_len].copy_from_slice(slice);
                        self.handle_slim_packet(
                            fd,
                            slim_idx,
                            remote,
                            &mut slim_pkt_buf[..pkt_len],
                            now,
                        );
                        continue;
                    }
                }
                let data = BytesMut::from(slice);
                self.resp_scratch.clear();
                match self
                    .endpoint
                    .handle(now, remote, None, None, data, &mut self.resp_scratch)
                {
                    None => {}
                    Some(DatagramEvent::Response(t)) => {
                        self.batch
                            .queue_tx(fd, t.destination, &self.resp_scratch[..t.size]);
                    }
                    Some(DatagramEvent::NewConnection(incoming)) => {
                        let admitted = self
                            .shared
                            .active_conns
                            .try_update(Ordering::Relaxed, Ordering::Relaxed, |cur| {
                                (cur < self.shared.cap).then_some(cur + 1)
                            })
                            .is_ok();
                        if !admitted {
                            self.resp_scratch.clear();
                            let t = self.endpoint.refuse(incoming, &mut self.resp_scratch);
                            self.batch.queue_tx(
                                fd,
                                t.destination,
                                &self.resp_scratch[..t.size],
                            );
                            continue;
                        }
                        self.resp_scratch.clear();
                        match self
                            .endpoint
                            .accept(incoming, now, &mut self.resp_scratch, None)
                        {
                            Ok((ch, conn)) => {
                                let conn_seq = self.next_conn_seq;
                                self.next_conn_seq = self.next_conn_seq.wrapping_add(1).max(1);
                                let slab_idx = self.conns.insert(ConnEntry {
                                    handle: ch,
                                    conn,
                                    h3: H3Conn::new(),
                                    app: AppRole::AwaitConnect,
                                    conn_seq,
                                    remote_ip: remote.ip(),
                                    next_timeout: None,
                                    timer_gen: 0,
                                    in_dirty: false,
                                });
                                self.handle_map.insert(ch, slab_idx);
                                self.shared.quinn_conns.fetch_add(1, Ordering::Relaxed);
                                self.poll_conn_events(slab_idx, now);
                                self.mark_dirty(slab_idx);
                            }
                            Err(err) => {
                                self.shared.active_conns.fetch_sub(1, Ordering::Relaxed);
                                if let Some(t) = err.response {
                                    self.batch.queue_tx(
                                        fd,
                                        t.destination,
                                        &self.resp_scratch[..t.size],
                                    );
                                }
                            }
                        }
                    }
                    Some(DatagramEvent::ConnectionEvent(ch, ev)) => {
                        if let Some(&slab_idx) = self.handle_map.get(&ch) {
                            if let Some(entry) = self.conns.get_mut(slab_idx) {
                                entry.conn.handle_event(ev);
                            }
                            self.poll_conn_events(slab_idx, now);
                            self.mark_dirty(slab_idx);
                        }
                    }
                }
            }
            self.flush_dirty(now);
            if count < crate::net::BATCH {
                break;
            }
        }
    }

    fn poll_conn_events(&mut self, slab_idx: usize, now: Instant) {
        let mut events_buf = [const { None }; 16];
        loop {
            let mut n = 0;
            {
                let Some(entry) = self.conns.get_mut(slab_idx) else {
                    return;
                };
                while n < events_buf.len() {
                    match entry.conn.poll() {
                        Some(ev) => {
                            events_buf[n] = Some(ev);
                            n += 1;
                        }
                        None => break,
                    }
                }
            }
            if n == 0 {
                break;
            }
            for slot in &mut events_buf[..n] {
                let ev = slot.take().unwrap();
                match ev {
                    QuicEvent::HandshakeDataReady => {}
                    QuicEvent::Connected => {
                        if let Some(entry) = self.conns.get_mut(slab_idx) {
                            entry.h3.on_connected(&mut entry.conn);
                        }
                    }
                    QuicEvent::ConnectionLost { .. } => {
                        if let Some(entry) = self.conns.get_mut(slab_idx) {
                            entry.app = AppRole::Closing;
                        }
                    }
                    QuicEvent::Stream(StreamEvent::Opened { .. }) => {
                        self.drive_h3_streams(slab_idx, None, now);
                    }
                    QuicEvent::Stream(StreamEvent::Readable { id }) => {
                        self.drive_h3_streams(slab_idx, Some(id), now);
                    }
                    QuicEvent::Stream(StreamEvent::Writable { .. })
                    | QuicEvent::Stream(StreamEvent::Available { .. })
                    | QuicEvent::Stream(StreamEvent::Finished { .. })
                    | QuicEvent::Stream(StreamEvent::Stopped { .. }) => {}
                    QuicEvent::DatagramReceived => {
                        self.drive_datagrams(slab_idx, now);
                    }
                    QuicEvent::DatagramsUnblocked => {}
                }
            }
        }
    }

    fn drive_h3_streams(&mut self, slab_idx: usize, readable: Option<quinn_proto::StreamId>, now: Instant) {
        // Zero-allocation stack buffers for the 99.9% hot path (1-byte progress).
        let mut h3_ev_single: Option<H3Event> = None;
        let mut h3_ev_extra: Vec<H3Event> = Vec::new();
        let mut stack_data = [0u8; 256];
        let mut stack_len = 0usize;
        let mut overflow_data: Vec<u8> = Vec::new();
        {
            let Some(entry) = self.conns.get_mut(slab_idx) else {
                return;
            };
            let conn = &mut entry.conn;
            let h3 = &mut entry.h3;
            let mut on_ev = |_h3: &mut H3Conn, _c: &mut Connection, ev: H3Event| {
                if h3_ev_single.is_none() {
                    h3_ev_single = Some(ev);
                } else {
                    h3_ev_extra.push(ev);
                }
            };
            let mut on_data = |_h3: &mut H3Conn, _c: &mut Connection, data: &[u8]| {
                if overflow_data.is_empty() && stack_len + data.len() <= stack_data.len() {
                    stack_data[stack_len..stack_len + data.len()].copy_from_slice(data);
                    stack_len += data.len();
                } else {
                    if overflow_data.is_empty() && stack_len > 0 {
                        overflow_data.extend_from_slice(&stack_data[..stack_len]);
                    }
                    overflow_data.extend_from_slice(data);
                }
            };
            match readable {
                None => h3.poll_streams(conn, &mut on_ev, &mut on_data),
                Some(id) => h3.on_stream_readable(conn, id, &mut on_ev, &mut on_data),
            }
        }

        if let Some(ev) = h3_ev_single {
            self.dispatch_h3_event(slab_idx, ev, now);
        }
        for ev in h3_ev_extra {
            self.dispatch_h3_event(slab_idx, ev, now);
        }

        if !overflow_data.is_empty() {
            self.handle_game_bytes(slab_idx, &overflow_data, now);
        } else if stack_len > 0 {
            self.handle_game_bytes(slab_idx, &stack_data[..stack_len], now);
        }
    }

    fn dispatch_h3_event(&mut self, slab_idx: usize, ev: H3Event, now: Instant) {
        match ev {
            H3Event::SessionRequest { origin, path } => {
                self.handle_session_request(slab_idx, &origin, &path, now);
            }
            H3Event::GameStreamOpened => {}
            H3Event::Closed => {
                if let Some(entry) = self.conns.get_mut(slab_idx) {
                    entry.conn.close(now, VarInt::from_u32(0), Bytes::new());
                }
            }
        }
    }

    fn handle_session_request(&mut self, slab_idx: usize, origin: &str, path: &str, now: Instant) {
        let origin_ok = matches!(
            origin,
            "https://www.alexpruteanu.cloud"
                | "https://kayber.vercel.app"
                | "https://www.kayker.alexpruteanu.cloud"
        ) || (self.shared.local
            && matches!(
                origin,
                "http://localhost:8080"
                    | "http://127.0.0.1:8080"
                    | "http://localhost:18793"
            ));
        if !origin_ok {
            if let Some(entry) = self.conns.get_mut(slab_idx) {
                entry.h3.reject_session(&mut entry.conn, 403);
                entry.app = AppRole::Closing;
            }
            return;
        }

        let (base_path, query) = path.split_once('?').unwrap_or((path, ""));
        let route = if let Some(ref event) = self.shared.scheduled_event {
            if base_path == event.path {
                let is_streamer = query.strip_prefix("host=").is_some_and(|k| {
                    event
                        .host_key
                        .as_deref()
                        .map_or(self.shared.local, |expected| k == expected)
                });
                Some(RouteTarget::Event {
                    event: event.clone(),
                    is_streamer,
                })
            } else {
                None
            }
        } else if base_path == "match"
            || (base_path.len() == 32 && base_path.bytes().all(|c| c.is_ascii_hexdigit()))
        {
            Some(RouteTarget::Private {
                room: base_path.to_owned(),
            })
        } else if base_path == "stream/host" {
            let auth_ok = self
                .shared
                .stream_key
                .as_deref()
                .map_or(self.shared.local, |expected| {
                    query.strip_prefix("key=") == Some(expected)
                });
            if auth_ok {
                let mut raw = [0u8; 8];
                rand::rng().fill_bytes(&mut raw);
                let id: String = raw.iter().map(|b| format!("{b:02x}")).collect();
                if let Ok(ev) = Event::live_stream(
                    id.clone(),
                    self.shared.cap,
                    self.shared.num_shards,
                    self.shared.stream_key.clone(),
                ) {
                    self.shared.live_streams.lock().unwrap().insert(id, ev.clone());
                    Some(RouteTarget::Event {
                        event: ev,
                        is_streamer: true,
                    })
                } else {
                    None
                }
            } else {
                None
            }
        } else if let Some(stream_id) = base_path.strip_prefix("stream/") {
            self.shared
                .live_streams
                .lock()
                .unwrap()
                .get(stream_id)
                .filter(|e| !e.is_tetris)
                .cloned()
                .map(|event| RouteTarget::Event {
                    event,
                    is_streamer: false,
                })
        } else if base_path == "tetris/host" {
            let auth_ok = self
                .shared
                .stream_key
                .as_deref()
                .map_or(self.shared.local, |expected| {
                    query.strip_prefix("key=") == Some(expected)
                });
            if auth_ok {
                let mut raw = [0u8; 8];
                rand::rng().fill_bytes(&mut raw);
                let id: String = raw.iter().map(|b| format!("{b:02x}")).collect();
                if let Ok(ev) = Event::live_tetris(
                    id.clone(),
                    self.shared.cap,
                    self.shared.num_shards,
                    self.shared.stream_key.clone(),
                ) {
                    self.shared
                        .live_streams
                        .lock()
                        .unwrap()
                        .insert(format!("tetris/{id}"), ev.clone());
                    Some(RouteTarget::Event {
                        event: ev,
                        is_streamer: true,
                    })
                } else {
                    None
                }
            } else {
                None
            }
        } else if let Some(tid) = base_path.strip_prefix("tetris/") {
            if tid.len() == 32 && tid.bytes().all(|c| c.is_ascii_hexdigit()) {
                Some(RouteTarget::Private {
                    room: base_path.to_owned(),
                })
            } else if tid.len() == 16 && tid.bytes().all(|c| c.is_ascii_hexdigit()) {
                let streams = self.shared.live_streams.lock().unwrap();
                streams
                    .get(base_path)
                    .or_else(|| streams.get(tid))
                    .filter(|e| e.is_tetris)
                    .cloned()
                    .map(|event| RouteTarget::Event {
                        event,
                        is_streamer: false,
                    })
            } else {
                None
            }
        } else {
            None
        };

        let Some(target) = route else {
            if let Some(entry) = self.conns.get_mut(slab_idx) {
                entry.h3.reject_session(&mut entry.conn, 404);
                entry.app = AppRole::Closing;
            }
            return;
        };

        let mut pipelined: Vec<[u8; 256]> = Vec::new();
        let mut pipelined_lens: Vec<usize> = Vec::new();
        let mut closed = false;
        if let Some(entry) = self.conns.get_mut(slab_idx) {
            entry.app = AppRole::AwaitHello {
                target,
                buf: [0u8; 19 + MAX_PASSWORD_LEN],
                len: 0,
            };
            let conn = &mut entry.conn;
            entry.h3.accept_session(
                conn,
                |_h3, _c, ev| {
                    if matches!(ev, H3Event::Closed) {
                        closed = true;
                    }
                },
                |_h3, _c, data| {
                    for chunk in data.chunks(256) {
                        let mut buf = [0u8; 256];
                        buf[..chunk.len()].copy_from_slice(chunk);
                        pipelined.push(buf);
                        pipelined_lens.push(chunk.len());
                    }
                },
            );
        }
        if closed {
            if let Some(entry) = self.conns.get_mut(slab_idx) {
                entry.conn.close(now, VarInt::from_u32(0), Bytes::new());
            }
            return;
        }
        for (buf, len) in pipelined.iter().zip(pipelined_lens.iter()) {
            self.handle_game_bytes(slab_idx, &buf[..*len], now);
        }
    }

    fn handle_game_bytes(&mut self, slab_idx: usize, mut data: &[u8], now: Instant) {
        if data.is_empty() {
            return;
        }
        // Step 1: Handle version hello (1-byte legacy or 0x05 authenticated hello).
        let is_await_hello = self
            .conns
            .get(slab_idx)
            .is_some_and(|e| matches!(e.app, AppRole::AwaitHello { .. }));
        if is_await_hello {
            let parsed = {
                let Some(entry) = self.conns.get_mut(slab_idx) else {
                    return;
                };
                let AppRole::AwaitHello { ref mut buf, ref mut len, .. } = entry.app else {
                    return;
                };
                if *len == 0 && data[0] != HELLO_AUTH {
                    let ver = data[0];
                    data = &data[1..];
                    Some(Ok((ver, [0u8; 16], [0u8; MAX_PASSWORD_LEN], 0usize)))
                } else {
                    let mut result = None;
                    while !data.is_empty() {
                        let cur = *len as usize;
                        let target_len = if cur < 19 {
                            19
                        } else {
                            let pw_len = buf[18] as usize;
                            if pw_len > MAX_PASSWORD_LEN {
                                result = Some(Err(()));
                                break;
                            }
                            19 + pw_len
                        };
                        let take = (target_len - cur).min(data.len());
                        buf[cur..cur + take].copy_from_slice(&data[..take]);
                        *len = (cur + take) as u8;
                        data = &data[take..];
                        if *len as usize >= 19 {
                            let pw_len = buf[18] as usize;
                            if pw_len > MAX_PASSWORD_LEN {
                                result = Some(Err(()));
                                break;
                            }
                            if *len as usize == 19 + pw_len {
                                let ver = buf[1];
                                let mut cid = [0u8; 16];
                                cid.copy_from_slice(&buf[2..18]);
                                let mut pw = [0u8; MAX_PASSWORD_LEN];
                                pw[..pw_len].copy_from_slice(&buf[19..19 + pw_len]);
                                result = Some(Ok((ver, cid, pw, pw_len)));
                                break;
                            }
                        }
                    }
                    result
                }
            };
            match parsed {
                None => return,
                Some(Err(())) => {
                    if let Some(entry) = self.conns.get_mut(slab_idx) {
                        entry.conn.close(
                            now,
                            VarInt::from_u32(1),
                            Bytes::from_static(b"Invalid password"),
                        );
                        entry.app = AppRole::Closing;
                    }
                    return;
                }
                Some(Ok((ver, cid, pw, pw_len))) => {
                    self.handle_hello(slab_idx, ver, cid, &pw[..pw_len], now);
                    if data.is_empty() {
                        return;
                    }
                }
            }
        }

        // Step 2: Process remaining bytes according to active role.
        let Some(entry) = self.conns.get_mut(slab_idx) else {
            return;
        };
        match &mut entry.app {
            AppRole::Private {
                room,
                id,
                rx_buf,
                rx_len,
                window_sec,
                window_count,
            } => {
                let sec = now.saturating_duration_since(self.boot).as_secs() as u32;
                let mut i = 0;
                while i < data.len() {
                    if *rx_len == 0 {
                        let op = data[i];
                        i += 1;
                        if sec != *window_sec {
                            *window_sec = sec;
                            *window_count = 0;
                        }
                        *window_count = window_count.saturating_add(1);
                        if *window_count > 12 {
                            entry.conn.close(now, VarInt::from_u32(1), Bytes::from_static(b"Rate limit"));
                            return;
                        }
                        match op {
                            2 => {
                                let room_name = room.clone();
                                let pid = *id;
                                let mut lobby = self.shared.lobby.lock().unwrap();
                                if let Some(r) = lobby.rooms.get_mut(&room_name) {
                                    r.start(pid, &self.shared);
                                }
                            }
                            3 | OP_KICK | OP_BAN | OP_SET_PASSWORD | OP_UNBAN
                            | OP_ROOM_TETRIS_ATTACK => {
                                rx_buf[0] = op;
                                *rx_len = 1;
                            }
                            _ => {
                                entry.conn.close(now, VarInt::from_u32(1), Bytes::from_static(b"Invalid op"));
                                return;
                            }
                        }
                    } else {
                        let op = rx_buf[0];
                        let cur = *rx_len as usize;
                        let need_total = match op {
                            3 => 5,
                            OP_KICK | OP_BAN | OP_UNBAN | OP_ROOM_TETRIS_ATTACK => 2,
                            OP_SET_PASSWORD => {
                                if cur < 2 {
                                    2
                                } else {
                                    let pw_len = rx_buf[1] as usize;
                                    if pw_len > MAX_PASSWORD_LEN {
                                        entry.conn.close(
                                            now,
                                            VarInt::from_u32(1),
                                            Bytes::from_static(b"Invalid password"),
                                        );
                                        return;
                                    }
                                    2 + pw_len
                                }
                            }
                            _ => {
                                entry.conn.close(now, VarInt::from_u32(1), Bytes::from_static(b"Invalid op"));
                                return;
                            }
                        };
                        let take = (need_total - cur).min(data.len() - i);
                        rx_buf[cur..cur + take].copy_from_slice(&data[i..i + take]);
                        *rx_len = (cur + take) as u8;
                        i += take;
                        let cur = *rx_len as usize;
                        if op == OP_SET_PASSWORD && cur >= 2 {
                            let pw_len = rx_buf[1] as usize;
                            if pw_len > MAX_PASSWORD_LEN {
                                entry.conn.close(
                                    now,
                                    VarInt::from_u32(1),
                                    Bytes::from_static(b"Invalid password"),
                                );
                                return;
                            }
                            if cur < 2 + pw_len {
                                continue;
                            }
                            let pw_copy = rx_buf[2..2 + pw_len].to_vec();
                            *rx_len = 0;
                            let room_name = room.clone();
                            let pid = *id;
                            let mut lobby = self.shared.lobby.lock().unwrap();
                            if let Some(r) = lobby.rooms.get_mut(&room_name) {
                                r.set_password(pid, &pw_copy, &self.shared);
                            }
                        } else if cur == need_total {
                            *rx_len = 0;
                            let room_name = room.clone();
                            let pid = *id;
                            let mut lobby = self.shared.lobby.lock().unwrap();
                            if let Some(r) = lobby.rooms.get_mut(&room_name) {
                                match op {
                                    3 => {
                                        let pkt = [rx_buf[1], rx_buf[2], rx_buf[3], rx_buf[4]];
                                        r.progress(pid, pkt, true, &self.shared);
                                    }
                                    OP_KICK => {
                                        r.kick(pid, rx_buf[1], &self.shared);
                                    }
                                    OP_BAN => {
                                        r.ban(pid, rx_buf[1], &self.shared);
                                    }
                                    OP_UNBAN => {
                                        r.unban(pid, rx_buf[1], &self.shared);
                                    }
                                    OP_ROOM_TETRIS_ATTACK => {
                                        r.tetris_attack(pid, rx_buf[1], &self.shared);
                                    }
                                    _ => {}
                                }
                            }
                        }
                    }
                }
            }
            AppRole::Event(_) => {
                self.handle_event_stream_bytes(slab_idx, data, now);
            }
            _ => {}
        }
    }

    fn handle_hello(
        &mut self,
        slab_idx: usize,
        hello: u8,
        client_id: [u8; 16],
        password: &[u8],
        now: Instant,
    ) {
        let (target, conn_seq, remote_ip) = {
            let Some(entry) = self.conns.get_mut(slab_idx) else {
                return;
            };
            let AppRole::AwaitHello { target, .. } =
                std::mem::replace(&mut entry.app, AppRole::Closing)
            else {
                return;
            };
            (target, entry.conn_seq, entry.remote_ip)
        };
        match target {
            RouteTarget::Private { room } => {
                if !matches!(hello, 1 | BINARY) {
                    if let Some(entry) = self.conns.get_mut(slab_idx) {
                        entry.conn.close(now, VarInt::from_u32(1), Bytes::from_static(b"Bad version"));
                    }
                    return;
                }
                let binary = hello == BINARY;
                let is_match = room == "match";
                let mut lobby = self.shared.lobby.lock().unwrap();
                let room_name = if is_match {
                    if let Some(pair) = lobby.waiting.take() {
                        pair
                    } else {
                        lobby.pair_seq += 1;
                        let pair = format!("pair-{}", lobby.pair_seq);
                        lobby.waiting = Some(pair.clone());
                        pair
                    }
                } else {
                    room
                };
                let is_new = !lobby.rooms.contains_key(&room_name);
                let r = lobby.rooms.entry(room_name.clone()).or_default();
                if is_new {
                    r.is_tetris = room_name.starts_with("tetris/");
                    if !is_match && !password.is_empty() {
                        r.password = PasswordLock::new(password);
                    }
                }
                if !is_match && r.is_banned(&client_id, remote_ip) {
                    if r.players.is_empty() {
                        lobby.rooms.remove(&room_name);
                    }
                    drop(lobby);
                    self.reject_with_notice(
                        slab_idx,
                        NOTICE_BANNED,
                        "You are banned from this room.",
                        now,
                    );
                    return;
                }
                if !is_new && !is_match {
                    if let Err((code, reason)) = r.check_password(remote_ip, password) {
                        drop(lobby);
                        self.reject_with_notice(slab_idx, code, reason, now);
                        return;
                    }
                }
                if r.players.len() >= LIMIT || (r.start.is_some() && !r.ended) {
                    drop(lobby);
                    self.reject_with_notice(
                        slab_idx,
                        NOTICE_ROOM_UNAVAILABLE,
                        "Room full or race underway.",
                        now,
                    );
                    return;
                }
                let id = (1..=LIMIT as u8)
                    .find(|i| r.players.iter().all(|p| p.id != *i))
                    .unwrap();
                r.players.push(Racer {
                    shard_id: self.id,
                    slab_idx,
                    conn_seq,
                    client_id,
                    remote_ip,
                    binary,
                    sent_round: None,
                    id,
                    pos: 0,
                    finish: 0,
                    seq: 0,
                });
                r.state(&self.shared);
                drop(lobby);
                if let Some(entry) = self.conns.get_mut(slab_idx) {
                    entry.app = AppRole::Private {
                        room: room_name,
                        id,
                        rx_buf: [0; 2 + MAX_PASSWORD_LEN],
                        rx_len: 0,
                        window_sec: 0,
                        window_count: 0,
                    };
                }
            }
            RouteTarget::Event { event, is_streamer } => {
                if !matches!(hello, 1 | BINARY | STREAM_EVENT | STREAM_PVP) {
                    if let Some(entry) = self.conns.get_mut(slab_idx) {
                        entry.conn.close(now, VarInt::from_u32(1), Bytes::from_static(b"Bad version"));
                    }
                    return;
                }
                if let Err((code, reason)) =
                    event.check_join_password(is_streamer, Some(remote_ip), password)
                {
                    self.reject_with_notice(slab_idx, code, reason, now);
                    return;
                }
                let slot = match event.admit(is_streamer) {
                    Ok(s) => s,
                    Err(reason) => {
                        let msg = std::str::from_utf8(reason).unwrap_or("Room unavailable.");
                        self.reject_with_notice(slab_idx, NOTICE_ROOM_UNAVAILABLE, msg, now);
                        return;
                    }
                };
                let event_vec_idx = self.event_conns.len();
                self.event_conns.push(slab_idx);
                if is_streamer {
                    self.streamer_slabs.push(slab_idx);
                }
                let (round, text, start, ended, round_gen) = event.round_snapshot();
                let mut ec = EventConn {
                    event: event.clone(),
                    slot,
                    event_vec_idx,
                    version: hello,
                    is_streamer,
                    round_gen,
                    cached_round: round,
                    cached_text: text,
                    cached_start: start,
                    pos: 0,
                    seq: 0,
                    serial: 0,
                    place: 0,
                    finish: 0,
                    ended: false,
                    last_sent_ms: 0,
                    last_telem_ms: 0,
                    last_body: [0; 10],
                    rx_buf: [0; 5],
                    rx_len: 0,
                    window_sec: 0,
                    window_count: 0,
                    init_written_tx_pn: 0,
                    init_last_tx_pn: 0,
                    init_sent_at: None,
                };
                let init_bytes = encode_event_snapshot(&ec, round, text, start, ended, now, true);
                if let Some(entry) = self.conns.get_mut(slab_idx) {
                    ec.init_written_tx_pn =
                        connection_tap(&entry.conn).map_or(0, |t| t.tx_pn_next());
                    entry.h3.write_game(&mut entry.conn, &init_bytes);
                    ec.ended = ended;
                    entry.app = AppRole::Event(ec);
                }
            }
        }
    }

    fn handle_event_stream_bytes(&mut self, slab_idx: usize, data: &[u8], now: Instant) {
        let Some(entry) = self.conns.get_mut(slab_idx) else {
            return;
        };
        let AppRole::Event(ref mut ec) = entry.app else {
            return;
        };
        let stream_mode = ec.version >= STREAM_EVENT;
        let sec = now.saturating_duration_since(self.boot).as_secs() as u32;
        let mut i = 0;
        let mut started_new_round = false;

        while i < data.len() {
            if stream_mode {
                let b = data[i];
                i += 1;
                if ec.is_streamer
                    && ec.event.is_live_stream
                    && (self.streamer_pw_buf.contains_key(&slab_idx) || b == OP_STREAM_PASSWORD)
                {
                    let buf = self.streamer_pw_buf.entry(slab_idx).or_default();
                    buf.push(b);
                    if buf.len() >= 2 {
                        let pw_len = buf[1] as usize;
                        if pw_len > MAX_PASSWORD_LEN {
                            self.streamer_pw_buf.remove(&slab_idx);
                            entry.conn.close(
                                now,
                                VarInt::from_u32(1),
                                Bytes::from_static(b"Invalid password"),
                            );
                            return;
                        }
                        if buf.len() == 2 + pw_len {
                            let pw = buf[2..].to_vec();
                            self.streamer_pw_buf.remove(&slab_idx);
                            ec.event.set_password(&pw);
                            let (r, t, s, e, _) = ec.event.round_snapshot();
                            let snap = encode_event_snapshot(ec, r, t, s, e, now, false);
                            entry.h3.write_game(&mut entry.conn, &snap);
                        }
                    }
                    continue;
                }
                if b == OP_STREAM_START && ec.is_streamer && ec.event.is_live_stream {
                    if ec.event.start_new_round().is_some() {
                        started_new_round = true;
                    }
                    continue;
                }
                if sec != ec.window_sec {
                    ec.window_sec = sec;
                    ec.window_count = 0;
                }
                ec.window_count = ec.window_count.saturating_add(1);
                // Allow up to 16 updates/s per player so high-frequency PvP never trips rate limit.
                if ec.window_count > 16 {
                    entry.conn.close(now, VarInt::from_u32(1), Bytes::from_static(b"Rate limit"));
                    return;
                }
                if b == OP_TETRIS_ATTACK && ec.event.is_tetris {
                    if ec.is_streamer
                        && !ec.ended
                        && ec.finish == 0
                        && ec.cached_round > 0
                        && ec.cached_start.is_some_and(|st| {
                            now.checked_duration_since(st)
                                .is_some_and(|el| el < ec.event.round_duration())
                        })
                    {
                        ec.event.record_garbage_attack();
                    }
                    continue;
                }
                let next_seq = ec.seq.wrapping_add(1);
                apply_event_progress(self.id, ec, &mut entry.h3, &mut entry.conn, next_seq, b, true, now, self.boot);
            } else {
                // Legacy v1/v2 reliable finish opcode 3 + 4 bytes.
                if ec.rx_len == 0 {
                    let op = data[i];
                    i += 1;
                    if op != 3 {
                        entry.conn.close(now, VarInt::from_u32(1), Bytes::from_static(b"Invalid op"));
                        return;
                    }
                    ec.rx_buf[0] = 3;
                    ec.rx_len = 1;
                } else {
                    let need = 5 - ec.rx_len as usize;
                    let take = need.min(data.len() - i);
                    ec.rx_buf[ec.rx_len as usize..ec.rx_len as usize + take]
                        .copy_from_slice(&data[i..i + take]);
                    ec.rx_len += take as u8;
                    i += take;
                    if ec.rx_len == 5 {
                        let [_, round, lo, hi, pos] = ec.rx_buf;
                        ec.rx_len = 0;
                        if round == 1 {
                            let serial = u16::from_le_bytes([lo, hi]);
                            apply_event_progress(self.id, ec, &mut entry.h3, &mut entry.conn, serial, pos, true, now, self.boot);
                        }
                    }
                }
            }
        }

        if started_new_round {
            self.shared.wake_all_shards();
        }
    }

    fn drive_datagrams(&mut self, slab_idx: usize, now: Instant) {
        let mut buf = [0u8; 32];
        loop {
            let len = {
                let Some(entry) = self.conns.get_mut(slab_idx) else {
                    return;
                };
                match entry.h3.recv_datagram(&mut entry.conn, &mut buf) {
                    Some(n) => n,
                    None => break,
                }
            };
            let Some(entry) = self.conns.get_mut(slab_idx) else {
                return;
            };
            let sec = now.saturating_duration_since(self.boot).as_secs() as u32;
            match &mut entry.app {
                AppRole::Private {
                    room,
                    id,
                    window_sec,
                    window_count,
                    ..
                } => {
                    if len != 4 {
                        continue;
                    }
                    if sec != *window_sec {
                        *window_sec = sec;
                        *window_count = 0;
                    }
                    *window_count = window_count.saturating_add(1);
                    if *window_count > 12 {
                        entry.conn.close(now, VarInt::from_u32(1), Bytes::from_static(b"Rate limit"));
                        return;
                    }
                    let pkt = [buf[0], buf[1], buf[2], buf[3]];
                    let room_name = room.clone();
                    let pid = *id;
                    let mut lobby = self.shared.lobby.lock().unwrap();
                    if let Some(r) = lobby.rooms.get_mut(&room_name) {
                        r.progress(pid, pkt, false, &self.shared);
                    }
                }
                AppRole::Event(ec) if ec.version < STREAM_EVENT => {
                    let parsed = if ec.version == BINARY && len == 3 {
                        Some((u16::from_le_bytes([buf[0], buf[1]]), buf[2]))
                    } else if ec.version == 1 && len == 4 && buf[0] == 1 {
                        Some((u16::from_le_bytes([buf[1], buf[2]]), buf[3]))
                    } else {
                        None
                    };
                    if let Some((serial, pos)) = parsed {
                        apply_event_progress(self.id, ec, &mut entry.h3, &mut entry.conn, serial, pos, false, now, self.boot);
                    }
                }
                _ => {}
            }
        }
    }

    fn handle_slim_packet(
        &mut self,
        fd: std::os::fd::RawFd,
        slim_idx: usize,
        remote: std::net::SocketAddr,
        pkt: &mut [u8],
        now: Instant,
    ) {
        let now_ms_u64 = now.saturating_duration_since(self.boot).as_millis() as u64;
        let now_ms = now_ms_u64 as u32;
        let Some(outcome) = process_short_header(
            &mut self.slim_quic[slim_idx],
            &mut self.slim_tx_overflow,
            remote,
            pkt,
            now_ms,
        ) else {
            return;
        };
        if outcome.peer_closed {
            self.remove_slim_conn(slim_idx);
            return;
        }

        let game_data = outcome.game_slice();
        let mut reply_stack = [0u8; 256];
        let mut reply_len = 0usize;
        let mut reply_ov: Option<Vec<u8>> = None;
        let mut send_fin = false;
        let mut close_reason: Option<&'static [u8]> = None;
        let mut started_new_round = false;

        if !game_data.is_empty() {
            let ev_idx = self.slim_quic[slim_idx].event_idx as usize;
            let ev_entry = &mut self.slim_events[ev_idx];
            ev_entry.refresh();
            let ev = &ev_entry.event;
            let round = ev_entry.round;
            let text = ev_entry.text;
            let start = ev_entry.start;

            let c = &mut self.slim_quic[slim_idx];
            let sec = (now_ms_u64 / 1000) as u16;
            let cid = c.local_cid;

            let push_reply = |bytes: &[u8],
                              stack: &mut [u8; 256],
                              slen: &mut usize,
                              ov: &mut Option<Vec<u8>>| {
                if let Some(v) = ov.as_mut() {
                    v.extend_from_slice(bytes);
                } else if *slen + bytes.len() <= stack.len() {
                    stack[*slen..*slen + bytes.len()].copy_from_slice(bytes);
                    *slen += bytes.len();
                } else {
                    let mut v = Vec::with_capacity(*slen + bytes.len());
                    v.extend_from_slice(&stack[..*slen]);
                    v.extend_from_slice(bytes);
                    *ov = Some(v);
                }
            };

            for &b in game_data {
                if c.is_streamer()
                    && ev.is_live_stream
                    && (self.slim_streamer_pw_buf.contains_key(&cid) || b == OP_STREAM_PASSWORD)
                {
                    let buf = self.slim_streamer_pw_buf.entry(cid).or_default();
                    buf.push(b);
                    if buf.len() >= 2 {
                        let pw_len = buf[1] as usize;
                        if pw_len > MAX_PASSWORD_LEN {
                            self.slim_streamer_pw_buf.remove(&cid);
                            close_reason = Some(b"Invalid password");
                            break;
                        }
                        if buf.len() == 2 + pw_len {
                            let pw = buf[2..].to_vec();
                            self.slim_streamer_pw_buf.remove(&cid);
                            ev.set_password(&pw);
                            let (r, t, s, e, _) = ev.round_snapshot();
                            let snap = encode_event_snapshot_fields(
                                ev,
                                c.version,
                                c.is_streamer(),
                                c.pos,
                                c.finish,
                                c.serial,
                                c.place,
                                r,
                                t,
                                s,
                                e,
                                now,
                                false,
                            );
                            push_reply(&snap, &mut reply_stack, &mut reply_len, &mut reply_ov);
                        }
                    }
                    continue;
                }
                if b == OP_STREAM_START && c.is_streamer() && ev.is_live_stream {
                    if ev.start_new_round().is_some() {
                        started_new_round = true;
                    }
                    continue;
                }
                if sec != c.window_sec {
                    c.window_sec = sec;
                    c.window_count = 0;
                }
                c.window_count = c.window_count.saturating_add(1);
                if c.window_count > 16 {
                    close_reason = Some(b"Rate limit");
                    break;
                }
                if b == OP_TETRIS_ATTACK && ev.is_tetris {
                    if c.is_streamer()
                        && !c.is_ended()
                        && c.finish == 0
                        && round > 0
                        && start.is_some_and(|st| {
                            now.checked_duration_since(st)
                                .is_some_and(|el| el < ev.round_duration())
                        })
                    {
                        ev.record_garbage_attack();
                    }
                    continue;
                }
                if c.is_ended() || c.finish > 0 {
                    continue;
                }
                let Some(st) = start else {
                    continue;
                };
                let Some(elapsed) = now.checked_duration_since(st) else {
                    continue;
                };
                let next_seq = c.seq.wrapping_add(1);
                if round == 0 || elapsed >= ev.round_duration() || next_seq <= c.seq {
                    continue;
                }
                let pos = b;
                if ev.is_tetris {
                    if pos == OP_TETRIS_TOPOUT {
                        let ms = (elapsed.as_millis() as u32).max(1);
                        c.seq = next_seq;
                        c.place = ev.record_finish(c.is_streamer(), ms);
                        c.finish = ms;
                        c.flags |= SLIM_FLAG_ENDED;
                        let snap = encode_event_snapshot_fields(
                            ev,
                            c.version,
                            c.is_streamer(),
                            c.pos,
                            c.finish,
                            c.serial,
                            c.place,
                            round,
                            text,
                            Some(st),
                            true,
                            now,
                            false,
                        );
                        push_reply(&snap, &mut reply_stack, &mut reply_len, &mut reply_ov);
                        continue;
                    }
                    if pos > TETRIS_MAX_POS {
                        continue;
                    }
                } else if pos as usize > text.len() || pos as u128 > 2 + elapsed.as_millis() / 30 {
                    continue;
                }

                let ms = elapsed.as_millis() as u32;
                let old_pos = c.pos;
                c.seq = next_seq;
                c.pos = pos;
                ev.record_progress(
                    self.id,
                    c.slot as usize,
                    old_pos,
                    pos,
                    c.is_streamer(),
                    now_ms_u64,
                    text.len(),
                );

                if !ev.is_tetris && pos as usize == text.len() {
                    let fin_ms = ms.max(1);
                    c.place = ev.record_finish(c.is_streamer(), fin_ms);
                    c.finish = fin_ms;
                    c.flags |= SLIM_FLAG_ENDED;
                    let snap = encode_event_snapshot_fields(
                        ev,
                        c.version,
                        c.is_streamer(),
                        c.pos,
                        c.finish,
                        c.serial,
                        c.place,
                        round,
                        text,
                        Some(st),
                        true,
                        now,
                        false,
                    );
                    push_reply(&snap, &mut reply_stack, &mut reply_len, &mut reply_ov);
                    if !ev.is_live_stream {
                        send_fin = true;
                    }
                    continue;
                }

                let next_serial = c.serial.wrapping_add(1);
                if c.version == STREAM_PVP {
                    let (frame, body) = ev.build_v4_reply(pos, next_serial, false);
                    c.serial = next_serial;
                    c.last_sent_ms = ms;
                    c.last_body.copy_from_slice(&body[..8]);
                    push_reply(&frame, &mut reply_stack, &mut reply_len, &mut reply_ov);
                } else {
                    let (frame, body) = ev.build_v3_reply(pos, next_serial);
                    c.serial = next_serial;
                    c.last_sent_ms = ms;
                    c.last_body = body;
                    push_reply(&frame, &mut reply_stack, &mut reply_len, &mut reply_ov);
                }
            }
        }

        let peer = self.slim_quic[slim_idx].peer_addr();
        if let Some(reason) = close_reason {
            if let Some(n) = encode_short_header(
                &mut self.slim_quic[slim_idx],
                TxFrames {
                    app_close: Some((1, reason)),
                    ..TxFrames::default()
                },
                now_ms,
                &mut self.slim_tx_buf,
            ) {
                self.batch.queue_tx(fd, peer, &self.slim_tx_buf[..n]);
            }
            self.remove_slim_conn(slim_idx);
        } else {
            let reply_slice: &[u8] = match &reply_ov {
                Some(v) => v.as_slice(),
                None => &reply_stack[..reply_len],
            };
            if !reply_slice.is_empty() {
                if let Some(n) = send_reliable_stream(
                    &mut self.slim_quic[slim_idx],
                    &mut self.slim_tx_overflow,
                    reply_slice,
                    send_fin,
                    !outcome.suppress_ack,
                    outcome.need_flow_ctrl,
                    outcome.path_challenge,
                    now_ms,
                    &mut self.slim_tx_buf,
                ) {
                    self.batch.queue_tx(fd, peer, &self.slim_tx_buf[..n]);
                }
            } else if !outcome.suppress_ack
                && (outcome.ack_eliciting
                    || outcome.need_flow_ctrl
                    || outcome.path_challenge.is_some())
            {
                if let Some(n) = encode_short_header(
                    &mut self.slim_quic[slim_idx],
                    TxFrames {
                        include_ack: true,
                        flow_ctrl: outcome.need_flow_ctrl,
                        path_response: outcome.path_challenge,
                        ..TxFrames::default()
                    },
                    now_ms,
                    &mut self.slim_tx_buf,
                ) {
                    self.batch.queue_tx(fd, peer, &self.slim_tx_buf[..n]);
                }
            }
        }

        if started_new_round {
            self.shared.wake_all_shards();
        }
    }

    fn drain_inbox(&mut self, now: Instant) {
        let mut cmds = Vec::new();
        {
            let mut inbox = self.shared.shard_inboxes[self.id].lock().unwrap();
            std::mem::swap(&mut cmds, &mut *inbox);
        }
        let mut wake_broadcast = false;
        for cmd in cmds {
            match cmd {
                ShardCmd::SendStream {
                    slab_idx,
                    conn_seq,
                    data,
                } => {
                    if let Some(entry) = self.conns.get_mut(slab_idx) {
                        if entry.conn_seq == conn_seq {
                            if !entry.h3.write_game(&mut entry.conn, &data) {
                                entry.conn.close(
                                    now,
                                    VarInt::from_u32(1),
                                    Bytes::from_static(b"Slow connection"),
                                );
                            }
                            self.mark_dirty(slab_idx);
                        }
                    }
                }
                ShardCmd::SendDatagram {
                    slab_idx,
                    conn_seq,
                    data,
                } => {
                    if let Some(entry) = self.conns.get_mut(slab_idx) {
                        if entry.conn_seq == conn_seq {
                            let _ = entry.h3.send_datagram(&mut entry.conn, &data);
                            self.mark_dirty(slab_idx);
                        }
                    }
                }
                ShardCmd::CloseConn {
                    slab_idx,
                    conn_seq,
                    notice_code,
                    reason,
                } => {
                    if self
                        .conns
                        .get(slab_idx)
                        .is_some_and(|e| e.conn_seq == conn_seq)
                    {
                        self.reject_with_notice(slab_idx, notice_code, reason, now);
                    }
                }
                ShardCmd::WakeBroadcast => {
                    wake_broadcast = true;
                }
            }
        }
        if wake_broadcast {
            self.push_live_round_updates(now, 512);
        }
    }

    fn push_live_round_updates(&mut self, now: Instant, budget: usize) {
        let mut sent = 0usize;
        let len = self.event_conns.len();
        for idx in 0..len {
            if sent >= budget {
                break;
            }
            let slab_idx = self.event_conns[idx];
            let Some(entry) = self.conns.get_mut(slab_idx) else {
                continue;
            };
            let AppRole::Event(ref mut ec) = entry.app else {
                continue;
            };
            let cur_gen = ec.event.round_gen.load(Ordering::Acquire);
            if cur_gen == ec.round_gen {
                continue;
            }
            let (round, text, start, ended, rgen) = ec.event.round_snapshot();
            ec.round_gen = rgen;
            ec.cached_round = round;
            ec.cached_text = text;
            ec.cached_start = start;
            ec.pos = 0;
            ec.seq = 0;
            ec.serial = 0;
            ec.place = 0;
            ec.finish = 0;
            ec.ended = ended;
            let bytes = encode_event_snapshot(ec, round, text, start, ended, now, true);
            entry.h3.write_game(&mut entry.conn, &bytes);
            self.mark_dirty(slab_idx);
            sent += 1;
        }
        if sent < budget && !self.slim_quic.is_empty() {
            let fd = self.socket.as_raw_fd();
            let now_ms = now.saturating_duration_since(self.boot).as_millis() as u32;
            for idx in 0..self.slim_quic.len() {
                if sent >= budget {
                    break;
                }
                let ev_idx = self.slim_quic[idx].event_idx as usize;
                let ev_entry = &mut self.slim_events[ev_idx];
                let cur_gen = ev_entry.event.round_gen.load(Ordering::Acquire);
                if cur_gen == self.slim_quic[idx].round_gen {
                    continue;
                }
                ev_entry.refresh();
                let round = ev_entry.round;
                let text = ev_entry.text;
                let start = ev_entry.start;
                let rgen = ev_entry.round_gen;
                let ended = start.is_some_and(|st| st.elapsed() >= ev_entry.event.round_duration());
                let c = &mut self.slim_quic[idx];
                c.round_gen = rgen;
                c.pos = 0;
                c.seq = 0;
                c.serial = 0;
                c.place = 0;
                c.finish = 0;
                c.flags &= !(SLIM_FLAG_ENDED | SLIM_FLAG_FIN_QUEUED);
                if ended {
                    c.flags |= SLIM_FLAG_ENDED;
                }
                let bytes = encode_event_snapshot_fields(
                    &ev_entry.event,
                    c.version,
                    c.is_streamer(),
                    c.pos,
                    c.finish,
                    c.serial,
                    c.place,
                    round,
                    text,
                    start,
                    ended,
                    now,
                    true,
                );
                let peer = c.peer_addr();
                if let Some(n) = send_reliable_stream(
                    c,
                    &mut self.slim_tx_overflow,
                    &bytes,
                    false,
                    false,
                    false,
                    None,
                    now_ms,
                    &mut self.slim_tx_buf,
                ) {
                    self.batch.queue_tx(fd, peer, &self.slim_tx_buf[..n]);
                }
                sent += 1;
            }
        }
    }

    fn process_timers(&mut self, now: Instant) {
        while let Some(&Reverse((deadline, slab_idx, tgen))) = self.timers.peek() {
            if deadline > now {
                break;
            }
            self.timers.pop();
            let valid = self
                .conns
                .get(slab_idx)
                .is_some_and(|e| e.timer_gen == tgen && e.next_timeout == Some(deadline));
            if !valid {
                continue;
            }
            if let Some(entry) = self.conns.get_mut(slab_idx) {
                entry.next_timeout = None;
                entry.conn.handle_timeout(now);
            }
            self.poll_conn_events(slab_idx, now);
            self.mark_dirty(slab_idx);
        }
        if self.timers.len() > self.conns.len().saturating_mul(4) + 1024 {
            self.timers.retain(|&Reverse((deadline, slab_idx, tgen))| {
                self.conns
                    .get(slab_idx)
                    .is_some_and(|e| e.timer_gen == tgen && e.next_timeout == Some(deadline))
            });
        }
    }

    fn periodic_tick(&mut self, now: Instant) {
        // 0. Reap rejected/kicked connections whose notice grace window expired.
        if !self.closing.is_empty() {
            let mut i = 0;
            while i < self.closing.len() {
                let (slab_idx, conn_seq, deadline) = self.closing[i];
                if now >= deadline {
                    self.closing.swap_remove(i);
                    let mut should_mark = false;
                    if let Some(entry) = self.conns.get_mut(slab_idx) {
                        if entry.conn_seq == conn_seq {
                            entry.conn.close(now, VarInt::from_u32(1), Bytes::from_static(b"Closed"));
                            should_mark = true;
                        }
                    }
                    if should_mark {
                        self.mark_dirty(slab_idx);
                    }
                } else {
                    i += 1;
                }
            }
        }

        // 1. Private room 120 ms datagram flush (only on shard 0 when private rooms exist).
        if self.id == 0
            && self.shared.scheduled_event.is_none()
            && now.duration_since(self.last_lobby_flush) >= Duration::from_millis(120)
        {
            self.last_lobby_flush = now;
            let mut lobby = self.shared.lobby.lock().unwrap();
            for room in lobby.rooms.values_mut() {
                room.flush(&self.shared);
            }
        }

        // 2. Periodic heap trim once per second when handshake quinn-proto slab is empty.
        if self.shared.slim_enabled && now.duration_since(self.last_trim) >= Duration::from_secs(1) {
            self.last_trim = now;
            if self.conns.is_empty() {
                if self.conns.capacity() > 64 {
                    self.conns = Slab::with_capacity(32);
                }
                if self.handle_map.capacity() > 128 {
                    self.handle_map =
                        FxHashMap::with_capacity_and_hasher(64, Default::default());
                }
                if self.event_conns.capacity() > 128 {
                    self.event_conns = Vec::with_capacity(64);
                }
                if self.timers.capacity() > 128 {
                    self.timers = BinaryHeap::with_capacity(64);
                }
                if self.id == 0 && self.shared.quinn_conns.load(Ordering::Relaxed) == 0 {
                    unsafe {
                        libc::malloc_trim(0);
                    }
                }
            }
        }

        // 3. Event periodic maintenance (10 ms cadence): paced round updates,
        //    deadlines, streamer 10 Hz crowd wave telemetry, PTO retransmits, and idle sends.
        if now.duration_since(self.last_tick) < Duration::from_millis(10) {
            return;
        }
        self.last_tick = now;
        self.tick_seq = self.tick_seq.wrapping_add(1);

        if self.event_conns.is_empty() && self.slim_quic.is_empty() {
            return;
        }

        // Loss-recovery promotion fallback: every 200 ms check any lingering quinn event_conns.
        if self.shared.slim_enabled && !self.event_conns.is_empty() && self.tick_seq % 20 == 0 {
            let mut i = self.event_conns.len();
            while i > 0 {
                i -= 1;
                if let Some(&slab_idx) = self.event_conns.get(i) {
                    self.try_promote_conn(slab_idx, now);
                }
            }
        }

        let now_ms = now.saturating_duration_since(self.boot).as_millis() as u64;
        let now_ms_u32 = now_ms as u32;
        let fd = self.socket.as_raw_fd();
        // Shard 0 refreshes shared snapshot at 100 Hz if any counts changed.
        if self.id == 0 {
            if let Some(ref ev) = self.shared.scheduled_event {
                ev.refresh_snapshot(now_ms, ev.text().len(), false);
            }
        }

        // Push any pending live stream round-start snapshots in paced 512/shard chunks.
        self.push_live_round_updates(now, 512);

        // Streamer 10 Hz crowd wave telemetry (O(1), independent of crowd size).
        if self.tick_seq % 10 == 0 {
            for i in 0..self.streamer_slabs.len() {
                let slab_idx = self.streamer_slabs[i];
                let mut dirty = false;
                if let Some(entry) = self.conns.get_mut(slab_idx) {
                    if let AppRole::Event(ref mut ec) = entry.app {
                        if ec.version >= STREAM_PVP {
                            let ended = ec.ended
                                || ec
                                    .cached_start
                                    .is_some_and(|st| st.elapsed() >= ec.event.round_duration());
                            ec.event
                                .refresh_snapshot(now_ms, ec.cached_text.len(), false);
                            let telem = ec.event.build_streamer_telemetry(ended);
                            entry.h3.write_game(&mut entry.conn, &telem);
                            ec.last_telem_ms = now_ms_u32;
                            dirty = true;
                        }
                    }
                }
                if dirty {
                    self.mark_dirty(slab_idx);
                }
            }
            for i in 0..self.slim_streamer_cids.len() {
                let cid = self.slim_streamer_cids[i];
                let Some(&slim_idx) = self.slim_cid_map.get(&cid) else {
                    continue;
                };
                if self.slim_quic[slim_idx].version < STREAM_PVP {
                    continue;
                }
                let ev_idx = self.slim_quic[slim_idx].event_idx as usize;
                let ev_entry = &mut self.slim_events[ev_idx];
                ev_entry.refresh();
                let ended = self.slim_quic[slim_idx].is_ended()
                    || ev_entry
                        .start
                        .is_some_and(|st| st.elapsed() >= ev_entry.event.round_duration());
                ev_entry
                    .event
                    .refresh_snapshot(now_ms, ev_entry.text.len(), false);
                let telem = ev_entry.event.build_streamer_telemetry(ended);
                let c = &mut self.slim_quic[slim_idx];
                let peer = c.peer_addr();
                if let Some(n) = send_reliable_stream(
                    c,
                    &mut self.slim_tx_overflow,
                    &telem,
                    false,
                    false,
                    false,
                    None,
                    now_ms_u32,
                    &mut self.slim_tx_buf,
                ) {
                    self.batch.queue_tx(fd, peer, &self.slim_tx_buf[..n]);
                }
            }
        }

        let group = (self.tick_seq as usize) % EVENT_IDLE_GROUP_COUNT;
        let len = self.event_conns.len();
        let lobby_refresh_tick = self.tick_seq % 500 == 0; // every 5s

        let mut idx = group;
        while idx < len {
            let slab_idx = self.event_conns[idx];
            idx += EVENT_IDLE_GROUP_COUNT;
            let mut dirty = false;
            if let Some(entry) = self.conns.get_mut(slab_idx) {
                if let AppRole::Event(ref mut ec) = entry.app {
                    let round = ec.cached_round;
                    let text = ec.cached_text;
                    let start = ec.cached_start;
                    let ended = start.is_some_and(|st| st.elapsed() >= ec.event.round_duration());
                    let crowd = ec.event.joined.load(Ordering::Relaxed);
                    // Deadline reached -> send final snapshot.
                    if ended && !ec.ended {
                        ec.ended = true;
                        let bytes = encode_event_snapshot(ec, round, text, start, true, now, false);
                        entry.h3.write_game(&mut entry.conn, &bytes);
                        if !ec.event.is_live_stream {
                            entry.h3.finish_game(&mut entry.conn);
                        }
                        dirty = true;
                    } else if !ec.ended {
                        if let Some(st) = start {
                            if now < st {
                                // Lobby attendance refresh every 5 s if changed.
                                if lobby_refresh_tick && crowd != self.last_lobby_crowd {
                                    let snap = ec.event.snapshot();
                                    ec.serial = ec.serial.wrapping_add(1);
                                    let body = crate::event::pack_compact(
                                        ec.serial,
                                        ec.pos,
                                        snap.leader,
                                        snap.ranks[ec.pos as usize],
                                        crowd,
                                    );
                                    let _ = entry.h3.send_datagram(&mut entry.conn, &body);
                                    dirty = true;
                                }
                            } else {
                                let ms = st.elapsed().as_millis() as u32;
                                // Idle standings fallback (skips players actively receiving echoes).
                                if ms.saturating_sub(ec.last_sent_ms) >= 1050 {
                                    let snap = ec.event.snapshot();
                                    let next_serial = ec.serial.wrapping_add(1);
                                    let body = crate::event::pack_compact(
                                        next_serial,
                                        ec.pos,
                                        snap.leader,
                                        snap.ranks[ec.pos as usize],
                                        crowd,
                                    );
                                    if body[2..] != ec.last_body[2..8]
                                        || ms.saturating_sub(ec.last_sent_ms) >= 3000
                                    {
                                        if entry.h3.send_datagram(&mut entry.conn, &body) {
                                            ec.serial = next_serial;
                                            ec.last_sent_ms = ms;
                                            ec.last_body[..8].copy_from_slice(&body);
                                            dirty = true;
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
            if dirty {
                self.mark_dirty(slab_idx);
            }
        }

        // SlimQuicConn PTO retransmit sweep (1/20th per 10 ms = 200 ms cadence)
        // + idle timeout, keepalive PING, deadline finish, and lobby/idle datagrams.
        if !self.slim_quic.is_empty() {
            let mut to_evict: Vec<u64> = Vec::new();
            let pto_group = (self.tick_seq as usize) % SLIM_PTO_GROUPS;
            let slen = self.slim_quic.len();
            let mut sidx = pto_group;
            while sidx < slen {
                let c = &mut self.slim_quic[sidx];
                if c.retransmit_at_ms != 0 && now_ms_u32 >= c.retransmit_at_ms {
                    if c.rtx_count >= 12 {
                        to_evict.push(c.local_cid);
                    } else {
                        let peer = c.peer_addr();
                        if let Some(n) = encode_retransmit(
                            c,
                            &self.slim_tx_overflow,
                            now_ms_u32,
                            &mut self.slim_tx_buf,
                        ) {
                            self.batch.queue_tx(fd, peer, &self.slim_tx_buf[..n]);
                        }
                    }
                }
                sidx += SLIM_PTO_GROUPS;
            }

            let mut iidx = group;
            while iidx < slen {
                let c = &mut self.slim_quic[iidx];
                iidx += EVENT_IDLE_GROUP_COUNT;
                if now_ms_u32.saturating_sub(c.last_rx_ms) >= 65_000 {
                    to_evict.push(c.local_cid);
                    continue;
                }
                let ev_idx = c.event_idx as usize;
                let ev_entry = &mut self.slim_events[ev_idx];
                ev_entry.refresh();
                let round = ev_entry.round;
                let text = ev_entry.text;
                let start = ev_entry.start;
                let ended = start.is_some_and(|st| st.elapsed() >= ev_entry.event.round_duration());
                let crowd = ev_entry.event.joined.load(Ordering::Relaxed);

                if ended && !c.is_ended() {
                    c.flags |= SLIM_FLAG_ENDED;
                    let bytes = encode_event_snapshot_fields(
                        &ev_entry.event,
                        c.version,
                        c.is_streamer(),
                        c.pos,
                        c.finish,
                        c.serial,
                        c.place,
                        round,
                        text,
                        start,
                        true,
                        now,
                        false,
                    );
                    let fin = !ev_entry.event.is_live_stream;
                    let peer = c.peer_addr();
                    if let Some(n) = send_reliable_stream(
                        c,
                        &mut self.slim_tx_overflow,
                        &bytes,
                        fin,
                        false,
                        false,
                        None,
                        now_ms_u32,
                        &mut self.slim_tx_buf,
                    ) {
                        self.batch.queue_tx(fd, peer, &self.slim_tx_buf[..n]);
                    }
                } else if !c.is_ended() {
                    let mut sent_dgram = false;
                    if c.datagrams_enabled() {
                        if let Some(st) = start {
                            if now < st {
                                if lobby_refresh_tick && crowd != self.last_lobby_crowd {
                                    let snap = ev_entry.event.snapshot();
                                    c.serial = c.serial.wrapping_add(1);
                                    let body = crate::event::pack_compact(
                                        c.serial,
                                        c.pos,
                                        snap.leader,
                                        snap.ranks[c.pos as usize],
                                        crowd,
                                    );
                                    let peer = c.peer_addr();
                                    if let Some(n) = encode_short_header(
                                        c,
                                        TxFrames {
                                            datagram: Some(&body),
                                            ..TxFrames::default()
                                        },
                                        now_ms_u32,
                                        &mut self.slim_tx_buf,
                                    ) {
                                        self.batch.queue_tx(fd, peer, &self.slim_tx_buf[..n]);
                                        sent_dgram = true;
                                    }
                                }
                            } else {
                                let ms = st.elapsed().as_millis() as u32;
                                if ms.saturating_sub(c.last_sent_ms) >= 1050 {
                                    let snap = ev_entry.event.snapshot();
                                    let next_serial = c.serial.wrapping_add(1);
                                    let body = crate::event::pack_compact(
                                        next_serial,
                                        c.pos,
                                        snap.leader,
                                        snap.ranks[c.pos as usize],
                                        crowd,
                                    );
                                    if body[2..] != c.last_body[2..8]
                                        || ms.saturating_sub(c.last_sent_ms) >= 3000
                                    {
                                        let peer = c.peer_addr();
                                        if let Some(n) = encode_short_header(
                                            c,
                                            TxFrames {
                                                datagram: Some(&body),
                                                ..TxFrames::default()
                                            },
                                            now_ms_u32,
                                            &mut self.slim_tx_buf,
                                        ) {
                                            c.serial = next_serial;
                                            c.last_sent_ms = ms;
                                            c.last_body = body;
                                            self.batch.queue_tx(fd, peer, &self.slim_tx_buf[..n]);
                                            sent_dgram = true;
                                        }
                                    }
                                }
                            }
                        }
                    }
                    if !sent_dgram
                        && !c.has_unacked()
                        && now_ms_u32.saturating_sub(c.last_tx_ms) >= 20_000
                    {
                        let peer = c.peer_addr();
                        if let Some(n) = encode_short_header(
                            c,
                            TxFrames {
                                ping: true,
                                ..TxFrames::default()
                            },
                            now_ms_u32,
                            &mut self.slim_tx_buf,
                        ) {
                            self.batch.queue_tx(fd, peer, &self.slim_tx_buf[..n]);
                        }
                    }
                }
            }

            for cid in to_evict {
                if let Some(&ev_sidx) = self.slim_cid_map.get(&cid) {
                    self.remove_slim_conn(ev_sidx);
                }
            }
        }

        if lobby_refresh_tick {
            if let Some(ref ev) = self.shared.scheduled_event {
                self.last_lobby_crowd = ev.joined.load(Ordering::Relaxed);
            }
        }
    }

    fn next_wait_ms(&self, now: Instant) -> i32 {
        let mut wait = if !self.event_conns.is_empty() || !self.slim_quic.is_empty() {
            Duration::from_millis(10)
        } else {
            Duration::from_millis(50)
        };
        if let Some(&Reverse((deadline, _, _))) = self.timers.peek() {
            let until = deadline.saturating_duration_since(now);
            if until < wait {
                wait = until;
            }
        }
        (wait.as_millis() as i32).clamp(1, 50)
    }
}

fn encode_event_snapshot(
    ec: &EventConn,
    round: u8,
    text: &str,
    start: Option<Instant>,
    ended: bool,
    now: Instant,
    send_text: bool,
) -> Vec<u8> {
    encode_event_snapshot_fields(
        &ec.event,
        ec.version,
        ec.is_streamer,
        ec.pos,
        ec.finish,
        ec.serial,
        ec.place,
        round,
        text,
        start,
        ended,
        now,
        send_text,
    )
}

#[allow(clippy::too_many_arguments)]
fn encode_event_snapshot_fields(
    event: &Event,
    version: u8,
    is_streamer: bool,
    pos: u8,
    finish: u32,
    serial: u16,
    place: u32,
    round: u8,
    text: &str,
    start: Option<Instant>,
    ended: bool,
    now: Instant,
    send_text: bool,
) -> Vec<u8> {
    let snap = event.snapshot();
    let crowd = event.joined.load(Ordering::Relaxed);
    let elapsed = start.map_or(0, |st| {
        if st > now {
            -(st.saturating_duration_since(now).as_millis() as i64)
        } else {
            st.elapsed().as_millis() as i64
        }
    });
    let binary = version >= BINARY;
    let has_streamer = event.has_streamer.load(Ordering::Relaxed);
    let spos = event.streamer_pos.load(Ordering::Relaxed);
    let sfin = event.streamer_finish.load(Ordering::Relaxed);

    // For a Live Stream in lobby (round == 0), embed the 16-hex stream ID in `text`
    // so the Streamer browser can immediately generate the public invite link.
    let payload_text = if event.is_live_stream && round == 0 {
        event
            .path
            .strip_prefix("stream/")
            .or_else(|| event.path.strip_prefix("tetris/"))
            .unwrap_or("")
    } else {
        text
    };

    let mut players_buf = [
        PlayerState { id: 1, pos, finish },
        PlayerState { id: 2, pos: snap.leader.max(pos), finish: 0 },
        PlayerState { id: 3, pos: spos, finish: sfin },
    ];
    let (me, players): (u8, &[PlayerState]) = if version >= STREAM_PVP && has_streamer {
        if is_streamer {
            players_buf[0] = PlayerState { id: 3, pos, finish };
            players_buf[1] = PlayerState { id: 2, pos: snap.leader.max(pos), finish: 0 };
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
        serial,
        crowd: Some(crowd),
        place: Some(place),
        locked: event.is_locked(),
    };
    state.encode(binary, send_text || (event.is_live_stream && round == 0))
}

#[inline]
#[allow(clippy::too_many_arguments)]
fn apply_event_progress(
    shard_id: usize,
    ec: &mut EventConn,
    h3: &mut H3Conn,
    conn: &mut Connection,
    serial: u16,
    pos: u8,
    reliable: bool,
    now: Instant,
    boot: Instant,
) {
    if ec.ended || ec.finish > 0 {
        return;
    }
    let round = ec.cached_round;
    let text = ec.cached_text;
    let Some(start) = ec.cached_start else {
        return;
    };
    let Some(elapsed) = now.checked_duration_since(start) else {
        return;
    };
    if round == 0 || elapsed >= ec.event.round_duration() || serial <= ec.seq {
        return;
    }
    if ec.event.is_tetris {
        if pos == OP_TETRIS_TOPOUT {
            if !reliable {
                return;
            }
            let ms = (elapsed.as_millis() as u32).max(1);
            ec.seq = serial;
            ec.place = ec.event.record_finish(ec.is_streamer, ms);
            ec.finish = ms;
            ec.ended = true;
            let bytes = encode_event_snapshot(ec, round, text, Some(start), true, now, false);
            h3.write_game(conn, &bytes);
            return;
        }
        if pos > TETRIS_MAX_POS {
            return;
        }
    } else if pos as usize > text.len() || pos as u128 > 2 + elapsed.as_millis() / 30 {
        return;
    }

    let now_ms = now.saturating_duration_since(boot).as_millis() as u64;
    let ms = elapsed.as_millis() as u32;
    let old_pos = ec.pos;
    ec.seq = serial;
    ec.pos = pos;
    ec.event.record_progress(
        shard_id,
        ec.slot,
        old_pos,
        pos,
        ec.is_streamer,
        now_ms,
        text.len(),
    );

    if !ec.event.is_tetris && pos as usize == text.len() {
        if !reliable {
            return;
        }
        let fin_ms = ms.max(1);
        ec.place = ec.event.record_finish(ec.is_streamer, fin_ms);
        ec.finish = fin_ms;
        ec.ended = true;
        let bytes = encode_event_snapshot(ec, round, text, Some(start), true, now, false);
        h3.write_game(conn, &bytes);
        if !ec.event.is_live_stream {
            h3.finish_game(conn);
        }
        return;
    }

    let next_serial = ec.serial.wrapping_add(1);
    if ec.version == STREAM_PVP {
        let (frame, body) = ec.event.build_v4_reply(pos, next_serial, false);
        ec.serial = next_serial;
        ec.last_sent_ms = ms;
        ec.last_body = body;
        h3.write_game(conn, &frame);
    } else if ec.version == STREAM_EVENT {
        let (frame, body) = ec.event.build_v3_reply(pos, next_serial);
        ec.serial = next_serial;
        ec.last_sent_ms = ms;
        ec.last_body[..8].copy_from_slice(&body);
        h3.write_game(conn, &frame);
    } else {
        let (_, body) = ec.event.build_v3_reply(pos, next_serial);
        let ok = if ec.version == BINARY {
            h3.send_datagram(conn, &body)
        } else {
            let snap = ec.event.snapshot();
            let p1 = crate::event::pack_v1(
                next_serial,
                pos,
                snap.leader.max(pos),
                snap.ranks[pos as usize],
                ec.event.joined.load(Ordering::Relaxed),
            );
            h3.send_datagram(conn, &p1)
        };
        if ok {
            ec.serial = next_serial;
            ec.last_sent_ms = ms;
            ec.last_body[..8].copy_from_slice(&body);
        }
    }
}

fn run_shard(
    shard_id: usize,
    socket: UdpSocket,
    quinn_server: Arc<QuinnServerConfig>,
    shared: Arc<SharedServer>,
) -> Result<()> {
    crate::net::pin_thread_to_core(shard_id);
    let epoll = Epoll::new()?;
    epoll.add_read(socket.as_raw_fd(), 1)?;
    epoll.add_read(shared.shard_wakes[shard_id].raw(), 2)?;

    let mut shard = Shard::new(shard_id, socket, quinn_server, shared.clone());
    let mut events = [libc::epoll_event { events: 0, u64: 0 }; 8];

    while !shared.stop.load(Ordering::Acquire) {
        let now = Instant::now();
        let timeout_ms = shard.next_wait_ms(now);
        let n = epoll.wait(&mut events, timeout_ms)?;
        let now = Instant::now();
        let mut rx_ready = false;
        let mut wake_ready = false;
        for ev in &events[..n] {
            match ev.u64 {
                1 => rx_ready = true,
                2 => wake_ready = true,
                _ => {}
            }
        }
        if wake_ready {
            shared.shard_wakes[shard_id].drain();
            shard.drain_inbox(now);
        }
        if rx_ready {
            shard.process_incoming(now);
        }
        shard.process_timers(now);
        shard.periodic_tick(now);
        shard.flush_dirty(now);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::Ipv4Addr;

    fn test_shared() -> SharedServer {
        SharedServer {
            local: true,
            cap: 16,
            num_shards: 1,
            slim_enabled: true,
            active_conns: AtomicUsize::new(0),
            quinn_conns: AtomicUsize::new(0),
            slim_conns: AtomicUsize::new(0),
            scheduled_event: None,
            stream_key: None,
            live_streams: Arc::new(Mutex::new(FxHashMap::default())),
            lobby: Mutex::new(Lobby::default()),
            shard_wakes: vec![Arc::new(EventFd::new().unwrap())],
            shard_inboxes: vec![Mutex::new(Vec::new())],
            stop: AtomicBool::new(false),
        }
    }

    fn mk_racer(id: u8, cid_byte: u8, ip: Ipv4Addr) -> Racer {
        Racer {
            shard_id: 0,
            slab_idx: id as usize,
            conn_seq: id as u64,
            client_id: [cid_byte; 16],
            remote_ip: IpAddr::V4(ip),
            binary: true,
            sent_round: None,
            id,
            pos: 0,
            finish: 0,
            seq: 0,
        }
    }

    #[test]
    fn room_password_kick_ban_unban_and_host_auth() {
        let shared = test_shared();
        let mut room = Room::default();
        let pub_ip_a = IpAddr::V4(Ipv4Addr::new(203, 0, 113, 10));
        let pub_ip_b = IpAddr::V4(Ipv4Addr::new(203, 0, 113, 11));
        let loopback = IpAddr::V4(Ipv4Addr::LOCALHOST);

        room.players.push(mk_racer(1, 0x11, Ipv4Addr::LOCALHOST));
        room.players.push(mk_racer(2, 0x22, Ipv4Addr::new(203, 0, 113, 10)));
        room.players.push(mk_racer(3, 0x33, Ipv4Addr::LOCALHOST));

        // Non-host cannot set password, kick, ban, or unban.
        assert!(!room.set_password(2, b"secret", &shared));
        assert!(!room.kick(2, 1, &shared));
        assert!(!room.ban(2, 3, &shared));
        assert!(!room.unban(2, 0, &shared));
        // Host cannot kick or ban self.
        assert!(!room.kick(1, 1, &shared));
        assert!(!room.ban(1, 1, &shared));

        // Host sets password; empty or wrong fails, brute-force locks out, right passes on fresh IP.
        assert!(room.set_password(1, b"hunter2", &shared));
        assert_eq!(room.check_password(pub_ip_a, b"").unwrap_err().0, NOTICE_PASSWORD_REQUIRED);
        for _ in 0..MAX_AUTH_FAILS {
            assert_eq!(room.check_password(pub_ip_a, b"wrong").unwrap_err().0, NOTICE_WRONG_PASSWORD);
        }
        assert_eq!(room.check_password(pub_ip_a, b"hunter2").unwrap_err().0, NOTICE_RATE_LIMITED);
        assert!(room.check_password(pub_ip_b, b"hunter2").is_ok());

        // Host kicks Racer 3: removed, NOT banned, CloseConn uses NOTICE_KICKED.
        shared.shard_inboxes[0].lock().unwrap().clear();
        assert!(room.kick(1, 3, &shared));
        assert_eq!(room.players.len(), 2);
        assert!(!room.is_banned(&[0x33; 16], loopback));
        assert!(shared.shard_inboxes[0].lock().unwrap().iter().any(|c| matches!(
            c,
            ShardCmd::CloseConn { slab_idx: 3, notice_code, .. } if *notice_code == NOTICE_KICKED
        )));

        // Re-add Racer 3 (loopback) and ban both Racer 2 (public IP) and Racer 3 (loopback).
        room.players.push(mk_racer(3, 0x33, Ipv4Addr::LOCALHOST));
        shared.shard_inboxes[0].lock().unwrap().clear();
        assert!(room.ban(1, 2, &shared));
        assert!(room.ban(1, 3, &shared));
        assert_eq!(room.players.len(), 1);
        assert_eq!(room.bans.len(), 2);
        // Racer 2 banned by BOTH client_id (even from new IP) AND public IP (even with fresh client_id).
        assert!(room.is_banned(&[0x22; 16], pub_ip_b));
        assert!(room.is_banned(&[0x99; 16], pub_ip_a));
        // Racer 3 (loopback) banned by client_id, NOT blocking unrelated loopback clients.
        assert!(room.is_banned(&[0x33; 16], loopback));
        assert!(!room.is_banned(&[0x44; 16], loopback));

        // Unban Racer 2 by ban_id; Racer 3 stays banned.
        let ban2_id = room.bans.iter().find(|b| b.seat_id == 2).unwrap().ban_id;
        assert!(room.unban(1, ban2_id, &shared));
        assert!(!room.is_banned(&[0x22; 16], pub_ip_a));
        assert!(room.is_banned(&[0x33; 16], loopback));

        // Unban all (ban_id = 0) clears remaining bans.
        assert!(room.unban(1, 0, &shared));
        assert!(room.bans.is_empty());
        assert!(!room.is_banned(&[0x33; 16], loopback));

        // Host clears password.
        assert!(room.set_password(1, b"", &shared));
        assert!(room.password.is_none());
        assert!(room.check_password(pub_ip_a, b"").is_ok());
    }

    #[test]
    fn private_tetris_room_seed_attack_topout_and_moderation() {
        let shared = test_shared();
        let mut room = Room {
            is_tetris: true,
            ..Room::default()
        };
        let pub_ip = IpAddr::V4(Ipv4Addr::new(203, 0, 113, 55));

        room.players.push(mk_racer(1, 0x11, Ipv4Addr::LOCALHOST));
        room.players.push(mk_racer(2, 0x22, Ipv4Addr::new(203, 0, 113, 55)));
        room.players.push(mk_racer(3, 0x33, Ipv4Addr::LOCALHOST));

        // Password, kick, ban, unban work identically in private Tetris rooms.
        assert!(room.set_password(1, b"tetpw", &shared));
        assert_eq!(room.check_password(pub_ip, b"").unwrap_err().0, NOTICE_PASSWORD_REQUIRED);
        assert!(room.check_password(pub_ip, b"tetpw").is_ok());
        assert!(room.ban(1, 3, &shared));
        assert!(room.is_banned(&[0x33; 16], IpAddr::V4(Ipv4Addr::LOCALHOST)));
        let bid = room.bans[0].ban_id;
        assert!(room.unban(1, bid, &shared));
        room.players.push(mk_racer(3, 0x33, Ipv4Addr::LOCALHOST));

        // Start emits deterministic 16-hex 7-bag seed.
        room.start(1, &shared);
        assert_eq!(room.round, 1);
        assert_eq!(room.text, tetris_seed_at(1));
        assert_eq!(room.text.len(), 16);
        assert!(!room.ended);

        // Simulate countdown elapsed so progress and attacks are active.
        room.start = Some(Instant::now() - Duration::from_secs(2));

        // Live progress accepts up to 250 lines without typing text.len() or speed cap.
        room.progress(1, [1, 1, 0, 180], false, &shared);
        room.progress(2, [1, 1, 0, 250], true, &shared);
        assert_eq!(room.players[0].pos, 180);
        assert_eq!(room.players[1].pos, 250);
        // Invalid pos (> 250 and != 252) ignored.
        room.progress(1, [1, 2, 0, 251], true, &shared);
        assert_eq!(room.players[0].pos, 180);

        // Garbage attack opcode sends [4, 0, 0xFD, 0xFB, sender_id, lines] to OTHER active players.
        shared.shard_inboxes[0].lock().unwrap().clear();
        assert!(!room.tetris_attack(1, 0, &shared));
        assert!(!room.tetris_attack(1, 5, &shared));
        assert!(room.tetris_attack(1, 4, &shared));
        {
            let cmds = shared.shard_inboxes[0].lock().unwrap();
            let recipients: Vec<(usize, Vec<u8>)> = cmds
                .iter()
                .filter_map(|c| match c {
                    ShardCmd::SendStream { slab_idx, data, .. } => Some((*slab_idx, data.clone())),
                    _ => None,
                })
                .collect();
            assert_eq!(recipients.len(), 2);
            assert!(recipients.contains(&(2, vec![4, 0, 0xFD, OP_TETRIS_ATTACK, 1, 4])));
            assert!(recipients.contains(&(3, vec![4, 0, 0xFD, OP_TETRIS_ATTACK, 1, 4])));
        }

        // Unreliable topout is ignored; reliable topout records finish & preserves real lines.
        room.progress(2, [1, 2, 0, OP_TETRIS_TOPOUT], false, &shared);
        assert_eq!(room.players[1].finish, 0);
        room.progress(2, [1, 2, 0, OP_TETRIS_TOPOUT], true, &shared);
        assert!(room.players[1].finish > 0);
        assert_eq!(room.players[1].pos, 250); // NOT overwritten with 252
        assert!(!room.ended); // 2 survivors remain (1 and 3)

        // Eliminated player cannot send attacks; attacks skip eliminated players.
        assert!(!room.tetris_attack(2, 2, &shared));
        shared.shard_inboxes[0].lock().unwrap().clear();
        assert!(room.tetris_attack(1, 2, &shared));
        {
            let cmds = shared.shard_inboxes[0].lock().unwrap();
            assert_eq!(cmds.len(), 1);
            assert!(matches!(
                &cmds[0],
                ShardCmd::SendStream { slab_idx: 3, data, .. } if data == &vec![4, 0, 0xFD, OP_TETRIS_ATTACK, 1, 2]
            ));
        }

        // Second topout leaves 1 survivor -> round ends cleanly!
        room.progress(3, [1, 1, 0, OP_TETRIS_TOPOUT], true, &shared);
        assert!(room.ended);
        assert_eq!(room.players[0].finish, 0); // Player 1 is last player standing!

        // Rematch advances to next deterministic seed.
        room.start(1, &shared);
        assert_eq!(room.round, 2);
        assert_eq!(room.text, tetris_seed_at(2));
        assert!(!room.ended);
    }
}
