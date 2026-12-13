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

    centered_scroll_page(ui, app.page, SHELL_MAX_W, |ui| {
        // 1. Centered Finger-Zone Picker Card
        card_frame(ui, palette.hud_frame(), |ui| {
            ui.vertical_centered(|ui| {
                ui.label(
                    RichText::new("Select a finger to highlight its keys").font(crate::theme::ui_semibold(14.0)).color(palette.text_primary),
                );
            });
            ui.add_space(8.0);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                if ui
                    .selectable_label(
                        app.help_highlight_finger.is_none(),
                        RichText::new("All keys").size(12.0),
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
                    RichText::new("How Guided practice works").font(crate::theme::ui_semibold(14.0)).color(palette.text_primary),
                );
                ui.add_space(8.0);
                for item in [
                    "Guided starts with six letters. Each needs 20 hits across at least three lessons, 92% recent accuracy and your mastery speed.",
                    "A letter can qualify after 15 hits if you reach 112% of mastery speed with at least 94% accuracy.",
                    "Auto pace changes the practice goal. Mastery speed stays fixed until you change it.",
                    "Lessons mix your focus letter with familiar letters and bring back words you missed.",
                    "Recover slow keys uses current speed. Turn it off to use each letter’s best speed.",
                ] {
                    ui.label(RichText::new(item).size(12.0).color(palette.text_primary));
                    ui.add_space(5.0);
                }
            });

            card_frame(&mut cols[1], palette.hud_frame(), |ui| {
                ui.set_min_height(240.0);
                ui.label(
                    RichText::new("Shortcuts and controls").font(crate::theme::ui_semibold(14.0)).color(palette.text_primary),
                );
                ui.add_space(8.0);
                for item in [
                    "Tab and Shift+Tab move between controls. Enter or Space activates the outlined control.",
                    "Esc returns to typing. Ctrl+R starts a new lesson, test or race.",
                    "Page Up and Page Down scroll. Home and End jump to the top and bottom.",
                    "Up and Down scroll when no control is focused. In a text field, keys edit the text.",
                    "Esc closes a panel or skips a rest. Space and Enter also skip a rest after the brief pause.",
                    "Backspace corrects a mistake. Ctrl+Backspace rewinds a word.",
                    "Focus the 3D keyboard and use arrows to rotate it. Enter resets the view.",
                    "Focus the Analytics key chart and use Left or Right to inspect letters.",
                    "Select the keyboard name in Practice to change its model and colors.",
                    "Use Settings to export or import your progress.",
                ] {
                    ui.label(RichText::new(item).size(12.0).color(palette.text_primary));
                    ui.add_space(5.0);
                }
            });
        });
    });
}
