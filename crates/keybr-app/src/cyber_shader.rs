//! Real-time OpenGL 3.3 Core (Desktop) & WebGL2 GLSL 300 es (WASM) Cyberpunk 2077 3D Shader Backdrop.
//! Renders an infinite perspective neon cybergrid highway, procedural Night City megastructure skyline,
//! pulsing neural horizon ring, parallax data rain, WPM overdrive acceleration, keystroke bloom pulse,
//! and error chromatic glitch directly on the GPU via `egui_glow::CallbackFn`.

use std::sync::{Arc, Mutex};

use glow::HasContext;

#[derive(Debug, Clone, Copy)]
pub struct ShaderUniforms {
    pub time: f32,
    pub wpm_energy: f32,
    pub keystroke_pulse: f32,
    pub error_glitch: f32,
    pub intensity: f32,
    pub theme_mode: f32,
}

impl Default for ShaderUniforms {
    fn default() -> Self {
        Self {
            time: 0.0,
            wpm_energy: 0.0,
            keystroke_pulse: 0.0,
            error_glitch: 0.0,
            intensity: 0.85,
            theme_mode: 0.0,
        }
    }
}

pub struct CyberShaderRenderer {
    program: glow::Program,
    vao: glow::VertexArray,
    u_time: Option<glow::UniformLocation>,
    u_resolution: Option<glow::UniformLocation>,
    u_wpm_energy: Option<glow::UniformLocation>,
    u_pulse: Option<glow::UniformLocation>,
    u_glitch: Option<glow::UniformLocation>,
    u_intensity: Option<glow::UniformLocation>,
    u_theme_mode: Option<glow::UniformLocation>,
}

const VERT_BODY: &str = r#"
out vec2 v_uv;
void main() {
    // Fullscreen triangle via gl_VertexID (zero VBO uploads)
    vec2 pos = vec2(
        float((gl_VertexID & 1) << 2) - 1.0,
        float((gl_VertexID & 2) << 1) - 1.0
    );
    v_uv = pos * 0.5 + 0.5;
    gl_Position = vec4(pos, 0.0, 1.0);
}
"#;

const FRAG_BODY: &str = r#"
in vec2 v_uv;
out vec4 frag_color;

uniform float u_time;
uniform vec2 u_resolution;
uniform float u_wpm_energy;
uniform float u_pulse;
uniform float u_glitch;
uniform float u_intensity;
uniform float u_theme_mode;

float hash11(float p) {
    p = fract(p * 0.1031);
    p *= p + 33.33;
    p *= p + p;
    return fract(p);
}

float hash21(vec2 p) {
    p = fract(p * vec2(123.34, 456.21));
    p += dot(p, p + 45.32);
    return fract(p.x * p.y);
}

vec3 theme_palette(float mode, out vec3 c_pri, out vec3 c_sec, out vec3 c_ter, out vec3 c_sky_top, out vec3 c_sky_hor) {
    if (mode < 0.5) {
        // Cyberpunk 2077: Obsidian + Cyber Yellow + Hyper Cyan + Magenta
        c_pri = vec3(0.99, 0.93, 0.04);
        c_sec = vec3(0.00, 0.94, 1.00);
        c_ter = vec3(1.00, 0.16, 0.43);
        c_sky_top = vec3(0.02, 0.025, 0.07);
        c_sky_hor = vec3(0.11, 0.03, 0.14);
        return vec3(0.024, 0.031, 0.070);
    } else if (mode < 1.5) {
        // Arasaka Crimson
        c_pri = vec3(1.00, 0.14, 0.28);
        c_sec = vec3(1.00, 0.72, 0.22);
        c_ter = vec3(0.95, 0.10, 0.35);
        c_sky_top = vec3(0.04, 0.015, 0.025);
        c_sky_hor = vec3(0.18, 0.025, 0.055);
        return vec3(0.038, 0.020, 0.032);
    } else if (mode < 2.5) {
        // Netrunner Matrix
        c_pri = vec3(0.00, 1.00, 0.53);
        c_sec = vec3(0.18, 0.95, 0.85);
        c_ter = vec3(0.65, 1.00, 0.24);
        c_sky_top = vec3(0.01, 0.035, 0.022);
        c_sky_hor = vec3(0.02, 0.13, 0.075);
        return vec3(0.012, 0.040, 0.028);
    } else if (mode < 3.5) {
        // Synthwave '84
        c_pri = vec3(1.00, 0.43, 0.78);
        c_sec = vec3(0.21, 0.95, 1.00);
        c_ter = vec3(1.00, 0.62, 0.27);
        c_sky_top = vec3(0.055, 0.025, 0.13);
        c_sky_hor = vec3(0.24, 0.055, 0.25);
        return vec3(0.058, 0.030, 0.11);
    } else if (mode < 4.5) {
        // Keybr Dark (calm architectural dark)
        c_pri = vec3(0.38, 0.70, 1.00);
        c_sec = vec3(0.30, 0.82, 0.67);
        c_ter = vec3(0.60, 0.55, 0.95);
        c_sky_top = vec3(0.08, 0.095, 0.125);
        c_sky_hor = vec3(0.11, 0.13, 0.175);
        return vec3(0.085, 0.098, 0.125);
    } else {
        // Keybr Light (clean studio surface)
        c_pri = vec3(0.10, 0.42, 0.84);
        c_sec = vec3(0.00, 0.56, 0.63);
        c_ter = vec3(0.77, 0.16, 0.41);
        c_sky_top = vec3(0.95, 0.96, 0.985);
        c_sky_hor = vec3(0.89, 0.92, 0.965);
        return vec3(0.95, 0.96, 0.98);
    }
}

vec3 render_scene(vec2 uv, float aspect) {
    vec3 c_pri, c_sec, c_ter, c_sky_top, c_sky_hor;
    vec3 c_base = theme_palette(u_theme_mode, c_pri, c_sec, c_ter, c_sky_top, c_sky_hor);

    // Minimal clean light mode
    if (u_theme_mode > 4.5) {
        vec3 bg = mix(c_sky_hor, c_sky_top, smoothstep(0.0, 1.0, uv.y));
        vec2 g = abs(fract(uv * vec2(26.0 * aspect, 26.0)) - 0.5);
        float line = smoothstep(0.492, 0.5, max(g.x, g.y));
        bg -= vec3(0.025) * line * u_intensity;
        return bg;
    }

    float horizon = 0.56;
    float fx = clamp(u_intensity, 0.0, 1.0);
    float energy = clamp(u_wpm_energy, 0.0, 1.0);
    float pulse = clamp(u_pulse, 0.0, 1.0);

    // Sky gradient + radial horizon glow
    float sky_t = clamp((uv.y - horizon) / (1.0 - horizon), 0.0, 1.0);
    vec3 col = mix(c_sky_hor, c_sky_top, pow(sky_t, 0.65));

    // Subtle calm mode for Keybr Dark
    if (u_theme_mode > 3.5 && u_theme_mode < 4.5) {
        vec2 p = (uv - vec2(0.5, horizon)) * vec2(aspect, 1.0);
        float rad = exp(-length(p) * 2.2) * 0.14 * fx;
        col += c_pri * rad;
        if (uv.y < horizon) {
            float depth = max(horizon - uv.y, 0.008);
            float z = 0.55 / depth;
            float x = (uv.x - 0.5) * aspect * z;
            vec2 grid = abs(fract(vec2(x, z - u_time * 0.45)) - 0.5);
            float gl = smoothstep(0.47, 0.5, max(grid.x, grid.y));
            float fade = exp(-z * 0.16);
            col += c_pri * gl * fade * 0.18 * fx;
        }
        return col;
    }

    // 1. Cyber Neural Sun / Ring hovering above the Night City horizon
    vec2 sun_p = (uv - vec2(0.5, horizon + 0.11)) * vec2(aspect, 1.0);
    float sun_r = length(sun_p);
    float sun_radius = 0.18 + 0.016 * energy + 0.010 * pulse;
    float sun_disc = smoothstep(sun_radius + 0.006, sun_radius - 0.006, sun_r);
    // Horizontal synthwave scan-cutouts inside lower sun
    float slice_mask = 1.0;
    if (sun_p.y < 0.02) {
        float bands = sin((sun_p.y * 95.0) - u_time * 1.4);
        slice_mask = smoothstep(-0.25, 0.35, bands + (sun_p.y + 0.18) * 3.0);
    }
    vec3 sun_grad = mix(c_ter, c_pri, clamp((sun_p.y + sun_radius) / (2.0 * sun_radius), 0.0, 1.0));
    col += sun_grad * sun_disc * slice_mask * 0.62 * fx;
    // Outer holographic halo + orbital ring
    float sun_halo = exp(-sun_r * 5.2) * (0.42 + 0.25 * energy + 0.22 * pulse);
    col += mix(c_ter, c_sec, 0.45) * sun_halo * fx;
    float orbit_ring = exp(-abs(sun_r - (sun_radius + 0.055)) * 120.0);
    col += c_sec * orbit_ring * 0.38 * fx;

    // 2. Procedural Night City Megastructure Skyline along horizon
    if (uv.y >= horizon - 0.002) {
        float b_col = floor(uv.x * 46.0);
        float b_rand = hash11(b_col + 17.3);
        float b_height = horizon + (0.02 + 0.17 * pow(b_rand, 1.8)) * (0.55 + 0.45 * abs(uv.x - 0.5) * 2.0);
        if (uv.y < b_height) {
            // Building silhouette dark body
            col = mix(col, c_base * 0.55, 0.88);
            // Illuminated cyber-windows
            vec2 win_uv = vec2(fract(uv.x * 46.0), (uv.y - horizon) * 62.0);
            float wx = step(0.18, fract(win_uv.x * 3.0)) * step(fract(win_uv.x * 3.0), 0.78);
            float wy = step(0.28, fract(win_uv.y)) * step(fract(win_uv.y), 0.72);
            float w_on = step(0.62, hash21(vec2(floor(win_uv.x * 3.0) + b_col * 5.0, floor(win_uv.y))));
            float flicker = 0.78 + 0.22 * sin(u_time * 3.0 + b_col * 2.1);
            vec3 win_col = mix(c_sec, c_pri, step(0.55, hash11(b_col * 3.7)));
            col += win_col * wx * wy * w_on * flicker * 0.34 * fx;
            // Rooftop beacon line
            float roof = exp(-abs(uv.y - b_height) * 420.0);
            col += mix(c_ter, c_sec, step(0.5, b_rand)) * roof * 0.55 * fx;
        }
    }

    // 3. Vertical Neon Data-Rain / Parallax Cyber Streams in upper sky
    if (uv.y > horizon) {
        float col_id = floor(uv.x * 72.0);
        float speed = 0.25 + 0.65 * hash11(col_id * 11.7) + 0.5 * energy;
        float drop_y = fract(uv.y * 2.4 + u_time * speed + hash11(col_id * 3.1));
        float streak = smoothstep(0.92, 1.0, drop_y) * smoothstep(0.45, 0.0, abs(fract(uv.x * 72.0) - 0.5));
        float rain_on = step(0.68, hash11(col_id + 5.9));
        col += c_sec * streak * rain_on * 0.36 * fx * sky_t;
    }

    // 4. True 3D Perspective Infinite Cyber-Grid Floor (accelerates with WPM!)
    if (uv.y < horizon) {
        float depth = max(horizon - uv.y, 0.004);
        float z = 0.68 / depth;
        float x = (uv.x - 0.5) * aspect * z;
        // Subtle cyber-highway curvature sway
        float curve = sin(u_time * 0.32) * 0.045 * z;
        float gx = x + curve;
        float gz = z - u_time * (0.95 + 4.4 * energy);

        // Dual-frequency perspective grid (major neon lanes + minor sub-cells)
        vec2 cell_major = abs(fract(vec2(gx * 0.55, gz * 0.55)) - 0.5);
        float fw = max(0.012, 0.008 * z);
        float line_x = smoothstep(0.5 - fw, 0.5, cell_major.x);
        float line_z = smoothstep(0.5 - fw, 0.5, cell_major.y);
        float major_grid = max(line_x, line_z);

        // Glowing center neural highway rails
        float center_rail = exp(-abs(abs(gx) - 1.55) * 4.5);

        // Travelling keystroke energy shockwave rolling from bottom toward horizon
        float wave_pos = fract(u_time * 0.85) * 14.0;
        float shock = exp(-abs(z - wave_pos) * 0.9) * (0.25 + 0.75 * pulse + 0.4 * energy);

        float dist_fade = exp(-z * 0.115);
        vec3 floor_base = mix(c_base * 0.72, c_sky_hor * 0.78, exp(-depth * 6.5));
        vec3 grid_tint = mix(c_sec, c_ter, clamp(abs(gx) * 0.14, 0.0, 1.0));
        vec3 grid_glow = grid_tint * major_grid * dist_fade * (0.72 + 0.48 * energy + 0.35 * pulse);
        vec3 rail_glow = c_pri * center_rail * dist_fade * (0.42 + 0.38 * energy);
        vec3 shock_glow = c_pri * major_grid * shock * dist_fade * 0.78;

        col = floor_base + (grid_glow + rail_glow + shock_glow) * fx;
    }

    // 5. Razor-sharp Glowing Horizon Laser Seam
    float horizon_seam = exp(-abs(uv.y - horizon) * 95.0);
    col += mix(c_sec, c_pri, 0.35 + 0.4 * pulse) * horizon_seam * (0.55 + 0.4 * energy + 0.4 * pulse) * fx;

    // 6. Subtle CRT holographic scanlines & vignette (never obstructs legibility)
    float scan = 0.965 + 0.035 * sin(uv.y * u_resolution.y * 1.15);
    col *= mix(1.0, scan, 0.55 * fx);

    float vig = 1.0 - dot((uv - 0.5) * 1.18, (uv - 0.5) * 1.18);
    col *= clamp(vig + 0.28, 0.45, 1.0);

    return col;
}

void main() {
    vec2 uv = v_uv;
    float aspect = u_resolution.x / max(u_resolution.y, 1.0);
    float glitch = clamp(u_glitch, 0.0, 1.0) * clamp(u_intensity, 0.0, 1.0);

    if (glitch > 0.01 && u_theme_mode < 3.5) {
        // Horizontal slice tear + RGB chromatic aberration on typing error
        float band = floor(uv.y * 28.0);
        float shift = (hash11(band + floor(u_time * 40.0)) - 0.5) * 0.035 * glitch;
        float ca = 0.008 * glitch;
        float r = render_scene(vec2(uv.x + shift + ca, uv.y), aspect).r;
        float g = render_scene(vec2(uv.x + shift, uv.y), aspect).g;
        float b = render_scene(vec2(uv.x + shift - ca, uv.y), aspect).b;
        vec3 col = vec3(r, g, b);
        col += vec3(0.32, 0.02, 0.08) * glitch;
        frag_color = vec4(col, 1.0);
    } else {
        vec3 col = render_scene(uv, aspect);
        frag_color = vec4(col, 1.0);
    }
}
"#;

impl CyberShaderRenderer {
    pub fn new(gl: &glow::Context) -> Result<Self, String> {
        let header = if cfg!(target_arch = "wasm32") || gl.version().is_embedded {
            "#version 300 es\nprecision highp float;\n"
        } else {
            "#version 330 core\n"
        };
        let vert_src = format!("{header}{VERT_BODY}");
        let frag_src = format!("{header}{FRAG_BODY}");

        unsafe {
            let program = gl.create_program().map_err(|e| format!("create_program: {e}"))?;

            let vs = compile_shader(gl, glow::VERTEX_SHADER, &vert_src)?;
            let fs = compile_shader(gl, glow::FRAGMENT_SHADER, &frag_src)?;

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

            let vao = gl
                .create_vertex_array()
                .map_err(|e| format!("create_vertex_array: {e}"))?;

            let u_time = gl.get_uniform_location(program, "u_time");
            let u_resolution = gl.get_uniform_location(program, "u_resolution");
            let u_wpm_energy = gl.get_uniform_location(program, "u_wpm_energy");
            let u_pulse = gl.get_uniform_location(program, "u_pulse");
            let u_glitch = gl.get_uniform_location(program, "u_glitch");
            let u_intensity = gl.get_uniform_location(program, "u_intensity");
            let u_theme_mode = gl.get_uniform_location(program, "u_theme_mode");

            Ok(Self {
                program,
                vao,
                u_time,
                u_resolution,
                u_wpm_energy,
                u_pulse,
                u_glitch,
                u_intensity,
                u_theme_mode,
            })
        }
    }

    pub fn paint(&self, gl: &glow::Context, width: f32, height: f32, u: ShaderUniforms) {
        unsafe {
            gl.use_program(Some(self.program));
            if let Some(loc) = &self.u_time {
                gl.uniform_1_f32(Some(loc), u.time);
            }
            if let Some(loc) = &self.u_resolution {
                gl.uniform_2_f32(Some(loc), width.max(1.0), height.max(1.0));
            }
            if let Some(loc) = &self.u_wpm_energy {
                gl.uniform_1_f32(Some(loc), u.wpm_energy);
            }
            if let Some(loc) = &self.u_pulse {
                gl.uniform_1_f32(Some(loc), u.keystroke_pulse);
            }
            if let Some(loc) = &self.u_glitch {
                gl.uniform_1_f32(Some(loc), u.error_glitch);
            }
            if let Some(loc) = &self.u_intensity {
                gl.uniform_1_f32(Some(loc), u.intensity);
            }
            if let Some(loc) = &self.u_theme_mode {
                gl.uniform_1_f32(Some(loc), u.theme_mode);
            }
            gl.bind_vertex_array(Some(self.vao));
            gl.draw_arrays(glow::TRIANGLES, 0, 3);
            gl.bind_vertex_array(None);
            gl.use_program(None);
        }
    }

    pub fn destroy(&self, gl: &glow::Context) {
        unsafe {
            gl.delete_program(self.program);
            gl.delete_vertex_array(self.vao);
        }
    }
}

unsafe fn compile_shader(
    gl: &glow::Context,
    shader_type: u32,
    src: &str,
) -> Result<glow::Shader, String> {
    unsafe {
        let shader = gl
            .create_shader(shader_type)
            .map_err(|e| format!("create_shader: {e}"))?;
        gl.shader_source(shader, src);
        gl.compile_shader(shader);
        if !gl.get_shader_compile_status(shader) {
            let log = gl.get_shader_info_log(shader);
            gl.delete_shader(shader);
            return Err(format!("shader compile error: {log}"));
        }
        Ok(shader)
    }
}

/// Schedule the GPU cyberpunk backdrop shader over `rect` inside `painter`.
pub fn paint_cyber_backdrop(
    painter: &egui::Painter,
    rect: egui::Rect,
    renderer: &Arc<Mutex<Option<CyberShaderRenderer>>>,
    uniforms: ShaderUniforms,
) {
    let renderer_ref = Arc::clone(renderer);
    let callback = egui_glow::CallbackFn::new(move |info, painter| {
        if let Ok(guard) = renderer_ref.lock() {
            if let Some(ref shader) = *guard {
                let vp = info.viewport_in_pixels();
                shader.paint(
                    painter.gl(),
                    vp.width_px as f32,
                    vp.height_px as f32,
                    uniforms,
                );
            }
        }
    });
    painter.add(egui::PaintCallback {
        rect,
        callback: Arc::new(callback),
    });
}
