//! G-code toolpath extraction and the 2D bed canvas used by the application.
//!
//! The preview is deliberately a paint pass over the audited G-code rather than a second
//! geometry pipeline: what the user sees is exactly the program that will be written.

use eframe::egui::{self, Color32, Pos2, Rect, Stroke, StrokeKind};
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
        let mut last_e = 0.0;
        let mut absolute_e = true;
        let mut has_position = false;
        let mut seen_layer_comment = false;

        for raw_line in gcode.lines() {
            let line = raw_line.trim();
            if let Some(layer) = line.strip_prefix(";LAYER:") {
                if seen_layer_comment {
                    preview.layers.push(std::mem::take(&mut current));
                }
                seen_layer_comment = true;
                let _ = layer;
                continue;
            }
            if let Some(z) = line.strip_prefix(";Z:") {
                if let Ok(z) = z.trim().parse::<f64>() {
                    current.z = z;
                }
                continue;
            }
            if line.starts_with(';') || line.is_empty() {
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
            if command != "G0" && command != "G1" {
                continue;
            }
            let next_x = word_value(line, 'X');
            let next_y = word_value(line, 'Y');
            let e = word_value(line, 'E');
            let has_xy = next_x.is_some() || next_y.is_some();
            if has_xy {
                let nx = next_x.unwrap_or(x);
                let ny = next_y.unwrap_or(y);
                if has_position && (x - nx).abs().max((y - ny).abs()) > 1e-9 {
                    let extruding = e.is_some_and(|value| {
                        if absolute_e {
                            value > last_e + 1e-9
                        } else {
                            value > 1e-9
                        }
                    });
                    let segment = Segment {
                        a: [x, y],
                        b: [nx, ny],
                        extruding,
                    };
                    current.segments.push(segment);
                    update_bounds(&mut preview.bounds, segment);
                }
                x = nx;
                y = ny;
                has_position = true;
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

    pub fn draw(&self, painter: &egui::Painter, rect: Rect, bed: BedShape, layer: usize) {
        draw_bed(painter, rect, bed);
        let transform = BedTransform::new(rect, bed);
        let Some(layer) = self.layers.get(layer) else {
            return;
        };
        for segment in &layer.segments {
            let (color, width) = if segment.extruding {
                (Color32::from_rgb(255, 174, 82), 1.2_f32)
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
}

impl BedTransform {
    pub fn new(rect: Rect, bed: BedShape) -> Self {
        let (width, height, center) = match bed {
            BedShape::Box {
                width_mm,
                height_mm,
            } => (width_mm, height_mm, [width_mm * 0.5, height_mm * 0.5]),
            BedShape::Delta { radius_mm } => (radius_mm * 2.0, radius_mm * 2.0, [0.0, 0.0]),
        };
        let available = rect.shrink(24.0).size();
        let scale = ((available.x / width as f32).min(available.y / height as f32)).max(0.01);
        BedTransform {
            rect,
            center,
            scale,
        }
    }

    pub fn point(&self, point: [f64; 2]) -> Pos2 {
        Pos2::new(
            self.rect.center().x + (point[0] - self.center[0]) as f32 * self.scale,
            self.rect.center().y - (point[1] - self.center[1]) as f32 * self.scale,
        )
    }

    pub fn line(&self, painter: &egui::Painter, a: [f64; 2], b: [f64; 2], stroke: Stroke) {
        painter.line_segment([self.point(a), self.point(b)], stroke);
    }
}

pub fn draw_bed(painter: &egui::Painter, rect: Rect, bed: BedShape) {
    painter.rect_filled(rect, 6.0, Color32::from_rgb(15, 19, 25));
    painter.rect_stroke(
        rect,
        6.0,
        Stroke::new(1.0_f32, Color32::from_rgb(53, 64, 76)),
        StrokeKind::Inside,
    );
    let transform = BedTransform::new(rect, bed);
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
    painter: &egui::Painter,
    rect: Rect,
    bed: BedShape,
    parts: &[PackedPart],
    yaw: f32,
    pitch: f32,
    zoom: f32,
    pan: egui::Vec2,
) {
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
    let (sy, cy) = yaw.sin_cos();
    let (sp, cp) = pitch.sin_cos();
    let project = |v: [f64; 3]| -> (Pos2, f32) {
        let x = (v[0] - center[0]) as f32;
        let y = (v[1] - center[1]) as f32;
        let z = v[2] as f32;
        let rx = x * cy - y * sy;
        let ry = x * sy + y * cy;
        let py = ry * cp - z * sp;
        let depth = ry * sp + z * cp;
        (
            Pos2::new(
                rect.center().x + rx * scale + pan.x,
                rect.center().y - py * scale + pan.y,
            ),
            depth,
        )
    };
    // One-centimetre bed grid, including on delta printers.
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
    let base = Color32::from_rgb(117, 200, 164);
    let mut faces = Vec::new();
    for part in parts {
        for tri in &part.mesh.triangles {
            let projected = tri.map(project);
            let depth = projected.iter().map(|p| p.1).sum::<f32>() / 3.0;
            faces.push((depth, [projected[0].0, projected[1].0, projected[2].0]));
        }
    }
    faces.sort_by(|a, b| a.0.total_cmp(&b.0));
    for (depth, points) in faces {
        let shade = (0.72 + depth / (extent * 8.0).max(1.0)).clamp(0.35, 1.0);
        painter.add(egui::Shape::convex_polygon(
            points.to_vec(),
            base.gamma_multiply(shade),
            Stroke::NONE,
        ));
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
    fn travel_moves_are_kept_but_not_extruding() {
        let preview = ToolpathPreview::parse("G0 X10 Y10\nG1 X20 Y10 E0\n");
        assert_eq!(preview.layers.len(), 1);
        assert_eq!(preview.layers[0].segments.len(), 1);
        assert!(!preview.layers[0].segments[0].extruding);
    }
}
