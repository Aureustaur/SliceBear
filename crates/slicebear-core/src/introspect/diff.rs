//! Section 9.3: Bidirectional profile drift diff engine.

use super::FirmwareSnapshot;
use crate::config::{MachineProfile, Material};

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
    let motion_trait = profile.traits.as_ref().and_then(|t| t.motion.as_ref());
    check_opt_f64(
        &mut items,
        "traits.motion",
        "shaper_freq_x_hz",
        motion_trait.and_then(|m| m.shaper_freq_x_hz),
        snap.input_shaper_freq_x,
        0.5,
        "Hz",
        DriftSeverity::Info,
    );
    check_opt_f64(
        &mut items,
        "traits.motion",
        "shaper_freq_y_hz",
        motion_trait.and_then(|m| m.shaper_freq_y_hz),
        snap.input_shaper_freq_y,
        0.5,
        "Hz",
        DriftSeverity::Info,
    );

    items
}

/// Live pre-flight safety warnings comparing the active machine/material against Klipper settings.
pub fn preflight_warnings(
    profile: &MachineProfile,
    material: &Material,
    snap: &FirmwareSnapshot,
) -> Vec<String> {
    let mut warnings = Vec::new();
    let peak_nozzle = material
        .nozzle_temp_c
        .max(material.first_layer_nozzle_temp_c);
    if let Some(max_temp) = snap.extruder_max_temp_c {
        if peak_nozzle >= max_temp {
            warnings.push(format!(
                "Nozzle target ({peak_nozzle:.0} °C) meets or exceeds firmware max_temp ({max_temp:.0} °C); Klipper will shut down."
            ));
        } else if max_temp - peak_nozzle < 10.0 {
            warnings.push(format!(
                "Nozzle target ({peak_nozzle:.0} °C) leaves only {:.0} °C margin below firmware max_temp ({max_temp:.0} °C).",
                max_temp - peak_nozzle
            ));
        }
    }
    let peak_bed = material.bed_temp_c.max(material.first_layer_bed_temp_c);
    if let Some(max_bed) = snap.bed_max_temp_c {
        if peak_bed >= max_bed {
            warnings.push(format!(
                "Bed target ({peak_bed:.0} °C) meets or exceeds firmware max_temp ({max_bed:.0} °C); Klipper will shut down."
            ));
        } else if max_bed - peak_bed < 5.0 {
            warnings.push(format!(
                "Bed target ({peak_bed:.0} °C) leaves only {:.0} °C margin below firmware max_temp ({max_bed:.0} °C).",
                max_bed - peak_bed
            ));
        }
    }
    if profile.probe.mesh_in_gcode && snap.start_print_meshes_bed {
        warnings.push(
            "Double bed-mesh conflict: profile sets probe.mesh_in_gcode = true, and START_PRINT also runs BED_MESH_CALIBRATE."
                .to_string(),
        );
    }
    for d in diff_profile(profile, snap) {
        if matches!(d.severity, DriftSeverity::Critical | DriftSeverity::Warning) {
            warnings.push(d.message);
        }
    }
    warnings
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
fn check_opt_f64(
    out: &mut Vec<DriftItem>,
    section: &str,
    key: &str,
    profile_val: Option<f64>,
    fw_val: Option<f64>,
    tol: f64,
    unit: &str,
    severity: DriftSeverity,
) {
    let Some(fw) = fw_val else {
        return;
    };
    match profile_val {
        None => out.push(DriftItem {
            section: section.into(),
            key: key.into(),
            profile_value: 0.0,
            firmware_value: fw,
            unit: unit.into(),
            severity,
            message: format!("[{section}].{key}: unset in profile, firmware reports {fw} {unit}"),
        }),
        Some(pv) if (pv - fw).abs() > tol => out.push(DriftItem {
            section: section.into(),
            key: key.into(),
            profile_value: pv,
            firmware_value: fw,
            unit: unit.into(),
            severity,
            message: format!(
                "[{section}].{key}: profile has {pv} {unit}, firmware reports {fw} {unit}"
            ),
        }),
        Some(_) => {}
    }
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

    #[test]
    fn preflight_flags_tight_max_temp_and_double_bed_mesh() {
        let cfg_dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../configs");
        let profile = crate::config::load_machine(&cfg_dir.join("bearpole.toml")).unwrap();
        let mats = crate::config::load_materials(&cfg_dir.join("materials.toml")).unwrap();
        let asa = mats.get("asa").unwrap().resolved("bearpole");

        let tight = FirmwareSnapshot {
            firmware: "klipper".into(),
            extruder_max_temp_c: Some(270.0),
            bed_max_temp_c: Some(130.0),
            start_print_meshes_bed: true,
            ..Default::default()
        };
        let warns = preflight_warnings(&profile, &asa, &tight);
        assert!(
            warns.iter().any(|w| w.contains("only 5 °C margin")),
            "{warns:?}"
        );
        assert!(
            warns.iter().any(|w| w.contains("Double bed-mesh conflict")),
            "{warns:?}"
        );

        let clean = FirmwareSnapshot {
            firmware: "klipper".into(),
            extruder_max_temp_c: Some(300.0),
            bed_max_temp_c: Some(130.0),
            start_print_meshes_bed: false,
            ..Default::default()
        };
        assert!(preflight_warnings(&profile, &asa, &clean).is_empty());
    }

    #[test]
    fn diff_detects_missing_or_drifted_input_shaper_frequencies() {
        let cfg_dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../configs");
        let base_text = std::fs::read_to_string(cfg_dir.join("3dls.toml")).unwrap();
        let profile: MachineProfile = toml::from_str(&base_text).unwrap();
        let snap = FirmwareSnapshot {
            firmware: "klipper".into(),
            input_shaper_type_x: Some("mzv".into()),
            input_shaper_freq_x: Some(48.2),
            input_shaper_type_y: Some("ei".into()),
            input_shaper_freq_y: Some(44.0),
            ..Default::default()
        };
        let diffs = diff_profile(&profile, &snap);
        assert!(diffs
            .iter()
            .any(|d| d.section == "traits.motion" && d.key == "shaper_freq_x_hz"));
        assert!(diffs
            .iter()
            .any(|d| d.section == "traits.motion" && d.key == "shaper_freq_y_hz"));

        let mut updated_text = base_text;
        for (sec, key, val) in toml_updates_from_drift(&diffs) {
            updated_text = crate::config::upsert_toml_key(&updated_text, &sec, &key, &val);
        }
        let reloaded: MachineProfile = toml::from_str(&updated_text).unwrap();
        reloaded.validate().unwrap();
        let motion = reloaded.traits.unwrap().motion.unwrap();
        assert_eq!(motion.moving_mass_g, 250.0);
        assert_eq!(motion.shaper_freq_x_hz, Some(48.2));
        assert_eq!(motion.shaper_freq_y_hz, Some(44.0));
    }
}
