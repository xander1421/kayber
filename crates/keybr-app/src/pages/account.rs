//! Local Account, Storage Export/Import (JSON + compact binary .kbr),
//! Theme, Learning/3D FX Tuner, Hardware Deck Color Studio, and Configurable Web Ad Slots.

use egui::RichText;
use keybr_engine::result::{decode_results_binary, encode_results_binary};
use keybr_engine::settings::{
    CameraPreset, CustomThemeColors, DeckModelId, SoundProfile, SpeedUnit, ThemeId,
};
use keybr_engine::storage::ProfileState;

use crate::app::KeybrApp;
use crate::theme::{CyberPalette, SHELL_MAX_W, card_frame, centered_scroll_page, paint_identicon};

pub fn show(app: &mut KeybrApp, ui: &mut egui::Ui, palette: CyberPalette) {
    #[cfg(target_arch = "wasm32")]
    let mut ads_changed = false;
    let mut preview_sound = false;

    centered_scroll_page(ui, SHELL_MAX_W, |ui| {
        // Rebalanced 2-column layout (matched heights, aligned egui::Grid forms)
        ui.columns(2, |cols| {
            // Left Column: Identity, Theme, Learning & 3D FX Tuner
            card_frame(&mut cols[0], palette.hud_frame(), |ui| {
                ui.set_min_height(430.0);
                ui.label(
                    RichText::new("IDENTITY & VISUAL WORLD")
                        .monospace()
                        .strong()
                        .size(13.0)
                        .color(palette.accent_primary),
                );
                ui.add_space(8.0);

                ui.horizontal(|ui| {
                    paint_identicon(ui, &app.profile.settings.player_name, 42.0, palette, 1.0);
                    egui::Grid::new("account_identity_grid")
                        .num_columns(2)
                        .spacing([12.0, 6.0])
                        .show(ui, |ui| {
                            ui.label(RichText::new("Player Handle:").monospace().size(11.5).color(palette.text_secondary));
                            ui.add(
                                egui::TextEdit::singleline(&mut app.profile.settings.player_name)
                                    .desired_width(195.0),
                            );
                            ui.end_row();

                            ui.label(RichText::new("Speed Unit:").monospace().size(11.5).color(palette.text_secondary));
                            ui.horizontal(|ui| {
                                ui.selectable_value(&mut app.profile.settings.speed_unit, SpeedUnit::Wpm, "WPM");
                                ui.selectable_value(&mut app.profile.settings.speed_unit, SpeedUnit::Cpm, "CPM");
                            });
                            ui.end_row();
                        });
                });

                ui.add_space(8.0);
                ui.label(RichText::new("THEME PALETTE").monospace().size(11.0).color(palette.accent_secondary));
                ui.add_space(4.0);
                ui.horizontal_wrapped(|ui| {
                    for theme in ThemeId::ALL {
                        ui.selectable_value(&mut app.profile.settings.theme, theme, theme.label());
                    }
                });
                if app.profile.settings.theme == ThemeId::Custom {
                    ui.add_space(6.0);
                    ui.horizontal_wrapped(|ui| {
                        let ct = &mut app.profile.settings.custom_theme;
                        ui.label(RichText::new("BG:").monospace().size(10.5));
                        ui.color_edit_button_srgb(&mut ct.bg_void_rgb);
                        ui.label(RichText::new("Panel:").monospace().size(10.5));
                        ui.color_edit_button_srgb(&mut ct.panel_bg_rgb);
                        ui.label(RichText::new("Primary:").monospace().size(10.5));
                        ui.color_edit_button_srgb(&mut ct.accent_primary_rgb);
                        ui.label(RichText::new("Secondary:").monospace().size(10.5));
                        ui.color_edit_button_srgb(&mut ct.accent_secondary_rgb);
                        ui.label(RichText::new("Text:").monospace().size(10.5));
                        ui.color_edit_button_srgb(&mut ct.text_primary_rgb);
                        if ui.button(RichText::new("Reset").monospace().size(10.0)).clicked() {
                            *ct = CustomThemeColors::default();
                        }
                    });
                }

                ui.add_space(10.0);
                ui.separator();
                ui.add_space(8.0);
                ui.label(
                    RichText::new("MOTOR-LEARNING & 3D ENGINE FX")
                        .monospace()
                        .strong()
                        .size(12.5)
                        .color(palette.accent_secondary),
                );
                ui.add_space(6.0);
                let fx = &mut app.profile.settings.cyber_fx;
                ui.horizontal(|ui| {
                    ui.label(RichText::new("FX Intensity:").monospace().size(11.0));
                    ui.add(egui::Slider::new(&mut fx.fx_intensity, 0.0..=1.0));
                });
                ui.add_space(4.0);
                ui.horizontal_wrapped(|ui| {
                    ui.checkbox(&mut fx.sound_enabled, "Tactile Synth Audio (Desktop + Web)");
                    ui.checkbox(&mut fx.flight_focus, "Flight Focus Dimming");
                    ui.checkbox(&mut fx.post_lesson_rest, "10s Micro-Consolidation Rest");
                    ui.checkbox(&mut fx.adaptive_scaffolding, "Fade Mastered Key Cues");
                    ui.checkbox(&mut fx.mastery_blank_caps, "Mastery Blank Keycaps");
                    ui.checkbox(&mut fx.finger_guides, "3D Holo Finger Guide Arcs");
                    ui.checkbox(&mut fx.gpu_shader_bg, "GPU Studio Backdrop Shader");
                    ui.checkbox(&mut fx.show_heatmap_on_deck, "Heatmap Overlay on Deck");
                    ui.checkbox(&mut fx.particles, "3D Spark Particles");
                    ui.checkbox(&mut fx.shockwaves, "Shockwave Rings");
                    ui.checkbox(&mut fx.camera_recoil, "Keystroke Camera Recoil");
                    ui.checkbox(&mut fx.error_glitch, "Error Peripheral Wash");
                });
                ui.add_space(6.0);
                ui.horizontal_wrapped(|ui| {
                    ui.label(RichText::new("Switch SFX:").monospace().size(11.0).color(palette.text_secondary));
                    for sp in SoundProfile::ALL {
                        if ui
                            .selectable_value(&mut fx.sound_profile, sp, sp.label())
                            .changed()
                        {
                            preview_sound = true;
                        }
                    }
                    if ui.button(RichText::new("TEST").monospace().size(10.5)).clicked() {
                        preview_sound = true;
                    }
                });
                ui.add_space(4.0);
                ui.horizontal_wrapped(|ui| {
                    ui.label(RichText::new("Camera:").monospace().size(11.0).color(palette.text_secondary));
                    for preset in CameraPreset::ALL {
                        ui.selectable_value(&mut fx.camera_preset, preset, preset.label());
                    }
                });
            });

            // Right Column: 3D Hardware Deck + Colorway Studio + Configurable Web Ad Slots
            cols[1].vertical(|ui| {
                card_frame(ui, palette.hud_frame(), |ui| {
                    ui.label(
                        RichText::new("3D HARDWARE DECKS & COLORWAY STUDIO")
                            .monospace()
                            .strong()
                            .size(13.0)
                            .color(palette.accent_primary),
                    );
                    ui.add_space(6.0);
                    ui.horizontal_wrapped(|ui| {
                        for deck in DeckModelId::ALL {
                            ui.selectable_value(
                                &mut app.profile.settings.cyber_fx.deck_model,
                                deck,
                                deck.label(),
                            );
                        }
                    });
                    ui.add_space(6.0);
                    crate::pages::practice::show_deck_color_studio(
                        ui,
                        &mut app.profile.settings.cyber_fx,
                        palette,
                    );
                });

                ui.add_space(10.0);

                #[cfg(target_arch = "wasm32")]
                card_frame(ui, palette.hud_frame(), |ui| {
                    ui.label(
                        RichText::new("WEB AD SLOTS CONFIG")
                            .monospace()
                            .strong()
                            .size(12.5)
                            .color(palette.accent_secondary),
                    );
                    ui.add_space(4.0);
                    ui.label(
                        RichText::new("Optional 970×90 top + 160×600 left slots on WebAssembly; off by default.")
                            .size(11.0)
                            .color(palette.text_secondary),
                    );
                    ui.add_space(6.0);

                    let ads = &mut app.profile.settings.ads;
                    ads_changed |= ui.checkbox(&mut ads.enabled, "Enable Ad Banner Slots").changed();
                    ui.add_enabled_ui(ads.enabled, |ui| {
                        ui.horizontal_wrapped(|ui| {
                            ads_changed |= ui
                                .checkbox(&mut ads.top_banner_970x90, "Top 970×90")
                                .changed();
                            ads_changed |= ui
                                .checkbox(&mut ads.left_sidebar_160x600, "Left 160×600")
                                .changed();
                            ads_changed |= ui
                                .checkbox(&mut ads.show_placeholder_in_local_mode, "Web local preview")
                                .changed();
                        });
                        ui.add_space(4.0);
                        egui::Grid::new("account_ads_grid")
                            .num_columns(2)
                            .spacing([10.0, 5.0])
                            .show(ui, |ui| {
                                ui.label(RichText::new("Top Slot ID:").monospace().size(11.0).color(palette.text_secondary));
                                ads_changed |= ui
                                    .add(egui::TextEdit::singleline(&mut ads.top_slot_id).desired_width(240.0))
                                    .changed();
                                ui.end_row();

                                ui.label(RichText::new("Left Slot ID:").monospace().size(11.0).color(palette.text_secondary));
                                ads_changed |= ui
                                    .add(egui::TextEdit::singleline(&mut ads.left_slot_id).desired_width(240.0))
                                    .changed();
                                ui.end_row();

                                ui.label(RichText::new("Provider URL:").monospace().size(11.0).color(palette.text_secondary));
                                ads_changed |= ui
                                    .add(
                                        egui::TextEdit::singleline(&mut ads.provider_script_url)
                                            .desired_width(240.0)
                                            .hint_text("Optional https://... ad loader script"),
                                    )
                                    .changed();
                                ui.end_row();
                            });
                    });
                });

                #[cfg(not(target_arch = "wasm32"))]
                card_frame(ui, palette.hud_frame(), |ui| {
                    ui.label(
                        RichText::new("RENDER & ENGINE DIAGNOSTICS")
                            .monospace()
                            .strong()
                            .size(12.5)
                            .color(palette.accent_secondary),
                    );
                    ui.add_space(6.0);
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing.x = 16.0;
                        ui.label(
                            RichText::new(format!(
                                "App CPU: {}",
                                crate::app::format_latency_us(app.display_cpu_us)
                            ))
                            .monospace()
                            .size(11.5)
                            .color(palette.text_primary),
                        );
                        ui.label(
                            RichText::new(format!(
                                "Key->KB GL: {}",
                                crate::app::format_latency_us(
                                    app.display_key_to_kb_us.unwrap_or(app.display_kb_gpu_us)
                                )
                            ))
                            .monospace()
                            .size(11.5)
                            .color(palette.text_primary),
                        );
                        ui.label(
                            RichText::new(format!(
                                "Key->Show: {}",
                                app.display_key_to_present_ms
                                    .map(|m| format!("{m:.2}ms"))
                                    .unwrap_or_else(|| "—".into())
                            ))
                            .monospace()
                            .size(11.5)
                            .color(palette.accent_secondary),
                        );
                        ui.label(
                            RichText::new(format!(
                                "GL draw: {} · {:.0} fps · Audio: 128f (2.7ms)",
                                crate::app::format_latency_us(app.display_gl_draw_us),
                                app.display_fps
                            ))
                            .monospace()
                            .size(11.0)
                            .color(palette.text_secondary),
                        );
                    });
                    ui.add_space(4.0);
                    ui.label(
                        RichText::new("Measures OS event -> app CPU -> 3D KB GL draw -> SwapBuffers present. Wireless BLE interval (7.5–15ms) & display scanout occur outside app clock.")
                            .size(10.5)
                            .color(palette.text_muted),
                    );
                });
            });
        });

        ui.add_space(12.0);

        // Local Data Export / Import (JSON + Compact Binary .kbr Hex) & Full Reset
        card_frame(ui, palette.hud_frame(), |ui| {
            ui.label(
                RichText::new("LOCAL STORAGE · EXPORT / IMPORT (JSON & COMPACT .KBR BINARY)")
                    .monospace()
                    .strong()
                    .size(13.0)
                    .color(palette.accent_secondary),
            );
            ui.add_space(8.0);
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
                        "Encoded {} results into {} binary bytes (.kbr v2 hex).",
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
                if app.pending_reset_confirm {
                    ui.label(
                        RichText::new("Erase all local history?")
                            .monospace()
                            .size(11.0)
                            .color(palette.danger),
                    );
                    if ui
                        .button(RichText::new("Confirm Reset").color(palette.danger))
                        .clicked()
                    {
                        app.pending_reset_confirm = false;
                        app.last_deleted_result = None;
                        app.profile.results.clear();
                        app.profile.high_scores.clear();
                        app.profile.best_ghost = None;
                        app.profile.unlocked_decks.clear();
                        app.last_lesson_summary = None;
                        app.remediation_words.clear();
                        app.active_drill_chars.clear();
                        app.session_streak = 0;
                        app.session_best_streak = 0;
                        app.rest_remaining_sec = 0.0;
                        app.recompute_curriculum();
                        app.regenerate_practice_lesson();
                        app.io_status = "All local results, unlocks, and history cleared.".into();
                    }
                    if ui.button("Cancel").clicked() {
                        app.pending_reset_confirm = false;
                    }
                } else if ui
                    .button(RichText::new("Reset All Progress").color(palette.danger))
                    .clicked()
                {
                    app.pending_reset_confirm = true;
                }
            });

            if !app.io_status.is_empty() {
                ui.add_space(6.0);
                ui.label(RichText::new(&app.io_status).monospace().color(palette.accent_primary));
            }

            ui.add_space(6.0);
            ui.add(
                egui::TextEdit::multiline(&mut app.io_buffer)
                    .code_editor()
                    .desired_rows(5)
                    .desired_width(f32::INFINITY)
                    .hint_text("Exported JSON / .kbr hex appears here, or paste a backup to import..."),
            );
        });
    });

    #[cfg(target_arch = "wasm32")]
    if ads_changed {
        app.sync_web_ads_bridge();
    }
    if preview_sound {
        app.play_sound_preview();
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
