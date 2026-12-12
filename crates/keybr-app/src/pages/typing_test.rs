//! Dedicated Typing Test page:
//! Centered `SHELL_MAX_W` shell, borderless KPI readouts, 880px Hero typing ribbon,
//! borderless WPM timeline curve, and unboxed floating 3D keyboard.

use egui::{Align2, FontId, Pos2, Rect, RichText, Sense, Shape, Stroke, Vec2};
use keybr_engine::lesson::TypingTestSource;

use crate::app::{KeybrApp, TestMode};
use crate::pages::practice::{paint_typing_ribbon_cached, telemetry_divider, telemetry_readout};
use crate::theme::{
    CyberPalette, RIBBON_MAX_W, SHELL_MAX_W, card_frame, centered_column, responsive_bar,
    responsive_bar_with, scale_alpha, with_alpha,
};

pub fn show(app: &mut KeybrApp, ui: &mut egui::Ui, palette: CyberPalette) {
    let now_ms = app.monotonic_ms();
    let elapsed_sec = app.test_input.elapsed_ms(now_ms) / 1000.0;
    let live_wpm = app.test_input.live_wpm(now_ms);
    let raw_wpm = if elapsed_sec > 0.25 {
        ((app.test_input.total_keystrokes as f64) / 5.0) / (elapsed_sec / 60.0)
    } else {
        0.0
    };
    let acc = app.test_input.live_accuracy() * 100.0;
    let focus_alpha = 1.0 - 0.58 * app.focus_dim;

    let (counter_label, remaining_text) = match app.test_mode {
        TestMode::Timed(secs) => {
            let rem = ((secs as f64) - elapsed_sec).max(0.0);
            ("TIMER", format!("{rem:.1}s"))
        }
        TestMode::Words(w) => {
            let done_words = if app.test_input.completed() {
                w
            } else {
                let end = app.test_input.pos().min(app.test_input.len());
                app.test_input.target_chars()[..end]
                    .iter()
                    .filter(|&&c| c == ' ')
                    .count()
            };
            ("WORDS", format!("{done_words}/{w}"))
        }
    };

    centered_column(ui, SHELL_MAX_W, |ui| {
        let surplus = (ui.available_height() - 680.0).max(0.0);
        ui.add_space((surplus * 0.20).clamp(2.0, 32.0));

        // 1. Controls + Borderless Telemetry Header
        card_frame(ui, palette.hud_frame(), |ui| {
            responsive_bar_with(
                ui,
                app,
                880.0,
                |app, ui| {
                    ui.label(
                        RichText::new("MODE:")
                            .monospace()
                            .size(11.0)
                            .color(scale_alpha(palette.accent_primary, focus_alpha)),
                    );
                    for mode in [
                        TestMode::Timed(15),
                        TestMode::Timed(30),
                        TestMode::Timed(60),
                        TestMode::Timed(120),
                        TestMode::Words(25),
                        TestMode::Words(50),
                        TestMode::Words(100),
                    ] {
                        if ui
                            .selectable_label(
                                app.test_mode == mode,
                                RichText::new(mode.label())
                                    .monospace()
                                    .size(11.0)
                                    .color(scale_alpha(palette.text_primary, focus_alpha)),
                            )
                            .clicked()
                        {
                            app.test_mode = mode;
                            app.reset_typing_test();
                        }
                    }

                    ui.separator();
                    for src in TypingTestSource::ALL {
                        if ui
                            .selectable_label(
                                app.test_source == src,
                                RichText::new(src.label())
                                    .monospace()
                                    .size(11.0)
                                    .color(scale_alpha(palette.accent_secondary, focus_alpha)),
                            )
                            .clicked()
                        {
                            app.test_source = src;
                            app.reset_typing_test();
                        }
                    }
                    ui.separator();
                    if ui
                        .checkbox(
                            &mut app.test_punctuation,
                            RichText::new("Punct").monospace().size(11.0),
                        )
                        .changed()
                    {
                        app.reset_typing_test();
                    }
                    if ui
                        .checkbox(
                            &mut app.test_numbers,
                            RichText::new("Nums").monospace().size(11.0),
                        )
                        .changed()
                    {
                        app.reset_typing_test();
                    }
                },
                |app, ui, _| {
                    if ui
                        .button(RichText::new("RESTART [TAB]").monospace().size(11.0))
                        .clicked()
                    {
                        app.reset_typing_test();
                    }
                },
            );

            ui.add_space(8.0);
            ui.horizontal_wrapped(|ui| {
                telemetry_readout(ui, counter_label, &remaining_text, palette.accent_primary, palette.text_muted);
                telemetry_divider(ui, palette);
                telemetry_readout(ui, "WPM", &format!("{live_wpm:04.1}"), scale_alpha(palette.accent_secondary, focus_alpha), palette.text_muted);
                telemetry_divider(ui, palette);
                telemetry_readout(ui, "RAW WPM", &format!("{raw_wpm:04.1}"), scale_alpha(palette.text_secondary, focus_alpha), palette.text_muted);
                telemetry_divider(ui, palette);
                telemetry_readout(
                    ui,
                    "ACCURACY",
                    &format!("{acc:04.1}%"),
                    scale_alpha(if acc >= 95.0 { palette.success } else { palette.warning }, focus_alpha),
                    palette.text_muted,
                );
                telemetry_divider(ui, palette);
                telemetry_readout(
                    ui,
                    "ERRORS",
                    &format!("{}", app.test_input.total_errors),
                    scale_alpha(
                        if app.test_input.total_errors == 0 {
                            palette.success
                        } else {
                            palette.danger
                        },
                        focus_alpha,
                    ),
                    palette.text_muted,
                );
            });
        });

        ui.add_space(12.0);

        // 2. Centered Hero Typing Ribbon OR Finished Summary Card (`RIBBON_MAX_W = 880px`)
        centered_column(ui, RIBBON_MAX_W, |ui| {
            if app.test_finished {
                card_frame(ui, palette.hud_frame_accent(), |ui| {
                    responsive_bar_with(
                        ui,
                        app,
                        720.0,
                        |app, ui| {
                            ui.label(
                                RichText::new(format!(
                                    "TEST COMPLETE · {:.1} WPM · {:.1}% ACCURACY · CONSISTENCY {:.0}%",
                                    app.test_final_wpm,
                                    app.test_final_acc * 100.0,
                                    app.test_consistency
                                ))
                                .monospace()
                                .strong()
                                .size(14.0)
                                .color(palette.accent_primary),
                            );
                        },
                        |app, ui, _| {
                            if ui
                                .button(RichText::new("RUN AGAIN [TAB]").monospace().size(11.0))
                                .clicked()
                            {
                                app.reset_typing_test();
                            }
                            if app.test_replay.is_some()
                                && ui
                                    .selectable_label(
                                        app.replay_active,
                                        RichText::new(if app.replay_active {
                                            "SHOW WPM GRAPH"
                                        } else {
                                            "3D REPLAY"
                                        })
                                        .monospace()
                                        .strong()
                                        .size(11.0)
                                        .color(palette.accent_secondary),
                                    )
                                    .clicked()
                            {
                                app.replay_active = !app.replay_active;
                                if app.replay_active {
                                    app.replay_playhead_ms = 0.0;
                                    app.replay_last_step_idx = 0;
                                    app.replay_playing = true;
                                } else {
                                    app.replay_playing = false;
                                }
                            }
                        },
                    );
                    ui.add_space(8.0);
                    if app.replay_active {
                        if let Some(replay) = app.test_replay.clone() {
                            let dur_ms = replay.duration_ms.max(1.0);
                            let live_replay_wpm = replay.wpm_at(app.replay_playhead_ms);
                            let done = replay.completed_at(app.replay_playhead_ms);
                            responsive_bar(
                                ui,
                                560.0,
                                |ui| {
                                    let btn = if app.replay_playing { "PAUSE" } else { "PLAY" };
                                    if ui
                                        .button(
                                            RichText::new(btn)
                                                .monospace()
                                                .strong()
                                                .size(11.0)
                                                .color(palette.accent_primary),
                                        )
                                        .clicked()
                                    {
                                        if app.replay_playhead_ms >= dur_ms {
                                            app.replay_playhead_ms = 0.0;
                                            app.replay_last_step_idx = 0;
                                        }
                                        app.replay_playing = !app.replay_playing;
                                    }
                                    for spd in [0.5f32, 1.0, 2.0] {
                                        ui.selectable_value(
                                            &mut app.replay_speed,
                                            spd,
                                            RichText::new(format!("{spd}x")).monospace().size(10.5),
                                        );
                                    }
                                    let mut sec = (app.replay_playhead_ms / 1000.0) as f32;
                                    let max_sec = (dur_ms / 1000.0) as f32;
                                    if ui
                                        .add(
                                            egui::Slider::new(&mut sec, 0.0..=max_sec)
                                                .suffix("s")
                                                .fixed_decimals(1),
                                        )
                                        .changed()
                                    {
                                        app.replay_playhead_ms = (sec as f64) * 1000.0;
                                        app.replay_last_step_idx =
                                            replay.completed_at(app.replay_playhead_ms);
                                    }
                                },
                                |ui, _| {
                                    ui.label(
                                        RichText::new(format!(
                                            "{done}/{} · {live_replay_wpm:.1} WPM",
                                            replay.events.len()
                                        ))
                                        .monospace()
                                        .size(11.0)
                                        .color(palette.accent_secondary),
                                    );
                                },
                            );
                            ui.add_space(6.0);
                            let snap = replay.snapshot_input_at(app.replay_playhead_ms);
                            paint_typing_ribbon_cached(
                                ui,
                                &snap,
                                &mut app.replay_ribbon_cache,
                                app.clock,
                                0.0,
                                0,
                                palette,
                                92.0,
                            );
                        }
                    } else {
                        paint_test_wpm_curve(ui, &app.test_wpm_samples, palette, 115.0);
                    }
                });
            } else {
                let r = paint_typing_ribbon_cached(
                    ui,
                    &app.test_input,
                    &mut app.test_ribbon_cache,
                    app.clock,
                    app.focus_dim,
                    app.test_input.current_streak,
                    palette,
                    152.0,
                );
                let prog = app.test_input.progress_ratio();
                if prog > 0.002 {
                    ui.painter().line_segment(
                        [Pos2::new(r.left(), r.bottom() + 4.0), Pos2::new(r.right(), r.bottom() + 4.0)],
                        Stroke::new(1.5, palette.border_subtle()),
                    );
                    ui.painter().line_segment(
                        [
                            Pos2::new(r.left(), r.bottom() + 4.0),
                            Pos2::new(r.left() + r.width() * prog, r.bottom() + 4.0),
                        ],
                        Stroke::new(1.5, palette.accent_primary),
                    );
                }
            }
        });

        ui.add_space(12.0);

        // 3. Unboxed Centered 3D Hardware Keyboard
        let deck_h = (ui.available_height() - 8.0).clamp(240.0, 400.0);
        let replay_expected = if app.test_finished && app.replay_active {
            app.test_replay.as_ref().and_then(|r| {
                let idx = r.completed_at(app.replay_playhead_ms);
                r.target.get(idx).copied()
            })
        } else {
            None
        };
        app.keyboard_3d.show_with_keymap(
            ui,
            deck_h,
            &app.layout,
            None,
            None,
            if app.test_finished {
                replay_expected
            } else {
                app.test_input.expected_char()
            },
            app.test_input.current_streak,
            app.wpm_energy,
            palette,
            &app.profile.settings.cyber_fx,
            app.focus_dim,
            app.test_input.has_error_state(),
            app.profile.active_keymap(),
            None,
        );
    });
}

fn paint_test_wpm_curve(
    ui: &mut egui::Ui,
    samples: &[(f32, f32)],
    palette: CyberPalette,
    height: f32,
) {
    let (rect, _) = ui.allocate_exact_size(
        Vec2::new(ui.available_width().max(240.0), height),
        Sense::hover(),
    );
    let painter = ui.painter_at(rect);

    if samples.len() < 2 {
        painter.text(
            rect.center(),
            Align2::CENTER_CENTER,
            "Type for more than 2 seconds to plot live WPM curve.",
            FontId::monospace(11.0),
            palette.text_muted,
        );
        return;
    }

    let plot = Rect::from_min_max(
        Pos2::new(rect.left() + 36.0, rect.top() + 18.0),
        Pos2::new(rect.right() - 12.0, rect.bottom() - 16.0),
    );
    let max_t = samples.last().map(|&(t, _)| t).unwrap_or(1.0).max(1.0);
    let max_w = samples
        .iter()
        .map(|&(_, w)| w)
        .fold(40.0f32, f32::max)
        * 1.15;

    for i in 0..=2 {
        let frac = (i as f32) / 2.0;
        let y = plot.bottom() - frac * plot.height();
        painter.line_segment(
            [Pos2::new(plot.left(), y), Pos2::new(plot.right(), y)],
            Stroke::new(0.8, palette.border_subtle()),
        );
        painter.text(
            Pos2::new(plot.left() - 6.0, y),
            Align2::RIGHT_CENTER,
            format!("{:.0}", max_w * frac),
            FontId::monospace(10.0),
            palette.text_muted,
        );
    }

    let pts: Vec<Pos2> = samples
        .iter()
        .map(|&(t, w)| {
            Pos2::new(
                plot.left() + (t / max_t) * plot.width(),
                plot.bottom() - (w / max_w).clamp(0.0, 1.0) * plot.height(),
            )
        })
        .collect();
    painter.add(Shape::line(pts.clone(), Stroke::new(4.0, with_alpha(palette.accent_secondary, 55))));
    painter.add(Shape::line(pts, Stroke::new(2.0, palette.accent_secondary)));
    painter.text(
        Pos2::new(plot.left(), rect.top() + 2.0),
        Align2::LEFT_TOP,
        format!("LIVE WPM TIMELINE (PEAK {:.0} WPM)", max_w / 1.15),
        FontId::monospace(10.5),
        palette.text_secondary,
    );
}
