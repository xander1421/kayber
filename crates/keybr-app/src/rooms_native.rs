//! Native desktop WebSocket multiplayer transport for Kayber Online Rooms.
//! Speaks the exact Cloudflare Durable Object protocol at
//! `wss://kayber-rooms.alexpruteanu.workers.dev/` so desktop and web players
//! race together in private rooms, 1v1 matchmaking, and Stream PvP lobbies.

use std::collections::VecDeque;
use std::io::ErrorKind;
use std::net::TcpStream;
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use tungstenite::client::IntoClientRequest;
use tungstenite::http::HeaderValue;
use tungstenite::stream::MaybeTlsStream;
use tungstenite::{Error as WsError, Message, WebSocket, connect};

const ROOMS_WS_BASE: &str = "wss://kayber-rooms.alexpruteanu.workers.dev/";
const SITE_ORIGIN: &str = "https://www.alexpruteanu.cloud";
const SHARE_BASE: &str = "https://www.alexpruteanu.cloud/kayber/";

pub enum PollEvent {
    Empty,
    Json(String),
    #[allow(dead_code)]
    Binary(Vec<u8>),
}

enum WorkerCmd {
    SendText(String),
    Close,
}

struct ActiveConn {
    tx: Sender<WorkerCmd>,
}

struct NativeRooms {
    client_id: String,
    conn_gen: u64,
    active: Option<ActiveConn>,
    events: VecDeque<String>,
    invite_link: String,
    auth_target: String,
    timing: String,
    round: u32,
    text_len: usize,
    crowd: u32,
    me: u8,
    ended: bool,
    position: usize,
    acknowledged: usize,
    sent_at: Option<Instant>,
    queued_at: Option<Instant>,
}

impl NativeRooms {
    fn new() -> Self {
        Self {
            client_id: load_or_create_client_id(),
            conn_gen: 0,
            active: None,
            events: VecDeque::new(),
            invite_link: String::new(),
            auth_target: String::new(),
            timing: String::new(),
            round: 0,
            text_len: 0,
            crowd: 0,
            me: 0,
            ended: false,
            position: 0,
            acknowledged: 0,
            sent_at: None,
            queued_at: None,
        }
    }

    fn push_status(&mut self, status: &str, auth_required: bool) {
        let obj = if auth_required {
            serde_json::json!({ "status": status, "auth_required": true })
        } else {
            serde_json::json!({ "status": status })
        };
        self.events.push_back(obj.to_string());
    }

    fn disconnect(&mut self) {
        self.conn_gen = self.conn_gen.wrapping_add(1);
        if let Some(conn) = self.active.take() {
            let _ = conn.tx.send(WorkerCmd::Close);
        }
        self.invite_link.clear();
        self.auth_target.clear();
        self.timing.clear();
        self.round = 0;
        self.text_len = 0;
        self.crowd = 0;
        self.me = 0;
        self.ended = false;
        self.position = 0;
        self.acknowledged = 0;
        self.sent_at = None;
        self.queued_at = None;
    }

    fn connect_target(&mut self, target: &str, password: &str) {
        self.disconnect();
        let conn_gen = self.conn_gen;
        let is_match = target == "match";
        let is_stream = target.starts_with("stream/");
        self.invite_link = if is_stream {
            let sid = target.trim_start_matches("stream/");
            format!("{SHARE_BASE}#stream={sid}")
        } else if !is_match {
            format!("{SHARE_BASE}#room={target}")
        } else {
            String::new()
        };
        let status = if is_match {
            "Finding another racer…"
        } else {
            "Connecting…"
        };
        self.push_status(status, false);

        let url = if is_match {
            format!("{ROOMS_WS_BASE}match")
        } else {
            format!("{ROOMS_WS_BASE}{target}?v=2")
        };
        let cid = self.client_id.clone();
        let pw = password.to_string();
        let target_owned = target.to_string();
        let (tx, rx) = mpsc::channel::<WorkerCmd>();
        self.active = Some(ActiveConn { tx });

        std::thread::Builder::new()
            .name("kayber-room-ws".into())
            .spawn(move || ws_worker(conn_gen, url, target_owned, is_match, cid, pw, rx))
            .ok();
    }

    fn send_cmd(&self, text: String) {
        if let Some(conn) = &self.active {
            let _ = conn.tx.send(WorkerCmd::SendText(text));
        }
    }
}

static STATE: OnceLock<Mutex<NativeRooms>> = OnceLock::new();

fn state() -> &'static Mutex<NativeRooms> {
    STATE.get_or_init(|| Mutex::new(NativeRooms::new()))
}

fn load_or_create_client_id() -> String {
    let path = config_cid_path();
    if let Ok(raw) = std::fs::read_to_string(&path) {
        let s = raw.trim().to_ascii_lowercase();
        if s.len() == 32 && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')) {
            return s;
        }
    }
    let cid = random_hex(16);
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let _ = std::fs::write(&path, &cid);
    cid
}

fn config_cid_path() -> std::path::PathBuf {
    if let Ok(xdg) = std::env::var("XDG_CONFIG_HOME") {
        if !xdg.trim().is_empty() {
            return std::path::PathBuf::from(xdg)
                .join("keybr-rs")
                .join("client-id");
        }
    }
    if let Ok(home) = std::env::var("HOME") {
        return std::path::PathBuf::from(home)
            .join(".config")
            .join("keybr-rs")
            .join("client-id");
    }
    std::path::PathBuf::from("kayber-client-id")
}

fn random_hex(bytes_len: usize) -> String {
    let mut buf = vec![0u8; bytes_len];
    if getrandom::fill(&mut buf).is_err() {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0x4242_1337);
        for (i, b) in buf.iter_mut().enumerate() {
            *b = ((nanos >> ((i % 16) * 4)) as u8) ^ (i as u8).wrapping_mul(53);
        }
    }
    let mut s = String::with_capacity(bytes_len * 2);
    for b in buf {
        use std::fmt::Write;
        let _ = write!(&mut s, "{b:02x}");
    }
    s
}

/// Parses an invite URL (`https://.../#room=<32hex>`, `#stream=<16hex>`),
/// fragment, or raw room/stream ID into a validated worker WebSocket path.
pub fn parse_invite_target(input: &str) -> Option<String> {
    let s = input.trim();
    if s.is_empty() {
        return None;
    }
    let frag = s.rsplit_once('#').map(|(_, f)| f).unwrap_or(s).trim();
    if let Some(rest) = frag.strip_prefix("room=") {
        let id = rest.split('&').next()?.trim().to_ascii_lowercase();
        return is_hex(&id, 32).then_some(id);
    }
    if let Some(rest) = frag.strip_prefix("stream=") {
        let id = rest.split('&').next()?.trim().to_ascii_lowercase();
        return is_hex(&id, 16).then(|| format!("stream/{id}"));
    }
    let lower = frag.trim_start_matches('/').to_ascii_lowercase();
    if let Some(id) = lower.strip_prefix("stream/") {
        return is_hex(id, 16).then(|| format!("stream/{id}"));
    }
    if is_hex(&lower, 32) {
        return Some(lower);
    }
    if is_hex(&lower, 16) {
        return Some(format!("stream/{lower}"));
    }
    None
}

fn is_hex(s: &str, expected_len: usize) -> bool {
    s.len() == expected_len && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

fn set_socket_timeout(ws: &mut WebSocket<MaybeTlsStream<TcpStream>>, dur: Duration) {
    match ws.get_mut() {
        MaybeTlsStream::Plain(tcp) => {
            let _ = tcp.set_read_timeout(Some(dur));
            let _ = tcp.set_nodelay(true);
        }
        MaybeTlsStream::Rustls(tls) => {
            let _ = tls.sock.set_read_timeout(Some(dur));
            let _ = tls.sock.set_nodelay(true);
        }
        _ => {}
    }
}

fn ws_worker(
    conn_gen: u64,
    url: String,
    target: String,
    is_match: bool,
    cid: String,
    password: String,
    cmd_rx: Receiver<WorkerCmd>,
) {
    let mut req = match url.as_str().into_client_request() {
        Ok(r) => r,
        Err(e) => {
            report_close(conn_gen, &format!("Invalid room URL: {e}"));
            return;
        }
    };
    req.headers_mut()
        .insert("Origin", HeaderValue::from_static(SITE_ORIGIN));

    let (mut ws, _) = match connect(req) {
        Ok(pair) => pair,
        Err(e) => {
            report_close(
                conn_gen,
                &format!("Could not connect to online room ({e}). Leave to race offline."),
            );
            return;
        }
    };
    set_socket_timeout(&mut ws, Duration::from_millis(12));

    if !is_match {
        let join = serde_json::json!({
            "join": true,
            "cid": cid,
            "pw": password,
        })
        .to_string();
        if ws.send(Message::Text(join.into())).is_err() {
            report_close(conn_gen, "Room handshake failed.");
            return;
        }
    }

    let mut notice_seen = false;
    loop {
        // Flush any queued outbound messages immediately
        while let Ok(cmd) = cmd_rx.try_recv() {
            match cmd {
                WorkerCmd::SendText(txt) => {
                    if ws.send(Message::Text(txt.into())).is_err() {
                        if !notice_seen {
                            report_close(conn_gen, "Room disconnected.");
                        }
                        return;
                    }
                }
                WorkerCmd::Close => {
                    let _ = ws.close(None);
                    return;
                }
            }
        }

        match ws.read() {
            Ok(Message::Text(text)) => {
                let raw = text.to_string();
                let mut follow_room: Option<String> = None;
                if let Ok(mut guard) = state().lock() {
                    if guard.conn_gen != conn_gen {
                        let _ = ws.close(None);
                        return;
                    }
                    if let Ok(val) = serde_json::from_str::<serde_json::Value>(&raw) {
                        if let Some(code) = val.get("error").and_then(|v| v.as_u64()) {
                            let reason = val
                                .get("status")
                                .and_then(|v| v.as_str())
                                .unwrap_or("Room rejected join.")
                                .to_string();
                            let need_auth = code == 1 || code == 2;
                            guard.auth_target = if need_auth { target.clone() } else { String::new() };
                            guard.push_status(&reason, need_auth);
                            notice_seen = true;
                            continue;
                        }
                        if let Some(matched) = val.get("room").and_then(|v| v.as_str()) {
                            follow_room = Some(matched.to_string());
                        } else {
                            guard.auth_target.clear();
                            if let Some(r) = val.get("round").and_then(|v| v.as_u64()) {
                                let r32 = r as u32;
                                if guard.round != r32 {
                                    guard.round = r32;
                                    guard.position = 0;
                                    guard.acknowledged = 0;
                                    guard.sent_at = None;
                                    guard.queued_at = None;
                                }
                            }
                            if let Some(t) = val.get("text").and_then(|v| v.as_str()) {
                                guard.text_len = t.len();
                            }
                            guard.crowd =
                                val.get("crowd").and_then(|v| v.as_u64()).unwrap_or(0) as u32;
                            guard.me = val.get("me").and_then(|v| v.as_u64()).unwrap_or(0) as u8;
                            guard.ended = val
                                .get("ended")
                                .and_then(|v| v.as_bool())
                                .unwrap_or(false);
                            if let Some(players) = val.get("players").and_then(|v| v.as_array()) {
                                if let Some(me_row) = players.iter().find(|p| {
                                    p.get("id").and_then(|v| v.as_u64()) == Some(guard.me as u64)
                                }) {
                                    guard.acknowledged =
                                        me_row.get("pos").and_then(|v| v.as_u64()).unwrap_or(0)
                                            as usize;
                                }
                            }
                            if let Some(sent) = guard.sent_at {
                                let ms = sent.elapsed().as_millis();
                                if ms < 5000 {
                                    guard.timing = format!("Round trip {ms} ms");
                                }
                            }
                            guard.events.push_back(raw);
                        }
                    }
                }
                if let Some(next_room) = follow_room {
                    if let Ok(mut guard) = state().lock() {
                        if guard.conn_gen == conn_gen {
                            guard.connect_target(&next_room, "");
                        }
                    }
                    return;
                }
            }
            Ok(Message::Ping(payload)) => {
                let _ = ws.send(Message::Pong(payload));
            }
            Ok(Message::Close(frame)) => {
                if !notice_seen {
                    let reason = frame
                        .map(|f| f.reason.to_string())
                        .filter(|s| !s.is_empty())
                        .unwrap_or_else(|| {
                            "Room unavailable or daily limit reached. Leave to race offline."
                                .into()
                        });
                    report_close(conn_gen, &reason);
                }
                return;
            }
            Ok(_) => {}
            Err(WsError::Io(ref e))
                if matches!(
                    e.kind(),
                    ErrorKind::WouldBlock | ErrorKind::TimedOut | ErrorKind::Interrupted
                ) =>
            {
                // Normal poll wake to drain outbound queue
            }
            Err(_) => {
                if !notice_seen {
                    report_close(
                        conn_gen,
                        "Room disconnected. Leave to race offline or create a new room.",
                    );
                }
                return;
            }
        }
    }
}

fn report_close(conn_gen: u64, reason: &str) {
    if let Ok(mut guard) = state().lock() {
        if guard.conn_gen == conn_gen {
            guard.active = None;
            guard.push_status(reason, false);
        }
    }
}

pub fn room(action: &str, position: usize) -> String {
    let Ok(mut g) = state().lock() else {
        return String::new();
    };
    match action {
        "hasH3" => "1".into(),
        "timing" => g.timing.clone(),
        "link" => g.invite_link.clone(),
        "match" => {
            g.connect_target("match", "");
            String::new()
        }
        "leave" => {
            g.disconnect();
            String::new()
        }
        "start" => {
            g.send_cmd("start".into());
            String::new()
        }
        "kick" | "ban" | "unban" => {
            g.send_cmd(format!("{action}:{position}"));
            String::new()
        }
        "stream" => {
            "In OBS Studio, use Window Capture -> Kayber Desktop, or open the invite link in a browser for the standalone SVG scoreboard popup."
                .into()
        }
        "progress" => {
            if g.ended || g.round == 0 || g.active.is_none() {
                return String::new();
            }
            let now = Instant::now();
            let interval_ms: u64 = if g.crowd > 0 && g.me == 3 {
                100
            } else if g.crowd > 0 {
                ((g.crowd as u64).div_ceil(100)).clamp(200, 1000)
            } else {
                150
            };
            if position == g.position {
                g.queued_at = None;
            } else if g.queued_at.is_none() {
                g.queued_at = Some(now);
            }
            let since_ms = g
                .sent_at
                .map(|t| t.elapsed().as_millis() as u64)
                .unwrap_or(u64::MAX);
            let should_send = position != g.acknowledged
                && ((position != g.position
                    && (since_ms >= interval_ms || (g.text_len > 0 && position >= g.text_len)))
                    || (position == g.position && since_ms >= interval_ms * 2));
            if should_send {
                let round = g.round;
                g.send_cmd(format!("{round}:{position}"));
                g.position = position;
                g.sent_at = Some(now);
                g.queued_at = None;
            }
            String::new()
        }
        _ => String::new(),
    }
}

pub fn room_str(action: &str, value: &str) -> String {
    let Ok(mut g) = state().lock() else {
        return String::new();
    };
    match action {
        "create" => {
            if value.len() > 64 {
                g.push_status("Password must be 64 bytes or fewer.", false);
                return String::new();
            }
            let id = random_hex(16);
            g.connect_target(&id, value);
            String::new()
        }
        "hostStream" => {
            if value.len() > 64 {
                g.push_status("Password must be 64 bytes or fewer.", false);
                return String::new();
            }
            let sid = random_hex(8);
            g.connect_target(&format!("stream/{sid}"), value);
            String::new()
        }
        "join" => {
            if let Some(target) = parse_invite_target(value) {
                g.connect_target(&target, "");
                String::new()
            } else {
                "Paste a valid Kayber room invite link, #room=..., #stream=..., or 32/16-char room ID."
                    .into()
            }
        }
        "unlock" => {
            if value.len() > 64 {
                g.push_status("Password must be 64 bytes or fewer.", true);
                return String::new();
            }
            let target = g.auth_target.clone();
            if !target.is_empty() {
                g.connect_target(&target, value);
            }
            String::new()
        }
        "setPassword" => {
            if value.len() <= 64 {
                g.send_cmd(format!("pw:{value}"));
            }
            String::new()
        }
        _ => String::new(),
    }
}

pub fn poll_room() -> PollEvent {
    let Ok(mut g) = state().lock() else {
        return PollEvent::Empty;
    };
    match g.events.pop_front() {
        Some(json) => PollEvent::Json(json),
        None => PollEvent::Empty,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_private_and_stream_invites_strictly() {
        let room32 = "0123456789abcdef0123456789abcdef";
        let stream16 = "0123456789abcdef";
        assert_eq!(
            parse_invite_target(&format!("https://www.alexpruteanu.cloud/kayber/#room={room32}")),
            Some(room32.to_string())
        );
        assert_eq!(
            parse_invite_target(&format!("#stream={stream16}")),
            Some(format!("stream/{stream16}"))
        );
        assert_eq!(
            parse_invite_target(room32),
            Some(room32.to_string())
        );
        assert_eq!(
            parse_invite_target(stream16),
            Some(format!("stream/{stream16}"))
        );
        assert_eq!(parse_invite_target("../etc/passwd"), None);
        assert_eq!(parse_invite_target("https://evil.test/#room=short"), None);
    }
}
