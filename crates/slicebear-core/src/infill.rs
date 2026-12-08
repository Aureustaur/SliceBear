//! Scanline infill. Lines are generated in a rotated frame so the spacing is exact,
//! then rotated back, which keeps the output independent of the model position.

use crate::geom::{rotate, rotate_inv, Point, Shape};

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

    let mut segments = Vec::new();
    let mut y = y_min + spacing_mm * 0.5;
    while y < y_max {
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
        let mut i = 0;
        while i + 1 < crossings.len() {
            let x0 = crossings[i];
            let x1 = crossings[i + 1];
            if x1 - x0 > min_length_mm {
                let a = rotate([x0, y], angle_rad);
                let b = rotate([x1, y], angle_rad);
                // Alternate direction so consecutive lines end where the next one
                // starts, which lets the planner chain them without travelling.
                if segments.len() % 2 == 0 {
                    segments.push((a, b));
                } else {
                    segments.push((b, a));
                }
            }
            i += 2;
        }
        y += spacing_mm;
    }
    segments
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
    fn empty_region_produces_nothing() {
        let empty: Vec<Shape> = Vec::new();
        assert!(scanlines(&empty, 0.0, 1.0, 0.1).is_empty());
        assert!(area(&empty) == 0.0);
    }
}
