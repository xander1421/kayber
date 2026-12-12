//! Local High Scores / Hall of Fame filterable by Layout, Mode, and Sort (Score vs Net WPM).

use egui::RichText;
use keybr_engine::keyboard::LayoutId;
use keybr_engine::result::TextKind;

use crate::app::KeybrApp;
use crate::theme::{CyberPalette, SHELL_MAX_W, card_frame, centered_scroll_page, responsive_bar};

pub fn show(app: &mut KeybrApp, ui: &mut egui::Ui, palette: CyberPalette) {
    let now_unix = app.now_unix_ms();
    let today_day = (now_unix + app.tz_offset_ms).div_euclid(86_400_000);

    centered_scroll_page(ui, SHELL_MAX_W, |ui| {
        card_frame(ui, palette.hud_frame(), |ui| {
            responsive_bar(
                ui,
                840.0,
                |ui| {
                    ui.label(
                        RichText::new("LOCAL HALL OF FAME · PERSONAL BESTS")
                            .monospace()
                            .strong()
                            .size(14.0)
                            .color(palette.accent_primary),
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
                        RichText::new("SORT: WPM").monospace().size(10.5),
                    );
                    ui.selectable_value(
                        &mut app.hs_sort_by_wpm,
                        false,
                        RichText::new("SORT: SCORE").monospace().size(10.5),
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
                let col_w = ((ui.available_width() - 64.0) / 9.0).max(76.0);
                egui::Grid::new("highscores_table")
                    .striped(true)
                    .min_col_width(col_w)
                    .show(ui, |ui| {
                        for hdr in [
                            "RANK", "PLAYER", "MODE", "LAYOUT", "WPM", "ACC", "CONSIST.", "SCORE",
                            "WHEN",
                        ] {
                            ui.label(RichText::new(hdr).monospace().size(10.5).color(palette.text_muted));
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
                                "TODAY".to_string()
                            } else {
                                format!("-{days_ago}d")
                            };
                            let consist = e
                                .consistency
                                .map(|c| format!("{c:.0}%"))
                                .unwrap_or_else(|| "—".to_string());

                            ui.label(RichText::new(format!("#{}", idx + 1)).monospace().strong().color(rank_col));
                            ui.label(RichText::new(&e.player_name).monospace());
                            ui.label(RichText::new(e.mode.label()).monospace().color(palette.accent_secondary));
                            ui.label(RichText::new(e.layout.name()).monospace());
                            ui.label(RichText::new(format!("{:.1}", e.wpm)).monospace().strong().color(palette.success));
                            ui.label(RichText::new(format!("{:.1}%", e.accuracy * 100.0)).monospace());
                            ui.label(RichText::new(consist).monospace().color(palette.text_secondary));
                            ui.label(RichText::new(format!("{:.0}", e.score)).monospace().color(palette.accent_primary));
                            ui.label(RichText::new(when).monospace().color(palette.text_muted));
                            ui.end_row();
                        }
                    });
            }
        });
    });
}
