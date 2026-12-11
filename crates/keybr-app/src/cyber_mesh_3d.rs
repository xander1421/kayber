//! Real-time hardware-depth-buffered 3D GPU Polyhedral Mesh Engine (OpenGL 3.3 Core + WebGL2 300 es).
//!
//! Procedurally generates watertight 3D beveled CAD-style meshes in pure Rust (inspired by
//! pure-Rust polyhedral modeling engines):
//! - Chamfered brushed-titanium Cyberpunk 2077 cyberdeck enclosure with angled wrist lip,
//!   recessed matte switch plate, and glowing neon accent conduits
//! - 61 individually articulated 3D sculpted mechanical keycaps with tapered lower skirts,
//!   4-way chamfered top bevels, concave sculpted top dish, and glowing under-switch diffuser collars
//! - Single-draw-call hardware GPU rendering with real Z-buffer (`GL_DEPTH_TEST`), per-vertex 3D normals,
//!   Blinn-Phong metallic specular + Fresnel neon rim lighting, and real-time dynamic 3D point lights
//!   that physically illuminate neighboring keycaps on every keystroke!

use std::sync::{Arc, Mutex};

use glow::HasContext;
use keybr_engine::keyboard::KeyboardLayout;

/// Packed GPU vertex (`9 floats = 36 bytes`):
/// `pos (3)`, `normal (3)`, `part_meta (3)` where:
/// - `part_meta.x` = `key_index` (`0..63` for keycaps, `-1.0` chassis metal, `-2.0` recessed PCB plate, `-3.0` neon rail)
/// - `part_meta.y` = `surface_flag` (`0.0` skirt, `1.0` chamfer bevel, `2.0` sculpted top dish, `3.0` RGB diffuser collar)
/// - `part_meta.z` = `material_roughness`
#[repr(C)]
#[derive(Debug, Clone, Copy)]
struct MeshVertex {
    pos: [f32; 3],
    normal: [f32; 3],
    meta: [f32; 3],
}

/// Per-frame GPU uniform bundle driving all 61 3D articulated keycaps + dynamic 3D point lights.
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
    /// Active dynamic 3D point light over target/struck key: `(x, y, z, intensity)`
    pub dyn_light_pos: [f32; 4],
    pub dyn_light_col: [f32; 3],
    /// Expanding 3D shockwave ring: `(origin_x, origin_z, radius, alpha)`
    pub shockwave: [f32; 4],
    /// Per-key physical depression `[0.0..1.0]`
    pub key_depth: [f32; 64],
    /// Per-key emissive glow intensity `[0.0..1.5]`
    pub key_glow: [f32; 64],
    /// Per-key RGB tint packed as `[r, g, b, 0]` (`vec4[64]`)
    pub key_tint: [[f32; 4]; 64],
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
            chassis_col: [0.06, 0.08, 0.14],
            accent_pri: [0.99, 0.93, 0.04],
            accent_sec: [0.0, 0.94, 1.0],
            accent_ter: [1.0, 0.16, 0.43],
            dyn_light_pos: [0.0, 1.6, 0.0, 0.0],
            dyn_light_col: [0.0, 0.94, 1.0],
            shockwave: [0.0, 0.0, 0.0, 0.0],
            key_depth: [0.0; 64],
            key_glow: [0.0; 64],
            key_tint: [[0.14, 0.19, 0.30, 1.0]; 64],
        }
    }
}

pub struct CyberMesh3DRenderer {
    program: glow::Program,
    vao: glow::VertexArray,
    vbo: glow::Buffer,
    vertex_count: i32,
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
}

const MESH_VERT_BODY: &str = r#"
layout(location = 0) in vec3 a_pos;
layout(location = 1) in vec3 a_normal;
layout(location = 2) in vec3 a_meta;

uniform mat4 u_mvp;
uniform float u_key_depth[64];

out vec3 v_world_pos;
out vec3 v_normal;
out vec3 v_meta;

void main() {
    vec3 p = a_pos;
    int kid = int(floor(a_meta.x + 0.5));
    // Articulate mechanical keycap parts (skirt, bevel, dish) on GPU; diffuser collar stays seated on PCB
    if (kid >= 0 && kid < 64 && a_meta.y < 2.5) {
        p.y -= clamp(u_key_depth[kid], -0.05, 1.15) * 0.25;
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
uniform float u_key_glow[64];
uniform vec4 u_key_tint[64];

void main() {
    vec3 N = normalize(v_normal);
    vec3 V = normalize(u_eye_pos - v_world_pos);
    float fx = clamp(u_fx_intensity, 0.0, 1.0);

    int kid = int(floor(v_meta.x + 0.5));
    float part = v_meta.y;
    float rough = clamp(v_meta.z, 0.08, 0.95);

    vec3 albedo = u_chassis_col;
    vec3 emissive = vec3(0.0);
    float metallic = 0.35;

    if (kid == -1) {
        // Chamfered brushed-titanium cyberdeck chassis with subtle micro-grain
        float grain = sin(v_world_pos.x * 58.0 + sin(v_world_pos.z * 9.0)) * 0.015;
        albedo = u_chassis_col + vec3(grain);
        metallic = 0.62;
        // Subtle glowing bezel edge highlight
        if (part > 0.5) {
            emissive += mix(u_accent_sec, u_accent_pri, u_wpm_energy * 0.45) * 0.18 * fx;
        }
    } else if (kid == -2) {
        // Recessed matte carbon PCB plate under switches
        albedo = u_chassis_col * 0.45;
        metallic = 0.15;
        // Subtle cyber circuit grid etched into the switch plate
        vec2 g = abs(fract(v_world_pos.xz * 2.0) - 0.5);
        float trace = smoothstep(0.46, 0.5, max(g.x, g.y));
        emissive += u_accent_sec * trace * 0.10 * fx;
    } else if (kid == -3) {
        // Glowing neon chassis lightbars & side capacitor strips
        float pulse = 0.72 + 0.28 * sin(u_time * (3.2 + u_wpm_energy * 5.0) + v_world_pos.x * 0.6);
        vec3 rail = (part > 0.5) ? u_accent_pri : mix(u_accent_sec, u_accent_pri, u_wpm_energy);
        frag_color = vec4(rail * (0.95 + 0.45 * pulse), 1.0);
        return;
    } else if (kid >= 0 && kid < 64) {
        vec3 ktint = u_key_tint[kid].rgb;
        float kglow = u_key_glow[kid];
        if (part > 2.5) {
            // Translucent under-switch RGB polycarbonate diffuser collar
            float ring_e = 0.16 + kglow * 1.15;
            vec3 collar = mix(ktint, u_accent_sec, 0.25) * ring_e;
            frag_color = vec4(collar, 1.0);
            return;
        } else if (part > 1.5) {
            // Concave sculpted top dish of mechanical keycap
            albedo = ktint;
            metallic = 0.22;
            emissive += ktint * (kglow * 0.34 * fx);
        } else if (part > 0.5) {
            // 4-way chamfered bevel rim (catches crisp studio & neon specular!)
            albedo = mix(ktint, u_accent_sec, 0.12);
            metallic = 0.52;
            emissive += mix(ktint, u_accent_sec, 0.35) * (0.08 + kglow * 0.52) * fx;
        } else {
            // Tapered lower mechanical skirt
            albedo = ktint * 0.62;
            metallic = 0.28;
            emissive += ktint * (kglow * 0.22 * fx);
        }
    }

    // Dual-key studio + cyberpunk neon directional lighting
    vec3 L_key = normalize(vec3(-0.45, 0.85, 0.55));
    vec3 L_rim = normalize(vec3(0.65, 0.48, -0.75));
    vec3 C_key = (u_is_light > 0.5) ? vec3(1.0, 0.99, 0.96) : vec3(0.86, 0.94, 1.0);
    vec3 C_rim = mix(u_accent_ter, u_accent_sec, 0.55) * (0.65 + 0.45 * fx);

    float diff_key = max(dot(N, L_key), 0.0);
    float diff_rim = max(dot(N, L_rim), 0.0);

    vec3 H_key = normalize(L_key + V);
    vec3 H_rim = normalize(L_rim + V);
    float shininess = mix(96.0, 14.0, rough);
    float spec_key = pow(max(dot(N, H_key), 0.0), shininess) * mix(0.28, 0.85, metallic);
    float spec_rim = pow(max(dot(N, H_rim), 0.0), shininess * 0.6) * 0.55;

    // Fresnel metallic grazing edge sheen
    float fresnel = pow(1.0 - max(dot(N, V), 0.0), 3.0);
    vec3 rim_fresnel = mix(u_accent_sec, u_accent_pri, u_wpm_energy * 0.5) * fresnel * (0.38 * fx) * (1.0 - u_is_light * 0.75);

    // Dynamic 3D Point Light hovering above active/struck key!
    vec3 dyn_contrib = vec3(0.0);
    if (u_dyn_light_pos.w > 0.01) {
        vec3 to_l = u_dyn_light_pos.xyz - v_world_pos;
        float dist = length(to_l);
        vec3 L_dyn = to_l / max(dist, 0.001);
        float atten = u_dyn_light_pos.w / (1.0 + 0.28 * dist * dist);
        float d_dyn = max(dot(N, L_dyn), 0.0);
        vec3 H_dyn = normalize(L_dyn + V);
        float s_dyn = pow(max(dot(N, H_dyn), 0.0), 36.0) * 0.75;
        dyn_contrib = u_dyn_light_col * (albedo * d_dyn * 1.45 + vec3(s_dyn)) * atten;
    }

    // Expanding 3D energy shockwave sweeping across real 3D geometry
    if (u_shockwave.w > 0.01 && fx > 0.05) {
        float d_wave = abs(length(v_world_pos.xz - u_shockwave.xy) - u_shockwave.z);
        float ring = smoothstep(0.65, 0.0, d_wave) * u_shockwave.w * fx;
        emissive += mix(u_accent_sec, u_accent_pri, 0.5) * ring * 0.65;
    }

    vec3 ambient = albedo * ((u_is_light > 0.5) ? 0.58 : 0.34);
    vec3 col = ambient
        + albedo * (C_key * diff_key * 0.92 + C_rim * diff_rim * 0.42)
        + C_key * spec_key
        + C_rim * spec_rim * (1.0 - u_is_light * 0.65)
        + rim_fresnel
        + dyn_contrib
        + emissive;

    // Gentle Reinhard filmic highlight compression so bright neon stays crisp
    col = col / (col + vec3(0.45)) * 1.38;
    frag_color = vec4(clamp(col, 0.0, 1.0), 1.0);
}
"#;

impl CyberMesh3DRenderer {
    pub fn new(gl: &glow::Context, layout: &KeyboardLayout) -> Result<Self, String> {
        let header = if cfg!(target_arch = "wasm32") || gl.version().is_embedded {
            "#version 300 es\nprecision highp float;\n"
        } else {
            "#version 330 core\n"
        };
        let vert_src = format!("{header}{MESH_VERT_BODY}");
        let frag_src = format!("{header}{MESH_FRAG_BODY}");

        let vertices = build_cyberdeck_polyhedral_mesh(layout);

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

            let raw_bytes = core::slice::from_raw_parts(
                vertices.as_ptr() as *const u8,
                vertices.len() * core::mem::size_of::<MeshVertex>(),
            );
            gl.buffer_data_u8_slice(glow::ARRAY_BUFFER, raw_bytes, glow::STATIC_DRAW);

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
                program,
                vao,
                vbo,
                vertex_count: vertices.len() as i32,
            })
        }
    }

    pub fn paint(&self, gl: &glow::Context, u: &DeckMeshUniforms) {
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
            if let Some(loc) = &self.u_key_glow {
                gl.uniform_1_f32_slice(Some(loc), &u.key_glow);
            }
            if let Some(loc) = &self.u_key_tint {
                let flat: &[f32] = core::slice::from_raw_parts(u.key_tint.as_ptr() as *const f32, 64 * 4);
                gl.uniform_4_f32_slice(Some(loc), flat);
            }

            gl.bind_vertex_array(Some(self.vao));
            gl.draw_arrays(glow::TRIANGLES, 0, self.vertex_count);
            gl.bind_vertex_array(None);
            gl.use_program(None);

            // Restore clean egui_glow state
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

/// Schedule the real 3D hardware-depth-buffered cyberdeck mesh pass inside `rect`.
pub fn paint_cyber_mesh_3d(
    painter: &egui::Painter,
    rect: egui::Rect,
    renderer: &Arc<Mutex<Option<CyberMesh3DRenderer>>>,
    uniforms: DeckMeshUniforms,
) {
    let renderer_ref = Arc::clone(renderer);
    let callback = egui_glow::CallbackFn::new(move |_info, painter| {
        if let Ok(guard) = renderer_ref.lock() {
            if let Some(ref mesh) = *guard {
                mesh.paint(painter.gl(), &uniforms);
            }
        }
    });
    painter.add(egui::PaintCallback {
        rect,
        callback: Arc::new(callback),
    });
}

// -----------------------------------------------------------------------------
// Pure-Rust Procedural Polyhedral 3D Mesh Builder (Beveled CAD Geometry!)
// -----------------------------------------------------------------------------

fn build_cyberdeck_polyhedral_mesh(layout: &KeyboardLayout) -> Vec<MeshVertex> {
    let mut verts = Vec::with_capacity(28_000);

    // 1. Chamfered brushed-titanium Cyberpunk 2077 cyberdeck outer frame
    // Main lower deck body (-7.96..7.96, y: -0.56..-0.02, z: -2.92..2.94)
    push_chamfered_prism(
        &mut verts,
        -7.96, 7.96,
        -0.56, -0.02,
        -2.92, 2.94,
        0.16, 0.12,
        [-1.0, 0.0, 0.32],
        [-1.0, 1.0, 0.18],
    );

    // Four raised perimeter bezel rails forming a real recessed mechanical switch cavity!
    // Back bezel rail
    push_chamfered_prism(
        &mut verts,
        -7.92, 7.92, -0.04, 0.18, -2.90, -2.54, 0.06, 0.05,
        [-1.0, 0.0, 0.30], [-1.0, 1.0, 0.16],
    );
    // Front wrist-lip bezel rail (slightly lower angled profile)
    push_chamfered_prism(
        &mut verts,
        -7.92, 7.92, -0.04, 0.12, 2.54, 2.92, 0.06, 0.05,
        [-1.0, 0.0, 0.30], [-1.0, 1.0, 0.16],
    );
    // Left wing bezel rail
    push_chamfered_prism(
        &mut verts,
        -7.92, -7.54, -0.04, 0.16, -2.56, 2.56, 0.05, 0.05,
        [-1.0, 0.0, 0.30], [-1.0, 1.0, 0.16],
    );
    // Right wing bezel rail
    push_chamfered_prism(
        &mut verts,
        7.54, 7.92, -0.04, 0.16, -2.56, 2.56, 0.05, 0.05,
        [-1.0, 0.0, 0.30], [-1.0, 1.0, 0.16],
    );

    // 2. Recessed matte carbon PCB switch plate sitting inside the bezel well
    push_box(
        &mut verts,
        -7.55, 7.55,
        -0.06, 0.01,
        -2.55, 2.55,
        [-2.0, 0.0, 0.85],
    );

    // 3. Glowing neon front lightbar & dual side energy capacitor conduits
    push_box(
        &mut verts,
        -7.55, 7.55,
        -0.32, -0.22,
        2.92, 2.99,
        [-3.0, 0.0, 0.1],
    );
    push_box(
        &mut verts,
        -8.02, -7.95,
        -0.28, -0.18,
        -2.20, 2.20,
        [-3.0, 1.0, 0.1],
    );
    push_box(
        &mut verts,
        7.95, 8.02,
        -0.28, -0.18,
        -2.20, 2.20,
        [-3.0, 1.0, 0.1],
    );

    // 4. All 61 individually articulated 3D Sculpted Beveled Mechanical Keycaps!
    for key in &layout.keys {
        let kid = key.index as f32;
        let gap = 0.068;
        let x0 = key.x - 7.5 + gap;
        let x1 = key.x + key.width - 7.5 - gap;
        let z0 = key.y - 2.5 + gap;
        let z1 = key.y + key.height - 2.5 - gap;

        // Translucent RGB under-switch diffuser collar seated on PCB plate
        push_box(
            &mut verts,
            x0 + 0.03, x1 - 0.03,
            0.01, 0.085,
            z0 + 0.03, z1 - 0.03,
            [kid, 3.0, 0.25],
        );

        // Sculpted mechanical keycap:
        // Tier A: Tapered lower skirt (`y: 0.07 -> 0.34`, inset `0.0 -> 0.075`)
        // Tier B: 4-way chamfered top bevel (`y: 0.34 -> 0.42`, inset `0.075 -> 0.125`)
        // Tier C: Concave spherical-dish sculpted top surface (4-quad recessed center at `y = 0.395`!)
        push_sculpted_keycap(&mut verts, x0, x1, z0, z1, kid);
    }

    verts
}

/// Build one sculpted mechanical keycap with tapered skirt, 4-way bevel rim, and concave finger dish.
fn push_sculpted_keycap(verts: &mut Vec<MeshVertex>, x0: f32, x1: f32, z0: f32, z1: f32, kid: f32) {
    let y_bot = 0.075;
    let y_mid = 0.345;
    let y_top = 0.425;
    let y_dish = 0.392; // Subtle ergonomic spherical finger dish

    let ins_mid = 0.072;
    let ins_top = 0.122;

    let b = [
        [x0, y_bot, z0],
        [x1, y_bot, z0],
        [x1, y_bot, z1],
        [x0, y_bot, z1],
    ];
    let m = [
        [x0 + ins_mid, y_mid, z0 + ins_mid],
        [x1 - ins_mid, y_mid, z0 + ins_mid],
        [x1 - ins_mid, y_mid, z1 - ins_mid],
        [x0 + ins_mid, y_mid, z1 - ins_mid],
    ];
    let t = [
        [x0 + ins_top, y_top, z0 + ins_top],
        [x1 - ins_top, y_top, z0 + ins_top],
        [x1 - ins_top, y_top, z1 - ins_top],
        [x0 + ins_top, y_top, z1 - ins_top],
    ];
    let center = [(x0 + x1) * 0.5, y_dish, (z0 + z1) * 0.5];

    let meta_skirt = [kid, 0.0, 0.52];
    let meta_bevel = [kid, 1.0, 0.18];
    let meta_dish = [kid, 2.0, 0.34];

    // 4 tapered lower skirt faces (outward CCW winding!)
    // Back (-Z): b[1], b[0], m[0], m[1]
    push_quad_flat(verts, b[1], b[0], m[0], m[1], meta_skirt);
    // Right (+X): b[2], b[1], m[1], m[2]
    push_quad_flat(verts, b[2], b[1], m[1], m[2], meta_skirt);
    // Front (+Z): b[3], b[2], m[2], m[3]
    push_quad_flat(verts, b[3], b[2], m[2], m[3], meta_skirt);
    // Left (-X): b[0], b[3], m[3], m[0]
    push_quad_flat(verts, b[0], b[3], m[3], m[0], meta_skirt);

    // 4 crisp chamfer bevel faces connecting skirt to top rim
    push_quad_flat(verts, m[1], m[0], t[0], t[1], meta_bevel);
    push_quad_flat(verts, m[2], m[1], t[1], t[2], meta_bevel);
    push_quad_flat(verts, m[3], m[2], t[2], t[3], meta_bevel);
    push_quad_flat(verts, m[0], m[3], t[3], t[0], meta_bevel);

    // Sculpted concave finger dish (4 triangles meeting at gently recessed center with smooth normals!)
    // Smooth outward normals tilt slightly inward toward the dish center for rich specular roll-off
    let n_c = [0.0, 1.0, 0.0];
    let n0 = normalize3([0.14, 0.98, 0.14]);
    let n1 = normalize3([-0.14, 0.98, 0.14]);
    let n2 = normalize3([-0.14, 0.98, -0.14]);
    let n3 = normalize3([0.14, 0.98, -0.14]);

    // Top view CCW around +Y: t[0](-x,-z) -> t[3](-x,+z) -> t[2](+x,+z) -> t[1](+x,-z)
    push_tri_smooth(verts, t[0], t[3], center, n0, n3, n_c, meta_dish);
    push_tri_smooth(verts, t[3], t[2], center, n3, n2, n_c, meta_dish);
    push_tri_smooth(verts, t[2], t[1], center, n2, n1, n_c, meta_dish);
    push_tri_smooth(verts, t[1], t[0], center, n1, n0, n_c, meta_dish);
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
    // Sides
    push_quad_flat(verts, b[1], b[0], m[0], m[1], meta_body);
    push_quad_flat(verts, b[2], b[1], m[1], m[2], meta_body);
    push_quad_flat(verts, b[3], b[2], m[2], m[3], meta_body);
    push_quad_flat(verts, b[0], b[3], m[3], m[0], meta_body);
    // Bevels
    push_quad_flat(verts, m[1], m[0], t[0], t[1], meta_bevel);
    push_quad_flat(verts, m[2], m[1], t[1], t[2], meta_bevel);
    push_quad_flat(verts, m[3], m[2], t[2], t[3], meta_bevel);
    push_quad_flat(verts, m[0], m[3], t[3], t[0], meta_bevel);
    // Top face (+Y)
    push_quad_flat(verts, t[0], t[3], t[2], t[1], meta_body);
    // Bottom face (-Y)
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
    push_quad_flat(verts, b[1], b[0], t[0], t[1], meta); // -Z
    push_quad_flat(verts, b[2], b[1], t[1], t[2], meta); // +X
    push_quad_flat(verts, b[3], b[2], t[2], t[3], meta); // +Z
    push_quad_flat(verts, b[0], b[3], t[3], t[0], meta); // -X
    push_quad_flat(verts, t[0], t[3], t[2], t[1], meta); // +Y
    push_quad_flat(verts, b[0], b[1], b[2], b[3], meta); // -Y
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

// -----------------------------------------------------------------------------
// Exact Column-Major OpenGL 4x4 Matrix Math (shared by GPU shader & 2D HUD overlay!)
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

/// Project a world-space 3D point into `egui::Pos2` using the EXACT same OpenGL `mvp` matrix!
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
