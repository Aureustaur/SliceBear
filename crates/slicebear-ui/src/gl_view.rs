//! Hardware-accelerated OpenGL (`glow`) 3D toolpath renderer.
//!
//! Each extruded G-code move is uploaded once as a compact 36-byte GPU instance and drawn
//! as a shaded 6-sided filament bead with hardware depth buffering and 4x MSAA. Orbiting,
//! zooming, and scrubbing the layer slider require zero CPU re-rasterization or buffer
//! re-uploads.

use std::sync::{Arc, Mutex};

use eframe::egui::{self, Color32, Rect};
use eframe::glow::{self, HasContext};
use slicebear_core::placement::PackedPart;
use slicebear_core::{Machine, PaintKind};

use crate::preview::{
    candidate_face_planes, draw_bed_plate_3d, draw_envelope_3d, draw_part_footprints_3d,
    outside_point, overhang_heatmap_color, plane_bucket, project_mesh_point, vertex_out_of_bed,
    BedShape, FaceOverlay, PreviewColor, ToolpathPreview,
};

/// Packed GPU instance for one extruded toolpath segment (36 bytes).
#[repr(C)]
#[derive(Clone, Copy)]
struct BeadInstance {
    a: [f32; 3],
    b: [f32; 3],
    wh: [f32; 2],
    color: [u8; 4],
}

/// Vertex of the unit 6-sided filament bead cross-section.
/// `local = [u_along (0 or 1), v_side (-0.5..0.5), w_up (-1..0)]`
/// `normal_lu = [side_normal, up_normal]`
#[repr(C)]
#[derive(Clone, Copy)]
struct UnitVertex {
    local: [f32; 3],
    normal_lu: [f32; 2],
}

fn build_unit_bead() -> Vec<UnitVertex> {
    // 6-sided rounded filament cross-section in (v_side, w_up).
    const PROFILE: [[f32; 2]; 6] = [
        [-0.30, 0.00],  // top-left
        [0.30, 0.00],   // top-right
        [0.50, -0.50],  // mid-right
        [0.30, -1.00],  // bot-right
        [-0.30, -1.00], // bot-left
        [-0.50, -0.50], // mid-left
    ];
    let mut verts = Vec::with_capacity(36);
    for i in 0..6 {
        let p0 = PROFILE[i];
        let p1 = PROFILE[(i + 1) % 6];
        // Outward normal in (v, w) plane (clockwise profile -> outward is (-dw, dv)).
        let dv = p1[0] - p0[0];
        let dw = p1[1] - p0[1];
        let mut nv = -dw;
        let mut nw = dv;
        let len = (nv * nv + nw * nw).sqrt().max(1e-6);
        nv /= len;
        nw /= len;
        let n = [nv, nw];
        let v00 = UnitVertex {
            local: [0.0, p0[0], p0[1]],
            normal_lu: n,
        };
        let v01 = UnitVertex {
            local: [0.0, p1[0], p1[1]],
            normal_lu: n,
        };
        let v10 = UnitVertex {
            local: [1.0, p0[0], p0[1]],
            normal_lu: n,
        };
        let v11 = UnitVertex {
            local: [1.0, p1[0], p1[1]],
            normal_lu: n,
        };
        verts.push(v00);
        verts.push(v10);
        verts.push(v11);
        verts.push(v00);
        verts.push(v11);
        verts.push(v01);
    }
    verts
}

const VERTEX_SHADER: &str = r#"#version 330 core
layout(location = 0) in vec3 a_local;
layout(location = 1) in vec2 a_normal_lu;
layout(location = 2) in vec3 i_a;
layout(location = 3) in vec3 i_b;
layout(location = 4) in vec2 i_wh;
layout(location = 5) in vec4 i_color;

uniform vec2 u_center;
uniform vec2 u_yaw_sc;   // (sin(yaw), cos(yaw))
uniform vec2 u_pitch_sc; // (sin(pitch), cos(pitch))
uniform float u_scale;
uniform vec2 u_pan;
uniform vec2 u_half_size;
uniform float u_depth_range;

out vec3 v_normal;
out vec3 v_color;
out float v_w_local;

void main() {
    vec2 d = i_b.xy - i_a.xy;
    float seg_len = length(d);
    vec2 tangent = seg_len > 1e-5 ? (d / seg_len) : vec2(1.0, 0.0);
    vec2 side = vec2(-tangent.y, tangent.x);

    // Slight endpoint extension closes hairline gaps at polygon corners.
    float ext = i_wh.x * 0.24;
    vec3 base_pos = mix(i_a, i_b, a_local.x);
    base_pos.xy += tangent * ((a_local.x * 2.0 - 1.0) * ext);
    vec3 world = base_pos + vec3(side * (a_local.y * i_wh.x), a_local.z * i_wh.y);

    vec3 world_n = normalize(vec3(side * a_normal_lu.x, a_normal_lu.y));

    float x = world.x - u_center.x;
    float y = world.y - u_center.y;
    float z = world.z;

    float sy = u_yaw_sc.x;
    float cy = u_yaw_sc.y;
    float sp = u_pitch_sc.x;
    float cp = u_pitch_sc.y;

    float rx = x * cy - y * sy;
    float ry = x * sy + y * cy;
    float py = ry * cp + z * sp;
    float depth = z * cp - ry * sp;

    float ndc_x = (rx * u_scale + u_pan.x) / max(u_half_size.x, 1.0);
    float ndc_y = (py * u_scale - u_pan.y) / max(u_half_size.y, 1.0);
    float ndc_z = clamp(-depth / u_depth_range, -0.999, 0.999);

    gl_Position = vec4(ndc_x, ndc_y, ndc_z, 1.0);
    v_normal = world_n;
    v_color = i_color.rgb;
    v_w_local = a_local.z;
}
"#;

const FRAGMENT_SHADER: &str = r#"#version 330 core
in vec3 v_normal;
in vec3 v_color;
in float v_w_local;

uniform vec3 u_key_light;
uniform vec3 u_fill_light;
uniform vec3 u_view_dir;

out vec4 o_color;

void main() {
    vec3 n = normalize(v_normal);
    float key = max(dot(n, u_key_light), 0.0);
    float fill = max(dot(n, u_fill_light), 0.0);
    vec3 half_vec = normalize(u_key_light + u_view_dir);
    float spec = pow(max(dot(n, half_vec), 0.0), 28.0) * 0.24;
    float rim = pow(1.0 - max(dot(n, u_view_dir), 0.0), 2.5) * 0.14;

    // Subtle crevice darkening near the bottom of each bead makes individual
    // layer lines read like real stacked filament.
    float layer_ao = mix(0.74, 1.04, clamp(1.0 + v_w_local, 0.0, 1.0));
    float shade = (0.30 + 0.58 * key + 0.20 * fill + rim) * layer_ao;

    vec3 rgb = v_color * shade + vec3(spec);
    o_color = vec4(clamp(rgb, 0.0, 1.0), 1.0);
}
"#;

struct GlState {
    program: glow::Program,
    vao: glow::VertexArray,
    unit_vbo: glow::Buffer,
    instance_vbo: glow::Buffer,
    unit_vertex_count: i32,
    uploaded_generation: u64,
    uploaded_color_mode: Option<PreviewColor>,
    layer_end_instance: Vec<i32>,
    pending_instances: Option<(u64, PreviewColor, Vec<BeadInstance>, Vec<i32>)>,
}

/// Persistent GPU renderer for 3D toolpath beads.
#[derive(Clone)]
pub struct ToolpathGlRenderer {
    state: Arc<Mutex<GlState>>,
}

impl ToolpathGlRenderer {
    pub fn new(gl: &glow::Context) -> Option<Self> {
        unsafe {
            let program = compile_program(gl, VERTEX_SHADER, FRAGMENT_SHADER)?;
            let vao = gl.create_vertex_array().ok()?;
            let unit_vbo = gl.create_buffer().ok()?;
            let instance_vbo = gl.create_buffer().ok()?;

            let unit = build_unit_bead();
            let unit_vertex_count = unit.len() as i32;

            gl.bind_vertex_array(Some(vao));

            // Unit bead geometry (per-vertex attributes 0 and 1).
            gl.bind_buffer(glow::ARRAY_BUFFER, Some(unit_vbo));
            gl.buffer_data_u8_slice(glow::ARRAY_BUFFER, slice_as_bytes(&unit), glow::STATIC_DRAW);
            let unit_stride = std::mem::size_of::<UnitVertex>() as i32;
            gl.enable_vertex_attrib_array(0);
            gl.vertex_attrib_pointer_f32(0, 3, glow::FLOAT, false, unit_stride, 0);
            gl.enable_vertex_attrib_array(1);
            gl.vertex_attrib_pointer_f32(1, 2, glow::FLOAT, false, unit_stride, 12);

            // Per-instance bead attributes (2..=5).
            gl.bind_buffer(glow::ARRAY_BUFFER, Some(instance_vbo));
            let inst_stride = std::mem::size_of::<BeadInstance>() as i32;
            gl.enable_vertex_attrib_array(2);
            gl.vertex_attrib_pointer_f32(2, 3, glow::FLOAT, false, inst_stride, 0);
            gl.vertex_attrib_divisor(2, 1);

            gl.enable_vertex_attrib_array(3);
            gl.vertex_attrib_pointer_f32(3, 3, glow::FLOAT, false, inst_stride, 12);
            gl.vertex_attrib_divisor(3, 1);

            gl.enable_vertex_attrib_array(4);
            gl.vertex_attrib_pointer_f32(4, 2, glow::FLOAT, false, inst_stride, 24);
            gl.vertex_attrib_divisor(4, 1);

            gl.enable_vertex_attrib_array(5);
            gl.vertex_attrib_pointer_f32(5, 4, glow::UNSIGNED_BYTE, true, inst_stride, 32);
            gl.vertex_attrib_divisor(5, 1);

            gl.bind_vertex_array(None);
            gl.bind_buffer(glow::ARRAY_BUFFER, None);

            Some(Self {
                state: Arc::new(Mutex::new(GlState {
                    program,
                    vao,
                    unit_vbo,
                    instance_vbo,
                    unit_vertex_count,
                    uploaded_generation: 0,
                    uploaded_color_mode: None,
                    layer_end_instance: Vec::new(),
                    pending_instances: None,
                })),
            })
        }
    }

    /// Prepare instance buffer data when a new slice or colour mode arrives.
    pub fn sync_preview(
        &self,
        generation: u64,
        preview: &ToolpathPreview,
        color_mode: PreviewColor,
    ) {
        let guard = self.state.lock().unwrap();
        let already_current = guard.uploaded_generation == generation
            && guard.uploaded_color_mode == Some(color_mode);
        let already_pending = guard
            .pending_instances
            .as_ref()
            .is_some_and(|(gen, mode, _, _)| *gen == generation && *mode == color_mode);
        if already_current || already_pending {
            return;
        }
        drop(guard);

        let total_segments: usize = preview
            .layers
            .iter()
            .map(|l| l.segments.iter().filter(|s| s.extruding).count())
            .sum();
        let mut instances = Vec::with_capacity(total_segments);
        let mut layer_end_instance = Vec::with_capacity(preview.layers.len());
        let ceiling = preview.flow_limit_mm3_s as f32;
        let mut prev_z = 0.0_f64;

        let (min_h, max_h) = preview.layer_height_range_mm;
        for (layer_idx, layer) in preview.layers.iter().enumerate() {
            let dz = if layer_idx == 0 {
                layer.z.clamp(0.10, 0.35)
            } else {
                (layer.z - prev_z).clamp(0.06, 0.35)
            };
            prev_z = layer.z;
            let z = layer.z as f32;
            let h = dz as f32;
            let height_color = crate::preview::layer_height_colour(h, min_h, max_h);
            for seg in &layer.segments {
                if !seg.extruding {
                    continue;
                }
                let color = if color_mode == PreviewColor::LayerHeight {
                    height_color
                } else {
                    seg.colour(color_mode, ceiling).0
                };
                let width = if seg.support { 0.42 } else { 0.45 };
                instances.push(BeadInstance {
                    a: [seg.a[0] as f32, seg.a[1] as f32, z],
                    b: [seg.b[0] as f32, seg.b[1] as f32, z],
                    wh: [width, h],
                    color: [color.r(), color.g(), color.b(), 255],
                });
            }
            layer_end_instance.push(instances.len() as i32);
        }

        let mut guard = self.state.lock().unwrap();
        guard.pending_instances = Some((generation, color_mode, instances, layer_end_instance));
    }

    /// Schedule the hardware-accelerated 3D toolpath draw inside `rect`.
    #[allow(clippy::too_many_arguments)]
    pub fn paint(
        &self,
        painter: &egui::Painter,
        rect: Rect,
        bed: BedShape,
        layer: usize,
        yaw: f32,
        pitch: f32,
        zoom: f32,
        pan: egui::Vec2,
    ) {
        let (bed_min, bed_dims) = match bed {
            BedShape::Box {
                width_mm,
                height_mm,
            } => ([0.0, 0.0], [width_mm, height_mm]),
            BedShape::Delta { radius_mm } => {
                ([-radius_mm, -radius_mm], [2.0 * radius_mm, 2.0 * radius_mm])
            }
        };
        let center = [
            (bed_min[0] + bed_dims[0] * 0.5) as f32,
            (bed_min[1] + bed_dims[1] * 0.5) as f32,
        ];
        let extent = bed_dims[0].max(bed_dims[1]) as f32;
        let scale = (rect.width().min(rect.height()) * 0.68 / extent.max(1.0)) * zoom;
        let half_size = [rect.width() * 0.5, rect.height() * 0.5];
        let pan_arr = [pan.x, pan.y];
        let depth_range = (extent * 4.0).max(1000.0);

        let (sy, cy) = yaw.sin_cos();
        let (sp, cp) = pitch.sin_cos();
        let screen_right = [cy, -sy, 0.0];
        let screen_up = [sy * cp, cy * cp, sp];
        let to_viewer = [-sy * sp, -cy * sp, cp];
        let key_light = normalize3([
            -0.45 * screen_right[0] + 0.55 * screen_up[0] + 0.70 * to_viewer[0],
            -0.45 * screen_right[1] + 0.55 * screen_up[1] + 0.70 * to_viewer[1],
            -0.45 * screen_right[2] + 0.55 * screen_up[2] + 0.70 * to_viewer[2],
        ]);
        let fill_light = normalize3([
            0.60 * screen_right[0] - 0.20 * screen_up[0] + 0.40 * to_viewer[0],
            0.60 * screen_right[1] - 0.20 * screen_up[1] + 0.40 * to_viewer[1],
            0.60 * screen_right[2] - 0.20 * screen_up[2] + 0.40 * to_viewer[2],
        ]);

        let state = self.state.clone();
        let callback = eframe::egui_glow::CallbackFn::new(move |_info, gl_painter| {
            let gl = gl_painter.gl();
            let mut guard = state.lock().unwrap();

            if let Some((gen, mode, instances, layer_ends)) = guard.pending_instances.take() {
                unsafe {
                    gl.bind_buffer(glow::ARRAY_BUFFER, Some(guard.instance_vbo));
                    gl.buffer_data_u8_slice(
                        glow::ARRAY_BUFFER,
                        slice_as_bytes(&instances),
                        glow::STATIC_DRAW,
                    );
                    gl.bind_buffer(glow::ARRAY_BUFFER, None);
                }
                guard.uploaded_generation = gen;
                guard.uploaded_color_mode = Some(mode);
                guard.layer_end_instance = layer_ends;
            }

            if guard.layer_end_instance.is_empty() {
                return;
            }
            let clamped_layer = layer.min(guard.layer_end_instance.len() - 1);
            let instance_count = guard.layer_end_instance[clamped_layer];
            if instance_count <= 0 {
                return;
            }

            unsafe {
                gl.enable(glow::DEPTH_TEST);
                gl.depth_func(glow::LESS);
                gl.depth_mask(true);
                gl.disable(glow::BLEND);
                gl.disable(glow::CULL_FACE);
                gl.clear(glow::DEPTH_BUFFER_BIT);

                gl.use_program(Some(guard.program));
                gl.bind_vertex_array(Some(guard.vao));

                let loc = |name: &str| gl.get_uniform_location(guard.program, name);
                gl.uniform_2_f32(loc("u_center").as_ref(), center[0], center[1]);
                gl.uniform_2_f32(loc("u_yaw_sc").as_ref(), sy, cy);
                gl.uniform_2_f32(loc("u_pitch_sc").as_ref(), sp, cp);
                gl.uniform_1_f32(loc("u_scale").as_ref(), scale);
                gl.uniform_2_f32(loc("u_pan").as_ref(), pan_arr[0], pan_arr[1]);
                gl.uniform_2_f32(loc("u_half_size").as_ref(), half_size[0], half_size[1]);
                gl.uniform_1_f32(loc("u_depth_range").as_ref(), depth_range);
                gl.uniform_3_f32(
                    loc("u_key_light").as_ref(),
                    key_light[0],
                    key_light[1],
                    key_light[2],
                );
                gl.uniform_3_f32(
                    loc("u_fill_light").as_ref(),
                    fill_light[0],
                    fill_light[1],
                    fill_light[2],
                );
                gl.uniform_3_f32(
                    loc("u_view_dir").as_ref(),
                    to_viewer[0],
                    to_viewer[1],
                    to_viewer[2],
                );

                gl.draw_arrays_instanced(
                    glow::TRIANGLES,
                    0,
                    guard.unit_vertex_count,
                    instance_count,
                );

                gl.bind_vertex_array(None);
                gl.use_program(None);
                gl.disable(glow::DEPTH_TEST);
                gl.enable(glow::BLEND);
            }
        });

        painter.add(egui::PaintCallback {
            rect,
            callback: Arc::new(callback),
        });
    }

    pub fn destroy(&self, gl: &glow::Context) {
        if let Ok(guard) = self.state.lock() {
            unsafe {
                gl.delete_program(guard.program);
                gl.delete_vertex_array(guard.vao);
                gl.delete_buffer(guard.unit_vbo);
                gl.delete_buffer(guard.instance_vbo);
            }
        }
    }
}

fn normalize3(v: [f32; 3]) -> [f32; 3] {
    let len = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt().max(1e-6);
    [v[0] / len, v[1] / len, v[2] / len]
}

fn slice_as_bytes<T>(slice: &[T]) -> &[u8] {
    unsafe { std::slice::from_raw_parts(slice.as_ptr().cast::<u8>(), std::mem::size_of_val(slice)) }
}

unsafe fn compile_program(gl: &glow::Context, vs_src: &str, fs_src: &str) -> Option<glow::Program> {
    let program = gl.create_program().ok()?;
    let vs = gl.create_shader(glow::VERTEX_SHADER).ok()?;
    gl.shader_source(vs, vs_src);
    gl.compile_shader(vs);
    if !gl.get_shader_compile_status(vs) {
        let log = gl.get_shader_info_log(vs);
        eprintln!("SliceBear GL vertex shader error: {log}");
        gl.delete_shader(vs);
        gl.delete_program(program);
        return None;
    }

    let fs = gl.create_shader(glow::FRAGMENT_SHADER).ok()?;
    gl.shader_source(fs, fs_src);
    gl.compile_shader(fs);
    if !gl.get_shader_compile_status(fs) {
        let log = gl.get_shader_info_log(fs);
        eprintln!("SliceBear GL fragment shader error: {log}");
        gl.delete_shader(vs);
        gl.delete_shader(fs);
        gl.delete_program(program);
        return None;
    }

    gl.attach_shader(program, vs);
    gl.attach_shader(program, fs);
    gl.link_program(program);
    gl.detach_shader(program, vs);
    gl.detach_shader(program, fs);
    gl.delete_shader(vs);
    gl.delete_shader(fs);

    if !gl.get_program_link_status(program) {
        let log = gl.get_program_info_log(program);
        eprintln!("SliceBear GL program link error: {log}");
        gl.delete_program(program);
        return None;
    }
    Some(program)
}

/// Draw the 3D bed plate and active-layer travel moves around the GPU toolpath pass.
#[allow(clippy::too_many_arguments)]
pub fn draw_toolpath_3d_gpu(
    renderer: &ToolpathGlRenderer,
    generation: u64,
    painter: &egui::Painter,
    rect: Rect,
    bed: BedShape,
    preview: &ToolpathPreview,
    layer: usize,
    yaw: f32,
    pitch: f32,
    zoom: f32,
    pan: egui::Vec2,
    show_travel: bool,
    color_mode: PreviewColor,
    active_move: Option<usize>,
) {
    renderer.sync_preview(generation, preview, color_mode);
    crate::preview::draw_toolpath_bed_backdrop(painter, rect, bed, yaw, pitch, zoom, pan);
    if preview.layers.is_empty() {
        return;
    }
    renderer.paint(painter, rect, bed, layer, yaw, pitch, zoom, pan);
    if show_travel {
        crate::preview::draw_toolpath_active_travels(
            painter, rect, bed, preview, layer, yaw, pitch, zoom, pan, color_mode,
        );
    }
    crate::preview::draw_toolpath_active_move_3d(
        painter,
        rect,
        bed,
        preview,
        layer,
        yaw,
        pitch,
        zoom,
        pan,
        active_move,
    );
    let _ = Color32::TRANSPARENT;
}

/// Packed GPU vertex for one triangle corner in the Plater Model view (28 bytes).
#[repr(C)]
#[derive(Clone, Copy)]
struct ModelVertex {
    pos: [f32; 3],
    normal: [f32; 3],
    color: [u8; 4],
}

const MODEL_VERTEX_SHADER: &str = r#"#version 330 core
layout(location = 0) in vec3 a_pos;
layout(location = 1) in vec3 a_normal;
layout(location = 2) in vec4 a_color;

uniform vec2 u_center;
uniform vec2 u_yaw_sc;   // (sin(yaw), cos(yaw))
uniform vec2 u_pitch_sc; // (sin(pitch), cos(pitch))
uniform float u_scale;
uniform vec2 u_pan;
uniform vec2 u_half_size;
uniform float u_depth_range;
uniform float u_z_span;

out vec3 v_normal;
out vec3 v_color;
out float v_z_norm;

void main() {
    float x = a_pos.x - u_center.x;
    float y = a_pos.y - u_center.y;
    float z = a_pos.z;

    float sy = u_yaw_sc.x;
    float cy = u_yaw_sc.y;
    float sp = u_pitch_sc.x;
    float cp = u_pitch_sc.y;

    float rx = x * cy - y * sy;
    float ry = x * sy + y * cy;
    float py = ry * cp + z * sp;
    float depth = z * cp - ry * sp;

    float ndc_x = (rx * u_scale + u_pan.x) / max(u_half_size.x, 1.0);
    float ndc_y = (py * u_scale - u_pan.y) / max(u_half_size.y, 1.0);
    float ndc_z = clamp(-depth / u_depth_range, -0.999, 0.999);

    gl_Position = vec4(ndc_x, ndc_y, ndc_z, 1.0);
    v_normal = a_normal;
    v_color = a_color.rgb;
    v_z_norm = clamp(z / max(u_z_span, 1.0), 0.0, 1.0);
}
"#;

const MODEL_FRAGMENT_SHADER: &str = r#"#version 330 core
in vec3 v_normal;
in vec3 v_color;
in float v_z_norm;

uniform vec3 u_key_light;
uniform vec3 u_fill_light;
uniform vec3 u_view_dir;

out vec4 o_color;

void main() {
    vec3 n = normalize(v_normal);
    // Flip back-facing normals toward the viewer so inside/non-manifold faces shade cleanly.
    if (dot(n, u_view_dir) < 0.0) {
        n = -n;
    }
    float key = max(dot(n, u_key_light), 0.0);
    float fill = max(dot(n, u_fill_light), 0.0);
    vec3 half_vec = normalize(u_key_light + u_view_dir);
    float spec = pow(max(dot(n, half_vec), 0.0), 26.0) * 0.18;
    float rim = pow(1.0 - max(dot(n, u_view_dir), 0.0), 2.2) * 0.22;
    float z_lift = mix(0.92, 1.04, v_z_norm);

    float shade = (0.28 + 0.56 * key + 0.18 * fill + rim) * z_lift;
    vec3 rgb = v_color * shade + vec3(spec);
    o_color = vec4(clamp(rgb, 0.0, 1.0), 1.0);
}
"#;

#[derive(Clone, PartialEq)]
struct ModelSceneKey {
    generation: u64,
    selected: Option<usize>,
    face_part: Option<usize>,
    hovered_tri: Option<usize>,
    hovered_plane: Option<[i32; 4]>,
    overhang_deg_tenths: Option<i32>,
    overlaps: Vec<(usize, usize)>,
    outside: Vec<usize>,
}

struct ModelGlState {
    program: glow::Program,
    vao: glow::VertexArray,
    vbo: glow::Buffer,
    vertex_count: i32,
    uploaded_key: Option<ModelSceneKey>,
    pending: Option<(ModelSceneKey, Vec<ModelVertex>)>,
    scene_z_span: f32,
}

/// Hardware-accelerated OpenGL (`glow`) 3D mesh renderer for the Plater Model view.
#[derive(Clone)]
pub struct ModelGlRenderer {
    state: Arc<Mutex<ModelGlState>>,
}

impl ModelGlRenderer {
    pub fn new(gl: &glow::Context) -> Option<Self> {
        unsafe {
            let program = compile_program(gl, MODEL_VERTEX_SHADER, MODEL_FRAGMENT_SHADER)?;
            let vao = gl.create_vertex_array().ok()?;
            let vbo = gl.create_buffer().ok()?;

            gl.bind_vertex_array(Some(vao));
            gl.bind_buffer(glow::ARRAY_BUFFER, Some(vbo));
            let stride = std::mem::size_of::<ModelVertex>() as i32;
            gl.enable_vertex_attrib_array(0);
            gl.vertex_attrib_pointer_f32(0, 3, glow::FLOAT, false, stride, 0);
            gl.enable_vertex_attrib_array(1);
            gl.vertex_attrib_pointer_f32(1, 3, glow::FLOAT, false, stride, 12);
            gl.enable_vertex_attrib_array(2);
            gl.vertex_attrib_pointer_f32(2, 4, glow::UNSIGNED_BYTE, true, stride, 24);
            gl.bind_vertex_array(None);
            gl.bind_buffer(glow::ARRAY_BUFFER, None);

            Some(Self {
                state: Arc::new(Mutex::new(ModelGlState {
                    program,
                    vao,
                    vbo,
                    vertex_count: 0,
                    uploaded_key: None,
                    pending: None,
                    scene_z_span: 20.0,
                })),
            })
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn sync_scene(
        &self,
        generation: u64,
        bed: BedShape,
        limits: Option<&Machine>,
        parts: &[PackedPart],
        paint: &[&[Option<PaintKind>]],
        selected: Option<usize>,
        face_overlay: Option<FaceOverlay>,
        overhang_threshold_deg: Option<f32>,
        outside: &[usize],
        overlaps: &[(usize, usize)],
    ) {
        let key = ModelSceneKey {
            generation,
            selected,
            face_part: face_overlay.map(|o| o.part_index),
            hovered_tri: face_overlay.and_then(|o| o.hovered_triangle),
            hovered_plane: face_overlay.and_then(|o| {
                o.hovered_plane.map(|(n, d)| {
                    [
                        (n[0] * 100.0).round() as i32,
                        (n[1] * 100.0).round() as i32,
                        (n[2] * 100.0).round() as i32,
                        (d * 10.0).round() as i32,
                    ]
                })
            }),
            overhang_deg_tenths: overhang_threshold_deg.map(|deg| (deg * 10.0).round() as i32),
            overlaps: overlaps.to_vec(),
            outside: outside.to_vec(),
        };
        let guard = self.state.lock().unwrap();
        let already_current = guard.uploaded_key.as_ref() == Some(&key);
        let already_pending = guard
            .pending
            .as_ref()
            .is_some_and(|(pending_key, _)| *pending_key == key);
        if already_current || already_pending {
            return;
        }
        drop(guard);

        let total_tris: usize = parts.iter().map(|p| p.mesh.triangles.len()).sum();
        let mut vertices = Vec::with_capacity(total_tris * 3);
        let mut scene_z_span = 1.0_f32;
        let candidate_planes = face_overlay
            .filter(|overlay| overlay.hovered_triangle.is_none())
            .and_then(|overlay| parts.get(overlay.part_index))
            .map(|part| candidate_face_planes(&part.mesh.triangles));

        let past_limit = |tri: &[[f64; 3]; 3]| match limits {
            Some(machine) => tri.iter().any(|v| outside_point(machine, v)),
            None => tri.iter().any(|&v| vertex_out_of_bed(v, bed)),
        };

        for (part_index, part) in parts.iter().enumerate() {
            let (_, pmax) = part.mesh.bounds();
            scene_z_span = scene_z_span.max(pmax[2] as f32);
            let is_selected = selected == Some(part_index);
            let is_overlap = overlaps
                .iter()
                .any(|&(a, b)| a == part_index || b == part_index);
            let is_face_target = face_overlay.is_some_and(|overlay| {
                overlay.part_index == part_index && overlay.hovered_triangle.is_none()
            });
            let base_col = if is_overlap {
                [235_u8, 136, 78, 255]
            } else if is_selected {
                [184_u8, 208, 226, 255]
            } else {
                [146_u8, 166, 182, 255]
            };

            for (triangle_index, tri) in part.mesh.triangles.iter().enumerate() {
                let ux = (tri[1][0] - tri[0][0]) as f32;
                let uy = (tri[1][1] - tri[0][1]) as f32;
                let uz = (tri[1][2] - tri[0][2]) as f32;
                let vx = (tri[2][0] - tri[0][0]) as f32;
                let vy = (tri[2][1] - tri[0][1]) as f32;
                let vz = (tri[2][2] - tri[0][2]) as f32;
                let nx = uy * vz - uz * vy;
                let ny = uz * vx - ux * vz;
                let nz = ux * vy - uy * vx;
                let len = (nx * nx + ny * ny + nz * nz).sqrt();
                let unit_n = if len > 1e-12 {
                    [nx / len, ny / len, nz / len]
                } else {
                    [0.0, 0.0, 1.0]
                };

                let is_hovered = face_overlay.is_some_and(|overlay| {
                    if overlay.part_index != part_index {
                        return false;
                    }
                    if let Some(t) = overlay.hovered_triangle {
                        return t == triangle_index;
                    }
                    overlay.hovered_plane.is_some_and(|(hover_n, hover_d)| {
                        let dot = unit_n[0] * hover_n[0]
                            + unit_n[1] * hover_n[1]
                            + unit_n[2] * hover_n[2];
                        if dot < 0.994 {
                            return false;
                        }
                        let dist = unit_n[0] * tri[0][0] as f32
                            + unit_n[1] * tri[0][1] as f32
                            + unit_n[2] * tri[0][2] as f32;
                        (dist - hover_d).abs() <= 0.25
                    })
                });
                let painted = paint
                    .get(part_index)
                    .and_then(|labels| labels.get(triangle_index).copied().flatten());

                let col = if is_hovered {
                    [255, 168, 56, 255]
                } else if let Some(kind) = painted {
                    match kind {
                        PaintKind::Support => [72, 208, 132, 255],
                        PaintKind::Block => [236, 104, 76, 255],
                        PaintKind::SeamPrefer => [64, 172, 255, 255],
                        PaintKind::SeamBlock => [190, 96, 235, 255],
                    }
                } else if is_face_target {
                    let is_cand = candidate_planes
                        .as_ref()
                        .is_some_and(|planes| planes.contains(&plane_bucket(unit_n, tri[0])));
                    if is_cand {
                        [218, 238, 255, 255]
                    } else {
                        [102, 118, 132, 255]
                    }
                } else if past_limit(tri) {
                    [236, 72, 72, 255]
                } else if let Some(heatmap_col) =
                    overhang_threshold_deg.and_then(|t| overhang_heatmap_color(unit_n, tri, t))
                {
                    heatmap_col
                } else {
                    base_col
                };

                for corner in tri {
                    vertices.push(ModelVertex {
                        pos: [corner[0] as f32, corner[1] as f32, corner[2] as f32],
                        normal: unit_n,
                        color: col,
                    });
                }
            }
        }

        let mut guard = self.state.lock().unwrap();
        guard.scene_z_span = scene_z_span;
        guard.pending = Some((key, vertices));
    }

    #[allow(clippy::too_many_arguments)]
    pub fn paint(
        &self,
        painter: &egui::Painter,
        rect: Rect,
        bed: BedShape,
        yaw: f32,
        pitch: f32,
        zoom: f32,
        pan: egui::Vec2,
    ) {
        let (bed_min, bed_dims) = match bed {
            BedShape::Box {
                width_mm,
                height_mm,
            } => ([0.0, 0.0], [width_mm, height_mm]),
            BedShape::Delta { radius_mm } => {
                ([-radius_mm, -radius_mm], [2.0 * radius_mm, 2.0 * radius_mm])
            }
        };
        let center = [
            (bed_min[0] + bed_dims[0] * 0.5) as f32,
            (bed_min[1] + bed_dims[1] * 0.5) as f32,
        ];
        let extent = bed_dims[0].max(bed_dims[1]) as f32;
        let scale = (rect.width().min(rect.height()) * 0.68 / extent.max(1.0)) * zoom;
        let half_size = [rect.width() * 0.5, rect.height() * 0.5];
        let pan_arr = [pan.x, pan.y];
        let depth_range = (extent * 4.0).max(1000.0);

        let (sy, cy) = yaw.sin_cos();
        let (sp, cp) = pitch.sin_cos();
        let screen_right = [cy, -sy, 0.0];
        let screen_up = [sy * cp, cy * cp, sp];
        let to_viewer = [-sy * sp, -cy * sp, cp];
        let key_light = normalize3([
            -0.50 * screen_right[0] + 0.55 * screen_up[0] + 0.55 * to_viewer[0],
            -0.50 * screen_right[1] + 0.55 * screen_up[1] + 0.55 * to_viewer[1],
            -0.50 * screen_right[2] + 0.55 * screen_up[2] + 0.55 * to_viewer[2],
        ]);
        let fill_light = normalize3([
            0.55 * screen_right[0] - 0.15 * screen_up[0] + 0.40 * to_viewer[0],
            0.55 * screen_right[1] - 0.15 * screen_up[1] + 0.40 * to_viewer[1],
            0.55 * screen_right[2] - 0.15 * screen_up[2] + 0.40 * to_viewer[2],
        ]);

        let state = self.state.clone();
        let callback = eframe::egui_glow::CallbackFn::new(move |_info, gl_painter| {
            let gl = gl_painter.gl();
            let mut guard = state.lock().unwrap();
            if let Some((key, verts)) = guard.pending.take() {
                guard.vertex_count = verts.len() as i32;
                unsafe {
                    gl.bind_buffer(glow::ARRAY_BUFFER, Some(guard.vbo));
                    gl.buffer_data_u8_slice(
                        glow::ARRAY_BUFFER,
                        slice_as_bytes(&verts),
                        glow::STATIC_DRAW,
                    );
                    gl.bind_buffer(glow::ARRAY_BUFFER, None);
                }
                guard.uploaded_key = Some(key);
            }
            if guard.vertex_count <= 0 {
                return;
            }
            let z_span = guard.scene_z_span;
            unsafe {
                gl.enable(glow::DEPTH_TEST);
                gl.depth_func(glow::LESS);
                gl.depth_mask(true);
                gl.disable(glow::BLEND);
                gl.disable(glow::CULL_FACE);
                gl.clear(glow::DEPTH_BUFFER_BIT);

                gl.use_program(Some(guard.program));
                gl.bind_vertex_array(Some(guard.vao));

                let loc = |name: &str| gl.get_uniform_location(guard.program, name);
                gl.uniform_2_f32(loc("u_center").as_ref(), center[0], center[1]);
                gl.uniform_2_f32(loc("u_yaw_sc").as_ref(), sy, cy);
                gl.uniform_2_f32(loc("u_pitch_sc").as_ref(), sp, cp);
                gl.uniform_1_f32(loc("u_scale").as_ref(), scale);
                gl.uniform_2_f32(loc("u_pan").as_ref(), pan_arr[0], pan_arr[1]);
                gl.uniform_2_f32(loc("u_half_size").as_ref(), half_size[0], half_size[1]);
                gl.uniform_1_f32(loc("u_depth_range").as_ref(), depth_range);
                gl.uniform_1_f32(loc("u_z_span").as_ref(), z_span);
                gl.uniform_3_f32(
                    loc("u_key_light").as_ref(),
                    key_light[0],
                    key_light[1],
                    key_light[2],
                );
                gl.uniform_3_f32(
                    loc("u_fill_light").as_ref(),
                    fill_light[0],
                    fill_light[1],
                    fill_light[2],
                );
                gl.uniform_3_f32(
                    loc("u_view_dir").as_ref(),
                    to_viewer[0],
                    to_viewer[1],
                    to_viewer[2],
                );

                gl.draw_arrays(glow::TRIANGLES, 0, guard.vertex_count);

                gl.bind_vertex_array(None);
                gl.use_program(None);
                gl.disable(glow::DEPTH_TEST);
                gl.enable(glow::BLEND);
            }
        });

        painter.add(egui::PaintCallback {
            rect,
            callback: Arc::new(callback),
        });
    }

    pub fn destroy(&self, gl: &glow::Context) {
        if let Ok(guard) = self.state.lock() {
            unsafe {
                gl.delete_program(guard.program);
                gl.delete_vertex_array(guard.vao);
                gl.delete_buffer(guard.vbo);
            }
        }
    }
}

/// Draw the 3D bed plate, machine limits envelope, grounded part footprints, and
/// hardware-accelerated 3D meshes inside `rect`.
#[allow(clippy::too_many_arguments)]
pub fn draw_models_3d_gpu(
    renderer: &ModelGlRenderer,
    generation: u64,
    painter: &egui::Painter,
    rect: Rect,
    bed: BedShape,
    limits: Option<&Machine>,
    parts: &[PackedPart],
    paint: &[&[Option<PaintKind>]],
    selected: Option<usize>,
    face_overlay: Option<FaceOverlay>,
    overhang_threshold_deg: Option<f32>,
    outside: &[usize],
    overlaps: &[(usize, usize)],
    show_delta_margin: bool,
    yaw: f32,
    pitch: f32,
    zoom: f32,
    pan: egui::Vec2,
) {
    let clipped = painter.with_clip_rect(rect);
    clipped.rect_filled(rect, 6.0, Color32::from_rgb(15, 19, 25));

    let (bed_min, bed_dims) = match bed {
        BedShape::Box {
            width_mm,
            height_mm,
        } => ([0.0, 0.0], [width_mm, height_mm]),
        BedShape::Delta { radius_mm } => {
            ([-radius_mm, -radius_mm], [2.0 * radius_mm, 2.0 * radius_mm])
        }
    };
    let center = [
        bed_min[0] + bed_dims[0] * 0.5,
        bed_min[1] + bed_dims[1] * 0.5,
    ];
    let extent = bed_dims[0].max(bed_dims[1]) as f32;
    let scale = (rect.width().min(rect.height()) * 0.68 / extent.max(1.0)) * zoom;
    let project = |v: [f64; 3]| -> egui::Pos2 {
        project_mesh_point(v, center, yaw, pitch, scale, rect.center(), pan).0
    };
    draw_bed_plate_3d(&clipped, &project, bed, bed_min, bed_dims);
    draw_part_footprints_3d(
        &clipped,
        rect,
        bed,
        parts,
        selected,
        outside,
        overlaps,
        show_delta_margin,
        yaw,
        pitch,
        zoom,
        pan,
    );
    if let Some(machine) = limits {
        let scene_top = parts
            .iter()
            .map(|part| part.mesh.bounds().1[2])
            .fold(0.0_f64, f64::max);
        draw_envelope_3d(
            &clipped,
            &project,
            &machine.envelope,
            !outside.is_empty(),
            (scene_top * 1.25).max(15.0),
        );
    }

    renderer.sync_scene(
        generation,
        bed,
        limits,
        parts,
        paint,
        selected,
        face_overlay,
        overhang_threshold_deg,
        outside,
        overlaps,
    );
    renderer.paint(&clipped, rect, bed, yaw, pitch, zoom, pan);
}
