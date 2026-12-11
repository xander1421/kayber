//! Local Account, Storage Export/Import (JSON + compact binary .kbr),
//! Theme & Cyberpunk 3D FX Tuner, and Configurable Web Ad Slots (`970x90` + `160x600`).

use egui::RichText;
use keybr_engine::result::{decode_results_binary, encode_results_binary};
use keybr_engine::settings::{CameraPreset, DeckModelId, SpeedUnit, ThemeId};
use keybr_engine::storage::ProfileState;

use crate::app::KeybrApp;
use crate::theme::CyberPalette;

pub fn show(app: &mut KeybrApp, ui: &mut egui::Ui, palette: CyberPalette) {
    let mut ads_changed = false;

    egui::ScrollArea::vertical().show(ui, |ui| {
        ui.columns(2, |cols| {
            // Left Column: Identity, Theme, Cyberpunk 3D FX
            palette.hud_frame().show(&mut cols[0], |ui| {
                ui.label(
                    RichText::new("IDENTITY & VISUAL WORLD")
                        .monospace()
                        .strong()
                        .size(13.5)
                        .color(palette.accent_primary),
                );
                ui.add_space(6.0);

                ui.horizontal(|ui| {
                    ui.label("Player Handle:");
                    ui.text_edit_singleline(&mut app.profile.settings.player_name);
                });

                ui.horizontal(|ui| {
                    ui.label("Speed Unit:");
                    ui.selectable_value(&mut app.profile.settings.speed_unit, SpeedUnit::Wpm, "WPM");
                    ui.selectable_value(&mut app.profile.settings.speed_unit, SpeedUnit::Cpm, "CPM");
                });

                ui.add_space(6.0);
                ui.label(RichText::new("Theme Palette:").monospace().color(palette.accent_secondary));
                ui.horizontal_wrapped(|ui| {
                    for theme in ThemeId::ALL {
                        ui.selectable_value(&mut app.profile.settings.theme, theme, theme.label());
                    }
                });

                ui.add_space(8.0);
                ui.label(
                    RichText::new("CYBERPUNK 2077 3D ENGINE & FX")
                        .monospace()
                        .strong()
                        .size(12.5)
                        .color(palette.accent_secondary),
                );
                let fx = &mut app.profile.settings.cyber_fx;
                ui.checkbox(&mut fx.gpu_shader_bg, "GPU GLSL Cybergrid & Night City Horizon Shader");
                ui.horizontal(|ui| {
                    ui.label("FX Intensity:");
                    ui.add(egui::Slider::new(&mut fx.fx_intensity, 0.0..=1.0));
                });
                ui.horizontal_wrapped(|ui| {
                    ui.checkbox(&mut fx.particles, "3D Spark Particles");
                    ui.checkbox(&mut fx.shockwaves, "Shockwave Rings");
                    ui.checkbox(&mut fx.camera_recoil, "Keystroke Recoil");
                    ui.checkbox(&mut fx.error_glitch, "Error Chromatic Glitch");
                    ui.checkbox(&mut fx.finger_guides, "Holo Finger Guide Arcs");
                    ui.checkbox(&mut fx.show_heatmap_on_deck, "Confidence Heatmap on 3D Deck");
                    ui.checkbox(&mut fx.sound_enabled, "WebAudio Synth Clicks");
                });
                ui.horizontal_wrapped(|ui| {
                    ui.label("Camera Preset:");
                    for preset in CameraPreset::ALL {
                        ui.selectable_value(&mut fx.camera_preset, preset, preset.label());
                    }
                });
                let unlocked_keys = app.lesson_keys.unlocked_count();
                ui.add_space(4.0);
                ui.horizontal_wrapped(|ui| {
                    ui.label("3D Hardware Deck:");
                    for deck in DeckModelId::ALL {
                        let ok = app.profile.is_deck_unlocked(deck, unlocked_keys);
                        ui.add_enabled_ui(ok, |ui| {
                            ui.selectable_value(&mut app.profile.settings.cyber_fx.deck_model, deck, deck.label());
                        });
                    }
                });
                ui.checkbox(
                    &mut app.profile.sandbox_unlock_all_decks,
                    "Sandbox Mode: Unlock all 8 3D hardware decks immediately",
                );
                ui.add_space(6.0);
                crate::pages::practice::show_deck_color_studio(
                    ui,
                    &mut app.profile.settings.cyber_fx,
                    palette,
                );
            });

            // Right Column: Configurable Web Ad Banner Slots (matching keybr.com)
            palette.hud_frame().show(&mut cols[1], |ui| {
                ui.label(
                    RichText::new("WEB AD SLOTS CONFIG (KEYBR.COM LAYOUT)")
                        .monospace()
                        .strong()
                        .size(13.5)
                        .color(palette.accent_primary),
                );
                ui.add_space(4.0);
                ui.label(
                    RichText::new("Matches keybr.com's exact 970×90 top banner + 160×600 left sidebar inventory. Pluggable provider script on WebAssembly; toggleable locally anytime.")
                        .size(11.5)
                        .color(palette.text_secondary),
                );
                ui.add_space(6.0);

                let ads = &mut app.profile.settings.ads;
                ads_changed |= ui.checkbox(&mut ads.enabled, "Enable Ad Banner Slots").changed();
                ui.add_enabled_ui(ads.enabled, |ui| {
                    ads_changed |= ui
                        .checkbox(&mut ads.top_banner_970x90, "Top Leaderboard Slot (970×90)")
                        .changed();
                    ads_changed |= ui
                        .checkbox(&mut ads.left_sidebar_160x600, "Left Skyscraper Slot (160×600)")
                        .changed();
                    ads_changed |= ui
                        .checkbox(
                            &mut ads.show_placeholder_in_local_mode,
                            "Show web preview banner when no ad network script is configured",
                        )
                        .changed();
                    ui.checkbox(
                        &mut ads.show_desktop_preview,
                        "Preview ad slots inside native Desktop window",
                    );
                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        ui.label("Top Slot ID:");
                        ads_changed |= ui.text_edit_singleline(&mut ads.top_slot_id).changed();
                    });
                    ui.horizontal(|ui| {
                        ui.label("Left Slot ID:");
                        ads_changed |= ui.text_edit_singleline(&mut ads.left_slot_id).changed();
                    });
                    ui.horizontal(|ui| {
                        ui.label("Provider Script URL:");
                        ads_changed |= ui
                            .add(
                                egui::TextEdit::singleline(&mut ads.provider_script_url)
                                    .hint_text("Optional https://... ad loader script for web deploy"),
                            )
                            .changed();
                    });
                });
            });
        });

        ui.add_space(10.0);

        // Local Data Export / Import (JSON + Compact Binary .kbr Hex) & Reset
        palette.hud_frame().show(ui, |ui| {
            ui.label(
                RichText::new("LOCAL STORAGE  ·  EXPORT / IMPORT (JSON & COMPACT .KBR BINARY)")
                    .monospace()
                    .strong()
                    .size(13.5)
                    .color(palette.accent_secondary),
            );
            ui.add_space(6.0);
            ui.horizontal_wrapped(|ui| {
                if ui.button("Export Full Profile JSON").clicked() {
                    match app.profile.to_json_pretty() {
                        Ok(j) => {
                            app.io_buffer = j;
                            app.io_status = format!(
                                "Exported {} results as JSON ({} bytes).",
                                app.profile.results.len(),
                                app.io_buffer.len()
                            );
                        }
                        Err(e) => app.io_status = format!("Export failed: {e}"),
                    }
                }
                if ui.button("Export Results Binary (.kbr hex)").clicked() {
                    let raw = encode_results_binary(&app.profile.results);
                    app.io_buffer = bytes_to_hex(&raw);
                    app.io_status = format!(
                        "Encoded {} results into {} binary bytes (.kbr hex).",
                        app.profile.results.len(),
                        raw.len()
                    );
                }
                if ui.button("Import JSON / .kbr Hex").clicked() {
                    let trimmed = app.io_buffer.trim();
                    if trimmed.starts_with('{') {
                        match ProfileState::from_json(trimmed) {
                            Ok(loaded) => {
                                app.profile = loaded;
                                app.switch_layout(app.profile.settings.lesson.layout);
                                app.recompute_curriculum();
                                app.regenerate_practice_lesson();
                                app.io_status = format!(
                                    "Imported full profile ({} results).",
                                    app.profile.results.len()
                                );
                            }
                            Err(e) => app.io_status = format!("JSON import error: {e}"),
                        }
                    } else if let Some(raw) = hex_to_bytes(trimmed) {
                        match decode_results_binary(&raw) {
                            Ok(results) => {
                                let n = results.len();
                                for r in results {
                                    app.profile.record_result(r);
                                }
                                app.recompute_curriculum();
                                app.io_status = format!("Imported {n} results from .kbr binary payload.");
                            }
                            Err(e) => app.io_status = format!(".kbr decode error: {e}"),
                        }
                    } else {
                        app.io_status = "Paste valid JSON (starting with '{') or .kbr hex payload.".into();
                    }
                }
                if ui
                    .button(RichText::new("Reset All Progress").color(palette.danger))
                    .clicked()
                {
                    app.profile.results.clear();
                    app.profile.high_scores.clear();
                    app.profile.best_ghost = None;
                    app.recompute_curriculum();
                    app.regenerate_practice_lesson();
                    app.io_status = "All local results cleared.".into();
                }
            });

            if !app.io_status.is_empty() {
                ui.add_space(4.0);
                ui.label(RichText::new(&app.io_status).monospace().color(palette.accent_primary));
            }

            ui.add_space(6.0);
            ui.add(
                egui::TextEdit::multiline(&mut app.io_buffer)
                    .code_editor()
                    .desired_rows(6)
                    .desired_width(f32::INFINITY)
                    .hint_text("Exported JSON / .kbr hex appears here, or paste a backup to import..."),
            );
        });
    });

    if ads_changed {
        app.sync_web_ads_bridge();
    }
}

fn bytes_to_hex(bytes: &[u8]) -> String {
    let mut s = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        use std::fmt::Write;
        let _ = write!(&mut s, "{b:02x}");
    }
    s
}

fn hex_to_bytes(hex: &str) -> Option<Vec<u8>> {
    let clean: String = hex.chars().filter(|c| !c.is_whitespace()).collect();
    if clean.len() < 16 || !clean.len().is_multiple_of(2) {
        return None;
    }
    let mut out = Vec::with_capacity(clean.len() / 2);
    for i in (0..clean.len()).step_by(2) {
        let byte = u8::from_str_radix(&clean[i..i + 2], 16).ok()?;
        out.push(byte);
    }
    Some(out)
}
