//! Toolpath planning: perimeters, solid skin and infill for every layer.

use std::collections::BTreeMap;

use crate::geom::{
    self, area, difference, inset, intersection, outset, union, PlateBoundary, Point, Shapes,
};
use crate::infill::{self, chain_scanline_rows, chain_segments};
use crate::paint::{PaintKind, PaintedFace};
use crate::roof::roof_paths;
use crate::slicer::RawLayer;
use crate::support::SupportRegions;

/// Width of the support anchor brim on the first layer, in millimetres.
pub const SUPPORT_BRIM_MM: f64 = 5.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    OuterPerimeter,
    InnerPerimeter,
    SolidInfill,
    SparseInfill,
    Support,
    SupportInterface,
    /// Low-flow smoothing pass over an exposed top skin.
    Ironing,
    /// First-layer priming loop around the part to stabilize nozzle pressure.
    Skirt,
    /// First-layer brim loops that hold the part down and widen the contact patch.
    Brim,
}

impl Role {
    pub fn label(&self) -> &'static str {
        match self {
            Role::OuterPerimeter => "outer-perimeter",
            Role::InnerPerimeter => "inner-perimeter",
            Role::SolidInfill => "solid-infill",
            Role::SparseInfill => "sparse-infill",
            Role::Support => "support",
            Role::SupportInterface => "support-interface",
            Role::Ironing => "ironing",
            Role::Skirt => "skirt",
            Role::Brim => "brim",
        }
    }
}

// The pattern is part of the configuration surface, so it lives with the config types.
pub use crate::config::InfillPattern;

#[derive(Debug, Clone)]
pub struct PlanSettings {
    pub layer_height_mm: f64,
    pub first_layer_height_mm: f64,
    pub width_mm: f64,
    pub first_layer_width_mm: f64,
    pub outer_wall_width_mm: Option<f64>,
    pub inner_wall_width_mm: Option<f64>,
    pub infill_width_mm: Option<f64>,
    pub top_surface_width_mm: Option<f64>,
    pub perimeters: u32,
    pub infill_density: f64,
    pub infill_pattern: InfillPattern,
    /// When true (Draft preset), Auto infill uses Lightning for large bulk cores.
    pub draft_auto_infill: bool,
    pub top_solid_layers: u32,
    pub bottom_solid_layers: u32,
    pub infill_overlap_pct: f64,
    pub wall_ordering: WallOrdering,
    pub arachne: bool,
    pub nozzle_diameter_mm: f64,
    pub min_feature_size_ratio: f64,
    pub max_line_width_ratio: f64,
    pub reverse_on_odd_overhangs: bool,
    /// First-layer XY inward inset in millimetres. Zero disables compensation.
    pub elephant_foot_compensation_mm: f64,
    /// XY hole compensation in millimetres. Positive enlarges holes.
    pub xy_hole_compensation_mm: f64,
    /// XY contour compensation in millimetres. Positive enlarges outer contours.
    pub xy_contour_compensation_mm: f64,
    /// Add an extra backing inner perimeter on layers with overhangs.
    pub extra_perimeters_on_overhangs: bool,
    /// Run a low-flow ironing pass over exposed top skins.
    pub ironing: bool,
    /// Distance between ironing lines in millimetres.
    pub ironing_spacing_mm: f64,
    /// Extrusion percentage for the ironing pass.
    pub ironing_flow_pct: f64,
    /// Outer-wall fuzzy skin amplitude in millimetres. Zero disables it.
    pub fuzzy_skin_thickness_mm: f64,
    /// Distance between fuzzy-skin points in millimetres.
    pub fuzzy_skin_point_dist_mm: f64,
    /// Seed for deterministic fuzzy-skin modulation.
    pub fuzzy_skin_seed: u32,
    /// Halving steps for sparse infill density away from the top and bottom skins.
    pub gradual_infill_steps: u32,
    /// Height of each gradual-infill step in millimetres.
    pub gradual_infill_step_height_mm: f64,
    /// Extrusion multiplier for bridge paths.
    pub bridge_flow_ratio: f64,
    pub scarf_seams: bool,
    pub seam_position: SeamPosition,
    pub scarf_length_mm: f64,
    pub scarf_steps: u32,
    pub scarf_z_ramp_start_ratio: f64,
    pub support_interface_spacing_mm: f64,
    /// Brim width in millimetres. Zero disables the brim.
    pub auto_brim_mm: f64,
    /// Full contour brim or sharp-corner mouse-ear tabs.
    pub brim_type: BrimType,
    /// Radius of each mouse-ear tab (mm).
    pub mouse_ear_radius_mm: f64,
    /// Single-wall full-height draft shield skirt.
    pub draft_shield: bool,
    /// Linear XY cooling shrinkage compensation percentage (0..=5%).
    pub shrinkage_xy_pct: f64,
    /// Number of priming skirt loops printed on Layer 0 when brim is disabled.
    pub skirt_loops: u32,
    /// Distance between the part outline and the first skirt loop (mm).
    pub skirt_distance_mm: f64,
    /// Added to the first layer's Z. Negative values squish the first layer into the
    /// bed; positive values open the gap.
    pub first_layer_z_offset_mm: f64,
    /// Route travels around the part instead of straight across printed walls.
    pub avoid_crossing_perimeters: bool,
    /// Printable area, used to clip the brim.
    pub plate: Option<PlateBoundary>,
    /// Parts on the plate, used to tag each path with its object. Empty when the plate
    /// holds one part or the caller does not want object tagging.
    pub objects: Vec<crate::objects::PlateObject>,
    /// Per-Z-band layer height, perimeter and infill overrides.
    pub z_range_modifiers: Vec<crate::ZRangeModifier>,
    /// Per-part perimeter and infill overrides.
    pub object_overrides: Vec<crate::ObjectOverride>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WallOrdering {
    InnerOuter,
    OuterInner,
    InnerOuterInner,
}

impl WallOrdering {
    pub fn label(&self) -> &'static str {
        match self {
            WallOrdering::InnerOuter => "inner-outer",
            WallOrdering::OuterInner => "outer-inner",
            WallOrdering::InnerOuterInner => "inner-outer-inner",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum BrimType {
    #[default]
    Full,
    MouseEars,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SeamPosition {
    Nearest,
    Aligned,
    Rear,
}

impl SeamPosition {
    pub fn label(&self) -> &'static str {
        match self {
            SeamPosition::Nearest => "nearest",
            SeamPosition::Aligned => "aligned",
            SeamPosition::Rear => "rear",
        }
    }
}

#[derive(Debug, Clone)]
pub struct PlannedPath {
    pub role: Role,
    pub points: Vec<Point>,
    pub closed: bool,
    pub width_mm: f64,
    /// True when the travel into this path leaves the part through a contour.
    pub crosses_boundary: bool,
    /// True when the path lies over material that is absent on the layer below. The fan
    /// boost uses this, per run, to raise part cooling while the overhang is printed.
    pub overhang: bool,
    /// Fraction of path vertices lying over unsupported air (0.0..=1.0).
    pub overhang_ratio: f64,
    /// True when the path spans open air between two supported ends.
    pub bridge: bool,
    pub scarf_seam: bool,
    /// Index into the plate's objects, when the plate holds more than one part.
    pub object: Option<usize>,
    /// Per-vertex overhang flags for an open path; empty when the whole path shares the
    /// summary `overhang` flag. A closed loop is one run, so it keeps the summary.
    pub point_overhang: Vec<bool>,
    /// Per-vertex line widths; empty for fixed-width paths.
    pub point_widths_mm: Vec<f64>,
    /// Optional per-vertex Z coordinates (mm) for 2.5D slope-smoothed top surfaces.
    pub point_z_mm: Vec<f64>,
}

impl PlannedPath {
    /// Apply Section 12.7 nozzle-cone 2.5D slope smoothing to this path using target Z heights.
    pub fn apply_slope_smoothing(
        &mut self,
        target_z_mm: &[f64],
        clearance: crate::solver::slope_smooth::NozzleClearance,
    ) -> crate::solver::slope_smooth::SlopeSmoothResult {
        let pts3: Vec<[f64; 3]> = self
            .points
            .iter()
            .zip(target_z_mm.iter())
            .map(|(p, &z)| [p[0], p[1], z])
            .collect();
        let res = crate::solver::slope_smooth::smooth_top_surface_path(&pts3, clearance);
        if res.is_non_planar && res.points.len() == self.points.len() {
            self.point_z_mm = res.points.iter().map(|p| p[2]).collect();
        }
        res
    }

    pub(crate) fn infill(points: Vec<Point>, role: Role, width: f64) -> Self {
        Self {
            role,
            points,
            closed: false,
            width_mm: width,
            crosses_boundary: false,
            overhang: false,
            bridge: false,
            scarf_seam: false,
            object: None,
            overhang_ratio: 0.0,
            point_overhang: Vec::new(),
            point_widths_mm: Vec::new(),
            point_z_mm: Vec::new(),
        }
    }
}

#[derive(Debug, Clone)]
pub struct PlannedLayer {
    pub index: usize,
    pub z: f64,
    /// Geometric thickness of this layer (the gap to the plane below). It is thinner
    /// than `layer_height_mm` for the model's final plane, so the E volume stays exact.
    pub thickness_mm: f64,
    pub paths: Vec<PlannedPath>,
    /// Every wall of the layer (outer contours first, then holes), used to route
    /// travels around printed material.
    pub walls: Vec<Vec<Point>>,
    /// Layer number within its object. It is the same as `index` for a normal slice and
    /// resets to zero for each object in sequential printing.
    pub print_index: usize,
    /// When set, the emitter lifts to this Z and travels to the first point before it
    /// descends to this layer. Sequential printing sets it for the first layer of each
    /// object after the first.
    pub safe_travel_z_mm: Option<f64>,
    /// Per-layer summary of patterns chosen by InfillPattern::Auto, if used.
    pub auto_infill_summary: Option<String>,
}

/// Build the ordered toolpaths for every sliced layer.
///
/// `support` holds the body and dense-interface regions per raw layer (same indexing
/// as `layers`, from [`crate::support::support_regions_per_layer`]); `None` disables
/// supports entirely. Support paths are appended after the model paths of their
/// layer so the part is built first and the tree is anchored to the bed or model
/// before it carries load.
pub fn plan(
    layers: &[RawLayer],
    settings: &PlanSettings,
    support: Option<&SupportRegions>,
) -> Vec<PlannedLayer> {
    plan_with_paint(layers, settings, support, None)
}

/// Plan toolpaths with painted seam enforcer and blocker faces. Other paint kinds
/// (support and support blockers) are handled before planning and are ignored here.
pub fn plan_with_paint(
    layers: &[RawLayer],
    settings: &PlanSettings,
    support: Option<&SupportRegions>,
    painted: Option<&[PaintedFace]>,
) -> Vec<PlannedLayer> {
    let planned = plan_core(layers, settings, support, None, painted);
    if settings.objects.is_empty() || settings.object_overrides.is_empty() {
        return planned;
    }
    apply_object_overrides(layers, settings, planned, painted)
}

fn plan_core(
    layers: &[RawLayer],
    settings: &PlanSettings,
    support: Option<&SupportRegions>,
    object_override: Option<crate::ObjectOverride>,
    painted: Option<&[PaintedFace]>,
) -> Vec<PlannedLayer> {
    let count = layers.len();
    let seam_painted: Vec<PaintedFace> = painted
        .map(|faces| {
            faces
                .iter()
                .filter(|face| matches!(face.kind, PaintKind::SeamPrefer | PaintKind::SeamBlock))
                .copied()
                .collect()
        })
        .unwrap_or_default();
    let paint_seams = !seam_painted.is_empty();
    let seam_paint_tolerance = settings.width_mm.max(settings.first_layer_width_mm) + 0.1;
    let first_emitted_index = layers.iter().enumerate().find_map(|(index, layer)| {
        let has_body = support
            .and_then(|all| all.body.get(index))
            .is_some_and(|s| !s.is_empty());
        let has_iface = support
            .and_then(|all| all.interface.get(index))
            .is_some_and(|s| !s.is_empty());
        (!layer.shapes.is_empty() || has_body || has_iface).then_some(index)
    });
    let model_z_min = layers.first().map(|layer| layer.z).unwrap_or(0.0);
    let model_z_max = layers.last().map(|layer| layer.z).unwrap_or(model_z_min);

    struct LayerDraft {
        index: usize,
        z: f64,
        is_first: bool,
        skirt_paths: Vec<PlannedPath>,
        brim_paths: Vec<PlannedPath>,
        perimeter_groups: Vec<(u32, Vec<PlannedPath>)>,
        thin_wall_paths: Vec<PlannedPath>,
        solid_infill_group: Vec<PlannedPath>,
        sparse_infill_group: Vec<PlannedPath>,
        auto_infill_summary: Option<String>,
        support_groups: Vec<Vec<PlannedPath>>,
        walls: Vec<Vec<Point>>,
        indexed_shapes: geom::IndexedShapes,
    }

    let shrinkage_layers: Vec<Shapes> = if settings.shrinkage_xy_pct > 0.0 {
        let mut min_x = f64::INFINITY;
        let mut min_y = f64::INFINITY;
        let mut max_x = f64::NEG_INFINITY;
        let mut max_y = f64::NEG_INFINITY;
        for layer in layers {
            for shape in &layer.shapes {
                for ring in shape {
                    for p in ring {
                        min_x = min_x.min(p[0]);
                        min_y = min_y.min(p[1]);
                        max_x = max_x.max(p[0]);
                        max_y = max_y.max(p[1]);
                    }
                }
            }
        }
        if min_x.is_finite() {
            let cx = (min_x + max_x) * 0.5;
            let cy = (min_y + max_y) * 0.5;
            let scale = 1.0 / (1.0 - settings.shrinkage_xy_pct.clamp(0.0, 5.0) / 100.0);
            layers
                .iter()
                .map(|layer| {
                    layer
                        .shapes
                        .iter()
                        .map(|shape| {
                            shape
                                .iter()
                                .map(|ring| {
                                    ring.iter()
                                        .map(|p| {
                                            [cx + (p[0] - cx) * scale, cy + (p[1] - cy) * scale]
                                        })
                                        .collect()
                                })
                                .collect()
                        })
                        .collect()
                })
                .collect()
        } else {
            layers.iter().map(|layer| layer.shapes.clone()).collect()
        }
    } else {
        layers.iter().map(|layer| layer.shapes.clone()).collect()
    };

    let contour_comp = settings.xy_contour_compensation_mm.clamp(-1.0, 1.0);
    let hole_comp = settings.xy_hole_compensation_mm.clamp(-1.0, 1.0);
    let xy_compensated: Vec<Shapes> = geom::par_map(&shrinkage_layers, |_, shapes| {
        geom::offset_outer_and_holes(shapes, contour_comp, hole_comp)
    });
    let compensated_layers: Vec<Shapes> = xy_compensated
        .iter()
        .enumerate()
        .map(|(index, shapes)| {
            let elephant = if first_emitted_index == Some(index) {
                settings.elephant_foot_compensation_mm.clamp(0.0, 1.0)
            } else {
                0.0
            };
            if elephant > 0.0 {
                geom::offset_outer_and_holes(shapes, -elephant, elephant)
            } else {
                shapes.clone()
            }
        })
        .collect();

    let draft_shield_loops: Vec<Vec<Point>> = if settings.draft_shield {
        let mut combined: Shapes = Vec::new();
        for shapes in &compensated_layers {
            if !shapes.is_empty() {
                if combined.is_empty() {
                    combined = shapes.clone();
                } else {
                    combined = union(&combined, shapes);
                }
            }
        }
        if combined.is_empty() {
            Vec::new()
        } else {
            let shield_dist = settings.skirt_distance_mm + settings.width_mm * 0.5;
            let mut expanded = outset(&combined, shield_dist);
            if let Some(plate) = settings.plate {
                let plate_safe = inset(&[plate.shape()], settings.width_mm * 0.5);
                if !plate_safe.is_empty() {
                    expanded = intersection(&expanded, &plate_safe);
                }
            }
            expanded
                .into_iter()
                .filter_map(|shape| {
                    let outer = shape.first()?;
                    let pts = geom::clean_contour(outer);
                    (pts.len() >= 3 && geom::signed_area(&pts).abs() >= 1e-4).then_some(pts)
                })
                .collect()
        }
    } else {
        Vec::new()
    };

    // Phase A (parallel across CPU cores, deterministic): perform all per-layer
    // polygon offsets, boolean differences, infill generation, and overhang/bridge
    // classification independently.
    let drafts: Vec<Option<LayerDraft>> = geom::par_map(layers, |index, layer| {
        let support_body = support
            .and_then(|all| all.body.get(index))
            .cloned()
            .unwrap_or_default();
        let support_interface = support
            .and_then(|all| all.interface.get(index))
            .cloned()
            .unwrap_or_default();
        if layer.shapes.is_empty() && support_body.is_empty() && support_interface.is_empty() {
            return None;
        }
        let is_first = first_emitted_index == Some(index);
        let (layer_perimeters, base_infill_density) =
            effective_layer_values(settings, layer.z, object_override);
        let layer_infill_density = gradual_infill_density(
            base_infill_density,
            layer.z,
            model_z_min,
            model_z_max,
            settings.gradual_infill_steps,
            settings.gradual_infill_step_height_mm,
        );
        let width = if is_first {
            settings.first_layer_width_mm
        } else {
            settings.width_mm
        };
        let layer_h = if is_first {
            settings.first_layer_height_mm
        } else if index > 0 {
            (layer.z - layers[index - 1].z).max(0.05)
        } else {
            settings.first_layer_height_mm
        };
        let bead_spacing = (width - layer_h * (1.0 - std::f64::consts::PI / 4.0)).max(width * 0.5);
        let outer_w = if is_first {
            width
        } else {
            settings.outer_wall_width_mm.unwrap_or(width)
        };
        let inner_w = if is_first {
            width
        } else {
            settings.inner_wall_width_mm.unwrap_or(width)
        };
        let infill_w = if is_first {
            width
        } else {
            settings.infill_width_mm.unwrap_or(width)
        };
        let bead_delta = (width - bead_spacing).max(0.0);
        let ring_width_dist = |ring: u32| -> (f64, f64) {
            if ring == 0 {
                (outer_w, outer_w * 0.5)
            } else {
                let first_step = ((outer_w + inner_w) * 0.5 - bead_delta).max(0.1);
                let inner_step = (inner_w - bead_delta).max(0.1);
                (
                    inner_w,
                    outer_w * 0.5 + first_step + (ring - 1) as f64 * inner_step,
                )
            }
        };

        let compensated = compensated_layers[index].as_slice();
        let mut skirt_paths: Vec<PlannedPath> = Vec::new();
        if settings.draft_shield && !draft_shield_loops.is_empty() {
            for points in &draft_shield_loops {
                skirt_paths.push(PlannedPath {
                    role: Role::Skirt,
                    points: points.clone(),
                    closed: true,
                    width_mm: width,
                    crosses_boundary: false,
                    overhang: false,
                    bridge: false,
                    scarf_seam: false,
                    object: None,
                    overhang_ratio: 0.0,
                    point_overhang: Vec::new(),
                    point_widths_mm: Vec::new(),
                    point_z_mm: Vec::new(),
                });
            }
        } else if is_first
            && settings.skirt_loops > 0
            && settings.auto_brim_mm <= 0.0
            && !compensated.is_empty()
        {
            let plate_safe = settings
                .plate
                .map(|plate| inset(&[plate.shape()], width * 0.5));
            for loop_idx in 0..settings.skirt_loops {
                let dist =
                    settings.skirt_distance_mm + width * 0.5 + loop_idx as f64 * bead_spacing;
                let mut expanded = outset(compensated, dist);
                if let Some(safe) = plate_safe.as_ref().filter(|s| !s.is_empty()) {
                    expanded = intersection(&expanded, safe);
                }
                for shape in expanded {
                    let Some(outer) = shape.first() else {
                        continue;
                    };
                    let points = geom::clean_contour(outer);
                    if points.len() < 3 || geom::signed_area(&points).abs() < 1e-4 {
                        continue;
                    }
                    skirt_paths.push(PlannedPath {
                        role: Role::Skirt,
                        points,
                        closed: true,
                        width_mm: width,
                        crosses_boundary: false,
                        overhang: false,
                        bridge: false,
                        scarf_seam: false,
                        object: None,
                        overhang_ratio: 0.0,
                        point_overhang: Vec::new(),
                        point_widths_mm: Vec::new(),
                        point_z_mm: Vec::new(),
                    });
                }
            }
        }

        let mut brim_paths: Vec<PlannedPath> = Vec::new();
        if is_first && settings.auto_brim_mm > 0.0 {
            if settings.brim_type == BrimType::MouseEars {
                let ear_shapes =
                    build_mouse_ear_brim(compensated, settings.mouse_ear_radius_mm, settings.plate);
                let mut offset = width * 0.5;
                let mut loops = 0;
                while loops < 24 {
                    let ring_shapes = inset(&ear_shapes, offset);
                    if ring_shapes.is_empty() {
                        break;
                    }
                    for shape in ring_shapes {
                        for contour in shape {
                            let points = geom::clean_contour(&contour);
                            if points.len() < 3 || geom::signed_area(&points).abs() < 1e-4 {
                                continue;
                            }
                            brim_paths.push(PlannedPath {
                                role: Role::Brim,
                                points,
                                closed: true,
                                width_mm: width,
                                crosses_boundary: false,
                                overhang: false,
                                bridge: false,
                                scarf_seam: false,
                                object: None,
                                overhang_ratio: 0.0,
                                point_overhang: Vec::new(),
                                point_widths_mm: Vec::new(),
                                point_z_mm: Vec::new(),
                            });
                        }
                    }
                    offset += bead_spacing;
                    loops += 1;
                }
            } else {
                let mut distance = width * 0.5;
                let mut loops = 0;
                while distance <= settings.auto_brim_mm + 1e-9 && loops < 24 {
                    let mut expanded = outset(compensated, distance);
                    if let Some(plate) = settings.plate {
                        expanded = intersection(&expanded, &[plate.shape()]);
                    }
                    for shape in expanded {
                        for contour in shape {
                            let points = geom::clean_contour(&contour);
                            if points.len() < 3 || geom::signed_area(&points).abs() < 1e-4 {
                                continue;
                            }
                            brim_paths.push(PlannedPath {
                                role: Role::Brim,
                                points,
                                closed: true,
                                width_mm: width,
                                crosses_boundary: false,
                                overhang: false,
                                bridge: false,
                                scarf_seam: false,
                                object: None,
                                overhang_ratio: 0.0,
                                point_overhang: Vec::new(),
                                point_widths_mm: Vec::new(),
                                point_z_mm: Vec::new(),
                            });
                        }
                    }
                    distance += bead_spacing;
                    loops += 1;
                }
            }
        }

        let base_shapes = compensated.to_vec();
        let mut thin_wall_paths = Vec::new();
        let perimeter_shapes = if settings.arachne {
            let mut eligible = Vec::new();
            for shape in &base_shapes {
                if let Some(paths) = narrow_wall_centerlines(
                    shape,
                    settings.nozzle_diameter_mm,
                    width,
                    settings.nozzle_diameter_mm * settings.min_feature_size_ratio,
                    settings.nozzle_diameter_mm * settings.max_line_width_ratio,
                ) {
                    thin_wall_paths.extend(paths);
                } else if let Some(paths) = narrow_ring_centerlines(
                    shape,
                    settings.nozzle_diameter_mm,
                    width,
                    settings.nozzle_diameter_mm * settings.min_feature_size_ratio,
                    settings.nozzle_diameter_mm * settings.max_line_width_ratio,
                ) {
                    for mut path in paths {
                        if settings.scarf_seams {
                            path.scarf_seam = true;
                        }
                        thin_wall_paths.push(path);
                    }
                } else {
                    eligible.push(shape.clone());
                }
            }
            eligible
        } else {
            base_shapes.clone()
        };

        let mut perimeter_groups = Vec::new();
        let mut ring_shapes: Vec<Shapes> = Vec::new();
        for ring in perimeter_order(layer_perimeters, settings.wall_ordering) {
            let (ring_w, distance) = ring_width_dist(ring);
            let mut group = Vec::new();
            let inset_shapes = inset(&perimeter_shapes, distance);
            if !inset_shapes.is_empty() {
                ring_shapes.push(inset_shapes.clone());
            }
            for shape in inset_shapes {
                for contour in shape {
                    let points = geom::clean_contour(&contour);
                    if points.len() < 3 || geom::signed_area(&points).abs() < 1e-4 {
                        continue;
                    }
                    group.push(PlannedPath {
                        role: if ring == 0 {
                            Role::OuterPerimeter
                        } else {
                            Role::InnerPerimeter
                        },
                        points,
                        closed: true,
                        width_mm: ring_w,
                        crosses_boundary: false,
                        overhang: false,
                        bridge: false,
                        scarf_seam: settings.scarf_seams && ring == 0,
                        object: None,
                        overhang_ratio: 0.0,
                        point_overhang: Vec::new(),
                        point_widths_mm: Vec::new(),
                        point_z_mm: Vec::new(),
                    });
                }
            }
            perimeter_groups.push((ring, group));
        }

        // Compute layer-minus-previous ONCE for overhang and bridge classification.
        // Use the XY-compensated contours without the first-layer elephant-foot inset,
        // so normal edges do not become false overhangs.
        let overhang = if is_first || index == 0 {
            Vec::new()
        } else {
            difference(compensated, &xy_compensated[index - 1])
        };
        if settings.extra_perimeters_on_overhangs && !overhang.is_empty() && layer_perimeters > 0 {
            let extra_ring = layer_perimeters;
            let (extra_w, distance) = ring_width_dist(extra_ring);
            let mut extra_group = Vec::new();
            let inset_shapes = inset(&perimeter_shapes, distance);
            if !inset_shapes.is_empty() {
                ring_shapes.push(inset_shapes.clone());
            }
            for shape in inset_shapes {
                for contour in shape {
                    let points = geom::clean_contour(&contour);
                    if points.len() < 3 || geom::signed_area(&points).abs() < 1e-4 {
                        continue;
                    }
                    extra_group.push(PlannedPath {
                        role: Role::InnerPerimeter,
                        points,
                        closed: true,
                        width_mm: extra_w,
                        crosses_boundary: false,
                        overhang: false,
                        bridge: false,
                        scarf_seam: false,
                        object: None,
                        overhang_ratio: 0.0,
                        point_overhang: Vec::new(),
                        point_widths_mm: Vec::new(),
                        point_z_mm: Vec::new(),
                    });
                }
            }
            if !extra_group.is_empty() {
                perimeter_groups.push((extra_ring, extra_group));
            }
        }

        let distance = if layer_perimeters > 0 {
            let (_, innermost_wall) = ring_width_dist(layer_perimeters - 1);
            let overlap = inner_w * (settings.infill_overlap_pct / 100.0);
            (innermost_wall + (bead_spacing - overlap).max(width * 0.4)).max(0.0)
        } else {
            0.0
        };
        let region = if distance > 0.0 {
            inset(&base_shapes, distance)
        } else {
            base_shapes.clone()
        };

        let mut solid_infill_group: Vec<PlannedPath>;
        let sparse_infill_group: Vec<PlannedPath>;
        let mut auto_infill_summary: Option<String> = None;
        let mut ironing_group: Vec<PlannedPath> = Vec::new();
        let mut solid_region_for_gap: Shapes = Vec::new();
        let base_angle = std::f64::consts::FRAC_PI_4
            + if index % 2 == 0 {
                0.0
            } else {
                std::f64::consts::FRAC_PI_2
            };
        if area(&region) > 0.01 {
            let (solid_region, sparse_region) =
                split_skin_and_sparse(layers, index, settings, width, &region);
            solid_region_for_gap = solid_region.clone();
            solid_infill_group = if area(&solid_region) > 0.01 {
                if let Some(top_w) = (!is_first)
                    .then_some(settings.top_surface_width_mm)
                    .flatten()
                {
                    let exposed_top = match layers.get(index + 1) {
                        Some(next) => difference(&solid_region, &next.shapes),
                        None => solid_region.clone(),
                    };
                    let other_solid = if area(&exposed_top) > 0.01 {
                        difference(&solid_region, &exposed_top)
                    } else {
                        solid_region.clone()
                    };
                    let mut group = Vec::new();
                    if area(&other_solid) > 0.01 {
                        let spacing = bead_spacing;
                        let rows = infill::scanline_rows(
                            &other_solid,
                            base_angle,
                            spacing,
                            width * 0.2,
                            0.0,
                        );
                        group.extend(
                            chain_scanline_rows(rows, &other_solid, width, spacing)
                                .into_iter()
                                .map(|points| infill_path(points, Role::SolidInfill, width)),
                        );
                    }
                    if area(&exposed_top) > 0.01 {
                        let top_spacing = (top_w - bead_delta).max(top_w * 0.5);
                        let rows = infill::scanline_rows(
                            &exposed_top,
                            base_angle,
                            top_spacing,
                            top_w * 0.2,
                            0.0,
                        );
                        group.extend(
                            chain_scanline_rows(rows, &exposed_top, top_w, top_spacing)
                                .into_iter()
                                .map(|points| infill_path(points, Role::SolidInfill, top_w)),
                        );
                    }
                    group
                } else {
                    let spacing = bead_spacing;
                    let rows =
                        infill::scanline_rows(&solid_region, base_angle, spacing, width * 0.2, 0.0);
                    chain_scanline_rows(rows, &solid_region, width, spacing)
                        .into_iter()
                        .map(|points| infill_path(points, Role::SolidInfill, width))
                        .collect()
                }
            } else {
                Vec::new()
            };
            if settings.ironing && settings.top_solid_layers > 0 {
                // Iron only the exposed skin of each local top, not every solid top
                // shell layer. The next layer covers the rest of the top band.
                let top_skin = match layers.get(index + 1) {
                    Some(next) => difference(&region, &next.shapes),
                    None => region.clone(),
                };
                let ironing_region = inset(&intersection(&top_skin, &solid_region), width * 0.5);
                // Skip tiny fragments: a line or two of ironing is not worth a pass.
                if area(&ironing_region) > 1.0 {
                    let spacing = settings.ironing_spacing_mm.max(0.05);
                    let segments = infill::scanlines(
                        &ironing_region,
                        base_angle + std::f64::consts::FRAC_PI_2,
                        spacing,
                        width * 0.2,
                    );
                    // Keep every line separate: a chained turn-around would step
                    // outside the top skin and deposit ironing plastic on a wall.
                    ironing_group.extend(
                        segments
                            .into_iter()
                            .map(|(a, b)| infill_path(vec![a, b], Role::Ironing, width)),
                    );
                }
            }
            let density = layer_infill_density.clamp(0.0, 1.0);
            sparse_infill_group = if area(&sparse_region) > 0.01 && density > 0.0 {
                match settings.infill_pattern {
                    InfillPattern::Auto => {
                        let (paths, summary) = plan_auto_infill(
                            &sparse_region,
                            layer.z,
                            index,
                            layers.len(),
                            settings.top_solid_layers,
                            infill_w,
                            density,
                            settings.draft_auto_infill,
                        );
                        auto_infill_summary = summary;
                        paths
                    }
                    InfillPattern::Rectilinear => {
                        let spacing = (infill_w / density).max(infill_w * 0.5);
                        let rows = infill::scanline_rows(
                            &sparse_region,
                            base_angle,
                            spacing,
                            infill_w * 0.2,
                            0.0,
                        );
                        chain_scanline_rows(rows, &sparse_region, infill_w, spacing)
                            .into_iter()
                            .map(|points| infill_path(points, Role::SparseInfill, infill_w))
                            .collect()
                    }
                    InfillPattern::Grid => {
                        let spacing = (infill_w * 2.0 / density).max(infill_w * 0.5);
                        let rows1 = infill::scanline_rows(
                            &sparse_region,
                            base_angle,
                            spacing,
                            infill_w * 0.2,
                            0.0,
                        );
                        let rows2 = infill::scanline_rows(
                            &sparse_region,
                            base_angle + std::f64::consts::FRAC_PI_2,
                            spacing,
                            infill_w * 0.2,
                            0.0,
                        );
                        let mut group: Vec<PlannedPath> =
                            chain_scanline_rows(rows1, &sparse_region, infill_w, spacing)
                                .into_iter()
                                .map(|points| infill_path(points, Role::SparseInfill, infill_w))
                                .collect();
                        group.extend(
                            chain_scanline_rows(rows2, &sparse_region, infill_w, spacing)
                                .into_iter()
                                .map(|points| infill_path(points, Role::SparseInfill, infill_w)),
                        );
                        group
                    }
                    InfillPattern::CrossHatch => {
                        let spacing = (infill_w * 2.0 / density).max(infill_w * 0.5);
                        let hatch = infill::crosshatch(
                            &sparse_region,
                            base_angle,
                            spacing,
                            infill_w,
                            infill_w * 0.2,
                        );
                        let mut group: Vec<PlannedPath> =
                            chain_segments(hatch.first, &sparse_region, infill_w, spacing)
                                .into_iter()
                                .map(|points| infill_path(points, Role::SparseInfill, infill_w))
                                .collect();
                        group.extend(
                            hatch.second.into_iter().map(|(a, b)| {
                                infill_path(vec![a, b], Role::SparseInfill, infill_w)
                            }),
                        );
                        group
                    }
                    InfillPattern::Gyroid => {
                        let period = (8.0 * infill_w / density).clamp(4.0, 40.0);
                        infill::gyroid_paths(&sparse_region, layer.z, period, infill_w * 0.2)
                            .into_iter()
                            .map(|points| {
                                let mut path = infill_path(points, Role::SparseInfill, infill_w);
                                path.closed = path.points.len() > 2
                                    && geom::distance(
                                        *path.points.first().unwrap(),
                                        *path.points.last().unwrap(),
                                    ) <= geom::SNAP;
                                path
                            })
                            .collect()
                    }
                    InfillPattern::AdaptiveCubic => {
                        let spacing = (infill_w * 2.0 / density).max(infill_w * 0.5);
                        let phase = (layer.z / (spacing * 2.0)).rem_euclid(1.0);
                        let rows1 = infill::scanline_rows(
                            &sparse_region,
                            0.0,
                            spacing,
                            infill_w * 0.2,
                            phase,
                        );
                        let rows2 = infill::scanline_rows(
                            &sparse_region,
                            std::f64::consts::FRAC_PI_2,
                            spacing,
                            infill_w * 0.2,
                            phase,
                        );
                        let mut group: Vec<PlannedPath> =
                            chain_scanline_rows(rows1, &sparse_region, infill_w, spacing)
                                .into_iter()
                                .map(|points| infill_path(points, Role::SparseInfill, infill_w))
                                .collect();
                        group.extend(
                            chain_scanline_rows(rows2, &sparse_region, infill_w, spacing)
                                .into_iter()
                                .map(|points| infill_path(points, Role::SparseInfill, infill_w)),
                        );
                        group
                    }
                    InfillPattern::Lightning => {
                        let band = settings.top_solid_layers as usize + 2;
                        let spacing = if index + band >= layers.len() {
                            (infill_w * 2.0 / density).max(infill_w * 0.5)
                        } else {
                            (infill_w * 6.0 / density).max(infill_w * 2.0)
                        };
                        let rows = infill::scanline_rows(
                            &sparse_region,
                            base_angle,
                            spacing,
                            infill_w * 0.2,
                            0.0,
                        );
                        chain_scanline_rows(rows, &sparse_region, infill_w, spacing)
                            .into_iter()
                            .map(|points| infill_path(points, Role::SparseInfill, infill_w))
                            .collect()
                    }
                }
            } else {
                Vec::new()
            };
        } else {
            solid_infill_group = Vec::new();
            sparse_infill_group = Vec::new();
        }
        let is_solid_layer = is_first
            || index < settings.bottom_solid_layers as usize
            || index >= count.saturating_sub(settings.top_solid_layers as usize);
        if (is_solid_layer || area(&solid_region_for_gap) > 0.01)
            && layer_perimeters > 0
            && !perimeter_shapes.is_empty()
        {
            let mut covered_perims: Shapes = Vec::new();
            for r in &ring_shapes {
                let band = difference(&outset(r, width * 0.5), &inset(r, width * 0.5));
                if !band.is_empty() {
                    covered_perims = if covered_perims.is_empty() {
                        band
                    } else {
                        union(&covered_perims, &band)
                    };
                }
            }
            let covered = if area(&solid_region_for_gap) > 0.01 {
                let fill_cover = outset(&solid_region_for_gap, width * 0.45);
                if covered_perims.is_empty() {
                    fill_cover
                } else {
                    union(&covered_perims, &fill_cover)
                }
            } else {
                covered_perims
            };
            let gap_shapes = if covered.is_empty() {
                perimeter_shapes.clone()
            } else {
                difference(&perimeter_shapes, &covered)
            };
            let gap_shapes = if is_solid_layer || gap_shapes.is_empty() {
                gap_shapes
            } else {
                let skin_zone = outset(&solid_region_for_gap, width * 2.5);
                intersection(&gap_shapes, &skin_zone)
            };
            if !gap_shapes.is_empty() {
                let outer_keepin = inset(&perimeter_shapes, width * 0.45);
                if area(&outer_keepin) > 0.02 {
                    for shape in gap_shapes {
                        let gap_area = geom::shape_area(&shape);
                        if gap_area <= 0.05 {
                            continue;
                        }
                        let angle = analyze_island_geometry(&shape, gap_area)
                            .map(|m| m.principal_angle_rad)
                            .unwrap_or(base_angle);
                        let expanded = intersection(&outset(&[shape], width * 0.15), &outer_keepin);
                        if area(&expanded) > 0.02 {
                            let rows = infill::scanline_rows(
                                &expanded,
                                angle,
                                bead_spacing,
                                width * 0.4,
                                0.0,
                            );
                            solid_infill_group.extend(
                                chain_scanline_rows(rows, &expanded, width, bead_spacing)
                                    .into_iter()
                                    .map(|points| infill_path(points, Role::SolidInfill, width)),
                            );
                        }
                    }
                }
            }
        }
        solid_infill_group.extend(ironing_group);
        let mut sparse_infill_group = sparse_infill_group;

        let mut support_groups = Vec::new();
        // Always anchor tree support bases with a dedicated bed-adhesion brim on the
        // first layer, trimmed clear of the part footprint so it never fuses to the model.
        if is_first && !support_body.is_empty() {
            let keepout_gap = (width * 1.2).max(0.6) + settings.auto_brim_mm.max(0.0);
            let model_keepout = if compensated.is_empty() {
                Vec::new()
            } else {
                outset(compensated, keepout_gap)
            };
            let mut brim_region = outset(&support_body, SUPPORT_BRIM_MM);
            if let Some(plate) = settings.plate {
                brim_region = intersection(&brim_region, &[plate.shape()]);
            }
            if !model_keepout.is_empty() {
                brim_region = difference(&brim_region, &model_keepout);
            }
            let brim_band = difference(&brim_region, &support_body);
            let mut brim_group = Vec::new();
            let mut inset_dist = width * 0.5;
            let mut loops = 0;
            while inset_dist <= SUPPORT_BRIM_MM + 1e-9 && loops < 16 {
                let ring = inset(&brim_band, inset_dist);
                if ring.is_empty() {
                    break;
                }
                for shape in ring {
                    for contour in shape {
                        if let Some(path) = ring_path(&contour, Role::Support, width) {
                            brim_group.push(path);
                        }
                    }
                }
                inset_dist += width;
                loops += 1;
            }
            if !brim_group.is_empty() {
                support_groups.push(brim_group);
            }
        }
        // Print tree support trunks and branches as hollow organic perimeter shells
        // (two walls on trunks >= 2.0 mm^2 interior, one wall on slim tips),
        // with a solid first-layer pad for bed adhesion.
        if !support_body.is_empty() {
            let keep_hole = |contour: &[Point]| -> bool {
                !compensated.is_empty()
                    && !intersection(&geom::normalize(&[contour.to_vec()]), compensated).is_empty()
            };
            let mut body_paths = Vec::new();
            let outer_region = inset(&support_body, width * 0.5);
            for shape in &outer_region {
                for (contour_idx, contour) in shape.iter().enumerate() {
                    if contour_idx > 0 && !keep_hole(contour) {
                        continue;
                    }
                    if let Some(path) = ring_path(contour, Role::Support, width) {
                        body_paths.push(path);
                    }
                }
            }
            if is_first {
                if area(&outer_region) > 0.05 {
                    let rows = infill::scanline_rows(
                        &outer_region,
                        std::f64::consts::FRAC_PI_4,
                        width,
                        width * 0.2,
                        0.0,
                    );
                    body_paths.extend(
                        chain_scanline_rows(rows, &outer_region, width, width)
                            .into_iter()
                            .map(|points| infill_path(points, Role::Support, width)),
                    );
                }
            } else {
                // Reinforce thick trunks with a second wall while leaving narrow upper tips
                // single-walled for easy breakaway.
                for shape in inset(&support_body, width * 1.5) {
                    if area(std::slice::from_ref(&shape)) < 2.0 {
                        continue;
                    }
                    for (contour_idx, contour) in shape.iter().enumerate() {
                        if contour_idx > 0 && !keep_hole(contour) {
                            continue;
                        }
                        if let Some(path) = ring_path(contour, Role::Support, width) {
                            body_paths.push(path);
                        }
                    }
                }
            }
            if !body_paths.is_empty() {
                support_groups.push(body_paths);
            }
        }
        // Contact interface.
        let interface_paths = roof_paths(
            &support_interface,
            compensated,
            width,
            settings.support_interface_spacing_mm,
        );
        if !interface_paths.is_empty() {
            support_groups.push(interface_paths);
        }

        if !overhang.is_empty() {
            let indexed_overhang = geom::IndexedShapes::build(&overhang);
            mark_overhang_indexed(&mut brim_paths, &indexed_overhang);
            for (_, group) in &mut perimeter_groups {
                mark_overhang_indexed(group, &indexed_overhang);
            }
            mark_overhang_indexed(&mut thin_wall_paths, &indexed_overhang);
            mark_overhang_indexed(&mut solid_infill_group, &indexed_overhang);
            mark_bridges_indexed(&mut solid_infill_group, &indexed_overhang);
            mark_overhang_indexed(&mut sparse_infill_group, &indexed_overhang);
            for group in &mut support_groups {
                mark_overhang_indexed(group, &indexed_overhang);
            }
        }

        let mut walls: Vec<Vec<Point>> = compensated
            .iter()
            .flat_map(|shape| shape.iter())
            .filter(|contour| geom::signed_area(contour).abs() > 1e-4)
            .cloned()
            .collect();
        walls.sort_by(|a, b| {
            geom::signed_area(b)
                .abs()
                .total_cmp(&geom::signed_area(a).abs())
        });
        let indexed_shapes = geom::IndexedShapes::build(compensated);

        Some(LayerDraft {
            index,
            z: layer.z,
            is_first,
            skirt_paths,
            brim_paths,
            perimeter_groups,
            thin_wall_paths,
            solid_infill_group,
            sparse_infill_group,
            auto_infill_summary,
            support_groups,
            walls,
            indexed_shapes,
        })
    });

    // Phase B (sequential, deterministic): carry nozzle cursor and seam anchor across
    // layers, order each group, tag objects, and mark boundary crossings.
    let mut planned: Vec<PlannedLayer> = Vec::with_capacity(layers.len());
    let mut cursor: Point = [0.0, 0.0];
    let mut seam_anchor: Option<Point> = None;
    let mut prev_nominal_z: Option<f64> = None;

    for draft in drafts.into_iter().flatten() {
        let mut paths: Vec<PlannedPath> = draft.skirt_paths;
        paths.extend(draft.brim_paths);
        for (ring, mut group) in draft.perimeter_groups {
            let place_seams = ring == 0 && (settings.scarf_seams || paint_seams);
            if place_seams {
                let aligned_target = seam_anchor.unwrap_or(cursor);
                for path in &mut group {
                    place_contour_seam(
                        path,
                        settings.seam_position,
                        cursor,
                        aligned_target,
                        draft.z,
                        &seam_painted,
                        seam_paint_tolerance,
                    );
                }
            }
            let ordered = order_group(group, cursor);
            if place_seams {
                if let Some(path) = ordered.first() {
                    seam_anchor = path.points.first().copied();
                }
            }
            if let Some(last) = ordered.last() {
                if let Some(point) = last.points.last() {
                    cursor = *point;
                }
            }
            paths.extend(ordered);
        }

        for mut path in draft.thin_wall_paths {
            if path.closed && ((settings.scarf_seams && path.scarf_seam) || paint_seams) {
                let aligned_target = seam_anchor.unwrap_or(cursor);
                place_contour_seam(
                    &mut path,
                    settings.seam_position,
                    cursor,
                    aligned_target,
                    draft.z,
                    &seam_painted,
                    seam_paint_tolerance,
                );
                seam_anchor = path.points.first().copied();
            }
            if let Some(point) = path.points.last() {
                cursor = *point;
            }
            paths.push(path);
        }

        if !draft.solid_infill_group.is_empty() {
            paths.extend(draft.solid_infill_group);
        }
        if !draft.sparse_infill_group.is_empty() {
            paths.extend(order_group(draft.sparse_infill_group, cursor));
        }

        for support_paths in draft.support_groups {
            paths.extend(order_group(support_paths, cursor));
        }

        if !paths.is_empty() {
            if !settings.objects.is_empty() {
                for path in &mut paths {
                    if matches!(
                        path.role,
                        Role::Skirt | Role::Support | Role::SupportInterface
                    ) {
                        continue;
                    }
                    path.object = crate::objects::object_at(&settings.objects, path.points[0]);
                }
            }
            group_paths_by_island(&mut paths, &draft.indexed_shapes);
            optimize_layer_paths(&mut paths);
            mark_boundary_crossings_indexed(&mut paths, &draft.indexed_shapes);
            if settings.reverse_on_odd_overhangs && draft.index % 2 == 1 {
                for path in &mut paths {
                    if path.overhang && path.closed && path.role == Role::OuterPerimeter {
                        reverse_closed_path_preserving_start(path);
                    }
                }
            }
            let layer_z = if draft.is_first {
                (draft.z + settings.first_layer_z_offset_mm).clamp(0.02, draft.z * 2.0)
            } else {
                draft.z
            };
            let thickness_mm = match prev_nominal_z {
                None => draft.z,
                Some(previous) => (draft.z - previous).max(1e-6),
            };
            prev_nominal_z = Some(draft.z);
            let print_index = planned.len();
            planned.push(PlannedLayer {
                index: draft.index,
                z: layer_z,
                thickness_mm,
                paths,
                walls: draft.walls,
                print_index,
                safe_travel_z_mm: None,
                auto_infill_summary: draft.auto_infill_summary,
            });
        }
    }

    debug_assert!(planned.len() <= count);
    planned
}

/// Sparse infill density for one layer under gradual infill. The base density is
/// used at the top and bottom skins; every `step_height_mm` toward the middle halves
/// it, up to `steps` times. With `steps == 0` the base density stays unchanged.
fn gradual_infill_density(
    base_density: f64,
    layer_z: f64,
    bottom_z: f64,
    top_z: f64,
    steps: u32,
    step_height_mm: f64,
) -> f64 {
    let base = base_density.clamp(0.0, 1.0);
    if steps == 0 || step_height_mm <= 0.0 || !step_height_mm.is_finite() {
        return base;
    }
    let low = bottom_z.min(top_z);
    let high = bottom_z.max(top_z);
    let distance = (layer_z - low).min(high - layer_z).max(0.0);
    let band = ((distance / step_height_mm).floor() as u32).min(steps);
    base / 2_f64.powi(band as i32)
}

fn effective_layer_values(
    settings: &PlanSettings,
    layer_z: f64,
    object_override: Option<crate::ObjectOverride>,
) -> (u32, f64) {
    let mut perimeters = settings.perimeters;
    let mut infill_density = settings.infill_density;
    for modifier in &settings.z_range_modifiers {
        if layer_z >= modifier.z_min_mm - 1e-9 && layer_z < modifier.z_max_mm - 1e-9 {
            if let Some(value) = modifier.perimeters {
                perimeters = value;
            }
            if let Some(value) = modifier.infill_density {
                infill_density = value;
            }
        }
    }
    if let Some(object) = object_override {
        if let Some(value) = object.perimeters {
            perimeters = value;
        }
        if let Some(value) = object.infill_density {
            infill_density = value;
        }
    }
    (perimeters, infill_density)
}

fn apply_object_overrides(
    layers: &[RawLayer],
    settings: &PlanSettings,
    mut planned: Vec<PlannedLayer>,
    painted: Option<&[PaintedFace]>,
) -> Vec<PlannedLayer> {
    for object_index in 0..settings.objects.len() {
        let Some(override_value) = settings
            .object_overrides
            .iter()
            .rev()
            .find(|object| {
                object.object == object_index
                    && (object.perimeters.is_some() || object.infill_density.is_some())
            })
            .copied()
        else {
            continue;
        };
        let hull = geom::normalize(&[settings.objects[object_index].hull.clone()]);
        let object_layers: Vec<RawLayer> = layers
            .iter()
            .map(|layer| RawLayer {
                z: layer.z,
                shapes: intersection(&layer.shapes, &hull),
                open_chains: 0,
            })
            .collect();
        let mut object_settings = settings.clone();
        object_settings.skirt_loops = 0;
        object_settings.auto_brim_mm = 0.0;
        let object_planned = plan_core(
            &object_layers,
            &object_settings,
            None,
            Some(override_value),
            painted,
        );
        let replacements: BTreeMap<usize, PlannedLayer> = object_planned
            .into_iter()
            .map(|layer| (layer.index, layer))
            .collect();
        for layer in &mut planned {
            let mut support_paths: Vec<PlannedPath> = Vec::new();
            let mut paths: Vec<PlannedPath> = Vec::new();
            for path in layer.paths.drain(..) {
                if matches!(path.role, Role::Support | Role::SupportInterface) {
                    support_paths.push(path);
                    continue;
                }
                if path.object == Some(object_index) {
                    continue;
                }
                paths.push(path);
            }
            if let Some(replacement) = replacements.get(&layer.index) {
                for mut path in replacement.paths.clone() {
                    if matches!(path.role, Role::Support | Role::SupportInterface) {
                        support_paths.push(path);
                    } else {
                        path.object = Some(object_index);
                        paths.push(path);
                    }
                }
                if layer.auto_infill_summary.is_none() {
                    layer.auto_infill_summary = replacement.auto_infill_summary.clone();
                }
            }
            paths.extend(support_paths);
            layer.paths = paths;
        }
    }
    planned
}

fn reverse_closed_path_preserving_start(path: &mut PlannedPath) {
    if path.closed && path.points.len() > 2 {
        path.points[1..].reverse();
        if path.point_widths_mm.len() == path.points.len() {
            path.point_widths_mm[1..].reverse();
        }
    }
}

fn perimeter_order(count: u32, ordering: WallOrdering) -> Vec<u32> {
    match ordering {
        WallOrdering::InnerOuter => (0..count).rev().collect(),
        WallOrdering::OuterInner => (0..count).collect(),
        WallOrdering::InnerOuterInner => {
            let mut order = Vec::with_capacity(count as usize);
            if count > 0 {
                order.push(count - 1);
                if count > 1 {
                    order.push(0);
                    order.extend((1..count - 1).rev());
                }
            }
            order
        }
    }
}

fn seam_corner_bonus(points: &[Point], index: usize, area_sign: f64) -> f64 {
    let n = points.len();
    if n < 3 {
        return 0.0;
    }
    let prev = points[(index + n - 1) % n];
    let curr = points[index];
    let next = points[(index + 1) % n];
    let v1 = [curr[0] - prev[0], curr[1] - prev[1]];
    let v2 = [next[0] - curr[0], next[1] - curr[1]];
    let len1 = (v1[0] * v1[0] + v1[1] * v1[1]).sqrt();
    let len2 = (v2[0] * v2[0] + v2[1] * v2[1]).sqrt();
    if len1 < 1e-6 || len2 < 1e-6 {
        return 0.0;
    }
    let d1 = [v1[0] / len1, v1[1] / len1];
    let d2 = [v2[0] / len2, v2[1] / len2];
    let cross = d1[0] * d2[1] - d1[1] * d2[0];
    let dot = (d1[0] * d2[0] + d1[1] * d2[1]).clamp(-1.0, 1.0);
    let turn_deg = dot.acos().to_degrees();
    if cross * area_sign < 0.0 && turn_deg >= 25.0 {
        -8.0
    } else if cross * area_sign > 0.0 && turn_deg >= 45.0 {
        -3.0
    } else {
        0.0
    }
}

fn place_contour_seam(
    path: &mut PlannedPath,
    position: SeamPosition,
    cursor: Point,
    aligned_target: Point,
    z: f64,
    painted: &[PaintedFace],
    paint_tolerance: f64,
) {
    if !path.closed || path.points.is_empty() {
        return;
    }
    let area_sign = if geom::signed_area(&path.points) >= 0.0 {
        1.0
    } else {
        -1.0
    };
    let use_corner_bonus = matches!(position, SeamPosition::Aligned | SeamPosition::Nearest);
    let index = path
        .points
        .iter()
        .enumerate()
        .min_by(|(idx_a, a), (idx_b, b)| {
            let bonus_a = if use_corner_bonus {
                seam_corner_bonus(&path.points, *idx_a, area_sign)
            } else {
                0.0
            };
            let bonus_b = if use_corner_bonus {
                seam_corner_bonus(&path.points, *idx_b, area_sign)
            } else {
                0.0
            };
            let cost_a = seam_candidate_cost(
                **a,
                position,
                cursor,
                aligned_target,
                bonus_a,
                z,
                painted,
                paint_tolerance,
            );
            let cost_b = seam_candidate_cost(
                **b,
                position,
                cursor,
                aligned_target,
                bonus_b,
                z,
                painted,
                paint_tolerance,
            );
            cost_a.0.cmp(&cost_b.0).then(cost_a.1.total_cmp(&cost_b.1))
        })
        .map(|(index, _)| index);
    if let Some(index) = index {
        path.points.rotate_left(index);
        if path.point_widths_mm.len() == path.points.len() {
            path.point_widths_mm.rotate_left(index);
        }
    }
}

/// Rank a seam candidate by paint first, then by the selected seam position (with
/// corner-hiding bias for aligned and nearest seams). A painted seam blocker wins over
/// a seam enforcer at the same point, so a blocked face stays free.
#[allow(clippy::too_many_arguments)]
fn seam_candidate_cost(
    point: Point,
    position: SeamPosition,
    cursor: Point,
    aligned_target: Point,
    corner_bonus: f64,
    z: f64,
    painted: &[PaintedFace],
    paint_tolerance: f64,
) -> (u8, f64) {
    let base = match position {
        SeamPosition::Nearest => geom::distance(point, cursor) + corner_bonus,
        SeamPosition::Aligned => geom::distance(point, aligned_target) + corner_bonus,
        SeamPosition::Rear => -point[1],
    };
    let mut prefer = false;
    let mut blocked = false;
    let tolerance_sq = paint_tolerance * paint_tolerance;
    let candidate = [point[0], point[1], z];
    for face in painted {
        if distance_sq_point_triangle(candidate, &face.triangle) > tolerance_sq {
            continue;
        }
        match face.kind {
            PaintKind::SeamPrefer => prefer = true,
            PaintKind::SeamBlock => blocked = true,
            PaintKind::Support | PaintKind::Block => {}
        }
    }
    let paint_rank = if blocked {
        2
    } else if prefer {
        0
    } else {
        1
    };
    (paint_rank, base)
}

fn distance_sq_point_triangle(point: [f64; 3], triangle: &[[f64; 3]; 3]) -> f64 {
    let [a, b, c] = *triangle;
    let sub = |u: [f64; 3], v: [f64; 3]| [u[0] - v[0], u[1] - v[1], u[2] - v[2]];
    let dot = |u: [f64; 3], v: [f64; 3]| u[0] * v[0] + u[1] * v[1] + u[2] * v[2];
    let norm_sq = |u: [f64; 3]| dot(u, u);
    let ab = sub(b, a);
    let ac = sub(c, a);
    let ap = sub(point, a);
    let d1 = dot(ab, ap);
    let d2 = dot(ac, ap);
    if d1 <= 0.0 && d2 <= 0.0 {
        return norm_sq(ap);
    }
    let bp = sub(point, b);
    let d3 = dot(ab, bp);
    let d4 = dot(ac, bp);
    if d3 >= 0.0 && d4 <= d3 {
        return norm_sq(bp);
    }
    let vc = d1 * d4 - d3 * d2;
    if vc <= 0.0 && d1 >= 0.0 && d3 <= 0.0 {
        let v = d1 / (d1 - d3);
        let closest = [a[0] + ab[0] * v, a[1] + ab[1] * v, a[2] + ab[2] * v];
        return norm_sq(sub(point, closest));
    }
    let cp = sub(point, c);
    let d5 = dot(ab, cp);
    let d6 = dot(ac, cp);
    if d6 >= 0.0 && d5 <= d6 {
        return norm_sq(cp);
    }
    let vb = d5 * d2 - d1 * d6;
    if vb <= 0.0 && d2 >= 0.0 && d6 <= 0.0 {
        let w = d2 / (d2 - d6);
        let closest = [a[0] + ac[0] * w, a[1] + ac[1] * w, a[2] + ac[2] * w];
        return norm_sq(sub(point, closest));
    }
    let va = d3 * d6 - d5 * d4;
    if va <= 0.0 && (d4 - d3) >= 0.0 && (d5 - d6) >= 0.0 {
        let w = (d4 - d3) / ((d4 - d3) + (d5 - d6));
        let closest = [
            b[0] + (c[0] - b[0]) * w,
            b[1] + (c[1] - b[1]) * w,
            b[2] + (c[2] - b[2]) * w,
        ];
        return norm_sq(sub(point, closest));
    }
    let denom = 1.0 / (va + vb + vc);
    let v = vb * denom;
    let w = vc * denom;
    let closest = [
        a[0] + ab[0] * v + ac[0] * w,
        a[1] + ab[1] * v + ac[1] * w,
        a[2] + ab[2] * v + ac[2] * w,
    ];
    norm_sq(sub(point, closest))
}

/// Recover elongated features as sampled variable-width centerlines. Each sampled
/// cross-section may contain multiple disjoint material intervals (for example, a plate
/// with parallel slots), provided their count and bead widths stay stable along the
/// sweep. A topology or bead-count transition falls back to classic insets for the whole
/// feature rather than emitting disconnected, zero-length, or under-width branches.
fn narrow_wall_centerlines(
    shape: &crate::geom::Shape,
    nozzle: f64,
    nominal_width: f64,
    min_width: f64,
    max_width: f64,
) -> Option<Vec<PlannedPath>> {
    if shape.is_empty() || shape.iter().any(|ring| ring.len() < 3) {
        return None;
    }
    let contour = &shape[0];
    let center = contour.iter().fold([0.0, 0.0], |sum, point| {
        [
            sum[0] + point[0] / contour.len() as f64,
            sum[1] + point[1] / contour.len() as f64,
        ]
    });
    let (xx, yy, xy) = contour.iter().fold((0.0, 0.0, 0.0), |(xx, yy, xy), point| {
        let x = point[0] - center[0];
        let y = point[1] - center[1];
        (xx + x * x, yy + y * y, xy + x * y)
    });
    let angle = 0.5 * (2.0 * xy).atan2(xx - yy);
    let axis = [angle.cos(), angle.sin()];
    let normal = [-axis[1], axis[0]];
    let projection =
        |point: Point, direction: Point| point[0] * direction[0] + point[1] * direction[1];
    let (mut major_min, mut major_max) = (f64::INFINITY, f64::NEG_INFINITY);
    let (mut minor_min, mut minor_max) = (f64::INFINITY, f64::NEG_INFINITY);
    for point in contour {
        let major = projection(*point, axis);
        let minor = projection(*point, normal);
        major_min = major_min.min(major);
        major_max = major_max.max(major);
        minor_min = minor_min.min(minor);
        minor_max = minor_max.max(minor);
    }
    let major_length = major_max - major_min;
    let minor_width = minor_max - minor_min;
    if minor_width < min_width || major_length < minor_width * 3.0 {
        return None;
    }

    let step = (nozzle * 0.5).clamp(0.1, 1.0);
    let start = major_min + step * 0.5;
    let end = major_max - step * 0.5;
    if end - start < minor_width {
        return None;
    }
    let station_count = ((end - start) / step).ceil().clamp(1.0, 20_000.0) as usize;
    if (end - start) / step > 20_000.0 {
        return None;
    }
    let mut sections: Vec<(f64, Vec<(f64, f64)>)> = Vec::with_capacity(station_count + 1);
    for index in 0..=station_count {
        let station = if index == station_count {
            end
        } else {
            (start + index as f64 * step).min(end)
        };
        let mut crossings = Vec::new();
        for boundary in shape {
            for edge in 0..boundary.len() {
                let a = boundary[edge];
                let b = boundary[(edge + 1) % boundary.len()];
                let da = projection(a, axis);
                let db = projection(b, axis);
                if (da <= station && db > station) || (db <= station && da > station) {
                    let t = (station - da) / (db - da);
                    let intersection = [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t];
                    crossings.push(projection(intersection, normal));
                }
            }
        }
        crossings.sort_by(f64::total_cmp);
        if crossings.len() < 2 || crossings.len() % 2 != 0 {
            return None;
        }
        let intervals: Vec<_> = crossings.chunks(2).map(|pair| (pair[0], pair[1])).collect();
        if sections
            .first()
            .is_some_and(|previous| previous.1.len() != intervals.len())
        {
            return None;
        }
        for (lower, upper) in &intervals {
            let width = upper - lower;
            // Never recover a feature by silently widening it beyond its actual
            // section or pretending a too-small section accepts the minimum bead.
            let middle = [
                axis[0] * station + normal[0] * (lower + upper) * 0.5,
                axis[1] * station + normal[1] * (lower + upper) * 0.5,
            ];
            if width < min_width
                || width > max_width * 4.0
                || !geom::point_in_shapes(middle, std::slice::from_ref(shape))
            {
                return None;
            }
        }
        sections.push((station, intervals));
    }
    if sections.len() < 2 {
        return None;
    }

    let interval_count = sections[0].1.len();
    let mut maximum_widths = vec![0.0_f64; interval_count];
    let mut minimum_widths = vec![f64::INFINITY; interval_count];
    for (_, intervals) in &sections {
        for (index, (lower, upper)) in intervals.iter().enumerate() {
            let width = upper - lower;
            maximum_widths[index] = maximum_widths[index].max(width);
            minimum_widths[index] = minimum_widths[index].min(width);
        }
    }

    let bead_counts: Vec<usize> = maximum_widths
        .iter()
        .map(|width| (width / max_width).ceil().max(1.0) as usize)
        .collect();
    if bead_counts.iter().any(|count| *count > 4)
        || minimum_widths.iter().any(|width| *width < min_width)
    {
        return None;
    }
    let mut tracks: Vec<Vec<(Vec<Point>, Vec<f64>)>> = bead_counts
        .iter()
        .map(|count| {
            (0..*count)
                .map(|_| {
                    (
                        Vec::with_capacity(sections.len()),
                        Vec::with_capacity(sections.len()),
                    )
                })
                .collect()
        })
        .collect();
    for (station, intervals) in sections {
        for (index, (lower, upper)) in intervals.into_iter().enumerate() {
            let section_width = upper - lower;
            // Smooth bead-count transition: a section that narrows below the minimum bead
            // drops a bead instead of squeezing every bead under the printable width.
            // The dropped lane simply ends there, so the wall tapers instead of failing.
            let mut bead_count = bead_counts[index];
            while bead_count > 1 && section_width / (bead_count as f64) < min_width {
                bead_count -= 1;
            }
            let bead_width = (section_width / bead_count as f64).clamp(min_width, max_width);
            let band = bead_width * bead_count as f64;
            let start = lower + (section_width - band) * 0.5;
            for (lane, (points, widths)) in tracks[index].iter_mut().enumerate() {
                if lane >= bead_count {
                    continue;
                }
                let middle = start + bead_width * (lane as f64 + 0.5);
                let point = [
                    axis[0] * station + normal[0] * middle,
                    axis[1] * station + normal[1] * middle,
                ];
                // A bead that does not move between stations must not emit a zero-length
                // move; the emitter would drop it, but the planner keeps the path clean.
                if points
                    .last()
                    .is_some_and(|previous| geom::distance(*previous, point) <= 1e-9)
                {
                    continue;
                }
                points.push(point);
                widths.push(bead_width);
            }
        }
    }
    Some(
        tracks
            .into_iter()
            .flatten()
            .filter(|(points, _)| points.len() >= 2)
            .map(|(points, point_widths_mm)| PlannedPath {
                role: Role::OuterPerimeter,
                points,
                closed: false,
                width_mm: nominal_width,
                crosses_boundary: false,
                overhang: false,
                bridge: false,
                scarf_seam: false,
                object: None,
                overhang_ratio: 0.0,
                point_overhang: Vec::new(),
                point_widths_mm,
                point_z_mm: Vec::new(),
            })
            .collect(),
    )
}

/// Recover narrow annular walls as closed variable-width medial loops, one loop per
/// hole. Each hole is paired with the nearest material boundary (the outer contour or
/// another hole), so a plate with several slots recovers one loop per slot instead of
/// falling back to classic insets for the whole region.
fn narrow_ring_centerlines(
    shape: &crate::geom::Shape,
    nozzle: f64,
    nominal_width: f64,
    min_width: f64,
    max_width: f64,
) -> Option<Vec<PlannedPath>> {
    if shape.len() < 2 || shape.iter().any(|ring| ring.len() < 3) {
        return None;
    }
    let step = (nozzle * 0.5).clamp(0.1, 1.0);
    let mut loops = Vec::with_capacity(shape.len() - 1);
    for hole_index in 1..shape.len() {
        let hole = &shape[hole_index];
        if (geom::contour_perimeter(hole) / step).ceil() > 20_000.0 {
            return None;
        }
        let mut points = Vec::new();
        let mut widths = Vec::new();
        for index in 0..hole.len() {
            let start = hole[index];
            let end = hole[(index + 1) % hole.len()];
            let length = geom::distance(start, end);
            let count = (length / step).ceil().max(1.0) as usize;
            for sample in 0..count {
                let t = sample as f64 / count as f64;
                let boundary = [
                    start[0] + (end[0] - start[0]) * t,
                    start[1] + (end[1] - start[1]) * t,
                ];
                // Nearest point on any other contour keeps the loop inside the material.
                let mut nearest: Option<(f64, Point)> = None;
                for (other_index, contour) in shape.iter().enumerate() {
                    if other_index == hole_index {
                        continue;
                    }
                    for edge in 0..contour.len() {
                        let candidate = closest_point_on_segment(
                            boundary,
                            contour[edge],
                            contour[(edge + 1) % contour.len()],
                        );
                        let distance = geom::distance(boundary, candidate);
                        if nearest.is_none_or(|(best, _)| distance < best) {
                            nearest = Some((distance, candidate));
                        }
                    }
                }
                let (_, opposite) = nearest?;
                let middle = [
                    (boundary[0] + opposite[0]) * 0.5,
                    (boundary[1] + opposite[1]) * 0.5,
                ];
                let local_radius = shape
                    .iter()
                    .map(|contour| distance_to_contour(middle, contour))
                    .fold(f64::INFINITY, f64::min);
                let width = local_radius * 2.0;
                if !(min_width..=max_width).contains(&width)
                    || !geom::point_in_shapes(middle, std::slice::from_ref(shape))
                {
                    return None;
                }
                if points
                    .last()
                    .is_some_and(|previous| geom::distance(*previous, middle) <= 1e-9)
                {
                    continue;
                }
                points.push(middle);
                widths.push(width);
            }
        }
        if points.len() < 3 {
            return None;
        }
        loops.push(PlannedPath {
            role: Role::OuterPerimeter,
            points,
            closed: true,
            width_mm: nominal_width,
            crosses_boundary: false,
            overhang: false,
            bridge: false,
            scarf_seam: false,
            object: None,
            overhang_ratio: 0.0,
            point_overhang: Vec::new(),
            point_widths_mm: widths,
            point_z_mm: Vec::new(),
        });
    }
    Some(loops)
}

fn closest_point_on_segment(point: Point, start: Point, end: Point) -> Point {
    let dx = end[0] - start[0];
    let dy = end[1] - start[1];
    let length_squared = dx * dx + dy * dy;
    if length_squared <= 1e-18 {
        return start;
    }
    let t = (((point[0] - start[0]) * dx + (point[1] - start[1]) * dy) / length_squared)
        .clamp(0.0, 1.0);
    [start[0] + dx * t, start[1] + dy * t]
}

fn distance_to_contour(point: Point, contour: &[Point]) -> f64 {
    (0..contour.len())
        .map(|index| {
            let closest = closest_point_on_segment(
                point,
                contour[index],
                contour[(index + 1) % contour.len()],
            );
            geom::distance(point, closest)
        })
        .fold(f64::INFINITY, f64::min)
}

/// A closed ring path along one contour, or `None` when the contour is too small to print.
fn ring_path(contour: &[Point], role: Role, width: f64) -> Option<PlannedPath> {
    let points = geom::clean_contour(contour);
    if points.len() < 3 || geom::signed_area(&points).abs() < 1e-4 {
        return None;
    }
    Some(PlannedPath {
        role,
        points,
        closed: true,
        width_mm: width,
        crosses_boundary: false,
        overhang: false,
        bridge: false,
        scarf_seam: false,
        object: None,
        overhang_ratio: 0.0,
        point_overhang: Vec::new(),
        point_widths_mm: Vec::new(),
        point_z_mm: Vec::new(),
    })
}

fn infill_path(points: Vec<Point>, role: Role, width: f64) -> PlannedPath {
    PlannedPath::infill(points, role, width)
}

/// Mark paths that are printed over air. A path is overhanging when any of its
/// points falls in the part of this layer that the previous layer did not cover.
/// A bridge is a solid path that rests on the layer below and crosses open air, so a line
/// printed from a supported edge out over a gap counts. Profiles that set `bridge_fan_pct`
/// cool the spans over air harder.
#[cfg(test)]
fn mark_bridges(paths: &mut [PlannedPath], open: &Shapes) {
    if open.is_empty() {
        return;
    }
    let indexed = geom::IndexedShapes::build(open);
    mark_bridges_indexed(paths, &indexed);
}

/// A bridge must cross at least this much open air. Layer rounding leaves slivers of a few
/// hundredths of a millimetre, and a solid path that only grazes one is not a bridge.
const MIN_BRIDGE_AIR_MM: f64 = 0.4;

fn mark_bridges_indexed(paths: &mut [PlannedPath], open: &geom::IndexedShapes) {
    if open.is_empty() {
        return;
    }
    let half_air = MIN_BRIDGE_AIR_MM * 0.5;
    for path in paths {
        if path.role != Role::SolidInfill || path.points.len() < 2 {
            continue;
        }
        let mut supported = false;
        let mut over_air = false;
        for point in &path.points {
            if open.contains(*point) {
                over_air = true;
            } else {
                supported = true;
            }
        }
        // A scanline puts its points on the rim of the gap and crosses the air in between,
        // so the middle of a segment is what shows the crossing. The air counts only when
        // it stays open for the minimum width on both sides of the sample.
        for segment in path.points.windows(2) {
            let (a, b) = (segment[0], segment[1]);
            let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
            let length = (dx * dx + dy * dy).sqrt();
            if length < 1e-9 {
                continue;
            }
            let (ux, uy) = (dx / length, dy / length);
            for share in [0.25, 0.5, 0.75] {
                let sample = [a[0] + dx * share, a[1] + dy * share];
                if !open.contains(sample) {
                    continue;
                }
                let before = [sample[0] - ux * half_air, sample[1] - uy * half_air];
                let after = [sample[0] + ux * half_air, sample[1] + uy * half_air];
                if open.contains(before) && open.contains(after) {
                    over_air = true;
                }
            }
        }
        // A solid strip that fills only the gap has no point off the air: its lines start
        // and end on the rim, and chaining joins them into one path, so the path ends say
        // nothing. A point within half the minimum air width of supported material is an
        // anchor, so probe around each point.
        if !supported {
            'anchors: for point in &path.points {
                for (dx, dy) in [(1.0, 0.0), (-1.0, 0.0), (0.0, 1.0), (0.0, -1.0)] {
                    let probe = [point[0] + dx * half_air, point[1] + dy * half_air];
                    if !open.contains(probe) {
                        supported = true;
                        break 'anchors;
                    }
                }
            }
        }
        path.bridge = supported && over_air;
    }
}

#[cfg(test)]
fn mark_overhang(paths: &mut [PlannedPath], overhang: &[crate::geom::Shape]) {
    if overhang.is_empty() {
        return;
    }
    let indexed = geom::IndexedShapes::build(overhang);
    mark_overhang_indexed(paths, &indexed);
}

fn mark_overhang_indexed(paths: &mut [PlannedPath], overhang: &geom::IndexedShapes) {
    if overhang.is_empty() {
        return;
    }
    for path in paths {
        let flags: Vec<bool> = path
            .points
            .iter()
            .map(|point| overhang.contains(*point))
            .collect();
        let hit_count = flags.iter().filter(|flag| **flag).count();
        path.overhang_ratio = if flags.is_empty() {
            0.0
        } else {
            hit_count as f64 / flags.len() as f64
        };
        // On a long closed perimeter loop, require a meaningful overhanging run rather
        // than a single chamfer vertex so mostly-vertical walls do not stripe blue.
        path.overhang = if path.closed && flags.len() >= 12 {
            hit_count * 5 >= flags.len()
        } else {
            hit_count > 0
        };
        // Per-segment cooling: the emitter raises the fan only over the runs that sit
        // above air. A closed loop is a single run, so it keeps the summary flag.
        path.point_overhang = if path.closed || path.points.len() < 2 {
            Vec::new()
        } else {
            flags
        };
    }
}

/// Flag the paths whose travel leaves the part. The first path of a layer is left
/// unflagged: the layer change retraction already covers it.
fn mark_boundary_crossings_indexed(paths: &mut [PlannedPath], shapes: &geom::IndexedShapes) {
    let mut cursor: Option<Point> = None;
    for path in paths.iter_mut() {
        if let (Some(previous), Some(start)) = (cursor, path.points.first()) {
            path.crosses_boundary = shapes.segment_crosses(previous, *start);
        }
        cursor = path.points.last().copied();
    }
}

/// Split `region` into local solid top/bottom skin areas and remaining sparse infill,
/// honoring the full configured `top_solid_layers` and `bottom_solid_layers` shell depth
/// above/below any exposed surface or overhang while anchoring skin into sparse infill.
fn split_skin_and_sparse(
    layers: &[RawLayer],
    index: usize,
    settings: &PlanSettings,
    width: f64,
    region: &Shapes,
) -> (Shapes, Shapes) {
    let count = layers.len();
    let top_n = settings.top_solid_layers as usize;
    let bottom_n = settings.bottom_solid_layers as usize;
    if index < bottom_n || index >= count.saturating_sub(top_n) {
        return (region.clone(), Vec::new());
    }
    let mut solid_parts: Shapes = Vec::new();
    if top_n > 0 {
        let mut covered_above = region.clone();
        for k in 1..=top_n {
            covered_above = intersection(&covered_above, &layers[index + k].shapes);
            if covered_above.is_empty() {
                break;
            }
        }
        let top_skin = if covered_above.is_empty() {
            region.clone()
        } else {
            difference(region, &covered_above)
        };
        if area(&top_skin) > 0.05 {
            solid_parts.extend(top_skin);
        }
    }
    if bottom_n > 0 {
        let mut covered_below = region.clone();
        for k in 1..=bottom_n {
            covered_below = intersection(&covered_below, &layers[index - k].shapes);
            if covered_below.is_empty() {
                break;
            }
        }
        let bottom_skin = if covered_below.is_empty() {
            region.clone()
        } else {
            difference(region, &covered_below)
        };
        if area(&bottom_skin) > 0.05 {
            solid_parts.extend(bottom_skin);
        }
    }
    if solid_parts.is_empty() {
        return (Vec::new(), region.clone());
    }
    let raw_solid = union(&solid_parts, &[]);
    let raw_solid_area = area(&raw_solid);
    if raw_solid_area <= 0.05 {
        return (Vec::new(), region.clone());
    }
    let skin_expand = (width * 2.5).max(1.0);
    let expanded = intersection(&outset(&raw_solid, skin_expand), region);
    let mut solid_region = if area(&expanded) > raw_solid_area {
        expanded
    } else {
        raw_solid
    };
    let raw_sparse = difference(region, &solid_region);
    let mut sparse_region: Shapes = Vec::new();
    let mut small_slivers: Shapes = Vec::new();
    for shape in raw_sparse {
        if geom::shape_area(&shape) >= 4.0 {
            sparse_region.push(shape);
        } else {
            small_slivers.push(shape);
        }
    }
    if !small_slivers.is_empty() {
        solid_region = union(&solid_region, &small_slivers);
    }
    if sparse_region.is_empty() || area(&sparse_region) < 4.0 {
        return (region.clone(), Vec::new());
    }
    (solid_region, sparse_region)
}

/// Deterministic nearest-neighbour ordering inside one role group.
fn order_group(paths: Vec<PlannedPath>, start: Point) -> Vec<PlannedPath> {
    let mut remaining: Vec<PlannedPath> = paths;
    let mut ordered = Vec::with_capacity(remaining.len());
    let mut cursor = start;
    while !remaining.is_empty() {
        let mut best = 0usize;
        let mut best_distance = f64::INFINITY;
        for (index, path) in remaining.iter().enumerate() {
            if path.points.is_empty() {
                continue;
            }
            let distance = geom::distance(cursor, path.points[0]);
            if distance < best_distance - 1e-12 {
                best_distance = distance;
                best = index;
            }
        }
        let path = remaining.remove(best);
        if let Some(last) = path.points.last() {
            cursor = *last;
        }
        ordered.push(path);
    }
    ordered
}

/// Group part paths by layer island so each pillar finishes its walls and infill
/// before the nozzle hops to the next nearest island. Brim stays first; supports stay last.
fn group_paths_by_island(paths: &mut Vec<PlannedPath>, shapes: &geom::IndexedShapes) {
    if shapes.len() <= 1 || paths.len() <= 1 {
        return;
    }
    let mut brim = Vec::new();
    let mut supports = Vec::new();
    let mut buckets: Vec<Vec<PlannedPath>> = vec![Vec::new(); shapes.len()];
    let mut unassigned = Vec::new();

    for path in paths.drain(..) {
        match path.role {
            Role::Skirt | Role::Brim => brim.push(path),
            Role::Support | Role::SupportInterface => supports.push(path),
            _ => {
                if let Some(&pt) = path.points.first() {
                    if let Some(idx) = shapes.island_index(pt) {
                        buckets[idx].push(path);
                        continue;
                    }
                }
                unassigned.push(path);
            }
        }
    }

    let mut cursor = brim
        .last()
        .and_then(|p| p.points.last().copied())
        .unwrap_or([0.0, 0.0]);

    let mut remaining: Vec<Vec<PlannedPath>> =
        buckets.into_iter().filter(|b| !b.is_empty()).collect();

    paths.extend(brim);
    while !remaining.is_empty() {
        let best_idx = remaining
            .iter()
            .enumerate()
            .min_by(|(_, a), (_, b)| {
                let pa = a[0].points.first().copied().unwrap_or(cursor);
                let pb = b[0].points.first().copied().unwrap_or(cursor);
                let da = (pa[0] - cursor[0]).hypot(pa[1] - cursor[1]);
                let db = (pb[0] - cursor[0]).hypot(pb[1] - cursor[1]);
                da.total_cmp(&db)
            })
            .map(|(i, _)| i)
            .unwrap_or(0);
        let island = remaining.swap_remove(best_idx);
        if let Some(end) = island.last().and_then(|p| p.points.last().copied()) {
            cursor = end;
        }
        paths.extend(island);
    }
    paths.extend(unassigned);
    paths.extend(supports);
}

/// Simplify polylines with RDP and reorder paths by nearest neighbor within each role block.
fn optimize_layer_paths(paths: &mut [PlannedPath]) {
    let mut cursor = [0.0, 0.0];
    let mut start = 0;
    while start < paths.len() {
        let role = paths[start].role;
        let mut end = start + 1;
        while end < paths.len() && paths[end].role == role {
            end += 1;
        }
        if matches!(role, Role::SolidInfill | Role::Ironing) {
            if let Some(&e) = paths[end - 1].points.last() {
                cursor = e;
            }
            start = end;
            continue;
        }
        let slice = &mut paths[start..end];
        for i in 0..slice.len() {
            let mut best_idx = i;
            let mut best_dist = f64::INFINITY;
            let mut best_flip = false;
            for (j, cand) in slice.iter().enumerate().skip(i) {
                if let Some(&s) = cand.points.first() {
                    let d = (s[0] - cursor[0]).hypot(s[1] - cursor[1]);
                    if d < best_dist {
                        best_dist = d;
                        best_idx = j;
                        best_flip = false;
                    }
                }
                if !cand.closed {
                    if let Some(&e) = cand.points.last() {
                        let d = (e[0] - cursor[0]).hypot(e[1] - cursor[1]);
                        if d < best_dist {
                            best_dist = d;
                            best_idx = j;
                            best_flip = true;
                        }
                    }
                }
            }
            slice.swap(i, best_idx);
            if best_flip {
                slice[i].points.reverse();
                slice[i].point_overhang.reverse();
                slice[i].point_widths_mm.reverse();
            }
            if let Some(&e) = slice[i].points.last() {
                cursor = e;
            }
        }
        start = end;
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AutoIslandChoice {
    TiltedRectilinear,
    TiltedCrossHatch,
    Gyroid,
    AdaptiveCubic,
    Lightning,
}

#[derive(Debug, Clone, Copy)]
struct IslandMetrics {
    area_mm2: f64,
    effective_width_mm: f64,
    aspect_ratio: f64,
    principal_angle_rad: f64,
}

fn analyze_island_geometry(shape: &geom::Shape, island_area: f64) -> Option<IslandMetrics> {
    let outer = shape.first()?;
    if outer.len() < 3 || island_area <= 0.01 {
        return None;
    }
    let n = outer.len() as f64;
    let (mut sx, mut sy) = (0.0, 0.0);
    let mut perim = 0.0;
    for i in 0..outer.len() {
        let a = outer[i];
        let b = outer[(i + 1) % outer.len()];
        sx += a[0];
        sy += a[1];
        perim += geom::distance(a, b);
    }
    let cx = sx / n;
    let cy = sy / n;
    let (mut cxx, mut cxy, mut cyy) = (0.0, 0.0, 0.0);
    for pt in outer {
        let dx = pt[0] - cx;
        let dy = pt[1] - cy;
        cxx += dx * dx;
        cxy += dx * dy;
        cyy += dy * dy;
    }
    cxx /= n;
    cxy /= n;
    cyy /= n;

    let principal_angle_rad = 0.5 * (2.0 * cxy).atan2(cxx - cyy);
    let trace = cxx + cyy;
    let disc = (cxx - cyy).hypot(2.0 * cxy);
    let l1 = ((trace + disc) * 0.5).max(1e-9);
    let l2 = ((trace - disc) * 0.5).max(1e-9);
    let aspect_ratio = (l1 / l2).sqrt();
    let effective_width_mm = 4.0 * island_area / perim.max(1e-6);

    Some(IslandMetrics {
        area_mm2: island_area,
        effective_width_mm,
        aspect_ratio,
        principal_angle_rad,
    })
}

fn choose_auto_island_pattern(
    metrics: IslandMetrics,
    width: f64,
    draft_mode: bool,
) -> AutoIslandChoice {
    if metrics.effective_width_mm <= width * 4.5 {
        AutoIslandChoice::TiltedRectilinear
    } else if metrics.aspect_ratio >= 2.2 || metrics.effective_width_mm <= width * 8.0 {
        AutoIslandChoice::TiltedCrossHatch
    } else if metrics.area_mm2 >= 400.0 && metrics.aspect_ratio < 1.8 {
        if draft_mode {
            AutoIslandChoice::Lightning
        } else {
            AutoIslandChoice::AdaptiveCubic
        }
    } else {
        AutoIslandChoice::Gyroid
    }
}

#[allow(clippy::too_many_arguments)]
fn plan_auto_infill(
    sparse_region: &Shapes,
    layer_z: f64,
    layer_index: usize,
    total_layers: usize,
    top_solid_layers: u32,
    width: f64,
    density: f64,
    draft_mode: bool,
) -> (Vec<PlannedPath>, Option<String>) {
    let mut out = Vec::new();
    let (mut n_rect, mut n_cross, mut n_gyroid, mut n_cubic, mut n_lightning) =
        (0usize, 0usize, 0usize, 0usize, 0usize);
    for shape in sparse_region {
        let island = vec![shape.clone()];
        let island_area = area(&island);
        let Some(metrics) = analyze_island_geometry(shape, island_area) else {
            continue;
        };
        let tilt = if layer_index.is_multiple_of(2) {
            metrics.principal_angle_rad
        } else {
            metrics.principal_angle_rad + std::f64::consts::FRAC_PI_4
        };
        let choice = choose_auto_island_pattern(metrics, width, draft_mode);
        match choice {
            AutoIslandChoice::TiltedRectilinear => n_rect += 1,
            AutoIslandChoice::TiltedCrossHatch => n_cross += 1,
            AutoIslandChoice::Gyroid => n_gyroid += 1,
            AutoIslandChoice::AdaptiveCubic => n_cubic += 1,
            AutoIslandChoice::Lightning => n_lightning += 1,
        }
        match choice {
            AutoIslandChoice::TiltedRectilinear => {
                let spacing = (width / density).max(width * 0.5);
                let rows = infill::scanline_rows(&island, tilt, spacing, width * 0.2, 0.0);
                out.extend(
                    chain_scanline_rows(rows, &island, width, spacing)
                        .into_iter()
                        .map(|points| infill_path(points, Role::SparseInfill, width)),
                );
            }
            AutoIslandChoice::TiltedCrossHatch => {
                let spacing = (width * 2.0 / density).max(width * 0.5);
                let hatch = infill::crosshatch(&island, tilt, spacing, width, width * 0.2);
                out.extend(
                    chain_segments(hatch.first, &island, width, spacing)
                        .into_iter()
                        .map(|points| infill_path(points, Role::SparseInfill, width)),
                );
                out.extend(
                    hatch
                        .second
                        .into_iter()
                        .map(|(a, b)| infill_path(vec![a, b], Role::SparseInfill, width)),
                );
            }
            AutoIslandChoice::Gyroid => {
                let period = (8.0 * width / density).clamp(4.0, 40.0);
                out.extend(
                    infill::gyroid_paths(&island, layer_z, period, width * 0.2)
                        .into_iter()
                        .map(|points| {
                            let mut path = infill_path(points, Role::SparseInfill, width);
                            path.closed = path.points.len() > 2
                                && geom::distance(
                                    *path.points.first().unwrap(),
                                    *path.points.last().unwrap(),
                                ) <= geom::SNAP;
                            path
                        }),
                );
            }
            AutoIslandChoice::AdaptiveCubic => {
                let spacing = (width * 2.0 / density).max(width * 0.5);
                let phase = (layer_z / (spacing * 2.0)).rem_euclid(1.0);
                let rows1 = infill::scanline_rows(&island, 0.0, spacing, width * 0.2, phase);
                let rows2 = infill::scanline_rows(
                    &island,
                    std::f64::consts::FRAC_PI_2,
                    spacing,
                    width * 0.2,
                    phase,
                );
                out.extend(
                    chain_scanline_rows(rows1, &island, width, spacing)
                        .into_iter()
                        .map(|points| infill_path(points, Role::SparseInfill, width)),
                );
                out.extend(
                    chain_scanline_rows(rows2, &island, width, spacing)
                        .into_iter()
                        .map(|points| infill_path(points, Role::SparseInfill, width)),
                );
            }
            AutoIslandChoice::Lightning => {
                let band = top_solid_layers as usize + 2;
                let spacing = if layer_index + band >= total_layers {
                    (width * 2.0 / density).max(width * 0.5)
                } else {
                    (width * 6.0 / density).max(width * 2.0)
                };
                let rows = infill::scanline_rows(&island, tilt, spacing, width * 0.2, 0.0);
                out.extend(
                    chain_scanline_rows(rows, &island, width, spacing)
                        .into_iter()
                        .map(|points| infill_path(points, Role::SparseInfill, width)),
                );
            }
        }
    }
    let mut parts = Vec::new();
    if n_rect > 0 {
        parts.push(format!("rectilinear={n_rect}"));
    }
    if n_cross > 0 {
        parts.push(format!("crosshatch={n_cross}"));
    }
    if n_gyroid > 0 {
        parts.push(format!("gyroid={n_gyroid}"));
    }
    if n_cubic > 0 {
        parts.push(format!("cubic={n_cubic}"));
    }
    if n_lightning > 0 {
        parts.push(format!("lightning={n_lightning}"));
    }
    let summary = (!parts.is_empty()).then(|| parts.join(" "));
    (out, summary)
}

/// Build circular mouse-ear tab regions centered at sharp convex outer corners,
/// unioned together, subtracted by the part footprint, and clipped to the build plate.
fn build_mouse_ear_brim(
    shapes: &[geom::Shape],
    radius_mm: f64,
    plate: Option<PlateBoundary>,
) -> Shapes {
    let radius = radius_mm.clamp(2.0, 25.0);
    let min_sep_sq = (radius * 1.2).powi(2);
    let mut centers: Vec<Point> = Vec::new();
    for shape in shapes {
        let Some(outer) = shape.first() else {
            continue;
        };
        let n = outer.len();
        if n < 3 {
            continue;
        }
        let area_sign = if geom::signed_area(outer) >= 0.0 {
            1.0
        } else {
            -1.0
        };
        for i in 0..n {
            let prev = outer[(i + n - 1) % n];
            let curr = outer[i];
            let next = outer[(i + 1) % n];
            let v1 = [curr[0] - prev[0], curr[1] - prev[1]];
            let v2 = [next[0] - curr[0], next[1] - curr[1]];
            let len1 = (v1[0] * v1[0] + v1[1] * v1[1]).sqrt();
            let len2 = (v2[0] * v2[0] + v2[1] * v2[1]).sqrt();
            if len1 < 1e-6 || len2 < 1e-6 {
                continue;
            }
            let d1 = [v1[0] / len1, v1[1] / len1];
            let d2 = [v2[0] / len2, v2[1] / len2];
            let cross = d1[0] * d2[1] - d1[1] * d2[0];
            let dot = (d1[0] * d2[0] + d1[1] * d2[1]).clamp(-1.0, 1.0);
            let turn_deg = dot.acos().to_degrees();
            // Convex corner on outer contour turns in the same sense as winding (area_sign).
            // Interior angle < 135 deg corresponds to exterior turn_deg > 45 deg.
            if cross * area_sign > 0.0 && turn_deg > 45.0 {
                let too_close = centers.iter().any(|c| {
                    let dx = curr[0] - c[0];
                    let dy = curr[1] - c[1];
                    dx * dx + dy * dy < min_sep_sq
                });
                if !too_close {
                    centers.push(curr);
                }
            }
        }
    }
    if centers.is_empty() {
        return Vec::new();
    }
    let mut tabs: Shapes = Vec::new();
    let segs = 24usize;
    for center in centers {
        let disc: Vec<Point> = (0..segs)
            .map(|k| {
                let angle = (k as f64 / segs as f64) * std::f64::consts::TAU;
                [
                    center[0] + radius * angle.cos(),
                    center[1] + radius * angle.sin(),
                ]
            })
            .collect();
        let normalized = geom::normalize(&[disc]);
        if !normalized.is_empty() {
            if tabs.is_empty() {
                tabs = normalized;
            } else {
                tabs = union(&tabs, &normalized);
            }
        }
    }
    let mut trimmed = difference(&tabs, shapes);
    if let Some(plate) = plate {
        trimmed = intersection(&trimmed, &[plate.shape()]);
    }
    trimmed
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geom::normalize;

    fn square_layer(z: f64) -> RawLayer {
        square_layer_size(z, 10.0)
    }

    fn square_layer_size(z: f64, half: f64) -> RawLayer {
        RawLayer {
            z,
            shapes: normalize(&[vec![
                [-half, -half],
                [half, -half],
                [half, half],
                [-half, half],
            ]]),
            open_chains: 0,
        }
    }

    fn square_with_hole_layer(z: f64) -> RawLayer {
        RawLayer {
            z,
            shapes: normalize(&[
                vec![[-10.0, -10.0], [10.0, -10.0], [10.0, 10.0], [-10.0, 10.0]],
                vec![[-2.0, -2.0], [-2.0, 2.0], [2.0, 2.0], [2.0, -2.0]],
            ]),
            open_chains: 0,
        }
    }

    /// Maximum absolute X/Y of the outer and hole perimeter rings.
    fn outer_and_hole_extents(layer: &PlannedLayer) -> (f64, f64) {
        let mut outer = f64::NEG_INFINITY;
        let mut hole = f64::NEG_INFINITY;
        for path in layer
            .paths
            .iter()
            .filter(|path| path.role == Role::OuterPerimeter)
        {
            let extent = path
                .points
                .iter()
                .map(|point| point[0].abs().max(point[1].abs()))
                .fold(0.0_f64, f64::max);
            if extent > 5.0 {
                outer = outer.max(extent);
            } else {
                hole = hole.max(extent);
            }
        }
        (outer, hole)
    }

    fn settings() -> PlanSettings {
        PlanSettings {
            layer_height_mm: 0.2,
            first_layer_height_mm: 0.2,
            width_mm: 0.45,
            first_layer_width_mm: 0.45,
            outer_wall_width_mm: None,
            inner_wall_width_mm: None,
            infill_width_mm: None,
            top_surface_width_mm: None,
            perimeters: 3,
            infill_density: 0.2,
            infill_pattern: InfillPattern::Rectilinear,
            draft_auto_infill: false,
            top_solid_layers: 3,
            bottom_solid_layers: 3,
            infill_overlap_pct: 10.0,
            wall_ordering: WallOrdering::InnerOuter,
            arachne: false,
            nozzle_diameter_mm: 0.4,
            min_feature_size_ratio: 0.65,
            max_line_width_ratio: 1.35,
            reverse_on_odd_overhangs: false,
            elephant_foot_compensation_mm: 0.0,
            xy_hole_compensation_mm: 0.0,
            xy_contour_compensation_mm: 0.0,
            extra_perimeters_on_overhangs: false,
            ironing: false,
            ironing_spacing_mm: 0.1,
            ironing_flow_pct: 10.0,
            fuzzy_skin_thickness_mm: 0.0,
            fuzzy_skin_point_dist_mm: 0.8,
            fuzzy_skin_seed: 0,
            gradual_infill_steps: 0,
            gradual_infill_step_height_mm: 1.0,
            bridge_flow_ratio: 1.0,
            scarf_seams: false,
            seam_position: SeamPosition::Nearest,
            scarf_length_mm: 12.0,
            scarf_steps: 14,
            scarf_z_ramp_start_ratio: 0.5,
            support_interface_spacing_mm: 0.45,
            auto_brim_mm: 0.0,
            brim_type: BrimType::Full,
            mouse_ear_radius_mm: 8.0,
            draft_shield: false,
            shrinkage_xy_pct: 0.0,
            skirt_loops: 0,
            skirt_distance_mm: 3.0,
            first_layer_z_offset_mm: 0.0,
            avoid_crossing_perimeters: false,
            plate: None,
            objects: Vec::new(),
            z_range_modifiers: Vec::new(),
            object_overrides: Vec::new(),
        }
    }

    fn path_length(path: &PlannedPath) -> f64 {
        path.points
            .windows(2)
            .map(|pair| geom::distance(pair[0], pair[1]))
            .sum()
    }

    #[test]
    fn gradual_infill_density_halves_toward_the_middle() {
        assert_eq!(gradual_infill_density(0.2, 1.0, 0.0, 2.0, 0, 1.0), 0.2);
        assert_eq!(gradual_infill_density(0.2, 0.2, 0.0, 2.0, 3, 1.0), 0.2);
        assert_eq!(gradual_infill_density(0.2, 1.0, 0.0, 2.0, 3, 1.0), 0.1);
        assert_eq!(gradual_infill_density(0.2, 1.0, 0.0, 2.0, 3, 0.5), 0.05);
        assert_eq!(gradual_infill_density(0.2, 1.0, 0.0, 2.0, 1, 0.5), 0.1);
        assert_eq!(gradual_infill_density(0.2, 2.0, 0.0, 2.0, 3, 1.0), 0.2);
    }

    #[test]
    fn gradual_infill_reduces_sparse_infill_away_from_the_skins() {
        let layers: Vec<RawLayer> = (1..=12)
            .map(|index| square_layer(index as f64 * 0.2))
            .collect();
        let sparse_length = |planned: &[PlannedLayer], z: f64| -> f64 {
            let layer = planned
                .iter()
                .find(|layer| (layer.z - z).abs() < 1e-6)
                .unwrap_or_else(|| panic!("no layer at z {z}"));
            layer
                .paths
                .iter()
                .filter(|path| path.role == Role::SparseInfill)
                .map(path_length)
                .sum()
        };

        let mut base = settings();
        base.top_solid_layers = 1;
        base.bottom_solid_layers = 1;
        base.infill_density = 0.4;
        let plain = plan(&layers, &base, None);

        let mut gradual = base;
        gradual.gradual_infill_steps = 3;
        gradual.gradual_infill_step_height_mm = 0.4;
        let reduced = plan(&layers, &gradual, None);

        // The bottom skin layer stays solid and the first sparse band keeps base density.
        assert!(sparse_length(&reduced, 0.4) >= sparse_length(&plain, 0.4) * 0.9);
        // Away from both skins the density has halved at least twice.
        assert!(
            sparse_length(&reduced, 1.4) < sparse_length(&plain, 1.4) * 0.7,
            "gradual infill should thin the middle: {} vs {}",
            sparse_length(&reduced, 1.4),
            sparse_length(&plain, 1.4)
        );
    }

    #[test]
    fn z_range_modifiers_change_walls_and_infill_in_the_matching_band() {
        let layers: Vec<RawLayer> = (1..=12)
            .map(|index| square_layer(index as f64 * 0.2))
            .collect();
        let mut settings = settings();
        settings.perimeters = 3;
        settings.infill_density = 0.1;
        settings.top_solid_layers = 0;
        settings.bottom_solid_layers = 0;
        settings.z_range_modifiers = vec![crate::ZRangeModifier {
            z_min_mm: 1.0,
            z_max_mm: 1.6,
            layer_height_mm: None,
            perimeters: Some(1),
            infill_density: Some(0.5),
        }];
        let planned = plan(&layers, &settings, None);
        let at_z = |z: f64| {
            planned
                .iter()
                .find(|layer| (layer.z - z).abs() < 1e-6)
                .unwrap_or_else(|| panic!("no layer at z {z}"))
        };
        let loops = |layer: &PlannedLayer| {
            layer
                .paths
                .iter()
                .filter(|path| matches!(path.role, Role::OuterPerimeter | Role::InnerPerimeter))
                .count()
        };
        let sparse_length = |layer: &PlannedLayer| -> f64 {
            layer
                .paths
                .iter()
                .filter(|path| path.role == Role::SparseInfill)
                .map(path_length)
                .sum()
        };
        assert_eq!(loops(at_z(0.8)), 3, "outside the band keeps 3 walls");
        assert_eq!(loops(at_z(1.2)), 1, "inside the band uses 1 wall");
        assert_eq!(loops(at_z(1.8)), 3, "above the band returns to 3 walls");
        assert!(
            sparse_length(at_z(1.2)) > sparse_length(at_z(0.8)) * 1.5,
            "higher infill density must add infill length inside the band"
        );
    }

    #[test]
    fn object_override_changes_only_the_matching_part() {
        let left = normalize(&[vec![[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0]]]);
        let right = normalize(&[vec![[20.0, 0.0], [30.0, 0.0], [30.0, 10.0], [20.0, 10.0]]]);
        let mut shapes = left.clone();
        shapes.extend(right.clone());
        let layers: Vec<RawLayer> = (1..=4)
            .map(|index| RawLayer {
                z: index as f64 * 0.2,
                shapes: shapes.clone(),
                open_chains: 0,
            })
            .collect();
        let mut settings = settings();
        settings.perimeters = 3;
        settings.infill_density = 0.1;
        settings.top_solid_layers = 0;
        settings.bottom_solid_layers = 0;
        settings.objects = vec![
            crate::objects::PlateObject {
                name: "left".to_string(),
                hull: vec![[-1.0, -1.0], [11.0, -1.0], [11.0, 11.0], [-1.0, 11.0]],
                min: [-1.0, -1.0],
                max: [11.0, 11.0],
                height_mm: 0.8,
            },
            crate::objects::PlateObject {
                name: "right".to_string(),
                hull: vec![[19.0, -1.0], [31.0, -1.0], [31.0, 11.0], [19.0, 11.0]],
                min: [19.0, -1.0],
                max: [31.0, 11.0],
                height_mm: 0.8,
            },
        ];
        settings.z_range_modifiers = vec![crate::ZRangeModifier {
            z_min_mm: 0.0,
            z_max_mm: 2.0,
            layer_height_mm: None,
            perimeters: Some(2),
            infill_density: Some(0.2),
        }];
        settings.object_overrides = vec![crate::ObjectOverride {
            object: 1,
            perimeters: Some(1),
            infill_density: Some(0.7),
        }];
        let planned = plan(&layers, &settings, None);
        let layer = planned
            .iter()
            .find(|layer| (layer.z - 0.4).abs() < 1e-6)
            .expect("second layer");
        let loops = |object: usize| {
            layer
                .paths
                .iter()
                .filter(|path| {
                    path.object == Some(object)
                        && matches!(path.role, Role::OuterPerimeter | Role::InnerPerimeter)
                })
                .count()
        };
        let sparse_length = |object: usize| -> f64 {
            layer
                .paths
                .iter()
                .filter(|path| path.object == Some(object) && path.role == Role::SparseInfill)
                .map(path_length)
                .sum()
        };
        assert_eq!(loops(0), 2, "the first part follows the Z-band override");
        assert_eq!(loops(1), 1, "the second part uses its object override");
        assert!(
            sparse_length(1) > sparse_length(0) * 2.0,
            "the overridden part must have denser infill"
        );
    }

    #[test]
    fn a_brim_prints_wide_loops_before_the_first_layer_walls() {
        let layer = square_layer(0.2);
        let mut settings = settings();
        settings.auto_brim_mm = 2.0;
        let planned = plan(&[layer], &settings, None);
        let brim: Vec<_> = planned[0]
            .paths
            .iter()
            .filter(|path| path.role == Role::Brim)
            .collect();
        assert!(!brim.is_empty(), "a 2 mm brim must add loops");
        assert_eq!(
            planned[0].paths[0].role,
            Role::Brim,
            "the brim prints first"
        );
        let outline = 10.0;
        let widest = brim
            .iter()
            .flat_map(|path| path.points.iter())
            .map(|point| point[0].abs().max(point[1].abs()))
            .fold(0.0_f64, f64::max);
        assert!(
            widest > outline,
            "brim loops sit outside the {outline} mm outline, got {widest}"
        );
        assert!(
            widest <= outline + 2.0 + 1e-6,
            "the brim must not grow past its width"
        );
        assert_eq!(brim[0].width_mm, settings.first_layer_width_mm);
        assert!(planned[0].paths[0].closed);
    }

    #[test]
    fn a_brim_is_clipped_to_the_plate() {
        let layer = square_layer(0.2);
        let mut settings = settings();
        settings.auto_brim_mm = 2.0;
        settings.plate = Some(PlateBoundary::Rect {
            min: [-10.0, -10.0],
            max: [10.0, 10.0],
        });
        let planned = plan(&[layer], &settings, None);
        let widest = planned[0]
            .paths
            .iter()
            .filter(|path| path.role == Role::Brim)
            .flat_map(|path| path.points.iter())
            .map(|point| point[0].abs().max(point[1].abs()))
            .fold(0.0_f64, f64::max);
        assert!(widest <= 10.0 + 1e-6, "the plate edge clips the brim");
    }

    #[test]
    fn the_first_layer_can_sit_below_the_model_plane() {
        let layers: Vec<RawLayer> = (1..=3).map(|i| square_layer(0.2 * i as f64)).collect();
        let mut settings = settings();
        settings.first_layer_z_offset_mm = -0.05;
        let planned = plan(&layers, &settings, None);
        assert!((planned[0].z - 0.15).abs() < 1e-9, "first layer squish");
        assert!(
            (planned[0].thickness_mm - 0.20).abs() < 1e-9,
            "extrusion thickness must keep nominal first-layer height"
        );
        assert!(
            (planned[1].z - 0.4).abs() < 1e-9,
            "later layers keep the plane"
        );
        assert!(
            (planned[1].thickness_mm - 0.20).abs() < 1e-9,
            "layer 1 thickness must not bloat from first-layer Z offset"
        );
    }

    #[test]
    fn overhang_flags_are_per_point_on_an_open_path() {
        let mut paths = vec![infill_path(
            vec![[-10.0, 0.0], [-5.0, 0.0], [2.0, 0.0], [8.0, 0.0]],
            Role::SolidInfill,
            0.45,
        )];
        let overhang = geom::normalize(&[vec![[0.0, -5.0], [10.0, -5.0], [10.0, 5.0], [0.0, 5.0]]]);
        mark_overhang(&mut paths, &overhang);
        assert!(paths[0].overhang, "the summary flag stays for stats");
        assert_eq!(
            paths[0].point_overhang,
            vec![false, false, true, true],
            "only the points above air are flagged"
        );

        let mut closed = vec![infill_path(
            vec![[-1.0, -1.0], [2.0, -1.0], [2.0, 2.0], [-1.0, 2.0]],
            Role::OuterPerimeter,
            0.45,
        )];
        closed[0].closed = true;
        mark_overhang(&mut closed, &overhang);
        assert!(closed[0].overhang);
        assert!(
            closed[0].point_overhang.is_empty(),
            "a closed loop is one run and keeps the summary"
        );
    }

    #[test]
    fn ironing_prints_only_on_each_exposed_top_skin() {
        let mut layers: Vec<RawLayer> = (1..=3).map(|i| square_layer(0.2 * i as f64)).collect();
        layers.push(square_layer_size(0.8, 5.0));
        layers.push(square_layer_size(1.0, 5.0));
        let mut settings = settings();
        settings.ironing = true;
        settings.top_solid_layers = 2;
        settings.bottom_solid_layers = 1;

        let planned = plan(&layers, &settings, None);
        let ironing_layers: Vec<usize> = planned
            .iter()
            .filter(|layer| layer.paths.iter().any(|path| path.role == Role::Ironing))
            .map(|layer| layer.index)
            .collect();
        assert_eq!(
            ironing_layers,
            vec![2, 4],
            "the ledge and the small top are exposed; the layers below them are not"
        );
        let ironing = planned[4]
            .paths
            .iter()
            .filter(|path| path.role == Role::Ironing)
            .collect::<Vec<_>>();
        assert!(
            !ironing.is_empty(),
            "the small top must get an ironing pass"
        );
        assert!(
            ironing
                .iter()
                .all(|path| path.width_mm == settings.width_mm),
            "the ironing line keeps the profile bead width"
        );
    }

    #[test]
    fn a_solid_path_that_spans_open_air_is_a_bridge() {
        let mut paths = vec![infill_path(
            vec![[-5.0, 0.0], [0.0, 0.5], [5.0, 0.0]],
            Role::SolidInfill,
            0.45,
        )];
        let open = geom::normalize(&[vec![[-1.0, -1.0], [1.0, -1.0], [1.0, 1.0], [-1.0, 1.0]]]);
        mark_bridges(&mut paths, &open);
        assert!(paths[0].bridge, "a span with supported ends is a bridge");
        let mut inside = vec![infill_path(
            vec![[-0.5, 0.0], [0.5, 0.0]],
            Role::SolidInfill,
            0.45,
        )];
        mark_bridges(&mut inside, &open);
        assert!(
            !inside[0].bridge,
            "both ends inside the void is not a bridge"
        );
        // A plain scanline has no middle point: its two ends rest on the layer below and
        // the air is crossed between them.
        let mut straight = vec![infill_path(
            vec![[-5.0, 0.0], [5.0, 0.0]],
            Role::SolidInfill,
            0.45,
        )];
        mark_bridges(&mut straight, &open);
        assert!(
            straight[0].bridge,
            "a scanline that crosses the gap is a bridge"
        );
        let mut resting = vec![infill_path(
            vec![[-5.0, 3.0], [5.0, 3.0]],
            Role::SolidInfill,
            0.45,
        )];
        mark_bridges(&mut resting, &open);
        assert!(
            !resting[0].bridge,
            "a scanline that clears the void is not a bridge"
        );
        // A sliver of open air from layer rounding is not a span the fan has to cool.
        let sliver =
            geom::normalize(&[vec![[-0.05, -1.0], [0.05, -1.0], [0.05, 1.0], [-0.05, 1.0]]]);
        let mut across_sliver = vec![infill_path(
            vec![[-5.0, 0.0], [5.0, 0.0]],
            Role::SolidInfill,
            0.45,
        )];
        mark_bridges(&mut across_sliver, &sliver);
        assert!(
            !across_sliver[0].bridge,
            "air narrower than the minimum width is not a bridge"
        );
    }

    #[test]
    fn bridge_sampling_cost_stays_small_on_dense_solid_paths() {
        let open = geom::normalize(&[vec![[-1.0, -1.0], [1.0, -1.0], [1.0, 1.0], [-1.0, 1.0]]]);
        let mut paths: Vec<PlannedPath> = (0..400)
            .map(|row| {
                let y = -90.0 + row as f64 * 0.45;
                infill_path(vec![[-5.0, y], [5.0, y]], Role::SolidInfill, 0.45)
            })
            .collect();
        let started = std::time::Instant::now();
        for _ in 0..100 {
            mark_bridges(&mut paths, &open);
        }
        let elapsed = started.elapsed();
        eprintln!(
            "bridge sampling cost: {} checks in {:.3} ms",
            paths.len() * 100,
            elapsed.as_secs_f64() * 1000.0
        );
        assert!(paths.iter().any(|path| path.bridge));
        assert!(
            elapsed < std::time::Duration::from_secs(1),
            "bridge sampling took {elapsed:?} for 40000 paths"
        );
    }

    #[test]
    fn wall_ordering_modes_preserve_wall_count_and_select_expected_order() {
        assert_eq!(
            perimeter_order(4, WallOrdering::InnerOuter),
            vec![3, 2, 1, 0]
        );
        assert_eq!(
            perimeter_order(4, WallOrdering::OuterInner),
            vec![0, 1, 2, 3]
        );
        assert!(perimeter_order(0, WallOrdering::OuterInner).is_empty());
        assert_eq!(
            perimeter_order(4, WallOrdering::InnerOuterInner),
            vec![3, 0, 2, 1]
        );
        for count in 0..8 {
            let order = perimeter_order(count, WallOrdering::InnerOuterInner);
            let mut unique = order.clone();
            unique.sort_unstable();
            assert_eq!(order.len(), count as usize);
            assert_eq!(unique, (0..count).collect::<Vec<_>>());
        }
    }

    #[test]
    fn seam_positions_select_nearest_aligned_and_rear_vertices() {
        let points = vec![[-1.0, -1.0], [1.0, -1.0], [1.0, 1.0], [-1.0, 1.0]];
        let make_path = || PlannedPath {
            role: Role::OuterPerimeter,
            points: points.clone(),
            closed: true,
            width_mm: 0.45,
            crosses_boundary: false,
            overhang: false,
            bridge: false,
            scarf_seam: true,
            object: None,
            overhang_ratio: 0.0,
            point_overhang: Vec::new(),
            point_widths_mm: Vec::new(),
            point_z_mm: Vec::new(),
        };
        let mut nearest = make_path();
        place_contour_seam(
            &mut nearest,
            SeamPosition::Nearest,
            [0.9, -0.9],
            [0.0, 0.0],
            0.2,
            &[],
            0.5,
        );
        assert_eq!(nearest.points[0], [1.0, -1.0]);
        let mut aligned = make_path();
        place_contour_seam(
            &mut aligned,
            SeamPosition::Aligned,
            [0.0, 0.0],
            [-1.0, 1.0],
            0.2,
            &[],
            0.5,
        );
        assert_eq!(aligned.points[0], [-1.0, 1.0]);
        let mut rear = make_path();
        place_contour_seam(
            &mut rear,
            SeamPosition::Rear,
            [0.0, 0.0],
            [0.0, 0.0],
            0.2,
            &[],
            0.5,
        );
        assert_eq!(rear.points[0][1], 1.0);

        let mut variable = make_path();
        variable.point_widths_mm = vec![0.3, 0.4, 0.5, 0.6];
        place_contour_seam(
            &mut variable,
            SeamPosition::Nearest,
            [0.9, -0.9],
            [0.0, 0.0],
            0.2,
            &[],
            0.5,
        );
        assert_eq!(variable.point_widths_mm, vec![0.4, 0.5, 0.6, 0.3]);
    }

    #[test]
    fn aligned_and_nearest_seams_prefer_concave_inside_corner() {
        // CCW L-shape: concave inside corner is at [5.0, 5.0].
        let l_shape = vec![
            [0.0, 0.0],
            [10.0, 0.0],
            [10.0, 5.0],
            [5.0, 5.0],
            [5.0, 10.0],
            [0.0, 10.0],
        ];
        let make = || PlannedPath {
            role: Role::OuterPerimeter,
            points: l_shape.clone(),
            closed: true,
            width_mm: 0.45,
            crosses_boundary: false,
            overhang: false,
            bridge: false,
            scarf_seam: true,
            object: None,
            overhang_ratio: 0.0,
            point_overhang: Vec::new(),
            point_widths_mm: Vec::new(),
            point_z_mm: Vec::new(),
        };
        let mut aligned = make();
        place_contour_seam(
            &mut aligned,
            SeamPosition::Aligned,
            [0.0, 0.0],
            [6.5, 5.0],
            0.2,
            &[],
            0.5,
        );
        assert_eq!(aligned.points[0], [5.0, 5.0]);

        let mut nearest = make();
        place_contour_seam(
            &mut nearest,
            SeamPosition::Nearest,
            [8.0, 5.0],
            [0.0, 0.0],
            0.2,
            &[],
            0.5,
        );
        assert_eq!(nearest.points[0], [5.0, 5.0]);

        // Rear stays purely on max Y regardless of corner concavities.
        let mut rear = make();
        place_contour_seam(
            &mut rear,
            SeamPosition::Rear,
            [0.0, 0.0],
            [0.0, 0.0],
            0.2,
            &[],
            0.5,
        );
        assert_eq!(rear.points[0][1], 10.0);
    }

    #[test]
    fn per_role_extrusion_widths_apply_on_upper_layers_only() {
        let layers = vec![
            square_layer_size(0.2, 20.0),
            square_layer_size(0.4, 20.0),
            square_layer_size(0.6, 20.0),
            square_layer_size(0.8, 20.0),
        ];
        let mut s = settings();
        s.first_layer_width_mm = 0.55;
        s.outer_wall_width_mm = Some(0.42);
        s.inner_wall_width_mm = Some(0.50);
        s.infill_width_mm = Some(0.60);
        s.top_surface_width_mm = Some(0.38);
        s.perimeters = 2;
        s.top_solid_layers = 1;
        s.bottom_solid_layers = 1;
        let planned = plan(&layers, &s, None);
        assert!(planned[0]
            .paths
            .iter()
            .all(|p| (p.width_mm - 0.55).abs() < 1e-9));
        let mid = &planned[1].paths;
        assert!(mid
            .iter()
            .filter(|p| p.role == Role::OuterPerimeter)
            .all(|p| (p.width_mm - 0.42).abs() < 1e-9));
        assert!(mid
            .iter()
            .filter(|p| p.role == Role::InnerPerimeter)
            .all(|p| (p.width_mm - 0.50).abs() < 1e-9));
        assert!(mid
            .iter()
            .filter(|p| p.role == Role::SparseInfill)
            .all(|p| (p.width_mm - 0.60).abs() < 1e-9));
        let top = &planned[3].paths;
        assert!(top
            .iter()
            .filter(|p| p.role == Role::SolidInfill)
            .any(|p| (p.width_mm - 0.38).abs() < 1e-9));
    }

    #[test]
    fn painted_seam_prefer_and_block_move_the_outer_seam() {
        let layers = vec![square_layer_size(0.2, 10.0)];
        let settings = settings();
        let prefer_right = PaintedFace {
            triangle: [[10.0, -10.0, 0.0], [10.0, 10.0, 0.0], [10.0, 10.0, 0.4]],
            kind: PaintKind::SeamPrefer,
        };
        let planned = plan_with_paint(&layers, &settings, None, Some(&[prefer_right]));
        let seam = planned[0]
            .paths
            .iter()
            .find(|path| path.role == Role::OuterPerimeter)
            .expect("an outer perimeter path");
        assert!(
            seam.points[0][0] > 9.0,
            "seam should move to the painted right side: {:?}",
            seam.points[0]
        );

        let block_left = PaintedFace {
            triangle: [[-10.0, -10.0, 0.0], [-10.0, 10.0, 0.0], [-10.0, 10.0, 0.4]],
            kind: PaintKind::SeamBlock,
        };
        let planned = plan_with_paint(&layers, &settings, None, Some(&[block_left]));
        let seam = planned[0]
            .paths
            .iter()
            .find(|path| path.role == Role::OuterPerimeter)
            .expect("an outer perimeter path");
        assert!(
            seam.points[0][0] > 9.0,
            "seam should avoid the blocked left side: {:?}",
            seam.points[0]
        );
    }

    #[test]
    fn arachne_recovers_a_thin_elongated_wall_with_variable_width() {
        let shapes = normalize(&[vec![[-5.0, -0.18], [5.0, -0.18], [5.0, 0.18], [-5.0, 0.18]]]);
        let recovered = narrow_wall_centerlines(&shapes[0], 0.4, 0.45, 0.26, 0.54).unwrap();
        assert_eq!(recovered.len(), 1);
        let path = &recovered[0];
        assert!(!path.closed);
        assert!(path.points.len() > 10);
        assert_eq!(path.points.len(), path.point_widths_mm.len());
        assert!(path
            .points
            .windows(2)
            .all(|pair| geom::distance(pair[0], pair[1]) > 1e-9));
        assert!(path
            .point_widths_mm
            .iter()
            .all(|width| (0.35..=0.37).contains(width)));
        assert!(path
            .points
            .iter()
            .all(|point| geom::point_in_shapes(*point, &shapes)));
        let nominal_plus =
            normalize(&[vec![[-5.0, -0.25], [5.0, -0.25], [5.0, 0.25], [-5.0, 0.25]]]);
        let wider_than_nominal =
            narrow_wall_centerlines(&nominal_plus[0], 0.4, 0.45, 0.26, 0.54).unwrap();
        assert_eq!(wider_than_nominal.len(), 1);
        assert!(wider_than_nominal[0]
            .point_widths_mm
            .iter()
            .all(|width| (0.49..=0.51).contains(width)));
        let double_wall =
            normalize(&[vec![[-5.0, -0.35], [5.0, -0.35], [5.0, 0.35], [-5.0, 0.35]]]);
        let recovered_double =
            narrow_wall_centerlines(&double_wall[0], 0.4, 0.45, 0.26, 0.54).unwrap();
        assert_eq!(recovered_double.len(), 2);
        for path in &recovered_double {
            assert!(path
                .point_widths_mm
                .iter()
                .all(|width| (0.34..=0.36).contains(width)));
            assert!(path
                .points
                .iter()
                .all(|point| geom::point_in_shapes(*point, &double_wall)));
        }
        let layer = RawLayer {
            z: 0.2,
            shapes: double_wall,
            open_chains: 0,
        };
        let mut arachne = settings();
        arachne.arachne = true;
        let planned = plan(&[layer], &arachne, None);
        let planned_variable_paths: Vec<_> = planned[0]
            .paths
            .iter()
            .filter(|path| path.role == Role::OuterPerimeter && !path.point_widths_mm.is_empty())
            .collect();
        assert_eq!(planned_variable_paths.len(), 2);
        assert!(planned_variable_paths.iter().all(|path| !path.closed));
        let layer = RawLayer {
            z: 0.2,
            shapes: shapes.clone(),
            open_chains: 0,
        };
        let mut arachne = settings();
        arachne.arachne = true;
        let planned = plan(&[layer], &arachne, None);
        assert!(planned[0].paths.iter().any(|candidate| {
            candidate.role == Role::OuterPerimeter
                && !candidate.closed
                && candidate.point_widths_mm.len() > 10
        }));
        assert!(planned[0]
            .paths
            .iter()
            .filter(|candidate| candidate.role == Role::OuterPerimeter)
            .all(|candidate| !candidate.closed));

        let tapered = normalize(&[vec![[-5.0, -0.14], [5.0, -0.21], [5.0, 0.21], [-5.0, 0.14]]]);
        let transition = narrow_wall_centerlines(&tapered[0], 0.4, 0.45, 0.26, 0.54).unwrap();
        assert_eq!(transition.len(), 1);
        let transition = &transition[0];
        let min = transition
            .point_widths_mm
            .iter()
            .copied()
            .fold(f64::INFINITY, f64::min);
        let max = transition
            .point_widths_mm
            .iter()
            .copied()
            .fold(f64::NEG_INFINITY, f64::max);
        assert!(
            min < 0.30 && max > 0.40,
            "width transition {min:.3}..{max:.3}"
        );

        let too_narrow_at_tip =
            normalize(&[vec![[-5.0, -0.08], [5.0, -0.21], [5.0, 0.21], [-5.0, 0.08]]]);
        assert!(narrow_wall_centerlines(&too_narrow_at_tip[0], 0.4, 0.45, 0.26, 0.54).is_none());

        // A wall that widens past one bead grows a second bead instead of falling back to
        // classic insets. That is the smooth bead-count transition.
        let too_wide_at_tip =
            normalize(&[vec![[-5.0, -0.2], [5.0, -0.35], [5.0, 0.35], [-5.0, 0.2]]]);
        let widened = narrow_wall_centerlines(&too_wide_at_tip[0], 0.4, 0.45, 0.26, 0.54)
            .expect("a widening wall keeps its first bead and adds a second");
        assert_eq!(widened.len(), 2, "one bead at the tip, two at the wide end");
        assert!(
            widened[1].points.len() < widened[0].points.len(),
            "the second bead starts where the wall is wide enough"
        );
    }

    #[test]
    fn arachne_falls_back_when_a_branch_narrows_below_one_bead() {
        let shapes = normalize(&[vec![
            [-0.2, -5.0],
            [0.2, -5.0],
            [0.2, 0.0],
            [2.0, 4.0],
            [1.65, 4.2],
            [0.0, 1.0],
            [-1.65, 4.2],
            [-2.0, 4.0],
            [-0.2, 0.0],
        ]]);
        let layer = RawLayer {
            z: 0.2,
            shapes: shapes.clone(),
            open_chains: 0,
        };
        let mut arachne = settings();
        arachne.arachne = true;
        // The Y junction needs two beads at its widest, but each arm narrows below the
        // 0.26 mm bead floor. Splitting the path would leave an unprinted gap, so the
        // whole feature must stay on classic insets.
        let planned = plan(&[layer], &arachne, None);
        let variable: Vec<_> = planned[0]
            .paths
            .iter()
            .filter(|path| path.role == Role::OuterPerimeter && !path.point_widths_mm.is_empty())
            .collect();
        assert!(variable.is_empty());
        assert!(planned[0]
            .paths
            .iter()
            .any(|path| path.role == Role::OuterPerimeter
                && path.closed
                && path.point_widths_mm.is_empty()));
    }

    #[test]
    fn arachne_recovers_multiple_stable_intervals_around_holes() {
        let shapes = normalize(&[
            vec![[-10.0, -2.1], [10.0, -2.1], [10.0, 2.1], [-10.0, 2.1]],
            vec![[-9.99, -1.2], [-9.99, -0.5], [9.99, -0.5], [9.99, -1.2]],
            vec![[-9.99, 0.5], [-9.99, 1.2], [9.99, 1.2], [9.99, 0.5]],
        ]);
        assert_eq!(shapes.len(), 1);
        assert_eq!(shapes[0].len(), 3);

        let paths = narrow_wall_centerlines(&shapes[0], 0.4, 0.45, 0.26, 0.54).unwrap();
        assert_eq!(paths.len(), 6);
        for path in &paths {
            assert!(!path.closed);
            assert_eq!(path.points.len(), path.point_widths_mm.len());
            assert!(path
                .points
                .windows(2)
                .all(|pair| geom::distance(pair[0], pair[1]) > 1e-9));
            assert!(path
                .points
                .iter()
                .all(|point| geom::point_in_shapes(*point, &shapes)));
            assert!(path
                .point_widths_mm
                .iter()
                .all(|width| (0.44..=0.51).contains(width)));
        }
    }

    #[test]
    fn arachne_recovers_a_single_thin_annular_wall_without_filling_its_hole() {
        let shapes = normalize(&[
            vec![[-5.0, -5.0], [5.0, -5.0], [5.0, 5.0], [-5.0, 5.0]],
            vec![[-4.6, -4.6], [-4.6, 4.6], [4.6, 4.6], [4.6, -4.6]],
        ]);
        assert_eq!(shapes.len(), 1);
        assert_eq!(shapes[0].len(), 2);
        let paths = narrow_ring_centerlines(&shapes[0], 0.4, 0.45, 0.26, 0.54).unwrap();
        assert_eq!(paths.len(), 1, "one hole, one loop");
        let path = &paths[0];
        assert!(path.closed);
        assert!(path.points.len() > 100);
        assert_eq!(path.points.len(), path.point_widths_mm.len());
        assert!(path
            .points
            .iter()
            .all(|point| geom::point_in_shapes(*point, &shapes)));
        assert!(path
            .point_widths_mm
            .iter()
            .all(|width| (0.39..=0.41).contains(width)));
        let layer = RawLayer {
            z: 0.2,
            shapes: shapes.clone(),
            open_chains: 0,
        };
        let mut arachne = settings();
        arachne.arachne = true;
        arachne.scarf_seams = true;
        let planned = plan(&[layer], &arachne, None);
        assert!(planned[0]
            .paths
            .iter()
            .any(|path| path.closed && !path.point_widths_mm.is_empty() && path.scarf_seam));
    }

    #[test]
    fn arachne_recovers_one_centerline_per_hole_on_a_multi_hole_wall() {
        // A two-cell lattice: a 0.4 mm wall around both cells and between them.
        let shapes = normalize(&[
            vec![[-4.4, -2.0], [4.4, -2.0], [4.4, 2.0], [-4.4, 2.0]],
            vec![[-4.0, -1.6], [-0.2, -1.6], [-0.2, 1.6], [-4.0, 1.6]],
            vec![[0.2, -1.6], [4.0, -1.6], [4.0, 1.6], [0.2, 1.6]],
        ]);
        assert_eq!(shapes.len(), 1);
        assert_eq!(shapes[0].len(), 3, "outer wall and two holes");
        let paths = narrow_ring_centerlines(&shapes[0], 0.4, 0.45, 0.26, 0.54).unwrap();
        assert_eq!(paths.len(), 2, "one recovered loop per hole");
        for path in &paths {
            assert!(path.closed);
            assert_eq!(path.points.len(), path.point_widths_mm.len());
            assert!(path.points.len() > 10);
            assert!(path
                .points
                .iter()
                .all(|point| geom::point_in_shapes(*point, &shapes)));
        }
    }

    #[test]
    fn arachne_taper_drops_a_bead_instead_of_squeezing_it() {
        // A wall that narrows from 2.0 mm to 0.5 mm along X.
        let shapes = normalize(&[vec![[-5.0, -1.0], [5.0, -0.25], [5.0, 0.25], [-5.0, 1.0]]]);
        let paths = narrow_wall_centerlines(&shapes[0], 0.4, 0.45, 0.26, 0.54).unwrap();
        assert!(!paths.is_empty());
        let widest = paths.iter().map(|path| path.points.len()).max().unwrap();
        let narrowest = paths.iter().map(|path| path.points.len()).min().unwrap();
        assert!(
            widest > narrowest,
            "the narrow end must carry fewer stations than the wide end"
        );
        for path in &paths {
            assert_eq!(path.points.len(), path.point_widths_mm.len());
            assert!(
                path.point_widths_mm
                    .iter()
                    .all(|width| (0.26..=0.54).contains(width)),
                "every bead stays printable: {:?}",
                path.point_widths_mm
            );
            assert!(
                path.points
                    .windows(2)
                    .all(|pair| geom::distance(pair[0], pair[1]) > 1e-9),
                "no zero-length move"
            );
        }
    }

    #[test]
    fn arachne_output_is_deterministic() {
        let shapes = normalize(&[vec![[-5.0, -0.18], [5.0, -0.18], [5.0, 0.18], [-5.0, 0.18]]]);
        let first = narrow_wall_centerlines(&shapes[0], 0.4, 0.45, 0.26, 0.54).unwrap();
        let second = narrow_wall_centerlines(&shapes[0], 0.4, 0.45, 0.26, 0.54).unwrap();
        assert_eq!(first.len(), second.len());
        for (a, b) in first.iter().zip(second.iter()) {
            assert_eq!(a.points, b.points);
            assert_eq!(a.point_widths_mm, b.point_widths_mm);
        }
    }

    #[test]
    fn chained_scanlines_connect_directly_without_backtracking() {
        // Two parallel lines one millimetre apart, the second running back the other way.
        // They chain into one path directly from end-to-start with zero backtracking.
        let region = square_layer(0.2).shapes;
        let segments = vec![([-5.0, 5.0], [10.0, 5.0]), ([10.0, 4.0], [-5.0, 4.0])];
        let paths = chain_segments(segments, &region, 0.45, 1.0);
        assert_eq!(paths.len(), 1, "consecutive lines must chain");
        let path = &paths[0];
        assert_eq!(path.len(), 4, "{path:?}");
        assert!((path[0][0] + 5.0).abs() < 1e-9, "{path:?}");
        assert!((path[1][0] - 10.0).abs() < 1e-9, "{path:?}");
        assert!((path[2][0] - 10.0).abs() < 1e-9, "{path:?}");
        assert!((path[3][0] + 5.0).abs() < 1e-9, "{path:?}");
        assert!((path[1][1] - 5.0).abs() < 1e-9, "{path:?}");
        assert!((path[2][1] - 4.0).abs() < 1e-9, "{path:?}");
    }

    #[test]
    fn planned_infill_stays_strictly_inside_the_innermost_wall_centerline() {
        // 10 layers with 3 bottom + 3 top solid leaves indices 3..=6 sparse.
        let layers: Vec<RawLayer> = (1..=10).map(|i| square_layer(0.2 * i as f64)).collect();
        let planned = plan(&layers, &settings(), None);
        let infill = planned[5]
            .paths
            .iter()
            .find(|p| p.role == Role::SparseInfill)
            .expect("sparse infill path");
        assert!(infill.points.len() > 2, "infill must be chained");
        // Innermost perimeter centerline for 3 perimeters at width 0.45, layer_h 0.2:
        // bead_spacing = 0.45 - 0.2 * (1 - pi/4), innermost_wall = 0.225 + 2 * bead_spacing.
        // Infill region stays strictly inside innermost_wall (no centerline collision).
        let bead_spacing = 0.45 - 0.2 * (1.0 - std::f64::consts::FRAC_PI_4);
        let innermost_wall_edge = 10.0 - (0.45 * 0.5 + 2.0 * bead_spacing);
        for pt in &infill.points {
            assert!(
                pt[0].abs() < innermost_wall_edge && pt[1].abs() < innermost_wall_edge,
                "infill point {pt:?} collides with innermost wall edge {innermost_wall_edge}"
            );
        }
    }

    #[test]
    fn the_roof_keeps_half_a_bead_clear_of_the_model() {
        // A wall stands on the roof plane beside a free overhang edge. The roof may reach
        // the free edge, but its beads must not be printed into the wall.
        let wall = normalize(&[vec![[0.0, 0.0], [4.0, 0.0], [4.0, 10.0], [0.0, 10.0]]]);
        let overhang = normalize(&[vec![[-3.0, 0.0], [0.0, 0.0], [0.0, 10.0], [-3.0, 10.0]]]);
        let support = SupportRegions {
            body: vec![Vec::new()],
            interface: vec![overhang],
        };
        let layer = RawLayer {
            z: 0.2,
            shapes: wall.clone(),
            open_chains: 0,
        };
        let settings = settings();
        let width = settings.width_mm;
        let planned = plan(&[layer], &settings, Some(&support));
        let paths: Vec<&PlannedPath> = planned[0]
            .paths
            .iter()
            .filter(|path| path.role == Role::SupportInterface)
            .collect();
        assert!(!paths.is_empty(), "the overhang needs a roof");
        let clear = crate::geom::outset(&wall, width * 0.5 - 0.01);
        let mut reaches_free_edge = false;
        for path in &paths {
            for point in &path.points {
                assert!(
                    !crate::geom::point_in_shapes(*point, &clear),
                    "a bead would touch the wall at {point:?}"
                );
                if point[0] < -3.0 + width * 0.1 + 1e-3 {
                    reaches_free_edge = true;
                }
            }
        }
        assert!(
            reaches_free_edge,
            "the roof must reach the overhang's free edge"
        );
    }

    #[test]
    fn a_strip_beside_the_model_gets_no_line_that_touches_it() {
        // A 0.2 mm strip stands beside a wall on the roof plane. No line down its middle
        // can keep a bead clear of the wall, so the strip gets nothing; a 0.7 mm strip is
        // wide enough to hold scanlines. Scanlines themselves keep only half a bead from
        // the wall (the entry above); the extra clearance is for strip lines only.
        let wall = normalize(&[vec![[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0]]]);
        let thin = normalize(&[vec![[10.0, 0.0], [10.2, 0.0], [10.2, 10.0], [10.0, 10.0]]]);
        let wide = normalize(&[vec![[10.0, 0.0], [10.7, 0.0], [10.7, 10.0], [10.0, 10.0]]]);
        let settings = settings();
        for (island, is_wide) in [(thin, false), (wide, true)] {
            let support = SupportRegions {
                body: vec![Vec::new()],
                interface: vec![island],
            };
            let layer = RawLayer {
                z: 0.2,
                shapes: wall.clone(),
                open_chains: 0,
            };
            let planned = plan(&[layer], &settings, Some(&support));
            let iface: Vec<&PlannedPath> = planned[0]
                .paths
                .iter()
                .filter(|path| path.role == Role::SupportInterface)
                .collect();
            if is_wide {
                assert!(!iface.is_empty(), "a wide strip needs interface paths");
            } else {
                for path in &iface {
                    for (i, pt) in path.points.iter().enumerate() {
                        let w = path
                            .point_widths_mm
                            .get(i)
                            .copied()
                            .unwrap_or(path.width_mm);
                        assert!(
                            pt[0] - w * 0.5 >= 10.0 + 0.049,
                            "strip bead at {pt:?} (w={w}) encroached on wall at x=10.0"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn a_strip_just_under_two_beads_gets_covered() {
        // A 0.2 x 4 mm strip used to lose 0.16 mm on each side and print nothing. It now
        // keeps a thin band, and the scanlines that cross it must cover a good part of its
        // length, not one stray stub.
        let strip = normalize(&[vec![[-2.0, -0.1], [2.0, -0.1], [2.0, 0.1], [-2.0, 0.1]]]);
        let support = SupportRegions {
            body: vec![Vec::new()],
            interface: vec![strip.clone()],
        };
        let layer = RawLayer {
            z: 0.2,
            shapes: Vec::new(),
            open_chains: 0,
        };
        let planned = plan(&[layer], &settings(), Some(&support));
        let paths: Vec<&PlannedPath> = planned[0]
            .paths
            .iter()
            .filter(|path| path.role == Role::SupportInterface)
            .collect();
        assert!(!paths.is_empty(), "the strip needs a bead");
        let inside = |point: &Point| crate::geom::point_in_shapes(*point, &strip);
        let mut length = 0.0;
        for path in &paths {
            for pair in path.points.windows(2) {
                if inside(&pair[0]) && inside(&pair[1]) {
                    length += geom::distance(pair[0], pair[1]);
                }
            }
        }
        assert!(
            length > 1.5,
            "the strip is mostly bare, only {length} mm of bead in it"
        );
    }

    #[test]
    fn the_interface_fill_checks_each_island_against_its_scanlines() {
        // The 0.1 line-width inset erases this 0.09 x 10 mm strip, so no scanline fits in
        // it and the strip gets one chord. The old test only asked whether the inset left
        // area of the island and skipped it when it did not.
        let strip = normalize(&[vec![[-2.09, 0.0], [-2.0, 0.0], [-2.0, 10.0], [-2.09, 10.0]]]);
        // A 10 x 10 square beside it is wide enough for scanlines, and must keep only them.
        let square = normalize(&[vec![[2.0, 0.0], [12.0, 0.0], [12.0, 10.0], [2.0, 10.0]]]);
        let interface: Shapes = strip.into_iter().chain(square).collect();
        let support = SupportRegions {
            body: vec![Vec::new()],
            interface: vec![interface],
        };
        let layer = RawLayer {
            z: 0.2,
            shapes: Vec::new(),
            open_chains: 0,
        };
        let planned = plan(&[layer], &settings(), Some(&support));
        let paths: Vec<&PlannedPath> = planned[0]
            .paths
            .iter()
            .filter(|path| path.role == Role::SupportInterface)
            .collect();
        let (strip_paths, square_paths): (Vec<&PlannedPath>, Vec<&PlannedPath>) = paths
            .into_iter()
            .partition(|path| path.points.iter().all(|point| point[0] < 0.0));
        assert!(!strip_paths.is_empty(), "the strip needs a line");
        let mut strip_length = 0.0;
        for path in &strip_paths {
            for pair in path.points.windows(2) {
                strip_length += (pair[1][0] - pair[0][0]).hypot(pair[1][1] - pair[0][1]);
            }
            for point in &path.points {
                assert!(
                    (-2.09..=-2.0).contains(&point[0]),
                    "the line left the strip at {point:?}"
                );
            }
        }
        assert!(
            strip_length > 8.0,
            "the lines must run the strip, got {strip_length} mm"
        );
        let square_length: f64 = square_paths
            .iter()
            .flat_map(|path| path.points.windows(2))
            .map(|pair| (pair[1][0] - pair[0][0]).hypot(pair[1][1] - pair[0][1]))
            .sum();
        assert!(
            square_length > 50.0,
            "the square keeps its scanlines, got {square_length} mm"
        );
        for path in square_paths {
            let points = &path.points;
            let ends = (points.len() - 1, 0);
            let horizontal = (points[ends.0][1] - points[ends.1][1]).abs() < 1e-6
                && (points[ends.0][0] - points[ends.1][0]).abs() > 5.0;
            assert!(!horizontal, "the square got a centre line: {points:?}");
        }
    }

    #[test]
    fn a_long_jump_is_not_chained() {
        let region = square_layer(0.2).shapes;
        let segments = vec![([-9.0, 9.0], [9.0, 9.0]), ([9.0, -9.0], [-9.0, -9.0])];
        let paths = chain_segments(segments, &region, 0.45, 1.0);
        assert_eq!(paths.len(), 2, "an 18 mm jump must stay a travel");
    }

    #[test]
    fn every_phase_two_infill_pattern_produces_sparse_paths() {
        let layers: Vec<RawLayer> = (1..=10).map(|i| square_layer(0.2 * i as f64)).collect();
        for pattern in [
            InfillPattern::Gyroid,
            InfillPattern::AdaptiveCubic,
            InfillPattern::Lightning,
        ] {
            let mut settings = settings();
            settings.infill_pattern = pattern;
            let planned = plan(&layers, &settings, None);
            let paths: Vec<&PlannedPath> = planned[5]
                .paths
                .iter()
                .filter(|path| path.role == Role::SparseInfill)
                .collect();
            assert!(!paths.is_empty(), "{pattern:?} produced no sparse paths");
            assert!(
                paths.iter().all(|path| path.points.len() >= 2),
                "{pattern:?} produced a short path"
            );
            assert!(
                paths
                    .iter()
                    .flat_map(|path| path.points.iter())
                    .all(|point| geom::point_in_shapes(*point, &layers[5].shapes)),
                "{pattern:?} printed outside the part"
            );
        }
    }

    #[test]
    fn paths_over_a_step_are_marked_as_overhangs() {
        let layers = vec![
            square_layer_size(0.2, 10.0),
            square_layer_size(0.4, 15.0),
            square_layer_size(0.6, 15.0),
        ];
        let mut base_settings = settings();
        base_settings.scarf_seams = true;
        base_settings.seam_position = SeamPosition::Nearest;
        let planned = plan(&layers, &base_settings, None);
        assert!(
            planned[1].paths.iter().any(|path| path.overhang),
            "the wider second layer must expose an overhang"
        );
        assert!(
            planned[1]
                .paths
                .iter()
                .any(|path| path.overhang && path.role == Role::OuterPerimeter),
            "the overhang's outer wall must be marked"
        );
        assert!(
            !planned[2].paths.iter().any(|path| path.overhang),
            "a layer that matches the one below has no overhang"
        );
        let mut alternate = base_settings;
        alternate.reverse_on_odd_overhangs = true;
        let reversed = plan(&layers, &alternate, None);
        let original_wall = planned[1]
            .paths
            .iter()
            .find(|path| path.overhang && path.role == Role::OuterPerimeter)
            .unwrap();
        let reversed_wall = reversed[1]
            .paths
            .iter()
            .find(|path| path.overhang && path.role == Role::OuterPerimeter)
            .unwrap();
        assert_eq!(
            reversed_wall.points,
            std::iter::once(original_wall.points[0])
                .chain(original_wall.points[1..].iter().rev().copied())
                .collect::<Vec<_>>()
        );
        assert_eq!(reversed_wall.points[0], original_wall.points[0]);
    }

    #[test]
    fn support_interface_uses_its_own_dense_role() {
        // The model sits away from the roof, so the roof keeps its area; a roof drawn on
        // top of the model would leave nothing to print. The wall-zone rule is covered by
        // `a_strip_beside_the_model_gets_no_line_that_touches_it`.
        let layer = square_layer(0.2);
        let roof = normalize(&[vec![[10.0, 0.0], [14.0, 0.0], [14.0, 10.0], [10.0, 10.0]]]);
        let support = SupportRegions {
            body: vec![layer.shapes.clone()],
            interface: vec![roof],
        };
        let mut settings = settings();
        settings.support_interface_spacing_mm = 0.45;
        let planned = plan(&[layer], &settings, Some(&support));
        let interface_paths = planned[0]
            .paths
            .iter()
            .filter(|path| path.role == Role::SupportInterface)
            .count();
        let body_paths = planned[0]
            .paths
            .iter()
            .filter(|path| path.role == Role::Support)
            .count();
        assert!(interface_paths > 0, "interface role must be planned");
        assert!(body_paths > 0, "tree body role must still be planned");
    }

    #[test]
    fn lightning_keeps_support_below_the_top_band() {
        let layers: Vec<RawLayer> = (1..=20).map(|i| square_layer(0.2 * i as f64)).collect();
        let mut settings = settings();
        settings.infill_pattern = InfillPattern::Lightning;
        let planned = plan(&layers, &settings, None);
        let sparse = planned[6]
            .paths
            .iter()
            .filter(|path| path.role == Role::SparseInfill)
            .count();
        assert!(sparse > 0, "lightning must leave a support skeleton");
        let top = planned[19]
            .paths
            .iter()
            .filter(|path| path.role == Role::SolidInfill)
            .count();
        assert!(top > 0, "the top skin still needs solid infill");
    }

    #[test]
    fn perimeters_are_inside_the_outline() {
        let layers = vec![square_layer(0.2)];
        let planned = plan(&layers, &settings(), None);
        assert_eq!(planned.len(), 1);
        let outer: Vec<_> = planned[0]
            .paths
            .iter()
            .filter(|p| p.role == Role::OuterPerimeter)
            .collect();
        assert_eq!(outer.len(), 1);
        let (min, max) = geom::bounds(&[vec![outer[0].points.clone()]]).unwrap();
        assert!(min[0] > -10.0 && max[0] < 10.0);
        assert!((min[0] + 9.775).abs() < 0.05, "outer wall centreline inset");
    }

    #[test]
    fn solid_layers_get_dense_infill() {
        let layers = vec![square_layer(0.2), square_layer(0.4)];
        let planned = plan(&layers, &settings(), None);
        let solid = planned[0]
            .paths
            .iter()
            .filter(|p| p.role == Role::SolidInfill)
            .count();
        assert!(solid > 0, "bottom skin must be solid");
    }

    #[test]
    fn inner_outer_inner_prints_the_outer_wall_between_the_inner_walls() {
        let mut ordering = settings();
        ordering.wall_ordering = WallOrdering::InnerOuterInner;
        ordering.perimeters = 3;
        let planned = plan(&[square_layer(0.2)], &ordering, None);
        let walls: Vec<(Role, f64)> = planned[0]
            .paths
            .iter()
            .filter(|path| {
                matches!(path.role, Role::OuterPerimeter | Role::InnerPerimeter) && path.closed
            })
            .map(|path| {
                let reach = path
                    .points
                    .iter()
                    .map(|point| point[0].abs().max(point[1].abs()))
                    .fold(0.0, f64::max);
                (path.role, reach)
            })
            .collect();
        assert_eq!(walls.len(), 3, "three walls: {walls:?}");
        assert_eq!(walls[0].0, Role::InnerPerimeter);
        assert_eq!(walls[1].0, Role::OuterPerimeter);
        assert_eq!(walls[2].0, Role::InnerPerimeter);
        assert!(
            walls[0].1 < walls[2].1 && walls[2].1 < walls[1].1,
            "innermost, then outer, then the remaining inner wall: {walls:?}"
        );
        assert_eq!(WallOrdering::InnerOuterInner.label(), "inner-outer-inner");
    }

    #[test]
    fn solid_skin_scanlines_keep_monotonic_row_order() {
        let planned = plan(&[square_layer(0.2)], &settings(), None);
        let rows: Vec<f64> = planned[0]
            .paths
            .iter()
            .filter(|path| path.role == Role::SolidInfill)
            .flat_map(|path| path.points.windows(2))
            .filter_map(|segment| {
                let dx = segment[1][0] - segment[0][0];
                let dy = segment[1][1] - segment[0][1];
                ((dx.abs() - dy.abs()).abs() < 1e-7 && dx.abs() > 1e-7).then_some(
                    -std::f64::consts::FRAC_1_SQRT_2 * segment[0][0]
                        + std::f64::consts::FRAC_1_SQRT_2 * segment[0][1],
                )
            })
            .collect();
        assert!(
            rows.len() > 2,
            "expected multiple angled skin rows: {rows:?}"
        );
        assert!(
            rows.windows(2).all(|pair| pair[1] + 1e-8 >= pair[0]),
            "skin rows should rise in scan order: {rows:?}"
        );
    }

    #[test]
    fn infill_is_chained_into_a_few_paths() {
        let layers = vec![square_layer(0.2)];
        let planned = plan(&layers, &settings(), None);
        let infill = planned[0]
            .paths
            .iter()
            .filter(|path| path.role == Role::SolidInfill)
            .count();
        assert_eq!(infill, 1, "a solid square must chain into one infill path");
    }

    #[test]
    fn empty_layers_are_skipped() {
        let layers = vec![RawLayer {
            z: 0.2,
            shapes: Vec::new(),
            open_chains: 0,
        }];
        assert!(plan(&layers, &settings(), None).is_empty());
    }

    #[test]
    fn thickness_follows_the_previous_emitted_layer() {
        let layers = vec![
            square_layer(0.2),
            RawLayer {
                z: 0.4,
                shapes: Vec::new(),
                open_chains: 0,
            },
            square_layer(0.6),
        ];
        let planned = plan(&layers, &settings(), None);
        assert_eq!(planned.len(), 2);
        assert!((planned[0].thickness_mm - 0.2).abs() < 1e-9);
        assert!(
            (planned[1].thickness_mm - 0.4).abs() < 1e-9,
            "thickness must span from 0.2 to 0.6, not from the empty 0.4 slice"
        );
    }

    #[test]
    fn a_late_first_layer_still_uses_first_layer_settings() {
        let layers = vec![
            RawLayer {
                z: 0.2,
                shapes: Vec::new(),
                open_chains: 0,
            },
            square_layer(0.4),
        ];
        let mut settings = settings();
        settings.first_layer_width_mm = 0.6;
        let planned = plan(&layers, &settings, None);
        assert_eq!(planned.len(), 1);
        assert!((planned[0].thickness_mm - 0.4).abs() < 1e-9);
        assert!(
            planned[0]
                .paths
                .iter()
                .all(|path| (path.width_mm - 0.6).abs() < 1e-9),
            "the first printed layer must use the first-layer width"
        );
    }

    #[test]
    fn elephant_foot_compensation_insets_first_layer_only() {
        let layers = vec![square_layer(0.2), square_layer(0.4)];
        let mut s = settings();
        s.perimeters = 1;
        s.infill_density = 0.0;
        s.top_solid_layers = 0;
        s.bottom_solid_layers = 0;
        let baseline = plan(&layers, &s, None);

        s.elephant_foot_compensation_mm = 0.2;
        let compensated = plan(&layers, &s, None);

        let max_x = |layer: &PlannedLayer| -> f64 {
            layer
                .paths
                .iter()
                .filter(|p| p.role == Role::OuterPerimeter)
                .flat_map(|p| p.points.iter().map(|pt| pt[0]))
                .fold(f64::NEG_INFINITY, f64::max)
        };
        assert!((max_x(&baseline[0]) - max_x(&compensated[0]) - 0.2).abs() < 1e-3);
        assert!((max_x(&baseline[1]) - max_x(&compensated[1])).abs() < 1e-6);
    }

    #[test]
    fn xy_compensation_moves_outer_contours_and_holes_independently() {
        let layers = vec![square_with_hole_layer(0.2), square_with_hole_layer(0.4)];
        let mut s = settings();
        s.perimeters = 1;
        s.infill_density = 0.0;
        s.top_solid_layers = 0;
        s.bottom_solid_layers = 0;
        let baseline = plan(&layers, &s, None);
        let baseline_outer = outer_and_hole_extents(&baseline[0]).0;
        let baseline_hole = outer_and_hole_extents(&baseline[0]).1;

        s.xy_contour_compensation_mm = 0.5;
        let contour = plan(&layers, &s, None);
        let (contour_outer, contour_hole) = outer_and_hole_extents(&contour[0]);
        assert!((contour_outer - baseline_outer - 0.5).abs() < 1e-3);
        assert!((contour_hole - baseline_hole).abs() < 1e-3);

        s.xy_contour_compensation_mm = 0.0;
        s.xy_hole_compensation_mm = 0.4;
        let larger_hole = plan(&layers, &s, None);
        let (larger_outer, larger_hole) = outer_and_hole_extents(&larger_hole[0]);
        assert!((larger_outer - baseline_outer).abs() < 1e-3);
        assert!((larger_hole - baseline_hole - 0.4).abs() < 1e-3);

        s.xy_hole_compensation_mm = -0.4;
        let smaller_hole = plan(&layers, &s, None);
        let (smaller_outer, smaller_hole) = outer_and_hole_extents(&smaller_hole[0]);
        assert!((smaller_outer - baseline_outer).abs() < 1e-3);
        assert!((smaller_hole - baseline_hole + 0.4).abs() < 1e-3);
    }

    #[test]
    fn elephant_foot_compensation_expands_first_layer_holes_only() {
        let layers = vec![square_with_hole_layer(0.2), square_with_hole_layer(0.4)];
        let mut s = settings();
        s.perimeters = 1;
        s.infill_density = 0.0;
        s.top_solid_layers = 0;
        s.bottom_solid_layers = 0;
        let baseline = plan(&layers, &s, None);

        s.elephant_foot_compensation_mm = 0.2;
        let compensated = plan(&layers, &s, None);
        let baseline_hole = outer_and_hole_extents(&baseline[0]).1;
        let first_hole = outer_and_hole_extents(&compensated[0]).1;
        let second_hole = outer_and_hole_extents(&compensated[1]).1;
        assert!((first_hole - baseline_hole - 0.2).abs() < 1e-3);
        assert!((second_hole - baseline_hole).abs() < 1e-6);
    }

    #[test]
    fn extra_perimeters_on_overhangs_adds_backing_ring() {
        let sized_square = |z: f64, half: f64| RawLayer {
            z,
            shapes: geom::normalize(&[vec![
                [-half, -half],
                [half, -half],
                [half, half],
                [-half, half],
            ]]),
            open_chains: 0,
        };
        let layers = vec![
            sized_square(0.2, 5.0),
            sized_square(0.4, 10.0),
            sized_square(0.6, 10.0),
        ];
        let mut s = settings();
        s.perimeters = 2;
        s.infill_density = 0.0;
        s.top_solid_layers = 0;
        s.bottom_solid_layers = 0;
        s.extra_perimeters_on_overhangs = true;

        let planned = plan(&layers, &s, None);
        let inner_count = |layer: &PlannedLayer| {
            layer
                .paths
                .iter()
                .filter(|p| p.role == Role::InnerPerimeter)
                .count()
        };
        assert_eq!(inner_count(&planned[0]), 1, "layer 0 has no overhang");
        assert_eq!(
            inner_count(&planned[1]),
            2,
            "overhanging layer gets +1 inner ring"
        );
        assert_eq!(
            inner_count(&planned[2]),
            1,
            "matching layer above has no overhang"
        );
    }

    #[test]
    fn arachne_variable_width_populates_point_widths_on_thin_wall() {
        // Tapered rectangular/trapezoidal thin bar along X (18mm long, ~1.2mm to 0.5mm wide)
        let tapered = RawLayer {
            z: 0.2,
            shapes: geom::normalize(&[vec![[0.0, -0.6], [18.0, -0.25], [18.0, 0.25], [0.0, 0.6]]]),
            open_chains: 0,
        };
        let mut s = settings();
        s.arachne = true;
        s.nozzle_diameter_mm = 0.4;
        s.min_feature_size_ratio = 0.5;
        s.max_line_width_ratio = 1.6;
        s.infill_density = 0.0;
        s.top_solid_layers = 0;
        s.bottom_solid_layers = 0;

        let planned = plan(&[tapered], &s, None);
        let var_paths: Vec<&PlannedPath> = planned[0]
            .paths
            .iter()
            .filter(|p| !p.point_widths_mm.is_empty())
            .collect();
        assert!(
            !var_paths.is_empty(),
            "expected variable-width perimeter paths"
        );
        for p in var_paths {
            assert_eq!(p.point_widths_mm.len(), p.points.len());
            for &w in &p.point_widths_mm {
                assert!((0.19..=0.75).contains(&w), "unexpected width {w}");
            }
        }
    }

    #[test]
    fn arachne_thin_wall_varies_bead_width_along_taper() {
        let wall = RawLayer {
            z: 0.2,
            shapes: geom::normalize(&[vec![[0.0, -0.7], [20.0, -0.22], [20.0, 0.22], [0.0, 0.7]]]),
            open_chains: 0,
        };
        let mut s = settings();
        s.arachne = true;
        s.nozzle_diameter_mm = 0.4;
        s.min_feature_size_ratio = 0.5;
        s.max_line_width_ratio = 1.6;
        s.infill_density = 0.0;
        s.top_solid_layers = 0;
        s.bottom_solid_layers = 0;

        let planned = plan(&[wall], &s, None);
        let var_paths: Vec<&PlannedPath> = planned[0]
            .paths
            .iter()
            .filter(|p| !p.point_widths_mm.is_empty())
            .collect();
        assert!(!var_paths.is_empty(), "expected variable-width paths");
        for p in var_paths {
            assert_eq!(p.point_widths_mm.len(), p.points.len());
            let min_w = p
                .point_widths_mm
                .iter()
                .copied()
                .fold(f64::INFINITY, f64::min);
            let max_w = p
                .point_widths_mm
                .iter()
                .copied()
                .fold(f64::NEG_INFINITY, f64::max);
            assert!(
                max_w - min_w > 0.01,
                "expected varying width along taper, got {min_w}..{max_w}"
            );
        }
    }

    #[test]
    fn auto_infill_tilts_slender_rib_along_principal_axis() {
        let theta = 30.0_f64.to_radians();
        let (c, s) = (theta.cos(), theta.sin());
        let rect = [[-20.0, -2.5], [20.0, -2.5], [20.0, 2.5], [-20.0, 2.5]];
        let rotated: Vec<Point> = rect
            .into_iter()
            .map(|[x, y]| [x * c - y * s, x * s + y * c])
            .collect();
        let shape = vec![rotated];
        let island = vec![shape.clone()];
        let metrics = analyze_island_geometry(&shape, area(&island)).unwrap();
        assert!(metrics.aspect_ratio > 3.0);
        assert!((metrics.principal_angle_rad - theta).abs() < 0.05);
        assert_eq!(
            choose_auto_island_pattern(metrics, 0.45, false),
            AutoIslandChoice::TiltedCrossHatch
        );
    }

    #[test]
    fn auto_infill_picks_gyroid_for_medium_and_cubic_for_large_bulk() {
        let med = vec![vec![[0.0, 0.0], [12.0, 0.0], [12.0, 12.0], [0.0, 12.0]]];
        let med_m = analyze_island_geometry(&med, area(std::slice::from_ref(&med))).unwrap();
        assert_eq!(
            choose_auto_island_pattern(med_m, 0.45, false),
            AutoIslandChoice::Gyroid
        );

        let big = vec![vec![[0.0, 0.0], [30.0, 0.0], [30.0, 30.0], [0.0, 30.0]]];
        let big_m = analyze_island_geometry(&big, area(std::slice::from_ref(&big))).unwrap();
        assert_eq!(
            choose_auto_island_pattern(big_m, 0.45, false),
            AutoIslandChoice::AdaptiveCubic
        );
    }

    #[test]
    fn solid_layer_gap_fill_closes_narrow_rib_between_walls() {
        let rib = RawLayer {
            z: 0.25,
            shapes: normalize(&[vec![
                [-10.0, -0.65],
                [10.0, -0.65],
                [10.0, 0.65],
                [-10.0, 0.65],
            ]]),
            open_chains: 0,
        };
        let mut s = settings();
        s.first_layer_height_mm = 0.25;
        s.first_layer_width_mm = 0.50;
        s.perimeters = 3;
        let planned = plan(&[rib], &s, None);
        let solid_fills: Vec<_> = planned[0]
            .paths
            .iter()
            .filter(|p| p.role == Role::SolidInfill)
            .collect();
        assert!(
            !solid_fills.is_empty(),
            "narrow 1.3 mm rib must emit solid gap-fill paths down the center"
        );
    }

    #[test]
    fn elephant_foot_compensation_shifts_infill_with_perimeters() {
        let layer = square_layer(0.2);
        let mut s = settings();
        s.perimeters = 1;
        s.elephant_foot_compensation_mm = 0.2;
        let planned = plan(&[layer], &s, None);
        let solid: Vec<_> = planned[0]
            .paths
            .iter()
            .filter(|p| p.role == Role::SolidInfill)
            .collect();
        assert!(!solid.is_empty());
        let max_allowed = 10.0 - 0.2 - 0.225;
        for path in solid {
            for pt in &path.points {
                assert!(
                    pt[0].abs() <= max_allowed + 1e-6 && pt[1].abs() <= max_allowed + 1e-6,
                    "solid fill point {pt:?} escaped elephant-foot compensated wall ({max_allowed})"
                );
            }
        }
    }

    #[test]
    fn skirt_prints_first_when_brim_is_off_and_skips_when_brim_is_on() {
        let layer = square_layer(0.2);
        let mut s = settings();
        s.skirt_loops = 1;
        s.skirt_distance_mm = 3.0;
        s.auto_brim_mm = 0.0;
        let planned_skirt = plan(std::slice::from_ref(&layer), &s, None);
        assert_eq!(planned_skirt[0].paths[0].role, Role::Skirt);
        let max_coord = planned_skirt[0].paths[0]
            .points
            .iter()
            .map(|p| p[0].abs().max(p[1].abs()))
            .fold(0.0_f64, f64::max);
        assert!(
            max_coord > 12.5,
            "skirt must sit outside the part, got {max_coord}"
        );

        s.auto_brim_mm = 2.0;
        let planned_brim = plan(&[layer], &s, None);
        assert!(
            planned_brim[0].paths.iter().all(|p| p.role != Role::Skirt),
            "skirt must be skipped when brim is active"
        );
        assert_eq!(planned_brim[0].paths[0].role, Role::Brim);
    }

    #[test]
    fn thick_support_trunk_gets_double_wall_and_thin_tip_stays_single_wall() {
        let circle = |r: f64| -> Vec<Point> {
            (0..64)
                .map(|i| {
                    let a = std::f64::consts::TAU * i as f64 / 64.0;
                    [r * a.cos(), r * a.sin()]
                })
                .collect()
        };
        let empty = RawLayer {
            z: 0.2,
            shapes: Vec::new(),
            open_chains: 0,
        };
        let trunk_layer = RawLayer {
            z: 0.4,
            shapes: Vec::new(),
            open_chains: 0,
        };
        let mut s = settings();
        s.skirt_loops = 0;

        let thick_support = SupportRegions {
            body: vec![vec![vec![circle(3.0)]], vec![vec![circle(3.0)]]],
            interface: vec![Vec::new(), Vec::new()],
        };
        let planned_thick = plan(
            &[empty.clone(), trunk_layer.clone()],
            &s,
            Some(&thick_support),
        );
        let thick_rings: Vec<_> = planned_thick[1]
            .paths
            .iter()
            .filter(|p| p.role == Role::Support && p.closed)
            .collect();
        assert_eq!(
            thick_rings.len(),
            2,
            "6 mm support trunk on layer 1 should print two closed walls"
        );

        let thin_support = SupportRegions {
            body: vec![vec![vec![circle(1.1)]], vec![vec![circle(1.1)]]],
            interface: vec![Vec::new(), Vec::new()],
        };
        let planned_thin = plan(&[empty, trunk_layer], &s, Some(&thin_support));
        let thin_rings: Vec<_> = planned_thin[1]
            .paths
            .iter()
            .filter(|p| p.role == Role::Support && p.closed)
            .collect();
        assert_eq!(
            thin_rings.len(),
            1,
            "2.2 mm narrow tip should stay single-walled"
        );
    }

    #[test]
    fn support_brim_keeps_clear_of_model_and_never_stacks_on_keepout() {
        let model = normalize(&[vec![
            [-10.0, -10.0],
            [0.0, -10.0],
            [0.0, 10.0],
            [-10.0, 10.0],
        ]]);
        let support_sq = normalize(&[vec![[0.8, -5.0], [10.8, -5.0], [10.8, 5.0], [0.8, 5.0]]]);
        let layer = RawLayer {
            z: 0.25,
            shapes: model,
            open_chains: 0,
        };
        let support = SupportRegions {
            body: vec![support_sq],
            interface: vec![Vec::new()],
        };
        let mut s = settings();
        s.first_layer_width_mm = 0.50;
        s.skirt_loops = 0;
        let width = s.first_layer_width_mm;

        let planned = plan(&[layer], &s, Some(&support));
        let sup_paths: Vec<_> = planned[0]
            .paths
            .iter()
            .filter(|p| p.role == Role::Support)
            .collect();
        assert!(!sup_paths.is_empty(), "expected Layer 0 support brim paths");

        let min_allowed_x = (width * 1.2).max(0.6) + width * 0.5 - 0.01;
        let mut keepout_strip_len = 0.0;
        for path in &sup_paths {
            for pt in &path.points {
                if pt[1] >= -10.5 && pt[1] <= 10.5 && pt[0] < 1.2 {
                    assert!(
                        pt[0] >= min_allowed_x,
                        "support point {pt:?} encroached on model keepout (< {min_allowed_x})"
                    );
                }
            }
            for seg in path.points.windows(2) {
                let mx = 0.5 * (seg[0][0] + seg[1][0]);
                if (0.80..=1.05).contains(&mx) {
                    keepout_strip_len += geom::distance(seg[0], seg[1]);
                }
            }
            if path.closed && path.points.len() >= 2 {
                let a = *path.points.last().unwrap();
                let b = path.points[0];
                let mx = 0.5 * (a[0] + b[0]);
                if (0.80..=1.05).contains(&mx) {
                    keepout_strip_len += geom::distance(a, b);
                }
            }
        }
        assert!(
            keepout_strip_len <= 22.0,
            "brim stacked excessively along keepout boundary: {keepout_strip_len:.1} mm"
        );
    }

    #[test]
    fn local_top_and_bottom_skins_honor_configured_solid_layer_counts() {
        let mut layers = Vec::new();
        for i in 0..20 {
            layers.push(square_layer_size(0.2 * (i + 1) as f64, 12.0));
        }
        for i in 20..35 {
            layers.push(square_layer_size(0.2 * (i + 1) as f64, 4.0));
        }
        for i in 35..45 {
            layers.push(square_layer_size(0.2 * (i + 1) as f64, 12.0));
        }
        let mut s = settings();
        s.top_solid_layers = 4;
        s.bottom_solid_layers = 3;
        s.infill_density = 0.20;
        s.perimeters = 2;

        let planned = plan(&layers, &s, None);
        let solid_count = |l: usize| {
            planned[l]
                .paths
                .iter()
                .filter(|p| p.role == Role::SolidInfill)
                .count()
        };
        let sparse_count = |l: usize| {
            planned[l]
                .paths
                .iter()
                .filter(|p| p.role == Role::SparseInfill)
                .count()
        };

        assert_eq!(
            solid_count(14),
            0,
            "layer 14 (6 layers below shelf) should stay sparse"
        );
        assert!(sparse_count(14) > 0, "layer 14 should emit sparse infill");
        for l in 16..=19 {
            assert!(
                solid_count(l) > 0,
                "local top layer {l} below shelf must emit solid skin"
            );
        }
        for l in 35..=37 {
            assert!(
                solid_count(l) > 0,
                "local bottom layer {l} above overhang ceiling must emit solid skin"
            );
        }
        assert!(
            sparse_count(39) > 0,
            "layer 39 above local bottom skin band should return to sparse infill"
        );
    }

    #[test]
    fn shallow_sloped_top_gets_multi_layer_solid_backing() {
        let mut layers = Vec::new();
        for i in 0..10 {
            layers.push(square_layer_size(0.2 * (i + 1) as f64, 12.0));
        }
        for i in 10..20 {
            let x_max = 12.0 - (i - 9) as f64 * 0.5;
            layers.push(RawLayer {
                z: 0.2 * (i + 1) as f64,
                shapes: normalize(&[vec![
                    [-12.0, -12.0],
                    [x_max, -12.0],
                    [x_max, 12.0],
                    [-12.0, 12.0],
                ]]),
                open_chains: 0,
            });
        }
        let mut s = settings();
        s.top_solid_layers = 5;
        s.bottom_solid_layers = 3;
        s.perimeters = 3;
        s.infill_density = 0.20;

        let planned = plan(&layers, &s, None);
        for (l, layer) in planned.iter().enumerate().take(16).skip(10) {
            let solid = layer
                .paths
                .iter()
                .filter(|p| p.role == Role::SolidInfill)
                .count();
            assert!(
                solid > 0,
                "shallow sloped layer {l} must receive multi-layer solid backing"
            );
        }
    }
}
