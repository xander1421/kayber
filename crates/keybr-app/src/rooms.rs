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
    fn poll_room(action: &str) -> JsValue;
}

#[derive(Deserialize)]
struct Player {
    id: u8,
    pos: usize,
    finish: u32,
}

#[derive(Default, Deserialize)]
#[serde(default)]
pub struct Room {
    open: bool,
    status: String,
    players: Vec<Player>,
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
        let size = if self.crowd == 0 { 13 } else { 8 };
        if bytes.length() as usize != size || self.ended {
            return;
        }
        let mut packet = [0u8; 13];
        bytes.copy_to(&mut packet[..size]);
        let offset = if self.crowd == 0 {
            2
        } else {
            self.place = u32::from(u16::from_le_bytes([packet[4], packet[5]]))
                | (u32::from(packet[1] & 64) << 10);
            self.crowd = u32::from(u16::from_le_bytes([packet[6], packet[7]]))
                | (u32::from(packet[1] & 128) << 9);
            1
        };
        for player in &mut self.players {
            if player.finish == 0
                && let Some(&pos) = packet.get(player.id as usize + offset)
            {
                player.pos = pos as usize;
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
        if next.crowd == 0 && (next.round == 0 || next.ended) {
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
                    car.name = if car.is_player { "You" } else { "Leader" }.to_string();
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

pub fn header(app: &mut KeybrApp, ui: &mut egui::Ui) -> bool {
    let Some(state) = &app.room else {
        ui.horizontal_wrapped(|ui| {
            if ui.button("Create private room").clicked() {
                room("create", 0);
            }
            if ui.button("Find opponent").clicked() {
                room("match", 0);
            }
            ui.weak("Invite up to 9 friends or match with one player.");
        });
        return false;
    };
    let mut leave_room = false;
    ui.horizontal_wrapped(|ui| {
        if !state.status.is_empty() {
            ui.label(&state.status);
        } else if state.crowd > 0 {
            ui.strong(format!("Live event · {} racers", state.crowd));
            if state.place > 0 {
                ui.label(format!("Place #{}", state.place));
            }
            if state.timing.is_empty() {
                ui.weak("Correct mistakes to advance");
            } else {
                ui.weak(&state.timing).on_hover_text(
                    "Round trip includes the server reply. Queued is the time the browser waited to send this update.",
                );
            }
        } else {
            let host = state.players[0].id == state.me;
            ui.strong(format!("{} / 10 racers", state.players.len()));
            if state.round == 0 || state.ended {
                if !state.invite.is_empty() {
                    if ui.button("Copy invite").clicked() {
                        ui.ctx().copy_text(state.invite.clone());
                    }
                    if host
                        && ui
                            .button("Copy Nightbot command")
                            .on_hover_text(
                                "Paste in Twitch chat to make your room invite public with !race.",
                            )
                            .clicked()
                    {
                        ui.ctx().copy_text(format!(
                            "!commands add !race Join my Kayber race (10 seats) {}",
                            state.invite
                        ));
                    }
                }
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
        leave(app);
        return true;
    }
    if state.players.is_empty() {
        return true;
    }
    if state.crowd > 0 && state.ended {
        if let Some(time) = app.race.cars[0].finish_time_sec {
            ui.heading(format!(
                "Finished #{} of {} · {:.2}s · {:.1} WPM",
                state.place, state.crowd, time, app.race.cars[0].current_wpm
            ));
        } else {
            ui.heading("Time is up");
        }
        return true;
    }
    if state.round == 0 || state.ended {
        if !state.invite.is_empty() {
            ui.weak(
                "Anyone with the link can join. Share the address bar link if copying is blocked.",
            );
        }
        ui.add_space(12.);
        ui.heading(if state.ended { "Results" } else { "Race lobby" });
        let mut order = app.race.cars.iter().collect::<Vec<_>>();
        order.sort_by(|a, b| {
            a.finish_time_sec
                .unwrap_or(f32::MAX)
                .total_cmp(&b.finish_time_sec.unwrap_or(f32::MAX))
        });
        for (index, car) in order.iter().enumerate() {
            let result = if !state.ended {
                String::new()
            } else if let Some(t) = car.finish_time_sec {
                format!("   #{}   {t:.2}s   {:.1} WPM", index + 1, car.current_wpm)
            } else {
                "   Did not finish".into()
            };
            ui.label(format!("{}{}", car.name, result));
        }
        ui.add_space(12.);
        ui.weak("Everyone gets the same text. The host starts the countdown. Each round lasts up to 3 minutes.");
        return true;
    }
    false
}
