//! Interactive Touch-Typing Help & Adaptive Algorithm Guide synced with the 3D Cyberdeck.

use std::collections::HashMap;

use egui::RichText;
use keybr_engine::keyboard::Finger;

use crate::app::KeybrApp;
use crate::keyboard_3d::finger_color;
use crate::theme::CyberPalette;

pub fn show(app: &mut KeybrApp, ui: &mut egui::Ui, palette: CyberPalette) {
    let mut highlight_map: HashMap<usize, f64> = HashMap::new();
    if let Some(f) = app.help_highlight_finger {
        for k in &app.layout.keys {
            if k.finger == f {
                highlight_map.insert(k.index, 1.0);
            }
        }
    }

    egui::ScrollArea::vertical().show(ui, |ui| {
        palette.hud_frame().show(ui, |ui| {
            ui.label(
                RichText::new("TOUCH-TYPING FINGER ZONES  ·  CLICK A FINGER TO HIGHLIGHT ON 3D DECK")
                    .monospace()
                    .strong()
                    .size(14.5)
                    .color(palette.accent_primary),
            );
            ui.add_space(6.0);
            ui.horizontal_wrapped(|ui| {
                if ui
                    .selectable_label(app.help_highlight_finger.is_none(), "All Keys")
                    .clicked()
                {
                    app.help_highlight_finger = None;
                }
                for f in [
                    Finger::LeftPinky,
                    Finger::LeftRing,
                    Finger::LeftMiddle,
                    Finger::LeftIndex,
                    Finger::LeftThumb,
                    Finger::RightThumb,
                    Finger::RightIndex,
                    Finger::RightMiddle,
                    Finger::RightRing,
                    Finger::RightPinky,
                ] {
                    let col = finger_color(f, palette);
                    if ui
                        .selectable_label(
                            app.help_highlight_finger == Some(f),
                            RichText::new(f.label()).monospace().color(col),
                        )
                        .clicked()
                    {
                        app.help_highlight_finger = Some(f);
                    }
                }
            });

            app.keyboard_3d.show(
                ui,
                260.0,
                &app.layout,
                None,
                if highlight_map.is_empty() {
                    None
                } else {
                    Some(&highlight_map)
                },
                None,
                0,
                0.2,
                palette,
                &app.profile.settings.cyber_fx,
            );
        });

        ui.add_space(10.0);

        ui.columns(2, |cols| {
            palette.hud_frame().show(&mut cols[0], |ui| {
                ui.label(
                    RichText::new("HOW THE ADAPTIVE ENGINE WORKS")
                        .monospace()
                        .strong()
                        .size(13.0)
                        .color(palette.accent_secondary),
                );
                ui.add_space(6.0);
                ui.label("1. Every keystroke measures inter-key latency (ms) and applies an Exponential Moving Average (alpha = 0.1) per letter.");
                ui.label("2. Confidence = (target_ms / filtered_ms) = (actual_WPM / target_WPM). Reach 100% confidence on all active keys to automatically unlock the next letter in language frequency order.");
                ui.label("3. Guided mode runs an order-3 Phonetic Markov Chain restricted exclusively to your unlocked alphabet while biasing prefixes toward your weakest focus letter.");
                ui.label("4. Polynomial regression (degrees 1–3) fits your latest contiguous session to compute learning rate (WPM/lesson) and forecast remaining lessons to target.");
            });

            palette.hud_frame().show(&mut cols[1], |ui| {
                ui.label(
                    RichText::new("ZERO-LATENCY SHORTCUTS & 3D CONTROLS")
                        .monospace()
                        .strong()
                        .size(13.0)
                        .color(palette.accent_secondary),
                );
                ui.add_space(6.0);
                ui.label("• Tab — Instantly generate a new lesson / restart Typing Test / restart Cyber-Race.");
                ui.label("• Backspace / Ctrl+Backspace — Clear typo buffer or rewind current word.");
                ui.label("• Drag on 3D Cyberdeck — Orbit camera yaw & pitch freely in real time.");
                ui.label("• Double-click 3D Cyberdeck — Snap camera back to Cyberdeck Iso angle.");
                ui.label("• 100% Local & Private — All progress stays in local storage (XDG app dir on Desktop, localStorage on Web). Export JSON or compact binary .kbr anytime in Account.");
            });
        });
    });
}
