//! Section 10.3: Extruder compliance and motion inertia physics models.

use super::traits::{DriveTopology, ExtruderTrait, MotionTrait};

/// Recommended extruder tuning derived from physical drive topology and path length.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ExtruderDynamics {
    /// Suggested starting Pressure Advance / Linear Advance factor (s).
    pub suggested_pa: f64,
    /// Suggested base retraction length (mm).
    pub suggested_retract_mm: f64,
    /// Suggested retraction speed (mm/s).
    pub suggested_retract_speed_mm_s: f64,
    /// Relative elastic compliance factor (1.0 = short direct drive).
    pub compliance_factor: f64,
}

/// Estimate PA and retraction baselines from an `ExtruderTrait`.
pub fn estimate_extruder_dynamics(ext: &ExtruderTrait) -> ExtruderDynamics {
    let path = ext.filament_path_mm.max(15.0);
    let (base_pa, base_retract, base_speed, topo_mult) = match ext.topology {
        DriveTopology::DirectDrive => (0.035, 0.8, 35.0, 1.0),
        DriveTopology::RemoteDirect => (0.055, 1.4, 40.0, 1.35),
        DriveTopology::Bowden => (0.350, 4.5, 45.0, 2.5),
    };

    let compliance = ((path / 40.0) * topo_mult).clamp(0.6, 6.0);
    let pa = (base_pa * (path / 40.0).sqrt()).clamp(0.015, 0.90);
    let retract = (base_retract * (path / 40.0).powf(0.45)).clamp(0.4, 8.0);
    // Higher gear ratios trade peak retract speed for push torque.
    let speed = (base_speed * (3.5 / ext.gear_ratio.max(1.0)).clamp(0.7, 1.25)).clamp(20.0, 60.0);

    ExtruderDynamics {
        suggested_pa: (pa * 1000.0).round() / 1000.0,
        suggested_retract_mm: (retract * 10.0).round() / 10.0,
        suggested_retract_speed_mm_s: speed.round(),
        compliance_factor: (compliance * 100.0).round() / 100.0,
    }
}

/// Motion limits derived from moving mass, input shaper resonance, and leadscrew pitch.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MotionLimits {
    /// Recommended max print acceleration (mm/s^2) to keep ringing controlled.
    pub recommended_accel_mm_s2: f64,
    /// Recommended outer-wall acceleration (mm/s^2).
    pub outer_wall_accel_mm_s2: f64,
    /// Safe max linear speed for leadscrew axes if configured (mm/s).
    pub leadscrew_max_speed_mm_s: Option<f64>,
}

/// Estimate safe acceleration and leadscrew speed caps from a `MotionTrait`.
pub fn estimate_motion_limits(motion: &MotionTrait) -> MotionLimits {
    // Mass-based baseline: 250g moving mass ~ 4500 mm/s^2, inversely scaled.
    let mass = motion.moving_mass_g.max(50.0);
    let mass_accel = (4500.0 * (250.0 / mass).powf(0.75)).clamp(800.0, 15000.0);

    // Input shaper ceiling weighted by Klipper shaper type (default 1.0 = MZV).
    let factor_x =
        crate::solver::curvature_accel::shaper_accel_factor(motion.shaper_type_x.as_deref());
    let factor_y =
        crate::solver::curvature_accel::shaper_accel_factor(motion.shaper_type_y.as_deref());
    let shaper_accel = match (motion.shaper_freq_x_hz, motion.shaper_freq_y_hz) {
        (Some(fx), Some(fy)) => {
            let ax = (fx.max(15.0) / 40.0).powi(2) * 4500.0 * factor_x;
            let ay = (fy.max(15.0) / 40.0).powi(2) * 4500.0 * factor_y;
            Some(ax.min(ay))
        }
        (Some(f), None) => Some((f.max(15.0) / 40.0).powi(2) * 4500.0 * factor_x),
        (None, Some(f)) => Some((f.max(15.0) / 40.0).powi(2) * 4500.0 * factor_y),
        (None, None) => None,
    };

    let rec_accel = match shaper_accel {
        Some(sa) => mass_accel.min(sa),
        None => mass_accel,
    };
    let rec_accel = (rec_accel / 100.0).round() * 100.0;
    let outer_accel = ((rec_accel * 0.55) / 100.0).round() * 100.0;

    // Stepper leadscrew cap: assume ~900 RPM (15 rev/s) before torque drop-off.
    let leadscrew_max = motion
        .leadscrew_pitch_mm
        .filter(|p| *p > 0.0)
        .map(|pitch| (pitch * 15.0).round());

    MotionLimits {
        recommended_accel_mm_s2: rec_accel,
        outer_wall_accel_mm_s2: outer_accel.max(500.0),
        leadscrew_max_speed_mm_s: leadscrew_max,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bowden_requires_higher_pa_and_retract_than_direct_drive() {
        let dd = ExtruderTrait {
            topology: DriveTopology::DirectDrive,
            gear_ratio: 7.0,
            filament_path_mm: 28.0,
            max_push_force_n: 70.0,
        };
        let bowden = ExtruderTrait {
            topology: DriveTopology::Bowden,
            gear_ratio: 3.0,
            filament_path_mm: 450.0,
            max_push_force_n: 50.0,
        };
        let d_dd = estimate_extruder_dynamics(&dd);
        let d_bw = estimate_extruder_dynamics(&bowden);
        assert!(d_bw.suggested_pa > d_dd.suggested_pa * 5.0);
        assert!(d_bw.suggested_retract_mm > d_dd.suggested_retract_mm * 3.0);
    }

    #[test]
    fn leadscrew_and_shaper_cap_motion_limits() {
        let m = MotionTrait {
            moving_mass_g: 240.0,
            leadscrew_pitch_mm: Some(8.0),
            shaper_type_x: None,
            shaper_type_y: None,
            shaper_freq_x_hz: Some(48.0),
            shaper_freq_y_hz: Some(40.0),
            avoid_speed_bands: Vec::new(),
        };
        let lim = estimate_motion_limits(&m);
        assert_eq!(lim.leadscrew_max_speed_mm_s, Some(120.0));
        assert!(lim.recommended_accel_mm_s2 <= 4600.0);
        assert!(lim.outer_wall_accel_mm_s2 < lim.recommended_accel_mm_s2);
    }

    #[test]
    fn heavier_shaper_type_lowers_recommended_accel() {
        let base = MotionTrait {
            moving_mass_g: 250.0,
            leadscrew_pitch_mm: None,
            shaper_type_x: Some("mzv".into()),
            shaper_type_y: Some("mzv".into()),
            shaper_freq_x_hz: Some(40.0),
            shaper_freq_y_hz: Some(40.0),
            avoid_speed_bands: Vec::new(),
        };
        let mut two_hump = base.clone();
        two_hump.shaper_type_x = Some("2hump_ei".into());
        two_hump.shaper_type_y = Some("2hump_ei".into());
        assert!(
            estimate_motion_limits(&two_hump).recommended_accel_mm_s2
                < estimate_motion_limits(&base).recommended_accel_mm_s2
        );
    }
}
