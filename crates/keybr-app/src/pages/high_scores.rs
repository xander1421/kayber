//! Local High Scores / Hall of Fame filterable by Layout, Mode, and Sort (Score vs Net WPM).

use egui::RichText;
use keybr_engine::keyboard::LayoutId;
use keybr_engine::result::TextKind;

use crate::app::KeybrApp;
use crate::theme::{CyberPalette, SHELL_MAX_W, card_frame, centered_scroll_page, responsive_bar};

pub fn show(app: &mut KeybrApp, ui: &mut egui::Ui, palette: CyberPalette) {
    let now_unix = app.now_unix_ms();
    let today_day = (now_unix + app.tz_offset_ms).div_euclid(86_400_000);

    centered_scroll_page(ui, app.page, SHELL_MAX_W, |ui| {
        card_frame(ui, palette.hud_frame(), |ui| {
            responsive_bar(
                ui,
                840.0,
                |ui| {
                    ui.label(
                        RichText::new("Personal bests").font(crate::theme::ui_semibold(14.0)).color(palette.text_primary),
                    );
                    ui.separator();
                    ui.label(RichText::new("Layout:").monospace().size(11.0).color(palette.text_secondary));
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

                    ui.label(RichText::new("Mode:").monospace().size(11.0).color(palette.text_secondary));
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
                },
                |ui, _| {
                    ui.selectable_value(
                        &mut app.hs_sort_by_wpm,
                        true,
                        RichText::new("Sort by speed").size(12.0),
                    );
                    ui.selectable_value(
                        &mut app.hs_sort_by_wpm,
                        false,
                        RichText::new("Sort by score").size(12.0),
                    );
                },
            );
        });

        ui.add_space(12.0);

        let mut filtered: Vec<_> = app
            .profile
            .high_scores
            .iter()
            .filter(|e| app.hs_filter_layout.map(|l| l == e.layout).unwrap_or(true))
            .filter(|e| app.hs_filter_mode.map(|m| m == e.mode).unwrap_or(true))
            .collect();
        if app.hs_sort_by_wpm {
            filtered.sort_by(|a, b| {
                b.wpm
                    .partial_cmp(&a.wpm)
                    .unwrap_or(std::cmp::Ordering::Equal)
            });
        }
        filtered.truncate(50);

        card_frame(ui, palette.hud_frame(), |ui| {
            if filtered.is_empty() {
                ui.add_space(20.0);
                ui.vertical_centered(|ui| {
                    ui.label(
                        RichText::new("No recorded scores matching these filters yet.")
                            .monospace()
                            .size(12.5)
                            .color(palette.text_primary),
                    );
                    ui.add_space(4.0);
                    ui.label(
                        RichText::new("Complete a Practice burst, Typing Test, or Cyber-Race to claim #1.")
                            .monospace()
                            .size(11.0)
                            .color(palette.text_secondary),
                    );
                });
                ui.add_space(20.0);
            } else {
                let compact = ui.available_width() < 840.0;
                let col_w = ((ui.available_width() - 196.0) / 9.0).max(38.0);
                let player_w = if compact { 84.0 } else { 128.0 };
                egui::ScrollArea::horizontal().show(ui, |ui| {
                    egui::Grid::new(("highscores_table", compact))
                        .spacing(egui::vec2(8.0, 6.0))
                        .striped(true)
                        .min_col_width(col_w)
                        .show(ui, |ui| {
                            for hdr in [
                                "Rank", "Player", "Mode", "Layout", "WPM", "Accuracy", "Consistency", "Score",
                                "When",
                            ] {
                                ui.label(RichText::new(hdr).size(11.5).color(palette.text_muted));
                            }
                            ui.end_row();

                            for (idx, e) in filtered.iter().enumerate() {
                                let rank_col = match idx {
                                    0 => palette.accent_primary,
                                    1 => palette.accent_secondary,
                                    2 => palette.accent_tertiary,
                                    _ => palette.text_secondary,
                                };
                                let entry_day = (e.timestamp_ms + app.tz_offset_ms).div_euclid(86_400_000);
                                let days_ago = (today_day - entry_day).max(0);
                                let when = if days_ago == 0 {
                                    "Today".to_string()
                                } else {
                                    format!("-{days_ago}d")
                                };
                                let consist = e
                                    .consistency
                                    .map(|c| format!("{c:.0}%"))
                                    .unwrap_or_else(|| "—".to_string());

                                ui.label(RichText::new(format!("#{}", idx + 1)).monospace().strong().color(rank_col));
                                ui.add_sized(
                                    [player_w, 20.0],
                                    egui::Label::new(RichText::new(&e.player_name).size(12.0)).truncate(),
                                ).on_hover_text(&e.player_name);
                                ui.label(RichText::new(e.mode.label()).size(12.0));
                                ui.label(RichText::new(e.layout.name()).size(12.0));
                                ui.label(RichText::new(format!("{:.1}", e.wpm)).monospace().strong().color(palette.success));
                                ui.label(RichText::new(format!("{:.1}%", e.accuracy * 100.0)).monospace());
                                ui.label(RichText::new(consist).monospace().color(palette.text_secondary));
                                ui.label(RichText::new(format!("{:.0}", e.score)).monospace().color(palette.accent_primary));
                                ui.label(RichText::new(when).monospace().color(palette.text_muted));
                                ui.end_row();
                            }
                        });
                });
            }
        });
    });
}
