//! Main Practice Cockpit — Neuroscience-Tuned Precision Hardware Instrument:
//! - Single shared centered vertical axis (`SHELL_MAX_W = 1040px`, `RIBBON_MAX_W = 880px`)
//! - 3-line rolling Typing Ribbon with smooth-glide caret, clean word envelopes, and zero-shift mistyped ghost chip
//! - Atlas-safe cached `Vec<LayoutJob>` (`epaint` `ViewportGalleyCache` => <20µs CPU!)
//! - Active-typing "Flight Focus" peripheral dimming + non-blocking post-lesson delta & 10s Bönstrup micro-rest
//! - Uniform 4×2 3D Hardware Deck Armory + Live Per-Zone Colorway Studio
//! - Unboxed GGX PBR 3D Cyberdeck with split finger arcs & confidence-adaptive scaffolding

use egui::text::{LayoutJob, TextFormat};
use egui::{Align2, Color32, FontId, Pos2, Rect, RichText, Sense, Shape, Stroke, Vec2};
use keybr_engine::corpus::{CodeLanguage, LanguageId, public_domain_books};
use keybr_engine::keyboard::LayoutId;
use keybr_engine::lesson::{LearningRate, LessonType, Target};
use keybr_engine::settings::{
    CameraPreset, CyberFxSettings, DeckColors, DeckModelId, SoundProfile, ThemeId,
};
use keybr_engine::text_input::{CharState, DisplayChar, TextInput};

use crate::app::KeybrApp;
use crate::theme::{
    CyberPalette, RIBBON_MAX_W, SHELL_MAX_W, card_frame, centered_column, responsive_bar,
    responsive_bar_with, scale_alpha, with_alpha,
};

/// Cached `LayoutJob` lines rebuilt ONLY on keystrokes/resize/height/theme change; passed to
/// `painter.layout_job()` which hits `epaint`'s built-in atlas-safe `ViewportGalleyCache` in O(1).
#[derive(Default)]
pub struct RibbonRenderCache {
    key_pos: usize,
    key_strokes: usize,
    key_len: usize,
    width_bucket: u32,
    height_bucket: u32,
    theme_id: Option<ThemeId>,
    font_size: f32,
    char_w: f32,
    line_h: f32,
    max_cols: usize,
    cursor_row_col: Option<(usize, usize)>,
    visible_jobs: Vec<LayoutJob>,
    smooth_caret: Option<Pos2>,
    last_clock: f32,
}

pub fn show(app: &mut KeybrApp, ui: &mut egui::Ui, palette: CyberPalette) {
    let now_ms = app.monotonic_ms();
    let now_unix = app.now_unix_ms();
    let live_wpm = app.practice_input.live_wpm(now_ms);
    let live_acc = app.practice_input.live_accuracy() * 100.0;
    let unit = app.profile.settings.speed_unit;
    let focus_alpha = 1.0 - 0.62 * app.focus_dim;
    let eff_target = app.effective_target_wpm();

    // During Flight Focus, calm 120Hz speed jitter by rounding to whole units
    let raw_speed = unit.format(if live_wpm > 0.0 {
        live_wpm * 5.0
    } else {
        app.last_lesson_speed_cpm
    });
    let speed_str = if app.focus_dim > 0.45 && live_wpm > 0.0 {
        format!("{raw_speed:02.0}")
    } else {
        format!("{raw_speed:04.1}")
    };

    let habit = app.profile.habit_summary(now_unix, app.tz_offset_ms);
    let daily_str = format_daily_progress(
        habit.today_ms,
        app.profile.settings.lesson.daily_goal_minutes,
        habit.cadence_streak_days,
    );
    let streak_col = combo_tier_color(app.session_streak, palette);

    centered_column(ui, SHELL_MAX_W, |ui| {
        // Balanced vertical optical centering when drawers are closed
        if !app.show_deck_armory && !app.show_lesson_settings {
            let surplus = (ui.available_height() - 690.0).max(0.0);
            let top_pad = (surplus * 0.22).clamp(2.0, 36.0);
            ui.add_space(top_pad);
        }

        // 1. Compact Centered Telemetry + Controls Bar (Tier 1 Card — stacks cleanly below 940px)
        card_frame(ui, palette.hud_frame(), |ui| {
            let show_osc = ui.available_width() >= 480.0;
            responsive_bar_with(
                ui,
                app,
                940.0,
                |app, ui| {
                    telemetry_readout(
                        ui,
                        unit.label(),
                        &speed_str,
                        scale_alpha(palette.text_primary, focus_alpha),
                        scale_alpha(palette.text_muted, focus_alpha),
                    );
                    telemetry_divider(ui, palette);
                    telemetry_readout(
                        ui,
                        "ACCURACY",
                        &format!("{live_acc:04.1}%"),
                        scale_alpha(
                            if live_acc >= 96.0 {
                                palette.success
                            } else if live_acc >= 90.0 {
                                palette.warning
                            } else {
                                palette.danger
                            },
                            focus_alpha,
                        ),
                        scale_alpha(palette.text_muted, focus_alpha),
                    );
                    telemetry_divider(ui, palette);
                    telemetry_readout(
                        ui,
                        "STREAK",
                        &format!("{:02}", app.session_streak),
                        scale_alpha(streak_col, (focus_alpha + 0.25).min(1.0)),
                        scale_alpha(palette.text_muted, focus_alpha),
                    );
                    telemetry_divider(ui, palette);
                    telemetry_readout(
                        ui,
                        "DAILY",
                        &daily_str,
                        scale_alpha(
                            if habit.today_ratio >= 1.0 {
                                palette.success
                            } else {
                                palette.accent_secondary
                            },
                            focus_alpha,
                        ),
                        scale_alpha(palette.text_muted, focus_alpha),
                    );
                    if show_osc {
                        telemetry_divider(ui, palette);
                        paint_cadence_oscilloscope(
                            ui,
                            &app.practice_input,
                            eff_target,
                            palette,
                            116.0,
                            28.0,
                            focus_alpha,
                        );
                    }
                },
                |app, ui, is_rtl| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    let draw_config = |app: &mut KeybrApp, ui: &mut egui::Ui| {
                        if ui
                            .selectable_label(
                                app.show_lesson_settings,
                                RichText::new("CONFIG")
                                    .monospace()
                                    .size(11.0)
                                    .color(scale_alpha(palette.text_secondary, focus_alpha)),
                            )
                            .clicked()
                        {
                            app.show_lesson_settings = !app.show_lesson_settings;
                            if app.show_lesson_settings {
                                app.show_deck_armory = false;
                            }
                        }
                    };
                    let draw_reset = |app: &mut KeybrApp, ui: &mut egui::Ui| {
                        if ui
                            .button(
                                RichText::new("RESET")
                                    .monospace()
                                    .size(11.0)
                                    .color(scale_alpha(palette.text_secondary, focus_alpha)),
                            )
                            .on_hover_text("Generate fresh burst [Tab]")
                            .clicked()
                        {
                            app.rest_remaining_sec = 0.0;
                            app.rest_guard_sec = 0.0;
                            app.regenerate_practice_lesson();
                        }
                    };
                    let draw_deck = |app: &mut KeybrApp, ui: &mut egui::Ui| {
                        let deck_lbl =
                            format!("DECK: {}", app.profile.settings.cyber_fx.deck_model.label());
                        if ui
                            .selectable_label(
                                app.show_deck_armory,
                                RichText::new(deck_lbl)
                                    .monospace()
                                    .size(11.0)
                                    .color(scale_alpha(palette.accent_primary, focus_alpha)),
                            )
                            .clicked()
                        {
                            app.show_deck_armory = !app.show_deck_armory;
                            if app.show_deck_armory {
                                app.show_lesson_settings = false;
                            }
                        }
                    };
                    let draw_view = |app: &mut KeybrApp, ui: &mut egui::Ui| {
                        let cam_lbl = format!(
                            "VIEW: {}",
                            app.profile.settings.cyber_fx.camera_preset.label()
                        );
                        if ui
                            .button(
                                RichText::new(cam_lbl)
                                    .monospace()
                                    .size(11.0)
                                    .color(scale_alpha(palette.text_secondary, focus_alpha)),
                            )
                            .clicked()
                        {
                            let all = CameraPreset::ALL;
                            let idx = all
                                .iter()
                                .position(|&p| p == app.profile.settings.cyber_fx.camera_preset)
                                .unwrap_or(0);
                            app.profile.settings.cyber_fx.camera_preset =
                                all[(idx + 1) % all.len()];
                        }
                    };

                    if is_rtl {
                        draw_config(app, ui);
                        draw_reset(app, ui);
                        draw_deck(app, ui);
                        draw_view(app, ui);
                    } else {
                        draw_view(app, ui);
                        draw_deck(app, ui);
                        draw_reset(app, ui);
                        draw_config(app, ui);
                    }
                },
            );
        });

        ui.add_space(10.0);

        // 2. Centered Borderless Letter Mastery Strip (aligned dead-center on SHELL_MAX_W)
        let mut clicked_letter: Option<u32> = None;
        let focused_label = app
            .lesson_keys
            .focused()
            .map(|k| format!("FOCUS [{}]", k.letter.ch.to_ascii_uppercase()))
            .unwrap_or_else(|| "ALL MASTERED".to_string());
        let auto_tag = if app.profile.settings.lesson.auto_target { "AUTO " } else { "" };

        ui.vertical_centered(|ui| {
            ui.horizontal(|ui| {
                let header_txt = format!(
                    "ACTIVE {:02}/{:02} · {} · {}TARGET {:.0} WPM",
                    app.lesson_keys.unlocked_count(),
                    app.lesson_keys.keys.len(),
                    focused_label,
                    auto_tag,
                    eff_target
                );
                let est_w = (header_txt.len() as f32) * 6.5
                    + if app.active_drill_chars.is_empty() { 0.0 } else { 180.0 };
                let pad = ((ui.available_width() - est_w) * 0.5).max(0.0);
                ui.add_space(pad);
                ui.label(
                    RichText::new(header_txt)
                        .monospace()
                        .size(10.5)
                        .color(scale_alpha(palette.text_secondary, focus_alpha)),
                );
                if !app.active_drill_chars.is_empty() {
                    let drill_s: String = app
                        .active_drill_chars
                        .iter()
                        .map(|c| c.to_ascii_uppercase())
                        .collect();
                    ui.label(
                        RichText::new(format!(" · DRILL [{drill_s}]"))
                            .monospace()
                            .strong()
                            .size(10.5)
                            .color(palette.accent_primary),
                    );
                    if ui
                        .button(RichText::new("CLEAR").monospace().size(9.5))
                        .clicked()
                    {
                        app.active_drill_chars.clear();
                        app.regenerate_practice_lesson();
                    }
                }
            });
        });

        ui.add_space(4.0);

        // Responsive centered letter mastery strip: scales smoothly onto 1 row down to ~570px,
        // or splits evenly into 2 centered rows (e.g., 13 + 13) so there are never ragged orphan tiles!
        let key_count = app.lesson_keys.keys.len();
        let avail_w = ui.available_width();
        let single_row_min_w = (key_count as f32) * 19.5 + (key_count.saturating_sub(1) as f32) * 2.5;
        let two_rows = key_count > 14 && avail_w < single_row_min_w;
        let per_row = if two_rows { key_count.div_ceil(2) } else { key_count.max(1) };
        let tile_gap = if !two_rows && avail_w < 790.0 { 2.5f32 } else { 4.0f32 };
        let tile_sz = ((avail_w - (per_row.saturating_sub(1) as f32) * tile_gap) / (per_row as f32))
            .clamp(19.0, 26.0);
        let tile_font = if tile_sz < 23.0 { 10.5 } else { 12.0 };

        for row_slice in app.lesson_keys.keys.chunks(per_row) {
            let n = row_slice.len();
            let row_w = (n as f32) * tile_sz + (n.saturating_sub(1) as f32) * tile_gap;
            let side_pad = ((avail_w - row_w) * 0.5).max(0.0);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing = Vec2::new(tile_gap, 4.0);
                if side_pad > 0.0 {
                    ui.add_space(side_pad);
                }
                for lk in row_slice {
                    let is_inspected = app.inspected_key_cp == Some(lk.letter.code_point);
                    let col = palette.confidence_color(lk.confidence, lk.is_included);
                    let (tile_rect, resp) =
                        ui.allocate_exact_size(Vec2::new(tile_sz, tile_sz), Sense::click());
                    let p = ui.painter_at(tile_rect);

                    let bg = if lk.is_focused {
                        scale_alpha(with_alpha(palette.accent_primary, 40), focus_alpha)
                    } else if lk.is_included {
                        scale_alpha(with_alpha(col, 24), focus_alpha)
                    } else {
                        scale_alpha(with_alpha(palette.bg_void, 175), focus_alpha)
                    };
                    let border = if is_inspected || lk.is_focused {
                        scale_alpha(palette.accent_primary, focus_alpha)
                    } else if lk.is_included {
                        scale_alpha(with_alpha(col, 130), focus_alpha)
                    } else {
                        scale_alpha(palette.border_subtle(), focus_alpha)
                    };
                    p.rect_filled(tile_rect, 3.0, bg);
                    p.rect_stroke(tile_rect, 3.0, Stroke::new(1.0, border), egui::StrokeKind::Inside);

                    // Precision 2px bottom mastery bar
                    if lk.is_included {
                        let frac = lk.confidence.unwrap_or(0.0).clamp(0.0, 1.0) as f32;
                        let bar_w = (tile_rect.width() - 4.0) * frac;
                        if bar_w > 0.5 {
                            p.rect_filled(
                                Rect::from_min_size(
                                    Pos2::new(tile_rect.left() + 2.0, tile_rect.bottom() - 3.5),
                                    Vec2::new(bar_w, 2.0),
                                ),
                                1.0,
                                scale_alpha(col, focus_alpha),
                            );
                        }
                    }

                    let text_col = if lk.is_focused {
                        palette.accent_primary
                    } else if lk.is_included {
                        palette.text_primary
                    } else {
                        palette.text_muted
                    };
                    p.text(
                        Pos2::new(tile_rect.center().x, tile_rect.center().y - 1.0),
                        Align2::CENTER_CENTER,
                        lk.letter.ch.to_ascii_uppercase().to_string(),
                        FontId::monospace(tile_font),
                        scale_alpha(text_col, focus_alpha),
                    );

                    let tip = if lk.is_included {
                        let wpm_s = lk
                            .current_wpm()
                            .map(|w| format!("{w:.1} WPM"))
                            .unwrap_or_else(|| "calibrating".into());
                        let conf_s = lk
                            .confidence
                            .map(|c| format!("{:.0}%", (c * 100.0).min(150.0)))
                            .unwrap_or_else(|| "0%".into());
                        format!(
                            "[{}] · {wpm_s} · confidence {conf_s} · acc {:.0}% · click to inspect",
                            lk.letter.ch.to_ascii_uppercase(),
                            lk.recent_accuracy * 100.0
                        )
                    } else {
                        format!(
                            "[{}] · locked (master active keys cleanly to unlock)",
                            lk.letter.ch.to_ascii_uppercase()
                        )
                    };
                    let resp = resp.on_hover_text(tip);
                    if resp.clicked() {
                        clicked_letter = Some(lk.letter.code_point);
                    }
                }
            });
            if two_rows {
                ui.add_space(3.0);
            }
        }

        if let Some(cp) = clicked_letter {
            app.inspected_key_cp = if app.inspected_key_cp == Some(cp) { None } else { Some(cp) };
        }

        // Click-to-inspect key detail strip (centered)
        if let Some(cp) = app.inspected_key_cp {
            if let Some(ks) = app.key_stats.get(cp) {
                let target = Target::from_wpm(eff_target);
                let lr = LearningRate::compute(&ks.samples, target);
                let wpm_str = ks
                    .current_wpm()
                    .map(|w| format!("{w:.1} WPM"))
                    .unwrap_or_else(|| "calibrating".into());
                let forecast = lr
                    .as_ref()
                    .and_then(|l| l.remaining_lessons)
                    .map(|n| format!("~{n} bursts to target"))
                    .unwrap_or_else(|| "keep typing for forecast".into());
                ui.add_space(4.0);
                ui.vertical_centered(|ui| {
                    ui.label(
                        RichText::new(format!(
                            "KEY [{}] · {wpm_str} · {:.1}% recent acc · {} hits · {forecast}",
                            ks.letter.ch.to_ascii_uppercase(),
                            ks.recent_accuracy * 100.0,
                            ks.total_hits
                        ))
                        .monospace()
                        .size(11.0)
                        .color(palette.accent_secondary),
                    );
                });
            }
        }

        // First-60-seconds calm orientation hint (auto-dismisses after 3 completed bursts)
        if app.profile.results.len() < 3 && app.last_lesson_summary.is_none() && app.focus_dim < 0.3 {
            ui.add_space(4.0);
            ui.vertical_centered(|ui| {
                ui.label(
                    RichText::new(
                        "Start typing to calibrate · 6 active keys unlock the next letter once you reach target WPM cleanly (>=94% acc)",
                    )
                    .monospace()
                    .size(10.5)
                    .color(palette.text_muted),
                );
            });
        }

        // Optional Mutually Exclusive Drawers (Deck Armory OR Lesson Config)
        if app.show_deck_armory {
            ui.add_space(8.0);
            show_deck_armory_panel(app, ui, palette);
        } else if app.show_lesson_settings {
            ui.add_space(8.0);
            show_lesson_settings_panel(app, ui, palette);
        }

        // Post-Lesson Positive Delta Strip + Optional Bönstrup 10s Micro-Consolidation Rest Gate
        if app.rest_remaining_sec > 0.0 || (app.last_lesson_summary.is_some() && app.focus_dim < 0.45) {
            ui.add_space(8.0);
            centered_column(ui, RIBBON_MAX_W, |ui| {
                show_post_lesson_strip(app, ui, palette);
            });
        }

        ui.add_space(12.0);

        // 3. Hero #1: Centered Elevated 3-Line Typing Viewport (`RIBBON_MAX_W = 880px`)
        let ribbon_h = if app.show_deck_armory || app.show_lesson_settings {
            116.0
        } else {
            148.0
        };
        centered_column(ui, RIBBON_MAX_W, |ui| {
            let hero_resp = card_frame(ui, palette.hud_frame_accent(), |ui| {
                paint_typing_ribbon_cached(
                    ui,
                    &app.practice_input,
                    &mut app.practice_ribbon_cache,
                    app.clock,
                    app.focus_dim,
                    app.session_streak,
                    palette,
                    ribbon_h,
                );
            });
            // Flush 2px progress hairline along outer Hero frame bottom edge (zero bracket collision!)
            let r = hero_resp.response.rect;
            let prog = app.practice_input.progress_ratio();
            let bar_col = combo_tier_color(app.session_streak, palette);
            ui.painter().line_segment(
                [Pos2::new(r.left() + 2.0, r.bottom() - 1.5), Pos2::new(r.right() - 2.0, r.bottom() - 1.5)],
                Stroke::new(2.0, palette.border_subtle()),
            );
            ui.painter().line_segment(
                [
                    Pos2::new(r.left() + 2.0, r.bottom() - 1.5),
                    Pos2::new(r.left() + 2.0 + (r.width() - 4.0) * prog, r.bottom() - 1.5),
                ],
                Stroke::new(2.0, bar_col),
            );
        });

        ui.add_space(10.0);

        // Optional compact Layer Switcher Strip when a matching multi-layer keymap is active
        if show_keymap_layer_bar(app, ui, palette, focus_alpha) {
            ui.add_space(4.0);
        }

        // 4. Hero #2: Unboxed Centered Real-3D GPU Hardware Keyboard (`SHELL_MAX_W = 1040px`)
        let deck_h = (ui.available_height() - 6.0).clamp(260.0, 440.0);
        let expected = if app.rest_remaining_sec > 0.0 {
            None
        } else {
            app.practice_input.expected_char()
        };
        let hovered_key = app.keyboard_3d.show_with_keymap(
            ui,
            deck_h,
            &app.layout,
            Some(&app.lesson_keys),
            None,
            expected,
            app.session_streak,
            app.wpm_energy,
            palette,
            &app.profile.settings.cyber_fx,
            app.focus_dim,
            app.practice_input.has_error_state(),
            app.profile.active_keymap(),
            app.keymap_layer_override,
        );

        if let Some(h_idx) = hovered_key {
            let km_tip = app.profile.active_keymap().and_then(|km| {
                if km.key_count() != app.keyboard_3d.geometry_slot_count() {
                    return None;
                }
                let pos = app.keyboard_3d.pos_for_key_index(h_idx)?;
                Some(km.describe_slot(pos))
            });
            let alpha_tip = app.layout.keys.get(h_idx).and_then(|k| {
                let ch = app
                    .profile
                    .active_keymap()
                    .and_then(|km| {
                        let pos = app.keyboard_3d.pos_for_key_index(h_idx)?;
                        km.base_layer()?.keys.get(pos)?.output_char()
                    })
                    .or(k.normal)?;
                let lk = app.lesson_keys.find(ch as u32)?;
                let wpm_s = lk
                    .current_wpm()
                    .map(|w| format!("{w:.1} WPM"))
                    .unwrap_or_else(|| "uncalibrated".into());
                let conf_s = lk
                    .confidence
                    .map(|c| format!("{:.0}%", c * 100.0))
                    .unwrap_or_else(|| "—".into());
                Some(format!(
                    "[{}] · {} · {wpm_s} · conf {conf_s}",
                    ch.to_ascii_uppercase(),
                    k.finger.label()
                ))
            });
            if km_tip.is_some() || alpha_tip.is_some() {
                egui::Tooltip::always_open(
                    ui.ctx().clone(),
                    ui.layer_id(),
                    egui::Id::unique("deck3d_key_tip"),
                    egui::PopupAnchor::Pointer,
                )
                .show(|ui| {
                    if let Some(ref line) = alpha_tip {
                        ui.label(RichText::new(line).monospace().size(11.0));
                    }
                    if let Some(ref line) = km_tip {
                        ui.label(
                            RichText::new(line)
                                .monospace()
                                .size(10.5)
                                .color(palette.accent_secondary),
                        );
                    }
                });
            }
        }
    });
}

fn show_post_lesson_strip(app: &mut KeybrApp, ui: &mut egui::Ui, palette: CyberPalette) {
    let resting = app.rest_remaining_sec > 0.0;
    let border = if resting {
        palette.border_focus()
    } else {
        palette.border_default()
    };
    egui::Frame::new()
        .fill(with_alpha(palette.panel_bg, 238))
        .stroke(Stroke::new(1.0, border))
        .corner_radius(4.0)
        .inner_margin(egui::Margin::symmetric(14, 7))
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.horizontal_wrapped(|ui| {
                if let Some(ref s) = app.last_lesson_summary {
                    let delta_s = if s.delta_wpm.abs() >= 0.2 {
                        format!(" ({:+.1})", s.delta_wpm)
                    } else {
                        String::new()
                    };
                    let acc_tag = if s.accuracy >= 0.98 { "CLEAN" } else { "ACC" };
                    ui.label(
                        RichText::new(format!("LAST {:.1} WPM{delta_s}", s.wpm))
                            .monospace()
                            .strong()
                            .size(11.5)
                            .color(if s.delta_wpm >= 0.0 {
                                palette.success
                            } else {
                                palette.text_primary
                            }),
                    );
                    ui.label(
                        RichText::new(format!("· {:.1}% {acc_tag}", s.accuracy * 100.0))
                            .monospace()
                            .size(11.0)
                            .color(if s.accuracy >= 0.96 {
                                palette.success
                            } else {
                                palette.warning
                            }),
                    );
                    if let (Some(ch), Some(cb), Some(ca)) =
                        (s.focus_char, s.focus_conf_before, s.focus_conf_after)
                    {
                        ui.label(
                            RichText::new(format!(
                                "· [{}] {:.0}%->{:.0}%",
                                ch.to_ascii_uppercase(),
                                (cb * 100.0).min(100.0),
                                (ca * 100.0).min(100.0)
                            ))
                            .monospace()
                            .size(11.0)
                            .color(palette.accent_secondary),
                        );
                    }
                    if let Some((a, b, ms)) = s.slowest_bigram {
                        ui.label(
                            RichText::new(format!(
                                "· SLOW [{}{}] {:.0}ms",
                                a.to_ascii_uppercase(),
                                b.to_ascii_uppercase(),
                                ms
                            ))
                            .monospace()
                            .size(10.5)
                            .color(palette.text_muted),
                        );
                    }
                    if s.daily_goal_just_hit {
                        ui.label(
                            RichText::new("· DAILY GOAL HIT — IDEAL STOP POINT FOR OVERNIGHT MEMORY")
                                .monospace()
                                .strong()
                                .size(10.5)
                                .color(palette.success),
                        );
                    }
                }

                if resting {
                    if ui.available_width() >= 210.0 {
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            let ready = app.rest_guard_sec <= 0.0;
                            let btn_lbl = if ready {
                                format!("NEXT BURST ({:.0}s) [SPACE]", app.rest_remaining_sec.ceil())
                            } else {
                                format!("CONSOLIDATING ({:.0}s)...", app.rest_remaining_sec.ceil())
                            };
                            if ui
                                .button(
                                    RichText::new(btn_lbl)
                                        .monospace()
                                        .size(10.5)
                                        .color(palette.accent_primary),
                                )
                                .clicked()
                            {
                                app.rest_remaining_sec = 0.0;
                                app.rest_guard_sec = 0.0;
                            }
                        });
                    } else {
                        let ready = app.rest_guard_sec <= 0.0;
                        let btn_lbl = if ready {
                            format!("NEXT ({:.0}s)", app.rest_remaining_sec.ceil())
                        } else {
                            format!("REST ({:.0}s)", app.rest_remaining_sec.ceil())
                        };
                        if ui
                            .button(
                                RichText::new(btn_lbl)
                                    .monospace()
                                    .size(10.5)
                                    .color(palette.accent_primary),
                            )
                            .clicked()
                        {
                            app.rest_remaining_sec = 0.0;
                            app.rest_guard_sec = 0.0;
                        }
                    }
                }
            });
        });
}

fn format_daily_progress(today_ms: u64, goal_min: u32, streak_days: usize) -> String {
    let total_sec = today_ms / 1000;
    let time_part = if total_sec < 60 {
        format!("{total_sec}s/{goal_min}m")
    } else {
        format!("{}m/{goal_min}m", total_sec / 60)
    };
    if streak_days > 0 {
        format!("{time_part} · {streak_days}d")
    } else {
        time_part
    }
}

fn combo_tier_color(streak: usize, palette: CyberPalette) -> Color32 {
    if streak >= 100 {
        palette.warning
    } else if streak >= 50 {
        palette.success
    } else if streak >= 20 {
        palette.accent_secondary
    } else {
        palette.accent_primary
    }
}

pub fn telemetry_readout(
    ui: &mut egui::Ui,
    label: &str,
    value: &str,
    accent: Color32,
    label_color: Color32,
) {
    ui.vertical(|ui| {
        ui.spacing_mut().item_spacing.y = 1.0;
        ui.label(RichText::new(label).monospace().size(10.5).color(label_color));
        ui.label(RichText::new(value).monospace().strong().size(16.0).color(accent));
    });
}

pub fn telemetry_divider(ui: &mut egui::Ui, palette: CyberPalette) {
    let (r, _) = ui.allocate_exact_size(Vec2::new(10.0, 30.0), Sense::hover());
    ui.painter().line_segment(
        [Pos2::new(r.center().x, r.top() + 3.0), Pos2::new(r.center().x, r.bottom() - 3.0)],
        Stroke::new(1.0, palette.border_subtle()),
    );
}

fn paint_cadence_oscilloscope(
    ui: &mut egui::Ui,
    input: &TextInput,
    target_wpm: f64,
    palette: CyberPalette,
    width: f32,
    height: f32,
    alpha_scale: f32,
) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(width, height), Sense::hover());
    let p = ui.painter_at(rect);
    p.rect_filled(rect, 3.0, scale_alpha(with_alpha(palette.bg_void, 200), alpha_scale));
    p.rect_stroke(
        rect,
        3.0,
        Stroke::new(0.8, scale_alpha(palette.border_subtle(), alpha_scale)),
        egui::StrokeKind::Inside,
    );

    // Subtle target-WPM reference groove line
    let target_ms = (12_000.0 / target_wpm.max(15.0)) as f32;
    let target_norm = (1.0 - (target_ms / 420.0).clamp(0.0, 1.0)).clamp(0.10, 0.90);
    let ty = rect.bottom() - 3.0 - target_norm * (rect.height() - 6.0);
    p.line_segment(
        [Pos2::new(rect.left() + 3.0, ty), Pos2::new(rect.right() - 3.0, ty)],
        Stroke::new(0.8, scale_alpha(with_alpha(palette.accent_primary, 95), alpha_scale)),
    );

    let steps = input.steps();
    let tail_start = steps.len().saturating_sub(32);
    let tail = &steps[tail_start..];
    if tail.len() < 2 {
        p.text(
            Pos2::new(rect.left() + 5.0, rect.top() + 3.0),
            Align2::LEFT_TOP,
            "CADENCE ms",
            FontId::monospace(9.5),
            scale_alpha(palette.text_muted, alpha_scale),
        );
        return;
    }

    let mut pts = Vec::with_capacity(tail.len());
    let span = (tail.len() - 1).max(1) as f32;
    for (i, s) in tail.iter().enumerate() {
        let x = rect.left() + 4.0 + ((i as f32) / span) * (rect.width() - 8.0);
        let norm = (1.0 - ((s.time_to_type_ms as f32) / 420.0).clamp(0.0, 1.0)).clamp(0.05, 0.95);
        let y = rect.bottom() - 3.0 - norm * (rect.height() - 6.0);
        pts.push(Pos2::new(x, y));
    }
    p.add(Shape::line(
        pts,
        Stroke::new(1.3, scale_alpha(palette.accent_secondary, alpha_scale)),
    ));
}

fn show_deck_armory_panel(app: &mut KeybrApp, ui: &mut egui::Ui, palette: CyberPalette) {
    let unlocked_keys = app.lesson_keys.unlocked_count();
    let (clean_lessons, best_clean_wpm, active_days) = app.profile.clean_milestone_stats();

    card_frame(ui, palette.hud_frame(), |ui| {
        responsive_bar(
            ui,
            780.0,
            |ui| {
                ui.label(
                    RichText::new("3D HARDWARE DECK ARMORY (8 MODELS)")
                        .monospace()
                        .strong()
                        .size(12.0)
                        .color(palette.accent_primary),
                );
                ui.label(
                    RichText::new(format!(
                        "· {clean_lessons} clean bursts (>=94%) · {best_clean_wpm:.0} WPM peak · {active_days}d · {unlocked_keys}/26 keys"
                    ))
                    .monospace()
                    .size(10.5)
                    .color(palette.text_muted),
                );
            },
            |ui, _| {
                ui.checkbox(
                    &mut app.profile.sandbox_unlock_all_decks,
                    RichText::new("Sandbox: Unlock All").monospace().size(10.5),
                );
            },
        );

        ui.add_space(8.0);

        // Responsive 4x2 (wide) or 2x4 (narrow) equal-column hardware grid
        let cols_per_row = if ui.available_width() >= 720.0 { 4 } else { 2 };
        for row_chunk in DeckModelId::ALL.chunks(cols_per_row) {
            ui.columns(cols_per_row, |cols| {
                for (i, &deck) in row_chunk.iter().enumerate() {
                    let is_unlocked = app.profile.is_deck_unlocked(deck, unlocked_keys);
                    let is_equipped = app.profile.settings.cyber_fx.deck_model == deck;
                    let border = if is_equipped {
                        palette.border_focus()
                    } else if is_unlocked {
                        palette.border_default()
                    } else {
                        palette.border_subtle()
                    };
                    egui::Frame::new()
                        .fill(if is_equipped {
                            with_alpha(palette.accent_primary, 24)
                        } else {
                            with_alpha(palette.bg_void, 200)
                        })
                        .stroke(Stroke::new(if is_equipped { 1.3 } else { 0.9 }, border))
                        .corner_radius(4.0)
                        .inner_margin(egui::Margin::symmetric(10, 8))
                        .show(&mut cols[i], |ui| {
                            ui.set_min_size(Vec2::new(ui.available_width(), 78.0));
                            ui.vertical(|ui| {
                                ui.spacing_mut().item_spacing.y = 3.0;
                                let title = if is_unlocked {
                                    deck.label().to_string()
                                } else {
                                    format!("[LOCKED] {}", deck.label())
                                };
                                ui.label(
                                    RichText::new(title)
                                        .monospace()
                                        .strong()
                                        .size(11.5)
                                        .color(if is_equipped {
                                            palette.accent_primary
                                        } else if is_unlocked {
                                            palette.text_primary
                                        } else {
                                            palette.text_muted
                                        }),
                                );
                                ui.label(
                                    RichText::new(deck.subtitle())
                                        .monospace()
                                        .size(10.0)
                                        .color(palette.text_secondary),
                                );
                                ui.add_space(2.0);
                                if is_unlocked {
                                    let btn_lbl = if is_equipped { "EQUIPPED" } else { "EQUIP" };
                                    if ui
                                        .add_enabled(
                                            !is_equipped,
                                            egui::Button::new(
                                                RichText::new(btn_lbl).monospace().size(10.0),
                                            ),
                                        )
                                        .clicked()
                                    {
                                        app.profile.settings.cyber_fx.deck_model = deck;
                                    }
                                } else {
                                    ui.label(
                                        RichText::new(deck.unlock_requirement_text())
                                            .monospace()
                                            .size(9.5)
                                            .color(palette.warning),
                                    );
                                }
                            });
                        });
                }
            });
            ui.add_space(6.0);
        }

        ui.separator();
        ui.add_space(4.0);
        show_deck_color_studio(ui, &mut app.profile.settings.cyber_fx, palette);
    });
}

/// Shared live per-zone RGB colorway studio (presets with inline swatch chips + live sRGB pickers).
pub fn show_deck_color_studio(ui: &mut egui::Ui, fx: &mut CyberFxSettings, palette: CyberPalette) {
    ui.horizontal_wrapped(|ui| {
        ui.label(
            RichText::new("COLORWAY STUDIO")
                .monospace()
                .strong()
                .size(11.5)
                .color(palette.accent_secondary),
        );
        ui.checkbox(
            &mut fx.deck_colors.use_custom_colors,
            RichText::new("Custom Colors").monospace().size(10.5),
        );
        ui.checkbox(
            &mut fx.show_heatmap_on_deck,
            RichText::new("Heatmap Overlay").monospace().size(10.5),
        );
        ui.separator();
        for preset in DeckColors::all_presets() {
            let active =
                fx.deck_colors.use_custom_colors && fx.deck_colors.preset_name == preset.preset_name;
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 3.0;
                // Inline 3-chip swatch BEFORE preset name (zero overlap with text descenders!)
                let (sw_rect, _) = ui.allocate_exact_size(Vec2::new(22.0, 10.0), Sense::hover());
                let chips = [preset.alpha_rgb, preset.modifier_rgb, preset.accent_key_rgb];
                for (i, rgb) in chips.iter().enumerate() {
                    let x0 = sw_rect.left() + (i as f32) * 7.5;
                    ui.painter().rect_filled(
                        Rect::from_min_size(Pos2::new(x0, sw_rect.top() + 1.0), Vec2::new(6.0, 8.0)),
                        1.5,
                        Color32::from_rgb(rgb[0], rgb[1], rgb[2]),
                    );
                }
                if ui
                    .selectable_label(
                        active,
                        RichText::new(&preset.preset_name).monospace().size(10.5),
                    )
                    .clicked()
                {
                    fx.deck_colors = preset;
                }
            });
        }
    });

    if fx.deck_colors.use_custom_colors {
        ui.add_space(4.0);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            let mut edited = false;
            edited |= color_zone_picker(ui, "Case", &mut fx.deck_colors.case_rgb, palette);
            edited |= color_zone_picker(ui, "Alphas", &mut fx.deck_colors.alpha_rgb, palette);
            edited |= color_zone_picker(ui, "Mods", &mut fx.deck_colors.modifier_rgb, palette);
            edited |= color_zone_picker(ui, "Thumb", &mut fx.deck_colors.accent_key_rgb, palette);
            edited |= color_zone_picker(ui, "Alpha Ink", &mut fx.deck_colors.alpha_legend_rgb, palette);
            edited |= color_zone_picker(ui, "Mod Ink", &mut fx.deck_colors.mod_legend_rgb, palette);
            edited |= color_zone_picker(ui, "LEDs", &mut fx.deck_colors.led_rgb, palette);
            if edited {
                fx.deck_colors.preset_name = "Custom".to_string();
            }
            if ui
                .button(RichText::new("Reset Totem").monospace().size(10.0))
                .clicked()
            {
                fx.deck_colors = DeckColors::totem_teal_coral();
            }
        });
    }
}

fn color_zone_picker(ui: &mut egui::Ui, label: &str, rgb: &mut [u8; 3], palette: CyberPalette) -> bool {
    let mut changed = false;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        ui.label(RichText::new(label).monospace().size(10.5).color(palette.text_secondary));
        changed = ui.color_edit_button_srgb(rgb).changed();
    });
    changed
}

fn show_lesson_settings_panel(app: &mut KeybrApp, ui: &mut egui::Ui, palette: CyberPalette) {
    let mut dirty_lesson = false;
    let mut dirty_layout = false;
    let mut switched_lang: Option<LanguageId> = None;
    let mut preview_sound = false;

    card_frame(ui, palette.hud_frame(), |ui| {
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new("MODE:").monospace().size(11.0).color(palette.accent_primary));
            for mode in LessonType::ALL {
                let selected = app.profile.settings.lesson.lesson_type == mode;
                if ui
                    .selectable_label(selected, RichText::new(mode.label()).monospace().size(11.0))
                    .clicked()
                    && !selected
                {
                    app.profile.settings.lesson.lesson_type = mode;
                    dirty_lesson = true;
                }
            }

            ui.separator();
            ui.label(RichText::new("LAYOUT:").monospace().size(11.0).color(palette.accent_secondary));
            egui::ComboBox::from_id_salt("practice_layout_combo")
                .selected_text(app.profile.settings.lesson.layout.name())
                .show_ui(ui, |ui| {
                    for id in LayoutId::ALL {
                        if ui
                            .selectable_value(&mut app.profile.settings.lesson.layout, id, id.name())
                            .changed()
                        {
                            dirty_layout = true;
                            dirty_lesson = true;
                        }
                    }
                });

            ui.label(RichText::new("LANG:").monospace().size(11.0).color(palette.accent_secondary));
            egui::ComboBox::from_id_salt("practice_lang_combo")
                .selected_text(app.profile.settings.lesson.language.label())
                .show_ui(ui, |ui| {
                    for lang in LanguageId::ALL {
                        if ui
                            .selectable_label(
                                app.profile.settings.lesson.language == lang,
                                lang.label(),
                            )
                            .clicked()
                            && app.profile.settings.lesson.language != lang
                        {
                            switched_lang = Some(lang);
                        }
                    }
                });

            ui.label(RichText::new("SWITCH:").monospace().size(11.0).color(palette.text_secondary));
            egui::ComboBox::from_id_salt("practice_sound_combo")
                .selected_text(app.profile.settings.cyber_fx.sound_profile.label())
                .show_ui(ui, |ui| {
                    for sp in SoundProfile::ALL {
                        if ui
                            .selectable_value(
                                &mut app.profile.settings.cyber_fx.sound_profile,
                                sp,
                                sp.label(),
                            )
                            .changed()
                        {
                            preview_sound = true;
                        }
                    }
                });
        });

        ui.add_space(6.0);
        ui.horizontal_wrapped(|ui| {
            if ui
                .checkbox(
                    &mut app.profile.settings.lesson.auto_target,
                    RichText::new("Auto Target (~110% Flow)").monospace().size(11.0),
                )
                .changed()
            {
                dirty_lesson = true;
            }
            ui.add_enabled_ui(!app.profile.settings.lesson.auto_target, |ui| {
                ui.label(RichText::new("Target WPM:").monospace().size(11.0));
                if ui
                    .add(
                        egui::Slider::new(&mut app.profile.settings.lesson.target_wpm, 15.0..=120.0)
                            .step_by(1.0),
                    )
                    .changed()
                {
                    dirty_lesson = true;
                }
            });
            ui.label(RichText::new("Burst:").monospace().size(11.0));
            if ui
                .add(
                    egui::Slider::new(&mut app.profile.settings.lesson.length_factor, 0.0..=2.0)
                        .step_by(0.1),
                )
                .changed()
            {
                dirty_lesson = true;
            }
            ui.label(RichText::new("Daily Goal (min):").monospace().size(11.0));
            ui.add(egui::Slider::new(
                &mut app.profile.settings.lesson.daily_goal_minutes,
                5..=60,
            ));
        });

        ui.add_space(4.0);
        ui.horizontal_wrapped(|ui| {
            if app.profile.settings.lesson.lesson_type == LessonType::Guided {
                ui.label(RichText::new("Alphabet:").monospace().size(11.0));
                if ui
                    .add(
                        egui::Slider::new(&mut app.profile.settings.lesson.alphabet_size, 0.0..=1.0)
                            .step_by(0.05),
                    )
                    .changed()
                {
                    dirty_lesson = true;
                }
                if ui
                    .checkbox(
                        &mut app.profile.settings.lesson.natural_words,
                        RichText::new("Real words").monospace().size(11.0),
                    )
                    .changed()
                {
                    dirty_lesson = true;
                }
                if ui
                    .checkbox(
                        &mut app.profile.settings.lesson.recover_keys,
                        RichText::new("Recover slow keys").monospace().size(11.0),
                    )
                    .changed()
                {
                    dirty_lesson = true;
                }
                if ui
                    .checkbox(
                        &mut app.profile.settings.lesson.keyboard_order,
                        RichText::new("Home-row order").monospace().size(11.0),
                    )
                    .changed()
                {
                    dirty_lesson = true;
                }
            } else if app.profile.settings.lesson.lesson_type == LessonType::Books {
                let books = public_domain_books();
                ui.label(RichText::new("Book:").monospace().size(11.0));
                let cur_idx = app.profile.settings.lesson.book_index % books.len();
                egui::ComboBox::from_id_salt("book_picker")
                    .selected_text(books[cur_idx].title)
                    .show_ui(ui, |ui| {
                        for (i, b) in books.iter().enumerate() {
                            if ui
                                .selectable_value(
                                    &mut app.profile.settings.lesson.book_index,
                                    i,
                                    format!("{} — {}", b.title, b.author),
                                )
                                .changed()
                            {
                                app.profile.book_word_cursor = 0;
                                dirty_lesson = true;
                            }
                        }
                    });
            } else if app.profile.settings.lesson.lesson_type == LessonType::Code {
                ui.label(RichText::new("Language:").monospace().size(11.0));
                for lang in CodeLanguage::ALL {
                    if ui
                        .selectable_label(app.profile.settings.lesson.code_language == lang, lang.label())
                        .clicked()
                    {
                        app.profile.settings.lesson.code_language = lang;
                        dirty_lesson = true;
                    }
                }
            } else if app.profile.settings.lesson.lesson_type == LessonType::Numbers {
                if ui
                    .checkbox(
                        &mut app.profile.settings.lesson.benford_numbers,
                        RichText::new("Benford's law distribution").monospace().size(11.0),
                    )
                    .changed()
                {
                    dirty_lesson = true;
                }
            } else if app.profile.settings.lesson.lesson_type == LessonType::Custom {
                ui.checkbox(&mut app.profile.settings.lesson.custom_shuffle, "Shuffle words");
                ui.checkbox(&mut app.profile.settings.lesson.custom_repeat, "Loop text");
            }
        });

        if app.profile.settings.lesson.lesson_type == LessonType::Custom {
            ui.add_space(4.0);
            ui.label(RichText::new("Custom Text Source (typing paused while editing box):").monospace().size(10.5));
            let resp = ui.add(
                egui::TextEdit::multiline(&mut app.profile.settings.lesson.custom_text)
                    .desired_rows(3)
                    .desired_width(f32::INFINITY)
                    .hint_text("Paste any custom prose, vocabulary, or notes here..."),
            );
            if resp.changed() {
                app.profile.custom_word_cursor = 0;
                dirty_lesson = true;
            }
        }

        ui.add_space(4.0);
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new("Capitals:").monospace().size(11.0));
            if ui
                .add(
                    egui::Slider::new(&mut app.profile.settings.lesson.capitals_ratio, 0.0..=1.0)
                        .step_by(0.1),
                )
                .changed()
            {
                dirty_lesson = true;
            }
            ui.label(RichText::new("Punctuation:").monospace().size(11.0));
            if ui
                .add(
                    egui::Slider::new(&mut app.profile.settings.lesson.punctuation_ratio, 0.0..=1.0)
                        .step_by(0.1),
                )
                .changed()
            {
                dirty_lesson = true;
            }
            ui.separator();
            if ui
                .checkbox(
                    &mut app.profile.settings.input.stop_on_error,
                    RichText::new("Stop on error").monospace().size(11.0),
                )
                .changed()
            {
                app.practice_input.config = app.profile.settings.input;
            }
            if ui
                .checkbox(
                    &mut app.profile.settings.input.forgive_errors,
                    RichText::new("Forgive errors").monospace().size(11.0),
                )
                .changed()
            {
                app.practice_input.config = app.profile.settings.input;
            }
            ui.separator();
            let fx = &mut app.profile.settings.cyber_fx;
            ui.checkbox(&mut fx.flight_focus, RichText::new("Flight Focus").monospace().size(11.0));
            ui.checkbox(&mut fx.post_lesson_rest, RichText::new("10s Micro-Rest").monospace().size(11.0));
            ui.checkbox(&mut fx.adaptive_scaffolding, RichText::new("Fade Mastered Cues").monospace().size(11.0));
            ui.checkbox(&mut fx.mastery_blank_caps, RichText::new("Blank Mastered Caps").monospace().size(11.0));
        });

        ui.add_space(6.0);
        ui.separator();
        ui.add_space(4.0);
        show_keymap_loader_controls(app, ui, palette);
    });

    if dirty_layout {
        app.switch_layout(app.profile.settings.lesson.layout);
    }
    if let Some(lang) = switched_lang {
        app.switch_language(lang);
        dirty_lesson = false;
    }
    if dirty_lesson {
        app.recompute_curriculum();
        app.regenerate_practice_lesson();
    }
    if preview_sound {
        app.play_sound_preview();
    }
}

/// Compact centered 3D layer switcher bar (`AUTO | BASE | NAVI | SYM | ADJ`) shown when
/// a multi-layer custom keymap matches the active physical deck.
pub fn show_keymap_layer_bar(
    app: &mut KeybrApp,
    ui: &mut egui::Ui,
    palette: CyberPalette,
    focus_alpha: f32,
) -> bool {
    let Some(km) = app.profile.active_keymap() else {
        return false;
    };
    if km.layers.is_empty() || km.key_count() != app.keyboard_3d.geometry_slot_count() {
        return false;
    }
    let km_name = km.name.clone();
    let layer_names: Vec<String> = km.layers.iter().map(|l| l.short_name.clone()).collect();

    let est_w = (km_name.len() as f32 * 6.5)
        + 115.0
        + layer_names
            .iter()
            .map(|n| n.len() as f32 * 6.8 + 18.0)
            .sum::<f32>();
    let pad = ((ui.available_width() - est_w) * 0.5).max(0.0);

    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 5.0;
        if pad > 0.0 && ui.available_width() >= est_w {
            ui.add_space(pad);
        }
        ui.label(
            RichText::new(format!("KEYMAP [{km_name}] · LAYER:"))
                .monospace()
                .size(10.0)
                .color(scale_alpha(palette.text_muted, focus_alpha)),
        );
        let auto_on = app.keymap_layer_override.is_none();
        if ui
            .selectable_label(
                auto_on,
                RichText::new("AUTO")
                    .monospace()
                    .size(10.0)
                    .color(scale_alpha(
                        if auto_on {
                            palette.accent_primary
                        } else {
                            palette.text_secondary
                        },
                        focus_alpha,
                    )),
            )
            .on_hover_text("Automatically flip 3D deck layer to match next character chord")
            .clicked()
        {
            app.keymap_layer_override = None;
        }
        for (idx, lname) in layer_names.iter().enumerate() {
            let active = app.keymap_layer_override == Some(idx);
            if ui
                .selectable_label(
                    active,
                    RichText::new(lname)
                        .monospace()
                        .size(10.0)
                        .color(scale_alpha(
                            if active {
                                palette.accent_secondary
                            } else {
                                palette.text_secondary
                            },
                            focus_alpha,
                        )),
                )
                .clicked()
            {
                app.keymap_layer_override = if active { None } else { Some(idx) };
            }
        }
    });
    true
}

/// Shared custom multi-layer keymap loader UI (`keymap-drawer` YAML & ZMK `.keymap`).
pub fn show_keymap_loader_controls(app: &mut KeybrApp, ui: &mut egui::Ui, palette: CyberPalette) {
    ui.horizontal_wrapped(|ui| {
        ui.label(
            RichText::new("KEYMAP READER (YAML / ZMK):")
                .monospace()
                .strong()
                .size(10.5)
                .color(palette.accent_secondary),
        );
        if app.profile.custom_keymap.is_some() {
            ui.checkbox(
                &mut app.profile.keymap_enabled,
                RichText::new("Active").monospace().size(10.5),
            );
        }

        #[cfg(not(target_arch = "wasm32"))]
        {
            ui.add(
                egui::TextEdit::singleline(&mut app.profile.keymap_path)
                    .desired_width(240.0)
                    .hint_text("~/.config/totem-overlay/keymap.yaml or .keymap"),
            );
            let path_clone = app.profile.keymap_path.clone();
            if ui
                .button(RichText::new("LOAD / RELOAD").monospace().size(10.5))
                .on_hover_text("Read keymap-drawer YAML or ZMK .keymap from disk")
                .clicked()
            {
                app.load_keymap_from_path(&path_clone);
            }
        }

        if ui
            .button(RichText::new("TOTEM 38 PRESET").monospace().size(10.5))
            .on_hover_text("Load built-in 4-layer Totem 38 keymap (BASE/NAVI/SYM/ADJ)")
            .clicked()
        {
            app.load_builtin_totem_keymap();
        }
        if ui
            .selectable_label(
                app.show_keymap_paste,
                RichText::new("PASTE YAML/ZMK").monospace().size(10.5),
            )
            .clicked()
        {
            app.show_keymap_paste = !app.show_keymap_paste;
        }
        if app.profile.custom_keymap.is_some()
            && ui
                .button(RichText::new("CLEAR").monospace().size(10.5))
                .clicked()
        {
            app.clear_custom_keymap();
        }
    });

    if !app.keymap_status.is_empty() {
        let is_err = app.keymap_status.contains("error")
            || app.keymap_status.contains("Failed")
            || app.keymap_status.contains("warning");
        ui.label(
            RichText::new(&app.keymap_status)
                .monospace()
                .size(10.0)
                .color(if is_err {
                    palette.warning
                } else {
                    palette.success
                }),
        );
    }

    if let Some(km) = app.profile.active_keymap() {
        let deck_slots = app.keyboard_3d.geometry_slot_count();
        if deck_slots > 0 && km.key_count() != deck_slots {
            ui.label(
                RichText::new(format!(
                    "Note: loaded keymap has {} keys, active 3D deck ({}) has {} matrix slots — switch DECK to match.",
                    km.key_count(),
                    app.profile.settings.cyber_fx.deck_model.label(),
                    deck_slots
                ))
                .monospace()
                .size(10.0)
                .color(palette.warning),
            );
        }
    }

    if app.show_keymap_paste {
        ui.add_space(4.0);
        ui.add(
            egui::TextEdit::multiline(&mut app.keymap_paste_buffer)
                .desired_rows(5)
                .desired_width(f32::INFINITY)
                .hint_text("Paste keymap-drawer YAML (keymap.yaml) or ZMK .keymap devicetree here..."),
        );
        ui.horizontal(|ui| {
            if ui
                .button(
                    RichText::new("APPLY PASTED KEYMAP")
                        .monospace()
                        .size(10.5)
                        .color(palette.accent_primary),
                )
                .clicked()
            {
                let buf = app.keymap_paste_buffer.clone();
                app.load_keymap_from_text(&buf, None);
                if !app.keymap_status.contains("error") {
                    app.show_keymap_paste = false;
                }
            }
            if ui
                .button(RichText::new("CLOSE").monospace().size(10.5))
                .clicked()
            {
                app.show_keymap_paste = false;
            }
        });
    }
}

/// Ultra-low-latency centered 3-line rolling typing ribbon:
/// - Shapes 1 `LayoutJob` per visible line ONLY on keystroke/resize/theme change (atlas-safe!)
/// - Preserves Bouma word envelopes (`' '` pending/hit spaces; `·` only on Cursor/Miss)
/// - Demotes completed `Hit` chars to quiet muted ink so eyes never regress leftward
/// - Zero horizontal shift on typos: renders mistyped char as a compact ghost chip BELOW cursor baseline
/// - Smooth-glide foveal caret (`1 - exp(-34 * dt)`) aligned to exact galley glyph geometry
#[allow(clippy::too_many_arguments)]
pub fn paint_typing_ribbon_cached(
    ui: &mut egui::Ui,
    input: &TextInput,
    cache: &mut RibbonRenderCache,
    clock: f32,
    focus_dim: f32,
    streak: usize,
    palette: CyberPalette,
    height: f32,
) {
    let desired = Vec2::new(ui.available_width().max(260.0), height);
    let (rect, _) = ui.allocate_exact_size(desired, Sense::hover());
    let painter = ui.painter_at(rect);

    let pad_x = 12.0;
    let pad_y = 6.0;
    let width_bucket = (rect.width().round() as u32) / 8;
    let height_bucket = (rect.height().round() as u32) / 8;
    let needs_rebuild = cache.key_pos != input.pos()
        || cache.key_strokes != input.total_keystrokes
        || cache.key_len != input.len()
        || cache.width_bucket != width_bucket
        || cache.height_bucket != height_bucket
        || cache.theme_id != Some(palette.id)
        || cache.visible_jobs.is_empty();

    if needs_rebuild {
        let font_size = if rect.width() > 740.0 { 24.0 } else { 20.0 };
        let font = FontId::monospace(font_size);
        let char_w = ui.ctx().fonts_mut(|f| f.glyph_width(&font, 'm')).max(font_size * 0.58);
        let line_h = font_size * 1.62;
        let max_cols = (((rect.width() - pad_x * 2.0) / char_w).floor() as usize).clamp(24, 60);
        let visible_rows = (((rect.height() - pad_y * 2.0) / line_h).floor() as usize).clamp(1, 3);

        let chars = input.display_chars();
        let lines = wrap_display_chars(&chars, max_cols);
        let cursor_line = lines
            .iter()
            .position(|line| line.iter().any(|c| c.state == CharState::Cursor))
            .unwrap_or_else(|| lines.len().saturating_sub(1));
        let start_line = if visible_rows >= 3 {
            cursor_line.saturating_sub(1)
        } else {
            cursor_line
        };

        let mut cursor_row_col = None;
        let mut jobs = Vec::with_capacity(visible_rows);
        let has_err = input.has_error_state();

        for (row_idx, line) in lines.iter().skip(start_line).take(visible_rows).enumerate() {
            let mut job = LayoutJob::default();
            let mut run_text = String::with_capacity(line.len());
            let mut run_style: Option<(Color32, Color32, bool)> = None;

            let flush_run = |job: &mut LayoutJob, text: &mut String, style: (Color32, Color32, bool)| {
                if text.is_empty() {
                    return;
                }
                let mut fmt = TextFormat::simple(font.clone(), style.0);
                if style.1 != Color32::TRANSPARENT {
                    fmt.background = style.1;
                }
                if style.2 {
                    fmt.underline = Stroke::new(1.5, palette.danger);
                }
                job.append(text, 0.0, fmt);
                text.clear();
            };

            for (col_idx, dc) in line.iter().enumerate() {
                // Keep real spaces clean to preserve word-envelope (Bouma) saccades; show `·` only on Cursor/Miss!
                let glyph = match dc.state {
                    CharState::Cursor | CharState::Miss if dc.ch == ' ' => '·',
                    _ => dc.ch,
                };
                let (fg, bg, underline) = match dc.state {
                    CharState::Hit => (
                        // Demote completed text to quiet neutral ink so eyes never regress leftward
                        with_alpha(palette.text_muted, 185),
                        Color32::TRANSPARENT,
                        false,
                    ),
                    CharState::Miss => (palette.danger, Color32::TRANSPARENT, true),
                    CharState::Garbage => (palette.danger, with_alpha(palette.danger, 40), true),
                    CharState::Cursor => {
                        cursor_row_col = Some((row_idx, col_idx));
                        let cursor_bg = if has_err {
                            with_alpha(palette.danger, 56)
                        } else {
                            with_alpha(palette.accent_primary, 38)
                        };
                        (
                            if palette.is_light { Color32::BLACK } else { Color32::WHITE },
                            cursor_bg,
                            false,
                        )
                    }
                    CharState::Pending => (palette.text_primary, Color32::TRANSPARENT, false),
                };

                if run_style != Some((fg, bg, underline)) {
                    if let Some(prev) = run_style {
                        flush_run(&mut job, &mut run_text, prev);
                    }
                    run_style = Some((fg, bg, underline));
                }
                run_text.push(glyph);
            }
            if let Some(prev) = run_style {
                flush_run(&mut job, &mut run_text, prev);
            }
            jobs.push(job);
        }

        cache.key_pos = input.pos();
        cache.key_strokes = input.total_keystrokes;
        cache.key_len = input.len();
        cache.width_bucket = width_bucket;
        cache.height_bucket = height_bucket;
        cache.theme_id = Some(palette.id);
        cache.font_size = font_size;
        cache.char_w = char_w;
        cache.line_h = line_h;
        cache.max_cols = max_cols;
        cache.cursor_row_col = cursor_row_col;
        cache.visible_jobs = jobs;
    }

    // Center the entire reading text block horizontally & vertically on the Hero viewport axis
    let drawn_rows = cache.visible_jobs.len().max(1) as f32;
    let block_w = ((cache.max_cols as f32) * cache.char_w).min(rect.width() - pad_x * 2.0);
    let x_origin = (rect.center().x - block_w * 0.5).max(rect.left() + pad_x);
    let y_origin = (rect.center().y - (drawn_rows * cache.line_h) * 0.5).max(rect.top() + pad_y);

    let mut target_caret: Option<Pos2> = None;

    for (row_idx, job) in cache.visible_jobs.iter().enumerate() {
        let galley = painter.layout_job(job.clone());
        let pos = Pos2::new(x_origin, y_origin + (row_idx as f32) * cache.line_h);
        if let Some((c_row, c_col)) = cache.cursor_row_col {
            if c_row == row_idx {
                let c_rect = galley.pos_from_cursor(egui::text::CCursor::new(c_col));
                target_caret = Some(Pos2::new(pos.x + c_rect.min.x, pos.y));
            }
        }
        painter.galley(pos, galley, palette.text_primary);
    }

    // Foveal smooth-glide caret (solid steady beam while actively typing; calm breath when idle)
    let dt = (clock - cache.last_clock).clamp(0.0, 0.05);
    cache.last_clock = clock;

    if let Some(target) = target_caret {
        let caret_pos = match cache.smooth_caret {
            Some(prev) if (prev.y - target.y).abs() < 2.0 && (prev.x - target.x).abs() < 240.0 => {
                let a = 1.0 - (-34.0 * dt).exp();
                Pos2::new(prev.x + (target.x - prev.x) * a, target.y)
            }
            _ => target,
        };
        cache.smooth_caret = Some(caret_pos);

        let has_err = input.has_error_state();
        let caret_col = if has_err {
            palette.danger
        } else {
            combo_tier_color(streak, palette)
        };
        let alpha_f = if focus_dim > 0.35 {
            1.0
        } else {
            0.70 + 0.30 * (clock * 5.0).sin()
        };
        let y0 = caret_pos.y + 2.0;
        let y1 = caret_pos.y + cache.font_size * 1.18;
        painter.line_segment(
            [Pos2::new(caret_pos.x, y0), Pos2::new(caret_pos.x, y1)],
            Stroke::new(2.2, scale_alpha(caret_col, alpha_f)),
        );
        painter.line_segment(
            [Pos2::new(caret_pos.x, y1), Pos2::new(caret_pos.x + cache.char_w, y1)],
            Stroke::new(2.0, caret_col),
        );

        // Non-shifting mistyped ghost chip tucked cleanly below cursor baseline (zero text jump!)
        if let Some(bad_ch) = input.latest_garbage_char() {
            let chip_txt = if bad_ch == ' ' { "␣".to_string() } else { bad_ch.to_string() };
            let chip_rect = Rect::from_center_size(
                Pos2::new(caret_pos.x + cache.char_w * 0.5, y1 + 8.0),
                Vec2::new(15.0, 14.0),
            );
            painter.rect_filled(chip_rect, 2.5, with_alpha(palette.danger, 220));
            painter.text(
                chip_rect.center(),
                Align2::CENTER_CENTER,
                chip_txt,
                FontId::monospace(10.0),
                Color32::WHITE,
            );
        }
    }
}

fn wrap_display_chars(chars: &[DisplayChar], max_cols: usize) -> Vec<Vec<DisplayChar>> {
    let mut lines: Vec<Vec<DisplayChar>> = Vec::new();
    let mut current: Vec<DisplayChar> = Vec::new();
    let mut i = 0;

    while i < chars.len() {
        let start = i;
        while i < chars.len() && chars[i].ch != ' ' {
            i += 1;
        }
        if i < chars.len() && chars[i].ch == ' ' {
            i += 1;
        }
        let word = &chars[start..i];

        if !current.is_empty() && current.len() + word.len() > max_cols {
            lines.push(std::mem::take(&mut current));
        }
        if word.len() > max_cols {
            for chunk in word.chunks(max_cols) {
                if !current.is_empty() {
                    lines.push(std::mem::take(&mut current));
                }
                lines.push(chunk.to_vec());
            }
        } else {
            current.extend_from_slice(word);
        }
    }
    if !current.is_empty() {
        lines.push(current);
    }
    lines
}
