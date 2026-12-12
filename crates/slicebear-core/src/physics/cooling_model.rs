//! Section 10.3: Part-cooling aerodynamics and CPAP ESC spin-up model.

use super::traits::{BlowerType, CoolingTrait};

/// Computed cooling behavior for G-code fan scheduling.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CoolingDynamics {
    /// Lead time (seconds) to pre-trigger fan ramp-up before an overhang or bridge.
    pub pre_trigger_lead_s: f64,
    /// Minimum non-zero PWM percentage (0..100) that reliably spins the blower.
    pub min_effective_pwm_pct: f64,
    /// Relative cooling authority compared to a single 5015 blower (1.0).
    pub cooling_authority: f64,
}

/// Compute fan lead-time, minimum PWM floor, and cooling authority from a `CoolingTrait`.
pub fn estimate_cooling_dynamics(cooling: &CoolingTrait) -> CoolingDynamics {
    let base_authority = match cooling.blower_type {
        BlowerType::Axial => 0.65,
        BlowerType::Radial5015 => 1.0,
        BlowerType::Dual5015 => 1.75,
        BlowerType::CpapEsc => 2.8,
    };
    let cfm_scale = (cooling.max_cfm / 4.5).clamp(0.5, 4.0);
    let authority = (base_authority * 0.5 + cfm_scale * 0.5).clamp(0.4, 4.0);

    // Pre-trigger at 85% of full spinup time so airflow arrives as the overhang begins.
    let lead_s = (cooling.spinup_ms as f64 / 1000.0) * 0.85;

    CoolingDynamics {
        pre_trigger_lead_s: (lead_s * 100.0).round() / 100.0,
        min_effective_pwm_pct: cooling.min_pwm_pct.clamp(0.0, 50.0),
        cooling_authority: (authority * 100.0).round() / 100.0,
    }
}

/// Map a requested logical fan percentage (0..100) onto the blower's safe PWM range.
pub fn map_pwm_with_floor(requested_pct: f64, min_pwm_pct: f64) -> f64 {
    if requested_pct <= 0.5 {
        return 0.0;
    }
    let req = requested_pct.clamp(0.0, 100.0);
    let floor = min_pwm_pct.clamp(0.0, 50.0);
    floor + (req / 100.0) * (100.0 - floor)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cpap_esc_has_higher_authority_and_longer_pretrigger() {
        let cpap = CoolingTrait {
            blower_type: BlowerType::CpapEsc,
            spinup_ms: 650,
            spindown_ms: 900,
            min_pwm_pct: 20.0,
            max_cfm: 14.0,
            duct_angles_deg: Vec::new(),
            duct_spread_deg: 65.0,
            duct_arcs_deg: Vec::new(),
        };
        let dyn_cpap = estimate_cooling_dynamics(&cpap);
        assert!(dyn_cpap.cooling_authority > 2.5);
        assert!(dyn_cpap.pre_trigger_lead_s >= 0.5);
        assert_eq!(map_pwm_with_floor(0.0, 20.0), 0.0);
        assert_eq!(map_pwm_with_floor(50.0, 20.0), 60.0);
    }
}
