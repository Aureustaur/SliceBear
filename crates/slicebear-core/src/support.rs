//! Overhang classification and organic (tree) support generation.
//!
//! Classification walks the raw layer contours bottom-up: a region is "overhanging"
//! when it exists on the current layer but not on the one below, and a contiguous
//! such region narrower than [`BRIDGE_SPAN_MM`] in both X and Y is treated as a
//! printable bridge and excluded from support. Trees are grown top-down from the
//! remaining regions as tapering discs: a branch starts as a thin tip under the overhang
//! and its trunk widens toward the bed. The branches of one overhang lean toward a
//! shared gather centre with a smooth curve as they descend, so they converge into a
//! bundle of trunks that looks organic, while every tip stays under the overhang it
//! carries. A leaning disc that would enter the model backs off, then drops the lean;
//! one that still hits truncates the tree there, so a trunk rests on the model surface
//! instead of cutting through it. A trunk that cannot reach the bed and cannot rest on the
//! part is not emitted at all, because every disc of it would hang in the air. A tree with no room
//! for a trunk is a contact pad only: it prints on the bed if it can, but never on the part,
//! unless a painted mark asks for it. Each tree starts with a dense material-tuned contact
//! interface and tapers into a sparse body. Support regions are emitted per plane with
//! the model subtracted, so printed support can never overlap the part.

use crate::config::{MachineProfile, Material};
#[cfg(test)]
use crate::geom::point_in_shapes;
use crate::geom::{
    area, bounds, clean_contour, difference, normalize, point_in_shape, union, Contour, Point,
    Shape, Shapes,
};
use crate::machine::Machine;
use crate::paint::{PaintKind, PaintedFace};
use crate::slicer::RawLayer;

/// Overhang regions narrower than this in both X and Y are bridges and do not need
/// support; anything wider in either direction is classified as an overhang.
pub const BRIDGE_SPAN_MM: f64 = 5.0;
/// Maximum radial/lateral projection of a wall-anchored lip or hose barb that prints
/// cleanly without support.
const CANTILEVER_LIMIT_MM: f64 = 1.5;

/// Overhang regions on one layer that need support, after bridge exclusion.
#[derive(Debug, Clone, Default)]
pub struct OverhangLayer {
    pub index: usize,
    pub z: f64,
    /// Regions needing support (outer + holes, normalized winding). These are the union
    /// of the probe discs, so they reach up to one probe radius past the real overhang.
    pub shapes: Shapes,
    /// Probe points that were classified as needing support. Every point lies inside the
    /// real overhang, unlike `shapes`, so trees are seeded from these.
    pub probes: Vec<Point>,
    /// A painted face requested support here, so the automatic small-island filter must
    /// not discard it.
    pub forced: bool,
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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SupportStyle {
    #[default]
    Tree,
    Snug,
}

/// Settings derived from the machine profile and the resolved material.
#[derive(Debug, Clone, Copy)]
pub struct SupportSettings {
    pub enabled: bool,
    pub style: SupportStyle,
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
    /// One printed line width, so a branch tip is never thinner than a bead.
    pub extrusion_width_mm: f64,
    pub build_plate_only: bool,
    pub min_overhang_area_mm2: f64,
    pub critical_overhang_deg: f64,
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
            style: match print.support_style.as_str() {
                "snug" => SupportStyle::Snug,
                _ => SupportStyle::Tree,
            },
            build_plate_only: print.tree_build_plate_only,
            min_overhang_area_mm2: print.tree_min_overhang_area_mm2,
            critical_overhang_deg: print.critical_overhang_deg,
            bridge_span_mm: BRIDGE_SPAN_MM,
            z_gap_mm: material.support_z_gap_mm.clamp(0.0, 1.0),
            interface_layers: material.support_interface_layers.clamp(1, 20),
            interface_spacing_mm: material.support_interface_spacing_mm.clamp(0.1, 5.0),
            layer_height_mm,
            branch_spacing_mm: print.tree_branch_spacing_mm,
            trunk_diameter_mm: print.tree_trunk_diameter_mm,
            max_tip_drift_mm: print.tree_max_tip_drift_mm,
            clearance_mm: print.tree_clearance_mm,
            extrusion_width_mm: profile.machine.extrusion_width_mm,
        }
    }
}

/// Which regions of `layers[index]` need support, given the layer below.
///
/// The overhang region (current layer minus the layer below) is probed on a 0.75 mm
/// grid; a probe cell whose model-free run stays within `bridge_span_mm` in both X
/// and Y counts as a bridge and is dropped, and so is a probe that already has model on
/// the plane where its support would stand. Surviving probes are re-unified into regions,
/// so classification is deterministic for a given slice.
pub fn classify_overhangs(layers: &[RawLayer], settings: &SupportSettings) -> Vec<OverhangLayer> {
    if layers.len() <= 1 {
        return Vec::new();
    }
    let gap_planes = (settings.z_gap_mm / settings.layer_height_mm.max(1e-6)).floor() as usize;
    let indices: Vec<usize> = (1..layers.len()).collect();
    // The new material of every layer, so a step can be compared with the steps just above
    // it: a dome adds a thin band layer after layer, and a single step does not.
    let tan_crit = settings
        .critical_overhang_deg
        .clamp(1.0, 89.0)
        .to_radians()
        .tan();
    let raw_steps: Vec<Shapes> = crate::geom::par_map(&indices, |_, &index| {
        difference(&layers[index].shapes, &layers[index - 1].shapes)
    });
    let steep_steps: Vec<Shapes> = crate::geom::par_map(&indices, |_, &index| {
        let dz_prev = (layers[index].z - layers[index - 1].z).max(0.0);
        let allowed = if dz_prev > 1e-6 && !layers[index - 1].shapes.is_empty() {
            crate::geom::outset(&layers[index - 1].shapes, dz_prev * tan_crit + 0.005)
        } else {
            layers[index - 1].shapes.clone()
        };
        difference(&layers[index].shapes, &allowed)
    });
    crate::geom::par_map(&indices, |_, &index| {
        let mut over = layer_overhangs(
            layers,
            &raw_steps,
            &steep_steps,
            index,
            settings.bridge_span_mm,
            gap_planes,
            tan_crit,
        );
        // The probes round the overhang out by their radius, and the rounded part reaches
        // over material that is already there on the layer below. Trim the region back to
        // the material that really appears on this layer, so the contact roof and the
        // coverage it gives are measured against the overhang itself.
        if !over.shapes.is_empty() {
            over.shapes = crate::geom::intersection(&over.shapes, &raw_steps[index - 1]);
        }
        over
    })
}

fn layer_overhangs(
    layers: &[RawLayer],
    raw_steps: &[Shapes],
    steps: &[Shapes],
    index: usize,
    bridge_span_mm: f64,
    gap_planes: usize,
    tan_crit: f64,
) -> OverhangLayer {
    let mut out = OverhangLayer {
        index,
        z: layers[index].z,
        shapes: Vec::new(),
        probes: Vec::new(),
        forced: false,
    };
    if index == 0 || layers[index].shapes.is_empty() {
        return out;
    }
    let prev = &layers[index - 1].shapes;
    let raw_immediate = &raw_steps[index - 1];
    if raw_immediate.is_empty() {
        return out;
    }
    let immediate = steps[index - 1].clone();

    // 1. Floating islands: overhang shapes completely disconnected from the previous layer
    //    always need support, even if narrower than `bridge_span_mm`.
    let indexed_prev = crate::geom::IndexedShapes::build(prev);
    let mut floating: Shapes = Vec::new();
    for shape in raw_immediate {
        let touches_prev = shape
            .iter()
            .flatten()
            .any(|&p| indexed_prev.intersects_disc(p, 0.35));
        if !touches_prev {
            floating.push(shape.clone());
        }
    }

    // 2. Steep flares across a ~1 mm vertical window (e.g. curved duct collars on 0.08 mm
    //    adaptive layers): only active on layers that are actively expanding outward.
    let z = layers[index].z;
    let mut ref_idx = index - 1;
    while ref_idx > 0 && (z - layers[ref_idx].z) < 0.9 {
        ref_idx -= 1;
    }
    let dz = (z - layers[ref_idx].z).max(0.0);
    let steep_flare = if ref_idx < index - 1 && dz >= 0.5 && !layers[ref_idx].shapes.is_empty() {
        let allowed = crate::geom::outset(&layers[ref_idx].shapes, dz * tan_crit * 1.05);
        let flare = difference(&layers[index].shapes, &allowed);
        // Keep only flare regions that actually intersect the newly expanding band.
        if flare.is_empty() {
            Vec::new()
        } else {
            let expanded_immediate = crate::geom::outset(raw_immediate, 1.0);
            crate::geom::intersection(&flare, &expanded_immediate)
        }
    } else {
        Vec::new()
    };

    let over = if steep_flare.is_empty() {
        immediate
    } else if immediate.is_empty() {
        steep_flare
    } else {
        union(&immediate, &steep_flare)
    };
    if over.is_empty() && floating.is_empty() {
        return out;
    }
    const PROBE: f64 = 0.75;
    let mut probes = Vec::new();
    for shape in &floating {
        push_shape_probes(shape, PROBE, &mut probes);
    }
    if let Some((min, max)) = bounds(&over) {
        let indexed_over = crate::geom::IndexedShapes::build(&over);
        let indexed_base =
            crate::geom::IndexedShapes::build(&layers[index.saturating_sub(8)].shapes);
        let cols = (((max[0] - min[0]) / PROBE).ceil() as i64).max(1);
        let rows = (((max[1] - min[1]) / PROBE).ceil() as i64).max(1);
        for row in 0..rows {
            for col in 0..cols {
                let p = [
                    min[0] + (col as f64 + 0.5) * PROBE,
                    min[1] + (row as f64 + 0.5) * PROBE,
                ];
                if indexed_over.contains(p)
                    && (needs_support(p, &indexed_over, &indexed_prev, bridge_span_mm)
                        || (!indexed_base.intersects_disc(p, CANTILEVER_LIMIT_MM)
                            && step_repeats(steps, index, p, bridge_span_mm)))
                {
                    probes.push(p);
                }
            }
        }
    }
    // Support can only stand where the plane under it is free. A probe that already has
    // model on the plane its disc would sit on needs none: a shallow slit, or the sliver an
    // adaptive layer leaves on a nearly flat surface, carries itself. Keeping such a probe
    // inflated the overhang and the support estimate, and the disc was subtracted to
    // nothing anyway.
    let support_plane = index.saturating_sub(1 + gap_planes);
    let indexed_support = crate::geom::IndexedShapes::build(&layers[support_plane].shapes);
    probes.retain(|p| !indexed_support.contains(*p));
    if !probes.is_empty() {
        let discs: Shapes = probes
            .iter()
            .map(|&p| vec![circle_contour(p, PROBE)])
            .collect();
        out.shapes = union(&discs, &[]);
        out.probes = probes;
    }
    out
}

/// One representative interior point per `step` cell of a shape, so a floating island
/// that the probe grid never hit still gets a tree.
fn push_shape_probes(shape: &crate::geom::Shape, step: f64, out: &mut Vec<Point>) {
    let Some((min, max)) = bounds(std::slice::from_ref(shape)) else {
        return;
    };
    let cols = (((max[0] - min[0]) / step).ceil() as i64).max(1);
    let rows = (((max[1] - min[1]) / step).ceil() as i64).max(1);
    for row in 0..rows {
        for col in 0..cols {
            let p = [
                min[0] + (col as f64 + 0.5) * step,
                min[1] + (row as f64 + 0.5) * step,
            ];
            if crate::geom::point_in_shape(p, shape) {
                out.push(p);
            }
        }
    }
}

/// Does the same spot gain new material again over the next few layers?
///
/// A dome closes its opening a little at every layer, so the thin band it adds sits within a
/// millimetre of the last one. The run test calls each such band a bridge, because a curved
/// band is short in both X and Y, and the top of the part would print on air. A single step
/// adds one band and nothing above it, so it stays a bridge.
fn step_repeats(steps: &[Shapes], index: usize, p: Point, bridge_span_mm: f64) -> bool {
    // How far up to look, how many of those layers must repeat the step, and how close the
    // next band has to be to count as the same step.
    const WINDOW: usize = 3;
    const REPEATS_NEEDED: usize = 2;
    // A step that comes back within half a bridge span is the same step again, not a
    // neighbouring feature: a stair or a dome never moves further than that per layer.
    let reach = (bridge_span_mm * 0.5).max(1.0);
    let mut repeats = 0;
    for offset in 1..=WINDOW {
        for neighbour in [index as i64 + offset as i64, index as i64 - offset as i64] {
            // `steps[plane]` holds the new material of plane `plane + 1`.
            let Some(step) = usize::try_from(neighbour - 1)
                .ok()
                .and_then(|plane| steps.get(plane))
            else {
                continue;
            };
            if step.is_empty() {
                continue;
            }
            if crate::geom::IndexedShapes::build(step).intersects_disc(p, reach) {
                repeats += 1;
                if repeats >= REPEATS_NEEDED {
                    return true;
                }
            }
        }
    }
    false
}

/// A probe point needs support when the model-free run through it in X or in Y is
/// longer than the bridge span: narrow in both directions is a printable bridge.
fn needs_support(
    p: Point,
    region: &crate::geom::IndexedShapes,
    prev: &crate::geom::IndexedShapes,
    bridge_span_mm: f64,
) -> bool {
    let limit = bridge_span_mm + 1.0;
    let (px, anc_px) = free_run_anchored(p, region, prev, [1.0, 0.0], limit);
    let (nx, anc_nx) = free_run_anchored(p, region, prev, [-1.0, 0.0], limit);
    let run_x = px + nx;
    if anc_px && anc_nx && run_x <= bridge_span_mm {
        return false;
    }
    let (py, anc_py) = free_run_anchored(p, region, prev, [0.0, 1.0], limit);
    let (ny, anc_ny) = free_run_anchored(p, region, prev, [0.0, -1.0], limit);
    let run_y = py + ny;
    if anc_py && anc_ny && run_y <= bridge_span_mm {
        return false;
    }
    // Narrow wall-hugging lips and circular hose barbs (<= CANTILEVER_LIMIT_MM radially)
    // stay self-supporting at all compass angles even when their tangent chord is long.
    if ((anc_px || anc_nx) && run_x <= CANTILEVER_LIMIT_MM)
        || ((anc_py || anc_ny) && run_y <= CANTILEVER_LIMIT_MM)
    {
        return false;
    }
    let diag = std::f64::consts::FRAC_1_SQRT_2;
    for (d1, d2) in [
        ([diag, diag], [-diag, -diag]),
        ([diag, -diag], [-diag, diag]),
    ] {
        let (a, anc_a) = free_run_anchored(p, region, prev, d1, CANTILEVER_LIMIT_MM + 0.5);
        let (b, anc_b) = free_run_anchored(p, region, prev, d2, CANTILEVER_LIMIT_MM + 0.5);
        if (anc_a || anc_b) && (a + b) <= CANTILEVER_LIMIT_MM {
            return false;
        }
    }
    if run_x > bridge_span_mm || run_y > bridge_span_mm {
        return true;
    }
    run_x.min(run_y) > CANTILEVER_LIMIT_MM
}

/// Length of the straight run from `p` in `dir` inside `region`, plus whether it exits onto `prev`.
fn free_run_anchored(
    p: Point,
    region: &crate::geom::IndexedShapes,
    prev: &crate::geom::IndexedShapes,
    dir: Point,
    limit: f64,
) -> (f64, bool) {
    let mut t = 0.0;
    let step = 0.15;
    let max_steps = ((limit / step).ceil() as usize).clamp(1, 400);
    for _ in 0..max_steps {
        let q = [p[0] + dir[0] * t, p[1] + dir[1] * t];
        if !region.contains(q) {
            return (t, prev.intersects_disc(q, 0.75));
        }
        t += step;
    }
    (t, false)
}

fn circle_contour(center: Point, radius: f64) -> Contour {
    const N: usize = 12;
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

/// Add forced support regions from painted faces. A painted triangle is projected to
/// the bed; support starts on the plane just below the lowest point of the triangle.
/// The projection covers the whole face, so a sloped paint stroke still carries a
/// stable contact footprint.
pub fn add_painted_supports(
    overhangs: &mut Vec<OverhangLayer>,
    layers: &[RawLayer],
    painted: &[PaintedFace],
) {
    for face in painted
        .iter()
        .filter(|face| face.kind == PaintKind::Support)
    {
        let Some(shape) = projected_shape(&face.triangle) else {
            continue;
        };
        let min_z = face
            .triangle
            .iter()
            .map(|point| point[2])
            .fold(f64::INFINITY, f64::min);
        let Some(index) = layers.iter().position(|layer| layer.z + 1e-9 >= min_z) else {
            continue;
        };
        if index == 0 {
            continue;
        }
        let probes = probe_shape(&shape);
        if probes.is_empty() {
            continue;
        }
        if let Some(existing) = overhangs.iter_mut().find(|over| over.index == index) {
            if existing.shapes.is_empty() {
                existing.shapes = vec![shape];
            } else {
                existing.shapes = union(&existing.shapes, std::slice::from_ref(&shape));
            }
            existing.probes.extend(probes);
            existing.forced = true;
        } else {
            overhangs.push(OverhangLayer {
                index,
                z: layers[index].z,
                shapes: vec![shape],
                probes,
                forced: true,
            });
        }
    }
    overhangs.sort_by_key(|over| over.index);
}

/// Build a blocker mask for each layer. A painted face blocks the vertical column
/// below its highest point, from the bed to that plane. Blocking below the whole face
/// means a stroke on a sloped surface cannot leave a thin support shell behind.
pub fn painted_blockers(layers: &[RawLayer], painted: &[PaintedFace]) -> Vec<Shapes> {
    let mut blockers: Vec<Shapes> = vec![Vec::new(); layers.len()];
    for face in painted.iter().filter(|face| face.kind == PaintKind::Block) {
        let Some(shape) = projected_shape(&face.triangle) else {
            continue;
        };
        let max_z = face
            .triangle
            .iter()
            .map(|point| point[2])
            .fold(f64::NEG_INFINITY, f64::max);
        let last = layers
            .iter()
            .rposition(|layer| layer.z <= max_z + 1e-9)
            .unwrap_or(0);
        for layer in blockers.iter_mut().take(last + 1) {
            layer.push(shape.clone());
        }
    }
    blockers
}

/// Remove painted blocker columns from the generated support regions.
pub fn apply_painted_blockers(regions: &mut SupportRegions, blockers: &[Shapes]) {
    for (index, block) in blockers.iter().enumerate() {
        if block.is_empty() || index >= regions.body.len() {
            continue;
        }
        let mask = union(block, &[]);
        regions.body[index] = difference(&regions.body[index], &mask);
        regions.interface[index] = difference(&regions.interface[index], &mask);
    }
}

/// Project a triangle onto the bed and return a normalized polygon with area. Vertical
/// triangles have no footprint and are ignored.
fn projected_shape(triangle: &[[f64; 3]; 3]) -> Option<Shape> {
    let contour = clean_contour(&triangle.map(|point| [point[0], point[1]]));
    if contour.len() < 3 {
        return None;
    }
    let shape = normalize(&[contour]).into_iter().next()?;
    (area(std::slice::from_ref(&shape)) > crate::geom::AREA_EPS).then_some(shape)
}

/// Interior sample points for a painted footprint: the centroid plus a coarse grid.
/// Trees need at least one probe per branch-spacing cell, and a thin painted triangle
/// may not contain a grid point.
fn probe_shape(shape: &Shape) -> Vec<Point> {
    let Some((min, max)) = bounds(std::slice::from_ref(shape)) else {
        return Vec::new();
    };
    let mut probes = Vec::new();
    if let Some(outer) = shape.first().filter(|outer| !outer.is_empty()) {
        let centroid = outer.iter().fold([0.0, 0.0], |sum, point| {
            [sum[0] + point[0], sum[1] + point[1]]
        });
        let centroid = [
            centroid[0] / outer.len() as f64,
            centroid[1] / outer.len() as f64,
        ];
        if point_in_shape(centroid, shape) {
            probes.push(centroid);
        }
    }
    const PROBE: f64 = 0.75;
    let cols = (((max[0] - min[0]) / PROBE).ceil() as i64).max(1);
    let rows = (((max[1] - min[1]) / PROBE).ceil() as i64).max(1);
    for row in 0..rows {
        for col in 0..cols {
            let point = [
                min[0] + (col as f64 + 0.5) * PROBE,
                min[1] + (row as f64 + 0.5) * PROBE,
            ];
            if point_in_shape(point, shape) {
                probes.push(point);
            }
        }
    }
    probes
}

/// Radial growth per millimetre of vertical drop (~3.7 degree half-angle).
const BRANCH_ANGLE_SLOPE: f64 = 0.065;
/// Height above the build plate over which trunk bases flare into an anchor foot.
const FOOT_FLARE_HEIGHT_MM: f64 = 4.0;

#[derive(Clone, Copy)]
struct TreeSeed {
    top_layer: usize,
    tip_center: Point,
    forced: bool,
}

#[derive(Clone)]
struct ActiveNode {
    center: Point,
    radius: f64,
    body_radius: f64,
    members: Vec<usize>,
    age: usize,
    alive: bool,
}

fn single_branch_radius(
    z_top: f64,
    z: f64,
    tip_radius: f64,
    trunk_radius: f64,
    max_single_radius: f64,
) -> f64 {
    let drop = (z_top - z).max(0.0);
    let t = (drop / z_top.max(1e-9)).clamp(0.0, 1.0);
    let linear = tip_radius + (trunk_radius - tip_radius) * t;
    let angled = (tip_radius + drop * BRANCH_ANGLE_SLOPE).min(max_single_radius);
    linear.max(angled)
}

/// Grow tapering organic trees under the classified overhangs.
///
/// Overhangs are traversed top-down so redundant seeds on nearly vertical or gently
/// sloped stacked ledges are deduplicated once a higher tree already covers the column.
/// Branches then descend plane-by-plane together: nearby tips attract toward shared
/// trunks, merge their cross-sectional areas when they meet, widen smoothly with height,
/// and flare into sturdy feet on the build plate while keeping clear of the model.
pub fn grow_trees(
    layers: &[RawLayer],
    overhangs: &[OverhangLayer],
    machine: &Machine,
    settings: &SupportSettings,
) -> Vec<SupportTree> {
    if layers.is_empty() || overhangs.is_empty() {
        return Vec::new();
    }
    let spacing = settings.branch_spacing_mm.max(0.5);
    let gap_planes = (settings.z_gap_mm / settings.layer_height_mm.max(1e-6)).floor() as usize;
    let trunk_radius = settings.trunk_diameter_mm * 0.5;
    let tip_radius = (trunk_radius * 0.35)
        .min(0.95)
        .max(settings.extrusion_width_mm)
        .min(trunk_radius);
    let max_single_radius = (trunk_radius * 1.6).max(trunk_radius);
    let max_merged_radius = (trunk_radius * 2.5).clamp(trunk_radius, 9.0);

    let indexed_layers = crate::geom::par_map(layers, |_, layer| {
        crate::geom::IndexedShapes::build(&layer.shapes)
    });
    let layer_zs: Vec<f64> = layers.iter().map(|layer| layer.z).collect();

    // Traverse overhangs highest-first so lower sloped repeats reuse higher trunks.
    let mut order: Vec<usize> = (0..overhangs.len()).collect();
    order.sort_by_key(|&idx| std::cmp::Reverse(overhangs[idx].index));

    let dedup_xy = (tip_radius * 2.5).min(spacing * 0.45).max(tip_radius * 1.5);
    let dedup_z = (spacing * 0.45).clamp(1.2, 2.5);
    let mut accepted_history: Vec<(usize, f64, Point)> = Vec::new();
    let mut seeds: Vec<TreeSeed> = Vec::new();

    for over_idx in order {
        let over = &overhangs[over_idx];
        if over.shapes.is_empty() || over.index == 0 || over.index >= layers.len() {
            continue;
        }
        let kept_shapes: Shapes = if !over.forced && settings.min_overhang_area_mm2 > 0.0 {
            over.shapes
                .iter()
                .filter(|s| {
                    crate::geom::area(std::slice::from_ref(*s)) >= settings.min_overhang_area_mm2
                })
                .cloned()
                .collect()
        } else {
            over.shapes.clone()
        };
        if kept_shapes.is_empty() {
            continue;
        }

        let body_check = over.index.saturating_sub(2 + gap_planes);
        let mut clear_probes = Vec::with_capacity(over.probes.len());
        let mut wall_probes = Vec::new();
        for &probe in &over.probes {
            let pt = clamp_to_bed(probe, machine);
            if !indexed_layers[body_check].intersects_disc(pt, tip_radius) {
                clear_probes.push(probe);
            } else {
                wall_probes.push(probe);
            }
        }
        clear_probes.extend(wall_probes);

        let mut layer_seeds: Vec<Point> = Vec::new();
        for probe in &clear_probes {
            if !over.forced
                && settings.min_overhang_area_mm2 > 0.0
                && !crate::geom::point_in_shapes(*probe, &kept_shapes)
            {
                continue;
            }
            let pt = clamp_to_bed(*probe, machine);
            if layer_seeds
                .iter()
                .any(|seed| (seed[0] - pt[0]).hypot(seed[1] - pt[1]) < spacing)
            {
                continue;
            }
            if !over.forced
                && accepted_history.iter().any(|&(hi_layer, hi_z, hi_pt)| {
                    if hi_z <= over.z || (hi_z - over.z) > dedup_z {
                        return false;
                    }
                    if (hi_pt[0] - pt[0]).hypot(hi_pt[1] - pt[1]) >= dedup_xy {
                        return false;
                    }
                    let top_check = hi_layer
                        .saturating_sub(1 + gap_planes)
                        .max(over.index)
                        .min(indexed_layers.len().saturating_sub(1));
                    let bot_check = over.index.saturating_sub(1 + gap_planes);
                    (bot_check..=top_check).all(|m| !indexed_layers[m].contains(hi_pt))
                })
            {
                continue;
            }
            layer_seeds.push(pt);
        }

        // Cover free overhang edges with greedy farthest-point sampling so curved rims
        // (such as semicircular collars) never stay cantilevered beyond `edge_cover_limit`.
        let edge_cover_limit = (spacing * 0.55).clamp(2.5, 3.3).max(tip_radius * 2.2);
        let indexed_over = crate::geom::IndexedShapes::build(&kept_shapes);
        let indexed_prev = &indexed_layers[over.index - 1];
        let bot_check = over.index.saturating_sub(1 + gap_planes);
        let free_edge_probes: Vec<(Point, bool)> = clear_probes
            .iter()
            .filter_map(|&probe| {
                if !over.forced
                    && settings.min_overhang_area_mm2 > 0.0
                    && !crate::geom::point_in_shapes(probe, &kept_shapes)
                {
                    return None;
                }
                let on_free_edge = (0..8).any(|k| {
                    let (s, c) = (std::f64::consts::TAU * k as f64 / 8.0).sin_cos();
                    let q = [probe[0] + c * 1.5, probe[1] + s * 1.5];
                    !indexed_over.contains(q) && !indexed_prev.intersects_disc(q, 0.75)
                });
                if !on_free_edge {
                    return None;
                }
                let pt = clamp_to_bed(probe, machine);
                let is_clear = !indexed_layers[body_check].intersects_disc(pt, tip_radius);
                Some((pt, is_clear))
            })
            .collect();
        let covering_higher: Vec<Point> = if over.forced {
            Vec::new()
        } else {
            accepted_history
                .iter()
                .filter_map(|&(hi_layer, hi_z, hi_pt)| {
                    if hi_z <= over.z || (hi_z - over.z) > dedup_z {
                        return None;
                    }
                    let top_check = hi_layer
                        .saturating_sub(1 + gap_planes)
                        .max(over.index)
                        .min(indexed_layers.len().saturating_sub(1));
                    if (bot_check..=top_check).all(|m| !indexed_layers[m].contains(hi_pt)) {
                        Some(hi_pt)
                    } else {
                        None
                    }
                })
                .collect()
        };
        for _ in 0..free_edge_probes.len() {
            let mut best_clear: Option<(f64, Point)> = None;
            let mut best_any: Option<(f64, Point)> = None;
            for &(pt, is_clear) in &free_edge_probes {
                let mut min_dist = f64::INFINITY;
                for seed in layer_seeds.iter().chain(covering_higher.iter()) {
                    let d = (seed[0] - pt[0]).hypot(seed[1] - pt[1]);
                    if d < min_dist {
                        min_dist = d;
                    }
                }
                if min_dist <= edge_cover_limit {
                    continue;
                }
                let slot = if is_clear {
                    &mut best_clear
                } else {
                    &mut best_any
                };
                if slot.is_none_or(|(best_d, _)| min_dist > best_d) {
                    *slot = Some((min_dist, pt));
                }
            }
            if let Some((_, pt)) = best_clear.or(best_any) {
                layer_seeds.push(pt);
            } else {
                break;
            }
        }

        // Guarantee every distinct overhang island gets at least one anchor if no higher
        // tree covers it directly.
        for shape in &kept_shapes {
            let has_local = layer_seeds.iter().any(|&s| point_in_shape(s, shape));
            if has_local {
                continue;
            }
            let shape_probes: Vec<Point> = over
                .probes
                .iter()
                .copied()
                .filter(|&p| point_in_shape(p, shape))
                .collect();
            let covered_by_higher = !over.forced
                && accepted_history.iter().any(|&(hi_layer, hi_z, hi_pt)| {
                    if hi_z <= over.z || (hi_z - over.z) > dedup_z {
                        return false;
                    }
                    let near_island = point_in_shape(hi_pt, shape)
                        || shape_probes
                            .iter()
                            .any(|&p| (p[0] - hi_pt[0]).hypot(p[1] - hi_pt[1]) <= tip_radius);
                    if !near_island {
                        return false;
                    }
                    let top_check = hi_layer
                        .saturating_sub(1 + gap_planes)
                        .max(over.index)
                        .min(indexed_layers.len().saturating_sub(1));
                    (over.index..=top_check).all(|m| !indexed_layers[m].contains(hi_pt))
                });
            if !covered_by_higher {
                if let Some(&probe) = shape_probes.first() {
                    let pt = clamp_to_bed(probe, machine);
                    if !layer_seeds
                        .iter()
                        .any(|s| (s[0] - pt[0]).hypot(s[1] - pt[1]) < 1e-6)
                    {
                        layer_seeds.push(pt);
                    }
                }
            }
        }

        for pt in layer_seeds {
            accepted_history.push((over.index, over.z, pt));
            seeds.push(TreeSeed {
                top_layer: over.index,
                tip_center: pt,
                forced: over.forced,
            });
        }
    }

    if seeds.is_empty() {
        return Vec::new();
    }

    let seed_count = seeds.len();
    let seed_tips: Vec<Point> = seeds.iter().map(|s| s.tip_center).collect();
    let mut stacks: Vec<Vec<(usize, f64, Point)>> = vec![Vec::new(); seed_count];
    let mut interface_counts: Vec<usize> = vec![0; seed_count];
    let mut seed_z_top: Vec<f64> = vec![0.0; seed_count];
    let mut spawns_by_plane: Vec<Vec<usize>> = vec![Vec::new(); layers.len()];
    let mut max_body_start: Option<usize> = None;

    for (id, seed) in seeds.iter().enumerate() {
        let interface_top = seed.top_layer.saturating_sub(1 + gap_planes);
        for offset in 0..settings.interface_layers as usize {
            let Some(plane) = interface_top.checked_sub(offset) else {
                break;
            };
            // The uppermost contact disc is always kept; lower interface discs stop only when
            // they directly enter model geometry (model subtraction enforces XY clearance).
            if offset > 0 && indexed_layers[plane].intersects_disc(seed.tip_center, tip_radius) {
                break;
            }
            stacks[id].push((plane, tip_radius, seed.tip_center));
        }
        interface_counts[id] = stacks[id].len();
        if interface_counts[id] > 0 {
            if let Some(&(last_plane, _, _)) = stacks[id].last() {
                if last_plane > 0 {
                    let body_start = last_plane - 1;
                    seed_z_top[id] = layer_zs.get(body_start).copied().unwrap_or(0.0);
                    spawns_by_plane[body_start].push(id);
                    max_body_start = Some(match max_body_start {
                        Some(m) => m.max(body_start),
                        None => body_start,
                    });
                }
            }
        }
    }

    if let Some(top_body_plane) = max_body_start {
        let mut active: Vec<ActiveNode> = Vec::new();
        let merge_reach = (spacing * 3.5)
            .min(settings.max_tip_drift_mm * 1.8)
            .max(spacing * 1.5);

        for plane in (0..=top_body_plane).rev() {
            for &id in &spawns_by_plane[plane] {
                active.push(ActiveNode {
                    center: seed_tips[id],
                    radius: tip_radius,
                    body_radius: tip_radius,
                    members: vec![id],
                    age: 0,
                    alive: true,
                });
            }
            if active.is_empty() {
                continue;
            }

            let z = layer_zs.get(plane).copied().unwrap_or(0.0);
            let prev_z = layer_zs
                .get(plane + 1)
                .copied()
                .unwrap_or(z + settings.layer_height_mm);
            let dz = (prev_z - z).max(0.05);
            let max_step = (dz * 0.90).max(0.08);
            let max_dr = (dz * 0.80).max(0.05);
            let foot_t = ((FOOT_FLARE_HEIGHT_MM - z) / FOOT_FLARE_HEIGHT_MM).clamp(0.0, 1.0);

            // Snapshot centers and member counts so attraction is order-independent.
            let snap: Vec<(Point, f64, bool)> = active
                .iter()
                .map(|n| {
                    let w = (n.members.len() as f64).powf(1.5);
                    (n.center, w, n.alive)
                })
                .collect();

            let mut targets: Vec<Point> = Vec::with_capacity(active.len());
            for (i, node) in active.iter().enumerate() {
                if !node.alive || settings.max_tip_drift_mm <= 0.0 {
                    targets.push(node.center);
                    continue;
                }
                let self_w = snap[i].1;
                let mut sum_x = node.center[0] * self_w;
                let mut sum_y = node.center[1] * self_w;
                let mut total_w = self_w;
                for (j, &(other_center, other_w, other_alive)) in snap.iter().enumerate() {
                    if i == j || !other_alive {
                        continue;
                    }
                    let d =
                        (other_center[0] - node.center[0]).hypot(other_center[1] - node.center[1]);
                    if d > merge_reach || d < 1e-6 {
                        continue;
                    }
                    let toward = clamp_to_all_tips(
                        node.center,
                        other_center,
                        &node.members,
                        &seed_tips,
                        settings.max_tip_drift_mm,
                    );
                    if (toward[0] - node.center[0]).hypot(toward[1] - node.center[1]) < 1e-3 {
                        continue;
                    }
                    sum_x += other_center[0] * other_w;
                    sum_y += other_center[1] * other_w;
                    total_w += other_w;
                }
                let raw_target = [sum_x / total_w, sum_y / total_w];
                targets.push(clamp_to_all_tips(
                    node.center,
                    raw_target,
                    &node.members,
                    &seed_tips,
                    settings.max_tip_drift_mm,
                ));
            }

            // Advance every alive node downward onto `plane`.
            for (i, node) in active.iter_mut().enumerate() {
                if !node.alive {
                    continue;
                }
                let sum_sq: f64 = node
                    .members
                    .iter()
                    .map(|&m| {
                        let r = single_branch_radius(
                            seed_z_top[m],
                            z,
                            tip_radius,
                            trunk_radius,
                            max_single_radius,
                        );
                        r * r
                    })
                    .sum();
                let target_radius = sum_sq.sqrt().min(max_merged_radius);
                let new_body_radius = if target_radius > node.body_radius {
                    (node.body_radius + max_dr).min(target_radius)
                } else {
                    node.body_radius
                };
                let desired_radius = new_body_radius.max(node.radius);
                let raw_flared =
                    desired_radius + (desired_radius * 0.55).clamp(1.2, 2.8) * foot_t * foot_t;
                let flared_radius = if plane > 0 {
                    raw_flared.min(node.radius + (dz * 0.85).max(0.05))
                } else {
                    raw_flared
                };

                let target = targets[i];
                let dx = target[0] - node.center[0];
                let dy = target[1] - node.center[1];
                let dist = dx.hypot(dy);
                let (ux, uy) = if dist > 1e-9 {
                    (dx / dist, dy / dist)
                } else {
                    (0.0, 0.0)
                };
                let step_len = dist.min(max_step);

                let mut candidates = Vec::with_capacity(40);
                if step_len > 1e-9 {
                    candidates.push(clamp_to_all_tips(
                        node.center,
                        [
                            node.center[0] + ux * step_len,
                            node.center[1] + uy * step_len,
                        ],
                        &node.members,
                        &seed_tips,
                        settings.max_tip_drift_mm,
                    ));
                    candidates.push(clamp_to_all_tips(
                        node.center,
                        [
                            node.center[0] + ux * step_len * 0.5,
                            node.center[1] + uy * step_len * 0.5,
                        ],
                        &node.members,
                        &seed_tips,
                        settings.max_tip_drift_mm,
                    ));
                }
                candidates.push(node.center);
                if settings.max_tip_drift_mm > 0.0 && max_step > 1e-9 {
                    let (ax, ay) = if dist > 1e-9 { (ux, uy) } else { (1.0, 0.0) };
                    let scales: &[f64] = if node.age < 4 {
                        &[1.0, 2.0, 4.0]
                    } else {
                        &[1.0, 2.0]
                    };
                    for &scale in scales {
                        let reach = max_step * scale;
                        for heading in 0..16 {
                            let angle = std::f64::consts::TAU * heading as f64 / 16.0;
                            let (s, c) = angle.sin_cos();
                            let rx = ax * c - ay * s;
                            let ry = ax * s + ay * c;
                            candidates.push(clamp_to_all_tips(
                                node.center,
                                [node.center[0] + rx * reach, node.center[1] + ry * reach],
                                &node.members,
                                &seed_tips,
                                settings.max_tip_drift_mm,
                            ));
                        }
                    }
                }

                let can_flare = foot_t > 0.0 && flared_radius > desired_radius + 1e-9;
                let mut try_radii = Vec::with_capacity(3);
                if can_flare {
                    try_radii.push(flared_radius);
                }
                try_radii.push(desired_radius);
                if node.radius + 1e-9 < desired_radius {
                    try_radii.push(node.radius);
                }

                let mut landed = None;
                for try_radius in &try_radii {
                    let is_flare = can_flare && (*try_radius - flared_radius).abs() < 1e-9;
                    for &candidate in &candidates {
                        if disc_hits_model(candidate, *try_radius, &indexed_layers[plane], settings)
                        {
                            continue;
                        }
                        if is_flare
                            && disc_hits_model(candidate, *try_radius, &indexed_layers[0], settings)
                        {
                            continue;
                        }
                        landed = Some((candidate, *try_radius, is_flare));
                        break;
                    }
                    if landed.is_some() {
                        break;
                    }
                }

                if let Some((center, radius, is_flare)) = landed {
                    node.center = center;
                    node.radius = radius;
                    node.body_radius = if is_flare {
                        new_body_radius
                    } else {
                        new_body_radius.min(radius)
                    };
                    node.age += 1;
                    for &m in &node.members {
                        stacks[m].push((plane, radius, center));
                    }
                } else {
                    node.alive = false;
                }
            }

            // Merge converged nodes on `plane`.
            if settings.max_tip_drift_mm > 0.0 {
                let merge_dist = (max_step * 2.2).max(0.40);
                let len = active.len();
                for i in 0..len {
                    if !active[i].alive {
                        continue;
                    }
                    for j in (i + 1)..len {
                        if !active[j].alive {
                            continue;
                        }
                        let ci = active[i].center;
                        let cj = active[j].center;
                        let ri = active[i].radius;
                        let rj = active[j].radius;
                        let dist = (ci[0] - cj[0]).hypot(ci[1] - cj[1]);
                        if dist > merge_dist.min((ri + rj) * 0.5) {
                            continue;
                        }
                        let wi = ri * ri;
                        let wj = rj * rj;
                        let w_sum = (wi + wj).max(1e-9);
                        let mid = [
                            (ci[0] * wi + cj[0] * wj) / w_sum,
                            (ci[1] * wi + cj[1] * wj) / w_sum,
                        ];
                        let r_join = ri.max(rj);
                        let mut combined = active[i].members.clone();
                        combined.extend_from_slice(&active[j].members);
                        if !within_all_tips(mid, &combined, &seed_tips, settings.max_tip_drift_mm) {
                            continue;
                        }
                        if disc_hits_model(mid, r_join, &indexed_layers[plane], settings) {
                            continue;
                        }
                        active[i].center = mid;
                        active[i].radius = r_join;
                        active[i].body_radius = active[i].body_radius.max(active[j].body_radius);
                        active[i].members = combined;
                        for &m in &active[i].members {
                            if let Some(last) = stacks[m].last_mut() {
                                if last.0 == plane {
                                    *last = (plane, r_join, mid);
                                }
                            }
                        }
                        active[j].alive = false;
                        active[j].members.clear();
                    }
                }
            }

            active.retain(|node| node.alive);
        }
    }

    let mut trees = Vec::new();
    for (id, seed) in seeds.iter().enumerate() {
        let stack = std::mem::take(&mut stacks[id]);
        let interface_count = interface_counts[id];
        // A trunk that ran out of free space is only useful when it stands on the bed or on
        // the part. Otherwise every disc below the stop hangs in the air, so the tree supports
        // nothing: drop it rather than print a floating column.
        let Some(&(plane, radius, centre)) = stack.last() else {
            continue;
        };
        let rests = plane == 0
            || (!settings.build_plate_only
                && disc_rests_on_model(centre, radius, &indexed_layers[plane - 1]));
        if !rests {
            continue;
        }
        // A tree with no body is only a contact pad. Under a small ledge it prints its dense
        // interface layers straight onto the part and fuses there. Keep that pad on the bed,
        // where it leaves no mark, or where a painted face asked for it; a tree that stands on
        // the part without a request needs a real trunk.
        if !seed.forced && plane > 0 && stack.len() == interface_count {
            continue;
        }
        trees.push(SupportTree {
            stack,
            interface_count,
            top_layer: seed.top_layer,
        });
    }
    trees
}

/// True when `point` lies within `budget` of every tip in `members`.
fn within_all_tips(point: Point, members: &[usize], tips: &[Point], budget: f64) -> bool {
    if !budget.is_finite() || budget <= 0.0 {
        return members.iter().all(|&m| {
            (point[0] - tips[m][0]).abs() <= 1e-9 && (point[1] - tips[m][1]).abs() <= 1e-9
        });
    }
    members
        .iter()
        .all(|&m| (point[0] - tips[m][0]).hypot(point[1] - tips[m][1]) <= budget + 1e-9)
}

/// Clamp `target` along the segment from `from` so every member stays within `budget` of its tip.
fn clamp_to_all_tips(
    from: Point,
    target: Point,
    members: &[usize],
    tips: &[Point],
    budget: f64,
) -> Point {
    if !budget.is_finite() || budget <= 0.0 {
        return from;
    }
    if within_all_tips(target, members, tips, budget) {
        return target;
    }
    if !within_all_tips(from, members, tips, budget) {
        if members.len() == 1 {
            return clamp_drift(tips[members[0]], target, budget);
        }
        return from;
    }
    let mut lo = 0.0;
    let mut hi = 1.0;
    for _ in 0..20 {
        let mid = 0.5 * (lo + hi);
        let p = [
            from[0] + (target[0] - from[0]) * mid,
            from[1] + (target[1] - from[1]) * mid,
        ];
        if within_all_tips(p, members, tips, budget) {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    [
        from[0] + (target[0] - from[0]) * lo,
        from[1] + (target[1] - from[1]) * lo,
    ]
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

/// True when the support trunk base sits solidly on the model below rather than grazing
/// a vertical wall with most of its base hanging in mid-air.
fn disc_rests_on_model(center: Point, radius: f64, below: &crate::geom::IndexedShapes) -> bool {
    if !below.contains(center) {
        return false;
    }
    let ring_r = (radius * 0.80).max(0.2);
    let mut hits = 0usize;
    for k in 0..8 {
        let angle = std::f64::consts::TAU * k as f64 / 8.0;
        let (s, c) = angle.sin_cos();
        if below.contains([center[0] + ring_r * c, center[1] + ring_r * s]) {
            hits += 1;
        }
    }
    hits >= 6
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

/// Union all tree discs per plane, add the dense contact roof under each overhang, and
/// subtract the model, so a support region can never overlap the part it serves. Returns
/// one `Shapes` per plane index 0..count.
pub fn support_regions_per_layer(
    trees: &[SupportTree],
    overhangs: &[OverhangLayer],
    layers: &[RawLayer],
    settings: &SupportSettings,
) -> SupportRegions {
    let mut body: Vec<Shapes> = vec![Vec::new(); layers.len()];
    let mut interface: Vec<Shapes> = vec![Vec::new(); layers.len()];
    let mut seen_discs: Vec<std::collections::HashSet<(bool, i64, i64, i64)>> =
        vec![std::collections::HashSet::new(); layers.len()];
    for tree in trees {
        for (position, &(plane, radius, center)) in tree.stack.iter().enumerate() {
            if plane >= body.len() {
                continue;
            }
            let is_iface = position < tree.interface_count;
            let key = (
                is_iface,
                (radius * 100.0).round() as i64,
                (center[0] * 100.0).round() as i64,
                (center[1] * 100.0).round() as i64,
            );
            if !seen_discs[plane].insert(key) {
                continue;
            }
            let target = if is_iface {
                &mut interface[plane]
            } else {
                &mut body[plane]
            };
            target.push(vec![circle_contour(center, radius)]);
        }
    }
    let tree_anchors_merged: Vec<Shapes> = (0..layers.len())
        .map(|p| {
            if body[p].is_empty() && interface[p].is_empty() {
                Vec::new()
            } else if body[p].is_empty() {
                union(&interface[p], &[])
            } else if interface[p].is_empty() {
                union(&body[p], &[])
            } else {
                union(&body[p], &interface[p])
            }
        })
        .collect();
    let roof_reach = (settings.branch_spacing_mm * 0.85).max(3.5);
    let plane_anchors = |p: usize| -> Shapes {
        let cur = &tree_anchors_merged[p];
        if p > 0 {
            let below = &tree_anchors_merged[p - 1];
            if cur.is_empty() {
                below.clone()
            } else if below.is_empty() {
                cur.clone()
            } else {
                union(cur, below)
            }
        } else {
            cur.clone()
        }
    };
    // Branches stand a whole branch spacing apart, so their discs leave most of a wide
    // overhang printing on air. Cover the contact planes within `roof_reach` of real tree
    // anchors with the classified overhang, and taper lower interface layers inward so the
    // roof itself stays supported by the trunks below.
    let gap_planes = (settings.z_gap_mm / settings.layer_height_mm.max(1e-6)).floor() as usize;
    for over in overhangs {
        if over.shapes.is_empty() || over.index == 0 {
            continue;
        }
        if settings.build_plate_only && !trees.iter().any(|t| t.top_layer == over.index) {
            continue;
        }
        let top_plane = over.index.saturating_sub(1 + gap_planes);
        if top_plane >= interface.len() {
            continue;
        }
        let top_anchors = plane_anchors(top_plane);
        if top_anchors.is_empty() {
            continue;
        }
        let top_mask = crate::geom::outset(&top_anchors, roof_reach);
        let mut top_roofs: Shapes = Vec::new();
        for shape in &over.shapes {
            if !over.forced
                && settings.min_overhang_area_mm2 > 0.0
                && crate::geom::area(std::slice::from_ref(shape)) < settings.min_overhang_area_mm2
            {
                continue;
            }
            top_roofs.extend(crate::geom::intersection(
                std::slice::from_ref(shape),
                &top_mask,
            ));
        }
        if top_roofs.is_empty() {
            continue;
        }
        interface[top_plane].extend(top_roofs.clone());
        for offset in 1..settings.interface_layers as usize {
            let Some(p) = top_plane.checked_sub(offset) else {
                break;
            };
            let anchors_p = plane_anchors(p);
            if anchors_p.is_empty() {
                break;
            }
            let reach_p = (roof_reach - offset as f64 * 0.6).max(1.5);
            let mask_p = crate::geom::outset(&anchors_p, reach_p);
            let sub_roof = crate::geom::intersection(&top_roofs, &mask_p);
            if !sub_roof.is_empty() {
                interface[p].extend(sub_roof);
            }
        }
    }
    let finish = |discs: &Shapes, layer: &RawLayer| -> Shapes {
        if discs.is_empty() {
            return Vec::new();
        }
        let merged = union(discs, &[]);
        difference(&merged, &layer.shapes)
            .into_iter()
            .filter(|shape| crate::geom::area(std::slice::from_ref(shape)) >= 0.20)
            .collect()
    };
    let indices: Vec<usize> = (0..layers.len()).collect();
    let results = crate::geom::par_map(&indices, |_, &i| {
        let body_i = finish(&body[i], &layers[i]);
        let iface_i = finish(&interface[i], &layers[i]);
        let body_i = if !body_i.is_empty() && !iface_i.is_empty() {
            difference(&body_i, &iface_i)
                .into_iter()
                .filter(|shape| crate::geom::area(std::slice::from_ref(shape)) >= 0.20)
                .collect()
        } else {
            body_i
        };
        (body_i, iface_i)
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

/// Generate straight-down snug support columns directly beneath overhang footprints.
/// When `build_plate_only` is set, overhang regions resting over lower model geometry
/// are omitted so every snug column stands directly on the build plate.
pub fn generate_snug_regions(
    overhangs: &[OverhangLayer],
    layers: &[RawLayer],
    settings: &SupportSettings,
) -> SupportRegions {
    let n = layers.len();
    if n == 0 {
        return SupportRegions {
            body: Vec::new(),
            interface: Vec::new(),
        };
    }
    let clearance = settings.clearance_mm.max(0.2);
    let gap_planes = (settings.z_gap_mm / settings.layer_height_mm.max(1e-6)).floor() as usize;
    let iface_layers = settings.interface_layers.max(1) as usize;

    // Precompute cumulative model footprints when restricting to build plate only.
    let cumulative_model: Vec<Shapes> = if settings.build_plate_only {
        let mut acc: Shapes = Vec::new();
        let mut out = Vec::with_capacity(n);
        for layer in layers {
            if !layer.shapes.is_empty() {
                acc = if acc.is_empty() {
                    layer.shapes.clone()
                } else {
                    union(&acc, &layer.shapes)
                };
            }
            out.push(if acc.is_empty() {
                Vec::new()
            } else {
                crate::geom::outset(&acc, clearance)
            });
        }
        out
    } else {
        Vec::new()
    };

    let mut seeds: Vec<Shapes> = vec![Vec::new(); n];
    let mut iface_seeds: Vec<Shapes> = vec![Vec::new(); n];
    for over in overhangs {
        if over.shapes.is_empty() || over.index == 0 {
            continue;
        }
        let Some(top_plane) = over.index.checked_sub(1 + gap_planes) else {
            continue;
        };
        if top_plane >= n {
            continue;
        }
        let mut filtered: Shapes = Vec::new();
        for shape in &over.shapes {
            if !over.forced
                && settings.min_overhang_area_mm2 > 0.0
                && crate::geom::area(std::slice::from_ref(shape)) < settings.min_overhang_area_mm2
            {
                continue;
            }
            filtered.push(shape.clone());
        }
        if filtered.is_empty() {
            continue;
        }
        let seed = if settings.build_plate_only && !cumulative_model[top_plane].is_empty() {
            difference(&filtered, &cumulative_model[top_plane])
        } else {
            filtered
        };
        if seed.is_empty() {
            continue;
        }
        seeds[top_plane] = if seeds[top_plane].is_empty() {
            seed.clone()
        } else {
            union(&seeds[top_plane], &seed)
        };
        for offset in 0..iface_layers {
            let Some(p) = top_plane.checked_sub(offset) else {
                break;
            };
            iface_seeds[p] = if iface_seeds[p].is_empty() {
                seed.clone()
            } else {
                union(&iface_seeds[p], &seed)
            };
        }
    }

    let mut body: Vec<Shapes> = vec![Vec::new(); n];
    let mut interface: Vec<Shapes> = vec![Vec::new(); n];
    let mut column: Shapes = Vec::new();
    for p in (0..n).rev() {
        if !seeds[p].is_empty() {
            column = if column.is_empty() {
                seeds[p].clone()
            } else {
                union(&column, &seeds[p])
            };
        }
        if column.is_empty() {
            continue;
        }
        let clipped = if !layers[p].shapes.is_empty() {
            let keepout = crate::geom::outset(&layers[p].shapes, clearance);
            difference(&column, &keepout)
        } else {
            column.clone()
        };
        column = clipped
            .into_iter()
            .filter(|shape| crate::geom::area(std::slice::from_ref(shape)) >= 0.20)
            .collect();
        if column.is_empty() {
            continue;
        }
        let iface_p = if !iface_seeds[p].is_empty() {
            crate::geom::intersection(&column, &iface_seeds[p])
                .into_iter()
                .filter(|shape| crate::geom::area(std::slice::from_ref(shape)) >= 0.20)
                .collect()
        } else {
            Vec::new()
        };
        let body_p = if !iface_p.is_empty() {
            difference(&column, &iface_p)
                .into_iter()
                .filter(|shape| crate::geom::area(std::slice::from_ref(shape)) >= 0.20)
                .collect()
        } else {
            column.clone()
        };
        interface[p] = iface_p;
        body[p] = body_p;
    }
    SupportRegions { body, interface }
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
            style: SupportStyle::Tree,
            build_plate_only: false,
            min_overhang_area_mm2: 0.0,
            critical_overhang_deg: 45.0,
            bridge_span_mm: BRIDGE_SPAN_MM,
            z_gap_mm: 0.25,
            interface_layers: 3,
            interface_spacing_mm: 0.45,
            layer_height_mm: 0.2,
            branch_spacing_mm: spacing,
            trunk_diameter_mm: 3.0,
            max_tip_drift_mm: 8.0,
            clearance_mm: 0.6,
            extrusion_width_mm: 0.45,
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

    #[test]
    fn a_stepped_dome_is_flagged_and_a_single_step_is_not() {
        let plate = || {
            normalize(&[vec![
                [-20.0, -20.0],
                [20.0, -20.0],
                [20.0, 20.0],
                [-20.0, 20.0],
            ]])
        };
        // A 4 mm wide ledge that reaches `reach` mm out from the plate's left face.
        let ledge = |reach: f64| {
            normalize(&[vec![
                [-20.0 - reach, -2.0],
                [-20.0, -2.0],
                [-20.0, 2.0],
                [-20.0 - reach, 2.0],
            ]])
        };
        let layer = |i: usize, shapes: Shapes| RawLayer {
            z: i as f64 * 0.2 + 0.2,
            shapes,
            open_chains: 0,
        };
        let s = settings(6.0);

        // A staircase: three layers each add a 3 mm step outward. Each single step is within
        // the bridge span both ways, so only the repeat over several layers makes it support.
        let mut stair = Vec::new();
        for i in 0..8 {
            let reach = match i {
                3 => 3.0,
                4 => 6.0,
                5 => 9.0,
                _ => 0.0,
            };
            let shapes = if reach > 0.0 {
                union(&plate(), &ledge(reach))
            } else {
                plate()
            };
            stair.push(layer(i, shapes));
        }
        let overhangs = classify_overhangs(&stair, &s);
        assert!(
            !overhangs[3].probes.is_empty(),
            "layer 4 repeats the step, so it must need support"
        );

        // One step only: a printable 1.2 mm lip on one layer, then a straight wall.
        let mut single = Vec::new();
        for i in 0..8 {
            let shapes = if i == 3 {
                union(&plate(), &ledge(1.2))
            } else {
                plate()
            };
            single.push(layer(i, shapes));
        }
        let overhangs = classify_overhangs(&single, &s);
        assert!(
            overhangs.iter().all(|o| o.shapes.is_empty()),
            "a single step is a bridge and must not need support"
        );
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
    fn an_overhang_with_model_on_its_support_plane_is_not_flagged() {
        let plate = || {
            normalize(&[vec![
                [-20.0, -20.0],
                [20.0, -20.0],
                [20.0, 20.0],
                [-20.0, 20.0],
            ]])
        };
        // The same plate with a 20 x 20 mm opening in the middle.
        let slotted = || {
            normalize(&[
                vec![[-20.0, -20.0], [20.0, -20.0], [20.0, 20.0], [-20.0, 20.0]],
                vec![[-10.0, -10.0], [-10.0, 10.0], [10.0, 10.0], [10.0, -10.0]],
            ])
        };
        let layer = |i: usize, shapes: Shapes| RawLayer {
            z: i as f64 * 0.2 + 0.2,
            shapes,
            open_chains: 0,
        };

        // A one-layer slit: the material is restored straight away, so the overhang it
        // makes has model one plane below its support plane. Nothing can stand there and
        // nothing is needed.
        let mut slit = Vec::new();
        for i in 0..10 {
            slit.push(layer(i, plate()));
        }
        slit.push(layer(10, slotted()));
        for i in 11..14 {
            slit.push(layer(i, plate()));
        }
        let overhangs = classify_overhangs(&slit, &settings(6.0));
        // Layer 11 is the one that covers the slit.
        assert!(
            overhangs[10].probes.is_empty() && overhangs[10].shapes.is_empty(),
            "a slit over its own floor must not be flagged"
        );

        // The same opening four layers deep is a real pocket: its ceiling has air under it
        // and must still be flagged.
        let mut pocket = Vec::new();
        for i in 0..8 {
            pocket.push(layer(i, plate()));
        }
        for i in 8..12 {
            pocket.push(layer(i, slotted()));
        }
        for i in 12..15 {
            pocket.push(layer(i, plate()));
        }
        let overhangs = classify_overhangs(&pocket, &settings(6.0));
        // Layer 12 covers the pocket.
        assert!(
            !overhangs[11].probes.is_empty(),
            "a pocket four layers deep must still need support"
        );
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
    fn a_branch_starts_thin_and_its_trunk_widens_toward_the_bed() {
        // A 40 x 40 mm plate that starts 16.8 mm above an empty bed. The top 3 mm of
        // the body use 0.1 mm layers and the rest 0.3 mm layers, so a taper that follows
        // the layer count lands at a different radius than one that follows height.
        let mut layer_z: Vec<f64> = Vec::new();
        let mut z = 0.0;
        for _ in 0..56 {
            z += 0.3;
            layer_z.push(z);
        }
        for _ in 0..30 {
            z += 0.1;
            layer_z.push(z);
        }
        let empty = layer_z.len();
        for _ in 0..10 {
            z += 0.1;
            layer_z.push(z);
        }
        let layers: Vec<RawLayer> = layer_z
            .iter()
            .enumerate()
            .map(|(i, &z)| {
                if i < empty {
                    RawLayer {
                        z,
                        shapes: Vec::new(),
                        open_chains: 0,
                    }
                } else {
                    square_at_xy(z, 110.0, 110.0, 20.0)
                }
            })
            .collect();
        let s = settings(6.0);
        let overhangs = classify_overhangs(&layers, &s);
        let trunk = s.trunk_diameter_mm * 0.5;
        let max_single = (trunk * 1.6).max(trunk);

        // First verify height-based (not layer-count-based) taper on an unmerged straight
        // branch across the adaptive 0.1 mm / 0.3 mm height transition.
        let mut straight_s = s;
        straight_s.max_tip_drift_mm = 0.0;
        let straight_trees = grow_trees(&layers, &overhangs, &test_machine(), &straight_s);
        let straight = straight_trees
            .iter()
            .filter(|tree| tree.stack.len() > tree.interface_count)
            .max_by_key(|tree| tree.stack.len())
            .expect("a tall straight tree");
        let s_body = straight.interface_count;
        let s_tip = straight.stack[s_body].1;
        let z_top = layer_z[straight.stack[s_body].0];
        for &(plane, radius, _) in &straight.stack[s_body..] {
            let z = layer_z[plane];
            if z > FOOT_FLARE_HEIGHT_MM {
                let want = single_branch_radius(z_top, z, s_tip, trunk, max_single);
                assert!(
                    (radius - want).abs() < 1e-9,
                    "plane {plane} at z {z:.2}: {radius:.4} mm, want {want:.4}"
                );
            }
        }

        // Now verify merging branches also start thin, grow monotonically, and reach at
        // least `trunk` radius at the base.
        let trees = grow_trees(&layers, &overhangs, &test_machine(), &s);
        let tree = trees
            .iter()
            .filter(|tree| tree.stack.len() > tree.interface_count)
            .max_by_key(|tree| tree.stack.len())
            .expect("a tall tree");
        // The first body disc is the tip; the contact discs above it share its radius.
        let body = tree.interface_count;
        let (tip, base) = (tree.stack[body].1, tree.stack.last().unwrap().1);
        assert!(tip <= trunk * 0.5, "the tip must be thin, got {tip} mm");
        assert!(
            tip >= s.extrusion_width_mm,
            "a tip thinner than one line cannot print: {tip} mm"
        );
        assert!(
            base >= trunk,
            "the trunk must reach {trunk} mm, got {base} mm"
        );
        for pair in tree.stack.windows(2) {
            assert!(pair[0].1 <= pair[1].1 + 1e-9, "the radius fell: {pair:?}");
        }
        // A trunk thin enough for the floor to bind still starts at one printed line.
        let mut thin = s;
        thin.trunk_diameter_mm = 1.5;
        let thin_trees = grow_trees(&layers, &overhangs, &test_machine(), &thin);
        let thin_tip = thin_trees
            .iter()
            .map(|tree| tree.stack[0].1)
            .fold(f64::INFINITY, f64::min);
        assert!((thin_tip - s.extrusion_width_mm).abs() < 1e-9);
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

    /// A 40 x 40 mm cap on a 4 x 4 mm stem: the cap underside is a wide overhang that the
    /// branches, standing six millimetres apart, cannot cover on their own.
    fn stem_and_wide_cap() -> Vec<RawLayer> {
        let mut layers = Vec::new();
        for i in 0..10 {
            layers.push(square_at_xy(i as f64 * 0.2 + 0.2, 110.0, 110.0, 2.0));
        }
        for i in 10..20 {
            layers.push(square_at_xy(i as f64 * 0.2 + 0.2, 110.0, 110.0, 20.0));
        }
        layers
    }

    #[test]
    fn a_wide_overhang_is_covered_across_its_contact_plane() {
        let layers = stem_and_wide_cap();
        let s = settings(6.0);
        let overhangs = classify_overhangs(&layers, &s);
        let trees = grow_trees(&layers, &overhangs, &test_machine(), &s);
        assert!(!trees.is_empty(), "the cap needs support");
        let regions = support_regions_per_layer(&trees, &overhangs, &layers, &s);
        // The cap overhang is on layer 10; the contact plane sits one z gap and one
        // plane below it.
        let gap_planes = (s.z_gap_mm / s.layer_height_mm).floor() as usize;
        let roof = 10 - 1 - gap_planes;
        assert_eq!(roof, 8);
        let tips: Vec<Point> = trees.iter().map(|tree| tree.stack[0].2).collect();
        let tip_radius = trees[0].stack[0].1;
        // Samples that a tip disc could reach, and samples that only the roof can reach.
        let (mut samples, mut near_tip) = (0usize, 0usize);
        let mut y = 90.5;
        while y < 130.0 {
            let mut x = 90.5;
            while x < 130.0 {
                let p = [x, y];
                x += 1.0;
                // Only points with free air under them can carry support.
                if !point_in_shapes(p, &overhangs[9].shapes)
                    || point_in_shapes(p, &layers[roof].shapes)
                {
                    continue;
                }
                samples += 1;
                assert!(
                    point_in_shapes(p, &regions.interface[roof])
                        || point_in_shapes(p, &regions.body[roof]),
                    "no support under {p:?} on the contact plane"
                );
                if tips
                    .iter()
                    .any(|tip| (tip[0] - p[0]).hypot(tip[1] - p[1]) <= tip_radius)
                {
                    near_tip += 1;
                }
            }
            y += 1.0;
        }
        assert!(samples > 300, "only {samples} free-air samples on the cap");
        // The branch tips alone reach only the discs around them. The roof has to carry the
        // rest of the contact plane, so most samples must be out of every tip's reach.
        assert!(
            near_tip * 3 < samples,
            "the roof, not the tips, must cover the plane: {near_tip} of {samples} samples are within {tip_radius} mm of a tip"
        );
    }

    #[test]
    fn support_regions_never_overlap_the_model() {
        let layers = stem_and_cap();
        let overhangs = classify_overhangs(&layers, &settings(6.0));
        let s = settings(6.0);
        let trees = grow_trees(&layers, &overhangs, &test_machine(), &s);
        let regions = support_regions_per_layer(&trees, &overhangs, &layers, &s);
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
        let regions = support_regions_per_layer(&trees, &overhangs, &layers, &s);
        assert!(regions.interface[8].iter().flat_map(|s| s.iter()).count() > 0);
        assert!(regions.interface[7].iter().flat_map(|s| s.iter()).count() > 0);
        assert!(regions.interface[6].iter().flat_map(|s| s.iter()).count() == 0);
        assert!(regions.body[6].iter().flat_map(|s| s.iter()).count() > 0);
    }

    /// A 4 mm wall with a 40 x 1.4 mm ledge along its top edge. The ledge overhangs the
    /// bed, so its trees can grow a trunk all the way down.
    fn thin_ledge() -> Vec<RawLayer> {
        let wall = normalize(&[vec![
            [90.0, 90.0],
            [94.0, 90.0],
            [94.0, 130.0],
            [90.0, 130.0],
        ]]);
        let ledge = normalize(&[vec![
            [90.0, 130.0],
            [130.0, 130.0],
            [130.0, 131.4],
            [90.0, 131.4],
        ]]);
        let cap = union(&wall, &ledge);
        let mut layers = Vec::new();
        for i in 0..10 {
            layers.push(RawLayer {
                z: i as f64 * 0.2 + 0.2,
                shapes: wall.clone(),
                open_chains: 0,
            });
        }
        for i in 10..16 {
            layers.push(RawLayer {
                z: i as f64 * 0.2 + 0.2,
                shapes: cap.clone(),
                open_chains: 0,
            });
        }
        layers
    }

    #[test]
    fn every_tree_stands_on_the_bed_or_the_part() {
        // A trunk that stops in the air prints as a floating column and supports nothing,
        // so it must either reach the bed, rest on the part, or not be emitted.
        for layers in [stem_and_cap(), thin_ledge()] {
            let s = settings(6.0);
            let overhangs = classify_overhangs(&layers, &s);
            let trees = grow_trees(&layers, &overhangs, &test_machine(), &s);
            assert!(!trees.is_empty(), "support must still be generated");
            for tree in &trees {
                let (plane, radius, centre) = *tree.stack.last().unwrap();
                assert!(
                    plane == 0
                        || crate::geom::IndexedShapes::build(&layers[plane - 1].shapes)
                            .intersects_disc(centre, radius),
                    "the tree for layer {} stops at plane {plane} in the air",
                    tree.top_layer
                );
            }
        }
    }

    #[test]
    fn a_thin_ledge_gets_trees_under_its_whole_length() {
        let layers = thin_ledge();
        let s = settings(6.0);
        let overhangs = classify_overhangs(&layers, &s);
        let ledge = &overhangs[9];
        assert!(!ledge.probes.is_empty(), "the ledge must be probed");
        let trees = grow_trees(&layers, &overhangs, &test_machine(), &s);
        assert!(!trees.is_empty(), "the ledge needs trees");
        // Every tree tip sits in the real overhang, never in the inflated probe margin.
        let true_over = difference(&layers[10].shapes, &layers[9].shapes);
        for tree in &trees {
            assert_eq!(tree.top_layer, 10);
            assert!(
                point_in_shapes(tree.stack[0].2, &true_over),
                "tip {:?} is outside the ledge",
                tree.stack[0].2
            );
        }
        // The ledge is 40 mm long at 6 mm spacing, so it carries several branches.
        assert!(trees.len() >= 4, "only {} trees for the ledge", trees.len());
        // Support material actually reaches the planes under the ledge.
        let regions = support_regions_per_layer(&trees, &overhangs, &layers, &s);
        let under = (8..=9)
            .any(|plane| !regions.interface[plane].is_empty() || !regions.body[plane].is_empty());
        assert!(under, "no support under the ledge");
    }

    #[test]
    fn narrow_ledges_are_bridges_and_get_no_support() {
        // A 3 mm x 4 mm span anchored on both X sides: a true bridge within BRIDGE_SPAN_MM.
        let mut layers = Vec::new();
        let left = normalize(&[vec![
            [-20.0, -10.0],
            [-1.5, -10.0],
            [-1.5, 10.0],
            [-20.0, 10.0],
        ]]);
        let right = normalize(&[vec![[1.5, -10.0], [20.0, -10.0], [20.0, 10.0], [1.5, 10.0]]]);
        let piers = union(&left, &right);
        let bridge = normalize(&[vec![[-1.5, -2.0], [1.5, -2.0], [1.5, 2.0], [-1.5, 2.0]]]);
        for i in 0..6 {
            let shapes = if i >= 3 {
                union(&piers, &bridge)
            } else {
                piers.clone()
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

    #[test]
    fn unanchored_cantilever_ear_gets_support() {
        // A 3 mm x 4 mm one-sided ear has no opposite wall and must be supported.
        let mut layers = Vec::new();
        let plate = normalize(&[vec![
            [-20.0, -20.0],
            [20.0, -20.0],
            [20.0, 20.0],
            [-20.0, 20.0],
        ]]);
        for i in 0..6 {
            let shapes = if i >= 3 {
                let ear = normalize(&[vec![
                    [-23.0, -2.0],
                    [-20.0, -2.0],
                    [-20.0, 2.0],
                    [-23.0, 2.0],
                ]]);
                union(&plate, &ear)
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
        assert!(overhangs.iter().any(|o| !o.shapes.is_empty()));
    }

    #[test]
    fn long_narrow_overhang_span_gets_support() {
        // A 10 mm x 1.2 mm span exceeds BRIDGE_SPAN_MM along X and must be supported.
        let mut layers = Vec::new();
        let left = normalize(&[vec![[-20.0, -5.0], [-5.0, -5.0], [-5.0, 5.0], [-20.0, 5.0]]]);
        let right = normalize(&[vec![[5.0, -5.0], [20.0, -5.0], [20.0, 5.0], [5.0, 5.0]]]);
        let piers = union(&left, &right);
        let bar = normalize(&[vec![[-5.0, -0.6], [5.0, -0.6], [5.0, 0.6], [-5.0, 0.6]]]);
        for i in 0..6 {
            let shapes = if i >= 3 {
                union(&piers, &bar)
            } else {
                piers.clone()
            };
            layers.push(RawLayer {
                z: i as f64 * 0.2 + 0.2,
                shapes,
                open_chains: 0,
            });
        }
        let overhangs = classify_overhangs(&layers, &settings(6.0));
        assert!(overhangs.iter().any(|o| !o.shapes.is_empty()));
    }

    #[test]
    fn build_plate_only_drops_trees_resting_on_model() {
        let machine = Machine::new(
            crate::config::load_machine(&crate::paths::config_file("3dls.toml")).unwrap(),
        )
        .unwrap();
        let plate = normalize(&[vec![
            [-40.0, -40.0],
            [40.0, -40.0],
            [40.0, 40.0],
            [-40.0, 40.0],
        ]]);
        let sheet = normalize(&[vec![
            [-40.0, -40.0],
            [40.0, -40.0],
            [40.0, 40.0],
            [-40.0, 40.0],
        ]]);
        let mut layers = Vec::new();
        // A low plate, then a wide sheet eight layers above it. The trunks reach the
        // plate and rest on it, so they have a body and survive the contact-pad rule.
        for i in 0..3 {
            layers.push(RawLayer {
                z: i as f64 * 0.2 + 0.2,
                shapes: plate.clone(),
                open_chains: 0,
            });
        }
        for i in 3..10 {
            layers.push(RawLayer {
                z: i as f64 * 0.2 + 0.2,
                shapes: Vec::new(),
                open_chains: 0,
            });
        }
        for i in 10..12 {
            layers.push(RawLayer {
                z: i as f64 * 0.2 + 0.2,
                shapes: sheet.clone(),
                open_chains: 0,
            });
        }
        let mut s = settings(6.0);
        s.bridge_span_mm = 2.0;
        s.max_tip_drift_mm = 0.0;
        let overhangs = classify_overhangs(&layers, &s);
        let trees = grow_trees(&layers, &overhangs, &machine, &s);
        assert!(!trees.is_empty());
        assert!(
            trees
                .iter()
                .all(|tree| tree.stack.len() > tree.interface_count),
            "the sheet needs trunks with a body"
        );
        for tree in &trees {
            let (plane, radius, centre) = *tree.stack.last().unwrap();
            assert!(plane > 0, "the sheet rests on the plate, not the bed");
            assert!(
                crate::geom::IndexedShapes::build(&layers[plane - 1].shapes)
                    .intersects_disc(centre, radius),
                "every tree must rest on the plate"
            );
        }

        s.build_plate_only = true;
        let trees = grow_trees(&layers, &overhangs, &machine, &s);
        assert!(
            trees.is_empty(),
            "expected no trees when build_plate_only is set"
        );
        let regions = support_regions_per_layer(&trees, &overhangs, &layers, &s);
        assert!(regions.interface.iter().all(|shapes| shapes.is_empty()));
    }

    /// A wide shelf 0.6 mm above a plate, with a pillar between them. The gap fits the
    /// contact interface but not a trunk.
    fn shallow_shelf() -> Vec<RawLayer> {
        let plate = normalize(&[vec![
            [-20.0, -20.0],
            [20.0, -20.0],
            [20.0, 20.0],
            [-20.0, 20.0],
        ]]);
        let pillar = normalize(&[vec![
            [-20.0, -20.0],
            [-15.0, -20.0],
            [-15.0, 20.0],
            [-20.0, 20.0],
        ]]);
        let mut layers = Vec::new();
        for i in 0..6 {
            let shapes = if i < 3 || i == 5 {
                plate.clone()
            } else {
                pillar.clone()
            };
            layers.push(RawLayer {
                z: i as f64 * 0.2 + 0.2,
                shapes,
                open_chains: 0,
            });
        }
        layers
    }

    #[test]
    fn a_shallow_shelf_gets_no_contact_pad_on_the_part() {
        let layers = shallow_shelf();
        let s = settings(6.0);
        let overhangs = classify_overhangs(&layers, &s);
        assert!(
            !overhangs.last().unwrap().probes.is_empty(),
            "the shelf must be probed"
        );
        assert!(
            grow_trees(&layers, &overhangs, &test_machine(), &s).is_empty(),
            "a pad with no trunk must not print on the part"
        );
    }

    #[test]
    fn a_painted_shallow_shelf_keeps_its_pad() {
        let layers = shallow_shelf();
        let s = settings(6.0);
        let mut overhangs = classify_overhangs(&layers, &s);
        assert!(grow_trees(&layers, &overhangs, &test_machine(), &s).is_empty());
        let painted = PaintedFace {
            triangle: [[0.0, 0.0, 1.2], [5.0, 0.0, 1.2], [0.0, 5.0, 1.2]],
            kind: PaintKind::Support,
        };
        add_painted_supports(&mut overhangs, &layers, &[painted]);
        let trees = grow_trees(&layers, &overhangs, &test_machine(), &s);
        assert!(!trees.is_empty(), "a painted mark must keep its tree");
        assert!(
            trees
                .iter()
                .all(|tree| tree.stack.len() == tree.interface_count),
            "the shelf only has room for a contact pad"
        );
        let regions = support_regions_per_layer(&trees, &overhangs, &layers, &s);
        assert!(regions.interface.iter().any(|shapes| !shapes.is_empty()));

        // The profile option wins: build-plate-only keeps no tree that rests on the part,
        // painted or not.
        let mut strict = s;
        strict.build_plate_only = true;
        assert!(
            grow_trees(&layers, &overhangs, &test_machine(), &strict).is_empty(),
            "build_plate_only must drop a painted pad"
        );
    }

    #[test]
    fn a_forced_overhang_keeps_its_contact_pad() {
        let layers = shallow_shelf();
        let s = settings(6.0);
        let mut overhangs = classify_overhangs(&layers, &s);
        overhangs.last_mut().unwrap().forced = true;
        let trees = grow_trees(&layers, &overhangs, &test_machine(), &s);
        assert!(!trees.is_empty(), "a forced overhang must keep its pad");
        assert!(
            trees
                .iter()
                .all(|tree| tree.stack.len() == tree.interface_count),
            "the shelf only has room for a contact pad"
        );
    }

    #[test]
    fn a_forced_overhang_ignores_the_small_area_filter() {
        let layers = shallow_shelf();
        let mut s = settings(6.0);
        s.min_overhang_area_mm2 = 10_000.0;
        let mut overhangs = classify_overhangs(&layers, &s);
        for over in &mut overhangs {
            over.forced = true;
        }
        let trees = grow_trees(&layers, &overhangs, &test_machine(), &s);
        assert!(
            !trees.is_empty(),
            "a forced overhang must not be filtered by area"
        );
    }

    #[test]
    fn a_contact_pad_on_the_bed_is_kept() {
        // A wide shelf over the bed, four layers up. The interface reaches plane 0, so the
        // pad prints on the bed and leaves no mark on the part.
        let mut layers = Vec::new();
        for i in 0..4 {
            layers.push(square_at_xy(i as f64 * 0.2 + 0.2, 20.0, 0.0, 2.0));
        }
        layers.push(square_at_xy(4.0 * 0.2 + 0.2, 20.0, 0.0, 10.0));
        let s = settings(6.0);
        let overhangs = classify_overhangs(&layers, &s);
        let trees = grow_trees(&layers, &overhangs, &test_machine(), &s);
        assert!(!trees.is_empty(), "the shelf needs support");
        for tree in &trees {
            assert_eq!(
                tree.stack.last().unwrap().0,
                0,
                "every tree under the shelf must reach the bed"
            );
        }
        assert!(
            trees
                .iter()
                .any(|tree| tree.stack.len() == tree.interface_count),
            "outer bed-reaching contact pads must be kept"
        );
        let regions = support_regions_per_layer(&trees, &overhangs, &layers, &s);
        assert!(
            !regions.interface[0].is_empty(),
            "the pad must print on the bed"
        );
    }

    #[test]
    fn a_painted_face_forces_support_under_a_bridge() {
        let mut layers = Vec::new();
        let left = normalize(&[vec![[-20.0, -1.5], [-2.2, -1.5], [-2.2, 1.5], [-20.0, 1.5]]]);
        let right = normalize(&[vec![[2.2, -1.5], [20.0, -1.5], [20.0, 1.5], [2.2, 1.5]]]);
        let piers = union(&left, &right);
        let bridge = normalize(&[vec![[-2.2, -1.5], [2.2, -1.5], [2.2, 1.5], [-2.2, 1.5]]]);
        for i in 0..6 {
            layers.push(RawLayer {
                z: i as f64 * 0.2 + 0.2,
                shapes: if i >= 3 {
                    union(&piers, &bridge)
                } else {
                    piers.clone()
                },
                open_chains: 0,
            });
        }
        let s = settings(6.0);
        let mut overhangs = classify_overhangs(&layers, &s);
        assert!(overhangs.iter().all(|over| over.shapes.is_empty()));
        let painted = PaintedFace {
            triangle: [[-1.5, -1.2, 1.2], [1.5, -1.2, 1.2], [0.0, 1.2, 1.2]],
            kind: PaintKind::Support,
        };
        add_painted_supports(&mut overhangs, &layers, &[painted]);
        let forced = overhangs
            .iter()
            .find(|over| over.index == 5)
            .expect("the painted face must create a support region");
        assert!(!forced.shapes.is_empty());
        assert!(!forced.probes.is_empty());
        let mut strict = s;
        strict.min_overhang_area_mm2 = 1000.0;
        assert!(
            !grow_trees(&layers, &overhangs, &test_machine(), &strict).is_empty(),
            "an explicit paint request must override the small-island filter"
        );
    }

    #[test]
    fn a_painted_blocker_removes_support_below_the_face() {
        let layers = stem_and_cap();
        let s = settings(6.0);
        let overhangs = classify_overhangs(&layers, &s);
        let trees = grow_trees(&layers, &overhangs, &test_machine(), &s);
        let mut regions = support_regions_per_layer(&trees, &overhangs, &layers, &s);
        assert!(regions.interface.iter().any(|shapes| !shapes.is_empty()));
        let before: f64 = regions
            .interface
            .iter()
            .map(|shapes| crate::geom::area(shapes))
            .sum();
        let painted = [
            PaintedFace {
                triangle: [[90.0, 110.0, 2.2], [112.0, 110.0, 2.2], [112.0, 130.0, 2.2]],
                kind: PaintKind::Block,
            },
            PaintedFace {
                triangle: [[90.0, 110.0, 2.2], [112.0, 130.0, 2.2], [90.0, 130.0, 2.2]],
                kind: PaintKind::Block,
            },
        ];
        let blockers = painted_blockers(&layers, &painted);
        assert!(blockers.iter().any(|shapes| !shapes.is_empty()));
        apply_painted_blockers(&mut regions, &blockers);
        let after: f64 = regions
            .interface
            .iter()
            .map(|shapes| crate::geom::area(shapes))
            .sum();
        assert!(
            after < before * 0.05,
            "the blocker removed only {:.3} of {:.3} mm2",
            before - after,
            before
        );
    }

    #[test]
    fn min_overhang_area_filters_small_islands() {
        let machine = Machine::new(
            crate::config::load_machine(&crate::paths::config_file("3dls.toml")).unwrap(),
        )
        .unwrap();
        // A 6 x 6 mm island floating above the bed. Its trees descend to the bed, so the
        // area filter is the only reason they would disappear.
        let island = normalize(&[vec![[20.0, -3.0], [26.0, -3.0], [26.0, 3.0], [20.0, 3.0]]]);
        let mut layers = Vec::new();
        for i in 0..6 {
            layers.push(RawLayer {
                z: i as f64 * 0.2 + 0.2,
                shapes: if i >= 3 { island.clone() } else { Vec::new() },
                open_chains: 0,
            });
        }
        let mut s = settings(6.0);
        s.bridge_span_mm = 2.0;
        let overhangs = classify_overhangs(&layers, &s);
        assert!(!grow_trees(&layers, &overhangs, &machine, &s).is_empty());

        s.min_overhang_area_mm2 = 50.0;
        let trees = grow_trees(&layers, &overhangs, &machine, &s);
        assert!(
            trees.is_empty(),
            "expected small overhang island to be filtered"
        );
        let regions = support_regions_per_layer(&trees, &overhangs, &layers, &s);
        assert!(regions.interface.iter().all(|shapes| shapes.is_empty()));
    }

    #[test]
    fn nearby_branches_merge_into_a_thicker_shared_trunk() {
        let mut layers = Vec::new();
        for i in 0..120 {
            let z = i as f64 * 0.2 + 0.2;
            layers.push(RawLayer {
                z,
                shapes: Vec::new(),
                open_chains: 0,
            });
        }
        for i in 120..126 {
            let z = i as f64 * 0.2 + 0.2;
            layers.push(square_at_xy(z, 110.0, 110.0, 10.0));
        }
        let mut s = settings(6.0);
        s.trunk_diameter_mm = 6.0;
        s.max_tip_drift_mm = 20.0;
        let overhangs = classify_overhangs(&layers, &s);
        let trees = grow_trees(&layers, &overhangs, &test_machine(), &s);
        assert!(trees.len() >= 4, "need multiple tips under 20x20 cap");

        let mut unique_bases: Vec<(f64, f64)> = Vec::new();
        let mut max_base_radius = 0.0_f64;
        for tree in &trees {
            let &(plane, radius, center) = tree.stack.last().unwrap();
            assert_eq!(plane, 0);
            max_base_radius = max_base_radius.max(radius);
            if !unique_bases
                .iter()
                .any(|&(x, y)| (x - center[0]).hypot(y - center[1]) < 0.05)
            {
                unique_bases.push((center[0], center[1]));
            }
        }
        assert!(
            unique_bases.len() < trees.len(),
            "branches must merge ({} tips -> {} bases)",
            trees.len(),
            unique_bases.len()
        );
        let single_max = (s.trunk_diameter_mm * 0.5) * 1.6;
        assert!(
            max_base_radius > single_max,
            "merged trunk radius ({max_base_radius:.2} mm) must exceed single branch max ({single_max:.2} mm)"
        );
    }

    #[test]
    fn sloped_overhang_deduplicates_redundant_layer_seeds() {
        // A steep sloped cantilever shifting outward 0.6 mm per 0.2 mm layer over 12 layers.
        let mut layers = Vec::new();
        for i in 0..8 {
            layers.push(square_at_xy(i as f64 * 0.2 + 0.2, 110.0, 110.0, 2.0));
        }
        for i in 8..20 {
            let shift = (i - 7) as f64 * 0.6;
            layers.push(RawLayer {
                z: i as f64 * 0.2 + 0.2,
                shapes: normalize(&[vec![
                    [108.0, 108.0],
                    [112.0 + shift, 108.0],
                    [112.0 + shift, 112.0],
                    [108.0, 112.0],
                ]]),
                open_chains: 0,
            });
        }
        let mut s = settings(6.0);
        s.trunk_diameter_mm = 6.0;
        s.max_tip_drift_mm = 20.0;
        let overhangs = classify_overhangs(&layers, &s);
        let active_over_layers = overhangs.iter().filter(|o| !o.probes.is_empty()).count();
        assert!(active_over_layers >= 4, "expected multi-layer overhang");
        let trees = grow_trees(&layers, &overhangs, &test_machine(), &s);
        assert!(!trees.is_empty(), "sloped overhang must remain supported");
        assert!(
            trees.len() < active_over_layers,
            "dedup should yield fewer trees ({}) than overhanging layers ({active_over_layers})",
            trees.len()
        );
    }

    #[test]
    fn side_grazing_trunk_in_midair_is_dropped() {
        // An overhang cap hangs out over empty air, and at z=1.0 a wide lower block sits
        // off to the side so a straight descending trunk's outer edge grazes the block
        // while its center remains in open air. It must be dropped rather than floating.
        let mut layers = Vec::new();
        for i in 0..5 {
            layers.push(square_at_xy(i as f64 * 0.2 + 0.2, 95.0, 110.0, 2.0));
        }
        for i in 5..10 {
            layers.push(square_at_xy(i as f64 * 0.2 + 0.2, 105.0, 110.0, 4.0));
        }
        for i in 10..20 {
            layers.push(square_at_xy(i as f64 * 0.2 + 0.2, 108.0, 110.0, 1.5));
        }
        for i in 20..24 {
            layers.push(square_at_xy(i as f64 * 0.2 + 0.2, 110.0, 110.0, 6.0));
        }
        let mut s = settings(6.0);
        s.max_tip_drift_mm = 0.0;
        s.trunk_diameter_mm = 6.0;
        let overhangs = classify_overhangs(&layers, &s);
        let trees = grow_trees(&layers, &overhangs, &test_machine(), &s);
        let below_index: Vec<_> = layers
            .iter()
            .map(|l| crate::geom::IndexedShapes::build(&l.shapes))
            .collect();
        for tree in &trees {
            let &(plane, radius, centre) = tree.stack.last().unwrap();
            assert!(
                plane == 0 || disc_rests_on_model(centre, radius, &below_index[plane - 1]),
                "non-bed tree at plane {plane} hangs off-center over air: c={centre:?}, r={radius}"
            );
        }
    }

    #[test]
    fn foot_flare_does_not_trap_trunk_above_bed() {
        // Tall overhang at z=20 mm whose straight trunk passes ~0.8 mm clear of a wall
        // running down to plane 0. Flaring at z<=4 mm must not collide with the wall and
        // strand the trunk above the bed.
        let wall = normalize(&[vec![
            [100.0, 100.0],
            [104.0, 100.0],
            [104.0, 120.0],
            [100.0, 120.0],
        ]]);
        let roof = normalize(&[vec![
            [100.0, 105.0],
            [109.0, 105.0],
            [109.0, 115.0],
            [100.0, 115.0],
        ]]);
        let mut layers = Vec::new();
        for i in 0..100 {
            layers.push(RawLayer {
                z: i as f64 * 0.2 + 0.2,
                shapes: wall.clone(),
                open_chains: 0,
            });
        }
        for i in 100..105 {
            layers.push(RawLayer {
                z: i as f64 * 0.2 + 0.2,
                shapes: roof.clone(),
                open_chains: 0,
            });
        }
        let mut s = settings(6.0);
        s.trunk_diameter_mm = 6.0;
        s.max_tip_drift_mm = 0.0;
        let overhangs = classify_overhangs(&layers, &s);
        let trees = grow_trees(&layers, &overhangs, &test_machine(), &s);
        assert!(!trees.is_empty(), "cantilever roof must generate trees");
        for tree in &trees {
            let &(plane, _, centre) = tree.stack.last().unwrap();
            assert_eq!(
                plane, 0,
                "trunk near wall was trapped at plane {plane} instead of reaching bed (center={centre:?})"
            );
        }
    }

    #[test]
    fn narrow_circular_hose_barb_lip_gets_no_support() {
        let cyl = |r: f64| -> Shapes {
            normalize(&[(0..48)
                .map(|k| {
                    let a = std::f64::consts::TAU * k as f64 / 48.0;
                    [100.0 + r * a.cos(), 100.0 + r * a.sin()]
                })
                .collect()])
        };
        let mut layers = Vec::new();
        for i in 0..100 {
            let r = match i {
                80 => 10.4,
                81 => 10.8,
                82 => 11.2,
                _ => 10.0,
            };
            layers.push(RawLayer {
                z: i as f64 * 0.2 + 0.2,
                shapes: cyl(r),
                open_chains: 0,
            });
        }
        let s = settings(6.0);
        let overhangs = classify_overhangs(&layers, &s);
        assert!(
            overhangs.iter().all(|o| o.probes.is_empty()),
            "1.2 mm circular hose-barb lip must not trigger overhang probes"
        );
        let trees = grow_trees(&layers, &overhangs, &test_machine(), &s);
        assert!(
            trees.is_empty(),
            "1.2 mm hose-barb lip must spawn zero support trees, got {}",
            trees.len()
        );
    }

    #[test]
    fn semicircular_overhang_gets_multi_branch_and_multi_layer_interface_support() {
        let wall = normalize(&[vec![
            [-10.0, -12.0],
            [12.0, -12.0],
            [12.0, -2.5],
            [-10.0, -2.5],
        ]]);
        let mut c_poly = Vec::new();
        c_poly.push([6.0, -3.0]);
        for k in 0..=24 {
            let a = std::f64::consts::PI * k as f64 / 24.0;
            c_poly.push([1.0 + 5.0 * a.cos(), 5.0 * a.sin()]);
        }
        c_poly.push([-4.0, -3.0]);
        c_poly.push([-1.5, -3.0]);
        for k in (0..=24).rev() {
            let a = std::f64::consts::PI * k as f64 / 24.0;
            c_poly.push([1.0 + 2.5 * a.cos(), 2.5 * a.sin()]);
        }
        c_poly.push([3.5, -3.0]);
        let collar = union(&wall, &normalize(&[c_poly]));

        let mut layers = Vec::new();
        for i in 0..35 {
            layers.push(RawLayer {
                z: i as f64 * 0.2 + 0.2,
                shapes: if i < 30 { wall.clone() } else { collar.clone() },
                open_chains: 0,
            });
        }
        let mut s = settings(6.0);
        s.trunk_diameter_mm = 6.0;
        s.max_tip_drift_mm = 20.0;
        s.interface_layers = 3;
        let machine = Machine::new(
            crate::config::load_machine(&crate::paths::config_file("bearpole.toml")).unwrap(),
        )
        .unwrap();

        let overhangs = classify_overhangs(&layers, &s);
        let trees = grow_trees(&layers, &overhangs, &machine, &s);
        let top_trees: Vec<&SupportTree> = trees.iter().filter(|t| t.top_layer == 30).collect();
        assert!(
            top_trees.len() >= 3,
            "semicircular overhang needs >= 3 supporting branches, got {}",
            top_trees.len()
        );
        let tips: Vec<Point> = top_trees.iter().map(|t| t.stack[0].2).collect();
        assert!(
            tips.iter().any(|p| p[0] < -1.0),
            "missing left branch: {tips:?}"
        );
        assert!(
            tips.iter().any(|p| p[1] > 2.0),
            "missing front branch: {tips:?}"
        );
        assert!(
            tips.iter().any(|p| p[0] > 3.0),
            "missing right branch: {tips:?}"
        );
        for tree in &trees {
            assert_eq!(
                tree.stack.last().unwrap().0,
                0,
                "every support tree must reach the bed"
            );
        }

        let regions = support_regions_per_layer(&trees, &overhangs, &layers, &s);
        let area_28 = area(&regions.interface[28]);
        let area_27 = area(&regions.interface[27]);
        let area_26 = area(&regions.interface[26]);
        assert!(
            area_28 >= 30.0,
            "interface plane 28 must cover the full semicircular roof, got {area_28:.2} mm2"
        );
        assert!(
            area_27 >= 0.5 * area_28,
            "interface plane 27 ({area_27:.2}) should be >= 50% of plane 28 ({area_28:.2})"
        );
        assert!(
            area_26 >= 0.4 * area_28,
            "interface plane 26 ({area_26:.2}) should be >= 40% of plane 28 ({area_28:.2})"
        );
        let (b25_min_x, b25_max_x) = bounds(&regions.body[25])
            .map(|(lo, hi)| (lo[0], hi[0]))
            .expect("body plane 25 must exist");
        assert!(
            b25_min_x < 0.0 && b25_max_x > 2.5,
            "body plane 25 must support both left and right sides, got x=[{b25_min_x:.2}, {b25_max_x:.2}]"
        );
    }

    #[test]
    fn snug_supports_project_straight_down_and_respect_plate_only() {
        let rect = |x0: f64, y0: f64, x1: f64, y1: f64| -> Shapes {
            crate::geom::normalize(&[vec![[x0, y0], [x1, y0], [x1, y1], [x0, y1]]])
        };
        // Two overhangs: one over empty bed (x=20..30), one above a lower shelf (x=0..10).
        let base_with_shelf = rect(0.0, 0.0, 12.0, 10.0);
        let top_cantilever = union(&rect(0.0, 0.0, 12.0, 10.0), &rect(20.0, 0.0, 30.0, 10.0));
        let mut layers = Vec::new();
        for i in 0..10 {
            let shapes = if i < 5 {
                base_with_shelf.clone()
            } else {
                top_cantilever.clone()
            };
            layers.push(RawLayer {
                z: (i + 1) as f64 * 0.2,
                shapes,
                open_chains: 0,
            });
        }
        let over = OverhangLayer {
            index: 5,
            z: 1.2,
            shapes: union(&rect(2.0, 2.0, 8.0, 8.0), &rect(22.0, 2.0, 28.0, 8.0)),
            probes: Vec::new(),
            forced: true,
        };
        let mut s = settings(6.0);
        s.style = SupportStyle::Snug;
        s.build_plate_only = false;
        s.z_gap_mm = 0.0;
        s.interface_layers = 1;
        let all = generate_snug_regions(std::slice::from_ref(&over), &layers, &s);
        assert!(area(&all.interface[4]) > 20.0);
        assert!(area(&all.body[0]) > 20.0);

        s.build_plate_only = true;
        let plate_only = generate_snug_regions(&[over], &layers, &s);
        assert!(
            area(&plate_only.body[0]) > 20.0,
            "bed-reachable overhang must keep snug column"
        );
        // The overhang above the shelf (x=2..8) must be excluded when plate_only = true.
        let shelf_probe = rect(2.0, 2.0, 8.0, 8.0);
        assert!(
            area(&crate::geom::intersection(
                &plate_only.interface[4],
                &shelf_probe
            )) < 0.5,
            "shelf-blocked overhang must be skipped when build_plate_only is true"
        );
    }
}
