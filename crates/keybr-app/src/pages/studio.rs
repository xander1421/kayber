//! Native Live ZMK Studio Keymap Editor Tab inside `keybr-rs`.
//!
//! Connects directly to ZMK keyboards over Linux BlueZ BLE GATT or USB CDC ACM Serial,
//! reads live firmware behaviors & layers, edits bindings directly by clicking keys on the
//! 3D Totem deck (or 2D split matrix), saves/discards changes to NVS flash, and immediately
//! syncs the live keymap into Practice / Layers / Typing Test modes.

use std::collections::{HashMap, HashSet};

use egui::{Align2, Color32, FontId, Pos2, RichText, Sense, Stroke, Vec2};
use keybr_engine::keymap::BindingKind;
use keybr_engine::zmk_studio::{
    BehaviorDetails, DeviceInfo, LockState, MOD_LALT, MOD_LCTL, MOD_LGUI, MOD_LSFT, MOD_RALT,
    MOD_RCTL, MOD_RGUI, MOD_RSFT, ZmkBinding, ZmkKeymap, hid_key_catalog, hid_param_to_label,
    zmk_hid_mods, zmk_hid_page, zmk_hid_usage, zmk_hid_usage_id, zmk_to_custom_keymap,
};

use crate::app::KeybrApp;
use crate::theme::{
    CyberPalette, SHELL_MAX_W, card_frame, centered_scroll_page, responsive_bar, with_alpha,
};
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
    pub last_scan: Option<web_time::Instant>,
    pub undo_stack: Vec<(u32, usize, ZmkBinding)>,
    pub dirty_keys: HashSet<(u32, usize)>,
    pub pending_remove_layer: Option<usize>,
    pub pending_discard_confirm: bool,
    pub awaiting_param_selection: bool,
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
                "Scan for Bluetooth or USB keyboards.".into()
            } else {
                "Use the Linux desktop app to connect over Bluetooth or USB.".into()
            },
            last_error: String::new(),
            last_scan: None,
            undo_stack: Vec::new(),
            dirty_keys: HashSet::new(),
            pending_remove_layer: None,
            pending_discard_confirm: false,
            awaiting_param_selection: false,
        }
    }

    fn typing_only(&self) -> bool {
        !self.connected && matches!(
            self.devices.get(self.selected_device_idx),
            Some(ZmkDeviceEntry::TypingOnly { .. })
        )
    }

    pub fn select_key(&mut self, pos: usize) {
        self.selected_key_pos = Some(pos);
        self.active_param_slot = 0;
        self.awaiting_param_selection = false;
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
        self.pending_remove_layer = None;
        self.awaiting_param_selection = false;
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
        if let Some(prev) = self
            .live_keymap
            .as_ref()
            .and_then(|km| km.layers.iter().find(|l| l.id == layer_id))
            .and_then(|l| l.bindings.get(pos))
            .copied()
        {
            if prev != binding {
                self.undo_stack.push((layer_id, pos, prev));
                if self.undo_stack.len() > 64 {
                    self.undo_stack.remove(0);
                }
                self.dirty_keys.insert((layer_id, pos));
            }
        }
        self.awaiting_param_selection = false;
        self.pending_discard_confirm = false;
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

/// Reset editor params to type-valid defaults when switching behaviors so stale HID codes
/// (e.g. `0x070004` from `&kp A`) are never written as invalid layer IDs or constants.
pub(crate) fn compute_behavior_switch_params(beh: &BehaviorDetails, first_layer_id: u32) -> (u32, u32) {
    const HID_KEY_A: u32 = 0x07_0004;
    const HID_KEY_LSHIFT: u32 = 0x07_00E1;
    if beh.takes_no_params() {
        return (0, 0);
    }
    if beh.param1_expects_layer() {
        let p2 = if beh.param2_expects_hid() { HID_KEY_A } else { 0 };
        return (first_layer_id, p2);
    }
    let consts = beh.param1_constants();
    if let Some(&(_, cval)) = consts.first() {
        let p2 = beh
            .param2_range_for_p1(cval)
            .map(|(min, _)| min.max(0) as u32)
            .unwrap_or(0);
        return (cval, p2);
    }
    let p1_hid = beh.param1_expects_hid();
    let p2_hid = beh.param2_expects_hid();
    if p1_hid && p2_hid {
        (HID_KEY_LSHIFT, HID_KEY_A)
    } else if p1_hid {
        (HID_KEY_A, 0)
    } else if p2_hid {
        (0, HID_KEY_A)
    } else {
        (0, 0)
    }
}

/// Pop the last Studio key edit from the undo stack and restore it in live keyboard RAM.
pub fn trigger_studio_undo(app: &mut KeybrApp) {
    if !app.studio.connected || app.studio.lock_state != LockState::Unlocked {
        return;
    }
    let Some((layer_id, key_pos, prev_binding)) = app.studio.undo_stack.pop() else {
        return;
    };
    app.studio.last_error.clear();
    app.studio.awaiting_param_selection = false;
    app.studio.client.send(StudioCommand::SetBinding {
        layer_id,
        key_position: key_pos as i32,
        binding: prev_binding,
    });
    if app.studio.active_layer_id() == Some(layer_id) && app.studio.selected_key_pos == Some(key_pos)
    {
        app.studio.edit_behavior_id = prev_binding.behavior_id as u32;
        app.studio.edit_param1 = prev_binding.param1;
        app.studio.edit_param2 = prev_binding.param2;
    }
    app.studio.status = format!(
        "Undid edit on key #{key_pos} ({} step(s) left in undo stack).",
        app.studio.undo_stack.len()
    );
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
                if app.studio.devices == devs && !devs.is_empty() { continue; }
                let previous = app.studio.devices.get(app.studio.selected_device_idx);
                app.studio.selected_device_idx = devs.iter().position(|d| Some(d) == previous).unwrap_or(0);
                app.studio.devices = devs;
                if !app.studio.connected {
                    app.studio.status = if count == 0 {
                        "No keyboards found. Connect a keyboard over Bluetooth or USB.".into()
                    } else {
                        format!("Select a keyboard to check Studio support ({count} found).")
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
                app.studio.undo_stack.clear();
                app.studio.dirty_keys.clear();
                app.studio.pending_remove_layer = None;
                app.studio.pending_discard_confirm = false;
                app.studio.awaiting_param_selection = false;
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
                if !unsaved {
                    app.studio.dirty_keys.clear();
                    app.studio.pending_discard_confirm = false;
                }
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
                if !u {
                    app.studio.dirty_keys.clear();
                    app.studio.pending_discard_confirm = false;
                }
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
    if !app.studio.connected && ZmkStudioClient::is_supported()
        && app.studio.last_scan.is_none_or(|t| t.elapsed().as_secs() >= 5)
    {
        app.studio.last_scan = Some(web_time::Instant::now());
        app.studio.client.send(StudioCommand::ScanDevices);
    }

    centered_scroll_page(ui, app.page, SHELL_MAX_W, |ui| {
        // 1. Connection, Lock Status, and Flash Save/Discard Toolbar
        card_frame(ui, palette.hud_frame(), |ui| {
            let combo_w = (ui.available_width() * 0.38).clamp(220.0, 300.0);
            ui.horizontal_wrapped(|ui| {
                ui.label(
                    RichText::new("ZMK Studio").font(crate::theme::ui_semibold(14.0)).color(palette.text_primary),
                );
                ui.separator();

                let selected_label = app
                    .studio
                    .devices
                    .get(app.studio.selected_device_idx)
                    .map(ZmkDeviceEntry::display_label)
                    .unwrap_or_else(|| "No device selected".into());
                ui.add_enabled_ui(!app.studio.connected, |ui| {
                    egui::ComboBox::from_id_salt("zmk_studio_dev_combo")
                        .selected_text(selected_label)
                        .width(combo_w)
                        .show_ui(ui, |ui| {
                            for (i, dev) in app.studio.devices.iter().enumerate() {
                                ui.selectable_value(
                                    &mut app.studio.selected_device_idx,
                                    i,
                                    dev.display_label(),
                                );
                            }
                        });
                });

                if ui
                    .add_enabled(!app.studio.connected, egui::Button::new(RichText::new("Scan").size(12.0)))
                    .clicked()
                {
                    app.studio.last_error.clear();
                    app.studio.client.send(StudioCommand::ScanDevices);
                }

                if app.studio.typing_only() {
                    if ui.button("Practice").clicked() {
                        app.page = crate::app::Page::Practice;
                    }
                    return;
                }
                if app.studio.connected {
                    if ui
                        .button(
                            RichText::new("Disconnect").size(12.0)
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
                                RichText::new("Connect")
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
                    ("Disconnected".to_string(), palette.text_muted)
                } else if app.studio.lock_state == LockState::Unlocked {
                    let dn = app
                        .studio
                        .device_info
                        .as_ref()
                        .map(|d| d.name.as_str())
                        .unwrap_or("ZMK");
                    (format!("Connected · {dn} · Unlocked"), palette.success)
                } else {
                    ("Connected · Locked".to_string(), palette.warning)
                };
                ui.label(
                    RichText::new(badge_txt)
                        .monospace()
                        .strong()
                        .size(11.0)
                        .color(badge_col),
                );
            });
            if app.studio.typing_only() {
                ui.add_space(4.0);
                ui.label("Ready for typing. This keyboard has no detected ZMK Studio interface for editing its keymap.");
                return;
            }
            // Dedicated Flash Controls row when unlocked — never collides with device bar at any width
            if app.studio.connected && app.studio.lock_state == LockState::Unlocked {
                ui.add_space(5.0);
                ui.horizontal_wrapped(|ui| {
                    draw_studio_flash_buttons(app, ui, palette);
                });
            }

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
                        let is_totem = app
                            .studio
                            .device_info
                            .as_ref()
                            .is_some_and(|d| d.name.to_ascii_lowercase().contains("totem"))
                            || app.profile.settings.cyber_fx.active_deck()
                                == keybr_engine::settings::DeckModelId::TotemSplit38;
                        let unlock_hint = if is_totem {
                            "  |  TOTEM UNLOCK: HOLD both inner thumbs (SPACE + RET) -> TAP left outer pinky (SHIFT)"
                        } else {
                            "  |  Press your keyboard's ZMK Studio Unlock combo to enable live editing."
                        };
                        ui.label(
                            RichText::new(unlock_hint)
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

        if app.studio.typing_only() {
            return;
        }

        // 2. Main Studio Workspace: 2-column on wide windows (>= 860px), stacked compact Layers bar + full-width keyboard when narrow!
        let has_live = app.studio.live_keymap.is_some();
        let can_edit = app.studio.connected && app.studio.lock_state == LockState::Unlocked && has_live;

        if ui.available_width() >= 860.0 {
            ui.horizontal_top(|ui| {
                ui.allocate_ui_with_layout(
                    Vec2::new(196.0, 355.0),
                    egui::Layout::top_down(egui::Align::Min),
                    |ui| {
                        show_layers_panel(app, ui, palette, can_edit, false);
                    },
                );
                ui.add_space(10.0);
                ui.vertical(|ui| {
                    show_studio_keyboard_stage(app, ui, palette);
                });
            });
        } else {
            show_layers_panel(app, ui, palette, can_edit, true);
            ui.add_space(8.0);
            show_studio_keyboard_stage(app, ui, palette);
        }

        ui.add_space(10.0);

        // 3. Bottom Live Key Binding Editor Card
        show_binding_editor(app, ui, palette, can_edit);
    });
}

fn draw_studio_flash_buttons(
    app: &mut KeybrApp,
    ui: &mut egui::Ui,
    palette: CyberPalette,
) {
    ui.spacing_mut().item_spacing.x = 6.0;
    let save_lbl = if app.studio.unsaved_changes {
        "Save to flash *"
    } else {
        "Save to flash"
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
        app.studio.pending_discard_confirm = false;
        app.studio.client.send(StudioCommand::SaveChanges);
    }
    if ui
        .add_enabled(
            !app.studio.undo_stack.is_empty(),
            egui::Button::new(
                RichText::new(format!("Undo ({})", app.studio.undo_stack.len()))
                    .monospace()
                    .size(10.5),
            ),
        )
        .on_hover_text("Revert last live key edit (Ctrl+Z)")
        .clicked()
    {
        trigger_studio_undo(app);
    }
    if app.studio.pending_discard_confirm {
        if ui
            .button(
                RichText::new("Confirm discard")
                    .monospace()
                    .strong()
                    .size(10.5)
                    .color(palette.danger),
            )
            .clicked()
        {
            app.studio.pending_discard_confirm = false;
            app.studio.undo_stack.clear();
            app.studio.client.send(StudioCommand::DiscardChanges);
        }
        if ui
            .button(RichText::new("Cancel").size(12.0))
            .clicked()
        {
            app.studio.pending_discard_confirm = false;
        }
    } else if ui
        .add_enabled(
            app.studio.unsaved_changes,
            egui::Button::new(RichText::new("Discard").size(12.0)),
        )
        .on_hover_text("Revert all unsaved RAM edits back to saved flash")
        .clicked()
    {
        app.studio.pending_discard_confirm = true;
    }
    if ui
        .button(RichText::new("Refresh").size(12.0))
        .clicked()
    {
        app.studio.client.send(StudioCommand::RefreshAll);
    }
    #[cfg(not(target_arch = "wasm32"))]
    if app.profile.custom_keymap.is_some()
        && ui
            .button(RichText::new("Sync YAML").size(12.0))
            .on_hover_text("Export live keymap to keymap.yaml")
            .clicked()
    {
        export_live_yaml(app);
    }
    if ui
        .button(RichText::new("Lock").size(12.0))
        .on_hover_text("Re-lock ZMK Studio on keyboard")
        .clicked()
    {
        app.studio.client.send(StudioCommand::LockKeyboard);
    }
}

fn show_layers_panel(
    app: &mut KeybrApp,
    ui: &mut egui::Ui,
    palette: CyberPalette,
    can_edit: bool,
    compact_horizontal: bool,
) {
    card_frame(ui, palette.hud_frame(), |ui| {
        if !compact_horizontal {
            ui.set_min_height(340.0);
        }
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
            format!("Layers ({cur_len}/{avail})")
        } else {
            format!("Layers ({cur_len})")
        };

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

        if compact_horizontal {
            ui.horizontal_wrapped(|ui| {
                ui.label(
                    RichText::new(hdr)
                        .monospace()
                        .strong()
                        .size(11.0)
                        .color(palette.accent_secondary),
                );
                for (idx, _id, name) in &layer_meta {
                    let active = app.studio.active_layer_idx == *idx;
                    if ui
                        .selectable_label(
                            active,
                            RichText::new(format!("{idx}: {name}"))
                                .monospace()
                                .size(11.0)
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
                }
                if can_edit
                    && ui
                        .small_button(RichText::new("+ Add").monospace().size(10.0))
                        .clicked()
                {
                    app.studio.client.send(StudioCommand::AddLayer);
                }
                ui.separator();
                if ui
                    .selectable_label(
                        !app.studio.use_flat_view,
                        RichText::new("3D keyboard").monospace().size(10.5),
                    )
                    .clicked()
                {
                    app.studio.use_flat_view = false;
                }
                if ui
                    .selectable_label(
                        app.studio.use_flat_view,
                        RichText::new("2D matrix").monospace().size(10.5),
                    )
                    .clicked()
                {
                    app.studio.use_flat_view = true;
                }
            });
            return;
        }

        ui.horizontal(|ui| {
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
                        .small_button(RichText::new("+ Add").monospace().size(10.0))
                        .clicked()
                    {
                        app.studio.client.send(StudioCommand::AddLayer);
                    }
                });
            }
        });
        ui.add_space(6.0);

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
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = 3.0;
                        if *idx > 0 {
                            if ui
                                .small_button(
                                    RichText::new("x")
                                        .monospace()
                                        .size(9.5)
                                        .color(palette.danger),
                                )
                                .on_hover_text("Remove layer")
                                .clicked()
                            {
                                app.studio.pending_remove_layer = Some(*idx);
                            }
                            ui.add_space(6.0);
                        }
                        if *idx + 1 < total_layers
                            && ui
                                .small_button(RichText::new("v").monospace().size(9.5))
                                .on_hover_text("Move layer down")
                                .clicked()
                        {
                            app.studio.pending_remove_layer = None;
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
                            app.studio.pending_remove_layer = None;
                            app.studio.client.send(StudioCommand::MoveLayer {
                                start_index: *idx as u32,
                                dest_index: (*idx - 1) as u32,
                            });
                        }
                    });
                }
            });
            if can_edit && app.studio.pending_remove_layer == Some(*idx) {
                ui.horizontal(|ui| {
                    ui.add_space(8.0);
                    ui.label(
                        RichText::new("Delete?")
                            .monospace()
                            .size(9.5)
                            .color(palette.danger),
                    );
                    if ui
                        .small_button(
                            RichText::new("Confirm")
                                .monospace()
                                .size(9.5)
                                .color(palette.danger),
                        )
                        .clicked()
                    {
                        app.studio.pending_remove_layer = None;
                        app.studio
                            .client
                            .send(StudioCommand::RemoveLayer(*idx as u32));
                    }
                    if ui
                        .small_button(RichText::new("Cancel").monospace().size(9.5))
                        .clicked()
                    {
                        app.studio.pending_remove_layer = None;
                    }
                });
            }
        }

        if can_edit {
            ui.add_space(8.0);
            ui.separator();
            ui.add_space(4.0);
            ui.label(
                RichText::new("Rename active layer")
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
                    .small_button(RichText::new("Set").monospace().size(10.0))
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
            RichText::new("Keyboard view")
                .monospace()
                .size(9.5)
                .color(palette.text_muted),
        );
        ui.horizontal(|ui| {
            if ui
                .selectable_label(
                    !app.studio.use_flat_view,
                    RichText::new("3D keyboard").monospace().size(10.5),
                )
                .clicked()
            {
                app.studio.use_flat_view = false;
            }
            if ui
                .selectable_label(
                    app.studio.use_flat_view,
                    RichText::new("2D matrix").monospace().size(10.5),
                )
                .clicked()
            {
                app.studio.use_flat_view = true;
            }
        });
    });
}

fn show_studio_keyboard_stage(app: &mut KeybrApp, ui: &mut egui::Ui, palette: CyberPalette) {
    let active_km = app.profile.active_keymap().cloned();
    let deck_matches = active_km
        .as_ref()
        .is_some_and(|km| km.key_count() == app.keyboard_3d.geometry_slot_count());

    if !app.studio.use_flat_view && deck_matches {
        app.keyboard_3d.studio_selected_pos = app.studio.selected_key_pos;
        let hovered = app.keyboard_3d.show_with_keymap(
            ui,
            340.0,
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
            ui.set_min_height(300.0);
            show_flat_split_matrix(app, ui, palette);
        });
    }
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
                "Layer {} · {} ({} keys) · Select a key to edit",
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

    let max_cols = rows.iter().map(|&(_, l, r)| l + r).max().unwrap_or(10) as f32;
    let avail_w = ui.available_width();
    let gap = if avail_w < 680.0 { 3.5f32 } else { 5.0f32 };
    let split_gap = if avail_w < 680.0 { 16.0f32 } else { 28.0f32 };
    let key_w = ((avail_w - split_gap - max_cols * gap - 8.0) / max_cols).clamp(32.0, 56.0);
    let key_h = (key_w * 0.82).clamp(34.0, 46.0);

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
                resp.widget_info(|| {
                    let mut label = format!("Position {pos}, {pri}");
                    if let Some(hold) = b.secondary_hold_label() {
                        label.push_str(&format!(", hold for {hold}"));
                    }
                    egui::WidgetInfo::selected(egui::Role::Button, resp.enabled(), selected, label)
                });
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
                // Unsaved/modified dot in top-right corner when key has pending RAM edits
                if let Some(lid) = app.studio.active_layer_id() {
                    if app.studio.dirty_keys.contains(&(lid, pos)) {
                        p.circle_filled(
                            Pos2::new(rect.right() - 5.0, rect.top() + 5.0),
                            2.4,
                            palette.warning,
                        );
                    }
                }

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

        // Header + Quick Actions (responsive so buttons never collide with slot description)
        let slot_desc = app
            .profile
            .active_keymap()
            .map(|km| format!("  ({})", km.describe_slot(pos)));
        responsive_bar(
            ui,
            780.0,
            |ui| {
                ui.label(
                    RichText::new(format!("KEY POS #{pos} · LAYER [{layer_label}]"))
                        .monospace()
                        .strong()
                        .size(12.5)
                        .color(palette.accent_primary),
                );
                if let Some(ref desc) = slot_desc {
                    ui.label(
                        RichText::new(desc)
                            .monospace()
                            .size(10.5)
                            .color(palette.text_secondary),
                    );
                }
            },
            |ui, is_rtl| {
                if !can_edit {
                    return;
                }
                ui.spacing_mut().item_spacing.x = 6.0;
                let draw_apply = |app: &mut KeybrApp, ui: &mut egui::Ui| {
                    if ui
                        .button(
                            RichText::new("Apply to keyboard")
                                .monospace()
                                .strong()
                                .size(11.0)
                                .color(palette.accent_primary),
                        )
                        .clicked()
                    {
                        app.studio.send_current_binding();
                    }
                };
                let draw_none = |app: &mut KeybrApp, ui: &mut egui::Ui| {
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
                };
                let draw_trans = |app: &mut KeybrApp, ui: &mut egui::Ui| {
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
                };
                let draw_instant = |app: &mut KeybrApp, ui: &mut egui::Ui| {
                    ui.checkbox(
                        &mut app.studio.instant_apply,
                        RichText::new("Instant apply").monospace().size(10.5),
                    );
                };
                if is_rtl {
                    draw_apply(app, ui);
                    draw_none(app, ui);
                    draw_trans(app, ui);
                    draw_instant(app, ui);
                } else {
                    draw_apply(app, ui);
                    draw_trans(app, ui);
                    draw_none(app, ui);
                    draw_instant(app, ui);
                }
            },
        );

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

        let mut behavior_switched = false;
        let mut param_changed = false;
        ui.horizontal_wrapped(|ui| {
            ui.label(
                RichText::new("Behavior").size(12.0)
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
                            behavior_switched = true;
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
                        && app.studio.edit_behavior_id != bid
                    {
                        app.studio.edit_behavior_id = bid;
                        behavior_switched = true;
                    }
                }
            }
        });

        let cur_beh = app
            .studio
            .behaviors
            .get(&app.studio.edit_behavior_id)
            .cloned();

        if behavior_switched {
            if let Some(ref beh) = cur_beh {
                let first_layer_id = app
                    .studio
                    .live_keymap
                    .as_ref()
                    .and_then(|km| km.layers.first().map(|l| l.id))
                    .unwrap_or(0);
                let (p1, p2) = compute_behavior_switch_params(beh, first_layer_id);
                app.studio.edit_param1 = p1;
                app.studio.edit_param2 = p2;
                app.studio.awaiting_param_selection = !beh.takes_no_params();
            } else {
                app.studio.edit_param1 = 0;
                app.studio.edit_param2 = 0;
                app.studio.awaiting_param_selection = true;
            }
        }

        if app.studio.awaiting_param_selection {
            ui.add_space(3.0);
            ui.label(
                RichText::new("Behavior switched — pick a parameter below or click APPLY TO KB.")
                    .monospace()
                    .size(10.0)
                    .color(palette.warning),
            );
        }

        if let Some(ref beh) = cur_beh {
            if beh.takes_no_params() {
                ui.add_space(4.0);
                ui.label(
                    RichText::new(format!("'{}' takes no parameters.", beh.display_name))
                        .monospace()
                        .size(10.5)
                        .color(palette.text_muted),
                );
                if behavior_switched && app.studio.instant_apply {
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
                            param_changed = true;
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
                            param_changed = true;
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
                            param_changed = true;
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
                            RichText::new("Editing slot").size(12.0)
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
                    param_changed = true;
                }
            } else if !beh.param1_expects_layer() && p1_consts.is_empty() {
                // Generic numeric fallback for custom behaviors/macros
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Param 1:").monospace().size(10.5));
                    if ui
                        .add(egui::DragValue::new(&mut app.studio.edit_param1))
                        .changed()
                    {
                        param_changed = true;
                    }
                    ui.label(RichText::new("Param 2:").monospace().size(10.5));
                    if ui
                        .add(egui::DragValue::new(&mut app.studio.edit_param2))
                        .changed()
                    {
                        param_changed = true;
                    }
                });
            }
        }

        if param_changed && app.studio.instant_apply {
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
        ui.label(RichText::new("Modifiers").size(12.0).color(palette.text_muted));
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
                    let response = ui.add(btn);
                    if response.gained_focus() {
                        response.scroll_to_me(None);
                    }
                    if response.clicked() {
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

#[cfg(test)]
mod tests {
    use super::compute_behavior_switch_params;
    use keybr_engine::zmk_studio::{
        BehaviorDetails, BehaviorParamSet, ParamValueDesc, ParamValueType,
    };

    fn meta(name: &str, vt: ParamValueType) -> ParamValueDesc {
        ParamValueDesc {
            name: name.into(),
            value_type: vt,
        }
    }

    #[test]
    fn behavior_switch_resets_stale_hid_codes_for_layer_and_noop_behaviors() {
        let hid = ParamValueType::HidUsage {
            keyboard_max: 0xFF,
            consumer_max: 0x3FF,
        };
        let mo = BehaviorDetails {
            id: 2,
            display_name: "Momentary Layer".into(),
            metadata: vec![BehaviorParamSet {
                param1: vec![meta("Layer", ParamValueType::LayerId)],
                param2: vec![],
            }],
        };
        assert_eq!(compute_behavior_switch_params(&mo, 0), (0, 0));
        assert_eq!(compute_behavior_switch_params(&mo, 3), (3, 0));

        let lt = BehaviorDetails {
            id: 3,
            display_name: "Layer-Tap".into(),
            metadata: vec![BehaviorParamSet {
                param1: vec![meta("Layer", ParamValueType::LayerId)],
                param2: vec![meta("Key", hid.clone())],
            }],
        };
        assert_eq!(compute_behavior_switch_params(&lt, 1), (1, 0x07_0004));

        let mt = BehaviorDetails {
            id: 5,
            display_name: "Mod-Tap".into(),
            metadata: vec![BehaviorParamSet {
                param1: vec![meta("Hold", hid.clone())],
                param2: vec![meta("Tap", hid)],
            }],
        };
        assert_eq!(compute_behavior_switch_params(&mt, 0), (0x07_00E1, 0x07_0004));

        let trans = BehaviorDetails {
            id: 4,
            display_name: "Transparent".into(),
            metadata: vec![],
        };
        assert_eq!(compute_behavior_switch_params(&trans, 2), (0, 0));
    }
}
