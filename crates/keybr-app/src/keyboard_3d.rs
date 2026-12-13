//! Hybrid Real-3D GPU Polyhedral Multi-Deck Cyberdeck Controller.
//!
//! Hot-swaps between all 8 real procedural 3D hardware decks (`Totem Split 38`, `Corne CRKBD 42`,
//! `MK-IV Slab 60%`, `Ferris Sweep 34`, `Planck Ortho 48`, `Sofle RGB 58`, `Alice Ergo 65`,
//! `Dactyl Keywell 2077`) with live per-zone custom colorways, tactile homing bars, target reticles,
//! dynamic 3D point lights, shockwaves, and thermal sparks.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use egui::{Align2, Color32, FontId, Pos2, Sense, Shape, Stroke, Vec2};
use keybr_engine::keyboard::{Finger, KeyboardLayout};
use keybr_engine::keymap::{BindingKind, CustomKeymap, ResolvedChord};
use keybr_engine::lesson::LessonKeys;
use keybr_engine::settings::{CameraPreset, CyberFxSettings, DeckModelId};

use crate::cyber_mesh_3d::{
    CyberMesh3DRenderer, DeckGeometry, DeckMeshUniforms, KeyRole, LegendAtlasMesh,
    LegendAtlasVertex, mat4_look_at, mat4_mul, mat4_perspective, paint_cyber_mesh_3d,
    project_world_to_rect,
};
use crate::theme::{
    CyberPalette, blend, lerp_color, mono_medium, mono_semibold, scale_alpha, with_alpha,
};

#[derive(Debug, Clone, Copy)]
struct Vec3 {
    x: f32,
    y: f32,
    z: f32,
}

impl Vec3 {
    const fn new(x: f32, y: f32, z: f32) -> Self {
        Self { x, y, z }
    }
}

#[derive(Debug, Clone, Default)]
struct KeySpring {
    depth: f32,
    velocity: f32,
    hit_glow: f32,
    err_glow: f32,
    ripple_glow: f32,
}

#[derive(Debug, Clone)]
struct SparkParticle {
    pos: Vec3,
    vel: Vec3,
    life: f32,
    max_life: f32,
    color: Color32,
    size: f32,
}

#[derive(Debug, Clone)]
struct ShockwaveRing {
    origin_x: f32,
    origin_z: f32,
    radius: f32,
    max_radius: f32,
    alpha: f32,
}

pub struct CyberKeyboard3D {
    mesh_renderer: Arc<Mutex<Option<CyberMesh3DRenderer>>>,
    geometry: Arc<DeckGeometry>,
    springs: Vec<KeySpring>,
    particles: Vec<SparkParticle>,
    shockwaves: Vec<ShockwaveRing>,
    pub yaw: f32,
    pub pitch: f32,
    pub target_yaw: f32,
    pub target_pitch: f32,
    pub zoom: f32,
    pub recoil_y: f32,
    pub recoil_vel: f32,
    pub glitch_shake: f32,
    pub clock: f32,
    last_strike_pos: [f32; 3],
    last_strike_col: [f32; 3],
    last_strike_energy: f32,
    rng_state: u32,
    last_preset: CameraPreset,
    focus_dim: f32,
    /// Optional highlighted physical matrix slot for the interactive ZMK Studio editor.
    pub studio_selected_pos: Option<usize>,
    /// Key index clicked on the last frame (clean click without orbit drag).
    pub last_clicked_key: Option<usize>,
    /// Cached GPU-ready 8×8 UV Legend Atlas mesh (rebuilt ONLY on layout/layer/keymap change).
    cached_legend_mesh: Option<Arc<LegendAtlasMesh>>,
}

impl CyberKeyboard3D {
    pub fn new(gl: Option<&glow::Context>, layout: &KeyboardLayout, deck_model: DeckModelId) -> Self {
        let geometry = Arc::new(DeckGeometry::build(deck_model, layout));
        let renderer = gl.and_then(|g| match CyberMesh3DRenderer::new(g, &geometry) {
            Ok(r) => Some(r),
            Err(err) => {
                #[cfg(target_arch = "wasm32")]
                web_sys::console::error_1(&format!("CyberMesh3DRenderer init failed: {err}").into());
                #[cfg(not(target_arch = "wasm32"))]
                eprintln!("CyberMesh3DRenderer init failed: {err}");
                None
            }
        });
        Self {
            mesh_renderer: Arc::new(Mutex::new(renderer)),
            geometry,
            springs: vec![KeySpring::default(); 64],
            particles: Vec::with_capacity(192),
            shockwaves: Vec::with_capacity(8),
            yaw: 0.0,
            pitch: 0.60,
            target_yaw: 0.0,
            target_pitch: 0.60,
            zoom: 1.0,
            recoil_y: 0.0,
            recoil_vel: 0.0,
            glitch_shake: 0.0,
            clock: 0.0,
            last_strike_pos: [0.0, 1.5, 0.0],
            last_strike_col: [1.0, 0.42, 0.10],
            last_strike_energy: 0.0,
            rng_state: 0xC7B3_2077,
            last_preset: CameraPreset::CyberdeckIso,
            focus_dim: 0.0,
            studio_selected_pos: None,
            last_clicked_key: None,
            cached_legend_mesh: None,
        }
    }

    pub fn ensure_geometry(&mut self, deck_model: DeckModelId, layout: &KeyboardLayout) {
        if self.geometry.model != deck_model {
            self.geometry = Arc::new(DeckGeometry::build(deck_model, layout));
        }
    }

    pub fn geometry_slot_count(&self) -> usize {
        self.geometry.matrix_slots.len()
    }

    pub fn pos_for_key_index(&self, key_idx: usize) -> Option<usize> {
        self.geometry.pos_for_key_index(key_idx)
    }

    /// Resolve a typed character to `(primary_key_idx, held_trigger_key_indices)` respecting any
    /// active multi-layer keymap whose key count matches the current 3D deck geometry.
    pub fn resolve_key_for_char(
        &self,
        layout: &KeyboardLayout,
        keymap: Option<&CustomKeymap>,
        ch: char,
    ) -> (Option<usize>, Vec<usize>) {
        if let Some(km) = keymap {
            if km.key_count() > 0 && km.key_count() == self.geometry.matrix_slots.len() {
                if let Some(chord) = km.resolve_char(ch) {
                    let primary = self.geometry.slot_key_index(chord.key_pos);
                    let holds: Vec<usize> = chord
                        .hold_positions
                        .iter()
                        .filter_map(|&p| self.geometry.slot_key_index(p))
                        .collect();
                    return (primary, holds);
                }
            }
        }
        (layout.find_char(ch).map(|(i, _)| i), Vec::new())
    }

    /// Resolve physical Backspace key index respecting any active multi-layer keymap.
    pub fn resolve_backspace_key(
        &self,
        layout: &KeyboardLayout,
        keymap: Option<&CustomKeymap>,
    ) -> Option<usize> {
        if let Some(km) = keymap {
            if km.key_count() > 0 && km.key_count() == self.geometry.matrix_slots.len() {
                if let Some(pos) = km.find_backspace_pos() {
                    return self.geometry.slot_key_index(pos);
                }
            }
        }
        layout.keys.iter().position(|k| k.code == "Backspace")
    }

    pub fn destroy(&mut self, gl: &glow::Context) {
        if let Ok(mut guard) = self.mesh_renderer.lock() {
            if let Some(r) = guard.take() {
                r.destroy(gl);
            }
        }
    }

    fn next_rand(&mut self) -> f32 {
        let mut x = self.rng_state;
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        self.rng_state = x;
        (x as f32) / (u32::MAX as f32)
    }

    /// Physical spring press without sparks/recoil/glow (used for Backspace & forgiving lookahead).
    pub fn trigger_neutral_key(&mut self, layout: &KeyboardLayout, key_idx: usize) {
        if key_idx >= self.springs.len() {
            self.springs.resize_with(key_idx + 1, KeySpring::default);
        }
        let sp = &mut self.springs[key_idx];
        sp.depth = 0.88;
        sp.velocity = -2.0;
        let _ = layout;
    }

    pub fn trigger_key(
        &mut self,
        layout: &KeyboardLayout,
        key_idx: usize,
        is_error: bool,
        palette: CyberPalette,
        fx: &CyberFxSettings,
    ) {
        self.ensure_geometry(fx.deck_model, layout);
        if key_idx >= self.springs.len() {
            self.springs.resize_with(key_idx + 1, KeySpring::default);
        }
        let sp = &mut self.springs[key_idx];
        sp.depth = 1.0;
        sp.velocity = -2.4;
        if is_error {
            sp.err_glow = 0.85;
        } else {
            sp.hit_glow = 0.90;
        }

        // Calm salience ratio: errors inform without shouting louder than clean hits!
        if fx.camera_recoil {
            self.recoil_vel += if is_error { 0.18 } else { 0.28 } * fx.fx_intensity;
        }
        if is_error && fx.error_glitch {
            self.glitch_shake = (self.glitch_shake + 0.26 * fx.fx_intensity).min(0.45);
        }

        let Some(pose) = self.geometry.key_pose(key_idx) else { return };
        let [kx, ky, kz] = pose.top_world(0.0);
        let burst_color = if is_error {
            palette.danger
        } else {
            palette.accent_secondary
        };

        self.last_strike_pos = [kx, ky + 0.95, kz];
        self.last_strike_col = rgb_f32(burst_color);
        self.last_strike_energy = (if is_error { 1.1 } else { 1.8 }) * fx.fx_intensity;

        if fx.shockwaves && fx.fx_intensity > 0.05 && !is_error {
            if self.shockwaves.len() > 8 {
                self.shockwaves.remove(0);
            }
            self.shockwaves.push(ShockwaveRing {
                origin_x: kx,
                origin_z: kz,
                radius: 0.25,
                max_radius: 5.8,
                alpha: 0.78 * fx.fx_intensity,
            });
        }

        if fx.particles && fx.fx_intensity > 0.05 {
            let count = ((if is_error { 4.0 } else { 8.0 }) * fx.fx_intensity).round() as usize;
            for _ in 0..count {
                if self.particles.len() > 160 {
                    self.particles.remove(0);
                }
                let angle = self.next_rand() * std::f32::consts::TAU;
                let speed = 1.1 + self.next_rand() * 2.4;
                let up = 1.8 + self.next_rand() * 2.2;
                let pcol = if is_error {
                    palette.danger
                } else if self.next_rand() > 0.45 {
                    burst_color
                } else {
                    palette.accent_primary
                };
                let ox = (self.next_rand() - 0.5) * 0.45;
                let oz = (self.next_rand() - 0.5) * 0.40;
                let max_life = 0.26 + self.next_rand() * 0.24;
                let size = 1.3 + self.next_rand() * 1.5;
                self.particles.push(SparkParticle {
                    pos: Vec3::new(kx + ox, ky + 0.05, kz + oz),
                    vel: Vec3::new(angle.cos() * speed, up, angle.sin() * speed),
                    life: 0.0,
                    max_life,
                    color: pcol,
                    size,
                });
            }
        }
    }

    pub fn step(&mut self, dt: f32, layout: &KeyboardLayout, fx: &CyberFxSettings, focus_dim: f32) {
        self.ensure_geometry(fx.deck_model, layout);
        self.focus_dim = focus_dim.clamp(0.0, 1.0);
        let dt = dt.clamp(0.0005, 0.05);
        self.clock += dt;

        if fx.camera_preset != self.last_preset {
            self.last_preset = fx.camera_preset;
            match fx.camera_preset {
                CameraPreset::CyberdeckIso => {
                    self.target_yaw = 0.0;
                    self.target_pitch = 0.60;
                    self.zoom = 1.0;
                }
                CameraPreset::HeroLow => {
                    self.target_yaw = 0.18;
                    self.target_pitch = 0.38;
                    self.zoom = 1.06;
                }
                CameraPreset::TacticalTop => {
                    self.target_yaw = 0.0;
                    self.target_pitch = 1.12;
                    self.zoom = 0.96;
                }
                CameraPreset::FreeOrbit => {}
            }
        }

        let smooth = 1.0 - (-8.0 * dt).exp();
        self.yaw += (self.target_yaw - self.yaw) * smooth;
        self.pitch += (self.target_pitch - self.pitch) * smooth;

        let acc = -220.0 * self.recoil_y - 18.0 * self.recoil_vel;
        self.recoil_vel += acc * dt;
        self.recoil_y = (self.recoil_y + self.recoil_vel * dt).clamp(-0.28, 0.28);

        self.glitch_shake = (self.glitch_shake - dt * 5.0).max(0.0);
        self.last_strike_energy = (self.last_strike_energy - dt * 4.5).max(0.0);

        if self.springs.len() < layout.keys.len() {
            self.springs.resize_with(layout.keys.len(), KeySpring::default);
        }

        for sp in &mut self.springs {
            let a = -290.0 * sp.depth - 20.0 * sp.velocity;
            sp.velocity += a * dt;
            sp.depth = (sp.depth + sp.velocity * dt).clamp(-0.06, 1.12);
            sp.hit_glow = (sp.hit_glow - dt * 2.6).max(0.0);
            sp.err_glow = (sp.err_glow - dt * 3.0).max(0.0);
            sp.ripple_glow = (sp.ripple_glow - dt * 4.0).max(0.0);
        }

        for wave in &mut self.shockwaves {
            wave.radius += dt * 15.5;
            wave.alpha = (1.0 - wave.radius / wave.max_radius).max(0.0);
            for (idx, opt_pose) in self.geometry.keys.iter().enumerate() {
                if let Some(pose) = opt_pose {
                    let dist = ((pose.center[0] - wave.origin_x).powi(2)
                        + (pose.center[2] - wave.origin_z).powi(2))
                    .sqrt();
                    let band = (dist - wave.radius).abs();
                    if band < 0.72 {
                        let boost = (1.0 - band / 0.72) * wave.alpha * 0.82;
                        if let Some(sp) = self.springs.get_mut(idx) {
                            sp.ripple_glow = sp.ripple_glow.max(boost);
                        }
                    }
                }
            }
        }
        self.shockwaves.retain(|w| w.radius < w.max_radius);

        for p in &mut self.particles {
            p.life += dt;
            p.vel.y -= 12.0 * dt;
            p.pos.x += p.vel.x * dt;
            p.pos.y += p.vel.y * dt;
            p.pos.z += p.vel.z * dt;
            if p.pos.y < 0.08 {
                p.pos.y = 0.08;
                p.vel.y = -p.vel.y * 0.30;
            }
        }
        self.particles.retain(|p| p.life < p.max_life);
    }

    #[allow(clippy::too_many_arguments)]
    pub fn show(
        &mut self,
        ui: &mut egui::Ui,
        height: f32,
        layout: &KeyboardLayout,
        lesson_keys: Option<&LessonKeys>,
        heat_override: Option<&HashMap<usize, f64>>,
        expected_char: Option<char>,
        combo_streak: usize,
        wpm_energy: f32,
        palette: CyberPalette,
        fx: &CyberFxSettings,
    ) -> Option<usize> {
        self.show_with_focus(
            ui,
            height,
            layout,
            lesson_keys,
            heat_override,
            expected_char,
            combo_streak,
            wpm_energy,
            palette,
            fx,
            self.focus_dim,
            false,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn show_with_focus(
        &mut self,
        ui: &mut egui::Ui,
        height: f32,
        layout: &KeyboardLayout,
        lesson_keys: Option<&LessonKeys>,
        heat_override: Option<&HashMap<usize, f64>>,
        expected_char: Option<char>,
        combo_streak: usize,
        wpm_energy: f32,
        palette: CyberPalette,
        fx: &CyberFxSettings,
        focus_dim: f32,
        is_error_state: bool,
    ) -> Option<usize> {
        self.show_with_keymap(
            ui,
            height,
            layout,
            lesson_keys,
            heat_override,
            expected_char,
            combo_streak,
            wpm_energy,
            palette,
            fx,
            focus_dim,
            is_error_state,
            None,
            None,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn show_with_keymap(
        &mut self,
        ui: &mut egui::Ui,
        height: f32,
        layout: &KeyboardLayout,
        lesson_keys: Option<&LessonKeys>,
        heat_override: Option<&HashMap<usize, f64>>,
        expected_char: Option<char>,
        combo_streak: usize,
        wpm_energy: f32,
        palette: CyberPalette,
        fx: &CyberFxSettings,
        focus_dim: f32,
        is_error_state: bool,
        custom_keymap: Option<&CustomKeymap>,
        layer_override: Option<usize>,
    ) -> Option<usize> {
        self.ensure_geometry(fx.deck_model, layout);
        self.last_clicked_key = None;

        let active_km = custom_keymap.filter(|km| {
            !km.layers.is_empty()
                && km.key_count() > 0
                && km.key_count() == self.geometry.matrix_slots.len()
        });

        let desired_size = Vec2::new(ui.available_width().max(320.0), height);
        let (rect, response) = ui.allocate_exact_size(desired_size, Sense::click_and_drag());

        if response.dragged() {
            let delta = response.drag_delta();
            self.target_yaw = (self.target_yaw - delta.x * 0.0085).clamp(-1.05, 1.05);
            self.target_pitch = (self.target_pitch + delta.y * 0.0085).clamp(0.24, 1.46);
        }
        if response.double_clicked() {
            self.target_yaw = 0.0;
            self.target_pitch = 0.60;
            self.zoom = 1.0;
        }

        // Suppress hover parallax & idle sway while actively typing (`focus_dim` -> 1.0)
        let motion_scale = 1.0 - 0.92 * focus_dim.clamp(0.0, 1.0);
        let mut hover_yaw = 0.0f32;
        let mut hover_pitch = 0.0f32;
        if let Some(hover_pos) = response.hover_pos() {
            if !response.dragged() && fx.fx_intensity > 0.1 && motion_scale > 0.15 {
                let nx = ((hover_pos.x - rect.center().x) / (rect.width() * 0.5)).clamp(-1.0, 1.0);
                let ny = ((hover_pos.y - rect.center().y) / (rect.height() * 0.5)).clamp(-1.0, 1.0);
                hover_yaw = -nx * 0.048 * fx.fx_intensity * motion_scale;
                hover_pitch = ny * 0.025 * fx.fx_intensity * motion_scale;
            }
        }

        let yaw = self.yaw + hover_yaw + (self.clock * 0.42).sin() * 0.010 * fx.fx_intensity * motion_scale;
        let pitch = (self.pitch + hover_pitch).clamp(0.24, 1.44);
        let aspect = (rect.width() / rect.height().max(1.0)).max(0.5);

        // Telephoto 29-degree hero studio lens + tight AABB fit so the keyboard commands the stage boldly!
        let fov_y = 29.0f32.to_radians();
        let tan_half_y = (fov_y * 0.5).tan();
        let tan_half_x = tan_half_y * aspect;
        let (half_w, half_d) = self.geometry.world_half_extents();
        let dist_for_w = (half_w / (tan_half_x * 0.90)).max(9.5);
        let proj_h = half_d * pitch.sin().max(0.42) + 0.45;
        let dist_for_h = (proj_h / (tan_half_y * 0.88)).max(9.5);
        let base_dist = dist_for_w.max(dist_for_h) / self.zoom;
        let shake_x = if self.glitch_shake > 0.01 {
            (self.clock * 78.0).sin() * 0.10 * self.glitch_shake
        } else {
            0.0
        };
        let eye = [
            base_dist * pitch.cos() * yaw.sin() + shake_x,
            base_dist * pitch.sin() + self.recoil_y * 0.32,
            base_dist * pitch.cos() * yaw.cos(),
        ];
        let target_y = if fx.deck_model == DeckModelId::Dactyl2077 { 0.35 } else { -0.02 };
        let target = [0.0, target_y - self.recoil_y * 0.12, 0.25];
        let proj = mat4_perspective(fov_y, aspect, 0.5, 95.0);
        let view = mat4_look_at(eye, target, [0.0, 1.0, 0.0]);
        let mvp = mat4_mul(proj, view);

        let active_chord: Option<ResolvedChord> = active_km
            .zip(expected_char)
            .and_then(|(km, c)| km.resolve_char(c));

        let display_layer_idx: usize = if let Some(km) = active_km {
            if let Some(ov) = layer_override.filter(|&i| i < km.layers.len()) {
                ov
            } else {
                active_chord.as_ref().map(|c| c.layer_idx).unwrap_or(0)
            }
        } else {
            0
        };

        let selected_idx = self
            .studio_selected_pos
            .and_then(|p| self.geometry.slot_key_index(p));
        let (expected_idx, hold_indices): (Option<usize>, Vec<usize>) = if let Some(sel) = selected_idx {
            let holds = active_km
                .zip(layer_override)
                .map(|(km, ov)| {
                    km.layer_triggers(ov)
                        .into_iter()
                        .filter_map(|p| self.geometry.slot_key_index(p))
                        .collect()
                })
                .unwrap_or_default();
            (Some(sel), holds)
        } else if let Some(km) = active_km {
            if let Some(ov) = layer_override.filter(|&i| i < km.layers.len()) {
                // When inspecting a specific layer manually, highlight its trigger thumb(s)
                let holds = km
                    .layer_triggers(ov)
                    .into_iter()
                    .filter_map(|p| self.geometry.slot_key_index(p))
                    .collect();
                let exp = active_chord
                    .as_ref()
                    .filter(|c| c.layer_idx == ov)
                    .and_then(|c| self.geometry.slot_key_index(c.key_pos));
                (exp, holds)
            } else if let Some(ref chord) = active_chord {
                let exp = self.geometry.slot_key_index(chord.key_pos);
                let holds = chord
                    .hold_positions
                    .iter()
                    .filter_map(|&p| self.geometry.slot_key_index(p))
                    .collect();
                (exp, holds)
            } else {
                let fallback = expected_char.and_then(|c| layout.find_char(c)).map(|(i, _)| i);
                (fallback, Vec::new())
            }
        } else {
            let expected_target = expected_char.and_then(|c| layout.find_char(c));
            let exp_idx = expected_target.map(|(i, _)| i);
            let shift_needed = expected_target.map(|(_, s)| s).unwrap_or(false);
            let mut holds = Vec::new();
            if shift_needed {
                let is_left = exp_idx
                    .and_then(|i| layout.keys.get(i))
                    .map(|k| k.finger.hand() == keybr_engine::keyboard::Hand::Left)
                    .unwrap_or(false);
                let want = if is_left { "ShiftRight" } else { "ShiftLeft" };
                if let Some(si) = layout.keys.iter().position(|k| k.code == want) {
                    holds.push(si);
                }
            }
            (exp_idx, holds)
        };

        let dc = &fx.deck_colors;
        let use_custom = dc.use_custom_colors;
        let (shadow_boxes, shadow_rots, cable_shadow) = self.geometry.shadow_footprints();

        let mut uniforms = DeckMeshUniforms {
            mvp,
            eye_pos: eye,
            time: self.clock,
            wpm_energy: wpm_energy.max(((combo_streak as f32) / 40.0).min(1.0) * 0.5),
            fx_intensity: fx.fx_intensity,
            is_light: if palette.is_light { 1.0 } else { 0.0 },
            chassis_col: if use_custom { rgb_u8_f32(dc.case_rgb) } else { rgb_f32(palette.chassis) },
            accent_pri: rgb_f32(palette.accent_primary),
            accent_sec: if use_custom { rgb_u8_f32(dc.led_rgb) } else { rgb_f32(palette.accent_secondary) },
            accent_ter: if use_custom { rgb_u8_f32(dc.led_rgb) } else { rgb_f32(palette.accent_tertiary) },
            shadow_boxes,
            shadow_rots,
            cable_shadow,
            ..DeckMeshUniforms::default()
        };

        // Physical dynamic point light casting warm glow onto active target & neighboring keycap skirts
        if self.last_strike_energy > 0.08 {
            uniforms.dyn_light_pos = [
                self.last_strike_pos[0],
                self.last_strike_pos[1],
                self.last_strike_pos[2],
                self.last_strike_energy * 0.72,
            ];
            uniforms.dyn_light_col = self.last_strike_col;
        } else if let Some(t_idx) = expected_idx {
            if let Some(pose) = self.geometry.key_pose(t_idx) {
                let [kx, ky, kz] = pose.top_world(0.0);
                let pulse = 0.92 + 0.22 * (self.clock * 4.8).sin();
                uniforms.dyn_light_pos = [kx, ky + 0.85, kz, pulse * 0.68 * fx.fx_intensity];
                uniforms.dyn_light_col = rgb_f32(palette.accent_primary);
            }
        }

        if let Some(last_wave) = self.shockwaves.last() {
            uniforms.shockwave = [
                last_wave.origin_x,
                last_wave.origin_z,
                last_wave.radius,
                last_wave.alpha,
            ];
        }

        // Confidence-adaptive visual scaffolding helper (Schmidt's Guidance Hypothesis):
        // High-confidence mastered keys smoothly withdraw visual beacon unless errored!
        let key_scaffold = |key_normal: Option<char>, is_exp: bool| -> f32 {
            if !fx.adaptive_scaffolding || heat_override.is_some() {
                return 1.0;
            }
            if is_exp && is_error_state {
                return 1.0;
            }
            let Some(lk_map) = lesson_keys else {
                return 1.0;
            };
            let Some(ch) = key_normal else {
                return 1.0;
            };
            let conf = lk_map
                .find(ch.to_ascii_lowercase() as u32)
                .and_then(|lk| lk.confidence)
                .unwrap_or(0.0);
            (1.0 - ((conf - 0.35) / 0.55).clamp(0.0, 1.0)) as f32
        };

        let default_spring = KeySpring::default();
        // Collect per-key legend text & aspect ratios so we can cache-bake the 3D UV Legend Atlas cleanly!
        let mut legend_specs: Vec<(usize, String, Option<String>, bool, f32)> =
            Vec::with_capacity(layout.keys.len());

        for (idx, key) in layout.keys.iter().enumerate() {
            if idx >= 64 {
                break;
            }
            let sp = self.springs.get(idx).unwrap_or(&default_spring);
            let slot_binding = active_km.and_then(|km| {
                let pos = self.geometry.pos_for_key_index(idx)?;
                km.layers.get(display_layer_idx)?.keys.get(pos)
            });
            let eff_char = slot_binding
                .map(|b| b.output_char())
                .unwrap_or(key.normal);

            let is_tap_target = expected_idx == Some(idx);
            let is_hold_target = hold_indices.contains(&idx);
            let is_expected = is_tap_target || is_hold_target;
            let scaffold = if display_layer_idx > 0 || is_hold_target {
                1.0
            } else {
                key_scaffold(eff_char, is_expected)
            };
            let pose_opt = self.geometry.key_pose(idx);
            let role = pose_opt
                .map(|p| p.role)
                .unwrap_or(if key.is_modifier { KeyRole::Modifier } else { KeyRole::Alpha });

            let base_cap = if use_custom {
                match role {
                    KeyRole::Alpha => rgb_u8_c32(dc.alpha_rgb),
                    KeyRole::Modifier => rgb_u8_c32(dc.modifier_rgb),
                    KeyRole::Accent => rgb_u8_c32(dc.accent_key_rgb),
                }
            } else {
                match role {
                    KeyRole::Alpha => palette.key_top,
                    KeyRole::Modifier => palette.key_body,
                    KeyRole::Accent => blend(palette.key_top, palette.accent_primary, 0.72),
                }
            };

            let mut tint = base_cap;
            let mut glow = if use_custom && role == KeyRole::Accent { 0.14 } else { 0.02f32 };

            if display_layer_idx > 0 {
                if let Some(b) = slot_binding {
                    if matches!(b.kind, BindingKind::Trans | BindingKind::None) {
                        tint = blend(base_cap, palette.key_locked, 0.62);
                        glow = 0.0;
                    } else if b.kind == BindingKind::Held {
                        tint = blend(base_cap, palette.accent_secondary, 0.42);
                        glow = 0.48;
                    } else {
                        tint = blend(base_cap, palette.accent_secondary, 0.16);
                        glow = 0.12;
                    }
                }
            } else if let Some(heat_map) = heat_override {
                if let Some(&h) = heat_map.get(&key.index) {
                    let hc = lerp_color(palette.accent_secondary, palette.accent_primary, h as f32);
                    tint = blend(base_cap, hc, (0.14 + h * 0.50) as f32);
                    glow = 0.08 + (h as f32) * 0.52;
                }
            } else if fx.show_heatmap_on_deck {
                if let (Some(lk_map), Some(ch)) = (lesson_keys, eff_char) {
                    if let Some(lk) = lk_map.find(ch as u32) {
                        let cc = palette.confidence_color(lk.confidence, lk.is_included);
                        if !lk.is_included {
                            tint = blend(base_cap, palette.key_locked, 0.52);
                            glow = 0.0;
                        } else if lk.is_focused {
                            tint = blend(base_cap, palette.accent_primary, 0.34);
                            glow = 0.42;
                        } else {
                            tint = blend(base_cap, cc, 0.28);
                            glow = 0.18;
                        }
                    }
                }
            }

            if sp.ripple_glow > 0.02 {
                tint = blend(tint, palette.accent_secondary, sp.ripple_glow * 0.22);
                glow = glow.max(sp.ripple_glow * 0.48);
            }
            if sp.hit_glow > 0.02 {
                tint = blend(tint, palette.success, sp.hit_glow * 0.38);
                glow = glow.max(sp.hit_glow * 0.78);
            }
            if sp.err_glow > 0.02 {
                tint = blend(tint, palette.danger, sp.err_glow * 0.58);
                glow = glow.max(sp.err_glow * 0.85);
            }
            if is_hold_target {
                let pulse = 0.55 + 0.45 * (self.clock * 4.2).sin();
                tint = blend(tint, palette.accent_secondary, 0.42 + 0.12 * pulse);
                glow = glow.max(0.55 + 0.22 * pulse);
            }
            if is_tap_target {
                // Active target key ALWAYS pops unmistakably in 0ms (never fades into background!)
                let strength = 0.68 + 0.32 * scaffold;
                let pulse = 0.58 + 0.42 * (self.clock * 4.8).sin();
                let target_warm = lerp_color(
                    palette.accent_primary,
                    Color32::from_rgb(255, 240, 212),
                    0.38,
                );
                tint = blend(tint, target_warm, (0.66 + 0.18 * pulse) * strength);
                glow = glow.max((0.86 + 0.26 * pulse) * strength);
            }

            let (primary_text, sub_text, is_dim_trans) = if let Some(b) = slot_binding {
                let dim_t = matches!(b.kind, BindingKind::Trans | BindingKind::None);
                let pri = if is_hold_target && b.kind == BindingKind::Held {
                    "HOLD".to_string()
                } else {
                    compact_cap_label(b.primary_label())
                };
                let sub = if is_hold_target && display_layer_idx > 0 && b.kind != BindingKind::Held {
                    Some("HOLD".to_string())
                } else {
                    b.secondary_hold_label().map(compact_cap_label)
                };
                (pri, sub, dim_t)
            } else {
                (compact_cap_label(&key.label), None, false)
            };

            let mut pri_col = if is_expected {
                contrast_legend_c32(tint)
            } else if is_dim_trans {
                with_alpha(palette.text_muted, 130)
            } else if display_layer_idx > 0 {
                contrast_legend_c32(tint)
            } else if use_custom {
                let pref = match role {
                    KeyRole::Alpha => rgb_u8_c32(dc.alpha_legend_rgb),
                    KeyRole::Modifier => rgb_u8_c32(dc.mod_legend_rgb),
                    KeyRole::Accent => contrast_legend_c32(tint),
                };
                // Enforce >=4.2:1 legibility against ACTUAL shaded cap color (never black-on-dark-grey!)
                pick_readable_legend(pref, tint)
            } else {
                contrast_legend_c32(tint)
            };

            let sub_col = if is_expected {
                with_alpha(contrast_legend_c32(tint), 235)
            } else if is_dim_trans {
                with_alpha(palette.text_muted, 110)
            } else if use_custom && role == KeyRole::Alpha {
                with_alpha(pick_readable_legend(rgb_u8_c32(dc.alpha_legend_rgb), tint), 215)
            } else {
                with_alpha(contrast_legend_c32(tint), 215)
            };

            let mut pri_alpha = (pri_col.a() as f32) / 255.0;
            if fx.mastery_blank_caps
                && display_layer_idx == 0
                && !key.is_modifier
                && !is_expected
                && heat_override.is_none()
            {
                pri_alpha *= 0.12 + 0.88 * scaffold;
            }
            let sub_alpha = (sub_col.a() as f32) / 255.0 * if sub_text.is_some() { 1.0 } else { 0.0 };
            pri_col = Color32::from_rgb(pri_col.r(), pri_col.g(), pri_col.b());

            let rgb = rgb_f32(tint);
            let prgb = rgb_f32(pri_col);
            let srgb = rgb_f32(sub_col);
            uniforms.key_depth[idx] = sp.depth;
            uniforms.key_tint[idx] = [rgb[0], rgb[1], rgb[2], glow];
            uniforms.key_leg_pri[idx] = [prgb[0], prgb[1], prgb[2], pri_alpha];
            uniforms.key_leg_sub[idx] = [srgb[0], srgb[1], srgb[2], sub_alpha];

            if let Some(pose) = pose_opt {
                let ins_top = if pose.low_profile { 0.076 } else { 0.122 };
                let top_hw = (pose.width * 0.5 - ins_top).max(0.10);
                let top_hd = (pose.depth * 0.5 - ins_top).max(0.10);
                let aspect = (top_hw / top_hd).max(0.5);
                legend_specs.push((idx, primary_text, sub_text, key.is_modifier, aspect));
            }
        }

        // Build/cache the 1024×1024 8×8 3D UV Legend Atlas mesh ONLY when layout, layer, keymap, or font atlas changes!
        let font_res = ui.fonts_mut(|f| f.font_image_resolution());
        let atlas_hash = hash_legend_specs(fx.deck_model, display_layer_idx, font_res, &legend_specs);
        let need_rebuild = self
            .cached_legend_mesh
            .as_ref()
            .map_or(true, |m| m.hash != atlas_hash);
        if need_rebuild {
            self.cached_legend_mesh = Some(Arc::new(build_legend_atlas_mesh(
                ui,
                atlas_hash,
                &legend_specs,
            )));
        }

        let painter = ui.painter_at(rect);

        // 1. REAL GPU 3D 4× MSAA HDR POLYHEDRAL MESH + 3D UV LEGENDS + DESK SHADOW-CATCHER PASS!
        paint_cyber_mesh_3d(
            &painter,
            rect,
            &self.mesh_renderer,
            Arc::clone(&self.geometry),
            uniforms,
            self.cached_legend_mesh.clone(),
        );

        // 2. Depth-aware hover/click picking & Holo Finger Guide Arcs (legends & homing bars are now REAL 3D!)
        let est_key_px = (rect.width() / 22.0).clamp(24.0, 40.0);
        let hover_pos = if focus_dim < 0.30 {
            response.hover_pos().or_else(|| response.interact_pointer_pos())
        } else {
            None
        };
        let mut hovered_key: Option<usize> = None;
        let mut hovered_z = f32::INFINITY;

        for (idx, key) in layout.keys.iter().enumerate() {
            let Some(pose) = self.geometry.key_pose(idx) else {
                continue;
            };
            let sp = self.springs.get(idx).unwrap_or(&default_spring);
            let top_world = pose.top_world(sp.depth);
            let slot_binding = active_km.and_then(|km| {
                let pos = self.geometry.pos_for_key_index(idx)?;
                km.layers.get(display_layer_idx)?.keys.get(pos)
            });
            let eff_char = slot_binding
                .map(|b| b.output_char())
                .unwrap_or(key.normal);
            let is_tap_target = expected_idx == Some(idx);
            let is_hold_target = hold_indices.contains(&idx);
            let is_expected = is_tap_target || is_hold_target;
            let scaffold = if display_layer_idx > 0 || is_hold_target {
                1.0
            } else {
                key_scaffold(eff_char, is_expected)
            };
            let eff_finger = pose.finger_override.unwrap_or(key.finger);

            if let Some((center_2d, ndc_z)) = project_world_to_rect(&mvp, top_world, rect) {
                if let Some(hp) = hover_pos {
                    let hit_w = est_key_px * pose.width * 0.48;
                    if (hp.x - center_2d.x).abs() < hit_w
                        && (hp.y - center_2d.y).abs() < est_key_px * 0.46
                        && ndc_z < hovered_z
                    {
                        hovered_key = Some(idx);
                        hovered_z = ndc_z;
                    }
                }

                // Subtle 3D target bevel highlight + Holo Finger Guide Arc from home-row anchor
                if is_expected && fx.fx_intensity > 0.1 && (scaffold > 0.14 || is_error_state) {
                    let cue_col = if is_hold_target && !is_tap_target {
                        palette.accent_secondary
                    } else if fx.finger_guides {
                        finger_color(eff_finger, palette)
                    } else {
                        palette.accent_primary
                    };
                    let y_b = pose.cap_height + 0.015 - sp.depth.clamp(-0.05, 1.15) * 0.22;
                    let rx = pose.width * 0.42;
                    let rz = pose.depth * 0.42;
                    let corners_b = [
                        pose.transform_point([-rx, y_b, -rz]),
                        pose.transform_point([rx, y_b, -rz]),
                        pose.transform_point([rx, y_b, rz]),
                        pose.transform_point([-rx, y_b, rz]),
                    ];
                    let ring_alpha = (185.0 * fx.fx_intensity * scaffold) as u8;
                    let mut ring = Vec::with_capacity(4);
                    for c3 in corners_b {
                        if let Some((bp, _)) = project_world_to_rect(&mvp, c3, rect) {
                            ring.push(bp);
                        }
                    }
                    if ring.len() == 4 {
                        painter.add(Shape::closed_line(
                            ring,
                            Stroke::new(1.5, with_alpha(cue_col, ring_alpha)),
                        ));
                    }

                    // Smooth 14-segment 3D parabolic Holo Finger Guide Arc from home-row anchor
                    if is_tap_target && fx.finger_guides && (scaffold > 0.25 || is_error_state) {
                        if let Some(anchor_code) = home_anchor_code(eff_finger) {
                            if let Some(a_idx) = layout.keys.iter().position(|k| k.code == anchor_code) {
                                if a_idx != idx {
                                    if let Some(a_pose) = self.geometry.key_pose(a_idx) {
                                        let p0 = a_pose.top_world(0.0);
                                        let p1 = pose.top_world(sp.depth);
                                        let mut arc_pts = Vec::with_capacity(15);
                                        for s in 0..=14 {
                                            let t = (s as f32) / 14.0;
                                            let lift = (t * std::f32::consts::PI).sin() * 0.64;
                                            let wp = [
                                                p0[0] + (p1[0] - p0[0]) * t,
                                                p0[1] + (p1[1] - p0[1]) * t + lift,
                                                p0[2] + (p1[2] - p0[2]) * t,
                                            ];
                                            if let Some((sp2, _)) = project_world_to_rect(&mvp, wp, rect) {
                                                arc_pts.push(sp2);
                                            }
                                        }
                                        if arc_pts.len() >= 2 {
                                            let arc_a = (135.0 * fx.fx_intensity * scaffold) as u8;
                                            painter.add(Shape::line(
                                                arc_pts,
                                                Stroke::new(1.5, with_alpha(cue_col, arc_a)),
                                            ));
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }

        // Unmapped key callout when practicing numbers/code symbols on a compact split deck without a matching keymap
        if active_chord.is_none() {
            if let Some(e_idx) = expected_idx {
                if self.geometry.key_pose(e_idx).is_none() {
                    if let Some(k) = layout.keys.get(e_idx) {
                        let msg = format!(
                            "LAYER KEY (NOT ON {}): [{}] · {}",
                            fx.deck_model.label().to_uppercase(),
                            k.label,
                            k.finger.label().to_uppercase()
                        );
                        let pill = egui::Rect::from_center_size(
                            Pos2::new(rect.center().x, rect.top() + 18.0),
                            Vec2::new((msg.len() as f32 * 6.8 + 20.0).min(rect.width() - 24.0), 22.0),
                        );
                        painter.rect_filled(pill, 4.0, with_alpha(palette.panel_bg_elevated, 225));
                        painter.rect_stroke(
                            pill,
                            4.0,
                            Stroke::new(1.0, palette.border_focus()),
                            egui::StrokeKind::Inside,
                        );
                        painter.text(
                            pill.center(),
                            Align2::CENTER_CENTER,
                            msg,
                            FontId::monospace(10.5),
                            palette.accent_primary,
                        );
                    }
                }
            }
        }

        // 3. Thermal 3D spark particles (painted BEFORE caption pill so sparks never cover text)
        for p in &self.particles {
            let t = (p.life / p.max_life).clamp(0.0, 1.0);
            let alpha = ((1.0 - t) * 215.0) as u8;
            if let (Some((head, _)), Some((tail, _))) = (
                project_world_to_rect(&mvp, [p.pos.x, p.pos.y, p.pos.z], rect),
                project_world_to_rect(
                    &mvp,
                    [
                        p.pos.x - p.vel.x * 0.025,
                        p.pos.y - p.vel.y * 0.025,
                        p.pos.z - p.vel.z * 0.025,
                    ],
                    rect,
                ),
            ) {
                painter.line_segment(
                    [tail, head],
                    Stroke::new(p.size * (1.0 - t * 0.4), with_alpha(p.color, alpha)),
                );
            }
        }

        // 4. Clean minimal target / chord indicator (measured width, no permanent orbit instruction clutter)
        if fx.finger_guides {
            let cap_alpha = 1.0 - 0.65 * focus_dim.clamp(0.0, 1.0);
            let tag_opt: Option<String> = if let (Some(km), Some(ov)) =
                (active_km, layer_override.filter(|&i| i < active_km.map_or(0, |k| k.layers.len())))
            {
                let lname = km
                    .layers
                    .get(ov)
                    .map(|l| l.name.clone())
                    .unwrap_or_else(|| format!("Layer {ov}"));
                Some(format!("Layer {lname}  ·  {}", fx.deck_model.label()))
            } else if let Some(ref chord) = active_chord {
                let finger_lbl = expected_idx
                    .and_then(|i| {
                        self.geometry
                            .key_pose(i)
                            .and_then(|p| p.finger_override)
                            .or_else(|| layout.keys.get(i).map(|k| k.finger))
                    })
                    .map(|f| f.label().to_string())
                    .unwrap_or_default();
                let target_ch = expected_char
                    .map(|c| {
                        if c == ' ' {
                            "Space".to_string()
                        } else {
                            c.to_ascii_uppercase().to_string()
                        }
                    })
                    .unwrap_or_else(|| chord.tap_label.clone());
                if chord.hold_labels.is_empty() {
                    Some(format!("{target_ch}  ·  {finger_lbl}"))
                } else {
                    let holds = chord.hold_labels.join(" + ");
                    let layer_prefix = if chord.layer_idx > 0 {
                        format!("{} · ", chord.layer_name)
                    } else {
                        String::new()
                    };
                    Some(format!(
                        "{layer_prefix}Hold {holds} + {tap} → {target_ch}  ·  {finger_lbl}",
                        tap = chord.tap_label
                    ))
                }
            } else {
                expected_idx
                    .and_then(|i| layout.keys.get(i).map(|k| (i, k)))
                    .map(|(i, k)| {
                        let f = self
                            .geometry
                            .key_pose(i)
                            .and_then(|p| p.finger_override)
                            .unwrap_or(k.finger);
                        format!("{}  ·  {}", k.label, f.label())
                    })
            };
            if let Some(tag) = tag_opt {
                let fid = mono_medium(11.0);
                let col = scale_alpha(palette.text_secondary, cap_alpha);
                let galley = ui.fonts_mut(|f| f.layout_no_wrap(tag, fid, col));
                let pill_w = (galley.size().x + 22.0).min(rect.width() - 16.0);
                let pill = egui::Rect::from_center_size(
                    Pos2::new(rect.center().x, rect.bottom() - 13.0),
                    Vec2::new(pill_w, 22.0),
                );
                painter.rect_filled(
                    pill,
                    6.0,
                    scale_alpha(with_alpha(palette.panel_bg, 200), cap_alpha),
                );
                painter.rect_stroke(
                    pill,
                    6.0,
                    Stroke::new(1.0, scale_alpha(palette.border_subtle(), cap_alpha)),
                    egui::StrokeKind::Inside,
                );
                let text_pos = Pos2::new(
                    pill.center().x - galley.size().x * 0.5,
                    pill.center().y - galley.size().y * 0.5,
                );
                painter.galley(text_pos, galley, col);
            }
        }

        if response.hovered() && focus_dim < 0.25 {
            response.clone().on_hover_text("Drag to orbit · Scroll to zoom · Double-click to reset");
        }

        if response.clicked() {
            self.last_clicked_key = hovered_key;
        }
        hovered_key
    }
}

fn hash_legend_specs(
    model: DeckModelId,
    layer_idx: usize,
    font_res: [usize; 2],
    specs: &[(usize, String, Option<String>, bool, f32)],
) -> u64 {
    let mut h: u64 = 0xcbf29ce484222325;
    let mix = |h: &mut u64, v: u64| {
        *h ^= v;
        *h = h.wrapping_mul(0x100000001b3);
    };
    mix(&mut h, model as u64 + 1);
    mix(&mut h, layer_idx as u64 + 17);
    mix(&mut h, font_res[0] as u64);
    mix(&mut h, font_res[1] as u64);
    for (idx, pri, sub, is_mod, aspect) in specs {
        mix(&mut h, *idx as u64);
        mix(&mut h, if *is_mod { 1 } else { 0 });
        mix(&mut h, (*aspect * 100.0) as u64);
        for &b in pri.as_bytes() {
            mix(&mut h, b as u64);
        }
        mix(&mut h, 0xff);
        if let Some(s) = sub {
            for &b in s.as_bytes() {
                mix(&mut h, b as u64);
            }
        }
        mix(&mut h, 0xfe);
    }
    h
}

/// Tessellate all 64 keycap primary & hold sub-legends into a crisp `2048×2048` (256×256/key)
/// 8×8 UV Legend Atlas mesh using `egui`'s live font texture — ZERO extra crates, 0.00ms/frame cached!
fn build_legend_atlas_mesh(
    ui: &mut egui::Ui,
    hash: u64,
    specs: &[(usize, String, Option<String>, bool, f32)],
) -> LegendAtlasMesh {
    let ppp = ui.ctx().pixels_per_point();
    let mut verts: Vec<LegendAtlasVertex> = Vec::with_capacity(2048);
    let mut indices: Vec<u32> = Vec::with_capacity(3072);

    let mut append_text = |text: &str,
                           fid: FontId,
                           cell_cx: f32,
                           cell_cy: f32,
                           max_w: f32,
                           max_h: f32,
                           key_aspect: f32,
                           chan: [f32; 2]| {
        if text.is_empty() {
            return;
        }
        let galley = ui.fonts_mut(|f| f.layout_no_wrap(text.to_string(), fid, Color32::WHITE));
        let grect = galley.rect;
        if grect.width() <= 0.1 || grect.height() <= 0.1 {
            return;
        }
        let gcenter = grect.center();
        // Fit boldly into the 256×256 cell (allowing upscale up to 2.2x so single chars fill ~62% of cap!)
        let fit = ((max_w * key_aspect) / grect.width())
            .min(max_h / grect.height())
            .min(2.2);
        let sx = fit / key_aspect;
        let sy = fit;

        let shape = egui::Shape::Text(egui::epaint::TextShape::new(
            Pos2::ZERO,
            galley,
            Color32::WHITE,
        ));
        let clipped = vec![egui::epaint::ClippedShape {
            clip_rect: egui::Rect::EVERYTHING,
            shape,
            transform_after_tessellation: egui::emath::TSTransform::IDENTITY,
        }];
        let prims = ui.ctx().tessellate(clipped, ppp);
        for cp in prims {
            if let egui::epaint::Primitive::Mesh(mesh) = cp.primitive {
                if mesh.texture_id != egui::TextureId::default() {
                    continue;
                }
                let base = verts.len() as u32;
                for v in &mesh.vertices {
                    let ax = cell_cx + (v.pos.x - gcenter.x) * sx;
                    let ay = cell_cy + (v.pos.y - gcenter.y) * sy;
                    verts.push(LegendAtlasVertex {
                        pos: [ax, ay],
                        uv: [v.uv.x, v.uv.y],
                        chan,
                    });
                }
                for &i in &mesh.indices {
                    indices.push(base + i);
                }
            }
        }
    };

    for (idx, pri, sub_opt, is_mod, aspect) in specs {
        if *idx >= 64 {
            continue;
        }
        let col = (*idx & 7) as f32;
        let row = (*idx >> 3) as f32;
        let x0 = col * 256.0;
        let y0 = row * 256.0;
        let cx = x0 + 128.0;
        let char_count = pri.chars().count();
        let long_pri = char_count > 2 || *is_mod;

        if let Some(sub) = sub_opt {
            let pri_fid = if long_pri { mono_semibold(44.0) } else { mono_semibold(60.0) };
            let sub_fid = mono_semibold(36.0);
            // Primary sits boldly in upper dish; hold sub-legend sits cleanly below (above 3D homing bar!)
            append_text(pri, pri_fid, cx, y0 + 78.0, 206.0, 106.0, *aspect, [1.0, 0.0]);
            append_text(sub, sub_fid, cx, y0 + 166.0, 206.0, 68.0, *aspect, [0.0, 1.0]);
        } else {
            let pri_fid = if char_count == 1 {
                mono_semibold(74.0)
            } else if long_pri {
                mono_semibold(48.0)
            } else {
                mono_semibold(62.0)
            };
            append_text(pri, pri_fid, cx, y0 + 124.0, 214.0, 168.0, *aspect, [1.0, 0.0]);
        }
    }

    LegendAtlasMesh {
        hash,
        verts,
        indices,
    }
}

fn home_anchor_code(finger: Finger) -> Option<&'static str> {
    match finger {
        Finger::LeftPinky => Some("KeyA"),
        Finger::LeftRing => Some("KeyS"),
        Finger::LeftMiddle => Some("KeyD"),
        Finger::LeftIndex => Some("KeyF"),
        Finger::RightIndex => Some("KeyJ"),
        Finger::RightMiddle => Some("KeyK"),
        Finger::RightRing => Some("KeyL"),
        Finger::RightPinky => Some("Semicolon"),
        Finger::LeftThumb | Finger::RightThumb => None,
    }
}

fn rgb_f32(c: Color32) -> [f32; 3] {
    [
        (c.r() as f32) / 255.0,
        (c.g() as f32) / 255.0,
        (c.b() as f32) / 255.0,
    ]
}

fn rgb_u8_f32(rgb: [u8; 3]) -> [f32; 3] {
    [
        (rgb[0] as f32) / 255.0,
        (rgb[1] as f32) / 255.0,
        (rgb[2] as f32) / 255.0,
    ]
}

fn rgb_u8_c32(rgb: [u8; 3]) -> Color32 {
    Color32::from_rgb(rgb[0], rgb[1], rgb[2])
}

fn contrast_legend_c32(bg: Color32) -> Color32 {
    let dark = Color32::from_rgb(13, 17, 23);
    let light = Color32::from_rgb(238, 243, 250);
    if crate::theme::contrast_ratio(dark, bg) >= crate::theme::contrast_ratio(light, bg) {
        dark
    } else {
        light
    }
}

fn pick_readable_legend(preferred: Color32, bg: Color32) -> Color32 {
    if crate::theme::contrast_ratio(preferred, bg) >= 4.2 {
        preferred
    } else {
        contrast_legend_c32(bg)
    }
}

pub fn finger_color(finger: Finger, palette: CyberPalette) -> Color32 {
    match finger {
        Finger::LeftPinky | Finger::RightPinky => palette.accent_tertiary,
        Finger::LeftRing | Finger::RightRing => palette.warning,
        Finger::LeftMiddle | Finger::RightMiddle => palette.success,
        Finger::LeftIndex | Finger::RightIndex => palette.accent_secondary,
        Finger::LeftThumb | Finger::RightThumb => palette.accent_primary,
    }
}

/// Shorten verbose ZMK / keymap-drawer labels strictly for crisp 3D keycap face rendering.
fn compact_cap_label(raw: &str) -> String {
    let s = raw.trim();
    match s.to_ascii_uppercase().as_str() {
        "STUDIO UNLOCK" => "UNLK".into(),
        "BOOT LOADER" | "BOOTLOADER" => "BOOT".into(),
        "PLAY PAUSE" => "PLAY".into(),
        "BT CLR" => "BTx".into(),
        "BT NXT" => "BT+".into(),
        "BT PRV" => "BT-".into(),
        "OUT TOG" => "OUT".into(),
        "VOL DN" => "V-".into(),
        "VOL UP" => "V+".into(),
        "PG UP" => "PgU".into(),
        "PG DN" => "PgD".into(),
        "LSHFT" | "RSHFT" | "SHIFT" => "SHFT".into(),
        "SPACE" => "SPC".into(),
        "BSPC" | "BACKSPACE" => "BKSP".into(),
        "LEFT" => "←".into(),
        "RIGHT" => "→".into(),
        "UP" => "↑".into(),
        "DOWN" => "↓".into(),
        "KP +" => "+".into(),
        "KP -" => "-".into(),
        "KP *" => "*".into(),
        "KP /" => "/".into(),
        other if other.starts_with("KP ") && other.len() == 4 => other[3..].to_string(),
        _ if s.starts_with("AltGr+") => format!("AG{}", &s[6..].trim()),
        _ if s.starts_with("Sft+ AltGr+") => format!("SA{}", &s[11..].trim()),
        _ if s.chars().count() > 5 => s.chars().take(4).collect(),
        _ => s.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::pick_readable_legend;
    use crate::theme::contrast_ratio;
    use egui::Color32;

    #[test]
    fn keycap_legend_ink_enforces_wcag_contrast_on_both_locked_and_active_caps() {
        let dark_ink = Color32::from_rgb(14, 18, 22);
        // Dark locked slate keycap must flip to bright legible ink instead of dark-on-dark
        let locked_cap = Color32::from_rgb(48, 56, 62);
        let chosen_locked = pick_readable_legend(dark_ink, locked_cap);
        assert!(
            contrast_ratio(chosen_locked, locked_cap) >= 7.0,
            "locked cap legend contrast too low: {:.2}",
            contrast_ratio(chosen_locked, locked_cap)
        );
        // Bright teal active keycap keeps crisp dark obsidian dye-sub ink
        let teal_cap = Color32::from_rgb(90, 178, 182);
        let chosen_teal = pick_readable_legend(dark_ink, teal_cap);
        assert_eq!(chosen_teal, dark_ink);
        assert!(contrast_ratio(chosen_teal, teal_cap) >= 7.0);
    }
}
