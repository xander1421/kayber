use crate::app::{KeybrApp, Page};
use crate::theme::{
    CyberPalette, card_frame, keyboard_scroll, mono_font, mono_medium, mono_semibold,
    responsive_bar, ui_font, ui_medium, ui_semibold, with_alpha,
};
use egui::{Color32, CornerRadius, Margin, RichText, Stroke};
use keybr_engine::{
    race::RacePhase,
    text_input::{InputConfig, TextInput},
};
use serde::Deserialize;

#[cfg(target_arch = "wasm32")]
use wasm_bindgen::prelude::*;

#[cfg(target_arch = "wasm32")]
#[wasm_bindgen]
extern "C" {
    #[wasm_bindgen(js_name = kayberRoom)]
    fn room(action: &str, position: usize) -> String;
    #[wasm_bindgen(js_name = kayberRoom)]
    fn room_str(action: &str, value: &str) -> String;
    #[wasm_bindgen(js_name = kayberRoom)]
    fn poll_room_js(action: &str) -> JsValue;
}

#[cfg(not(target_arch = "wasm32"))]
fn room(action: &str, position: usize) -> String {
    crate::rooms_native::room(action, position)
}

#[cfg(not(target_arch = "wasm32"))]
fn room_str(action: &str, value: &str) -> String {
    crate::rooms_native::room_str(action, value)
}

enum RoomPoll {
    Empty,
    Json(String),
    Binary(Vec<u8>),
}

fn poll_room_event() -> RoomPoll {
    #[cfg(target_arch = "wasm32")]
    {
        let ev = poll_room_js("pollBinary");
        if let Some(bytes) = ev.dyn_ref::<js_sys::Uint8Array>() {
            return RoomPoll::Binary(bytes.to_vec());
        }
        if let Some(json) = ev.as_string() {
            return RoomPoll::Json(json);
        }
        RoomPoll::Empty
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        match crate::rooms_native::poll_room() {
            crate::rooms_native::PollEvent::Empty => RoomPoll::Empty,
            crate::rooms_native::PollEvent::Json(j) => RoomPoll::Json(j),
            crate::rooms_native::PollEvent::Binary(b) => RoomPoll::Binary(b),
        }
    }
}

#[derive(Deserialize)]
struct Player {
    id: u8,
    pos: usize,
    finish: u32,
}

#[derive(Clone, Deserialize)]
struct BannedRacer {
    id: u8,
    seat: u8,
}

#[derive(Default, Deserialize)]
#[serde(default)]
pub struct Room {
    open: bool,
    status: String,
    auth_required: bool,
    locked: bool,
    players: Vec<Player>,
    banned: Vec<BannedRacer>,
    me: u8,
    crowd: u32,
    place: u32,
    round: u32,
    text: String,
    elapsed: f64,
    ended: bool,
    #[serde(skip)]
    started: f64,
    #[serde(skip)]
    invite: String,
    #[serde(skip)]
    timing: String,
}

impl Room {
    // The transport filters stale rounds and serials before handing off a packet.
    fn progress(&mut self, bytes: &[u8]) {
        let len = bytes.len();
        let valid = if self.crowd == 0 {
            len == 13
        } else {
            len == 8 || len == 10
        };
        if !valid || self.ended {
            return;
        }
        let mut packet = [0u8; 13];
        packet[..len].copy_from_slice(bytes);
        if self.crowd == 0 {
            for player in &mut self.players {
                if player.finish == 0
                    && let Some(&pos) = packet.get(player.id as usize + 2)
                {
                    player.pos = pos as usize;
                }
            }
        } else {
            self.place = u32::from(u16::from_le_bytes([packet[4], packet[5]]))
                | (u32::from(packet[1] & 64) << 10);
            self.crowd = u32::from(u16::from_le_bytes([packet[6], packet[7]]))
                | (u32::from(packet[1] & 128) << 9);
            for player in &mut self.players {
                if player.finish != 0 {
                    continue;
                }
                if player.id == self.me {
                    player.pos = packet[2] as usize;
                } else if player.id == 2 {
                    player.pos = packet[3] as usize;
                } else if player.id == 3 && len == 10 {
                    player.pos = packet[8] as usize;
                }
            }
        }
    }
}

pub fn leave(app: &mut KeybrApp) {
    room("leave", 0);
    app.room = None;
    app.start_new_race();
}

pub fn poll(app: &mut KeybrApp, ctx: &egui::Context) {
    if app.room.is_some() && app.page != Page::Multiplayer {
        leave(app);
        return;
    }
    let event = poll_room_event();
    let had_event = !matches!(event, RoomPoll::Empty);
    let now = app.monotonic_ms();
    let mut rebuild = false;
    match event {
        RoomPoll::Binary(bytes) => {
            if let Some(state) = app.room.as_mut() {
                state.progress(&bytes);
            }
        }
        RoomPoll::Json(json) => {
            if let Ok(mut next) = serde_json::from_str::<Room>(&json) {
                app.page = Page::Multiplayer;
                if next.open {
                    return;
                }
                if (next.crowd == 0 || next.me == 3) && (next.round == 0 || next.ended) {
                    next.invite = room("link", 0);
                }
                next.started = now - next.elapsed;
                if next.round > 0 && app.room.as_ref().map(|r| r.round) != Some(next.round) {
                    app.race_input = TextInput::new(
                        &next.text,
                        InputConfig {
                            stop_on_error: true,
                            forgive_errors: false,
                            space_skips_words: false,
                        },
                    );
                    app.race.text = next.text.clone();
                    app.race.recorded_frames.clear();
                    app.race_recorded = false;
                    app.race_was_pb = false;
                }
                app.room = Some(next);
                rebuild = true;
            }
        }
        RoomPoll::Empty => {}
    }
    let Some(state) = &mut app.room else { return };
    if state.crowd > 0 && had_event {
        state.timing = room("timing", 0);
    }
    ctx.request_repaint_after(std::time::Duration::from_millis(50));
    app.race.phase = RacePhase::Countdown;
    if state.players.is_empty() {
        return;
    }
    let elapsed = ((now - state.started) / 1000.) as f32;
    app.race.elapsed_sec = elapsed.max(0.);
    app.race.countdown_sec = (-elapsed).max(0.);
    let Some(me) = state.players.iter().find(|p| p.id == state.me) else {
        return;
    };
    if state.round != 0 && elapsed >= 0. {
        if me.finish > 0 || state.ended {
            app.race.phase = RacePhase::Finished;
        } else {
            app.race.phase = RacePhase::Racing;
        }
    }
    let len = state.text.len().max(1) as f32;
    if rebuild {
        let prototype = app.race.cars[0].clone();
        app.race.cars = std::iter::once(me)
            .chain(state.players.iter().filter(|p| p.id != state.me))
            .map(|p| {
                let mut car = prototype.clone();
                car.is_player = p.id == state.me;
                car.name = format!(
                    "Racer {}{}",
                    p.id,
                    if car.is_player { " · You" } else { "" }
                );
                if state.crowd > 0 {
                    car.name = if car.is_player {
                        if p.id == 3 { "You · Streamer" } else { "You" }
                    } else if p.id == 3 {
                        "Streamer"
                    } else {
                        "Leader"
                    }
                    .to_string();
                }
                car.color_rgb = [
                    [41, 200, 242],
                    [255, 141, 56],
                    [80, 207, 140],
                    [192, 144, 246],
                    [244, 196, 79],
                    [255, 115, 152],
                    [132, 163, 252],
                    [132, 211, 79],
                    [245, 110, 90],
                    [84, 216, 202],
                ][p.id as usize - 1];
                car.progress = p.pos as f32 / len;
                car.finish_time_sec = (p.finish > 0).then_some(p.finish as f32 / 1000.);
                car
            })
            .collect();
    }
    if !rebuild && had_event {
        let order = std::iter::once(me).chain(state.players.iter().filter(|p| p.id != state.me));
        for (car, player) in app.race.cars.iter_mut().zip(order) {
            car.progress = player.pos as f32 / len;
        }
    }
}

// Poll before input to resolve the start and finish, then submit the
// position produced by this frame, including its final keystroke.
pub fn submit_progress(app: &mut KeybrApp) {
    let Some(state) = &app.room else { return };
    if app.page != Page::Multiplayer || state.players.is_empty() {
        return;
    }
    if app.race.phase == RacePhase::Racing {
        room("progress", app.race_input.pos());
        app.race.cars[0].progress = app.race_input.progress_ratio();
    }
    let len = state.text.len().max(1) as f32;
    for car in &mut app.race.cars {
        let seconds = car.finish_time_sec.unwrap_or(app.race.elapsed_sec);
        car.current_wpm = if seconds > 0. {
            f64::from(car.progress * len * 12. / seconds)
        } else {
            0.
        };
    }
}

// -----------------------------------------------------------------------------
// Styled Hardware-Instrument UI Helpers (matching Kayber's CyberPalette)
// -----------------------------------------------------------------------------

fn pill_badge(ui: &mut egui::Ui, text: &str, color: Color32) {
    egui::Frame::new()
        .fill(with_alpha(color, 26))
        .stroke(Stroke::new(1.0, with_alpha(color, 115)))
        .corner_radius(CornerRadius::same(10))
        .inner_margin(Margin::symmetric(8, 2))
        .show(ui, |ui| {
            ui.label(RichText::new(text).font(mono_medium(10.5)).color(color));
        });
}

fn accent_button(
    ui: &mut egui::Ui,
    label: &str,
    enabled: bool,
    palette: CyberPalette,
) -> egui::Response {
    let fg = if palette.is_light {
        Color32::WHITE
    } else {
        Color32::from_rgb(14, 15, 19)
    };
    let fill = if enabled {
        palette.accent_primary
    } else {
        with_alpha(palette.text_muted, 34)
    };
    let text_col = if enabled { fg } else { palette.text_muted };
    ui.add_enabled(
        enabled,
        egui::Button::new(RichText::new(label).font(ui_semibold(12.5)).color(text_col))
            .fill(fill)
            .stroke(Stroke::new(
                1.0,
                if enabled {
                    palette.accent_primary
                } else {
                    palette.border_subtle()
                },
            ))
            .corner_radius(CornerRadius::same(6))
            .min_size(egui::vec2(0.0, 30.0)),
    )
}

fn copy_button(
    ui: &mut egui::Ui,
    key: &str,
    label: &str,
    value: &str,
    now_ms: f64,
    palette: CyberPalette,
) {
    let id = ui.scope_id().with(("kayber_copy", key));
    let copied_until = ui.data(|d| d.get_temp::<f64>(id)).unwrap_or(0.0);
    let copied = now_ms < copied_until;
    let btn = if copied {
        egui::Button::new(
            RichText::new("Copied")
                .font(mono_medium(11.5))
                .color(palette.success),
        )
        .fill(with_alpha(palette.success, 24))
        .stroke(Stroke::new(1.0, with_alpha(palette.success, 130)))
    } else {
        egui::Button::new(
            RichText::new(label)
                .font(ui_medium(12.0))
                .color(palette.text_primary),
        )
    };
    if ui.add(btn.min_size(egui::vec2(0.0, 28.0))).clicked() {
        ui.ctx().copy_text(value.to_owned());
        ui.data_mut(|d| d.insert_temp(id, now_ms + 2000.0));
    }
}

fn section_title(ui: &mut egui::Ui, title: &str, palette: CyberPalette) {
    ui.label(
        RichText::new(title)
            .font(ui_semibold(13.5))
            .color(palette.text_primary),
    );
}

fn step_line(ui: &mut egui::Ui, num: &str, text: &str, palette: CyberPalette) {
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        ui.add_sized(
            [16.0, 16.0],
            egui::Label::new(
                RichText::new(num)
                    .font(mono_semibold(11.0))
                    .color(palette.accent_secondary),
            ),
        );
        ui.add(
            egui::Label::new(
                RichText::new(text)
                    .font(ui_font(12.0))
                    .color(palette.text_secondary),
            )
            .wrap(),
        );
    });
}

fn invite_link_panel(
    ui: &mut egui::Ui,
    now_ms: f64,
    link: &str,
    locked: bool,
    is_stream: bool,
    palette: CyberPalette,
) {
    card_frame(ui, palette.hud_frame(), |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal_wrapped(|ui| {
            section_title(ui, "Invite link", palette);
            if locked {
                pill_badge(ui, "PASSWORD REQUIRED", palette.warning);
            } else {
                pill_badge(ui, "OPEN LINK", palette.accent_secondary);
            }
        });
        ui.add_space(4.0);
        if link.is_empty() {
            ui.label(
                RichText::new("Generating room invite link…")
                    .font(ui_font(12.0))
                    .color(palette.text_muted),
            );
            return;
        }
        let mut display = link.to_owned();
        ui.horizontal(|ui| {
            let input_w = (ui.available_width() - 104.0).max(120.0);
            ui.add(
                egui::TextEdit::singleline(&mut display)
                    .desired_width(input_w)
                    .margin(Margin::symmetric(8, 5))
                    .font(mono_font(11.5)),
            );
            copy_button(ui, "invite_link", "Copy link", link, now_ms, palette);
        });
        ui.add_space(4.0);
        let hint = if locked {
            "Share this link and your room password separately. The password is never placed in the URL and is verified over TLS."
        } else if is_stream {
            "Anyone who opens this link joins your live lobby immediately (up to 100,000 viewers, no account required)."
        } else {
            "Send this link to up to 9 friends. Opening it drops them straight into your lobby — no sign-in needed."
        };
        ui.label(
            RichText::new(hint)
                .font(ui_font(11.8))
                .color(palette.text_secondary),
        );
    });
}

fn host_password_panel(
    ui: &mut egui::Ui,
    pw_id: egui::Id,
    locked: bool,
    palette: CyberPalette,
) {
    let mut draft = ui
        .data(|d| d.get_temp::<String>(pw_id))
        .unwrap_or_default();
    let mut changed = false;

    card_frame(ui, palette.hud_frame(), |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal_wrapped(|ui| {
            section_title(ui, "Room password", palette);
            if locked {
                pill_badge(ui, "LOCKED", palette.warning);
            } else {
                pill_badge(ui, "UNLOCKED", palette.text_muted);
            }
        });
        ui.add_space(4.0);
        ui.horizontal_wrapped(|ui| {
            let resp = ui.add(
                egui::TextEdit::singleline(&mut draft)
                    .password(true)
                    .char_limit(64)
                    .desired_width(180.0)
                    .margin(Margin::symmetric(8, 5))
                    .hint_text(if locked {
                        "Enter new password"
                    } else {
                        "Set room password"
                    }),
            );
            changed |= resp.changed();
            let submit = (resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)))
                || ui
                    .add_enabled(
                        !draft.is_empty(),
                        egui::Button::new(
                            RichText::new(if locked {
                                "Update password"
                            } else {
                                "Lock room"
                            })
                            .font(ui_medium(12.0)),
                        )
                        .min_size(egui::vec2(0.0, 26.0)),
                    )
                    .clicked();
            if submit && !draft.is_empty() {
                room_str("setPassword", &draft);
                draft.clear();
                changed = true;
            }
            if locked
                && ui
                    .add(
                        egui::Button::new(
                            RichText::new("Remove password")
                                .font(ui_medium(12.0))
                                .color(palette.danger),
                        )
                        .min_size(egui::vec2(0.0, 26.0)),
                    )
                    .clicked()
            {
                room_str("setPassword", "");
                draft.clear();
                changed = true;
            }
        });
        ui.add_space(4.0);
        ui.label(
            RichText::new(
                "Stored on the server as a salted SHA-256 hash (never in URLs). New joiners must enter it; racers already in the lobby stay connected.",
            )
            .font(ui_font(11.5))
            .color(palette.text_muted),
        );
    });
    if changed {
        ui.data_mut(|d| d.insert_temp(pw_id, draft));
    }
}

fn nightbot_panel(
    ui: &mut egui::Ui,
    now_ms: f64,
    link: &str,
    locked: bool,
    is_stream: bool,
    palette: CyberPalette,
) {
    let add_cmd = if is_stream {
        format!("!commands add !race Race live against me on Kayber! {link}")
    } else {
        format!("!commands add !race Join my Kayber race (10 seats) {link}")
    };
    let del_cmd = "!commands delete !race";

    card_frame(ui, palette.hud_frame(), |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal_wrapped(|ui| {
            section_title(ui, "Twitch Nightbot (!race)", palette);
            pill_badge(ui, "CHAT BOT", palette.accent_secondary);
        });
        ui.add_space(4.0);
        ui.label(
            RichText::new("Let Twitch viewers grab your room link automatically by typing !race in chat.")
                .font(ui_font(12.0))
                .color(palette.text_secondary),
        );
        ui.add_space(6.0);
        if !link.is_empty() {
            let mut preview = add_cmd.clone();
            ui.add(
                egui::TextEdit::singleline(&mut preview)
                    .desired_width((ui.available_width() - 12.0).max(120.0))
                    .margin(Margin::symmetric(8, 5))
                    .font(mono_font(11.0)),
            );
            ui.add_space(5.0);
            ui.horizontal_wrapped(|ui| {
                copy_button(ui, "nb_add", "Copy !commands add", &add_cmd, now_ms, palette);
                copy_button(ui, "nb_del", "Copy !commands delete", del_cmd, now_ms, palette);
            });
            ui.add_space(6.0);
        }
        step_line(
            ui,
            "1.",
            "Sign in at nightbot.tv -> Join Channel, then type /mod nightbot in your Twitch chat.",
            palette,
        );
        step_line(
            ui,
            "2.",
            "Paste the copied !commands add line directly in chat. Viewers type !race to get your link.",
            palette,
        );
        step_line(
            ui,
            "3.",
            "Finished? Paste !commands delete !race (or use !commands edit !race <new link> next time).",
            palette,
        );
        if !locked {
            ui.add_space(4.0);
            ui.label(
                RichText::new("Tip: posting !race makes the link public. Set a Room password on the left if you want sub-only or Discord-only access.")
                    .font(ui_font(11.5))
                    .color(palette.warning),
            );
        }
    });
}

fn obs_tools_panel(ui: &mut egui::Ui, is_stream: bool, palette: CyberPalette) {
    card_frame(ui, palette.hud_frame(), |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal_wrapped(|ui| {
            section_title(
                ui,
                if is_stream {
                    "OBS 100k Crowd Wave overlay"
                } else {
                    "OBS live scoreboard & replays"
                },
                palette,
            );
            pill_badge(ui, "OBS", palette.accent_primary);
        });
        ui.add_space(4.0);
        let err_id = ui.scope_id().with("stream_tools_error");
        ui.horizontal_wrapped(|ui| {
            if ui
                .add(
                    egui::Button::new(
                        RichText::new("Open Stream tools popup")
                            .font(ui_medium(12.0))
                            .color(palette.text_primary),
                    )
                    .min_size(egui::vec2(0.0, 28.0)),
                )
                .clicked()
            {
                let error = room("stream", 0);
                ui.data_mut(|data| data.insert_temp(err_id, error));
            }
            if let Some(message) = ui.data(|data| data.get_temp::<String>(err_id))
                && !message.is_empty()
            {
                ui.label(RichText::new(message).font(ui_font(12.0)).color(palette.danger));
            }
        });
        ui.add_space(6.0);
        step_line(
            ui,
            "1.",
            "Opens a clean popup mirrored from your own connection (never consumes a racer seat).",
            palette,
        );
        step_line(
            ui,
            "2.",
            "In OBS Studio: Sources -> + -> Window Capture -> pick 'Kayber leaderboard' -> click Capture view.",
            palette,
        );
        step_line(
            ui,
            "3.",
            if is_stream {
                "Streams 10 Hz live Crowd Wave histogram, Beat-the-Streamer count, and pace directly to OBS."
            } else {
                "Pick 1, 3, or 5 rounds for series points, and export CSV results or animated SVG replays before anyone leaves."
            },
            palette,
        );
    });
}

fn how_it_works_panel(ui: &mut egui::Ui, is_stream: bool, palette: CyberPalette) {
    card_frame(ui, palette.hud_frame(), |ui| {
        ui.set_width(ui.available_width());
        section_title(ui, "How rooms work", palette);
        ui.add_space(4.0);
        if is_stream {
            step_line(ui, "•", "Click Start stream race when ready. All connected viewers receive the exact same passage with a 3.5 s countdown.", palette);
            step_line(ui, "•", "Click Rematch after a round to launch round 2 immediately — viewers stay connected without rejoining.", palette);
            step_line(ui, "•", "Everyone sees their live rank, Leader car, Streamer car, and a Beat-the-Streamer indicator.", palette);
        } else {
            step_line(ui, "•", "Everyone types the exact same text after a 3.5 s countdown (max 3 minutes per round). Correct mistakes to advance.", palette);
            step_line(ui, "•", "The first player is Host. If the Host leaves, the next connected racer automatically becomes Host.", palette);
            step_line(ui, "•", "Remove kicks a racer (they can rejoin with the link). Ban blocks their browser and IP until Unbanned.", palette);
        }
    });
}

fn two_column_lobby(
    ui: &mut egui::Ui,
    left: impl FnOnce(&mut egui::Ui),
    right: impl FnOnce(&mut egui::Ui),
) {
    let avail = ui.available_width();
    if avail >= 740.0 {
        let gap = 14.0;
        let left_w = ((avail - gap) * 0.54).floor();
        let right_w = (avail - gap - left_w).floor();
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = gap;
            ui.allocate_ui_with_layout(
                egui::vec2(left_w, 0.0),
                egui::Layout::top_down(egui::Align::LEFT),
                |ui| {
                    ui.set_width(left_w);
                    left(ui);
                },
            );
            ui.allocate_ui_with_layout(
                egui::vec2(right_w, 0.0),
                egui::Layout::top_down(egui::Align::LEFT),
                |ui| {
                    ui.set_width(right_w);
                    right(ui);
                },
            );
        });
    } else {
        left(ui);
        ui.add_space(10.0);
        right(ui);
    }
}

pub fn header(app: &mut KeybrApp, ui: &mut egui::Ui, palette: CyberPalette) -> bool {
    let now_ms = app.monotonic_ms();
    let root_id = ui.scope_id();
    let unlock_pw_id = root_id.with("kayber_unlock_pw_draft");
    let lobby_pw_id = root_id.with("kayber_lobby_pw_draft");

    // -------------------------------------------------------------------------
    // State 0: Not in a room — crisp online race entry bar above offline bots
    // -------------------------------------------------------------------------
    let Some(state) = &app.room else {
        let create_pw_id = ui.scope_id().with("kayber_create_pw_draft");
        let mut draft_pw = ui
            .data(|d| d.get_temp::<String>(create_pw_id))
            .unwrap_or_default();
        let mut pw_changed = false;
        card_frame(ui, palette.hud_frame(), |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal_wrapped(|ui| {
                ui.label(
                    RichText::new("Online Race")
                        .font(ui_semibold(13.5))
                        .color(palette.text_primary),
                );
                ui.separator();
                if accent_button(ui, "Create private room", true, palette).clicked() {
                    room_str("create", &draft_pw);
                    draft_pw.clear();
                    pw_changed = true;
                }
                if ui
                    .add(
                        egui::Button::new(RichText::new("Find opponent (1v1)").font(ui_medium(12.0)))
                            .min_size(egui::vec2(0.0, 30.0)),
                    )
                    .clicked()
                {
                    room("match", 0);
                }
                if !room("hasH3", 0).is_empty()
                    && ui
                        .add(
                            egui::Button::new(
                                RichText::new("Host 100k stream race")
                                    .font(ui_medium(12.0))
                                    .color(palette.accent_secondary),
                            )
                            .min_size(egui::vec2(0.0, 30.0)),
                        )
                        .clicked()
                {
                    room_str("hostStream", &draft_pw);
                    draft_pw.clear();
                    pw_changed = true;
                }
                let resp = ui
                    .add(
                        egui::TextEdit::singleline(&mut draft_pw)
                            .password(true)
                            .char_limit(64)
                            .desired_width(160.0)
                            .margin(Margin::symmetric(8, 5))
                            .hint_text("Password (optional)"),
                    )
                    .on_hover_text(
                        "Optional salted SHA-256 room password (never put in the invite URL).",
                    );
                pw_changed |= resp.changed();
            });
            ui.add_space(4.0);
            #[cfg(not(target_arch = "wasm32"))]
            {
                let join_id = ui.scope_id().with("kayber_join_invite_draft");
                let join_err_id = ui.scope_id().with("kayber_join_invite_err");
                let mut join_draft = ui
                    .data(|d| d.get_temp::<String>(join_id))
                    .unwrap_or_default();
                let mut join_err = ui
                    .data(|d| d.get_temp::<String>(join_err_id))
                    .unwrap_or_default();
                let mut join_changed = false;
                ui.horizontal_wrapped(|ui| {
                    let resp = ui.add(
                        egui::TextEdit::singleline(&mut join_draft)
                            .desired_width(360.0)
                            .margin(Margin::symmetric(8, 5))
                            .hint_text("Paste invite link (#room=... / #stream=...) or room ID"),
                    );
                    join_changed |= resp.changed();
                    let submit = (resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)))
                        || ui
                            .add_enabled(
                                !join_draft.trim().is_empty(),
                                egui::Button::new(RichText::new("Join invite").font(ui_medium(12.0)))
                                    .min_size(egui::vec2(0.0, 28.0)),
                            )
                            .clicked();
                    if submit && !join_draft.trim().is_empty() {
                        let err = room_str("join", &join_draft);
                        if err.is_empty() {
                            join_draft.clear();
                            join_err.clear();
                        } else {
                            join_err = err;
                        }
                        join_changed = true;
                    }
                });
                if !join_err.is_empty() {
                    ui.label(RichText::new(&join_err).font(ui_font(11.2)).color(palette.danger));
                }
                if join_changed {
                    ui.data_mut(|d| {
                        d.insert_temp(join_id, join_draft);
                        d.insert_temp(join_err_id, join_err);
                    });
                }
                ui.add_space(2.0);
            }
            ui.label(
                RichText::new(
                    "Private rooms seat up to 10 friends with shareable invite links, optional password lock, kick/ban/unban, Twitch Nightbot !race, and OBS scoreboards.",
                )
                .font(ui_font(11.8))
                .color(palette.text_muted),
            );
        });
        ui.add_space(10.0);
        if pw_changed {
            ui.data_mut(|d| d.insert_temp(create_pw_id, draft_pw));
        }
        return false;
    };

    // -------------------------------------------------------------------------
    // State 1: Password Gate (opening a locked #room=... or #stream=... link)
    // -------------------------------------------------------------------------
    if state.auth_required {
        let mut pw = ui
            .data(|d| d.get_temp::<String>(unlock_pw_id))
            .unwrap_or_default();
        let mut changed = false;
        let mut do_leave = false;
        card_frame(ui, palette.hud_frame_accent(), |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal_wrapped(|ui| {
                ui.label(
                    RichText::new("Password-protected room")
                        .font(ui_semibold(16.0))
                        .color(palette.text_primary),
                );
                pill_badge(ui, "LOCKED", palette.warning);
            });
            ui.add_space(6.0);
            let is_wrong = state.status.to_ascii_lowercase().contains("wrong");
            ui.label(
                RichText::new(&state.status)
                    .font(ui_medium(13.0))
                    .color(if is_wrong {
                        palette.danger
                    } else {
                        palette.text_secondary
                    }),
            );
            ui.add_space(8.0);
            ui.horizontal_wrapped(|ui| {
                let resp = ui.add(
                    egui::TextEdit::singleline(&mut pw)
                        .password(true)
                        .char_limit(64)
                        .desired_width(240.0)
                        .margin(Margin::symmetric(8, 5))
                        .hint_text("Enter room password"),
                );
                changed |= resp.changed();
                let submit = (resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)))
                    || accent_button(ui, "Join room", !pw.is_empty(), palette).clicked();
                if submit && !pw.is_empty() {
                    room_str("unlock", &pw);
                    pw.clear();
                    changed = true;
                }
                if ui
                    .add(
                        egui::Button::new(RichText::new("Leave").font(ui_medium(12.0)))
                            .min_size(egui::vec2(0.0, 30.0)),
                    )
                    .clicked()
                {
                    do_leave = true;
                }
            });
            ui.add_space(6.0);
            ui.label(
                RichText::new("Ask the host for the room password. It is verified over the encrypted connection and never stored in your browser URL.")
                    .font(ui_font(11.5))
                    .color(palette.text_muted),
            );
        });
        if changed {
            ui.data_mut(|d| d.insert_temp(unlock_pw_id, pw));
        }
        if do_leave {
            ui.data_mut(|d| d.insert_temp(unlock_pw_id, String::new()));
            leave(app);
        }
        return true;
    }

    // -------------------------------------------------------------------------
    // State 2: Connecting / Disconnected / Error Status Banner
    // -------------------------------------------------------------------------
    if !state.status.is_empty() || state.players.is_empty() {
        let mut do_leave = false;
        card_frame(ui, palette.hud_frame(), |ui| {
            ui.set_width(ui.available_width());
            let msg = if state.status.is_empty() {
                "Connecting to race server…"
            } else {
                state.status.as_str()
            };
            let is_err = msg.to_ascii_lowercase().contains("banned")
                || msg.to_ascii_lowercase().contains("removed")
                || msg.to_ascii_lowercase().contains("unavailable")
                || msg.to_ascii_lowercase().contains("full");
            responsive_bar(
                ui,
                480.0,
                |ui| {
                    ui.label(
                        RichText::new(msg)
                            .font(ui_medium(13.5))
                            .color(if is_err {
                                palette.danger
                            } else {
                                palette.text_primary
                            }),
                    );
                },
                |ui, _| {
                    if ui
                        .add(
                            egui::Button::new(RichText::new("Leave room").font(ui_medium(12.0)))
                                .min_size(egui::vec2(0.0, 28.0)),
                        )
                        .clicked()
                    {
                        do_leave = true;
                    }
                },
            );
        });
        if do_leave {
            leave(app);
        }
        return true;
    }

    // -------------------------------------------------------------------------
    // State 3: Active In-Progress Race — slim distraction-free HUD strip
    // -------------------------------------------------------------------------
    let in_lobby_or_results = state.round == 0 || state.ended;
    if !in_lobby_or_results {
        let mut leave_room = false;
        card_frame(ui, palette.hud_frame(), |ui| {
            ui.set_width(ui.available_width());
            responsive_bar(
                ui,
                640.0,
                |ui| {
                    if state.crowd > 0 {
                        let is_streamer = state.me == 3;
                        ui.label(
                            RichText::new(format!(
                                "{} · {} racers",
                                if is_streamer { "Stream PvP" } else { "Live Event" },
                                state.crowd
                            ))
                            .font(ui_semibold(13.0))
                            .color(palette.text_primary),
                        );
                        if state.place > 0 {
                            pill_badge(ui, &format!("#{}", state.place), palette.accent_primary);
                        }
                        if !is_streamer
                            && let Some(streamer) = state.players.iter().find(|p| p.id == 3)
                        {
                            let diff = app.race_input.pos() as isize - streamer.pos as isize;
                            let (txt, col) = if diff > 0 {
                                (format!("Ahead of Streamer (+{diff})"), palette.success)
                            } else if diff < 0 {
                                (format!("Behind Streamer ({diff})"), palette.warning)
                            } else {
                                ("Tied with Streamer".into(), palette.accent_secondary)
                            };
                            pill_badge(ui, &txt, col);
                        }
                        if !state.timing.is_empty() {
                            ui.label(
                                RichText::new(&state.timing)
                                    .font(mono_font(11.0))
                                    .color(palette.text_muted),
                            )
                            .on_hover_text(
                                "Round trip includes server reply. Queued is browser wait time before send.",
                            );
                        } else {
                            ui.label(
                                RichText::new("Correct mistakes to advance")
                                    .font(ui_font(12.0))
                                    .color(palette.text_muted),
                            );
                        }
                    } else {
                        let host = state.players[0].id == state.me;
                        ui.label(
                            RichText::new(format!("{} / 10 racers", state.players.len()))
                                .font(ui_semibold(13.0))
                                .color(palette.text_primary),
                        );
                        pill_badge(
                            ui,
                            &format!(
                                "#{} · {:.0} WPM",
                                app.race.player_rank(),
                                app.race.cars[0].current_wpm
                            ),
                            palette.accent_primary,
                        );
                        ui.label(
                            RichText::new("Correct mistakes to advance")
                                .font(ui_font(12.0))
                                .color(palette.text_muted),
                        );
                        if host && (state.players.len() > 1 || !state.banned.is_empty()) {
                            ui.menu_button(
                                RichText::new("Moderate").font(ui_medium(12.0)),
                                |ui| {
                                    for p in &state.players {
                                        if p.id == state.me {
                                            continue;
                                        }
                                        ui.horizontal(|ui| {
                                            ui.label(format!("Racer {}", p.id));
                                            if ui.button("Remove").clicked() {
                                                room("kick", p.id as usize);
                                                ui.close();
                                            }
                                            if ui.button("Ban").clicked() {
                                                room("ban", p.id as usize);
                                                ui.close();
                                            }
                                        });
                                    }
                                    if !state.banned.is_empty() {
                                        ui.separator();
                                        for b in &state.banned {
                                            if ui.button(format!("Unban Racer {}", b.seat)).clicked() {
                                                room("unban", b.id as usize);
                                                ui.close();
                                            }
                                        }
                                        if state.banned.len() > 1 && ui.button("Unban all").clicked() {
                                            room("unban", 0);
                                            ui.close();
                                        }
                                    }
                                },
                            );
                        }
                    }
                },
                |ui, _| {
                    leave_room = ui
                        .add(
                            egui::Button::new(RichText::new("Leave room").font(ui_medium(12.0)))
                                .min_size(egui::vec2(0.0, 26.0)),
                        )
                        .clicked();
                },
            );
        });
        ui.add_space(8.0);
        if leave_room {
            leave(app);
            return true;
        }
        return false;
    }

    // -------------------------------------------------------------------------
    // State 4: 100k Live Stream PvP Lobby & Results
    // -------------------------------------------------------------------------
    let mut leave_room = false;
    if state.crowd > 0 {
        let is_streamer = state.me == 3;
        let link = if state.invite.is_empty() {
            room("link", 0)
        } else {
            state.invite.clone()
        };

        card_frame(ui, palette.hud_frame_accent(), |ui| {
            ui.set_width(ui.available_width());
            responsive_bar(
                ui,
                640.0,
                |ui| {
                    ui.label(
                        RichText::new(if state.ended {
                            "Stream Race Results"
                        } else if is_streamer {
                            "100k Stream PvP Lobby"
                        } else {
                            "Live Stream Race"
                        })
                        .font(ui_semibold(16.0))
                        .color(palette.text_primary),
                    );
                    pill_badge(
                        ui,
                        &if state.crowd == 1 {
                            "1 RACER".to_owned()
                        } else {
                            format!("{} RACERS", state.crowd)
                        },
                        palette.accent_secondary,
                    );
                    if state.locked {
                        pill_badge(ui, "LOCKED", palette.warning);
                    }
                    if is_streamer {
                        pill_badge(ui, "STREAM HOST", palette.accent_primary);
                    }
                },
                |ui, is_rtl| {
                    let mut draw_leave = |ui: &mut egui::Ui| {
                        if ui
                            .add(
                                egui::Button::new(RichText::new("Leave room").font(ui_medium(12.0)))
                                    .min_size(egui::vec2(0.0, 30.0)),
                            )
                            .clicked()
                        {
                            leave_room = true;
                        }
                    };
                    let draw_start = |ui: &mut egui::Ui| {
                        if is_streamer
                            && accent_button(
                                ui,
                                if state.ended {
                                    "Rematch (all viewers)"
                                } else {
                                    "Start stream race"
                                },
                                true,
                                palette,
                            )
                            .clicked()
                        {
                            room("start", 0);
                        }
                    };
                    if is_rtl {
                        draw_leave(ui);
                        draw_start(ui);
                    } else {
                        draw_start(ui);
                        draw_leave(ui);
                    }
                },
            );
            if state.ended {
                ui.add_space(6.0);
                if let Some(time) = app.race.cars[0].finish_time_sec {
                    let mut vs_tag = String::new();
                    if !is_streamer
                        && let Some(streamer) = state.players.iter().find(|p| p.id == 3)
                    {
                        let my_ms = (time * 1000.0).round() as u32;
                        vs_tag = if streamer.finish == 0 || my_ms < streamer.finish {
                            " · Beat the Streamer!".into()
                        } else {
                            " · Streamer finished ahead".into()
                        };
                    }
                    ui.label(
                        RichText::new(format!(
                            "Finished #{} of {} · {:.2}s · {:.1} WPM{vs_tag}",
                            state.place, state.crowd, time, app.race.cars[0].current_wpm
                        ))
                        .font(mono_semibold(14.0))
                        .color(palette.success),
                    );
                } else {
                    ui.label(
                        RichText::new("Round time expired")
                            .font(ui_semibold(14.0))
                            .color(palette.warning),
                    );
                }
            }
        });
        ui.add_space(12.0);

        egui::ScrollArea::vertical()
            .id_salt("kayber_stream_lobby_scroll")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                if is_streamer {
                    two_column_lobby(
                        ui,
                        |ui| {
                            invite_link_panel(ui, now_ms, &link, state.locked, true, palette);
                            ui.add_space(10.0);
                            host_password_panel(ui, lobby_pw_id, state.locked, palette);
                            ui.add_space(10.0);
                            how_it_works_panel(ui, true, palette);
                        },
                        |ui| {
                            nightbot_panel(ui, now_ms, &link, state.locked, true, palette);
                            ui.add_space(10.0);
                            obs_tools_panel(ui, true, palette);
                        },
                    );
                } else {
                    card_frame(ui, palette.hud_frame(), |ui| {
                        ui.set_width(ui.available_width());
                        section_title(
                            ui,
                            if state.ended {
                                "Waiting for streamer rematch…"
                            } else {
                                "Connected — waiting for streamer to start…"
                            },
                            palette,
                        );
                        ui.add_space(4.0);
                        ui.label(
                            RichText::new(
                                "Stay on this tab. As soon as the streamer clicks Start or Rematch, the 3.5-second countdown begins automatically for all viewers.",
                            )
                            .font(ui_font(12.5))
                            .color(palette.text_secondary),
                        );
                    });
                }
                ui.add_space(12.0);
                keyboard_scroll(ui);
            });
    } else {
        // ---------------------------------------------------------------------
        // State 5: Private 2–10p Race Lobby & Results
        // ---------------------------------------------------------------------
        let host = state.players[0].id == state.me;
        let host_id = state.players[0].id;
        let link = if state.invite.is_empty() {
            room("link", 0)
        } else {
            state.invite.clone()
        };

        card_frame(ui, palette.hud_frame_accent(), |ui| {
            ui.set_width(ui.available_width());
            responsive_bar(
                ui,
                640.0,
                |ui| {
                    ui.label(
                        RichText::new(if state.ended {
                            "Race Results"
                        } else {
                            "Private Race Lobby"
                        })
                        .font(ui_semibold(16.0))
                        .color(palette.text_primary),
                    );
                    pill_badge(
                        ui,
                        &format!("{} / 10 RACERS", state.players.len()),
                        palette.accent_secondary,
                    );
                    pill_badge(
                        ui,
                        if host { "HOST" } else { "GUEST" },
                        if host {
                            palette.accent_primary
                        } else {
                            palette.text_muted
                        },
                    );
                    if state.locked {
                        pill_badge(ui, "LOCKED", palette.warning);
                    }
                },
                |ui, is_rtl| {
                    let mut draw_leave = |ui: &mut egui::Ui| {
                        if ui
                            .add(
                                egui::Button::new(RichText::new("Leave room").font(ui_medium(12.0)))
                                    .min_size(egui::vec2(0.0, 30.0)),
                            )
                            .clicked()
                        {
                            leave_room = true;
                        }
                    };
                    let draw_start = |ui: &mut egui::Ui| {
                        if host {
                            let can_start = state.players.len() > 1;
                            if accent_button(
                                ui,
                                if state.ended { "Rematch" } else { "Start race" },
                                can_start,
                                palette,
                            )
                            .on_disabled_hover_text("Invite at least 1 more racer to start.")
                            .clicked()
                            {
                                room("start", 0);
                            }
                        }
                    };
                    if is_rtl {
                        draw_leave(ui);
                        draw_start(ui);
                    } else {
                        draw_start(ui);
                        draw_leave(ui);
                    }
                },
            );
            ui.add_space(4.0);
            let sub = if host {
                if state.players.len() < 2 {
                    "Waiting for at least 1 more racer — copy the invite link below and send it to friends or post !race in Twitch chat."
                } else if state.ended {
                    "Round complete. Click Rematch above to start the next round with everyone still in the room."
                } else {
                    "Everyone is ready. Click Start race above to begin the 3.5-second countdown."
                }
            } else {
                "Waiting for the Host to start the countdown. Keep this tab open."
            };
            ui.label(
                RichText::new(sub)
                    .font(ui_font(12.2))
                    .color(palette.text_secondary),
            );
        });

        ui.add_space(12.0);

        egui::ScrollArea::vertical()
            .id_salt("kayber_private_lobby_scroll")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                two_column_lobby(
                    ui,
                    |ui| {
                        invite_link_panel(ui, now_ms, &link, state.locked, false, palette);
                        ui.add_space(10.0);

                        // Racers & Host Moderation Panel
                        card_frame(ui, palette.hud_frame(), |ui| {
                            ui.set_width(ui.available_width());
                            section_title(
                                ui,
                                if state.ended {
                                    "Final standings"
                                } else {
                                    "Racers in lobby"
                                },
                                palette,
                            );
                            ui.add_space(6.0);

                            let me_player = state.players.iter().find(|p| p.id == state.me);
                            let mut order: Vec<(u8, &keybr_engine::race::RaceCar)> = me_player
                                .into_iter()
                                .chain(state.players.iter().filter(|p| p.id != state.me))
                                .map(|p| p.id)
                                .zip(app.race.cars.iter())
                                .collect();
                            order.sort_by(|(_, a), (_, b)| {
                                a.finish_time_sec
                                    .unwrap_or(f32::MAX)
                                    .total_cmp(&b.finish_time_sec.unwrap_or(f32::MAX))
                            });

                            for (index, (pid, car)) in order.iter().enumerate() {
                                let dot_col = Color32::from_rgb(
                                    car.color_rgb[0],
                                    car.color_rgb[1],
                                    car.color_rgb[2],
                                );
                                egui::Frame::new()
                                    .fill(with_alpha(palette.bg_void, 120))
                                    .stroke(Stroke::new(1.0, palette.border_subtle()))
                                    .corner_radius(CornerRadius::same(6))
                                    .inner_margin(Margin::symmetric(10, 6))
                                    .show(ui, |ui| {
                                        ui.set_width(ui.available_width());
                                        ui.horizontal(|ui| {
                                            let (dot_rect, _) = ui.allocate_exact_size(
                                                egui::vec2(8.0, 8.0),
                                                egui::Sense::hover(),
                                            );
                                            ui.painter().circle_filled(dot_rect.center(), 4.0, dot_col);
                                            ui.label(
                                                RichText::new(&car.name)
                                                    .font(ui_medium(12.5))
                                                    .color(palette.text_primary),
                                            );
                                            if *pid == host_id {
                                                pill_badge(ui, "HOST", palette.accent_primary);
                                            }
                                            if state.ended {
                                                let res = if let Some(t) = car.finish_time_sec {
                                                    format!("#{}  {t:.2}s  {:.1} WPM", index + 1, car.current_wpm)
                                                } else {
                                                    "Did not finish".into()
                                                };
                                                ui.label(
                                                    RichText::new(res)
                                                        .font(mono_medium(11.5))
                                                        .color(if index == 0 && car.finish_time_sec.is_some() {
                                                            palette.success
                                                        } else {
                                                            palette.text_secondary
                                                        }),
                                                );
                                            }
                                            if host && *pid != state.me {
                                                ui.with_layout(
                                                    egui::Layout::right_to_left(egui::Align::Center),
                                                    |ui| {
                                                        if ui
                                                            .add(
                                                                egui::Button::new(
                                                                    RichText::new("Ban")
                                                                        .font(mono_medium(11.0))
                                                                        .color(palette.danger),
                                                                )
                                                                .fill(with_alpha(palette.danger, 22))
                                                                .stroke(Stroke::new(
                                                                    1.0,
                                                                    with_alpha(palette.danger, 95),
                                                                )),
                                                            )
                                                            .on_hover_text(
                                                                "Ban from this room (blocked by browser & IP until unbanned).",
                                                            )
                                                            .clicked()
                                                        {
                                                            room("ban", *pid as usize);
                                                        }
                                                        if ui
                                                            .small_button(
                                                                RichText::new("Remove")
                                                                    .font(mono_medium(11.0))
                                                                    .color(palette.text_secondary),
                                                            )
                                                            .on_hover_text(
                                                                "Kick from room (can rejoin using the invite link).",
                                                            )
                                                            .clicked()
                                                        {
                                                            room("kick", *pid as usize);
                                                        }
                                                    },
                                                );
                                            }
                                        });
                                    });
                                ui.add_space(4.0);
                            }

                            if !state.ended && state.players.len() < 10 {
                                let open_seats = 10usize.saturating_sub(state.players.len());
                                egui::Frame::new()
                                    .fill(Color32::TRANSPARENT)
                                    .stroke(Stroke::new(1.0, palette.border_subtle()))
                                    .corner_radius(CornerRadius::same(6))
                                    .inner_margin(Margin::symmetric(10, 6))
                                    .show(ui, |ui| {
                                        ui.set_width(ui.available_width());
                                        ui.label(
                                            RichText::new(format!(
                                                "Waiting for racers to join ({open_seats} open {})…",
                                                if open_seats == 1 { "seat" } else { "seats" }
                                            ))
                                            .font(ui_font(11.8))
                                            .color(palette.text_muted),
                                        );
                                    });
                            }

                            if host && !state.banned.is_empty() {
                                ui.add_space(6.0);
                                ui.separator();
                                ui.add_space(4.0);
                                ui.horizontal_wrapped(|ui| {
                                    ui.label(
                                        RichText::new(format!("Banned ({}):", state.banned.len()))
                                            .font(ui_semibold(12.0))
                                            .color(palette.danger),
                                    );
                                    for b in &state.banned {
                                        if ui
                                            .small_button(
                                                RichText::new(format!("Unban Racer {}", b.seat))
                                                    .font(mono_medium(11.0)),
                                            )
                                            .on_hover_text("Allow this racer to rejoin the room.")
                                            .clicked()
                                        {
                                            room("unban", b.id as usize);
                                        }
                                    }
                                    if state.banned.len() > 1
                                        && ui
                                            .small_button(
                                                RichText::new("Unban all")
                                                    .font(mono_medium(11.0))
                                                    .color(palette.accent_secondary),
                                            )
                                            .clicked()
                                    {
                                        room("unban", 0);
                                    }
                                });
                            }
                        });

                        if host {
                            ui.add_space(10.0);
                            host_password_panel(ui, lobby_pw_id, state.locked, palette);
                            ui.add_space(10.0);
                            how_it_works_panel(ui, false, palette);
                        }
                    },
                    |ui| {
                        if host {
                            nightbot_panel(ui, now_ms, &link, state.locked, false, palette);
                            ui.add_space(10.0);
                            obs_tools_panel(ui, false, palette);
                        } else {
                            how_it_works_panel(ui, false, palette);
                        }
                    },
                );
                ui.add_space(12.0);
                keyboard_scroll(ui);
            });
    }

    if leave_room {
        ui.data_mut(|d| {
            d.insert_temp(unlock_pw_id, String::new());
            d.insert_temp(lobby_pw_id, String::new());
        });
        leave(app);
        return true;
    }
    true
}
