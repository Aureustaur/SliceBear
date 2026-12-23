//! Section 11.3: Pre-triggered CPAP aerodynamics and layer-time balancer.

use crate::physics::cooling_model::{estimate_cooling_dynamics, map_pwm_with_floor};
use crate::physics::traits::CoolingTrait;

/// A planned segment with timing and desired fan percentage.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CoolingSegment {
    pub duration_s: f64,
    pub target_fan_pct: f64,
    pub is_overhang_or_bridge: bool,
}

/// Scheduled fan PWM and speed scale for a layer.
#[derive(Debug, Clone, PartialEq)]
pub struct LayerBalancePlan {
    /// Global speed multiplier (0.15..=1.0) to satisfy minimum layer time.
    pub speed_scale: f64,
    /// Per-segment mapped PWM percentage (0..100) after lookahead pre-triggering.
    pub segment_pwm_pct: Vec<f64>,
}

/// Compute lookahead fan pre-triggering and minimum-layer-time speed scaling.
pub fn plan_layer_cooling(
    segments: &[CoolingSegment],
    cooling: &CoolingTrait,
    min_layer_time_s: f64,
    min_speed_scale: f64,
) -> LayerBalancePlan {
    let dyn_cool = estimate_cooling_dynamics(cooling);
    let raw_time: f64 = segments.iter().map(|s| s.duration_s.max(0.0)).sum();

    // High-authority blowers (e.g. CPAP) reduce required minimum layer dwell slightly.
    let speed_scale = if min_layer_time_s > 0.0 && raw_time > 1e-6 {
        let effective_min_time = (min_layer_time_s / dyn_cool.cooling_authority.sqrt()).max(1.0);
        if raw_time < effective_min_time {
            (raw_time / effective_min_time).clamp(min_speed_scale.clamp(0.1, 1.0), 1.0)
        } else {
            1.0
        }
    } else {
        1.0
    };

    // Start with each segment's target fan percentage.
    let mut logical_fan: Vec<f64> = segments.iter().map(|s| s.target_fan_pct).collect();

    // Backward lookahead: pre-trigger fan ramp-up `pre_trigger_lead_s` before overhang/bridge segments.
    let lead = dyn_cool.pre_trigger_lead_s;
    for i in 0..segments.len() {
        if segments[i].is_overhang_or_bridge && segments[i].target_fan_pct > 0.5 {
            let boost = segments[i].target_fan_pct;
            let mut remaining = lead;
            let mut j = i;
            while j > 0 && remaining > 0.0 {
                j -= 1;
                logical_fan[j] = logical_fan[j].max(boost);
                remaining -= (segments[j].duration_s / speed_scale).max(0.0);
            }
        }
    }

    let segment_pwm_pct = logical_fan
        .into_iter()
        .map(|pct| {
            let mapped = if cooling.blower_type == crate::physics::traits::BlowerType::CpapEsc {
                pct.clamp(0.0, 100.0)
            } else {
                map_pwm_with_floor(pct, dyn_cool.min_effective_pwm_pct)
            };
            (mapped * 10.0).round() / 10.0
        })
        .collect();

    LayerBalancePlan {
        speed_scale: (speed_scale * 1000.0).round() / 1000.0,
        segment_pwm_pct,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::physics::traits::BlowerType;

    #[test]
    fn pretriggers_cpap_before_overhang_and_scales_short_layers() {
        let cpap = CoolingTrait {
            blower_type: BlowerType::CpapEsc,
            spinup_ms: 650,
            spindown_ms: 900,
            min_pwm_pct: 15.0,
            max_cfm: 14.0,
            duct_angles_deg: Vec::new(),
            duct_spread_deg: 65.0,
            duct_arcs_deg: Vec::new(),
        };
        let segs = vec![
            CoolingSegment {
                duration_s: 0.4,
                target_fan_pct: 30.0,
                is_overhang_or_bridge: false,
            },
            CoolingSegment {
                duration_s: 0.4,
                target_fan_pct: 30.0,
                is_overhang_or_bridge: false,
            },
            CoolingSegment {
                duration_s: 0.5,
                target_fan_pct: 100.0,
                is_overhang_or_bridge: true,
            },
        ];
        let plan = plan_layer_cooling(&segs, &cpap, 10.0, 0.2);
        // Short 1.3s layer should slow down
        assert!(plan.speed_scale < 1.0);
        // Segment immediately before overhang should be pre-triggered to 100%
        assert_eq!(plan.segment_pwm_pct[1], 100.0);
        assert_eq!(plan.segment_pwm_pct[2], 100.0);
    }

    #[test]
    fn zero_min_layer_time_does_not_throttle_speed() {
        let cpap = CoolingTrait {
            blower_type: BlowerType::CpapEsc,
            spinup_ms: 650,
            spindown_ms: 900,
            min_pwm_pct: 15.0,
            max_cfm: 14.0,
            duct_angles_deg: Vec::new(),
            duct_spread_deg: 65.0,
            duct_arcs_deg: Vec::new(),
        };
        let segs = vec![CoolingSegment {
            duration_s: 0.4,
            target_fan_pct: 40.0,
            is_overhang_or_bridge: false,
        }];
        let plan = plan_layer_cooling(&segs, &cpap, 0.0, 0.2);
        assert_eq!(plan.speed_scale, 1.0);
    }

    #[test]
    fn cpap_esc_preserves_logical_fan_pct_while_radial_applies_floor() {
        let cpap = CoolingTrait {
            blower_type: BlowerType::CpapEsc,
            spinup_ms: 650,
            spindown_ms: 900,
            min_pwm_pct: 12.0,
            max_cfm: 14.0,
            duct_angles_deg: Vec::new(),
            duct_spread_deg: 65.0,
            duct_arcs_deg: Vec::new(),
        };
        let radial = CoolingTrait {
            blower_type: BlowerType::Radial5015,
            ..cpap.clone()
        };
        let segs = vec![
            CoolingSegment {
                duration_s: 0.4,
                target_fan_pct: 4.0,
                is_overhang_or_bridge: false,
            },
            CoolingSegment {
                duration_s: 0.5,
                target_fan_pct: 15.0,
                is_overhang_or_bridge: true,
            },
        ];
        let cpap_plan = plan_layer_cooling(&segs, &cpap, 0.0, 0.2);
        // Pre-triggered to 15.0 without remapping through min_pwm_pct.
        assert_eq!(cpap_plan.segment_pwm_pct, vec![15.0, 15.0]);
        let plain_segs = vec![CoolingSegment {
            duration_s: 1.0,
            target_fan_pct: 4.0,
            is_overhang_or_bridge: false,
        }];
        let cpap_plain = plan_layer_cooling(&plain_segs, &cpap, 0.0, 0.2);
        let radial_plain = plan_layer_cooling(&plain_segs, &radial, 0.0, 0.2);
        assert_eq!(cpap_plain.segment_pwm_pct, vec![4.0]);
        assert!(radial_plain.segment_pwm_pct[0] > 12.0);
    }
}
