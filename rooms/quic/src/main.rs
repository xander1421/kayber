mod cluster;
mod engine;
mod event;
mod h3;
mod net;
mod slim_quic;
mod tls;
mod uring;
mod wss;

#[cfg(test)]
mod load;

use anyhow::{Result, ensure};
use rustc_hash::FxHashMap;
use serde::Serialize;
use std::{
    env,
    sync::{Arc, Mutex},
};

pub const LIMIT: usize = 10;
// Client hello 1 keeps legacy JSON clients working.
pub const BINARY: u8 = 2;
pub const STREAM_EVENT: u8 = 3;
pub const STREAM_PVP: u8 = 4;
pub const HELLO_AUTH: u8 = 5;

pub const OP_KICK: u8 = 4;
pub const OP_BAN: u8 = 5;
pub const OP_SET_PASSWORD: u8 = 6;
pub const OP_UNBAN: u8 = 7;
pub const OP_STREAM_PASSWORD: u8 = 0xFD;
pub const OP_STREAM_START: u8 = 0xFF;
pub const MAX_PASSWORD_LEN: usize = 64;
pub const MAX_AUTH_FAILS: u8 = 10;

pub const NOTICE_PASSWORD_REQUIRED: u8 = 1;
pub const NOTICE_WRONG_PASSWORD: u8 = 2;
pub const NOTICE_BANNED: u8 = 3;
pub const NOTICE_KICKED: u8 = 4;
pub const NOTICE_RATE_LIMITED: u8 = 5;
pub const NOTICE_ROOM_UNAVAILABLE: u8 = 6;

pub type LiveStreamMap = Arc<Mutex<FxHashMap<String, Arc<event::Event>>>>;

pub fn encode_notice(code: u8, message: &str) -> Vec<u8> {
    let msg = message.as_bytes();
    let body_len = 3 + msg.len();
    let mut out = Vec::with_capacity(2 + body_len);
    out.extend_from_slice(&(body_len as u16).to_le_bytes());
    out.extend_from_slice(&[0xFD, 0xFD, code]);
    out.extend_from_slice(msg);
    out
}

pub fn encode_ban_list(entries: &[(u8, u8)]) -> Vec<u8> {
    let count = entries.len().min(64);
    let body_len = 3 + count * 2;
    let mut out = Vec::with_capacity(2 + body_len);
    out.extend_from_slice(&(body_len as u16).to_le_bytes());
    out.extend_from_slice(&[0xFD, 0xFC, count as u8]);
    for &(ban_id, seat_id) in &entries[..count] {
        out.push(ban_id);
        out.push(seat_id);
    }
    out
}

#[derive(Clone)]
pub struct PasswordLock {
    salt: [u8; 16],
    hash: [u8; 32],
}

impl PasswordLock {
    pub fn new(password: &[u8]) -> Option<Self> {
        if password.is_empty() || password.len() > MAX_PASSWORD_LEN {
            return None;
        }
        let mut salt = [0u8; 16];
        rand::Rng::fill_bytes(&mut rand::rng(), &mut salt);
        let hash = Self::hash_with(&salt, password);
        Some(Self { salt, hash })
    }

    fn hash_with(salt: &[u8; 16], password: &[u8]) -> [u8; 32] {
        let mut ctx = aws_lc_rs::digest::Context::new(&aws_lc_rs::digest::SHA256);
        ctx.update(salt);
        ctx.update(password);
        let digest = ctx.finish();
        let mut out = [0u8; 32];
        out.copy_from_slice(digest.as_ref());
        out
    }

    pub fn verify(&self, password: &[u8]) -> bool {
        if password.is_empty() || password.len() > MAX_PASSWORD_LEN {
            return false;
        }
        let actual = Self::hash_with(&self.salt, password);
        aws_lc_rs::constant_time::verify_slices_are_equal(&actual, &self.hash).is_ok()
    }
}

#[derive(Serialize)]
pub struct PlayerState {
    pub id: u8,
    pub pos: u8,
    pub finish: u32,
}

#[derive(Serialize)]
pub struct Snapshot<'a> {
    pub players: &'a [PlayerState],
    pub me: u8,
    pub round: u8,
    pub text: &'a str,
    pub elapsed: i64,
    pub ended: bool,
    pub serial: u16,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub crowd: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub place: Option<u32>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub locked: bool,
}

impl Snapshot<'_> {
    // Length-prefixed little-endian frames. The remaining bytes after the
    // player records are UTF-8 text. An empty suffix reuses the current round.
    pub fn encode(&self, binary: bool, send_text: bool) -> Vec<u8> {
        if !binary {
            return self.line();
        }
        let text = if send_text { self.text.as_bytes() } else { &[] };
        let len = 10 + 8 * usize::from(self.crowd.is_some()) + self.players.len() * 6 + text.len();
        let mut b = Vec::with_capacity(len + 2);
        b.extend_from_slice(
            &u16::try_from(len)
                .expect("bounded race frame")
                .to_le_bytes(),
        );
        b.extend_from_slice(&[
            self.round,
            u8::from(self.ended)
                | (u8::from(self.crowd.is_some()) << 1)
                | (u8::from(self.locked) << 2),
            self.me,
            self.players.len() as u8,
        ]);
        b.extend_from_slice(&self.serial.to_le_bytes());
        b.extend_from_slice(&(self.elapsed as i32).to_le_bytes());
        if let Some(crowd) = self.crowd {
            b.extend_from_slice(&crowd.to_le_bytes());
            b.extend_from_slice(&self.place.unwrap_or(0).to_le_bytes());
        }
        for p in self.players {
            b.extend_from_slice(&[p.id, p.pos]);
            b.extend_from_slice(&p.finish.to_le_bytes());
        }
        b.extend_from_slice(text);
        b
    }

    pub fn line(&self) -> Vec<u8> {
        let mut bytes = Vec::with_capacity(128 + self.text.len() + 40 * self.players.len());
        serde_json::to_writer(&mut bytes, self).expect("snapshot contains only JSON primitives");
        bytes.push(b'\n');
        bytes
    }
}

pub fn default_shards() -> usize {
    if let Ok(v) = env::var("KAYBER_WORKERS") {
        if let Ok(n) = v.parse::<usize>() {
            return n.clamp(1, event::MAX_SHARDS);
        }
    }
    let cpus = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(4);
    // One shard per physical core up to 8 (optimal cache locality on 8-core hosts).
    (cpus / 2).clamp(2, 8)
}

fn main() -> Result<()> {
    let local = env::var_os("KAYBER_CERT").is_none();
    let identity = if local {
        let id = tls::CertIdentity::self_signed(&["localhost", "127.0.0.1"])?;
        println!("Local certificate hash {:?}", id.sha256);
        id
    } else {
        tls::CertIdentity::load_pem(&env::var("KAYBER_CERT")?, &env::var("KAYBER_KEY")?)?
    };
    let addr = if local {
        "127.0.0.1:4433"
    } else {
        "0.0.0.0:4433"
    };
    let cap = env::var("KAYBER_MAX_CONNECTIONS")
        .unwrap_or_else(|_| "128".into())
        .parse::<usize>()?;
    ensure!((1..=event::MAX).contains(&cap));
    let shards = default_shards();
    let scheduled = event::Event::schedule(cap, shards)?;
    let stream_key = env::var("KAYBER_STREAM_KEY")
        .ok()
        .filter(|s| !s.is_empty());

    let live_streams: LiveStreamMap = Arc::new(Mutex::new(FxHashMap::default()));

    // Optional Lever 6: 1-KiB regional histogram fanout coordinator / edge relay.
    let cluster_psk = cluster::cluster_key_from_env();
    let _coord = if let Ok(bind) = env::var("KAYBER_CLUSTER_COORD") {
        if !bind.is_empty() {
            let h = cluster::ClusterCoordinator::start(&bind, cluster_psk.clone())?;
            println!("Cluster coordinator listening on {}", h.local_addr());
            Some(h)
        } else {
            None
        }
    } else {
        None
    };
    let _edge = if let (Ok(upstream), Some(ev)) =
        (env::var("KAYBER_CLUSTER_UPSTREAM"), scheduled.as_ref())
    {
        if !upstream.is_empty() {
            let region_id: u16 = env::var("KAYBER_REGION_ID")
                .ok()
                .and_then(|v| v.parse().ok())
                .unwrap_or(1);
            let addr: std::net::SocketAddr = upstream.parse()?;
            let h = cluster::ClusterEdgeClient::start(addr, region_id, ev.clone(), cluster_psk)?;
            println!("Cluster edge region {region_id} synced to {addr}");
            Some(h)
        } else {
            None
        }
    } else {
        None
    };

    // Start ultra-compact extracted-AEAD TLS 1.3 WebSocket server on TCP 4433 alongside
    // HTTP/3 WebTransport on UDP 4433 (sharing the exact same cert, Event & live streams).
    let wss_addr = env::var("KAYBER_WSS_ADDR").unwrap_or_else(|_| addr.to_owned());
    let _wss = wss::start_wss_server(
        &wss_addr,
        identity.clone_identity(),
        local,
        cap,
        shards,
        scheduled.clone(),
        stream_key.clone(),
        live_streams.clone(),
    )?;

    let handle = engine::start_server(
        addr,
        identity,
        local,
        cap,
        shards,
        scheduled,
        stream_key,
        live_streams,
    )?;
    handle.wait_forever();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    #[test]
    #[ignore = "manual CPU benchmark for reliable finish messages"]
    fn encode_finishes() {
        use std::hint::black_box;
        let text = "a".repeat(100);
        let players = [
            PlayerState {
                id: 1,
                pos: 100,
                finish: 60000,
            },
            PlayerState {
                id: 2,
                pos: 100,
                finish: 0,
            },
        ];
        let msg = Snapshot {
            players: &players,
            me: 1,
            round: 1,
            text: &text,
            elapsed: 60000,
            ended: true,
            serial: 100,
            crowd: Some(20000),
            place: Some(10842),
            locked: false,
        };
        assert_eq!(msg.encode(true, false).len(), 32);
        for version in [1, BINARY] {
            let start = Instant::now();
            for _ in 0..100_000 {
                black_box(black_box(&msg).encode(version == BINARY, false));
            }
            eprintln!(
                "v{version} 100k finishes in {:?}, {} bytes each",
                start.elapsed(),
                msg.encode(version == BINARY, false).len()
            );
        }
    }

    #[test]
    fn snapshot_is_one_line_and_omits_event_fields_in_private_rooms() {
        let mut snapshot = Snapshot {
            players: &[PlayerState {
                id: 1,
                pos: 2,
                finish: 0,
            }],
            me: 1,
            round: 2,
            text: "quote \"hello\"\nnext",
            elapsed: -1000,
            ended: false,
            serial: 3,
            crowd: None,
            place: None,
            locked: false,
        };
        let initial = snapshot.encode(true, true);
        assert_eq!(&initial[18..], snapshot.text.as_bytes());
        assert_eq!(
            u16::from_le_bytes([initial[0], initial[1]]) as usize,
            initial.len() - 2
        );
        assert_eq!(
            &snapshot.encode(true, false)[2..],
            &[2, 0, 1, 1, 3, 0, 24, 252, 255, 255, 1, 2, 0, 0, 0, 0]
        );
        let bytes = snapshot.encode(false, true);
        assert_eq!(bytes.last(), Some(&b'\n'));
        assert_eq!(bytes.iter().filter(|&&c| c == b'\n').count(), 1);
        let decoded: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(
            decoded,
            serde_json::json!({
                "players":[{"id":1,"pos":2,"finish":0}], "me":1, "round":2,
                "text":snapshot.text, "elapsed":-1000, "ended":false, "serial":3
            })
        );
        snapshot.crowd = Some(100_000);
        snapshot.place = Some(0);
        let event: serde_json::Value = serde_json::from_slice(&snapshot.line()).unwrap();
        assert_eq!(event["crowd"], 100_000);
        assert_eq!(event["place"], 0);
    }
}
