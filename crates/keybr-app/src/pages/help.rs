//! Interactive Touch-Typing Help & Neuroscience Motor-Learning Guide synced with the 3D Cyberdeck.

use std::collections::HashMap;

use egui::RichText;
use keybr_engine::keyboard::Finger;

use crate::app::KeybrApp;
use crate::keyboard_3d::finger_color;
use crate::theme::{CyberPalette, SHELL_MAX_W, card_frame, centered_scroll_page};

pub fn show(app: &mut KeybrApp, ui: &mut egui::Ui, palette: CyberPalette) {
    let mut highlight_map: HashMap<usize, f64> = HashMap::new();
    if let Some(f) = app.help_highlight_finger {
        for k in &app.layout.keys {
            if k.finger == f {
                highlight_map.insert(k.index, 1.0);
            }
        }
    }

    centered_scroll_page(ui, SHELL_MAX_W, |ui| {
        // 1. Centered Finger-Zone Picker Card
        card_frame(ui, palette.hud_frame(), |ui| {
            ui.vertical_centered(|ui| {
                ui.label(
                    RichText::new("TOUCH-TYPING FINGER ZONES · SELECT A FINGER TO HIGHLIGHT ON 3D DECK")
                        .monospace()
                        .strong()
                        .size(13.0)
                        .color(palette.accent_primary),
                );
            });
            ui.add_space(8.0);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                if ui
                    .selectable_label(
                        app.help_highlight_finger.is_none(),
                        RichText::new("ALL KEYS").monospace().size(11.0),
                    )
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
                            RichText::new(f.label()).monospace().size(11.0).color(col),
                        )
                        .clicked()
                    {
                        app.help_highlight_finger = Some(f);
                    }
                }
            });
        });

        ui.add_space(10.0);

        // 2. Unboxed Centered Floating 3D Keyboard Stage
        app.keyboard_3d.show(
            ui,
            280.0,
            &app.layout,
            None,
            if highlight_map.is_empty() {
                None
            } else {
                Some(&highlight_map)
            },
            None,
            0,
            0.20,
            palette,
            &app.profile.settings.cyber_fx,
        );

        ui.add_space(12.0);

        // 3. Equalized 2-Column Motor-Learning & Shortcuts Guide
        ui.columns(2, |cols| {
            card_frame(&mut cols[0], palette.hud_frame(), |ui| {
                ui.set_min_height(240.0);
                ui.label(
                    RichText::new("HOW THE NEUROSCIENCE ENGINE WORKS")
                        .monospace()
                        .strong()
                        .size(12.5)
                        .color(palette.accent_secondary),
                );
                ui.add_space(8.0);
                for item in [
                    "1. True English Frequency Order: Begins with the 6 highest-impact English letters and unlocks the next letter only once active keys hit target WPM cleanly (>=92-94% accuracy).",
                    "2. Outlier-Proof Fast-Start EMA: Distraction pauses are winsorized and initial key hunts adapt quickly so one slow burst never stalls your progress.",
                    "3. Bigram Chunking & Interleaving: Tracks your slowest 2-key transitions and mixes 60% acquisition, 25% spaced review, 15% flow anchors, plus immediate missed-word re-encoding.",
                    "4. Rapid Micro-Consolidation: Short ~25-30s bursts paired with optional 10s wakeful rest intervals leverage rapid frontoparietal neural replay (press Space/Enter to skip anytime).",
                    "5. Anti-Crutch Scaffolding: Target reticles and optional Mastery Blank Caps fade automatically as key confidence climbs, training true blind proprioception.",
                ] {
                    ui.label(RichText::new(item).size(12.0).color(palette.text_primary));
                    ui.add_space(5.0);
                }
            });

            card_frame(&mut cols[1], palette.hud_frame(), |ui| {
                ui.set_min_height(240.0);
                ui.label(
                    RichText::new("ZERO-LATENCY SHORTCUTS & CONTROLS")
                        .monospace()
                        .strong()
                        .size(12.5)
                        .color(palette.accent_secondary),
                );
                ui.add_space(8.0);
                for item in [
                    "• Tab — Instantly generate a fresh burst / restart Typing Test / start a new Cyber-Race.",
                    "• Space / Enter (after burst) — Skip the 10s micro-consolidation pause once the 1.5s bleed guard clears.",
                    "• Backspace / Ctrl+Backspace — Clear mistyped ghost chip or cleanly rewind the current word.",
                    "• Drag / Double-Click 3D Deck — Orbit yaw & pitch freely; double-click resets to Cyberdeck Iso.",
                    "• DECK & Color Studio — Hot-swap 8 unlockable split/ergo keyboards and live-paint every keycap zone & LED.",
                    "• 100% Local & Private — All progress stays locally on your device. Export JSON or compact .kbr binary anytime in Account.",
                ] {
                    ui.label(RichText::new(item).size(12.0).color(palette.text_primary));
                    ui.add_space(5.0);
                }
            });
        });
    });
}
