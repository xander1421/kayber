//! Hybrid Real-3D GPU Polyhedral Multi-Deck Cyberdeck Controller.
//!
//! Live deck switching, animated keycaps, legends and per-zone colorways.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use egui::{Align2, Color32, FontId, Pos2, Sense, Shape, Stroke, Vec2};
use keybr_engine::keyboard::{Finger, KeyboardLayout};
use keybr_engine::keymap::{BindingKind, CustomKeymap, ResolvedChord};
use keybr_engine::lesson::LessonKeys;
use keybr_engine::settings::{CameraPreset, CyberFxSettings, DeckColors, DeckModelId};
use web_time::Instant;

use crate::cyber_mesh_3d::{
    CyberMesh3DRenderer, DeckGeometry, DeckMeshUniforms, KbRenderTiming, MAX_KEYS, KeyRole, mat4_look_at,
    mat4_mul, mat4_perspective, paint_cyber_mesh_3d, project_world_to_rect,
};
use crate::theme::{
    CyberPalette, blend, contrast_ratio, lerp_color, mono_medium, mono_semibold, scale_alpha,
    with_alpha,
};

fn camera_distance(deck: DeckModelId, aspect: f32, zoom: f32) -> f32 {
    let model_dist_mult = match deck {
        DeckModelId::Sweep34 => 0.88,
        DeckModelId::Ortho48 => 0.90,
        DeckModelId::TotemSplit38 => 0.98,
        DeckModelId::KeychronK2 | DeckModelId::KeychronK6 => 1.09,
        DeckModelId::HyperXOriginsCore | DeckModelId::KeychronK8 => 1.23,
        DeckModelId::KeychronK10 => 1.51,
        DeckModelId::MacBookPro => 1.12,
        DeckModelId::Slab60 => 1.00,
        DeckModelId::Dactyl2077 => 1.02,
        DeckModelId::AliceErgo => 1.04,
        DeckModelId::Corne42 => 1.05,
        DeckModelId::Sofle58 => 1.12,
    };
    // On tall stages the front corners can otherwise clip, including the numpad.
    let framing = (2.65 / aspect).clamp(0.90, 1.52).max(2.1 / aspect);
    14.2 * model_dist_mult * framing / zoom
}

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

#[derive(Clone, Default)]
struct CachedCapLabel {
    primary: String,
    sub: Option<String>,
    is_dim_trans: bool,
    is_held_binding: bool,
}

type LegendDrawEntry = (f32, Pos2, usize, bool, bool, FontId, Color32, Color32, bool);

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
    /// Lock-free GPU render timing updated directly inside the 3D keyboard OpenGL draw callback.
    render_timing: Arc<KbRenderTiming>,
    frame_start: Instant,
    had_key_event: bool,
    /// Cached per-key static legend strings (eliminates ~60 heap `String` allocations per frame!).
    cached_labels: Vec<CachedCapLabel>,
    cached_labels_hash: u64,
    /// Reusable legend draw queue (zero per-frame `Vec` allocation).
    legend_queue: Vec<LegendDrawEntry>,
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
            springs: vec![KeySpring::default(); MAX_KEYS],
            particles: Vec::with_capacity(192),
            shockwaves: Vec::with_capacity(8),
            yaw: 0.0,
            pitch: 0.68,
            target_yaw: 0.0,
            target_pitch: 0.68,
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
            render_timing: Arc::new(KbRenderTiming::default()),
            frame_start: Instant::now(),
            had_key_event: false,
            cached_labels: Vec::new(),
            cached_labels_hash: 0,
            legend_queue: Vec::with_capacity(MAX_KEYS),
        }
    }

    pub fn begin_frame(&mut self, frame_start: Instant, had_key_event: bool) {
        self.frame_start = frame_start;
        self.had_key_event = had_key_event;
    }

    pub fn render_timing(&self) -> &KbRenderTiming {
        &self.render_timing
    }

    /// True while any 3D key spring, glow, particle, shockwave, recoil, or camera motion is active.
    /// Allows the app to idle-sleep when settled so Wayland delivers `<1ms` immediate wakeup on keypress!
    pub fn has_active_animation(&self) -> bool {
        if !self.particles.is_empty()
            || !self.shockwaves.is_empty()
            || self.last_strike_energy > 0.005
            || self.glitch_shake > 0.002
            || self.recoil_y.abs() > 0.001
            || self.recoil_vel.abs() > 0.015
            || (self.yaw - self.target_yaw).abs() > 0.001
            || (self.pitch - self.target_pitch).abs() > 0.001
        {
            return true;
        }
        self.springs.iter().any(|s| {
            s.depth.abs() > 0.002
                || s.velocity.abs() > 0.015
                || s.hit_glow > 0.005
                || s.err_glow > 0.005
                || s.ripple_glow > 0.005
        })
    }

    pub fn ensure_geometry(&mut self, deck_model: DeckModelId, layout: &KeyboardLayout) {
        if self.geometry.model != deck_model
            || self.geometry.extended_layout.as_ref().is_some_and(|l| l.id != layout.id)
        {
            self.springs.fill(KeySpring::default());
            self.shockwaves.clear();
            self.particles.clear();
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

    pub fn trigger_extra_key(&mut self, layout: &KeyboardLayout, key: egui::Key) {
        let code = match key {
            egui::Key::ArrowLeft => "ArrowLeft",
            egui::Key::ArrowRight => "ArrowRight",
            egui::Key::ArrowUp => "ArrowUp",
            egui::Key::ArrowDown => "ArrowDown",
            _ => key.name(),
        };
        self.trigger_physical_key(layout, code);
    }

    /// Animate a deck-specific key without scoring a typing hit. Keep the physical
    /// index for text events that share a logical key with the main keyboard.
    pub fn trigger_physical_key(&mut self, layout: &KeyboardLayout, code: &str) -> Option<usize> {
        let extended = self.geometry.extended_layout.as_ref()?;
        let index = extended.keys.iter().position(|k| k.code == code)?;
        if layout.keys.get(index).is_some_and(|base| base.code == code) {
            return None;
        }
        self.trigger_neutral_key(layout, index);
        self.springs[index].ripple_glow = 1.0;
        Some(index)
    }

    /// Physical spring press without sparks/recoil/glow (used for Backspace & forgiving lookahead).
    pub fn trigger_neutral_key(&mut self, layout: &KeyboardLayout, key_idx: usize) {
        if key_idx >= self.springs.len() {
            self.springs.resize_with(key_idx + 1, KeySpring::default);
        }
        let sp = &mut self.springs[key_idx];
        sp.depth = if self.geometry.model == DeckModelId::MacBookPro { 0.28 } else { 0.88 };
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
        self.ensure_geometry(fx.active_deck(), layout);
        if key_idx >= self.springs.len() {
            self.springs.resize_with(key_idx + 1, KeySpring::default);
        }
        let sp = &mut self.springs[key_idx];
        sp.depth = if self.geometry.model == DeckModelId::MacBookPro { 0.32 } else { 1.0 };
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
        self.ensure_geometry(fx.active_deck(), layout);
        self.focus_dim = focus_dim.clamp(0.0, 1.0);
        let dt = dt.clamp(0.0005, 0.05);
        self.clock += dt;

        if fx.camera_preset != self.last_preset {
            self.last_preset = fx.camera_preset;
            match fx.camera_preset {
                CameraPreset::CyberdeckIso => {
                    self.target_yaw = 0.0;
                    self.target_pitch = 0.68;
                    self.zoom = 1.0;
                }
                CameraPreset::HeroLow => {
                    self.target_yaw = 0.20;
                    self.target_pitch = 0.42;
                    self.zoom = 1.06;
                }
                CameraPreset::TacticalTop => {
                    self.target_yaw = 0.0;
                    self.target_pitch = 1.32;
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
        self.show_stage(ui, height, layout, lesson_keys, heat_override, expected_char, combo_streak,
            wpm_energy, palette, fx, focus_dim, is_error_state, custom_keymap, layer_override, false)
    }

    pub(crate) fn show_preview(
        &mut self,
        ui: &mut egui::Ui,
        height: f32,
        layout: &KeyboardLayout,
        palette: CyberPalette,
        fx: &CyberFxSettings,
    ) {
        self.show_stage(ui, height, layout, None, None, None, 0, 0.0, palette, fx, 0.0, false, None, None, true);
    }

    #[allow(clippy::too_many_arguments)]
    fn show_stage(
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
        preview: bool,
    ) -> Option<usize> {
        self.ensure_geometry(fx.active_deck(), layout);
        self.last_clicked_key = None;
        let layout = self.geometry.extended_layout.as_ref().unwrap_or(layout);

        let active_km = custom_keymap.filter(|km| {
            !km.layers.is_empty()
                && km.key_count() > 0
                && km.key_count() == self.geometry.matrix_slots.len()
        });

        let desired_size = Vec2::new(ui.available_width().max(if preview { 1.0 } else { 320.0 }), height);
        let (rect, response) = ui.allocate_exact_size(desired_size, Sense::click_and_drag());

        response.widget_info(|| egui::WidgetInfo::labeled(
            egui::Role::Button, response.enabled(),
            format!("{} 3D view. Arrow keys rotate. Enter resets the view.", fx.active_deck().label()),
        ));
        if response.has_focus() {
            ui.memory_mut(|m| m.set_focus_lock_filter(response.id, egui::EventFilter {
                horizontal_arrows: true, vertical_arrows: true, ..Default::default()
            }));
            ui.input(|i| {
                let step = |key| if i.key_pressed(key) { 0.10 } else { 0.0 };
                self.target_yaw = (self.target_yaw + step(egui::Key::ArrowLeft) - step(egui::Key::ArrowRight)).clamp(-1.05, 1.05);
                self.target_pitch = (self.target_pitch + step(egui::Key::ArrowDown) - step(egui::Key::ArrowUp)).clamp(0.24, 1.46);
            });
        }
        if response.dragged() {
            let delta = response.drag_delta();
            self.target_yaw = (self.target_yaw - delta.x * 0.0085).clamp(-1.05, 1.05);
            self.target_pitch = (self.target_pitch + delta.y * 0.0085).clamp(0.24, 1.46);
        }
        if response.double_clicked() || (response.clicked() && !response.clicked_by(egui::PointerButton::Primary)) {
            self.target_yaw = 0.0;
            self.target_pitch = 0.68;
            self.zoom = 1.0;
        }

        // Suppress hover parallax & idle sway while actively typing (`focus_dim` -> 1.0)
        let motion_scale = 1.0 - 0.90 * focus_dim.clamp(0.0, 1.0);
        let mut hover_yaw = 0.0f32;
        let mut hover_pitch = 0.0f32;
        if let Some(hover_pos) = response.hover_pos() {
            if !response.dragged() && fx.fx_intensity > 0.1 && motion_scale > 0.15 {
                let nx = ((hover_pos.x - rect.center().x) / (rect.width() * 0.5)).clamp(-1.0, 1.0);
                let ny = ((hover_pos.y - rect.center().y) / (rect.height() * 0.5)).clamp(-1.0, 1.0);
                hover_yaw = -nx * 0.055 * fx.fx_intensity * motion_scale;
                hover_pitch = ny * 0.030 * fx.fx_intensity * motion_scale;
            }
        }

        let yaw = self.yaw + hover_yaw + (self.clock * 0.45).sin() * 0.014 * fx.fx_intensity * motion_scale;
        let pitch = (self.pitch + hover_pitch).clamp(0.24, 1.46);
        let aspect = (rect.width() / rect.height().max(1.0)).max(0.5);

        let mut base_dist = camera_distance(fx.active_deck(), aspect, self.zoom);
        if preview {
            // In the wide showroom, a rotated keyboard needs vertical clearance.
            base_dist *= 1.0 + yaw.sin().abs() * (aspect / 3.0).min(1.0) * (0.6 + 0.9 * pitch.sin());
        }
        let shake_x = if self.glitch_shake > 0.01 {
            (self.clock * 78.0).sin() * 0.12 * self.glitch_shake
        } else {
            0.0
        };
        let eye = [
            base_dist * pitch.cos() * yaw.sin() + shake_x,
            base_dist * pitch.sin() + self.recoil_y * 0.35,
            base_dist * pitch.cos() * yaw.cos(),
        ];
        let target_y = if fx.active_deck() == DeckModelId::Dactyl2077 { 0.35 } else { -0.05 };
        let target = [0.0, target_y - self.recoil_y * 0.14, 0.15];
        let proj = mat4_perspective(35.0f32.to_radians(), aspect, 0.5, base_dist + 20.0);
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

        // Keep the laptop distinct without overwriting the user's custom colors.
        static DEFAULT: std::sync::LazyLock<DeckColors> = std::sync::LazyLock::new(DeckColors::totem_teal_coral);
        static MAC: std::sync::LazyLock<DeckColors> = std::sync::LazyLock::new(|| DeckColors {
            preset_name: "MacBook Pro".into(),
            case_rgb: [175, 179, 186],
            alpha_rgb: [36, 37, 40],
            modifier_rgb: [32, 33, 36],
            accent_key_rgb: [32, 33, 36],
            alpha_legend_rgb: [248, 248, 249],
            mod_legend_rgb: [248, 248, 249],
            led_rgb: [196, 205, 218],
            use_custom_colors: true,
        });
        let dc = if fx.active_deck() == DeckModelId::MacBookPro && fx.deck_colors == *DEFAULT {
            &*MAC
        } else {
            &fx.deck_colors
        };
        let use_custom = dc.use_custom_colors;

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
            ..DeckMeshUniforms::default()
        };

        // Confidence-adaptive visual scaffolding helper (Schmidt's Guidance Hypothesis):
        // High-confidence mastered keys smoothly withdraw extra visual crutches unless errored!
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
                let target_scaf = if display_layer_idx > 0 {
                    1.0
                } else {
                    key_scaffold(expected_char, true)
                };
                let [kx, ky, kz] = pose.top_world(0.0);
                let pulse = 0.92 + 0.18 * (self.clock * 4.5).sin();
                let light_power = (0.48 + 0.52 * target_scaf) * pulse * fx.fx_intensity;
                uniforms.dyn_light_pos = [kx, ky + 0.85, kz, light_power];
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

        let default_spring = KeySpring::default();
        let mut cap_tints = [palette.key_top; MAX_KEYS];
        let mut key_scaffolds = [1.0f32; MAX_KEYS];

        // Refresh static per-key legend cache ONLY when deck, layout, layer, or keymap bindings change (0 allocs/frame!)
        let label_hash = hash_layer_labels(fx.active_deck(), layout, active_km, display_layer_idx);
        if self.cached_labels_hash != label_hash || self.cached_labels.len() != layout.keys.len() {
            self.cached_labels_hash = label_hash;
            self.cached_labels.clear();
            self.cached_labels.reserve(layout.keys.len());
            for (idx, key) in layout.keys.iter().enumerate() {
                let slot_binding = active_km.and_then(|km| {
                    let pos = self.geometry.pos_for_key_index(idx)?;
                    km.layers.get(display_layer_idx)?.keys.get(pos)
                });
                let entry = if let Some(b) = slot_binding {
                    CachedCapLabel {
                        primary: compact_cap_label(b.primary_label()),
                        sub: b.secondary_hold_label().map(compact_cap_label),
                        is_dim_trans: matches!(b.kind, BindingKind::Trans | BindingKind::None),
                        is_held_binding: b.kind == BindingKind::Held,
                    }
                } else {
                    CachedCapLabel {
                        primary: key.label.clone(),
                        sub: None,
                        is_dim_trans: false,
                        is_held_binding: false,
                    }
                };
                self.cached_labels.push(entry);
            }
        }

        for (idx, key) in layout.keys.iter().enumerate() {
            if idx >= MAX_KEYS {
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
            key_scaffolds[idx] = scaffold;
            let role = self
                .geometry
                .key_pose(idx)
                .map(|p| p.role)
                .unwrap_or(if key.is_modifier { KeyRole::Modifier } else { KeyRole::Alpha });

            let base_cap = if use_custom {
                match role {
                    KeyRole::Alpha => rgb_u8_c32(dc.alpha_rgb),
                    KeyRole::Modifier => rgb_u8_c32(dc.modifier_rgb),
                    KeyRole::Accent => rgb_u8_c32(dc.accent_key_rgb),
                }
            } else {
                palette.key_top
            };

            let mut tint = base_cap;
            // Calm resting accent thumbs during practice so coral keys never steal single-target pop-out
            let mut glow = if use_custom && role == KeyRole::Accent {
                if lesson_keys.is_some() && display_layer_idx == 0 && !is_expected {
                    tint = blend(base_cap, palette.key_locked, 0.24);
                    0.05
                } else {
                    0.18
                }
            } else {
                0.02f32
            };

            // On non-base layers, dim transparent/none keys so real layer bindings stand out cleanly
            if display_layer_idx > 0 {
                if let Some(b) = slot_binding {
                    if matches!(b.kind, BindingKind::Trans | BindingKind::None) {
                        tint = blend(base_cap, palette.key_locked, 0.64);
                        glow = 0.0;
                    } else if b.kind == BindingKind::Held {
                        tint = blend(base_cap, palette.accent_secondary, 0.45);
                        glow = 0.55;
                    } else {
                        tint = blend(base_cap, palette.accent_secondary, 0.16);
                        glow = 0.12;
                    }
                }
            } else if let Some(heat_map) = heat_override {
                if let Some(&h) = heat_map.get(&key.index) {
                    let hc = lerp_color(palette.accent_secondary, palette.accent_primary, h as f32);
                    tint = blend(base_cap, hc, (0.16 + h * 0.56) as f32);
                    glow = 0.10 + (h as f32) * 0.60;
                }
            } else if fx.show_heatmap_on_deck {
                if let Some(lk_map) = lesson_keys {
                    if let Some(lk) = eff_char.and_then(|ch| lk_map.find(ch as u32)) {
                        let cc = palette.confidence_color(lk.confidence, lk.is_included);
                        if !lk.is_included {
                            tint = blend(base_cap, palette.key_locked, 0.68);
                            glow = 0.0;
                        } else if lk.is_focused {
                            // Subtle focus warmth — NEVER out-glows the actual next target key!
                            tint = blend(base_cap, palette.accent_primary, 0.14);
                            glow = 0.08;
                        } else {
                            tint = blend(base_cap, cc, 0.20);
                            glow = 0.05;
                        }
                    } else if role == KeyRole::Alpha {
                        // Dim unused punctuation (`, . / ;`) during alpha drills so they never steal pop-out!
                        tint = blend(base_cap, palette.key_locked, 0.66);
                        glow = 0.0;
                    }
                }
            }

            if sp.ripple_glow > 0.02 {
                tint = blend(tint, palette.accent_secondary, sp.ripple_glow * 0.22);
                glow = glow.max(sp.ripple_glow * 0.48);
            }
            if sp.hit_glow > 0.02 {
                tint = blend(tint, palette.success, sp.hit_glow * 0.42);
                glow = glow.max(sp.hit_glow * 0.85);
            }
            if sp.err_glow > 0.02 {
                tint = blend(tint, palette.danger, sp.err_glow * 0.62);
                glow = glow.max(sp.err_glow * 0.90);
            }
            if is_hold_target {
                let pulse = 0.65 + 0.35 * (self.clock * 4.5).sin();
                tint = blend(tint, palette.accent_secondary, 0.55 + 0.16 * pulse);
                glow = glow.max(0.74 + 0.24 * pulse);
            }
            if is_tap_target {
                // Single-feature peripheral pop-out: target key is ALWAYS unmistakably #1 on the board!
                let strength = if fx.adaptive_scaffolding {
                    0.46 + 0.54 * scaffold
                } else {
                    1.0
                };
                let pulse = 0.62 + 0.38 * (self.clock * 4.8).sin();
                let beacon_col = lerp_color(
                    palette.accent_primary,
                    Color32::from_rgb(255, 242, 218),
                    0.34,
                );
                tint = blend(tint, beacon_col, (0.64 + 0.16 * pulse) * strength);
                glow = glow.max((0.82 + 0.24 * pulse) * strength);
            }

            cap_tints[idx] = tint;
            let rgb = rgb_f32(tint);
            uniforms.key_depth[idx] = sp.depth;
            uniforms.key_glow[idx] = glow;
            // Keep the homing cue on the sloped edge, clear of both printed legends.
            let bevel = if key.is_home_bump { 0.55 } else { 0.10 };
            uniforms.key_tint[idx] = [rgb[0], rgb[1], rgb[2], bevel];
        }

        let painter = ui.painter_at(rect);

        // 1. REAL GPU 3D DEPTH-BUFFERED POLYHEDRAL MESH DRAW PASS (with lock-free GL render timing!)
        paint_cyber_mesh_3d(
            &painter,
            rect,
            &self.mesh_renderer,
            Arc::clone(&self.geometry),
            uniforms,
            Arc::clone(&self.render_timing),
            self.frame_start,
            self.had_key_event,
        );

        // 2. Peripheral-grade bold floating legends (`JetBrains Mono SemiBold`), clear F/J legends,
        //    and 3D Holo Finger Guide Arcs — zero per-frame String/Vec allocations!
        // Perspective scale at the center of the deck, in screen points per key unit.
        let est_key_px = rect.height() * proj[5] / (2.0 * base_dist);
        let base_font = (est_key_px * 0.46).round().clamp(10.0, 18.0);
        let mod_font = (base_font * 0.58).round().clamp(7.5, 11.5);
        let sub_font = (base_font * 0.44).round().clamp(7.5, 9.5);
        let font_main = mono_semibold(base_font);
        let font_mod = mono_semibold(mod_font);
        let font_sub = mono_medium(sub_font);

        let hover_pos = if focus_dim < 0.30 {
            response.hover_pos().or_else(|| response.interact_pointer_pos())
        } else {
            None
        };
        let mut hovered_key: Option<usize> = None;
        let mut hovered_z = f32::INFINITY;
        self.legend_queue.clear();

        for (idx, key) in layout.keys.iter().enumerate() {
            let Some(pose) = self.geometry.key_pose(idx) else {
                continue;
            };
            let sp = self.springs.get(idx).unwrap_or(&default_spring);
            let top_world = pose.top_world(sp.depth);
            let is_tap_target = expected_idx == Some(idx);
            let is_hold_target = hold_indices.contains(&idx);
            let is_expected = is_tap_target || is_hold_target;
            let scaffold = key_scaffolds.get(idx).copied().unwrap_or(1.0);
            let eff_finger = pose.finger_override.unwrap_or(key.finger);
            let cap_tint = cap_tints.get(idx).copied().unwrap_or(palette.key_top);

            if let Some((center_2d, ndc_z)) = project_world_to_rect(&mvp, top_world, rect) {
                let is_hovered_here = if let Some(hp) = hover_pos {
                    let hit_w = est_key_px * pose.width * 0.48;
                    if (hp.x - center_2d.x).abs() < hit_w
                        && (hp.y - center_2d.y).abs() < est_key_px * pose.depth * 0.5
                        && ndc_z < hovered_z
                    {
                        hovered_key = Some(idx);
                        hovered_z = ndc_z;
                        true
                    } else {
                        false
                    }
                } else {
                    false
                };

                let cached = &self.cached_labels[idx];
                let pri_override_hold = is_hold_target && cached.is_held_binding;
                let sub_override_hold = is_hold_target && display_layer_idx > 0 && !cached.is_held_binding;
                let is_dim_trans = cached.is_dim_trans;
                let pri_char_count = if pri_override_hold {
                    4
                } else {
                    cached.primary.chars().count()
                };

                // Enforce eye-safe WCAG >= 4.5:1 contrast against the ACTUAL shaded cap tint:
                // - Dark locked keys auto-flip to calm soft off-white (never dark-on-dark squinting!)
                // - Purple modifiers auto-flip away from vibrating red-on-purple chromostereopsis!
                let mut label_color = if is_expected {
                    high_contrast_ink(cap_tint)
                } else if is_dim_trans {
                    with_alpha(palette.text_muted, 110)
                } else if display_layer_idx > 0 {
                    high_contrast_ink(cap_tint)
                } else if use_custom {
                    let pref = match pose.role {
                        KeyRole::Alpha => rgb_u8_c32(dc.alpha_legend_rgb),
                        KeyRole::Modifier => rgb_u8_c32(dc.mod_legend_rgb),
                        KeyRole::Accent => high_contrast_ink(cap_tint),
                    };
                    pick_readable_legend(pref, cap_tint, 4.5)
                } else {
                    high_contrast_ink(cap_tint)
                };

                // Quiet home-row hold sub-legends (`Alt/Ctrl/SHFT/AltGr`) during alpha typing so
                // primary letters stay visually dominant; brighten cleanly on hover / hold / layer view!
                let sub_base = high_contrast_ink(cap_tint);
                let sub_alpha = if is_expected || is_hold_target || is_hovered_here {
                    225u8
                } else if display_layer_idx > 0 {
                    190u8
                } else if pose.role == KeyRole::Alpha {
                    118u8
                } else {
                    175u8
                };
                let sub_color = with_alpha(sub_base, sub_alpha);

                // Optional Mastery Blank Caps: fade mastered alpha legends cleanly into stealth blank caps
                if fx.mastery_blank_caps
                    && display_layer_idx == 0
                    && !key.is_modifier
                    && !is_expected
                    && heat_override.is_none()
                {
                    label_color = scale_alpha(label_color, 0.12 + 0.88 * scaffold);
                }

                if preview {
                    // Preserve hit testing while hiding legends that would overlap adjacent caps.
                    let width = est_key_px * pose.width * yaw.cos();
                    if est_key_px * pitch.sin() < 13.0 || width < (pri_char_count as f32 * 5.0).max(10.0) {
                        continue;
                    }
                }
                let is_long = pri_char_count > 2;
                let fid = if key.is_modifier || is_long {
                    font_mod.clone()
                } else {
                    font_main.clone()
                };
                let needs_shadow = is_light_ink(label_color);
                self.legend_queue.push((
                    ndc_z,
                    center_2d,
                    idx,
                    pri_override_hold,
                    sub_override_hold,
                    fid,
                    label_color,
                    sub_color,
                    needs_shadow,
                ));

                // Confidence-adaptive 3D target reticle + real Holo Finger Guide Arc from home-row anchor!
                if is_expected && fx.fx_intensity > 0.1 && (scaffold > 0.12 || is_error_state) {
                    let cue_col = if is_hold_target && !is_tap_target {
                        palette.accent_secondary
                    } else if fx.finger_guides {
                        finger_color(eff_finger, palette)
                    } else {
                        palette.accent_primary
                    };
                    let pulse = 0.5 + 0.5 * (self.clock * 5.0).sin();
                    let y_b = pose.cap_height - sp.depth.clamp(-0.05, 1.15) * 0.22;
                    let y_t = y_b + 0.36 + 0.08 * pulse;
                    let rx = pose.width * 0.36;
                    let rz = pose.depth * 0.36;
                    let corners_b = [
                        pose.transform_point([-rx, y_b, -rz]),
                        pose.transform_point([rx, y_b, -rz]),
                        pose.transform_point([rx, y_b, rz]),
                        pose.transform_point([-rx, y_b, rz]),
                    ];
                    let corners_t = [
                        pose.transform_point([-rx, y_t, -rz]),
                        pose.transform_point([rx, y_t, -rz]),
                        pose.transform_point([rx, y_t, rz]),
                        pose.transform_point([-rx, y_t, rz]),
                    ];
                    let beam_alpha = (68.0 * fx.fx_intensity * scaffold) as u8;
                    let ring_alpha = (195.0 * fx.fx_intensity * scaffold) as u8;
                    let mut ring = Vec::with_capacity(4);
                    for i in 0..4 {
                        if let (Some((bp, _)), Some((tp, _))) = (
                            project_world_to_rect(&mvp, corners_b[i], rect),
                            project_world_to_rect(&mvp, corners_t[i], rect),
                        ) {
                            painter.line_segment([bp, tp], Stroke::new(1.0, with_alpha(cue_col, beam_alpha)));
                            ring.push(tp);
                        }
                    }
                    if ring.len() == 4 {
                        painter.add(Shape::closed_line(
                            ring,
                            Stroke::new(1.4, with_alpha(cue_col, ring_alpha)),
                        ));
                    }

                    // 3D parabolic Holo Finger Guide Arc from home-row anchor to target tap key
                    if is_tap_target && fx.finger_guides && (scaffold > 0.25 || is_error_state) {
                        if let Some(anchor_code) = home_anchor_code(eff_finger) {
                            if let Some(a_idx) = layout.keys.iter().position(|k| k.code == anchor_code) {
                                if a_idx != idx {
                                    if let Some(a_pose) = self.geometry.key_pose(a_idx) {
                                        let p0 = a_pose.top_world(0.0);
                                        let p1 = pose.top_world(sp.depth);
                                        let mut arc_pts = Vec::with_capacity(8);
                                        for s in 0..=7 {
                                            let t = (s as f32) / 7.0;
                                            let lift = (t * std::f32::consts::PI).sin() * 0.72;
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
                                            let arc_a = (155.0 * fx.fx_intensity * scaffold) as u8;
                                            painter.add(Shape::line(
                                                arc_pts,
                                                Stroke::new(1.6, with_alpha(cue_col, arc_a)),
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

        // Paint keycap legends back-to-front by NDC depth with crisp shadow backing on light ink
        let shadow_col = Color32::from_rgba_unmultiplied(8, 10, 14, 145);
        self.legend_queue
            .sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal));
        for &(_, pos, idx, pri_hold, sub_hold, ref fid, col, sub_col, needs_shadow) in
            &self.legend_queue
        {
            if layout.keys[idx].code == "TouchID" {
                let radius = est_key_px * 0.32;
                let points = (0..=32).map(|i| {
                    let angle = std::f32::consts::TAU * i as f32 / 32.0;
                    pos + Vec2::new(angle.cos(), angle.sin() * pitch.sin()) * radius
                }).collect();
                painter.add(Shape::line(points, Stroke::new(1.2, Color32::from_gray(104))));
                continue;
            }
            let cached = &self.cached_labels[idx];
            let text: &str = if pri_hold { "HOLD" } else { &cached.primary };
            let sub_opt: Option<&str> = if sub_hold {
                Some("HOLD")
            } else if est_key_px >= 29.0 {
                cached.sub.as_deref()
            } else {
                None
            };
            if let Some(sub) = sub_opt {
                // Reserve a separate line for the hold action even at maximum zoom.
                let mut primary = fid.clone();
                primary.size = primary.size.min(14.0);
                let pri_p = Pos2::new(pos.x, pos.y - sub_font * 0.4);
                let sub_p = Pos2::new(pos.x, pos.y + primary.size * 0.5);
                if needs_shadow {
                    painter.text(
                        Pos2::new(pri_p.x, pri_p.y + 1.0),
                        Align2::CENTER_CENTER,
                        text,
                        primary.clone(),
                        shadow_col,
                    );
                }
                painter.text(pri_p, Align2::CENTER_CENTER, text, primary, col);
                painter.text(sub_p, Align2::CENTER_CENTER, sub, font_sub.clone(), sub_col);
            } else {
                if needs_shadow {
                    painter.text(
                        Pos2::new(pos.x, pos.y + 1.0),
                        Align2::CENTER_CENTER,
                        text,
                        fid.clone(),
                        shadow_col,
                    );
                }
                painter.text(pos, Align2::CENTER_CENTER, text, fid.clone(), col);
            }
        }

        // Unmapped key callout when practicing numbers/code symbols on a compact split deck without a matching keymap
        if active_chord.is_none() {
            if let Some(e_idx) = expected_idx {
                if self.geometry.key_pose(e_idx).is_none() {
                    if let Some(k) = layout.keys.get(e_idx) {
                        let msg = format!(
                            "LAYER KEY (NOT ON {}): [{}] · {}",
                            fx.active_deck().label().to_uppercase(),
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

        // 4. Minimal measured target & finger callout pill (orbit hint moved cleanly to hover tooltip!)
        if fx.finger_guides {
            let cap_alpha = 1.0 - 0.55 * focus_dim.clamp(0.0, 1.0);
            let tag_opt: Option<String> = if let (Some(km), Some(ov)) =
                (active_km, layer_override.filter(|&i| i < active_km.map_or(0, |k| k.layers.len())))
            {
                let lname = km
                    .layers
                    .get(ov)
                    .map(|l| l.name.as_str())
                    .unwrap_or("Layer");
                Some(format!("Layer {lname}  ·  {}", fx.active_deck().label()))
            } else if let Some(ref chord) = active_chord {
                let finger_lbl = expected_idx
                    .and_then(|i| {
                        self.geometry
                            .key_pose(i)
                            .and_then(|p| p.finger_override)
                            .or_else(|| layout.keys.get(i).map(|k| k.finger))
                    })
                    .map(|f| f.label())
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
                        "{layer_prefix}Hold {holds} + {} → {target_ch}  ·  {finger_lbl}",
                        chord.tap_label.to_uppercase()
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
                let measured_w = ui
                    .fonts_mut(|f| f.layout_no_wrap(tag.clone(), fid.clone(), Color32::WHITE))
                    .size()
                    .x;
                let pill_w = (measured_w + 24.0).min(rect.width() - 16.0);
                let pill = egui::Rect::from_center_size(
                    Pos2::new(rect.center().x, rect.bottom() - 14.0),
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
                painter.text(
                    pill.center(),
                    Align2::CENTER_CENTER,
                    tag,
                    fid,
                    scale_alpha(palette.text_primary, cap_alpha),
                );
            }
        }

        if hovered_key.is_none() && focus_dim < 0.25 {
            response
                .clone()
                .on_hover_text("Drag to orbit · Scroll to zoom · Double-click to reset");
        }

        if response.clicked_by(egui::PointerButton::Primary) {
            self.last_clicked_key = hovered_key;
        }
        hovered_key
    }
}

fn hash_layer_labels(
    model: DeckModelId,
    layout: &KeyboardLayout,
    active_km: Option<&CustomKeymap>,
    layer_idx: usize,
) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    let mix = |h: &mut u64, v: u64| {
        *h ^= v;
        *h = h.wrapping_mul(0x0000_0100_0000_01b3);
    };
    mix(&mut h, model as u64 + 1);
    mix(&mut h, layout.id as u64 + 31);
    mix(&mut h, layer_idx as u64 + 73);
    if let Some(km) = active_km {
        mix(&mut h, km.layers.len() as u64);
        if let Some(layer) = km.layers.get(layer_idx) {
            mix(&mut h, layer.keys.len() as u64);
            for b in &layer.keys {
                mix(&mut h, b.kind as u64);
                for &byte in b.primary_label().as_bytes() {
                    mix(&mut h, byte as u64);
                }
                mix(&mut h, 0xff);
                if let Some(sub) = b.secondary_hold_label() {
                    for &byte in sub.as_bytes() {
                        mix(&mut h, byte as u64);
                    }
                }
                mix(&mut h, 0xfe);
            }
        }
    }
    h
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

fn high_contrast_ink(bg: Color32) -> Color32 {
    let dark = Color32::from_rgb(12, 16, 22);
    let light = Color32::from_rgb(218, 228, 238);
    if contrast_ratio(dark, bg) >= contrast_ratio(light, bg) {
        dark
    } else {
        light
    }
}

fn pick_readable_legend(preferred: Color32, bg: Color32, min_ratio: f32) -> Color32 {
    if contrast_ratio(preferred, bg) >= min_ratio {
        preferred
    } else {
        high_contrast_ink(bg)
    }
}

fn is_light_ink(c: Color32) -> bool {
    (0.299 * (c.r() as f32) + 0.587 * (c.g() as f32) + 0.114 * (c.b() as f32)) > 145.0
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
    fn k2_navigation_presses_light_only_the_matching_right_column_key() {
        use super::{CyberKeyboard3D, DeckModelId, KeyboardLayout};
        use egui::Key;
        use keybr_engine::keyboard::LayoutId;

        let layout = KeyboardLayout::build(LayoutId::QwertyUs);
        for (key, row, label) in [
            (Key::PageUp, 1.0, "Pg↑"),
            (Key::PageDown, 2.0, "Pg↓"),
            (Key::Home, 3.0, "Home"),
            (Key::End, 4.0, "End"),
        ] {
            let mut board = CyberKeyboard3D::new(None, &layout, DeckModelId::KeychronK2);
            board.trigger_extra_key(&layout, key);
            let keys = &board.geometry.extended_layout.as_ref().unwrap().keys;
            let target = keys.iter().find(|k| k.x == 15.0 && k.y == row).unwrap();
            assert_eq!(target.label, label);
            for (i, spring) in board.springs.iter().enumerate() {
                assert_eq!(spring.depth > 0.0, i == target.index, "{key:?}");
                assert_eq!(spring.ripple_glow > 0.0, i == target.index, "{key:?}");
            }
        }
    }

    #[test]
    fn keychron_default_view_fits_narrow_and_wide_stages() {
        use super::{DeckGeometry, DeckModelId, KeyboardLayout, camera_distance};
        use keybr_engine::keyboard::LayoutId;

        let layout = KeyboardLayout::build(LayoutId::QwertyUs);
        for deck in [DeckModelId::KeychronK6, DeckModelId::KeychronK8, DeckModelId::KeychronK10] {
            let geom = DeckGeometry::build(deck, &layout);
            for aspect in [320.0 / 440.0, 1.0, 1.3, 1.7, 2.65, 4.0] {
                let distance = camera_distance(deck, aspect, 1.0);
                for pose in geom.keys.iter().flatten() {
                    let nearest = distance - pose.center[2].abs() - pose.depth * 0.5 - pose.cap_height;
                    let half_width = nearest * 17.5f32.to_radians().tan() * aspect;
                    assert!(pose.center[0].abs() + pose.width * 0.5 < half_width, "{deck:?} {aspect}");
                }
            }
        }
    }

    #[test]
    fn keychron_physical_keys_highlight_without_aliasing() {
        use super::{CyberKeyboard3D, DeckModelId, KeyboardLayout};
        use keybr_engine::keyboard::LayoutId;

        let layout = KeyboardLayout::build(LayoutId::QwertyUs);
        let mut board = CyberKeyboard3D::new(None, &layout, DeckModelId::KeychronK6);
        board.trigger_extra_key(&layout, egui::Key::Escape);
        assert!(board.springs[0].depth > 0.0);
        assert!(board.trigger_physical_key(&layout, "Numpad5").is_none());
        board.ensure_geometry(DeckModelId::KeychronK10, &layout);
        let number = board.trigger_physical_key(&layout, "Numpad5").unwrap();
        assert!(board.springs[number].depth > 0.0);
        assert_eq!(board.springs[layout.find_char('5').unwrap().0].depth, 0.0);
        assert!(board.trigger_physical_key(&layout, "NumpadDecimal").is_some());
        board.ensure_geometry(DeckModelId::KeychronK8, &layout);
        assert!(board.springs.iter().all(|spring| spring.depth == 0.0));
        assert!(board.trigger_physical_key(&layout, "Numpad5").is_none());
    }

    #[test]
    fn peripheral_legends_prevent_dark_on_dark_and_red_on_purple_eye_strain() {
        let dark_ink = Color32::from_rgb(14, 18, 22);
        let locked_slate = Color32::from_rgb(44, 58, 64);
        let locked_ink = pick_readable_legend(dark_ink, locked_slate, 4.5);
        assert!(
            contrast_ratio(locked_ink, locked_slate) >= 6.5,
            "locked key ink contrast too low: {:.2}",
            contrast_ratio(locked_ink, locked_slate)
        );

        let red_mod_ink = Color32::from_rgb(240, 80, 62);
        let plum_mod = Color32::from_rgb(88, 72, 114);
        let mod_ink = pick_readable_legend(red_mod_ink, plum_mod, 4.5);
        assert!(
            contrast_ratio(mod_ink, plum_mod) >= 5.5,
            "modifier ink must avoid low-contrast red-on-purple: {:.2}",
            contrast_ratio(mod_ink, plum_mod)
        );

        let bright_teal = Color32::from_rgb(90, 178, 182);
        assert_eq!(pick_readable_legend(dark_ink, bright_teal, 4.5), dark_ink);
    }
}
