//! Main Practice cockpit:
//! - Ultra-legible holographic typing prompt ribbon with laser caret (never jitters on errors)
//! - Live WPM / Accuracy / Score / Streak / Daily Goal HUD
//! - Keybr adaptive letter mastery strip with click-to-inspect learning rate
//! - Full interactive 3D Cyberpunk Mechanical Cyberdeck Keyboard
//! - Inline collapsible Lesson Settings panel supporting all 6 keybr lesson modes

use egui::{Align2, Color32, FontId, Pos2, Rect, RichText, Sense, Stroke, Vec2};
use keybr_engine::corpus::{CodeLanguage, public_domain_books};
use keybr_engine::keyboard::LayoutId;
use keybr_engine::lesson::{LearningRate, LessonType, Target};
use keybr_engine::settings::CameraPreset;
use keybr_engine::text_input::{CharState, DisplayChar, TextInput};

use crate::app::KeybrApp;
use crate::theme::{CyberPalette, with_alpha};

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

    // 1. Compact Telemetry Strip + Quick Controls
    palette.hud_frame().show(ui, |ui| {
        ui.horizontal_wrapped(|ui| {
            metric_pill(
                ui,
                unit.label(),
                &format!("{display_speed:.1}"),
                palette.accent_secondary,
                palette,
            );
            metric_pill(
                ui,
                "ACCURACY",
                &format!("{live_acc:.1}%"),
                if live_acc >= 96.0 {
                    palette.success
                } else if live_acc >= 90.0 {
                    palette.warning
                } else {
                    palette.danger
                },
                palette,
            );
            metric_pill(
                ui,
                "STREAK",
                &format!("{}x", app.practice_input.current_streak),
                palette.accent_primary,
                palette,
            );
            metric_pill(
                ui,
                "SCORE",
                &format!("{:.0}", app.last_lesson_score),
                palette.accent_tertiary,
                palette,
            );
            metric_pill(
                ui,
                "DAILY GOAL",
                &format!(
                    "{:.0}% ({}m/{}m)",
                    (daily_ratio * 100.0).min(999.0),
                    daily_ms / 60_000,
                    app.profile.settings.lesson.daily_goal_minutes
                ),
                if daily_ratio >= 1.0 {
                    palette.success
                } else {
                    palette.accent_secondary
                },
                palette,
            );

            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let settings_btn = ui.selectable_label(
                    app.show_lesson_settings,
                    RichText::new("LESSON CONFIG").monospace().size(11.5),
                );
                if settings_btn.clicked() {
                    app.show_lesson_settings = !app.show_lesson_settings;
                }
                if ui
                    .button(RichText::new("NEW LESSON [TAB]").monospace().size(11.5))
                    .clicked()
                {
                    app.regenerate_practice_lesson();
                }
                // Quick camera angle cycle
                let cam_lbl = format!("CAM: {}", app.profile.settings.cyber_fx.camera_preset.label());
                if ui.button(RichText::new(cam_lbl).monospace().size(11.0)).clicked() {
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

        // 2. Adaptive Keybr Letter Mastery Strip
        let mut clicked_letter: Option<u32> = None;
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = Vec2::new(4.0, 4.0);
            let focused_label = app
                .lesson_keys
                .focused()
                .map(|k| format!("FOCUS '{}'", k.letter.ch.to_ascii_uppercase()))
                .unwrap_or_else(|| "ALL MASTERED".to_string());
            ui.label(
                RichText::new(format!(
                    "KEYS {}/{}  ·  {}",
                    app.lesson_keys.unlocked_count(),
                    app.lesson_keys.keys.len(),
                    focused_label
                ))
                .monospace()
                .size(11.0)
                .color(palette.accent_primary),
            );
            ui.add_space(6.0);

            for lk in &app.lesson_keys.keys {
                let col = palette.confidence_color(lk.confidence, lk.is_included);
                let fill = if lk.is_focused {
                    with_alpha(palette.accent_primary, 52)
                } else if lk.is_included {
                    with_alpha(col, 34)
                } else {
                    with_alpha(palette.key_locked, 150)
                };
                let stroke = if lk.is_focused {
                    Stroke::new(1.6, palette.accent_primary)
                } else if app.inspected_key_cp == Some(lk.letter.code_point) {
                    Stroke::new(1.5, palette.accent_secondary)
                } else if lk.is_included {
                    Stroke::new(1.0, with_alpha(col, 170))
                } else {
                    Stroke::new(0.8, with_alpha(palette.text_muted, 70))
                };
                let (r, resp) = ui.allocate_exact_size(Vec2::new(24.0, 24.0), Sense::click());
                let p = ui.painter_at(r);
                p.rect_filled(r, 3.0, fill);
                p.rect_stroke(r, 3.0, stroke, egui::StrokeKind::Inside);
                // Bottom confidence charge micro-bar
                if lk.is_included {
                    let conf = lk.confidence.unwrap_or(0.0).clamp(0.0, 1.0) as f32;
                    let bar = Rect::from_min_max(
                        Pos2::new(r.left() + 2.0, r.bottom() - 3.5),
                        Pos2::new(r.left() + 2.0 + (r.width() - 4.0) * conf, r.bottom() - 1.5),
                    );
                    p.rect_filled(bar, 1.0, col);
                }
                p.text(
                    r.center() - Vec2::new(0.0, 1.0),
                    Align2::CENTER_CENTER,
                    lk.letter.ch.to_ascii_uppercase().to_string(),
                    FontId::monospace(12.0),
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
                let tip = match (lk.current_wpm(), lk.confidence) {
                    (Some(w), Some(c)) => format!(
                        "'{}'  {w:.1} WPM  ({:.0}% confidence)  hits:{} misses:{}",
                        lk.letter.ch.to_ascii_uppercase(),
                        c * 100.0,
                        lk.total_hits,
                        lk.total_misses
                    ),
                    _ if lk.is_included => format!(
                        "'{}' unlocked — type to calibrate speed",
                        lk.letter.ch.to_ascii_uppercase()
                    ),
                    _ => format!(
                        "'{}' locked — reach target speed on active keys to unlock",
                        lk.letter.ch.to_ascii_uppercase()
                    ),
                };
                resp.on_hover_text(tip);
            }
        });

        if let Some(cp) = clicked_letter {
            if app.inspected_key_cp == Some(cp) {
                app.inspected_key_cp = None;
            } else {
                app.inspected_key_cp = Some(cp);
            }
        }

        // Inline learning-rate inspector when a letter pill is clicked
        if let Some(cp) = app.inspected_key_cp {
            if let Some(ks) = app.key_stats.get(cp) {
                let target = Target::from_wpm(app.profile.settings.lesson.target_wpm);
                let lr = LearningRate::compute(&ks.samples, target);
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    let msg = match (ks.current_wpm(), lr.as_ref().and_then(|l| l.remaining_lessons)) {
                        (Some(wpm), Some(rem)) => format!(
                            "INSPECT '{}': {wpm:.1} WPM (best {:.1} WPM) · {} samples · est. {rem} lessons to reach {:.0} WPM target",
                            ks.letter.ch.to_ascii_uppercase(),
                            ks.best_wpm().unwrap_or(wpm),
                            ks.samples.len(),
                            target.target_wpm()
                        ),
                        (Some(wpm), None) => format!(
                            "INSPECT '{}': {wpm:.1} WPM (best {:.1} WPM) · {} samples · miss rate {:.1}%",
                            ks.letter.ch.to_ascii_uppercase(),
                            ks.best_wpm().unwrap_or(wpm),
                            ks.samples.len(),
                            ks.miss_ratio() * 100.0
                        ),
                        _ => format!(
                            "INSPECT '{}': no timed samples yet — type lessons containing this key.",
                            ks.letter.ch.to_ascii_uppercase()
                        ),
                    };
                    ui.label(RichText::new(msg).monospace().size(11.0).color(palette.accent_secondary));
                });
            }
        }
    });

    // 3. Optional Collapsible Lesson Configuration Drawer
    if app.show_lesson_settings {
        ui.add_space(6.0);
        show_lesson_settings_panel(app, ui, palette);
    }

    ui.add_space(8.0);

    // 4. Holographic Typing Text Ribbon (high contrast, rock-solid non-shaking)
    palette.hud_frame_accent().show(ui, |ui| {
        paint_typing_ribbon(
            ui,
            &app.practice_input,
            app.clock,
            palette,
            if app.show_lesson_settings { 108.0 } else { 134.0 },
        );
    });

    ui.add_space(8.0);

    // 5. Full Interactive 3D Cyberpunk Mechanical Cyberdeck Keyboard
    let deck_h = (ui.available_height() - 10.0).clamp(240.0, 420.0);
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
                                "KEY [{}] · {} · {wpm_s} · conf {conf_s}",
                                k.label,
                                k.finger.label()
                            ))
                            .monospace()
                            .size(11.5),
                        );
                    });
                }
            }
        }
    }
}

fn show_lesson_settings_panel(app: &mut KeybrApp, ui: &mut egui::Ui, palette: CyberPalette) {
    let mut dirty_lesson = false;
    let mut dirty_layout = false;

    palette.hud_frame().show(ui, |ui| {
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new("MODE:").monospace().size(11.5).color(palette.accent_primary));
            for mode in LessonType::ALL {
                let selected = app.profile.settings.lesson.lesson_type == mode;
                if ui.selectable_label(selected, mode.label()).clicked() && !selected {
                    app.profile.settings.lesson.lesson_type = mode;
                    dirty_lesson = true;
                }
            }

            ui.separator();
            ui.label(RichText::new("LAYOUT:").monospace().size(11.5).color(palette.accent_secondary));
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

/// Shared razor-sharp monospace typing prompt renderer used by Practice, Typing Test, and Cyber-Race.
pub fn paint_typing_ribbon(
    ui: &mut egui::Ui,
    input: &TextInput,
    clock: f32,
    palette: CyberPalette,
    height: f32,
) {
    let desired = Vec2::new(ui.available_width().max(260.0), height);
    let (rect, _) = ui.allocate_exact_size(desired, Sense::hover());
    let painter = ui.painter_at(rect);

    let chars = input.display_chars();
    let font_size = if rect.width() > 960.0 { 25.0 } else { 21.0 };
    let font = FontId::monospace(font_size);
    let char_w = font_size * 0.62;
    let line_h = font_size * 1.52;
    let pad_x = 12.0;
    let pad_y = 8.0;
    let max_cols = (((rect.width() - pad_x * 2.0) / char_w).floor() as usize).max(20);

    // Word-aware wrapping so words never split mid-word across lines
    let lines = wrap_display_chars(&chars, max_cols);

    // Keep cursor line centered/visible if text spans more than visible rows
    let visible_rows = ((rect.height() - pad_y * 2.0) / line_h).floor().max(1.0) as usize;
    let cursor_line = lines
        .iter()
        .position(|line| line.iter().any(|c| c.state == CharState::Cursor))
        .unwrap_or(0);
    let start_line = cursor_line.saturating_sub(visible_rows.saturating_sub(2).min(1));

    for (row_offset, line) in lines.iter().skip(start_line).take(visible_rows).enumerate() {
        let y = rect.top() + pad_y + (row_offset as f32) * line_h;
        for (col, dc) in line.iter().enumerate() {
            let x = rect.left() + pad_x + (col as f32) * char_w;
            let cell = Rect::from_min_size(Pos2::new(x, y), Vec2::new(char_w, line_h * 0.88));
            let glyph = if dc.ch == ' ' { '·' } else { dc.ch };

            match dc.state {
                CharState::Hit => {
                    let c = if dc.ch == ' ' {
                        with_alpha(palette.success, 85)
                    } else {
                        with_alpha(palette.success, 215)
                    };
                    painter.text(cell.center(), Align2::CENTER_CENTER, glyph.to_string(), font.clone(), c);
                }
                CharState::Miss => {
                    painter.rect_filled(cell, 3.0, with_alpha(palette.danger, 62));
                    painter.text(
                        cell.center(),
                        Align2::CENTER_CENTER,
                        glyph.to_string(),
                        font.clone(),
                        palette.danger,
                    );
                }
                CharState::Garbage => {
                    painter.rect_filled(cell, 3.0, with_alpha(palette.danger, 120));
                    painter.text(
                        cell.center(),
                        Align2::CENTER_CENTER,
                        glyph.to_string(),
                        font.clone(),
                        Color32::WHITE,
                    );
                }
                CharState::Cursor => {
                    let pulse = 0.65 + 0.35 * (clock * 8.0).sin();
                    painter.rect_filled(
                        cell,
                        3.0,
                        with_alpha(palette.accent_primary, (72.0 * pulse) as u8),
                    );
                    // Razor-sharp cyber laser underline + left caret beam
                    painter.line_segment(
                        [Pos2::new(cell.left(), cell.bottom()), Pos2::new(cell.right(), cell.bottom())],
                        Stroke::new(2.8, palette.accent_primary),
                    );
                    painter.line_segment(
                        [Pos2::new(cell.left(), cell.top() + 2.0), Pos2::new(cell.left(), cell.bottom())],
                        Stroke::new(2.2, palette.accent_secondary),
                    );
                    painter.text(
                        cell.center(),
                        Align2::CENTER_CENTER,
                        glyph.to_string(),
                        font.clone(),
                        if palette.is_light { Color32::BLACK } else { Color32::WHITE },
                    );
                }
                CharState::Pending => {
                    let c = if dc.ch == ' ' {
                        with_alpha(palette.text_muted, 85)
                    } else {
                        palette.text_primary
                    };
                    painter.text(cell.center(), Align2::CENTER_CENTER, glyph.to_string(), font.clone(), c);
                }
            }
        }
    }

    // Thin progress bar along bottom edge of ribbon
    let prog = input.progress_ratio();
    let bar_y = rect.bottom() - 2.0;
    painter.line_segment(
        [Pos2::new(rect.left(), bar_y), Pos2::new(rect.right(), bar_y)],
        Stroke::new(2.0, with_alpha(palette.panel_border, 70)),
    );
    painter.line_segment(
        [
            Pos2::new(rect.left(), bar_y),
            Pos2::new(rect.left() + rect.width() * prog, bar_y),
        ],
        Stroke::new(2.5, palette.accent_secondary),
    );
}

fn wrap_display_chars(chars: &[DisplayChar], max_cols: usize) -> Vec<Vec<DisplayChar>> {
    let mut lines: Vec<Vec<DisplayChar>> = Vec::new();
    let mut current: Vec<DisplayChar> = Vec::new();
    let mut i = 0;

    while i < chars.len() {
        // Group next word including trailing space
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
        .fill(with_alpha(palette.bg_void, 165))
        .stroke(Stroke::new(1.0, with_alpha(accent, 110)))
        .corner_radius(4.0)
        .inner_margin(egui::Margin::symmetric(10, 5))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                ui.label(RichText::new(label).monospace().size(10.5).color(palette.text_muted));
                ui.label(RichText::new(value).monospace().strong().size(14.0).color(accent));
            });
        });
}
