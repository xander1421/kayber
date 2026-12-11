//! Hybrid Real-3D GPU Polyhedral Cyberdeck + Holographic Overlay Controller.
//!
//! Renders the real depth-buffered beveled 3D mechanical cyberdeck mesh directly on the GPU via
//! `CyberMesh3DRenderer` (single draw call, real 3D normals, specular metallic PBR, dynamic 3D
//! point lights) and locks razor-sharp keycap legends, F/J homing bars, holographic beacon pillars,
//! cybernetic finger arcs, shockwaves, and 3D gravity spark particles onto the exact same 4x4 MVP matrix.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use egui::{Align2, Color32, FontId, Pos2, Rect, Sense, Shape, Stroke, Vec2};
use keybr_engine::keyboard::{Finger, KeyboardLayout, PhysicalKey};
use keybr_engine::lesson::LessonKeys;
use keybr_engine::settings::{CameraPreset, CyberFxSettings};

use crate::cyber_mesh_3d::{
    CyberMesh3DRenderer, DeckMeshUniforms, mat4_look_at, mat4_mul, mat4_perspective,
    paint_cyber_mesh_3d, project_world_to_rect,
};
use crate::theme::{CyberPalette, blend, lerp_color, with_alpha};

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

#[derive(Debug, Clone)]
struct KeySpring {
    depth: f32,
    velocity: f32,
    hit_glow: f32,
    err_glow: f32,
    ripple_glow: f32,
}

impl Default for KeySpring {
    fn default() -> Self {
        Self {
            depth: 0.0,
            velocity: 0.0,
            hit_glow: 0.0,
            err_glow: 0.0,
            ripple_glow: 0.0,
        }
    }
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
    pub fn new(gl: Option<&glow::Context>, layout: &KeyboardLayout) -> Self {
        let renderer = gl.and_then(|g| match CyberMesh3DRenderer::new(g, layout) {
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
            springs: vec![KeySpring::default(); 64],
            particles: Vec::with_capacity(256),
            shockwaves: Vec::with_capacity(12),
            yaw: 0.0,
            pitch: 0.72,
            target_yaw: 0.0,
            target_pitch: 0.72,
            zoom: 1.0,
            recoil_y: 0.0,
            recoil_vel: 0.0,
            glitch_shake: 0.0,
            clock: 0.0,
            last_strike_pos: [0.0, 1.5, 0.0],
            last_strike_col: [0.0, 0.94, 1.0],
            last_strike_energy: 0.0,
            rng_state: 0xC7B3_2077,
            last_preset: CameraPreset::CyberdeckIso,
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
        if key_idx >= self.springs.len() {
            self.springs.resize_with(key_idx + 1, KeySpring::default);
        }
        let sp = &mut self.springs[key_idx];
        sp.depth = 1.0;
        sp.velocity = -2.2;
        if is_error {
            sp.err_glow = 1.0;
        } else {
            sp.hit_glow = 1.0;
        }

        if fx.camera_recoil {
            self.recoil_vel += if is_error { 1.3 } else { 0.52 } * fx.fx_intensity;
        }
        if is_error && fx.error_glitch {
            self.glitch_shake = (self.glitch_shake + 0.85 * fx.fx_intensity).min(1.0);
        }

        let Some(key) = layout.keys.get(key_idx) else { return };
        let (kx, kz) = key_world_center(key);
        let burst_color = if is_error {
            palette.danger
        } else {
            palette.accent_secondary
        };

        self.last_strike_pos = [kx, 1.35, kz];
        self.last_strike_col = rgb_f32(burst_color);
        self.last_strike_energy = 2.6 * fx.fx_intensity;

        if fx.shockwaves && fx.fx_intensity > 0.05 {
            if self.shockwaves.len() > 10 {
                self.shockwaves.remove(0);
            }
            self.shockwaves.push(ShockwaveRing {
                origin_x: kx,
                origin_z: kz,
                radius: 0.25,
                max_radius: if is_error { 5.2 } else { 6.8 },
                alpha: 0.95 * fx.fx_intensity,
            });
        }

        if fx.particles && fx.fx_intensity > 0.05 {
            let count = ((if is_error { 16.0 } else { 12.0 }) * fx.fx_intensity).round() as usize;
            for _ in 0..count {
                if self.particles.len() > 260 {
                    self.particles.remove(0);
                }
                let angle = self.next_rand() * std::f32::consts::TAU;
                let speed = 1.3 + self.next_rand() * 3.5;
                let up = 2.8 + self.next_rand() * 3.8;
                let pcol = if is_error {
                    palette.danger
                } else if self.next_rand() > 0.45 {
                    burst_color
                } else {
                    palette.accent_primary
                };
                let ox = (self.next_rand() - 0.5) * 0.55;
                let oz = (self.next_rand() - 0.5) * 0.45;
                let max_life = 0.34 + self.next_rand() * 0.34;
                let size = 1.8 + self.next_rand() * 2.5;
                self.particles.push(SparkParticle {
                    pos: Vec3::new(kx + ox, 0.46, kz + oz),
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
        let dt = dt.clamp(0.001, 0.05);
        self.clock += dt;

        if fx.camera_preset != self.last_preset {
            self.last_preset = fx.camera_preset;
            match fx.camera_preset {
                CameraPreset::CyberdeckIso => {
                    self.target_yaw = 0.0;
                    self.target_pitch = 0.72;
                    self.zoom = 1.0;
                }
                CameraPreset::HeroLow => {
                    self.target_yaw = 0.22;
                    self.target_pitch = 0.44;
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

        let smooth = 1.0 - (-7.5 * dt).exp();
        self.yaw += (self.target_yaw - self.yaw) * smooth;
        self.pitch += (self.target_pitch - self.pitch) * smooth;

        let acc = -180.0 * self.recoil_y - 16.0 * self.recoil_vel;
        self.recoil_vel += acc * dt;
        self.recoil_y = (self.recoil_y + self.recoil_vel * dt).clamp(-0.35, 0.35);

        self.glitch_shake = (self.glitch_shake - dt * 4.5).max(0.0);
        self.last_strike_energy = (self.last_strike_energy - dt * 4.2).max(0.0);

        if self.springs.len() < layout.keys.len() {
            self.springs.resize_with(layout.keys.len(), KeySpring::default);
        }

        for sp in &mut self.springs {
            let a = -260.0 * sp.depth - 18.0 * sp.velocity;
            sp.velocity += a * dt;
            sp.depth = (sp.depth + sp.velocity * dt).clamp(-0.08, 1.15);
            sp.hit_glow = (sp.hit_glow - dt * 2.4).max(0.0);
            sp.err_glow = (sp.err_glow - dt * 2.8).max(0.0);
            sp.ripple_glow = (sp.ripple_glow - dt * 3.8).max(0.0);
        }

        for wave in &mut self.shockwaves {
            wave.radius += dt * 15.0;
            wave.alpha = (1.0 - wave.radius / wave.max_radius).max(0.0);
            for (idx, key) in layout.keys.iter().enumerate() {
                let (kx, kz) = key_world_center(key);
                let dist = ((kx - wave.origin_x).powi(2) + (kz - wave.origin_z).powi(2)).sqrt();
                let band = (dist - wave.radius).abs();
                if band < 0.78 {
                    let boost = (1.0 - band / 0.78) * wave.alpha * 0.9;
                    if let Some(sp) = self.springs.get_mut(idx) {
                        sp.ripple_glow = sp.ripple_glow.max(boost);
                    }
                }
            }
        }
        self.shockwaves.retain(|w| w.radius < w.max_radius);

        for p in &mut self.particles {
            p.life += dt;
            p.vel.y -= 11.5 * dt;
            p.pos.x += p.vel.x * dt;
            p.pos.y += p.vel.y * dt;
            p.pos.z += p.vel.z * dt;
            if p.pos.y < 0.08 {
                p.pos.y = 0.08;
                p.vel.y = -p.vel.y * 0.35;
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
        let desired_size = Vec2::new(ui.available_width().max(320.0), height);
        let (rect, response) = ui.allocate_exact_size(desired_size, Sense::click_and_drag());

        if response.dragged() {
            let delta = response.drag_delta();
            self.target_yaw = (self.target_yaw - delta.x * 0.0085).clamp(-0.92, 0.92);
            self.target_pitch = (self.target_pitch + delta.y * 0.0085).clamp(0.28, 1.44);
        }
        if response.double_clicked() {
            self.target_yaw = 0.0;
            self.target_pitch = 0.72;
            self.zoom = 1.0;
        }

        let mut hover_yaw = 0.0f32;
        let mut hover_pitch = 0.0f32;
        if let Some(hover_pos) = response.hover_pos() {
            if !response.dragged() && fx.fx_intensity > 0.1 {
                let nx = ((hover_pos.x - rect.center().x) / (rect.width() * 0.5)).clamp(-1.0, 1.0);
                let ny = ((hover_pos.y - rect.center().y) / (rect.height() * 0.5)).clamp(-1.0, 1.0);
                hover_yaw = -nx * 0.075 * fx.fx_intensity;
                hover_pitch = ny * 0.045 * fx.fx_intensity;
            }
        }

        let yaw = self.yaw + hover_yaw + (self.clock * 0.52).sin() * 0.025 * fx.fx_intensity;
        let pitch = (self.pitch + hover_pitch).clamp(0.26, 1.46);
        let aspect = (rect.width() / rect.height().max(1.0)).max(0.5);

        // Compute exact 3D camera eye position orbiting around the cyberdeck center
        let base_dist = (14.6 / self.zoom) * (2.65 / aspect).clamp(0.92, 1.55);
        let shake_x = if self.glitch_shake > 0.01 {
            (self.clock * 78.0).sin() * 0.16 * self.glitch_shake
        } else {
            0.0
        };
        let eye = [
            base_dist * pitch.cos() * yaw.sin() + shake_x,
            base_dist * pitch.sin() + self.recoil_y * 0.45,
            base_dist * pitch.cos() * yaw.cos(),
        ];
        let target = [0.0, -0.08 - self.recoil_y * 0.18, 0.18];
        let proj = mat4_perspective(36.0f32.to_radians(), aspect, 0.5, 80.0);
        let view = mat4_look_at(eye, target, [0.0, 1.0, 0.0]);
        let mvp = mat4_mul(proj, view);

        // Determine expected target key & shift key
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

        // Pack per-key GPU uniforms (depression, glow, PBR albedo tint) for all 61 keys
        let mut uniforms = DeckMeshUniforms {
            mvp,
            eye_pos: eye,
            time: self.clock,
            wpm_energy: wpm_energy.max(((combo_streak as f32) / 40.0).min(1.0) * 0.5),
            fx_intensity: fx.fx_intensity,
            is_light: if palette.is_light { 1.0 } else { 0.0 },
            chassis_col: rgb_f32(palette.chassis),
            accent_pri: rgb_f32(palette.accent_primary),
            accent_sec: rgb_f32(palette.accent_secondary),
            accent_ter: rgb_f32(palette.accent_tertiary),
            ..DeckMeshUniforms::default()
        };

        // Choose dynamic 3D point light: keystroke flash OR hovering neon beacon over expected key!
        if self.last_strike_energy > 0.08 {
            uniforms.dyn_light_pos = [
                self.last_strike_pos[0],
                self.last_strike_pos[1],
                self.last_strike_pos[2],
                self.last_strike_energy,
            ];
            uniforms.dyn_light_col = self.last_strike_col;
        } else if let Some(t_idx) = expected_idx {
            if let Some(tk) = layout.keys.get(t_idx) {
                let (kx, kz) = key_world_center(tk);
                let pulse = 1.15 + 0.35 * (self.clock * 6.0).sin();
                uniforms.dyn_light_pos = [kx, 1.35, kz, pulse * fx.fx_intensity];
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

            let mut tint = palette.key_top;
            let mut glow = 0.08f32;

            if let Some(heat_map) = heat_override {
                if let Some(&h) = heat_map.get(&key.index) {
                    let hc = lerp_color(palette.accent_secondary, palette.accent_tertiary, h as f32);
                    tint = blend(palette.key_top, hc, (0.20 + h * 0.65) as f32);
                    glow = 0.12 + (h as f32) * 0.65;
                }
            } else if fx.show_heatmap_on_deck {
                if let (Some(lk_map), Some(ch)) = (lesson_keys, key.normal) {
                    if let Some(lk) = lk_map.find(ch as u32) {
                        let cc = palette.confidence_color(lk.confidence, lk.is_included);
                        if !lk.is_included {
                            tint = palette.key_locked;
                            glow = 0.02;
                        } else if lk.is_focused {
                            tint = blend(palette.key_top, palette.accent_primary, 0.38);
                            glow = 0.55;
                        } else {
                            tint = blend(palette.key_top, cc, 0.34);
                            glow = 0.32;
                        }
                    }
                }
            }

            if sp.ripple_glow > 0.02 {
                tint = blend(tint, palette.accent_secondary, sp.ripple_glow * 0.40);
                glow = glow.max(sp.ripple_glow * 0.85);
            }
            if sp.hit_glow > 0.02 {
                tint = blend(tint, palette.success, sp.hit_glow * 0.65);
                glow = glow.max(sp.hit_glow * 1.25);
            }
            if sp.err_glow > 0.02 {
                tint = blend(tint, palette.danger, sp.err_glow * 0.82);
                glow = glow.max(sp.err_glow * 1.35);
            }
            if is_expected {
                let pulse = 0.55 + 0.45 * (self.clock * 7.0).sin();
                tint = blend(tint, palette.accent_primary, 0.55 + 0.25 * pulse);
                glow = glow.max(0.95 + 0.40 * pulse);
            }

            let rgb = rgb_f32(tint);
            uniforms.key_depth[idx] = sp.depth;
            uniforms.key_glow[idx] = glow;
            uniforms.key_tint[idx] = [rgb[0], rgb[1], rgb[2], 1.0];
        }

        let painter = ui.painter_at(rect);

        // 1. REAL GPU 3D DEPTH-BUFFERED POLYHEDRAL MESH DRAW PASS!
        paint_cyber_mesh_3d(&painter, rect, &self.mesh_renderer, uniforms);

        // 2. Crisp projected keycap legends, homing bars, holographic beacon, finger arc, & sparks!
        let hover_pos = response.hover_pos();
        let mut hovered_key: Option<usize> = None;

        for (idx, key) in layout.keys.iter().enumerate() {
            let sp = self.springs.get(idx).unwrap_or(&default_spring);
            let travel = sp.depth.clamp(-0.05, 1.15) * 0.25;
            let top_y = 0.425 - travel;
            let dish_y = 0.402 - travel;

            let (cx, cz) = key_world_center(key);
            let is_expected = expected_idx == Some(idx) || shift_idx == Some(idx);

            if let Some((center_2d, _)) = project_world_to_rect(&mvp, [cx, dish_y, cz], rect) {
                // Estimate projected keycap width in pixels for exact legend scaling
                let left_edge = project_world_to_rect(&mvp, [cx - key.width * 0.36, top_y, cz], rect);
                let right_edge = project_world_to_rect(&mvp, [cx + key.width * 0.36, top_y, cz], rect);
                let px_w = match (left_edge, right_edge) {
                    (Some((l, _)), Some((r, _))) => (r.x - l.x).abs().max(14.0),
                    _ => 28.0,
                };

                if let Some(hp) = hover_pos {
                    if (hp.x - center_2d.x).abs() < px_w * 0.55
                        && (hp.y - center_2d.y).abs() < px_w * 0.48
                    {
                        hovered_key = Some(idx);
                    }
                }

                let font_size = if key.is_modifier {
                    (px_w * 0.21).clamp(8.0, 11.0)
                } else {
                    (px_w * 0.44).clamp(10.0, 16.5)
                };
                let label_color = if is_expected {
                    Color32::from_rgb(10, 12, 20)
                } else if key.is_modifier {
                    palette.text_secondary
                } else {
                    palette.text_primary
                };
                painter.text(
                    center_2d,
                    Align2::CENTER_CENTER,
                    &key.label,
                    FontId::monospace(font_size),
                    label_color,
                );

                // Tactile glowing F/J homing bars
                if key.is_home_bump {
                    if let (Some((hl, _)), Some((hr, _))) = (
                        project_world_to_rect(&mvp, [cx - 0.16, top_y + 0.01, cz + 0.24], rect),
                        project_world_to_rect(&mvp, [cx + 0.16, top_y + 0.01, cz + 0.24], rect),
                    ) {
                        painter.line_segment([hl, hr], Stroke::new(2.2, palette.accent_primary));
                    }
                }

                // Rising 3D Holographic Wireframe Beacon Pillar over active target key
                if is_expected && fx.fx_intensity > 0.1 {
                    let pulse = 0.5 + 0.5 * (self.clock * 6.5).sin();
                    let h_top = top_y + 0.62 + 0.18 * pulse;
                    let hx0 = key.x - 7.5 + 0.18;
                    let hx1 = key.x + key.width - 7.5 - 0.18;
                    let hz0 = key.y - 2.5 + 0.18;
                    let hz1 = key.y + key.height - 2.5 - 0.18;
                    let base_pts = [
                        project_world_to_rect(&mvp, [hx0, top_y, hz0], rect),
                        project_world_to_rect(&mvp, [hx1, top_y, hz0], rect),
                        project_world_to_rect(&mvp, [hx1, top_y, hz1], rect),
                        project_world_to_rect(&mvp, [hx0, top_y, hz1], rect),
                    ];
                    let top_pts = [
                        project_world_to_rect(&mvp, [hx0, h_top, hz0], rect),
                        project_world_to_rect(&mvp, [hx1, h_top, hz0], rect),
                        project_world_to_rect(&mvp, [hx1, h_top, hz1], rect),
                        project_world_to_rect(&mvp, [hx0, h_top, hz1], rect),
                    ];
                    let beam_col = with_alpha(palette.accent_primary, (95.0 * fx.fx_intensity) as u8);
                    let mut ring = Vec::with_capacity(4);
                    for i in 0..4 {
                        if let (Some((bp, _)), Some((tp, _))) = (base_pts[i], top_pts[i]) {
                            painter.line_segment([bp, tp], Stroke::new(1.3, beam_col));
                            ring.push(tp);
                        }
                    }
                    if ring.len() == 4 {
                        painter.add(Shape::closed_line(
                            ring,
                            Stroke::new(1.7, with_alpha(palette.accent_primary, (215.0 * fx.fx_intensity) as u8)),
                        ));
                    }
                }
            }
        }

        // 3. Cybernetic Holographic Finger Guide Arc pointing onto the 3D keycap
        if fx.finger_guides {
            if let Some(t_idx) = expected_idx {
                if let Some(target_key) = layout.keys.get(t_idx) {
                    paint_finger_guide(&painter, &mvp, rect, target_key, palette);
                }
            }
        }

        // 4. 3D Gravity Spark Particles flying off struck mechanical keycaps
        for p in &self.particles {
            let t = (p.life / p.max_life).clamp(0.0, 1.0);
            let alpha = ((1.0 - t) * 240.0) as u8;
            if let (Some((head, _)), Some((tail, _))) = (
                project_world_to_rect(&mvp, [p.pos.x, p.pos.y, p.pos.z], rect),
                project_world_to_rect(
                    &mvp,
                    [
                        p.pos.x - p.vel.x * 0.03,
                        p.pos.y - p.vel.y * 0.03,
                        p.pos.z - p.vel.z * 0.03,
                    ],
                    rect,
                ),
            ) {
                painter.line_segment(
                    [tail, head],
                    Stroke::new(p.size * (1.0 - t * 0.4), with_alpha(p.color, alpha)),
                );
                painter.circle_filled(head, p.size * 0.65, with_alpha(Color32::WHITE, alpha));
            }
        }

        painter.text(
            Pos2::new(rect.right() - 10.0, rect.bottom() - 8.0),
            Align2::RIGHT_BOTTOM,
            "DRAG TO ORBIT REAL 3D MESH  ·  DOUBLE-CLICK RESET",
            FontId::monospace(10.0),
            with_alpha(palette.text_muted, 175),
        );

        hovered_key
    }
}

fn paint_finger_guide(
    painter: &egui::Painter,
    mvp: &[f32; 16],
    rect: Rect,
    key: &PhysicalKey,
    palette: CyberPalette,
) {
    let (tx, tz) = key_world_center(key);
    let (hx, _) = key.finger.home_anchor();
    let origin_x = (hx - 7.5) * 0.92;
    let origin_z = 3.35;
    let finger_col = finger_color(key.finger, palette);

    let steps = 16;
    let mut pts = Vec::with_capacity(steps + 1);
    for i in 0..=steps {
        let t = (i as f32) / (steps as f32);
        let x = origin_x + (tx - origin_x) * t;
        let z = origin_z + (tz - origin_z) * t;
        let y = 0.12 + (t * std::f32::consts::PI).sin() * 1.35 + t * 0.38;
        if let Some((pt, _)) = project_world_to_rect(mvp, [x, y, z], rect) {
            pts.push(pt);
        }
    }
    if pts.len() >= 2 {
        painter.add(Shape::line(pts.clone(), Stroke::new(4.5, with_alpha(finger_col, 55))));
        painter.add(Shape::line(pts.clone(), Stroke::new(2.2, with_alpha(finger_col, 225))));
        if let Some(&dock_pt) = pts.first() {
            painter.circle_filled(dock_pt, 4.2, finger_col);
            painter.text(
                Pos2::new(dock_pt.x, dock_pt.y + 11.0),
                Align2::CENTER_TOP,
                key.finger.label(),
                FontId::monospace(10.5),
                finger_col,
            );
        }
    }
}

fn key_world_center(key: &PhysicalKey) -> (f32, f32) {
    let (cx, cy) = key.center();
    (cx - 7.5, cy - 2.5)
}

fn rgb_f32(c: Color32) -> [f32; 3] {
    [
        (c.r() as f32) / 255.0,
        (c.g() as f32) / 255.0,
        (c.b() as f32) / 255.0,
    ]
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
