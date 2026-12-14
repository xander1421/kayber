use crate::app::{KeybrApp, Page};
use keybr_engine::{
    race::RacePhase,
    text_input::{InputConfig, TextInput},
};
use serde::Deserialize;
use wasm_bindgen::prelude::*;

#[wasm_bindgen]
extern "C" {
    #[wasm_bindgen(js_name = kayberRoom)]
    fn room(action: &str, position: usize) -> String;
    #[wasm_bindgen(js_name = kayberRoom)]
    fn room_str(action: &str, value: &str) -> String;
    #[wasm_bindgen(js_name = kayberRoom)]
    fn poll_room(action: &str) -> JsValue;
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
    // The browser filters stale rounds and serials before handing off a packet.
    fn progress(&mut self, bytes: &js_sys::Uint8Array) {
        let len = bytes.length() as usize;
        let valid = if self.crowd == 0 {
            len == 13
        } else {
            len == 8 || len == 10
        };
        if !valid || self.ended {
            return;
        }
        let mut packet = [0u8; 13];
        bytes.copy_to(&mut packet[..len]);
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
    let event = poll_room("pollBinary");
    let now = app.monotonic_ms();
    let mut rebuild = false;
    if let Some(bytes) = event.dyn_ref::<js_sys::Uint8Array>() {
        if let Some(state) = app.room.as_mut() {
            state.progress(bytes);
        }
    } else if let Some(json) = event.as_string()
        && let Ok(mut next) = serde_json::from_str::<Room>(&json)
    {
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
    let Some(state) = &mut app.room else { return };
    if state.crowd > 0 && !event.is_null() {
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
    if !rebuild && !event.is_null() {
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

fn invite_link_bar(ui: &mut egui::Ui, now_ms: f64, link: &str, locked: bool, nightbot_cmd: Option<String>) {
    if link.is_empty() {
        return;
    }
    let copied_id = ui.scope_id().with("kayber_invite_copied_until");
    let copied_until = ui
        .data(|d| d.get_temp::<f64>(copied_id))
        .unwrap_or(0.0);
    let mut display = link.to_owned();
    ui.horizontal_wrapped(|ui| {
        ui.weak("Room link:");
        ui.add(
            egui::TextEdit::singleline(&mut display)
                .desired_width(320.0)
                .font(egui::TextStyle::Monospace),
        );
        let label = if now_ms < copied_until {
            "Copied!"
        } else {
            "Copy link"
        };
        if ui.button(label).clicked() {
            ui.ctx().copy_text(link.to_owned());
            ui.data_mut(|d| d.insert_temp(copied_id, now_ms + 2000.0));
        }
        if let Some(cmd) = nightbot_cmd
            && ui
                .button("Copy Nightbot command")
                .on_hover_text("Paste in Twitch chat so viewers can join with !race.")
                .clicked()
        {
            ui.ctx().copy_text(cmd);
        }
    });
    ui.weak(if locked {
        "Password protected — share this link and the password separately (password is never in the URL)."
    } else {
        "Anyone with this link can join."
    });
}

fn host_password_bar(ui: &mut egui::Ui, locked: bool) {
    let pw_id = ui.scope_id().with("kayber_lobby_pw_draft");
    let mut draft = ui
        .data(|d| d.get_temp::<String>(pw_id))
        .unwrap_or_default();
    let mut changed = false;
    ui.horizontal_wrapped(|ui| {
        ui.weak("Password:");
        let resp = ui.add(
            egui::TextEdit::singleline(&mut draft)
                .password(true)
                .char_limit(64)
                .desired_width(160.0)
                .hint_text(if locked {
                    "New password"
                } else {
                    "Set room password"
                }),
        );
        changed |= resp.changed();
        let submit = (resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)))
            || ui
                .add_enabled(
                    !draft.is_empty(),
                    egui::Button::new(if locked {
                        "Change password"
                    } else {
                        "Set password"
                    }),
                )
                .clicked();
        if submit && !draft.is_empty() {
            room_str("setPassword", &draft);
            draft.clear();
            changed = true;
        }
        if locked && ui.button("Remove password").clicked() {
            room_str("setPassword", "");
            draft.clear();
            changed = true;
        }
    });
    if changed {
        ui.data_mut(|d| d.insert_temp(pw_id, draft));
    }
}

pub fn header(app: &mut KeybrApp, ui: &mut egui::Ui) -> bool {
    let now_ms = app.monotonic_ms();
    let Some(state) = &app.room else {
        let create_pw_id = ui.scope_id().with("kayber_create_pw_draft");
        let mut draft_pw = ui
            .data(|d| d.get_temp::<String>(create_pw_id))
            .unwrap_or_default();
        let mut pw_changed = false;
        ui.horizontal_wrapped(|ui| {
            let resp = ui.add(
                egui::TextEdit::singleline(&mut draft_pw)
                    .password(true)
                    .char_limit(64)
                    .desired_width(155.0)
                    .hint_text("Password (optional)"),
            );
            pw_changed |= resp.changed();
            if ui.button("Create private room").clicked() {
                room_str("create", &draft_pw);
                draft_pw.clear();
                pw_changed = true;
            }
            if ui.button("Find opponent").clicked() {
                room("match", 0);
            }
            if !room("hasH3", 0).is_empty() && ui.button("Host stream race (100k)").clicked() {
                room_str("hostStream", &draft_pw);
                draft_pw.clear();
                pw_changed = true;
            }
            ui.weak("Create a shareable room link (optional password), match 1v1, or host a 100k stream PvP race.");
        });
        if pw_changed {
            ui.data_mut(|d| d.insert_temp(create_pw_id, draft_pw));
        }
        return false;
    };
    let mut leave_room = false;
    ui.horizontal_wrapped(|ui| {
        if !state.status.is_empty() {
            ui.label(&state.status);
        } else if state.crowd > 0 {
            let is_streamer = state.me == 3;
            ui.strong(format!(
                "{} · {} racers{}",
                if is_streamer {
                    "Stream PvP host"
                } else {
                    "Live event"
                },
                state.crowd,
                if state.locked { " · Password protected" } else { "" }
            ));
            if state.place > 0 {
                ui.label(format!("Place #{}", state.place));
            }
            if !is_streamer
                && state.round > 0
                && !state.ended
                && let Some(streamer) = state.players.iter().find(|p| p.id == 3)
            {
                let my_pos = app.race_input.pos() as isize;
                let diff = my_pos - streamer.pos as isize;
                let vs = if diff > 0 {
                    format!("Ahead of Streamer (+{diff})")
                } else if diff < 0 {
                    format!("Behind Streamer ({diff})")
                } else {
                    "Tied with Streamer".into()
                };
                ui.label(vs);
            }
            if is_streamer && (state.round == 0 || state.ended) {
                if ui
                    .button(if state.ended {
                        "Rematch (all viewers)"
                    } else {
                        "Start stream race"
                    })
                    .clicked()
                {
                    room("start", 0);
                }
            }
            if is_streamer {
                let id = ui.scope_id().with("stream_tools_error");
                if ui
                    .button("Stream tools")
                    .on_hover_text(
                        "Open the 100k Crowd Wave leaderboard for OBS Window Capture.",
                    )
                    .clicked()
                {
                    let error = room("stream", 0);
                    ui.data_mut(|data| data.insert_temp(id, error));
                }
                if let Some(message) = ui.data(|data| data.get_temp::<String>(id))
                    && !message.is_empty()
                {
                    ui.label(message);
                }
            }
            if state.timing.is_empty() {
                if state.round == 0 {
                    ui.weak(if is_streamer {
                        "Share invite link, then click Start stream race"
                    } else {
                        "Waiting for streamer to start…"
                    });
                } else {
                    ui.weak("Correct mistakes to advance");
                }
            } else {
                ui.weak(&state.timing).on_hover_text(
                    "Round trip includes the server reply. Queued is the time the browser waited to send this update.",
                );
            }
        } else {
            let host = state.players[0].id == state.me;
            ui.strong(format!(
                "{} / 10 racers{}",
                state.players.len(),
                if state.locked { " · Password protected" } else { "" }
            ));
            if state.round == 0 || state.ended {
                if host {
                    if ui
                        .add_enabled(
                            state.players.len() > 1,
                            egui::Button::new(if state.ended { "Rematch" } else { "Start race" }),
                        )
                        .clicked()
                    {
                        room("start", 0);
                    }
                    if state.players.len() == 1 {
                        ui.label("Waiting for another racer");
                    }
                } else {
                    ui.label("Waiting for host");
                }
            } else {
                ui.label(format!(
                    "Place #{} · {:.0} WPM",
                    app.race.player_rank(),
                    app.race.cars[0].current_wpm
                ));
                ui.weak("Correct mistakes to advance");
                if host && (state.players.len() > 1 || !state.banned.is_empty()) {
                    ui.menu_button("Moderate", |ui| {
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
                    });
                }
            }
            if host {
                let id = ui.scope_id().with("stream_tools_error");
                if ui
                    .button("Stream tools")
                    .on_hover_text(
                        "Open a scoreboard for OBS Window Capture and save race replays.",
                    )
                    .clicked()
                {
                    let error = room("stream", 0);
                    ui.data_mut(|data| data.insert_temp(id, error));
                }
                if let Some(message) = ui.data(|data| data.get_temp::<String>(id))
                    && !message.is_empty()
                {
                    ui.label(message);
                }
            }
        }
        leave_room = ui.button("Leave room").clicked();
    });
    if leave_room {
        let unlock_pw_id = ui.scope_id().with("kayber_unlock_pw_draft");
        let lobby_pw_id = ui.scope_id().with("kayber_lobby_pw_draft");
        ui.data_mut(|d| {
            d.insert_temp(unlock_pw_id, String::new());
            d.insert_temp(lobby_pw_id, String::new());
        });
        leave(app);
        return true;
    }
    if state.auth_required {
        let unlock_pw_id = ui.scope_id().with("kayber_unlock_pw_draft");
        let mut pw = ui
            .data(|d| d.get_temp::<String>(unlock_pw_id))
            .unwrap_or_default();
        let mut changed = false;
        ui.add_space(12.);
        ui.heading("Password-protected room");
        ui.label(&state.status);
        ui.add_space(6.);
        ui.horizontal_wrapped(|ui| {
            let resp = ui.add(
                egui::TextEdit::singleline(&mut pw)
                    .password(true)
                    .char_limit(64)
                    .desired_width(220.0)
                    .hint_text("Enter room password"),
            );
            changed |= resp.changed();
            let submit = (resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)))
                || ui
                    .add_enabled(!pw.is_empty(), egui::Button::new("Join room"))
                    .clicked();
            if submit && !pw.is_empty() {
                room_str("unlock", &pw);
                pw.clear();
                changed = true;
            }
        });
        if changed {
            ui.data_mut(|d| d.insert_temp(unlock_pw_id, pw));
        }
        return true;
    }
    if state.players.is_empty() {
        return true;
    }
    if state.crowd > 0 && state.ended {
        if let Some(time) = app.race.cars[0].finish_time_sec {
            let mut vs_tag = String::new();
            if state.me != 3
                && let Some(streamer) = state.players.iter().find(|p| p.id == 3)
            {
                let my_ms = (time * 1000.0).round() as u32;
                vs_tag = if streamer.finish == 0 || my_ms < streamer.finish {
                    " · Beat the Streamer!".into()
                } else {
                    " · Streamer finished ahead".into()
                };
            }
            ui.heading(format!(
                "Finished #{} of {} · {:.2}s · {:.1} WPM{vs_tag}",
                state.place, state.crowd, time, app.race.cars[0].current_wpm
            ));
        } else {
            ui.heading("Time is up");
        }
        if state.me == 3 {
            let link = if state.invite.is_empty() {
                room("link", 0)
            } else {
                state.invite.clone()
            };
            invite_link_bar(
                ui,
                now_ms,
                &link,
                state.locked,
                Some(format!("!commands add !race Race live against me on Kayber! {link}")),
            );
            host_password_bar(ui, state.locked);
            ui.weak("Click Rematch above to start the next round with all connected viewers.");
        }
        return true;
    }
    if state.crowd > 0 && state.round == 0 {
        ui.add_space(12.);
        ui.heading(format!("Live Stream Lobby · {} racers ready", state.crowd));
        if state.me == 3 {
            let link = if state.invite.is_empty() {
                room("link", 0)
            } else {
                state.invite.clone()
            };
            invite_link_bar(
                ui,
                now_ms,
                &link,
                state.locked,
                Some(format!("!commands add !race Race live against me on Kayber! {link}")),
            );
            host_password_bar(ui, state.locked);
            ui.weak("Open Stream tools for OBS, then click Start stream race when ready.");
        } else {
            ui.weak("Connected to the stream race! The countdown begins as soon as the streamer starts the round.");
        }
        return true;
    }
    if state.round == 0 || state.ended {
        let host = state.players[0].id == state.me;
        let host_id = state.players[0].id;
        let link = if state.invite.is_empty() {
            room("link", 0)
        } else {
            state.invite.clone()
        };
        if !link.is_empty() {
            ui.add_space(6.);
            invite_link_bar(
                ui,
                now_ms,
                &link,
                state.locked,
                host.then(|| format!("!commands add !race Join my Kayber race (10 seats) {link}")),
            );
        }
        if host {
            host_password_bar(ui, state.locked);
        }
        ui.add_space(12.);
        ui.heading(if state.ended { "Results" } else { "Race lobby" });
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
            let role_tag = if *pid == host_id { " (Host)" } else { "" };
            let result = if !state.ended {
                String::new()
            } else if let Some(t) = car.finish_time_sec {
                format!("   #{}   {t:.2}s   {:.1} WPM", index + 1, car.current_wpm)
            } else {
                "   Did not finish".into()
            };
            ui.horizontal(|ui| {
                ui.label(format!("{}{}{}", car.name, role_tag, result));
                if host && *pid != state.me {
                    if ui
                        .small_button("Remove")
                        .on_hover_text("Kick from room (can rejoin with invite link)")
                        .clicked()
                    {
                        room("kick", *pid as usize);
                    }
                    if ui
                        .small_button("Ban")
                        .on_hover_text("Ban from this room (blocked until unbanned)")
                        .clicked()
                    {
                        room("ban", *pid as usize);
                    }
                }
            });
        }
        if host && !state.banned.is_empty() {
            ui.add_space(8.);
            ui.horizontal_wrapped(|ui| {
                ui.strong(format!("Banned ({}):", state.banned.len()));
                for b in &state.banned {
                    if ui
                        .small_button(format!("Unban Racer {}", b.seat))
                        .on_hover_text("Allow this racer to rejoin the room")
                        .clicked()
                    {
                        room("unban", b.id as usize);
                    }
                }
                if state.banned.len() > 1 && ui.small_button("Unban all").clicked() {
                    room("unban", 0);
                }
            });
        }
        ui.add_space(12.);
        ui.weak("Everyone gets the same text. The host starts the countdown. Each round lasts up to 3 minutes.");
        return true;
    }
    false
}
