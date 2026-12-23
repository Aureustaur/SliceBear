//! Section 11.1: Curvature-coupled acceleration and input-shaper damping.

/// Per-segment motion cap produced by curvature and shaper analysis.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SegmentMotionCap {
    /// Local path curvature (1/mm); 0.0 for straight lines.
    pub curvature_inv_mm: f64,
    /// Recommended acceleration cap for this segment (mm/s^2).
    pub accel_mm_s2: f64,
    /// Recommended corner/curve speed cap (mm/s).
    pub speed_mm_s: f64,
}

/// Compute Menger curvature (1/mm) for three consecutive 2D points `(p0, p1, p2)`.
pub fn menger_curvature(p0: [f64; 2], p1: [f64; 2], p2: [f64; 2]) -> f64 {
    let a = dist(p0, p1);
    let b = dist(p1, p2);
    let c = dist(p0, p2);
    let denom = a * b * c;
    if denom < 1e-9 {
        return 0.0;
    }
    let area2 = ((p1[0] - p0[0]) * (p2[1] - p0[1]) - (p1[1] - p0[1]) * (p2[0] - p0[0])).abs();
    (2.0 * area2) / denom
}

/// Klipper input-shaper acceleration factor relative to `mzv` at the same resonance frequency.
pub fn shaper_accel_factor(shaper_type: Option<&str>) -> f64 {
    match shaper_type
        .map(|s| s.trim().to_ascii_lowercase())
        .as_deref()
    {
        Some("zv") => 1.45,
        Some("mzv") => 1.0,
        Some("ei") => 0.72,
        Some("2hump_ei") => 0.55,
        Some("3hump_ei") => 0.42,
        _ => 1.0,
    }
}

/// Compute curvature-coupled speed and acceleration caps along a polyline.
///
/// - `max_accel`: nominal print acceleration (mm/s^2)
/// - `max_speed`: nominal feature speed (mm/s)
/// - `shaper_freq_hz`: optional lowest input-shaper resonance frequency (Hz)
pub fn solve_curvature_caps(
    points: &[[f64; 2]],
    max_accel: f64,
    max_speed: f64,
    shaper_freq_hz: Option<f64>,
) -> Vec<SegmentMotionCap> {
    solve_curvature_caps_typed(points, max_accel, max_speed, shaper_freq_hz, None)
}

/// Compute curvature-coupled speed and acceleration caps along a polyline, weighted by
/// Klipper's input-shaper type factor when known.
pub fn solve_curvature_caps_typed(
    points: &[[f64; 2]],
    max_accel: f64,
    max_speed: f64,
    shaper_freq_hz: Option<f64>,
    shaper_type: Option<&str>,
) -> Vec<SegmentMotionCap> {
    if points.len() < 2 {
        return Vec::new();
    }
    let n_segs = points.len() - 1;
    let mut caps = Vec::with_capacity(n_segs);

    // Input-shaper damping ceiling: lower resonance frequency or heavier smoothing shaper
    // tightens cornering accel.
    let type_factor = shaper_accel_factor(shaper_type);
    let shaper_cap = shaper_freq_hz
        .filter(|f| *f > 10.0)
        .map(|f| (f / 40.0).powi(2) * 4500.0 * type_factor)
        .unwrap_or(max_accel);
    let base_accel = max_accel.min(shaper_cap).max(300.0);

    for i in 0..n_segs {
        let k = if i > 0 && i + 1 < points.len() {
            menger_curvature(points[i - 1], points[i], points[i + 1])
        } else if i + 2 < points.len() {
            menger_curvature(points[i], points[i + 1], points[i + 2])
        } else {
            0.0
        };

        // Centripetal speed limit: v = sqrt(a_lat / k), using 35% of base_accel for lateral grip/ringing.
        let lateral_accel = base_accel * 0.35;
        let curve_speed = if k > 1e-4 {
            (lateral_accel / k).sqrt().min(max_speed)
        } else {
            max_speed
        };

        // Smoothly damp acceleration on tight curves (r < 5mm => k > 0.2).
        let damping = (1.0 / (1.0 + k * 2.5)).clamp(0.35, 1.0);
        let seg_accel = (base_accel * damping).max(300.0);

        caps.push(SegmentMotionCap {
            curvature_inv_mm: k,
            accel_mm_s2: (seg_accel * 10.0).round() / 10.0,
            speed_mm_s: (curve_speed * 10.0).round() / 10.0,
        });
    }

    caps
}

fn dist(a: [f64; 2], b: [f64; 2]) -> f64 {
    ((b[0] - a[0]).powi(2) + (b[1] - a[1]).powi(2)).sqrt()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn straight_line_keeps_full_speed_and_accel() {
        let pts = [[0.0, 0.0], [10.0, 0.0], [20.0, 0.0], [30.0, 0.0]];
        let caps = solve_curvature_caps(&pts, 4000.0, 200.0, Some(50.0));
        assert_eq!(caps.len(), 3);
        assert!(caps.iter().all(|c| c.curvature_inv_mm < 1e-6));
        assert!(caps.iter().all(|c| (c.speed_mm_s - 200.0).abs() < 0.1));
        assert!(caps.iter().all(|c| (c.accel_mm_s2 - 4000.0).abs() < 0.1));
    }

    #[test]
    fn tight_curve_reduces_speed_and_accel() {
        // Quarter circle of radius 2 mm
        let r = 2.0;
        let pts: Vec<[f64; 2]> = (0..=8)
            .map(|i| {
                let a = (i as f64 / 8.0) * std::f64::consts::FRAC_PI_2;
                [r * a.cos(), r * a.sin()]
            })
            .collect();
        let caps = solve_curvature_caps(&pts, 4000.0, 200.0, Some(45.0));
        let mid = caps[4];
        assert!((mid.curvature_inv_mm - 0.5).abs() < 0.02);
        assert!(mid.speed_mm_s < 100.0);
        assert!(mid.accel_mm_s2 < 2500.0);
    }

    #[test]
    fn shaper_type_weights_curvature_accel_ceiling() {
        let pts = [[0.0, 0.0], [10.0, 0.0], [20.0, 0.0]];
        let mzv = solve_curvature_caps_typed(&pts, 8000.0, 200.0, Some(40.0), Some("mzv"));
        let two_hump =
            solve_curvature_caps_typed(&pts, 8000.0, 200.0, Some(40.0), Some("2hump_ei"));
        let zv = solve_curvature_caps_typed(&pts, 8000.0, 200.0, Some(40.0), Some("zv"));
        assert!(two_hump[0].accel_mm_s2 < mzv[0].accel_mm_s2);
        assert!(mzv[0].accel_mm_s2 < zv[0].accel_mm_s2);
    }
}
