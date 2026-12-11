//! Interactive Keyboard Layouts Comparator:
//! Compares all 8 cleanroom layouts (QWERTY US/UK, Dvorak, Colemak, Colemak-DH, Workman,
//! AZERTY, QWERTZ) with real unigram/bigram/SFB/hand-alternation/travel metrics & 3D heatmap.

use egui::RichText;
use keybr_engine::keyboard::{
    Finger, KeyboardLayout, LayoutId, analyze_layout_ngrams, analyze_layout_text,
};

use crate::app::KeybrApp;
use crate::charts::paint_neon_bar;
use crate::theme::CyberPalette;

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

    egui::ScrollArea::vertical().show(ui, |ui| {
        palette.hud_frame().show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.label(
                    RichText::new("KEYBOARD LAYOUT ERGONOMICS ANALYZER")
                        .monospace()
                        .strong()
                        .size(15.0)
                        .color(palette.accent_primary),
                );
                ui.separator();
                for id in LayoutId::ALL {
                    if ui
                        .selectable_label(app.layout_preview_id == id, id.name())
                        .clicked()
                    {
                        app.layout_preview_id = id;
                    }
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui
                        .button(RichText::new("ACTIVATE THIS LAYOUT").monospace().size(11.5))
                        .clicked()
                    {
                        app.switch_layout(app.layout_preview_id);
                        app.recompute_curriculum();
                        app.regenerate_practice_lesson();
                    }
                });
            });

            ui.add_space(6.0);
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(if use_custom {
                        "Corpus: Custom Text"
                    } else {
                        "Corpus: Built-in English Phonetic Bigrams"
                    })
                    .monospace()
                    .size(11.0)
                    .color(palette.accent_secondary),
                );
                ui.add(
                    egui::TextEdit::singleline(&mut app.layout_compare_text)
                        .desired_width(ui.available_width().max(200.0))
                        .hint_text("Optional: paste custom prose or code here to analyze layout heat live..."),
                );
            });
        });

        ui.add_space(8.0);

        // 3D Live Frequency Heatmap on Cyberdeck Keyboard
        palette.hud_frame_accent().show(ui, |ui| {
            ui.label(
                RichText::new(format!(
                    "3D KEY FREQUENCY HEATMAP  ·  {}",
                    selected_entry.0.name()
                ))
                .monospace()
                .size(12.0)
                .color(palette.accent_primary),
            );
            app.keyboard_3d.show(
                ui,
                275.0,
                &selected_entry.1,
                None,
                Some(&selected_entry.2.key_heat),
                None,
                0,
                0.35,
                palette,
                &app.profile.settings.cyber_fx,
            );
        });

        ui.add_space(8.0);

        // Side-by-side Finger Workload + Detailed Ergonomic Gauges
        ui.columns(2, |cols| {
            palette.hud_frame().show(&mut cols[0], |ui| {
                let st = &selected_entry.2;
                ui.label(
                    RichText::new(format!("{} METRICS", selected_entry.0.name()))
                        .monospace()
                        .size(12.0)
                        .color(palette.accent_secondary),
                );
                ui.add_space(6.0);
                paint_neon_bar(
                    ui,
                    "Home Row",
                    &format!("{:.1}%", st.home_row_ratio * 100.0),
                    st.home_row_ratio as f32,
                    palette.success,
                    palette,
                );
                paint_neon_bar(
                    ui,
                    "Top Row",
                    &format!("{:.1}%", st.top_row_ratio * 100.0),
                    st.top_row_ratio as f32,
                    palette.accent_secondary,
                    palette,
                );
                paint_neon_bar(
                    ui,
                    "Bottom Row",
                    &format!("{:.1}%", st.bottom_row_ratio * 100.0),
                    st.bottom_row_ratio as f32,
                    palette.warning,
                    palette,
                );
                paint_neon_bar(
                    ui,
                    "Hand Alternation",
                    &format!("{:.1}%", st.hand_switch_ratio * 100.0),
                    st.hand_switch_ratio as f32,
                    palette.accent_primary,
                    palette,
                );
                paint_neon_bar(
                    ui,
                    "Finger Switch",
                    &format!("{:.1}%", st.finger_switch_ratio * 100.0),
                    st.finger_switch_ratio as f32,
                    palette.success,
                    palette,
                );
                paint_neon_bar(
                    ui,
                    "Same-Finger Bigram",
                    &format!("{:.2}%", st.same_finger_bigram_ratio * 100.0),
                    (st.same_finger_bigram_ratio * 5.0) as f32,
                    palette.danger,
                    palette,
                );
                paint_neon_bar(
                    ui,
                    "Left / Right Split",
                    &format!("{:.0}% / {:.0}%", st.left_hand_ratio * 100.0, (1.0 - st.left_hand_ratio) * 100.0),
                    st.left_hand_ratio as f32,
                    palette.accent_tertiary,
                    palette,
                );
            });

            palette.hud_frame().show(&mut cols[1], |ui| {
                ui.label(
                    RichText::new("FINGER WORKLOAD DISTRIBUTION")
                        .monospace()
                        .size(12.0)
                        .color(palette.accent_secondary),
                );
                ui.add_space(6.0);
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

        ui.add_space(8.0);

        // Full 8-Layout Comparison Matrix Table
        palette.hud_frame().show(ui, |ui| {
            ui.label(
                RichText::new("ALL 8 LAYOUTS COMPARISON MATRIX")
                    .monospace()
                    .size(12.0)
                    .color(palette.accent_primary),
            );
            ui.add_space(6.0);
            egui::Grid::new("layouts_compare_grid")
                .striped(true)
                .min_col_width(92.0)
                .show(ui, |ui| {
                    for hdr in [
                        "LAYOUT",
                        "HOME ROW",
                        "TOP ROW",
                        "BOTTOM ROW",
                        "HAND ALT",
                        "SFB (LOWER=BETTER)",
                        "AVG TRAVEL (u)",
                    ] {
                        ui.label(RichText::new(hdr).monospace().size(10.5).color(palette.text_muted));
                    }
                    ui.end_row();

                    for (id, _, st) in &all_analyses {
                        let highlight = *id == app.layout_preview_id;
                        let name_col = if highlight {
                            palette.accent_primary
                        } else {
                            palette.text_primary
                        };
                        if ui
                            .selectable_label(highlight, RichText::new(id.name()).monospace().color(name_col))
                            .clicked()
                        {
                            app.layout_preview_id = *id;
                        }
                        ui.label(RichText::new(format!("{:.1}%", st.home_row_ratio * 100.0)).monospace().color(palette.success));
                        ui.label(RichText::new(format!("{:.1}%", st.top_row_ratio * 100.0)).monospace());
                        ui.label(RichText::new(format!("{:.1}%", st.bottom_row_ratio * 100.0)).monospace());
                        ui.label(RichText::new(format!("{:.1}%", st.hand_switch_ratio * 100.0)).monospace().color(palette.accent_secondary));
                        ui.label(RichText::new(format!("{:.2}%", st.same_finger_bigram_ratio * 100.0)).monospace().color(palette.accent_tertiary));
                        ui.label(RichText::new(format!("{:.3}u", st.avg_travel_units)).monospace());
                        ui.end_row();
                    }
                });
        });
    });
}
