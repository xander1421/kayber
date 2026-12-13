//! Main Practice Cockpit — Neuroscience-Tuned Precision Hardware Instrument:
//! - Single shared centered vertical axis (`SHELL_MAX_W = 1040px`, `RIBBON_MAX_W = 880px`)
//! - 3-line rolling Typing Ribbon with smooth-glide caret, clean word envelopes, and zero-shift mistyped ghost chip
//! - Atlas-safe cached `Vec<LayoutJob>` (`epaint` `ViewportGalleyCache` => <20µs CPU!)
//! - Active-typing "Flight Focus" peripheral dimming + non-blocking post-lesson delta & 10s Bönstrup micro-rest
//! - Uniform 4×2 3D Hardware Deck Armory + Live Per-Zone Colorway Studio
//! - Unboxed GGX PBR 3D Cyberdeck with split finger arcs & confidence-adaptive scaffolding

use egui::text::{LayoutJob, TextFormat};
use egui::{Align2, Color32, Pos2, Rect, RichText, Sense, Stroke, Vec2};
use keybr_engine::corpus::{CodeLanguage, LanguageId, public_domain_books};
use keybr_engine::keyboard::LayoutId;
use keybr_engine::lesson::{LearningRate, LessonType, Target};
use keybr_engine::settings::{
    CameraPreset, CyberFxSettings, DeckColors, DeckModelId, SoundProfile, ThemeId,
};
use keybr_engine::text_input::{CharState, DisplayChar, TextInput};

use crate::app::KeybrApp;
use crate::theme::{
    CyberPalette, RIBBON_MAX_W, SHELL_MAX_W, centered_column, ghost_pill_button, mono_font,
    mono_medium, mono_semibold, responsive_bar_with, scale_alpha, segment_chip, ui_font,
    ui_medium, ui_semibold, with_alpha,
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
    // True Flight Focus: quiet peripheral chrome fades smoothly down to 16% during active typing!
    let focus_alpha = 1.0 - 0.84 * app.focus_dim;
    let eff_target = app.effective_target_wpm();
    let mastery_wpm = app.profile.settings.lesson.mastery_wpm();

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

    let habit = app.cached_habit(now_unix);
    let daily_str = format_daily_progress(
        habit.today_ms,
        app.profile.settings.lesson.daily_goal_minutes,
        habit.cadence_streak_days,
    );

    centered_column(ui, SHELL_MAX_W, |ui| {
        let surplus = (ui.available_height() - 640.0).max(0.0);
        ui.add_space((surplus * 0.16).clamp(4.0, 28.0));

        // ZONE 2A: Borderless Editorial Telemetry + Unified Quiet Controls aligned to RIBBON_MAX_W
        centered_column(ui, RIBBON_MAX_W, |ui| {
            responsive_bar_with(
                ui,
                app,
                640.0,
                |app, ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    ui.label(
                        RichText::new(&speed_str)
                            .font(mono_medium(15.5))
                            .color(scale_alpha(palette.text_primary, focus_alpha)),
                    );
                    ui.label(
                        RichText::new(unit.label().to_lowercase())
                            .font(ui_font(11.5))
                            .color(scale_alpha(palette.text_muted, focus_alpha)),
                    );
                    ui.add_space(10.0);
                    let acc_col = if live_acc < 90.0 {
                        palette.danger
                    } else if live_acc < 95.0 {
                        palette.warning
                    } else {
                        palette.text_primary
                    };
                    ui.label(
                        RichText::new(format!("{live_acc:04.1}%"))
                            .font(mono_medium(15.5))
                            .color(scale_alpha(acc_col, focus_alpha)),
                    );
                    ui.label(
                        RichText::new("acc")
                            .font(ui_font(11.5))
                            .color(scale_alpha(palette.text_muted, focus_alpha)),
                    );
                    ui.add_space(10.0);
                    ui.label(
                        RichText::new(format!("{}", app.session_streak))
                            .font(mono_medium(15.5))
                            .color(scale_alpha(palette.text_primary, focus_alpha)),
                    );
                    ui.label(
                        RichText::new("streak")
                            .font(ui_font(11.5))
                            .color(scale_alpha(palette.text_muted, focus_alpha)),
                    );
                    ui.add_space(10.0);
                    ui.label(
                        RichText::new(&daily_str)
                            .font(mono_font(12.0))
                            .color(scale_alpha(
                                if habit.today_ratio >= 1.0 {
                                    palette.success
                                } else {
                                    palette.text_muted
                                },
                                focus_alpha,
                            )),
                    );
                },
                |app, ui, is_rtl| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    let draw_config = |app: &mut KeybrApp, ui: &mut egui::Ui| {
                        if ghost_pill_button(ui, "Config", app.show_lesson_settings, palette, focus_alpha)
                            .clicked()
                        {
                            app.show_lesson_settings = !app.show_lesson_settings;
                            if app.show_lesson_settings {
                                app.show_deck_armory = false;
                            }
                        }
                    };
                    let draw_deck = |app: &mut KeybrApp, ui: &mut egui::Ui| {
                        #[cfg(target_os = "macos")]
                        if app.detector.has_builtin() && app.profile.settings.cyber_fx.active_deck() != DeckModelId::MacBookPro {
                            if ghost_pill_button(ui, "Built-in", false, palette, focus_alpha)
                                .on_hover_text("Keep the MacBook Pro visible. Enable auto-detect in the keyboard menu to resume switching.")
                                .clicked()
                            {
                                app.profile.settings.cyber_fx.select_deck(DeckModelId::MacBookPro);
                            }
                        }
                        let lbl = app.profile.settings.cyber_fx.active_deck().label();
                        if ghost_pill_button(ui, lbl, app.show_deck_armory, palette, focus_alpha)
                            .clicked()
                        {
                            app.show_deck_armory = !app.show_deck_armory;
                            if app.show_deck_armory {
                                app.show_lesson_settings = false;
                            }
                        }
                    };
                    let draw_reset = |app: &mut KeybrApp, ui: &mut egui::Ui| {
                        if ghost_pill_button(ui, "New lesson", false, palette, focus_alpha)
                            .on_hover_text("Start a new lesson (Ctrl+R)")
                            .clicked()
                        {
                            app.rest_remaining_sec = 0.0;
                            app.rest_guard_sec = 0.0;
                            app.regenerate_practice_lesson();
                        }
                    };
                    if is_rtl {
                        draw_config(app, ui);
                        draw_deck(app, ui);
                        draw_reset(app, ui);
                    } else {
                        draw_reset(app, ui);
                        draw_deck(app, ui);
                        draw_config(app, ui);
                    }
                },
            );

            ui.add_space(10.0);

            // ZONE 2B: Refined 26-Letter Mastery Strip (enforces >= 24px WCAG SC 2.5.8 targets; splits 13+13 cleanly)
            let mut clicked_letter: Option<u32> = None;
            let focused_label = app
                .lesson_keys
                .focused()
                .map(|k| format!("Focus {}", k.letter.ch.to_ascii_uppercase()))
                .unwrap_or_else(|| "All Mastered".to_string());
            let target_lbl = if app.profile.settings.lesson.auto_target {
                format!("Mastery {mastery_wpm:.0} · Practice pace {eff_target:.0} wpm")
            } else {
                format!("Mastery {:.0} wpm", eff_target)
            };

            let key_count = app.lesson_keys.keys.len();
            let avail_w = ui.available_width();
            let tile_gap = if avail_w < 800.0 { 3.0f32 } else { 4.5f32 };
            let capacity = ((avail_w + tile_gap) / (24.0 + tile_gap)).floor().max(1.0) as usize;
            let rows = key_count.max(1).div_ceil(capacity);
            let per_row = key_count.max(1).div_ceil(rows);
            let tile_sz = ((avail_w - (per_row.saturating_sub(1) as f32) * tile_gap) / (per_row as f32))
                .clamp(24.0, 28.0);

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
                            scale_alpha(with_alpha(palette.accent_primary, 36), focus_alpha)
                        } else if lk.is_included {
                            scale_alpha(with_alpha(palette.panel_bg_elevated, 185), focus_alpha)
                        } else {
                            scale_alpha(with_alpha(palette.panel_bg, 95), focus_alpha)
                        };
                        p.rect_filled(tile_rect, 5.0, bg);
                        if is_inspected || lk.is_focused {
                            p.rect_stroke(
                                tile_rect,
                                5.0,
                                Stroke::new(1.2, scale_alpha(palette.accent_primary, focus_alpha)),
                                egui::StrokeKind::Inside,
                            );
                        }

                        if lk.is_included {
                            let frac = lk.confidence.unwrap_or(0.0).clamp(0.0, 1.0) as f32;
                            let bar_w = (tile_rect.width() - 6.0) * frac;
                            if bar_w > 0.5 {
                                p.rect_filled(
                                    Rect::from_min_size(
                                        Pos2::new(tile_rect.left() + 3.0, tile_rect.bottom() - 3.5),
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
                            mono_medium(12.0),
                            scale_alpha(text_col, focus_alpha),
                        );

                        let tip = if lk.is_included {
                            let wpm_s = lk
                                .current_wpm()
                                .map(|w| format!("{w:.1} wpm"))
                                .unwrap_or_else(|| "calibrating".into());
                            let conf_s = lk
                                .confidence
                                .map(|c| format!("{:.0}%", (c * 100.0).min(150.0)))
                                .unwrap_or_else(|| "0%".into());
                            format!(
                                "{} · {wpm_s} · confidence {conf_s} · acc {:.0}% · inspect letter",
                                lk.letter.ch.to_ascii_uppercase(),
                                lk.recent_accuracy * 100.0
                            )
                        } else {
                            format!(
                                "{} · locked (active keys need {mastery_wpm:.0} wpm, ≥92% accuracy and enough practice)",
                                lk.letter.ch.to_ascii_uppercase()
                            )
                        };
                        resp.widget_info(|| egui::WidgetInfo::selected(
                            egui::Role::Button, resp.enabled(), is_inspected, &tip,
                        ));
                        if resp.on_hover_text(tip).clicked() {
                            clicked_letter = Some(lk.letter.code_point);
                        }
                    }
                });
                if rows > 1 {
                    ui.add_space(4.0);
                }
            }

            if let Some(cp) = clicked_letter {
                app.inspected_key_cp = if app.inspected_key_cp == Some(cp) { None } else { Some(cp) };
            }

            ui.add_space(6.0);

            // Fixed-height quiet status / debrief / hint slot (ZERO vertical shift on lesson completion!)
            ui.allocate_ui_with_layout(
                Vec2::new(ui.available_width(), 22.0),
                egui::Layout::left_to_right(egui::Align::Center).with_main_wrap(true),
                |ui| {
                    ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
                    if let Some(cp) = app.inspected_key_cp {
                        if let Some(ks) = app.key_stats.get(cp) {
                            let target = Target::from_wpm(mastery_wpm);
                            let lr = LearningRate::compute(&ks.samples, target);
                            let wpm_str = ks
                                .current_wpm()
                                .map(|w| format!("{w:.1} wpm"))
                                .unwrap_or_else(|| "calibrating".into());
                            let forecast = lr
                                .as_ref()
                                .and_then(|l| l.remaining_lessons)
                                .map(|n| format!("~{n} bursts to target"))
                                .unwrap_or_else(|| "type more for forecast".into());
                            ui.label(
                                RichText::new(format!(
                                    "Key {} · {wpm_str} · {:.1}% acc · {} hits · {forecast}",
                                    ks.letter.ch.to_ascii_uppercase(),
                                    ks.recent_accuracy * 100.0,
                                    ks.total_hits
                                ))
                                .font(ui_medium(11.5))
                                .color(palette.accent_secondary),
                            );
                        }
                    } else if ui.ctx().egui_wants_keyboard_input() && !app.show_lesson_settings && !app.show_deck_armory {
                        let hint = if ui.available_width() >= 440.0 {
                            "Tab to move   ·   Enter to select   ·   Esc to type"
                        } else {
                            "Esc to type"
                        };
                        ui.label(RichText::new(hint).font(ui_medium(12.0)).color(palette.text_secondary));
                    } else if let Some(s) = app.last_lesson_summary.clone().filter(|_| app.focus_dim < 0.45) {
                        let delta_s = if s.delta_wpm.abs() >= 0.2 {
                            format!(" ({:+.1})", s.delta_wpm)
                        } else {
                            String::new()
                        };
                        ui.label(
                            RichText::new(format!(
                                "Last {:.1} wpm{delta_s} · {:.1}% acc",
                                s.wpm,
                                s.accuracy * 100.0
                            ))
                            .font(mono_medium(11.5))
                            .color(scale_alpha(palette.text_secondary, focus_alpha)),
                        );
                        if let Some((a, b, ms)) = s.slowest_bigram {
                            ui.label(
                                RichText::new(format!(
                                    "· slow {}{} ({:.0}ms)",
                                    a.to_ascii_uppercase(),
                                    b.to_ascii_uppercase(),
                                    ms
                                ))
                                .font(ui_font(11.5))
                                .color(scale_alpha(palette.text_muted, focus_alpha)),
                            );
                            if ui
                                .small_button(
                                    RichText::new(format!(
                                        "Drill {}{}",
                                        a.to_ascii_uppercase(),
                                        b.to_ascii_uppercase()
                                    ))
                                    .font(ui_medium(11.0))
                                    .color(scale_alpha(palette.accent_primary, focus_alpha)),
                                )
                                .clicked()
                            {
                                app.active_drill_chars = vec![a, b];
                                app.regenerate_practice_lesson();
                            }
                        }
                        if s.daily_goal_just_hit {
                            ui.label(
                                RichText::new("· Daily goal reached")
                                    .font(ui_medium(11.5))
                                    .color(palette.success),
                            );
                        }
                    } else if !app.active_drill_chars.is_empty() {
                        let drill_s: String = app
                            .active_drill_chars
                            .iter()
                            .map(|c| c.to_ascii_uppercase())
                            .collect();
                        ui.label(
                            RichText::new(format!("Focused drill: {drill_s}"))
                                .font(ui_medium(11.5))
                                .color(palette.accent_primary),
                        );
                        if ui
                            .small_button(RichText::new("Clear").font(ui_medium(11.0)))
                            .clicked()
                        {
                            app.active_drill_chars.clear();
                            app.regenerate_practice_lesson();
                        }
                    } else if app.profile.settings.lesson.lesson_type != LessonType::Guided {
                        let mode = app.profile.settings.lesson.lesson_type.label();
                        ui.label(
                            RichText::new(format!("{mode} · Pace {eff_target:.0} wpm"))
                                .font(ui_font(11.5))
                                .color(scale_alpha(palette.text_muted, focus_alpha)),
                        );
                    } else if app.profile.results.len() < 3 && app.focus_dim < 0.3 {
                        ui.label(
                            RichText::new(
                                if ui.available_width() < 480.0 {
                                    "Reach target speed and ≥92% accuracy per key"
                                } else {
                                    "Reach mastery speed with ≥92% accuracy on each active key to unlock the next letter"
                                },
                            )
                            .font(ui_font(11.5))
                            .color(scale_alpha(palette.text_muted, focus_alpha)),
                        );
                    } else {
                        ui.label(
                            RichText::new(format!(
                                "{}/{} active · {} · {}",
                                app.lesson_keys.unlocked_count(),
                                app.lesson_keys.keys.len(),
                                focused_label,
                                target_lbl
                            ))
                            .font(ui_font(11.5))
                            .color(scale_alpha(palette.text_muted, focus_alpha)),
                        );
                    }
                },
            );

            ui.add_space(12.0);

            // ZONE 2C: Sleek Recessed Typing Stage (28px JetBrains Mono NL, subtle graphite surface!)
            let ribbon_h = (ui.available_height() - 264.0).clamp(92.0, 158.0);
            let frame_resp = egui::Frame::new()
                .fill(with_alpha(
                    palette.panel_bg,
                    if palette.is_light { 235 } else { 215 },
                ))
                .stroke(Stroke::new(
                    1.0,
                    scale_alpha(palette.border_default(), 0.75 + 0.25 * focus_alpha),
                ))
                .corner_radius(10.0)
                .inner_margin(egui::Margin::symmetric(18, 12))
                .show(ui, |ui| {
                    paint_typing_ribbon_cached(
                        ui,
                        &app.practice_input,
                        &mut app.practice_ribbon_cache,
                        app.clock,
                        true,
                        palette,
                        ribbon_h,
                    )
                });
            let ribbon_rect = frame_resp.inner;
            let card_rect = frame_resp.response.rect;

            // Optional Rest Overlay directly over typing text so keystrokes are NEVER silently dropped!
            if app.rest_remaining_sec > 0.0 {
                let p = ui.painter_at(card_rect);
                p.rect_filled(
                    card_rect,
                    10.0,
                    with_alpha(palette.bg_void, if palette.is_light { 230 } else { 225 }),
                );
                let secs = app.rest_remaining_sec.ceil() as i32;
                let msg = if app.rest_guard_sec <= 0.0 {
                    format!("Rest · {secs}s   Press Space or Esc to continue")
                } else {
                    format!("Rest · {secs}s")
                };
                p.text(
                    card_rect.center(),
                    Align2::CENTER_CENTER,
                    msg,
                    ui_medium(14.0),
                    palette.text_primary,
                );
            }

            // Razor-thin progress hairline along bottom edge of card (strictly hidden at 0% — zero stray dot!)
            let prog = app.practice_input.progress_ratio();
            if prog > 0.002 {
                let bar_y = card_rect.bottom() - 1.5;
                ui.painter().line_segment(
                    [
                        Pos2::new(card_rect.left() + 8.0, bar_y),
                        Pos2::new(
                            card_rect.left() + 8.0 + (card_rect.width() - 16.0) * prog,
                            bar_y,
                        ),
                    ],
                    Stroke::new(2.0, palette.accent_primary),
                );
            }
            let _ = ribbon_rect;
        });

        ui.add_space(10.0);

        // ZONE 3: Anchored Studio-Lit 3D Hardware Keyboard Stage + Unified Quiet Control Bar
        let deck_h = (ui.available_height() - 44.0).clamp(236.0, 440.0);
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

        ui.add_space(4.0);
        show_stage_footer_bar(app, ui, palette, focus_alpha);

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
                    .map(|w| format!("{w:.1} wpm"))
                    .unwrap_or_else(|| "calibrating".into());
                let conf_s = lk
                    .confidence
                    .map(|c| format!("{:.0}%", c * 100.0))
                    .unwrap_or_else(|| "—".into());
                Some(format!(
                    "{} · {} · {wpm_s} · conf {conf_s}",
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
                        ui.label(RichText::new(line).font(mono_font(11.5)));
                    }
                    if let Some(ref line) = km_tip {
                        ui.label(
                            RichText::new(line)
                                .font(mono_font(11.0))
                                .color(palette.accent_secondary),
                        );
                    }
                });
            }
        }
    });

    // Non-clipping floating hardware overlay sheets for Deck Armory & Config (Esc dismissible!)
    if app.show_deck_armory {
        let mut open = true;
        egui::Window::new("Hardware Deck & Colorway")
            .id(egui::Id::unique("practice_deck_sheet"))
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_TOP, Vec2::new(0.0, 56.0))
            .default_size(Vec2::new(820.0, 440.0))
            .max_height((ui.ctx().content_rect().height() - 140.0).max(180.0))
            .max_width((ui.ctx().content_rect().width() - 48.0).clamp(200.0, 820.0))
            .vscroll(true)
            .frame(palette.hud_frame_accent())
            .show(ui.ctx(), |ui| {
                ui.memory_mut(|m| m.set_modal_layer(ui.layer_id()));
                show_deck_armory_panel(app, ui, palette);
                crate::theme::keyboard_scroll(ui);
            });
        if !open {
            app.show_deck_armory = false;
        }
    } else if app.show_lesson_settings {
        let mut open = true;
        let viewport = ui.ctx().content_rect();
        let width = (viewport.width() - 48.0).clamp(200.0, 700.0);
        let height = (viewport.height() - 104.0).clamp(180.0, 448.0);
        egui::Window::new("Practice Settings")
            .id(egui::Id::unique("practice_config_sheet"))
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_TOP, Vec2::new(0.0, 56.0))
            .fixed_size(Vec2::new(width, height))
            .vscroll(true)
            .frame(palette.hud_frame_accent())
            .show(ui.ctx(), |ui| {
                ui.memory_mut(|m| m.set_modal_layer(ui.layer_id()));
                show_lesson_settings_panel(app, ui, palette);
                crate::theme::keyboard_scroll(ui);
            });
        if !open {
            app.show_lesson_settings = false;
        }
    }
}

/// Unified whisper-quiet floating control bar beneath the 3D stage (Layer segmented chips + Camera preset popover).
fn show_stage_footer_bar(
    app: &mut KeybrApp,
    ui: &mut egui::Ui,
    palette: CyberPalette,
    focus_alpha: f32,
) {
    let layer_names: Vec<String> = app
        .profile
        .active_keymap()
        .filter(|km| !km.layers.is_empty() && km.key_count() == app.keyboard_3d.geometry_slot_count())
        .map(|km| km.layers.iter().map(|l| l.short_name.clone()).collect())
        .unwrap_or_default();

    let app_s = crate::app::format_latency_us(app.display_cpu_us);
    let kb_us = app.display_key_to_kb_us.unwrap_or(app.display_kb_gpu_us);
    let kb_s = if kb_us > 0.0 {
        crate::app::format_latency_us(kb_us)
    } else {
        "—".to_string()
    };
    let lat_text = if let Some(pres_ms) = app.display_key_to_present_ms {
        format!("app {app_s} · kb {kb_s} · show {pres_ms:.1}ms")
    } else {
        format!("app {app_s} · kb {kb_s}")
    };

    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        let has_layers = !layer_names.is_empty();
        let est_w = 110.0
            + (lat_text.len() as f32) * 6.5
            + 20.0
            + if has_layers {
                58.0 + layer_names.iter().map(|n| (n.len() as f32) * 7.5 + 20.0).sum::<f32>()
            } else {
                0.0
            };
        let pad = ((ui.available_width() - est_w) * 0.5).max(0.0);
        if pad > 0.0 && ui.available_width() >= est_w {
            ui.add_space(pad);
        }

        if has_layers {
            let auto_on = app.keymap_layer_override.is_none();
            if segment_chip(ui, "Auto", auto_on, palette, focus_alpha)
                .on_hover_text("Automatically flip 3D layer to match active chord")
                .clicked()
            {
                app.keymap_layer_override = None;
            }
            for (idx, lname) in layer_names.iter().enumerate() {
                let active = app.keymap_layer_override == Some(idx);
                if segment_chip(ui, lname, active, palette, focus_alpha).clicked() {
                    app.keymap_layer_override = if active { None } else { Some(idx) };
                }
            }
            ui.add_space(6.0);
        }

        let cam_lbl = format!("{} ▾", app.profile.settings.cyber_fx.camera_preset.label());
        ui.menu_button(
            RichText::new(cam_lbl)
                .font(ui_medium(11.5))
                .color(scale_alpha(palette.text_muted, focus_alpha)),
            |ui| {
                for preset in CameraPreset::ALL {
                    let cur = app.profile.settings.cyber_fx.camera_preset == preset;
                    if ui
                        .selectable_label(
                            cur,
                            RichText::new(preset.label())
                                .font(ui_medium(12.0))
                                .color(if cur {
                                    palette.accent_primary
                                } else {
                                    palette.text_primary
                                }),
                        )
                        .clicked()
                    {
                        app.profile.settings.cyber_fx.camera_preset = preset;
                        ui.close();
                    }
                }
            },
        );

        ui.add_space(8.0);
        let tip = format!(
            "Measured live monotonic timings:\n\
             • App CPU (input + physics + UI): {app_s}\n\
             • Key -> 3D KB GL draw: {kb_s} (GL draw: {})\n\
             • Key -> Display present (SwapBuffers): {}\n\
             • Active refresh: {:.0} Hz · Audio buffer: 128 frames (2.7ms @ 48kHz)\n\
             Note: Wireless BLE poll (7.5–15ms) & monitor scanout occur outside OS app clock.",
            crate::app::format_latency_us(app.display_gl_draw_us),
            app.display_key_to_present_ms
                .map(|m| format!("{m:.2}ms"))
                .unwrap_or_else(|| "type a key to measure".into()),
            app.display_fps,
        );
        ui.label(
            RichText::new(lat_text)
                .font(mono_font(10.5))
                .color(scale_alpha(palette.text_muted, focus_alpha)),
        )
        .on_hover_text(tip);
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

pub fn telemetry_readout(
    ui: &mut egui::Ui,
    label: &str,
    value: &str,
    accent: Color32,
    label_color: Color32,
) {
    // Reserve both lines as one item so an RTL toolbar or a wrapped row can place it intact.
    let label = ui.painter().layout_no_wrap(label.into(), ui_medium(11.0), label_color);
    let value = ui.painter().layout_no_wrap(value.into(), mono_semibold(17.5), accent);
    let size = Vec2::new(
        label.size().x.max(value.size().x),
        label.size().y + 1.0 + value.size().y,
    );
    ui.allocate_ui_with_layout(size, egui::Layout::top_down(egui::Align::Min), |ui| {
        ui.spacing_mut().item_spacing.y = 1.0;
        ui.label(label);
        ui.label(value);
    });
}

pub fn telemetry_divider(ui: &mut egui::Ui, palette: CyberPalette) {
    let (r, _) = ui.allocate_exact_size(Vec2::new(10.0, 30.0), Sense::hover());
    ui.painter().line_segment(
        [Pos2::new(r.center().x, r.top() + 3.0), Pos2::new(r.center().x, r.bottom() - 3.0)],
        Stroke::new(1.0, palette.border_subtle()),
    );
}

/// Project the same keycaps used on stage onto the card, viewed from above.
fn deck_preview(ui: &mut egui::Ui, app: &KeybrApp, deck: DeckModelId, palette: CyberPalette) {
    use crate::cyber_mesh_3d::{DeckGeometry, KeyRole};
    use std::sync::Arc;

    let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 44.0), Sense::hover());
    if !ui.is_rect_visible(rect) {
        return;
    }
    let id = ui.scope_id().with(("preview", deck, app.layout.id));
    let caps = ui.data_mut(|data| {
        data.get_temp_mut_or_insert_with(id, || {
            let geometry = DeckGeometry::build(deck, &app.layout);
            let mut bounds = Rect::NOTHING;
            let keys = geometry.keys.iter().flatten().map(|key| {
                let points = [[-1., -1.], [1., -1.], [1., 1.], [-1., 1.]].map(|[x, z]| {
                    let [x, _, z] = key.transform_point([x * key.width * 0.45, 0., z * key.depth * 0.45]);
                    let point = Pos2::new(x, z);
                    bounds.extend_with(point);
                    point
                });
                (points, key.role)
            }).collect::<Vec<_>>();
            Arc::new((bounds, keys))
        }).clone()
    });
    let (bounds, keys) = caps.as_ref();
    let scale = (rect.width() / bounds.width()).min(rect.height() / bounds.height());
    for (points, role) in keys {
        let color = match role {
            KeyRole::Alpha => palette.text_secondary,
            KeyRole::Modifier => palette.accent_secondary,
            KeyRole::Accent => palette.accent_primary,
        };
        let corners = points.map(|p| rect.center() + (p - bounds.center()) * scale);
        ui.painter().add(egui::Shape::convex_polygon(corners.to_vec(), color, Stroke::NONE));
    }
}

pub(super) fn keychron_link(ui: &mut egui::Ui, palette: CyberPalette) {
    ui.horizontal_wrapped(|ui| {
        ui.add(
            egui::Hyperlink::from_label_and_url(
                "Shop Keychron",
                "https://www.keychron.com/?ref=kayber",
            )
            .open_in_new_tab(true),
        );
        ui.label(
            RichText::new("I may earn a commission on purchases through this link.")
                .font(ui_font(11.5))
                .color(palette.text_secondary),
        );
    });
}

fn show_deck_armory_panel(app: &mut KeybrApp, ui: &mut egui::Ui, palette: CyberPalette) {
    let unlocked_keys = app.lesson_keys.unlocked_count();
    let (clean_lessons, best_clean_wpm, active_days) = app.profile.clean_milestone_stats();

    ui.vertical(|ui| {
        ui.horizontal_wrapped(|ui| {
            ui.label(
                RichText::new("Choose a keyboard")
                    .font(ui_font(12.0))
                    .color(palette.text_secondary),
            );
            ui.label(
                RichText::new(format!(
                    "· {clean_lessons} clean bursts · {best_clean_wpm:.0} wpm peak · {active_days}d · {unlocked_keys}/26 keys"
                ))
                .font(mono_font(11.0))
                .color(palette.text_muted),
            );
        });

        ui.add_space(10.0);

        app.detector.controls(ui, &mut app.profile.settings.cyber_fx);
        keychron_link(ui, palette);
        ui.add_space(8.0);
        let cols_per_row = if ui.available_width() >= 510.0 { 3 } else { 2 };
        let mut decks = DeckModelId::ALL;
        if cfg!(target_os = "macos") {
            if let Some(index) = decks.iter().position(|&d| d == DeckModelId::MacBookPro) {
                decks.swap(0, index);
            }
        }
        for row_chunk in decks.chunks(cols_per_row) {
            ui.columns(cols_per_row, |cols| {
                for (i, &deck) in row_chunk.iter().enumerate() {
                    let is_equipped = app.profile.settings.cyber_fx.active_deck() == deck;
                    let border = if is_equipped {
                        palette.accent_primary
                    } else {
                        palette.border_default()
                    };
                    let card = egui::Frame::new()
                        .fill(if is_equipped {
                            with_alpha(palette.accent_primary, 24)
                        } else {
                            with_alpha(palette.panel_bg, 200)
                        })
                        .stroke(Stroke::new(if is_equipped { 1.3 } else { 1.0 }, border))
                        .corner_radius(8.0)
                        .inner_margin(egui::Margin::symmetric(10, 8))
                        .show(&mut cols[i], |ui| {
                            ui.set_min_size(Vec2::new(ui.available_width(), 50.0));
                            ui.style_mut().interaction.selectable_labels = false;
                            ui.vertical(|ui| {
                                ui.spacing_mut().item_spacing.y = 4.0;
                                deck_preview(ui, app, deck, palette);
                                ui.label(
                                    RichText::new(deck.label())
                                        .font(ui_semibold(12.5))
                                        .color(if is_equipped {
                                            palette.accent_primary
                                        } else {
                                            palette.text_primary
                                        }),
                                );
                                ui.label(
                                    RichText::new(deck.subtitle())
                                        .font(ui_font(11.0))
                                        .color(palette.text_muted),
                                );
                            });
                        })
                        .response
                        .interact(Sense::click())
                        .on_hover_cursor(egui::CursorIcon::PointingHand);
                    card.widget_info(|| {
                        egui::WidgetInfo::selected(egui::Role::Button, card.enabled(), is_equipped, deck.label())
                    });
                    if card.hovered() || card.has_focus() {
                        cols[i].painter().rect_stroke(
                            card.rect,
                            8.0,
                            Stroke::new(1.5, palette.accent_primary),
                            egui::StrokeKind::Inside,
                        );
                    }
                    if card.clicked() {
                        app.profile.settings.cyber_fx.select_deck(deck);
                    }
                }
            });
            ui.add_space(6.0);
        }

        ui.separator();
        ui.add_space(6.0);
        show_deck_color_studio(ui, &mut app.profile.settings.cyber_fx, palette);
    });
}

/// Shared live per-zone RGB colorway studio (presets with inline swatch chips + live sRGB pickers).
pub fn show_deck_color_studio(ui: &mut egui::Ui, fx: &mut CyberFxSettings, palette: CyberPalette) {
    ui.horizontal_wrapped(|ui| {
        ui.label(
            RichText::new("Color presets")
                .monospace()
                .strong()
                .size(11.5)
                .color(palette.accent_secondary),
        );
        ui.checkbox(
            &mut fx.deck_colors.use_custom_colors,
            RichText::new("Custom colors").size(12.0),
        );
        ui.checkbox(
            &mut fx.show_heatmap_on_deck,
            RichText::new("Heatmap").size(12.0),
        );
    });
    ui.horizontal_wrapped(|ui| {
        let width = (ui.available_width() / 3.0 - ui.spacing().item_spacing.x).max(164.0);
        for preset in DeckColors::all_presets() {
            let active =
                fx.deck_colors.use_custom_colors && fx.deck_colors.preset_name == preset.preset_name;
            let colors = [preset.alpha_rgb, preset.modifier_rgb, preset.accent_key_rgb]
                .map(|[r, g, b]| Color32::from_rgb(r, g, b));
            if crate::theme::swatch_button(ui, width, &preset.preset_name, &colors, active, palette).clicked() {
                fx.deck_colors = preset;
            }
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
    let size = Vec2::new(110.0, ui.spacing().interact_size.y);
    ui.allocate_ui_with_layout(size, egui::Layout::left_to_right(egui::Align::Center), |ui| {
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

    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        for (idx, lbl) in [(0u8, "Lessons"), (1u8, "Typing and focus"), (2u8, "Keymap")] {
            if ghost_pill_button(ui, lbl, app.config_tab == idx, palette, 1.0).clicked() {
                app.config_tab = idx;
            }
        }
    });
    ui.add_space(8.0);
    ui.separator();
    ui.add_space(8.0);

    match app.config_tab {
        0 => {
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new("Mode").font(ui_medium(12.0)).color(palette.text_secondary));
                for mode in LessonType::ALL {
                    let selected = app.profile.settings.lesson.lesson_type == mode;
                    if ghost_pill_button(ui, mode.label(), selected, palette, 1.0).clicked() && !selected {
                        app.profile.settings.lesson.lesson_type = mode;
                        dirty_lesson = true;
                    }
                }
            });
            ui.add_space(8.0);
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new("Layout").font(ui_medium(12.0)).color(palette.text_secondary));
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
                ui.add_space(6.0);
                ui.label(RichText::new("Language").font(ui_medium(12.0)).color(palette.text_secondary));
                egui::ComboBox::from_id_salt("practice_lang_combo")
                    .selected_text(app.profile.settings.lesson.language.label())
                    .show_ui(ui, |ui| {
                        for lang in LanguageId::ALL {
                            if ui
                                .selectable_label(app.profile.settings.lesson.language == lang, lang.label())
                                .clicked()
                                && app.profile.settings.lesson.language != lang
                            {
                                switched_lang = Some(lang);
                            }
                        }
                    });
            });
            ui.add_space(8.0);
            let lesson = &mut app.profile.settings.lesson;
            let guided = lesson.lesson_type == LessonType::Guided;
            egui::Grid::new("practice_targets")
                .num_columns(2)
                .spacing(Vec2::new(16.0, 8.0))
                .show(ui, |ui| {
                    ui.spacing_mut().slider_width = 216.0;
                    ui.visuals_mut().widgets.inactive.bg_fill = with_alpha(palette.text_secondary, 85);
                    ui.label("Mastery speed");
                    dirty_lesson |= ui.add(egui::Slider::new(&mut lesson.target_wpm, 15.0..=120.0)
                        .step_by(1.0).suffix(" wpm")).changed();
                    ui.end_row();
                    ui.label("Practice pace");
                    dirty_lesson |= ui.checkbox(&mut lesson.auto_target, "Auto (110% of median key speed)")
                        .on_hover_text("Your practice pace can change without raising the mastery speed.")
                        .changed();
                    ui.end_row();
                    if guided {
                        ui.label("Duration");
                        let mut seconds = lesson.guided_seconds().round() as u32;
                        if ui.add(egui::Slider::new(&mut seconds, 24..=60).suffix(" s"))
                            .on_hover_text("Approximate duration. Lessons contain 115–240 characters.")
                            .changed()
                        {
                            lesson.length_factor = (seconds as f64 - 24.0) / 18.0;
                            dirty_lesson = true;
                        }
                        ui.end_row();
                        ui.label("Extra letters");
                        let available = app.model.letters.len().saturating_sub(keybr_engine::lesson::MIN_UNLOCKED_KEYS);
                        let mut extra = (lesson.alphabet_size * available as f64).round() as usize;
                        if available > 0 && ui.add(egui::Slider::new(&mut extra, 0..=available))
                            .on_hover_text("Include more letters from the start, regardless of mastery.")
                            .changed()
                        {
                            lesson.alphabet_size = extra as f64 / available as f64;
                            dirty_lesson = true;
                        }
                        ui.end_row();
                    } else if lesson.lesson_type != LessonType::Numbers {
                        let max_chars = match lesson.lesson_type {
                            LessonType::Symbols => 130,
                            LessonType::Code => 180,
                            _ => 300,
                        };
                        ui.label("Lesson length");
                        let mut chars = lesson.lesson_chars().min(max_chars);
                        if ui.add(egui::Slider::new(&mut chars, 100..=max_chars).step_by(10.0).suffix(" chars")).changed() {
                            lesson.length_factor = chars.saturating_sub(100) as f64 / 100.0;
                            dirty_lesson = true;
                        }
                        ui.end_row();
                    }
                    if lesson.lesson_type == LessonType::WordList {
                        let size = keybr_engine::corpus::word_lexicon(lesson.language).len();
                        ui.label("Word pool");
                        dirty_lesson |= ui.add(egui::Slider::new(&mut lesson.wordlist_size, 50..=size)
                            .suffix(" words")).changed();
                        ui.end_row();
                    }
                    ui.label("Daily goal");
                    ui.add(egui::Slider::new(&mut lesson.daily_goal_minutes, 5..=60).suffix(" min"));
                    ui.end_row();
                });

            ui.add_space(8.0);
            ui.horizontal_wrapped(|ui| {
                if guided {
                    if ui
                        .checkbox(&mut app.profile.settings.lesson.natural_words, "Real words")
                        .on_hover_text("Turn off to generate phonetic words offline from your unlocked letters.")
                        .changed()
                    {
                        dirty_lesson = true;
                    }
                    if ui
                        .checkbox(&mut app.profile.settings.lesson.recover_keys, "Recover slow keys")
                        .changed()
                    {
                        dirty_lesson = true;
                    }
                    if ui
                        .checkbox(&mut app.profile.settings.lesson.keyboard_order, "Home-row order")
                        .changed()
                    {
                        dirty_lesson = true;
                    }
                } else if app.profile.settings.lesson.lesson_type == LessonType::Books {
                    let books = public_domain_books();
                    ui.label(RichText::new("Book").font(ui_font(12.0)));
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
                    ui.label(RichText::new("Language").font(ui_font(12.0)));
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
                        .checkbox(&mut app.profile.settings.lesson.benford_numbers, "Natural number distribution")
                        .changed()
                    {
                        dirty_lesson = true;
                    }
                } else if app.profile.settings.lesson.lesson_type == LessonType::Custom {
                    dirty_lesson |= ui.checkbox(&mut app.profile.settings.lesson.custom_shuffle, "Shuffle words").changed();
                    dirty_lesson |= ui.checkbox(&mut app.profile.settings.lesson.custom_repeat, "Loop text").changed();
                }
            });

            if app.profile.settings.lesson.lesson_type == LessonType::Custom {
                ui.add_space(6.0);
                let resp = ui.add(
                    egui::TextEdit::multiline(&mut app.profile.settings.lesson.custom_text)
                        .desired_rows(3)
                        .desired_width(f32::INFINITY)
                        .hint_text("Paste any custom prose, vocabulary, or notes..."),
                );
                if resp.changed() {
                    app.profile.custom_word_cursor = 0;
                    dirty_lesson = true;
                }
            }
        }
        1 => {
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new("Switch sound").font(ui_medium(12.0)).color(palette.text_secondary));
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
            let lesson = &mut app.profile.settings.lesson;
            egui::Grid::new("practice_word_options")
                .num_columns(2)
                .spacing(Vec2::new(16.0, 8.0))
                .show(ui, |ui| {
                    ui.spacing_mut().slider_width = 216.0;
                    ui.visuals_mut().widgets.inactive.bg_fill = with_alpha(palette.text_secondary, 85);
                    for (label, ratio) in [
                        ("Capitals", &mut lesson.capitals_ratio),
                        ("Punctuation", &mut lesson.punctuation_ratio),
                    ] {
                        ui.label(label);
                        let mut percent = (*ratio * 100.0).round() as u32;
                        if ui.add(egui::Slider::new(&mut percent, 0..=100).step_by(10.0).suffix("%")).changed() {
                            *ratio = percent as f64 / 100.0;
                            dirty_lesson = true;
                        }
                        ui.end_row();
                    }
                });
            ui.add_space(8.0);
            ui.horizontal_wrapped(|ui| {
                if ui
                    .checkbox(&mut app.profile.settings.input.stop_on_error, "Stop on error")
                    .changed()
                {
                    app.practice_input.config = app.profile.settings.input;
                }
                if ui
                    .checkbox(&mut app.profile.settings.input.forgive_errors, "Forgive errors")
                    .changed()
                {
                    app.practice_input.config = app.profile.settings.input;
                }
            });
            ui.add_space(8.0);
            ui.horizontal_wrapped(|ui| {
                let fx = &mut app.profile.settings.cyber_fx;
                ui.checkbox(&mut fx.flight_focus, "Dim controls while typing");
                ui.checkbox(&mut fx.post_lesson_rest, "Rest 10 seconds between lessons");
                ui.checkbox(&mut fx.adaptive_scaffolding, "Fade hints for mastered keys");
                ui.checkbox(&mut fx.mastery_blank_caps, "Hide labels on mastered keys");
            });
        }
        _ => {
            show_keymap_loader_controls(app, ui, palette);
        }
    }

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
            RichText::new("Keymap (YAML or ZMK)")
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
                .button(RichText::new("Load").size(12.0))
                .on_hover_text("Read keymap-drawer YAML or ZMK .keymap from disk")
                .clicked()
            {
                app.load_keymap_from_path(&path_clone);
            }
        }

        if ui
            .button(RichText::new("Totem 38 preset").size(12.0))
            .on_hover_text("Load built-in 4-layer Totem 38 keymap (BASE/NAVI/SYM/ADJ)")
            .clicked()
        {
            app.load_builtin_totem_keymap();
        }
        if ui
            .selectable_label(
                app.show_keymap_paste,
                RichText::new("Paste keymap").size(12.0),
            )
            .clicked()
        {
            app.show_keymap_paste = !app.show_keymap_paste;
        }
        if app.profile.custom_keymap.is_some()
            && ui
                .button(RichText::new("Clear").size(12.0))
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
                    app.profile.settings.cyber_fx.active_deck().label(),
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
                    RichText::new("Apply keymap").size(12.0)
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
    interactive: bool,
    palette: CyberPalette,
    height: f32,
) -> Rect {
    let desired = Vec2::new(ui.available_width().max(260.0), height);
    let sense = if interactive { Sense::click() } else { Sense::hover() };
    let (rect, response) = ui.allocate_exact_size(desired, sense);
    response.widget_info(|| {
        let next: String = input.target_chars().iter().skip(input.pos()).take(80).collect();
        let (role, action) = if interactive {
            (egui::Role::Button, "Resume typing")
        } else {
            (egui::Role::Label, "Replay")
        };
        let position = (input.pos() + 1).min(input.len());
        egui::WidgetInfo::labeled(role, response.enabled(),
            format!("{action}. Character {position} of {}. {next}", input.len()))
    });
    if interactive {
        if response.clicked() {
            response.surrender_focus();
        }
        if cache.key_pos != input.pos() && !ui.ctx().egui_wants_keyboard_input() {
            response.scroll_to_me(None);
        }
    }
    let painter = ui.painter_at(rect);

    let pad_x = 4.0;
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
        let font_size = if rect.width() > 700.0 { 28.0 } else { 22.0 };
        let font = mono_font(font_size);
        let char_w = ui.ctx().fonts_mut(|f| f.glyph_width(&font, 'm')).max(font_size * 0.58);
        let line_h = font_size * 1.78;
        let max_cols = (((rect.width() - pad_x * 2.0) / char_w).floor() as usize).clamp(22, 54);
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
                    fmt.underline = Stroke::new(1.6, palette.danger);
                }
                job.append(text, 0.0, fmt);
                text.clear();
            };

            for (col_idx, dc) in line.iter().enumerate() {
                let glyph = match dc.state {
                    CharState::Cursor | CharState::Miss if dc.ch == ' ' => '·',
                    _ => dc.ch,
                };
                let (fg, bg, underline) = match dc.state {
                    CharState::Hit => (palette.text_muted, Color32::TRANSPARENT, false),
                    CharState::Miss => (palette.danger, Color32::TRANSPARENT, true),
                    CharState::Garbage => (palette.danger, with_alpha(palette.danger, 36), true),
                    CharState::Cursor => {
                        cursor_row_col = Some((row_idx, col_idx));
                        (palette.text_primary, Color32::TRANSPARENT, false)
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

    let drawn_rows = cache.visible_jobs.len().max(1) as f32;
    let x_origin = rect.left() + pad_x;
    let y_origin = (rect.center().y - (drawn_rows * cache.line_h) * 0.5 + 4.0).max(rect.top() + pad_y);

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

    let dt = (clock - cache.last_clock).clamp(0.0, 0.05);
    cache.last_clock = clock;

    if let Some(target) = target_caret {
        let caret_pos = match cache.smooth_caret {
            Some(prev) if (prev.y - target.y).abs() < 2.0 && (prev.x - target.x).abs() < 260.0 => {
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
            palette.accent_primary
        };
        let y0 = caret_pos.y + 3.0;
        let y1 = caret_pos.y + cache.font_size * 1.24;
        let beam = Rect::from_min_max(
            Pos2::new(caret_pos.x - 1.2, y0),
            Pos2::new(caret_pos.x + 1.3, y1),
        );
        if !interactive || (!ui.ctx().egui_wants_keyboard_input() && ui.input(|i| i.focused)
            && ui.memory(|m| m.top_modal_layer().is_none()) && !egui::Popup::is_any_open(ui.ctx())) {
            painter.rect_filled(beam, 1.2, caret_col);
        }

        if let Some(bad_ch) = input.latest_garbage_char() {
            let chip_txt = if bad_ch == ' ' { "␣".to_string() } else { bad_ch.to_string() };
            let chip_rect = Rect::from_center_size(
                Pos2::new(caret_pos.x + cache.char_w * 0.5, y1 + 8.5),
                Vec2::new(16.0, 15.0),
            );
            painter.rect_filled(chip_rect, 3.0, with_alpha(palette.danger, 230));
            painter.text(
                chip_rect.center(),
                Align2::CENTER_CENTER,
                chip_txt,
                mono_medium(11.0),
                if palette.is_light { Color32::WHITE } else { Color32::from_rgb(16, 18, 22) },
            );
        }
    }
    rect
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn race_metrics_share_one_row_without_consuming_the_slider_space() {
        let ctx = egui::Context::default();
        crate::theme::install_fonts(&ctx);
        let palette = CyberPalette::for_theme(ThemeId::Cyberpunk2077);
        let mut output = ctx.run_ui(Default::default(), |ui| {
            ui.set_width(1000.0);
            let row = ui.horizontal(|ui| {
                ui.allocate_space(Vec2::new(270.0, 24.0));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let _ = ui.button("New race (Ctrl+R)");
                    telemetry_readout(ui, "Your WPM", "123.4", palette.success, palette.text_muted);
                    telemetry_divider(ui, palette);
                    telemetry_readout(ui, "Rank", "#4/5", palette.accent_primary, palette.text_muted);
                    assert!(ui.available_width() > 350.0, "metrics occupied the remaining row");
                });
            });
            assert!(row.response.rect.height() < 50.0, "metric wrapped onto extra lines");
        });
        output.textures_delta.clear();
    }

    #[test]
    fn typing_target_exposes_position_and_text_to_accesskit() {
        let ctx = egui::Context::default();
        crate::theme::install_fonts(&ctx);
        ctx.enable_accesskit();
        let input = TextInput::new("hello world", Default::default());
        let mut cache = RibbonRenderCache::default();
        let mut out = ctx.run_ui(Default::default(), |ui| {
            paint_typing_ribbon_cached(ui, &input, &mut cache, 0.0, true,
                CyberPalette::for_theme(ThemeId::Cyberpunk2077), 120.0);
        });
        out.textures_delta.clear();
        let tree = out.platform_output.accesskit_update.unwrap();
        assert!(tree.nodes.iter().any(|(_, node)| node.role() == egui::Role::Button
            && node.label().is_some_and(|s| s.contains("Character 1 of 11. hello world"))));
    }

    #[test]
    fn swatch_and_blank_space_both_select_the_preset() {
        let ctx = egui::Context::default();
        let palette = CyberPalette::for_settings(ThemeId::Cyberpunk2077, &Default::default());
        let mut bounds = Rect::NOTHING;
        for offset in [12.0, 180.0] {
            let mut clicked = false;
            for pressed in [None, Some(true), Some(false)] {
                let mut input = egui::RawInput::default();
                if let Some(pressed) = pressed {
                    let pos = bounds.left_center() + Vec2::new(offset, 0.0);
                    input.events.push(egui::Event::PointerMoved(pos));
                    input.events.push(egui::Event::PointerButton {
                        pos, pressed, button: egui::PointerButton::Primary, modifiers: Default::default(),
                    });
                }
                ctx.run_ui(input, |ui| {
                    let response = crate::theme::swatch_button(
                        ui, 200.0, "Graphite", &[palette.accent_primary], false, palette,
                    );
                    bounds = response.rect;
                    clicked |= response.clicked();
                }).drop_without_applying_deltas();
            }
            assert!(clicked, "missed click at {offset}");
        }
    }

    #[test]
    fn color_studio_fits_account_column_and_deck_popup() {
        let palette = CyberPalette::for_settings(ThemeId::Cyberpunk2077, &Default::default());
        let mut fx = CyberFxSettings::default();
        fx.deck_colors.use_custom_colors = true;
        for width in [320.0, 630.0, 778.0] {
            egui::Context::default()
                .run_ui(Default::default(), |ui| {
                    ui.set_width(width);
                    show_deck_color_studio(ui, &mut fx, palette);
                    assert!(ui.min_rect().width() <= width + 1.0, "{width}: {:?}", ui.min_rect());
                })
                .drop_without_applying_deltas();
        }
    }
}
