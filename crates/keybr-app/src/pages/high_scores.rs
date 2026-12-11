//! Local High Scores / Hall of Fame filterable by Layout and Mode.

use egui::RichText;
use keybr_engine::keyboard::LayoutId;
use keybr_engine::result::TextKind;

use crate::app::KeybrApp;
use crate::theme::CyberPalette;

pub fn show(app: &mut KeybrApp, ui: &mut egui::Ui, palette: CyberPalette) {
    egui::ScrollArea::vertical().show(ui, |ui| {
        palette.hud_frame().show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.label(
                    RichText::new("LOCAL HALL OF FAME  ·  PERSONAL BESTS")
                        .monospace()
                        .strong()
                        .size(15.0)
                        .color(palette.accent_primary),
                );
                ui.separator();
                ui.label("Layout:");
                egui::ComboBox::from_id_salt("hs_layout_filter")
                    .selected_text(
                        app.hs_filter_layout
                            .map(|l| l.name())
                            .unwrap_or("All Layouts"),
                    )
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut app.hs_filter_layout, None, "All Layouts");
                        for id in LayoutId::ALL {
                            ui.selectable_value(&mut app.hs_filter_layout, Some(id), id.name());
                        }
                    });

                ui.label("Mode:");
                egui::ComboBox::from_id_salt("hs_mode_filter")
                    .selected_text(app.hs_filter_mode.map(|m| m.label()).unwrap_or("All Modes"))
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut app.hs_filter_mode, None, "All Modes");
                        for m in [
                            TextKind::Generated,
                            TextKind::Natural,
                            TextKind::Code,
                            TextKind::Numbers,
                            TextKind::TypingTest,
                            TextKind::CyberRace,
                        ] {
                            ui.selectable_value(&mut app.hs_filter_mode, Some(m), m.label());
                        }
                    });
            });
        });

        ui.add_space(10.0);

        let filtered: Vec<_> = app
            .profile
            .high_scores
            .iter()
            .filter(|e| app.hs_filter_layout.map(|l| l == e.layout).unwrap_or(true))
            .filter(|e| app.hs_filter_mode.map(|m| m == e.mode).unwrap_or(true))
            .take(50)
            .collect();

        palette.hud_frame().show(ui, |ui| {
            if filtered.is_empty() {
                ui.label(
                    RichText::new("No recorded scores matching these filters yet. Complete a Practice lesson, Typing Test, or Cyber-Race to claim #1.")
                        .color(palette.text_secondary),
                );
            } else {
                egui::Grid::new("highscores_table")
                    .striped(true)
                    .min_col_width(96.0)
                    .show(ui, |ui| {
                        for hdr in ["RANK", "PLAYER", "MODE", "LAYOUT", "WPM", "ACCURACY", "SCORE", "CHARS"] {
                            ui.label(RichText::new(hdr).monospace().size(11.0).color(palette.text_muted));
                        }
                        ui.end_row();

                        for (idx, e) in filtered.iter().enumerate() {
                            let rank_col = match idx {
                                0 => palette.accent_primary,
                                1 => palette.accent_secondary,
                                2 => palette.accent_tertiary,
                                _ => palette.text_secondary,
                            };
                            ui.label(RichText::new(format!("#{}", idx + 1)).monospace().strong().color(rank_col));
                            ui.label(RichText::new(&e.player_name).monospace());
                            ui.label(RichText::new(e.mode.label()).monospace().color(palette.accent_secondary));
                            ui.label(RichText::new(e.layout.name()).monospace());
                            ui.label(RichText::new(format!("{:.1}", e.wpm)).monospace().strong().color(palette.success));
                            ui.label(RichText::new(format!("{:.1}%", e.accuracy * 100.0)).monospace());
                            ui.label(RichText::new(format!("{:.0}", e.score)).monospace().color(palette.accent_primary));
                            ui.label(RichText::new(format!("{}", e.length)).monospace().color(palette.text_muted));
                            ui.end_row();
                        }
                    });
            }
        });
    });
}
