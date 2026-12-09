//! G-code toolpath extraction and the 2D bed canvas used by the application.
//!
//! The preview is deliberately a paint pass over the audited G-code rather than a second
//! geometry pipeline: what the user sees is exactly the program that will be written.

use eframe::egui::{self, Color32, Pos2, Rect, Stroke, StrokeKind};
use slicebear_core::arc_fitting::{sample_arc, ArcDirection};
use slicebear_core::placement::PackedPart;

#[derive(Debug, Clone, Copy)]
pub enum BedShape {
    Box { width_mm: f64, height_mm: f64 },
    Delta { radius_mm: f64 },
}

#[derive(Debug, Clone, Copy)]
pub struct Segment {
    pub a: [f64; 2],
    pub b: [f64; 2],
    pub extruding: bool,
    pub arc: bool,
    pub sloped: bool,
}

#[derive(Debug, Clone, Default)]
pub struct PreviewLayer {
    pub z: f64,
    pub segments: Vec<Segment>,
}

#[derive(Debug, Clone, Default)]
pub struct ToolpathPreview {
    pub layers: Vec<PreviewLayer>,
    pub bounds: Option<[f64; 4]>,
}

impl ToolpathPreview {
    pub fn parse(gcode: &str) -> Self {
        let mut preview = ToolpathPreview::default();
        let mut current = PreviewLayer::default();
        let mut x = 0.0;
        let mut y = 0.0;
        let mut z = 0.0;
        let mut last_e = 0.0;
        let mut absolute_e = true;
        let mut has_position = false;
        let mut seen_layer_comment = false;

        for raw_line in gcode.lines() {
            let line = raw_line.trim();
            if let Some(comment) = line.strip_prefix(';') {
                let comment = comment.trim();
                if comment.starts_with("LAYER:") {
                    if seen_layer_comment {
                        preview.layers.push(std::mem::take(&mut current));
                    }
                    seen_layer_comment = true;
                } else if let Some(z) = comment.strip_prefix("Z:") {
                    if let Ok(z) = z.trim().parse::<f64>() {
                        current.z = z;
                    }
                }
                continue;
            }
            if line.is_empty() {
                continue;
            }
            let command = line.split_whitespace().next().unwrap_or_default();
            if command == "G90" {
                absolute_e = true;
                continue;
            }
            if command == "G91" {
                absolute_e = false;
                continue;
            }
            if command == "M82" {
                absolute_e = true;
                continue;
            }
            if command == "M83" {
                absolute_e = false;
                continue;
            }
            if command == "G92" {
                last_e = word_value(line, 'E').unwrap_or(last_e);
                continue;
            }
            let is_arc = command == "G2" || command == "G3";
            if !is_arc && command != "G0" && command != "G1" {
                continue;
            }
            let next_x = word_value(line, 'X');
            let next_y = word_value(line, 'Y');
            let next_z = word_value(line, 'Z');
            let e = word_value(line, 'E');
            let i = word_value(line, 'I');
            let j = word_value(line, 'J');
            let has_xy = next_x.is_some() || next_y.is_some() || (is_arc && i.is_some());
            let extruding = e.is_some_and(|value| {
                if absolute_e {
                    value > last_e + 1e-9
                } else {
                    value > 1e-9
                }
            });
            if is_arc && has_xy {
                let nx = next_x.unwrap_or(x);
                let ny = next_y.unwrap_or(y);
                if has_position {
                    if let (Some(i), Some(j)) = (i, j) {
                        let center = [x + i, y + j];
                        let direction = if command == "G2" {
                            ArcDirection::Clockwise
                        } else {
                            ArcDirection::CounterClockwise
                        };
                        let mut previous = [x, y];
                        for sample in sample_arc([x, y], [nx, ny], center, direction, 0.25) {
                            let segment = Segment {
                                a: previous,
                                b: sample,
                                extruding,
                                arc: true,
                                sloped: false,
                            };
                            current.segments.push(segment);
                            update_bounds(&mut preview.bounds, segment);
                            previous = sample;
                        }
                    }
                }
                x = nx;
                y = ny;
                has_position = true;
            } else if has_xy {
                let nx = next_x.unwrap_or(x);
                let ny = next_y.unwrap_or(y);
                if has_position && (x - nx).abs().max((y - ny).abs()) > 1e-9 {
                    let segment = Segment {
                        a: [x, y],
                        b: [nx, ny],
                        extruding,
                        arc: false,
                        sloped: !extruding && next_z.is_some_and(|value| (value - z).abs() > 1e-9),
                    };
                    current.segments.push(segment);
                    update_bounds(&mut preview.bounds, segment);
                }
                x = nx;
                y = ny;
                has_position = true;
            }
            if let Some(value) = next_z {
                z = value;
            }
            if let Some(e) = e {
                last_e = e;
            }
        }
        if seen_layer_comment || !current.segments.is_empty() {
            preview.layers.push(current);
        }
        preview
    }

    #[allow(clippy::too_many_arguments)]
    pub fn draw(
        &self,
        painter: &egui::Painter,
        rect: Rect,
        bed: BedShape,
        layer: usize,
        zoom: f32,
        pan: egui::Vec2,
        show_travel: bool,
    ) {
        let painter = painter.with_clip_rect(rect);
        draw_bed(&painter, rect, bed, zoom, pan);
        let transform = BedTransform::with_view(rect, bed, zoom, pan);
        let Some(layer) = self.layers.get(layer) else {
            return;
        };
        for segment in &layer.segments {
            if !show_travel && !segment.extruding {
                continue;
            }
            let (color, width) = if segment.extruding && segment.arc {
                (Color32::from_rgb(108, 210, 255), 1.3_f32)
            } else if segment.extruding {
                (Color32::from_rgb(255, 174, 82), 1.2_f32)
            } else if segment.sloped {
                (Color32::from_rgb(176, 132, 220), 0.9_f32)
            } else {
                (Color32::from_rgb(55, 82, 110), 0.7_f32)
            };
            painter.line_segment(
                [transform.point(segment.a), transform.point(segment.b)],
                Stroke::new(width, color),
            );
        }
    }
}

fn word_value(line: &str, key: char) -> Option<f64> {
    line.split_whitespace()
        .find_map(|word| word.strip_prefix(key))
        .and_then(|value| value.parse::<f64>().ok())
}

fn update_bounds(bounds: &mut Option<[f64; 4]>, segment: Segment) {
    let current = bounds.get_or_insert([segment.a[0], segment.a[1], segment.a[0], segment.a[1]]);
    current[0] = current[0].min(segment.a[0]).min(segment.b[0]);
    current[1] = current[1].min(segment.a[1]).min(segment.b[1]);
    current[2] = current[2].max(segment.a[0]).max(segment.b[0]);
    current[3] = current[3].max(segment.a[1]).max(segment.b[1]);
}

pub struct BedTransform {
    rect: Rect,
    center: [f64; 2],
    scale: f32,
    pan: egui::Vec2,
}

impl BedTransform {
    pub fn with_view(rect: Rect, bed: BedShape, zoom: f32, pan: egui::Vec2) -> Self {
        let (width, height, center) = match bed {
            BedShape::Box {
                width_mm,
                height_mm,
            } => (width_mm, height_mm, [width_mm * 0.5, height_mm * 0.5]),
            BedShape::Delta { radius_mm } => (radius_mm * 2.0, radius_mm * 2.0, [0.0, 0.0]),
        };
        let available = rect.shrink(24.0).size();
        let scale = ((available.x / width as f32).min(available.y / height as f32)).max(0.01)
            * zoom.clamp(0.05, 40.0);
        BedTransform {
            rect,
            center,
            scale,
            pan,
        }
    }

    pub fn point(&self, point: [f64; 2]) -> Pos2 {
        Pos2::new(
            self.rect.center().x + self.pan.x + (point[0] - self.center[0]) as f32 * self.scale,
            self.rect.center().y + self.pan.y - (point[1] - self.center[1]) as f32 * self.scale,
        )
    }

    pub fn line(&self, painter: &egui::Painter, a: [f64; 2], b: [f64; 2], stroke: Stroke) {
        painter.line_segment([self.point(a), self.point(b)], stroke);
    }
}

pub fn draw_bed(painter: &egui::Painter, rect: Rect, bed: BedShape, zoom: f32, pan: egui::Vec2) {
    painter.rect_filled(rect, 6.0, Color32::from_rgb(15, 19, 25));
    painter.rect_stroke(
        rect,
        6.0,
        Stroke::new(1.0_f32, Color32::from_rgb(53, 64, 76)),
        StrokeKind::Inside,
    );
    let transform = BedTransform::with_view(rect, bed, zoom, pan);
    let outline = Stroke::new(1.5_f32, Color32::from_rgb(109, 139, 163));
    match bed {
        BedShape::Box {
            width_mm,
            height_mm,
        } => {
            painter.rect_stroke(
                Rect::from_min_max(
                    transform.point([0.0, height_mm]),
                    transform.point([width_mm, 0.0]),
                ),
                1.0,
                outline,
                StrokeKind::Inside,
            );
            let mut x = 10.0;
            while x < width_mm {
                transform.line(
                    painter,
                    [x, 0.0],
                    [x, height_mm],
                    Stroke::new(0.5_f32, Color32::from_rgb(29, 38, 48)),
                );
                x += 10.0;
            }
            let mut y = 10.0;
            while y < height_mm {
                transform.line(
                    painter,
                    [0.0, y],
                    [width_mm, y],
                    Stroke::new(0.5_f32, Color32::from_rgb(29, 38, 48)),
                );
                y += 10.0;
            }
        }
        BedShape::Delta { radius_mm } => {
            let center = transform.point([0.0, 0.0]);
            let radius = radius_mm as f32 * transform.scale;
            painter.circle_stroke(center, radius, outline);
            painter.circle_stroke(
                center,
                radius * 0.5,
                Stroke::new(0.5_f32, Color32::from_rgb(29, 38, 48)),
            );
        }
    }
}

/// Isometric mesh view with an orbit camera. Bed coordinates and the imported triangle
/// soup use the same millimetre space as slicing, so this previews the actual placed mesh.
#[allow(clippy::too_many_arguments)]
pub fn draw_meshes_3d(
    ctx: &egui::Context,
    painter: &egui::Painter,
    rect: Rect,
    bed: BedShape,
    parts: &[PackedPart],
    selected: Option<usize>,
    yaw: f32,
    pitch: f32,
    zoom: f32,
    pan: egui::Vec2,
) {
    let painter = painter.with_clip_rect(rect);
    painter.rect_filled(rect, 6.0, Color32::from_rgb(15, 19, 25));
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
    let project = |v: [f64; 3]| -> (Pos2, f32) {
        project_mesh_point(v, center, yaw, pitch, scale, rect.center(), pan)
    };
    let outline = Stroke::new(1.5_f32, Color32::from_rgb(109, 139, 163));
    match bed {
        BedShape::Box { .. } => {
            // One-centimetre square bed grid.
            for mm in (0..=bed_dims[0] as usize).step_by(10) {
                let x = bed_min[0] + mm as f64;
                let (a, _) = project([x, bed_min[1], 0.0]);
                let (b, _) = project([x, bed_min[1] + bed_dims[1], 0.0]);
                painter.line_segment([a, b], Stroke::new(0.5_f32, Color32::from_rgb(37, 48, 60)));
            }
            for mm in (0..=bed_dims[1] as usize).step_by(10) {
                let y = bed_min[1] + mm as f64;
                let (a, _) = project([bed_min[0], y, 0.0]);
                let (b, _) = project([bed_min[0] + bed_dims[0], y, 0.0]);
                painter.line_segment([a, b], Stroke::new(0.5_f32, Color32::from_rgb(37, 48, 60)));
            }
            let corners = [
                project([bed_min[0], bed_min[1], 0.0]).0,
                project([bed_min[0] + bed_dims[0], bed_min[1], 0.0]).0,
                project([bed_min[0] + bed_dims[0], bed_min[1] + bed_dims[1], 0.0]).0,
                project([bed_min[0], bed_min[1] + bed_dims[1], 0.0]).0,
            ];
            painter.add(egui::Shape::closed_line(corners.to_vec(), outline));
        }
        BedShape::Delta { radius_mm } => {
            let ring = |scale: f64| -> Vec<Pos2> {
                (0..=96)
                    .map(|index| {
                        let angle = std::f64::consts::TAU * index as f64 / 96.0;
                        project([
                            radius_mm * scale * angle.cos(),
                            radius_mm * scale * angle.sin(),
                            0.0,
                        ])
                        .0
                    })
                    .collect()
            };
            for scale in [0.25, 0.5, 0.75] {
                painter.add(egui::Shape::closed_line(
                    ring(scale),
                    Stroke::new(0.5_f32, Color32::from_rgb(37, 48, 60)),
                ));
            }
            for angle in [0.0, 0.25, 0.5, 0.75] {
                let direction = std::f64::consts::TAU * angle;
                let (a, _) = project([0.0, 0.0, 0.0]);
                let (b, _) = project([
                    radius_mm * direction.cos(),
                    radius_mm * direction.sin(),
                    0.0,
                ]);
                painter.line_segment([a, b], Stroke::new(0.5_f32, Color32::from_rgb(37, 48, 60)));
            }
            painter.add(egui::Shape::closed_line(ring(1.0), outline));
        }
    }
    let base = Color32::from_rgb(117, 200, 164);
    let selected_base = Color32::from_rgb(255, 190, 105);
    // A painter's-order pass cannot correctly display concave or intersecting STL
    // triangles: sorting by each face's average depth lets a far face overwrite a near
    // one. Rasterize into a depth buffer so visibility is decided per pixel instead.
    let width = rect.width().ceil().clamp(1.0, 2048.0) as usize;
    let height = rect.height().ceil().clamp(1.0, 2048.0) as usize;
    let mut image = egui::ColorImage::new([width, height], Color32::TRANSPARENT);
    let mut depths = vec![f32::NEG_INFINITY; width * height];
    let light = {
        let length = (0.35_f32 * 0.35 + 0.55 * 0.55 + 0.76 * 0.76).sqrt();
        [0.35 / length, -0.55 / length, 0.76 / length]
    };
    for (part_index, part) in parts.iter().enumerate() {
        let part_base = if selected == Some(part_index) {
            selected_base
        } else {
            base
        };
        for tri in &part.mesh.triangles {
            let projected = tri.map(project);
            // Shade each face from its normal so curved and stepped surfaces stay
            // readable when the part is small on screen.
            let ux = (tri[1][0] - tri[0][0]) as f32;
            let uy = (tri[1][1] - tri[0][1]) as f32;
            let uz = (tri[1][2] - tri[0][2]) as f32;
            let vx = (tri[2][0] - tri[0][0]) as f32;
            let vy = (tri[2][1] - tri[0][1]) as f32;
            let vz = (tri[2][2] - tri[0][2]) as f32;
            let normal = [uy * vz - uz * vy, uz * vx - ux * vz, ux * vy - uy * vx];
            let normal_length =
                (normal[0] * normal[0] + normal[1] * normal[1] + normal[2] * normal[2]).sqrt();
            let lit = if normal_length > 1e-12 {
                ((normal[0] * light[0] + normal[1] * light[1] + normal[2] * light[2])
                    / normal_length)
                    .abs()
            } else {
                0.5
            };
            rasterize_triangle(
                &mut image,
                &mut depths,
                [
                    (
                        projected[0].0.x - rect.min.x,
                        projected[0].0.y - rect.min.y,
                        projected[0].1,
                    ),
                    (
                        projected[1].0.x - rect.min.x,
                        projected[1].0.y - rect.min.y,
                        projected[1].1,
                    ),
                    (
                        projected[2].0.x - rect.min.x,
                        projected[2].0.y - rect.min.y,
                        projected[2].1,
                    ),
                ],
                part_base.gamma_multiply(0.48 + 0.52 * lit.clamp(0.0, 1.0)),
                extent,
            );
        }
    }
    let texture = ctx.load_texture(
        "slicebear-mesh-preview",
        image,
        egui::TextureOptions::LINEAR,
    );
    painter.image(
        texture.id(),
        rect,
        Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
        Color32::WHITE,
    );
}

fn project_mesh_point(
    point: [f64; 3],
    center: [f64; 2],
    yaw: f32,
    pitch: f32,
    scale: f32,
    origin: Pos2,
    pan: egui::Vec2,
) -> (Pos2, f32) {
    let x = (point[0] - center[0]) as f32;
    let y = (point[1] - center[1]) as f32;
    let z = point[2] as f32;
    let (sy, cy) = yaw.sin_cos();
    let (sp, cp) = pitch.sin_cos();
    let rx = x * cy - y * sy;
    let ry = x * sy + y * cy;
    // Positive Z must move up the screen. A minus sign here puts every part below
    // the bed grid.
    let py = ry * cp + z * sp;
    let depth = ry * sp + z * cp;
    (
        Pos2::new(origin.x + rx * scale + pan.x, origin.y - py * scale + pan.y),
        depth,
    )
}

fn rasterize_triangle(
    image: &mut egui::ColorImage,
    depth_buffer: &mut [f32],
    vertices: [(f32, f32, f32); 3],
    base: Color32,
    extent: f32,
) {
    let [(ax, ay, az), (bx, by, bz), (cx, cy, cz)] = vertices;
    if !vertices
        .iter()
        .all(|v| v.0.is_finite() && v.1.is_finite() && v.2.is_finite())
    {
        return;
    }
    let area = (bx - ax) * (cy - ay) - (by - ay) * (cx - ax);
    if area.abs() <= 1e-5 {
        return;
    }
    let width = image.size[0];
    let height = image.size[1];
    let min_x = ax.min(bx).min(cx).floor().max(0.0) as usize;
    let max_x = ax.max(bx).max(cx).ceil().min(width as f32 - 1.0) as usize;
    let min_y = ay.min(by).min(cy).floor().max(0.0) as usize;
    let max_y = ay.max(by).max(cy).ceil().min(height as f32 - 1.0) as usize;
    if min_x > max_x || min_y > max_y {
        return;
    }
    for y in min_y..=max_y {
        let py = y as f32 + 0.5;
        for x in min_x..=max_x {
            let px = x as f32 + 0.5;
            let w0 = ((bx - px) * (cy - py) - (by - py) * (cx - px)) / area;
            let w1 = ((cx - px) * (ay - py) - (cy - py) * (ax - px)) / area;
            let w2 = 1.0 - w0 - w1;
            if w0 < -1e-5 || w1 < -1e-5 || w2 < -1e-5 {
                continue;
            }
            let depth = w0 * az + w1 * bz + w2 * cz;
            let index = y * width + x;
            if depth <= depth_buffer[index] {
                continue;
            }
            depth_buffer[index] = depth;
            let shade = (0.72 + depth / (extent * 8.0).max(1.0)).clamp(0.35, 1.0);
            image.pixels[index] = base.gamma_multiply(shade);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_layers_and_extrusion_segments() {
        let preview = ToolpathPreview::parse(
            ";LAYER:0\n;Z:0.250\nG0 X10 Y10\nG1 X20 Y10 E1.0\n;LAYER:1\n;Z:0.450\nG1 X20 Y20 E2.0\n",
        );
        assert_eq!(preview.layers.len(), 2);
        assert_eq!(preview.layers[0].segments.len(), 1);
        assert!(preview.layers[0].segments[0].extruding);
        assert_eq!(preview.layers[1].segments.len(), 1);
        assert!((preview.layers[1].z - 0.45).abs() < 1e-9);
        assert_eq!(preview.bounds, Some([10.0, 10.0, 20.0, 20.0]));
    }

    #[test]
    fn parses_emitted_layer_comments_with_a_leading_space() {
        let preview = ToolpathPreview::parse(
            "; LAYER:0\n; Z:0.250\nG0 X10 Y10\nG1 X20 Y10 E1.0\n; LAYER:1\n; Z:0.450\nG1 X20 Y20 E2.0\n",
        );
        assert_eq!(preview.layers.len(), 2);
        assert!((preview.layers[0].z - 0.25).abs() < 1e-9);
        assert!((preview.layers[1].z - 0.45).abs() < 1e-9);
        assert_eq!(preview.layers[0].segments.len(), 1);
        assert_eq!(preview.layers[1].segments.len(), 1);
    }

    #[test]
    fn travel_moves_are_kept_but_not_extruding() {
        let preview = ToolpathPreview::parse("G0 X10 Y10\nG1 X20 Y10 E0\n");
        assert_eq!(preview.layers.len(), 1);
        assert_eq!(preview.layers[0].segments.len(), 1);
        assert!(!preview.layers[0].segments[0].extruding);
    }

    #[test]
    fn parses_g2_g3_arcs_as_arc_segments() {
        let preview =
            ToolpathPreview::parse(";LAYER:0\n;Z:0.2\nG0 X10 Y10\nG3 X20 Y10 I5 J0 E1.0\n");
        let segments = &preview.layers[0].segments;
        assert!(segments.len() > 2);
        assert!(segments.iter().all(|segment| segment.arc));
        assert!(segments.iter().all(|segment| segment.extruding));
        // G3 from (10,10) to (20,10) with I5 J0 is a counter-clockwise lower half
        // circle, so the preview must expand down to y = 5.
        let bounds = preview.bounds.unwrap();
        assert!((bounds[0] - 10.0).abs() < 1e-6);
        assert!((bounds[1] - 5.0).abs() < 0.01);
        assert!((bounds[2] - 20.0).abs() < 1e-6);
        assert!((bounds[3] - 10.0).abs() < 1e-6);
    }

    #[test]
    fn marks_z_changing_travel_as_sloped() {
        let preview = ToolpathPreview::parse("G0 X10 Y10 Z0.2\nG0 X20 Y10 Z0.5 F6000\n");
        let segments = &preview.layers[0].segments;
        assert_eq!(segments.len(), 1);
        assert!(segments[0].sloped);
        assert!(!segments[0].arc);
        assert!(!segments[0].extruding);
    }

    #[test]
    fn bed_zoom_scales_paths_around_the_view_centre() {
        let rect = Rect::from_min_size(Pos2::ZERO, egui::vec2(200.0, 200.0));
        let bed = BedShape::Box {
            width_mm: 200.0,
            height_mm: 200.0,
        };
        let normal =
            BedTransform::with_view(rect, bed, 1.0, egui::Vec2::ZERO).point([100.0, 100.0]);
        let zoomed =
            BedTransform::with_view(rect, bed, 2.0, egui::Vec2::ZERO).point([100.0, 100.0]);
        assert_eq!(
            normal, zoomed,
            "the bed centre must stay fixed while zooming"
        );
        let edge = BedTransform::with_view(rect, bed, 1.0, egui::Vec2::ZERO).point([200.0, 100.0]);
        let zoomed_edge =
            BedTransform::with_view(rect, bed, 2.0, egui::Vec2::ZERO).point([200.0, 100.0]);
        assert!(
            (zoomed_edge.x - normal.x) > (edge.x - normal.x) * 1.9,
            "zoom must increase the distance from the view centre"
        );
    }

    #[test]
    fn positive_z_projects_above_the_bed() {
        let bed = project_mesh_point(
            [0.0, 0.0, 0.0],
            [0.0, 0.0],
            0.65,
            0.75,
            1.0,
            Pos2::ZERO,
            egui::Vec2::ZERO,
        );
        let part = project_mesh_point(
            [0.0, 0.0, 10.0],
            [0.0, 0.0],
            0.65,
            0.75,
            1.0,
            Pos2::ZERO,
            egui::Vec2::ZERO,
        );
        assert!(part.0.y < bed.0.y, "positive Z must move up the screen");
    }

    #[test]
    fn mesh_depth_buffer_keeps_nearer_faces_when_far_faces_are_drawn_later() {
        let mut image = egui::ColorImage::new([4, 4], Color32::TRANSPARENT);
        let mut depths = vec![f32::NEG_INFINITY; 16];
        let triangle = [(0.0, 0.0, 1.0), (4.0, 0.0, 1.0), (0.0, 4.0, 1.0)];
        rasterize_triangle(&mut image, &mut depths, triangle, Color32::RED, 100.0);
        rasterize_triangle(
            &mut image,
            &mut depths,
            triangle.map(|(x, y, _)| (x, y, 2.0)),
            Color32::GREEN,
            100.0,
        );
        rasterize_triangle(&mut image, &mut depths, triangle, Color32::RED, 100.0);

        let index = image.size[0] + 1;
        assert_eq!(depths[index], 2.0);
        assert!(image.pixels[index].g() > image.pixels[index].r());
    }
}
