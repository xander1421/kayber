//! Profile & Analytics Dashboard:
//! Summary telemetry, Speed/Accuracy Progress Chart, Per-Key Speed & Learning Rate Polynomial
//! Regression Inspector, Confusion Matrix, Latency Histogram, Daily Calendar, and 3D Heatmap.

use egui::RichText;
use keybr_engine::lesson::{LearningRate, Target};
use keybr_engine::result::{
    SummaryStats, build_confusion_list, build_daily_buckets,
};

use crate::app::KeybrApp;
use crate::charts::{
    paint_daily_calendar, paint_key_speed_bars, paint_latency_histogram, paint_learning_rate_chart,
    paint_progress_chart,
};
use crate::pages::practice::metric_pill;
use crate::theme::CyberPalette;

pub fn show(app: &mut KeybrApp, ui: &mut egui::Ui, palette: CyberPalette) {
    let layout_results = app.profile.results_for_layout(app.profile.settings.lesson.layout);
    let summary = SummaryStats::from_results(&layout_results);
    let unit = app.profile.settings.speed_unit;
    let target = Target::from_wpm(app.profile.settings.lesson.target_wpm);

    egui::ScrollArea::vertical().show(ui, |ui| {
        // 1. Summary Telemetry Header
        palette.hud_frame().show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.label(
                    RichText::new(format!(
                        "PROFILE TELEMETRY  ·  {}  ·  {}",
                        app.profile.settings.player_name,
                        app.profile.settings.lesson.layout.name()
                    ))
                    .monospace()
                    .strong()
                    .size(15.0)
                    .color(palette.accent_primary),
                );
            });
            ui.add_space(8.0);
            ui.horizontal_wrapped(|ui| {
                metric_pill(
                    ui,
                    "LESSONS",
                    &format!("{}", summary.count),
                    palette.accent_secondary,
                    palette,
                );
                metric_pill(
                    ui,
                    "TOTAL TIME",
                    &format_duration(summary.total_time_ms),
                    palette.accent_primary,
                    palette,
                );
                metric_pill(
                    ui,
                    &format!("TOP {}", unit.label()),
                    &format!("{:.1}", unit.format(summary.speed_cpm.max)),
                    palette.success,
                    palette,
                );
                metric_pill(
                    ui,
                    &format!("AVG {}", unit.label()),
                    &format!("{:.1}", unit.format(summary.speed_cpm.avg)),
                    palette.accent_secondary,
                    palette,
                );
                metric_pill(
                    ui,
                    "AVG ACC",
                    &format!("{:.1}%", summary.accuracy.avg * 100.0),
                    palette.success,
                    palette,
                );
                metric_pill(
                    ui,
                    "MASTERED KEYS",
                    &format!(
                        "{}/{}",
                        app.lesson_keys.mastered_count(),
                        app.lesson_keys.keys.len()
                    ),
                    palette.accent_tertiary,
                    palette,
                );
            });
        });

        ui.add_space(10.0);

        // 2. Speed & Accuracy Timeline Chart
        palette.hud_frame().show(ui, |ui| {
            paint_progress_chart(
                ui,
                &layout_results,
                app.profile.settings.lesson.target_wpm,
                palette,
                210.0,
            );
        });

        ui.add_space(10.0);

        // 3. Per-Key Speed Bar Chart + Click-to-Inspect Polynomial Learning Rate
        palette.hud_frame().show(ui, |ui| {
            if let Some(cp) = paint_key_speed_bars(
                ui,
                &app.lesson_keys,
                app.profile.settings.lesson.target_wpm,
                app.profile_selected_cp,
                palette,
                190.0,
            ) {
                app.profile_selected_cp = Some(cp);
            }

            let inspect_cp = app
                .profile_selected_cp
                .or_else(|| app.lesson_keys.focused().map(|k| k.letter.code_point))
                .or_else(|| app.lesson_keys.keys.first().map(|k| k.letter.code_point));

            if let Some(cp) = inspect_cp {
                if let Some(ks) = app.key_stats.get(cp) {
                    let lr = LearningRate::compute(&ks.samples, target);
                    ui.add_space(8.0);
                    paint_learning_rate_chart(
                        ui,
                        ks.letter.ch,
                        lr.as_ref(),
                        app.profile.settings.lesson.target_wpm,
                        palette,
                        160.0,
                    );
                }
            }
        });

        ui.add_space(10.0);

        // 4. Latency Histogram + Daily Activity Calendar + Confusion Matrix
        ui.columns(2, |cols| {
            palette.hud_frame().show(&mut cols[0], |ui| {
                paint_latency_histogram(ui, &layout_results, palette, 165.0);
            });

            palette.hud_frame().show(&mut cols[1], |ui| {
                let buckets = build_daily_buckets(&app.profile.results);
                paint_daily_calendar(ui, &buckets, app.now_unix_ms(), palette);
            });
        });

        ui.add_space(10.0);

        // 5. Confusion Matrix & 3D Keyboard Mastery Heatmap
        ui.columns(2, |cols| {
            palette.hud_frame().show(&mut cols[0], |ui| {
                ui.label(
                    RichText::new("TOP KEYSTROKE CONFUSIONS (EXPECTED -> TYPED)")
                        .monospace()
                        .size(11.5)
                        .color(palette.accent_tertiary),
                );
                ui.add_space(6.0);
                let confusions = build_confusion_list(&layout_results);
                if confusions.is_empty() {
                    ui.label(
                        RichText::new("No recorded typos yet on this layout.")
                            .color(palette.text_secondary),
                    );
                } else {
                    egui::Grid::new("confusion_grid")
                        .striped(true)
                        .min_col_width(68.0)
                        .show(ui, |ui| {
                            ui.label(RichText::new("EXPECTED").monospace().color(palette.text_muted));
                            ui.label(RichText::new("TYPED").monospace().color(palette.text_muted));
                            ui.label(RichText::new("COUNT").monospace().color(palette.text_muted));
                            ui.end_row();
                            for &(exp, act, cnt) in confusions.iter().take(12) {
                                ui.label(RichText::new(display_glyph(exp)).monospace().color(palette.accent_primary));
                                ui.label(RichText::new(display_glyph(act)).monospace().color(palette.danger));
                                ui.label(RichText::new(format!("{cnt}")).monospace());
                                ui.end_row();
                            }
                        });
                }
            });

            palette.hud_frame().show(&mut cols[1], |ui| {
                ui.label(
                    RichText::new("3D KEYBOARD CONFIDENCE HEATMAP")
                        .monospace()
                        .size(11.5)
                        .color(palette.accent_secondary),
                );
                app.keyboard_3d.show(
                    ui,
                    220.0,
                    &app.layout,
                    Some(&app.lesson_keys),
                    None,
                    None,
                    0,
                    0.25,
                    palette,
                    &app.profile.settings.cyber_fx,
                );
            });
        });
    });
}

fn display_glyph(ch: char) -> String {
    if ch == ' ' {
        "SPACE".to_string()
    } else {
        format!("'{}'", ch)
    }
}

fn format_duration(ms: u64) -> String {
    let total_sec = ms / 1000;
    let h = total_sec / 3600;
    let m = (total_sec % 3600) / 60;
    let s = total_sec % 60;
    if h > 0 {
        format!("{h}h {m:02}m")
    } else {
        format!("{m}m {s:02}s")
    }
}
