//! Toolpath planning: perimeters, solid skin and infill for every layer.

use crate::error::{Error, Result};
use crate::geom::{self, area, difference, inset, Point};
use crate::infill;
use crate::slicer::RawLayer;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    OuterPerimeter,
    InnerPerimeter,
    SolidInfill,
    SparseInfill,
}

impl Role {
    pub fn label(&self) -> &'static str {
        match self {
            Role::OuterPerimeter => "outer-perimeter",
            Role::InnerPerimeter => "inner-perimeter",
            Role::SolidInfill => "solid-infill",
            Role::SparseInfill => "sparse-infill",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InfillPattern {
    Rectilinear,
    Grid,
}

impl InfillPattern {
    pub fn parse(value: &str) -> Result<Self> {
        match value.trim().to_ascii_lowercase().replace('_', "-").as_str() {
            "rectilinear" | "lines" | "grid-lines" => Ok(InfillPattern::Rectilinear),
            "grid" => Ok(InfillPattern::Grid),
            other => Err(Error::config(format!(
                "unknown infill pattern '{other}': use rectilinear or grid"
            ))),
        }
    }

    pub fn label(&self) -> &'static str {
        match self {
            InfillPattern::Rectilinear => "rectilinear",
            InfillPattern::Grid => "grid",
        }
    }
}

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
}

#[derive(Debug, Clone)]
pub struct PlannedLayer {
    pub index: usize,
    pub z: f64,
    pub paths: Vec<PlannedPath>,
}

/// Build the ordered toolpaths for every sliced layer.
pub fn plan(layers: &[RawLayer], settings: &PlanSettings) -> Vec<PlannedLayer> {
    let mut planned = Vec::with_capacity(layers.len());
    let count = layers.len();

    for (index, layer) in layers.iter().enumerate() {
        if layer.shapes.is_empty() {
            continue;
        }
        let width = if index == 0 {
            settings.first_layer_width_mm
        } else {
            settings.width_mm
        };
        let mut paths: Vec<PlannedPath> = Vec::new();
        let mut cursor: Point = [0.0, 0.0];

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
        let distance = settings.perimeters as f64 * width
            - width * (settings.infill_overlap_pct / 100.0);
        let region = if distance > 0.0 {
            inset(&layer.shapes, distance)
        } else {
            layer.shapes.clone()
        };

        if area(&region) > 0.01 {
            let solid = is_solid_layer(layers, index, settings);
            let density = if solid {
                1.0
            } else {
                settings.infill_density.clamp(0.01, 1.0)
            };
            let spacing = (width / density).max(width * 0.5);
            let base_angle = std::f64::consts::FRAC_PI_4
                + if index % 2 == 0 {
                    0.0
                } else {
                    std::f64::consts::FRAC_PI_2
                };
            let mut segments =
                infill::scanlines(&region, base_angle, spacing, width * 0.2);
            if !solid && settings.infill_pattern == InfillPattern::Grid {
                segments.extend(infill::scanlines(
                    &region,
                    base_angle + std::f64::consts::FRAC_PI_2,
                    spacing,
                    width * 0.2,
                ));
            }
            let group: Vec<PlannedPath> = segments
                .into_iter()
                .map(|(a, b)| PlannedPath {
                    role: if solid {
                        Role::SolidInfill
                    } else {
                        Role::SparseInfill
                    },
                    points: vec![a, b],
                    closed: false,
                    width_mm: width,
                    crosses_boundary: false,
                })
                .collect();
            paths.extend(order_group(group, cursor));
        }

        if !paths.is_empty() {
            mark_boundary_crossings(&mut paths, &layer.shapes);
            planned.push(PlannedLayer {
                index,
                z: layer.z,
                paths,
            });
        }
    }

    debug_assert!(planned.len() <= count);
    planned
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
        RawLayer {
            z,
            shapes: normalize(&[vec![
                [-10.0, -10.0],
                [10.0, -10.0],
                [10.0, 10.0],
                [-10.0, 10.0],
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
    fn perimeters_are_inside_the_outline() {
        let layers = vec![square_layer(0.2)];
        let planned = plan(&layers, &settings());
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
        let planned = plan(&layers, &settings());
        let solid = planned[0]
            .paths
            .iter()
            .filter(|p| p.role == Role::SolidInfill)
            .count();
        assert!(solid > 0, "bottom skin must be solid");
    }

    #[test]
    fn empty_layers_are_skipped() {
        let layers = vec![RawLayer {
            z: 0.2,
            shapes: Vec::new(),
            open_chains: 0,
        }];
        assert!(plan(&layers, &settings()).is_empty());
    }
}
