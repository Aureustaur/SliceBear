//! Toolpath planning: perimeters, solid skin and infill for every layer.

use crate::geom::{self, area, difference, inset, Point, Shapes};
use crate::infill;
use crate::slicer::RawLayer;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    OuterPerimeter,
    InnerPerimeter,
    SolidInfill,
    SparseInfill,
    Support,
}

impl Role {
    pub fn label(&self) -> &'static str {
        match self {
            Role::OuterPerimeter => "outer-perimeter",
            Role::InnerPerimeter => "inner-perimeter",
            Role::SolidInfill => "solid-infill",
            Role::SparseInfill => "sparse-infill",
            Role::Support => "support",
        }
    }
}

// The pattern is part of the configuration surface, so it lives with the config types.
pub use crate::config::InfillPattern;

#[derive(Debug, Clone, Copy)]
pub struct PlanSettings {
    pub layer_height_mm: f64,
    pub first_layer_height_mm: f64,
    pub width_mm: f64,
    pub first_layer_width_mm: f64,
    pub perimeters: u32,
    pub infill_density: f64,
    pub infill_pattern: InfillPattern,
    pub top_solid_layers: u32,
    pub bottom_solid_layers: u32,
    pub infill_overlap_pct: f64,
}

#[derive(Debug, Clone)]
pub struct PlannedPath {
    pub role: Role,
    pub points: Vec<Point>,
    pub closed: bool,
    pub width_mm: f64,
    /// True when the travel into this path leaves the part through a contour.
    pub crosses_boundary: bool,
    /// True when the path lies over material that is absent on the layer below. CPAP
    /// profiles use this to raise the part-cooling fan while the overhang is printed.
    pub overhang: bool,
}

#[derive(Debug, Clone)]
pub struct PlannedLayer {
    pub index: usize,
    pub z: f64,
    /// Geometric thickness of this layer (the gap to the plane below). It is thinner
    /// than `layer_height_mm` for the model's final plane, so the E volume stays exact.
    pub thickness_mm: f64,
    pub paths: Vec<PlannedPath>,
}

/// Build the ordered toolpaths for every sliced layer.
///
/// `support` holds one optional support-region set per raw layer (same indexing as
/// `layers`, from [`crate::support::support_regions_per_layer`]); `None` disables
/// supports entirely. Support paths are appended after the model paths of their
/// layer so the part is built first and the tree is anchored to the bed or model
/// before it carries load.
pub fn plan(
    layers: &[RawLayer],
    settings: &PlanSettings,
    support: Option<&[Shapes]>,
) -> Vec<PlannedLayer> {
    let mut planned: Vec<PlannedLayer> = Vec::with_capacity(layers.len());
    let count = layers.len();
    // Carried across layers so the first path of a layer is the one nearest the real
    // nozzle position, not the one nearest the bed origin.
    let mut cursor: Point = [0.0, 0.0];
    // Empty raw layers are skipped, so both first-layer policy and thickness must follow
    // the layers that actually print rather than the raw slice index.
    let mut first_emitted = true;

    for (index, layer) in layers.iter().enumerate() {
        let support_shapes = support
            .and_then(|all| all.get(index))
            .cloned()
            .unwrap_or_default();
        if layer.shapes.is_empty() && support_shapes.is_empty() {
            continue;
        }
        let width = if first_emitted {
            settings.first_layer_width_mm
        } else {
            settings.width_mm
        };
        let mut paths: Vec<PlannedPath> = Vec::new();

        // Perimeters from the innermost wall outwards, so the visible wall is last.
        for ring in (0..settings.perimeters).rev() {
            let distance = width * 0.5 + ring as f64 * width;
            let mut group = Vec::new();
            for shape in inset(&layer.shapes, distance) {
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
                        width_mm: width,
                        crosses_boundary: false,
                        overhang: false,
                    });
                }
            }
            let ordered = order_group(group, cursor);
            if let Some(last) = ordered.last() {
                if let Some(point) = last.points.last() {
                    cursor = *point;
                }
            }
            paths.extend(ordered);
        }

        // Infill region: inside the innermost wall, minus the configured overlap.
        let distance =
            settings.perimeters as f64 * width - width * (settings.infill_overlap_pct / 100.0);
        let region = if distance > 0.0 {
            inset(&layer.shapes, distance)
        } else {
            layer.shapes.clone()
        };

        let solid = is_solid_layer(layers, index, settings);
        let density = if solid {
            1.0
        } else {
            settings.infill_density.clamp(0.0, 1.0)
        };
        // 0% fill is a real profile (Bearpole TPU): walls and skin only, no sparse infill.
        if area(&region) > 0.01 && density > 0.0 {
            let base_angle = std::f64::consts::FRAC_PI_4
                + if index % 2 == 0 {
                    0.0
                } else {
                    std::f64::consts::FRAC_PI_2
                };
            let group: Vec<PlannedPath> = if solid {
                let spacing = width;
                let segments = infill::scanlines(&region, base_angle, spacing, width * 0.2);
                chain_segments(segments, &region, width, spacing)
                    .into_iter()
                    .map(|points| infill_path(points, Role::SolidInfill, width))
                    .collect()
            } else {
                match settings.infill_pattern {
                    InfillPattern::Rectilinear | InfillPattern::Auto => {
                        let spacing = (width / density).max(width * 0.5);
                        let segments = infill::scanlines(&region, base_angle, spacing, width * 0.2);
                        chain_segments(segments, &region, width, spacing)
                            .into_iter()
                            .map(|points| infill_path(points, Role::SparseInfill, width))
                            .collect()
                    }
                    InfillPattern::Grid => {
                        // A grid is two scanline sets sharing the requested density, so each
                        // set is spaced twice as far apart; otherwise the layer is twice as
                        // dense as advertised.
                        let spacing = (width * 2.0 / density).max(width * 0.5);
                        let mut segments =
                            infill::scanlines(&region, base_angle, spacing, width * 0.2);
                        segments.extend(infill::scanlines(
                            &region,
                            base_angle + std::f64::consts::FRAC_PI_2,
                            spacing,
                            width * 0.2,
                        ));
                        chain_segments(segments, &region, width, spacing)
                            .into_iter()
                            .map(|points| infill_path(points, Role::SparseInfill, width))
                            .collect()
                    }
                    InfillPattern::Gyroid => {
                        // A gyroid cell spans several beads. A true isocontour is much
                        // denser than a scanline at the same nominal fill, so the larger
                        // cell keeps material and print time in the same range.
                        let period = (8.0 * width / density).clamp(4.0, 40.0);
                        infill::gyroid_paths(&region, layer.z, period, width * 0.2)
                            .into_iter()
                            .map(|points| {
                                let mut path = infill_path(points, Role::SparseInfill, width);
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
                        let spacing = (width * 2.0 / density).max(width * 0.5);
                        let segments =
                            infill::cubic_scanlines(&region, layer.z, spacing, width * 0.2);
                        chain_segments(segments, &region, width, spacing)
                            .into_iter()
                            .map(|points| infill_path(points, Role::SparseInfill, width))
                            .collect()
                    }
                    InfillPattern::Lightning => {
                        // A full PrusaSlicer-style branching solver belongs to Phase 4.
                        // This Phase 2 version keeps a sparse support skeleton under the
                        // model and a denser band directly beneath the top skin, so it
                        // saves material without leaving the skin floating over air.
                        let band = settings.top_solid_layers as usize + 2;
                        let spacing = if index + band >= layers.len() {
                            (width * 2.0 / density).max(width * 0.5)
                        } else {
                            (width * 6.0 / density).max(width * 2.0)
                        };
                        let segments = infill::scanlines(&region, base_angle, spacing, width * 0.2);
                        chain_segments(segments, &region, width, spacing)
                            .into_iter()
                            .map(|points| infill_path(points, Role::SparseInfill, width))
                            .collect()
                    }
                }
            };
            paths.extend(order_group(group, cursor));
        }

        if !support_shapes.is_empty() {
            let support_region = inset(&support_shapes, width * 0.35);
            let spacing = width * 2.0;
            let segments = infill::scanlines(
                &support_region,
                std::f64::consts::FRAC_PI_4,
                spacing,
                width * 0.2,
            );
            let support_paths = chain_segments(segments, &support_region, width, spacing)
                .into_iter()
                .map(|points| infill_path(points, Role::Support, width))
                .collect();
            paths.extend(order_group(support_paths, cursor));
        }

        if !paths.is_empty() {
            mark_boundary_crossings(&mut paths, &layer.shapes);
            let overhang = if first_emitted {
                Vec::new()
            } else {
                difference(&layer.shapes, &layers[index - 1].shapes)
            };
            mark_overhang(&mut paths, &overhang);
            let thickness_mm = match planned.last() {
                None => layer.z,
                Some(previous) => (layer.z - previous.z).max(1e-6),
            };
            planned.push(PlannedLayer {
                index,
                z: layer.z,
                thickness_mm,
                paths,
            });
            first_emitted = false;
        }
    }

    debug_assert!(planned.len() <= count);
    planned
}

/// Join consecutive scanlines into one path whenever the turn-around stays inside the
/// infill region. Without this every line is its own path, so the emitter travels and
/// (on profiles that retract on every travel) retracts once per line.
///
/// A turn-around steps off the region edge before crossing to the next line and steps back
/// onto it afterwards, so the connector bead clears the innermost perimeter instead of
/// being printed on top of it. The scanlines themselves keep their full length and
/// therefore their configured infill overlap with the wall.
fn chain_segments(
    segments: Vec<(Point, Point)>,
    region: &[crate::geom::Shape],
    width: f64,
    spacing: f64,
) -> Vec<Vec<Point>> {
    // Half a bead plus the infill overlap is 0.27 mm perpendicular to the edge; diagonal
    // infill needs the 1/cos(45 deg) factor along the line to get that far in.
    let trim = width * 0.85;
    // Consecutive lines are one spacing apart (sqrt(2) * spacing for the chained diagonal);
    // anything longer is a jump across a hole or a concavity, not a turn-around.
    let max_jump = spacing * 1.75;
    let mut paths: Vec<Vec<Point>> = Vec::new();
    let mut current: Vec<Point> = Vec::new();
    let mut previous: Option<(Point, Point)> = None;

    for (a, b) in segments {
        let join = match (previous, current.last().copied()) {
            (Some(_), Some(last)) => {
                let dx = a[0] - last[0];
                let dy = a[1] - last[1];
                (dx * dx + dy * dy).sqrt() <= max_jump
                    && !geom::segment_crosses_shapes(last, a, region)
            }
            _ => false,
        };
        // A detour needs room on both lines; on a sliver thinner than the step it would
        // double-extrude the sliver, so the turn-around stays on the edge there.
        let fits = |(start, end): (Point, Point)| {
            let dx = end[0] - start[0];
            let dy = end[1] - start[1];
            (dx * dx + dy * dy).sqrt() >= 3.0 * trim
        };
        let detour = previous.is_some_and(fits) && fits((a, b));
        if join {
            if detour {
                if let Some((start, end)) = previous {
                    current.push(pull_back(end, start, trim));
                }
                current.push(pull_back(a, b, trim));
            }
            current.push(a);
            current.push(b);
        } else {
            if !current.is_empty() {
                paths.push(std::mem::take(&mut current));
            }
            current.push(a);
            current.push(b);
        }
        previous = Some((a, b));
    }
    if !current.is_empty() {
        paths.push(current);
    }
    paths
}

fn infill_path(points: Vec<Point>, role: Role, width: f64) -> PlannedPath {
    PlannedPath {
        role,
        points,
        closed: false,
        width_mm: width,
        crosses_boundary: false,
        overhang: false,
    }
}

/// Mark paths that are printed over air. A path is overhanging when any of its
/// points falls in the part of this layer that the previous layer did not cover.
fn mark_overhang(paths: &mut [PlannedPath], overhang: &[crate::geom::Shape]) {
    if overhang.is_empty() {
        return;
    }
    for path in paths {
        path.overhang = path
            .points
            .iter()
            .any(|point| geom::point_in_shapes(*point, overhang));
    }
}

/// Move `point` `distance` towards `toward`, i.e. back along its own scanline.
fn pull_back(point: Point, toward: Point, distance: f64) -> Point {
    let dx = toward[0] - point[0];
    let dy = toward[1] - point[1];
    let length = (dx * dx + dy * dy).sqrt();
    if length <= distance || length < 1e-12 {
        return point;
    }
    [
        point[0] + dx / length * distance,
        point[1] + dy / length * distance,
    ]
}

/// Flag the paths whose travel leaves the part. The first path of a layer is left
/// unflagged: the layer change retraction already covers it.
fn mark_boundary_crossings(paths: &mut [PlannedPath], shapes: &[crate::geom::Shape]) {
    let mut cursor: Option<Point> = None;
    for path in paths.iter_mut() {
        if let (Some(previous), Some(start)) = (cursor, path.points.first()) {
            path.crosses_boundary = geom::segment_crosses_shapes(previous, *start, shapes);
        }
        cursor = path.points.last().copied();
    }
}

/// A layer is solid when it is within the top/bottom skin count or when it exposes
/// a horizontal surface against its neighbour.
fn is_solid_layer(layers: &[RawLayer], index: usize, settings: &PlanSettings) -> bool {
    let count = layers.len();
    let top_by_count = index >= count.saturating_sub(settings.top_solid_layers as usize);
    let bottom_by_count = index < settings.bottom_solid_layers as usize;
    if top_by_count || bottom_by_count {
        return true;
    }
    let exposed_top = match layers.get(index + 1) {
        None => true,
        Some(next) => area(&difference(&layers[index].shapes, &next.shapes)) > 0.5,
    };
    let exposed_bottom = if index == 0 {
        true
    } else {
        area(&difference(
            &layers[index].shapes,
            &layers[index - 1].shapes,
        )) > 0.5
    };
    exposed_top || exposed_bottom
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

    fn settings() -> PlanSettings {
        PlanSettings {
            layer_height_mm: 0.2,
            first_layer_height_mm: 0.2,
            width_mm: 0.45,
            first_layer_width_mm: 0.45,
            perimeters: 3,
            infill_density: 0.2,
            infill_pattern: InfillPattern::Rectilinear,
            top_solid_layers: 3,
            bottom_solid_layers: 3,
            infill_overlap_pct: 10.0,
        }
    }

    #[test]
    fn chained_scanlines_step_the_turn_around_off_the_region_edge() {
        // Two parallel lines one millimetre apart, the second running back the other way.
        // They chain into one path that ends both lines on the square's right edge (x = 10)
        // but crosses between them a little inside it.
        let region = square_layer(0.2).shapes;
        let segments = vec![([-5.0, 5.0], [10.0, 5.0]), ([10.0, 4.0], [-5.0, 4.0])];
        let paths = chain_segments(segments, &region, 0.45, 1.0);
        assert_eq!(paths.len(), 1, "consecutive lines must chain");
        let path = &paths[0];
        assert_eq!(path.len(), 6, "{path:?}");
        // The lines keep their full extent, so their wall overlap survives.
        assert!((path[0][0] + 5.0).abs() < 1e-9, "{path:?}");
        assert!((path[1][0] - 10.0).abs() < 1e-9, "{path:?}");
        assert!((path[4][0] - 10.0).abs() < 1e-9, "{path:?}");
        assert!((path[5][0] + 5.0).abs() < 1e-9, "{path:?}");
        // The connector itself runs 0.3825 mm inside the edge.
        assert!((path[2][0] - 9.6175).abs() < 1e-9, "{path:?}");
        assert!((path[3][0] - 9.6175).abs() < 1e-9, "{path:?}");
        assert!((path[2][1] - 5.0).abs() < 1e-9, "{path:?}");
        assert!((path[3][1] - 4.0).abs() < 1e-9, "{path:?}");
    }

    #[test]
    fn planned_infill_keeps_turn_arounds_off_the_region_edge() {
        // 10 layers with 3 bottom + 3 top solid leaves indices 3..=6 sparse.
        let layers: Vec<RawLayer> = (1..=10).map(|i| square_layer(0.2 * i as f64)).collect();
        let planned = plan(&layers, &settings(), None);
        let infill = planned[5]
            .paths
            .iter()
            .find(|p| p.role == Role::SparseInfill)
            .expect("sparse infill path");
        assert!(infill.points.len() > 2, "infill must be chained");
        // The region is the 20 mm square inset by 3 * 0.45 - 0.045, so its edge is at
        // 8.695. A connector must not run along it, because that bead would be printed on
        // top of the innermost perimeter.
        let edge = 10.0 - (3.0 * 0.45 - 0.45 * 0.1);
        for window in infill.points.windows(2) {
            let (a, b) = (window[0], window[1]);
            let along_edge_x = (a[0] - b[0]).abs() < 1e-9 && a[0] > edge - 0.1;
            let along_edge_y = (a[1] - b[1]).abs() < 1e-9 && a[1].abs() > edge - 0.1;
            assert!(
                !(along_edge_x || along_edge_y),
                "connector on the region edge: {a:?} -> {b:?}"
            );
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
        let planned = plan(&layers, &settings(), None);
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
}
