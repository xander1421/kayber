//! Live web races, local bots and personal ghost replays.
//! Centered `SHELL_MAX_W` layout, borderless race track inside Tier 1 Card,
//! real PB Ghost callout (`race_was_pb`), 880px centered ribbon, and unboxed 3D deck.

use egui::{Align2, Color32, FontId, Pos2, RichText, Sense, Shape, Stroke, Vec2};
use keybr_engine::race::RacePhase;

use crate::app::KeybrApp;
use crate::pages::practice::{paint_typing_ribbon_cached, telemetry_divider, telemetry_readout};
use crate::theme::{
    CyberPalette, RIBBON_MAX_W, SHELL_MAX_W, card_frame, centered_column, responsive_bar_with,
    with_alpha,
};

pub fn show(app: &mut KeybrApp, ui: &mut egui::Ui, palette: CyberPalette) {
    let rank = app.race.player_rank();
    let total_cars = app.race.cars.len();

    centered_column(ui, SHELL_MAX_W, |ui| {
        #[cfg(target_arch = "wasm32")]
        if crate::rooms::header(app, ui, palette) {
            return;
        }
        #[cfg(not(target_arch = "wasm32"))]
        ui.hyperlink_to("Race online with friends", "https://www.alexpruteanu.cloud/kayber/#race");
        if !app.online() {
            card_frame(ui, palette.hud_frame(), |ui| {
                responsive_bar_with(
                    ui,
                    app,
                    760.0,
                    |app, ui| {
                        ui.label(
                            RichText::new("Race").font(crate::theme::ui_semibold(14.0)).color(palette.text_primary),
                        );
                        ui.separator();
                        ui.label(
                            RichText::new("Bot WPM:")
                                .monospace()
                                .size(11.0)
                                .color(palette.text_secondary),
                        );
                        ui.add(
                            egui::Slider::new(&mut app.profile.settings.bot_race_wpm, 25.0..=130.0)
                                .step_by(5.0),
                        );
                    },
                    |app, ui, is_rtl| {
                        let draw_btn = |app: &mut KeybrApp, ui: &mut egui::Ui| {
                            if ui
                                .button(RichText::new("New race (Ctrl+R)").size(12.0))
                                .clicked()
                            {
                                app.start_new_race();
                            }
                        };
                        let draw_wpm = |app: &KeybrApp, ui: &mut egui::Ui| {
                            telemetry_readout(
                                ui,
                                "Your WPM",
                                &format!("{:.1}", app.race.cars[0].current_wpm),
                                palette.success,
                                palette.text_muted,
                            );
                        };
                        let draw_rank = |ui: &mut egui::Ui| {
                            telemetry_readout(
                                ui,
                                "Rank",
                                &format!("#{rank}/{total_cars}"),
                                if rank == 1 {
                                    palette.accent_primary
                                } else {
                                    palette.accent_secondary
                                },
                                palette.text_muted,
                            );
                        };
                        if is_rtl {
                            draw_btn(app, ui);
                            ui.add_space(10.0);
                            draw_wpm(app, ui);
                            telemetry_divider(ui, palette);
                            draw_rank(ui);
                        } else {
                            draw_rank(ui);
                            telemetry_divider(ui, palette);
                            draw_wpm(app, ui);
                            ui.add_space(10.0);
                            draw_btn(app, ui);
                        }
                    },
                );
            });

            ui.add_space(10.0);
        }
        // 2. Borderless Cyber-Race Track inside Tier 1 Card (fixes double-boxing + 2.3x lane divider!)
        card_frame(ui, palette.hud_frame(), |ui| {
            let height = (ui.available_height() - 350.0).clamp(112.0, 168.0);
            paint_cyber_race_track(ui, app, palette, height.max(12.0 + 23.0 * total_cars as f32));
        });

        ui.add_space(10.0);

        // 3. Centered Hero Typing Ribbon (`RIBBON_MAX_W = 880px`)
        centered_column(ui, RIBBON_MAX_W, |ui| {
            let hero_resp = card_frame(ui, palette.hud_frame_accent(), |ui| {
                match app.race.phase {
                    RacePhase::Countdown => {
                        ui.vertical_centered(|ui| {
                            ui.label(
                                RichText::new(format!(
                                    "Starting in {:.1}s",
                                    app.race.countdown_sec
                                ))
                                .monospace()
                                .strong()
                                .size(13.0)
                                .color(palette.accent_primary),
                            );
                        });
                        ui.add_space(4.0);
                    }
                    RacePhase::Finished => {
                        let ghost_note = if app.online() { "Waiting for other racers" } else if app.race_was_pb {
                            "New personal best saved"
                        } else if app.race_input.live_accuracy() < 0.92 {
                            "Reach 92% accuracy to save a ghost"
                        } else {
                            "Finished"
                        };
                        ui.vertical_centered(|ui| {
                            ui.label(
                                RichText::new(format!(
                                    "PLACE #{rank}/{total_cars} · {:.1} WPM · {:.2}s · {ghost_note}",
                                    app.race.cars[0].current_wpm,
                                    app.race.cars[0].finish_time_sec.unwrap_or(app.race.elapsed_sec)
                                ))
                                .monospace()
                                .strong()
                                .size(13.0)
                                .color(if app.race_was_pb {
                                    palette.accent_primary
                                } else {
                                    palette.success
                                }),
                            );
                        });
                        ui.add_space(4.0);
                    }
                    RacePhase::Racing => {}
                }
                paint_typing_ribbon_cached(
                    ui,
                    &app.race_input,
                    &mut app.race_ribbon_cache,
                    app.clock,
                    true,
                    palette,
                    118.0,
                );
            });
            let r = hero_resp.response.rect;
            let prog = app.race_input.progress_ratio();
            ui.painter().line_segment(
                [Pos2::new(r.left() + 2.0, r.bottom() - 1.5), Pos2::new(r.right() - 2.0, r.bottom() - 1.5)],
                Stroke::new(2.0, palette.border_subtle()),
            );
            ui.painter().line_segment(
                [
                    Pos2::new(r.left() + 2.0, r.bottom() - 1.5),
                    Pos2::new(r.left() + 2.0 + (r.width() - 4.0) * prog, r.bottom() - 1.5),
                ],
                Stroke::new(2.0, palette.accent_secondary),
            );
        });

        ui.add_space(10.0);

        // 4. Unboxed Centered 3D Hardware Keyboard
        let deck_h = (ui.available_height() - 8.0).clamp(236.0, 340.0);
        app.keyboard_3d.show_with_keymap(
            ui,
            deck_h,
            &app.layout,
            None,
            None,
            if app.race.phase == RacePhase::Racing {
                app.race_input.expected_char()
            } else {
                None
            },
            app.race_input.current_streak,
            app.wpm_energy,
            palette,
            &app.profile.settings.cyber_fx,
            app.focus_dim,
            app.race_input.has_error_state(),
            app.profile.active_keymap(),
            None,
        );
    });
}

fn paint_cyber_race_track(
    ui: &mut egui::Ui,
    app: &KeybrApp,
    palette: CyberPalette,
    height: f32,
) {
    let (rect, _) = ui.allocate_exact_size(
        Vec2::new(ui.available_width().max(320.0), height),
        Sense::hover(),
    );
    let painter = ui.painter_at(rect);

    let lanes = app.race.cars.len().max(1);
    let pad_l = 132.0;
    let pad_r = 74.0;
    let track_x0 = rect.left() + pad_l;
    let track_x1 = rect.right() - pad_r;
    let track_w = (track_x1 - track_x0).max(80.0);
    let lane_h = (rect.height() - 12.0) / (lanes as f32);

    let speed_scroll = if app.race.phase == RacePhase::Racing {
        (app.clock * 140.0) % 44.0
    } else {
        0.0
    };
    let mut gx = track_x0 + 44.0 - speed_scroll;
    while gx < track_x1 {
        painter.line_segment(
            [Pos2::new(gx, rect.top() + 6.0), Pos2::new(gx, rect.bottom() - 6.0)],
            Stroke::new(0.8, with_alpha(palette.accent_secondary, 26)),
        );
        gx += 44.0;
    }

    let fin_x = track_x1 - 12.0;
    painter.line_segment(
        [Pos2::new(fin_x, rect.top() + 4.0), Pos2::new(fin_x, rect.bottom() - 4.0)],
        Stroke::new(2.0, palette.accent_primary),
    );
    painter.text(
        Pos2::new(fin_x - 4.0, rect.top() + 6.0),
        Align2::RIGHT_TOP,
        "FINISH",
        FontId::monospace(9.5),
        palette.accent_primary,
    );

    for (idx, car) in app.race.cars.iter().enumerate() {
        let y0 = rect.top() + 6.0 + (idx as f32) * lane_h;
        let cy = y0 + lane_h * 0.5;
        let col = Color32::from_rgb(car.color_rgb[0], car.color_rgb[1], car.color_rgb[2]);

        if idx > 0 {
            painter.line_segment(
                [Pos2::new(track_x0, y0), Pos2::new(track_x1, y0)],
                Stroke::new(0.8, palette.border_subtle()),
            );
        }

        painter.text(
            Pos2::new(rect.left() + 4.0, cy),
            Align2::LEFT_CENTER,
            &car.name,
            FontId::monospace(if car.is_player { 11.5 } else { 10.5 }),
            if car.is_player { palette.accent_primary } else { col },
        );

        let car_x = track_x0 + 18.0 + car.progress * (track_w - 42.0);
        painter.line_segment(
            [Pos2::new(track_x0, cy), Pos2::new(car_x - 16.0, cy)],
            Stroke::new(5.0, with_alpha(col, 42)),
        );
        painter.line_segment(
            [Pos2::new(track_x0, cy), Pos2::new(car_x - 16.0, cy)],
            Stroke::new(2.0, with_alpha(col, 210)),
        );

        let body = vec![
            Pos2::new(car_x - 16.0, cy - 6.0),
            Pos2::new(car_x + 4.0, cy - 7.0),
            Pos2::new(car_x + 16.0, cy),
            Pos2::new(car_x + 4.0, cy + 7.0),
            Pos2::new(car_x - 16.0, cy + 6.0),
            Pos2::new(car_x - 12.0, cy),
        ];
        painter.add(Shape::convex_polygon(
            body,
            with_alpha(col, if car.is_ghost { 130 } else { 225 }),
            Stroke::new(1.2, Color32::WHITE),
        ));
        painter.line_segment(
            [Pos2::new(car_x - 2.0, cy - 3.0), Pos2::new(car_x + 6.0, cy)],
            Stroke::new(1.8, palette.bg_void),
        );

        let right_txt = match car.finish_time_sec {
            Some(ft) => format!("{ft:.1}s"),
            None => format!("{:.0} WPM", car.current_wpm),
        };
        painter.text(
            Pos2::new(rect.right() - 4.0, cy),
            Align2::RIGHT_CENTER,
            right_txt,
            FontId::monospace(11.0),
            col,
        );
    }
}
