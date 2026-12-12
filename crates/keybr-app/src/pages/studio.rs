//! Native Live ZMK Studio Keymap Editor Tab inside `keybr-rs`.
//!
//! Connects directly to ZMK keyboards over Linux BlueZ BLE GATT or USB CDC ACM Serial,
//! reads live firmware behaviors & layers, edits bindings directly by clicking keys on the
//! 3D Totem deck (or 2D split matrix), saves/discards changes to NVS flash, and immediately
//! syncs the live keymap into Practice / Layers / Typing Test modes.

use std::collections::HashMap;

use egui::{Align2, Color32, FontId, Pos2, RichText, Sense, Stroke, Vec2};
use keybr_engine::keymap::BindingKind;
use keybr_engine::zmk_studio::{
    BehaviorDetails, DeviceInfo, LockState, MOD_LALT, MOD_LCTL, MOD_LGUI, MOD_LSFT, MOD_RALT,
    MOD_RCTL, MOD_RGUI, MOD_RSFT, ZmkBinding, ZmkKeymap, hid_key_catalog, hid_param_to_label,
    zmk_hid_mods, zmk_hid_page, zmk_hid_usage, zmk_hid_usage_id, zmk_to_custom_keymap,
};

use crate::app::KeybrApp;
use crate::theme::{CyberPalette, SHELL_MAX_W, card_frame, centered_scroll_page, with_alpha};
use crate::zmk_transport::{StudioCommand, StudioEvent, ZmkDeviceEntry, ZmkStudioClient};

pub struct StudioState {
    pub client: ZmkStudioClient,
    pub devices: Vec<ZmkDeviceEntry>,
    pub selected_device_idx: usize,
    pub connected: bool,
    pub transport_label: String,
    pub device_info: Option<DeviceInfo>,
    pub lock_state: LockState,
    pub behaviors: HashMap<u32, BehaviorDetails>,
    pub live_keymap: Option<ZmkKeymap>,
    pub unsaved_changes: bool,
    pub active_layer_idx: usize,
    pub selected_key_pos: Option<usize>,
    pub edit_behavior_id: u32,
    pub edit_param1: u32,
    pub edit_param2: u32,
    pub active_param_slot: usize,
    pub key_search: String,
    pub key_category: &'static str,
    pub instant_apply: bool,
    pub layer_rename_buf: String,
    pub use_flat_view: bool,
    pub status: String,
    pub last_error: String,
    pub auto_scanned: bool,
}

impl StudioState {
    pub fn new() -> Self {
        Self {
            client: ZmkStudioClient::spawn(),
            devices: Vec::new(),
            selected_device_idx: 0,
            connected: false,
            transport_label: String::new(),
            device_info: None,
            lock_state: LockState::Locked,
            behaviors: HashMap::new(),
            live_keymap: None,
            unsaved_changes: false,
            active_layer_idx: 0,
            selected_key_pos: None,
            edit_behavior_id: 0,
            edit_param1: 0,
            edit_param2: 0,
            active_param_slot: 0,
            key_search: String::new(),
            key_category: "All",
            instant_apply: true,
            layer_rename_buf: String::new(),
            use_flat_view: false,
            status: if ZmkStudioClient::is_supported() {
                "Click SCAN to discover connected BLE or USB ZMK keyboards.".into()
            } else {
                "Live ZMK Studio BLE/USB transport is supported on native Linux builds.".into()
            },
            last_error: String::new(),
            auto_scanned: false,
        }
    }

    pub fn select_key(&mut self, pos: usize) {
        self.selected_key_pos = Some(pos);
        self.active_param_slot = 0;
        if let Some(binding) = self
            .live_keymap
            .as_ref()
            .and_then(|km| km.layers.get(self.active_layer_idx))
            .and_then(|l| l.bindings.get(pos))
        {
            self.edit_behavior_id = binding.behavior_id as u32;
            self.edit_param1 = binding.param1;
            self.edit_param2 = binding.param2;
        }
    }

    pub fn select_layer(&mut self, idx: usize) {
        self.active_layer_idx = idx;
        if let Some(layer) = self.live_keymap.as_ref().and_then(|km| km.layers.get(idx)) {
            self.layer_rename_buf = layer.name.clone();
        }
        if let Some(pos) = self.selected_key_pos {
            self.select_key(pos);
        }
    }

    pub fn active_layer_id(&self) -> Option<u32> {
        self.live_keymap
            .as_ref()?
            .layers
            .get(self.active_layer_idx)
            .map(|l| l.id)
    }

    pub fn send_current_binding(&mut self) {
        if !self.connected || self.lock_state != LockState::Unlocked {
            return;
        }
        let (Some(layer_id), Some(pos)) = (self.active_layer_id(), self.selected_key_pos) else {
            return;
        };
        let binding = ZmkBinding {
            behavior_id: self.edit_behavior_id as i32,
            param1: self.edit_param1,
            param2: self.edit_param2,
        };
        self.last_error.clear();
        self.client.send(StudioCommand::SetBinding {
            layer_id,
            key_position: pos as i32,
            binding,
        });
    }

    fn find_behavior_id_matching(&self, pred: impl Fn(&str) -> bool) -> Option<u32> {
        self.behaviors
            .values()
            .find(|b| pred(&b.display_name.to_ascii_lowercase()))
            .map(|b| b.id)
    }
}

/// Drain non-blocking events from the ZMK Studio background worker and sync live keymap into `KeybrApp`.
pub fn poll_studio_events(app: &mut KeybrApp) {
    let events = app.studio.client.drain_events();
    if events.is_empty() {
        return;
    }
    let mut sync_keymap = false;
    for ev in events {
        match ev {
            StudioEvent::DevicesFound(devs) => {
                let count = devs.len();
                app.studio.devices = devs;
                if app.studio.selected_device_idx >= app.studio.devices.len() {
                    app.studio.selected_device_idx = 0;
                }
                if !app.studio.connected {
                    app.studio.status = if count == 0 {
                        "No ZMK Studio BLE/USB devices found. Make sure keyboard is connected via Bluetooth or USB.".into()
                    } else {
                        format!("Found {count} device(s) — select one and click CONNECT.")
                    };
                }
            }
            StudioEvent::Connected {
                transport_label,
                info,
                lock_state,
            } => {
                app.studio.connected = true;
                app.studio.transport_label = transport_label;
                app.studio.device_info = Some(info);
                app.studio.lock_state = lock_state;
                app.studio.last_error.clear();
            }
            StudioEvent::Disconnected(msg) => {
                app.studio.connected = false;
                app.studio.lock_state = LockState::Locked;
                app.studio.unsaved_changes = false;
                app.studio.status = msg;
            }
            StudioEvent::LockState(ls) => {
                app.studio.lock_state = ls;
                if ls == LockState::Locked {
                    app.studio.status = "Keyboard locked — press STUDIO UNLOCK combo on keyboard to edit.".into();
                }
            }
            StudioEvent::BehaviorsLoaded(map) => {
                app.studio.behaviors = map;
                sync_keymap = true;
            }
            StudioEvent::KeymapLoaded { keymap, unsaved } => {
                let clamped_layer = app
                    .studio
                    .active_layer_idx
                    .min(keymap.layers.len().saturating_sub(1));
                app.studio.live_keymap = Some(keymap);
                app.studio.unsaved_changes = unsaved;
                app.studio.select_layer(clamped_layer);
                app.studio.last_error.clear();
                sync_keymap = true;
            }
            StudioEvent::BindingUpdated {
                layer_id,
                key_position,
                binding,
            } => {
                if let Some(ref mut km) = app.studio.live_keymap {
                    if let Some(layer) = km.layers.iter_mut().find(|l| l.id == layer_id) {
                        if let Some(slot) = layer.bindings.get_mut(key_position as usize) {
                            *slot = binding;
                        }
                    }
                }
                sync_keymap = true;
            }
            StudioEvent::UnsavedChanged(u) => {
                app.studio.unsaved_changes = u;
            }
            StudioEvent::Status(s) => {
                app.studio.status = s;
            }
            StudioEvent::Error(e) => {
                app.studio.last_error = e;
            }
        }
    }

    if sync_keymap {
        if let Some(ref zmk) = app.studio.live_keymap {
            let dev_name = app
                .studio
                .device_info
                .as_ref()
                .map(|d| d.name.as_str())
                .unwrap_or("TOTEM");
            let custom = zmk_to_custom_keymap(dev_name, zmk, &app.studio.behaviors);
            let kcount = custom.key_count();
            if kcount == 38 {
                app.profile.settings.cyber_fx.deck_model =
                    keybr_engine::settings::DeckModelId::TotemSplit38;
            } else if kcount == 42 {
                app.profile.settings.cyber_fx.deck_model =
                    keybr_engine::settings::DeckModelId::Corne42;
            } else if kcount == 34 {
                app.profile.settings.cyber_fx.deck_model =
                    keybr_engine::settings::DeckModelId::Sweep34;
            }
            app.keymap_status = format!(
                "Synced LIVE from {} ({} layers · {} keys)",
                custom.name,
                custom.layers.len(),
                kcount
            );
            app.profile.custom_keymap = Some(custom);
            app.profile.keymap_enabled = true;
        }
    }
}

pub fn show(app: &mut KeybrApp, ui: &mut egui::Ui, palette: CyberPalette) {
    if !app.studio.auto_scanned && ZmkStudioClient::is_supported() {
        app.studio.auto_scanned = true;
        app.studio.client.send(StudioCommand::ScanDevices);
    }

    centered_scroll_page(ui, SHELL_MAX_W, |ui| {
        // 1. Connection, Lock Status, and Flash Save/Discard Toolbar
        card_frame(ui, palette.hud_frame(), |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.label(
                    RichText::new("ZMK STUDIO // LIVE")
                        .monospace()
                        .strong()
                        .size(13.5)
                        .color(palette.accent_primary),
                );
                ui.separator();

                let selected_label = app
                    .studio
                    .devices
                    .get(app.studio.selected_device_idx)
                    .map(ZmkDeviceEntry::display_label)
                    .unwrap_or_else(|| "No device selected".into());
                egui::ComboBox::from_id_salt("zmk_studio_dev_combo")
                    .selected_text(selected_label)
                    .width(260.0)
                    .show_ui(ui, |ui| {
                        for (i, dev) in app.studio.devices.iter().enumerate() {
                            ui.selectable_value(
                                &mut app.studio.selected_device_idx,
                                i,
                                dev.display_label(),
                            );
                        }
                    });

                if ui
                    .button(RichText::new("SCAN").monospace().size(11.0))
                    .clicked()
                {
                    app.studio.last_error.clear();
                    app.studio.client.send(StudioCommand::ScanDevices);
                }

                if app.studio.connected {
                    if ui
                        .button(
                            RichText::new("DISCONNECT")
                                .monospace()
                                .size(11.0)
                                .color(palette.warning),
                        )
                        .clicked()
                    {
                        app.studio.client.send(StudioCommand::Disconnect);
                    }
                } else {
                    let can_connect = app.studio.devices.get(app.studio.selected_device_idx).is_some();
                    if ui
                        .add_enabled(
                            can_connect,
                            egui::Button::new(
                                RichText::new("CONNECT")
                                    .monospace()
                                    .strong()
                                    .size(11.0)
                                    .color(palette.accent_secondary),
                            ),
                        )
                        .clicked()
                    {
                        if let Some(dev) = app.studio.devices.get(app.studio.selected_device_idx).cloned() {
                            app.studio.last_error.clear();
                            app.studio.client.send(StudioCommand::Connect(dev));
                        }
                    }
                }

                // Live Connection / Lock State Badge
                ui.separator();
                let (badge_txt, badge_col) = if !app.studio.connected {
                    ("OFFLINE".to_string(), palette.text_muted)
                } else if app.studio.lock_state == LockState::Unlocked {
                    let dn = app
                        .studio
                        .device_info
                        .as_ref()
                        .map(|d| d.name.as_str())
                        .unwrap_or("ZMK");
                    (format!("UNLOCKED · {dn}"), palette.success)
                } else {
                    ("LOCKED".to_string(), palette.warning)
                };
                ui.label(
                    RichText::new(badge_txt)
                        .monospace()
                        .strong()
                        .size(11.0)
                        .color(badge_col),
                );

                // Flash Controls on the right
                if app.studio.connected && app.studio.lock_state == LockState::Unlocked {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        if ui
                            .button(RichText::new("LOCK").monospace().size(10.5))
                            .on_hover_text("Re-lock ZMK Studio on keyboard")
                            .clicked()
                        {
                            app.studio.client.send(StudioCommand::LockKeyboard);
                        }
                        #[cfg(not(target_arch = "wasm32"))]
                        if app.profile.custom_keymap.is_some()
                            && ui
                                .button(RichText::new("SYNC YAML").monospace().size(10.5))
                                .on_hover_text("Write live keymap to keymap.yaml for Hyprland overlay")
                                .clicked()
                        {
                            export_live_yaml(app);
                        }
                        if ui
                            .button(RichText::new("REFRESH").monospace().size(10.5))
                            .clicked()
                        {
                            app.studio.client.send(StudioCommand::RefreshAll);
                        }
                        if ui
                            .add_enabled(
                                app.studio.unsaved_changes,
                                egui::Button::new(RichText::new("DISCARD").monospace().size(10.5)),
                            )
                            .on_hover_text("Revert all unsaved RAM edits back to saved flash")
                            .clicked()
                        {
                            app.studio.client.send(StudioCommand::DiscardChanges);
                        }
                        let save_lbl = if app.studio.unsaved_changes {
                            "SAVE TO FLASH *"
                        } else {
                            "SAVE TO FLASH"
                        };
                        let save_col = if app.studio.unsaved_changes {
                            palette.accent_primary
                        } else {
                            palette.text_secondary
                        };
                        if ui
                            .button(RichText::new(save_lbl).monospace().strong().size(11.0).color(save_col))
                            .on_hover_text("Persist live keymap edits to keyboard NVS flash memory")
                            .clicked()
                        {
                            app.studio.client.send(StudioCommand::SaveChanges);
                        }
                    });
                }
            });

            if !app.studio.status.is_empty() || !app.studio.last_error.is_empty() {
                ui.add_space(4.0);
                ui.horizontal_wrapped(|ui| {
                    if !app.studio.last_error.is_empty() {
                        ui.label(
                            RichText::new(format!("ERR: {}", app.studio.last_error))
                                .monospace()
                                .size(10.5)
                                .color(palette.danger),
                        );
                    } else {
                        ui.label(
                            RichText::new(&app.studio.status)
                                .monospace()
                                .size(10.5)
                                .color(palette.text_secondary),
                        );
                    }
                    if app.studio.connected && app.studio.lock_state == LockState::Locked {
                        ui.label(
                            RichText::new("  |  TOTEM UNLOCK: HOLD both inner thumbs (SPACE + RET) -> TAP left outer pinky (SHIFT)")
                                .monospace()
                                .strong()
                                .size(10.5)
                                .color(palette.accent_primary),
                        );
                    }
                });
            }
        });

        ui.add_space(10.0);

        // 2. Main Studio Workspace: Layers Sidebar (Left) + Interactive 3D/2D Keyboard (Right)
        let has_live = app.studio.live_keymap.is_some();
        let can_edit = app.studio.connected && app.studio.lock_state == LockState::Unlocked && has_live;

        ui.horizontal_top(|ui| {
            // Left Sidebar: Layers Manager (196px)
            ui.allocate_ui_with_layout(
                Vec2::new(196.0, 355.0),
                egui::Layout::top_down(egui::Align::Min),
                |ui| {
                    card_frame(ui, palette.hud_frame(), |ui| {
                        ui.set_min_height(340.0);
                        ui.horizontal(|ui| {
                            let avail = app
                                .studio
                                .live_keymap
                                .as_ref()
                                .map(|k| k.available_layers)
                                .unwrap_or(0);
                            let cur_len = app
                                .studio
                                .live_keymap
                                .as_ref()
                                .map(|k| k.layers.len())
                                .or_else(|| app.profile.active_keymap().map(|k| k.layers.len()))
                                .unwrap_or(0);
                            let hdr = if avail > 0 {
                                format!("LAYERS ({cur_len}/{avail})")
                            } else {
                                format!("LAYERS ({cur_len})")
                            };
                            ui.label(
                                RichText::new(hdr)
                                    .monospace()
                                    .strong()
                                    .size(11.5)
                                    .color(palette.accent_secondary),
                            );
                            if can_edit {
                                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                    if ui
                                        .small_button(RichText::new("+ ADD").monospace().size(10.0))
                                        .clicked()
                                    {
                                        app.studio.client.send(StudioCommand::AddLayer);
                                    }
                                });
                            }
                        });
                        ui.add_space(6.0);

                        let layer_meta: Vec<(usize, u32, String)> = if let Some(ref zmk) = app.studio.live_keymap {
                            zmk.layers
                                .iter()
                                .enumerate()
                                .map(|(i, l)| {
                                    let n = if l.name.is_empty() {
                                        format!("Layer {i}")
                                    } else {
                                        l.name.clone()
                                    };
                                    (i, l.id, n)
                                })
                                .collect()
                        } else if let Some(km) = app.profile.active_keymap() {
                            km.layers
                                .iter()
                                .enumerate()
                                .map(|(i, l)| (i, i as u32, l.short_name.clone()))
                                .collect()
                        } else {
                            Vec::new()
                        };

                        let total_layers = layer_meta.len();
                        for (idx, _id, name) in &layer_meta {
                            let active = app.studio.active_layer_idx == *idx;
                            ui.horizontal(|ui| {
                                if ui
                                    .selectable_label(
                                        active,
                                        RichText::new(format!("{idx}: {name}"))
                                            .monospace()
                                            .size(11.5)
                                            .color(if active {
                                                palette.accent_primary
                                            } else {
                                                palette.text_primary
                                            }),
                                    )
                                    .clicked()
                                {
                                    app.studio.select_layer(*idx);
                                }
                                if can_edit {
                                    ui.with_layout(
                                        egui::Layout::right_to_left(egui::Align::Center),
                                        |ui| {
                                            ui.spacing_mut().item_spacing.x = 2.0;
                                            if *idx > 0
                                                && ui
                                                    .small_button(RichText::new("x").monospace().size(9.5).color(palette.danger))
                                                    .on_hover_text("Remove layer")
                                                    .clicked()
                                            {
                                                app.studio
                                                    .client
                                                    .send(StudioCommand::RemoveLayer(*idx as u32));
                                            }
                                            if *idx + 1 < total_layers
                                                && ui
                                                    .small_button(RichText::new("v").monospace().size(9.5))
                                                    .on_hover_text("Move layer down")
                                                    .clicked()
                                            {
                                                app.studio.client.send(StudioCommand::MoveLayer {
                                                    start_index: *idx as u32,
                                                    dest_index: (*idx + 1) as u32,
                                                });
                                            }
                                            if *idx > 0
                                                && ui
                                                    .small_button(RichText::new("^").monospace().size(9.5))
                                                    .on_hover_text("Move layer up")
                                                    .clicked()
                                            {
                                                app.studio.client.send(StudioCommand::MoveLayer {
                                                    start_index: *idx as u32,
                                                    dest_index: (*idx - 1) as u32,
                                                });
                                            }
                                        },
                                    );
                                }
                            });
                        }

                        if can_edit {
                            ui.add_space(8.0);
                            ui.separator();
                            ui.add_space(4.0);
                            ui.label(
                                RichText::new("RENAME ACTIVE LAYER")
                                    .monospace()
                                    .size(9.5)
                                    .color(palette.text_muted),
                            );
                            ui.horizontal(|ui| {
                                ui.add(
                                    egui::TextEdit::singleline(&mut app.studio.layer_rename_buf)
                                        .desired_width(108.0),
                                );
                                if ui
                                    .small_button(RichText::new("SET").monospace().size(10.0))
                                    .clicked()
                                {
                                    if let Some(lid) = app.studio.active_layer_id() {
                                        let new_name = app.studio.layer_rename_buf.trim().to_string();
                                        app.studio.client.send(StudioCommand::RenameLayer {
                                            layer_id: lid,
                                            name: new_name,
                                        });
                                    }
                                }
                            });
                        }

                        ui.add_space(10.0);
                        ui.separator();
                        ui.add_space(4.0);
                        ui.label(
                            RichText::new("KEYBOARD VIEW")
                                .monospace()
                                .size(9.5)
                                .color(palette.text_muted),
                        );
                        ui.horizontal(|ui| {
                            if ui
                                .selectable_label(
                                    !app.studio.use_flat_view,
                                    RichText::new("3D DECK").monospace().size(10.5),
                                )
                                .clicked()
                            {
                                app.studio.use_flat_view = false;
                            }
                            if ui
                                .selectable_label(
                                    app.studio.use_flat_view,
                                    RichText::new("2D MATRIX").monospace().size(10.5),
                                )
                                .clicked()
                            {
                                app.studio.use_flat_view = true;
                            }
                        });
                    });
                },
            );

            ui.add_space(10.0);

            // Center Stage: Clickable 3D Deck or 2D Split Matrix
            ui.vertical(|ui| {
                let active_km = app.profile.active_keymap().cloned();
                let deck_matches = active_km
                    .as_ref()
                    .is_some_and(|km| km.key_count() == app.keyboard_3d.geometry_slot_count());

                if !app.studio.use_flat_view && deck_matches {
                    app.keyboard_3d.studio_selected_pos = app.studio.selected_key_pos;
                    let hovered = app.keyboard_3d.show_with_keymap(
                        ui,
                        350.0,
                        &app.layout,
                        None,
                        None,
                        None,
                        0,
                        0.25,
                        palette,
                        &app.profile.settings.cyber_fx,
                        0.0,
                        false,
                        active_km.as_ref(),
                        Some(app.studio.active_layer_idx),
                    );
                    if let Some(clicked_idx) = app.keyboard_3d.last_clicked_key {
                        if let Some(pos) = app.keyboard_3d.pos_for_key_index(clicked_idx) {
                            app.studio.select_key(pos);
                        }
                    }
                    if let Some(h_idx) = hovered {
                        if let (Some(km), Some(pos)) =
                            (active_km.as_ref(), app.keyboard_3d.pos_for_key_index(h_idx))
                        {
                            egui::Tooltip::always_open(
                                ui.ctx().clone(),
                                ui.layer_id(),
                                egui::Id::unique("studio_3d_key_tip"),
                                egui::PopupAnchor::Pointer,
                            )
                            .show(|ui| {
                                ui.label(
                                    RichText::new(km.describe_slot(pos))
                                        .monospace()
                                        .size(10.5)
                                        .color(palette.accent_secondary),
                                );
                                ui.label(
                                    RichText::new("Click keycap to edit binding")
                                        .monospace()
                                        .size(9.5)
                                        .color(palette.text_muted),
                                );
                            });
                        }
                    }
                    app.keyboard_3d.studio_selected_pos = None;
                } else {
                    card_frame(ui, palette.hud_frame(), |ui| {
                        ui.set_min_height(340.0);
                        show_flat_split_matrix(app, ui, palette);
                    });
                }
            });
        });

        ui.add_space(10.0);

        // 3. Bottom Live Key Binding Editor Card
        show_binding_editor(app, ui, palette, can_edit);
    });
}

fn show_flat_split_matrix(app: &mut KeybrApp, ui: &mut egui::Ui, palette: CyberPalette) {
    let Some(km) = app.profile.active_keymap().cloned() else {
        ui.centered_and_justified(|ui| {
            ui.label(
                RichText::new("Connect & unlock your ZMK keyboard to load its live matrix.")
                    .monospace()
                    .size(12.0)
                    .color(palette.text_muted),
            );
        });
        return;
    };
    let Some(layer) = km.layers.get(app.studio.active_layer_idx) else {
        return;
    };

    ui.vertical_centered(|ui| {
        ui.label(
            RichText::new(format!(
                "LAYER {}: {} ({} KEYS) — CLICK ANY KEY TO EDIT",
                app.studio.active_layer_idx,
                layer.name.to_uppercase(),
                layer.keys.len()
            ))
            .monospace()
            .size(11.0)
            .color(palette.accent_secondary),
        );
    });
    ui.add_space(10.0);

    let rows: Vec<(usize, usize, usize)> = match layer.keys.len() {
        // (start, left_count, right_count)
        38 => vec![(0, 5, 5), (10, 5, 5), (20, 6, 6), (32, 3, 3)],
        42 => vec![(0, 6, 6), (12, 6, 6), (24, 6, 6), (36, 3, 3)],
        34 => vec![(0, 5, 5), (10, 5, 5), (20, 5, 5), (30, 2, 2)],
        n => {
            let mut v = Vec::new();
            let mut off = 0;
            while off < n {
                let take = (n - off).min(10);
                let l = take / 2;
                v.push((off, l, take - l));
                off += take;
            }
            v
        }
    };

    let key_w = 56.0f32;
    let key_h = 46.0f32;
    let gap = 5.0f32;
    let split_gap = 28.0f32;

    for (start, left_n, right_n) in rows {
        let total_w = ((left_n + right_n) as f32) * (key_w + gap) + split_gap;
        let pad = ((ui.available_width() - total_w) * 0.5).max(0.0);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = gap;
            if pad > 0.0 {
                ui.add_space(pad);
            }
            for i in 0..(left_n + right_n) {
                if i == left_n {
                    ui.add_space(split_gap);
                }
                let pos = start + i;
                let Some(b) = layer.keys.get(pos) else { continue };
                let selected = app.studio.selected_key_pos == Some(pos);
                let (rect, resp) = ui.allocate_exact_size(Vec2::new(key_w, key_h), Sense::click());
                let p = ui.painter_at(rect);

                let bg = if selected {
                    with_alpha(palette.accent_primary, 55)
                } else if b.kind == BindingKind::Held {
                    with_alpha(palette.accent_secondary, 45)
                } else if matches!(b.kind, BindingKind::Trans | BindingKind::None) {
                    with_alpha(palette.bg_void, 170)
                } else {
                    palette.panel_bg_elevated
                };
                let border = if selected {
                    palette.accent_primary
                } else if resp.hovered() {
                    palette.accent_secondary
                } else {
                    palette.border_default()
                };
                p.rect_filled(rect, 4.0, bg);
                p.rect_stroke(
                    rect,
                    4.0,
                    Stroke::new(if selected { 1.8 } else { 1.0 }, border),
                    egui::StrokeKind::Inside,
                );

                let pri = b.primary_label();
                let pri_col = if selected {
                    palette.accent_primary
                } else if matches!(b.kind, BindingKind::Trans | BindingKind::None) {
                    palette.text_muted
                } else {
                    palette.text_primary
                };

                if let Some(hold) = b.secondary_hold_label() {
                    p.text(
                        Pos2::new(rect.center().x, rect.center().y - 7.0),
                        Align2::CENTER_CENTER,
                        pri,
                        FontId::monospace(if pri.len() > 4 { 9.5 } else { 12.0 }),
                        pri_col,
                    );
                    p.text(
                        Pos2::new(rect.center().x, rect.center().y + 10.0),
                        Align2::CENTER_CENTER,
                        hold,
                        FontId::monospace(9.0),
                        palette.accent_secondary,
                    );
                } else {
                    p.text(
                        rect.center(),
                        Align2::CENTER_CENTER,
                        pri,
                        FontId::monospace(if pri.len() > 5 { 9.0 } else { 11.5 }),
                        pri_col,
                    );
                }

                // Subtle physical position index corner tag
                p.text(
                    Pos2::new(rect.left() + 3.0, rect.top() + 2.0),
                    Align2::LEFT_TOP,
                    format!("{pos}"),
                    FontId::monospace(7.5),
                    with_alpha(palette.text_muted, 110),
                );

                if resp.clicked() {
                    app.studio.select_key(pos);
                }
            }
        });
        ui.add_space(6.0);
    }
}

fn show_binding_editor(
    app: &mut KeybrApp,
    ui: &mut egui::Ui,
    palette: CyberPalette,
    can_edit: bool,
) {
    card_frame(ui, palette.hud_frame(), |ui| {
        let Some(pos) = app.studio.selected_key_pos else {
            ui.label(
                RichText::new("Select any key on the 3D keyboard (or 2D matrix) above to inspect or edit its live ZMK binding.")
                    .monospace()
                    .size(11.5)
                    .color(palette.text_muted),
            );
            return;
        };

        let layer_label = app
            .studio
            .live_keymap
            .as_ref()
            .and_then(|k| k.layers.get(app.studio.active_layer_idx))
            .map(|l| l.name.clone())
            .or_else(|| {
                app.profile
                    .active_keymap()
                    .and_then(|k| k.layers.get(app.studio.active_layer_idx))
                    .map(|l| l.short_name.clone())
            })
            .unwrap_or_else(|| format!("L{}", app.studio.active_layer_idx));

        // Header + Quick Actions
        ui.horizontal_wrapped(|ui| {
            ui.label(
                RichText::new(format!("KEY POS #{pos} · LAYER [{layer_label}]"))
                    .monospace()
                    .strong()
                    .size(12.5)
                    .color(palette.accent_primary),
            );
            if let Some(km) = app.profile.active_keymap() {
                ui.label(
                    RichText::new(format!("  ({})", km.describe_slot(pos)))
                        .monospace()
                        .size(10.5)
                        .color(palette.text_secondary),
                );
            }
            if can_edit {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    if ui
                        .button(
                            RichText::new("APPLY TO KB")
                                .monospace()
                                .strong()
                                .size(11.0)
                                .color(palette.accent_primary),
                        )
                        .clicked()
                    {
                        app.studio.send_current_binding();
                    }
                    if let Some(none_id) = app
                        .studio
                        .find_behavior_id_matching(|n| n == "none" || n.contains("no-op"))
                    {
                        if ui
                            .button(RichText::new("SET &none").monospace().size(10.5))
                            .clicked()
                        {
                            app.studio.edit_behavior_id = none_id;
                            app.studio.edit_param1 = 0;
                            app.studio.edit_param2 = 0;
                            app.studio.send_current_binding();
                        }
                    }
                    if let Some(trans_id) = app
                        .studio
                        .find_behavior_id_matching(|n| n.contains("transparent") || n == "trans")
                    {
                        if ui
                            .button(RichText::new("SET &trans").monospace().size(10.5))
                            .clicked()
                        {
                            app.studio.edit_behavior_id = trans_id;
                            app.studio.edit_param1 = 0;
                            app.studio.edit_param2 = 0;
                            app.studio.send_current_binding();
                        }
                    }
                    ui.checkbox(
                        &mut app.studio.instant_apply,
                        RichText::new("Instant apply").monospace().size(10.5),
                    );
                });
            }
        });

        if !can_edit {
            ui.add_space(6.0);
            ui.label(
                RichText::new("Connect and unlock your keyboard to edit this binding live.")
                    .monospace()
                    .size(11.0)
                    .color(palette.warning),
            );
            return;
        }

        ui.add_space(8.0);
        ui.separator();
        ui.add_space(6.0);

        // Behavior Picker populated dynamically from live firmware
        let mut sorted_behaviors: Vec<BehaviorDetails> =
            app.studio.behaviors.values().cloned().collect();
        sorted_behaviors.sort_by(|a, b| a.display_name.cmp(&b.display_name));

        let cur_beh = app
            .studio
            .behaviors
            .get(&app.studio.edit_behavior_id)
            .cloned();
        let cur_beh_name = cur_beh
            .as_ref()
            .map(|b| format!("{} (#{})", b.display_name, b.id))
            .unwrap_or_else(|| format!("Behavior #{}", app.studio.edit_behavior_id));

        let mut changed = false;
        ui.horizontal_wrapped(|ui| {
            ui.label(
                RichText::new("BEHAVIOR:")
                    .monospace()
                    .size(11.0)
                    .color(palette.accent_secondary),
            );
            egui::ComboBox::from_id_salt("zmk_beh_combo")
                .selected_text(cur_beh_name)
                .width(240.0)
                .show_ui(ui, |ui| {
                    for b in &sorted_behaviors {
                        if ui
                            .selectable_value(
                                &mut app.studio.edit_behavior_id,
                                b.id,
                                format!("{} (#{})", b.display_name, b.id),
                            )
                            .changed()
                        {
                            changed = true;
                        }
                    }
                });

            // One-click shortcuts for the 4 most common ZMK behaviors
            for (lbl, pred) in [
                ("Key Press", (|n: &str| n == "key press") as fn(&str) -> bool),
                ("Layer-Tap", |n: &str| n.contains("layer-tap") || n == "layer tap"),
                ("Momentary", |n: &str| n.contains("momentary")),
                ("Hold-Tap", |n: &str| n.contains("hold") || n.contains("mod-tap")),
            ] {
                if let Some(bid) = app.studio.find_behavior_id_matching(pred) {
                    if ui
                        .selectable_label(
                            app.studio.edit_behavior_id == bid,
                            RichText::new(lbl).monospace().size(10.5),
                        )
                        .clicked()
                    {
                        app.studio.edit_behavior_id = bid;
                        changed = true;
                    }
                }
            }
        });

        let cur_beh = app
            .studio
            .behaviors
            .get(&app.studio.edit_behavior_id)
            .cloned();

        if let Some(ref beh) = cur_beh {
            if beh.takes_no_params() {
                ui.add_space(4.0);
                ui.label(
                    RichText::new(format!("'{}' takes no parameters.", beh.display_name))
                        .monospace()
                        .size(10.5)
                        .color(palette.text_muted),
                );
                if changed && app.studio.instant_apply {
                    app.studio.edit_param1 = 0;
                    app.studio.edit_param2 = 0;
                    app.studio.send_current_binding();
                }
                return;
            }

            ui.add_space(6.0);

            // Param 1: Layer ID selector (`&lt`, `&mo`, `&to`, `&tog`)
            if beh.param1_expects_layer() {
                let layers_list: Vec<(u32, String)> = app
                    .studio
                    .live_keymap
                    .as_ref()
                    .map(|km| {
                        km.layers
                            .iter()
                            .enumerate()
                            .map(|(i, l)| (l.id, format!("{i}: {}", l.name)))
                            .collect()
                    })
                    .unwrap_or_default();
                ui.horizontal_wrapped(|ui| {
                    ui.label(
                        RichText::new("TARGET LAYER (PARAM 1):")
                            .monospace()
                            .size(10.5)
                            .color(palette.accent_secondary),
                    );
                    for (lid, lname) in layers_list {
                        if ui
                            .selectable_label(
                                app.studio.edit_param1 == lid,
                                RichText::new(lname).monospace().size(10.5),
                            )
                            .clicked()
                        {
                            app.studio.edit_param1 = lid;
                            changed = true;
                        }
                    }
                });
            }

            // Param 1: Firmware constant choices (e.g. Bluetooth commands / Output selection)
            let p1_consts = beh.param1_constants();
            if !p1_consts.is_empty() {
                ui.horizontal_wrapped(|ui| {
                    ui.label(
                        RichText::new("ACTION (PARAM 1):")
                            .monospace()
                            .size(10.5)
                            .color(palette.accent_secondary),
                    );
                    for (cname, cval) in &p1_consts {
                        if ui
                            .selectable_label(
                                app.studio.edit_param1 == *cval,
                                RichText::new(cname).monospace().size(10.5),
                            )
                            .clicked()
                        {
                            app.studio.edit_param1 = *cval;
                            changed = true;
                        }
                    }
                });
                if let Some((min, max)) = beh.param2_range_for_p1(app.studio.edit_param1) {
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new(format!("PROFILE / INDEX ({min}..={max}):"))
                                .monospace()
                                .size(10.5),
                        );
                        let mut v = app.studio.edit_param2 as i32;
                        if ui.add(egui::Slider::new(&mut v, min..=max)).changed() {
                            app.studio.edit_param2 = v.max(0) as u32;
                            changed = true;
                        }
                    });
                }
            }

            // HID Keycode Picker for param1 and/or param2 (`&kp`, `&mt`/`&hm`, `&lt`)
            let p1_hid = beh.param1_expects_hid();
            let p2_hid = beh.param2_expects_hid();
            if p1_hid || p2_hid {
                if p1_hid && p2_hid {
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new("EDITING SLOT:")
                                .monospace()
                                .size(10.5)
                                .color(palette.text_muted),
                        );
                        if ui
                            .selectable_label(
                                app.studio.active_param_slot == 0,
                                RichText::new(format!(
                                    "HOLD (P1): {}",
                                    hid_param_to_label(app.studio.edit_param1)
                                ))
                                .monospace()
                                .size(11.0),
                            )
                            .clicked()
                        {
                            app.studio.active_param_slot = 0;
                        }
                        if ui
                            .selectable_label(
                                app.studio.active_param_slot == 1,
                                RichText::new(format!(
                                    "TAP (P2): {}",
                                    hid_param_to_label(app.studio.edit_param2)
                                ))
                                .monospace()
                                .size(11.0),
                            )
                            .clicked()
                        {
                            app.studio.active_param_slot = 1;
                        }
                    });
                } else if p2_hid {
                    app.studio.active_param_slot = 1;
                } else {
                    app.studio.active_param_slot = 0;
                }

                let target_param = if app.studio.active_param_slot == 1 {
                    &mut app.studio.edit_param2
                } else {
                    &mut app.studio.edit_param1
                };
                if show_hid_keycode_picker(
                    ui,
                    target_param,
                    &mut app.studio.key_search,
                    &mut app.studio.key_category,
                    palette,
                ) {
                    changed = true;
                }
            } else if !beh.param1_expects_layer() && p1_consts.is_empty() {
                // Generic numeric fallback for custom behaviors/macros
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Param 1:").monospace().size(10.5));
                    if ui
                        .add(egui::DragValue::new(&mut app.studio.edit_param1))
                        .changed()
                    {
                        changed = true;
                    }
                    ui.label(RichText::new("Param 2:").monospace().size(10.5));
                    if ui
                        .add(egui::DragValue::new(&mut app.studio.edit_param2))
                        .changed()
                    {
                        changed = true;
                    }
                });
            }
        }

        if changed && app.studio.instant_apply {
            app.studio.send_current_binding();
        }
    });
}

fn show_hid_keycode_picker(
    ui: &mut egui::Ui,
    param: &mut u32,
    search: &mut String,
    category: &mut &'static str,
    palette: CyberPalette,
) -> bool {
    let mut changed = false;
    let mut mods = zmk_hid_mods(*param);
    let cur_page = zmk_hid_page(*param);
    let cur_id = zmk_hid_usage_id(*param);

    // 1. Implicit Modifier Bitmask toggles + Current Value readout
    ui.add_space(4.0);
    ui.horizontal_wrapped(|ui| {
        ui.label(
            RichText::new(format!("KEY: [{}]", hid_param_to_label(*param)))
                .monospace()
                .strong()
                .size(11.0)
                .color(palette.accent_primary),
        );
        ui.separator();
        ui.label(RichText::new("MODS:").monospace().size(10.0).color(palette.text_muted));
        for (lbl, bit) in [
            ("LCtrl", MOD_LCTL),
            ("LShft", MOD_LSFT),
            ("LAlt", MOD_LALT),
            ("LGUI", MOD_LGUI),
            ("RCtrl", MOD_RCTL),
            ("RShft", MOD_RSFT),
            ("AltGr", MOD_RALT),
            ("RGUI", MOD_RGUI),
        ] {
            let on = (mods & bit) != 0;
            if ui
                .selectable_label(
                    on,
                    RichText::new(lbl)
                        .monospace()
                        .size(10.0)
                        .color(if on {
                            palette.accent_secondary
                        } else {
                            palette.text_secondary
                        }),
                )
                .clicked()
            {
                mods ^= bit;
                *param = zmk_hid_usage(cur_page, cur_id, mods);
                changed = true;
            }
        }
    });

    // 2. Search box + Category filter pills
    ui.add_space(4.0);
    ui.horizontal_wrapped(|ui| {
        ui.add(
            egui::TextEdit::singleline(search)
                .desired_width(150.0)
                .hint_text("Filter key (a, {, kp, f1...)"),
        );
        for cat in ["All", "Alpha", "Num", "Sym", "Core", "Mod", "Nav", "KP", "Fn", "Media"] {
            if ui
                .selectable_label(
                    *category == cat,
                    RichText::new(cat).monospace().size(10.0),
                )
                .clicked()
            {
                *category = cat;
            }
        }
    });

    // 3. Clickable HID key chips
    ui.add_space(4.0);
    let needle = search.trim().to_ascii_lowercase();
    egui::ScrollArea::vertical()
        .id_salt("zmk_hid_picker_scroll")
        .max_height(136.0)
        .show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = Vec2::new(4.0, 4.0);
                for entry in hid_key_catalog() {
                    if *category != "All" && entry.category != *category {
                        continue;
                    }
                    if !needle.is_empty()
                        && !entry.label.to_ascii_lowercase().contains(&needle)
                        && !entry.category.to_ascii_lowercase().contains(&needle)
                    {
                        continue;
                    }
                    let is_cur = *param == entry.param;
                    let btn = egui::Button::new(
                        RichText::new(entry.label)
                            .monospace()
                            .size(10.5)
                            .color(if is_cur {
                                Color32::from_rgb(10, 12, 16)
                            } else {
                                palette.text_primary
                            }),
                    )
                    .fill(if is_cur {
                        palette.accent_primary
                    } else {
                        palette.panel_bg_elevated
                    })
                    .min_size(Vec2::new(34.0, 24.0));
                    if ui.add(btn).clicked() {
                        // Preserve manually toggled extra mods if entry itself is unshifted;
                        // for shifted symbol chips (like `!` or `{`), apply exact entry param directly!
                        let entry_mods = zmk_hid_mods(entry.param);
                        if entry_mods != 0 {
                            *param = entry.param;
                        } else {
                            *param = zmk_hid_usage(
                                zmk_hid_page(entry.param),
                                zmk_hid_usage_id(entry.param),
                                mods,
                            );
                        }
                        changed = true;
                    }
                }
            });
        });

    changed
}

#[cfg(not(target_arch = "wasm32"))]
fn export_live_yaml(app: &mut KeybrApp) {
    let Some(ref km) = app.profile.custom_keymap else {
        return;
    };
    let target = if app.profile.keymap_path.trim().is_empty() {
        "~/.config/totem-overlay/keymap.yaml".to_string()
    } else {
        app.profile.keymap_path.clone()
    };
    let expanded = if let Some(rest) = target.strip_prefix("~/") {
        std::env::var("HOME")
            .map(|h| format!("{h}/{rest}"))
            .unwrap_or_else(|_| target.clone())
    } else {
        target.clone()
    };
    let yaml = km.to_keymap_drawer_yaml();
    match std::fs::write(&expanded, yaml) {
        Ok(()) => {
            app.studio.status = format!("Synced live keymap YAML to {target}");
            app.studio.last_error.clear();
        }
        Err(e) => {
            app.studio.last_error = format!("Failed to write {target}: {e}");
        }
    }
}
