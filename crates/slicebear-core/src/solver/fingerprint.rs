//! Section 12.6: One-shot Hardware Fingerprint auto-calibrator.

use crate::physics::{
    cooling_model::estimate_cooling_dynamics,
    hotend_model::{estimate_melt_capacity, PolymerThermalProps},
    motion_model::estimate_motion_limits,
    traits::HardwareTraits,
};

/// Tailored combo calibration plan derived from `[traits.*]`.
#[derive(Debug, Clone, PartialEq)]
pub struct FingerprintPlan {
    pub flow_start_mm3_s: f64,
    pub flow_end_mm3_s: f64,
    pub flow_tower_height_mm: f64,
    pub accel_start_mm_s2: f64,
    pub accel_end_mm_s2: f64,
    pub accel_tower_height_mm: f64,
    pub fan_lead_bands_ms: Vec<u32>,
}

/// User-measured clean limits from inspecting the printed fingerprint specimen.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FingerprintMeasurement {
    /// Highest clean Z-height (mm) on the volumetric flow ramp before under-extrusion.
    pub clean_flow_z_mm: f64,
    /// Highest clean Z-height (mm) on the ringing tower before ghosting appears.
    pub clean_accel_z_mm: f64,
    /// Index of the cleanest overhang band in `fan_lead_bands_ms`.
    pub best_fan_band_idx: usize,
}

/// Calibrated physical limits ready to write back to the machine TOML.
#[derive(Debug, Clone, PartialEq)]
pub struct FingerprintResult {
    pub max_volumetric_flow_mm3_s: f64,
    pub max_accel_mm_s2: f64,
    pub spinup_ms: u32,
}

impl FingerprintResult {
    /// Return `(section, key, toml_value)` tuples for `upsert_toml_key`.
    pub fn to_toml_updates(&self) -> Vec<(&'static str, &'static str, String)> {
        vec![
            (
                "extruder",
                "max_volumetric_flow_mm3_s",
                format!("{:.1}", self.max_volumetric_flow_mm3_s),
            ),
            (
                "motion",
                "max_accel_mm_s2",
                format!("{:.1}", self.max_accel_mm_s2),
            ),
            ("traits.cooling", "spinup_ms", format!("{}", self.spinup_ms)),
        ]
    }
}

/// Build a tailored one-shot calibration plan centered around the printer's physics
/// estimates. `polymer` carries the material's thermal constants, so the flow tower of a
/// PETG spool is not sized from PLA.
pub fn build_fingerprint_plan(
    traits: Option<&HardwareTraits>,
    polymer: &PolymerThermalProps,
) -> FingerprintPlan {
    let est_flow = traits
        .and_then(|t| t.hotend.as_ref())
        .map(|h| estimate_melt_capacity(h, polymer).steady_flow_mm3_s)
        .unwrap_or(15.0);

    let est_accel = traits
        .and_then(|t| t.motion.as_ref())
        .map(|m| estimate_motion_limits(m).recommended_accel_mm_s2)
        .unwrap_or(4000.0);

    let base_spinup = traits
        .and_then(|t| t.cooling.as_ref())
        .map(|c| {
            let _ = estimate_cooling_dynamics(c);
            c.spinup_ms
        })
        .unwrap_or(350);

    let flow_start = ((est_flow * 0.6).max(5.0) * 10.0).round() / 10.0;
    let flow_end = ((est_flow * 1.45).max(flow_start + 6.0) * 10.0).round() / 10.0;

    let accel_start = (((est_accel * 0.5).max(800.0)) / 100.0).round() * 100.0;
    let accel_end = (((est_accel * 1.5).max(accel_start + 1000.0)) / 100.0).round() * 100.0;

    let step = (base_spinup / 3).max(75);
    let fan_lead_bands_ms = vec![
        base_spinup.saturating_sub(step).max(50),
        base_spinup,
        base_spinup + step,
        base_spinup + step * 2,
    ];

    FingerprintPlan {
        flow_start_mm3_s: flow_start,
        flow_end_mm3_s: flow_end,
        flow_tower_height_mm: 20.0,
        accel_start_mm_s2: accel_start,
        accel_end_mm_s2: accel_end,
        accel_tower_height_mm: 20.0,
        fan_lead_bands_ms,
    }
}

/// Convert measured clean heights/bands into safe calibrated machine limits.
pub fn resolve_fingerprint(
    plan: &FingerprintPlan,
    meas: FingerprintMeasurement,
) -> FingerprintResult {
    let flow_t = (meas.clean_flow_z_mm / plan.flow_tower_height_mm.max(1.0)).clamp(0.0, 1.0);
    let raw_flow = plan.flow_start_mm3_s + flow_t * (plan.flow_end_mm3_s - plan.flow_start_mm3_s);
    // Apply a 5% safety margin below the failure onset.
    let safe_flow = ((raw_flow * 0.95) * 10.0).round() / 10.0;

    let accel_t = (meas.clean_accel_z_mm / plan.accel_tower_height_mm.max(1.0)).clamp(0.0, 1.0);
    let raw_accel =
        plan.accel_start_mm_s2 + accel_t * (plan.accel_end_mm_s2 - plan.accel_start_mm_s2);
    let safe_accel = ((raw_accel / 100.0).round() * 100.0).max(500.0);

    let spinup_ms = plan
        .fan_lead_bands_ms
        .get(meas.best_fan_band_idx)
        .copied()
        .or_else(|| plan.fan_lead_bands_ms.first().copied())
        .unwrap_or(350);

    FingerprintResult {
        max_volumetric_flow_mm3_s: safe_flow,
        max_accel_mm_s2: safe_accel,
        spinup_ms,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::physics::traits::{
        BlowerType, CoolingTrait, HotendTrait, MotionTrait, NozzleMaterial,
    };

    #[test]
    fn builds_and_resolves_tailored_fingerprint_for_high_flow_cpap_printer() {
        let traits = HardwareTraits {
            hotend: Some(HotendTrait {
                melt_zone_mm: 23.0,
                heater_watts: 60.0,
                nozzle_material: NozzleMaterial::ChtBrass,
                thermal_mass_j_per_k: 10.0,
                max_temp_c: 300.0,
            }),
            extruder: None,
            motion: Some(MotionTrait {
                moving_mass_g: 220.0,
                leadscrew_pitch_mm: None,
                shaper_type_x: None,
                shaper_type_y: None,
                shaper_freq_x_hz: Some(50.0),
                shaper_freq_y_hz: Some(48.0),
                avoid_speed_bands: Vec::new(),
            }),
            cooling: Some(CoolingTrait {
                blower_type: BlowerType::CpapEsc,
                spinup_ms: 650,
                spindown_ms: 900,
                min_pwm_pct: 15.0,
                max_cfm: 14.0,
                duct_angles_deg: Vec::new(),
                duct_spread_deg: 65.0,
                duct_arcs_deg: Vec::new(),
            }),
        };

        let plan = build_fingerprint_plan(Some(&traits), &PolymerThermalProps::pla(210.0));
        assert!(plan.flow_end_mm3_s > 35.0);
        assert_eq!(plan.fan_lead_bands_ms[1], 650);

        let res = resolve_fingerprint(
            &plan,
            FingerprintMeasurement {
                clean_flow_z_mm: 15.0,
                clean_accel_z_mm: 12.0,
                best_fan_band_idx: 2,
            },
        );
        assert!(res.max_volumetric_flow_mm3_s > plan.flow_start_mm3_s);
        assert!(res.max_accel_mm_s2 >= plan.accel_start_mm_s2);
        assert_eq!(res.spinup_ms, plan.fan_lead_bands_ms[2]);
        assert_eq!(res.to_toml_updates().len(), 3);
    }
}
