//! Planar polygon geometry built on `i_overlay`.
//!
//! A [`Shape`] is one outer contour followed by its holes, matching the
//! orientation contract of `i_overlay` (outer counter-clockwise, holes clockwise).
//! Everything the slicer does in 2D goes through this module so that the winding,
//! area and offset rules stay in one place.

use i_overlay::core::fill_rule::FillRule;
use i_overlay::core::overlay_rule::OverlayRule;
use i_overlay::float::single::SingleFloatOverlay;

/// A 2D point in millimetres.
pub type Point = [f64; 2];
/// A closed polygon ring.
pub type Contour = Vec<Point>;
/// One outer ring followed by zero or more hole rings.
pub type Shape = Vec<Contour>;
/// A set of disjoint shapes.
pub type Shapes = Vec<Shape>;

/// Vertices closer than this are treated as identical when chaining segments.
pub const SNAP: f64 = 1e-6;
/// Areas below this are treated as empty (mm^2).
pub const AREA_EPS: f64 = 1e-6;

/// Number of segments used to approximate the round joins of an inset band.
/// 24 segments keep the corner error below 0.002 mm for a 0.225 mm radius.
const ARC_SEGMENTS: usize = 24;

pub fn distance(a: Point, b: Point) -> f64 {
    ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2)).sqrt()
}

pub fn signed_area(contour: &[Point]) -> f64 {
    if contour.len() < 3 {
        return 0.0;
    }
    let mut sum = 0.0;
    for i in 0..contour.len() {
        let p = contour[i];
        let q = contour[(i + 1) % contour.len()];
        sum += p[0] * q[1] - q[0] * p[1];
    }
    sum * 0.5
}

pub fn contour_perimeter(contour: &[Point]) -> f64 {
    if contour.len() < 2 {
        return 0.0;
    }
    let mut sum = 0.0;
    for i in 0..contour.len() {
        sum += distance(contour[i], contour[(i + 1) % contour.len()]);
    }
    sum
}

/// Signed area of a shape: outer ring minus holes.
pub fn shape_area(shape: &Shape) -> f64 {
    shape.iter().map(|c| signed_area(c)).sum()
}

pub fn area(shapes: &[Shape]) -> f64 {
    shapes.iter().map(shape_area).sum()
}

pub fn total_perimeter(shapes: &[Shape]) -> f64 {
    shapes
        .iter()
        .flat_map(|s| s.iter())
        .map(|c| contour_perimeter(c))
        .sum()
}

/// Remove repeated and closing vertices.
pub fn clean_contour(contour: &[Point]) -> Contour {
    let mut out: Contour = Vec::with_capacity(contour.len());
    for p in contour {
        if !p[0].is_finite() || !p[1].is_finite() {
            continue;
        }
        match out.last() {
            Some(last) if distance(*last, *p) <= SNAP => {}
            _ => out.push(*p),
        }
    }
    while out.len() > 1 && distance(out[0], *out.last().unwrap()) <= SNAP {
        out.pop();
    }
    out
}

fn flatten(shapes: &[Shape]) -> Vec<Contour> {
    shapes.iter().flat_map(|s| s.iter().cloned()).collect()
}

/// Run a boolean operation. All rings are passed with the non-zero rule, which is
/// valid because every contour produced by this module already follows the
/// `i_overlay` winding contract.
pub fn overlay(subject: &[Shape], clip: &[Shape], rule: OverlayRule) -> Shapes {
    let subject = flatten(subject);
    if subject.is_empty() {
        return Vec::new();
    }
    let clip = flatten(clip);
    subject.overlay(&clip, rule, FillRule::NonZero)
}

pub fn union(subject: &[Shape], clip: &[Shape]) -> Shapes {
    overlay(subject, clip, OverlayRule::Union)
}

pub fn difference(subject: &[Shape], clip: &[Shape]) -> Shapes {
    overlay(subject, clip, OverlayRule::Difference)
}

/// Turn raw, possibly unordered rings into a normalized set of shapes.
/// Even-odd is used because raw mesh contours carry no reliable winding.
pub fn normalize(loops: &[Contour]) -> Shapes {
    if loops.is_empty() {
        return Vec::new();
    }
    let subject: Vec<Contour> = loops
        .iter()
        .map(|c| clean_contour(c))
        .filter(|c| c.len() >= 3)
        .collect();
    if subject.is_empty() {
        return Vec::new();
    }
    let empty: Vec<Contour> = Vec::new();
    let shapes: Shapes = subject.overlay(&empty, OverlayRule::Subject, FillRule::EvenOdd);
    shapes
        .into_iter()
        .filter(|s| shape_area(s) > AREA_EPS)
        .collect()
}

/// Intersection of two shape sets.
pub fn intersection(subject: &[Shape], clip: &[Shape]) -> Shapes {
    overlay(subject, clip, OverlayRule::Intersect)
}

/// Dilate by `distance` with the same Minkowski band that [`inset`] subtracts. The
/// result is the set of points within `distance` of the filled shapes, which is the
/// curve a brim loop is printed on.
pub fn outset(shapes: &[Shape], distance_mm: f64) -> Shapes {
    if distance_mm <= 0.0 || shapes.is_empty() {
        return shapes.to_vec();
    }
    let band = boundary_band(shapes, distance_mm);
    if band.is_empty() {
        return shapes.to_vec();
    }
    union(shapes, &[band])
}

/// Printable XY area of the plate. A brim is clipped to this outline so it never
/// reaches past the edge of the bed.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum PlateBoundary {
    Rect { min: Point, max: Point },
    Circle { center: Point, radius: f64 },
}

impl PlateBoundary {
    /// The plate outline as a single closed contour, counter-clockwise.
    pub fn shape(&self) -> Shape {
        match *self {
            PlateBoundary::Rect { min, max } => vec![vec![
                [min[0], min[1]],
                [max[0], min[1]],
                [max[0], max[1]],
                [min[0], max[1]],
            ]],
            PlateBoundary::Circle { center, radius } => vec![circle(center, radius)],
        }
    }

    pub fn contains(&self, point: Point) -> bool {
        match *self {
            PlateBoundary::Rect { min, max } => {
                point[0] >= min[0] - SNAP
                    && point[1] >= min[1] - SNAP
                    && point[0] <= max[0] + SNAP
                    && point[1] <= max[1] + SNAP
            }
            PlateBoundary::Circle { center, radius } => {
                (point[0] - center[0]).hypot(point[1] - center[1]) <= radius + SNAP
            }
        }
    }
}

/// Erode by `distance` using a boundary band subtraction.
///
/// The band is the Minkowski sum of every boundary edge with a disc of radius
/// `distance`, built from one quad per edge and one polygon per vertex. Subtracting
/// it leaves exactly the points at least `distance` away from the original boundary,
/// which is the offset curve the perimeters are printed on.
pub fn inset(shapes: &[Shape], distance_mm: f64) -> Shapes {
    if distance_mm <= 0.0 || shapes.is_empty() {
        return shapes.to_vec();
    }
    let band = boundary_band(shapes, distance_mm);
    if band.is_empty() {
        return shapes.to_vec();
    }
    difference(shapes, &[band])
}

fn boundary_band(shapes: &[Shape], distance_mm: f64) -> Shape {
    let mut contours: Shape = Vec::new();
    for shape in shapes {
        for contour in shape {
            if contour.len() < 2 {
                continue;
            }
            for i in 0..contour.len() {
                let a = contour[i];
                let b = contour[(i + 1) % contour.len()];
                if distance(a, b) <= SNAP {
                    continue;
                }
                contours.push(edge_quad(a, b, distance_mm));
            }
            for p in contour {
                contours.push(circle(*p, distance_mm));
            }
        }
    }
    contours
}

fn edge_quad(a: Point, b: Point, half_width: f64) -> Contour {
    let dx = b[0] - a[0];
    let dy = b[1] - a[1];
    let len = (dx * dx + dy * dy).sqrt();
    if len <= SNAP {
        return Vec::new();
    }
    let nx = -dy / len * half_width;
    let ny = dx / len * half_width;
    let mut quad = vec![
        [a[0] + nx, a[1] + ny],
        [b[0] + nx, b[1] + ny],
        [b[0] - nx, b[1] - ny],
        [a[0] - nx, a[1] - ny],
    ];
    if signed_area(&quad) < 0.0 {
        quad.reverse();
    }
    quad
}

fn circle(center: Point, radius: f64) -> Contour {
    let mut ring = Vec::with_capacity(ARC_SEGMENTS);
    for i in 0..ARC_SEGMENTS {
        let theta = std::f64::consts::TAU * (i as f64) / (ARC_SEGMENTS as f64);
        ring.push([
            center[0] + radius * theta.cos(),
            center[1] + radius * theta.sin(),
        ]);
    }
    ring
}

fn orientation(p: Point, q: Point, r: Point) -> f64 {
    (q[0] - p[0]) * (r[1] - p[1]) - (q[1] - p[1]) * (r[0] - p[0])
}

/// Proper segment crossing. Touching, collinear and near-tangent cases do not count,
/// so an infill connector that hugs the region boundary still chains.
fn segments_cross(a: Point, b: Point, c: Point, d: Point) -> bool {
    const EPS: f64 = 1e-9;
    let o1 = orientation(a, b, c);
    let o2 = orientation(a, b, d);
    let o3 = orientation(c, d, a);
    let o4 = orientation(c, d, b);
    let straddles = |x: f64, y: f64| (x > EPS && y < -EPS) || (x < -EPS && y > EPS);
    straddles(o1, o2) && straddles(o3, o4)
}

/// Does the straight travel from `a` to `b` leave the part through any contour?
/// Used to decide whether a travel needs a retraction.
pub fn segment_crosses_shapes(a: Point, b: Point, shapes: &[Shape]) -> bool {
    for contour in shapes.iter().flat_map(|shape| shape.iter()) {
        for i in 0..contour.len() {
            let c = contour[i];
            let d = contour[(i + 1) % contour.len()];
            if segments_cross(a, b, c, d) {
                return true;
            }
        }
    }
    false
}

/// Is `point` inside a closed ring? Boundary points count as inside, which matters
/// for the overhang classifier: a perimeter centreline can sit exactly on a shared
/// boundary between two layers.
pub fn point_in_contour(point: Point, contour: &[Point]) -> bool {
    if contour.len() < 3 {
        return false;
    }
    for i in 0..contour.len() {
        let a = contour[i];
        let b = contour[(i + 1) % contour.len()];
        if point_on_segment(point, a, b) {
            return true;
        }
    }
    let mut inside = false;
    for i in 0..contour.len() {
        let a = contour[i];
        let b = contour[(i + 1) % contour.len()];
        if (a[1] > point[1]) != (b[1] > point[1]) {
            let x = a[0] + (point[1] - a[1]) * (b[0] - a[0]) / (b[1] - a[1]);
            if x > point[0] {
                inside = !inside;
            }
        }
    }
    inside
}

fn point_on_segment(p: Point, a: Point, b: Point) -> bool {
    const EPS: f64 = 1e-9;
    let cross = (b[0] - a[0]) * (p[1] - a[1]) - (b[1] - a[1]) * (p[0] - a[0]);
    if cross.abs() > EPS {
        return false;
    }
    let dot = (p[0] - a[0]) * (b[0] - a[0]) + (p[1] - a[1]) * (b[1] - a[1]);
    let len2 = (b[0] - a[0]).powi(2) + (b[1] - a[1]).powi(2);
    dot >= -EPS && dot <= len2 + EPS
}

/// Is `point` inside the outer ring and outside every hole?
pub fn point_in_shape(point: Point, shape: &Shape) -> bool {
    let Some(outer) = shape.first() else {
        return false;
    };
    point_in_contour(point, outer) && !shape[1..].iter().any(|hole| point_in_contour(point, hole))
}

pub fn point_in_shapes(point: Point, shapes: &[Shape]) -> bool {
    shapes.iter().any(|shape| point_in_shape(point, shape))
}

/// Axis aligned bounds as `(min, max)`.
pub fn bounds(shapes: &[Shape]) -> Option<(Point, Point)> {
    let mut min = [f64::INFINITY, f64::INFINITY];
    let mut max = [f64::NEG_INFINITY, f64::NEG_INFINITY];
    let mut any = false;
    for contour in shapes.iter().flat_map(|s| s.iter()) {
        for p in contour {
            any = true;
            min[0] = min[0].min(p[0]);
            min[1] = min[1].min(p[1]);
            max[0] = max[0].max(p[0]);
            max[1] = max[1].max(p[1]);
        }
    }
    if any {
        Some((min, max))
    } else {
        None
    }
}

/// Rotate a point by `angle` radians around the origin.
pub fn rotate(p: Point, angle: f64) -> Point {
    let (sin, cos) = angle.sin_cos();
    [p[0] * cos - p[1] * sin, p[0] * sin + p[1] * cos]
}

/// Inverse of [`rotate`].
pub fn rotate_inv(p: Point, angle: f64) -> Point {
    rotate(p, -angle)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn square(size: f64) -> Shape {
        vec![vec![[0.0, 0.0], [size, 0.0], [size, size], [0.0, size]]]
    }

    #[test]
    fn area_of_unit_square_is_positive() {
        assert!((shape_area(&square(10.0)) - 100.0).abs() < 1e-9);
    }

    #[test]
    fn inset_erodes_each_side() {
        let inset = inset(&[square(10.0)], 1.0);
        assert_eq!(inset.len(), 1);
        assert!((shape_area(&inset[0]) - 64.0).abs() < 0.05);
    }

    #[test]
    fn inset_past_collapse_is_empty() {
        let inset = inset(&[square(4.0)], 3.0);
        assert!(area(&inset) < AREA_EPS);
    }

    #[test]
    fn normalize_builds_holes_from_unordered_rings() {
        let outer = vec![[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0]];
        let hole = vec![[3.0, 3.0], [3.0, 7.0], [7.0, 7.0], [7.0, 3.0]];
        let shapes = normalize(&[outer, hole]);
        assert_eq!(shapes.len(), 1);
        assert_eq!(shapes[0].len(), 2);
        assert!((area(&shapes) - 84.0).abs() < 1e-6);
    }

    #[test]
    fn travels_inside_a_shape_do_not_cross_it() {
        let shapes = normalize(&[vec![[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0]]]);
        assert!(!segment_crosses_shapes([2.0, 2.0], [8.0, 8.0], &shapes));
        assert!(segment_crosses_shapes([2.0, 2.0], [20.0, 5.0], &shapes));
    }

    #[test]
    fn point_containment_handles_holes_and_edges() {
        let outer = vec![[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0]];
        let hole = vec![[3.0, 3.0], [3.0, 7.0], [7.0, 7.0], [7.0, 3.0]];
        let shapes = normalize(&[outer, hole]);
        assert!(point_in_shapes([1.0, 1.0], &shapes));
        assert!(!point_in_shapes([5.0, 5.0], &shapes));
        assert!(point_in_shapes([0.0, 5.0], &shapes));
        assert!(!point_in_shapes([11.0, 5.0], &shapes));
    }

    #[test]
    fn difference_removes_overlap() {
        let a = square(10.0);
        let b = vec![vec![[5.0, 0.0], [15.0, 0.0], [15.0, 10.0], [5.0, 10.0]]];
        let d = difference(&[a], &[b]);
        assert!((area(&d) - 50.0).abs() < 1e-6);
    }
}
