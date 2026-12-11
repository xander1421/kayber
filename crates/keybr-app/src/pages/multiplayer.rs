//! Local Cyber-Race 2077 (Multiplayer / Bot & Ghost Racing):
//! 3D perspective neon synthwave race track with animated cyber-vehicles, nitro trails,
//! countdown gate, real-time bot pace profiles, and Ghost Replay against your personal best.

use egui::{Align2, Color32, FontId, Pos2, RichText, Sense, Shape, Stroke, Vec2};
use keybr_engine::race::RacePhase;

use crate::app::KeybrApp;
use crate::pages::practice::{metric_pill, paint_typing_ribbon_cached};
use crate::theme::{CyberPalette, with_alpha};

pub fn show(app: &mut KeybrApp, ui: &mut egui::Ui, palette: CyberPalette) {
    let rank = app.race.player_rank();
    let total_cars = app.race.cars.len();

    // Top Race Control Bar
    palette.hud_frame().show(ui, |ui| {
        ui.horizontal_wrapped(|ui| {
            ui.label(
                RichText::new("CYBER-RACE 2077  ·  LOCAL NETRUNNER CIRCUIT")
                    .monospace()
                    .strong()
                    .size(14.5)
                    .color(palette.accent_primary),
            );
            ui.separator();
            ui.label("Bot Pace (WPM):");
            ui.add(egui::Slider::new(&mut app.profile.settings.bot_race_wpm, 25.0..=130.0).step_by(5.0));

            metric_pill(
                ui,
                "RANK",
                &format!("#{rank}/{total_cars}"),
                if rank == 1 { palette.accent_primary } else { palette.accent_secondary },
                palette,
            );
            metric_pill(
                ui,
                "YOUR WPM",
                &format!("{:.1}", app.race.cars[0].current_wpm),
                palette.success,
                palette,
            );

            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui
                    .button(RichText::new("NEW RACE [TAB]").monospace().size(11.5))
                    .clicked()
                {
                    app.start_new_race();
                }
            });
        });
    });

    ui.add_space(8.0);

    // 3D Neon Synthwave Race Track
    palette.hud_frame().show(ui, |ui| {
        paint_cyber_race_track(ui, app, palette, 185.0);
    });

    ui.add_space(8.0);

    // Typing Ribbon (or Countdown / Podium overlay)
    palette.hud_frame_accent().show(ui, |ui| {
        match app.race.phase {
            RacePhase::Countdown => {
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(format!(
                            "IGNITION IN {:.1}s — GET HANDS ON HOME ROW",
                            app.race.countdown_sec
                        ))
                        .monospace()
                        .strong()
                        .size(14.0)
                        .color(palette.accent_primary),
                    );
                });
                ui.add_space(4.0);
            }
            RacePhase::Finished => {
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(format!(
                            "FINISH! PLACE #{rank}/{total_cars}  ·  {:.1} WPM  ·  TIME {:.2}s  ·  GHOST UPDATED IF PB",
                            app.race.cars[0].current_wpm,
                            app.race.cars[0].finish_time_sec.unwrap_or(app.race.elapsed_sec)
                        ))
                        .monospace()
                        .strong()
                        .size(14.5)
                        .color(palette.success),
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
            palette,
            106.0,
        );
    });

    ui.add_space(8.0);

    let deck_h = (ui.available_height() - 8.0).clamp(200.0, 320.0);
    app.keyboard_3d.show(
        ui,
        deck_h,
        &app.layout,
        None,
        None,
        app.race_input.expected_char(),
        app.race_input.current_streak,
        app.wpm_energy,
        palette,
        &app.profile.settings.cyber_fx,
    );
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
    painter.rect_filled(rect, 6.0, with_alpha(palette.bg_void, 210));
    painter.rect_stroke(rect, 6.0, Stroke::new(1.0, palette.panel_border), egui::StrokeKind::Inside);

    let lanes = app.race.cars.len().max(1);
    let pad_l = 124.0;
    let pad_r = 74.0;
    let track_x0 = rect.left() + pad_l;
    let track_x1 = rect.right() - pad_r;
    let track_w = (track_x1 - track_x0).max(80.0);
    let lane_h = (rect.height() - 16.0) / (lanes as f32);

    // Animated neon speedlines scrolling backward during race
    let speed_scroll = if app.race.phase == RacePhase::Racing {
        (app.clock * 140.0) % 44.0
    } else {
        0.0
    };
    let mut gx = track_x0 + 44.0 - speed_scroll;
    while gx < track_x1 {
        painter.line_segment(
            [Pos2::new(gx, rect.top() + 8.0), Pos2::new(gx, rect.bottom() - 8.0)],
            Stroke::new(0.8, with_alpha(palette.accent_secondary, 30)),
        );
        gx += 44.0;
    }

    // Checkered laser finish line
    let fin_x = track_x1 - 12.0;
    painter.line_segment(
        [Pos2::new(fin_x, rect.top() + 6.0), Pos2::new(fin_x, rect.bottom() - 6.0)],
        Stroke::new(2.5, palette.accent_primary),
    );
    painter.text(
        Pos2::new(fin_x, rect.top() + 10.0),
        Align2::RIGHT_TOP,
        "FINISH ",
        FontId::monospace(9.5),
        palette.accent_primary,
    );

    for (idx, car) in app.race.cars.iter().enumerate() {
        let y0 = rect.top() + 8.0 + (idx as f32) * lane_h;
        let cy = y0 + lane_h * 0.5;
        let col = Color32::from_rgb(car.color_rgb[0], car.color_rgb[1], car.color_rgb[2]);

        // Lane divider line
        if idx > 0 {
            painter.line_segment(
                [Pos2::new(track_x0, y0), Pos2::new(track_x1, y0)],
                Stroke::new(1.0, with_alpha(palette.panel_border, 65)),
            );
        }

        // Racer label on left
        painter.text(
            Pos2::new(rect.left() + 10.0, cy),
            Align2::LEFT_CENTER,
            &car.name,
            FontId::monospace(if car.is_player { 12.0 } else { 10.5 }),
            if car.is_player { palette.accent_primary } else { col },
        );

        let car_x = track_x0 + 18.0 + car.progress * (track_w - 42.0);

        // Glowing neon lightcycle trail behind car
        painter.line_segment(
            [Pos2::new(track_x0, cy), Pos2::new(car_x - 16.0, cy)],
            Stroke::new(5.5, with_alpha(col, 48)),
        );
        painter.line_segment(
            [Pos2::new(track_x0, cy), Pos2::new(car_x - 16.0, cy)],
            Stroke::new(2.0, with_alpha(col, 210)),
        );

        // Sleek geometric 2077 cyber-wedge racer body
        let body = vec![
            Pos2::new(car_x - 18.0, cy - 6.5),
            Pos2::new(car_x + 4.0, cy - 7.5),
            Pos2::new(car_x + 17.0, cy),
            Pos2::new(car_x + 4.0, cy + 7.5),
            Pos2::new(car_x - 18.0, cy + 6.5),
            Pos2::new(car_x - 14.0, cy),
        ];
        painter.add(Shape::convex_polygon(
            body,
            with_alpha(col, if car.is_ghost { 130 } else { 225 }),
            Stroke::new(1.4, Color32::WHITE),
        ));
        // Windshield cockpit visor
        painter.line_segment(
            [Pos2::new(car_x - 2.0, cy - 3.5), Pos2::new(car_x + 7.0, cy)],
            Stroke::new(2.0, palette.bg_void),
        );

        // Right-side live WPM readout
        let right_txt = match car.finish_time_sec {
            Some(ft) => format!("{ft:.1}s"),
            None => format!("{:.0} WPM", car.current_wpm),
        };
        painter.text(
            Pos2::new(rect.right() - 8.0, cy),
            Align2::RIGHT_CENTER,
            right_txt,
            FontId::monospace(11.0),
            col,
        );
    }
}
