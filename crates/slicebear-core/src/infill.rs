//! Scanline infill. Lines are generated in a rotated frame so the spacing is exact,
//! then rotated back, which keeps the output independent of the model position.

use crate::geom::{self, rotate, rotate_inv, Point, Shape};

/// Clip a set of parallel lines against the region.
///
/// `angle_rad` is the direction of the lines, `spacing_mm` the distance between
/// them and `min_length_mm` drops slivers too short to extrude cleanly.
pub fn scanlines(
    shapes: &[Shape],
    angle_rad: f64,
    spacing_mm: f64,
    min_length_mm: f64,
) -> Vec<(Point, Point)> {
    scanlines_phase(shapes, angle_rad, spacing_mm, min_length_mm, 0.0)
}

/// Scanlines with a phase offset in `[0, 1)`. The cubic pattern uses this to shift its
/// lattice by one cell across layers, producing a three-dimensional cell structure rather
/// than a stack of identical grids.
pub fn scanlines_phase(
    shapes: &[Shape],
    angle_rad: f64,
    spacing_mm: f64,
    min_length_mm: f64,
    phase: f64,
) -> Vec<(Point, Point)> {
    let rows = scanline_rows(shapes, angle_rad, spacing_mm, min_length_mm, phase);
    let mut segments = Vec::new();
    for (a, b) in rows.into_iter().flatten() {
        // Alternate direction so consecutive lines end where the next one
        // starts, which lets the planner chain them without travelling.
        if segments.len() % 2 == 0 {
            segments.push((a, b));
        } else {
            segments.push((b, a));
        }
    }
    segments
}

/// Generate scanline segments grouped by row in the rotated frame. Every segment
/// stays canonically oriented `(left, right)` in the rotated frame so monotone
/// strip chaining can alternate direction per strip without breaking parity.
pub(crate) fn scanline_rows(
    shapes: &[Shape],
    angle_rad: f64,
    spacing_mm: f64,
    min_length_mm: f64,
    phase: f64,
) -> Vec<Vec<(Point, Point)>> {
    if spacing_mm <= 0.0 || shapes.is_empty() {
        return Vec::new();
    }

    // Rotate the region so the requested lines become horizontal.
    let mut rings: Vec<Vec<Point>> = Vec::new();
    for contour in shapes.iter().flat_map(|shape| shape.iter()) {
        if contour.len() < 3 {
            continue;
        }
        rings.push(contour.iter().map(|p| rotate_inv(*p, angle_rad)).collect());
    }
    if rings.is_empty() {
        return Vec::new();
    }

    let mut y_min = f64::INFINITY;
    let mut y_max = f64::NEG_INFINITY;
    for ring in &rings {
        for p in ring {
            y_min = y_min.min(p[1]);
            y_max = y_max.max(p[1]);
        }
    }
    if !y_min.is_finite() || y_max - y_min <= 1e-9 {
        return Vec::new();
    }

    let phase = phase.rem_euclid(1.0);
    let ys: Vec<f64> = if phase == 0.0
        && y_max - y_min >= spacing_mm * 0.25
        && y_min + spacing_mm * 0.5 >= y_max
    {
        // Thin-strip safeguard: sample one centered row when a strip is narrower than half a spacing.
        vec![(y_min + y_max) * 0.5]
    } else {
        let mut out = Vec::new();
        let mut y = y_min + spacing_mm * (0.5 + phase);
        while y < y_max {
            out.push(y);
            y += spacing_mm;
        }
        out
    };

    let mut rows = Vec::with_capacity(ys.len());
    for y in ys {
        let mut crossings: Vec<f64> = Vec::new();
        for ring in &rings {
            for i in 0..ring.len() {
                let a = ring[i];
                let b = ring[(i + 1) % ring.len()];
                if (a[1] <= y) != (b[1] <= y) {
                    let t = (y - a[1]) / (b[1] - a[1]);
                    crossings.push(a[0] + t * (b[0] - a[0]));
                }
            }
        }
        crossings.sort_by(|a, b| a.total_cmp(b));
        let mut row = Vec::new();
        let mut i = 0;
        while i + 1 < crossings.len() {
            let x0 = crossings[i];
            let x1 = crossings[i + 1];
            if x1 - x0 > min_length_mm {
                let a = rotate([x0, y], angle_rad);
                let b = rotate([x1, y], angle_rad);
                row.push((a, b));
            }
            i += 2;
        }
        rows.push(row);
    }
    rows
}

/// Two perpendicular scanline sets, shifted by a Z-dependent phase. A 2D slice through a
/// cubic lattice looks like this: the phase makes the cells advance through the model while
/// the two directions keep the structure isotropic in plan.
pub fn cubic_scanlines(
    shapes: &[Shape],
    z: f64,
    spacing_mm: f64,
    min_length_mm: f64,
) -> Vec<(Point, Point)> {
    if spacing_mm <= 0.0 {
        return Vec::new();
    }
    let phase = (z / (spacing_mm * 2.0)).rem_euclid(1.0);
    let mut segments = scanlines_phase(shapes, 0.0, spacing_mm, min_length_mm, phase);
    segments.extend(scanlines_phase(
        shapes,
        std::f64::consts::FRAC_PI_2,
        spacing_mm,
        min_length_mm,
        phase,
    ));
    segments
}

/// The two directions of a non-crossing cross-hatch.
#[derive(Debug, Default)]
pub struct CrossHatch {
    /// Full scanlines of the first direction; the planner chains these as usual.
    pub first: Vec<(Point, Point)>,
    /// Pieces of the second direction, each cut clear of every crossing.
    pub second: Vec<(Point, Point)>,
}

/// Two perpendicular scanline sets on one layer that never overlap. The first direction
/// keeps its full lines. Every line of the second direction is cut where it crosses one
/// of them, leaving one bead width clear, so no point of the layer is extruded twice and
/// the crossing does not swell.
///
/// This is denser than a grid at the crossings and weaker there, because the two beads
/// only touch. Use `Grid` when a continuous beam matters more than an even bead.
pub fn crosshatch(
    shapes: &[Shape],
    angle_rad: f64,
    spacing_mm: f64,
    width_mm: f64,
    min_length_mm: f64,
) -> CrossHatch {
    let first = scanlines(shapes, angle_rad, spacing_mm, min_length_mm);
    let across = scanlines(
        shapes,
        angle_rad + std::f64::consts::FRAC_PI_2,
        spacing_mm,
        min_length_mm,
    );
    let second = across
        .into_iter()
        .flat_map(|(a, b)| cut_around_crossings(a, b, &first, width_mm * 0.5, min_length_mm))
        .collect();
    CrossHatch { first, second }
}

/// The pieces of `a`-`b` that stay clear of `others`: a band of `clearance_mm` on each
/// side of every crossing is removed, and pieces shorter than `min_length_mm` are dropped.
fn cut_around_crossings(
    a: Point,
    b: Point,
    others: &[(Point, Point)],
    clearance_mm: f64,
    min_length_mm: f64,
) -> Vec<(Point, Point)> {
    let length = geom::distance(a, b);
    if length <= 0.0 {
        return Vec::new();
    }
    let direction = [(b[0] - a[0]) / length, (b[1] - a[1]) / length];
    let mut cuts: Vec<(f64, f64)> = others
        .iter()
        .filter_map(|(c, d)| segment_intersection_t(a, b, *c, *d))
        .map(|t| {
            let at = t * length;
            (
                (at - clearance_mm).max(0.0),
                (at + clearance_mm).min(length),
            )
        })
        .collect();
    cuts.sort_by(|x, y| x.0.total_cmp(&y.0));

    let mut pieces = Vec::new();
    let mut start = 0.0; // where the current clear piece begins
    let at = |distance: f64| {
        [
            a[0] + direction[0] * distance,
            a[1] + direction[1] * distance,
        ]
    };
    for (cut_start, cut_end) in cuts {
        if cut_start > start + min_length_mm {
            pieces.push((at(start), at(cut_start)));
        }
        start = start.max(cut_end);
    }
    if length > start + min_length_mm {
        pieces.push((at(start), at(length)));
    }
    pieces
}

/// Parameter along `a`-`b` (0..1) where it crosses `c`-`d`, or `None` when the two
/// segments are parallel or do not meet.
fn segment_intersection_t(a: Point, b: Point, c: Point, d: Point) -> Option<f64> {
    let r = [b[0] - a[0], b[1] - a[1]];
    let s = [d[0] - c[0], d[1] - c[1]];
    let denominator = r[0] * s[1] - r[1] * s[0];
    if denominator.abs() < 1e-12 {
        return None;
    }
    let q = [c[0] - a[0], c[1] - a[1]];
    let t = (q[0] * s[1] - q[1] * s[0]) / denominator;
    let u = (q[0] * r[1] - q[1] * r[0]) / denominator;
    ((0.0..=1.0).contains(&t) && (0.0..=1.0).contains(&u)).then_some(t)
}

/// A true gyroid isocontour at one Z plane. The implicit surface
///
/// ```text
/// sin(kx)cos(ky) + sin(ky)cos(kz) + sin(kz)cos(kx) = 0
/// ```
///
/// is sampled on a grid and contoured with marching squares, then the pieces are chained
/// into deterministic polylines. `period_mm` controls cell size: smaller cells mean more
/// wall surface and therefore more material. The function is evaluated with the rounded
/// model coordinates and a fixed grid origin, so the same model always yields the same
/// paths.
pub fn gyroid_paths(
    shapes: &[Shape],
    z: f64,
    period_mm: f64,
    min_length_mm: f64,
) -> Vec<Vec<Point>> {
    if period_mm <= 0.0 || shapes.is_empty() {
        return Vec::new();
    }
    let Some((min, max)) = geom::bounds(shapes) else {
        return Vec::new();
    };
    let width = max[0] - min[0];
    let depth = max[1] - min[1];
    if width <= 1e-9 || depth <= 1e-9 {
        return Vec::new();
    }

    // Four samples per gyroid cell are enough to keep the contour recognisable while
    // keeping a 100 mm part in the same order of magnitude as scanline infill. The
    // previous eight-samples-per-cell grid produced millions of tiny segments.
    let step = (period_mm / 4.0).clamp(1.0, 2.5);
    let nx = ((width / step).ceil() as usize).clamp(2, 160);
    let ny = ((depth / step).ceil() as usize).clamp(2, 160);
    let dx = width / nx as f64;
    let dy = depth / ny as f64;
    let k = std::f64::consts::TAU / period_mm;
    let phase_z = k * z;

    let field = |x: f64, y: f64| {
        (k * x).sin() * (k * y).cos()
            + (k * y).sin() * phase_z.cos()
            + phase_z.sin() * (k * x).cos()
    };

    let indexed = geom::IndexedShapes::build(shapes);
    let mut segments: Vec<(Point, Point)> = Vec::new();
    for j in 0..ny {
        let y0 = min[1] + j as f64 * dy;
        let y1 = y0 + dy;
        for i in 0..nx {
            let x0 = min[0] + i as f64 * dx;
            let x1 = x0 + dx;
            let corners = [[x0, y0], [x1, y0], [x1, y1], [x0, y1]];
            let values = corners.map(|[x, y]| field(x, y));
            let points = marching_cell(&corners, &values);
            if points.len() != 2 {
                continue;
            }
            let midpoint = [
                (points[0][0] + points[1][0]) * 0.5,
                (points[0][1] + points[1][1]) * 0.5,
            ];
            if geom::distance(points[0], points[1]) < min_length_mm * 0.5
                || !indexed.contains(midpoint)
                || !indexed.contains(points[0])
                || !indexed.contains(points[1])
                || indexed.segment_crosses(points[0], points[1])
            {
                continue;
            }
            segments.push((points[0], points[1]));
        }
    }

    let mut paths = chain_open_segments(segments);
    paths.retain(|path| path_length(path) >= min_length_mm);
    paths
}

fn marching_cell(corners: &[Point; 4], values: &[f64; 4]) -> Vec<Point> {
    const EDGES: [(usize, usize); 4] = [(0, 1), (1, 2), (2, 3), (3, 0)];
    let mut points = Vec::with_capacity(4);
    for (a, b) in EDGES {
        let (va, vb) = (values[a], values[b]);
        if (va < 0.0) == (vb < 0.0) || (va - vb).abs() < 1e-15 {
            continue;
        }
        let t = va / (va - vb);
        points.push([
            corners[a][0] + (corners[b][0] - corners[a][0]) * t,
            corners[a][1] + (corners[b][1] - corners[a][1]) * t,
        ]);
    }
    points
}

fn path_length(points: &[Point]) -> f64 {
    points
        .windows(2)
        .map(|pair| geom::distance(pair[0], pair[1]))
        .sum()
}

/// Chain arbitrary open segments by shared endpoints. Gyroid contours are not ordered
/// scanlines, so the generic scanline chaining rule in the planner cannot be used.
fn chain_open_segments(segments: Vec<(Point, Point)>) -> Vec<Vec<Point>> {
    use std::collections::HashMap;

    const SNAP: f64 = 1e-5;
    let key = |p: Point| ((p[0] / SNAP).round() as i64, (p[1] / SNAP).round() as i64);
    let mut adjacency: HashMap<(i64, i64), Vec<usize>> = HashMap::new();
    for (index, (a, b)) in segments.iter().enumerate() {
        adjacency.entry(key(*a)).or_default().push(index);
        adjacency.entry(key(*b)).or_default().push(index);
    }
    let mut used = vec![false; segments.len()];
    let mut paths = Vec::new();
    for start in 0..segments.len() {
        if used[start] {
            continue;
        }
        used[start] = true;
        let (a, b) = segments[start];
        let mut path = vec![a, b];
        let mut current = b;
        while let Some(candidates) = adjacency.get(&key(current)) {
            let Some(next) = candidates.iter().copied().find(|index| !used[*index]) else {
                break;
            };
            used[next] = true;
            let (a, b) = segments[next];
            if key(a) == key(current) {
                path.push(b);
                current = b;
            } else {
                path.push(a);
                current = a;
            }
        }
        paths.push(path);
    }
    paths
}

/// Check whether a direct turn-around connector `p -> q` stays inside `region`.
#[inline]
fn valid_connector(
    p: Point,
    q: Point,
    max_jump: f64,
    indexed: &geom::IndexedShapes,
) -> Option<f64> {
    let dist = geom::distance(p, q);
    if dist > max_jump {
        return None;
    }
    let mid = [(p[0] + q[0]) * 0.5, (p[1] + q[1]) * 0.5];
    if !indexed.segment_crosses(p, q) && (indexed.contains(mid) || indexed.near_boundary(mid, 0.02))
    {
        Some(dist)
    } else {
        None
    }
}

/// Partition row-grouped scanlines into contiguous monotone strips so a region
/// with holes or concavities prints each contiguous strip end-to-end instead of
/// ping-ponging across holes and emitting hundreds of retractions.
pub(crate) fn chain_scanline_rows(
    rows: Vec<Vec<(Point, Point)>>,
    region: &[crate::geom::Shape],
    width: f64,
    spacing: f64,
) -> Vec<Vec<Point>> {
    if rows.is_empty() {
        return Vec::new();
    }
    let indexed = geom::IndexedShapes::build(region);
    let max_jump = (spacing * 2.5).max(width * 2.5);

    let mut strips: Vec<Vec<(Point, Point)>> = Vec::new();
    let mut active: Vec<usize> = Vec::new();

    for row in rows {
        if row.is_empty() {
            active.clear();
            continue;
        }
        let mut candidates: Vec<(f64, usize, usize)> = Vec::new();
        for &strip_idx in &active {
            let (pa, pb) = *strips[strip_idx].last().unwrap();
            for (seg_idx, &(a, b)) in row.iter().enumerate() {
                let d_left = valid_connector(pa, a, max_jump, &indexed);
                let d_right = valid_connector(pb, b, max_jump, &indexed);
                let best = match (d_left, d_right) {
                    (Some(dl), Some(dr)) => Some(dl.min(dr)),
                    (Some(dl), None) => Some(dl),
                    (None, Some(dr)) => Some(dr),
                    (None, None) => None,
                };
                if let Some(d) = best {
                    candidates.push((d, strip_idx, seg_idx));
                }
            }
        }
        candidates.sort_by(|x, y| x.0.total_cmp(&y.0));

        let mut used_strip = vec![false; strips.len()];
        let mut used_seg = vec![false; row.len()];
        let mut next_active = Vec::new();

        for (_, strip_idx, seg_idx) in candidates {
            if used_strip[strip_idx] || used_seg[seg_idx] {
                continue;
            }
            used_strip[strip_idx] = true;
            used_seg[seg_idx] = true;
            strips[strip_idx].push(row[seg_idx]);
            next_active.push(strip_idx);
        }

        for (seg_idx, &seg) in row.iter().enumerate() {
            if !used_seg[seg_idx] {
                let idx = strips.len();
                strips.push(vec![seg]);
                next_active.push(idx);
            }
        }
        active = next_active;
    }

    let mut paths: Vec<Vec<Point>> = Vec::new();
    let mut remaining = strips;
    let mut cursor: Point = [0.0, 0.0];

    while !remaining.is_empty() {
        let mut best_idx = 0usize;
        let mut best_dist = f64::INFINITY;
        let mut best_reverse_strip = false;
        let mut best_flip_first = false;

        for (idx, strip) in remaining.iter().enumerate() {
            let first = strip[0];
            let last = *strip.last().unwrap();
            let options = [
                (false, false, geom::distance(cursor, first.0)),
                (false, true, geom::distance(cursor, first.1)),
                (true, false, geom::distance(cursor, last.0)),
                (true, true, geom::distance(cursor, last.1)),
            ];
            for (rev, flip, dist) in options {
                if dist < best_dist - 1e-12 {
                    best_dist = dist;
                    best_idx = idx;
                    best_reverse_strip = rev;
                    best_flip_first = flip;
                }
            }
        }

        let mut strip = remaining.swap_remove(best_idx);
        if best_reverse_strip {
            strip.reverse();
        }

        let mut current: Vec<Point> = Vec::new();
        for (i, (a, b)) in strip.into_iter().enumerate() {
            let (start, end) = if (i % 2 == 1) ^ best_flip_first {
                (b, a)
            } else {
                (a, b)
            };
            if let Some(&prev_end) = current.last() {
                if valid_connector(prev_end, start, max_jump, &indexed).is_some() {
                    current.push(start);
                    current.push(end);
                } else {
                    paths.push(std::mem::take(&mut current));
                    current.push(start);
                    current.push(end);
                }
            } else {
                current.push(start);
                current.push(end);
            }
        }
        if let Some(&last_pt) = current.last() {
            cursor = last_pt;
        }
        if !current.is_empty() {
            paths.push(current);
        }
    }
    paths
}

/// Join consecutive scanlines into one path whenever the turn-around stays inside the
/// infill region. Without this every line is its own path, so the emitter travels and
/// (on profiles that retract on every travel) retracts once per line.
pub(crate) fn chain_segments(
    segments: Vec<(Point, Point)>,
    region: &[crate::geom::Shape],
    width: f64,
    spacing: f64,
) -> Vec<Vec<Point>> {
    let indexed = geom::IndexedShapes::build(region);
    let max_jump = (spacing * 2.5).max(width * 2.5);
    let mut paths: Vec<Vec<Point>> = Vec::new();
    let mut current: Vec<Point> = Vec::new();

    for (a, b) in segments {
        let join = current
            .last()
            .copied()
            .is_some_and(|last| valid_connector(last, a, max_jump, &indexed).is_some());
        if join {
            current.push(a);
            current.push(b);
        } else {
            if !current.is_empty() {
                paths.push(std::mem::take(&mut current));
            }
            current.push(a);
            current.push(b);
        }
    }
    if !current.is_empty() {
        paths.push(current);
    }
    paths
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geom::{area, normalize};

    fn square(size: f64) -> Vec<Shape> {
        normalize(&[vec![[0.0, 0.0], [size, 0.0], [size, size], [0.0, size]]])
    }

    #[test]
    fn horizontal_scanlines_stay_inside_the_square() {
        let shapes = square(10.0);
        let segments = scanlines(&shapes, 0.0, 1.0, 0.1);
        assert!(!segments.is_empty());
        for (a, b) in &segments {
            assert!((a[1] - b[1]).abs() < 1e-9);
            assert!(a[0] >= -1e-9 && b[0] <= 10.0 + 1e-9);
        }
    }

    #[test]
    fn diagonal_scanlines_have_the_requested_angle() {
        let shapes = square(10.0);
        let segments = scanlines(&shapes, std::f64::consts::FRAC_PI_4, 1.0, 0.1);
        assert!(!segments.is_empty());
        for (a, b) in &segments {
            // Lines alternate direction, so fold the heading into [0, pi).
            let angle = (b[1] - a[1])
                .atan2(b[0] - a[0])
                .rem_euclid(std::f64::consts::PI);
            assert!((angle - std::f64::consts::FRAC_PI_4).abs() < 1e-6);
        }
    }

    #[test]
    fn consecutive_scanlines_alternate_direction() {
        let shapes = square(10.0);
        let segments = scanlines(&shapes, 0.0, 1.0, 0.1);
        assert!(segments.len() > 2);
        // Line 0 runs +X, line 1 runs -X, and their y values differ by one spacing.
        assert!(segments[0].1[0] > segments[0].0[0]);
        assert!(segments[1].1[0] < segments[1].0[0]);
        assert!((segments[1].0[1] - segments[0].0[1] - 1.0).abs() < 1e-9);
        assert!((segments[0].1[0] - segments[1].0[0]).abs() < 1e-9);
    }

    #[test]
    fn tighter_spacing_produces_more_lines() {
        let shapes = square(10.0);
        let sparse = scanlines(&shapes, 0.0, 2.0, 0.1).len();
        let dense = scanlines(&shapes, 0.0, 0.5, 0.1).len();
        assert!(dense > sparse * 3);
    }

    #[test]
    fn cross_hatch_keeps_the_two_directions_apart() {
        let shapes = square(20.0);
        let width = 0.45;
        let spacing = 5.0;
        let hatch = crosshatch(&shapes, 0.0, spacing, width, 0.1);
        assert!(!hatch.first.is_empty());
        assert!(!hatch.second.is_empty());

        // The first direction is untouched: same number of full lines as a plain scan.
        assert_eq!(
            hatch.first.len(),
            scanlines(&shapes, 0.0, spacing, 0.1).len()
        );

        // No cut piece may reach a crossing line: the gap is one bead width.
        for (a, b) in &hatch.second {
            assert!((a[0] - b[0]).abs() < 1e-9, "second direction is vertical");
            let (low, high) = (a[1].min(b[1]), a[1].max(b[1]));
            for (c, _) in &hatch.first {
                let crossing = c[1];
                assert!(
                    !(crossing > low + width * 0.5 - 1e-6 && crossing < high - width * 0.5 + 1e-6),
                    "piece {low:.3}..{high:.3} reaches the crossing at {crossing:.3}"
                );
            }
        }
    }

    #[test]
    fn cross_hatch_cuts_material_only_at_the_crossings() {
        let shapes = square(20.0);
        let width = 0.45;
        let spacing = 5.0;
        let hatch = crosshatch(&shapes, 0.0, spacing, width, 0.1);
        let full: f64 = scanlines(&shapes, std::f64::consts::FRAC_PI_2, spacing, 0.1)
            .iter()
            .map(|(a, b)| geom::distance(*a, *b))
            .sum();
        let cut: f64 = hatch
            .second
            .iter()
            .map(|(a, b)| geom::distance(*a, *b))
            .sum();
        // The gaps take real material, but most of every line survives.
        assert!(cut < full * 0.98, "{cut} of {full}");
        assert!(cut > full * 0.6, "{cut} of {full}");
        // Four lines, each cut at four crossings, so more pieces than lines.
        assert!(hatch.second.len() > 8, "{} pieces", hatch.second.len());
    }

    #[test]
    fn empty_region_produces_nothing() {
        let empty: Vec<Shape> = Vec::new();
        assert!(scanlines(&empty, 0.0, 1.0, 0.1).is_empty());
        assert!(area(&empty) == 0.0);
        assert!(gyroid_paths(&empty, 1.0, 4.0, 0.1).is_empty());
        assert!(cubic_scanlines(&empty, 1.0, 1.0, 0.1).is_empty());
        let hatch = crosshatch(&empty, 0.0, 1.0, 0.45, 0.1);
        assert!(hatch.first.is_empty() && hatch.second.is_empty());
    }

    #[test]
    fn gyroid_contours_stay_inside_the_region() {
        let shapes = square(20.0);
        let paths = gyroid_paths(&shapes, 2.0, 4.0, 0.1);
        assert!(!paths.is_empty());
        for path in &paths {
            assert!(path.len() >= 2);
            for point in path {
                assert!(
                    geom::point_in_shapes(*point, &shapes),
                    "gyroid point outside the region: {point:?}"
                );
            }
            for pair in path.windows(2) {
                assert!(
                    !geom::segment_crosses_shapes(pair[0], pair[1], &shapes),
                    "gyroid segment leaves the region: {pair:?}"
                );
            }
        }
    }

    #[test]
    fn gyroid_contours_do_not_cross_a_hole() {
        let outer = vec![[0.0, 0.0], [20.0, 0.0], [20.0, 20.0], [0.0, 20.0]];
        let hole = vec![[7.0, 7.0], [13.0, 7.0], [13.0, 13.0], [7.0, 13.0]];
        let shapes = normalize(&[outer, hole]);
        let paths = gyroid_paths(&shapes, 2.0, 4.0, 0.1);
        assert!(!paths.is_empty());
        for path in &paths {
            for point in path {
                assert!(
                    geom::point_in_shapes(*point, &shapes),
                    "gyroid point inside the hole: {point:?}"
                );
            }
            for pair in path.windows(2) {
                assert!(!geom::segment_crosses_shapes(pair[0], pair[1], &shapes));
            }
        }
    }

    #[test]
    fn gyroid_contours_stay_inside_a_concave_region() {
        // An L-shaped region: a contour that only checked the bounding box would be free
        // to cut through the missing quadrant.
        let shapes = normalize(&[vec![
            [0.0, 0.0],
            [20.0, 0.0],
            [20.0, 5.0],
            [5.0, 5.0],
            [5.0, 20.0],
            [0.0, 20.0],
        ]]);
        let paths = gyroid_paths(&shapes, 2.0, 4.0, 0.1);
        assert!(!paths.is_empty());
        for point in paths.iter().flatten() {
            assert!(
                geom::point_in_shapes(*point, &shapes),
                "gyroid point outside the concave region: {point:?}"
            );
        }
    }

    #[test]
    fn cubic_phase_advances_with_z() {
        let shapes = square(20.0);
        let low = cubic_scanlines(&shapes, 0.0, 2.0, 0.1);
        let high = cubic_scanlines(&shapes, 2.0, 2.0, 0.1);
        assert!(!low.is_empty());
        assert!(!high.is_empty());
        assert_ne!(low[0].0, high[0].0);
    }

    #[test]
    fn monotone_chaining_groups_ring_without_ping_ponging_across_hole() {
        let outer = vec![[0.0, 0.0], [20.0, 0.0], [20.0, 20.0], [0.0, 20.0]];
        let hole = vec![[6.0, 6.0], [14.0, 6.0], [14.0, 14.0], [6.0, 14.0]];
        let shapes = normalize(&[outer, hole]);
        let rows = scanline_rows(&shapes, 0.0, 1.0, 0.2, 0.0);
        let paths = chain_scanline_rows(rows, &shapes, 0.45, 1.0);
        assert!(
            paths.len() <= 4,
            "ring must chain into <= 4 monotone strips, got {}",
            paths.len()
        );
        for path in &paths {
            for win in path.windows(3) {
                let d1 = [win[1][0] - win[0][0], win[1][1] - win[0][1]];
                let d2 = [win[2][0] - win[1][0], win[2][1] - win[1][1]];
                let l1 = (d1[0] * d1[0] + d1[1] * d1[1]).sqrt();
                let l2 = (d2[0] * d2[0] + d2[1] * d2[1]).sqrt();
                if l1 > 1e-6 && l2 > 1e-6 {
                    let cos_a = (d1[0] * d2[0] + d1[1] * d2[1]) / (l1 * l2);
                    assert!(
                        cos_a > -0.99,
                        "detected 180-degree backtracking detour in {win:?}"
                    );
                }
            }
        }
    }
}
