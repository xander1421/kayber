//! Real-time hardware-depth-buffered 3D GPU Polyhedral Mesh Engine (OpenGL 3.3 / GLES 3.0 / WebGL2).
//!
//! Procedural hardware decks can be changed at runtime.
//! ANSI variants include the Keychron K2, K6, K8 and K10, HyperX Origins Core and MacBook Pro.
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

use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

/// Active Post-Quantum Vault Mega Skin shader ID (`0 = Default`, `1..=11 = Mega Skins`).
pub static ACTIVE_MEGA_SKIN: AtomicU32 = AtomicU32::new(0);

/// Harmonized studio accent colors per Mega Skin ID (`1..=11`).
fn skin_accents(skin_id: u32) -> Option<([f32; 3], [f32; 3])> {
    match skin_id {
        1 => Some(([0.220, 0.745, 0.973], [0.729, 0.902, 0.992])), // Cryo Glacier
        2 => Some(([0.063, 0.725, 0.506], [0.431, 0.906, 0.718])), // Emerald Circuit
        3 => Some(([0.957, 0.247, 0.557], [0.133, 0.827, 0.933])), // Synthwave Chrome
        4 => Some(([0.840, 0.650, 0.310], [0.506, 0.549, 0.973])), // Royal Damascus
        5 => Some(([1.000, 0.302, 0.110], [0.961, 0.620, 0.043])), // Obsidian Magma
        6 => Some(([0.984, 0.749, 0.141], [0.996, 0.941, 0.541])), // 24K Sovereign Gold
        7 => Some(([0.910, 0.475, 0.976], [0.220, 0.741, 0.973])), // Prismatic Holo Diamond
        8 => Some(([1.000, 0.667, 0.361], [0.447, 0.745, 0.753])), // Event Horizon Singularity
        9 => Some(([0.729, 0.902, 0.992], [0.941, 0.976, 1.000])), // Crystal Glass
        10 => Some(([0.980, 0.800, 0.082], [0.945, 0.961, 0.976])), // Genesis Patron (1/1)
        11 => Some(([0.376, 0.647, 0.980], [0.984, 0.749, 0.141])), // Eternal Founder
        _ => None,
    }
}

pub fn set_active_mega_skin(skin_id: u32) {
    ACTIVE_MEGA_SKIN.store(skin_id.min(11), Ordering::Relaxed);
}

use glow::HasContext;
use keybr_engine::keyboard::{Finger, KeyboardLayout, PhysicalKey, RowZone};
use keybr_engine::settings::DeckModelId;
use web_time::Instant;

/// Lock-free hardware-clocked GPU render latency telemetry updated inside the 3D keyboard OpenGL draw callback.
#[derive(Default)]
pub struct KbRenderTiming {
    /// Microseconds spent purely inside `CyberMesh3DRenderer::paint` (uniforms + VAO bind + `glDrawArrays`).
    pub last_gl_draw_us: AtomicU64,
    /// Microseconds from app frame start (`Instant::now()`) until 3D keyboard OpenGL draw completed.
    pub last_frame_to_kb_us: AtomicU64,
    /// Latched `frame_start -> 3D keyboard GL draw complete` specifically on frames that processed a keystroke.
    pub last_key_to_kb_us: AtomicU64,
}

/// Packed GPU vertex (`9 floats = 36 bytes`).
/// `meta.x`: key_index (`0..MAX_KEYS`), `-1` chassis, `-2` carbon plate/cable, `-3` optical LED/lightpipe, `-4` brushed silver metal.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
struct MeshVertex {
    pos: [f32; 3],
    normal: [f32; 3],
    meta: [f32; 3],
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
    /// Extra physical keys are local to this deck and never change the typing alphabet.
    pub extended_layout: Option<KeyboardLayout>,
    pub model: DeckModelId,
    /// Sparse table indexed by `KeyboardLayout::keys` index (`None` if key omitted on compact split deck).
    pub keys: Vec<Option<KeyTransform3D>>,
    /// Ordered ZMK/QMK physical matrix slot -> `KeyboardLayout::keys` index (e.g., 38 slots for `TotemSplit38`).
    pub matrix_slots: Vec<usize>,
}

impl DeckGeometry {
    pub fn build(model: DeckModelId, layout: &KeyboardLayout) -> Self {
        let laptop = model == DeckModelId::MacBookPro;
        let extended_layout = matches!(model,
            DeckModelId::KeychronK2 | DeckModelId::KeychronK6 | DeckModelId::KeychronK8 |
            DeckModelId::KeychronK10 | DeckModelId::HyperXOriginsCore | DeckModelId::MacBookPro
        ).then(|| extended_ansi_layout(layout, model));
        let layout = extended_layout.as_ref().unwrap_or(layout);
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
            DeckModelId::KeychronK2 | DeckModelId::KeychronK6 | DeckModelId::KeychronK8 |
            DeckModelId::KeychronK10 | DeckModelId::HyperXOriginsCore | DeckModelId::MacBookPro => {
                let (half_width, center_y) = match model {
                    DeckModelId::MacBookPro => (7.5, 3.0),
                    DeckModelId::HyperXOriginsCore => (9.125, 3.0),
                    _ => keychron_dimensions(model),
                };
                for key in &layout.keys {
                    let (x, y) = key.center();
                    let row = key.y as usize + usize::from(model == DeckModelId::KeychronK6);
                    let role = match key.code {
                        "Escape" => KeyRole::Accent,
                        "F5" | "F6" | "F7" | "F8" | "Space" => KeyRole::Alpha,
                        _ if key.is_modifier => KeyRole::Modifier,
                        _ => KeyRole::Alpha,
                    };
                    keys[key.index] = Some(KeyTransform3D {
                        key_index: key.index,
                        center: [x - half_width, 0.0, y - center_y],
                        rot_xyz: if laptop { [0.0; 3] } else {
                            [[0.04, 0.04, 0.01, -0.02, -0.055, -0.07][row], 0.0, 0.0]
                        },
                        width: key.width - 0.09,
                        depth: key.height - 0.09,
                        cap_height: if laptop { 0.17 } else { [0.51, 0.49, 0.44, 0.40, 0.42, 0.43][row] },
                        low_profile: laptop,
                        role,
                        finger_override: None,
                    });
                    matrix_slots.push(key.index);
                }
                matrix_slots.sort_by(|&a, &b| {
                    let (a, b) = (&layout.keys[a], &layout.keys[b]);
                    a.y.total_cmp(&b.y).then(a.x.total_cmp(&b.x))
                });
            }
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

        Self {
            extended_layout,
            model,
            keys,
            matrix_slots,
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
}

// Half the chassis width and depth in key units, before the frame is added.
fn keychron_dimensions(model: DeckModelId) -> (f32, f32) {
    match model {
        DeckModelId::KeychronK2 => (8.0, 3.0),
        DeckModelId::KeychronK6 => (8.0, 2.5),
        DeckModelId::KeychronK8 => (9.125, 3.25),
        DeckModelId::KeychronK10 => (11.25, 3.25),
        _ => unreachable!(),
    }
}

// Keep the standard key indices stable for typing, statistics and replay.
fn extended_ansi_layout(base: &KeyboardLayout, model: DeckModelId) -> KeyboardLayout {
    let k6 = model == DeckModelId::KeychronK6;
    let nav_cluster = matches!(model, DeckModelId::HyperXOriginsCore | DeckModelId::KeychronK8 | DeckModelId::KeychronK10);
    let laptop = model == DeckModelId::MacBookPro;
    let mut layout = base.clone();
    for k in &mut layout.keys {
        if !k6 { k.y += 1.0; }
        if laptop || nav_cluster {
            if matches!(model, DeckModelId::KeychronK8 | DeckModelId::KeychronK10) {
                match k.code {
                    "MetaRight" => k.label = "SYS".into(),
                    "ContextMenu" => { k.code = "Fn"; k.label = "Fn".into(); }
                    _ => {}
                }
            }
            continue;
        }
        match k.code {
            "Backquote" if k6 => { k.code = "Escape"; k.label = "Esc".into(); }
            "ShiftRight" => k.width = 1.75,
            "AltRight" => k.width = 1.0,
            "MetaRight" => {
                k.x = 11.0;
                k.width = 1.0;
                if k6 { k.code = "Fn1"; k.label = "Fn1".into(); }
            }
            "ControlRight" => {
                k.x = 12.0;
                k.width = 1.0;
                if k6 { k.code = "Fn2"; k.label = "Fn2".into(); }
            }
            "ContextMenu" => {
                k.code = "ArrowLeft";
                k.label = "←".into();
                k.x = 13.0;
                k.width = 1.0;
            }
            _ => {}
        }
    }
    let mut add = |code, label: &str, x: usize, y: usize| {
        layout.keys.push(PhysicalKey {
            index: layout.keys.len(), code, label: label.into(), normal: None, shifted: None,
            x: x as f32, y: y as f32, width: 1.0, height: 1.0, row: RowZone::Number,
            finger: if x < 8 { Finger::LeftPinky } else { Finger::RightPinky },
            is_home_bump: false, is_modifier: true,
        });
    };
    if k6 {
        add("Backlight", "LED", 15, 0);
        add("Home", "Home", 15, 1);
        add("PageUp", "Pg↑", 15, 2);
        add("PageDown", "Pg↓", 15, 3);
        add("ArrowUp", "↑", 14, 3);
        add("ArrowDown", "↓", 14, 4);
        add("ArrowRight", "→", 15, 4);
        return layout;
    }
    add("Escape", "Esc", 0, 0);
    for (i, code) in ["F1","F2","F3","F4","F5","F6","F7","F8","F9","F10","F11","F12"].into_iter().enumerate() {
        add(code, code, if nav_cluster { i + 2 } else { i + 1 }, 0);
    }
    if laptop {
        add("TouchID", "ID", 14, 0);
        add("ArrowUp", "↑", 13, 5);
        add("ArrowDown", "↓", 13, 5);
        add("ArrowRight", "→", 14, 5);
        for k in &mut layout.keys {
            if k.y == 0.0 {
                if k.code == "Escape" {
                    k.width = 1.5;
                } else if k.code == "TouchID" {
                    k.x = 13.5;
                    k.width = 1.5;
                } else {
                    k.x += 0.5;
                }
            }
            k.label = match k.code {
                "Escape" => "esc",
                "Backspace" => "delete",
                "Enter" => "return",
                "Tab" => "tab",
                "CapsLock" => "caps",
                "ShiftLeft" | "ShiftRight" => "shift",
                _ => &k.label,
            }.into();
            if k.y != 5.0 { continue; }
            let (code, label, x, width) = match k.code {
                "ControlLeft" => ("ControlLeft", "ctrl", 1.0, 1.0),
                "AltLeft" => ("AltLeft", "opt", 2.0, 1.0),
                "MetaLeft" => ("MetaLeft", "cmd", 3.0, 1.25),
                "Space" => ("Space", "", 4.25, 5.5),
                "MetaRight" => ("MetaRight", "cmd", 9.75, 1.25),
                "AltRight" => ("AltRight", "opt", 11.0, 1.0),
                "ContextMenu" => ("ArrowLeft", "←", 12.0, 1.0),
                "ControlRight" => ("Fn", "fn", 0.0, 1.0),
                _ => (k.code, k.label.as_str(), k.x, k.width),
            };
            k.label = label.into();
            k.code = code;
            k.x = x;
            k.width = width;
            if k.code.starts_with("Arrow") {
                k.height = 0.5;
                if k.code != "ArrowUp" { k.y += 0.5; }
            }
        }
    } else if nav_cluster {
        let shortcuts = if model == DeckModelId::HyperXOriginsCore {
            [("PrintScreen", "Prt"), ("ScrollLock", "Scr"), ("Pause", "Pau")]
        } else {
            [("PrintScreen", "Prt"), ("VoiceAssistant", "Mic"), ("Backlight", "LED")]
        };
        for (row, keys) in [
            shortcuts,
            [("Insert", "Ins"), ("Home", "Home"), ("PageUp", "Pg↑")],
            [("Delete", "Del"), ("End", "End"), ("PageDown", "Pg↓")],
        ].into_iter().enumerate() {
            for (col, (code, label)) in keys.into_iter().enumerate() {
                add(code, label, 15 + col, row);
            }
        }
        add("ArrowUp", "↑", 16, 4);
        add("ArrowLeft", "←", 15, 5);
        add("ArrowDown", "↓", 16, 5);
        add("ArrowRight", "→", 17, 5);
        if model == DeckModelId::KeychronK10 {
            for (code, label, x, y) in [
                ("NumLock", "Num", 18, 1), ("NumpadDivide", "/", 19, 1),
                ("NumpadMultiply", "*", 20, 1), ("NumpadSubtract", "-", 21, 1),
                ("Numpad7", "7", 18, 2), ("Numpad8", "8", 19, 2), ("Numpad9", "9", 20, 2),
                ("NumpadAdd", "+", 21, 2),
                ("Numpad4", "4", 18, 3), ("Numpad5", "5", 19, 3), ("Numpad6", "6", 20, 3),
                ("Numpad1", "1", 18, 4), ("Numpad2", "2", 19, 4), ("Numpad3", "3", 20, 4),
                ("NumpadEnter", "Ent", 21, 4), ("Numpad0", "0", 18, 5), ("NumpadDecimal", ".", 20, 5),
            ] {
                add(code, label, x, y);
            }
        }
        for k in &mut layout.keys {
            if k.x >= 18.0 {
                k.x += 0.5;
                match k.code {
                    "NumpadAdd" | "NumpadEnter" => k.height = 2.0,
                    "Numpad0" => k.width = 2.0,
                    _ => {}
                }
                k.is_modifier = !k.label.as_bytes()[0].is_ascii_digit();
                k.is_home_bump = k.code == "Numpad5";
            } else if k.x >= 15.0 {
                k.x += 0.25;
            } else if k.y == 0.0 && k.x > 0.0 {
                k.x += ((k.x - 2.0) / 4.0).floor() * 0.5;
            }
            if k.y == 0.0 {
                k.y -= 0.5;
            }
            if model != DeckModelId::HyperXOriginsCore {
                k.y += 0.5;
            }
        }
    } else {
        add("PrintScreen", "Prt", 13, 0);
        add("Delete", "Del", 14, 0);
        add("Backlight", "LED", 15, 0);
        add("PageUp", "Pg↑", 15, 1);
        add("PageDown", "Pg↓", 15, 2);
        add("Home", "Home", 15, 3);
        add("End", "End", 15, 4);
        add("ArrowUp", "↑", 14, 4);
        add("ArrowDown", "↓", 14, 5);
        add("ArrowRight", "→", 15, 5);
    }
    layout
}

pub const MAX_KEYS: usize = 104;

/// Per-frame GPU uniform bundle driving all articulated keycaps + dynamic 3D lights.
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
    pub key_depth: [f32; MAX_KEYS],
    pub key_glow: [f32; MAX_KEYS],
    /// Keycap RGB and bevel highlight strength.
    pub key_tint: [[f32; 4]; MAX_KEYS],
}

impl Default for DeckMeshUniforms {
    fn default() -> Self {
        Self {
            mvp: mat4_identity(),
            eye_pos: [0.0, 9.0, 13.0],
            time: 0.0,
            wpm_energy: 0.0,
            fx_intensity: 0.85,
            is_light: 0.0,
            chassis_col: [0.06, 0.08, 0.12],
            accent_pri: [1.0, 0.42, 0.10],
            accent_sec: [0.22, 0.91, 1.0],
            accent_ter: [1.0, 0.16, 0.30],
            dyn_light_pos: [0.0, 1.5, 0.0, 0.0],
            dyn_light_col: [1.0, 0.42, 0.10],
            shockwave: [0.0, 0.0, 0.0, 0.0],
            key_depth: [0.0; MAX_KEYS],
            key_glow: [0.0; MAX_KEYS],
            key_tint: [[0.14, 0.18, 0.25, 0.10]; MAX_KEYS],
        }
    }
}

pub struct CyberMesh3DRenderer {
    program: glow::Program,
    vao: glow::VertexArray,
    vbo: glow::Buffer,
    vertex_count: i32,
    current_model: DeckModelId,
    u_mvp: Option<glow::UniformLocation>,
    u_eye_pos: Option<glow::UniformLocation>,
    u_time: Option<glow::UniformLocation>,
    u_wpm_energy: Option<glow::UniformLocation>,
    u_fx_intensity: Option<glow::UniformLocation>,
    u_is_light: Option<glow::UniformLocation>,
    u_chassis_col: Option<glow::UniformLocation>,
    u_accent_pri: Option<glow::UniformLocation>,
    u_accent_sec: Option<glow::UniformLocation>,
    u_accent_ter: Option<glow::UniformLocation>,
    u_dyn_light_pos: Option<glow::UniformLocation>,
    u_dyn_light_col: Option<glow::UniformLocation>,
    u_shockwave: Option<glow::UniformLocation>,
    u_key_depth: Option<glow::UniformLocation>,
    u_key_glow: Option<glow::UniformLocation>,
    u_key_tint: Option<glow::UniformLocation>,
    u_skin: Option<glow::UniformLocation>,
}

const MESH_VERT_BODY: &str = r#"
layout(location = 0) in vec3 a_pos;
layout(location = 1) in vec3 a_normal;
layout(location = 2) in vec3 a_meta;

uniform mat4 u_mvp;
uniform float u_key_depth[MAX_KEYS];

out vec3 v_world_pos;
out vec3 v_normal;
out vec3 v_meta;

void main() {
    vec3 p = a_pos;
    int kid = int(floor(a_meta.x + 0.5));
    if (kid >= 0 && kid < MAX_KEYS && a_meta.y < 2.5) {
        p.y -= clamp(u_key_depth[kid], -0.05, 1.15) * 0.22;
    }
    v_world_pos = p;
    v_normal = normalize(a_normal);
    v_meta = a_meta;
    gl_Position = u_mvp * vec4(p, 1.0);
}
"#;

const MESH_FRAG_BODY: &str = r#"
in vec3 v_world_pos;
in vec3 v_normal;
in vec3 v_meta;

out vec4 frag_color;

uniform vec3 u_eye_pos;
uniform float u_time;
uniform float u_wpm_energy;
uniform float u_fx_intensity;
uniform float u_is_light;
uniform vec3 u_chassis_col;
uniform vec3 u_accent_pri;
uniform vec3 u_accent_sec;
uniform vec3 u_accent_ter;
uniform vec4 u_dyn_light_pos;
uniform vec3 u_dyn_light_col;
uniform vec4 u_shockwave;
uniform float u_key_glow[MAX_KEYS];
uniform vec4 u_key_tint[MAX_KEYS];
uniform float u_skin;

float ggx_spec(vec3 N, vec3 V, vec3 L, float rough) {
    vec3 H = normalize(L + V);
    float NoH = max(dot(N, H), 0.0);
    float a = rough * rough;
    float a2 = a * a;
    float denom = NoH * NoH * (a2 - 1.0) + 1.0;
    return a2 / max(3.14159 * denom * denom, 0.001);
}

void main() {
    vec3 N = normalize(v_normal);
    vec3 V = normalize(u_eye_pos - v_world_pos);
    float NoV = max(dot(N, V), 0.0);
    float fx = clamp(u_fx_intensity, 0.0, 1.0);

    int kid = int(floor(v_meta.x + 0.5));
    float part = v_meta.y;
    float rough = clamp(v_meta.z, 0.10, 0.92);

    vec3 albedo = u_chassis_col;
    vec3 emissive = vec3(0.0);
    float metallic = 0.72;
    float ao = 1.0;

    if (kid == -1) {
        // CNC anodized metal or textured matte powder-coat polymer case
        float grain = sin(v_world_pos.x * 92.0 + sin(v_world_pos.z * 7.0) * 1.5) * 0.008;
        albedo = u_chassis_col * (1.0 - 0.18 * step(0.5, -N.y)) + vec3(grain);
        rough = (part > 0.5) ? 0.16 : rough;
        metallic = mix(0.78, 0.26, smoothstep(0.35, 0.45, rough));
    } else if (kid == -2) {
        // Stealth matte carbon PCB switch plate / braided TRRS cable jacket
        albedo = u_chassis_col * 0.28;
        metallic = 0.15;
        rough = 0.78;
        if (part < 0.5) {
            vec2 g = abs(fract(v_world_pos.xz * 2.0) - 0.5);
            float trace = smoothstep(0.475, 0.5, max(g.x, g.y));
            emissive += u_accent_sec * trace * 0.055 * fx;
        }
    } else if (kid == -3) {
        // Tasteful hardware status LED & front accent diffuser (calm enough never to compete with target key!)
        float breath = 0.86 + 0.14 * sin(u_time * (2.2 + u_wpm_energy * 3.5) + v_world_pos.x * 0.35);
        vec3 pipe;
        if (part > 1.5) {
            pipe = u_accent_ter * (0.58 + 0.14 * sin(u_time * 3.2));
        } else if (part > 0.5) {
            pipe = u_accent_pri * (0.46 + 0.16 * breath);
        } else {
            pipe = mix(u_accent_sec, u_accent_pri, u_wpm_energy) * (0.46 + 0.16 * breath);
        }
        frag_color = vec4(clamp(pipe, 0.0, 1.0), 1.0);
        return;
    } else if (kid == -4) {
        // Machined brushed aluminum/silver connectors (TRRS barrels, knobs, hex standoffs)
        albedo = vec3(0.76, 0.79, 0.84);
        metallic = 0.94;
        rough = 0.18;
    } else if (kid == -5) {
        // Warm copper/brass Phillips case screws (matching user's Totem photo!)
        albedo = vec3(0.72, 0.44, 0.18);
        metallic = 0.92;
        rough = 0.22;
    } else if (kid == -6) {
        // Glossy tinted OLED cover glass (Corne & Sofle inner display modules!)
        albedo = vec3(0.03, 0.04, 0.06);
        metallic = 0.45;
        rough = 0.08;
        float scan = smoothstep(0.42, 0.5, abs(fract(v_world_pos.z * 7.0) - 0.5));
        emissive += u_accent_sec * (0.14 + 0.14 * scan) * fx;
    } else if (kid >= 0 && kid < MAX_KEYS) {
        vec3 ktint = u_key_tint[kid].rgb;
        float kglow = u_key_glow[kid];
        ao = mix(0.48, 1.0, smoothstep(0.05, 0.30, v_world_pos.y));
        if (part > 2.5) {
            float ring_e = 0.12 + kglow * 1.35;
            vec3 collar = mix(ktint, u_accent_sec, 0.22) * ring_e;
            frag_color = vec4(clamp(collar, 0.0, 1.0), 1.0);
            return;
        } else if (part > 1.5) {
            albedo = ktint;
            metallic = 0.14;
            rough = 0.38;
            emissive += ktint * (kglow * 0.24 * fx);
        } else if (part > 0.5) {
            albedo = mix(ktint, vec3(0.85, 0.90, 0.98), u_key_tint[kid].w);
            metallic = 0.68;
            rough = 0.15;
            emissive += mix(ktint, u_accent_pri, 0.25) * (0.04 + kglow * 0.45) * fx;
        } else {
            albedo = ktint * 0.52;
            metallic = 0.22;
            rough = 0.54;
            emissive += ktint * (kglow * 0.18 * fx);
        }
    }

    // 4-Layer Hardware Foundry Mega Skin PBR System (`u_skin = 1..11`)
    // Separates CNC case (kid == -1), recessed PCB plate (-2), hardware metal/screws (-4/-5),
    // and sculpted keycaps (kid >= 0: top dish vs bevel chamfer vs skirt) so legends & target
    // highlights ALWAYS stay crystal clear.
    int sk = int(floor(u_skin + 0.5));
    if (sk > 0 && kid != -6) {
        vec3 wp = v_world_pos;
        vec3 R = reflect(-V, N);
        float rim_fres = pow(1.0 - NoV, 2.7);
        float softbox1 = pow(max(dot(R, normalize(vec3(-0.34, 0.88, 0.44))), 0.0), 28.0);
        float softbox2 = pow(max(dot(R, normalize(vec3(0.55, 0.62, -0.56))), 0.0), 18.0);

        if (kid == -2) {
            // Recessed switch plate / cable: ALWAYS deep matte negative space
            albedo = mix(vec3(0.032, 0.036, 0.044), u_accent_sec * 0.07, 0.25);
            metallic = 0.16;
            rough = 0.76;
            if (part < 0.5 && sk == 2) {
                vec2 cg = abs(fract(wp.xz * 1.6) - 0.5);
                float tr = smoothstep(0.47, 0.495, max(cg.x, cg.y));
                emissive += vec3(0.06, 0.86, 0.54) * tr * 0.22 * fx;
            }
        } else if (kid == -4 || kid == -5) {
            // Precision machined connectors, rotary knobs & case screws
            metallic = 0.96;
            rough = 0.16;
            if (sk == 1 || sk == 7 || sk == 9) albedo = vec3(0.84, 0.90, 0.96);
            else if (sk == 2)                  albedo = vec3(0.18, 0.72, 0.52);
            else if (sk == 3)                  albedo = vec3(0.86, 0.44, 0.76);
            else if (sk == 4 || sk == 11)      albedo = vec3(0.88, 0.70, 0.34);
            else if (sk == 5)                  albedo = vec3(0.32, 0.26, 0.25);
            else if (sk == 6 || sk == 10)      albedo = vec3(1.00, 0.82, 0.28);
            else if (sk == 8)                  albedo = vec3(0.95, 0.62, 0.32);
        } else if (kid == -1) {
            // CNC machined keyboard chassis
            if (sk == 1) {
                float brush = 0.96 + 0.04 * sin(wp.x * 58.0 + wp.z * 12.0);
                albedo = vec3(0.18, 0.28, 0.38) * brush;
                metallic = 0.76;
                rough = 0.22;
                emissive += vec3(0.30, 0.78, 1.0) * rim_fres * 0.20;
            } else if (sk == 2) {
                albedo = vec3(0.058, 0.088, 0.076);
                metallic = 0.64;
                rough = 0.26;
                emissive += vec3(0.06, 0.86, 0.54) * rim_fres * 0.22;
            } else if (sk == 3) {
                float horiz = smoothstep(-0.25, 0.42, R.y);
                vec3 refl = mix(vec3(0.68, 0.16, 0.44), vec3(0.12, 0.68, 0.84), horiz);
                albedo = mix(vec3(0.10, 0.08, 0.16), refl, 0.42);
                metallic = 0.94;
                rough = 0.11;
                emissive += refl * (rim_fres * 0.26 + softbox1 * 0.22);
            } else if (sk == 4) {
                // Fine low-contrast Swedish Damasteel billet (14% tonal delta, champagne rim)
                float fold = sin(wp.x * 14.0 + wp.z * 11.0 + sin(wp.z * 6.5 - wp.x * 4.5) * 1.8);
                float grain = smoothstep(-0.35, 0.55, fold);
                albedo = mix(vec3(0.095, 0.112, 0.172), vec3(0.215, 0.238, 0.318), grain);
                metallic = 0.90;
                rough = mix(0.27, 0.15, grain);
                emissive += vec3(0.84, 0.66, 0.32) * (rim_fres * 0.20 + softbox1 * 0.12);
            } else if (sk == 5) {
                float n1 = sin(wp.x * 2.8 + sin(wp.z * 2.4 + wp.y * 2.0) * 1.5);
                float n2 = cos(wp.z * 3.2 - sin(wp.x * 2.6 - wp.y * 1.8) * 1.4);
                float crack = 1.0 - smoothstep(0.0, 0.085, abs(n1 + n2 * 0.72));
                float pulse_m = 0.76 + 0.24 * sin(u_time * 2.0 + wp.x * 1.0);
                albedo = vec3(0.072, 0.064, 0.068);
                metallic = 0.36;
                rough = 0.42;
                emissive += mix(vec3(1.05, 0.24, 0.05), vec3(1.25, 0.62, 0.12), crack)
                    * (crack * 0.68 * pulse_m + rim_fres * 0.22);
            } else if (sk == 6) {
                // Solid CNC-brushed 24K Sovereign Gold chassis (pairs with obsidian keycaps!)
                float brush = 0.94 + 0.06 * sin(wp.x * 58.0 + wp.z * 14.0);
                albedo = vec3(0.88, 0.67, 0.20) * brush;
                metallic = 0.96;
                rough = 0.16;
                emissive += vec3(1.0, 0.78, 0.26) * (rim_fres * 0.18 + softbox1 * 0.18);
            } else if (sk == 7) {
                float phase = NoV * 1.35 + dot(wp, vec3(0.06, 0.09, 0.06)) - u_time * 0.16;
                vec3 irid = 0.52 + 0.48 * cos(6.28318 * (phase + vec3(0.0, 0.33, 0.67)));
                albedo = mix(vec3(0.15, 0.15, 0.21), irid * 0.55, 0.22 + rim_fres * 0.48);
                metallic = 0.95;
                rough = 0.10;
                emissive += irid * (rim_fres * 0.38 + softbox1 * 0.28);
            } else if (sk == 8) {
                float doppler = smoothstep(-0.65, 0.65, N.x + 0.18 * sin(u_time * 0.9));
                vec3 photon = mix(vec3(1.12, 0.62, 0.24), vec3(0.32, 0.80, 0.84), doppler);
                albedo = vec3(0.028, 0.032, 0.042);
                metallic = 0.86;
                rough = 0.13;
                emissive += photon * pow(1.0 - NoV, 2.3) * 0.80;
            } else if (sk == 9) {
                // Smoked optical crystal polycarbonate CNC housing
                float glass_fres = pow(1.0 - NoV, 2.3);
                albedo = vec3(0.13, 0.21, 0.29);
                metallic = 0.14;
                rough = 0.06;
                vec3 prism = vec3(0.86, 0.94, 1.0) + vec3(0.14, 0.02, -0.10) * sin(NoV * 7.0 + wp.x * 0.7);
                emissive += prism * (glass_fres * 0.50 + softbox1 * 0.64 + softbox2 * 0.26);
            } else if (sk == 10) {
                // Brushed 950 Imperial Platinum chassis
                float brush = 0.96 + 0.04 * sin(wp.x * 68.0 + wp.z * 20.0);
                albedo = vec3(0.76, 0.80, 0.86) * brush;
                metallic = 0.97;
                rough = 0.13;
                emissive += mix(vec3(0.92, 0.95, 1.0), vec3(1.0, 0.84, 0.28), rim_fres) * (rim_fres * 0.24 + softbox1 * 0.20);
            } else if (sk == 11) {
                // Forged midnight sapphire titanium + delicate aventurine gold glints
                vec3 cell = floor(wp * 5.0);
                float h = fract(sin(dot(cell, vec3(127.1, 311.7, 74.7))) * 43758.5453);
                float glint = step(0.952, h) * pow(max(0.0, sin(u_time * 1.8 + h * 40.0 + NoV * 6.0)), 6.0);
                albedo = vec3(0.082, 0.118, 0.228);
                metallic = 0.88;
                rough = 0.16;
                emissive += vec3(0.36, 0.64, 1.0) * rim_fres * 0.24 + vec3(1.10, 0.82, 0.26) * (glint * 0.92 + softbox1 * 0.14);
            }
        } else if (kid >= 0 && kid < MAX_KEYS) {
            // Sculpted mechanical keycaps: preserve target/pressed key cues so WPM speed stays 100% sharp!
            float kglow = u_key_glow[kid];
            vec3 ktint = u_key_tint[kid].rgb;
            float key_sat = max(ktint.r, max(ktint.g, ktint.b)) - min(ktint.r, min(ktint.g, ktint.b));
            float active_preserve = clamp(max(kglow * 1.25, smoothstep(0.24, 0.58, key_sat) * 0.85), 0.0, 0.90);
            bool is_top = (part > 1.5);
            bool is_bevel = (part > 0.5 && part <= 1.5);

            vec3 cap_col = albedo;
            float cap_metal = metallic;
            float cap_rough = rough;
            vec3 cap_em = vec3(0.0);

            if (sk == 1) {
                cap_col = is_top ? vec3(0.14, 0.23, 0.32) : (is_bevel ? vec3(0.42, 0.74, 0.92) : vec3(0.09, 0.15, 0.22));
                cap_metal = is_bevel ? 0.68 : 0.24;
                cap_rough = is_bevel ? 0.12 : 0.20;
                cap_em = vec3(0.34, 0.82, 1.0) * (rim_fres * 0.28 + (is_bevel ? 0.10 : 0.0) + softbox1 * 0.20);
            } else if (sk == 2) {
                cap_col = is_top ? vec3(0.065, 0.095, 0.082) : (is_bevel ? vec3(0.14, 0.56, 0.38) : vec3(0.040, 0.060, 0.052));
                cap_metal = is_bevel ? 0.72 : 0.18;
                cap_rough = is_bevel ? 0.16 : 0.36;
                cap_em = vec3(0.08, 0.92, 0.56) * (rim_fres * 0.24 + (is_bevel ? 0.18 : 0.0));
            } else if (sk == 3) {
                float horiz = smoothstep(-0.30, 0.45, R.y);
                vec3 chr = mix(vec3(0.88, 0.22, 0.52), vec3(0.14, 0.84, 0.94), horiz);
                cap_col = is_top ? mix(vec3(0.11, 0.09, 0.18), chr, 0.24) : (is_bevel ? chr : vec3(0.07, 0.06, 0.12));
                cap_metal = is_bevel ? 0.94 : 0.76;
                cap_rough = is_bevel ? 0.09 : 0.14;
                cap_em = chr * (rim_fres * 0.26 + softbox1 * 0.24);
            } else if (sk == 4) {
                // Royal Damascus keycaps: satin blued-slate PBT top + brushed champagne-gold chamfer bevel!
                cap_col = is_top ? vec3(0.095, 0.112, 0.178) : (is_bevel ? vec3(0.82, 0.64, 0.32) : vec3(0.060, 0.072, 0.116));
                cap_metal = is_bevel ? 0.92 : 0.32;
                cap_rough = is_bevel ? 0.15 : 0.34;
                cap_em = vec3(0.84, 0.66, 0.32) * (rim_fres * 0.18 + (is_bevel ? 0.08 : 0.0));
            } else if (sk == 5) {
                cap_col = is_top ? vec3(0.082, 0.072, 0.076) : (is_bevel ? vec3(0.42, 0.14, 0.08) : vec3(0.052, 0.046, 0.048));
                cap_metal = is_bevel ? 0.52 : 0.16;
                cap_rough = is_bevel ? 0.22 : 0.42;
                float emb = 0.78 + 0.22 * sin(u_time * 2.2 + wp.x * 0.8);
                cap_em = vec3(1.10, 0.30, 0.06) * ((is_bevel ? 0.22 : 0.0) + rim_fres * 0.24) * emb;
            } else if (sk == 6) {
                // Keycult No.2 look: deep satin obsidian keycap top + mirror 24K bullion gold bevels!
                cap_col = is_top ? vec3(0.088, 0.080, 0.066) : (is_bevel ? vec3(0.96, 0.75, 0.22) : vec3(0.056, 0.050, 0.040));
                cap_metal = is_bevel ? 0.96 : 0.20;
                cap_rough = is_bevel ? 0.12 : 0.36;
                cap_em = vec3(1.0, 0.80, 0.26) * ((is_bevel ? 0.14 : 0.0) + rim_fres * 0.18 + softbox1 * 0.20);
            } else if (sk == 7) {
                float phase = NoV * 1.45 + dot(wp, vec3(0.08, 0.10, 0.08)) - u_time * 0.18;
                vec3 irid = 0.54 + 0.46 * cos(6.28318 * (phase + vec3(0.0, 0.33, 0.67)));
                cap_col = is_top ? mix(vec3(0.14, 0.14, 0.20), irid, 0.22) : (is_bevel ? mix(vec3(0.75), irid, 0.65) : vec3(0.09, 0.09, 0.14));
                cap_metal = is_bevel ? 0.94 : 0.68;
                cap_rough = is_bevel ? 0.08 : 0.14;
                cap_em = irid * (rim_fres * 0.34 + softbox1 * 0.32);
            } else if (sk == 8) {
                float doppler = smoothstep(-0.65, 0.65, N.x + 0.18 * sin(u_time * 0.9));
                vec3 photon = mix(vec3(1.14, 0.64, 0.24), vec3(0.32, 0.82, 0.86), doppler);
                cap_col = is_top ? vec3(0.042, 0.046, 0.058) : (is_bevel ? vec3(0.09, 0.09, 0.12) : vec3(0.028, 0.030, 0.040));
                cap_metal = is_bevel ? 0.88 : 0.42;
                cap_rough = is_bevel ? 0.10 : 0.18;
                cap_em = photon * (pow(1.0 - NoV, 2.3) * 0.64 + (is_bevel ? 0.18 : 0.0));
            } else if (sk == 9) {
                // True translucent optical crystal glass keycaps!
                float glass_fres = pow(1.0 - NoV, 2.2);
                vec3 refr = refract(-V, N, 0.68);
                float disp = dot(refr, vec3(0.7, 0.5, 0.5)) * 4.2 + dot(wp, vec3(0.3, 0.2, 0.3));
                vec3 prism = vec3(
                    0.76 + 0.24 * sin(disp + 0.30 + u_time * 0.45),
                    0.86 + 0.14 * sin(disp + 0.00 + u_time * 0.45),
                    0.94 + 0.06 * sin(disp - 0.30 + u_time * 0.45)
                );
                cap_col = is_top ? vec3(0.11, 0.18, 0.25) : (is_bevel ? vec3(0.54, 0.78, 0.92) : vec3(0.08, 0.13, 0.19));
                cap_metal = 0.12;
                cap_rough = 0.05;
                cap_em = prism * (glass_fres * 0.62 + (is_bevel ? 0.24 : 0.0) + softbox1 * 0.78 + softbox2 * 0.30);
            } else if (sk == 10) {
                // Genesis Patron (1/1): dark pearl-platinum top + mirror 24K gold bevel + platinum skirt
                cap_col = is_top ? vec3(0.14, 0.15, 0.18) : (is_bevel ? vec3(0.98, 0.82, 0.28) : vec3(0.52, 0.56, 0.64));
                cap_metal = is_bevel ? 0.97 : 0.56;
                cap_rough = is_bevel ? 0.10 : 0.22;
                cap_em = mix(vec3(0.92, 0.95, 1.0), vec3(1.0, 0.84, 0.26), is_bevel ? 0.8 : 0.35)
                    * (rim_fres * 0.28 + softbox1 * 0.26);
            } else if (sk == 11) {
                // Eternal Founder: deep astral sapphire keycap top + aventurine gold bevel rim
                cap_col = is_top ? vec3(0.075, 0.112, 0.220) : (is_bevel ? vec3(0.86, 0.68, 0.28) : vec3(0.048, 0.072, 0.148));
                cap_metal = is_bevel ? 0.90 : 0.36;
                cap_rough = is_bevel ? 0.14 : 0.26;
                cap_em = vec3(0.38, 0.68, 1.0) * rim_fres * 0.28 + vec3(1.08, 0.82, 0.28) * ((is_bevel ? 0.14 : 0.0) + softbox1 * 0.18);
            }

            albedo = mix(cap_col, albedo, active_preserve);
            metallic = mix(cap_metal, metallic, active_preserve * 0.7);
            rough = mix(cap_rough, rough, active_preserve * 0.6);
            emissive += cap_em * (1.0 - active_preserve * 0.45);
        }
    }

    vec3 L_key = normalize(vec3(-0.38, 0.90, 0.48));
    vec3 L_rim = normalize(vec3(0.55, 0.42, -0.82));
    vec3 C_key = (u_is_light > 0.5) ? vec3(1.0, 0.99, 0.97) : vec3(0.92, 0.95, 1.00);
    vec3 C_rim = mix(u_accent_sec, vec3(0.85, 0.92, 1.0), 0.45) * (0.48 + 0.30 * fx);

    float diff_key = max(dot(N, L_key), 0.0);
    float diff_rim = max(dot(N, L_rim), 0.0);

    vec3 F0 = mix(vec3(0.04), albedo, metallic);
    vec3 F = F0 + (1.0 - F0) * pow(1.0 - NoV, 5.0);

    float D_key = ggx_spec(N, V, L_key, rough);
    float D_rim = ggx_spec(N, V, L_rim, max(rough, 0.22));
    vec3 spec_key = C_key * F * (D_key * 0.26 * diff_key);
    vec3 spec_rim = C_rim * F * (D_rim * 0.22 * diff_rim) * (1.0 - u_is_light * 0.65);

    vec3 env_rim = mix(vec3(0.32, 0.44, 0.62), u_accent_sec, 0.35 * fx) * F * (0.28 * (1.0 - u_is_light * 0.75));

    vec3 dyn_contrib = vec3(0.0);
    if (u_dyn_light_pos.w > 0.01) {
        vec3 to_l = u_dyn_light_pos.xyz - v_world_pos;
        float dist2 = dot(to_l, to_l);
        vec3 L_dyn = to_l * inversesqrt(max(dist2, 0.0001));
        float atten = u_dyn_light_pos.w / (1.0 + 1.15 * dist2);
        float d_dyn = max(dot(N, L_dyn), 0.0);
        float s_dyn = ggx_spec(N, V, L_dyn, max(rough, 0.20)) * 0.22;
        dyn_contrib = u_dyn_light_col * (albedo * d_dyn * 1.25 + vec3(s_dyn)) * atten;
    }

    if (u_shockwave.w > 0.01 && fx > 0.05) {
        float d_wave = abs(length(v_world_pos.xz - u_shockwave.xy) - u_shockwave.z);
        float ring = smoothstep(0.55, 0.0, d_wave) * u_shockwave.w * fx;
        emissive += mix(u_accent_sec, u_accent_pri, 0.45) * ring * 0.55;
    }

    vec3 ambient = albedo * ao * ((u_is_light > 0.5) ? 0.56 : 0.24);
    vec3 col = ambient
        + albedo * ao * (1.0 - metallic * 0.55) * (C_key * diff_key * 0.88 + C_rim * diff_rim * 0.34)
        + spec_key
        + spec_rim
        + env_rim * ao
        + dyn_contrib
        + emissive;

    col = (col * (2.51 * col + 0.03)) / (col * (2.43 * col + 0.59) + 0.14);
    frag_color = vec4(clamp(col, 0.0, 1.0), 1.0);
}
"#;

impl CyberMesh3DRenderer {
    pub fn new(gl: &glow::Context, geom: &DeckGeometry) -> Result<Self, String> {
        let header = if cfg!(target_arch = "wasm32") || gl.version().is_embedded {
            "#version 300 es\nprecision highp float;\n"
        } else {
            "#version 330 core\n"
        };
        let header = format!("{header}#define MAX_KEYS {MAX_KEYS}\n");
        let vert_src = format!("{header}{MESH_VERT_BODY}");
        let frag_src = format!("{header}{MESH_FRAG_BODY}");
        let vertices = build_deck_mesh(geom);

        unsafe {
            let program = gl.create_program().map_err(|e| format!("mesh create_program: {e}"))?;
            let vs = compile_mesh_shader(gl, glow::VERTEX_SHADER, &vert_src)?;
            let fs = compile_mesh_shader(gl, glow::FRAGMENT_SHADER, &frag_src)?;
            gl.attach_shader(program, vs);
            gl.attach_shader(program, fs);
            gl.link_program(program);
            if !gl.get_program_link_status(program) {
                let log = gl.get_program_info_log(program);
                gl.delete_shader(vs);
                gl.delete_shader(fs);
                gl.delete_program(program);
                return Err(format!("mesh shader link error: {log}"));
            }
            gl.detach_shader(program, vs);
            gl.detach_shader(program, fs);
            gl.delete_shader(vs);
            gl.delete_shader(fs);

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

            gl.bind_vertex_array(None);
            gl.bind_buffer(glow::ARRAY_BUFFER, None);

            Ok(Self {
                u_mvp: gl.get_uniform_location(program, "u_mvp"),
                u_eye_pos: gl.get_uniform_location(program, "u_eye_pos"),
                u_time: gl.get_uniform_location(program, "u_time"),
                u_wpm_energy: gl.get_uniform_location(program, "u_wpm_energy"),
                u_fx_intensity: gl.get_uniform_location(program, "u_fx_intensity"),
                u_is_light: gl.get_uniform_location(program, "u_is_light"),
                u_chassis_col: gl.get_uniform_location(program, "u_chassis_col"),
                u_accent_pri: gl.get_uniform_location(program, "u_accent_pri"),
                u_accent_sec: gl.get_uniform_location(program, "u_accent_sec"),
                u_accent_ter: gl.get_uniform_location(program, "u_accent_ter"),
                u_dyn_light_pos: gl.get_uniform_location(program, "u_dyn_light_pos"),
                u_dyn_light_col: gl.get_uniform_location(program, "u_dyn_light_col"),
                u_shockwave: gl.get_uniform_location(program, "u_shockwave"),
                u_key_depth: gl.get_uniform_location(program, "u_key_depth"),
                u_key_glow: gl.get_uniform_location(program, "u_key_glow"),
                u_key_tint: gl.get_uniform_location(program, "u_key_tint"),
                u_skin: gl.get_uniform_location(program, "u_skin"),
                program,
                vao,
                vbo,
                vertex_count: vertices.len() as i32,
                current_model: geom.model,
            })
        }
    }

    pub fn ensure_model(&mut self, gl: &glow::Context, geom: &DeckGeometry) {
        if self.current_model == geom.model {
            return;
        }
        let vertices = build_deck_mesh(geom);
        unsafe {
            gl.bind_buffer(glow::ARRAY_BUFFER, Some(self.vbo));
            upload_verts(gl, &vertices);
            gl.bind_buffer(glow::ARRAY_BUFFER, None);
        }
        self.vertex_count = vertices.len() as i32;
        self.current_model = geom.model;
    }

    pub fn paint(&mut self, gl: &glow::Context, geom: &DeckGeometry, u: &DeckMeshUniforms) {
        self.ensure_model(gl, geom);
        unsafe {
            gl.enable(glow::DEPTH_TEST);
            gl.depth_func(glow::LESS);
            gl.depth_mask(true);
            gl.clear_depth_f32(1.0);
            gl.clear(glow::DEPTH_BUFFER_BIT);
            gl.enable(glow::CULL_FACE);
            gl.cull_face(glow::BACK);
            gl.disable(glow::BLEND);

            gl.use_program(Some(self.program));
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
            if let Some(loc) = &self.u_chassis_col {
                gl.uniform_3_f32_slice(Some(loc), &u.chassis_col);
            }
            let active_skin = ACTIVE_MEGA_SKIN.load(Ordering::Relaxed);
            let (acc_pri, acc_sec) = skin_accents(active_skin).unwrap_or((u.accent_pri, u.accent_sec));
            if let Some(loc) = &self.u_accent_pri {
                gl.uniform_3_f32_slice(Some(loc), &acc_pri);
            }
            if let Some(loc) = &self.u_accent_sec {
                gl.uniform_3_f32_slice(Some(loc), &acc_sec);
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
            if let Some(loc) = &self.u_key_glow {
                gl.uniform_1_f32_slice(Some(loc), &u.key_glow);
            }
            if let Some(loc) = &self.u_key_tint {
                gl.uniform_4_f32_slice(Some(loc), u.key_tint.as_flattened());
            }
            if let Some(loc) = &self.u_skin {
                gl.uniform_1_f32(Some(loc), active_skin as f32);
            }

            gl.bind_vertex_array(Some(self.vao));
            gl.draw_arrays(glow::TRIANGLES, 0, self.vertex_count);
            gl.bind_vertex_array(None);
            gl.use_program(None);

            gl.disable(glow::DEPTH_TEST);
            gl.disable(glow::CULL_FACE);
            gl.enable(glow::BLEND);
        }
    }

    pub fn destroy(&self, gl: &glow::Context) {
        unsafe {
            gl.delete_program(self.program);
            gl.delete_buffer(self.vbo);
            gl.delete_vertex_array(self.vao);
        }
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
    timing: Arc<KbRenderTiming>,
    frame_start: Instant,
    had_key_event: bool,
) {
    let renderer_ref = Arc::clone(renderer);
    let callback = egui_glow::CallbackFn::new(move |info, painter| {
        // egui clamps the GL viewport to the screen. Keep the full projection for
        // partially scrolled decks so the mesh stays aligned with its 2D legends.
        let px = |v: f32| (v * info.pixels_per_point).round() as i32;
        let r = info.viewport;
        unsafe {
            painter.gl().viewport(
                px(r.left()),
                info.screen_size_px[1] as i32 - px(r.bottom()),
                px(r.right()) - px(r.left()),
                px(r.bottom()) - px(r.top()),
            );
        }
        if let Ok(mut guard) = renderer_ref.lock() {
            if let Some(ref mut mesh) = *guard {
                let gl_t0 = Instant::now();
                mesh.paint(painter.gl(), &geom, &uniforms);
                let gl_us = gl_t0.elapsed().as_micros() as u64;
                let total_us = frame_start.elapsed().as_micros() as u64;
                timing.last_gl_draw_us.store(gl_us, Ordering::Relaxed);
                timing.last_frame_to_kb_us.store(total_us, Ordering::Relaxed);
                if had_key_event {
                    timing.last_key_to_kb_us.store(total_us, Ordering::Relaxed);
                }
            }
        }
    });
    painter.add(egui::PaintCallback {
        rect,
        callback: Arc::new(callback),
    });
}

// -----------------------------------------------------------------------------
// Procedural hardware geometry
// -----------------------------------------------------------------------------

fn build_deck_mesh(geom: &DeckGeometry) -> Vec<MeshVertex> {
    let mut verts = Vec::with_capacity(30_000);

    // 1. Custom Physical Enclosure per Deck Model
    match geom.model {
        DeckModelId::MacBookPro => {
            push_chamfered_prism(&mut verts, -8.54, 8.54, -0.27, -0.025, -3.35, 3.35, 0.18, 0.04,
                [-1.0, 0.0, 0.62], [-1.0, 1.0, 0.45]);
            push_box(&mut verts, -7.56, 7.56, -0.035, 0.0, -3.06, 3.06, [-2.0, 0.0, 0.7]);
            for x in [-8.04, 8.04] {
                for i in 0..45 {
                    let z = -2.64 + i as f32 * 0.12;
                    push_box(&mut verts, x-0.25, x+0.25, -0.03, -0.02, z, z+0.035, [-2.0, 0.0, 0.4]);
                }
            }
        }
        DeckModelId::HyperXOriginsCore => {
            push_chamfered_prism(&mut verts, -9.34, 9.34, -0.56, -0.04, -3.72, 3.22, 0.16, 0.08,
                [-1.0, 0.0, 0.36], [-1.0, 1.0, 0.2]);
            push_box(&mut verts, -9.2, 9.2, -0.06, 0.01, -3.58, 3.08, [-2.0, 0.0, 0.8]);
        }
        DeckModelId::KeychronK2 | DeckModelId::KeychronK6 |
        DeckModelId::KeychronK8 | DeckModelId::KeychronK10 => {
            // Aluminum frame, recessed switch plate and left-side USB-C port.
            let (w, d) = keychron_dimensions(geom.model);
            push_chamfered_prism(&mut verts, -w-0.23, w+0.23, -0.64, -0.04, -d-0.23, d+0.23, 0.13, 0.08,
                [-1.0, 0.0, 0.42], [-1.0, 1.0, 0.21]);
            push_box(&mut verts, -w-0.02, w+0.02, -0.05, 0.01, -d-0.02, d+0.02, [-2.0, 0.0, 0.8]);
            for x in [-w-0.12, w+0.12] {
                push_box(&mut verts, x-0.10, x+0.10, -0.43, 0.18, -d-0.13, d+0.13, [-1.0, 1.0, 0.24]);
            }
            for z in [-d-0.12, d+0.12] {
                push_box(&mut verts, -w-0.03, w+0.03, -0.15, 0.16, z-0.10, z+0.10, [-1.0, 0.0, 0.32]);
            }
            push_box(&mut verts, -w-0.25, -w-0.22, -0.31, -0.12, -d+0.33, -d+0.79, [-2.0, 0.0, 0.8]);
        }
        DeckModelId::Slab60 => build_slab60_chassis(&mut verts),
        DeckModelId::TotemSplit38 => build_totem_split_chassis(&mut verts),
        DeckModelId::Corne42 => build_corne42_chassis(&mut verts),
        DeckModelId::Sweep34 => build_sweep34_chassis(&mut verts),
        DeckModelId::Ortho48 => build_ortho48_chassis(&mut verts),
        DeckModelId::Sofle58 => build_sofle58_chassis(&mut verts),
        DeckModelId::AliceErgo => build_alice_chassis(&mut verts),
        DeckModelId::Dactyl2077 => build_dactyl_chassis(&mut verts),
    }

    // 2. Sculpted Articulated 3D Mechanical Keycaps transformed into each deck's 3D pose!
    for opt in &geom.keys {
        if let Some(pose) = opt {
            push_keycap_with_pose(&mut verts, pose);
        }
    }

    verts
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

/// Low-Profile Split Column-Staggered Ergonomic Hardware Enclosure (directly inspired by user's photo!):
/// Two angled stealth matte-black halves, splayed pinky wings, curved thumb wings,
/// dual crimson corner status LEDs, brushed silver TRRS jacks, arched braided interconnect cable,
/// and left-flank USB-C connector!
fn build_totem_split_chassis(verts: &mut Vec<MeshVertex>) {
    let half_gap_x = 4.35f32;
    let splay = 0.19f32;

    for side in [-1.0f32, 1.0f32] {
        let yaw = -side * splay;
        let to_world = |lx: f32, ly: f32, lz: f32| -> [f32; 3] {
            let c = (side * splay).cos();
            let s = (side * splay).sin();
            [side * half_gap_x + (lx * c - lz * s), ly, (lx * s + lz * c) - 0.20]
        };

        // Main low-profile textured charcoal stepped split case (matches user's Totem photo!)
        push_transformed_box(
            verts,
            -2.88, 2.75, -0.26, 0.02, -1.85, 2.02,
            to_world(0.0, 0.0, 0.0), [0.0, yaw, 0.0],
            [-1.0, 0.0, 0.44],
        );
        // Sculpted curved thumb-cluster extension plate (seats all 3 curved thumb keys cleanly)
        let thumb_x0 = if side < 0.0 { 0.02 } else { -3.38 };
        let thumb_x1 = if side < 0.0 { 3.38 } else { -0.02 };
        push_transformed_box(
            verts,
            thumb_x0, thumb_x1, -0.26, 0.02, 1.70, 3.48,
            to_world(0.0, 0.0, 0.0), [0.0, yaw, 0.0],
            [-1.0, 0.0, 0.44],
        );
        // Outer splayed pinky wing housing tucked beside A/Z
        let wing_x = side * 3.16;
        push_transformed_box(
            verts,
            -0.62, 0.62, -0.26, 0.02, -0.62, 0.62,
            to_world(wing_x, 0.0, 1.48), [0.0, yaw - side * 0.18, 0.0],
            [-1.0, 0.0, 0.44],
        );
        // Warm copper/brass top Phillips screws (visible on top rim of user's real Totem!)
        for sx in [-1.05f32, 2.02] {
            let screw_x = if side < 0.0 { sx } else { -sx };
            push_transformed_box(
                verts,
                -0.13, 0.13, 0.01, 0.07, -0.13, 0.13,
                to_world(screw_x, 0.0, -1.62), [0.0, yaw, 0.0],
                [-5.0, 0.0, 0.22],
            );
        }
        // Iconic glowing crimson hardware LED pip in outer top corner
        push_transformed_box(
            verts,
            -0.13, 0.13, 0.01, 0.06, -0.13, 0.13,
            to_world(side * 2.48, 0.0, -1.42), [0.0, yaw, 0.0],
            [-3.0, 2.0, 0.1],
        );
        // Subtle front accent strip
        push_transformed_box(
            verts,
            -2.55, 2.55, -0.18, -0.11, 2.01, 2.06,
            to_world(0.0, 0.0, 0.0), [0.0, yaw, 0.0],
            [-3.0, 0.0, 0.1],
        );
        // Brushed silver TRRS jack plug protruding from top inner edge
        let jack_x = -side * 1.92;
        push_transformed_box(
            verts,
            -0.13, 0.13, -0.18, -0.02, -0.78, 0.0,
            to_world(jack_x, 0.0, -1.85), [0.0, yaw, 0.0],
            [-4.0, 0.0, 0.18],
        );
    }

    // Left-flank USB-C plug housing
    let left_usb_pos = {
        let c = (-splay).cos();
        let s = (-splay).sin();
        [-half_gap_x + (-2.88 * c - (-1.05) * s), -0.12, (-2.88 * s + (-1.05) * c) - 0.20]
    };
    push_transformed_box(
        verts,
        -0.95, 0.0, -0.13, 0.13, -0.19, 0.19,
        left_usb_pos, [0.0, splay, 0.0],
        [-2.0, 1.0, 0.55],
    );

    // 3D Curved Braided TRRS Interconnect Cable arching naturally between split halves
    let p_start = {
        let c = (-splay).cos();
        let s = (-splay).sin();
        [-half_gap_x + (1.92 * c - (-2.62) * s), -0.10, (1.92 * s + (-2.62) * c) - 0.20]
    };
    let p_end = {
        let c = splay.cos();
        let s = splay.sin();
        [half_gap_x + (-1.92 * c - (-2.62) * s), -0.10, (-1.92 * s + (-2.62) * c) - 0.20]
    };
    let segs = 14usize;
    let mut prev = p_start;
    for i in 1..=segs {
        let t = (i as f32) / (segs as f32);
        let x = p_start[0] + (p_end[0] - p_start[0]) * t;
        let z = p_start[2] - (t * std::f32::consts::PI).sin() * 1.45;
        let y = -0.10 + (t * std::f32::consts::PI).sin() * 0.08;
        let cur = [x, y, z];
        push_cable_segment(verts, prev, cur, 0.075, [-2.0, 1.0, 0.72]);
        prev = cur;
    }
}

fn build_corne42_chassis(verts: &mut Vec<MeshVertex>) {
    let gap = 4.65f32;
    let splay = 0.12f32;
    for side in [-1.0f32, 1.0f32] {
        let yaw = -side * splay;
        let to_world = |lx: f32, ly: f32, lz: f32| -> [f32; 3] {
            let c = (side * splay).cos();
            let s = (side * splay).sin();
            [side * gap + (lx * c - lz * s), ly, (lx * s + lz * c) - 0.15]
        };
        // Main 6-col Corne plate + inner OLED microcontroller deck
        let (x0, x1) = if side < 0.0 { (-3.45, 3.95) } else { (-3.95, 3.45) };
        push_transformed_box(
            verts, x0, x1, -0.32, 0.02, -1.78, 2.02,
            to_world(0.0, 0.0, 0.0), [0.0, yaw, 0.0],
            [-1.0, 0.0, 0.34],
        );
        // Thumb deck wing
        let tx0 = if side < 0.0 { 0.45 } else { -3.95 };
        let tx1 = if side < 0.0 { 3.95 } else { -0.45 };
        push_transformed_box(
            verts, tx0, tx1, -0.32, 0.02, 1.65, 3.30,
            to_world(0.0, 0.0, 0.0), [0.0, yaw, 0.0],
            [-1.0, 0.0, 0.34],
        );
        // Glossy tinted OLED screen glass on inner edge of each Corne half!
        let oled_x = -side * 3.42;
        push_transformed_box(
            verts, -0.42, 0.42, 0.02, 0.16, -1.25, 0.55,
            to_world(oled_x, 0.0, 0.0), [0.0, yaw, 0.0],
            [-6.0, 0.0, 0.08],
        );
        // Underglow diffuser strip
        push_transformed_box(
            verts, -3.2, 3.2, -0.26, -0.18, 2.01, 2.08,
            to_world(0.0, 0.0, 0.0), [0.0, yaw, 0.0],
            [-3.0, 0.0, 0.1],
        );
    }
    // Braided TRRS bridge
    let mut prev = [-1.40, -0.12, -1.85];
    for i in 1..=12 {
        let t = (i as f32) / 12.0;
        let cur = [-1.40 + 2.80 * t, -0.12, -1.85 - (t * std::f32::consts::PI).sin() * 1.15];
        push_cable_segment(verts, prev, cur, 0.072, [-2.0, 1.0, 0.72]);
        prev = cur;
    }
}

fn build_sweep34_chassis(verts: &mut Vec<MeshVertex>) {
    let gap = 3.95f32;
    let splay = 0.24f32;
    for side in [-1.0f32, 1.0f32] {
        let yaw = -side * splay;
        let to_world = |lx: f32, ly: f32, lz: f32| -> [f32; 3] {
            let c = (side * splay).cos();
            let s = (side * splay).sin();
            [side * gap + (lx * c - lz * s), ly, (lx * s + lz * c) - 0.15]
        };
        // Ultra-thin 3mm frameless Sweep PCB plate
        push_transformed_box(
            verts, -2.58, 2.58, -0.16, 0.02, -1.70, 2.15,
            to_world(0.0, 0.0, 0.0), [0.0, yaw, 0.0],
            [-1.0, 0.0, 0.36],
        );
        let tx0 = if side < 0.0 { 0.75 } else { -3.05 };
        let tx1 = if side < 0.0 { 3.05 } else { -0.75 };
        push_transformed_box(
            verts, tx0, tx1, -0.16, 0.02, 1.75, 3.05,
            to_world(0.0, 0.0, 0.0), [0.0, yaw, 0.0],
            [-1.0, 0.0, 0.36],
        );
        // Tiny amber wireless status LED
        push_transformed_box(
            verts, -0.10, 0.10, 0.01, 0.05, -0.10, 0.10,
            to_world(-side * 2.1, 0.0, -1.35), [0.0, yaw, 0.0],
            [-3.0, 1.0, 0.1],
        );
    }
}

fn build_sofle58_chassis(verts: &mut Vec<MeshVertex>) {
    let gap = 4.75f32;
    let splay = 0.11f32;
    for side in [-1.0f32, 1.0f32] {
        let yaw = -side * splay;
        let to_world = |lx: f32, ly: f32, lz: f32| -> [f32; 3] {
            let c = (side * splay).cos();
            let s = (side * splay).sin();
            [side * gap + (lx * c - lz * s), ly, (lx * s + lz * c) - 0.10]
        };
        let (x0, x1) = if side < 0.0 { (-3.35, 3.98) } else { (-3.98, 3.35) };
        push_transformed_box(
            verts, x0, x1, -0.36, 0.02, -2.35, 2.42,
            to_world(0.0, 0.0, 0.0), [0.0, yaw, 0.0],
            [-1.0, 0.0, 0.32],
        );
        let tx0 = if side < 0.0 { -0.25 } else { -4.05 };
        let tx1 = if side < 0.0 { 4.05 } else { 0.25 };
        push_transformed_box(
            verts, tx0, tx1, -0.36, 0.02, 2.10, 3.65,
            to_world(0.0, 0.0, 0.0), [0.0, yaw, 0.0],
            [-1.0, 0.0, 0.32],
        );
        // OLED cover glass on inner upper corner
        let oled_x = -side * 3.45;
        push_transformed_box(
            verts, -0.40, 0.40, 0.02, 0.18, -1.95, -0.15,
            to_world(oled_x, 0.0, 0.0), [0.0, yaw, 0.0],
            [-6.0, 0.0, 0.08],
        );
        // REAL 3D Machined Brushed-Silver Cylindrical Rotary Encoder Knob!
        let knob_base = to_world(-side * 3.48, 0.02, 1.25);
        let knob_top = [knob_base[0], knob_base[1] + 0.56, knob_base[2]];
        push_cable_segment(verts, knob_base, knob_top, 0.34, [-4.0, 0.0, 0.16]);
        push_transformed_box(
            verts, -0.26, 0.26, 0.54, 0.60, -0.26, 0.26,
            knob_base, [0.0, yaw, 0.0],
            [-4.0, 0.0, 0.16],
        );
        push_transformed_box(
            verts, -3.1, 3.1, -0.26, -0.18, 2.41, 2.48,
            to_world(0.0, 0.0, 0.0), [0.0, yaw, 0.0],
            [-3.0, 0.0, 0.1],
        );
    }
    let mut prev = [-1.40, -0.14, -2.35];
    for i in 1..=12 {
        let t = (i as f32) / 12.0;
        let cur = [-1.40 + 2.80 * t, -0.14, -2.35 - (t * std::f32::consts::PI).sin() * 1.1];
        push_cable_segment(verts, prev, cur, 0.075, [-2.0, 1.0, 0.72]);
        prev = cur;
    }
}

fn build_ortho48_chassis(verts: &mut Vec<MeshVertex>) {
    push_chamfered_prism(
        verts, -6.58, 6.58, -0.48, -0.02, -2.42, 2.42, 0.14, 0.10,
        [-1.0, 0.0, 0.30], [-1.0, 1.0, 0.16],
    );
    push_box(verts, -6.22, 6.22, -0.05, 0.01, -2.10, 2.10, [-2.0, 0.0, 0.85]);
    // 4 machined silver corner hex standoffs
    for (sx, sz) in [(-6.34, -2.18), (6.34, -2.18), (-6.34, 2.18), (6.34, 2.18)] {
        push_box(verts, sx - 0.12, sx + 0.12, -0.02, 0.10, sz - 0.12, sz + 0.12, [-4.0, 0.0, 0.18]);
    }
    push_box(verts, -6.10, 6.10, -0.28, -0.20, 2.41, 2.48, [-3.0, 1.0, 0.1]);
}

fn build_alice_chassis(verts: &mut Vec<MeshVertex>) {
    let angle = 0.19f32;
    for side in [-1.0f32, 1.0f32] {
        let yaw = -side * angle;
        push_transformed_box(
            verts,
            -4.15, 4.15, -0.50, 0.02, -2.85, 2.85,
            [side * 3.85, 0.0, 0.0], [0.0, yaw, 0.0],
            [-1.0, 0.0, 0.30],
        );
    }
    // Central angled bridge & glowing LED telemetry spine
    push_chamfered_prism(
        verts, -2.8, 2.8, -0.50, 0.02, -2.65, 2.95, 0.12, 0.08,
        [-1.0, 0.0, 0.30], [-1.0, 1.0, 0.16],
    );
    push_box(verts, -0.10, 0.10, 0.02, 0.08, -2.20, 1.45, [-3.0, 1.0, 0.1]);
    push_box(verts, -2.6, 2.6, -0.30, -0.22, 2.94, 3.01, [-3.0, 0.0, 0.1]);
}

fn build_dactyl_chassis(verts: &mut Vec<MeshVertex>) {
    let tent_roll = 0.28f32;
    let yaw_splay = 0.18f32;
    for side in [-1.0f32, 1.0f32] {
        // Sculpted tented dark titanium keywell base shell
        push_transformed_box(
            verts,
            -2.95, 2.95, -0.45, 0.05, -2.35, 2.35,
            [side * 3.85, 0.56, -0.25], [0.0, -side * yaw_splay, -side * tent_roll],
            [-1.0, 0.0, 0.32],
        );
        // Under-shell glowing neural conduit rail
        push_transformed_box(
            verts,
            -2.65, 2.65, -0.50, -0.42, 2.32, 2.40,
            [side * 3.85, 0.56, -0.25], [0.0, -side * yaw_splay, -side * tent_roll],
            [-3.0, 0.0, 0.1],
        );
        // Suspended thumb cluster pod housing
        push_transformed_box(
            verts,
            -1.25, 1.25, -0.32, 0.02, -0.75, 0.75,
            [side * 1.62, 0.22, 2.38], [-0.22, -side * 0.36, -side * 0.24],
            [-1.0, 0.0, 0.32],
        );
    }
    // Braided dark optical bridge cable linking left & right Dactyl shells
    let mut prev = [-1.45f32, 0.28, -2.15];
    for i in 1..=10 {
        let t = (i as f32) / 10.0;
        let cur = [
            -1.45 + 2.90 * t,
            0.28 - (t * std::f32::consts::PI).sin() * 0.12,
            -2.15 - (t * std::f32::consts::PI).sin() * 0.85,
        ];
        push_cable_segment(verts, prev, cur, 0.08, [-2.0, 1.0, 0.65]);
        prev = cur;
    }
}

fn push_keycap_with_pose(verts: &mut Vec<MeshVertex>, pose: &KeyTransform3D) {
    let kid = pose.key_index as f32;
    let hw = pose.width * 0.5;
    let hd = pose.depth * 0.5;

    // Diffuser collar seated right below keycap
    push_transformed_box(
        verts,
        -hw + 0.03, hw - 0.03, 0.01, 0.075, -hd + 0.03, hd - 0.03,
        pose.center, pose.rot_xyz,
        [kid, 3.0, 0.25],
    );

    let y_bot = 0.065;
    let y_mid = if pose.low_profile { pose.cap_height * 0.72 } else { pose.cap_height * 0.80 };
    let y_top = pose.cap_height;
    let y_dish = if pose.low_profile { pose.cap_height - 0.014 } else { pose.cap_height - 0.032 };
    let ins_mid = if pose.low_profile { 0.035 } else { 0.068 };
    let ins_top = if pose.low_profile { 0.070 } else { 0.118 };

    let xf = |p: [f32; 3]| pose.transform_point(p);

    let b = [
        xf([-hw, y_bot, -hd]),
        xf([hw, y_bot, -hd]),
        xf([hw, y_bot, hd]),
        xf([-hw, y_bot, hd]),
    ];
    let m = [
        xf([-hw + ins_mid, y_mid, -hd + ins_mid]),
        xf([hw - ins_mid, y_mid, -hd + ins_mid]),
        xf([hw - ins_mid, y_mid, hd - ins_mid]),
        xf([-hw + ins_mid, y_mid, hd - ins_mid]),
    ];
    let t = [
        xf([-hw + ins_top, y_top, -hd + ins_top]),
        xf([hw - ins_top, y_top, -hd + ins_top]),
        xf([hw - ins_top, y_top, hd - ins_top]),
        xf([-hw + ins_top, y_top, hd - ins_top]),
    ];
    let center = xf([0.0, y_dish, 0.0]);

    let meta_skirt = [kid, 0.0, 0.52];
    let meta_bevel = [kid, 1.0, 0.16];
    let meta_dish = [kid, 2.0, 0.36];

    // Skirt
    push_quad_flat(verts, b[1], b[0], m[0], m[1], meta_skirt);
    push_quad_flat(verts, b[2], b[1], m[1], m[2], meta_skirt);
    push_quad_flat(verts, b[3], b[2], m[2], m[3], meta_skirt);
    push_quad_flat(verts, b[0], b[3], m[3], m[0], meta_skirt);
    // 4-way chamfer bevels
    push_quad_flat(verts, m[1], m[0], t[0], t[1], meta_bevel);
    push_quad_flat(verts, m[2], m[1], t[1], t[2], meta_bevel);
    push_quad_flat(verts, m[3], m[2], t[2], t[3], meta_bevel);
    push_quad_flat(verts, m[0], m[3], t[3], t[0], meta_bevel);
    // Sculpted dish with transformed smooth normals
    let n_c = pose.transform_normal([0.0, 1.0, 0.0]);
    let n0 = pose.transform_normal([0.13, 0.98, 0.13]);
    let n1 = pose.transform_normal([-0.13, 0.98, 0.13]);
    let n2 = pose.transform_normal([-0.13, 0.98, -0.13]);
    let n3 = pose.transform_normal([0.13, 0.98, -0.13]);
    push_tri_smooth(verts, t[0], t[3], center, n0, n3, n_c, meta_dish);
    push_tri_smooth(verts, t[3], t[2], center, n3, n2, n_c, meta_dish);
    push_tri_smooth(verts, t[2], t[1], center, n2, n1, n_c, meta_dish);
    push_tri_smooth(verts, t[1], t[0], center, n1, n0, n_c, meta_dish);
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

fn push_cable_segment(
    verts: &mut Vec<MeshVertex>,
    a: [f32; 3],
    b: [f32; 3],
    radius: f32,
    meta: [f32; 3],
) {
    let dir = normalize3(sub3(b, a));
    let up = if dir[1].abs() < 0.9 { [0.0, 1.0, 0.0] } else { [1.0, 0.0, 0.0] };
    let right = normalize3(cross3(dir, up));
    let real_up = normalize3(cross3(right, dir));

    let sides = 6usize;
    let ring = |center: [f32; 3]| -> [[f32; 3]; 6] {
        let mut pts = [[0.0; 3]; 6];
        for i in 0..sides {
            let ang = (i as f32) / (sides as f32) * std::f32::consts::TAU;
            let ca = ang.cos() * radius;
            let sa = ang.sin() * radius;
            pts[i] = [
                center[0] + right[0] * ca + real_up[0] * sa,
                center[1] + right[1] * ca + real_up[1] * sa,
                center[2] + right[2] * ca + real_up[2] * sa,
            ];
        }
        pts
    };
    let ra = ring(a);
    let rb = ring(b);
    for i in 0..sides {
        let j = (i + 1) % sides;
        push_quad_flat(verts, ra[i], rb[i], rb[j], ra[j], meta);
    }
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
    verts.push(MeshVertex { pos: p0, normal: n, meta });
    verts.push(MeshVertex { pos: p1, normal: n, meta });
    verts.push(MeshVertex { pos: p2, normal: n, meta });
    verts.push(MeshVertex { pos: p0, normal: n, meta });
    verts.push(MeshVertex { pos: p2, normal: n, meta });
    verts.push(MeshVertex { pos: p3, normal: n, meta });
}

#[allow(clippy::too_many_arguments)]
fn push_tri_smooth(
    verts: &mut Vec<MeshVertex>,
    p0: [f32; 3],
    p1: [f32; 3],
    p2: [f32; 3],
    n0: [f32; 3],
    n1: [f32; 3],
    n2: [f32; 3],
    meta: [f32; 3],
) {
    verts.push(MeshVertex { pos: p0, normal: n0, meta });
    verts.push(MeshVertex { pos: p1, normal: n1, meta });
    verts.push(MeshVertex { pos: p2, normal: n2, meta });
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
    fn all_decks_build_valid_finite_3d_meshes() {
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
                for c in v.pos.iter().chain(v.normal.iter()).chain(v.meta.iter()) {
                    assert!(c.is_finite(), "{deck:?} contains non-finite vertex component");
                }
            }
        }
    }

    #[test]
    fn k2_fills_six_rows_without_overlaps() {
        let layout = KeyboardLayout::build(LayoutId::QwertyUs);
        let geom = DeckGeometry::build(DeckModelId::KeychronK2, &layout);
        let extended = geom.extended_layout.unwrap();
        let mut ends = [0.0; 6];
        for idx in geom.matrix_slots {
            assert!(idx < MAX_KEYS);
            let key = &extended.keys[idx];
            let x = &mut ends[key.y as usize];
            assert_eq!(key.x, *x, "{}", key.code);
            *x += key.width;
        }
        assert_eq!(ends, [16.0; 6]);
    }

    #[test]
    fn keychron_caps_fit_their_cases_without_overlaps() {
        let layout = KeyboardLayout::build(LayoutId::QwertyUs);
        for deck in [DeckModelId::KeychronK6, DeckModelId::KeychronK8, DeckModelId::KeychronK10] {
            let (w, d) = keychron_dimensions(deck);
            let geom = DeckGeometry::build(deck, &layout);
            let keys = &geom.extended_layout.as_ref().unwrap().keys;
            assert!(keys.len() <= MAX_KEYS);
            for (i, key) in keys.iter().enumerate() {
                assert!(key.x >= 0.0 && key.x + key.width <= 2.0 * w, "{deck:?} {}", key.code);
                assert!(key.y >= 0.0 && key.y + key.height <= 2.0 * d, "{deck:?} {}", key.code);
                for other in &keys[..i] {
                    assert_ne!(key.code, other.code);
                    assert!(
                        key.x + key.width <= other.x || other.x + other.width <= key.x ||
                        key.y + key.height <= other.y || other.y + other.height <= key.y,
                        "{deck:?} {} overlaps {}", key.code, other.code
                    );
                }
            }
            let key = |code: &str| keys.iter().find(|k| k.code == code).unwrap();
            if deck == DeckModelId::KeychronK6 {
                assert_eq!(key("Home").y, 1.0);
                assert_eq!(key("PageUp").y, 2.0);
                assert_eq!(key("PageDown").y, 3.0);
                assert_eq!(key("ShiftRight").width, 1.75);
            } else {
                assert_eq!(key("Home").x, 16.25);
                assert_eq!(key("Backlight").x, 17.25);
            }
            if deck == DeckModelId::KeychronK10 {
                assert_eq!(key("Numpad0").width, 2.0);
                assert_eq!(key("NumpadAdd").height, 2.0);
                assert_eq!(key("NumpadEnter").height, 2.0);
            }
        }
    }

    #[test]
    fn decks_map_exact_unique_matrix_slots() {
        let layout = KeyboardLayout::build(LayoutId::QwertyUs);
        for (deck, expected) in [
            (DeckModelId::KeychronK2, 84usize),
            (DeckModelId::KeychronK6, 68),
            (DeckModelId::KeychronK8, 87),
            (DeckModelId::KeychronK10, 104),
            (DeckModelId::HyperXOriginsCore, 87usize),
            (DeckModelId::MacBookPro, 78usize),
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
