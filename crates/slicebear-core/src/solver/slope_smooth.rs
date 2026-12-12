//! Section 12.7: Nozzle-cone 2.5D top-surface slope smoothing.

/// Physical clearance envelope of the nozzle tip and heater block.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct NozzleClearance {
    /// Maximum safe surface slope angle (degrees) before nozzle/duct collision.
    pub max_cone_angle_deg: f64,
    /// Maximum single-segment Z delta (mm) allowed during smoothing.
    pub max_z_step_mm: f64,
}

impl Default for NozzleClearance {
    fn default() -> Self {
        Self {
            max_cone_angle_deg: 20.0,
            max_z_step_mm: 0.25,
        }
    }
}

/// Output of the 2.5D top-surface slope smoothing pass.
#[derive(Debug, Clone, PartialEq)]
pub struct SlopeSmoothResult {
    /// Collision-safe 3D polyline `[x, y, z]` in millimetres.
    pub points: Vec<[f64; 3]>,
    /// Peak slope angle (degrees) across the output path.
    pub max_slope_deg: f64,
    /// Number of segments whose Z delta was clamped to protect nozzle clearance.
    pub clamped_segments: usize,
    /// True if the output contains non-planar Z variation.
    pub is_non_planar: bool,
}

/// Clamp a top-surface 3D polyline strictly inside `clearance` to eliminate stair-stepping safely.
pub fn smooth_top_surface_path(
    points: &[[f64; 3]],
    clearance: NozzleClearance,
) -> SlopeSmoothResult {
    if points.is_empty() {
        return SlopeSmoothResult {
            points: Vec::new(),
            max_slope_deg: 0.0,
            clamped_segments: 0,
            is_non_planar: false,
        };
    }

    let max_angle = clearance.max_cone_angle_deg.clamp(2.0, 45.0);
    let max_tan = max_angle.to_radians().tan();
    let max_step = clearance.max_z_step_mm.max(0.02);

    let mut out = Vec::with_capacity(points.len());
    out.push(points[0]);

    let mut max_slope_deg = 0.0_f64;
    let mut clamped_segments = 0_usize;
    let mut is_non_planar = false;

    for &pt in &points[1..] {
        let prev = *out.last().unwrap();
        let dx = pt[0] - prev[0];
        let dy = pt[1] - prev[1];
        let xy = (dx * dx + dy * dy).sqrt();
        let raw_dz = pt[2] - prev[2];

        let max_dz = (xy * max_tan).min(max_step);
        let dz = if raw_dz.abs() > max_dz + 1e-9 {
            clamped_segments += 1;
            raw_dz.signum() * max_dz
        } else {
            raw_dz
        };

        if dz.abs() > 1e-5 {
            is_non_planar = true;
            if xy > 1e-6 {
                let slope = (dz.abs() / xy).atan().to_degrees();
                max_slope_deg = max_slope_deg.max(slope);
            }
        }

        out.push([pt[0], pt[1], prev[2] + dz]);
    }

    SlopeSmoothResult {
        points: out,
        max_slope_deg: (max_slope_deg * 100.0).round() / 100.0,
        clamped_segments,
        is_non_planar,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gentle_ramp_passes_without_clamping() {
        // ~11.3 deg ramp: 1.0 mm XY, 0.2 mm Z per step
        let pts = [[0.0, 0.0, 10.0], [1.0, 0.0, 10.2], [2.0, 0.0, 10.4]];
        let res = smooth_top_surface_path(&pts, NozzleClearance::default());
        assert_eq!(res.clamped_segments, 0);
        assert!(res.is_non_planar);
        assert!(res.max_slope_deg > 11.0 && res.max_slope_deg < 12.0);
        assert!((res.points[2][2] - 10.4).abs() < 1e-6);
    }

    #[test]
    fn steep_slope_clamps_inside_nozzle_clearance_angle() {
        // 45 deg ramp: 1.0 mm XY, 1.0 mm Z per step -> must clamp to <= 20 deg
        let pts = [[0.0, 0.0, 10.0], [1.0, 0.0, 11.0], [2.0, 0.0, 12.0]];
        let res = smooth_top_surface_path(
            &pts,
            NozzleClearance {
                max_cone_angle_deg: 20.0,
                max_z_step_mm: 0.5,
            },
        );
        assert_eq!(res.clamped_segments, 2);
        assert!(res.max_slope_deg <= 20.01);
        assert!(res.points[2][2] < 11.0);
    }
}
