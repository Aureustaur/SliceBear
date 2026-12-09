//! Per-part identity for firmware object tagging.
//!
//! The plate is sliced as one merged mesh, so the emitter cannot see which part a path
//! belongs to. Each packed part gets the convex hull of its XY footprint; a path is
//! assigned to the hull that contains its first point, or to the nearest hull when it
//! lies just outside (a brim, for example). Support paths stay untagged because they are
//! printed for the plate, not for one part.

use crate::placement::PackedPart;

/// One part on the plate, as the firmware sees it.
#[derive(Debug, Clone, PartialEq)]
pub struct PlateObject {
    /// Firmware-safe name: letters, digits and underscores only.
    pub name: String,
    /// Convex hull of the footprint, counter-clockwise, at most 32 points.
    pub hull: Vec<[f64; 2]>,
    pub center: [f64; 2],
    pub min: [f64; 2],
    pub max: [f64; 2],
}

impl PlateObject {
    /// Klipper `POLYGON=` value: `[[x,y],[x,y],...]`, three decimals, no spaces.
    pub fn polygon(&self) -> String {
        let points: Vec<String> = self
            .hull
            .iter()
            .map(|point| format!("[{:.3},{:.3}]", point[0], point[1]))
            .collect();
        format!("[{}]", points.join(","))
    }

    /// Klipper `CENTER=` value.
    pub fn center_text(&self) -> String {
        format!("{:.3},{:.3}", self.center[0], self.center[1])
    }
}

/// Build one object per packed part, in plate order.
pub fn from_parts(parts: &[PackedPart]) -> Vec<PlateObject> {
    parts
        .iter()
        .enumerate()
        .map(|(index, part)| {
            let mut points: Vec<[f64; 2]> = part
                .mesh
                .triangles
                .iter()
                .flat_map(|triangle| triangle.iter().map(|point| [point[0], point[1]]))
                .collect();
            let hull = convex_hull(&mut points);
            let (min, max) = part.mesh.bounds();
            PlateObject {
                name: format!("part_{}", index + 1),
                center: [(min[0] + max[0]) * 0.5, (min[1] + max[1]) * 0.5],
                min: [min[0], min[1]],
                max: [max[0], max[1]],
                hull,
            }
        })
        .collect()
}

/// Index of the object that owns a point: the hull that contains it, else the nearest
/// hull. `None` only when there are no objects.
pub fn object_at(objects: &[PlateObject], point: [f64; 2]) -> Option<usize> {
    let mut best: Option<(usize, f64)> = None;
    for (index, object) in objects.iter().enumerate() {
        let distance = distance_to_hull(&object.hull, point);
        if best.is_none_or(|(_, best_distance)| distance < best_distance - 1e-9) {
            best = Some((index, distance));
        }
    }
    best.map(|(index, _)| index)
}

/// Monotone-chain convex hull. The input is sorted and deduplicated in place. A
/// degenerate footprint falls back to its bounding box so the polygon is always valid.
fn convex_hull(points: &mut Vec<[f64; 2]>) -> Vec<[f64; 2]> {
    points.sort_by(|a, b| {
        a[0].partial_cmp(&b[0])
            .unwrap_or(std::cmp::Ordering::Equal)
            .then(a[1].partial_cmp(&b[1]).unwrap_or(std::cmp::Ordering::Equal))
    });
    points.dedup_by(|a, b| (a[0] - b[0]).abs() < 1e-9 && (a[1] - b[1]).abs() < 1e-9);
    let mut hull: Vec<[f64; 2]> = Vec::with_capacity(points.len() + 1);
    if points.len() < 3 {
        return bounding_box(points);
    }
    let cross = |o: [f64; 2], a: [f64; 2], b: [f64; 2]| {
        (a[0] - o[0]) * (b[1] - o[1]) - (a[1] - o[1]) * (b[0] - o[0])
    };
    for pass in 0..2 {
        let start = hull.len();
        let iter: Box<dyn Iterator<Item = &[f64; 2]>> = if pass == 0 {
            Box::new(points.iter())
        } else {
            Box::new(points.iter().rev())
        };
        for point in iter {
            while hull.len() >= start + 2
                && cross(hull[hull.len() - 2], hull[hull.len() - 1], *point) <= 1e-12
            {
                hull.pop();
            }
            hull.push(*point);
        }
        hull.pop();
    }
    if hull.len() < 3 {
        return bounding_box(points);
    }
    // Klipper accepts long polygons, but a 32-point outline is plenty for a mesh
    // footprint and keeps the DEFINE line readable.
    if hull.len() > 32 {
        let step = hull.len().div_ceil(32);
        hull = hull.into_iter().step_by(step).collect();
    }
    hull
}

fn bounding_box(points: &[[f64; 2]]) -> Vec<[f64; 2]> {
    let (mut min, mut max) = ([f64::INFINITY; 2], [f64::NEG_INFINITY; 2]);
    for point in points {
        min[0] = min[0].min(point[0]);
        min[1] = min[1].min(point[1]);
        max[0] = max[0].max(point[0]);
        max[1] = max[1].max(point[1]);
    }
    if !min[0].is_finite() {
        return Vec::new();
    }
    vec![
        [min[0], min[1]],
        [max[0], min[1]],
        [max[0], max[1]],
        [min[0], max[1]],
    ]
}

/// Zero inside the hull, else the distance to its nearest edge.
fn distance_to_hull(hull: &[[f64; 2]], point: [f64; 2]) -> f64 {
    if hull.len() < 3 {
        return f64::INFINITY;
    }
    let mut inside = false;
    let mut nearest = f64::INFINITY;
    for index in 0..hull.len() {
        let a = hull[index];
        let b = hull[(index + 1) % hull.len()];
        if (a[1] > point[1]) != (b[1] > point[1]) {
            let x = a[0] + (point[1] - a[1]) / (b[1] - a[1]) * (b[0] - a[0]);
            if point[0] < x {
                inside = !inside;
            }
        }
        nearest = nearest.min(distance_to_segment(a, b, point));
    }
    if inside {
        0.0
    } else {
        nearest
    }
}

fn distance_to_segment(a: [f64; 2], b: [f64; 2], point: [f64; 2]) -> f64 {
    let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
    let length_squared = dx * dx + dy * dy;
    let t = if length_squared <= 1e-18 {
        0.0
    } else {
        (((point[0] - a[0]) * dx + (point[1] - a[1]) * dy) / length_squared).clamp(0.0, 1.0)
    };
    let closest = [a[0] + t * dx, a[1] + t * dy];
    ((point[0] - closest[0]).powi(2) + (point[1] - closest[1]).powi(2)).sqrt()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mesh::Mesh;

    fn box_mesh(min: [f64; 3], max: [f64; 3]) -> Mesh {
        let mut mesh = Mesh {
            triangles: Vec::new(),
        };
        let corners = [
            [min[0], min[1], min[2]],
            [max[0], min[1], min[2]],
            [max[0], max[1], min[2]],
            [min[0], max[1], min[2]],
            [min[0], min[1], max[2]],
            [max[0], min[1], max[2]],
            [max[0], max[1], max[2]],
            [min[0], max[1], max[2]],
        ];
        for face in [
            [0, 3, 2, 1],
            [4, 5, 6, 7],
            [0, 1, 5, 4],
            [1, 2, 6, 5],
            [2, 3, 7, 6],
            [3, 0, 4, 7],
        ] {
            mesh.triangles
                .push([corners[face[0]], corners[face[1]], corners[face[2]]]);
            mesh.triangles
                .push([corners[face[0]], corners[face[2]], corners[face[3]]]);
        }
        mesh
    }

    fn part(name: &str, min: [f64; 3], max: [f64; 3]) -> PackedPart {
        PackedPart {
            name: name.to_string(),
            mesh: box_mesh(min, max),
            footprint_mm: [max[0] - min[0], max[1] - min[1]],
            position_mm: [min[0], min[1]],
            orientation: crate::placement::Orientation {
                matrix: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
                overhang_mm2: 0.0,
                contact_mm2: 0.0,
                center_of_mass_height_mm: 0.0,
                height_mm: max[2] - min[2],
            },
        }
    }

    #[test]
    fn each_part_gets_a_named_hull() {
        let objects = from_parts(&[
            part("a", [0.0, 0.0, 0.0], [10.0, 10.0, 5.0]),
            part("b", [20.0, 0.0, 0.0], [30.0, 10.0, 5.0]),
        ]);
        assert_eq!(objects.len(), 2);
        assert_eq!(objects[0].name, "part_1");
        assert_eq!(objects[1].name, "part_2");
        assert_eq!(objects[0].hull.len(), 4, "a box footprint is four corners");
        assert_eq!(objects[0].center, [5.0, 5.0]);
        assert_eq!(
            objects[0].polygon(),
            "[[0.000,0.000],[10.000,0.000],[10.000,10.000],[0.000,10.000]]"
        );
    }

    #[test]
    fn a_point_belongs_to_the_hull_that_holds_it() {
        let objects = from_parts(&[
            part("a", [0.0, 0.0, 0.0], [10.0, 10.0, 5.0]),
            part("b", [20.0, 0.0, 0.0], [30.0, 10.0, 5.0]),
        ]);
        assert_eq!(object_at(&objects, [5.0, 5.0]), Some(0));
        assert_eq!(object_at(&objects, [25.0, 5.0]), Some(1));
        // A brim sits just outside its part and still belongs to it.
        assert_eq!(object_at(&objects, [-1.0, 5.0]), Some(0));
        assert_eq!(object_at(&objects, [11.0, 5.0]), Some(0));
        assert_eq!(object_at(&objects, [19.0, 5.0]), Some(1));
        assert_eq!(object_at(&objects, [21.0, 5.0]), Some(1));
        assert_eq!(object_at(&[], [0.0, 0.0]), None);
    }

    #[test]
    fn a_long_hull_is_thinned_to_thirty_two_points() {
        let mut points: Vec<[f64; 2]> = (0..200)
            .map(|index| {
                let angle = std::f64::consts::TAU * index as f64 / 200.0;
                [angle.cos() * 10.0, angle.sin() * 10.0]
            })
            .collect();
        let hull = convex_hull(&mut points);
        assert!(hull.len() <= 32, "{} points", hull.len());
        assert!(hull.len() >= 6, "{} points", hull.len());
    }

    #[test]
    fn a_degenerate_footprint_falls_back_to_its_box() {
        let mut points = vec![[1.0, 1.0], [1.0, 1.0], [2.0, 2.0]];
        let hull = convex_hull(&mut points);
        assert_eq!(hull.len(), 4);
        assert_eq!(hull[0], [1.0, 1.0]);
        assert_eq!(hull[2], [2.0, 2.0]);
    }
}
