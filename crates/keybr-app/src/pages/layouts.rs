//! Interactive Keyboard Layouts Comparator:
//! Centered `SHELL_MAX_W` scroll shell, unboxed 3D key frequency heatmap, equalized 2-column
//! ergonomic metrics + finger workload cards, and full-width 8-layout comparison matrix.

use egui::RichText;
use keybr_engine::keyboard::{
    Finger, KeyboardLayout, LayoutId, analyze_layout_ngrams, analyze_layout_text,
};

use crate::app::KeybrApp;
use crate::charts::paint_neon_bar;
use crate::theme::{CyberPalette, SHELL_MAX_W, card_frame, centered_scroll_page, responsive_bar};

pub fn show(app: &mut KeybrApp, ui: &mut egui::Ui, palette: CyberPalette) {
    let use_custom = !app.layout_compare_text.trim().is_empty();
    let ng1 = app.model.table.ngram1();
    let ng2 = app.model.table.ngram2();

    let all_analyses: Vec<(LayoutId, KeyboardLayout, keybr_engine::keyboard::LayoutStats)> =
        LayoutId::ALL
            .iter()
            .map(|&id| {
                let kb = KeyboardLayout::build(id);
                let stats = if use_custom {
                    analyze_layout_text(&kb, &app.layout_compare_text)
                } else {
                    analyze_layout_ngrams(&kb, &ng1, &ng2)
                };
                (id, kb, stats)
            })
            .collect();

    let selected_entry = all_analyses
        .iter()
        .find(|(id, _, _)| *id == app.layout_preview_id)
        .unwrap_or(&all_analyses[0]);

    centered_scroll_page(ui, app.page, SHELL_MAX_W, |ui| {
        // 1. Clean separated Header + Layout Picker + Corpus Input
        card_frame(ui, palette.hud_frame(), |ui| {
            responsive_bar(
                ui,
                560.0,
                |ui| {
                    ui.label(
                        RichText::new("Keyboard layouts").font(crate::theme::ui_semibold(14.0)).color(palette.text_primary),
                    );
                },
                |ui, _| {
                    if ui
                        .button(
                            RichText::new("Use this layout").size(12.0)
                                .color(palette.accent_primary),
                        )
                        .clicked()
                    {
                        app.switch_layout(app.layout_preview_id);
                        app.recompute_curriculum();
                        app.regenerate_practice_lesson();
                    }
                },
            );

            ui.add_space(6.0);
            ui.horizontal_wrapped(|ui| {
                for id in LayoutId::ALL {
                    if ui
                        .selectable_label(
                            app.layout_preview_id == id,
                            RichText::new(id.name()).monospace().size(11.5),
                        )
                        .clicked()
                    {
                        app.layout_preview_id = id;
                    }
                }
            });

            ui.add_space(6.0);
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(if use_custom {
                        "Corpus: Custom Text"
                    } else {
                        "Corpus: Built-in English Bigrams"
                    })
                    .monospace()
                    .size(11.0)
                    .color(palette.accent_secondary),
                );
                ui.add(
                    egui::TextEdit::singleline(&mut app.layout_compare_text)
                        .desired_width(ui.available_width().max(200.0))
                        .hint_text("Optional: paste custom prose or code to analyze layout heat live..."),
                );
            });
            ui.add_space(6.0);
            ui.separator();
            ui.add_space(4.0);
            crate::pages::practice::show_keymap_loader_controls(app, ui, palette);
        });

        ui.add_space(10.0);

        // 2. Unboxed Centered 3D Key Frequency Heatmap (with live custom keymap layers when loaded!)
        ui.vertical_centered(|ui| {
            ui.label(
                RichText::new(format!(
                    "Key frequency · {}",
                    selected_entry.0.name().to_uppercase()
                ))
                .monospace()
                .size(11.5)
                .color(palette.text_secondary),
            );
        });
        if crate::pages::practice::show_keymap_layer_bar(app, ui, palette, 1.0) {
            ui.add_space(4.0);
        }
        app.keyboard_3d.show_with_keymap(
            ui,
            280.0,
            &selected_entry.1,
            None,
            Some(&selected_entry.2.key_heat),
            None,
            0,
            0.30,
            palette,
            &app.profile.settings.cyber_fx,
            0.0,
            false,
            app.profile.active_keymap(),
            app.keymap_layer_override,
        );

        ui.add_space(10.0);

        // 3. Equalized Side-by-side Metrics + Finger Workload cards
        ui.columns(2, |cols| {
            card_frame(&mut cols[0], palette.hud_frame(), |ui| {
                ui.set_min_height(216.0);
                let st = &selected_entry.2;
                ui.label(
                    RichText::new(format!("{} metrics", selected_entry.0.name().to_uppercase()))
                        .monospace()
                        .strong()
                        .size(12.0)
                        .color(palette.accent_secondary),
                );
                ui.add_space(8.0);
                paint_neon_bar(ui, "Home Row", &format!("{:.1}%", st.home_row_ratio * 100.0), st.home_row_ratio as f32, palette.success, palette);
                paint_neon_bar(ui, "Top Row", &format!("{:.1}%", st.top_row_ratio * 100.0), st.top_row_ratio as f32, palette.accent_secondary, palette);
                paint_neon_bar(ui, "Bottom Row", &format!("{:.1}%", st.bottom_row_ratio * 100.0), st.bottom_row_ratio as f32, palette.warning, palette);
                paint_neon_bar(ui, "Hand Alternation", &format!("{:.1}%", st.hand_switch_ratio * 100.0), st.hand_switch_ratio as f32, palette.accent_primary, palette);
                paint_neon_bar(ui, "Finger Switch", &format!("{:.1}%", st.finger_switch_ratio * 100.0), st.finger_switch_ratio as f32, palette.success, palette);
                paint_neon_bar(ui, "Same-Finger Bigram", &format!("{:.2}%", st.same_finger_bigram_ratio * 100.0), (st.same_finger_bigram_ratio * 5.0) as f32, palette.danger, palette);
                paint_neon_bar(
                    ui,
                    "Left / Right Split",
                    &format!("{:.0}% / {:.0}%", st.left_hand_ratio * 100.0, (1.0 - st.left_hand_ratio) * 100.0),
                    st.left_hand_ratio as f32,
                    palette.accent_tertiary,
                    palette,
                );
            });

            card_frame(&mut cols[1], palette.hud_frame(), |ui| {
                ui.set_min_height(216.0);
                ui.label(
                    RichText::new("Finger workload").font(crate::theme::ui_semibold(14.0)).color(palette.text_primary),
                );
                ui.add_space(8.0);
                let fingers = [
                    (Finger::LeftPinky, 0),
                    (Finger::LeftRing, 1),
                    (Finger::LeftMiddle, 2),
                    (Finger::LeftIndex, 3),
                    (Finger::RightIndex, 6),
                    (Finger::RightMiddle, 7),
                    (Finger::RightRing, 8),
                    (Finger::RightPinky, 9),
                ];
                let max_f = selected_entry
                    .2
                    .finger_loads
                    .iter()
                    .copied()
                    .fold(0.01f64, f64::max);
                for (f, slot) in fingers {
                    let load = selected_entry.2.finger_loads[slot];
                    paint_neon_bar(
                        ui,
                        f.label(),
                        &format!("{:.1}%", load * 100.0),
                        (load / max_f) as f32,
                        crate::keyboard_3d::finger_color(f, palette),
                        palette,
                    );
                }
            });
        });

        ui.add_space(12.0);

        // 4. Full-width 8-Layout Comparison Matrix spanning SHELL_MAX_W cleanly
        card_frame(ui, palette.hud_frame(), |ui| {
            ui.label(
                RichText::new("Compare layouts").font(crate::theme::ui_semibold(14.0)).color(palette.text_primary),
            );
            ui.add_space(8.0);
            let width = ui.available_width();
            let compact = width < 760.0;
            let headers = if compact {
                ["Layout", "Home", "Top", "Bottom", "Alternation", "Same finger", "Travel"]
            } else {
                ["Layout", "Home row", "Top row", "Bottom row", "Hand alternation", "Same finger", "Avg travel"]
            };
            let column = (width - 112.0) / 6.0;
            let (header, _) = ui.allocate_exact_size(egui::vec2(width, 22.0), egui::Sense::hover());
            for (i, title) in headers.iter().enumerate() {
                let (pos, align) = if i == 0 {
                    (header.left_center() + egui::vec2(8.0, 0.0), egui::Align2::LEFT_CENTER)
                } else {
                    (header.right_center() - egui::vec2(8.0 + column * (6 - i) as f32, 0.0), egui::Align2::RIGHT_CENTER)
                };
                ui.painter().text(pos, align, title, crate::theme::ui_font(11.5), palette.text_secondary);
            }
            for (id, _, st) in &all_analyses {
                let selected = *id == app.layout_preview_id;
                let row = crate::theme::selection_row(ui, width, id.name(), selected, palette);
                if row.clicked() {
                    app.layout_preview_id = *id;
                }
                let rect = row.rect;
                let p = ui.painter();
                p.text(rect.left_center() + egui::vec2(8.0, 0.0), egui::Align2::LEFT_CENTER,
                    id.name(), crate::theme::ui_medium(12.0),
                    if selected { palette.accent_primary } else { palette.text_primary });
                let values = [
                    format!("{:.1}%", st.home_row_ratio * 100.0),
                    format!("{:.1}%", st.top_row_ratio * 100.0),
                    format!("{:.1}%", st.bottom_row_ratio * 100.0),
                    format!("{:.1}%", st.hand_switch_ratio * 100.0),
                    format!("{:.2}%", st.same_finger_bigram_ratio * 100.0),
                    format!("{:.3}u", st.avg_travel_units),
                ];
                for (i, value) in values.iter().enumerate() {
                    p.text(rect.right_center() - egui::vec2(8.0 + column * (5 - i) as f32, 0.0),
                        egui::Align2::RIGHT_CENTER, value, crate::theme::mono_font(12.0), palette.text_primary);
                }
            }
        });
    });
}
