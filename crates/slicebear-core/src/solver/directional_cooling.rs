//! Section 12.3: Directional cooling vector (duct-aware overhang compensation).

use crate::physics::traits::CoolingTrait;

/// Cooling compensation for an overhang based on its facing direction vs. duct airflow.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CoolingExposure {
    /// Effective airflow exposure (0.25 = wind shadow, 1.0 = direct airflow).
    pub exposure: f64,
    /// Overhang speed multiplier (0.65..=1.0).
    pub speed_scale: f64,
    /// Additional fan pre-trigger lead time in seconds for shadowed overhangs.
    pub extra_lead_s: f64,
    /// Suggested extra fan PWM percentage for shadowed overhangs.
    pub fan_boost_pct: f64,
}

/// Shortest angular difference in degrees (0..=180).
fn angle_diff_deg(a: f64, b: f64) -> f64 {
    let mut d = (a - b).rem_euclid(360.0);
    if d > 180.0 {
        d = 360.0 - d;
    }
    d
}

/// Evaluate how well an overhang facing `overhang_normal_xy` is cooled by `cooling`.
///
/// Empty `duct_angles_deg` means a 360-degree ring/CPAP duct with uniform exposure.
pub fn evaluate_overhang_cooling(
    overhang_normal_xy: [f64; 2],
    cooling: &CoolingTrait,
) -> CoolingExposure {
    let mag = (overhang_normal_xy[0].powi(2) + overhang_normal_xy[1].powi(2)).sqrt();
    if mag < 1e-6 || (cooling.duct_arcs_deg.is_empty() && cooling.duct_angles_deg.is_empty()) {
        return CoolingExposure {
            exposure: 1.0,
            speed_scale: 1.0,
            extra_lead_s: 0.0,
            fan_boost_pct: 0.0,
        };
    }

    let normal_deg = overhang_normal_xy[1]
        .atan2(overhang_normal_xy[0])
        .to_degrees()
        .rem_euclid(360.0);

    let mut best_exposure = 0.25_f64;
    if !cooling.duct_arcs_deg.is_empty() {
        for &[start_raw, end_raw] in &cooling.duct_arcs_deg {
            let span = (end_raw - start_raw).clamp(0.0, 360.0);
            if span <= 1e-6 {
                continue;
            }
            if span >= 359.999 {
                best_exposure = 1.0;
                break;
            }
            let start = start_raw.rem_euclid(360.0);
            let rel = (normal_deg - start).rem_euclid(360.0);
            let exp = if rel <= span {
                1.0
            } else {
                let dist_outside = (rel - span).min(360.0 - rel);
                let shadow_t = (dist_outside / 45.0).clamp(0.0, 1.0);
                0.85 - 0.60 * shadow_t
            };
            best_exposure = best_exposure.max(exp);
        }
    } else {
        let spread = cooling.duct_spread_deg.clamp(15.0, 180.0);
        for &duct_deg in &cooling.duct_angles_deg {
            let diff = angle_diff_deg(normal_deg, duct_deg.rem_euclid(360.0));
            let exp = if diff <= spread {
                // Smooth cosine rolloff inside the cone (1.0 dead-on -> 0.65 at edge).
                let t = diff / spread;
                0.65 + 0.35 * (t * std::f64::consts::FRAC_PI_2).cos()
            } else {
                // Wind shadow behind the nozzle.
                let shadow_t = ((diff - spread) / (180.0 - spread).max(1.0)).clamp(0.0, 1.0);
                0.65 - 0.40 * shadow_t
            };
            best_exposure = best_exposure.max(exp);
        }
    }

    let exposure = best_exposure.clamp(0.25, 1.0);
    let deficit = 1.0 - exposure;
    let speed_scale = (1.0 - deficit * 0.45).clamp(0.55, 1.0);
    let extra_lead_s = deficit * (cooling.spinup_ms as f64 / 1000.0) * 0.5;
    let fan_boost_pct = deficit * 20.0;

    CoolingExposure {
        exposure: (exposure * 100.0).round() / 100.0,
        speed_scale: (speed_scale * 100.0).round() / 100.0,
        extra_lead_s: (extra_lead_s * 100.0).round() / 100.0,
        fan_boost_pct: (fan_boost_pct * 10.0).round() / 10.0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::physics::traits::BlowerType;

    fn front_duct() -> CoolingTrait {
        CoolingTrait {
            blower_type: BlowerType::Radial5015,
            spinup_ms: 400,
            spindown_ms: 500,
            min_pwm_pct: 15.0,
            max_cfm: 4.5,
            duct_angles_deg: vec![270.0], // blows from -Y (front)
            duct_spread_deg: 60.0,
            duct_arcs_deg: Vec::new(),
        }
    }

    #[test]
    fn front_overhang_gets_full_exposure_and_rear_gets_shadow_slowdown() {
        let duct = front_duct();
        let front = evaluate_overhang_cooling([0.0, -1.0], &duct);
        let rear = evaluate_overhang_cooling([0.0, 1.0], &duct);
        assert_eq!(front.exposure, 1.0);
        assert_eq!(front.speed_scale, 1.0);
        assert!(rear.exposure <= 0.30);
        assert!(rear.speed_scale < 0.75);
        assert!(rear.fan_boost_pct > 10.0);
    }

    #[test]
    fn dual_opposing_ducts_cover_both_sides() {
        let mut duct = front_duct();
        duct.duct_angles_deg = vec![0.0, 180.0];
        let left = evaluate_overhang_cooling([-1.0, 0.0], &duct);
        let right = evaluate_overhang_cooling([1.0, 0.0], &duct);
        assert_eq!(left.exposure, 1.0);
        assert_eq!(right.exposure, 1.0);
    }

    #[test]
    fn ring_with_excluded_dead_zone_shadows_dead_zone_only() {
        let mut duct = front_duct();
        duct.duct_angles_deg.clear();
        // 360 ring with rear dead zone at 60..120 deg (active arc 120..420 deg)
        duct.duct_arcs_deg = vec![[120.0, 420.0]];
        let front = evaluate_overhang_cooling([0.0, -1.0], &duct);
        let right = evaluate_overhang_cooling([1.0, 0.0], &duct);
        let rear = evaluate_overhang_cooling([0.0, 1.0], &duct);
        assert_eq!(front.exposure, 1.0);
        assert_eq!(right.exposure, 1.0);
        assert!(rear.exposure < 0.60);
        assert!(rear.speed_scale < 0.85);
    }

    #[test]
    fn custom_painted_arc_cools_only_painted_sector() {
        let mut duct = front_duct();
        duct.duct_arcs_deg = vec![[240.0, 300.0]];
        let front = evaluate_overhang_cooling([0.0, -1.0], &duct);
        let rear = evaluate_overhang_cooling([0.0, 1.0], &duct);
        assert_eq!(front.exposure, 1.0);
        assert_eq!(rear.exposure, 0.25);
    }
}
