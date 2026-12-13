mod event;
// One CONNECT per player. Reliable stream for lobby/start/finish, datagrams for progress.
use anyhow::{Result, ensure};
use serde_json::json;
use std::{
    collections::HashMap,
    env,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use tokio::{io::AsyncReadExt, sync::mpsc, time::timeout};
use wtransport::{Connection, Endpoint, Identity, ServerConfig, endpoint::IncomingSession};

const LIMIT: usize = 10;
const ROUND: Duration = Duration::from_secs(180);
const COUNTDOWN: Duration = Duration::from_millis(3500);
type Shared = Arc<Mutex<Lobby>>;
#[derive(Default)]
struct Lobby {
    rooms: HashMap<String, Room>,
    waiting: Option<String>,
}
struct Racer {
    id: u8,
    conn: Connection,
    out: mpsc::Sender<String>,
    pos: u8,
    finish: u32,
    seq: u16,
}
#[derive(Default)]
struct Room {
    players: Vec<Racer>,
    round: u8,
    text: String,
    start: Option<Instant>,
    ended: bool,
    dirty: bool,
    serial: u16,
}

impl Room {
    fn state(&mut self) {
        self.ended = self.start.is_some()
            && (self.players.iter().all(|p| p.finish > 0)
                || self.start.unwrap().elapsed() >= ROUND);
        let elapsed = self.start.map_or(0, |t| {
            if t > Instant::now() {
                -(t.saturating_duration_since(Instant::now()).as_millis() as i64)
            } else {
                t.elapsed().as_millis() as i64
            }
        });
        let players = self
            .players
            .iter()
            .map(|p| json!({"id":p.id,"pos":p.pos,"finish":p.finish}))
            .collect::<Vec<_>>();
        for p in &self.players {
            let msg = json!({"players":players,"me":p.id,"round":self.round,"text":self.text,"elapsed":elapsed,"ended":self.ended,"serial":self.serial});
            if p.out.try_send(format!("{msg}\n")).is_err() {
                p.conn.close(1u32.into(), b"Slow connection");
            }
        }
    }
    fn start(&mut self, id: u8) {
        if self.players[0].id != id
            || self.players.len() < 2
            || (self.start.is_some() && !self.ended)
        {
            return;
        }
        let passages: Vec<&str> =
            serde_json::from_str(include_str!("../../passages.json")).unwrap();
        self.text = passages[self.round as usize % passages.len()].into();
        self.round += 1;
        self.serial = 0;
        self.start = Some(Instant::now() + COUNTDOWN);
        for p in &mut self.players {
            p.pos = 0;
            p.finish = 0;
            p.seq = 0;
        }
        self.state()
    }
    fn progress(&mut self, id: u8, [round, lo, hi, pos]: [u8; 4], reliable: bool) {
        let Some(start) = self.start else { return };
        let Some(elapsed) = Instant::now().checked_duration_since(start) else {
            return;
        };
        let seq = u16::from_le_bytes([lo, hi]);
        if self.round != round
            || self.ended
            || elapsed >= ROUND
            || pos as usize > self.text.len()
            || pos as u128 > 2 + elapsed.as_millis() / 30
        {
            return;
        }
        let p = self.players.iter_mut().find(|p| p.id == id).unwrap();
        if seq <= p.seq || p.finish > 0 {
            return;
        }
        if pos as usize == self.text.len() {
            if !reliable {
                return;
            }
            p.pos = pos;
            p.finish = elapsed.as_millis() as u32;
            self.state()
        } else {
            p.seq = seq;
            p.pos = pos;
            self.dirty = true;
        }
    }
    fn flush(&mut self) {
        if self.ended {
            return;
        }
        if self.start.is_some_and(|s| s.elapsed() >= ROUND) {
            self.state();
            return;
        }
        if !self.dirty {
            return;
        }
        self.dirty = false;
        self.serial += 1;
        let mut packet = [0u8; 3 + LIMIT];
        packet[0] = self.round;
        packet[1..3].copy_from_slice(&self.serial.to_le_bytes());
        for p in &self.players {
            packet[2 + p.id as usize] = p.pos
        }
        for p in &self.players {
            let _ = p.conn.send_datagram(packet.as_slice());
        }
    }
}

async fn play(
    incoming: IncomingSession,
    shared: Shared,
    local: bool,
    event: Option<Arc<event::Event>>,
) -> Result<()> {
    let req = timeout(Duration::from_secs(10), incoming).await??;
    let origin = req.origin().unwrap_or_default();
    if !matches!(
        origin,
        "https://www.alexpruteanu.cloud"
            | "https://kayber.vercel.app"
            | "https://www.kayker.alexpruteanu.cloud"
    ) && !(local
        && matches!(
            origin,
            "http://localhost:8080" | "http://127.0.0.1:8080" | "http://localhost:18793"
        ))
    {
        req.forbidden().await;
        return Ok(());
    }
    let path = req.path().trim_start_matches('/').to_string();
    if let Some(event) = event {
        if event.path == path {
            return timeout(Duration::from_secs(500), event.join(req)).await?;
        }
        req.not_found().await;
        return Ok(());
    }
    if path != "match" && !(path.len() == 32 && path.bytes().all(|c| c.is_ascii_hexdigit())) {
        req.not_found().await;
        return Ok(());
    }
    let conn = req.accept().await?;
    let (mut tx, mut rx) = timeout(Duration::from_secs(10), conn.accept_bi()).await??;
    ensure!(timeout(Duration::from_secs(5), rx.read_u8()).await?? == 1);
    let (out, mut events) = mpsc::channel(16);
    let (room, id) = {
        let mut lobby = shared.lock().unwrap();
        let room = if path == "match" {
            if let Some(pair) = lobby.waiting.take() {
                pair
            } else {
                let pair = format!("pair-{}", conn.stable_id());
                lobby.waiting = Some(pair.clone());
                pair
            }
        } else {
            path
        };
        let r = lobby.rooms.entry(room.clone()).or_default();
        if r.players.len() >= LIMIT || (r.start.is_some() && !r.ended) {
            conn.close(1u32.into(), b"Room full or race underway");
            return Ok(());
        }
        let id = (1..=LIMIT as u8)
            .find(|i| r.players.iter().all(|p| p.id != *i))
            .unwrap();
        r.players.push(Racer {
            id,
            conn: conn.clone(),
            out,
            pos: 0,
            finish: 0,
            seq: 0,
        });
        r.state();
        (room, id)
    };
    let result = timeout(Duration::from_secs(600), async {
        let mut window = Instant::now();
        let mut count = 0;
        loop {
            tokio::select! {
                _ = conn.closed() => break,
                Some(msg) = events.recv() => {
                    tx.write_all(msg.as_bytes()).await?;
                    continue;
                }
                cmd = rx.read_u8() => match cmd? {
                    2 => shared.lock().unwrap().rooms.get_mut(&room).unwrap().start(id),
                    3 => {
                        let mut data = [0; 4];
                        rx.read_exact(&mut data).await?;
                        shared.lock().unwrap().rooms.get_mut(&room).unwrap().progress(id,data,true);
                    }
                    _ => break,
                },
                msg = conn.receive_datagram() => {
                    let data = msg?;
                    let packet = <[u8; 4]>::try_from(&data[..])?;
                    shared.lock().unwrap().rooms.get_mut(&room).unwrap().progress(id,packet,false);
                }
            }
            if window.elapsed().as_secs() > 0 {
                window = Instant::now();
                count = 0;
            }
            count += 1;
            ensure!(count <= 12);
        }
        Ok::<_, anyhow::Error>(())
    })
    .await;
    let mut l = shared.lock().unwrap();
    let r = l.rooms.get_mut(&room).unwrap();
    r.players.retain(|p| p.id != id);
    if r.players.is_empty() {
        l.rooms.remove(&room);
        if l.waiting.as_ref() == Some(&room) {
            l.waiting = None
        }
    } else {
        r.state()
    }
    result?
}

// The whole event shares a single socket. Absorb bursts of QUIC ACKs and progress
// updates within the host's per-socket limits, without changing global sysctls.
fn race_socket(address: &str) -> Result<std::net::UdpSocket> {
    let socket = std::net::UdpSocket::bind(address)?;
    let options = socket2::SockRef::from(&socket);
    options.set_recv_buffer_size(4 * 1024 * 1024)?;
    options.set_send_buffer_size(4 * 1024 * 1024)?;
    socket.set_nonblocking(true)?;
    Ok(socket)
}

fn race_config(socket: std::net::UdpSocket, identity: Identity) -> ServerConfig {
    // HTTP/3 control and QPACK, CONNECT and one game stream. Leave spare
    // streams for browser setup. Our largest datagram is only 13 bytes.
    let mut transport = wtransport::config::QuicTransportConfig::default();
    transport
        .max_concurrent_bidi_streams(4u32.into())
        .max_concurrent_uni_streams(8u32.into())
        .stream_receive_window(16_384u32.into())
        .receive_window(65_536u32.into())
        .send_window(65_536)
        .datagram_receive_buffer_size(Some(4096))
        .datagram_send_buffer_size(4096)
        .mtu_discovery_config(None);
    ServerConfig::builder()
        .with_bind_socket(socket)
        .with_custom_transport(identity, transport)
        .keep_alive_interval(Some(Duration::from_secs(10)))
        .build()
}

// Keep QUIC tasks near the shared socket instead of waking every CPU on the host.
#[tokio::main(worker_threads = 2)]
async fn main() -> Result<()> {
    let local = env::var_os("KAYBER_CERT").is_none();
    let identity = if local {
        let cert = Identity::self_signed(["localhost", "127.0.0.1"])?;
        let hash = cert.certificate_chain().as_slice()[0].hash();
        println!("Local certificate hash {:?}", hash.as_ref());
        cert
    } else {
        Identity::load_pemfiles(env::var("KAYBER_CERT")?, env::var("KAYBER_KEY")?).await?
    };
    let addr = if local {
        "127.0.0.1:4433"
    } else {
        "0.0.0.0:4433"
    };
    let server = Endpoint::server(race_config(race_socket(addr)?, identity))?;
    let cap = env::var("KAYBER_MAX_CONNECTIONS")
        .unwrap_or_else(|_| "128".into())
        .parse::<usize>()?;
    ensure!((1..=100_000).contains(&cap));
    let permits = Arc::new(tokio::sync::Semaphore::new(cap));
    let event = event::Event::schedule(cap)?;
    let lobby = Shared::default();
    let mut interval = tokio::time::interval(Duration::from_millis(120));
    loop {
        tokio::select! {
            _ = interval.tick(), if event.is_none() => {
                for room in lobby.lock().unwrap().rooms.values_mut() {
                    room.flush();
                }
            }
            incoming = server.accept() => {
                if let Ok(permit) = permits.clone().try_acquire_owned() {
                    let session = play(incoming, lobby.clone(), local, event.clone());
                    tokio::spawn(async move {
                        let _permit = permit;
                        let _ = session.await;
                    });
                }
            }
        }
    }
}
