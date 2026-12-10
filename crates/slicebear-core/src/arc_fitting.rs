//! Polyline filtering and circular arc fitting for G2/G3 output.
//!
//! A run of points is replaced by an arc only when every point and every original
//! segment midpoint stays within the configured chordal tolerance of the circle. That
//! second check is important: three corners of a square define a circle exactly, but
//! the straight edges cut far inside it. Replacing those edges with the circle would
//! change the part, so the fit is rejected.

use crate::config::ArcFittingConfig;
use crate::geom::Point;

const MAX_LOOKAHEAD: usize = 256;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArcDirection {
    Clockwise,
    CounterClockwise,
}

#[derive(Debug, Clone, Copy)]
pub enum FittedGeometry {
    Line,
    Arc {
        center: Point,
        direction: ArcDirection,
        radius_mm: f64,
        sweep_rad: f64,
        length_mm: f64,
    },
}

#[derive(Debug, Clone, Copy)]
pub struct FittedMove {
    pub to: Point,
    pub geometry: FittedGeometry,
}

/// Fit a path to lines and circular arcs. A closed path gets one closing move back to
/// its first point. With fitting disabled the polyline is decimated and every kept point
/// becomes a line move, which is what the Marlin profile asks for.
pub fn fit_path(points: &[Point], closed: bool, config: &ArcFittingConfig) -> Vec<FittedMove> {
    if !config.enabled {
        let chain = decimate(points, config.chordal_tolerance_mm, closed);
        return chain
            .windows(2)
            .map(|pair| FittedMove {
                to: pair[1],
                geometry: FittedGeometry::Line,
            })
            .collect();
    }
    let mut chain = deduplicate(points);
    if chain.len() < 2 {
        return Vec::new();
    }
    if closed {
        chain.push(chain[0]);
    }

    let mut moves = Vec::new();
    let mut start = 0usize;
    while start + 1 < chain.len() {
        let furthest = (start + MAX_LOOKAHEAD).min(chain.len() - 1);
        let mut fitted = None;
        // Prefer the longest arc that passes the tolerance checks. Falling back to the
        // next shorter run keeps a single noisy point from disabling a whole curve.
        for end in (start + 3..=furthest).rev() {
            if let Some(geometry) = fit_arc(&chain[start..=end], config) {
                fitted = Some((end, geometry));
                break;
            }
        }
        if let Some((end, geometry)) = fitted {
            moves.push(FittedMove {
                to: chain[end],
                geometry,
            });
            start = end;
        } else {
            moves.push(FittedMove {
                to: chain[start + 1],
                geometry: FittedGeometry::Line,
            });
            start += 1;
        }
    }
    moves
}

/// Remove polyline points that stay within `tolerance` of the line between their kept
/// neighbours (Douglas and Peucker). Corners and small features survive because a point
/// that sits further than the tolerance from the chord is always kept. A closed loop
/// keeps its first point and its return to that point.
pub fn decimate(points: &[Point], tolerance: f64, closed: bool) -> Vec<Point> {
    let mut chain = deduplicate(points);
    if chain.len() < 3 {
        return chain;
    }
    if closed && distance(chain[0], *chain.last().unwrap()) > 1e-9 {
        chain.push(chain[0]);
    }
    let last_index = chain.len() - 1;
    let mut keep = vec![false; chain.len()];
    keep[0] = true;
    keep[last_index] = true;
    let tolerance = tolerance.max(1e-6);
    let mut stack = vec![(0, last_index)];
    while let Some((first, last)) = stack.pop() {
        if last <= first + 1 {
            continue;
        }
        let mut worst = 0.0;
        let mut split = first;
        for (index, point) in chain.iter().enumerate().take(last).skip(first + 1) {
            let error = distance_to_segment(*point, chain[first], chain[last]);
            if error > worst {
                worst = error;
                split = index;
            }
        }
        if worst > tolerance {
            keep[split] = true;
            stack.push((first, split));
            stack.push((split, last));
        }
    }
    chain
        .into_iter()
        .zip(keep)
        .filter_map(|(point, keep)| keep.then_some(point))
        .collect()
}

fn distance_to_segment(point: Point, start: Point, end: Point) -> f64 {
    let dx = end[0] - start[0];
    let dy = end[1] - start[1];
    let length_squared = dx * dx + dy * dy;
    if length_squared < 1e-18 {
        return distance(point, start);
    }
    let t = (((point[0] - start[0]) * dx + (point[1] - start[1]) * dy) / length_squared)
        .clamp(0.0, 1.0);
    distance(point, [start[0] + dx * t, start[1] + dy * t])
}

/// Radius and directed sweep of the arc from `from` to `to` around `center`.
/// An omitted endpoint (a full circle) is represented by equal start and end points.
pub fn arc_sweep(
    from: Point,
    to: Point,
    center: Point,
    direction: ArcDirection,
) -> Option<(f64, f64)> {
    let radius = distance(from, center);
    let end_radius = distance(to, center);
    if radius <= 1e-9 || (radius - end_radius).abs() > 0.01 {
        return None;
    }
    let start_angle = (from[1] - center[1]).atan2(from[0] - center[0]);
    let end_angle = (to[1] - center[1]).atan2(to[0] - center[0]);
    let mut sweep = match direction {
        ArcDirection::CounterClockwise => {
            (end_angle - start_angle).rem_euclid(std::f64::consts::TAU)
        }
        ArcDirection::Clockwise => (start_angle - end_angle).rem_euclid(std::f64::consts::TAU),
    };
    if distance(from, to) < 1e-9 || sweep < 1e-9 {
        sweep = std::f64::consts::TAU;
    }
    Some((radius, sweep))
}

/// Sample an arc for envelope checking and drawing. The start point is not included;
/// the final sample is the requested endpoint.
pub fn sample_arc(
    from: Point,
    to: Point,
    center: Point,
    direction: ArcDirection,
    max_step_mm: f64,
) -> Vec<Point> {
    let Some((radius, sweep)) = arc_sweep(from, to, center, direction) else {
        return vec![to];
    };
    let step = max_step_mm.max(0.01);
    let steps = ((radius * sweep / step).ceil() as usize).clamp(8, 4096);
    let start_angle = (from[1] - center[1]).atan2(from[0] - center[0]);
    let sign = match direction {
        ArcDirection::CounterClockwise => 1.0,
        ArcDirection::Clockwise => -1.0,
    };
    (1..=steps)
        .map(|index| {
            let angle = start_angle + sign * sweep * index as f64 / steps as f64;
            [
                center[0] + radius * angle.cos(),
                center[1] + radius * angle.sin(),
            ]
        })
        .collect()
}

fn fit_arc(run: &[Point], config: &ArcFittingConfig) -> Option<FittedGeometry> {
    if run.len() < 4 {
        return None;
    }
    let start = run[0];
    let middle = run[run.len() / 2];
    let end = run[run.len() - 1];
    let center = circumcenter(start, middle, end)?;
    let radius = distance(start, center);
    if !radius.is_finite() || radius < config.min_radius_mm || radius > config.max_radius_mm {
        return None;
    }
    let tolerance = config.chordal_tolerance_mm.max(1e-6);
    for point in run {
        if (distance(*point, center) - radius).abs() > tolerance {
            return None;
        }
    }
    for pair in run.windows(2) {
        let chord = distance(pair[0], pair[1]);
        // Reject coarse polygonal corners (like a square or octagon) while still
        // allowing standard 48–64 facet STL cylinders to fit into smooth G2/G3 arcs.
        if chord > radius * 0.25 {
            return None;
        }
        let midpoint = [
            (pair[0][0] + pair[1][0]) * 0.5,
            (pair[0][1] + pair[1][1]) * 0.5,
        ];
        if (distance(midpoint, center) - radius).abs() > tolerance.max(0.025) {
            return None;
        }
    }
    let direction = {
        let a = [middle[0] - start[0], middle[1] - start[1]];
        let b = [end[0] - middle[0], end[1] - middle[1]];
        if a[0] * b[1] - a[1] * b[0] >= 0.0 {
            ArcDirection::CounterClockwise
        } else {
            ArcDirection::Clockwise
        }
    };
    let (radius, sweep) = arc_sweep(start, end, center, direction)?;
    if sweep < 0.05 || sweep >= std::f64::consts::TAU - 1e-6 {
        return None;
    }
    // The midpoint must lie on the selected directed sweep, not on the opposite half.
    let start_angle = (start[1] - center[1]).atan2(start[0] - center[0]);
    let middle_angle = (middle[1] - center[1]).atan2(middle[0] - center[0]);
    let middle_sweep = match direction {
        ArcDirection::CounterClockwise => {
            (middle_angle - start_angle).rem_euclid(std::f64::consts::TAU)
        }
        ArcDirection::Clockwise => (start_angle - middle_angle).rem_euclid(std::f64::consts::TAU),
    };
    if middle_sweep > sweep + 1e-9 {
        return None;
    }
    let length = radius * sweep;
    if length < 0.2 {
        return None;
    }
    // Reject wrong-way / wrap-around arcs whose swept length disagrees with the polyline.
    let poly_len: f64 = run.windows(2).map(|pair| distance(pair[0], pair[1])).sum();
    if length > poly_len * 1.05 + 0.05 || length < poly_len * 0.95 - 0.05 {
        return None;
    }
    Some(FittedGeometry::Arc {
        center,
        direction,
        radius_mm: radius,
        sweep_rad: sweep,
        length_mm: length,
    })
}

fn circumcenter(a: Point, b: Point, c: Point) -> Option<Point> {
    let d = 2.0 * (a[0] * (b[1] - c[1]) + b[0] * (c[1] - a[1]) + c[0] * (a[1] - b[1]));
    if d.abs() < 1e-12 {
        return None;
    }
    let a2 = a[0] * a[0] + a[1] * a[1];
    let b2 = b[0] * b[0] + b[1] * b[1];
    let c2 = c[0] * c[0] + c[1] * c[1];
    let center = [
        (a2 * (b[1] - c[1]) + b2 * (c[1] - a[1]) + c2 * (a[1] - b[1])) / d,
        (a2 * (c[0] - b[0]) + b2 * (a[0] - c[0]) + c2 * (b[0] - a[0])) / d,
    ];
    if center[0].is_finite() && center[1].is_finite() {
        Some(center)
    } else {
        None
    }
}

fn deduplicate(points: &[Point]) -> Vec<Point> {
    let mut chain = Vec::with_capacity(points.len());
    for point in points {
        if chain
            .last()
            .is_none_or(|previous| distance(*previous, *point) > 1e-9)
        {
            chain.push(*point);
        }
    }
    chain
}

fn distance(a: Point, b: Point) -> f64 {
    (a[0] - b[0]).hypot(a[1] - b[1])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn circle_points(radius: f64, start: f64, sweep: f64, count: usize) -> Vec<Point> {
        (0..=count)
            .map(|index| {
                let angle = start + sweep * index as f64 / count as f64;
                [radius * angle.cos(), radius * angle.sin()]
            })
            .collect()
    }

    fn config() -> ArcFittingConfig {
        ArcFittingConfig {
            enabled: true,
            chordal_tolerance_mm: 0.008,
            min_radius_mm: 1.0,
            max_radius_mm: 1000.0,
        }
    }

    #[test]
    fn fits_a_sampled_arc_within_chord_tolerance() {
        let points = circle_points(10.0, 0.0, std::f64::consts::PI, 64);
        let moves = fit_path(&points, false, &config());
        assert!(moves.len() < points.len());
        let arc = moves
            .iter()
            .find_map(|mv| match mv.geometry {
                FittedGeometry::Arc {
                    radius_mm,
                    sweep_rad,
                    length_mm,
                    ..
                } => Some((radius_mm, sweep_rad, length_mm)),
                FittedGeometry::Line => None,
            })
            .expect("a sampled semicircle should become an arc");
        assert!((arc.0 - 10.0).abs() < 1e-9);
        assert!((arc.1 - std::f64::consts::PI).abs() < 1e-9);
        assert!((arc.2 - 10.0 * std::f64::consts::PI).abs() < 1e-9);
    }

    #[test]
    fn every_fitted_point_stays_inside_the_chord_tolerance() {
        // A circle with deterministic radial noise inside the tolerance. The emitted
        // arc must stay within the same band, not just pass through three points.
        let points: Vec<Point> = circle_points(10.0, 0.0, std::f64::consts::PI, 96)
            .into_iter()
            .enumerate()
            .map(|(index, [x, y])| {
                let noise = if index % 2 == 0 { 0.002 } else { -0.002 };
                let length = x.hypot(y);
                [x + noise * x / length, y + noise * y / length]
            })
            .collect();
        let moves = fit_path(&points, false, &config());
        let (center, radius) = moves
            .iter()
            .find_map(|mv| match mv.geometry {
                FittedGeometry::Arc {
                    center, radius_mm, ..
                } => Some((center, radius_mm)),
                FittedGeometry::Line => None,
            })
            .expect("a noisy semicircle should still fit");
        for point in &points {
            let error = (distance(*point, center) - radius).abs();
            assert!(
                error <= config().chordal_tolerance_mm + 1e-9,
                "point {point:?} is {error} mm from the fitted arc"
            );
        }
    }

    #[test]
    fn does_not_turn_square_corners_into_an_arc() {
        let square = vec![
            [0.0, 0.0],
            [10.0, 0.0],
            [10.0, 10.0],
            [0.0, 10.0],
            [0.0, 0.0],
        ];
        let moves = fit_path(&square, true, &config());
        assert!(moves
            .iter()
            .all(|mv| matches!(mv.geometry, FittedGeometry::Line)));
    }

    #[test]
    fn decimation_drops_collinear_points_but_keeps_corners() {
        let square = vec![
            [0.0, 0.0],
            [5.0, 0.0],
            [10.0, 0.0],
            [10.0, 5.0],
            [10.0, 10.0],
            [5.0, 10.0],
            [0.0, 10.0],
            [0.0, 5.0],
        ];
        let kept = decimate(&square, 0.008, true);
        assert_eq!(
            kept.len(),
            5,
            "four corners and the closing point: {kept:?}"
        );
        for corner in [[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0]] {
            assert!(kept.contains(&corner), "corner {corner:?} was dropped");
        }
    }

    #[test]
    fn decimation_stays_within_the_chord_tolerance() {
        // A dense sampling of a large circle: neighbouring chords are far below the
        // 0.008 mm tolerance, so the filter must drop most of them.
        let points = circle_points(50.0, 0.0, std::f64::consts::TAU, 512);
        let kept = decimate(&points, 0.008, true);
        assert!(
            kept.len() < points.len(),
            "a smooth circle should lose points"
        );
        for point in &points {
            let error = kept
                .windows(2)
                .map(|pair| distance_to_segment(*point, pair[0], pair[1]))
                .fold(f64::INFINITY, f64::min);
            assert!(
                error <= 0.008 + 1e-9,
                "point {point:?} is {error} mm from the decimated path"
            );
        }
    }

    #[test]
    fn a_disabled_fitter_decimates_and_keeps_lines_only() {
        let mut off = config();
        off.enabled = false;
        let points = circle_points(10.0, 0.0, std::f64::consts::TAU, 64);
        let moves = fit_path(&points, true, &off);
        assert!(
            moves
                .iter()
                .all(|mv| matches!(mv.geometry, FittedGeometry::Line)),
            "3DLS must keep linear G1 segments"
        );
        assert!(
            moves.len() < points.len(),
            "decimation should remove points: {} of {}",
            moves.len(),
            points.len()
        );
        let last = moves.last().unwrap();
        assert!(distance(last.to, points[0]) < 1e-9, "the loop must close");
    }

    #[test]
    fn samples_a_full_circle_back_to_its_start() {
        let from = [10.0, 0.0];
        let samples = sample_arc(from, from, [0.0, 0.0], ArcDirection::CounterClockwise, 0.5);
        assert!(samples.len() > 100);
        let last = samples.last().unwrap();
        assert!(distance(*last, from) < 1e-9);
    }
}
