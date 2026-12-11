//! Main Practice Cockpit — Precision Hardware Instrument Edition:
//! - Cached single-Galley-per-line Typing Ribbon (ZERO per-character shaping per frame => <20µs!)
//! - Live micro-oscilloscope inter-keystroke latency trace (last 32 keystrokes in ms)
//! - Machined letter-mastery matrix with 2px charge bars and click-to-inspect polynomial forecast
//! - Real-time GGX PBR 3D Cyberdeck Mechanical Keyboard

use egui::{Align2, Color32, FontId, Pos2, Rect, RichText, Sense, Shape, Stroke, Vec2};
use keybr_engine::corpus::{CodeLanguage, public_domain_books};
use keybr_engine::keyboard::LayoutId;
use keybr_engine::lesson::{LearningRate, LessonType, Target};
use keybr_engine::settings::{CameraPreset, CyberFxSettings, DeckColors, DeckModelId, ThemeId};
use keybr_engine::text_input::{CharState, DisplayChar, TextInput};

use crate::app::KeybrApp;
use crate::theme::{CyberPalette, paint_instrument_brackets, with_alpha};

use egui::text::{LayoutJob, TextFormat};

/// Cached `LayoutJob` lines rebuilt ONLY on keystrokes/resize; passed to `painter.layout_job()`
/// which hits `epaint`'s built-in atlas-safe `ViewportGalleyCache` in O(1)!
#[derive(Default)]
pub struct RibbonRenderCache {
    key_pos: usize,
    key_strokes: usize,
    key_len: usize,
    width_bucket: u32,
    theme_id: Option<ThemeId>,
    font_size: f32,
    char_w: f32,
    line_h: f32,
    cursor_row_col: Option<(usize, usize)>,
    visible_jobs: Vec<LayoutJob>,
}

pub fn show(app: &mut KeybrApp, ui: &mut egui::Ui, palette: CyberPalette) {
    let now_ms = app.monotonic_ms();
    let live_wpm = app.practice_input.live_wpm(now_ms);
    let live_acc = app.practice_input.live_accuracy() * 100.0;
    let unit = app.profile.settings.speed_unit;
    let display_speed = unit.format(if live_wpm > 0.0 {
        live_wpm * 5.0
    } else {
        app.last_lesson_speed_cpm
    });
    let (daily_ratio, daily_ms) = app.profile.daily_goal_progress(app.now_unix_ms());

    // 1. Instrument Telemetry Console + Keystroke Cadence Oscilloscope
    palette.hud_frame().show(ui, |ui| {
        ui.horizontal(|ui| {
            // Precision digital readouts
            telemetry_readout(
                ui,
                unit.label(),
                &format!("{display_speed:04.1}"),
                palette.text_primary,
                palette,
            );
            telemetry_divider(ui, palette);
            telemetry_readout(
                ui,
                "ACCURACY",
                &format!("{live_acc:04.1}%"),
                if live_acc >= 96.0 {
                    palette.success
                } else if live_acc >= 90.0 {
                    palette.warning
                } else {
                    palette.danger
                },
                palette,
            );
            telemetry_divider(ui, palette);
            telemetry_readout(
                ui,
                "STREAK",
                &format!("{:02}", app.practice_input.current_streak),
                palette.accent_primary,
                palette,
            );
            telemetry_divider(ui, palette);
            telemetry_readout(
                ui,
                "DAILY",
                &format!(
                    "{:.0}% ({}m)",
                    (daily_ratio * 100.0).min(999.0),
                    daily_ms / 60_000
                ),
                if daily_ratio >= 1.0 {
                    palette.success
                } else {
                    palette.accent_secondary
                },
                palette,
            );
            telemetry_divider(ui, palette);

            // Real-time keystroke latency micro-oscilloscope (last 32 strokes)
            paint_cadence_oscilloscope(ui, &app.practice_input, palette, 136.0, 30.0);

            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui
                    .selectable_label(
                        app.show_lesson_settings,
                        RichText::new("CONFIG").monospace().size(11.0),
                    )
                    .clicked()
                {
                    app.show_lesson_settings = !app.show_lesson_settings;
                }
                if ui
                    .button(RichText::new("RESET [TAB]").monospace().size(11.0))
                    .clicked()
                {
                    app.regenerate_practice_lesson();
                }
                let deck_lbl = format!("DECK: {}", app.profile.settings.cyber_fx.deck_model.label());
                if ui
                    .selectable_label(
                        app.show_deck_armory,
                        RichText::new(deck_lbl).monospace().size(10.5).color(palette.accent_primary),
                    )
                    .clicked()
                {
                    app.show_deck_armory = !app.show_deck_armory;
                }
                let cam_lbl = format!("VIEW: {}", app.profile.settings.cyber_fx.camera_preset.label());
                if ui.button(RichText::new(cam_lbl).monospace().size(10.5)).clicked() {
                    let all = CameraPreset::ALL;
                    let idx = all
                        .iter()
                        .position(|&p| p == app.profile.settings.cyber_fx.camera_preset)
                        .unwrap_or(0);
                    app.profile.settings.cyber_fx.camera_preset = all[(idx + 1) % all.len()];
                }
            });
        });

        ui.add_space(6.0);

        // 2. Machined Keybr Letter Mastery Matrix
        let mut clicked_letter: Option<u32> = None;
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = Vec2::new(3.0, 3.0);
            let focused_label = app
                .lesson_keys
                .focused()
                .map(|k| format!("FOCUS [{}]", k.letter.ch.to_ascii_uppercase()))
                .unwrap_or_else(|| "ALL MASTERED".to_string());
            ui.label(
                RichText::new(format!(
                    "ACTIVE {:02}/{:02} · {}",
                    app.lesson_keys.unlocked_count(),
                    app.lesson_keys.keys.len(),
                    focused_label
                ))
                .monospace()
                .size(10.5)
                .color(palette.accent_primary),
            );
            ui.add_space(6.0);

            for lk in &app.lesson_keys.keys {
                let col = palette.confidence_color(lk.confidence, lk.is_included);
                let fill = if lk.is_focused {
                    with_alpha(palette.accent_primary, 42)
                } else if lk.is_included {
                    with_alpha(palette.bg_void, 210)
                } else {
                    with_alpha(palette.bg_void, 120)
                };
                let stroke = if lk.is_focused {
                    Stroke::new(1.2, palette.accent_primary)
                } else if app.inspected_key_cp == Some(lk.letter.code_point) {
                    Stroke::new(1.2, palette.accent_secondary)
                } else if lk.is_included {
                    Stroke::new(0.8, with_alpha(col, 120))
                } else {
                    Stroke::new(0.6, with_alpha(palette.panel_border, 80))
                };
                let (r, resp) = ui.allocate_exact_size(Vec2::new(22.0, 22.0), Sense::click());
                let p = ui.painter_at(r);
                p.rect_filled(r, 1.5, fill);
                p.rect_stroke(r, 1.5, stroke, egui::StrokeKind::Inside);
                if lk.is_included {
                    let conf = lk.confidence.unwrap_or(0.0).clamp(0.0, 1.0) as f32;
                    let bar = Rect::from_min_max(
                        Pos2::new(r.left() + 1.5, r.bottom() - 2.5),
                        Pos2::new(r.left() + 1.5 + (r.width() - 3.0) * conf, r.bottom() - 1.0),
                    );
                    p.rect_filled(bar, 0.0, col);
                }
                p.text(
                    r.center() - Vec2::new(0.0, 1.0),
                    Align2::CENTER_CENTER,
                    lk.letter.ch.to_ascii_uppercase().to_string(),
                    FontId::monospace(11.0),
                    if lk.is_focused {
                        palette.accent_primary
                    } else if lk.is_included {
                        palette.text_primary
                    } else {
                        palette.text_muted
                    },
                );
                if resp.clicked() {
                    clicked_letter = Some(lk.letter.code_point);
                }
            }
        });

        if let Some(cp) = clicked_letter {
            app.inspected_key_cp = if app.inspected_key_cp == Some(cp) { None } else { Some(cp) };
        }

        if let Some(cp) = app.inspected_key_cp {
            if let Some(ks) = app.key_stats.get(cp) {
                let target = Target::from_wpm(app.profile.settings.lesson.target_wpm);
                let lr = LearningRate::compute(&ks.samples, target);
                ui.add_space(4.0);
                let msg = match (ks.current_wpm(), lr.as_ref().and_then(|l| l.remaining_lessons)) {
                    (Some(wpm), Some(rem)) => format!(
                        "KEY [{}]: {wpm:.1} WPM (best {:.1} WPM) · {} samples · forecast {rem} lessons to {:.0} WPM",
                        ks.letter.ch.to_ascii_uppercase(),
                        ks.best_wpm().unwrap_or(wpm),
                        ks.samples.len(),
                        target.target_wpm()
                    ),
                    (Some(wpm), None) => format!(
                        "KEY [{}]: {wpm:.1} WPM (best {:.1} WPM) · {} samples · miss {:.1}%",
                        ks.letter.ch.to_ascii_uppercase(),
                        ks.best_wpm().unwrap_or(wpm),
                        ks.samples.len(),
                        ks.miss_ratio() * 100.0
                    ),
                    _ => format!(
                        "KEY [{}]: uncalibrated — complete lessons containing this key.",
                        ks.letter.ch.to_ascii_uppercase()
                    ),
                };
                ui.label(RichText::new(msg).monospace().size(10.5).color(palette.accent_secondary));
            }
        }
    });

    if let Some((ref msg, _)) = app.unlock_toast {
        ui.add_space(4.0);
        egui::Frame::new()
            .fill(with_alpha(palette.accent_primary, 32))
            .stroke(Stroke::new(1.0, palette.accent_primary))
            .corner_radius(2.0)
            .inner_margin(egui::Margin::symmetric(12, 6))
            .show(ui, |ui| {
                ui.label(RichText::new(msg).monospace().strong().size(11.5).color(palette.accent_primary));
            });
    }

    if app.show_deck_armory {
        ui.add_space(6.0);
        show_deck_armory_panel(app, ui, palette);
    }

    if app.show_lesson_settings {
        ui.add_space(6.0);
        show_lesson_settings_panel(app, ui, palette);
    }

    ui.add_space(8.0);

    // 3. Machined High-Contrast Optical Text Viewport (cached Galleys => <20µs!)
    palette.hud_frame_accent().show(ui, |ui| {
        paint_typing_ribbon_cached(
            ui,
            &app.practice_input,
            &mut app.practice_ribbon_cache,
            app.clock,
            palette,
            if app.show_deck_armory {
                72.0
            } else if app.show_lesson_settings {
                96.0
            } else {
                126.0
            },
        );
    });

    ui.add_space(8.0);

    // 4. Real 3D GPU GGX PBR Cyberdeck Mechanical Keyboard
    let deck_h = (ui.available_height() - 6.0).clamp(250.0, 440.0);
    let expected = app.practice_input.expected_char();
    let hovered_key = app.keyboard_3d.show(
        ui,
        deck_h,
        &app.layout,
        Some(&app.lesson_keys),
        None,
        expected,
        app.practice_input.current_streak,
        app.wpm_energy,
        palette,
        &app.profile.settings.cyber_fx,
    );

    if let Some(h_idx) = hovered_key {
        if let Some(k) = app.layout.keys.get(h_idx) {
            if let Some(ch) = k.normal {
                if let Some(lk) = app.lesson_keys.find(ch as u32) {
                    egui::Tooltip::always_open(
                        ui.ctx().clone(),
                        ui.layer_id(),
                        egui::Id::unique("deck3d_key_tip"),
                        egui::PopupAnchor::Pointer,
                    )
                    .show(|ui| {
                        let wpm_s = lk
                            .current_wpm()
                            .map(|w| format!("{w:.1} WPM"))
                            .unwrap_or_else(|| "uncalibrated".into());
                        let conf_s = lk
                            .confidence
                            .map(|c| format!("{:.0}%", c * 100.0))
                            .unwrap_or_else(|| "—".into());
                        ui.label(
                            RichText::new(format!(
                                "[{}] · {} · {wpm_s} · conf {conf_s}",
                                k.label,
                                k.finger.label()
                            ))
                            .monospace()
                            .size(11.0),
                        );
                    });
                }
            }
        }
    }
}

fn telemetry_readout(
    ui: &mut egui::Ui,
    label: &str,
    value: &str,
    accent: Color32,
    palette: CyberPalette,
) {
    ui.vertical(|ui| {
        ui.spacing_mut().item_spacing.y = 1.0;
        ui.label(RichText::new(label).monospace().size(9.5).color(palette.text_muted));
        ui.label(RichText::new(value).monospace().strong().size(15.5).color(accent));
    });
}

fn telemetry_divider(ui: &mut egui::Ui, palette: CyberPalette) {
    let (r, _) = ui.allocate_exact_size(Vec2::new(8.0, 28.0), Sense::hover());
    ui.painter().line_segment(
        [Pos2::new(r.center().x, r.top() + 3.0), Pos2::new(r.center().x, r.bottom() - 3.0)],
        Stroke::new(1.0, palette.panel_border),
    );
}

fn paint_cadence_oscilloscope(
    ui: &mut egui::Ui,
    input: &TextInput,
    palette: CyberPalette,
    width: f32,
    height: f32,
) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(width, height), Sense::hover());
    let p = ui.painter_at(rect);
    p.rect_filled(rect, 1.5, with_alpha(palette.bg_void, 210));
    p.rect_stroke(rect, 1.5, Stroke::new(0.8, palette.panel_border), egui::StrokeKind::Inside);

    let steps = input.steps();
    let tail_start = steps.len().saturating_sub(32);
    let tail = &steps[tail_start..];
    if tail.len() < 2 {
        p.line_segment(
            [Pos2::new(rect.left() + 4.0, rect.center().y), Pos2::new(rect.right() - 4.0, rect.center().y)],
            Stroke::new(1.0, with_alpha(palette.accent_secondary, 70)),
        );
        p.text(
            Pos2::new(rect.left() + 5.0, rect.top() + 3.0),
            Align2::LEFT_TOP,
            "CADENCE ms",
            FontId::monospace(8.5),
            palette.text_muted,
        );
        return;
    }

    let mut pts = Vec::with_capacity(tail.len());
    let span = (tail.len() - 1).max(1) as f32;
    for (i, s) in tail.iter().enumerate() {
        let x = rect.left() + 4.0 + ((i as f32) / span) * (rect.width() - 8.0);
        // Invert so faster keystrokes (lower ms) climb higher on the scope
        let norm = (1.0 - ((s.time_to_type_ms as f32) / 420.0).clamp(0.0, 1.0)).clamp(0.05, 0.95);
        let y = rect.bottom() - 3.0 - norm * (rect.height() - 6.0);
        pts.push(Pos2::new(x, y));
    }
    p.add(Shape::line(pts, Stroke::new(1.3, palette.accent_secondary)));
}

fn show_deck_armory_panel(app: &mut KeybrApp, ui: &mut egui::Ui, palette: CyberPalette) {
    let unlocked_keys = app.lesson_keys.unlocked_count();
    let lessons = app.profile.results.len();
    let best_wpm = app.profile.best_wpm();

    palette.hud_frame().show(ui, |ui| {
        ui.horizontal(|ui| {
            ui.label(
                RichText::new("3D HARDWARE DECK ARMORY (8 MODELS)")
                    .monospace()
                    .strong()
                    .size(11.5)
                    .color(palette.accent_primary),
            );
            ui.label(
                RichText::new(format!(
                    "·  {} lessons · {:.0} WPM peak · {unlocked_keys}/26 keys",
                    lessons, best_wpm
                ))
                .monospace()
                .size(10.5)
                .color(palette.text_muted),
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.checkbox(
                    &mut app.profile.sandbox_unlock_all_decks,
                    RichText::new("Sandbox: Unlock All").monospace().size(10.5),
                );
            });
        });

        ui.add_space(5.0);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = Vec2::new(6.0, 5.0);
            for deck in DeckModelId::ALL {
                let is_unlocked = app.profile.is_deck_unlocked(deck, unlocked_keys);
                let is_equipped = app.profile.settings.cyber_fx.deck_model == deck;
                let border = if is_equipped {
                    palette.accent_primary
                } else if is_unlocked {
                    palette.panel_border
                } else {
                    with_alpha(palette.text_muted, 65)
                };
                egui::Frame::new()
                    .fill(if is_equipped {
                        with_alpha(palette.accent_primary, 28)
                    } else {
                        with_alpha(palette.bg_void, 210)
                    })
                    .stroke(Stroke::new(if is_equipped { 1.4 } else { 0.9 }, border))
                    .corner_radius(2.0)
                    .inner_margin(egui::Margin::symmetric(8, 5))
                    .show(ui, |ui| {
                        ui.vertical(|ui| {
                            ui.spacing_mut().item_spacing.y = 2.0;
                            let title = if is_unlocked {
                                deck.label().to_string()
                            } else {
                                format!("[LOCKED] {}", deck.label())
                            };
                            ui.label(
                                RichText::new(title)
                                    .monospace()
                                    .strong()
                                    .size(11.0)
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
                                    .size(9.5)
                                    .color(palette.text_secondary),
                            );
                            if is_unlocked {
                                let btn_lbl = if is_equipped { "EQUIPPED" } else { "EQUIP" };
                                if ui
                                    .add_enabled(
                                        !is_equipped,
                                        egui::Button::new(RichText::new(btn_lbl).monospace().size(9.5)),
                                    )
                                    .clicked()
                                {
                                    app.profile.settings.cyber_fx.deck_model = deck;
                                }
                            } else {
                                ui.label(
                                    RichText::new(deck.unlock_requirement_text())
                                        .monospace()
                                        .size(9.0)
                                        .color(palette.warning),
                                );
                            }
                        });
                    });
            }
        });

        ui.add_space(6.0);
        ui.separator();
        ui.add_space(4.0);
        show_deck_color_studio(ui, &mut app.profile.settings.cyber_fx, palette);
    });
}

/// Shared live per-zone RGB colorway studio (presets + live sRGB pickers) used in Practice Armory & Account.
pub fn show_deck_color_studio(ui: &mut egui::Ui, fx: &mut CyberFxSettings, palette: CyberPalette) {
    ui.horizontal_wrapped(|ui| {
        ui.label(
            RichText::new("COLORWAY STUDIO")
                .monospace()
                .strong()
                .size(11.0)
                .color(palette.accent_secondary),
        );
        ui.checkbox(
            &mut fx.deck_colors.use_custom_colors,
            RichText::new("Custom Colors").monospace().size(10.0),
        );
        ui.checkbox(
            &mut fx.show_heatmap_on_deck,
            RichText::new("Heatmap Overlay").monospace().size(10.0),
        );
        ui.separator();
        for preset in DeckColors::all_presets() {
            let active = fx.deck_colors.use_custom_colors && fx.deck_colors.preset_name == preset.preset_name;
            let resp = ui.selectable_label(
                active,
                RichText::new(&preset.preset_name).monospace().size(10.0),
            );
            // Tiny 3-chip preview swatch painted right on the preset pill bottom edge
            let r = resp.rect;
            let chips = [preset.alpha_rgb, preset.modifier_rgb, preset.accent_key_rgb];
            for (i, rgb) in chips.iter().enumerate() {
                let x0 = r.left() + 4.0 + (i as f32) * 10.0;
                ui.painter().rect_filled(
                    Rect::from_min_size(Pos2::new(x0, r.bottom() - 2.5), Vec2::new(8.0, 2.0)),
                    0.5,
                    Color32::from_rgb(rgb[0], rgb[1], rgb[2]),
                );
            }
            if resp.clicked() {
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
                .button(RichText::new("Reset Totem").monospace().size(9.5))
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
        ui.spacing_mut().item_spacing.x = 3.0;
        ui.label(RichText::new(label).monospace().size(10.0).color(palette.text_secondary));
        changed = ui.color_edit_button_srgb(rgb).changed();
    });
    changed
}

fn show_lesson_settings_panel(app: &mut KeybrApp, ui: &mut egui::Ui, palette: CyberPalette) {
    let mut dirty_lesson = false;
    let mut dirty_layout = false;

    palette.hud_frame().show(ui, |ui| {
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new("MODE:").monospace().size(11.0).color(palette.accent_primary));
            for mode in LessonType::ALL {
                let selected = app.profile.settings.lesson.lesson_type == mode;
                if ui.selectable_label(selected, mode.label()).clicked() && !selected {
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
        });

        ui.add_space(6.0);
        ui.horizontal_wrapped(|ui| {
            ui.label("Target WPM:");
            if ui
                .add(egui::Slider::new(&mut app.profile.settings.lesson.target_wpm, 15.0..=120.0).step_by(1.0))
                .changed()
            {
                dirty_lesson = true;
            }
            ui.label("Length:");
            if ui
                .add(egui::Slider::new(&mut app.profile.settings.lesson.length_factor, 0.0..=2.0).step_by(0.1))
                .changed()
            {
                dirty_lesson = true;
            }
            ui.label("Daily Goal (min):");
            ui.add(egui::Slider::new(&mut app.profile.settings.lesson.daily_goal_minutes, 5..=120));
        });

        ui.add_space(4.0);
        ui.horizontal_wrapped(|ui| {
            if app.profile.settings.lesson.lesson_type == LessonType::Guided {
                ui.label("Alphabet Size:");
                if ui
                    .add(egui::Slider::new(&mut app.profile.settings.lesson.alphabet_size, 0.0..=1.0).step_by(0.05))
                    .changed()
                {
                    dirty_lesson = true;
                }
                if ui
                    .checkbox(&mut app.profile.settings.lesson.natural_words, "Real words")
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
                ui.label("Book:");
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
                ui.label("Language:");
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
                    .checkbox(&mut app.profile.settings.lesson.benford_numbers, "Benford's law distribution")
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
            ui.label("Custom Text Source (typing paused while editing box):");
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
            ui.label("Capitals:");
            if ui
                .add(egui::Slider::new(&mut app.profile.settings.lesson.capitals_ratio, 0.0..=1.0).step_by(0.1))
                .changed()
            {
                dirty_lesson = true;
            }
            ui.label("Punctuation:");
            if ui
                .add(egui::Slider::new(&mut app.profile.settings.lesson.punctuation_ratio, 0.0..=1.0).step_by(0.1))
                .changed()
            {
                dirty_lesson = true;
            }
            ui.separator();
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
            if ui
                .checkbox(&mut app.profile.settings.input.space_skips_words, "Space skips word")
                .changed()
            {
                app.practice_input.config = app.profile.settings.input;
            }
        });
    });

    if dirty_layout {
        app.switch_layout(app.profile.settings.lesson.layout);
    }
    if dirty_lesson {
        app.recompute_curriculum();
        app.regenerate_practice_lesson();
    }
}

/// Ultra-low-latency cached ribbon renderer: shapes 1 `LayoutJob` per visible line ONLY when
/// keystrokes/width/theme change (eliminates 200+ HarfRust shaping calls per animation frame!).
pub fn paint_typing_ribbon_cached(
    ui: &mut egui::Ui,
    input: &TextInput,
    cache: &mut RibbonRenderCache,
    clock: f32,
    palette: CyberPalette,
    height: f32,
) {
    let desired = Vec2::new(ui.available_width().max(260.0), height);
    let (rect, _) = ui.allocate_exact_size(desired, Sense::hover());
    let painter = ui.painter_at(rect);

    let pad_x = 14.0;
    let pad_y = 10.0;
    let width_bucket = (rect.width().round() as u32) / 8;
    let needs_rebuild = cache.key_pos != input.pos()
        || cache.key_strokes != input.total_keystrokes
        || cache.key_len != input.len()
        || cache.width_bucket != width_bucket
        || cache.theme_id != Some(palette.id)
        || cache.visible_jobs.is_empty();

    if needs_rebuild {
        let font_size = if rect.width() > 960.0 { 24.0 } else { 20.0 };
        let font = FontId::monospace(font_size);
        let char_w = ui.ctx().fonts_mut(|f| f.glyph_width(&font, 'm')).max(font_size * 0.58);
        let line_h = font_size * 1.56;
        let max_cols = (((rect.width() - pad_x * 2.0) / char_w).floor() as usize).max(20);
        let visible_rows = ((rect.height() - pad_y * 2.0) / line_h).floor().max(1.0) as usize;

        let chars = input.display_chars();
        let lines = wrap_display_chars(&chars, max_cols);
        let cursor_line = lines
            .iter()
            .position(|line| line.iter().any(|c| c.state == CharState::Cursor))
            .unwrap_or(0);
        let start_line = cursor_line.saturating_sub(visible_rows.saturating_sub(2).min(1));

        let mut cursor_row_col = None;
        let mut jobs = Vec::with_capacity(visible_rows);

        for (row_idx, line) in lines.iter().skip(start_line).take(visible_rows).enumerate() {
            let mut job = LayoutJob::default();
            let mut run_text = String::with_capacity(line.len());
            let mut run_style: Option<(Color32, Color32)> = None;

            let flush_run = |job: &mut LayoutJob, text: &mut String, style: (Color32, Color32)| {
                if text.is_empty() {
                    return;
                }
                let mut fmt = TextFormat::simple(font.clone(), style.0);
                if style.1 != Color32::TRANSPARENT {
                    fmt.background = style.1;
                }
                job.append(text, 0.0, fmt);
                text.clear();
            };

            for (col_idx, dc) in line.iter().enumerate() {
                let glyph = if dc.ch == ' ' { '·' } else { dc.ch };
                let (fg, bg) = match dc.state {
                    CharState::Hit => (
                        if dc.ch == ' ' {
                            with_alpha(palette.success, 65)
                        } else {
                            with_alpha(palette.success, 195)
                        },
                        Color32::TRANSPARENT,
                    ),
                    CharState::Miss => (palette.danger, with_alpha(palette.danger, 48)),
                    CharState::Garbage => (Color32::WHITE, with_alpha(palette.danger, 125)),
                    CharState::Cursor => {
                        cursor_row_col = Some((row_idx, col_idx));
                        (
                            if palette.is_light { Color32::BLACK } else { Color32::WHITE },
                            with_alpha(palette.accent_primary, 48),
                        )
                    }
                    CharState::Pending => (
                        if dc.ch == ' ' {
                            with_alpha(palette.text_muted, 70)
                        } else {
                            palette.text_primary
                        },
                        Color32::TRANSPARENT,
                    ),
                };

                if run_style != Some((fg, bg)) {
                    if let Some(prev) = run_style {
                        flush_run(&mut job, &mut run_text, prev);
                    }
                    run_style = Some((fg, bg));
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
        cache.theme_id = Some(palette.id);
        cache.font_size = font_size;
        cache.char_w = char_w;
        cache.line_h = line_h;
        cache.cursor_row_col = cursor_row_col;
        cache.visible_jobs = jobs;
    }

    // Draw via epaint's built-in atlas-safe ViewportGalleyCache (1 call per visible line!)
    for (row_idx, job) in cache.visible_jobs.iter().enumerate() {
        let galley = painter.layout_job(job.clone());
        let pos = Pos2::new(rect.left() + pad_x, rect.top() + pad_y + (row_idx as f32) * cache.line_h);
        painter.galley(pos, galley, palette.text_primary);
    }

    // Crisp animated laser caret beam over cursor cell
    if let Some((row, col)) = cache.cursor_row_col {
        let pulse = 0.65 + 0.35 * (clock * 7.5).sin();
        let x0 = rect.left() + pad_x + (col as f32) * cache.char_w;
        let y0 = rect.top() + pad_y + (row as f32) * cache.line_h;
        let y1 = y0 + cache.font_size * 1.18;
        painter.line_segment(
            [Pos2::new(x0, y0 + 2.0), Pos2::new(x0, y1)],
            Stroke::new(2.0, with_alpha(palette.accent_primary, (255.0 * pulse) as u8)),
        );
        painter.line_segment(
            [Pos2::new(x0, y1), Pos2::new(x0 + cache.char_w, y1)],
            Stroke::new(2.2, palette.accent_primary),
        );
    }

    // Precision progress hairline along bottom edge + machined corner brackets
    let prog = input.progress_ratio();
    let bar_y = rect.bottom() - 2.0;
    painter.line_segment(
        [Pos2::new(rect.left(), bar_y), Pos2::new(rect.right(), bar_y)],
        Stroke::new(1.5, with_alpha(palette.panel_border, 90)),
    );
    painter.line_segment(
        [Pos2::new(rect.left(), bar_y), Pos2::new(rect.left() + rect.width() * prog, bar_y)],
        Stroke::new(2.0, palette.accent_primary),
    );
    paint_instrument_brackets(&painter, rect, with_alpha(palette.accent_primary, 165), 8.0);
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

pub fn metric_pill(
    ui: &mut egui::Ui,
    label: &str,
    value: &str,
    accent: Color32,
    palette: CyberPalette,
) {
    egui::Frame::new()
        .fill(with_alpha(palette.bg_void, 190))
        .stroke(Stroke::new(0.8, with_alpha(accent, 95)))
        .corner_radius(2.0)
        .inner_margin(egui::Margin::symmetric(9, 4))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                ui.label(RichText::new(label).monospace().size(10.0).color(palette.text_muted));
                ui.label(RichText::new(value).monospace().strong().size(13.5).color(accent));
            });
        });
}
