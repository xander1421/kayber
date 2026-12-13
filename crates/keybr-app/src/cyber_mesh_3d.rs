//! Real-time hardware-depth-buffered 3D GPU Polyhedral Mesh Engine (OpenGL 3.3 / GLES 3.0 / WebGL2).
//!
//! Supports 8 distinct procedural 3D hardware keyboards hot-swappable at runtime (<0.3ms VBO upload):
//! 1. `TotemSplit38` — Low-profile split column-staggered ergonomic keyboard (angled split halves,
//!                     splayed pinky column & wing keys, curved 3-key thumb arcs, copper case screws,
//!                     glowing corner status LEDs, silver TRRS jacks, arched braided cable, USB-C)
//! 2. `Corne42`      — Iconic 42-key CRKBD split with dual tinted OLED screens & TRRS bridge
//! 3. `Slab60`       — CNC-milled anodized titanium 60% monolith with sculpted spherical-dish keycaps
//! 4. `Sweep34`      — 34-key ultralight frameless Ferris Sweep wireless split
//! 5. `Ortho48`      — Precision 12x4 ortholinear CNC grid with exposed silver corner hex bolts
//! 6. `Sofle58`      — 58-key split with number row, dual OLED screens & 3D brushed-silver rotary knobs
//! 7. `AliceErgo`    — Angled gull-wing ergonomic unibody with split alpha clusters & LED spine
//! 8. `Dactyl2077`   — 3D tented concave curved keywell cyberdeck with sculpted suspended thumb pods

use std::sync::{Arc, Mutex};

use glow::HasContext;
use keybr_engine::keyboard::{Finger, KeyboardLayout};
use keybr_engine::settings::DeckModelId;

/// Packed GPU vertex (`12 floats = 48 bytes`).
/// `meta.x`: key_index (`0..63`), `-1` chassis, `-2` carbon plate/cable, `-3` optical LED, `-4` brushed metal,
/// `-5` brass/copper screw, `-6` OLED glass, `-7` 3D studio desk shadow-catcher plane.
/// `uv_ao.xy`: local keycap top UV `[0..1]` for 3D UV legend atlas; `uv_ao.z`: CPU-baked crevice/cavity AO `[0..1]`.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
struct MeshVertex {
    pos: [f32; 3],
    normal: [f32; 3],
    meta: [f32; 3],
    uv_ao: [f32; 3],
}

/// Vertex for baking `egui`'s font texture glyphs into our cached `1024×1024` 8×8 Keycap Legend Atlas FBO.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct LegendAtlasVertex {
    /// Atlas pixel position in `[0..1024] × [0..1024]`.
    pub pos: [f32; 2],
    /// Normalized UV into `egui`'s `TextureId::default()` font atlas.
    pub uv: [f32; 2],
    /// Channel weights: `[1.0, 0.0]` for primary tap legend (R), `[0.0, 1.0]` for secondary hold sub-legend (G).
    pub chan: [f32; 2],
}

/// CPU-tessellated legend atlas upload payload (only built & uploaded when layout/layer/keymap changes!).
#[derive(Debug, Clone)]
pub struct LegendAtlasMesh {
    pub hash: u64,
    pub verts: Vec<LegendAtlasVertex>,
    pub indices: Vec<u32>,
}

/// Keycap visual role for per-zone custom user colorways (Alpha / Modifier / Accent Thumb).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyRole {
    Alpha,
    Modifier,
    Accent,
}

/// Exact 3D spatial pose of one physical keycap inside a `DeckGeometry`.
#[derive(Debug, Clone, Copy)]
pub struct KeyTransform3D {
    pub key_index: usize,
    pub center: [f32; 3],
    /// Local Euler angles `(pitch_x, yaw_y, roll_z)` in radians.
    pub rot_xyz: [f32; 3],
    pub width: f32,
    pub depth: f32,
    pub cap_height: f32,
    pub low_profile: bool,
    pub role: KeyRole,
    /// Optional anatomical finger override for split-deck thumb clusters (`Space -> LeftThumb`, etc.).
    pub finger_override: Option<Finger>,
}

impl KeyTransform3D {
    /// Transform a point from key-local coordinates `(x, y, z)` to world coordinates.
    pub fn transform_point(&self, local: [f32; 3]) -> [f32; 3] {
        let r = rotate_euler(local, self.rot_xyz);
        [
            self.center[0] + r[0],
            self.center[1] + r[1],
            self.center[2] + r[2],
        ]
    }

    pub fn transform_normal(&self, local_n: [f32; 3]) -> [f32; 3] {
        normalize3(rotate_euler(local_n, self.rot_xyz))
    }

    /// World-space center of the sculpted keycap top dish at given spring depression `[0..1]`.
    pub fn top_world(&self, depression: f32) -> [f32; 3] {
        let y = self.cap_height - depression.clamp(-0.05, 1.15) * 0.22;
        self.transform_point([0.0, y, 0.0])
    }
}

/// Resolved 3D key transforms for the currently active physical hardware deck.
#[derive(Debug, Clone)]
pub struct DeckGeometry {
    pub model: DeckModelId,
    /// Sparse table indexed by `KeyboardLayout::keys` index (`None` if key omitted on compact split deck).
    pub keys: Vec<Option<KeyTransform3D>>,
    /// Ordered ZMK/QMK physical matrix slot -> `KeyboardLayout::keys` index (e.g., 38 slots for `TotemSplit38`).
    pub matrix_slots: Vec<usize>,
    /// Key indices with physical 3D homing bars (`F` and `J`).
    pub home_bump_keys: Vec<usize>,
}

impl DeckGeometry {
    pub fn build(model: DeckModelId, layout: &KeyboardLayout) -> Self {
        let mut keys = vec![None; layout.keys.len()];
        let find_code = |code: &str| layout.keys.iter().position(|k| k.code == code);
        let mut matrix_slots: Vec<usize> = Vec::new();
        let push_slots = |slots: &mut Vec<usize>, codes: &[&str]| {
            for &c in codes {
                if let Some(idx) = find_code(c) {
                    slots.push(idx);
                }
            }
        };

        match model {
            DeckModelId::Slab60 => {
                for k in &layout.keys {
                    let (cx, cy) = k.center();
                    let role = if matches!(k.code, "Enter" | "Space" | "Escape") {
                        KeyRole::Accent
                    } else if k.is_modifier {
                        KeyRole::Modifier
                    } else {
                        KeyRole::Alpha
                    };
                    keys[k.index] = Some(KeyTransform3D {
                        key_index: k.index,
                        center: [cx - 7.5, 0.0, cy - 2.5],
                        rot_xyz: [0.0, 0.0, 0.0],
                        width: k.width - 0.12,
                        depth: k.height - 0.12,
                        cap_height: 0.42,
                        low_profile: false,
                        role,
                        finger_override: None,
                    });
                }
            }
            DeckModelId::TotemSplit38 => {
                // Exact GEIGEIGEIST Totem 38 geometry matching user's photo:
                // Splayed pinky column (~10 deg), stepped column stagger (E tallest),
                // outer splayed pinky wing tucked beside A/Z, curved 3-key thumb fan
                // with blazing accent middle thumb key, generous split desk gap!
                let left_cols: [[&str; 3]; 5] = [
                    ["KeyQ", "KeyA", "KeyZ"],
                    ["KeyW", "KeyS", "KeyX"],
                    ["KeyE", "KeyD", "KeyC"],
                    ["KeyR", "KeyF", "KeyV"],
                    ["KeyT", "KeyG", "KeyB"],
                ];
                let right_cols: [[&str; 3]; 5] = [
                    ["KeyY", "KeyH", "KeyN"],
                    ["KeyU", "KeyJ", "KeyM"],
                    ["KeyI", "KeyK", "Comma"],
                    ["KeyO", "KeyL", "Period"],
                    ["KeyP", "Semicolon", "Slash"],
                ];
                let stagger_left = [0.68f32, 0.16, -0.22, 0.10, 0.28];
                let stagger_right = [0.28f32, 0.10, -0.22, 0.16, 0.68];

                let half_gap_x = 4.35;
                let splay = 0.19f32;

                let place_half = |lx: f32, lz: f32, side: f32, extra_yaw: f32| -> ([f32; 3], [f32; 3]) {
                    let yaw = -side * splay + extra_yaw;
                    let c = (side * splay).cos();
                    let s = (side * splay).sin();
                    let rx = lx * c - lz * s;
                    let rz = lx * s + lz * c;
                    ([side * half_gap_x + rx, 0.0, rz - 0.20], [0.0, yaw, 0.0])
                };

                for col in 0..5 {
                    let pinky_yaw = if col == 0 { 0.17 } else { 0.0 };
                    for row in 0..3 {
                        let row_off = row as f32 - 1.0;
                        let pinky_extra_x = if col == 0 { -0.18 + row_off * 0.17 } else { 0.0 };
                        let lx = (col as f32 - 2.0) * 1.02 + pinky_extra_x;
                        let lz = row_off * 1.02 + stagger_left[col];
                        if let Some(idx) = find_code(left_cols[col][row]) {
                            let (pos, rot) = place_half(lx, lz, -1.0, pinky_yaw);
                            keys[idx] = Some(KeyTransform3D {
                                key_index: idx,
                                center: pos,
                                rot_xyz: rot,
                                width: 0.90,
                                depth: 0.90,
                                cap_height: 0.25,
                                low_profile: true,
                                role: KeyRole::Alpha,
                                finger_override: None,
                            });
                        }
                    }
                }
                for col in 0..5 {
                    let pinky_yaw = if col == 4 { -0.17 } else { 0.0 };
                    for row in 0..3 {
                        let row_off = row as f32 - 1.0;
                        let pinky_extra_x = if col == 4 { 0.18 - row_off * 0.17 } else { 0.0 };
                        let lx = (col as f32 - 2.0) * 1.02 + pinky_extra_x;
                        let lz = row_off * 1.02 + stagger_right[col];
                        if let Some(idx) = find_code(right_cols[col][row]) {
                            let (pos, rot) = place_half(lx, lz, 1.0, pinky_yaw);
                            keys[idx] = Some(KeyTransform3D {
                                key_index: idx,
                                center: pos,
                                rot_xyz: rot,
                                width: 0.90,
                                depth: 0.90,
                                cap_height: 0.25,
                                low_profile: true,
                                role: KeyRole::Alpha,
                                finger_override: None,
                            });
                        }
                    }
                }

                // Splayed outer pinky wing keys (ShiftLeft & Quote — plum modifier colorway!)
                if let Some(idx) = find_code("ShiftLeft") {
                    let (pos, rot) = place_half(-3.16, 1.48, -1.0, 0.18);
                    keys[idx] = Some(KeyTransform3D {
                        key_index: idx,
                        center: pos,
                        rot_xyz: rot,
                        width: 0.90,
                        depth: 0.90,
                        cap_height: 0.25,
                        low_profile: true,
                        role: KeyRole::Modifier,
                        finger_override: Some(Finger::LeftPinky),
                    });
                }
                if let Some(idx) = find_code("Quote") {
                    let (pos, rot) = place_half(3.16, 1.48, 1.0, -0.18);
                    keys[idx] = Some(KeyTransform3D {
                        key_index: idx,
                        center: pos,
                        rot_xyz: rot,
                        width: 0.90,
                        depth: 0.90,
                        cap_height: 0.25,
                        low_profile: true,
                        role: KeyRole::Modifier,
                        finger_override: Some(Finger::RightPinky),
                    });
                }

                // 3-key curved thumb arcs: outer plum mods flanking blazing Coral-Red middle thumb (SPACE & BKSP)!
                let left_thumbs = [
                    ("AltLeft", 0.52f32, 2.28f32, -0.02f32, KeyRole::Modifier),
                    ("Space", 1.56, 2.46, -0.24, KeyRole::Accent),
                    ("Tab", 2.58, 2.86, -0.48, KeyRole::Modifier),
                ];
                for (code, lx, lz, ey, role) in left_thumbs {
                    if let Some(idx) = find_code(code) {
                        let (pos, rot) = place_half(lx, lz, -1.0, ey);
                        keys[idx] = Some(KeyTransform3D {
                            key_index: idx,
                            center: pos,
                            rot_xyz: rot,
                            width: 0.92,
                            depth: 0.96,
                            cap_height: 0.25,
                            low_profile: true,
                            role,
                            finger_override: Some(Finger::LeftThumb),
                        });
                    }
                }
                let right_thumbs = [
                    ("Enter", -2.58f32, 2.86f32, 0.48f32, KeyRole::Modifier),
                    ("Backspace", -1.56, 2.46, 0.24, KeyRole::Accent),
                    ("ShiftRight", -0.52, 2.28, 0.02, KeyRole::Modifier),
                ];
                for (code, lx, lz, ey, role) in right_thumbs {
                    if let Some(idx) = find_code(code) {
                        let (pos, rot) = place_half(lx, lz, 1.0, ey);
                        keys[idx] = Some(KeyTransform3D {
                            key_index: idx,
                            center: pos,
                            rot_xyz: rot,
                            width: 0.92,
                            depth: 0.96,
                            cap_height: 0.25,
                            low_profile: true,
                            role,
                            finger_override: Some(Finger::RightThumb),
                        });
                    }
                }
                // Canonical 38-key ZMK Totem matrix order: 10 + 10 + 12 (outer pinky wings) + 6 thumbs
                push_slots(
                    &mut matrix_slots,
                    &[
                        "KeyQ", "KeyW", "KeyE", "KeyR", "KeyT", "KeyY", "KeyU", "KeyI", "KeyO", "KeyP",
                        "KeyA", "KeyS", "KeyD", "KeyF", "KeyG", "KeyH", "KeyJ", "KeyK", "KeyL", "Semicolon",
                        "ShiftLeft", "KeyZ", "KeyX", "KeyC", "KeyV", "KeyB", "KeyN", "KeyM", "Comma", "Period", "Slash", "Quote",
                        "AltLeft", "Space", "Tab", "Enter", "Backspace", "ShiftRight",
                    ],
                );
            }
            DeckModelId::Corne42 => {
                // Iconic 42-key CRKBD Corne Split (6 columns x 3 rows + 3 thumb keys per half + OLED screens!)
                let left_cols: [[&str; 3]; 6] = [
                    ["Tab", "CapsLock", "ShiftLeft"],
                    ["KeyQ", "KeyA", "KeyZ"],
                    ["KeyW", "KeyS", "KeyX"],
                    ["KeyE", "KeyD", "KeyC"],
                    ["KeyR", "KeyF", "KeyV"],
                    ["KeyT", "KeyG", "KeyB"],
                ];
                let right_cols: [[&str; 3]; 6] = [
                    ["KeyY", "KeyH", "KeyN"],
                    ["KeyU", "KeyJ", "KeyM"],
                    ["KeyI", "KeyK", "Comma"],
                    ["KeyO", "KeyL", "Period"],
                    ["KeyP", "Semicolon", "Slash"],
                    ["Backspace", "Quote", "ShiftRight"],
                ];
                let stag_l = [0.32f32, 0.30, 0.12, -0.14, 0.06, 0.22];
                let stag_r = [0.22f32, 0.06, -0.14, 0.12, 0.30, 0.32];
                let gap = 4.65;
                let splay = 0.12f32;
                let place = |lx: f32, lz: f32, side: f32, ey: f32| {
                    let yaw = -side * splay + ey;
                    let c = (side * splay).cos();
                    let s = (side * splay).sin();
                    ([side * gap + (lx * c - lz * s), 0.0, (lx * s + lz * c) - 0.15], [0.0, yaw, 0.0])
                };
                for col in 0..6 {
                    let lx = (col as f32 - 2.5) * 1.02;
                    for row in 0..3 {
                        if let Some(idx) = find_code(left_cols[col][row]) {
                            let (pos, rot) = place(lx, (row as f32 - 1.0) * 1.02 + stag_l[col], -1.0, 0.0);
                            keys[idx] = Some(KeyTransform3D {
                                key_index: idx,
                                center: pos,
                                rot_xyz: rot,
                                width: 0.90,
                                depth: 0.90,
                                cap_height: 0.26,
                                low_profile: true,
                                role: if col == 0 { KeyRole::Modifier } else { KeyRole::Alpha },
                                finger_override: None,
                            });
                        }
                        if let Some(idx) = find_code(right_cols[col][row]) {
                            let (pos, rot) = place(lx, (row as f32 - 1.0) * 1.02 + stag_r[col], 1.0, 0.0);
                            keys[idx] = Some(KeyTransform3D {
                                key_index: idx,
                                center: pos,
                                rot_xyz: rot,
                                width: 0.90,
                                depth: 0.90,
                                cap_height: 0.26,
                                low_profile: true,
                                role: if col == 5 { KeyRole::Modifier } else { KeyRole::Alpha },
                                finger_override: None,
                            });
                        }
                    }
                }
                for (code, lx, lz, side, ey, role) in [
                    ("ControlLeft", 1.15f32, 2.28f32, -1.0f32, 0.0f32, KeyRole::Modifier),
                    ("AltLeft", 2.20, 2.38, -1.0, -0.18, KeyRole::Modifier),
                    ("Space", 3.30, 2.62, -1.0, -0.35, KeyRole::Accent),
                    ("Enter", -3.30, 2.62, 1.0, 0.35, KeyRole::Accent),
                    ("AltRight", -2.20, 2.38, 1.0, 0.18, KeyRole::Modifier),
                    ("ControlRight", -1.15, 2.28, 1.0, 0.0, KeyRole::Modifier),
                ] {
                    if let Some(idx) = find_code(code) {
                        let (pos, rot) = place(lx, lz, side, ey);
                        keys[idx] = Some(KeyTransform3D {
                            key_index: idx,
                            center: pos,
                            rot_xyz: rot,
                            width: 0.92,
                            depth: if matches!(code, "Space" | "Enter") { 1.28 } else { 0.92 },
                            cap_height: 0.26,
                            low_profile: true,
                            role,
                            finger_override: Some(if side < 0.0 { Finger::LeftThumb } else { Finger::RightThumb }),
                        });
                    }
                }
                // Canonical 42-key Corne CRKBD matrix order: 12 + 12 + 12 + 6 thumbs
                push_slots(
                    &mut matrix_slots,
                    &[
                        "Tab", "KeyQ", "KeyW", "KeyE", "KeyR", "KeyT", "KeyY", "KeyU", "KeyI", "KeyO", "KeyP", "Backspace",
                        "CapsLock", "KeyA", "KeyS", "KeyD", "KeyF", "KeyG", "KeyH", "KeyJ", "KeyK", "KeyL", "Semicolon", "Quote",
                        "ShiftLeft", "KeyZ", "KeyX", "KeyC", "KeyV", "KeyB", "KeyN", "KeyM", "Comma", "Period", "Slash", "ShiftRight",
                        "ControlLeft", "AltLeft", "Space", "Enter", "AltRight", "ControlRight",
                    ],
                );
            }
            DeckModelId::Sweep34 => {
                // Ultralight 34-key Ferris Sweep split (5x3 + 2 curved thumb keys, aggressive pinky drop!)
                let left_cols: [[&str; 3]; 5] = [
                    ["KeyQ", "KeyA", "KeyZ"],
                    ["KeyW", "KeyS", "KeyX"],
                    ["KeyE", "KeyD", "KeyC"],
                    ["KeyR", "KeyF", "KeyV"],
                    ["KeyT", "KeyG", "KeyB"],
                ];
                let right_cols: [[&str; 3]; 5] = [
                    ["KeyY", "KeyH", "KeyN"],
                    ["KeyU", "KeyJ", "KeyM"],
                    ["KeyI", "KeyK", "Comma"],
                    ["KeyO", "KeyL", "Period"],
                    ["KeyP", "Semicolon", "Slash"],
                ];
                let stag_l = [0.85f32, 0.24, -0.18, 0.14, 0.34];
                let stag_r = [0.34f32, 0.14, -0.18, 0.24, 0.85];
                let gap = 3.95;
                let splay = 0.24f32;
                let place = |lx: f32, lz: f32, side: f32, ey: f32| {
                    let yaw = -side * splay + ey;
                    let c = (side * splay).cos();
                    let s = (side * splay).sin();
                    ([side * gap + (lx * c - lz * s), 0.0, (lx * s + lz * c) - 0.15], [0.0, yaw, 0.0])
                };
                for col in 0..5 {
                    let lx = (col as f32 - 2.0) * 1.00;
                    for row in 0..3 {
                        if let Some(idx) = find_code(left_cols[col][row]) {
                            let (pos, rot) = place(lx, (row as f32 - 1.0) * 1.00 + stag_l[col], -1.0, 0.0);
                            keys[idx] = Some(KeyTransform3D {
                                key_index: idx, center: pos, rot_xyz: rot,
                                width: 0.88, depth: 0.88, cap_height: 0.22, low_profile: true, role: KeyRole::Alpha,
                                finger_override: None,
                            });
                        }
                        if let Some(idx) = find_code(right_cols[col][row]) {
                            let (pos, rot) = place(lx, (row as f32 - 1.0) * 1.00 + stag_r[col], 1.0, 0.0);
                            keys[idx] = Some(KeyTransform3D {
                                key_index: idx, center: pos, rot_xyz: rot,
                                width: 0.88, depth: 0.88, cap_height: 0.22, low_profile: true, role: KeyRole::Alpha,
                                finger_override: None,
                            });
                        }
                    }
                }
                for (code, lx, lz, side, ey, role) in [
                    ("ShiftLeft", 1.38f32, 2.30f32, -1.0f32, -0.16f32, KeyRole::Modifier),
                    ("Space", 2.48, 2.55, -1.0, -0.34, KeyRole::Accent),
                    ("Backspace", -2.48, 2.55, 1.0, 0.34, KeyRole::Accent),
                    ("Enter", -1.38, 2.30, 1.0, 0.16, KeyRole::Modifier),
                ] {
                    if let Some(idx) = find_code(code) {
                        let (pos, rot) = place(lx, lz, side, ey);
                        keys[idx] = Some(KeyTransform3D {
                            key_index: idx, center: pos, rot_xyz: rot,
                            width: 0.90, depth: 0.96, cap_height: 0.22, low_profile: true, role,
                            finger_override: Some(if side < 0.0 { Finger::LeftThumb } else { Finger::RightThumb }),
                        });
                    }
                }
                // Canonical 34-key Ferris Sweep matrix order: 10 + 10 + 10 + 4 thumbs
                push_slots(
                    &mut matrix_slots,
                    &[
                        "KeyQ", "KeyW", "KeyE", "KeyR", "KeyT", "KeyY", "KeyU", "KeyI", "KeyO", "KeyP",
                        "KeyA", "KeyS", "KeyD", "KeyF", "KeyG", "KeyH", "KeyJ", "KeyK", "KeyL", "Semicolon",
                        "KeyZ", "KeyX", "KeyC", "KeyV", "KeyB", "KeyN", "KeyM", "Comma", "Period", "Slash",
                        "ShiftLeft", "Space", "Backspace", "Enter",
                    ],
                );
            }
            DeckModelId::Ortho48 => {
                let grid_rows: [[&str; 12]; 4] = [
                    ["Tab", "KeyQ", "KeyW", "KeyE", "KeyR", "KeyT", "KeyY", "KeyU", "KeyI", "KeyO", "KeyP", "Backspace"],
                    ["CapsLock", "KeyA", "KeyS", "KeyD", "KeyF", "KeyG", "KeyH", "KeyJ", "KeyK", "KeyL", "Semicolon", "Quote"],
                    ["ShiftLeft", "KeyZ", "KeyX", "KeyC", "KeyV", "KeyB", "KeyN", "KeyM", "Comma", "Period", "Slash", "Enter"],
                    ["ControlLeft", "MetaLeft", "AltLeft", "Minus", "Equal", "Space", "Space", "BracketLeft", "BracketRight", "Backslash", "AltRight", "ShiftRight"],
                ];
                for (r, row) in grid_rows.iter().enumerate() {
                    for (c, &code) in row.iter().enumerate() {
                        if code == "Space" && c == 6 {
                            continue;
                        }
                        if let Some(idx) = find_code(code) {
                            let w = if code == "Space" { 1.88 } else { 0.88 };
                            let cx = if code == "Space" { 0.0 } else { (c as f32 - 5.5) * 1.02 };
                            let cz = (r as f32 - 1.5) * 1.02;
                            let role = if matches!(code, "Space" | "Enter") {
                                KeyRole::Accent
                            } else if c == 0 || c == 11 || r == 3 {
                                KeyRole::Modifier
                            } else {
                                KeyRole::Alpha
                            };
                            keys[idx] = Some(KeyTransform3D {
                                key_index: idx,
                                center: [cx, 0.0, cz],
                                rot_xyz: [0.0, 0.0, 0.0],
                                width: w,
                                depth: 0.88,
                                cap_height: 0.36,
                                low_profile: false,
                                role,
                                finger_override: None,
                            });
                        }
                    }
                }
            }
            DeckModelId::Sofle58 => {
                // Full 58-key Sofle RGB split: 6x4 main grid + number row + 5 thumb keys + rotary encoder knobs!
                let left_cols: [[&str; 4]; 6] = [
                    ["Backquote", "Tab", "CapsLock", "ShiftLeft"],
                    ["Digit1", "KeyQ", "KeyA", "KeyZ"],
                    ["Digit2", "KeyW", "KeyS", "KeyX"],
                    ["Digit3", "KeyE", "KeyD", "KeyC"],
                    ["Digit4", "KeyR", "KeyF", "KeyV"],
                    ["Digit5", "KeyT", "KeyG", "KeyB"],
                ];
                let right_cols: [[&str; 4]; 6] = [
                    ["Digit6", "KeyY", "KeyH", "KeyN"],
                    ["Digit7", "KeyU", "KeyJ", "KeyM"],
                    ["Digit8", "KeyI", "KeyK", "Comma"],
                    ["Digit9", "KeyO", "KeyL", "Period"],
                    ["Digit0", "KeyP", "Semicolon", "Slash"],
                    ["Backspace", "BracketLeft", "Quote", "ShiftRight"],
                ];
                let stag_l = [0.30f32, 0.28, 0.10, -0.14, 0.06, 0.20];
                let stag_r = [0.20f32, 0.06, -0.14, 0.10, 0.28, 0.30];
                let gap = 4.75;
                let splay = 0.11f32;
                let place = |lx: f32, lz: f32, side: f32, ey: f32| {
                    let yaw = -side * splay + ey;
                    let c = (side * splay).cos();
                    let s = (side * splay).sin();
                    ([side * gap + (lx * c - lz * s), 0.0, (lx * s + lz * c) - 0.10], [0.0, yaw, 0.0])
                };
                for col in 0..6 {
                    let lx = (col as f32 - 2.5) * 1.00;
                    for row in 0..4 {
                        if let Some(idx) = find_code(left_cols[col][row]) {
                            let (pos, rot) = place(lx, (row as f32 - 1.5) * 1.00 + stag_l[col], -1.0, 0.0);
                            keys[idx] = Some(KeyTransform3D {
                                key_index: idx, center: pos, rot_xyz: rot,
                                width: 0.88, depth: 0.88, cap_height: 0.34, low_profile: false,
                                role: if col == 0 { KeyRole::Modifier } else { KeyRole::Alpha },
                                finger_override: None,
                            });
                        }
                        if let Some(idx) = find_code(right_cols[col][row]) {
                            let (pos, rot) = place(lx, (row as f32 - 1.5) * 1.00 + stag_r[col], 1.0, 0.0);
                            keys[idx] = Some(KeyTransform3D {
                                key_index: idx, center: pos, rot_xyz: rot,
                                width: 0.88, depth: 0.88, cap_height: 0.34, low_profile: false,
                                role: if col == 5 { KeyRole::Modifier } else { KeyRole::Alpha },
                                finger_override: None,
                            });
                        }
                    }
                }
                for (code, lx, lz, side, ey, role) in [
                    ("ControlLeft", 0.30f32, 2.65f32, -1.0f32, 0.0f32, KeyRole::Modifier),
                    ("MetaLeft", 1.32, 2.70, -1.0, -0.08, KeyRole::Modifier),
                    ("AltLeft", 2.34, 2.82, -1.0, -0.18, KeyRole::Modifier),
                    ("Space", 3.42, 3.04, -1.0, -0.34, KeyRole::Accent),
                    ("Enter", -3.42, 3.04, 1.0, 0.34, KeyRole::Accent),
                    ("AltRight", -2.34, 2.82, 1.0, 0.18, KeyRole::Modifier),
                    ("MetaRight", -1.32, 2.70, 1.0, 0.08, KeyRole::Modifier),
                    ("ControlRight", -0.30, 2.65, 1.0, 0.0, KeyRole::Modifier),
                ] {
                    if let Some(idx) = find_code(code) {
                        let (pos, rot) = place(lx, lz, side, ey);
                        keys[idx] = Some(KeyTransform3D {
                            key_index: idx, center: pos, rot_xyz: rot,
                            width: 0.90, depth: if matches!(code, "Space" | "Enter") { 1.24 } else { 0.90 },
                            cap_height: 0.34, low_profile: false, role,
                            finger_override: Some(if side < 0.0 { Finger::LeftThumb } else { Finger::RightThumb }),
                        });
                    }
                }
            }
            DeckModelId::AliceErgo => {
                let angle = 0.19f32;
                for k in &layout.keys {
                    let (cx_raw, cy_raw) = k.center();
                    let is_left = k.finger.hand() == keybr_engine::keyboard::Hand::Left
                        && k.code != "Space";
                    let is_space = k.code == "Space";
                    let side = if is_left { -1.0f32 } else { 1.0f32 };
                    let role = if matches!(k.code, "Space" | "Enter") {
                        KeyRole::Accent
                    } else if k.is_modifier {
                        KeyRole::Modifier
                    } else {
                        KeyRole::Alpha
                    };
                    if is_space {
                        keys[k.index] = Some(KeyTransform3D {
                            key_index: k.index,
                            center: [0.0, 0.0, 2.25],
                            rot_xyz: [0.0, 0.0, 0.0],
                            width: 4.8,
                            depth: 0.88,
                            cap_height: 0.40,
                            low_profile: false,
                            role,
                            finger_override: None,
                        });
                        continue;
                    }
                    let pivot_x = side * 3.8;
                    let lx = (cx_raw - 7.5) - pivot_x + side * 0.48;
                    let lz = cy_raw - 2.5;
                    let c = (side * angle).cos();
                    let s = (side * angle).sin();
                    let rx = lx * c - lz * s;
                    let rz = lx * s + lz * c;
                    keys[k.index] = Some(KeyTransform3D {
                        key_index: k.index,
                        center: [pivot_x + rx, 0.0, rz],
                        rot_xyz: [0.0, -side * angle, 0.0],
                        width: (k.width - 0.13).max(0.75),
                        depth: 0.87,
                        cap_height: 0.40,
                        low_profile: false,
                        role,
                        finger_override: None,
                    });
                }
            }
            DeckModelId::Dactyl2077 => {
                let left_cols: [[&str; 4]; 5] = [
                    ["Digit1", "KeyQ", "KeyA", "KeyZ"],
                    ["Digit2", "KeyW", "KeyS", "KeyX"],
                    ["Digit3", "KeyE", "KeyD", "KeyC"],
                    ["Digit4", "KeyR", "KeyF", "KeyV"],
                    ["Digit5", "KeyT", "KeyG", "KeyB"],
                ];
                let right_cols: [[&str; 4]; 5] = [
                    ["Digit6", "KeyY", "KeyH", "KeyN"],
                    ["Digit7", "KeyU", "KeyJ", "KeyM"],
                    ["Digit8", "KeyI", "KeyK", "Comma"],
                    ["Digit9", "KeyO", "KeyL", "Period"],
                    ["Digit0", "KeyP", "Semicolon", "Slash"],
                ];
                let tent_roll = 0.28f32;
                let yaw_splay = 0.18f32;

                let place_well = |col: usize, row: usize, side: f32| -> ([f32; 3], [f32; 3]) {
                    let c_off = col as f32 - 2.0;
                    let r_off = row as f32 - 1.5;
                    let bowl_y = 0.18 * r_off * r_off + 0.055 * c_off * c_off;
                    let row_pitch = -r_off * 0.22;
                    let lx = c_off * 1.00;
                    let lz = r_off * 0.96;
                    let tr = -side * tent_roll;
                    let tx = lx * tr.cos() - bowl_y * tr.sin();
                    let ty = lx * tr.sin() + bowl_y * tr.cos() + 0.72;
                    let ys = side * yaw_splay;
                    let sx = tx * ys.cos() - lz * ys.sin();
                    let sz = tx * ys.sin() + lz * ys.cos();
                    (
                        [side * 3.95 + sx, ty, sz - 0.25],
                        [row_pitch, -side * yaw_splay, tr],
                    )
                };

                for col in 0..5 {
                    for row in 0..4 {
                        if let Some(idx) = find_code(left_cols[col][row]) {
                            let (pos, rot) = place_well(col, row, -1.0);
                            keys[idx] = Some(KeyTransform3D {
                                key_index: idx, center: pos, rot_xyz: rot,
                                width: 0.88, depth: 0.88, cap_height: 0.36, low_profile: false,
                                role: KeyRole::Alpha,
                                finger_override: None,
                            });
                        }
                        if let Some(idx) = find_code(right_cols[col][row]) {
                            let (pos, rot) = place_well(col, row, 1.0);
                            keys[idx] = Some(KeyTransform3D {
                                key_index: idx, center: pos, rot_xyz: rot,
                                width: 0.88, depth: 0.88, cap_height: 0.36, low_profile: false,
                                role: KeyRole::Alpha,
                                finger_override: None,
                            });
                        }
                    }
                }
                let thumbs = [
                    ("ShiftLeft", -2.25f32, 0.38f32, 2.25f32, -0.22f32, 0.30f32, 0.22f32, KeyRole::Modifier, Finger::LeftThumb),
                    ("Space", -1.20, 0.32, 2.48, -0.24, 0.42, 0.26, KeyRole::Accent, Finger::LeftThumb),
                    ("Enter", 1.20, 0.32, 2.48, -0.24, -0.42, -0.26, KeyRole::Accent, Finger::RightThumb),
                    ("Backspace", 2.25, 0.38, 2.25, -0.22, -0.30, -0.22, KeyRole::Modifier, Finger::RightThumb),
                ];
                for (code, x, y, z, px, ry, rz, role, thumb_f) in thumbs {
                    if let Some(idx) = find_code(code) {
                        keys[idx] = Some(KeyTransform3D {
                            key_index: idx, center: [x, y, z], rot_xyz: [px, ry, rz],
                            width: 0.94, depth: 1.02, cap_height: 0.36, low_profile: false, role,
                            finger_override: Some(thumb_f),
                        });
                    }
                }
                // 34-key Dactyl keywell matrix order: 10 + 10 + 10 + 4 thumbs
                push_slots(
                    &mut matrix_slots,
                    &[
                        "KeyQ", "KeyW", "KeyE", "KeyR", "KeyT", "KeyY", "KeyU", "KeyI", "KeyO", "KeyP",
                        "KeyA", "KeyS", "KeyD", "KeyF", "KeyG", "KeyH", "KeyJ", "KeyK", "KeyL", "Semicolon",
                        "KeyZ", "KeyX", "KeyC", "KeyV", "KeyB", "KeyN", "KeyM", "Comma", "Period", "Slash",
                        "ShiftLeft", "Space", "Enter", "Backspace",
                    ],
                );
            }
        }

        let home_bump_keys = layout
            .keys
            .iter()
            .filter(|k| k.is_home_bump)
            .map(|k| k.index)
            .collect();

        Self {
            model,
            keys,
            matrix_slots,
            home_bump_keys,
        }
    }

    pub fn key_pose(&self, key_index: usize) -> Option<&KeyTransform3D> {
        self.keys.get(key_index).and_then(|o| o.as_ref())
    }

    pub fn slot_key_index(&self, matrix_pos: usize) -> Option<usize> {
        self.matrix_slots.get(matrix_pos).copied()
    }

    pub fn pos_for_key_index(&self, key_index: usize) -> Option<usize> {
        self.matrix_slots.iter().position(|&idx| idx == key_index)
    }

    /// World-space horizontal half-extents `(half_w, half_d)` for exact telephoto viewport framing.
    pub fn world_half_extents(&self) -> (f32, f32) {
        let mut max_x = 6.2f32;
        let mut max_z = 2.8f32;
        for pose in self.keys.iter().flatten() {
            max_x = max_x.max(pose.center[0].abs() + pose.width * 0.65);
            max_z = max_z.max(pose.center[2].abs() + pose.depth * 0.65);
        }
        (max_x + 0.9, max_z + 0.8)
    }

    /// Analytical OBB desk-shadow footprints (`boxes`: `[cx, cz, hw, hd]`, `rots`: `[cos_y, sin_y, radius, strength]`,
    /// `cable`: `[x0, z0, x1, z1]` with `x0 == x1` when no cable).
    pub fn shadow_footprints(&self) -> ([[f32; 4]; 6], [[f32; 4]; 6], [f32; 4]) {
        let mut boxes = [[0.0f32; 4]; 6];
        let mut rots = [[1.0f32, 0.0, 0.25, 0.0]; 6];
        let mut cable = [0.0f32; 4];

        let rot_pt = |side: f32, gap: f32, splay: f32, lx: f32, lz: f32, z_off: f32| -> (f32, f32) {
            let c = (side * splay).cos();
            let s = (side * splay).sin();
            (side * gap + (lx * c - lz * s), (lx * s + lz * c) + z_off)
        };

        match self.model {
            DeckModelId::TotemSplit38 => {
                let gap = 4.35f32;
                let splay = 0.19f32;
                for (i, side) in [-1.0f32, 1.0f32].into_iter().enumerate() {
                    let yaw = side * splay;
                    let (cx, cz) = rot_pt(side, gap, splay, -side * 0.05, 0.08, -0.20);
                    boxes[i] = [cx, cz, 2.86, 1.92];
                    rots[i] = [yaw.cos(), yaw.sin(), 0.35, 1.0];

                    let (tx, tz) = rot_pt(side, gap, splay, -side * 1.55, 2.38, -0.20);
                    boxes[2 + i] = [tx, tz, 1.78, 1.05];
                    rots[2 + i] = [yaw.cos(), yaw.sin(), 0.35, 0.92];

                    let (wx, wz) = rot_pt(side, gap, splay, side * 3.16, 1.48, -0.20);
                    let wy = yaw + side * 0.18;
                    boxes[4 + i] = [wx, wz, 0.72, 0.72];
                    rots[4 + i] = [wy.cos(), wy.sin(), 0.26, 0.88];
                }
                let (x0, z0) = rot_pt(-1.0, gap, splay, 1.92, -2.50, -0.20);
                let (x1, z1) = rot_pt(1.0, gap, splay, -1.92, -2.50, -0.20);
                cable = [x0, z0, x1, z1];
            }
            DeckModelId::Corne42 => {
                let gap = 4.65f32;
                let splay = 0.12f32;
                for (i, side) in [-1.0f32, 1.0f32].into_iter().enumerate() {
                    let yaw = side * splay;
                    let (cx, cz) = rot_pt(side, gap, splay, -side * 0.25, 0.12, -0.15);
                    boxes[i] = [cx, cz, 3.72, 1.92];
                    rots[i] = [yaw.cos(), yaw.sin(), 0.30, 1.0];

                    let (tx, tz) = rot_pt(side, gap, splay, -side * 2.20, 2.45, -0.15);
                    boxes[2 + i] = [tx, tz, 1.75, 0.88];
                    rots[2 + i] = [yaw.cos(), yaw.sin(), 0.28, 0.90];
                }
                cable = [-1.40, -1.85, 1.40, -1.85];
            }
            DeckModelId::Sweep34 => {
                let gap = 3.95f32;
                let splay = 0.24f32;
                for (i, side) in [-1.0f32, 1.0f32].into_iter().enumerate() {
                    let yaw = side * splay;
                    let (cx, cz) = rot_pt(side, gap, splay, 0.0, 0.22, -0.15);
                    boxes[i] = [cx, cz, 2.60, 1.92];
                    rots[i] = [yaw.cos(), yaw.sin(), 0.32, 0.95];

                    let (tx, tz) = rot_pt(side, gap, splay, -side * 1.90, 2.38, -0.15);
                    boxes[2 + i] = [tx, tz, 1.18, 0.68];
                    rots[2 + i] = [yaw.cos(), yaw.sin(), 0.25, 0.85];
                }
            }
            DeckModelId::Sofle58 => {
                let gap = 4.75f32;
                let splay = 0.11f32;
                for (i, side) in [-1.0f32, 1.0f32].into_iter().enumerate() {
                    let yaw = side * splay;
                    let (cx, cz) = rot_pt(side, gap, splay, -side * 0.30, 0.04, -0.10);
                    boxes[i] = [cx, cz, 3.70, 2.40];
                    rots[i] = [yaw.cos(), yaw.sin(), 0.30, 1.0];

                    let (tx, tz) = rot_pt(side, gap, splay, -side * 1.90, 2.85, -0.10);
                    boxes[2 + i] = [tx, tz, 2.15, 0.82];
                    rots[2 + i] = [yaw.cos(), yaw.sin(), 0.28, 0.90];
                }
                cable = [-1.40, -2.35, 1.40, -2.35];
            }
            DeckModelId::Slab60 => {
                boxes[0] = [0.0, 0.01, 7.98, 2.94];
                rots[0] = [1.0, 0.0, 0.24, 1.0];
            }
            DeckModelId::Ortho48 => {
                boxes[0] = [0.0, 0.0, 6.60, 2.44];
                rots[0] = [1.0, 0.0, 0.24, 1.0];
            }
            DeckModelId::AliceErgo => {
                let a = 0.19f32;
                boxes[0] = [-3.85, 0.0, 4.18, 2.86];
                rots[0] = [(-a).cos(), (-a).sin(), 0.28, 1.0];
                boxes[1] = [3.85, 0.0, 4.18, 2.86];
                rots[1] = [a.cos(), a.sin(), 0.28, 1.0];
                boxes[2] = [0.0, 0.15, 2.80, 2.80];
                rots[2] = [1.0, 0.0, 0.24, 0.95];
            }
            DeckModelId::Dactyl2077 => {
                let splay = 0.18f32;
                boxes[0] = [-3.85, -0.25, 3.05, 2.38];
                rots[0] = [(-splay).cos(), (-splay).sin(), 0.40, 0.82];
                boxes[1] = [3.85, -0.25, 3.05, 2.38];
                rots[1] = [splay.cos(), splay.sin(), 0.40, 0.82];
                boxes[2] = [-1.62, 2.38, 1.28, 0.78];
                rots[2] = [(-0.36f32).cos(), (-0.36f32).sin(), 0.30, 0.75];
                boxes[3] = [1.62, 2.38, 1.28, 0.78];
                rots[3] = [(0.36f32).cos(), (0.36f32).sin(), 0.30, 0.75];
                cable = [-1.45, -2.15, 1.45, -2.15];
            }
        }
        (boxes, rots, cable)
    }
}

/// Per-frame GPU uniform bundle driving articulated keycaps, 3D UV legends, studio IBL, and analytical desk shadows.
#[derive(Debug, Clone)]
pub struct DeckMeshUniforms {
    pub mvp: [f32; 16],
    pub eye_pos: [f32; 3],
    pub time: f32,
    pub wpm_energy: f32,
    pub fx_intensity: f32,
    pub is_light: f32,
    pub chassis_col: [f32; 3],
    pub accent_pri: [f32; 3],
    pub accent_sec: [f32; 3],
    pub accent_ter: [f32; 3],
    pub dyn_light_pos: [f32; 4],
    pub dyn_light_col: [f32; 3],
    pub shockwave: [f32; 4],
    pub key_depth: [f32; 64],
    /// `[r, g, b, glow]` in sRGB (shader decodes `rgb` to linear; `a` carries per-key radiance glow).
    pub key_tint: [[f32; 4]; 64],
    /// `[r, g, b, alpha]` primary keycap legend color (sRGB) + fade alpha.
    pub key_leg_pri: [[f32; 4]; 64],
    /// `[r, g, b, alpha]` secondary hold sub-legend color (sRGB) + fade alpha.
    pub key_leg_sub: [[f32; 4]; 64],
    pub shadow_boxes: [[f32; 4]; 6],
    pub shadow_rots: [[f32; 4]; 6],
    pub cable_shadow: [f32; 4],
}

impl Default for DeckMeshUniforms {
    fn default() -> Self {
        Self {
            mvp: mat4_identity(),
            eye_pos: [0.0, 9.0, 13.0],
            time: 0.0,
            wpm_energy: 0.0,
            fx_intensity: 0.72,
            is_light: 0.0,
            chassis_col: [0.11, 0.12, 0.14],
            accent_pri: [0.976, 0.451, 0.086],
            accent_sec: [0.220, 0.741, 0.973],
            accent_ter: [0.655, 0.545, 0.980],
            dyn_light_pos: [0.0, 1.5, 0.0, 0.0],
            dyn_light_col: [0.976, 0.451, 0.086],
            shockwave: [0.0, 0.0, 0.0, 0.0],
            key_depth: [0.0; 64],
            key_tint: [[0.18, 0.20, 0.24, 0.0]; 64],
            key_leg_pri: [[0.92, 0.94, 0.97, 1.0]; 64],
            key_leg_sub: [[0.62, 0.68, 0.76, 0.85]; 64],
            shadow_boxes: [[0.0; 4]; 6],
            shadow_rots: [[1.0, 0.0, 0.25, 0.0]; 6],
            cable_shadow: [0.0; 4],
        }
    }
}

struct MsaaTarget {
    width: i32,
    height: i32,
    msaa_fbo: glow::Framebuffer,
    msaa_color_rbo: glow::Renderbuffer,
    msaa_depth_rbo: glow::Renderbuffer,
    resolve_fbo: glow::Framebuffer,
    resolve_tex: glow::Texture,
}

impl MsaaTarget {
    unsafe fn create(gl: &glow::Context, width: i32, height: i32) -> Option<Self> {
        unsafe {
            let max_s = gl.get_parameter_i32(glow::MAX_SAMPLES);
            let samples = max_s.clamp(0, 4);
            if samples < 2 {
                return None;
            }
            for (internal_fmt, tex_ty) in [
                (glow::RGBA16F, glow::HALF_FLOAT),
                (glow::RGBA8, glow::UNSIGNED_BYTE),
            ] {
                let Ok(msaa_fbo) = gl.create_framebuffer() else { return None };
                let Ok(msaa_color_rbo) = gl.create_renderbuffer() else {
                    gl.delete_framebuffer(msaa_fbo);
                    return None;
                };
                let Ok(msaa_depth_rbo) = gl.create_renderbuffer() else {
                    gl.delete_renderbuffer(msaa_color_rbo);
                    gl.delete_framebuffer(msaa_fbo);
                    return None;
                };
                let Ok(resolve_fbo) = gl.create_framebuffer() else {
                    gl.delete_renderbuffer(msaa_depth_rbo);
                    gl.delete_renderbuffer(msaa_color_rbo);
                    gl.delete_framebuffer(msaa_fbo);
                    return None;
                };
                let Ok(resolve_tex) = gl.create_texture() else {
                    gl.delete_framebuffer(resolve_fbo);
                    gl.delete_renderbuffer(msaa_depth_rbo);
                    gl.delete_renderbuffer(msaa_color_rbo);
                    gl.delete_framebuffer(msaa_fbo);
                    return None;
                };

                gl.bind_renderbuffer(glow::RENDERBUFFER, Some(msaa_color_rbo));
                gl.renderbuffer_storage_multisample(
                    glow::RENDERBUFFER,
                    samples,
                    internal_fmt,
                    width,
                    height,
                );
                gl.bind_renderbuffer(glow::RENDERBUFFER, Some(msaa_depth_rbo));
                gl.renderbuffer_storage_multisample(
                    glow::RENDERBUFFER,
                    samples,
                    glow::DEPTH24_STENCIL8,
                    width,
                    height,
                );
                gl.bind_renderbuffer(glow::RENDERBUFFER, None);

                gl.bind_framebuffer(glow::FRAMEBUFFER, Some(msaa_fbo));
                gl.framebuffer_renderbuffer(
                    glow::FRAMEBUFFER,
                    glow::COLOR_ATTACHMENT0,
                    glow::RENDERBUFFER,
                    Some(msaa_color_rbo),
                );
                gl.framebuffer_renderbuffer(
                    glow::FRAMEBUFFER,
                    glow::DEPTH_STENCIL_ATTACHMENT,
                    glow::RENDERBUFFER,
                    Some(msaa_depth_rbo),
                );
                let ok_msaa = gl.check_framebuffer_status(glow::FRAMEBUFFER) == glow::FRAMEBUFFER_COMPLETE;

                gl.bind_texture(glow::TEXTURE_2D, Some(resolve_tex));
                gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_MIN_FILTER, glow::LINEAR as i32);
                gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_MAG_FILTER, glow::LINEAR as i32);
                gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_WRAP_S, glow::CLAMP_TO_EDGE as i32);
                gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_WRAP_T, glow::CLAMP_TO_EDGE as i32);
                gl.tex_image_2d(
                    glow::TEXTURE_2D,
                    0,
                    internal_fmt as i32,
                    width,
                    height,
                    0,
                    glow::RGBA,
                    tex_ty,
                    glow::PixelUnpackData::Slice(None),
                );
                gl.bind_texture(glow::TEXTURE_2D, None);

                gl.bind_framebuffer(glow::FRAMEBUFFER, Some(resolve_fbo));
                gl.framebuffer_texture_2d(
                    glow::FRAMEBUFFER,
                    glow::COLOR_ATTACHMENT0,
                    glow::TEXTURE_2D,
                    Some(resolve_tex),
                    0,
                );
                let ok_res = gl.check_framebuffer_status(glow::FRAMEBUFFER) == glow::FRAMEBUFFER_COMPLETE;
                gl.bind_framebuffer(glow::FRAMEBUFFER, None);

                // Clear any benign GL error from trying RGBA16F on an ES/WebGL2 driver without float color buffer
                while gl.get_error() != glow::NO_ERROR {}

                if ok_msaa && ok_res {
                    return Some(Self {
                        width,
                        height,
                        msaa_fbo,
                        msaa_color_rbo,
                        msaa_depth_rbo,
                        resolve_fbo,
                        resolve_tex,
                    });
                }

                gl.delete_texture(resolve_tex);
                gl.delete_framebuffer(resolve_fbo);
                gl.delete_renderbuffer(msaa_depth_rbo);
                gl.delete_renderbuffer(msaa_color_rbo);
                gl.delete_framebuffer(msaa_fbo);
            }
            None
        }
    }

    unsafe fn destroy(&self, gl: &glow::Context) {
        unsafe {
            gl.delete_texture(self.resolve_tex);
            gl.delete_framebuffer(self.resolve_fbo);
            gl.delete_renderbuffer(self.msaa_depth_rbo);
            gl.delete_renderbuffer(self.msaa_color_rbo);
            gl.delete_framebuffer(self.msaa_fbo);
        }
    }
}

pub struct CyberMesh3DRenderer {
    program: glow::Program,
    vao: glow::VertexArray,
    vbo: glow::Buffer,
    desk_vertex_count: i32,
    vertex_count: i32,
    current_model: DeckModelId,

    // Fullscreen ACES + sRGB + IGN Dither resolve pass
    resolve_program: glow::Program,
    resolve_vao: glow::VertexArray,
    u_resolve_tex: Option<glow::UniformLocation>,
    msaa: Option<MsaaTarget>,
    msaa_failed: bool,

    // Cached 1024×1024 8×8 3D UV Keycap Legend Atlas FBO
    atlas_program: glow::Program,
    atlas_vao: glow::VertexArray,
    atlas_vbo: glow::Buffer,
    atlas_ebo: glow::Buffer,
    atlas_fbo: glow::Framebuffer,
    atlas_tex: glow::Texture,
    u_atlas_font: Option<glow::UniformLocation>,
    last_atlas_hash: u64,

    // Mesh shader uniform locations
    u_mvp: Option<glow::UniformLocation>,
    u_eye_pos: Option<glow::UniformLocation>,
    u_time: Option<glow::UniformLocation>,
    u_wpm_energy: Option<glow::UniformLocation>,
    u_fx_intensity: Option<glow::UniformLocation>,
    u_is_light: Option<glow::UniformLocation>,
    u_direct_tonemap: Option<glow::UniformLocation>,
    u_chassis_col: Option<glow::UniformLocation>,
    u_accent_pri: Option<glow::UniformLocation>,
    u_accent_sec: Option<glow::UniformLocation>,
    u_accent_ter: Option<glow::UniformLocation>,
    u_dyn_light_pos: Option<glow::UniformLocation>,
    u_dyn_light_col: Option<glow::UniformLocation>,
    u_shockwave: Option<glow::UniformLocation>,
    u_key_depth: Option<glow::UniformLocation>,
    u_key_tint: Option<glow::UniformLocation>,
    u_key_leg_pri: Option<glow::UniformLocation>,
    u_key_leg_sub: Option<glow::UniformLocation>,
    u_shadow_boxes: Option<glow::UniformLocation>,
    u_shadow_rots: Option<glow::UniformLocation>,
    u_cable_shadow: Option<glow::UniformLocation>,
    u_legend_atlas: Option<glow::UniformLocation>,
}

const MESH_VERT_BODY: &str = r#"
layout(location = 0) in vec3 a_pos;
layout(location = 1) in vec3 a_normal;
layout(location = 2) in vec3 a_meta;
layout(location = 3) in vec3 a_uv_ao;

uniform mat4 u_mvp;
uniform float u_key_depth[64];

out vec3 v_world_pos;
out vec3 v_normal;
out vec3 v_meta;
out vec3 v_uv_ao;

void main() {
    vec3 p = a_pos;
    int kid = int(floor(a_meta.x + 0.5));
    if (kid >= 0 && kid < 64 && (a_meta.y < 2.5 || a_meta.y > 3.5)) {
        p.y -= clamp(u_key_depth[kid], -0.05, 1.15) * 0.22;
    }
    v_world_pos = p;
    v_normal = normalize(a_normal);
    v_meta = a_meta;
    v_uv_ao = a_uv_ao;
    gl_Position = u_mvp * vec4(p, 1.0);
}
"#;

const MESH_FRAG_BODY: &str = r#"
in vec3 v_world_pos;
in vec3 v_normal;
in vec3 v_meta;
in vec3 v_uv_ao;

out vec4 frag_color;

uniform vec3 u_eye_pos;
uniform float u_time;
uniform float u_wpm_energy;
uniform float u_fx_intensity;
uniform float u_is_light;
uniform float u_direct_tonemap;
uniform vec3 u_chassis_col;
uniform vec3 u_accent_pri;
uniform vec3 u_accent_sec;
uniform vec3 u_accent_ter;
uniform vec4 u_dyn_light_pos;
uniform vec3 u_dyn_light_col;
uniform vec4 u_shockwave;
uniform vec4 u_key_tint[64];
uniform vec4 u_key_leg_pri[64];
uniform vec4 u_key_leg_sub[64];
uniform vec4 u_shadow_boxes[6];
uniform vec4 u_shadow_rots[6];
uniform vec4 u_cable_shadow;
uniform sampler2D u_legend_atlas;

vec3 srgb_to_linear(vec3 c) {
    return pow(max(c, vec3(0.0)), vec3(2.2));
}

vec3 linear_to_srgb(vec3 c) {
    return pow(max(c, vec3(0.0)), vec3(1.0 / 2.2));
}

vec3 aces_tonemap(vec3 x) {
    return (x * (2.51 * x + 0.03)) / (x * (2.43 * x + 0.59) + 0.14);
}

float hash12(vec2 p) {
    vec3 p3 = fract(vec3(p.xyx) * 0.1031);
    p3 += dot(p3, p3.yzx + 33.33);
    return fract((p3.x + p3.y) * p3.z);
}

// Smooth isotropic value noise with screen-space derivative fadeout (zero moire at any zoom!)
float filtered_micro_grain(vec2 p, float freq) {
    vec2 q = p * freq;
    float fw = max(length(fwidth(q)), 0.001);
    float fade = 1.0 - smoothstep(0.35, 1.45, fw);
    vec2 i = floor(q);
    vec2 f = fract(q);
    f = f * f * (3.0 - 2.0 * f);
    float a = hash12(i);
    float b = hash12(i + vec2(1.0, 0.0));
    float c = hash12(i + vec2(0.0, 1.0));
    float d = hash12(i + vec2(1.0, 1.0));
    float n = mix(mix(a, b, f.x), mix(c, d, f.x), f.y);
    return (n - 0.5) * fade;
}

float d_ggx(float NoH, float a2) {
    float d = NoH * NoH * (a2 - 1.0) + 1.0;
    return a2 / max(3.14159265 * d * d, 1e-5);
}

float v_smith_ggx(float NoV, float NoL, float a2) {
    float gv = NoL * sqrt(NoV * NoV * (1.0 - a2) + a2);
    float gl = NoV * sqrt(NoL * NoL * (1.0 - a2) + a2);
    return 0.5 / max(gv + gl, 1e-5);
}

// Karis analytical split-sum BRDF LUT approximation
vec2 env_brdf_approx(float rough, float NoV) {
    vec4 c0 = vec4(-1.0, -0.0275, -0.572, 0.022);
    vec4 c1 = vec4(1.0, 0.0425, 1.04, -0.04);
    vec4 r = rough * c0 + c1;
    float a004 = min(r.x * r.x, exp2(-9.28 * NoV)) * r.x + r.y;
    return vec2(-1.04, 1.04) * a004 + r.zw;
}

// Procedural product-photography light tent: overhead rect softbox + cool rim strip + warm fill card
vec3 sample_studio_env(vec3 R, float rough, float is_light) {
    vec3 floor_col = (is_light > 0.5) ? vec3(0.42, 0.44, 0.48) : vec3(0.024, 0.027, 0.034);
    vec3 wall_col  = (is_light > 0.5) ? vec3(0.76, 0.78, 0.82) : vec3(0.068, 0.076, 0.094);
    vec3 ceil_col  = (is_light > 0.5) ? vec3(0.95, 0.96, 0.98) : vec3(0.135, 0.148, 0.175);

    vec3 env = mix(floor_col, wall_col, smoothstep(-0.22, 0.18, R.y));
    env = mix(env, ceil_col, smoothstep(0.18, 0.82, R.y));

    float blur = 0.14 + rough * 1.15;
    // Overhead softbox rectangle centered slightly behind the keyboard
    if (R.y > 0.04) {
        vec2 box_p = R.xz / max(R.y, 0.14) - vec2(-0.18, -0.32);
        vec2 d = abs(box_p) - vec2(1.45, 0.72);
        float sd = length(max(d, 0.0)) + min(max(d.x, d.y), 0.0);
        float softbox = smoothstep(blur, -blur * 0.25, sd) * smoothstep(0.04, 0.22, R.y);
        float intensity = mix(2.35, 0.72, rough * rough) * ((is_light > 0.5) ? 0.65 : 1.0);
        env += vec3(0.98, 0.99, 1.00) * softbox * intensity;
    }

    // Back-right cool architectural rim strip
    vec3 L_strip = normalize(vec3(0.68, 0.44, -0.58));
    float strip = pow(max(dot(R, L_strip), 0.0), mix(32.0, 4.0, rough));
    env += vec3(0.76, 0.88, 1.00) * strip * mix(1.10, 0.35, rough) * ((is_light > 0.5) ? 0.45 : 1.0);

    // Front-left subtle warm bounce card
    vec3 L_fill = normalize(vec3(-0.72, 0.35, 0.60));
    float fill = pow(max(dot(R, L_fill), 0.0), mix(18.0, 3.0, rough));
    env += vec3(1.00, 0.94, 0.88) * fill * mix(0.55, 0.20, rough);

    return env;
}

float sd_rounded_obb(vec2 p, vec4 bx, vec4 rt) {
    vec2 d = p - bx.xy;
    vec2 q = vec2(d.x * rt.x + d.y * rt.y, -d.x * rt.y + d.y * rt.x);
    vec2 b = max(bx.zw - vec2(rt.z), vec2(0.01));
    vec2 w = abs(q) - b;
    return length(max(w, vec2(0.0))) + min(max(w.x, w.y), 0.0) - rt.z;
}

void main() {
    int kid = int(floor(v_meta.x + 0.5));
    float part = v_meta.y;
    float fx = clamp(u_fx_intensity, 0.0, 1.0);

    // --- 3D STUDIO DESK SHADOW-CATCHER PLANE (kid == -7) ---
    if (kid == -7) {
        vec2 p = v_world_pos.xz;
        float contact_occ = 0.0;
        float penumbra_occ = 0.0;
        for (int i = 0; i < 6; i++) {
            float str = u_shadow_rots[i].w;
            if (str <= 0.01) continue;
            float d0 = sd_rounded_obb(p, u_shadow_boxes[i], u_shadow_rots[i]);
            contact_occ = max(contact_occ, smoothstep(0.46, -0.06, d0) * 0.78 * str);
            // Offset away from overhead front-left key light -> soft cast shadow to back-right
            float d1 = sd_rounded_obb(p - vec2(0.42, -0.46), u_shadow_boxes[i], u_shadow_rots[i]);
            penumbra_occ = max(penumbra_occ, smoothstep(1.55, -0.15, d1) * 0.42 * str);
        }

        // Subtle desk shadow directly beneath the arching TRRS cable
        if (abs(u_cable_shadow.z - u_cable_shadow.x) > 0.2) {
            float t_c = clamp((p.x - u_cable_shadow.x) / (u_cable_shadow.z - u_cable_shadow.x), 0.0, 1.0);
            vec2 c_pt = mix(u_cable_shadow.xy, u_cable_shadow.zw, t_c);
            c_pt.y -= sin(t_c * 3.14159265) * 1.38;
            float d_c = length(p - c_pt);
            contact_occ = max(contact_occ, smoothstep(0.42, 0.04, d_c) * 0.34);
        }

        float shadow = clamp(contact_occ + penumbra_occ * (1.0 - contact_occ * 0.65), 0.0, 0.88);
        float radial_fade = smoothstep(15.5, 5.5, length(p * vec2(0.82, 1.25)));
        float alpha = shadow * radial_fade * ((u_is_light > 0.5) ? 0.36 : 0.86);
        if (alpha < 0.002) discard;

        vec3 sh_col = (u_is_light > 0.5) ? vec3(0.03, 0.04, 0.06) : vec3(0.001, 0.0015, 0.002);
        if (u_direct_tonemap > 0.5) {
            frag_color = vec4(linear_to_srgb(sh_col) * alpha, alpha);
        } else {
            frag_color = vec4(sh_col * alpha, alpha);
        }
        return;
    }

    vec3 N = normalize(v_normal);
    vec3 V = normalize(u_eye_pos - v_world_pos);
    float NoV = max(dot(N, V), 0.001);

    float rough = clamp(v_meta.z, 0.08, 0.94);
    float ao = clamp(v_uv_ao.z, 0.18, 1.0);
    vec3 chassis_lin = srgb_to_linear(u_chassis_col);
    vec3 pri_lin = srgb_to_linear(u_accent_pri);
    vec3 sec_lin = srgb_to_linear(u_accent_sec);
    vec3 ter_lin = srgb_to_linear(u_accent_ter);

    vec3 albedo = chassis_lin;
    vec3 emissive = vec3(0.0);
    float metallic = 0.0;

    if (kid == -1) {
        // Bead-blasted anodized aluminum or matte nylon CNC enclosure (derivative-filtered micro-grain, ZERO moire!)
        float g = filtered_micro_grain(v_world_pos.xz + v_world_pos.y * 0.7, 34.0);
        albedo = chassis_lin * (1.0 - 0.16 * step(0.5, -N.y)) * (1.0 + g * 0.055);
        if (part > 0.5) {
            // 45-deg CNC chamfered outer bezel catches crisp studio specular sheen
            rough = max(rough * 0.58, 0.22);
            metallic = mix(0.72, 0.28, smoothstep(0.30, 0.44, v_meta.z));
        } else {
            rough = clamp(rough + g * 0.03, 0.24, 0.68);
            metallic = mix(0.76, 0.14, smoothstep(0.30, 0.44, v_meta.z));
        }
    } else if (kid == -2) {
        // Matte dark switch plate (part < 0.5) or braided nylon TRRS cable jacket (part >= 0.5)
        if (part >= 0.5) {
            float braid = sin((v_world_pos.x * 26.0 + v_world_pos.z * 26.0))
                        * sin((v_world_pos.x * 26.0 - v_world_pos.z * 26.0));
            float bw = max(length(fwidth(v_world_pos.xz * 26.0)), 0.01);
            float bfade = 1.0 - smoothstep(0.4, 1.6, bw);
            albedo = vec3(0.042, 0.045, 0.052) * (1.0 + braid * 0.16 * bfade);
            metallic = 0.0;
            rough = clamp(0.62 - braid * 0.08 * bfade, 0.45, 0.78);
        } else {
            albedo = chassis_lin * 0.34;
            metallic = 0.12;
            rough = 0.74;
        }
    } else if (kid == -3) {
        // Recessed hardware status LED lens routed through HDR ACES (natural hot core, never neon cutout!)
        float breath = 0.86 + 0.14 * sin(u_time * (2.4 + u_wpm_energy * 3.5) + v_world_pos.x * 0.4);
        albedo = vec3(0.04);
        metallic = 0.0;
        rough = 0.14;
        vec3 led_col = (part > 1.5) ? ter_lin : ((part > 0.5) ? pri_lin : sec_lin);
        emissive = led_col * (2.1 * breath * (0.55 + 0.45 * fx));
    } else if (kid == -4) {
        // Machined brushed aluminum / stainless steel (TRRS plugs, rotary knobs, hex bolts)
        float g = filtered_micro_grain(v_world_pos.xz * vec2(1.0, 6.0), 22.0);
        albedo = vec3(0.76, 0.78, 0.82) * (1.0 + g * 0.05);
        metallic = 0.94;
        rough = clamp(0.20 + g * 0.04, 0.14, 0.30);
    } else if (kid == -5) {
        // Warm machined brass / copper countersunk case screws
        albedo = vec3(0.76, 0.48, 0.20);
        metallic = 0.92;
        rough = 0.24;
    } else if (kid == -6) {
        // Glossy dark OLED display cover glass (Corne & Sofle)
        albedo = vec3(0.012, 0.015, 0.022);
        metallic = 0.0;
        rough = 0.06;
        float scan = smoothstep(0.42, 0.5, abs(fract(v_world_pos.z * 7.5) - 0.5));
        emissive += sec_lin * (0.14 + 0.12 * scan) * fx;
    } else if (kid >= 0 && kid < 64) {
        vec4 kt = u_key_tint[kid];
        vec3 ktint_lin = srgb_to_linear(kt.rgb);
        float kglow = kt.a;

        if (part > 3.5) {
            // Physical 3D tactile homing bar on F and J (molded PBT lip, slightly crisper gloss)
            albedo = ktint_lin * 1.16 + vec3(0.015);
            metallic = 0.0;
            rough = 0.28;
        } else if (part > 2.5) {
            // Recessed smoky switch housing + vibrant under-cap LED diffuser glow
            albedo = vec3(0.018, 0.020, 0.025);
            metallic = 0.0;
            rough = 0.62;
            emissive = mix(ktint_lin, pri_lin, 0.25) * (0.05 + kglow * 1.45) * fx;
        } else if (part > 1.5) {
            // Sculpted PBT keycap concave top dish with razor-sharp 2048px 3D UV-mapped legends!
            float pbt = filtered_micro_grain(v_world_pos.xz, 48.0);
            albedo = ktint_lin * (1.0 + pbt * 0.024);
            metallic = 0.0;
            rough = clamp(0.42 + pbt * 0.032, 0.34, 0.54);

            vec2 luv = v_uv_ao.xy;
            if (luv.x > 0.02 && luv.x < 0.98 && luv.y > 0.02 && luv.y < 0.98) {
                vec2 cell = vec2(float(kid & 7), float(kid >> 3));
                vec2 atlas_uv = (cell + luv) * 0.125;
                vec2 cov = texture(u_legend_atlas, atlas_uv).rg;
                vec4 lp = u_key_leg_pri[kid];
                vec4 ls = u_key_leg_sub[kid];
                // Crisp coverage curve counters mipmap thinning so thin strokes stay solid ink!
                float pri_c = clamp(smoothstep(0.14, 0.72, cov.r) * lp.a, 0.0, 1.0);
                float sub_c = clamp(smoothstep(0.16, 0.76, cov.g) * ls.a, 0.0, 1.0);
                vec3 pri_ink = srgb_to_linear(lp.rgb);
                vec3 sub_ink = srgb_to_linear(ls.rgb);

                albedo = mix(albedo, sub_ink, sub_c);
                albedo = mix(albedo, pri_ink, pri_c);
                rough = mix(rough, 0.24, max(pri_c, sub_c) * 0.65);
                // Crisp legend legibility lift (keeps light ink razor-clear on dark caps & backlit on active target!)
                float leg_lift = mix(0.08, 0.44 * fx, clamp(kglow, 0.0, 1.0));
                emissive += pri_ink * pri_c * leg_lift + sub_ink * sub_c * (0.05 + 0.18 * kglow * fx);
            }
            emissive += ktint_lin * (kglow * 0.26 * fx);
        } else if (part > 0.5) {
            // Filleted PBT shoulder rim — pure dielectric with tighter gloss catching studio softbox rim!
            albedo = ktint_lin * 1.04;
            metallic = 0.0;
            rough = 0.26;
            emissive += ktint_lin * (kglow * 0.30 * fx);
        } else {
            // Tapered PBT keycap skirt darkened naturally by baked inter-key cavity AO
            albedo = ktint_lin * 0.88;
            metallic = 0.0;
            rough = 0.50;
            emissive += ktint_lin * (kglow * 0.36 * fx);
        }
    }

    // --- PHYSICALLY BASED LINEAR COOK-TORRANCE LIGHTING + PROCEDURAL STUDIO SOFTBOX IBL ---
    float a = rough * rough;
    float a2 = max(a * a, 0.0004);
    vec3 F0 = mix(vec3(0.04), albedo, metallic);

    // 1. Primary Studio Key Light (calibrated exposure compensating Lambertian / PI for true rich colors!)
    vec3 L_key = normalize(vec3(-0.32, 0.90, 0.30));
    vec3 C_key = (u_is_light > 0.5) ? vec3(2.35, 2.33, 2.28) : vec3(2.75, 2.72, 2.66);
    float NoL_key = max(dot(N, L_key), 0.0);
    vec3 H_key = normalize(L_key + V);
    float NoH_key = max(dot(N, H_key), 0.0);
    float VoH_key = max(dot(V, H_key), 0.0);
    vec3 F_key = F0 + (1.0 - F0) * pow(1.0 - VoH_key, 5.0);
    vec3 spec_key = F_key * (d_ggx(NoH_key, a2) * v_smith_ggx(NoV, NoL_key, a2));
    vec3 diff_key = (vec3(1.0) - F_key) * (1.0 - metallic) * albedo / 3.14159265;
    vec3 direct = (diff_key * ao + spec_key) * C_key * NoL_key;

    // 2. Back-Right Studio Rim Light (gleams on 45-deg CNC chamfers, keycap shoulders & brass screws!)
    vec3 L_rim = normalize(vec3(0.56, 0.44, -0.70));
    vec3 C_rim = (u_is_light > 0.5) ? vec3(0.85, 0.90, 0.98) : vec3(1.12, 1.26, 1.50);
    float NoL_rim = max(dot(N, L_rim), 0.0);
    vec3 H_rim = normalize(L_rim + V);
    float NoH_rim = max(dot(N, H_rim), 0.0);
    float VoH_rim = max(dot(V, H_rim), 0.0);
    vec3 F_rim = F0 + (1.0 - F0) * pow(1.0 - VoH_rim, 5.0);
    vec3 spec_rim = F_rim * (d_ggx(NoH_rim, a2) * v_smith_ggx(NoV, NoL_rim, a2));
    vec3 diff_rim = (vec3(1.0) - F_rim) * (1.0 - metallic) * albedo / 3.14159265;
    direct += (diff_rim * ao + spec_rim) * C_rim * NoL_rim;

    // 3. Procedural Studio IBL (hemisphere diffuse irradiance + softbox reflection via Karis BRDF!)
    vec3 R = reflect(-V, N);
    vec3 env_spec = sample_studio_env(R, rough, u_is_light);
    vec2 brdf = env_brdf_approx(rough, NoV);
    float spec_occ = clamp(pow(NoV + ao, exp2(-16.0 * rough - 1.0)) - 1.0 + ao, 0.0, 1.0);
    vec3 ibl_spec = env_spec * (F0 * brdf.x + brdf.y) * spec_occ;

    vec3 hemi_sky = (u_is_light > 0.5) ? vec3(0.62, 0.64, 0.68) : vec3(0.28, 0.31, 0.38);
    vec3 hemi_gnd = (u_is_light > 0.5) ? vec3(0.32, 0.33, 0.36) : vec3(0.09, 0.10, 0.13);
    vec3 ibl_diff = mix(hemi_gnd, hemi_sky, N.y * 0.5 + 0.5) * albedo * (1.0 - metallic) * ao;

    // 4. Warm physical dynamic point light on strike/target (illuminates neighboring skirts without washing legend!)
    vec3 dyn_contrib = vec3(0.0);
    if (u_dyn_light_pos.w > 0.01) {
        vec3 to_l = u_dyn_light_pos.xyz - v_world_pos;
        float dist2 = dot(to_l, to_l);
        vec3 L_dyn = to_l * inversesqrt(max(dist2, 0.0001));
        float atten = u_dyn_light_pos.w / (1.0 + 1.15 * dist2);
        float NoL_d = max(dot(N, L_dyn), 0.0);
        vec3 H_d = normalize(L_dyn + V);
        float NoH_d = max(dot(N, H_d), 0.0);
        vec3 spec_d = F0 * (d_ggx(NoH_d, a2) * v_smith_ggx(NoV, NoL_d, a2));
        vec3 dyn_col = srgb_to_linear(u_dyn_light_col);
        dyn_contrib = dyn_col * ((albedo * (1.0 - metallic) / 3.14159265) * 1.15 + spec_d * 0.62) * NoL_d * atten;
    }

    if (u_shockwave.w > 0.01 && fx > 0.05) {
        float d_wave = abs(length(v_world_pos.xz - u_shockwave.xy) - u_shockwave.z);
        float ring = smoothstep(0.55, 0.0, d_wave) * u_shockwave.w * fx;
        emissive += mix(sec_lin, pri_lin, 0.45) * ring * 0.35;
    }

    vec3 col = ibl_diff + ibl_spec + direct + dyn_contrib + emissive;

    if (u_direct_tonemap > 0.5) {
        col = linear_to_srgb(aces_tonemap(col));
        frag_color = vec4(clamp(col, 0.0, 1.0), 1.0);
    } else {
        // Output linear HDR premultiplied (alpha = 1.0) into 4x MSAA HDR FBO
        frag_color = vec4(max(col, vec3(0.0)), 1.0);
    }
}
"#;

const RESOLVE_VERT_BODY: &str = r#"
out vec2 v_uv;
void main() {
    vec2 pos = vec2(
        float((gl_VertexID & 1) << 2) - 1.0,
        float((gl_VertexID & 2) << 1) - 1.0
    );
    v_uv = pos * 0.5 + 0.5;
    gl_Position = vec4(pos, 0.0, 1.0);
}
"#;

const RESOLVE_FRAG_BODY: &str = r#"
in vec2 v_uv;
out vec4 frag_color;
uniform sampler2D u_resolve_tex;

float ign_dither(vec2 p) {
    return fract(52.9829189 * fract(dot(p, vec2(0.06711056, 0.00583715))));
}

vec3 aces_tonemap(vec3 x) {
    return (x * (2.51 * x + 0.03)) / (x * (2.43 * x + 0.59) + 0.14);
}

void main() {
    vec4 s = texture(u_resolve_tex, v_uv);
    float a = clamp(s.a, 0.0, 1.0);
    if (a < 0.001) discard;
    // Un-premultiply resolved MSAA linear HDR sample -> filmic ACES -> sRGB -> dither -> re-premultiply!
    vec3 lin = max(s.rgb / max(a, 1e-4), vec3(0.0));
    vec3 srgb = pow(clamp(aces_tonemap(lin), 0.0, 1.0), vec3(1.0 / 2.2));
    srgb = clamp(srgb + (ign_dither(gl_FragCoord.xy) - 0.5) / 255.0, 0.0, 1.0);
    frag_color = vec4(srgb * a, a);
}
"#;

const ATLAS_VERT_BODY: &str = r#"
layout(location = 0) in vec2 a_pos;
layout(location = 1) in vec2 a_uv;
layout(location = 2) in vec2 a_chan;

out vec2 v_uv;
out vec2 v_chan;

void main() {
    v_uv = a_uv;
    v_chan = a_chan;
    // Map [0..2048] x [0..2048] -> [-1..1] with y=0 at texture v=0 (matches top -Z edge of keycap!)
    vec2 ndc = (a_pos / 1024.0) - 1.0;
    gl_Position = vec4(ndc, 0.0, 1.0);
}
"#;

const ATLAS_FRAG_BODY: &str = r#"
in vec2 v_uv;
in vec2 v_chan;
out vec4 frag_color;
uniform sampler2D u_atlas_font;

void main() {
    float cov = texture(u_atlas_font, v_uv).a;
    frag_color = vec4(cov * v_chan.x, cov * v_chan.y, 0.0, cov);
}
"#;

impl CyberMesh3DRenderer {
    pub fn new(gl: &glow::Context, geom: &DeckGeometry) -> Result<Self, String> {
        let header = if cfg!(target_arch = "wasm32") || gl.version().is_embedded {
            "#version 300 es\nprecision highp float;\n"
        } else {
            "#version 330 core\n"
        };
        let (desk_count, vertices) = build_deck_mesh_with_desk(geom);

        unsafe {
            let program = link_program(gl, &format!("{header}{MESH_VERT_BODY}"), &format!("{header}{MESH_FRAG_BODY}"))?;
            let resolve_program = link_program(gl, &format!("{header}{RESOLVE_VERT_BODY}"), &format!("{header}{RESOLVE_FRAG_BODY}"))?;
            let atlas_program = link_program(gl, &format!("{header}{ATLAS_VERT_BODY}"), &format!("{header}{ATLAS_FRAG_BODY}"))?;

            let vao = gl.create_vertex_array().map_err(|e| format!("mesh vao: {e}"))?;
            let vbo = gl.create_buffer().map_err(|e| format!("mesh vbo: {e}"))?;
            gl.bind_vertex_array(Some(vao));
            gl.bind_buffer(glow::ARRAY_BUFFER, Some(vbo));
            upload_verts(gl, &vertices);

            let stride = core::mem::size_of::<MeshVertex>() as i32;
            gl.enable_vertex_attrib_array(0);
            gl.vertex_attrib_pointer_f32(0, 3, glow::FLOAT, false, stride, 0);
            gl.enable_vertex_attrib_array(1);
            gl.vertex_attrib_pointer_f32(1, 3, glow::FLOAT, false, stride, 12);
            gl.enable_vertex_attrib_array(2);
            gl.vertex_attrib_pointer_f32(2, 3, glow::FLOAT, false, stride, 24);
            gl.enable_vertex_attrib_array(3);
            gl.vertex_attrib_pointer_f32(3, 3, glow::FLOAT, false, stride, 36);
            gl.bind_vertex_array(None);
            gl.bind_buffer(glow::ARRAY_BUFFER, None);

            let resolve_vao = gl.create_vertex_array().map_err(|e| format!("resolve vao: {e}"))?;

            // Legend atlas FBO (2048×2048 RGBA8, 8×8 grid of 256×256 crisp keycap top-face cells)
            let atlas_vao = gl.create_vertex_array().map_err(|e| format!("atlas vao: {e}"))?;
            let atlas_vbo = gl.create_buffer().map_err(|e| format!("atlas vbo: {e}"))?;
            let atlas_ebo = gl.create_buffer().map_err(|e| format!("atlas ebo: {e}"))?;
            gl.bind_vertex_array(Some(atlas_vao));
            gl.bind_buffer(glow::ARRAY_BUFFER, Some(atlas_vbo));
            gl.bind_buffer(glow::ELEMENT_ARRAY_BUFFER, Some(atlas_ebo));
            let astride = core::mem::size_of::<LegendAtlasVertex>() as i32;
            gl.enable_vertex_attrib_array(0);
            gl.vertex_attrib_pointer_f32(0, 2, glow::FLOAT, false, astride, 0);
            gl.enable_vertex_attrib_array(1);
            gl.vertex_attrib_pointer_f32(1, 2, glow::FLOAT, false, astride, 8);
            gl.enable_vertex_attrib_array(2);
            gl.vertex_attrib_pointer_f32(2, 2, glow::FLOAT, false, astride, 16);
            gl.bind_vertex_array(None);
            gl.bind_buffer(glow::ARRAY_BUFFER, None);
            gl.bind_buffer(glow::ELEMENT_ARRAY_BUFFER, None);

            let atlas_tex = gl.create_texture().map_err(|e| format!("atlas tex: {e}"))?;
            gl.bind_texture(glow::TEXTURE_2D, Some(atlas_tex));
            gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_MIN_FILTER, glow::LINEAR_MIPMAP_LINEAR as i32);
            gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_MAG_FILTER, glow::LINEAR as i32);
            gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_WRAP_S, glow::CLAMP_TO_EDGE as i32);
            gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_WRAP_T, glow::CLAMP_TO_EDGE as i32);
            gl.tex_image_2d(
                glow::TEXTURE_2D,
                0,
                glow::RGBA8 as i32,
                2048,
                2048,
                0,
                glow::RGBA,
                glow::UNSIGNED_BYTE,
                glow::PixelUnpackData::Slice(None),
            );
            gl.generate_mipmap(glow::TEXTURE_2D);
            gl.bind_texture(glow::TEXTURE_2D, None);

            let atlas_fbo = gl.create_framebuffer().map_err(|e| format!("atlas fbo: {e}"))?;
            gl.bind_framebuffer(glow::FRAMEBUFFER, Some(atlas_fbo));
            gl.framebuffer_texture_2d(
                glow::FRAMEBUFFER,
                glow::COLOR_ATTACHMENT0,
                glow::TEXTURE_2D,
                Some(atlas_tex),
                0,
            );
            gl.clear_color(0.0, 0.0, 0.0, 0.0);
            gl.clear(glow::COLOR_BUFFER_BIT);
            gl.bind_framebuffer(glow::FRAMEBUFFER, None);

            Ok(Self {
                u_mvp: gl.get_uniform_location(program, "u_mvp"),
                u_eye_pos: gl.get_uniform_location(program, "u_eye_pos"),
                u_time: gl.get_uniform_location(program, "u_time"),
                u_wpm_energy: gl.get_uniform_location(program, "u_wpm_energy"),
                u_fx_intensity: gl.get_uniform_location(program, "u_fx_intensity"),
                u_is_light: gl.get_uniform_location(program, "u_is_light"),
                u_direct_tonemap: gl.get_uniform_location(program, "u_direct_tonemap"),
                u_chassis_col: gl.get_uniform_location(program, "u_chassis_col"),
                u_accent_pri: gl.get_uniform_location(program, "u_accent_pri"),
                u_accent_sec: gl.get_uniform_location(program, "u_accent_sec"),
                u_accent_ter: gl.get_uniform_location(program, "u_accent_ter"),
                u_dyn_light_pos: gl.get_uniform_location(program, "u_dyn_light_pos"),
                u_dyn_light_col: gl.get_uniform_location(program, "u_dyn_light_col"),
                u_shockwave: gl.get_uniform_location(program, "u_shockwave"),
                u_key_depth: gl.get_uniform_location(program, "u_key_depth"),
                u_key_tint: gl.get_uniform_location(program, "u_key_tint"),
                u_key_leg_pri: gl.get_uniform_location(program, "u_key_leg_pri"),
                u_key_leg_sub: gl.get_uniform_location(program, "u_key_leg_sub"),
                u_shadow_boxes: gl.get_uniform_location(program, "u_shadow_boxes"),
                u_shadow_rots: gl.get_uniform_location(program, "u_shadow_rots"),
                u_cable_shadow: gl.get_uniform_location(program, "u_cable_shadow"),
                u_legend_atlas: gl.get_uniform_location(program, "u_legend_atlas"),
                u_resolve_tex: gl.get_uniform_location(resolve_program, "u_resolve_tex"),
                u_atlas_font: gl.get_uniform_location(atlas_program, "u_atlas_font"),
                program,
                vao,
                vbo,
                desk_vertex_count: desk_count,
                vertex_count: vertices.len() as i32,
                current_model: geom.model,
                resolve_program,
                resolve_vao,
                msaa: None,
                msaa_failed: false,
                atlas_program,
                atlas_vao,
                atlas_vbo,
                atlas_ebo,
                atlas_fbo,
                atlas_tex,
                last_atlas_hash: 0,
            })
        }
    }

    pub fn ensure_model(&mut self, gl: &glow::Context, geom: &DeckGeometry) {
        if self.current_model == geom.model {
            return;
        }
        let (desk_count, vertices) = build_deck_mesh_with_desk(geom);
        unsafe {
            gl.bind_buffer(glow::ARRAY_BUFFER, Some(self.vbo));
            upload_verts(gl, &vertices);
            gl.bind_buffer(glow::ARRAY_BUFFER, None);
        }
        self.desk_vertex_count = desk_count;
        self.vertex_count = vertices.len() as i32;
        self.current_model = geom.model;
    }

    fn bake_legend_atlas_if_needed(
        &mut self,
        gl: &glow::Context,
        font_tex: Option<glow::Texture>,
        legend_mesh: Option<&LegendAtlasMesh>,
    ) {
        let (Some(ftex), Some(lmesh)) = (font_tex, legend_mesh) else {
            return;
        };
        if lmesh.hash == self.last_atlas_hash {
            return;
        }
        self.last_atlas_hash = lmesh.hash;

        unsafe {
            gl.bind_framebuffer(glow::FRAMEBUFFER, Some(self.atlas_fbo));
            gl.viewport(0, 0, 2048, 2048);
            gl.disable(glow::SCISSOR_TEST);
            gl.disable(glow::DEPTH_TEST);
            gl.disable(glow::CULL_FACE);
            gl.clear_color(0.0, 0.0, 0.0, 0.0);
            gl.clear(glow::COLOR_BUFFER_BIT);

            if !lmesh.verts.is_empty() && !lmesh.indices.is_empty() {
                gl.enable(glow::BLEND);
                gl.blend_func(glow::ONE, glow::ONE);
                gl.use_program(Some(self.atlas_program));
                gl.active_texture(glow::TEXTURE0);
                gl.bind_texture(glow::TEXTURE_2D, Some(ftex));
                if let Some(loc) = &self.u_atlas_font {
                    gl.uniform_1_i32(Some(loc), 0);
                }

                gl.bind_vertex_array(Some(self.atlas_vao));
                gl.bind_buffer(glow::ARRAY_BUFFER, Some(self.atlas_vbo));
                let vbytes = core::slice::from_raw_parts(
                    lmesh.verts.as_ptr() as *const u8,
                    lmesh.verts.len() * core::mem::size_of::<LegendAtlasVertex>(),
                );
                gl.buffer_data_u8_slice(glow::ARRAY_BUFFER, vbytes, glow::DYNAMIC_DRAW);

                gl.bind_buffer(glow::ELEMENT_ARRAY_BUFFER, Some(self.atlas_ebo));
                let ibytes = core::slice::from_raw_parts(
                    lmesh.indices.as_ptr() as *const u8,
                    lmesh.indices.len() * core::mem::size_of::<u32>(),
                );
                gl.buffer_data_u8_slice(glow::ELEMENT_ARRAY_BUFFER, ibytes, glow::DYNAMIC_DRAW);

                gl.draw_elements(glow::TRIANGLES, lmesh.indices.len() as i32, glow::UNSIGNED_INT, 0);
                gl.bind_vertex_array(None);
                gl.use_program(None);
            }

            gl.bind_framebuffer(glow::FRAMEBUFFER, None);
            gl.active_texture(glow::TEXTURE0);
            gl.bind_texture(glow::TEXTURE_2D, Some(self.atlas_tex));
            gl.generate_mipmap(glow::TEXTURE_2D);
            gl.bind_texture(glow::TEXTURE_2D, None);
        }
    }

    pub fn paint(
        &mut self,
        gl: &glow::Context,
        viewport_px: [i32; 4],
        font_tex: Option<glow::Texture>,
        legend_mesh: Option<&LegendAtlasMesh>,
        geom: &DeckGeometry,
        u: &DeckMeshUniforms,
    ) {
        self.ensure_model(gl, geom);
        self.bake_legend_atlas_if_needed(gl, font_tex, legend_mesh);

        let [vp_left, vp_bottom, vp_w, vp_h] = viewport_px;
        let w = vp_w.max(1);
        let h = vp_h.max(1);

        // Lazily allocate/resize offscreen 4x MSAA HDR FBO (works on both native OpenGL 3.3 & WebGL2!)
        if !self.msaa_failed {
            let need_rebuild = match &self.msaa {
                Some(t) => t.width != w || t.height != h,
                None => true,
            };
            if need_rebuild {
                unsafe {
                    if let Some(old) = self.msaa.take() {
                        old.destroy(gl);
                    }
                    self.msaa = MsaaTarget::create(gl, w, h);
                    if self.msaa.is_none() {
                        self.msaa_failed = true;
                    }
                }
            }
        }

        let use_msaa = self.msaa.is_some();

        unsafe {
            if let Some(ref target) = self.msaa {
                gl.bind_framebuffer(glow::FRAMEBUFFER, Some(target.msaa_fbo));
                gl.viewport(0, 0, w, h);
                gl.disable(glow::SCISSOR_TEST);
                gl.clear_color(0.0, 0.0, 0.0, 0.0);
                gl.clear_depth_f32(1.0);
                gl.clear(glow::COLOR_BUFFER_BIT | glow::DEPTH_BUFFER_BIT);
            } else {
                gl.viewport(vp_left, vp_bottom, vp_w, vp_h);
                gl.clear_depth_f32(1.0);
                gl.clear(glow::DEPTH_BUFFER_BIT);
            }

            gl.use_program(Some(self.program));
            gl.active_texture(glow::TEXTURE0);
            gl.bind_texture(glow::TEXTURE_2D, Some(self.atlas_tex));
            if let Some(loc) = &self.u_legend_atlas {
                gl.uniform_1_i32(Some(loc), 0);
            }
            if let Some(loc) = &self.u_mvp {
                gl.uniform_matrix_4_f32_slice(Some(loc), false, &u.mvp);
            }
            if let Some(loc) = &self.u_eye_pos {
                gl.uniform_3_f32_slice(Some(loc), &u.eye_pos);
            }
            if let Some(loc) = &self.u_time {
                gl.uniform_1_f32(Some(loc), u.time);
            }
            if let Some(loc) = &self.u_wpm_energy {
                gl.uniform_1_f32(Some(loc), u.wpm_energy);
            }
            if let Some(loc) = &self.u_fx_intensity {
                gl.uniform_1_f32(Some(loc), u.fx_intensity);
            }
            if let Some(loc) = &self.u_is_light {
                gl.uniform_1_f32(Some(loc), u.is_light);
            }
            if let Some(loc) = &self.u_direct_tonemap {
                gl.uniform_1_f32(Some(loc), if use_msaa { 0.0 } else { 1.0 });
            }
            if let Some(loc) = &self.u_chassis_col {
                gl.uniform_3_f32_slice(Some(loc), &u.chassis_col);
            }
            if let Some(loc) = &self.u_accent_pri {
                gl.uniform_3_f32_slice(Some(loc), &u.accent_pri);
            }
            if let Some(loc) = &self.u_accent_sec {
                gl.uniform_3_f32_slice(Some(loc), &u.accent_sec);
            }
            if let Some(loc) = &self.u_accent_ter {
                gl.uniform_3_f32_slice(Some(loc), &u.accent_ter);
            }
            if let Some(loc) = &self.u_dyn_light_pos {
                gl.uniform_4_f32_slice(Some(loc), &u.dyn_light_pos);
            }
            if let Some(loc) = &self.u_dyn_light_col {
                gl.uniform_3_f32_slice(Some(loc), &u.dyn_light_col);
            }
            if let Some(loc) = &self.u_shockwave {
                gl.uniform_4_f32_slice(Some(loc), &u.shockwave);
            }
            if let Some(loc) = &self.u_key_depth {
                gl.uniform_1_f32_slice(Some(loc), &u.key_depth);
            }
            if let Some(loc) = &self.u_key_tint {
                let flat = core::slice::from_raw_parts(u.key_tint.as_ptr() as *const f32, 64 * 4);
                gl.uniform_4_f32_slice(Some(loc), flat);
            }
            if let Some(loc) = &self.u_key_leg_pri {
                let flat = core::slice::from_raw_parts(u.key_leg_pri.as_ptr() as *const f32, 64 * 4);
                gl.uniform_4_f32_slice(Some(loc), flat);
            }
            if let Some(loc) = &self.u_key_leg_sub {
                let flat = core::slice::from_raw_parts(u.key_leg_sub.as_ptr() as *const f32, 64 * 4);
                gl.uniform_4_f32_slice(Some(loc), flat);
            }
            if let Some(loc) = &self.u_shadow_boxes {
                let flat = core::slice::from_raw_parts(u.shadow_boxes.as_ptr() as *const f32, 6 * 4);
                gl.uniform_4_f32_slice(Some(loc), flat);
            }
            if let Some(loc) = &self.u_shadow_rots {
                let flat = core::slice::from_raw_parts(u.shadow_rots.as_ptr() as *const f32, 6 * 4);
                gl.uniform_4_f32_slice(Some(loc), flat);
            }
            if let Some(loc) = &self.u_cable_shadow {
                gl.uniform_4_f32_slice(Some(loc), &u.cable_shadow);
            }

            gl.bind_vertex_array(Some(self.vao));

            // Pass 1: Translucent 3D Desk Shadow-Catcher Plane (writes analytical soft shadows, no depth write)
            if self.desk_vertex_count > 0 {
                gl.enable(glow::DEPTH_TEST);
                gl.depth_func(glow::LESS);
                gl.depth_mask(false);
                gl.disable(glow::CULL_FACE);
                gl.enable(glow::BLEND);
                gl.blend_func(glow::ONE, glow::ONE_MINUS_SRC_ALPHA);
                gl.draw_arrays(glow::TRIANGLES, 0, self.desk_vertex_count);
            }

            // Pass 2: Opaque Sculpted 3D Hardware Chassis + Keycaps + UV Legends
            gl.enable(glow::DEPTH_TEST);
            gl.depth_func(glow::LESS);
            gl.depth_mask(true);
            gl.enable(glow::CULL_FACE);
            gl.cull_face(glow::BACK);
            gl.disable(glow::BLEND);
            gl.draw_arrays(
                glow::TRIANGLES,
                self.desk_vertex_count,
                self.vertex_count - self.desk_vertex_count,
            );

            gl.bind_vertex_array(None);
            gl.bind_texture(glow::TEXTURE_2D, None);
            gl.use_program(None);

            // Pass 3: Resolve 4x MSAA HDR FBO -> ACES + sRGB + IGN Dither composite onto main framebuffer
            if let Some(ref target) = self.msaa {
                gl.bind_framebuffer(glow::READ_FRAMEBUFFER, Some(target.msaa_fbo));
                gl.bind_framebuffer(glow::DRAW_FRAMEBUFFER, Some(target.resolve_fbo));
                gl.blit_framebuffer(0, 0, w, h, 0, 0, w, h, glow::COLOR_BUFFER_BIT, glow::NEAREST);

                gl.bind_framebuffer(glow::FRAMEBUFFER, None);
                gl.viewport(vp_left, vp_bottom, vp_w, vp_h);
                gl.enable(glow::SCISSOR_TEST);
                gl.disable(glow::DEPTH_TEST);
                gl.disable(glow::CULL_FACE);
                gl.enable(glow::BLEND);
                gl.blend_func(glow::ONE, glow::ONE_MINUS_SRC_ALPHA);

                gl.use_program(Some(self.resolve_program));
                gl.active_texture(glow::TEXTURE0);
                gl.bind_texture(glow::TEXTURE_2D, Some(target.resolve_tex));
                if let Some(loc) = &self.u_resolve_tex {
                    gl.uniform_1_i32(Some(loc), 0);
                }
                gl.bind_vertex_array(Some(self.resolve_vao));
                gl.draw_arrays(glow::TRIANGLES, 0, 3);
                gl.bind_vertex_array(None);
                gl.bind_texture(glow::TEXTURE_2D, None);
                gl.use_program(None);
            } else {
                gl.disable(glow::DEPTH_TEST);
                gl.disable(glow::CULL_FACE);
                gl.enable(glow::BLEND);
            }
        }
    }

    pub fn destroy(&self, gl: &glow::Context) {
        unsafe {
            if let Some(ref target) = self.msaa {
                target.destroy(gl);
            }
            gl.delete_framebuffer(self.atlas_fbo);
            gl.delete_texture(self.atlas_tex);
            gl.delete_buffer(self.atlas_ebo);
            gl.delete_buffer(self.atlas_vbo);
            gl.delete_vertex_array(self.atlas_vao);
            gl.delete_program(self.atlas_program);
            gl.delete_vertex_array(self.resolve_vao);
            gl.delete_program(self.resolve_program);
            gl.delete_program(self.program);
            gl.delete_buffer(self.vbo);
            gl.delete_vertex_array(self.vao);
        }
    }
}

unsafe fn link_program(
    gl: &glow::Context,
    vert_src: &str,
    frag_src: &str,
) -> Result<glow::Program, String> {
    unsafe {
        let program = gl.create_program().map_err(|e| format!("create_program: {e}"))?;
        let vs = compile_mesh_shader(gl, glow::VERTEX_SHADER, vert_src)?;
        let fs = compile_mesh_shader(gl, glow::FRAGMENT_SHADER, frag_src)?;
        gl.attach_shader(program, vs);
        gl.attach_shader(program, fs);
        gl.link_program(program);
        if !gl.get_program_link_status(program) {
            let log = gl.get_program_info_log(program);
            gl.delete_shader(vs);
            gl.delete_shader(fs);
            gl.delete_program(program);
            return Err(format!("shader link error: {log}"));
        }
        gl.detach_shader(program, vs);
        gl.detach_shader(program, fs);
        gl.delete_shader(vs);
        gl.delete_shader(fs);
        Ok(program)
    }
}

unsafe fn upload_verts(gl: &glow::Context, vertices: &[MeshVertex]) {
    unsafe {
        let raw_bytes = core::slice::from_raw_parts(
            vertices.as_ptr() as *const u8,
            vertices.len() * core::mem::size_of::<MeshVertex>(),
        );
        gl.buffer_data_u8_slice(glow::ARRAY_BUFFER, raw_bytes, glow::STATIC_DRAW);
    }
}

unsafe fn compile_mesh_shader(
    gl: &glow::Context,
    shader_type: u32,
    src: &str,
) -> Result<glow::Shader, String> {
    unsafe {
        let shader = gl.create_shader(shader_type).map_err(|e| format!("mesh shader: {e}"))?;
        gl.shader_source(shader, src);
        gl.compile_shader(shader);
        if !gl.get_shader_compile_status(shader) {
            let log = gl.get_shader_info_log(shader);
            gl.delete_shader(shader);
            return Err(format!("mesh shader compile error: {log}"));
        }
        Ok(shader)
    }
}

pub fn paint_cyber_mesh_3d(
    painter: &egui::Painter,
    rect: egui::Rect,
    renderer: &Arc<Mutex<Option<CyberMesh3DRenderer>>>,
    geom: Arc<DeckGeometry>,
    uniforms: DeckMeshUniforms,
    legend_mesh: Option<Arc<LegendAtlasMesh>>,
) {
    let renderer_ref = Arc::clone(renderer);
    let callback = egui_glow::CallbackFn::new(move |info, painter| {
        if let Ok(mut guard) = renderer_ref.lock() {
            if let Some(ref mut mesh) = *guard {
                let font_tex = painter.texture(egui::TextureId::default());
                let vp = info.viewport_in_pixels();
                mesh.paint(
                    painter.gl(),
                    [vp.left_px, vp.from_bottom_px, vp.width_px, vp.height_px],
                    font_tex,
                    legend_mesh.as_deref(),
                    &geom,
                    &uniforms,
                );
            }
        }
    });
    painter.add(egui::PaintCallback {
        rect,
        callback: Arc::new(callback),
    });
}

// -----------------------------------------------------------------------------
// Procedural Sculpted 3D Hardware Geometry Generators (Rounded Squircle Caps,
// Unified Chamfered Split Polygons, Revolved Cylinders, Bishop-Frame Bezier Cables,
// Baked Inter-Key Cavity AO & Studio Desk Shadow-Catcher!)
// -----------------------------------------------------------------------------

fn build_deck_mesh_with_desk(geom: &DeckGeometry) -> (i32, Vec<MeshVertex>) {
    let mut verts = Vec::with_capacity(65_000);

    // Pass 1 vertices: World-space studio desk shadow-catcher plane right beneath rubber feet
    let desk_y = match geom.model {
        DeckModelId::Slab60 => -0.58,
        DeckModelId::Ortho48 | DeckModelId::AliceErgo => -0.52,
        DeckModelId::Sofle58 => -0.38,
        DeckModelId::Corne42 => -0.34,
        DeckModelId::TotemSplit38 => -0.28,
        DeckModelId::Sweep34 => -0.18,
        DeckModelId::Dactyl2077 => -0.14,
    };
    push_studio_desk_plane(&mut verts, desk_y);
    let desk_count = verts.len() as i32;

    // Pass 2 vertices: Unified CNC-chamfered hardware enclosure + revolved details + Bezier cable
    match geom.model {
        DeckModelId::Slab60 => build_slab60_chassis(&mut verts),
        DeckModelId::TotemSplit38 => build_totem_split_chassis(&mut verts),
        DeckModelId::Corne42 => build_corne42_chassis(&mut verts),
        DeckModelId::Sweep34 => build_sweep34_chassis(&mut verts),
        DeckModelId::Ortho48 => build_ortho48_chassis(&mut verts),
        DeckModelId::Sofle58 => build_sofle58_chassis(&mut verts),
        DeckModelId::AliceErgo => build_alice_chassis(&mut verts),
        DeckModelId::Dactyl2077 => build_dactyl_chassis(&mut verts),
    }

    // Bake realistic keycap-to-plate contact AO onto top chassis faces right under every keycap!
    let poses: Vec<KeyTransform3D> = geom.keys.iter().flatten().copied().collect();
    for v in &mut verts[desk_count as usize..] {
        if (v.meta[0] - (-1.0)).abs() < 0.1 || (v.meta[0] - (-2.0)).abs() < 0.1 {
            if v.normal[1] > 0.55 {
                let mut ao = v.uv_ao[2];
                for p in &poses {
                    let dx = v.pos[0] - p.center[0];
                    let dz = v.pos[2] - p.center[2];
                    let d2 = dx * dx + dz * dz;
                    if d2 < 1.35 {
                        let c = p.rot_xyz[1].cos();
                        let s = p.rot_xyz[1].sin();
                        let lx = (dx * c - dz * s).abs() - p.width * 0.5;
                        let lz = (dx * s + dz * c).abs() - p.depth * 0.5;
                        let sd = lx.max(0.0).hypot(lz.max(0.0)) + lx.max(lz).min(0.0);
                        let k_ao = smoothstep_f32(-0.08, 0.34, sd);
                        ao = ao.min(0.32 + 0.68 * k_ao);
                    }
                }
                v.uv_ao[2] = ao;
            }
        }
    }

    // Pass 2b: Sculpted rounded-squircle keycaps with 7×7 smooth concave dishes,
    // real 3D homing bars on F/J, and baked inter-key crevice AO!
    for opt in &geom.keys {
        if let Some(pose) = opt {
            let has_bump = geom.home_bump_keys.contains(&pose.key_index);
            push_keycap_with_pose(&mut verts, pose, &poses, has_bump);
        }
    }

    (desk_count, verts)
}

#[cfg(test)]
fn build_deck_mesh(geom: &DeckGeometry) -> Vec<MeshVertex> {
    build_deck_mesh_with_desk(geom).1
}

fn push_studio_desk_plane(verts: &mut Vec<MeshVertex>, y: f32) {
    let hw = 18.0f32;
    let hd = 12.0f32;
    let n = [0.0, 1.0, 0.0];
    let meta = [-7.0, 0.0, 0.72];
    let uv = [0.0, 0.0, 1.0];
    let p0 = [-hw, y, -hd];
    let p1 = [-hw, y, hd];
    let p2 = [hw, y, hd];
    let p3 = [hw, y, -hd];
    verts.push(MeshVertex { pos: p0, normal: n, meta, uv_ao: uv });
    verts.push(MeshVertex { pos: p1, normal: n, meta, uv_ao: uv });
    verts.push(MeshVertex { pos: p2, normal: n, meta, uv_ao: uv });
    verts.push(MeshVertex { pos: p0, normal: n, meta, uv_ao: uv });
    verts.push(MeshVertex { pos: p2, normal: n, meta, uv_ao: uv });
    verts.push(MeshVertex { pos: p3, normal: n, meta, uv_ao: uv });
}

fn build_slab60_chassis(verts: &mut Vec<MeshVertex>) {
    push_chamfered_prism(
        verts, -7.96, 7.96, -0.56, -0.02, -2.92, 2.94, 0.16, 0.12,
        [-1.0, 0.0, 0.32], [-1.0, 1.0, 0.18],
    );
    push_chamfered_prism(verts, -7.92, 7.92, -0.04, 0.18, -2.90, -2.54, 0.06, 0.05, [-1.0, 0.0, 0.30], [-1.0, 1.0, 0.16]);
    push_chamfered_prism(verts, -7.92, 7.92, -0.04, 0.12, 2.54, 2.92, 0.06, 0.05, [-1.0, 0.0, 0.30], [-1.0, 1.0, 0.16]);
    push_chamfered_prism(verts, -7.92, -7.54, -0.04, 0.16, -2.56, 2.56, 0.05, 0.05, [-1.0, 0.0, 0.30], [-1.0, 1.0, 0.16]);
    push_chamfered_prism(verts, 7.54, 7.92, -0.04, 0.16, -2.56, 2.56, 0.05, 0.05, [-1.0, 0.0, 0.30], [-1.0, 1.0, 0.16]);
    push_box(verts, -7.55, 7.55, -0.06, 0.01, -2.55, 2.55, [-2.0, 0.0, 0.85]);
    push_box(verts, -7.55, 7.55, -0.32, -0.22, 2.92, 2.99, [-3.0, 0.0, 0.1]);
    push_box(verts, -8.02, -7.95, -0.28, -0.18, -2.20, 2.20, [-3.0, 1.0, 0.1]);
    push_box(verts, 7.95, 8.02, -0.28, -0.18, -2.20, 2.20, [-3.0, 1.0, 0.1]);
}

/// Crisp Architectural GEIGEIGEIST Totem Split 38 CNC Enclosure:
/// Preserves the iconic straight-rail & stepped-wing silhouette of the real Totem (zero blobby potato curves!),
/// unified into a single watertight 45-deg CNC-chamfered extrusion per split half (zero z-fighting boxes!),
/// recessed brushed-brass top screws & corner status LED seated cleanly INSIDE the straight top bezel,
/// sleek non-clipping front accent diffuser rail, 16-sided revolved machined TRRS plugs,
/// left-flank USB-C plug, and 32-segment Bishop-frame braided cubic Bezier interconnect cable!
fn build_totem_split_chassis(verts: &mut Vec<MeshVertex>) {
    let half_gap_x = 4.35f32;
    let splay = 0.19f32;

    // Exact crisp architectural left-half Totem perimeter (matches real Totem photo & 1e7bafa silhouette!)
    let left_outline: [[f32; 2]; 12] = [
        [-2.90, -1.88], // top-left corner (cleanly houses corner status LED inside bezel)
        [2.78, -1.88],  // straight top rail (cleanly houses both brass screws & perpendicular TRRS exit)
        [2.78, 1.72],   // straight inner right wall
        [3.48, 2.34],   // thumb wing outer-right bevel
        [3.46, 3.60],   // thumb wing bottom-right
        [0.02, 3.60],   // straight thumb wing bottom
        [0.02, 2.04],   // crisp inner step into front wall
        [-2.72, 2.04],  // straight front wall (hosts subtle glowing accent rail)
        [-3.78, 2.18],  // splayed pinky wing bottom-left
        [-3.94, 0.88],  // splayed pinky wing top-left
        [-2.90, 0.72],  // crisp step back to outer left wall
        [-2.90, -0.50], // straight outer left wall beside Q
    ];

    for side in [-1.0f32, 1.0f32] {
        let yaw = -side * splay;
        let to_world = |lx: f32, ly: f32, lz: f32| -> [f32; 3] {
            let c = (side * splay).cos();
            let s = (side * splay).sin();
            [side * half_gap_x + (lx * c - lz * s), ly, (lx * s + lz * c) - 0.20]
        };

        let outline: Vec<[f32; 2]> = if side < 0.0 {
            left_outline.to_vec()
        } else {
            left_outline.iter().rev().map(|&[x, z]| [-x, z]).collect()
        };
        // Tight machined 0.08 CNC corner micro-chamfer (crisp geometric edges, never blobby!)
        let chamfered = fillet_polygon_2d(&outline, 0.08, 2);
        push_extruded_beveled_polygon(
            verts,
            &chamfered,
            -0.26,
            0.02,
            0.055,
            0.048,
            to_world(0.0, 0.0, 0.0),
            yaw,
            [-1.0, 0.0, 0.44],
            [-1.0, 1.0, 0.22],
        );

        // Sleek glowing front edge diffuser strip tucked cleanly on the recessed front wall (zero thumb clip!)
        let (ax0, ax1) = if side < 0.0 { (-2.64, -0.06) } else { (0.06, 2.64) };
        push_transformed_box(
            verts,
            ax0, ax1, -0.18, -0.11, 2.03, 2.085,
            to_world(0.0, 0.0, 0.0), [0.0, yaw, 0.0],
            [-3.0, 0.0, 0.10],
        );

        // Countersunk circular brushed-brass top case screws seated well inside straight top rail
        for sx in [-1.05f32, 2.02] {
            let screw_x = if side < 0.0 { sx } else { -sx };
            let s_bot = to_world(screw_x, 0.015, -1.62);
            let s_top = to_world(screw_x, 0.048, -1.62);
            push_cylinder_revolved(verts, s_bot, s_top, 0.11, 0.095, 12, [-5.0, 0.0, 0.22]);
        }

        // Recessed metallic bezel + glowing crimson corner status LED cleanly inside top outer corner
        let led_x = side * 2.46;
        let led_pos = to_world(led_x, 0.015, -1.44);
        let led_bezel_top = to_world(led_x, 0.038, -1.44);
        let led_dome_top = to_world(led_x, 0.055, -1.44);
        push_cylinder_revolved(verts, led_pos, led_bezel_top, 0.125, 0.115, 14, [-2.0, 0.0, 0.42]);
        push_cylinder_revolved(verts, led_bezel_top, led_dome_top, 0.088, 0.065, 14, [-3.0, 2.0, 0.12]);

        // Stepped 16-sided revolved brushed-aluminum TRRS plug exiting straight top rail
        let jack_x = -side * 1.92;
        let j0 = to_world(jack_x, -0.12, -1.86);
        let j1 = to_world(jack_x, -0.12, -2.00);
        let j2 = to_world(jack_x, -0.12, -2.52);
        let j3 = to_world(jack_x, -0.12, -2.80);
        push_cylinder_revolved(verts, j0, j1, 0.135, 0.135, 16, [-5.0, 0.0, 0.22]); // subtle brass collar
        push_cylinder_revolved(verts, j1, j2, 0.145, 0.138, 16, [-4.0, 0.0, 0.18]); // machined silver barrel
        push_cylinder_revolved(verts, j2, j3, 0.112, 0.088, 14, [-2.0, 1.0, 0.65]); // tapered strain boot
    }

    // Sleek left-flank USB-C connector housing seated cleanly into straight left wall
    let left_usb_a = {
        let c = (-splay).cos();
        let s = (-splay).sin();
        [-half_gap_x + (-2.88 * c - (-1.05) * s), -0.12, (-2.88 * s + (-1.05) * c) - 0.20]
    };
    let left_usb_b = {
        let c = (-splay).cos();
        let s = (-splay).sin();
        [-half_gap_x + (-3.72 * c - (-1.05) * s), -0.12, (-3.72 * s + (-1.05) * c) - 0.20]
    };
    push_cylinder_revolved(verts, left_usb_a, left_usb_b, 0.14, 0.11, 14, [-2.0, 1.0, 0.56]);

    // Smooth 32-segment Bishop-frame cubic Bezier braided TRRS interconnect cable
    // whose exit tangents match the rotated left/right plugs at z=-2.76 exactly (zero kink!).
    let p0 = {
        let c = (-splay).cos();
        let s = (-splay).sin();
        [-half_gap_x + (1.92 * c - (-2.76) * s), -0.12, (1.92 * s + (-2.76) * c) - 0.20]
    };
    let t0 = {
        let c = (-splay).cos();
        let s = (-splay).sin();
        [s * 2.10, 0.06, -c * 2.10]
    };
    let p3 = {
        let c = splay.cos();
        let s = splay.sin();
        [half_gap_x + (-1.92 * c - (-2.76) * s), -0.12, (-1.92 * s + (-2.76) * c) - 0.20]
    };
    let t3 = {
        let c = splay.cos();
        let s = splay.sin();
        [s * 2.10, 0.06, -c * 2.10]
    };
    let p1 = [p0[0] + t0[0], p0[1] + t0[1], p0[2] + t0[2]];
    let p2 = [p3[0] + t3[0], p3[1] + t3[1], p3[2] + t3[2]];
    push_bezier_cable(verts, p0, p1, p2, p3, 0.072, 32, 12, [-2.0, 1.0, 0.62]);
}

fn build_corne42_chassis(verts: &mut Vec<MeshVertex>) {
    let gap = 4.65f32;
    let splay = 0.12f32;
    let left_outline: [[f32; 2]; 6] = [
        [-3.45, -1.78],
        [3.95, -1.78],
        [3.95, 3.30],
        [0.45, 3.30],
        [0.45, 2.02],
        [-3.45, 2.02],
    ];
    for side in [-1.0f32, 1.0f32] {
        let yaw = -side * splay;
        let to_world = |lx: f32, ly: f32, lz: f32| -> [f32; 3] {
            let c = (side * splay).cos();
            let s = (side * splay).sin();
            [side * gap + (lx * c - lz * s), ly, (lx * s + lz * c) - 0.15]
        };
        let outline: Vec<[f32; 2]> = if side < 0.0 {
            left_outline.to_vec()
        } else {
            left_outline.iter().rev().map(|&[x, z]| [-x, z]).collect()
        };
        let rounded = fillet_polygon_2d(&outline, 0.10, 2);
        push_extruded_beveled_polygon(
            verts, &rounded, -0.32, 0.02, 0.065, 0.055,
            to_world(0.0, 0.0, 0.0), yaw, [-1.0, 0.0, 0.34], [-1.0, 1.0, 0.20],
        );
        // Glossy tinted OLED screen glass on inner edge of each Corne half
        let oled_x = -side * 3.42;
        push_transformed_box(
            verts, -0.42, 0.42, 0.02, 0.16, -1.25, 0.55,
            to_world(oled_x, 0.0, 0.0), [0.0, yaw, 0.0],
            [-6.0, 0.0, 0.06],
        );
    }
    push_bezier_cable(
        verts,
        [-1.40, -0.12, -1.85],
        [-1.25, -0.06, -3.25],
        [1.25, -0.06, -3.25],
        [1.40, -0.12, -1.85],
        0.070, 28, 12, [-2.0, 1.0, 0.62],
    );
}

fn build_sweep34_chassis(verts: &mut Vec<MeshVertex>) {
    let gap = 3.95f32;
    let splay = 0.24f32;
    let left_outline: [[f32; 2]; 6] = [
        [-2.58, -1.70],
        [2.58, -1.70],
        [3.05, 3.05],
        [0.75, 3.05],
        [0.75, 2.15],
        [-2.58, 2.15],
    ];
    for side in [-1.0f32, 1.0f32] {
        let yaw = -side * splay;
        let to_world = |lx: f32, ly: f32, lz: f32| -> [f32; 3] {
            let c = (side * splay).cos();
            let s = (side * splay).sin();
            [side * gap + (lx * c - lz * s), ly, (lx * s + lz * c) - 0.15]
        };
        let outline: Vec<[f32; 2]> = if side < 0.0 {
            left_outline.to_vec()
        } else {
            left_outline.iter().rev().map(|&[x, z]| [-x, z]).collect()
        };
        let rounded = fillet_polygon_2d(&outline, 0.12, 2);
        push_extruded_beveled_polygon(
            verts, &rounded, -0.16, 0.02, 0.045, 0.04,
            to_world(0.0, 0.0, 0.0), yaw, [-1.0, 0.0, 0.38], [-1.0, 1.0, 0.22],
        );
        let l0 = to_world(-side * 2.1, 0.015, -1.35);
        let l1 = to_world(-side * 2.1, 0.048, -1.35);
        push_cylinder_revolved(verts, l0, l1, 0.08, 0.06, 12, [-3.0, 1.0, 0.14]);
    }
}

fn build_sofle58_chassis(verts: &mut Vec<MeshVertex>) {
    let gap = 4.75f32;
    let splay = 0.11f32;
    let left_outline: [[f32; 2]; 6] = [
        [-3.35, -2.35],
        [3.98, -2.35],
        [4.05, 3.65],
        [-0.25, 3.65],
        [-0.25, 2.42],
        [-3.35, 2.42],
    ];
    for side in [-1.0f32, 1.0f32] {
        let yaw = -side * splay;
        let to_world = |lx: f32, ly: f32, lz: f32| -> [f32; 3] {
            let c = (side * splay).cos();
            let s = (side * splay).sin();
            [side * gap + (lx * c - lz * s), ly, (lx * s + lz * c) - 0.10]
        };
        let outline: Vec<[f32; 2]> = if side < 0.0 {
            left_outline.to_vec()
        } else {
            left_outline.iter().rev().map(|&[x, z]| [-x, z]).collect()
        };
        let rounded = fillet_polygon_2d(&outline, 0.10, 2);
        push_extruded_beveled_polygon(
            verts, &rounded, -0.36, 0.02, 0.065, 0.055,
            to_world(0.0, 0.0, 0.0), yaw, [-1.0, 0.0, 0.32], [-1.0, 1.0, 0.20],
        );
        let oled_x = -side * 3.45;
        push_transformed_box(
            verts, -0.40, 0.40, 0.02, 0.18, -1.95, -0.15,
            to_world(oled_x, 0.0, 0.0), [0.0, yaw, 0.0],
            [-6.0, 0.0, 0.06],
        );
        // Smooth 24-sided CNC machined rotary encoder knob with chamfered crown
        let knob_base = to_world(-side * 3.48, 0.02, 1.25);
        let knob_mid = [knob_base[0], knob_base[1] + 0.50, knob_base[2]];
        let knob_top = [knob_base[0], knob_base[1] + 0.58, knob_base[2]];
        push_cylinder_revolved(verts, knob_base, knob_mid, 0.36, 0.35, 24, [-4.0, 0.0, 0.18]);
        push_cylinder_revolved(verts, knob_mid, knob_top, 0.35, 0.29, 24, [-4.0, 0.0, 0.14]);
    }
    push_bezier_cable(
        verts,
        [-1.40, -0.14, -2.35],
        [-1.25, -0.08, -3.70],
        [1.25, -0.08, -3.70],
        [1.40, -0.14, -2.35],
        0.072, 28, 12, [-2.0, 1.0, 0.62],
    );
}

fn build_ortho48_chassis(verts: &mut Vec<MeshVertex>) {
    let rect_poly = fillet_polygon_2d(
        &[[-6.58, -2.42], [6.58, -2.42], [6.58, 2.42], [-6.58, 2.42]],
        0.24, 4,
    );
    push_extruded_beveled_polygon(
        verts, &rect_poly, -0.48, -0.02, 0.12, 0.09,
        [0.0, 0.0, 0.0], 0.0, [-1.0, 0.0, 0.30], [-1.0, 1.0, 0.18],
    );
    push_box(verts, -6.22, 6.22, -0.05, 0.01, -2.10, 2.10, [-2.0, 0.0, 0.80]);
    for (sx, sz) in [(-6.34, -2.18), (6.34, -2.18), (-6.34, 2.18), (6.34, 2.18)] {
        push_cylinder_revolved(verts, [sx, -0.02, sz], [sx, 0.09, sz], 0.13, 0.11, 6, [-4.0, 0.0, 0.18]);
    }
}

fn build_alice_chassis(verts: &mut Vec<MeshVertex>) {
    let angle = 0.19f32;
    let wing = fillet_polygon_2d(
        &[[-4.15, -2.85], [4.15, -2.85], [4.15, 2.85], [-4.15, 2.85]],
        0.24, 3,
    );
    for side in [-1.0f32, 1.0f32] {
        let yaw = -side * angle;
        push_extruded_beveled_polygon(
            verts, &wing, -0.50, 0.02, 0.10, 0.08,
            [side * 3.85, 0.0, 0.0], yaw, [-1.0, 0.0, 0.30], [-1.0, 1.0, 0.18],
        );
    }
    let bridge = fillet_polygon_2d(
        &[[-2.80, -2.65], [2.80, -2.65], [2.80, 2.95], [-2.80, 2.95]],
        0.20, 3,
    );
    push_extruded_beveled_polygon(
        verts, &bridge, -0.50, 0.015, 0.10, 0.08,
        [0.0, 0.0, 0.0], 0.0, [-1.0, 0.0, 0.30], [-1.0, 1.0, 0.18],
    );
    push_box(verts, -0.07, 0.07, 0.02, 0.065, -2.15, 1.40, [-3.0, 1.0, 0.14]);
}

fn build_dactyl_chassis(verts: &mut Vec<MeshVertex>) {
    let tent_roll = 0.28f32;
    let yaw_splay = 0.18f32;
    for side in [-1.0f32, 1.0f32] {
        push_transformed_box(
            verts,
            -2.95, 2.95, -0.45, 0.05, -2.35, 2.35,
            [side * 3.85, 0.56, -0.25], [0.0, -side * yaw_splay, -side * tent_roll],
            [-1.0, 0.0, 0.32],
        );
        push_transformed_box(
            verts,
            -1.25, 1.25, -0.32, 0.02, -0.75, 0.75,
            [side * 1.62, 0.22, 2.38], [-0.22, -side * 0.36, -side * 0.24],
            [-1.0, 0.0, 0.32],
        );
    }
    push_bezier_cable(
        verts,
        [-1.45, 0.28, -2.15],
        [-1.15, 0.18, -3.35],
        [1.15, 0.18, -3.35],
        [1.45, 0.28, -2.15],
        0.075, 24, 12, [-2.0, 1.0, 0.62],
    );
}

/// Sculpted Rounded-Squircle Mechanical Keycap:
/// - Watertight 24-vertex rounded-rectangle perimeter across 4 smooth-shaded vertical rings
///   (recessed base skirt -> tapered wall -> curved fillet shoulder -> rounded lip)
/// - 7×7 smooth analytical concave finger dish (MBK spherical scoop for low-profile, Cherry cylindrical for tall)
/// - Planar top-down UVs `[0..1] × [0..1]` for distortion-free 3D UV-mapped legends
/// - CPU-baked inter-key crevice AO + optional 3D physical homing bar on `F` and `J`!
fn push_keycap_with_pose(
    verts: &mut Vec<MeshVertex>,
    pose: &KeyTransform3D,
    all_poses: &[KeyTransform3D],
    has_home_bump: bool,
) {
    let kid = pose.key_index as f32;
    let hw = pose.width * 0.5;
    let hd = pose.depth * 0.5;

    // Subtle recessed smoky switch housing seated under skirt (part = 3.0)
    push_transformed_box(
        verts,
        -hw + 0.055, hw - 0.055, 0.005, 0.055, -hd + 0.055, hd - 0.055,
        pose.center, pose.rot_xyz,
        [kid, 3.0, 0.62],
    );

    let y_bot = 0.045;
    let y_top = pose.cap_height;
    let y_mid = if pose.low_profile { y_top * 0.66 } else { y_top * 0.72 };
    let y_sh = if pose.low_profile { y_top * 0.89 } else { y_top * 0.91 };
    let ins_mid = if pose.low_profile { 0.032 } else { 0.068 };
    let ins_sh = if pose.low_profile { 0.052 } else { 0.096 };
    let ins_top = if pose.low_profile { 0.076 } else { 0.122 };
    let top_hw = (hw - ins_top).max(0.10);
    let top_hd = (hd - ins_top).max(0.10);
    let base_r = (hw.min(hd) * 0.25).clamp(0.065, 0.13);
    let top_r = (base_r * 0.82).min(top_hw * 0.48).min(top_hd * 0.48);
    let scoop_depth = if pose.low_profile { 0.026 } else { 0.042 };

    // Map 7×7 grid coords (sx, sz) in [-1..1] onto a smooth rounded rectangle of half-size (rhw, rhd) & corner r
    let map_rounded_rect = |sx: f32, sz: f32, rhw: f32, rhd: f32, r: f32| -> (f32, f32) {
        let m = sx.abs().max(sz.abs());
        if m < 1e-5 {
            return (0.0, 0.0);
        }
        // Boundary point along ray from origin onto the rounded rectangle
        let bx = (sx / m) * rhw;
        let bz = (sz / m) * rhd;
        let cx = (rhw - r).max(0.0);
        let cz = (rhd - r).max(0.0);
        let dx = bx.abs() - cx;
        let dz = bz.abs() - cz;
        let (rx, rz) = if dx > 0.0 && dz > 0.0 {
            let len = (dx * dx + dz * dz).sqrt().max(1e-5);
            ((cx + (dx / len) * r) * bx.signum(), (cz + (dz / len) * r) * bz.signum())
        } else {
            (bx, bz)
        };
        (rx * m, rz * m)
    };

    // Ordered 24 CCW boundary indices (ix, iz) around the 7×7 grid (0..=6)
    let mut ring_coords: [(usize, usize); 24] = [(0, 0); 24];
    let mut k = 0usize;
    for ix in 0..6 { ring_coords[k] = (ix, 0); k += 1; }
    for iz in 0..6 { ring_coords[k] = (6, iz); k += 1; }
    for ix in (1..=6).rev() { ring_coords[k] = (ix, 6); k += 1; }
    for iz in (1..=6).rev() { ring_coords[k] = (0, iz); k += 1; }

    // Precompute neighbor proximity AO on the 24 perimeter directions (darkens crevices between adjacent caps!)
    let mut dir_ao = [0.46f32; 24];
    for (ri, &(ix, iz)) in ring_coords.iter().enumerate() {
        let sx = (ix as f32) / 3.0 - 1.0;
        let sz = (iz as f32) / 3.0 - 1.0;
        let (px, pz) = map_rounded_rect(sx, sz, hw, hd, base_r);
        let wp = pose.transform_point([px, y_bot, pz]);
        let mut min_d = 1.4f32;
        for other in all_poses {
            if other.key_index == pose.key_index {
                continue;
            }
            let d = (wp[0] - other.center[0]).hypot(wp[2] - other.center[2])
                - (other.width.min(other.depth) * 0.5);
            if d < min_d {
                min_d = d;
            }
        }
        dir_ao[ri] = 0.24 + 0.34 * smoothstep_f32(0.02, 0.55, min_d);
    }

    // Build 4 smooth vertical rings (24 vertices each) with continuous outward/upward blended normals
    let ring_specs: [(f32, f32, f32, f32, f32, f32); 4] = [
        (hw, hd, base_r, y_bot, 0.08, 0.0),                        // Ring 0: base skirt
        (hw - ins_mid, hd - ins_mid, base_r * 0.94, y_mid, 0.16, 0.45), // Ring 1: lower shoulder
        (hw - ins_sh, hd - ins_sh, base_r * 0.88, y_sh, 0.52, 0.85),    // Ring 2: fillet mid
        (top_hw, top_hd, top_r, y_top, 0.90, 1.0),                      // Ring 3: top dish lip
    ];

    let mut rings_pos = [[[0.0f32; 3]; 24]; 4];
    let mut rings_nrm = [[[0.0f32; 3]; 24]; 4];
    let mut rings_ao = [[1.0f32; 24]; 4];

    for (r_idx, &(rhw, rhd, rr, ry, up_tilt, ao_blend)) in ring_specs.iter().enumerate() {
        for (i, &(ix, iz)) in ring_coords.iter().enumerate() {
            let sx = (ix as f32) / 3.0 - 1.0;
            let sz = (iz as f32) / 3.0 - 1.0;
            let (px, pz) = map_rounded_rect(sx, sz, rhw, rhd, rr);
            rings_pos[r_idx][i] = pose.transform_point([px, ry, pz]);

            // Outward smooth rounded-rect normal blended with vertical fillet tilt
            let cx = (rhw - rr).max(0.0);
            let cz = (rhd - rr).max(0.0);
            let ox = (px.abs() - cx).max(0.0) * px.signum();
            let oz = (pz.abs() - cz).max(0.0) * pz.signum();
            let out_2d = if ox.abs() + oz.abs() > 1e-4 {
                let l = ox.hypot(oz);
                (ox / l, oz / l)
            } else if (px / rhw).abs() > (pz / rhd).abs() {
                (px.signum(), 0.0)
            } else {
                (0.0, pz.signum())
            };
            let local_n = normalize3([out_2d.0 * (1.0 - up_tilt), up_tilt, out_2d.1 * (1.0 - up_tilt)]);
            rings_nrm[r_idx][i] = pose.transform_normal(local_n);
            rings_ao[r_idx][i] = dir_ao[i] + (1.0 - dir_ao[i]) * ao_blend;
        }
    }

    let meta_skirt = [kid, 0.0, 0.52];
    let meta_bevel = [kid, 1.0, 0.28];
    let meta_dish = [kid, 2.0, 0.45];

    // Connect Ring 0 -> 1 (skirt), Ring 1 -> 2 (lower fillet), Ring 2 -> 3 (upper lip fillet)
    // Winding verified outward CCW: for CCW top ring around +Y (ix++ on -Z edge = +X dir),
    // bottom->top outward quad is (r_lo[j], r_lo[i], r_hi[i], r_hi[j])!
    for seg in 0..3usize {
        let meta = if seg == 0 { meta_skirt } else { meta_bevel };
        for i in 0..24usize {
            let j = (i + 1) % 24;
            let p0 = rings_pos[seg][j];
            let p1 = rings_pos[seg][i];
            let p2 = rings_pos[seg + 1][i];
            let p3 = rings_pos[seg + 1][j];
            let n0 = rings_nrm[seg][j];
            let n1 = rings_nrm[seg][i];
            let n2 = rings_nrm[seg + 1][i];
            let n3 = rings_nrm[seg + 1][j];
            let a0 = [0.0, 0.0, rings_ao[seg][j]];
            let a1 = [0.0, 0.0, rings_ao[seg][i]];
            let a2 = [0.0, 0.0, rings_ao[seg + 1][i]];
            let a3 = [0.0, 0.0, rings_ao[seg + 1][j]];
            verts.push(MeshVertex { pos: p0, normal: n0, meta, uv_ao: a0 });
            verts.push(MeshVertex { pos: p1, normal: n1, meta, uv_ao: a1 });
            verts.push(MeshVertex { pos: p2, normal: n2, meta, uv_ao: a2 });
            verts.push(MeshVertex { pos: p0, normal: n0, meta, uv_ao: a0 });
            verts.push(MeshVertex { pos: p2, normal: n2, meta, uv_ao: a2 });
            verts.push(MeshVertex { pos: p3, normal: n3, meta, uv_ao: a3 });
        }
    }

    // 7×7 Smooth Analytical Concave Finger Dish Grid (stitched watertight to Ring 3!)
    let mut grid_pos = [[[0.0f32; 3]; 7]; 7];
    let mut grid_nrm = [[[0.0f32; 3]; 7]; 7];
    let mut grid_uv = [[[0.0f32; 3]; 7]; 7];

    for iz in 0..7usize {
        for ix in 0..7usize {
            let sx = (ix as f32) / 3.0 - 1.0;
            let sz = (iz as f32) / 3.0 - 1.0;
            let (px, pz) = map_rounded_rect(sx, sz, top_hw, top_hd, top_r);
            let ux = (px / top_hw).clamp(-1.0, 1.0);
            let uz = (pz / top_hd).clamp(-1.0, 1.0);
            let fx_s = (1.0 - ux * ux).max(0.0);
            let fz_s = (1.0 - uz * uz).max(0.0);
            let (dy, dydx, dydz) = if pose.low_profile {
                // Smooth MBK spherical scoop
                let d = -scoop_depth * fx_s * fz_s;
                let gx = 2.0 * scoop_depth * ux * fz_s / top_hw;
                let gz = 2.0 * scoop_depth * uz * fx_s / top_hd;
                (d, gx, gz)
            } else {
                // Smooth Cherry cylindrical-spherical hybrid scoop
                let z_term = 1.0 - 0.38 * uz * uz;
                let d = -scoop_depth * fx_s * z_term;
                let gx = 2.0 * scoop_depth * ux * z_term / top_hw;
                let gz = 2.0 * scoop_depth * 0.38 * uz * fx_s / top_hd;
                (d, gx, gz)
            };
            let is_border = ix == 0 || ix == 6 || iz == 0 || iz == 6;
            let py = if is_border { y_top } else { y_top + dy };
            let local_n = if is_border {
                normalize3([px * 0.14 / top_hw, 1.0, pz * 0.14 / top_hd])
            } else {
                normalize3([-dydx, 1.0, -dydz])
            };
            grid_pos[iz][ix] = pose.transform_point([px, py, pz]);
            grid_nrm[iz][ix] = pose.transform_normal(local_n);
            // Planar undistorted UV [0..1] across top dish (v=0 at -Z top edge, v=1 at +Z bottom edge)
            let u = (px / (2.0 * top_hw) + 0.5).clamp(0.0, 1.0);
            let v = (pz / (2.0 * top_hd) + 0.5).clamp(0.0, 1.0);
            let dish_ao = 0.94 + 0.06 * (1.0 - fx_s * fz_s);
            grid_uv[iz][ix] = [u, v, dish_ao];
        }
    }

    for iz in 0..6usize {
        for ix in 0..6usize {
            let p00 = grid_pos[iz][ix];
            let p10 = grid_pos[iz][ix + 1];
            let p11 = grid_pos[iz + 1][ix + 1];
            let p01 = grid_pos[iz + 1][ix];
            let n00 = grid_nrm[iz][ix];
            let n10 = grid_nrm[iz][ix + 1];
            let n11 = grid_nrm[iz + 1][ix + 1];
            let n01 = grid_nrm[iz + 1][ix];
            let u00 = grid_uv[iz][ix];
            let u10 = grid_uv[iz][ix + 1];
            let u11 = grid_uv[iz + 1][ix + 1];
            let u01 = grid_uv[iz + 1][ix];
            // Upward (+Y) CCW winding: (p00, p01, p11) and (p00, p11, p10)
            verts.push(MeshVertex { pos: p00, normal: n00, meta: meta_dish, uv_ao: u00 });
            verts.push(MeshVertex { pos: p01, normal: n01, meta: meta_dish, uv_ao: u01 });
            verts.push(MeshVertex { pos: p11, normal: n11, meta: meta_dish, uv_ao: u11 });
            verts.push(MeshVertex { pos: p00, normal: n00, meta: meta_dish, uv_ao: u00 });
            verts.push(MeshVertex { pos: p11, normal: n11, meta: meta_dish, uv_ao: u11 });
            verts.push(MeshVertex { pos: p10, normal: n10, meta: meta_dish, uv_ao: u10 });
        }
    }

    // Physical 3D tactile homing bar on F and J positioned cleanly at z = +0.66 * top_hd (zero legend overlap!)
    if has_home_bump {
        let bar_hw = (top_hw * 0.34).clamp(0.10, 0.16);
        let bar_hd = 0.024f32;
        let bar_z = top_hd * 0.68;
        let bar_y0 = y_top - scoop_depth * 0.45;
        let bar_y1 = y_top + 0.016;
        push_transformed_box(
            verts,
            -bar_hw, bar_hw,
            bar_y0, bar_y1,
            bar_z - bar_hd, bar_z + bar_hd,
            pose.center, pose.rot_xyz,
            [kid, 4.0, 0.28],
        );
    }
}

/// Round sharp polygon corners with smooth circular fillets (eliminates boxy 90-degree CNC silhouettes).
fn fillet_polygon_2d(pts: &[[f32; 2]], radius: f32, arc_steps: usize) -> Vec<[f32; 2]> {
    let n = pts.len();
    if n < 3 {
        return pts.to_vec();
    }
    let mut out = Vec::with_capacity(n * (arc_steps + 2));
    for i in 0..n {
        let prev = pts[(i + n - 1) % n];
        let curr = pts[i];
        let next = pts[(i + 1) % n];
        let v1 = [prev[0] - curr[0], prev[1] - curr[1]];
        let v2 = [next[0] - curr[0], next[1] - curr[1]];
        let l1 = v1[0].hypot(v1[1]);
        let l2 = v2[0].hypot(v2[1]);
        if l1 < 1e-4 || l2 < 1e-4 {
            out.push(curr);
            continue;
        }
        let d = radius.min(l1 * 0.38).min(l2 * 0.38);
        let p_in = [curr[0] + v1[0] * (d / l1), curr[1] + v1[1] * (d / l1)];
        let p_out = [curr[0] + v2[0] * (d / l2), curr[1] + v2[1] * (d / l2)];
        // Smooth quadratic Bezier corner fillet (exact tangent continuity, works on both convex & reflex corners!)
        for s in 0..=arc_steps {
            let t = (s as f32) / (arc_steps as f32);
            let mt = 1.0 - t;
            let x = mt * mt * p_in[0] + 2.0 * mt * t * curr[0] + t * t * p_out[0];
            let z = mt * mt * p_in[1] + 2.0 * mt * t * curr[1] + t * t * p_out[1];
            out.push([x, z]);
        }
    }
    out
}

/// Robust ear-clipping 2D polygon triangulator (handles concave split-keyboard outlines cleanly, zero crates).
fn triangulate_polygon_2d(poly: &[[f32; 2]]) -> Vec<[usize; 3]> {
    let n = poly.len();
    if n < 3 {
        return Vec::new();
    }
    // Compute signed area in (x, z) to orient consistently
    let mut area2 = 0.0f32;
    for i in 0..n {
        let a = poly[i];
        let b = poly[(i + 1) % n];
        area2 += a[0] * b[1] - b[0] * a[1];
    }
    let sign = if area2 >= 0.0 { 1.0f32 } else { -1.0f32 };
    let mut idx: Vec<usize> = (0..n).collect();
    let mut tris = Vec::with_capacity(n.saturating_sub(2));

    let cross2 = |a: [f32; 2], b: [f32; 2], c: [f32; 2]| -> f32 {
        (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0])
    };
    let pt_in_tri = |p: [f32; 2], a: [f32; 2], b: [f32; 2], c: [f32; 2]| -> bool {
        let c1 = cross2(a, b, p) * sign;
        let c2 = cross2(b, c, p) * sign;
        let c3 = cross2(c, a, p) * sign;
        c1 >= -1e-5 && c2 >= -1e-5 && c3 >= -1e-5
    };

    let mut guard = n * n + 8;
    while idx.len() > 3 && guard > 0 {
        guard -= 1;
        let m = idx.len();
        let mut clipped = false;
        for i in 0..m {
            let ia = idx[(i + m - 1) % m];
            let ib = idx[i];
            let ic = idx[(i + 1) % m];
            let (a, b, c) = (poly[ia], poly[ib], poly[ic]);
            if cross2(a, b, c) * sign <= 1e-5 {
                continue;
            }
            let mut any_inside = false;
            for &id in &idx {
                if id == ia || id == ib || id == ic {
                    continue;
                }
                if pt_in_tri(poly[id], a, b, c) {
                    any_inside = true;
                    break;
                }
            }
            if !any_inside {
                tris.push([ia, ib, ic]);
                idx.remove(i);
                clipped = true;
                break;
            }
        }
        if !clipped {
            break;
        }
    }
    if idx.len() == 3 {
        tris.push([idx[0], idx[1], idx[2]]);
    }
    tris
}

/// Extrude any 2D polygon into a solid CNC-chamfered 3D hardware chassis slab (zero coplanar overlaps!).
#[allow(clippy::too_many_arguments)]
fn push_extruded_beveled_polygon(
    verts: &mut Vec<MeshVertex>,
    poly: &[[f32; 2]],
    y_bot: f32,
    y_top: f32,
    bev_xz: f32,
    bev_y: f32,
    origin: [f32; 3],
    yaw: f32,
    meta_body: [f32; 3],
    meta_bevel: [f32; 3],
) {
    let n = poly.len();
    if n < 3 {
        return;
    }
    // Ensure positive signed area in (x, z) (so outward normal in XZ is (dz, -dx) and top +Y winding is (a, c, b)!)
    let mut area2 = 0.0f32;
    for i in 0..n {
        let a = poly[i];
        let b = poly[(i + 1) % n];
        area2 += a[0] * b[1] - b[0] * a[1];
    }
    let ordered: Vec<[f32; 2]> = if area2 >= 0.0 {
        poly.to_vec()
    } else {
        poly.iter().rev().copied().collect()
    };

    // Compute per-vertex inward miter offset for crisp top CNC chamfer
    let mut inner = Vec::with_capacity(n);
    let mut out_nrms = Vec::with_capacity(n);
    for i in 0..n {
        let p_prev = ordered[(i + n - 1) % n];
        let p_curr = ordered[i];
        let p_next = ordered[(i + 1) % n];
        let e1 = [p_curr[0] - p_prev[0], p_curr[1] - p_prev[1]];
        let e2 = [p_next[0] - p_curr[0], p_next[1] - p_curr[1]];
        let l1 = e1[0].hypot(e1[1]).max(1e-5);
        let l2 = e2[0].hypot(e2[1]).max(1e-5);
        // For positive signed area in (x, z), outward edge normal is (e.z, -e.x)
        let n1 = [e1[1] / l1, -e1[0] / l1];
        let n2 = [e2[1] / l2, -e2[0] / l2];
        let mut avg = [n1[0] + n2[0], n1[1] + n2[1]];
        let al = avg[0].hypot(avg[1]).max(1e-5);
        avg[0] /= al;
        avg[1] /= al;
        let dot_m = (avg[0] * n1[0] + avg[1] * n1[1]).clamp(0.45, 1.0);
        let off = (bev_xz / dot_m).min(bev_xz * 1.8);
        inner.push([p_curr[0] - avg[0] * off, p_curr[1] - avg[1] * off]);
        out_nrms.push(avg);
    }

    let ym = (y_top - bev_y).max(y_bot + 0.02);
    let xf = |p: [f32; 3]| -> [f32; 3] {
        let r = rotate_euler(p, [0.0, yaw, 0.0]);
        [origin[0] + r[0], origin[1] + r[1], origin[2] + r[2]]
    };
    let xfn = |v: [f32; 3]| -> [f32; 3] { normalize3(rotate_euler(v, [0.0, yaw, 0.0])) };

    // Side vertical walls + 45-deg smooth chamfered bezel rim
    for i in 0..n {
        let j = (i + 1) % n;
        let b0 = xf([ordered[i][0], y_bot, ordered[i][1]]);
        let b1 = xf([ordered[j][0], y_bot, ordered[j][1]]);
        let m0 = xf([ordered[i][0], ym, ordered[i][1]]);
        let m1 = xf([ordered[j][0], ym, ordered[j][1]]);
        let t0 = xf([inner[i][0], y_top, inner[i][1]]);
        let t1 = xf([inner[j][0], y_top, inner[j][1]]);

        let sn0 = xfn([out_nrms[i][0], 0.0, out_nrms[i][1]]);
        let sn1 = xfn([out_nrms[j][0], 0.0, out_nrms[j][1]]);
        let bn0 = xfn([out_nrms[i][0] * 0.707, 0.707, out_nrms[i][1] * 0.707]);
        let bn1 = xfn([out_nrms[j][0] * 0.707, 0.707, out_nrms[j][1] * 0.707]);

        // Outward winding verified against +Y up & positive XZ area: (b1, b0, m0, m1)
        let ao_b = [0.0, 0.0, 0.56];
        let ao_m = [0.0, 0.0, 0.92];
        let ao_t = [0.0, 0.0, 1.0];
        verts.push(MeshVertex { pos: b1, normal: sn1, meta: meta_body, uv_ao: ao_b });
        verts.push(MeshVertex { pos: b0, normal: sn0, meta: meta_body, uv_ao: ao_b });
        verts.push(MeshVertex { pos: m0, normal: sn0, meta: meta_body, uv_ao: ao_m });
        verts.push(MeshVertex { pos: b1, normal: sn1, meta: meta_body, uv_ao: ao_b });
        verts.push(MeshVertex { pos: m0, normal: sn0, meta: meta_body, uv_ao: ao_m });
        verts.push(MeshVertex { pos: m1, normal: sn1, meta: meta_body, uv_ao: ao_m });

        verts.push(MeshVertex { pos: m1, normal: bn1, meta: meta_bevel, uv_ao: ao_m });
        verts.push(MeshVertex { pos: m0, normal: bn0, meta: meta_bevel, uv_ao: ao_m });
        verts.push(MeshVertex { pos: t0, normal: bn0, meta: meta_bevel, uv_ao: ao_t });
        verts.push(MeshVertex { pos: m1, normal: bn1, meta: meta_bevel, uv_ao: ao_m });
        verts.push(MeshVertex { pos: t0, normal: bn0, meta: meta_bevel, uv_ao: ao_t });
        verts.push(MeshVertex { pos: t1, normal: bn1, meta: meta_bevel, uv_ao: ao_t });
    }

    // Top face (+Y) & bottom face (-Y) via ear-clipping triangulation
    let tris = triangulate_polygon_2d(&inner);
    let n_up = [0.0, 1.0, 0.0];
    let n_dn = [0.0, -1.0, 0.0];
    for [ia, ib, ic] in tris {
        // Positive XZ area -> cross((b-a), (c-a)).y = -(area2) < 0, so reverse to (a, c, b) for +Y!
        let ta = xf([inner[ia][0], y_top, inner[ia][1]]);
        let tb = xf([inner[ib][0], y_top, inner[ib][1]]);
        let tc = xf([inner[ic][0], y_top, inner[ic][1]]);
        verts.push(MeshVertex { pos: ta, normal: n_up, meta: meta_body, uv_ao: [0.0, 0.0, 1.0] });
        verts.push(MeshVertex { pos: tc, normal: n_up, meta: meta_body, uv_ao: [0.0, 0.0, 1.0] });
        verts.push(MeshVertex { pos: tb, normal: n_up, meta: meta_body, uv_ao: [0.0, 0.0, 1.0] });

        let ba = xf([ordered[ia][0], y_bot, ordered[ia][1]]);
        let bb = xf([ordered[ib][0], y_bot, ordered[ib][1]]);
        let bc = xf([ordered[ic][0], y_bot, ordered[ic][1]]);
        verts.push(MeshVertex { pos: ba, normal: n_dn, meta: meta_body, uv_ao: [0.0, 0.0, 0.45] });
        verts.push(MeshVertex { pos: bb, normal: n_dn, meta: meta_body, uv_ao: [0.0, 0.0, 0.45] });
        verts.push(MeshVertex { pos: bc, normal: n_dn, meta: meta_body, uv_ao: [0.0, 0.0, 0.45] });
    }
}

/// Smooth-shaded revolved cylinder/frustum with end caps (TRRS plugs, screws, rotary knobs, LED bezels).
#[allow(clippy::too_many_arguments)]
fn push_cylinder_revolved(
    verts: &mut Vec<MeshVertex>,
    a: [f32; 3],
    b: [f32; 3],
    r_a: f32,
    r_b: f32,
    sides: usize,
    meta: [f32; 3],
) {
    let axis = sub3(b, a);
    let len = (axis[0] * axis[0] + axis[1] * axis[1] + axis[2] * axis[2]).sqrt();
    if len < 1e-5 || sides < 3 {
        return;
    }
    let dir = [axis[0] / len, axis[1] / len, axis[2] / len];
    let up = if dir[1].abs() < 0.9 { [0.0, 1.0, 0.0] } else { [1.0, 0.0, 0.0] };
    let u_ax = normalize3(cross3(dir, up));
    let v_ax = normalize3(cross3(dir, u_ax));

    let mut ring_a = Vec::with_capacity(sides);
    let mut ring_b = Vec::with_capacity(sides);
    let mut ring_n = Vec::with_capacity(sides);
    let slope = (r_a - r_b) / len;
    for i in 0..sides {
        let ang = (i as f32) / (sides as f32) * std::f32::consts::TAU;
        let (sa, ca) = ang.sin_cos();
        let rad_n = [u_ax[0] * ca + v_ax[0] * sa, u_ax[1] * ca + v_ax[1] * sa, u_ax[2] * ca + v_ax[2] * sa];
        ring_a.push([a[0] + rad_n[0] * r_a, a[1] + rad_n[1] * r_a, a[2] + rad_n[2] * r_a]);
        ring_b.push([b[0] + rad_n[0] * r_b, b[1] + rad_n[1] * r_b, b[2] + rad_n[2] * r_b]);
        ring_n.push(normalize3([
            rad_n[0] + dir[0] * slope,
            rad_n[1] + dir[1] * slope,
            rad_n[2] + dir[2] * slope,
        ]));
    }
    let uv = [0.0, 0.0, 1.0];
    let neg_dir = [-dir[0], -dir[1], -dir[2]];
    for i in 0..sides {
        let j = (i + 1) % sides;
        // Side quad (CCW outward)
        verts.push(MeshVertex { pos: ring_a[i], normal: ring_n[i], meta, uv_ao: uv });
        verts.push(MeshVertex { pos: ring_a[j], normal: ring_n[j], meta, uv_ao: uv });
        verts.push(MeshVertex { pos: ring_b[j], normal: ring_n[j], meta, uv_ao: uv });
        verts.push(MeshVertex { pos: ring_a[i], normal: ring_n[i], meta, uv_ao: uv });
        verts.push(MeshVertex { pos: ring_b[j], normal: ring_n[j], meta, uv_ao: uv });
        verts.push(MeshVertex { pos: ring_b[i], normal: ring_n[i], meta, uv_ao: uv });
        // Top cap at `b`
        verts.push(MeshVertex { pos: b, normal: dir, meta, uv_ao: uv });
        verts.push(MeshVertex { pos: ring_b[i], normal: dir, meta, uv_ao: uv });
        verts.push(MeshVertex { pos: ring_b[j], normal: dir, meta, uv_ao: uv });
        // Bottom cap at `a`
        verts.push(MeshVertex { pos: a, normal: neg_dir, meta, uv_ao: uv });
        verts.push(MeshVertex { pos: ring_a[j], normal: neg_dir, meta, uv_ao: uv });
        verts.push(MeshVertex { pos: ring_a[i], normal: neg_dir, meta, uv_ao: uv });
    }
}

/// Smooth mitered cubic Bezier braided cable swept via continuous Bishop (parallel-transport) frames!
#[allow(clippy::too_many_arguments)]
fn push_bezier_cable(
    verts: &mut Vec<MeshVertex>,
    p0: [f32; 3],
    p1: [f32; 3],
    p2: [f32; 3],
    p3: [f32; 3],
    radius: f32,
    segs: usize,
    sides: usize,
    meta: [f32; 3],
) {
    let eval = |t: f32| -> [f32; 3] {
        let mt = 1.0 - t;
        let b0 = mt * mt * mt;
        let b1 = 3.0 * mt * mt * t;
        let b2 = 3.0 * mt * t * t;
        let b3 = t * t * t;
        [
            b0 * p0[0] + b1 * p1[0] + b2 * p2[0] + b3 * p3[0],
            b0 * p0[1] + b1 * p1[1] + b2 * p2[1] + b3 * p3[1],
            b0 * p0[2] + b1 * p1[2] + b2 * p2[2] + b3 * p3[2],
        ]
    };

    let mut pts = Vec::with_capacity(segs + 1);
    for i in 0..=segs {
        pts.push(eval((i as f32) / (segs as f32)));
    }

    let mut rings_pos: Vec<Vec<[f32; 3]>> = Vec::with_capacity(segs + 1);
    let mut rings_nrm: Vec<Vec<[f32; 3]>> = Vec::with_capacity(segs + 1);

    let prev_t = normalize3(sub3(pts[1], pts[0]));
    let seed_up = if prev_t[1].abs() < 0.9 { [0.0, 1.0, 0.0] } else { [1.0, 0.0, 0.0] };
    let mut frame_u = normalize3(cross3(prev_t, seed_up));

    for i in 0..=segs {
        let cur_t = if i == 0 {
            normalize3(sub3(pts[1], pts[0]))
        } else if i == segs {
            normalize3(sub3(pts[segs], pts[segs - 1]))
        } else {
            normalize3(sub3(pts[i + 1], pts[i - 1]))
        };
        // Parallel-transport frame_u to stay orthogonal to cur_t without twist flips
        let d = dot3(frame_u, cur_t);
        frame_u = normalize3([
            frame_u[0] - cur_t[0] * d,
            frame_u[1] - cur_t[1] * d,
            frame_u[2] - cur_t[2] * d,
        ]);
        let frame_v = normalize3(cross3(cur_t, frame_u));

        let mut rp = Vec::with_capacity(sides);
        let mut rn = Vec::with_capacity(sides);
        for s in 0..sides {
            let ang = (s as f32) / (sides as f32) * std::f32::consts::TAU;
            let (sa, ca) = ang.sin_cos();
            let n = normalize3([
                frame_u[0] * ca + frame_v[0] * sa,
                frame_u[1] * ca + frame_v[1] * sa,
                frame_u[2] * ca + frame_v[2] * sa,
            ]);
            rp.push([
                pts[i][0] + n[0] * radius,
                pts[i][1] + n[1] * radius,
                pts[i][2] + n[2] * radius,
            ]);
            rn.push(n);
        }
        rings_pos.push(rp);
        rings_nrm.push(rn);
    }

    let uv = [0.0, 0.0, 0.90];
    for i in 0..segs {
        for s in 0..sides {
            let ns = (s + 1) % sides;
            verts.push(MeshVertex { pos: rings_pos[i][s], normal: rings_nrm[i][s], meta, uv_ao: uv });
            verts.push(MeshVertex { pos: rings_pos[i][ns], normal: rings_nrm[i][ns], meta, uv_ao: uv });
            verts.push(MeshVertex { pos: rings_pos[i + 1][ns], normal: rings_nrm[i + 1][ns], meta, uv_ao: uv });
            verts.push(MeshVertex { pos: rings_pos[i][s], normal: rings_nrm[i][s], meta, uv_ao: uv });
            verts.push(MeshVertex { pos: rings_pos[i + 1][ns], normal: rings_nrm[i + 1][ns], meta, uv_ao: uv });
            verts.push(MeshVertex { pos: rings_pos[i + 1][s], normal: rings_nrm[i + 1][s], meta, uv_ao: uv });
        }
    }
}

fn smoothstep_f32(edge0: f32, edge1: f32, x: f32) -> f32 {
    let t = ((x - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

#[allow(clippy::too_many_arguments)]
fn push_transformed_box(
    verts: &mut Vec<MeshVertex>,
    x0: f32, x1: f32,
    y0: f32, y1: f32,
    z0: f32, z1: f32,
    origin: [f32; 3],
    rot_xyz: [f32; 3],
    meta: [f32; 3],
) {
    let xf = |p: [f32; 3]| {
        let r = rotate_euler(p, rot_xyz);
        [origin[0] + r[0], origin[1] + r[1], origin[2] + r[2]]
    };
    let b = [xf([x0, y0, z0]), xf([x1, y0, z0]), xf([x1, y0, z1]), xf([x0, y0, z1])];
    let t = [xf([x0, y1, z0]), xf([x1, y1, z0]), xf([x1, y1, z1]), xf([x0, y1, z1])];
    push_quad_flat(verts, b[1], b[0], t[0], t[1], meta);
    push_quad_flat(verts, b[2], b[1], t[1], t[2], meta);
    push_quad_flat(verts, b[3], b[2], t[2], t[3], meta);
    push_quad_flat(verts, b[0], b[3], t[3], t[0], meta);
    push_quad_flat(verts, t[0], t[3], t[2], t[1], meta);
    push_quad_flat(verts, b[0], b[1], b[2], b[3], meta);
}

#[allow(clippy::too_many_arguments)]
fn push_chamfered_prism(
    verts: &mut Vec<MeshVertex>,
    x0: f32, x1: f32,
    y0: f32, y1: f32,
    z0: f32, z1: f32,
    bev_xz: f32, bev_y: f32,
    meta_body: [f32; 3],
    meta_bevel: [f32; 3],
) {
    let ym = (y1 - bev_y).max(y0 + 0.01);
    let b = [[x0, y0, z0], [x1, y0, z0], [x1, y0, z1], [x0, y0, z1]];
    let m = [[x0, ym, z0], [x1, ym, z0], [x1, ym, z1], [x0, ym, z1]];
    let t = [
        [x0 + bev_xz, y1, z0 + bev_xz],
        [x1 - bev_xz, y1, z0 + bev_xz],
        [x1 - bev_xz, y1, z1 - bev_xz],
        [x0 + bev_xz, y1, z1 - bev_xz],
    ];
    push_quad_flat(verts, b[1], b[0], m[0], m[1], meta_body);
    push_quad_flat(verts, b[2], b[1], m[1], m[2], meta_body);
    push_quad_flat(verts, b[3], b[2], m[2], m[3], meta_body);
    push_quad_flat(verts, b[0], b[3], m[3], m[0], meta_body);
    push_quad_flat(verts, m[1], m[0], t[0], t[1], meta_bevel);
    push_quad_flat(verts, m[2], m[1], t[1], t[2], meta_bevel);
    push_quad_flat(verts, m[3], m[2], t[2], t[3], meta_bevel);
    push_quad_flat(verts, m[0], m[3], t[3], t[0], meta_bevel);
    push_quad_flat(verts, t[0], t[3], t[2], t[1], meta_body);
    push_quad_flat(verts, b[0], b[1], b[2], b[3], meta_body);
}

#[allow(clippy::too_many_arguments)]
fn push_box(
    verts: &mut Vec<MeshVertex>,
    x0: f32, x1: f32,
    y0: f32, y1: f32,
    z0: f32, z1: f32,
    meta: [f32; 3],
) {
    let b = [[x0, y0, z0], [x1, y0, z0], [x1, y0, z1], [x0, y0, z1]];
    let t = [[x0, y1, z0], [x1, y1, z0], [x1, y1, z1], [x0, y1, z1]];
    push_quad_flat(verts, b[1], b[0], t[0], t[1], meta);
    push_quad_flat(verts, b[2], b[1], t[1], t[2], meta);
    push_quad_flat(verts, b[3], b[2], t[2], t[3], meta);
    push_quad_flat(verts, b[0], b[3], t[3], t[0], meta);
    push_quad_flat(verts, t[0], t[3], t[2], t[1], meta);
    push_quad_flat(verts, b[0], b[1], b[2], b[3], meta);
}

fn push_quad_flat(
    verts: &mut Vec<MeshVertex>,
    p0: [f32; 3],
    p1: [f32; 3],
    p2: [f32; 3],
    p3: [f32; 3],
    meta: [f32; 3],
) {
    let e1 = sub3(p1, p0);
    let e2 = sub3(p2, p0);
    let n = normalize3(cross3(e1, e2));
    let uv_ao = [0.0, 0.0, 1.0];
    verts.push(MeshVertex { pos: p0, normal: n, meta, uv_ao });
    verts.push(MeshVertex { pos: p1, normal: n, meta, uv_ao });
    verts.push(MeshVertex { pos: p2, normal: n, meta, uv_ao });
    verts.push(MeshVertex { pos: p0, normal: n, meta, uv_ao });
    verts.push(MeshVertex { pos: p2, normal: n, meta, uv_ao });
    verts.push(MeshVertex { pos: p3, normal: n, meta, uv_ao });
}

fn rotate_euler(p: [f32; 3], rot: [f32; 3]) -> [f32; 3] {
    // Rotate X (pitch), then Z (roll), then Y (yaw)
    let (sx, cx) = rot[0].sin_cos();
    let y1 = p[1] * cx - p[2] * sx;
    let z1 = p[1] * sx + p[2] * cx;
    let x1 = p[0];

    let (sz, cz) = rot[2].sin_cos();
    let x2 = x1 * cz - y1 * sz;
    let y2 = x1 * sz + y1 * cz;
    let z2 = z1;

    let (sy, cy) = rot[1].sin_cos();
    let x3 = x2 * cy + z2 * sy;
    let z3 = -x2 * sy + z2 * cy;
    [x3, y2, z3]
}

// -----------------------------------------------------------------------------
// Column-Major OpenGL 4x4 Matrix Math
// -----------------------------------------------------------------------------

pub fn mat4_identity() -> [f32; 16] {
    [
        1.0, 0.0, 0.0, 0.0,
        0.0, 1.0, 0.0, 0.0,
        0.0, 0.0, 1.0, 0.0,
        0.0, 0.0, 0.0, 1.0,
    ]
}

pub fn mat4_mul(a: [f32; 16], b: [f32; 16]) -> [f32; 16] {
    let mut out = [0.0f32; 16];
    for col in 0..4 {
        for row in 0..4 {
            let mut sum = 0.0;
            for k in 0..4 {
                sum += a[k * 4 + row] * b[col * 4 + k];
            }
            out[col * 4 + row] = sum;
        }
    }
    out
}

pub fn mat4_perspective(fov_y_rad: f32, aspect: f32, near: f32, far: f32) -> [f32; 16] {
    let f = 1.0 / (fov_y_rad * 0.5).tan();
    let nf = 1.0 / (near - far);
    [
        f / aspect.max(0.1), 0.0, 0.0, 0.0,
        0.0, f, 0.0, 0.0,
        0.0, 0.0, (far + near) * nf, -1.0,
        0.0, 0.0, (2.0 * far * near) * nf, 0.0,
    ]
}

pub fn mat4_look_at(eye: [f32; 3], target: [f32; 3], up: [f32; 3]) -> [f32; 16] {
    let f = normalize3(sub3(target, eye));
    let s = normalize3(cross3(f, up));
    let u = cross3(s, f);
    [
        s[0], u[0], -f[0], 0.0,
        s[1], u[1], -f[1], 0.0,
        s[2], u[2], -f[2], 0.0,
        -dot3(s, eye), -dot3(u, eye), dot3(f, eye), 1.0,
    ]
}

pub fn project_world_to_rect(mvp: &[f32; 16], p: [f32; 3], rect: egui::Rect) -> Option<(egui::Pos2, f32)> {
    let x = mvp[0] * p[0] + mvp[4] * p[1] + mvp[8] * p[2] + mvp[12];
    let y = mvp[1] * p[0] + mvp[5] * p[1] + mvp[9] * p[2] + mvp[13];
    let z = mvp[2] * p[0] + mvp[6] * p[1] + mvp[10] * p[2] + mvp[14];
    let w = mvp[3] * p[0] + mvp[7] * p[1] + mvp[11] * p[2] + mvp[15];
    if w <= 0.01 {
        return None;
    }
    let ndc_x = x / w;
    let ndc_y = y / w;
    let ndc_z = z / w;
    let sx = rect.left() + (ndc_x * 0.5 + 0.5) * rect.width();
    let sy = rect.top() + (0.5 - ndc_y * 0.5) * rect.height();
    Some((egui::Pos2::new(sx, sy), ndc_z))
}

fn sub3(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn dot3(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn cross3(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn normalize3(v: [f32; 3]) -> [f32; 3] {
    let len = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    if len > 1e-6 {
        [v[0] / len, v[1] / len, v[2] / len]
    } else {
        [0.0, 1.0, 0.0]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use keybr_engine::keyboard::LayoutId;

    #[test]
    fn all_eight_decks_build_valid_finite_3d_meshes() {
        let layout = KeyboardLayout::build(LayoutId::QwertyUs);
        for deck in DeckModelId::ALL {
            let geom = DeckGeometry::build(deck, &layout);
            let placed_keys = geom.keys.iter().filter(|k| k.is_some()).count();
            assert!(
                placed_keys >= 34,
                "{deck:?} placed only {placed_keys} keys (expected >= 34)"
            );
            let verts = build_deck_mesh(&geom);
            assert!(!verts.is_empty(), "{deck:?} produced empty mesh");
            assert_eq!(verts.len() % 3, 0, "{deck:?} vertex count not multiple of 3");
            for v in &verts {
                for c in v
                    .pos
                    .iter()
                    .chain(v.normal.iter())
                    .chain(v.meta.iter())
                    .chain(v.uv_ao.iter())
                {
                    assert!(c.is_finite(), "{deck:?} contains non-finite vertex component");
                }
            }
        }
    }

    #[test]
    fn split_decks_map_exact_unique_matrix_slots() {
        let layout = KeyboardLayout::build(LayoutId::QwertyUs);
        for (deck, expected) in [
            (DeckModelId::TotemSplit38, 38usize),
            (DeckModelId::Corne42, 42usize),
            (DeckModelId::Sweep34, 34usize),
            (DeckModelId::Dactyl2077, 34usize),
        ] {
            let geom = DeckGeometry::build(deck, &layout);
            assert_eq!(geom.matrix_slots.len(), expected, "{deck:?} slot count");
            let unique: std::collections::HashSet<usize> = geom.matrix_slots.iter().copied().collect();
            assert_eq!(unique.len(), expected, "{deck:?} duplicate slots");
            for &idx in &geom.matrix_slots {
                assert!(geom.key_pose(idx).is_some(), "{deck:?} slot idx {idx} missing pose");
            }
        }
    }
}
