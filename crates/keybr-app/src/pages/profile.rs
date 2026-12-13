//! Profile & Actionable Coaching Dashboard:
//! - Centered `SHELL_MAX_W` scroll shell with borderless KPI telemetry bar
//! - Actionable COACH BRIEF (top bottleneck keys, slowest motor-chunk bigrams, speed-vs-accuracy diagnosis,
//!   blocking-keys unlock forecast, and 1-click "Practice weak keys" launching directly into Practice!)
//! - Borderless Speed/Accuracy Chart, Per-Key Speed & Polynomial Regression Inspector
//! - Equalized Latency Histogram + Goal-Aware Daily Calendar + Confusion Matrix + Unboxed 3D Confidence Heatmap

use egui::RichText;
use keybr_engine::lesson::{LearningRate, LessonType, Target};
use keybr_engine::result::{
    AccuracyStreaks, SummaryStats, build_confusion_list, build_daily_buckets_local,
    speed_cpm_to_time_ms,
};

use crate::app::KeybrApp;
use crate::charts::{
    paint_accuracy_histogram, paint_daily_calendar, paint_key_speed_bars, paint_latency_histogram,
    paint_learning_rate_chart, paint_progress_chart, paint_speed_histogram,
};
use crate::pages::practice::{telemetry_divider, telemetry_readout};
use crate::theme::{
    CyberPalette, SHELL_MAX_W, card_frame, centered_scroll_page, paint_identicon, responsive_bar,
};

pub fn show(app: &mut KeybrApp, ui: &mut egui::Ui, palette: CyberPalette) {
    let layout_results = app.profile.results_for_layout(app.profile.settings.lesson.layout);
    let day = |ms: i64| (ms + app.tz_offset_ms).div_euclid(86_400_000);
    let today = day(app.now_unix_ms());
    let summary = SummaryStats::from_results(&layout_results);
    let daily = SummaryStats::from_results(layout_results.iter().filter(|r| day(r.timestamp_ms) == today));
    let unit = app.profile.settings.speed_unit;
    let eff_target_wpm = app.effective_target_wpm();
    let mastery_wpm = app.profile.settings.lesson.mastery_wpm();
    let target = Target::from_wpm(mastery_wpm);
    let target_ms = speed_cpm_to_time_ms(eff_target_wpm * 5.0);
    let habit = app.profile.habit_summary(app.now_unix_ms(), app.tz_offset_ms);
    let streaks = AccuracyStreaks::from_results(&layout_results);
    let mut launch_drill: Option<Vec<char>> = None;
    let mut delete_ts: Option<i64> = None;
    let mut undo_delete = false;

    centered_scroll_page(ui, app.page, SHELL_MAX_W, |ui| {
        // 1. Summary Telemetry Header (identicon + borderless readouts matching Practice!)
        card_frame(ui, palette.hud_frame(), |ui| {
            responsive_bar(
                ui,
                740.0,
                |ui| {
                    paint_identicon(ui, &app.profile.settings.player_name, 26.0, palette, 1.0);
                    ui.label(
                        RichText::new(format!(
                            "{} · {}",
                            app.profile.settings.player_name,
                            app.profile.settings.lesson.layout.name().to_uppercase()
                        ))
                        .font(crate::theme::ui_semibold(14.0))
                        .color(palette.text_primary),
                    );
                },
                |ui, _| {
                    ui.label(
                        RichText::new(format!(
                            "Active {}/7 days · Goal days {} · {}-day streak",
                            habit.days_active_last_7,
                            habit.goal_days_last_7,
                            habit.cadence_streak_days
                        ))
                        .size(12.0)
                        .color(palette.text_secondary),
                    );
                },
            );
            ui.add_space(10.0);
            let day_label = if cfg!(target_arch = "wasm32") { "Today" } else { "Today UTC" };
            for (label, stats) in [("All time", &summary), (day_label, &daily)] {
                ui.horizontal_wrapped(|ui| {
                    ui.add_sized([66.0, 32.0], egui::Label::new(RichText::new(label).strong().color(palette.text_primary)));
                    if stats.count == 0 {
                        ui.label(RichText::new("No completed lessons on this layout.").color(palette.text_secondary));
                        return;
                    }
                    let metric = |ui: &mut egui::Ui, name: &str, value: String| {
                        telemetry_divider(ui, palette);
                        telemetry_readout(ui, name, &value, palette.text_primary, palette.text_muted);
                    };
                    metric(ui, "Lessons", stats.count.to_string());
                    metric(ui, "Time", format_duration(stats.total_time_ms));
                    metric(ui, &format!("Best {}", unit.label()), format!("{:.1}", unit.format(stats.speed_cpm.max)));
                    metric(ui, &format!("Avg {}", unit.label()), format!("{:.1}", unit.format(stats.speed_cpm.avg)));
                    metric(ui, "Best accuracy", format!("{:.1}%", stats.accuracy.max * 100.0));
                    metric(ui, "Avg accuracy", format!("{:.1}%", stats.accuracy.avg * 100.0));
                });
            }
            ui.label(RichText::new(format!("{} of {} keys mastered",
                app.lesson_keys.mastered_count(app.profile.settings.lesson.recover_keys),
                app.lesson_keys.keys.len())).size(12.0).color(palette.accent_primary));
        });

        ui.add_space(12.0);

        // 2. Actionable COACH BRIEF Card (weakest keys, slowest bigrams, diagnosis, 1-click drill!)
        let mut bottlenecks: Vec<_> = app
            .lesson_keys
            .included()
            .into_iter()
            .filter(|k| k.samples_count > 0)
            .collect();
        bottlenecks.sort_by(|a, b| {
            let sa = a.confidence.unwrap_or(0.0) * a.recent_accuracy;
            let sb = b.confidence.unwrap_or(0.0) * b.recent_accuracy;
            sa.partial_cmp(&sb).unwrap_or(std::cmp::Ordering::Equal)
        });
        let top_weak_keys: Vec<char> = bottlenecks.iter().take(3).map(|k| k.letter.ch).collect();
        let slow_bigrams = app.bigram_stats.slowest_bigrams(target_ms, 4);
        let repeat_risk = bottlenecks.iter().filter_map(|k| {
            let history = &app.key_stats.get(k.letter.code_point)?.samples;
            let (risk, misses, count) = miss_forecast(history.iter().rev().map(|s| s.miss_count > 0))?;
            Some((risk, misses, count, k.letter.ch))
        }).max_by(|a, b| a.0.total_cmp(&b.0));
        let lesson = &app.profile.settings.lesson;
        let blockers = app.lesson_keys.keys.iter()
            .filter(|k| k.is_included && !k.is_ready(lesson.recover_keys));
        let recent_10 = &layout_results[layout_results.len().saturating_sub(10)..];
        let coach_diagnosis = if recent_10.is_empty() {
            "Finish a few Guided lessons to see which keys need practice."
        } else {
            let avg_acc = recent_10.iter().map(|r| r.accuracy).sum::<f64>() / (recent_10.len() as f64);
            if avg_acc < 0.93 {
                "Recent accuracy is below 93%. Slow down and aim for clean keystrokes."
            } else if avg_acc >= 0.985 {
                "Accuracy is above 98%. Try increasing speed on your slowest letter pairs."
            } else {
                "Keep a steady rhythm and practice the letter pairs below."
            }
        };

        card_frame(ui, palette.hud_frame(), |ui| {
            responsive_bar(
                ui,
                680.0,
                |ui| {
                    ui.label(
                        RichText::new("What to practice").font(crate::theme::ui_semibold(14.0)).color(palette.text_primary),
                    );
                },
                |ui, _| {
                    if !top_weak_keys.is_empty()
                        && ui
                            .button(
                                RichText::new("Practice weak keys")
                                    .monospace()
                                    .strong()
                                    .size(11.0)
                                    .color(palette.accent_primary),
                            )
                            .clicked()
                    {
                        launch_drill = Some(top_weak_keys.clone());
                    }
                    if !slow_bigrams.is_empty()
                        && ui
                            .button(
                                RichText::new("Practice slow pairs").size(12.0)
                                    .color(palette.accent_secondary),
                            )
                            .clicked()
                    {
                        let mut chars = Vec::new();
                        for &(a, b, _, _) in slow_bigrams.iter().take(2) {
                            if !chars.contains(&a) {
                                chars.push(a);
                            }
                            if !chars.contains(&b) {
                                chars.push(b);
                            }
                        }
                        launch_drill = Some(chars);
                    }
                },
            );
            ui.add_space(6.0);
            ui.label(RichText::new(coach_diagnosis).size(12.5).color(palette.text_primary));
            if let Some((risk, misses, count, ch)) = repeat_risk {
                ui.horizontal_wrapped(|ui| {
                    ui.label(format!("You missed {ch} in {misses} of its last {count} lessons."));
                    if ui.button(format!("Practice {ch}")).on_hover_text(format!(
                        "Estimated chance of another miss in a lesson containing {ch} is {:.0}%. Based on your recent history.",
                        risk * 100.0
                    )).clicked() {
                        launch_drill = Some(vec![ch]);
                    }
                });
            }
            ui.add_space(6.0);
            if lesson.lesson_type == LessonType::Guided && app.lesson_keys.unlocked_count() < app.lesson_keys.keys.len() {
                for key in blockers {
                    let conf = key.mastery_confidence(lesson.recover_keys);
                    let mut needs = Vec::new();
                    if conf < 1.0 && key.samples_count > 0 {
                        let speed = if lesson.recover_keys { "speed" } else { "best" };
                        needs.push(format!("{speed} {:.1} / {mastery_wpm:.0} wpm", conf * mastery_wpm));
                    }
                    if key.recent_accuracy < 0.92 {
                        needs.push(format!("accuracy {:.1}% / 92%", key.recent_accuracy * 100.0));
                    }
                    if key.total_hits < 20 || key.samples_count < 3 {
                        needs.push(format!("{} / 20 hits · {} / 3 lessons", key.total_hits.min(20), key.samples_count.min(3)));
                    }
                    ui.label(RichText::new(format!("{}   {}", key.letter.ch.to_ascii_uppercase(), needs.join("   ·   ")))
                        .size(12.5).color(palette.warning));
                }
            }
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 16.0;
                let bg_txt = if slow_bigrams.is_empty() {
                    "Slow pairs: —".to_string()
                } else {
                    let parts: Vec<String> = slow_bigrams
                        .iter()
                        .take(3)
                        .map(|&(a, b, ms, _)| {
                            format!("{}{} ({:.0}ms)", a.to_ascii_uppercase(), b.to_ascii_uppercase(), ms)
                        })
                        .collect();
                    format!("Slow pairs: {}", parts.join("  "))
                };
                ui.label(RichText::new(bg_txt).size(12.0).color(palette.text_secondary));

                ui.label(
                    RichText::new(format!(
                        "Best streaks · 95%+ {} · 98%+ {} · Perfect lessons {} (streak {})",
                        streaks.best_95,
                        streaks.best_98,
                        streaks.total_perfect_100,
                        streaks.best_100
                    ))
                    .size(12.0)
                    .color(palette.text_secondary),
                );
            });
        });

        ui.add_space(12.0);

        card_frame(ui, palette.hud_frame(), |ui| {
            crate::charts::key_frequency(ui, &app.layout, &layout_results, palette);
        });
        ui.add_space(12.0);

        // 3. Speed & Accuracy Timeline Chart (borderless inside Tier 1 Card)
        card_frame(ui, palette.hud_frame(), |ui| {
            paint_progress_chart(ui, &layout_results, eff_target_wpm, palette, 210.0);
        });

        ui.add_space(12.0);

        // 4. Per-Key Speed Bars + Click-to-Inspect Polynomial Learning Rate
        card_frame(ui, palette.hud_frame(), |ui| {
            if let Some(cp) = paint_key_speed_bars(
                ui,
                &app.lesson_keys,
                mastery_wpm,
                app.profile_selected_cp,
                palette,
                185.0,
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
                    ui.add_space(10.0);
                    ui.separator();
                    ui.add_space(6.0);
                    paint_learning_rate_chart(
                        ui,
                        ks.letter.ch,
                        lr.as_ref(),
                        mastery_wpm,
                        palette,
                        155.0,
                    );
                }
            }
        });

        ui.add_space(12.0);

        // 5. Equalized Latency Histogram + Goal-Aware Daily Activity Calendar (`185px` matched height!)
        ui.columns(2, |cols| {
            card_frame(&mut cols[0], palette.hud_frame(), |ui| {
                paint_latency_histogram(ui, &layout_results, palette, 185.0);
            });

            card_frame(&mut cols[1], palette.hud_frame(), |ui| {
                let buckets = build_daily_buckets_local(&app.profile.results, app.tz_offset_ms);
                paint_daily_calendar(
                    ui,
                    &buckets,
                    app.profile.settings.lesson.daily_goal_minutes,
                    app.now_unix_ms(),
                    app.tz_offset_ms,
                    palette,
                    185.0,
                );
            });
        });

        ui.add_space(12.0);

        // 6. Equalized Confusion Matrix + Unboxed 3D Keyboard Confidence Heatmap (FIXED: always shows heat!)
        ui.columns(2, |cols| {
            card_frame(&mut cols[0], palette.hud_frame(), |ui| {
                ui.set_min_height(248.0);
                ui.label(
                    RichText::new("Common mistakes").size(12.0)
                        .color(palette.accent_tertiary),
                );
                ui.add_space(8.0);
                let confusions = build_confusion_list(&layout_results);
                if confusions.is_empty() {
                    ui.label(
                        RichText::new("No recorded typos yet on this layout.")
                            .monospace()
                            .size(11.5)
                            .color(palette.text_secondary),
                    );
                } else {
                    egui::Grid::new("confusion_grid")
                        .striped(true)
                        .min_col_width(110.0)
                        .show(ui, |ui| {
                            ui.label(RichText::new("Expected").monospace().size(10.5).color(palette.text_muted));
                            ui.label(RichText::new("Typed").monospace().size(10.5).color(palette.text_muted));
                            ui.label(RichText::new("Count").monospace().size(10.5).color(palette.text_muted));
                            ui.end_row();
                            for &(exp, act, cnt) in confusions.iter().take(10) {
                                ui.label(RichText::new(display_glyph(exp)).monospace().color(palette.accent_primary));
                                ui.label(RichText::new(display_glyph(act)).monospace().color(palette.danger));
                                ui.label(RichText::new(format!("{cnt}")).monospace());
                                ui.end_row();
                            }
                        });
                }
            });

            // Unboxed floating 3D Confidence Heatmap (always turns `show_heatmap_on_deck = true`!)
            cols[1].vertical(|ui| {
                ui.label(
                    RichText::new("3D KEYBOARD CONFIDENCE HEATMAP")
                        .monospace()
                        .size(11.5)
                        .color(palette.accent_secondary),
                );
                let mut heat_fx = app.profile.settings.cyber_fx.clone();
                heat_fx.show_heatmap_on_deck = true;
                heat_fx.adaptive_scaffolding = false;
                app.keyboard_3d.show(
                    ui,
                    250.0,
                    &app.layout,
                    Some(&app.lesson_keys),
                    None,
                    None,
                    0,
                    0.25,
                    palette,
                    &heat_fx,
                );
            });
        });

        ui.add_space(12.0);

        // 7. Speed & Accuracy Distribution Histograms (`keybr-chart` parity)
        ui.columns(2, |cols| {
            card_frame(&mut cols[0], palette.hud_frame(), |ui| {
                paint_speed_histogram(ui, &layout_results, palette, 165.0);
            });
            card_frame(&mut cols[1], palette.hud_frame(), |ui| {
                paint_accuracy_histogram(ui, &layout_results, palette, 165.0);
            });
        });

        ui.add_space(12.0);

        // 8. Recent Session History Inspector with Per-Row Outlier Deletion
        card_frame(ui, palette.hud_frame(), |ui| {
            responsive_bar(
                ui,
                760.0,
                |ui| {
                    ui.label(
                        RichText::new(format!(
                            "Session history · {} lessons on {}",
                            layout_results.len(),
                            app.profile.settings.lesson.layout.name().to_uppercase()
                        ))
                        .monospace()
                        .strong()
                        .size(12.0)
                        .color(palette.accent_primary),
                    );
                },
                |ui, _| {
                    ui.label(
                        RichText::new("Delete a session to exclude it from your stats").size(12.0)
                            .color(palette.text_muted),
                    );
                },
            );
            ui.add_space(8.0);
            if let Some((_, ref removed, ttl)) = app.last_deleted_result {
                ui.horizontal_wrapped(|ui| {
                    ui.label(
                        RichText::new(format!(
                            "Removed {:.1} WPM session ({:.0}s to undo)",
                            removed.wpm(),
                            ttl.ceil()
                        ))
                        .monospace()
                        .size(11.0)
                        .color(palette.warning),
                    );
                    if ui
                        .button(
                            RichText::new("Undo").size(12.0)
                                .color(palette.accent_primary),
                        )
                        .clicked()
                    {
                        undo_delete = true;
                    }
                });
                ui.add_space(6.0);
            }
            if layout_results.is_empty() {
                ui.label(
                    RichText::new("No recorded sessions yet on this layout.")
                        .monospace()
                        .size(11.5)
                        .color(palette.text_secondary),
                );
            } else {
                let today_day = (app.now_unix_ms() + app.tz_offset_ms).div_euclid(86_400_000);
                let col_w = ((ui.available_width() - 84.0) / 7.0).max(60.0);
                egui::Grid::new("profile_history_grid")
                    .striped(true)
                    .min_col_width(col_w)
                    .show(ui, |ui| {
                        for hdr in ["#", "Mode", "WPM", "Accuracy", "Errors", "Time", "Action"] {
                            ui.label(RichText::new(hdr).monospace().size(10.5).color(palette.text_muted));
                        }
                        ui.end_row();
                        let total = layout_results.len();
                        for (offset, r) in layout_results.iter().rev().take(25).enumerate() {
                            let num = total - offset;
                            let day = (r.timestamp_ms + app.tz_offset_ms).div_euclid(86_400_000);
                            let ago = (today_day - day).max(0);
                            let when = if ago == 0 {
                                format!("#{num} (today)")
                            } else {
                                format!("#{num} (-{ago}d)")
                            };
                            ui.label(RichText::new(when).monospace().size(11.0).color(palette.text_secondary));
                            ui.label(RichText::new(r.text_kind.label()).monospace().size(11.0).color(palette.accent_secondary));
                            ui.label(RichText::new(format!("{:.1}", r.wpm())).monospace().strong().size(11.0).color(palette.text_primary));
                            ui.label(
                                RichText::new(format!("{:.1}%", r.accuracy * 100.0))
                                    .monospace()
                                    .size(11.0)
                                    .color(if r.accuracy >= 0.94 { palette.success } else { palette.warning }),
                            );
                            ui.label(RichText::new(format!("{}", r.errors)).monospace().size(11.0));
                            ui.label(RichText::new(format!("{:.1}s", (r.time_ms as f64) / 1000.0)).monospace().size(11.0).color(palette.text_muted));
                            if ui
                                .button(RichText::new("Delete").size(12.0).color(palette.danger))
                                .clicked()
                            {
                                delete_ts = Some(r.timestamp_ms);
                            }
                            ui.end_row();
                        }
                    });
            }
        });
    });

    if undo_delete {
        if let Some((idx, removed, _)) = app.last_deleted_result.take() {
            app.profile.restore_deleted_result(idx, removed);
            app.recompute_curriculum();
        }
    }
    if let Some(ts) = delete_ts {
        if let Some((idx, removed)) = app.profile.take_result_by_timestamp(ts) {
            app.last_deleted_result = Some((idx, removed, 6.0));
            app.recompute_curriculum();
        }
    }
    if let Some(chars) = launch_drill {
        app.launch_targeted_drill(chars);
    }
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

// Beta(1, 1) prior for a miss in a lesson containing this key. Count lessons
// rather than individual keystrokes so a single bad burst cannot dominate.
fn miss_forecast(history: impl Iterator<Item = bool>) -> Option<(f64, usize, usize)> {
    let (mut misses, mut count) = (0, 0);
    for missed in history.take(10) {
        count += 1;
        misses += usize::from(missed);
    }
    (count >= 4 && misses >= 2).then_some(((misses + 1) as f64 / (count + 2) as f64, misses, count))
}

#[test]
fn miss_forecast_needs_repeat_evidence_and_forgets_old_errors() {
    assert_eq!(miss_forecast([true; 3].into_iter()), None);
    assert_eq!(miss_forecast([true, false, false, true].into_iter()), Some((0.5, 2, 4)));
    assert_eq!(miss_forecast([false; 10].into_iter().chain([true; 4])), None);
}
