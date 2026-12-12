//! Section 9.3: Bidirectional profile drift diff engine.

use super::FirmwareSnapshot;
use crate::config::MachineProfile;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DriftSeverity {
    /// Minor tuning difference (e.g. retraction speed).
    Info,
    /// Motion or geometry mismatch that affects print quality or speed.
    Warning,
    /// Physical hardware mismatch (nozzle or filament diameter) that will ruin a print.
    Critical,
}

#[derive(Debug, Clone, PartialEq)]
pub struct DriftItem {
    pub section: String,
    pub key: String,
    pub profile_value: f64,
    pub firmware_value: f64,
    pub unit: String,
    pub severity: DriftSeverity,
    pub message: String,
}

/// Compare a SliceBear `MachineProfile` against a live or parsed `FirmwareSnapshot`.
pub fn diff_profile(profile: &MachineProfile, snap: &FirmwareSnapshot) -> Vec<DriftItem> {
    let mut items = Vec::new();

    check_f64(
        &mut items,
        "machine",
        "nozzle_diameter_mm",
        profile.machine.nozzle_diameter_mm,
        snap.nozzle_diameter_mm,
        0.01,
        "mm",
        DriftSeverity::Critical,
    );
    check_f64(
        &mut items,
        "machine",
        "filament_diameter_mm",
        profile.machine.filament_diameter_mm,
        snap.filament_diameter_mm,
        0.05,
        "mm",
        DriftSeverity::Critical,
    );
    if let Some(bed_r) = profile.bounds.bed_radius_mm {
        check_f64(
            &mut items,
            "bounds",
            "bed_radius_mm",
            bed_r,
            snap.print_radius_mm,
            0.5,
            "mm",
            DriftSeverity::Warning,
        );
    }
    if let Some(delta_r) = profile.bounds.delta_radius_mm {
        check_f64(
            &mut items,
            "bounds",
            "delta_radius_mm",
            delta_r,
            snap.delta_radius_mm,
            0.5,
            "mm",
            DriftSeverity::Warning,
        );
    }
    check_f64(
        &mut items,
        "motion",
        "max_speed_xy_mm_s",
        profile.motion.max_speed_xy_mm_s,
        snap.max_velocity_mm_s,
        1.0,
        "mm/s",
        DriftSeverity::Warning,
    );
    check_f64(
        &mut items,
        "motion",
        "max_speed_z_mm_s",
        profile.motion.max_speed_z_mm_s,
        snap.max_z_velocity_mm_s,
        0.5,
        "mm/s",
        DriftSeverity::Warning,
    );
    check_f64(
        &mut items,
        "motion",
        "max_accel_mm_s2",
        profile.motion.max_accel_mm_s2,
        snap.max_accel_mm_s2,
        50.0,
        "mm/s^2",
        DriftSeverity::Warning,
    );
    check_f64(
        &mut items,
        "extruder",
        "base_retract_mm",
        profile.extruder.base_retract_mm,
        snap.retract_length_mm,
        0.05,
        "mm",
        DriftSeverity::Warning,
    );
    check_f64(
        &mut items,
        "extruder",
        "retract_speed_mm_s",
        profile.extruder.retract_speed_mm_s,
        snap.retract_speed_mm_s,
        1.0,
        "mm/s",
        DriftSeverity::Info,
    );

    items
}

/// Convert selected drift items into `(section, key, toml_value)` tuples for profile updates.
pub fn toml_updates_from_drift(items: &[DriftItem]) -> Vec<(String, String, String)> {
    items
        .iter()
        .map(|d| {
            let val = if (d.firmware_value.fract()).abs() < 1e-6 {
                format!("{:.1}", d.firmware_value)
            } else {
                format!("{}", d.firmware_value)
            };
            (d.section.clone(), d.key.clone(), val)
        })
        .collect()
}

#[allow(clippy::too_many_arguments)]
fn check_f64(
    out: &mut Vec<DriftItem>,
    section: &str,
    key: &str,
    profile_val: f64,
    fw_val: Option<f64>,
    tol: f64,
    unit: &str,
    severity: DriftSeverity,
) {
    let Some(fw) = fw_val else {
        return;
    };
    if (profile_val - fw).abs() > tol {
        out.push(DriftItem {
            section: section.into(),
            key: key.into(),
            profile_value: profile_val,
            firmware_value: fw,
            unit: unit.into(),
            severity,
            message: format!(
                "[{section}].{key}: profile has {profile_val} {unit}, firmware reports {fw} {unit}"
            ),
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn detects_nozzle_and_accel_drift_against_bearpole() {
        let cfg_dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../configs");
        let profile = crate::config::load_machine(&cfg_dir.join("bearpole.toml")).unwrap();

        let snap = FirmwareSnapshot {
            firmware: "klipper".into(),
            nozzle_diameter_mm: Some(0.6),
            max_accel_mm_s2: Some(profile.motion.max_accel_mm_s2 + 1000.0),
            retract_length_mm: Some(profile.extruder.base_retract_mm),
            ..Default::default()
        };

        let diffs = diff_profile(&profile, &snap);
        assert_eq!(diffs.len(), 2);
        assert_eq!(diffs[0].key, "nozzle_diameter_mm");
        assert_eq!(diffs[0].severity, DriftSeverity::Critical);
        assert_eq!(diffs[1].key, "max_accel_mm_s2");
        assert_eq!(diffs[1].severity, DriftSeverity::Warning);

        let updates = toml_updates_from_drift(&diffs);
        assert_eq!(
            updates[0],
            ("machine".into(), "nozzle_diameter_mm".into(), "0.6".into())
        );
    }
}
