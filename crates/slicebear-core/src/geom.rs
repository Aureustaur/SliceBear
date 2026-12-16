//! Planar polygon geometry built on `i_overlay`.
//!
//! A [`Shape`] is one outer contour followed by its holes, matching the
//! orientation contract of `i_overlay` (outer counter-clockwise, holes clockwise).
//! Everything the slicer does in 2D goes through this module so that the winding,
//! area and offset rules stay in one place.

use i_overlay::core::fill_rule::FillRule;
use i_overlay::core::overlay_rule::OverlayRule;
use i_overlay::float::single::SingleFloatOverlay;
use i_overlay::mesh::float::outline::offset::OutlineOffset;
use i_overlay::mesh::float::style::{LineJoin, OutlineStyle};
use i_overlay::mesh::math::MathMode;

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

/// Normalize mesh slice contours with the non-zero rule.
///
/// Mesh triangle winding gives outer rings and holes opposite directions. Overlapping
/// closed shells with the same winding add up and fill as one solid union instead of
/// cancelling into a hollow intersection.
pub fn normalize_nonzero(loops: &[Contour]) -> Shapes {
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
    let shapes: Shapes = subject.overlay(&empty, OverlayRule::Subject, FillRule::NonZero);
    shapes
        .into_iter()
        .filter(|s| shape_area(s) > AREA_EPS)
        .collect()
}

/// Intersection of two shape sets.
pub fn intersection(subject: &[Shape], clip: &[Shape]) -> Shapes {
    overlay(subject, clip, OverlayRule::Intersect)
}

/// Dilate by `distance` using `i_overlay`'s native polygon offsetter. The result is
/// the set of points within `distance` of the filled shapes, which is the curve a brim
/// loop is printed on.
pub fn outset(shapes: &[Shape], distance_mm: f64) -> Shapes {
    if distance_mm <= 0.0 || shapes.is_empty() {
        return shapes.to_vec();
    }
    let style = OutlineStyle::new(distance_mm)
        .line_join(LineJoin::Round(std::f64::consts::TAU / ARC_SEGMENTS as f64))
        .math(MathMode::Float);
    let result = shapes.to_vec().outline(&style);
    result
        .into_iter()
        .filter(|s| shape_area(s) > AREA_EPS)
        .collect()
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

/// Erode by `distance` using `i_overlay`'s native polygon offsetter.
///
/// This leaves the points at least `distance` inside the original boundary, which is
/// the offset curve the perimeters are printed on.
pub fn inset(shapes: &[Shape], distance_mm: f64) -> Shapes {
    if distance_mm <= 0.0 || shapes.is_empty() {
        return shapes.to_vec();
    }
    let style = OutlineStyle::new(-distance_mm)
        .line_join(LineJoin::Round(std::f64::consts::TAU / 48.0))
        .miter_min_turn(0.0)
        .math(MathMode::Float);
    let result = shapes.to_vec().outline_as::<i64>(&style);
    result
        .into_iter()
        .filter(|s| shape_area(s) > AREA_EPS)
        .collect()
}

/// Offset outer contours and holes independently in millimetres.
///
/// Positive `outer_mm` grows outer contours; negative shrinks them. Positive
/// `hole_mm` grows holes; negative shrinks them. If an offset would erase a
/// shape, that shape keeps its original geometry so thin parts never vanish.
pub fn offset_outer_and_holes(shapes: &[Shape], outer_mm: f64, hole_mm: f64) -> Shapes {
    if (outer_mm.abs() < 1e-12 && hole_mm.abs() < 1e-12) || shapes.is_empty() {
        return shapes.to_vec();
    }
    let mut out = Vec::new();
    for shape in shapes {
        let Some(outer) = shape.first() else {
            continue;
        };
        let outer_base = normalize(std::slice::from_ref(outer));
        if outer_base.is_empty() {
            continue;
        }
        let outer_offset = if outer_mm > 0.0 {
            outset(&outer_base, outer_mm)
        } else if outer_mm < 0.0 {
            inset(&outer_base, -outer_mm)
        } else {
            outer_base
        };
        if outer_offset.is_empty() {
            out.push(shape.clone());
            continue;
        }
        if shape.len() == 1 {
            out.extend(outer_offset);
            continue;
        }
        let mut holes = Vec::new();
        for hole in &shape[1..] {
            let base = normalize(std::slice::from_ref(hole));
            if base.is_empty() {
                continue;
            }
            let offset = if hole_mm > 0.0 {
                outset(&base, hole_mm)
            } else if hole_mm < 0.0 {
                inset(&base, -hole_mm)
            } else {
                base
            };
            holes.extend(offset);
        }
        let result = if holes.is_empty() {
            outer_offset
        } else {
            difference(&outer_offset, &holes)
        };
        if result.is_empty() {
            out.push(shape.clone());
        } else {
            out.extend(result);
        }
    }
    out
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

/// Y-slab indexed 2D shapes for fast, exact `contains` and `segment_crosses` queries
/// when testing thousands of points or segments against the same layer contours.
#[derive(Debug, Clone)]
pub struct IndexedShapes {
    shapes: Vec<IndexedShape>,
}

#[derive(Debug, Clone)]
struct IndexedShape {
    outer: IndexedContour,
    holes: Vec<IndexedContour>,
}

#[derive(Debug, Clone)]
struct IndexedContour {
    min: Point,
    max: Point,
    edges: Vec<(Point, Point)>,
    bands: Vec<Vec<u32>>,
    inv_band_h: f64,
}

impl IndexedContour {
    fn build(contour: &[Point]) -> Option<Self> {
        if contour.len() < 3 {
            return None;
        }
        let mut min = [f64::INFINITY, f64::INFINITY];
        let mut max = [f64::NEG_INFINITY, f64::NEG_INFINITY];
        let mut edges = Vec::with_capacity(contour.len());
        for i in 0..contour.len() {
            let a = contour[i];
            let b = contour[(i + 1) % contour.len()];
            min[0] = min[0].min(a[0]);
            min[1] = min[1].min(a[1]);
            max[0] = max[0].max(a[0]);
            max[1] = max[1].max(a[1]);
            edges.push((a, b));
        }
        let span_y = (max[1] - min[1]).max(1e-9);
        let band_count = (edges.len() / 8).clamp(1, 64);
        let inv_band_h = band_count as f64 / span_y;
        let mut bands = vec![Vec::new(); band_count];
        for (idx, &(a, b)) in edges.iter().enumerate() {
            let y0 = a[1].min(b[1]);
            let y1 = a[1].max(b[1]);
            let lo = (((y0 - min[1]) * inv_band_h).floor() as isize)
                .clamp(0, band_count as isize - 1) as usize;
            let hi = (((y1 - min[1]) * inv_band_h).floor() as isize)
                .clamp(0, band_count as isize - 1) as usize;
            let idx = idx as u32;
            for band in &mut bands[lo..=hi] {
                band.push(idx);
            }
        }
        Some(Self {
            min,
            max,
            edges,
            bands,
            inv_band_h,
        })
    }

    #[inline]
    fn band_for_y(&self, y: f64) -> usize {
        let count = self.bands.len() as isize;
        (((y - self.min[1]) * self.inv_band_h).floor() as isize).clamp(0, count - 1) as usize
    }

    fn contains(&self, point: Point) -> bool {
        const EPS: f64 = 1e-9;
        if point[0] < self.min[0] - EPS
            || point[0] > self.max[0] + EPS
            || point[1] < self.min[1] - EPS
            || point[1] > self.max[1] + EPS
        {
            return false;
        }
        let band = &self.bands[self.band_for_y(point[1])];
        let mut inside = false;
        for &edge_idx in band {
            let (a, b) = self.edges[edge_idx as usize];
            if point_on_segment(point, a, b) {
                return true;
            }
            if (a[1] > point[1]) != (b[1] > point[1]) {
                let x = a[0] + (point[1] - a[1]) * (b[0] - a[0]) / (b[1] - a[1]);
                if x > point[0] {
                    inside = !inside;
                }
            }
        }
        inside
    }

    fn crosses_segment(&self, a: Point, b: Point) -> bool {
        const EPS: f64 = 1e-9;
        let seg_min_x = a[0].min(b[0]);
        let seg_max_x = a[0].max(b[0]);
        let seg_min_y = a[1].min(b[1]);
        let seg_max_y = a[1].max(b[1]);
        if seg_max_x < self.min[0] - EPS
            || seg_min_x > self.max[0] + EPS
            || seg_max_y < self.min[1] - EPS
            || seg_min_y > self.max[1] + EPS
        {
            return false;
        }
        let lo = self.band_for_y(seg_min_y);
        let hi = self.band_for_y(seg_max_y);
        for band in &self.bands[lo..=hi] {
            for &edge_idx in band {
                let (c, d) = self.edges[edge_idx as usize];
                if c[0].max(d[0]) < seg_min_x - EPS || c[0].min(d[0]) > seg_max_x + EPS {
                    continue;
                }
                if segments_cross(a, b, c, d) {
                    return true;
                }
            }
        }
        false
    }

    fn edge_within_radius(&self, center: Point, radius: f64) -> bool {
        if center[0] + radius < self.min[0]
            || center[0] - radius > self.max[0]
            || center[1] + radius < self.min[1]
            || center[1] - radius > self.max[1]
        {
            return false;
        }
        let r2 = radius * radius;
        let lo = self.band_for_y(center[1] - radius);
        let hi = self.band_for_y(center[1] + radius);
        for band in &self.bands[lo..=hi] {
            for &edge_idx in band {
                let (a, b) = self.edges[edge_idx as usize];
                if a[0].max(b[0]) < center[0] - radius || a[0].min(b[0]) > center[0] + radius {
                    continue;
                }
                if point_to_segment_dist2(center, a, b) < r2 {
                    return true;
                }
            }
        }
        false
    }
}

#[inline]
fn point_to_segment_dist2(p: Point, a: Point, b: Point) -> f64 {
    let dx = b[0] - a[0];
    let dy = b[1] - a[1];
    let len2 = dx * dx + dy * dy;
    if len2 <= 1e-18 {
        let ex = p[0] - a[0];
        let ey = p[1] - a[1];
        return ex * ex + ey * ey;
    }
    let t = (((p[0] - a[0]) * dx + (p[1] - a[1]) * dy) / len2).clamp(0.0, 1.0);
    let ex = p[0] - (a[0] + dx * t);
    let ey = p[1] - (a[1] + dy * t);
    ex * ex + ey * ey
}

impl IndexedShapes {
    pub fn build(shapes: &[Shape]) -> Self {
        let indexed = shapes
            .iter()
            .filter_map(|shape| {
                let outer = IndexedContour::build(shape.first()?)?;
                let holes = shape[1..]
                    .iter()
                    .filter_map(|hole| IndexedContour::build(hole))
                    .collect();
                Some(IndexedShape { outer, holes })
            })
            .collect();
        Self { shapes: indexed }
    }

    pub fn len(&self) -> usize {
        self.shapes.len()
    }

    pub fn island_index(&self, point: Point) -> Option<usize> {
        if let Some(idx) = self
            .shapes
            .iter()
            .position(|s| s.outer.contains(point) && !s.holes.iter().any(|h| h.contains(point)))
        {
            return Some(idx);
        }
        // Fallback: nearest shape bounding-box center (handles points slightly outside due to rounding)
        self.shapes
            .iter()
            .enumerate()
            .min_by(|(_, a), (_, b)| {
                let ca = [
                    (a.outer.min[0] + a.outer.max[0]) * 0.5,
                    (a.outer.min[1] + a.outer.max[1]) * 0.5,
                ];
                let cb = [
                    (b.outer.min[0] + b.outer.max[0]) * 0.5,
                    (b.outer.min[1] + b.outer.max[1]) * 0.5,
                ];
                let da = (point[0] - ca[0]).hypot(point[1] - ca[1]);
                let db = (point[0] - cb[0]).hypot(point[1] - cb[1]);
                da.total_cmp(&db)
            })
            .map(|(i, _)| i)
    }

    pub fn is_empty(&self) -> bool {
        self.shapes.is_empty()
    }

    pub fn contains(&self, point: Point) -> bool {
        self.shapes.iter().any(|shape| {
            shape.outer.contains(point) && !shape.holes.iter().any(|hole| hole.contains(point))
        })
    }

    pub fn near_boundary(&self, point: Point, radius: f64) -> bool {
        self.shapes.iter().any(|shape| {
            shape.outer.edge_within_radius(point, radius)
                || shape
                    .holes
                    .iter()
                    .any(|hole| hole.edge_within_radius(point, radius))
        })
    }

    pub fn segment_crosses(&self, a: Point, b: Point) -> bool {
        self.shapes.iter().any(|shape| {
            shape.outer.crosses_segment(a, b)
                || shape.holes.iter().any(|hole| hole.crosses_segment(a, b))
        })
    }

    /// True if an open disc `(center, radius)` overlaps any filled region of these shapes.
    pub fn intersects_disc(&self, center: Point, radius: f64) -> bool {
        if self.shapes.is_empty() || radius <= 0.0 {
            return false;
        }
        let r2 = radius * radius;
        for shape in &self.shapes {
            if center[0] + radius < shape.outer.min[0]
                || center[0] - radius > shape.outer.max[0]
                || center[1] + radius < shape.outer.min[1]
                || center[1] - radius > shape.outer.max[1]
            {
                continue;
            }
            // Case 1: disc centre is inside the filled shape (inside outer and outside all holes).
            if shape.outer.contains(center) && !shape.holes.iter().any(|hole| hole.contains(center))
            {
                return true;
            }
            // Case 2: disc boundary crosses the outer ring or any hole boundary.
            if shape.outer.edge_within_radius(center, radius)
                || shape
                    .holes
                    .iter()
                    .any(|hole| hole.edge_within_radius(center, radius))
            {
                return true;
            }
            // Case 3: entire shape lies inside the disc.
            if let Some(&(v, _)) = shape.outer.edges.first() {
                let dx = v[0] - center[0];
                let dy = v[1] - center[1];
                if dx * dx + dy * dy < r2 {
                    return true;
                }
            }
        }
        false
    }
}

/// Deterministic multi-threaded map using `std::thread::scope` (zero external dependencies).
/// Preserves exact input order so output is byte-for-byte identical regardless of core count.
pub fn par_map<T, R, F>(items: &[T], f: F) -> Vec<R>
where
    T: Sync,
    R: Send,
    F: Fn(usize, &T) -> R + Sync,
{
    if items.is_empty() {
        return Vec::new();
    }
    let workers = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(1)
        .min(items.len());
    if workers <= 1 || items.len() < 4 {
        return items
            .iter()
            .enumerate()
            .map(|(i, item)| f(i, item))
            .collect();
    }
    let chunk_size = items.len().div_ceil(workers);
    let f_ref = &f;
    let chunks: Vec<Vec<R>> = std::thread::scope(|scope| {
        let handles: Vec<_> = items
            .chunks(chunk_size)
            .enumerate()
            .map(|(chunk_idx, chunk)| {
                let base = chunk_idx * chunk_size;
                scope.spawn(move || {
                    chunk
                        .iter()
                        .enumerate()
                        .map(|(offset, item)| f_ref(base + offset, item))
                        .collect::<Vec<R>>()
                })
            })
            .collect();
        handles
            .into_iter()
            .map(|handle| handle.join().expect("worker thread panicked"))
            .collect()
    });
    let mut out = Vec::with_capacity(items.len());
    for chunk in chunks {
        out.extend(chunk);
    }
    out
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

/// Squared perpendicular distance from point `p` to segment `a`..`b`.
#[inline]
fn rdp_point_segment_dist_sq(p: Point, a: Point, b: Point) -> f64 {
    let dx = b[0] - a[0];
    let dy = b[1] - a[1];
    let len_sq = dx * dx + dy * dy;
    if len_sq <= 1e-18 {
        let px = p[0] - a[0];
        let py = p[1] - a[1];
        return px * px + py * py;
    }
    let t = (((p[0] - a[0]) * dx + (p[1] - a[1]) * dy) / len_sq).clamp(0.0, 1.0);
    let px = p[0] - (a[0] + t * dx);
    let py = p[1] - (a[1] + t * dy);
    px * px + py * py
}

/// Returns indices to keep after iterative Ramer-Douglas-Peucker simplification.
pub fn simplify_rdp_indices(points: &[Point], epsilon: f64) -> Vec<usize> {
    if points.len() <= 2 || epsilon <= 0.0 {
        return (0..points.len()).collect();
    }
    let eps_sq = epsilon * epsilon;
    let mut keep = vec![false; points.len()];
    keep[0] = true;
    keep[points.len() - 1] = true;
    let mut stack = vec![(0usize, points.len() - 1)];

    while let Some((start, end)) = stack.pop() {
        if end <= start + 1 {
            continue;
        }
        let a = points[start];
        let b = points[end];
        let mut max_d = -1.0;
        let mut split = start;
        for (i, &pt) in points.iter().enumerate().take(end).skip(start + 1) {
            let d = rdp_point_segment_dist_sq(pt, a, b);
            if d > max_d {
                max_d = d;
                split = i;
            }
        }
        if max_d > eps_sq {
            keep[split] = true;
            stack.push((start, split));
            stack.push((split, end));
        }
    }

    keep.iter()
        .enumerate()
        .filter_map(|(i, &k)| if k { Some(i) } else { None })
        .collect()
}

/// RDP indices for a closed loop (preserves at least 3 vertices).
pub fn simplify_rdp_closed_indices(ring: &[Point], epsilon: f64) -> Vec<usize> {
    if ring.len() <= 3 || epsilon <= 0.0 {
        return (0..ring.len()).collect();
    }
    let mut closed = Vec::with_capacity(ring.len() + 1);
    closed.extend_from_slice(ring);
    closed.push(ring[0]);
    let mut idxs = simplify_rdp_indices(&closed, epsilon);
    if idxs.last() == Some(&ring.len()) {
        idxs.pop();
    }
    if idxs.len() < 3 {
        (0..ring.len()).collect()
    } else {
        idxs
    }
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

    fn square_with_hole(outer: f64, hole_min: f64, hole_max: f64) -> Shapes {
        normalize(&[
            vec![[0.0, 0.0], [outer, 0.0], [outer, outer], [0.0, outer]],
            vec![
                [hole_min, hole_min],
                [hole_min, hole_max],
                [hole_max, hole_max],
                [hole_max, hole_min],
            ],
        ])
    }

    #[test]
    fn outer_and_hole_offsets_are_independent() {
        let shapes = square_with_hole(20.0, 7.0, 13.0);
        let outer_only = offset_outer_and_holes(&shapes, 0.5, 0.0);
        assert!(point_in_shapes([-0.25, 10.0], &outer_only));
        assert!(!point_in_shapes([-0.75, 10.0], &outer_only));
        assert!(
            point_in_shapes([6.75, 10.0], &outer_only),
            "a contour offset must not move the hole"
        );
        assert!(!point_in_shapes([7.25, 10.0], &outer_only));

        let hole_only = offset_outer_and_holes(&shapes, 0.0, -0.5);
        assert!(!point_in_shapes([-0.25, 10.0], &hole_only));
        assert!(
            point_in_shapes([7.25, 10.0], &hole_only),
            "negative hole compensation must shrink the hole"
        );
        assert!(!point_in_shapes([7.75, 10.0], &hole_only));
    }

    #[test]
    fn hole_offset_grows_the_hole_without_moving_the_outer_contour() {
        let shapes = square_with_hole(20.0, 7.0, 13.0);
        let compensated = offset_outer_and_holes(&shapes, 0.0, 0.5);
        assert_eq!(compensated.len(), 1);
        assert!(!point_in_shapes([6.75, 10.0], &compensated));
        assert!(point_in_shapes([6.25, 10.0], &compensated));
        assert!(!point_in_shapes([-0.25, 10.0], &compensated));
    }

    #[test]
    fn an_offset_that_would_erase_a_thin_part_keeps_it() {
        let thin = vec![square(0.3)];
        let safe = offset_outer_and_holes(&thin, -0.5, 0.0);
        assert_eq!(safe.len(), 1);
        assert!((area(&safe) - 0.09).abs() < 1e-6);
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
    fn nonzero_normalize_unions_overlapping_closed_rings() {
        let a = vec![[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0]];
        let b = vec![[5.0, 0.0], [15.0, 0.0], [15.0, 10.0], [5.0, 10.0]];
        let shapes = normalize_nonzero(&[a, b]);
        assert_eq!(shapes.len(), 1);
        assert!((area(&shapes) - 150.0).abs() < 1e-6);
    }

    #[test]
    fn nonzero_normalize_keeps_opposite_winding_holes() {
        let outer = vec![[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0]];
        let hole = vec![[3.0, 3.0], [3.0, 7.0], [7.0, 7.0], [7.0, 3.0]];
        let shapes = normalize_nonzero(&[outer, hole]);
        assert_eq!(shapes.len(), 1);
        assert_eq!(shapes[0].len(), 2);
        assert!((area(&shapes) - 84.0).abs() < 1e-6);
    }

    #[test]
    fn difference_removes_overlap() {
        let a = square(10.0);
        let b = vec![vec![[5.0, 0.0], [15.0, 0.0], [15.0, 10.0], [5.0, 10.0]]];
        let d = difference(&[a], &[b]);
        assert!((area(&d) - 50.0).abs() < 1e-6);
    }
}
