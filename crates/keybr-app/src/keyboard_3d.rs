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
use keybr_engine::lesson::LessonKeys;
use keybr_engine::settings::{CameraPreset, CyberFxSettings, DeckModelId};

use crate::cyber_mesh_3d::{
    CyberMesh3DRenderer, DeckGeometry, DeckMeshUniforms, KeyRole, mat4_look_at, mat4_mul,
    mat4_perspective, paint_cyber_mesh_3d, project_world_to_rect,
};
use crate::theme::{CyberPalette, blend, lerp_color, paint_instrument_brackets, with_alpha};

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
        }
    }

    pub fn ensure_geometry(&mut self, deck_model: DeckModelId, layout: &KeyboardLayout) {
        if self.geometry.model != deck_model {
            self.geometry = Arc::new(DeckGeometry::build(deck_model, layout));
        }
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
            sp.err_glow = 1.0;
        } else {
            sp.hit_glow = 1.0;
        }

        if fx.camera_recoil {
            self.recoil_vel += if is_error { 0.95 } else { 0.35 } * fx.fx_intensity;
        }
        if is_error && fx.error_glitch {
            self.glitch_shake = (self.glitch_shake + 0.65 * fx.fx_intensity).min(1.0);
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
        self.last_strike_energy = 2.4 * fx.fx_intensity;

        if fx.shockwaves && fx.fx_intensity > 0.05 {
            if self.shockwaves.len() > 8 {
                self.shockwaves.remove(0);
            }
            self.shockwaves.push(ShockwaveRing {
                origin_x: kx,
                origin_z: kz,
                radius: 0.25,
                max_radius: if is_error { 4.8 } else { 6.4 },
                alpha: 0.90 * fx.fx_intensity,
            });
        }

        if fx.particles && fx.fx_intensity > 0.05 {
            let count = ((if is_error { 12.0 } else { 9.0 }) * fx.fx_intensity).round() as usize;
            for _ in 0..count {
                if self.particles.len() > 180 {
                    self.particles.remove(0);
                }
                let angle = self.next_rand() * std::f32::consts::TAU;
                let speed = 1.2 + self.next_rand() * 2.8;
                let up = 2.4 + self.next_rand() * 3.0;
                let pcol = if is_error {
                    palette.danger
                } else if self.next_rand() > 0.45 {
                    burst_color
                } else {
                    palette.accent_primary
                };
                let ox = (self.next_rand() - 0.5) * 0.45;
                let oz = (self.next_rand() - 0.5) * 0.40;
                let max_life = 0.28 + self.next_rand() * 0.28;
                let size = 1.4 + self.next_rand() * 1.8;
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

    pub fn step(&mut self, dt: f32, layout: &KeyboardLayout, fx: &CyberFxSettings) {
        self.ensure_geometry(fx.deck_model, layout);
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
        self.ensure_geometry(fx.deck_model, layout);

        let desired_size = Vec2::new(ui.available_width().max(320.0), height);
        let (rect, response) = ui.allocate_exact_size(desired_size, Sense::click_and_drag());

        if response.dragged() {
            let delta = response.drag_delta();
            self.target_yaw = (self.target_yaw - delta.x * 0.0085).clamp(-1.05, 1.05);
            self.target_pitch = (self.target_pitch + delta.y * 0.0085).clamp(0.24, 1.46);
        }
        if response.double_clicked() {
            self.target_yaw = 0.0;
            self.target_pitch = 0.68;
            self.zoom = 1.0;
        }

        let mut hover_yaw = 0.0f32;
        let mut hover_pitch = 0.0f32;
        if let Some(hover_pos) = response.hover_pos() {
            if !response.dragged() && fx.fx_intensity > 0.1 {
                let nx = ((hover_pos.x - rect.center().x) / (rect.width() * 0.5)).clamp(-1.0, 1.0);
                let ny = ((hover_pos.y - rect.center().y) / (rect.height() * 0.5)).clamp(-1.0, 1.0);
                hover_yaw = -nx * 0.06 * fx.fx_intensity;
                hover_pitch = ny * 0.035 * fx.fx_intensity;
            }
        }

        let yaw = self.yaw + hover_yaw + (self.clock * 0.45).sin() * 0.016 * fx.fx_intensity;
        let pitch = (self.pitch + hover_pitch).clamp(0.24, 1.46);
        let aspect = (rect.width() / rect.height().max(1.0)).max(0.5);

        let model_dist_mult = match fx.deck_model {
            DeckModelId::Sweep34 => 0.88,
            DeckModelId::Ortho48 => 0.90,
            DeckModelId::TotemSplit38 => 0.98,
            DeckModelId::Slab60 => 1.00,
            DeckModelId::Dactyl2077 => 1.02,
            DeckModelId::AliceErgo => 1.04,
            DeckModelId::Corne42 => 1.05,
            DeckModelId::Sofle58 => 1.12,
        };
        let base_dist = (14.2 * model_dist_mult / self.zoom) * (2.65 / aspect).clamp(0.90, 1.52);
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
        let target_y = if fx.deck_model == DeckModelId::Dactyl2077 { 0.35 } else { -0.05 };
        let target = [0.0, target_y - self.recoil_y * 0.14, 0.15];
        let proj = mat4_perspective(35.0f32.to_radians(), aspect, 0.5, 80.0);
        let view = mat4_look_at(eye, target, [0.0, 1.0, 0.0]);
        let mvp = mat4_mul(proj, view);

        let expected_target = expected_char.and_then(|c| layout.find_char(c));
        let expected_idx = expected_target.map(|(i, _)| i);
        let shift_needed = expected_target.map(|(_, s)| s).unwrap_or(false);
        let shift_idx = if shift_needed {
            let is_left = expected_idx
                .and_then(|i| layout.keys.get(i))
                .map(|k| k.finger.hand() == keybr_engine::keyboard::Hand::Left)
                .unwrap_or(false);
            let want = if is_left { "ShiftRight" } else { "ShiftLeft" };
            layout.keys.iter().position(|k| k.code == want)
        } else {
            None
        };

        let dc = &fx.deck_colors;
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

        if self.last_strike_energy > 0.08 {
            uniforms.dyn_light_pos = [
                self.last_strike_pos[0],
                self.last_strike_pos[1],
                self.last_strike_pos[2],
                self.last_strike_energy,
            ];
            uniforms.dyn_light_col = self.last_strike_col;
        } else if let Some(t_idx) = expected_idx {
            if let Some(pose) = self.geometry.key_pose(t_idx) {
                let [kx, ky, kz] = pose.top_world(0.0);
                let pulse = 1.05 + 0.25 * (self.clock * 5.0).sin();
                uniforms.dyn_light_pos = [kx, ky + 0.90, kz, pulse * fx.fx_intensity];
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
        for (idx, key) in layout.keys.iter().enumerate() {
            if idx >= 64 {
                break;
            }
            let sp = self.springs.get(idx).unwrap_or(&default_spring);
            let is_expected = expected_idx == Some(idx) || shift_idx == Some(idx);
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
            let mut glow = if use_custom && role == KeyRole::Accent { 0.42 } else { 0.04f32 };

            if let Some(heat_map) = heat_override {
                if let Some(&h) = heat_map.get(&key.index) {
                    let hc = lerp_color(palette.accent_secondary, palette.accent_primary, h as f32);
                    tint = blend(base_cap, hc, (0.16 + h * 0.56) as f32);
                    glow = 0.10 + (h as f32) * 0.60;
                }
            } else if fx.show_heatmap_on_deck {
                if let (Some(lk_map), Some(ch)) = (lesson_keys, key.normal) {
                    if let Some(lk) = lk_map.find(ch as u32) {
                        let cc = palette.confidence_color(lk.confidence, lk.is_included);
                        if !lk.is_included {
                            tint = blend(base_cap, palette.key_locked, 0.62);
                            glow = 0.01;
                        } else if lk.is_focused {
                            tint = blend(base_cap, palette.accent_primary, 0.34);
                            glow = 0.48;
                        } else {
                            tint = blend(base_cap, cc, 0.28);
                            glow = 0.24;
                        }
                    }
                }
            }

            if sp.ripple_glow > 0.02 {
                tint = blend(tint, palette.accent_secondary, sp.ripple_glow * 0.32);
                glow = glow.max(sp.ripple_glow * 0.72);
            }
            if sp.hit_glow > 0.02 {
                tint = blend(tint, palette.success, sp.hit_glow * 0.58);
                glow = glow.max(sp.hit_glow * 1.15);
            }
            if sp.err_glow > 0.02 {
                tint = blend(tint, palette.danger, sp.err_glow * 0.78);
                glow = glow.max(sp.err_glow * 1.30);
            }
            if is_expected {
                let pulse = 0.60 + 0.40 * (self.clock * 6.0).sin();
                tint = blend(tint, palette.accent_primary, 0.52 + 0.20 * pulse);
                glow = glow.max(0.88 + 0.32 * pulse);
            }

            let rgb = rgb_f32(tint);
            uniforms.key_depth[idx] = sp.depth;
            uniforms.key_glow[idx] = glow;
            uniforms.key_tint[idx] = [rgb[0], rgb[1], rgb[2], 1.0];
        }

        let painter = ui.painter_at(rect);

        // 1. REAL GPU 3D DEPTH-BUFFERED POLYHEDRAL MESH DRAW PASS (hot-swaps deck VBO on demand!)
        paint_cyber_mesh_3d(&painter, rect, &self.mesh_renderer, Arc::clone(&self.geometry), uniforms);

        // 2. Atlas-safe ViewportGalleyCache keycap legends & 3D target reticle locked onto key poses!
        let est_key_px = (rect.width() / 22.0).clamp(24.0, 42.0);
        let base_font = (est_key_px * 0.39).round().clamp(11.0, 15.0);
        let mod_font = (base_font * 0.64).round().clamp(8.0, 10.0);
        let font_main = FontId::monospace(base_font);
        let font_mod = FontId::monospace(mod_font);

        let hover_pos = response.hover_pos();
        let mut hovered_key: Option<usize> = None;

        for (idx, key) in layout.keys.iter().enumerate() {
            let Some(pose) = self.geometry.key_pose(idx) else {
                continue;
            };
            let sp = self.springs.get(idx).unwrap_or(&default_spring);
            let top_world = pose.top_world(sp.depth);
            let is_expected = expected_idx == Some(idx) || shift_idx == Some(idx);

            if let Some((center_2d, _)) = project_world_to_rect(&mvp, top_world, rect) {
                if let Some(hp) = hover_pos {
                    let hit_w = est_key_px * pose.width * 0.48;
                    if (hp.x - center_2d.x).abs() < hit_w && (hp.y - center_2d.y).abs() < est_key_px * 0.46 {
                        hovered_key = Some(idx);
                    }
                }

                let label_color = if is_expected {
                    Color32::from_rgb(8, 10, 14)
                } else if use_custom {
                    match pose.role {
                        KeyRole::Alpha => rgb_u8_c32(dc.alpha_legend_rgb),
                        KeyRole::Modifier => rgb_u8_c32(dc.mod_legend_rgb),
                        KeyRole::Accent => with_alpha(contrast_legend(dc.accent_key_rgb), 205),
                    }
                } else if key.is_modifier {
                    palette.text_secondary
                } else {
                    with_alpha(palette.text_primary, 232)
                };

                let fid = if key.is_modifier {
                    font_mod.clone()
                } else {
                    font_main.clone()
                };
                painter.text(center_2d, Align2::CENTER_CENTER, &key.label, fid, label_color);

                // Tactile homing bars on F and J transformed in key-local 3D space!
                if key.is_home_bump {
                    let h_y = pose.cap_height + 0.01 - sp.depth.clamp(-0.05, 1.15) * 0.22;
                    let p_l = pose.transform_point([-0.15, h_y, 0.22]);
                    let p_r = pose.transform_point([0.15, h_y, 0.22]);
                    if let (Some((hl, _)), Some((hr, _))) = (
                        project_world_to_rect(&mvp, p_l, rect),
                        project_world_to_rect(&mvp, p_r, rect),
                    ) {
                        let bar_col = if use_custom {
                            rgb_u8_c32(dc.alpha_legend_rgb)
                        } else {
                            palette.accent_primary
                        };
                        painter.line_segment([hl, hr], Stroke::new(1.8, bar_col));
                    }
                }

                // Precision 3D optical target reticle aligned to the key's exact 3D tilt/splay!
                if is_expected && fx.fx_intensity > 0.1 {
                    let pulse = 0.5 + 0.5 * (self.clock * 6.0).sin();
                    let y_b = pose.cap_height - sp.depth.clamp(-0.05, 1.15) * 0.22;
                    let y_t = y_b + 0.40 + 0.10 * pulse;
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
                    let beam_col = with_alpha(palette.accent_primary, (72.0 * fx.fx_intensity) as u8);
                    let mut ring = Vec::with_capacity(4);
                    for i in 0..4 {
                        if let (Some((bp, _)), Some((tp, _))) = (
                            project_world_to_rect(&mvp, corners_b[i], rect),
                            project_world_to_rect(&mvp, corners_t[i], rect),
                        ) {
                            painter.line_segment([bp, tp], Stroke::new(1.0, beam_col));
                            ring.push(tp);
                        }
                    }
                    if ring.len() == 4 {
                        painter.add(Shape::closed_line(
                            ring,
                            Stroke::new(1.4, with_alpha(palette.accent_primary, (195.0 * fx.fx_intensity) as u8)),
                        ));
                    }
                }
            }
        }

        // 3. Machined hardware deck badge & active target callout
        if fx.finger_guides {
            let target_part = expected_idx
                .and_then(|i| layout.keys.get(i))
                .map(|k| format!("TARGET [{}] · {}  |  ", k.label, k.finger.label().to_uppercase()))
                .unwrap_or_default();
            let tag = format!(
                "{target_part}HARDWARE: {}  |  ORBIT: DRAG / DBL-CLICK RESET",
                fx.deck_model.label().to_uppercase()
            );
            painter.text(
                Pos2::new(rect.center().x, rect.bottom() - 8.0),
                Align2::CENTER_BOTTOM,
                tag,
                FontId::monospace(10.0),
                with_alpha(palette.text_secondary, 185),
            );
        }

        // 4. Thermal 3D spark particles
        for p in &self.particles {
            let t = (p.life / p.max_life).clamp(0.0, 1.0);
            let alpha = ((1.0 - t) * 230.0) as u8;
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

        paint_instrument_brackets(&painter, rect.shrink(2.0), with_alpha(palette.panel_border, 140), 10.0);

        hovered_key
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

fn contrast_legend(bg: [u8; 3]) -> Color32 {
    let luma = 0.299 * (bg[0] as f32) + 0.587 * (bg[1] as f32) + 0.114 * (bg[2] as f32);
    if luma > 110.0 {
        Color32::from_rgb(14, 16, 20)
    } else {
        Color32::from_rgb(240, 244, 248)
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
