//! Dedicated Typing Test page:
//! Timed (15s / 30s / 60s / 120s) or Word-Count (25 / 50 / 100 words),
//! optional punctuation & numbers, live WPM / Raw WPM / Consistency curve, and 3D keyboard.

use egui::{Align2, FontId, Pos2, Rect, RichText, Sense, Shape, Stroke, Vec2};

use crate::app::{KeybrApp, TestMode};
use crate::pages::practice::{metric_pill, paint_typing_ribbon_cached};
use crate::theme::{CyberPalette, with_alpha};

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

    let remaining_text = match app.test_mode {
        TestMode::Timed(secs) => {
            let rem = ((secs as f64) - elapsed_sec).max(0.0);
            format!("{rem:.1}s")
        }
        TestMode::Words(w) => format!("{}/{} chars", app.test_input.pos(), app.test_input.len().max(w)),
    };

    // Controls + Live Metrics
    palette.hud_frame().show(ui, |ui| {
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new("MODE:").monospace().size(11.5).color(palette.accent_primary));
            for mode in [
                TestMode::Timed(15),
                TestMode::Timed(30),
                TestMode::Timed(60),
                TestMode::Timed(120),
                TestMode::Words(25),
                TestMode::Words(50),
                TestMode::Words(100),
            ] {
                if ui.selectable_label(app.test_mode == mode, mode.label()).clicked() {
                    app.test_mode = mode;
                    app.reset_typing_test();
                }
            }

            ui.separator();
            if ui.checkbox(&mut app.test_punctuation, "Punctuation").changed() {
                app.reset_typing_test();
            }
            if ui.checkbox(&mut app.test_numbers, "Numbers").changed() {
                app.reset_typing_test();
            }

            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui
                    .button(RichText::new("RESTART [TAB]").monospace().size(11.5))
                    .clicked()
                {
                    app.reset_typing_test();
                }
            });
        });

        ui.add_space(6.0);
        ui.horizontal_wrapped(|ui| {
            metric_pill(ui, "TIMER", &remaining_text, palette.accent_primary, palette);
            metric_pill(ui, "WPM", &format!("{live_wpm:.1}"), palette.accent_secondary, palette);
            metric_pill(ui, "RAW WPM", &format!("{raw_wpm:.1}"), palette.text_secondary, palette);
            metric_pill(
                ui,
                "ACCURACY",
                &format!("{acc:.1}%"),
                if acc >= 95.0 { palette.success } else { palette.warning },
                palette,
            );
            metric_pill(
                ui,
                "ERRORS",
                &format!("{}", app.test_input.total_errors),
                if app.test_input.total_errors == 0 {
                    palette.success
                } else {
                    palette.danger
                },
                palette,
            );
        });
    });

    ui.add_space(8.0);

    // Finished Summary Banner + Live WPM Spark Curve
    if app.test_finished {
        palette.hud_frame_accent().show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.label(
                    RichText::new(format!(
                        "TEST COMPLETE  ·  {:.1} WPM  ·  {:.1}% ACCURACY  ·  CONSISTENCY {:.0}%",
                        app.test_final_wpm, app.test_final_acc * 100.0, app.test_consistency
                    ))
                    .monospace()
                    .strong()
                    .size(16.0)
                    .color(palette.accent_primary),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.button(RichText::new("RUN AGAIN [TAB]").monospace()).clicked() {
                        app.reset_typing_test();
                    }
                });
            });
            ui.add_space(6.0);
            paint_test_wpm_curve(ui, &app.test_wpm_samples, palette, 115.0);
        });
    } else {
        palette.hud_frame_accent().show(ui, |ui| {
            paint_typing_ribbon_cached(
                ui,
                &app.test_input,
                &mut app.test_ribbon_cache,
                app.clock,
                palette,
                148.0,
            );
        });
    }

    ui.add_space(8.0);

    let deck_h = (ui.available_height() - 10.0).clamp(220.0, 380.0);
    app.keyboard_3d.show(
        ui,
        deck_h,
        &app.layout,
        None,
        None,
        app.test_input.expected_char(),
        app.test_input.current_streak,
        app.wpm_energy,
        palette,
        &app.profile.settings.cyber_fx,
    );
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
    painter.rect_filled(rect, 4.0, with_alpha(palette.bg_void, 175));
    painter.rect_stroke(rect, 4.0, Stroke::new(1.0, palette.panel_border), egui::StrokeKind::Inside);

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
        Pos2::new(rect.left() + 36.0, rect.top() + 14.0),
        Pos2::new(rect.right() - 12.0, rect.bottom() - 18.0),
    );
    let max_t = samples.last().map(|&(t, _)| t).unwrap_or(1.0).max(1.0);
    let max_w = samples
        .iter()
        .map(|&(_, w)| w)
        .fold(40.0f32, f32::max)
        * 1.15;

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
        Pos2::new(plot.left() + 4.0, rect.top() + 3.0),
        Align2::LEFT_TOP,
        format!("LIVE WPM TIMELINE (PEAK {:.0} WPM)", max_w / 1.15),
        FontId::monospace(10.0),
        palette.text_secondary,
    );
}
