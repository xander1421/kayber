//! Native desktop Cloud Account Sync & Post-Quantum Mega Skin Vault client.
//! Talks directly to `https://www.alexpruteanu.cloud/kayber/api/*` using a
//! 30-day Bearer session token issued by browser sign-in (GitHub / Google /
//! Discord / Passkey) via loopback handoff or manual token paste.

use std::collections::HashSet;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::{Duration, Instant};

use keybr_engine::result::TypingResult;
use serde::{Deserialize, Serialize};

pub const API_BASE: &str = "https://www.alexpruteanu.cloud/kayber/api/";
pub const SITE_KAYBER: &str = "https://www.alexpruteanu.cloud/kayber/";

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct AccountInfo {
    pub uid: String,
    pub provider: String,
    #[serde(default)]
    pub handle: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct VaultNft {
    #[serde(rename = "tokenId")]
    pub token_id: String,
    #[serde(rename = "skinSlug")]
    pub skin_slug: String,
    pub edition: u32,
    #[serde(rename = "maxSupply")]
    pub max_supply: u32,
    pub rarity: String,
    #[serde(rename = "chestTier")]
    pub chest_tier: String,
    #[serde(rename = "mintedAt")]
    pub minted_at: i64,
    #[serde(rename = "pqSigB64")]
    pub pq_sig_b64: String,
    #[serde(rename = "claimedWallet")]
    pub claimed_wallet: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct VaultAchievementState {
    pub id: String,
    pub name: String,
    pub description: String,
    #[serde(rename = "rewardPoints")]
    pub reward_points: u32,
    pub unlocked: bool,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct VaultSnapshot {
    pub account: Option<AccountInfo>,
    pub points: u64,
    #[serde(rename = "lifetimePoints")]
    pub lifetime_points: u64,
    #[serde(rename = "equippedSkin")]
    pub equipped_skin: String,
    #[serde(rename = "chestsOpened")]
    pub chests_opened: u32,
    #[serde(rename = "ownedSkins")]
    pub owned_skins: Vec<String>,
    pub nfts: Vec<VaultNft>,
    pub achievements: Vec<VaultAchievementState>,
    #[serde(rename = "unlockedAchievementCount")]
    pub unlocked_achievement_count: u32,
    #[serde(rename = "glassThreshold")]
    pub glass_threshold: u32,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
struct PersistedCloud {
    token: String,
    uid: String,
    provider: String,
    sync_cursor: i64,
    sent_timestamps: Vec<i64>,
}

pub enum CloudCmd {
    StartBrowserAuth,
    SetToken(String),
    RefreshVault,
    SyncLessons(Vec<TypingResult>),
    AwardLesson {
        run_id: String,
        wpm: u32,
        accuracy_pct: u32,
    },
    OpenChest(String),
    EquipSkin(String),
    SyncPerks,
    SetHandle(String),
    SignOut,
}

pub enum CloudEvent {
    OpenBrowserUrl(String),
    Status(String),
    Error(String),
    SignedOut,
    VaultUpdated(VaultSnapshot),
    MergedResults {
        results: Vec<TypingResult>,
        pushed: usize,
    },
    ChestOpened {
        skin_slug: String,
        token_id: String,
        edition: u32,
        rarity: String,
    },
    Awarded {
        points_added: u64,
        total_points: u64,
    },
}

pub struct CloudState {
    tx: Sender<CloudCmd>,
    rx: Receiver<CloudEvent>,
    pub signed_in: bool,
    pub account: Option<AccountInfo>,
    pub vault: VaultSnapshot,
    pub status: String,
    pub last_error: String,
    pub busy: bool,
    pub pending_open_url: Option<String>,
    pub token_input: String,
    pub handle_input: String,
    pub last_chest_notice: String,
}

impl CloudState {
    pub fn start() -> Self {
        let (cmd_tx, cmd_rx) = mpsc::channel::<CloudCmd>();
        let (ev_tx, ev_rx) = mpsc::channel::<CloudEvent>();
        let saved = load_persisted();
        let has_token = is_valid_token(&saved.token);
        let init_uid = saved.uid.clone();
        let init_provider = saved.provider.clone();

        std::thread::Builder::new()
            .name("kayber-cloud".into())
            .spawn(move || worker_loop(saved, cmd_rx, ev_tx))
            .ok();

        let state = Self {
            tx: cmd_tx,
            rx: ev_rx,
            signed_in: has_token,
            account: if has_token && !init_uid.is_empty() {
                Some(AccountInfo {
                    uid: init_uid,
                    provider: init_provider,
                    handle: String::new(),
                })
            } else {
                None
            },
            vault: VaultSnapshot::default(),
            status: if has_token {
                "Connecting to alexpruteanu.cloud…".into()
            } else {
                "Local guest profile (sign in to sync lessons & Vault NFTs)".into()
            },
            last_error: String::new(),
            busy: has_token,
            pending_open_url: None,
            token_input: String::new(),
            handle_input: String::new(),
            last_chest_notice: String::new(),
        };
        if has_token {
            state.send(CloudCmd::RefreshVault);
        }
        state
    }

    pub fn send(&self, cmd: CloudCmd) {
        let _ = self.tx.send(cmd);
    }

    pub fn drain(&mut self) -> Vec<CloudEvent> {
        let mut out = Vec::new();
        while let Ok(ev) = self.rx.try_recv() {
            match &ev {
                CloudEvent::OpenBrowserUrl(url) => {
                    self.pending_open_url = Some(url.clone());
                    self.status = "Waiting for browser sign-in…".into();
                    self.last_error.clear();
                    self.busy = true;
                }
                CloudEvent::Status(msg) => {
                    self.status = msg.clone();
                    self.last_error.clear();
                    self.busy = false;
                }
                CloudEvent::Error(msg) => {
                    self.last_error = msg.clone();
                    self.busy = false;
                }
                CloudEvent::SignedOut => {
                    self.signed_in = false;
                    self.account = None;
                    self.vault = VaultSnapshot::default();
                    self.status = "Signed out (local progress kept)".into();
                    self.last_error.clear();
                    self.busy = false;
                }
                CloudEvent::VaultUpdated(snap) => {
                    self.vault = snap.clone();
                    if let Some(acc) = &snap.account {
                        self.signed_in = true;
                        self.account = Some(acc.clone());
                        if self.handle_input.is_empty() && !acc.handle.is_empty() {
                            self.handle_input = acc.handle.clone();
                        }
                    }
                    self.busy = false;
                }
                CloudEvent::ChestOpened {
                    skin_slug,
                    token_id,
                    edition,
                    rarity,
                } => {
                    let meta = keybr_engine::settings::mega_skin_by_slug(skin_slug);
                    self.last_chest_notice = format!(
                        "Minted {} ({rarity} #{edition}) · PQ NFT {token_id}",
                        meta.name
                    );
                    self.status = self.last_chest_notice.clone();
                    self.last_error.clear();
                    self.busy = false;
                }
                CloudEvent::Awarded {
                    points_added,
                    total_points,
                } => {
                    self.vault.points = *total_points;
                    if *points_added > 0 {
                        self.status = format!("+{points_added} Vault pts (balance: {total_points})");
                    }
                    self.busy = false;
                }
                CloudEvent::MergedResults { .. } => {
                    self.busy = false;
                }
            }
            out.push(ev);
        }
        out
    }
}

pub fn is_valid_token(raw: &str) -> bool {
    let t = raw.trim();
    t.len() == 64 && t.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

fn config_path() -> PathBuf {
    if let Ok(xdg) = std::env::var("XDG_CONFIG_HOME") {
        if !xdg.trim().is_empty() {
            return PathBuf::from(xdg).join("keybr-rs").join("cloud-sync.json");
        }
    }
    if let Ok(home) = std::env::var("HOME") {
        return PathBuf::from(home)
            .join(".config")
            .join("keybr-rs")
            .join("cloud-sync.json");
    }
    if let Ok(appdata) = std::env::var("APPDATA") {
        return PathBuf::from(appdata).join("keybr-rs").join("cloud-sync.json");
    }
    PathBuf::from("kayber-cloud-sync.json")
}

fn load_persisted() -> PersistedCloud {
    let path = config_path();
    std::fs::read_to_string(&path)
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

fn save_persisted(data: &PersistedCloud) {
    let path = config_path();
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    if let Ok(raw) = serde_json::to_string_pretty(data) {
        if std::fs::write(&path, raw).is_ok() {
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600));
            }
        }
    }
}

fn random_hex(byte_len: usize) -> String {
    let mut bytes = vec![0u8; byte_len];
    if getrandom::fill(&mut bytes).is_err() {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0x9e37_79b9);
        for (i, b) in bytes.iter_mut().enumerate() {
            *b = ((nanos >> ((i % 16) * 4)) as u8) ^ (i as u8).wrapping_mul(37);
        }
    }
    let mut out = String::with_capacity(byte_len * 2);
    for b in bytes {
        use std::fmt::Write;
        let _ = write!(&mut out, "{b:02x}");
    }
    out
}

fn http_agent() -> ureq::Agent {
    let cfg = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(15)))
        .http_status_as_error(false)
        .build();
    cfg.into()
}

fn api_post(
    agent: &ureq::Agent,
    token: &str,
    action: &str,
    payload: &serde_json::Value,
) -> Result<(u16, serde_json::Value), String> {
    if !is_valid_token(token) {
        return Err("Not signed in.".into());
    }
    let url = format!("{API_BASE}{action}");
    let body = serde_json::to_string(payload).map_err(|e| format!("Encode error: {e}"))?;
    let mut resp = agent
        .post(&url)
        .header("Authorization", &format!("Bearer {token}"))
        .header("Content-Type", "application/json")
        .header("User-Agent", "Kayber-Desktop/0.1.3")
        .send(body.as_bytes())
        .map_err(|e| format!("Network error: {e}"))?;
    let status = resp.status().as_u16();
    let text = resp
        .body_mut()
        .read_to_string()
        .map_err(|e| format!("Read error: {e}"))?;
    let val = serde_json::from_str::<serde_json::Value>(&text)
        .unwrap_or_else(|_| serde_json::json!({ "raw": text }));
    Ok((status, val))
}

fn worker_loop(
    mut state: PersistedCloud,
    cmd_rx: Receiver<CloudCmd>,
    ev_tx: Sender<CloudEvent>,
) {
    let agent = http_agent();
    let mut pending_auth: Option<(TcpListener, String, Instant)> = None;

    loop {
        // Poll loopback OAuth handoff socket if waiting for browser redirect
        if let Some((listener, expected_state, started_at)) = pending_auth.take() {
            if started_at.elapsed() > Duration::from_secs(300) {
                let _ = ev_tx.send(CloudEvent::Error(
                    "Browser sign-in timed out. Click 'Sign in with Browser' again.".into(),
                ));
            } else {
                match listener.accept() {
                    Ok((mut stream, _)) => {
                        let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
                        let mut buf = [0u8; 4096];
                        let n = stream.read(&mut buf).unwrap_or(0);
                        let req_str = String::from_utf8_lossy(&buf[..n]);
                        if let Some(token) = parse_loopback_callback(&req_str, &expected_state) {
                            let html = "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nConnection: close\r\n\r\n<!doctype html><html><body style='background:#0c0d10;color:#ededef;font-family:system-ui;display:grid;place-items:center;height:100vh;margin:0'><div style='text-align:center;max-width:420px;padding:24px;border:1px solid #2b2f38;border-radius:12px;background:#14161b'><h2 style='color:#f97316;margin:0 0 8px'>Kayber Desktop Linked</h2><p style='color:#aeb5c2'>Your account, lessons, and Post-Quantum Vault are now syncing with Kayber Desktop. You can close this tab.</p></div></body></html>";
                            let _ = stream.write_all(html.as_bytes());
                            let _ = stream.flush();
                            state.token = token;
                            state.sync_cursor = 0;
                            state.sent_timestamps.clear();
                            save_persisted(&state);
                            refresh_vault_and_account(&agent, &mut state, &ev_tx);
                        } else {
                            let resp = "HTTP/1.1 400 Bad Request\r\nContent-Type: text/plain\r\nConnection: close\r\n\r\nInvalid callback state or token.";
                            let _ = stream.write_all(resp.as_bytes());
                            let _ = stream.flush();
                            pending_auth = Some((listener, expected_state, started_at));
                        }
                    }
                    Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => {
                        pending_auth = Some((listener, expected_state, started_at));
                    }
                    Err(_) => {}
                }
            }
        }

        let cmd = if pending_auth.is_some() {
            match cmd_rx.recv_timeout(Duration::from_millis(120)) {
                Ok(c) => Some(c),
                Err(mpsc::RecvTimeoutError::Timeout) => None,
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
            }
        } else {
            match cmd_rx.recv() {
                Ok(c) => Some(c),
                Err(_) => break,
            }
        };

        let Some(cmd) = cmd else { continue };
        match cmd {
            CloudCmd::StartBrowserAuth => match TcpListener::bind("127.0.0.1:0") {
                Ok(listener) => {
                    let _ = listener.set_nonblocking(true);
                    let port = listener.local_addr().map(|a| a.port()).unwrap_or(0);
                    let st = random_hex(16);
                    let url = format!("{SITE_KAYBER}#desktop-auth={port}:{st}");
                    pending_auth = Some((listener, st, Instant::now()));
                    let _ = ev_tx.send(CloudEvent::OpenBrowserUrl(url));
                }
                Err(e) => {
                    let _ = ev_tx.send(CloudEvent::Error(format!(
                        "Could not start local auth listener: {e}"
                    )));
                }
            },
            CloudCmd::SetToken(raw) => {
                let tok = raw.trim().to_ascii_lowercase();
                if !is_valid_token(&tok) {
                    let _ = ev_tx.send(CloudEvent::Error(
                        "Expected a 64-character hex Desktop Sync Token from alexpruteanu.cloud/kayber/#account.".into(),
                    ));
                    continue;
                }
                state.token = tok;
                state.sync_cursor = 0;
                state.sent_timestamps.clear();
                save_persisted(&state);
                refresh_vault_and_account(&agent, &mut state, &ev_tx);
            }
            CloudCmd::RefreshVault => {
                if !is_valid_token(&state.token) {
                    let _ = ev_tx.send(CloudEvent::SignedOut);
                    continue;
                }
                refresh_vault_and_account(&agent, &mut state, &ev_tx);
            }
            CloudCmd::SyncLessons(local_results) => {
                if !is_valid_token(&state.token) {
                    continue;
                }
                if state.uid.is_empty() {
                    refresh_vault_and_account(&agent, &mut state, &ev_tx);
                }
                if state.uid.is_empty() {
                    continue;
                }
                sync_lessons_impl(&agent, &mut state, local_results, &ev_tx);
            }
            CloudCmd::AwardLesson {
                run_id,
                wpm,
                accuracy_pct,
            } => {
                if !is_valid_token(&state.token) {
                    continue;
                }
                let payload = serde_json::json!({
                    "game": "kayber",
                    "runId": run_id,
                    "score": wpm,
                    "metric": accuracy_pct,
                });
                match api_post(&agent, &state.token, "vault/award", &payload) {
                    Ok((200, val)) => {
                        let added = val.get("pointsAwarded").and_then(|v| v.as_u64()).unwrap_or(0);
                        let total = val.get("points").and_then(|v| v.as_u64()).unwrap_or(0);
                        let _ = ev_tx.send(CloudEvent::Awarded {
                            points_added: added,
                            total_points: total,
                        });
                        refresh_vault_and_account(&agent, &mut state, &ev_tx);
                    }
                    Ok((401, _)) => handle_expired(&mut state, &ev_tx),
                    Ok((_, val)) => {
                        if let Some(err) = val.get("error").and_then(|v| v.as_str()) {
                            let _ = ev_tx.send(CloudEvent::Error(err.to_string()));
                        }
                    }
                    Err(e) => {
                        let _ = ev_tx.send(CloudEvent::Error(e));
                    }
                }
            }
            CloudCmd::OpenChest(tier) => {
                if !is_valid_token(&state.token) {
                    let _ = ev_tx.send(CloudEvent::Error("Sign in first to mint PQ NFT chests.".into()));
                    continue;
                }
                match api_post(
                    &agent,
                    &state.token,
                    "vault/open-chest",
                    &serde_json::json!({ "chest": tier }),
                ) {
                    Ok((200, val)) => {
                        let nft = val.get("nft").cloned().unwrap_or_default();
                        let skin_slug = nft
                            .get("skinSlug")
                            .and_then(|v| v.as_str())
                            .unwrap_or("cryo-glacier")
                            .to_string();
                        let token_id = nft
                            .get("tokenId")
                            .and_then(|v| v.as_str())
                            .unwrap_or("")
                            .to_string();
                        let edition = nft.get("edition").and_then(|v| v.as_u64()).unwrap_or(1) as u32;
                        let rarity = nft
                            .get("rarity")
                            .and_then(|v| v.as_str())
                            .unwrap_or("Rare")
                            .to_string();
                        let _ = ev_tx.send(CloudEvent::ChestOpened {
                            skin_slug,
                            token_id,
                            edition,
                            rarity,
                        });
                        refresh_vault_and_account(&agent, &mut state, &ev_tx);
                    }
                    Ok((401, _)) => handle_expired(&mut state, &ev_tx),
                    Ok((_, val)) => {
                        let msg = val
                            .get("error")
                            .and_then(|v| v.as_str())
                            .unwrap_or("Could not open chest.");
                        let _ = ev_tx.send(CloudEvent::Error(msg.to_string()));
                    }
                    Err(e) => {
                        let _ = ev_tx.send(CloudEvent::Error(e));
                    }
                }
            }
            CloudCmd::EquipSkin(slug) => {
                if !is_valid_token(&state.token) {
                    continue;
                }
                match api_post(
                    &agent,
                    &state.token,
                    "vault/equip",
                    &serde_json::json!({ "skin": slug }),
                ) {
                    Ok((200, _)) => {
                        let _ = ev_tx.send(CloudEvent::Status(format!(
                            "Equipped {} across Desktop & Web Vault.",
                            keybr_engine::settings::mega_skin_by_slug(&slug).name
                        )));
                        refresh_vault_and_account(&agent, &mut state, &ev_tx);
                    }
                    Ok((401, _)) => handle_expired(&mut state, &ev_tx),
                    Ok((_, val)) => {
                        let msg = val
                            .get("error")
                            .and_then(|v| v.as_str())
                            .unwrap_or("Skin equipped locally (not yet owned in cloud Vault).");
                        let _ = ev_tx.send(CloudEvent::Status(msg.to_string()));
                    }
                    Err(e) => {
                        let _ = ev_tx.send(CloudEvent::Error(e));
                    }
                }
            }
            CloudCmd::SyncPerks => {
                if !is_valid_token(&state.token) {
                    let _ = ev_tx.send(CloudEvent::Error("Sign in first to sync Pro/Lifetime perks.".into()));
                    continue;
                }
                match api_post(&agent, &state.token, "vault/sync-perks", &serde_json::json!({})) {
                    Ok((200, val)) => {
                        let minted = val
                            .get("minted")
                            .and_then(|v| v.as_array())
                            .map(|a| a.len())
                            .unwrap_or(0);
                        let plan = val.get("plan").and_then(|v| v.as_str()).unwrap_or("free");
                        let msg = if minted > 0 {
                            format!("Synced {plan} plan · minted {minted} exclusive PQ Mega Skin NFT(s)!")
                        } else {
                            format!("Perks checked (plan: {plan}).")
                        };
                        let _ = ev_tx.send(CloudEvent::Status(msg));
                        refresh_vault_and_account(&agent, &mut state, &ev_tx);
                    }
                    Ok((401, _)) => handle_expired(&mut state, &ev_tx),
                    Ok((_, val)) => {
                        let msg = val
                            .get("error")
                            .and_then(|v| v.as_str())
                            .unwrap_or("Could not sync perks.");
                        let _ = ev_tx.send(CloudEvent::Error(msg.to_string()));
                    }
                    Err(e) => {
                        let _ = ev_tx.send(CloudEvent::Error(e));
                    }
                }
            }
            CloudCmd::SetHandle(handle) => {
                if !is_valid_token(&state.token) {
                    continue;
                }
                match api_post(
                    &agent,
                    &state.token,
                    "arcade/handle",
                    &serde_json::json!({ "handle": handle }),
                ) {
                    Ok((200, _)) => {
                        let _ = ev_tx.send(CloudEvent::Status("Cloud handle updated.".into()));
                        refresh_vault_and_account(&agent, &mut state, &ev_tx);
                    }
                    Ok((401, _)) => handle_expired(&mut state, &ev_tx),
                    Ok((_, val)) => {
                        let msg = val
                            .get("error")
                            .and_then(|v| v.as_str())
                            .unwrap_or("Handle update failed.");
                        let _ = ev_tx.send(CloudEvent::Error(msg.to_string()));
                    }
                    Err(e) => {
                        let _ = ev_tx.send(CloudEvent::Error(e));
                    }
                }
            }
            CloudCmd::SignOut => {
                if is_valid_token(&state.token) {
                    let _ = api_post(&agent, &state.token, "logout", &serde_json::json!({}));
                }
                state = PersistedCloud::default();
                save_persisted(&state);
                let _ = ev_tx.send(CloudEvent::SignedOut);
            }
        }
    }
}

fn handle_expired(state: &mut PersistedCloud, ev_tx: &Sender<CloudEvent>) {
    state.token.clear();
    save_persisted(state);
    let _ = ev_tx.send(CloudEvent::SignedOut);
    let _ = ev_tx.send(CloudEvent::Error(
        "Desktop session expired. Sign in again to sync.".into(),
    ));
}

fn refresh_vault_and_account(
    agent: &ureq::Agent,
    state: &mut PersistedCloud,
    ev_tx: &Sender<CloudEvent>,
) {
    match api_post(agent, &state.token, "vault/state", &serde_json::json!({})) {
        Ok((200, val)) => match serde_json::from_value::<VaultSnapshot>(val) {
            Ok(snap) => {
                if let Some(acc) = &snap.account {
                    if state.uid != acc.uid {
                        state.uid = acc.uid.clone();
                        state.provider = acc.provider.clone();
                        state.sync_cursor = 0;
                        state.sent_timestamps.clear();
                    }
                    save_persisted(state);
                    let pts = snap.points;
                    let nfts = snap.nfts.len();
                    let _ = ev_tx.send(CloudEvent::VaultUpdated(snap));
                    let _ = ev_tx.send(CloudEvent::Status(format!(
                        "Connected · {pts} Vault pts · {nfts} PQ NFT{}",
                        if nfts == 1 { "" } else { "s" }
                    )));
                } else {
                    handle_expired(state, ev_tx);
                }
            }
            Err(e) => {
                let _ = ev_tx.send(CloudEvent::Error(format!("Vault parse error: {e}")));
            }
        },
        Ok((401, _)) => handle_expired(state, ev_tx),
        Ok((429, _)) => {
            let _ = ev_tx.send(CloudEvent::Error("Sync rate-limited. Retry in a minute.".into()));
        }
        Ok((code, _)) => {
            let _ = ev_tx.send(CloudEvent::Error(format!(
                "Account service returned HTTP {code}."
            )));
        }
        Err(e) => {
            let _ = ev_tx.send(CloudEvent::Error(e));
        }
    }
}

fn sync_lessons_impl(
    agent: &ureq::Agent,
    state: &mut PersistedCloud,
    local_results: Vec<TypingResult>,
    ev_tx: &Sender<CloudEvent>,
) {
    let mut sent: HashSet<i64> = state.sent_timestamps.iter().copied().collect();
    let mut unsent: Vec<TypingResult> = local_results
        .into_iter()
        .filter(|r| !sent.contains(&r.timestamp_ms))
        .collect();
    let mut merged = Vec::new();
    let mut pushed = 0usize;

    loop {
        let take = unsent.len().min(25);
        let batch: Vec<TypingResult> = unsent.drain(..take).collect();
        let batch_len = batch.len();
        let payload = serde_json::json!({
            "uid": state.uid,
            "cursor": state.sync_cursor,
            "rows": batch,
        });
        match api_post(agent, &state.token, "sync", &payload) {
            Ok((200, val)) => {
                let new_cursor = val
                    .get("cursor")
                    .and_then(|v| v.as_i64())
                    .unwrap_or(state.sync_cursor);
                let more = val.get("more").and_then(|v| v.as_bool()).unwrap_or(false);
                if let Some(arr) = val.get("results") {
                    if let Ok(incoming) = serde_json::from_value::<Vec<TypingResult>>(arr.clone()) {
                        for row in incoming {
                            if !sent.contains(&row.timestamp_ms) {
                                sent.insert(row.timestamp_ms);
                                merged.push(row);
                            }
                        }
                    }
                }
                for r in &batch {
                    sent.insert(r.timestamp_ms);
                }
                pushed += batch_len;
                state.sync_cursor = new_cursor;
                state.sent_timestamps = sent.iter().copied().collect();
                save_persisted(state);
                if !more && unsent.is_empty() {
                    break;
                }
            }
            Ok((401, _)) => {
                handle_expired(state, ev_tx);
                return;
            }
            Ok((429, _)) => {
                let _ = ev_tx.send(CloudEvent::Error("Sync paused (rate limit).".into()));
                return;
            }
            Ok((code, _)) => {
                let _ = ev_tx.send(CloudEvent::Error(format!("Sync failed (HTTP {code}).")));
                return;
            }
            Err(e) => {
                let _ = ev_tx.send(CloudEvent::Error(e));
                return;
            }
        }
    }

    let pulled = merged.len();
    let _ = ev_tx.send(CloudEvent::MergedResults {
        results: merged,
        pushed,
    });
    let _ = ev_tx.send(CloudEvent::Status(format!(
        "Synced ({pushed} uploaded, {pulled} pulled from cloud)"
    )));
}

pub fn parse_loopback_callback(http_request: &str, expected_state: &str) -> Option<String> {
    let first_line = http_request.lines().next()?;
    let mut parts = first_line.split_whitespace();
    if parts.next()? != "GET" {
        return None;
    }
    let path_and_q = parts.next()?;
    let (path, query) = path_and_q.split_once('?')?;
    if path != "/callback" {
        return None;
    }
    let mut token = None;
    let mut state = None;
    for pair in query.split('&') {
        if let Some((k, v)) = pair.split_once('=') {
            match k {
                "token" => token = Some(v),
                "state" => state = Some(v),
                _ => {}
            }
        }
    }
    if state? != expected_state {
        return None;
    }
    let tok = token?.to_ascii_lowercase();
    is_valid_token(&tok).then_some(tok)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_valid_loopback_callback_and_rejects_bad_state() {
        let tok = "a".repeat(64);
        let req = format!("GET /callback?token={tok}&state=deadbeef12345678 HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n");
        assert_eq!(
            parse_loopback_callback(&req, "deadbeef12345678").as_deref(),
            Some(tok.as_str())
        );
        assert_eq!(parse_loopback_callback(&req, "wrongstate"), None);
        let bad_tok = "GET /callback?token=short&state=deadbeef12345678 HTTP/1.1\r\n\r\n";
        assert_eq!(parse_loopback_callback(bad_tok, "deadbeef12345678"), None);
    }
}
