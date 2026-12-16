//! G-code toolpath extraction and the 2D bed canvas used by the application.
//!
//! The preview is deliberately a paint pass over the audited G-code rather than a second
//! geometry pipeline: what the user sees is exactly the program that will be written.

use std::collections::{HashMap, HashSet};

use eframe::egui::{self, Color32, Pos2, Rect, Stroke, StrokeKind};
use slicebear_core::arc_fitting::{sample_arc, ArcDirection};
use slicebear_core::machine::{Envelope, Point3};
use slicebear_core::placement::PackedPart;
use slicebear_core::Machine;
use slicebear_core::PaintKind;

// The dark canvas stays dark so the light build plate stands out from it.
const CANVAS_FILL: Color32 = Color32::from_rgb(15, 19, 25);
const BED_FILL: Color32 = Color32::from_rgb(46, 56, 68);
const BED_GRID: Color32 = Color32::from_rgb(82, 98, 115);
const BED_GRID_MAJOR: Color32 = Color32::from_rgb(126, 146, 166);
const BED_OUTLINE: Color32 = Color32::from_rgb(168, 194, 214);
const SEAM_MARKER_COLOR: Color32 = Color32::from_rgb(255, 208, 72);

/// One-centimetre grid lines, with a brighter line every five centimetres.
fn bed_grid_stroke(mm: f64) -> Stroke {
    if (mm - (mm / 50.0).round() * 50.0).abs() < 1e-6 {
        Stroke::new(0.9_f32, BED_GRID_MAJOR)
    } else {
        Stroke::new(0.5_f32, BED_GRID)
    }
}

/// Half-length of the chord where a line at `offset` from the centre crosses a
/// circle of `radius`. `None` when the line misses the circle. This clips the square
/// grid to a round delta plate without a second render target.
fn circle_chord_half(radius: f64, offset: f64) -> Option<f64> {
    let inner = radius * radius - offset * offset;
    (inner > 1e-9).then(|| inner.sqrt())
}

/// Origin axes: +X red, +Y green, +Z blue. They show which way the plate faces.
fn draw_bed_axes_3d(painter: &egui::Painter, project: &dyn Fn([f64; 3]) -> Pos2, bed: BedShape) {
    let length = match bed {
        BedShape::Box { .. } => 30.0,
        BedShape::Delta { radius_mm } => (radius_mm * 0.35).min(40.0),
    };
    let origin = project([0.0, 0.0, 0.0]);
    for (end, color, label) in [
        ([length, 0.0, 0.0], Color32::from_rgb(232, 84, 84), "X"),
        ([0.0, length, 0.0], Color32::from_rgb(96, 200, 112), "Y"),
        ([0.0, 0.0, length], Color32::from_rgb(96, 152, 240), "Z"),
    ] {
        let tip = project(end);
        painter.line_segment([origin, tip], Stroke::new(2.0_f32, color));
        painter.text(
            tip + egui::vec2(3.0, -3.0),
            egui::Align2::LEFT_BOTTOM,
            label,
            egui::FontId::monospace(12.0),
            color,
        );
    }
}

/// Paint the light bed plate, ruler ticks, FRONT label, and its grid in tilted 3D views.
pub(crate) fn draw_bed_plate_3d(
    painter: &egui::Painter,
    project: &dyn Fn([f64; 3]) -> Pos2,
    bed: BedShape,
    bed_min: [f64; 2],
    bed_dims: [f64; 2],
) {
    let outline = Stroke::new(1.5_f32, BED_OUTLINE);
    let tick_color = Color32::from_rgb(138, 160, 180);
    let front_color = Color32::from_rgb(185, 206, 224);
    let label_font = egui::FontId::monospace(10.0);
    match bed {
        BedShape::Box { .. } => {
            let corners = [
                project([bed_min[0], bed_min[1], 0.0]),
                project([bed_min[0] + bed_dims[0], bed_min[1], 0.0]),
                project([bed_min[0] + bed_dims[0], bed_min[1] + bed_dims[1], 0.0]),
                project([bed_min[0], bed_min[1] + bed_dims[1], 0.0]),
            ];
            painter.add(egui::Shape::convex_polygon(
                corners.to_vec(),
                BED_FILL,
                Stroke::NONE,
            ));
            for mm in (0..=bed_dims[0] as usize).step_by(10) {
                let x = bed_min[0] + mm as f64;
                painter.line_segment(
                    [
                        project([x, bed_min[1], 0.0]),
                        project([x, bed_min[1] + bed_dims[1], 0.0]),
                    ],
                    bed_grid_stroke(x),
                );
            }
            for mm in (0..=bed_dims[1] as usize).step_by(10) {
                let y = bed_min[1] + mm as f64;
                painter.line_segment(
                    [
                        project([bed_min[0], y, 0.0]),
                        project([bed_min[0] + bed_dims[0], y, 0.0]),
                    ],
                    bed_grid_stroke(y),
                );
            }
            painter.add(egui::Shape::closed_line(corners.to_vec(), outline));
            if (corners[1] - corners[0]).length() > 140.0 {
                for mm in (0..=bed_dims[0] as usize).step_by(50) {
                    let x = bed_min[0] + mm as f64;
                    let p = project([x, bed_min[1] - 4.0, 0.0]);
                    painter.text(
                        p,
                        egui::Align2::CENTER_TOP,
                        format!("{mm}"),
                        label_font.clone(),
                        tick_color,
                    );
                }
            }
            if (corners[3] - corners[0]).length() > 140.0 {
                for mm in (50..=bed_dims[1] as usize).step_by(50) {
                    let y = bed_min[1] + mm as f64;
                    let p = project([bed_min[0] - 4.0, y, 0.0]);
                    painter.text(
                        p,
                        egui::Align2::RIGHT_CENTER,
                        format!("{mm}"),
                        label_font.clone(),
                        tick_color,
                    );
                }
            }
            let front_pos = project([bed_min[0] + bed_dims[0] * 0.5, bed_min[1] - 14.0, 0.0]);
            painter.text(
                front_pos,
                egui::Align2::CENTER_TOP,
                "FRONT",
                egui::FontId::proportional(10.5),
                front_color,
            );
        }
        BedShape::Delta { radius_mm } => {
            let ring = || -> Vec<Pos2> {
                (0..=96)
                    .map(|index| {
                        let angle = std::f64::consts::TAU * index as f64 / 96.0;
                        project([radius_mm * angle.cos(), radius_mm * angle.sin(), 0.0])
                    })
                    .collect()
            };
            painter.add(egui::Shape::convex_polygon(ring(), BED_FILL, Stroke::NONE));
            // The same square grid as a box plate, cut to the round plate edge.
            let count = (radius_mm / 10.0).floor() as i64;
            for step in -count..=count {
                let offset = step as f64 * 10.0;
                let Some(half) = circle_chord_half(radius_mm, offset) else {
                    continue;
                };
                painter.line_segment(
                    [project([offset, -half, 0.0]), project([offset, half, 0.0])],
                    bed_grid_stroke(offset),
                );
                painter.line_segment(
                    [project([-half, offset, 0.0]), project([half, offset, 0.0])],
                    bed_grid_stroke(offset),
                );
            }
            painter.add(egui::Shape::closed_line(ring(), outline));
            let span_px =
                (project([radius_mm, 0.0, 0.0]) - project([-radius_mm, 0.0, 0.0])).length();
            if span_px > 140.0 {
                for (pt, text) in [
                    ([radius_mm + 14.0, 0.0, 0.0], format!("+X {:.0}", radius_mm)),
                    (
                        [-radius_mm - 14.0, 0.0, 0.0],
                        format!("-X {:.0}", radius_mm),
                    ),
                    ([0.0, radius_mm + 14.0, 0.0], format!("+Y {:.0}", radius_mm)),
                ] {
                    painter.text(
                        project(pt),
                        egui::Align2::CENTER_CENTER,
                        text,
                        label_font.clone(),
                        tick_color,
                    );
                }
            }
            let front_pos = project([0.0, -radius_mm - 10.0, 0.0]);
            painter.text(
                front_pos,
                egui::Align2::CENTER_TOP,
                "FRONT",
                egui::FontId::proportional(10.5),
                front_color,
            );
        }
    }
    draw_bed_axes_3d(painter, project, bed);
}

#[derive(Debug, Clone, Copy)]
pub enum BedShape {
    Box { width_mm: f64, height_mm: f64 },
    Delta { radius_mm: f64 },
}

/// Scale a colour's brightness and keep it opaque. `Color32::gamma_multiply` scales the
/// alpha too, which made the parts see-through: the bed grid and the axes then showed
/// through the body, and the look changed as the camera turned.
fn shade(color: Color32, factor: f32) -> Color32 {
    let [r, g, b, _] = color.to_array();
    let factor = factor.clamp(0.0, 1.0);
    Color32::from_rgb(
        (r as f32 * factor) as u8,
        (g as f32 * factor) as u8,
        (b as f32 * factor) as u8,
    )
}

const LIMIT_LINE: Color32 = Color32::from_rgb(96, 148, 190);
const LIMIT_VIOLATED_LINE: Color32 = Color32::from_rgb(236, 96, 88);

/// Radius the effector may reach at `z`, read straight from the envelope the slicer
/// audits every move against. This file keeps no cone formula of its own, so the
/// picture cannot drift from the guard.
pub fn limit_radius_at(envelope: &Envelope, z: f64) -> f64 {
    match envelope {
        Envelope::Delta(delta) => delta.allowed_radius(z),
        // A box bound has no radius; the drawing uses its four upright edges instead.
        Envelope::Box(_) => 0.0,
    }
}

/// Highest Z the envelope allows.
pub fn envelope_max_z(envelope: &Envelope) -> f64 {
    match envelope {
        Envelope::Delta(delta) => delta.max_z_mm,
        Envelope::Box(boxed) => boxed.max_z_mm,
    }
}

/// Wireframe of the machine limits above the plate: the upright wall, the delta cone
/// rings and the top ring, or the box edges. Red when the plate breaks a limit.
pub(crate) fn draw_envelope_3d(
    painter: &egui::Painter,
    project: &dyn Fn([f64; 3]) -> Pos2,
    envelope: &Envelope,
    violated: bool,
    top_z_mm: f64,
) {
    let colour = if violated {
        LIMIT_VIOLATED_LINE
    } else {
        LIMIT_LINE
    };
    let stroke = Stroke::new(if violated { 1.6_f32 } else { 1.0_f32 }, colour);
    let faint = Stroke::new(0.6_f32, colour.gamma_multiply(0.65));
    const SEGMENTS: usize = 96;
    let ring = |radius: f64, z: f64| -> Vec<Pos2> {
        (0..=SEGMENTS)
            .map(|index| {
                let angle = std::f64::consts::TAU * index as f64 / SEGMENTS as f64;
                project([radius * angle.cos(), radius * angle.sin(), z])
            })
            .collect()
    };
    // The drawn limits stop just above the tallest part: the full 337 mm cone over a
    // 60 mm part would only add lines that leave the canvas.
    let top = top_z_mm.clamp(1.0, envelope_max_z(envelope));
    match envelope {
        Envelope::Delta(delta) => {
            let bed_radius_mm = delta.bed_radius_mm;
            let cone_start_z_mm = delta.cone_start_z_mm;
            let wall_top = cone_start_z_mm.min(top);
            let wall_radius = limit_radius_at(envelope, wall_top);
            painter.add(egui::Shape::closed_line(
                ring(bed_radius_mm, wall_top),
                stroke,
            ));
            if top > cone_start_z_mm {
                let tip = limit_radius_at(envelope, top);
                painter.add(egui::Shape::closed_line(ring(tip, top), stroke));
                // One ring per 20 mm of cone height shows the taper from every angle.
                let span = top - cone_start_z_mm;
                let steps = (span / 20.0).ceil().clamp(1.0, 12.0) as usize;
                for step in 1..steps {
                    let z = cone_start_z_mm + span * step as f64 / steps as f64;
                    painter.add(egui::Shape::closed_line(
                        ring(limit_radius_at(envelope, z), z),
                        faint,
                    ));
                }
            }
            for index in 0..8 {
                let angle = std::f64::consts::TAU * index as f64 / 8.0;
                let (cos, sin) = (angle.cos(), angle.sin());
                painter.line_segment(
                    [
                        project([bed_radius_mm * cos, bed_radius_mm * sin, 0.0]),
                        project([wall_radius * cos, wall_radius * sin, wall_top]),
                    ],
                    faint,
                );
                if top > cone_start_z_mm {
                    let tip = limit_radius_at(envelope, top);
                    painter.line_segment(
                        [
                            project([wall_radius * cos, wall_radius * sin, wall_top]),
                            project([tip * cos, tip * sin, top]),
                        ],
                        stroke,
                    );
                }
            }
        }
        Envelope::Box(boxed) => {
            let width_mm = boxed.bed_x_mm;
            let height_mm = boxed.bed_y_mm;
            let corners = [
                [0.0, 0.0],
                [width_mm, 0.0],
                [width_mm, height_mm],
                [0.0, height_mm],
            ];
            painter.add(egui::Shape::closed_line(
                corners
                    .iter()
                    .map(|[x, y]| project([*x, *y, top]))
                    .collect(),
                stroke,
            ));
            for corner in corners {
                painter.line_segment(
                    [
                        project([corner[0], corner[1], 0.0]),
                        project([corner[0], corner[1], top]),
                    ],
                    stroke,
                );
            }
        }
    }
}

/// Colour of an extruded arc move. Arcs are G2/G3 and need their own colour so a
/// rounded wall is easy to tell from a line of short chords.
pub const ARC_COLOR: Color32 = Color32::from_rgb(108, 210, 255);
/// Colour of a Z-hop travel. The move is retracted and above the layer plane, so it
/// must never look like a normal travel that could drag the nozzle through the part.
pub const HOP_COLOR: Color32 = Color32::from_rgb(238, 120, 212);
/// Colour of an extruded support move. The emitter writes `; TYPE:support` around these
/// paths, so the tree branches show apart from the part they carry.
pub const SUPPORT_COLOR: Color32 = Color32::from_rgb(116, 220, 140);
pub const SUPPORT_INTERFACE_COLOR: Color32 = Color32::from_rgb(160, 240, 134);
pub const OUTER_WALL_COLOR: Color32 = Color32::from_rgb(255, 152, 56);
pub const INNER_WALL_COLOR: Color32 = Color32::from_rgb(245, 208, 92);
pub const SOLID_INFILL_COLOR: Color32 = Color32::from_rgb(198, 122, 224);
pub const SPARSE_INFILL_COLOR: Color32 = Color32::from_rgb(218, 94, 80);
pub const OVERHANG_COLOR: Color32 = Color32::from_rgb(76, 172, 250);
pub const BRIDGE_COLOR: Color32 = Color32::from_rgb(104, 134, 255);
pub const BRIM_COLOR: Color32 = Color32::from_rgb(94, 174, 168);
pub const IRONING_COLOR: Color32 = Color32::from_rgb(116, 205, 232);
/// Colour of the active move and its nozzle marker while scrubbing inside a layer.
pub const ACTIVE_MOVE_COLOR: Color32 = Color32::from_rgb(255, 238, 120);

/// Parsed `; TYPE:...` feature role for PrusaSlicer-style toolpath colouring.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum FeatureRole {
    #[default]
    OuterWall,
    InnerWall,
    SolidInfill,
    SparseInfill,
    Overhang,
    Bridge,
    Brim,
    Support,
    SupportInterface,
    Ironing,
}

impl FeatureRole {
    pub const ALL: [FeatureRole; 10] = [
        Self::OuterWall,
        Self::InnerWall,
        Self::SolidInfill,
        Self::SparseInfill,
        Self::Overhang,
        Self::Bridge,
        Self::Brim,
        Self::Support,
        Self::SupportInterface,
        Self::Ironing,
    ];

    /// The role's place in [`FeatureRole::ALL`]. The list is the only source of the
    /// order, so the list and the indexes cannot drift apart. A new variant must join
    /// the list; the exhaustive matches on `label` and `color` make that visible.
    pub fn index(self) -> usize {
        Self::ALL
            .iter()
            .position(|role| *role == self)
            .expect("FeatureRole::ALL must list every role")
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::OuterWall => "External perimeter",
            Self::InnerWall => "Perimeter",
            Self::SolidInfill => "Solid infill",
            Self::SparseInfill => "Sparse infill",
            Self::Overhang => "Overhang perimeter",
            Self::Bridge => "Bridge infill",
            Self::Brim => "Brim",
            Self::Support => "Support material",
            Self::SupportInterface => "Support interface",
            Self::Ironing => "Ironing",
        }
    }

    fn from_type_comment(kind: &str) -> Self {
        match kind.trim() {
            "support_interface" => Self::SupportInterface,
            k if k.starts_with("support") => Self::Support,
            "ironing" => Self::Ironing,
            "skirt" | "brim" => Self::Brim,
            "bridge" => Self::Bridge,
            "overhang" => Self::Overhang,
            "inner_wall" => Self::InnerWall,
            "solid_fill" | "solid_infill" => Self::SolidInfill,
            "sparse_fill" | "sparse_infill" => Self::SparseInfill,
            _ => Self::OuterWall,
        }
    }

    pub fn color(self) -> Color32 {
        match self {
            Self::OuterWall => OUTER_WALL_COLOR,
            Self::InnerWall => INNER_WALL_COLOR,
            Self::SolidInfill => SOLID_INFILL_COLOR,
            Self::SparseInfill => SPARSE_INFILL_COLOR,
            Self::Overhang => OVERHANG_COLOR,
            Self::Bridge => BRIDGE_COLOR,
            Self::Brim => BRIM_COLOR,
            Self::Support => SUPPORT_COLOR,
            Self::SupportInterface => SUPPORT_INTERFACE_COLOR,
            Self::Ironing => IRONING_COLOR,
        }
    }
}

/// Cross-section of the 1.75 mm stock every bundled profile uses, mm². The melt rate of
/// a move is its extrusion per millimetre of path times this area times the feed.
pub const FILAMENT_AREA_MM2: f64 = std::f64::consts::PI * 0.875 * 0.875;

/// How the preview colours a move.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PreviewColor {
    /// One colour per feature role (PrusaSlicer style).
    #[default]
    Role,
    /// Adaptive / fixed layer height (mm).
    LayerHeight,
    /// Melt rate of the move against the flow ceiling printed in the file header.
    Flow,
    /// Part-cooling fan percentage in force while the move prints.
    Cooling,
    /// Highlight G2/G3 fitted arcs vs linear G1 moves.
    Arcs,
    /// Local path curvature / tight-corner damping intensity.
    Curvature,
    /// Hotend thermal reservoir load relative to steady-state melt ceiling.
    ThermalLoad,
}

impl PreviewColor {
    pub const ALL: [PreviewColor; 7] = [
        PreviewColor::Role,
        PreviewColor::LayerHeight,
        PreviewColor::Flow,
        PreviewColor::Cooling,
        PreviewColor::Arcs,
        PreviewColor::Curvature,
        PreviewColor::ThermalLoad,
    ];

    pub fn label(&self) -> &'static str {
        match self {
            PreviewColor::Role => "Feature type",
            PreviewColor::LayerHeight => "Layer height",
            PreviewColor::Flow => "Flow",
            PreviewColor::Cooling => "Cooling",
            PreviewColor::Arcs => "Arcs",
            PreviewColor::Curvature => "Curvature",
            PreviewColor::ThermalLoad => "Thermal load",
        }
    }

    pub fn as_key(self) -> &'static str {
        match self {
            PreviewColor::Role => "role",
            PreviewColor::LayerHeight => "layer-height",
            PreviewColor::Flow => "flow",
            PreviewColor::Cooling => "cooling",
            PreviewColor::Arcs => "arcs",
            PreviewColor::Curvature => "curvature",
            PreviewColor::ThermalLoad => "thermal-load",
        }
    }

    pub fn from_key(key: &str) -> Self {
        match key.trim().to_ascii_lowercase().replace('_', "-").as_str() {
            "layer-height" | "layerheight" => PreviewColor::LayerHeight,
            "flow" => PreviewColor::Flow,
            "cooling" => PreviewColor::Cooling,
            "arcs" => PreviewColor::Arcs,
            "curvature" => PreviewColor::Curvature,
            "thermal-load" | "thermalload" => PreviewColor::ThermalLoad,
            _ => PreviewColor::Role,
        }
    }
}

/// Layer height colour ramp: fine (0.08 mm, blue) -> mid (0.16 mm, green) -> thick (0.28 mm, orange).
pub fn layer_height_colour(height_mm: f32, min_mm: f32, max_mm: f32) -> Color32 {
    let span = (max_mm - min_mm).max(0.02);
    let ratio = ((height_mm - min_mm) / span).clamp(0.0, 1.0);
    let lerp = |a: [f32; 3], b: [f32; 3], t: f32| -> Color32 {
        Color32::from_rgb(
            (a[0] + (b[0] - a[0]) * t) as u8,
            (a[1] + (b[1] - a[1]) * t) as u8,
            (a[2] + (b[2] - a[2]) * t) as u8,
        )
    };
    let fine = [64.0, 148.0, 240.0];
    let mid = [94.0, 214.0, 128.0];
    let thick = [245.0, 148.0, 56.0];
    if ratio < 0.5 {
        lerp(fine, mid, ratio * 2.0)
    } else {
        lerp(mid, thick, (ratio - 0.5) * 2.0)
    }
}

/// Low melt rate to the ceiling: teal, amber, red.
pub fn flow_colour(flow_mm3_s: f32, ceiling_mm3_s: f32) -> Color32 {
    let ratio = if ceiling_mm3_s > 1e-6 {
        (flow_mm3_s / ceiling_mm3_s).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let lerp = |a: [f32; 3], b: [f32; 3], t: f32| -> Color32 {
        Color32::from_rgb(
            (a[0] + (b[0] - a[0]) * t) as u8,
            (a[1] + (b[1] - a[1]) * t) as u8,
            (a[2] + (b[2] - a[2]) * t) as u8,
        )
    };
    let cool = [66.0, 196.0, 214.0];
    let mid = [250.0, 208.0, 72.0];
    let hot = [232.0, 72.0, 64.0];
    if ratio < 0.5 {
        lerp(cool, mid, ratio * 2.0)
    } else {
        lerp(mid, hot, (ratio - 0.5) * 2.0)
    }
}

/// Fan off to fan full: grey-blue to bright cyan.
pub fn cooling_colour(fan_pct: f32) -> Color32 {
    let t = (fan_pct / 100.0).clamp(0.0, 1.0);
    Color32::from_rgb(
        (74.0 + (126.0 - 74.0) * t) as u8,
        (84.0 + (214.0 - 84.0) * t) as u8,
        (96.0 + (255.0 - 96.0) * t) as u8,
    )
}

#[derive(Debug, Clone, Copy)]
pub struct Segment {
    pub a: [f64; 2],
    pub b: [f64; 2],
    pub extruding: bool,
    pub arc: bool,
    /// True when a non-extruding move runs above the layer plane: a sloped, spiral or
    /// vertical Z-hop. The lift itself is a pure Z move and has no XY segment.
    pub hop: bool,
    /// Melt rate of the move, mm³/s. Zero on travels.
    pub flow_mm3_s: f32,
    /// Part-cooling fan in force while the move runs, percent.
    pub fan_pct: f32,
    /// True under a `; TYPE:support` block: a tree branch or its contact interface.
    pub support: bool,
    /// Parsed `; TYPE:...` feature role.
    pub role: FeatureRole,
}

/// Curvature intensity colour ramp: straight (teal) -> medium curve (amber) -> tight corner (red).
pub fn curvature_colour(seg_len_mm: f32, is_arc: bool) -> Color32 {
    if is_arc {
        return Color32::from_rgb(245, 165, 55);
    }
    if seg_len_mm < 0.6 {
        Color32::from_rgb(235, 75, 75)
    } else if seg_len_mm < 2.0 {
        Color32::from_rgb(245, 185, 65)
    } else {
        Color32::from_rgb(65, 185, 200)
    }
}

/// Thermal reservoir load ramp: steady (green) -> high load (amber) -> burst/droop risk (red).
pub fn thermal_load_colour(flow_mm3_s: f32, ceiling_mm3_s: f32) -> Color32 {
    let ratio = (flow_mm3_s / ceiling_mm3_s.max(0.1)).clamp(0.0, 1.5);
    if ratio >= 0.95 {
        Color32::from_rgb(235, 70, 70)
    } else if ratio >= 0.70 {
        Color32::from_rgb(245, 180, 60)
    } else {
        Color32::from_rgb(80, 200, 120)
    }
}

impl Segment {
    pub fn length_mm(&self) -> f64 {
        let dx = self.b[0] - self.a[0];
        let dy = self.b[1] - self.a[1];
        (dx * dx + dy * dy).sqrt()
    }

    /// Role or move kind for the move scrubber readout.
    pub fn move_label(&self) -> &'static str {
        if self.extruding {
            self.role.label()
        } else if self.hop {
            "Z-hop"
        } else {
            "Travel"
        }
    }

    /// Colour and line width for one move under the chosen overlay.
    pub fn colour(&self, mode: PreviewColor, ceiling_mm3_s: f32) -> (Color32, f32) {
        if self.hop && !self.extruding {
            return (HOP_COLOR, 0.9_f32);
        }
        if self.extruding {
            return match mode {
                PreviewColor::Role => (
                    self.role.color(),
                    if self.support { 1.3_f32 } else { 1.2_f32 },
                ),
                PreviewColor::LayerHeight => (OUTER_WALL_COLOR, 1.2_f32),
                PreviewColor::Flow => (flow_colour(self.flow_mm3_s, ceiling_mm3_s), 1.2_f32),
                PreviewColor::Cooling => (cooling_colour(self.fan_pct), 1.2_f32),
                PreviewColor::Arcs if self.arc => (ARC_COLOR, 1.3_f32),
                PreviewColor::Arcs => (Color32::from_rgb(122, 134, 150), 1.0_f32),
                PreviewColor::Curvature => {
                    let dx = self.b[0] - self.a[0];
                    let dy = self.b[1] - self.a[1];
                    let len = (dx * dx + dy * dy).sqrt();
                    (curvature_colour(len as f32, self.arc), 1.25_f32)
                }
                PreviewColor::ThermalLoad => (
                    thermal_load_colour(self.flow_mm3_s, ceiling_mm3_s),
                    1.25_f32,
                ),
            };
        }
        (Color32::from_rgb(55, 82, 110), 0.7_f32)
    }
}

#[derive(Debug, Clone, Default)]
pub struct PreviewLayer {
    pub z: f64,
    pub segments: Vec<Segment>,
    /// Outer-wall seam points in millimetres, parsed from `; SEAM: X Y` comments.
    pub seam_markers: Vec<[f64; 2]>,
}

#[derive(Debug, Clone, Default)]
pub struct ToolpathPreview {
    pub layers: Vec<PreviewLayer>,
    pub bounds: Option<[f64; 4]>,
    /// The effective hotend flow ceiling the file was made with, mm³/s. Read from the
    /// header comment, so the flow overlay is scaled by the same number the emitter used.
    pub flow_limit_mm3_s: f64,
    /// Total extruded path length per `FeatureRole`, in mm (for the Legend breakdown).
    /// The length follows `FeatureRole::ALL`, and a role's index is its position in that
    /// list, so every lookup stays in bounds.
    pub role_path_mm: [f64; FeatureRole::ALL.len()],
    /// Min and max layer thicknesses (mm) observed across layers.
    pub layer_height_range_mm: (f32, f32),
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
        let mut feed_mm_min = 0.0;
        let mut fan_pct = 0.0f32;
        let mut support = false;
        let mut role = FeatureRole::OuterWall;

        for raw_line in gcode.lines() {
            let line = raw_line.trim();
            if let Some(comment) = line.strip_prefix(';') {
                let comment = comment.trim();
                if let Some(kind) = comment.strip_prefix("TYPE:") {
                    role = FeatureRole::from_type_comment(kind);
                    support = matches!(role, FeatureRole::Support | FeatureRole::SupportInterface);
                } else if let Some(seam) = comment.strip_prefix("SEAM:") {
                    let values: Vec<f64> = seam
                        .split_whitespace()
                        .filter_map(|value| value.parse::<f64>().ok())
                        .collect();
                    if values.len() == 2 {
                        current.seam_markers.push([values[0], values[1]]);
                    }
                } else if comment.starts_with("LAYER:") {
                    if seen_layer_comment {
                        preview.layers.push(std::mem::take(&mut current));
                    }
                    seen_layer_comment = true;
                } else if let Some(z) = comment.strip_prefix("Z:") {
                    if let Ok(z) = z.trim().parse::<f64>() {
                        current.z = z;
                    }
                } else if let Some(limit) = comment.strip_prefix("flow limit:") {
                    if let Some(value) = limit.split_whitespace().next() {
                        if let Ok(value) = value.parse::<f64>() {
                            preview.flow_limit_mm3_s = value;
                        }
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
            if command == "M106" {
                if let Some(value) = word_value(line, 'S') {
                    fan_pct = (value / 2.55).clamp(0.0, 100.0) as f32;
                }
                continue;
            }
            if let Some(feed) = word_value(line, 'F') {
                feed_mm_min = feed;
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
            let extruded_mm = e
                .map(|value| {
                    if absolute_e {
                        (value - last_e).max(0.0)
                    } else {
                        value.max(0.0)
                    }
                })
                .unwrap_or(0.0);
            let feed_mm_s = feed_mm_min / 60.0;
            let melt_rate = |length_mm: f64| -> f32 {
                if extruding && length_mm > 1e-9 && feed_mm_s > 0.0 {
                    (extruded_mm / length_mm * FILAMENT_AREA_MM2 * feed_mm_s) as f32
                } else {
                    0.0
                }
            };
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
                        let samples = sample_arc([x, y], [nx, ny], center, direction, 0.25);
                        let total: f64 = samples
                            .windows(2)
                            .map(|pair| {
                                ((pair[1][0] - pair[0][0]).powi(2)
                                    + (pair[1][1] - pair[0][1]).powi(2))
                                .sqrt()
                            })
                            .sum();
                        let flow = melt_rate(total);
                        let mut previous = [x, y];
                        for sample in samples {
                            let segment = Segment {
                                a: previous,
                                b: sample,
                                extruding,
                                arc: true,
                                hop: false,
                                flow_mm3_s: flow,
                                fan_pct,
                                support,
                                role,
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
                    let length = ((nx - x).powi(2) + (ny - y).powi(2)).sqrt();
                    let segment = Segment {
                        a: [x, y],
                        b: [nx, ny],
                        extruding,
                        arc: false,
                        // The segment starts at `z` and may end at `next_z`. A lifted
                        // travel is anywhere above the plane of the layer it belongs to.
                        hop: !extruding && next_z.unwrap_or(z).max(z) > current.z + 1e-6,
                        flow_mm3_s: melt_rate(length),
                        fan_pct,
                        support,
                        role,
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
        let mut min_h = f32::INFINITY;
        let mut max_h = 0.0_f32;
        let mut prev_z = 0.0_f64;
        for (idx, layer) in preview.layers.iter().enumerate() {
            let dz = if idx == 0 {
                layer.z
            } else {
                (layer.z - prev_z).max(0.01)
            } as f32;
            prev_z = layer.z;
            min_h = min_h.min(dz);
            max_h = max_h.max(dz);
            for seg in &layer.segments {
                if seg.extruding {
                    let len =
                        ((seg.b[0] - seg.a[0]).powi(2) + (seg.b[1] - seg.a[1]).powi(2)).sqrt();
                    preview.role_path_mm[seg.role.index()] += len;
                }
            }
        }
        preview.layer_height_range_mm = if min_h.is_finite() {
            (min_h, max_h.max(min_h + 0.01))
        } else {
            (0.08, 0.28)
        };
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
        color_mode: PreviewColor,
        active_move: Option<usize>,
    ) {
        let painter = painter.with_clip_rect(rect);
        draw_bed(&painter, rect, bed, zoom, pan);
        let transform = BedTransform::with_view(rect, bed, zoom, pan);
        let Some(layer) = self.layers.get(layer) else {
            return;
        };
        let ceiling = self.flow_limit_mm3_s as f32;
        for segment in &layer.segments {
            if !show_travel && !segment.extruding {
                continue;
            }
            let (color, width) = segment.colour(color_mode, ceiling);
            painter.line_segment(
                [transform.point(segment.a), transform.point(segment.b)],
                Stroke::new(width, color),
            );
        }
        for seam in &layer.seam_markers {
            let pos = transform.point(*seam);
            painter.circle_filled(pos, 3.0, SEAM_MARKER_COLOR);
            painter.circle_stroke(
                pos,
                3.0_f32,
                Stroke::new(1.0_f32, Color32::from_rgb(30, 35, 45)),
            );
        }
        if let Some(segment) = active_move.and_then(|index| layer.segments.get(index)) {
            paint_active_move(
                &painter,
                transform.point(segment.a),
                transform.point(segment.b),
                segment.extruding,
            );
        }
    }
}

/// Draw one highlighted segment with a nozzle marker at its end.
pub fn paint_active_move(painter: &egui::Painter, a: Pos2, b: Pos2, extruding: bool) {
    let halo = if extruding { 6.0_f32 } else { 4.5_f32 };
    let core = if extruding { 3.0_f32 } else { 2.2_f32 };
    painter.line_segment(
        [a, b],
        Stroke::new(halo, Color32::from_rgba_unmultiplied(10, 20, 30, 190)),
    );
    painter.line_segment([a, b], Stroke::new(core, ACTIVE_MOVE_COLOR));
    painter.circle_filled(b, 4.5, Color32::from_rgba_unmultiplied(15, 18, 22, 235));
    painter.circle_stroke(b, 4.5, Stroke::new(2.0_f32, ACTIVE_MOVE_COLOR));
    painter.circle_filled(b, 1.4, Color32::WHITE);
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
    painter.rect_filled(rect, 6.0, CANVAS_FILL);
    painter.rect_stroke(
        rect,
        6.0,
        Stroke::new(1.0_f32, Color32::from_rgb(53, 64, 76)),
        StrokeKind::Inside,
    );
    let transform = BedTransform::with_view(rect, bed, zoom, pan);
    let outline = Stroke::new(1.5_f32, BED_OUTLINE);
    match bed {
        BedShape::Box {
            width_mm,
            height_mm,
        } => {
            let plate = Rect::from_two_pos(
                transform.point([0.0, height_mm]),
                transform.point([width_mm, 0.0]),
            );
            painter.rect_filled(plate, 2.0, BED_FILL);
            let mut x = 10.0;
            while x < width_mm {
                transform.line(painter, [x, 0.0], [x, height_mm], bed_grid_stroke(x));
                x += 10.0;
            }
            let mut y = 10.0;
            while y < height_mm {
                transform.line(painter, [0.0, y], [width_mm, y], bed_grid_stroke(y));
                y += 10.0;
            }
            painter.rect_stroke(plate, 1.0, outline, StrokeKind::Inside);
        }
        BedShape::Delta { radius_mm } => {
            let center = transform.point([0.0, 0.0]);
            let radius = radius_mm as f32 * transform.scale;
            painter.circle_filled(center, radius, BED_FILL);
            for fraction in [0.25, 0.5, 0.75] {
                painter.circle_stroke(center, radius * fraction, Stroke::new(0.5_f32, BED_GRID));
            }
            for angle in [0.0, 0.25, 0.5, 0.75] {
                let direction = std::f64::consts::TAU * angle;
                transform.line(
                    painter,
                    [0.0, 0.0],
                    [radius_mm * direction.cos(), radius_mm * direction.sin()],
                    Stroke::new(0.5_f32, BED_GRID),
                );
            }
            painter.circle_stroke(center, radius, outline);
        }
    }
}

/// Isometric mesh view with an orbit camera. Bed coordinates and the imported triangle
/// soup use the same millimetre space as slicing, so this previews the actual placed mesh.
/// Optional Place-on-Face or paint hover state for `draw_meshes_3d`.
#[derive(Debug, Clone, Copy)]
pub struct FaceOverlay {
    pub part_index: usize,
    /// Unit outward normal and plane distance (`dot(normal, v0)`) of the hovered face.
    pub hovered_plane: Option<([f32; 3], f32)>,
    /// The exact triangle under the pointer while painting.
    pub hovered_triangle: Option<usize>,
}

pub(crate) type PlaneBucket = (i32, i32, i32, i32);

pub(crate) fn plane_bucket(normal: [f32; 3], v0: [f64; 3]) -> PlaneBucket {
    let dist = normal[0] * v0[0] as f32 + normal[1] * v0[1] as f32 + normal[2] * v0[2] as f32;
    (
        (normal[0] * 16.0).round() as i32,
        (normal[1] * 16.0).round() as i32,
        (normal[2] * 16.0).round() as i32,
        (dist * 4.0).round() as i32,
    )
}

pub(crate) fn candidate_face_planes(triangles: &[[[f64; 3]; 3]]) -> HashSet<PlaneBucket> {
    let mut areas: HashMap<PlaneBucket, f64> = HashMap::new();
    let mut total_area = 0.0_f64;
    for tri in triangles {
        let ux = tri[1][0] - tri[0][0];
        let uy = tri[1][1] - tri[0][1];
        let uz = tri[1][2] - tri[0][2];
        let vx = tri[2][0] - tri[0][0];
        let vy = tri[2][1] - tri[0][1];
        let vz = tri[2][2] - tri[0][2];
        let nx = uy * vz - uz * vy;
        let ny = uz * vx - ux * vz;
        let nz = ux * vy - uy * vx;
        let len = (nx * nx + ny * ny + nz * nz).sqrt();
        if len <= 1e-12 {
            continue;
        }
        let area = 0.5 * len;
        total_area += area;
        let unit = [(nx / len) as f32, (ny / len) as f32, (nz / len) as f32];
        let bucket = plane_bucket(unit, tri[0]);
        *areas.entry(bucket).or_insert(0.0) += area;
    }
    let min_area = (total_area * 0.003).clamp(2.0, 25.0);
    let mut ranked: Vec<(PlaneBucket, f64)> = areas.into_iter().collect();
    ranked.sort_by(|a, b| b.1.total_cmp(&a.1));
    let mut result: HashSet<PlaneBucket> = ranked
        .iter()
        .filter(|(_, area)| *area >= min_area)
        .take(32)
        .map(|(bucket, _)| *bucket)
        .collect();
    if result.is_empty() {
        for (bucket, _) in ranked.into_iter().take(6) {
            result.insert(bucket);
        }
    }
    result
}

/// True when the guard rejects the point, so a red face means the same thing as a
/// refused move in the slice audit.
pub(crate) fn outside_point(machine: &Machine, v: &[f64; 3]) -> bool {
    machine.check_point(Point3::new(v[0], v[1], v[2])).is_err()
}

pub(crate) fn vertex_out_of_bed(v: [f64; 3], bed: BedShape) -> bool {
    match bed {
        BedShape::Delta { radius_mm } => v[0].hypot(v[1]) > radius_mm + 1e-6,
        BedShape::Box {
            width_mm,
            height_mm,
        } => v[0] < -1e-6 || v[0] > width_mm + 1e-6 || v[1] < -1e-6 || v[1] > height_mm + 1e-6,
    }
}

/// Return indices of parts with at least one vertex outside `limits`.
pub fn compute_outside_parts(limits: Option<&Machine>, parts: &[PackedPart]) -> Vec<usize> {
    match limits {
        Some(machine) => parts
            .iter()
            .enumerate()
            .filter(|(_, part)| {
                part.mesh
                    .triangles
                    .iter()
                    .any(|triangle| triangle.iter().any(|v| outside_point(machine, v)))
            })
            .map(|(index, _)| index)
            .collect(),
        None => Vec::new(),
    }
}

/// Draw an empty 3D build plate with its machine volume wireframe so the Plater is
/// immediately spatial and orbitable before any models are loaded.
#[allow(clippy::too_many_arguments)]
pub fn draw_empty_bed_3d(
    painter: &egui::Painter,
    rect: Rect,
    bed: BedShape,
    limits: Option<&Machine>,
    yaw: f32,
    pitch: f32,
    zoom: f32,
    pan: egui::Vec2,
) {
    let painter = painter.with_clip_rect(rect);
    painter.rect_filled(rect, 6.0, CANVAS_FILL);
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
    let project = |v: [f64; 3]| -> Pos2 {
        project_mesh_point(v, center, yaw, pitch, scale, rect.center(), pan).0
    };
    draw_bed_plate_3d(&painter, &project, bed, bed_min, bed_dims);
    if let Some(machine) = limits {
        draw_envelope_3d(&painter, &project, &machine.envelope, false, 60.0);
    }
}

/// Draw grounded Z=0 footprint shadows, selection boxes, overlap highlights, and the
/// delta edge-margin guide ring underneath the 3D parts.
#[allow(clippy::too_many_arguments)]
pub fn draw_part_footprints_3d(
    painter: &egui::Painter,
    rect: Rect,
    bed: BedShape,
    parts: &[PackedPart],
    selected: Option<usize>,
    outside: &[usize],
    overlapping: &[(usize, usize)],
    show_delta_margin: bool,
    yaw: f32,
    pitch: f32,
    zoom: f32,
    pan: egui::Vec2,
) {
    let painter = painter.with_clip_rect(rect);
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
    let project = |v: [f64; 3]| -> Pos2 {
        project_mesh_point(v, center, yaw, pitch, scale, rect.center(), pan).0
    };

    if show_delta_margin {
        if let BedShape::Delta { radius_mm } = bed {
            let safe_r = (radius_mm - slicebear_core::placement::DELTA_EDGE_MARGIN_MM).max(0.0);
            let ring: Vec<Pos2> = (0..=72)
                .map(|i| {
                    let a = std::f64::consts::TAU * i as f64 / 72.0;
                    project([safe_r * a.cos(), safe_r * a.sin(), 0.0])
                })
                .collect();
            painter.add(egui::Shape::closed_line(
                ring,
                Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(245, 195, 95, 130)),
            ));
        }
    }

    for (index, part) in parts.iter().enumerate() {
        let (min, max) = part.mesh.bounds();
        let corners = [
            project([min[0], min[1], 0.0]),
            project([max[0], min[1], 0.0]),
            project([max[0], max[1], 0.0]),
            project([min[0], max[1], 0.0]),
        ];
        let is_selected = selected == Some(index);
        let is_outside = outside.contains(&index);
        let is_overlap = overlapping.iter().any(|&(a, b)| a == index || b == index);
        let fill = if is_outside {
            Color32::from_rgba_unmultiplied(220, 60, 60, 48)
        } else if is_overlap {
            Color32::from_rgba_unmultiplied(235, 130, 60, 48)
        } else if is_selected {
            Color32::from_rgba_unmultiplied(255, 174, 76, 36)
        } else {
            Color32::from_rgba_unmultiplied(12, 16, 22, 68)
        };
        let stroke = if is_outside {
            Stroke::new(1.6_f32, Color32::from_rgb(240, 88, 88))
        } else if is_overlap {
            Stroke::new(1.6_f32, Color32::from_rgb(245, 150, 75))
        } else if is_selected {
            Stroke::new(1.4_f32, Color32::from_rgb(255, 180, 84))
        } else {
            Stroke::NONE
        };
        painter.add(egui::Shape::convex_polygon(corners.to_vec(), fill, stroke));
    }
}

struct CompassAxisSpec {
    index: usize,
    dir: [f32; 3],
    positive: bool,
    color: Color32,
    label: &'static str,
    tip: &'static str,
    primary_view: (f32, f32),
    opposite_view: (f32, f32),
}

const COMPASS_TOP_PITCH: f32 = 0.02;
const COMPASS_FRONT_PITCH: f32 = 1.54;
const COMPASS_SIDE_YAW: f32 = -std::f32::consts::FRAC_PI_2;
const COMPASS_BOTTOM_PITCH: f32 = std::f32::consts::PI - 0.02;

const COMPASS_AXES: [CompassAxisSpec; 6] = [
    CompassAxisSpec {
        index: 0,
        dir: [1.0, 0.0, 0.0],
        positive: true,
        color: Color32::from_rgb(232, 88, 88),
        label: "X",
        tip: "Right view (+X)",
        primary_view: (COMPASS_SIDE_YAW, COMPASS_FRONT_PITCH),
        opposite_view: (-COMPASS_SIDE_YAW, COMPASS_FRONT_PITCH),
    },
    CompassAxisSpec {
        index: 1,
        dir: [-1.0, 0.0, 0.0],
        positive: false,
        color: Color32::from_rgb(232, 88, 88),
        label: "-X",
        tip: "Left view (-X)",
        primary_view: (-COMPASS_SIDE_YAW, COMPASS_FRONT_PITCH),
        opposite_view: (COMPASS_SIDE_YAW, COMPASS_FRONT_PITCH),
    },
    CompassAxisSpec {
        index: 2,
        dir: [0.0, 1.0, 0.0],
        positive: true,
        color: Color32::from_rgb(98, 205, 114),
        label: "Y",
        tip: "Back view (+Y)",
        primary_view: (std::f32::consts::PI, COMPASS_FRONT_PITCH),
        opposite_view: (0.0, COMPASS_FRONT_PITCH),
    },
    CompassAxisSpec {
        index: 3,
        dir: [0.0, -1.0, 0.0],
        positive: false,
        color: Color32::from_rgb(98, 205, 114),
        label: "-Y",
        tip: "Front view (-Y)",
        primary_view: (0.0, COMPASS_FRONT_PITCH),
        opposite_view: (std::f32::consts::PI, COMPASS_FRONT_PITCH),
    },
    CompassAxisSpec {
        index: 4,
        dir: [0.0, 0.0, 1.0],
        positive: true,
        color: Color32::from_rgb(102, 158, 245),
        label: "Z",
        tip: "Top view (+Z)",
        primary_view: (0.0, COMPASS_TOP_PITCH),
        opposite_view: (0.0, COMPASS_BOTTOM_PITCH),
    },
    CompassAxisSpec {
        index: 5,
        dir: [0.0, 0.0, -1.0],
        positive: false,
        color: Color32::from_rgb(102, 158, 245),
        label: "-Z",
        tip: "Bottom view (-Z)",
        primary_view: (0.0, COMPASS_BOTTOM_PITCH),
        opposite_view: (0.0, COMPASS_TOP_PITCH),
    },
];

/// Bounding rect of the circular 6-axis orientation gizmo in the top-right corner of
/// `rect`, or `None` when the viewport is too small to display it without crowding.
pub fn view_compass_rect(rect: Rect) -> Option<Rect> {
    if rect.width() < 200.0 || rect.height() < 160.0 {
        return None;
    }
    let radius = 34.0;
    let margin = 14.0;
    let center = egui::pos2(rect.right() - margin - radius, rect.top() + margin + radius);
    Some(Rect::from_center_size(
        center,
        egui::vec2(radius * 2.0, radius * 2.0),
    ))
}

fn compass_snap_view(current_yaw: f32, current_pitch: f32, axis_index: usize) -> (f32, f32) {
    let spec = &COMPASS_AXES[axis_index.min(COMPASS_AXES.len() - 1)];
    let (target_yaw, target_pitch) = spec.primary_view;
    let yaw_diff = ((current_yaw - target_yaw + std::f32::consts::PI)
        .rem_euclid(std::f32::consts::TAU))
        - std::f32::consts::PI;
    let pitch_diff = current_pitch - target_pitch;
    if yaw_diff.abs() < 0.08 && pitch_diff.abs() < 0.08 {
        spec.opposite_view
    } else {
        spec.primary_view
    }
}

/// Interactive circular 6-axis 3D orientation gizmo in the top-right corner of the
/// viewport. Returns `Some((yaw, pitch))` when the user clicks one of the axis orbs.
pub fn draw_view_compass(
    ui: &mut egui::Ui,
    painter: &egui::Painter,
    rect: Rect,
    yaw: f32,
    pitch: f32,
) -> Option<(f32, f32)> {
    let compass_rect = view_compass_rect(rect)?;
    let painter = painter.with_clip_rect(rect);
    let resp = ui.interact(
        compass_rect,
        ui.id().with("view_compass"),
        egui::Sense::click(),
    );

    let center = compass_rect.center();
    let bg_radius = compass_rect.width() * 0.5;
    let pointer_pos = resp.hover_pos();
    let is_widget_hovered = pointer_pos.is_some_and(|p| p.distance(center) <= bg_radius);
    let bg_fill = if is_widget_hovered {
        Color32::from_rgba_unmultiplied(24, 30, 40, 170)
    } else {
        Color32::from_rgba_unmultiplied(16, 20, 27, 130)
    };
    let bg_stroke = if is_widget_hovered {
        Color32::from_rgba_unmultiplied(92, 110, 134, 180)
    } else {
        Color32::from_rgba_unmultiplied(56, 68, 84, 140)
    };
    painter.circle(center, bg_radius, bg_fill, Stroke::new(1.0_f32, bg_stroke));

    let len = 22.0_f32;
    let (sy, cy) = yaw.sin_cos();
    let (sp, cp) = pitch.sin_cos();
    let mut projected: Vec<(&CompassAxisSpec, f32, Pos2)> = COMPASS_AXES
        .iter()
        .map(|spec| {
            let v = spec.dir;
            let rx = v[0] * cy - v[1] * sy;
            let ry = v[0] * sy + v[1] * cy;
            let py = ry * cp + v[2] * sp;
            let depth = v[2] * cp - ry * sp;
            let tip = egui::pos2(center.x + rx * len, center.y - py * len);
            (spec, depth, tip)
        })
        .collect();
    // Draw back-to-front so nearer axes and orbs naturally overlap farther ones.
    projected.sort_by(|a, b| a.1.total_cmp(&b.1));

    let hit_axis = |pos: Pos2| -> Option<usize> {
        projected
            .iter()
            .rev()
            .find(|(_, _, tip)| pos.distance(*tip) <= 10.5)
            .map(|(spec, _, _)| spec.index)
    };
    let hovered_axis = pointer_pos.and_then(hit_axis);
    if hovered_axis.is_some() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }

    painter.circle_filled(center, 2.2, Color32::from_gray(180));
    for (spec, _depth, tip) in &projected {
        let hovered = hovered_axis == Some(spec.index);
        if spec.positive {
            painter.line_segment([center, *tip], Stroke::new(2.0_f32, spec.color));
            let orb_r = if hovered { 8.5 } else { 7.5 };
            painter.circle_filled(*tip, orb_r, spec.color);
            painter.text(
                *tip,
                egui::Align2::CENTER_CENTER,
                spec.label,
                egui::FontId::monospace(9.5),
                Color32::from_rgb(14, 18, 24),
            );
        } else {
            let orb_r = if hovered { 7.0 } else { 5.5 };
            painter.circle(
                *tip,
                orb_r,
                Color32::from_rgb(20, 25, 33),
                Stroke::new(1.5_f32, spec.color),
            );
            if hovered {
                painter.text(
                    *tip,
                    egui::Align2::CENTER_CENTER,
                    spec.label,
                    egui::FontId::monospace(8.5),
                    Color32::WHITE,
                );
            }
        }
        if hovered {
            let ring_r = if spec.positive { 9.5 } else { 8.0 };
            painter.circle_stroke(*tip, ring_r, Stroke::new(1.6_f32, Color32::WHITE));
        }
    }

    let tooltip = hovered_axis
        .and_then(|idx| COMPASS_AXES.get(idx))
        .map(|spec| spec.tip)
        .unwrap_or("Click an axis to snap camera view");
    let resp = resp.on_hover_text(tooltip);
    if resp.clicked() {
        let click_pos = resp.interact_pointer_pos().or(pointer_pos);
        if let Some(idx) = click_pos.and_then(hit_axis) {
            return Some(compass_snap_view(yaw, pitch, idx));
        }
    }
    None
}

pub(crate) fn overhang_heatmap_color(
    unit_n: [f32; 3],
    tri: &[[f64; 3]; 3],
    threshold_deg: f32,
) -> Option<[u8; 4]> {
    if tri[0][2].max(tri[1][2]).max(tri[2][2]) <= 0.25 || unit_n[2] >= 0.0 {
        return None;
    }
    let angle_deg = (-unit_n[2]).clamp(0.0, 1.0).asin().to_degrees();
    let warn_start = (threshold_deg - 10.0).max(5.0);
    if angle_deg < warn_start {
        return None;
    }
    let lerp = |a: [f32; 3], b: [f32; 3], t: f32| -> [u8; 4] {
        let t = t.clamp(0.0, 1.0);
        [
            (a[0] + (b[0] - a[0]) * t).round() as u8,
            (a[1] + (b[1] - a[1]) * t).round() as u8,
            (a[2] + (b[2] - a[2]) * t).round() as u8,
            255,
        ]
    };
    if angle_deg < threshold_deg {
        let t = (angle_deg - warn_start) / (threshold_deg - warn_start).max(1.0);
        Some(lerp([238.0, 198.0, 72.0], [242.0, 146.0, 52.0], t))
    } else {
        let t = (angle_deg - threshold_deg) / (90.0 - threshold_deg).max(1.0);
        Some(lerp([238.0, 108.0, 52.0], [232.0, 48.0, 56.0], t))
    }
}

#[allow(clippy::too_many_arguments)]
pub fn draw_meshes_3d(
    ctx: &egui::Context,
    painter: &egui::Painter,
    rect: Rect,
    bed: BedShape,
    limits: Option<&Machine>,
    parts: &[PackedPart],
    paint: &[&[Option<PaintKind>]],
    selected: Option<usize>,
    face_overlay: Option<FaceOverlay>,
    overhang_threshold_deg: Option<f32>,
    yaw: f32,
    pitch: f32,
    zoom: f32,
    pan: egui::Vec2,
) -> Vec<usize> {
    let painter = painter.with_clip_rect(rect);
    painter.rect_filled(rect, 6.0, CANVAS_FILL);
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
    draw_bed_plate_3d(&painter, &|v| project(v).0, bed, bed_min, bed_dims);
    // Parts with a vertex past a machine limit. The check looks at vertices only, which
    // is enough to point at the part that the slice audit rejects.
    let outside: Vec<usize> = match limits {
        Some(machine) => parts
            .iter()
            .enumerate()
            .filter(|(_, part)| {
                part.mesh
                    .triangles
                    .iter()
                    .any(|triangle| triangle.iter().any(|v| outside_point(machine, v)))
            })
            .map(|(index, _)| index)
            .collect(),
        None => Vec::new(),
    };
    if let Some(machine) = limits {
        let scene_top = parts
            .iter()
            .map(|part| part.mesh.bounds().1[2])
            .fold(0.0_f64, f64::max);
        draw_envelope_3d(
            &painter,
            &|v| project(v).0,
            &machine.envelope,
            !outside.is_empty(),
            (scene_top * 1.25).max(15.0),
        );
    }
    let past_limit = |triangle: &[[f64; 3]; 3]| match limits {
        Some(machine) => triangle.iter().any(|v| outside_point(machine, v)),
        None => triangle.iter().any(|&v| vertex_out_of_bed(v, bed)),
    };
    // A light neutral body reads better against the dark bed than a saturated green.
    // Selection uses a warm outline so the body shading stays neutral.
    let base = Color32::from_rgb(158, 180, 196);
    let selected_index = selected.unwrap_or(usize::MAX);
    // A painter's-order pass cannot correctly display concave or intersecting STL
    // triangles: sorting by each face's average depth lets a far face overwrite a near
    // one. Rasterize into a depth buffer so visibility is decided per pixel instead.
    let width = rect.width().ceil().clamp(1.0, 2048.0) as usize;
    let height = rect.height().ceil().clamp(1.0, 2048.0) as usize;
    let mut image = egui::ColorImage::new([width, height], Color32::TRANSPARENT);
    let mut depths = vec![f32::NEG_INFINITY; width * height];
    let mut owners = vec![usize::MAX; width * height];
    let mut normals = vec![[0.0_f32, 0.0, 1.0]; width * height];
    // One key light from the upper-left of the view. Several lights made every face
    // almost equally bright, which hid the shape.
    let (view_sy, view_cy) = yaw.sin_cos();
    let (view_sp, view_cp) = pitch.sin_cos();
    let screen_right = [view_cy, -view_sy, 0.0];
    let screen_up = [view_sy * view_cp, view_cy * view_cp, view_sp];
    let to_viewer = [-view_sy * view_sp, -view_cy * view_sp, view_cp];
    let left_light = [-screen_right[0], -screen_right[1], -screen_right[2]];
    let key_light = {
        let light = [
            -0.50 * screen_right[0] + 0.55 * screen_up[0] + 0.55 * to_viewer[0],
            -0.50 * screen_right[1] + 0.55 * screen_up[1] + 0.55 * to_viewer[1],
            -0.50 * screen_right[2] + 0.55 * screen_up[2] + 0.55 * to_viewer[2],
        ];
        let length = (light[0] * light[0] + light[1] * light[1] + light[2] * light[2]).sqrt();
        [light[0] / length, light[1] / length, light[2] / length]
    };
    let candidate_planes = face_overlay
        .filter(|overlay| overlay.hovered_triangle.is_none())
        .and_then(|overlay| parts.get(overlay.part_index))
        .map(|part| candidate_face_planes(&part.mesh.triangles));
    for (part_index, part) in parts.iter().enumerate() {
        let is_face_target = face_overlay.is_some_and(|overlay| {
            overlay.part_index == part_index && overlay.hovered_triangle.is_none()
        });
        let (part_min, part_max) = part.mesh.bounds();
        let part_height = (part_max[2] - part_min[2]).max(1e-9) as f32;
        for (triangle_index, tri) in part.mesh.triangles.iter().enumerate() {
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
            let unit_normal = if normal_length > 1e-12 {
                [
                    normal[0] / normal_length,
                    normal[1] / normal_length,
                    normal[2] / normal_length,
                ]
            } else {
                [0.0, 0.0, 1.0]
            };
            let lit = if normal_length > 1e-12 {
                let nx = unit_normal[0];
                let ny = unit_normal[1];
                let nz = unit_normal[2];
                let key = (nx * key_light[0] + ny * key_light[1] + nz * key_light[2]).max(0.0);
                let left = (nx * left_light[0] + ny * left_light[1] + nz * left_light[2]).max(0.0);
                let facing = (nx * to_viewer[0] + ny * to_viewer[1] + nz * to_viewer[2]).max(0.0);
                // A rim on the left side, strongest at the silhouette. It falls off
                // toward the centre and gives round faces a clear highlight.
                let rim = left * (1.0 - facing).max(0.0);
                let centre_z = ((tri[0][2] + tri[1][2] + tri[2][2]) / 3.0) as f32;
                let height = ((centre_z - part_min[2] as f32) / part_height).clamp(0.0, 1.0);
                (0.16 + 0.78 * key + 0.55 * rim + 0.03 * height).clamp(0.0, 1.0)
            } else {
                0.5
            };
            let is_hovered = face_overlay.is_some_and(|overlay| {
                if overlay.part_index != part_index {
                    return false;
                }
                if let Some(triangle) = overlay.hovered_triangle {
                    return triangle == triangle_index;
                }
                overlay.hovered_plane.is_some_and(|(hover_n, hover_d)| {
                    let dot = unit_normal[0] * hover_n[0]
                        + unit_normal[1] * hover_n[1]
                        + unit_normal[2] * hover_n[2];
                    if dot < 0.994 {
                        return false;
                    }
                    let dist = unit_normal[0] * tri[0][0] as f32
                        + unit_normal[1] * tri[0][1] as f32
                        + unit_normal[2] * tri[0][2] as f32;
                    (dist - hover_d).abs() <= 0.25
                })
            });
            let painted = paint
                .get(part_index)
                .and_then(|labels| labels.get(triangle_index).copied().flatten());
            let lit = lit.clamp(0.0, 1.0);
            let tri_color = if is_hovered {
                shade(Color32::from_rgb(255, 168, 56), 0.45 + 0.55 * lit)
            } else if let Some(kind) = painted {
                let colour = match kind {
                    PaintKind::Support => Color32::from_rgb(72, 208, 132),
                    PaintKind::Block => Color32::from_rgb(236, 104, 76),
                    PaintKind::SeamPrefer => Color32::from_rgb(64, 172, 255),
                    PaintKind::SeamBlock => Color32::from_rgb(190, 96, 235),
                };
                shade(colour, 0.35 + 0.65 * lit)
            } else if is_face_target {
                let is_candidate = candidate_planes
                    .as_ref()
                    .is_some_and(|planes| planes.contains(&plane_bucket(unit_normal, tri[0])));
                if is_candidate {
                    shade(Color32::from_rgb(225, 240, 255), 0.35 + 0.65 * lit)
                } else {
                    shade(base, (0.12 + 0.88 * lit) * 0.62)
                }
            } else if past_limit(tri) {
                shade(Color32::from_rgb(232, 68, 68), 0.25 + 0.75 * lit)
            } else if let Some([r, g, b, _]) =
                overhang_threshold_deg.and_then(|t| overhang_heatmap_color(unit_normal, tri, t))
            {
                shade(Color32::from_rgb(r, g, b), 0.25 + 0.75 * lit)
            } else {
                shade(base, 0.12 + 0.88 * lit)
            };
            rasterize_triangle(
                &mut image,
                &mut depths,
                &mut owners,
                &mut normals,
                part_index,
                unit_normal,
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
                tri_color,
                extent,
            );
        }
    }
    // Add a light silhouette. The body colour alone gives smooth shapes too little
    // boundary on a dark bed, so mark covered pixels that touch an empty pixel. The
    // selected part gets a wider warm border.
    let edge = Color32::from_rgb(208, 226, 239);
    let selected_edge = Color32::from_rgb(255, 174, 76);
    let crease = Color32::from_rgb(30, 41, 51);
    for y in 1..height.saturating_sub(1) {
        for x in 1..width.saturating_sub(1) {
            let index = y * width + x;
            if !depths[index].is_finite() {
                continue;
            }
            let selected_here = owners[index] == selected_index;
            let reach = if selected_here { 2 } else { 1 };
            let mut on_edge = false;
            for distance in 1..=reach {
                if (x >= distance && !depths[index - distance].is_finite())
                    || (x + distance < width && !depths[index + distance].is_finite())
                    || (y >= distance && !depths[index - distance * width].is_finite())
                    || (y + distance < height && !depths[index + distance * width].is_finite())
                {
                    on_edge = true;
                    break;
                }
            }
            if on_edge {
                image.pixels[index] = if selected_here { selected_edge } else { edge };
            } else {
                // A large change of normal marks a real crease. Smooth cylinder sides
                // keep their shading, while a box edge or a top rim gets a line.
                let normal = normals[index];
                let creases = [index - 1, index + 1, index - width, index + width]
                    .into_iter()
                    .any(|neighbour| {
                        depths[neighbour].is_finite()
                            && (normal[0] * normals[neighbour][0]
                                + normal[1] * normals[neighbour][1]
                                + normal[2] * normals[neighbour][2])
                                .abs()
                                < 0.72
                    });
                if creases {
                    image.pixels[index] = crease;
                }
            }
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
    outside
}

/// Draw the dark canvas background and 3D bed grid used behind the GPU toolpath pass.
pub fn draw_toolpath_bed_backdrop(
    painter: &egui::Painter,
    rect: Rect,
    bed: BedShape,
    yaw: f32,
    pitch: f32,
    zoom: f32,
    pan: egui::Vec2,
) {
    let painter = painter.with_clip_rect(rect);
    painter.rect_filled(rect, 6.0, CANVAS_FILL);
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
    let project = |v: [f64; 3]| -> Pos2 {
        project_mesh_point(v, center, yaw, pitch, scale, rect.center(), pan).0
    };
    draw_bed_plate_3d(&painter, &project, bed, bed_min, bed_dims);
}

/// Draw the highlighted active move and nozzle marker over the 3D GPU pass.
#[allow(clippy::too_many_arguments)]
pub fn draw_toolpath_active_move_3d(
    painter: &egui::Painter,
    rect: Rect,
    bed: BedShape,
    preview: &ToolpathPreview,
    layer: usize,
    yaw: f32,
    pitch: f32,
    zoom: f32,
    pan: egui::Vec2,
    active_move: Option<usize>,
) {
    let Some(index) = active_move else {
        return;
    };
    let Some(path_layer) = preview.layers.get(layer) else {
        return;
    };
    let Some(segment) = path_layer.segments.get(index) else {
        return;
    };
    let painter = painter.with_clip_rect(rect);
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
    let project = |v: [f64; 3]| -> Pos2 {
        project_mesh_point(v, center, yaw, pitch, scale, rect.center(), pan).0
    };
    paint_active_move(
        &painter,
        project([segment.a[0], segment.a[1], path_layer.z]),
        project([segment.b[0], segment.b[1], path_layer.z]),
        segment.extruding,
    );
}

/// Draw seam markers for the selected layer over the 3D toolpath view.
#[allow(clippy::too_many_arguments)]
pub fn draw_toolpath_seam_markers_3d(
    painter: &egui::Painter,
    rect: Rect,
    bed: BedShape,
    preview: &ToolpathPreview,
    layer: usize,
    yaw: f32,
    pitch: f32,
    zoom: f32,
    pan: egui::Vec2,
) {
    let Some(path_layer) = preview.layers.get(layer) else {
        return;
    };
    if path_layer.seam_markers.is_empty() {
        return;
    }
    let painter = painter.with_clip_rect(rect);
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
    let project = |v: [f64; 3]| -> Pos2 {
        project_mesh_point(v, center, yaw, pitch, scale, rect.center(), pan).0
    };
    for seam in &path_layer.seam_markers {
        let pos = project([seam[0], seam[1], path_layer.z]);
        painter.circle_filled(pos, 3.0, SEAM_MARKER_COLOR);
        painter.circle_stroke(
            pos,
            3.0_f32,
            Stroke::new(1.0_f32, Color32::from_rgb(30, 35, 45)),
        );
    }
}

/// Draw non-extruding travel and Z-hop lines for the active top layer over the GPU pass.
#[allow(clippy::too_many_arguments)]
pub fn draw_toolpath_active_travels(
    painter: &egui::Painter,
    rect: Rect,
    bed: BedShape,
    preview: &ToolpathPreview,
    layer: usize,
    yaw: f32,
    pitch: f32,
    zoom: f32,
    pan: egui::Vec2,
    color_mode: PreviewColor,
) {
    let Some(path_layer) = preview
        .layers
        .get(layer.min(preview.layers.len().saturating_sub(1)))
    else {
        return;
    };
    let painter = painter.with_clip_rect(rect);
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
    let project = |v: [f64; 3]| -> Pos2 {
        project_mesh_point(v, center, yaw, pitch, scale, rect.center(), pan).0
    };
    let ceiling = preview.flow_limit_mm3_s as f32;
    for segment in &path_layer.segments {
        if segment.extruding {
            continue;
        }
        let (color, stroke_width) = segment.colour(color_mode, ceiling);
        painter.line_segment(
            [
                project([segment.a[0], segment.a[1], path_layer.z]),
                project([segment.b[0], segment.b[1], path_layer.z]),
            ],
            Stroke::new(stroke_width, color),
        );
    }
}

/// A depth-buffered 3D view of the sliced toolpath from layer 0 up to `layer`.
/// Every layer up to `layer` is drawn in full with its role/flow/cooling colour so
/// individual layer lines and tree supports read clearly as a solid print.
#[allow(clippy::too_many_arguments)]
pub fn draw_toolpath_3d(
    ctx: &egui::Context,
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
    let painter = painter.with_clip_rect(rect);
    painter.rect_filled(rect, 6.0, CANVAS_FILL);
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

    draw_bed_plate_3d(&painter, &|v| project(v).0, bed, bed_min, bed_dims);

    if preview.layers.is_empty() {
        return;
    }
    let current = layer.min(preview.layers.len() - 1);
    let width = rect.width().ceil().clamp(1.0, 2048.0) as usize;
    let height = rect.height().ceil().clamp(1.0, 2048.0) as usize;
    let mut image = egui::ColorImage::new([width, height], Color32::TRANSPARENT);
    let mut depths = vec![f32::NEG_INFINITY; width * height];
    let ceiling = preview.flow_limit_mm3_s as f32;
    let radius_px = if scale < 1.2 {
        0
    } else {
        (0.20 * scale).round().clamp(1.0, 3.0) as i32
    };
    let max_index = current.max(1) as f32;

    for (index, path_layer) in preview.layers.iter().take(current + 1).enumerate() {
        let is_current = index == current;
        // Subtle vertical gradient + alternating layer shade makes stacked 0.2mm beads
        // readable as distinct layers, with the active top layer slightly brighter.
        let height_shade = 0.80 + 0.18 * (index as f32 / max_index);
        let stripe = if index % 2 == 0 { 1.0 } else { 0.93 };
        let layer_shade = if is_current {
            1.12
        } else {
            height_shade * stripe
        };
        for segment in &path_layer.segments {
            if !segment.extruding {
                continue;
            }
            let (base_color, _) = segment.colour(color_mode, ceiling);
            let core_color = scale_color(base_color, layer_shade);
            let edge_color = scale_color(base_color, layer_shade * 0.68);
            let (pa, da) = project([segment.a[0], segment.a[1], path_layer.z]);
            let (pb, db) = project([segment.b[0], segment.b[1], path_layer.z]);
            rasterize_bead_segment(
                &mut image,
                &mut depths,
                (pa.x - rect.min.x, pa.y - rect.min.y, da),
                (pb.x - rect.min.x, pb.y - rect.min.y, db),
                radius_px,
                core_color,
                edge_color,
            );
        }
    }

    let texture = ctx.load_texture(
        "slicebear-toolpath-preview",
        image,
        egui::TextureOptions::LINEAR,
    );
    painter.image(
        texture.id(),
        rect,
        Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
        Color32::WHITE,
    );

    if show_travel {
        if let Some(path_layer) = preview.layers.get(current) {
            for segment in &path_layer.segments {
                if segment.extruding {
                    continue;
                }
                let (color, stroke_width) = segment.colour(color_mode, ceiling);
                painter.line_segment(
                    [
                        project([segment.a[0], segment.a[1], path_layer.z]).0,
                        project([segment.b[0], segment.b[1], path_layer.z]).0,
                    ],
                    Stroke::new(stroke_width, color),
                );
            }
        }
    }
    if let Some(segment) = active_move.and_then(|index| preview.layers[current].segments.get(index))
    {
        paint_active_move(
            &painter,
            project([segment.a[0], segment.a[1], preview.layers[current].z]).0,
            project([segment.b[0], segment.b[1], preview.layers[current].z]).0,
            segment.extruding,
        );
    }
}

fn scale_color(color: Color32, factor: f32) -> Color32 {
    let factor = factor.clamp(0.0, 1.4);
    Color32::from_rgba_unmultiplied(
        (color.r() as f32 * factor).min(255.0) as u8,
        (color.g() as f32 * factor).min(255.0) as u8,
        (color.b() as f32 * factor).min(255.0) as u8,
        color.a(),
    )
}

#[allow(clippy::too_many_arguments)]
fn rasterize_bead_segment(
    image: &mut egui::ColorImage,
    depth_buffer: &mut [f32],
    a: (f32, f32, f32),
    b: (f32, f32, f32),
    radius_px: i32,
    core_color: Color32,
    edge_color: Color32,
) {
    if !a.0.is_finite()
        || !a.1.is_finite()
        || !a.2.is_finite()
        || !b.0.is_finite()
        || !b.1.is_finite()
        || !b.2.is_finite()
    {
        return;
    }
    let width = image.size[0] as i32;
    let height = image.size[1] as i32;
    let margin = radius_px as f32 + 1.0;
    if (a.0 < -margin && b.0 < -margin)
        || (a.0 > width as f32 + margin && b.0 > width as f32 + margin)
        || (a.1 < -margin && b.1 < -margin)
        || (a.1 > height as f32 + margin && b.1 > height as f32 + margin)
    {
        return;
    }
    let dx = b.0 - a.0;
    let dy = b.1 - a.1;
    let dz = b.2 - a.2;
    let steps = dx.abs().max(dy.abs()).ceil().max(1.0) as i32;
    let inv_steps = 1.0 / steps as f32;
    let r2 = radius_px * radius_px;
    for step in 0..=steps {
        let t = step as f32 * inv_steps;
        let cx = (a.0 + dx * t).round() as i32;
        let cy = (a.1 + dy * t).round() as i32;
        let depth = a.2 + dz * t;
        if radius_px <= 0 {
            if cx >= 0 && cx < width && cy >= 0 && cy < height {
                let idx = (cy * width + cx) as usize;
                if depth > depth_buffer[idx] {
                    depth_buffer[idx] = depth;
                    image.pixels[idx] = core_color;
                }
            }
            continue;
        }
        for oy in -radius_px..=radius_px {
            let py = cy + oy;
            if py < 0 || py >= height {
                continue;
            }
            let row = py * width;
            for ox in -radius_px..=radius_px {
                let px = cx + ox;
                if px < 0 || px >= width {
                    continue;
                }
                let dist2 = ox * ox + oy * oy;
                if dist2 > r2 + 1 {
                    continue;
                }
                let is_core = dist2 == 0;
                let sample_depth = if is_core { depth } else { depth - 0.16 };
                let idx = (row + px) as usize;
                if sample_depth > depth_buffer[idx] {
                    depth_buffer[idx] = sample_depth;
                    image.pixels[idx] = if is_core { core_color } else { edge_color };
                }
            }
        }
    }
}

pub(crate) fn project_mesh_point(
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
    // Positive Z must move up the screen. Depth grows toward the viewer, so the
    // rasterizer keeps the nearest face instead of the far side of the part.
    let py = ry * cp + z * sp;
    let depth = z * cp - ry * sp;
    (
        Pos2::new(origin.x + rx * scale + pan.x, origin.y - py * scale + pan.y),
        depth,
    )
}

#[allow(clippy::too_many_arguments)]
fn rasterize_triangle(
    image: &mut egui::ColorImage,
    depth_buffer: &mut [f32],
    owners: &mut [usize],
    normals: &mut [[f32; 3]],
    owner: usize,
    normal: [f32; 3],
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
            owners[index] = owner;
            normals[index] = normal;
            let depth_light = (0.72 + depth / (extent * 8.0).max(1.0)).clamp(0.35, 1.0);
            // Light comes from above the canvas. This vertical falloff gives smooth
            // vertical faces a readable top and bottom even when all their normals
            // point sideways.
            let height_light = 0.56 + 0.44 * (1.0 - y as f32 / height as f32);
            image.pixels[index] = base.gamma_multiply(depth_light * height_light);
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
    fn parses_seam_markers_from_comments() {
        let preview = ToolpathPreview::parse(
            ";LAYER:0\n;Z:0.2\n; SEAM: 9.775 -9.775\nG0 X0 Y0\nG1 X1 Y0 E0.1\n",
        );
        assert_eq!(preview.layers[0].seam_markers, vec![[9.775, -9.775]]);
    }

    #[test]
    fn parses_the_melt_rate_and_fan_of_a_move() {
        let gcode = "\
; flow limit: 15.000 mm3/s (machine 22.000, material 15.000)
; LAYER:0
; Z:0.2
G90
M83
M106 S127 ; CPAP 46.8 deg
G1 X0 Y0 F1800
G1 X10 Y0 E0.5 F1800
";
        let preview = ToolpathPreview::parse(gcode);
        assert!((preview.flow_limit_mm3_s - 15.0).abs() < 1e-9);
        let segment = preview.layers[0]
            .segments
            .iter()
            .find(|segment| segment.extruding)
            .expect("the extrusion move");
        // 0.5 mm of 1.75 mm stock over 10 mm at 30 mm/s.
        let expected = 0.5 / 10.0 * FILAMENT_AREA_MM2 * 30.0;
        assert!(
            (f64::from(segment.flow_mm3_s) - expected).abs() < 1e-4,
            "{}",
            segment.flow_mm3_s
        );
        assert!((segment.fan_pct - 49.8).abs() < 0.1, "{}", segment.fan_pct);
    }

    #[test]
    fn flow_colours_cool_at_low_rate_and_hot_at_the_ceiling() {
        let low = flow_colour(0.0, 15.0);
        assert!(low.b() > low.r(), "a slow move is cool");
        let ceiling = flow_colour(15.0, 15.0);
        assert!(ceiling.r() > ceiling.b(), "a move at the ceiling is hot");
        // Above the ceiling stays red instead of wrapping around.
        assert_eq!(flow_colour(40.0, 15.0), ceiling);
        let cold = cooling_colour(0.0);
        let full = cooling_colour(100.0);
        assert!(full.b() > cold.b() && full.g() > cold.g());
    }

    #[test]
    fn travels_keep_their_own_colour_in_the_overlays() {
        let travel = Segment {
            a: [0.0, 0.0],
            b: [10.0, 0.0],
            extruding: false,
            arc: false,
            hop: false,
            flow_mm3_s: 0.0,
            fan_pct: 100.0,
            support: false,
            role: FeatureRole::OuterWall,
        };
        assert_eq!(
            travel.colour(PreviewColor::Flow, 15.0),
            travel.colour(PreviewColor::Role, 15.0)
        );
        assert_eq!(
            travel.colour(PreviewColor::Cooling, 15.0),
            travel.colour(PreviewColor::Role, 15.0)
        );
    }

    #[test]
    fn move_labels_and_lengths_follow_the_segment_kind() {
        let mut segment = Segment {
            a: [0.0, 0.0],
            b: [3.0, 4.0],
            extruding: true,
            arc: false,
            hop: false,
            flow_mm3_s: 0.0,
            fan_pct: 100.0,
            support: false,
            role: FeatureRole::Bridge,
        };
        assert!((segment.length_mm() - 5.0).abs() < 1e-9);
        assert_eq!(segment.move_label(), "Bridge infill");
        segment.extruding = false;
        assert_eq!(segment.move_label(), "Travel");
        segment.hop = true;
        assert_eq!(segment.move_label(), "Z-hop");
    }

    #[test]
    fn bridge_paths_are_counted_and_named_for_the_legend() {
        let gcode = "\
; LAYER:0
; Z:0.2
G90
G0 X0 Y0
; TYPE:bridge
G1 X10 Y0 E1 F1800
; TYPE:model
G1 X20 Y0 E2
";
        let preview = ToolpathPreview::parse(gcode);
        assert!(preview.role_path_mm[FeatureRole::Bridge.index()] > 0.0);
        assert!(FeatureRole::Bridge.label().contains("Bridge"));
        assert_eq!(FeatureRole::Bridge.color(), BRIDGE_COLOR);
        assert_eq!(
            preview.layers[0].segments[0]
                .colour(PreviewColor::Role, 15.0)
                .0,
            BRIDGE_COLOR
        );
    }

    #[test]
    fn role_indexes_follow_the_role_list() {
        assert_eq!(
            ToolpathPreview::default().role_path_mm.len(),
            FeatureRole::ALL.len(),
            "the Legend table and the role list must have equal length"
        );
        for (position, role) in FeatureRole::ALL.into_iter().enumerate() {
            assert_eq!(role.index(), position, "{role:?} index drifted");
        }
    }

    #[test]
    fn the_legend_reads_every_bucket_without_an_ironing_move() {
        // The app panicked on a slice with no ironing moves: the Legend still reads the
        // bucket of every role in `ALL`, including the tenth (Ironing) one.
        let preview = ToolpathPreview::parse("; LAYER:0\n; Z:0.2\nG0 X0 Y0\nG1 X10 Y0 E1 F1800\n");
        for role in FeatureRole::ALL {
            let len = preview.role_path_mm[role.index()];
            assert!(len.is_finite(), "{role:?} has no legend bucket");
        }
    }

    #[test]
    fn ironing_paths_are_counted_in_their_own_bucket() {
        let gcode = "\
; LAYER:0
; Z:0.2
G90
G0 X0 Y0
G1 X10 Y0 E1 F1800
; TYPE:ironing
G1 X20 Y0 E1.2
";
        let preview = ToolpathPreview::parse(gcode);
        assert!(preview.role_path_mm[FeatureRole::Ironing.index()] > 0.0);
    }

    #[test]
    fn support_paths_get_their_own_colour() {
        let gcode = "\
; LAYER:0
; Z:0.2
G90
G0 X0 Y0
G1 X1 Y0 E1 F1800
; TYPE:support
G1 X10 Y0 E2
; TYPE:model
G1 X20 Y0 E3
";
        let preview = ToolpathPreview::parse(gcode);
        let segments = &preview.layers[0].segments;
        assert_eq!(segments.len(), 3);
        assert!(!segments[0].support, "the first path is the part");
        assert!(
            segments[1].support,
            "the path under TYPE:support is support"
        );
        assert!(!segments[2].support, "TYPE:model ends the support block");
        assert_eq!(
            segments[1].colour(PreviewColor::Role, 15.0).0,
            SUPPORT_COLOR
        );
        assert_ne!(
            segments[1].colour(PreviewColor::Role, 15.0).0,
            segments[2].colour(PreviewColor::Role, 15.0).0
        );
    }

    #[test]
    fn marks_z_changing_travel_as_a_hop() {
        let preview = ToolpathPreview::parse("G0 X10 Y10 Z0.2\nG0 X20 Y10 Z0.5 F6000\n");
        let segments = &preview.layers[0].segments;
        assert_eq!(segments.len(), 1);
        assert!(segments[0].hop);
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
    fn delta_grid_lines_are_clipped_to_the_plate() {
        let radius = 125.0;
        let centre = circle_chord_half(radius, 0.0).expect("the centre line crosses the plate");
        assert!((centre - radius).abs() < 1e-9);
        let offset = 60.0;
        let half = circle_chord_half(radius, offset).expect("an inner line crosses the plate");
        let reach = offset * offset + half * half;
        assert!(
            (reach - radius * radius).abs() < 1e-6,
            "the chord must end on the plate edge"
        );
        assert!(circle_chord_half(radius, radius + 5.0).is_none());
    }

    #[test]
    fn the_grid_is_major_every_five_centimetres() {
        assert_eq!(bed_grid_stroke(0.0).width, 0.9);
        assert_eq!(bed_grid_stroke(10.0).width, 0.5);
        assert_eq!(bed_grid_stroke(50.0).width, 0.9);
        assert_eq!(bed_grid_stroke(-50.0).width, 0.9);
        assert_eq!(bed_grid_stroke(70.0).width, 0.5);
    }

    #[test]
    fn the_drawn_limits_match_the_machine_guard() {
        let configs = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../configs");
        let profile = slicebear_core::config::load_machine(&configs.join("bearpole.toml"))
            .expect("the bearpole example profile");
        let machine = Machine::new(profile).expect("a valid machine");
        let envelope = &machine.envelope;

        // The red-face test goes through the guard itself.
        assert!(!outside_point(&machine, &[0.0, 0.0, 0.2]));
        assert!(!outside_point(&machine, &[129.0, 0.0, 0.2]));
        assert!(
            outside_point(&machine, &[130.5, 0.0, 0.2]),
            "past the bed radius"
        );
        assert!(
            outside_point(&machine, &[60.0, 0.0, 320.0]),
            "past the cone"
        );
        assert!(
            outside_point(&machine, &[0.0, 0.0, 337.5]),
            "past the ceiling"
        );

        // The drawn radius is the guard's own value at every height, not a copy of the
        // cone formula that a later edit could drift away from.
        let Envelope::Delta(delta) = envelope else {
            panic!("the bearpole example is a delta");
        };
        for z in [0.0, 150.0, 298.0, 310.0, 320.0, 330.0, 336.9] {
            assert!(
                (limit_radius_at(envelope, z) - delta.allowed_radius(z)).abs() < 1e-12,
                "the drawn radius must follow the guard at z {z}"
            );
        }
        assert!((envelope_max_z(envelope) - delta.max_z_mm).abs() < 1e-12);
    }

    #[test]
    fn depth_grows_toward_the_camera() {
        let depth = |point| {
            project_mesh_point(
                point,
                [0.0, 0.0],
                0.0,
                0.75,
                1.0,
                Pos2::ZERO,
                egui::Vec2::ZERO,
            )
            .1
        };
        assert!(
            depth([0.0, 0.0, 10.0]) > depth([0.0, 0.0, 0.0]),
            "a point above the bed is nearer the camera"
        );
        assert!(
            depth([0.0, 0.0, 0.0]) > depth([0.0, 50.0, 0.0]),
            "the far side of the bed is behind the camera-facing side"
        );
    }

    #[test]
    fn preview_marks_arcs_and_lifted_travels() {
        let gcode = "\
; LAYER:0
; Z:0.2
G90
G1 X0 Y0 E1 F1800
G1 X10 Y0 E2
G3 X10 Y10 I0 J5 E3
G1 E1.2 F2100
G1 Z0.5
G0 X40 Y40
G1 Z0.2
G1 X50 Y40 E4
";
        let preview = ToolpathPreview::parse(gcode);
        let segments = &preview.layers[0].segments;
        let arcs = segments.iter().filter(|segment| segment.arc).count();
        assert!(arcs > 1, "the G3 move must be drawn as arc samples");
        assert!(
            segments.iter().filter(|s| s.arc).all(|s| s.extruding),
            "an arc move here extrudes"
        );
        let hop = segments
            .iter()
            .find(|segment| segment.hop)
            .expect("the travel above the plane must be a hop");
        assert!(!hop.extruding);
        assert!((hop.a[0] - 10.0).abs() < 1e-9 && (hop.b[0] - 40.0).abs() < 1e-9);
        assert!(
            !segments
                .iter()
                .any(|segment| segment.extruding && segment.hop),
            "an extrusion is never a hop"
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
    fn candidate_face_planes_finds_all_six_cube_faces() {
        let cube = [
            // Bottom (z = 0)
            [[0.0, 0.0, 0.0], [0.0, 10.0, 0.0], [10.0, 10.0, 0.0]],
            [[0.0, 0.0, 0.0], [10.0, 10.0, 0.0], [10.0, 0.0, 0.0]],
            // Top (z = 10)
            [[0.0, 0.0, 10.0], [10.0, 10.0, 10.0], [0.0, 10.0, 10.0]],
            [[0.0, 0.0, 10.0], [10.0, 0.0, 10.0], [10.0, 10.0, 10.0]],
            // Front (y = 0)
            [[0.0, 0.0, 0.0], [10.0, 0.0, 0.0], [10.0, 0.0, 10.0]],
            [[0.0, 0.0, 0.0], [10.0, 0.0, 10.0], [0.0, 0.0, 10.0]],
            // Back (y = 10)
            [[0.0, 10.0, 0.0], [10.0, 10.0, 10.0], [10.0, 10.0, 0.0]],
            [[0.0, 10.0, 0.0], [0.0, 10.0, 10.0], [10.0, 10.0, 10.0]],
            // Left (x = 0)
            [[0.0, 0.0, 0.0], [0.0, 0.0, 10.0], [0.0, 10.0, 10.0]],
            [[0.0, 0.0, 0.0], [0.0, 10.0, 10.0], [0.0, 10.0, 0.0]],
            // Right (x = 10)
            [[10.0, 0.0, 0.0], [10.0, 10.0, 10.0], [10.0, 0.0, 10.0]],
            [[10.0, 0.0, 0.0], [10.0, 10.0, 0.0], [10.0, 10.0, 10.0]],
        ];
        let planes = candidate_face_planes(&cube);
        assert_eq!(planes.len(), 6);
    }

    #[test]
    fn mesh_depth_buffer_keeps_nearer_faces_when_far_faces_are_drawn_later() {
        let mut image = egui::ColorImage::new([4, 4], Color32::TRANSPARENT);
        let mut depths = vec![f32::NEG_INFINITY; 16];
        let mut owners = vec![usize::MAX; 16];
        let mut normals = vec![[0.0_f32, 0.0, 1.0]; 16];
        let triangle = [(0.0, 0.0, 1.0), (4.0, 0.0, 1.0), (0.0, 4.0, 1.0)];
        rasterize_triangle(
            &mut image,
            &mut depths,
            &mut owners,
            &mut normals,
            0,
            [0.0, 0.0, 1.0],
            triangle,
            Color32::RED,
            100.0,
        );
        rasterize_triangle(
            &mut image,
            &mut depths,
            &mut owners,
            &mut normals,
            0,
            [0.0, 0.0, 1.0],
            triangle.map(|(x, y, _)| (x, y, 2.0)),
            Color32::GREEN,
            100.0,
        );
        rasterize_triangle(
            &mut image,
            &mut depths,
            &mut owners,
            &mut normals,
            0,
            [0.0, 0.0, 1.0],
            triangle,
            Color32::RED,
            100.0,
        );

        let index = image.size[0] + 1;
        assert_eq!(depths[index], 2.0);
        assert!(image.pixels[index].g() > image.pixels[index].r());
    }

    #[test]
    fn view_compass_rect_stays_inside_viewport_with_margin() {
        let viewport = Rect::from_min_size(Pos2::new(100.0, 50.0), egui::vec2(800.0, 600.0));
        let compass = view_compass_rect(viewport).expect("large viewport has compass rect");
        assert!(viewport.contains_rect(compass));
        assert!(compass.left() >= viewport.left());
        assert!(compass.right() <= viewport.right() - 10.0);
        assert!(compass.top() >= viewport.top() + 10.0);
        assert!(compass.bottom() <= viewport.bottom());

        let tiny = Rect::from_min_size(Pos2::ZERO, egui::vec2(150.0, 120.0));
        assert!(view_compass_rect(tiny).is_none());
    }

    #[test]
    fn compass_snap_view_matches_presets_and_flips_when_aligned() {
        // +Z snaps to Top (0.0, 0.02), and clicking again flips to Bottom.
        let top = compass_snap_view(0.65, 0.75, 4);
        assert!((top.0 - 0.0).abs() < 1e-5);
        assert!((top.1 - 0.02).abs() < 1e-5);
        let flipped_bottom = compass_snap_view(top.0, top.1, 4);
        assert!((flipped_bottom.1 - (std::f32::consts::PI - 0.02)).abs() < 1e-5);

        // -Y snaps to Front (0.0, 1.54), and clicking again flips to Back (PI, 1.54).
        let front = compass_snap_view(0.65, 0.75, 3);
        assert!((front.0 - 0.0).abs() < 1e-5);
        assert!((front.1 - 1.54).abs() < 1e-5);
        let flipped_back = compass_snap_view(front.0, front.1, 3);
        assert!((flipped_back.0 - std::f32::consts::PI).abs() < 1e-5);
        assert!((flipped_back.1 - 1.54).abs() < 1e-5);

        // +X snaps to Right (-PI/2, 1.54).
        let right = compass_snap_view(0.65, 0.75, 0);
        assert!((right.0 + std::f32::consts::FRAC_PI_2).abs() < 1e-5);
        assert!((right.1 - 1.54).abs() < 1e-5);
    }

    #[test]
    fn overhang_heatmap_colors_steep_faces_and_ignores_bed_and_vertical() {
        let raised = [[0.0, 0.0, 5.0], [10.0, 0.0, 5.0], [0.0, 10.0, 5.0]];
        let on_bed = [[0.0, 0.0, 0.0], [10.0, 0.0, 0.0], [0.0, 10.0, 0.0]];

        // Bed-contact faces are ignored even when facing straight down.
        assert!(overhang_heatmap_color([0.0, 0.0, -1.0], &on_bed, 45.0).is_none());
        // Vertical walls and upward slopes return None.
        assert!(overhang_heatmap_color([1.0, 0.0, 0.0], &raised, 45.0).is_none());
        assert!(overhang_heatmap_color([0.0, 0.0, 1.0], &raised, 45.0).is_none());

        // Approaching threshold (~38 deg) produces warm amber (high green channel).
        let nz_38 = -(38.0_f32.to_radians().sin());
        let amber =
            overhang_heatmap_color([0.0, (1.0 - nz_38 * nz_38).sqrt(), nz_38], &raised, 45.0)
                .expect("38 deg approaches 45 deg threshold");
        assert!(amber[0] > 200 && amber[1] > 140 && amber[2] < 90);

        // Critical horizontal ceiling (90 deg) produces crimson (high red, low green/blue).
        let crimson =
            overhang_heatmap_color([0.0, 0.0, -1.0], &raised, 45.0).expect("90 deg overhang");
        assert!(crimson[0] > 200 && crimson[1] < 80 && crimson[2] < 80);
    }
}
