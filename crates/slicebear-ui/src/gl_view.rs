//! Hardware-accelerated OpenGL (`glow`) 3D toolpath renderer.
//!
//! Each extruded G-code move is uploaded once as a compact 36-byte GPU instance and drawn
//! as a shaded 6-sided filament bead with hardware depth buffering and 4x MSAA. Orbiting,
//! zooming, and scrubbing the layer slider require zero CPU re-rasterization or buffer
//! re-uploads.

use std::sync::{Arc, Mutex};

use eframe::egui::{self, Color32, Rect};
use eframe::glow::{self, HasContext};

use crate::preview::{BedShape, PreviewColor, ToolpathPreview};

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
    let _ = Color32::TRANSPARENT;
}
