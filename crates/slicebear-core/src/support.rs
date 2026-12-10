//! Overhang classification and organic (tree) support generation.
//!
//! Classification walks the raw layer contours bottom-up: a region is "overhanging"
//! when it exists on the current layer but not on the one below, and a contiguous
//! such region narrower than [`BRIDGE_SPAN_MM`] in both X and Y is treated as a
//! printable bridge and excluded from support. Trees are grown top-down from the
//! remaining regions as tapering discs. The branches of one overhang lean toward a
//! shared gather centre with a smooth curve as they descend, so they converge into a
//! bundle of trunks that looks organic, while every tip stays under the overhang it
//! carries. A leaning disc that would enter the model backs off, then drops the lean;
//! one that still hits truncates the tree there, so a trunk rests on the model surface
//! instead of cutting through it. Each tree starts with a dense material-tuned contact
//! interface and tapers into a sparse body. Support regions are emitted per plane with
//! the model subtracted, so printed support can never overlap the part.

use crate::config::{MachineProfile, Material};
#[cfg(test)]
use crate::geom::point_in_shapes;
use crate::geom::{bounds, difference, union, Contour, Point, Shapes};
use crate::machine::Machine;
use crate::slicer::RawLayer;

/// Overhang regions narrower than this in both X and Y are bridges and do not need
/// support; anything wider in either direction is classified as an overhang.
pub const BRIDGE_SPAN_MM: f64 = 5.0;

/// Overhang regions on one layer that need support, after bridge exclusion.
#[derive(Debug, Clone, Default)]
pub struct OverhangLayer {
    pub index: usize,
    pub z: f64,
    /// Regions needing support (outer + holes, normalized winding).
    pub shapes: Shapes,
}

/// One grown tree, ready for planning.
#[derive(Debug, Clone)]
pub struct SupportTree {
    /// Per-plane stack from the interface downward: `(plane_index, radius, center)`.
    /// The first entry is the interface disc one plane below the supported surface;
    /// the last is the trunk base on the bed (or where the trunk was truncated by
    /// the model). Centres lean toward the gather centre as the stack descends.
    pub stack: Vec<(usize, f64, Point)>,
    /// The first `interface_count` stack entries are the dense contact interface.
    /// The rest are the load-bearing body and trunk.
    pub interface_count: usize,
    /// The layer index the tree's interface disc supports.
    pub top_layer: usize,
}

/// Support regions split by role. Interface layers print dense paths; body layers use
/// the sparse tree fill. Both are already subtracted from the model.
#[derive(Debug, Clone, Default)]
pub struct SupportRegions {
    pub body: Vec<Shapes>,
    pub interface: Vec<Shapes>,
}

/// Settings derived from the machine profile and the resolved material.
#[derive(Debug, Clone, Copy)]
pub struct SupportSettings {
    pub enabled: bool,
    pub bridge_span_mm: f64,
    /// Vertical clearance honoured by the interface plane: the first interface disc
    /// prints `z_gap_mm` (the material's `support_z_gap_mm`) below the supported
    /// surface, rounded down to whole layer planes.
    pub z_gap_mm: f64,
    /// Number of dense contact layers under each interface plane.
    pub interface_layers: u32,
    /// Scanline pitch for the dense contact layers, in millimetres.
    pub interface_spacing_mm: f64,
    pub layer_height_mm: f64,
    pub branch_spacing_mm: f64,
    pub trunk_diameter_mm: f64,
    pub max_tip_drift_mm: f64,
    pub clearance_mm: f64,
}

impl SupportSettings {
    pub fn from_config(
        profile: &MachineProfile,
        material: &Material,
        layer_height_mm: f64,
    ) -> Self {
        let print = &profile.print;
        SupportSettings {
            enabled: print.tree_supports,
            bridge_span_mm: BRIDGE_SPAN_MM,
            z_gap_mm: material.support_z_gap_mm.clamp(0.0, 1.0),
            interface_layers: material.support_interface_layers.clamp(1, 20),
            interface_spacing_mm: material.support_interface_spacing_mm.clamp(0.1, 5.0),
            layer_height_mm,
            branch_spacing_mm: print.tree_branch_spacing_mm,
            trunk_diameter_mm: print.tree_trunk_diameter_mm,
            max_tip_drift_mm: print.tree_max_tip_drift_mm,
            clearance_mm: print.tree_clearance_mm,
        }
    }
}

/// Which regions of `layers[index]` need support, given the layer below.
///
/// The overhang region (current layer minus the layer below) is probed on a 1 mm
/// grid; a probe cell whose model-free run stays within `bridge_span_mm` in both X
/// and Y counts as a bridge and is dropped. Surviving probes are re-unified into
/// regions, so classification is deterministic for a given slice.
pub fn classify_overhangs(layers: &[RawLayer], settings: &SupportSettings) -> Vec<OverhangLayer> {
    if layers.len() <= 1 {
        return Vec::new();
    }
    let indices: Vec<usize> = (1..layers.len()).collect();
    crate::geom::par_map(&indices, |_, &index| {
        layer_overhangs(layers, index, settings.bridge_span_mm)
    })
}

fn layer_overhangs(layers: &[RawLayer], index: usize, bridge_span_mm: f64) -> OverhangLayer {
    let mut out = OverhangLayer {
        index,
        z: layers[index].z,
        shapes: Vec::new(),
    };
    if index == 0 {
        return out;
    }
    let over = difference(&layers[index].shapes, &layers[index - 1].shapes);
    if over.is_empty() {
        return out;
    }
    let Some((min, max)) = bounds(&over) else {
        return out;
    };
    let indexed = crate::geom::IndexedShapes::build(&over);
    const PROBE: f64 = 1.0;
    let cols = (((max[0] - min[0]) / PROBE).ceil() as i64).max(1);
    let rows = (((max[1] - min[1]) / PROBE).ceil() as i64).max(1);
    let mut discs: Shapes = Vec::new();
    for row in 0..rows {
        for col in 0..cols {
            let p = [
                min[0] + (col as f64 + 0.5) * PROBE,
                min[1] + (row as f64 + 0.5) * PROBE,
            ];
            if indexed.contains(p) && needs_support(p, &indexed, bridge_span_mm) {
                discs.push(vec![circle_contour(p, PROBE)]);
            }
        }
    }
    if !discs.is_empty() {
        out.shapes = union(&discs, &[]);
    }
    out
}

/// A probe point needs support when the model-free run through it in X or in Y is
/// longer than the bridge span: narrow in both directions is a printable bridge.
fn needs_support(p: Point, region: &crate::geom::IndexedShapes, bridge_span_mm: f64) -> bool {
    let limit = bridge_span_mm + 1.0;
    let run_x = free_run(p, region, [1.0, 0.0], limit) + free_run(p, region, [-1.0, 0.0], limit);
    if run_x > bridge_span_mm {
        return true;
    }
    let run_y = free_run(p, region, [0.0, 1.0], limit) + free_run(p, region, [0.0, -1.0], limit);
    run_y > bridge_span_mm
}

/// Length of the straight run from `p` in `dir` that stays inside `region`, capped at `limit`.
fn free_run(p: Point, region: &crate::geom::IndexedShapes, dir: Point, limit: f64) -> f64 {
    let mut t = 0.0;
    let step = 0.5;
    let max_steps = ((limit / step).ceil() as usize).clamp(1, 400);
    for _ in 0..max_steps {
        let q = [p[0] + dir[0] * t, p[1] + dir[1] * t];
        if !region.contains(q) {
            return t;
        }
        t += step;
    }
    t
}

fn circle_contour(center: Point, radius: f64) -> Contour {
    const N: usize = 24;
    (0..N)
        .map(|i| {
            let theta = std::f64::consts::TAU * i as f64 / N as f64;
            [
                center[0] + radius * theta.cos(),
                center[1] + radius * theta.sin(),
            ]
        })
        .collect()
}

/// Grow tapering trees under the classified overhangs.
///
/// Seeds sit on the branch-spacing grid inside each overhang region. The possible trunks
/// sit on a coarser lattice, `4 x branch spacing` apart, and every seed leans toward the
/// nearest trunk point with a smooth curve as it descends, so a whole overhang converges
/// into a few trunks instead of a rigid grid of columns. Each tree keeps its tip under
/// the overhang it carries. The lean never exceeds the `max_tip_drift_mm` budget, and a
/// leaning disc that would enter the model backs off before the tree is cut short.
pub fn grow_trees(
    layers: &[RawLayer],
    overhangs: &[OverhangLayer],
    machine: &Machine,
    settings: &SupportSettings,
) -> Vec<SupportTree> {
    let tip_radius = (settings.trunk_diameter_mm * 0.4).max(0.6);
    let spacing = settings.branch_spacing_mm.max(0.5);
    let mut tasks: Vec<(usize, Point, Point)> = Vec::new();
    for over in overhangs {
        if over.shapes.is_empty() || over.index == 0 {
            continue;
        }
        let Some((min, max)) = bounds(&over.shapes) else {
            continue;
        };
        let indexed_over = crate::geom::IndexedShapes::build(&over.shapes);
        let cols = (((max[0] - min[0]) / spacing).ceil() as i64).max(1);
        let rows = (((max[1] - min[1]) / spacing).ceil() as i64).max(1);
        let mut seeds = Vec::new();
        for row in 0..rows {
            for col in 0..cols {
                let center = [
                    min[0] + (col as f64 + 0.5) * spacing,
                    min[1] + (row as f64 + 0.5) * spacing,
                ];
                if !indexed_over.contains(center) {
                    continue;
                }
                seeds.push(clamp_to_bed(center, machine));
            }
        }
        let gathers = gather_targets(&seeds, min, max, spacing * 4.0, machine);
        for (seed, gather) in seeds.into_iter().zip(gathers) {
            tasks.push((over.index, seed, gather));
        }
    }
    if tasks.is_empty() {
        return Vec::new();
    }
    let indexed_layers = crate::geom::par_map(layers, |_, layer| {
        crate::geom::IndexedShapes::build(&layer.shapes)
    });
    crate::geom::par_map(&tasks, |_, &(top_layer, seed, gather)| {
        grow_one(
            &indexed_layers,
            top_layer,
            seed,
            gather,
            tip_radius,
            settings,
        )
    })
}

/// Where each seed's trunk should stand: the nearest point of the coarse trunk lattice.
/// The lattice is laid over the overhang's bounding box, so a small overhang gets one
/// trunk and a wide one gets a few, and every branch in a cell fans from its tip to the
/// same trunk point. The lean is clamped later by `max_tip_drift_mm`.
fn gather_targets(
    seeds: &[Point],
    min: Point,
    max: Point,
    pitch: f64,
    machine: &Machine,
) -> Vec<Point> {
    let pitch = pitch.max(1.0);
    let mut points = Vec::new();
    let mut y = min[1] + pitch * 0.5;
    while y <= max[1] + pitch * 0.5 {
        let mut x = min[0] + pitch * 0.5;
        while x <= max[0] + pitch * 0.5 {
            points.push(clamp_to_bed([x, y], machine));
            x += pitch;
        }
        y += pitch;
    }
    if points.is_empty() {
        return seeds.to_vec();
    }
    seeds
        .iter()
        .map(|seed| {
            let mut best = points[0];
            let mut closest = f64::INFINITY;
            for point in &points {
                let distance = (point[0] - seed[0]).hypot(point[1] - seed[1]);
                if distance < closest {
                    closest = distance;
                    best = *point;
                }
            }
            best
        })
        .collect()
}

fn grow_one(
    layers: &[crate::geom::IndexedShapes],
    top_layer: usize,
    tip_center: Point,
    gather: Point,
    tip_radius: f64,
    settings: &SupportSettings,
) -> SupportTree {
    let trunk_radius = settings.trunk_diameter_mm * 0.5;
    // The interface disc prints below the overhang with the material's z gap,
    // rounded down to whole planes so the clearance is never thinner than asked.
    let gap_planes = (settings.z_gap_mm / settings.layer_height_mm.max(1e-6)).floor() as usize;
    let interface_top = top_layer.saturating_sub(1 + gap_planes);
    let mut stack = Vec::new();
    for offset in 0..settings.interface_layers as usize {
        let Some(plane) = interface_top.checked_sub(offset) else {
            break;
        };
        // The uppermost contact disc is always kept; the model subtraction removes any
        // overlap. Lower interface discs stop when they would enter the model.
        if offset > 0 && disc_hits_model(tip_center, tip_radius, &layers[plane], settings) {
            break;
        }
        stack.push((plane, tip_radius, tip_center));
    }
    let interface_count = stack.len();
    let body_start = stack
        .last()
        .map(|entry| entry.0.saturating_sub(1))
        .unwrap_or(0);
    if interface_count > 0 && stack.last().is_some_and(|entry| entry.0 > 0) {
        for plane in (0..=body_start).rev() {
            let t = (body_start - plane) as f64 / body_start.max(1) as f64;
            let radius = (tip_radius + (trunk_radius - tip_radius) * t).max(tip_radius);
            // Smooth step: the trunk stays upright right under the tip and gathers
            // toward the shared centre lower down, like a branch curving to a trunk.
            let lean = t * t * (3.0 - 2.0 * t);
            let mut landed = None;
            // A disc that would enter the model backs off from its lean first, and only
            // truncates the tree when even the straight drop hits the model.
            for factor in [1.0, 0.6, 0.3, 0.0] {
                let candidate = clamp_drift(
                    tip_center,
                    [
                        tip_center[0] + (gather[0] - tip_center[0]) * lean * factor,
                        tip_center[1] + (gather[1] - tip_center[1]) * lean * factor,
                    ],
                    settings.max_tip_drift_mm,
                );
                if !disc_hits_model(candidate, radius, &layers[plane], settings) {
                    landed = Some(candidate);
                    break;
                }
            }
            let Some(center) = landed else {
                break;
            };
            stack.push((plane, radius, center));
        }
    }
    SupportTree {
        stack,
        interface_count,
        top_layer,
    }
}

/// Keep the lateral travel from the tip within the configured budget.
fn clamp_drift(tip: Point, candidate: Point, budget: f64) -> Point {
    if !budget.is_finite() || budget <= 0.0 {
        return tip;
    }
    let dx = candidate[0] - tip[0];
    let dy = candidate[1] - tip[1];
    let distance = (dx * dx + dy * dy).sqrt();
    if distance <= budget {
        return candidate;
    }
    let scale = budget / distance;
    [tip[0] + dx * scale, tip[1] + dy * scale]
}

fn disc_hits_model(
    center: Point,
    radius: f64,
    model: &crate::geom::IndexedShapes,
    settings: &SupportSettings,
) -> bool {
    model.intersects_disc(center, radius + settings.clearance_mm)
}

/// Keep a disc centre where the machine can reach it: 0..width / 0..height on a
/// Cartesian bed, |p| <= radius on a delta.
fn clamp_to_bed(center: Point, machine: &Machine) -> Point {
    match &machine.envelope {
        crate::machine::Envelope::Box(boxed) => [
            center[0].clamp(0.0, boxed.bed_x_mm),
            center[1].clamp(0.0, boxed.bed_y_mm),
        ],
        crate::machine::Envelope::Delta(delta) => {
            let r = (center[0] * center[0] + center[1] * center[1]).sqrt();
            let limit = (delta.bed_radius_mm * 0.98).max(0.0);
            if r > limit && r > 0.0 {
                [center[0] / r * limit, center[1] / r * limit]
            } else {
                center
            }
        }
    }
}

/// Union all tree discs per plane and subtract the model, so a support region can
/// never overlap the part it serves. Returns one `Shapes` per plane index 0..count.
pub fn support_regions_per_layer(
    trees: &[SupportTree],
    layers: &[RawLayer],
    _settings: &SupportSettings,
) -> SupportRegions {
    let mut body: Vec<Shapes> = vec![Vec::new(); layers.len()];
    let mut interface: Vec<Shapes> = vec![Vec::new(); layers.len()];
    for tree in trees {
        for (position, &(plane, radius, center)) in tree.stack.iter().enumerate() {
            if plane >= body.len() {
                continue;
            }
            let target = if position < tree.interface_count {
                &mut interface[plane]
            } else {
                &mut body[plane]
            };
            target.push(vec![circle_contour(center, radius)]);
        }
    }
    let finish = |discs: &Shapes, layer: &RawLayer| -> Shapes {
        if discs.is_empty() {
            return Vec::new();
        }
        let merged = union(discs, &[]);
        difference(&merged, &layer.shapes)
    };
    let indices: Vec<usize> = (0..layers.len()).collect();
    let results = crate::geom::par_map(&indices, |_, &i| {
        (
            finish(&body[i], &layers[i]),
            finish(&interface[i], &layers[i]),
        )
    });
    let mut out_body = Vec::with_capacity(layers.len());
    let mut out_interface = Vec::with_capacity(layers.len());
    for (b, iface) in results {
        out_body.push(b);
        out_interface.push(iface);
    }
    SupportRegions {
        body: out_body,
        interface: out_interface,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geom::normalize;

    fn square_at(z: f64, half: f64) -> RawLayer {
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

    fn settings(spacing: f64) -> SupportSettings {
        SupportSettings {
            enabled: true,
            bridge_span_mm: BRIDGE_SPAN_MM,
            z_gap_mm: 0.25,
            interface_layers: 3,
            interface_spacing_mm: 0.45,
            layer_height_mm: 0.2,
            branch_spacing_mm: spacing,
            trunk_diameter_mm: 3.0,
            max_tip_drift_mm: 8.0,
            clearance_mm: 0.6,
        }
    }

    /// Ten stem layers (a 4 mm square centred on the bed) then ten cap layers
    /// covering x in [90, 112], y in [110, 130]: the cap underside except the stem
    /// footprint is a genuine overhang on layer 10 only. Coordinates are positive,
    /// as they are after plate placement in production.
    fn stem_and_cap() -> Vec<RawLayer> {
        let mut layers = Vec::new();
        for i in 0..10 {
            layers.push(square_at_xy(i as f64 * 0.2 + 0.2, 110.0, 110.0, 2.0));
        }
        for i in 10..20 {
            layers.push(RawLayer {
                z: i as f64 * 0.2 + 0.2,
                shapes: normalize(&[vec![
                    [90.0, 110.0],
                    [112.0, 110.0],
                    [112.0, 130.0],
                    [90.0, 130.0],
                ]]),
                open_chains: 0,
            });
        }
        layers
    }

    fn square_at_xy(z: f64, cx: f64, cy: f64, half: f64) -> RawLayer {
        RawLayer {
            z,
            shapes: normalize(&[vec![
                [cx - half, cy - half],
                [cx + half, cy - half],
                [cx + half, cy + half],
                [cx - half, cy + half],
            ]]),
            open_chains: 0,
        }
    }

    fn test_machine() -> Machine {
        Machine::new(crate::config::load_machine(&crate::paths::config_file("3dls.toml")).unwrap())
            .unwrap()
    }

    #[test]
    fn flat_plate_has_no_overhangs() {
        let layers: Vec<RawLayer> = (0..5)
            .map(|i| square_at(i as f64 * 0.2 + 0.2, 10.0))
            .collect();
        let overhangs = classify_overhangs(&layers, &settings(6.0));
        assert!(overhangs.iter().all(|o| o.shapes.is_empty()));
    }

    #[test]
    fn cap_overhang_is_classified_on_the_first_cap_layer_only() {
        let layers = stem_and_cap();
        let overhangs = classify_overhangs(&layers, &settings(6.0));
        for (position, over) in overhangs.iter().enumerate() {
            let expected = position + 1; // classify returns entries for indices 1..len
            if expected == 10 {
                assert!(!over.shapes.is_empty(), "layer 10 must be flagged");
            } else {
                assert!(over.shapes.is_empty(), "layer {expected} must be clean");
            }
        }
        // The flagged region covers the far side of the cap, away from the stem.
        let far = overhangs[9]
            .shapes
            .iter()
            .any(|s| bounds(std::slice::from_ref(s)).is_some_and(|(min, _)| min[0] < 95.0));
        assert!(far);
    }

    #[test]
    fn trees_reach_the_bed_and_taper() {
        let layers = stem_and_cap();
        let overhangs = classify_overhangs(&layers, &settings(6.0));
        let trees = grow_trees(&layers, &overhangs, &test_machine(), &settings(6.0));
        assert!(!trees.is_empty());
        for tree in &trees {
            assert_eq!(tree.top_layer, 10);
            let planes: Vec<usize> = tree.stack.iter().map(|s| s.0).collect();
            // Interface plane = top_layer - 1 - gap_planes; with z_gap 0.25 mm and
            // 0.2 mm layers the gap costs one extra plane, so 10 - 2 = 8.
            assert_eq!(planes.first(), Some(&8));
            for w in planes.windows(2) {
                assert!(w[0] > w[1], "stack must descend: {planes:?}");
            }
            // Radii grow monotonically downward (taper toward the trunk).
            for w in tree.stack.windows(2) {
                assert!(w[0].1 <= w[1].1 + 1e-9);
            }
        }
    }

    #[test]
    fn branches_lean_toward_their_gather_centre_within_the_budget() {
        let layers = stem_and_cap();
        let s = settings(6.0);
        let overhangs = classify_overhangs(&layers, &s);
        let trees = grow_trees(&layers, &overhangs, &test_machine(), &s);
        let leaning: Vec<&SupportTree> = trees.iter().filter(|tree| tree.stack.len() > 1).collect();
        assert!(leaning.len() > 1, "need several branches");
        for tree in &leaning {
            let tip = tree.stack[0].2;
            let base = tree.stack.last().unwrap().2;
            let drift = (base[0] - tip[0]).hypot(base[1] - tip[1]);
            assert!(
                drift <= s.max_tip_drift_mm + 1e-6,
                "a branch drifted {drift} mm, budget {}",
                s.max_tip_drift_mm
            );
            // The tip stays under the overhang it carries.
            assert!(point_in_shapes(tip, &overhangs[9].shapes));
        }
        // The branches gather on the coarse trunk lattice. This 22 x 20 mm cap has one
        // trunk cell, so every base moves inward and the trunks end up close together.
        let span = |pick: fn(&SupportTree) -> Point, axis: usize| {
            let (min, max) =
                leaning
                    .iter()
                    .fold((f64::INFINITY, f64::NEG_INFINITY), |(min, max), tree| {
                        let value = pick(tree)[axis];
                        (min.min(value), max.max(value))
                    });
            max - min
        };
        for axis in 0..2 {
            let tips = span(|tree| tree.stack[0].2, axis);
            let bases = span(|tree| tree.stack.last().unwrap().2, axis);
            assert!(
                bases < tips,
                "axis {axis}: tips {tips} mm, bases {bases} mm"
            );
            assert!(bases <= 20.0, "axis {axis}: bases spread {bases} mm");
        }
    }

    #[test]
    fn a_zero_drift_budget_keeps_the_trunks_straight() {
        let layers = stem_and_cap();
        let mut s = settings(6.0);
        s.max_tip_drift_mm = 0.0;
        let overhangs = classify_overhangs(&layers, &s);
        let trees = grow_trees(&layers, &overhangs, &test_machine(), &s);
        assert!(!trees.is_empty());
        for tree in &trees {
            let tip = tree.stack[0].2;
            for (_, _, centre) in &tree.stack {
                assert!((centre[0] - tip[0]).abs() < 1e-9);
                assert!((centre[1] - tip[1]).abs() < 1e-9);
            }
        }
    }

    #[test]
    fn support_regions_never_overlap_the_model() {
        let layers = stem_and_cap();
        let overhangs = classify_overhangs(&layers, &settings(6.0));
        let s = settings(6.0);
        let trees = grow_trees(&layers, &overhangs, &test_machine(), &s);
        let regions = support_regions_per_layer(&trees, &layers, &s);
        assert_eq!(regions.body.len(), layers.len());
        assert_eq!(regions.interface.len(), layers.len());
        // No support above the interface plane: the cap layers carry themselves.
        assert!(regions.interface[10..].iter().all(|r| r.is_empty()));
        // Some support was actually generated below the cap.
        assert!(regions.body[..10].iter().any(|r| !r.is_empty()));
        for (index, layer) in layers.iter().enumerate() {
            for region in [&regions.body[index], &regions.interface[index]] {
                // Overlap measured by area: intersecting the support region with the
                // model must yield essentially nothing (boundary-touching vertices are
                // fine; overlap area is what would print badly).
                let overlap = crate::geom::overlay(
                    region,
                    &layer.shapes,
                    i_overlay::core::overlay_rule::OverlayRule::Intersect,
                );
                let overlap_area = crate::geom::area(&overlap);
                assert!(
                    overlap_area < 1e-3,
                    "support overlaps the model by {overlap_area:.4} mm2 at layer {index}"
                );
            }
        }
    }

    #[test]
    fn material_interface_layers_are_separate_from_the_body() {
        let layers = stem_and_cap();
        let mut s = settings(6.0);
        s.interface_layers = 2;
        s.interface_spacing_mm = 0.4;
        let overhangs = classify_overhangs(&layers, &s);
        let trees = grow_trees(&layers, &overhangs, &test_machine(), &s);
        assert!(!trees.is_empty());
        let tree = trees
            .iter()
            .max_by_key(|tree| tree.interface_count)
            .expect("at least one tree");
        assert_eq!(tree.interface_count, 2);
        assert_eq!(tree.stack[0].0, 8);
        assert_eq!(tree.stack[1].0, 7);
        assert_eq!(tree.stack[2].0, 6);
        assert!(trees
            .iter()
            .all(|tree| tree.interface_count <= settings(6.0).interface_layers as usize));
        let regions = support_regions_per_layer(&trees, &layers, &s);
        assert!(regions.interface[8].iter().flat_map(|s| s.iter()).count() > 0);
        assert!(regions.interface[7].iter().flat_map(|s| s.iter()).count() > 0);
        assert!(regions.interface[6].iter().flat_map(|s| s.iter()).count() == 0);
        assert!(regions.body[6].iter().flat_map(|s| s.iter()).count() > 0);
    }

    #[test]
    fn narrow_ledges_are_bridges_and_get_no_support() {
        // A 3 mm x 4 mm ledge on a wide plate: within the bridge span both ways.
        let mut layers = Vec::new();
        let plate = normalize(&[vec![
            [-20.0, -20.0],
            [20.0, -20.0],
            [20.0, 20.0],
            [-20.0, 20.0],
        ]]);
        for i in 0..6 {
            let shapes = if i >= 3 {
                let ledge = normalize(&[vec![
                    [-23.0, -2.0],
                    [-20.0, -2.0],
                    [-20.0, 2.0],
                    [-23.0, 2.0],
                ]]);
                union(&plate, &ledge)
            } else {
                plate.clone()
            };
            layers.push(RawLayer {
                z: i as f64 * 0.2 + 0.2,
                shapes,
                open_chains: 0,
            });
        }
        let overhangs = classify_overhangs(&layers, &settings(6.0));
        assert!(overhangs.iter().all(|o| o.shapes.is_empty()));
    }
}
