//! The machine profiles that ship with this build, embedded at compile time.
//!
//! The app can run from a config directory that holds an older copy of a profile.
//! Embedding the shipped text lets the app compare the two and warn without
//! touching the file, which may hold calibration.

/// The shipped TOML for a machine id, if this build knows it.
pub fn profile(machine_id: &str) -> Option<&'static str> {
    match machine_id {
        "bearpole" => Some(include_str!("../../../configs/bearpole.toml")),
        "3dls" => Some(include_str!("../../../configs/3dls.toml")),
        _ => None,
    }
}

/// One sentence for the values where the active profile differs from the shipped copy,
/// or `None` when they agree. The file is never changed.
pub fn drift_note(active: &slicebear_core::config::MachineProfile) -> Option<String> {
    let text = profile(&active.machine.id)?;
    let shipped: slicebear_core::config::MachineProfile = toml::from_str(text).ok()?;
    let drift = slicebear_core::config::profile_drift(active, &shipped);
    if drift.is_empty() {
        return None;
    }
    let detail = drift
        .iter()
        .map(|item| format!("{} {} (shipped {})", item.field, item.active, item.shipped))
        .collect::<Vec<_>>()
        .join("; ");
    Some(format!(
        "The active {} profile differs from the shipped copy: {detail}. \
         Slicing uses the active file. Do not overwrite it if you calibrated this printer.",
        active.machine.name
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shipped_profiles_parse() {
        for id in ["bearpole", "3dls"] {
            let text = profile(id).expect("a shipped profile");
            let parsed: slicebear_core::config::MachineProfile =
                toml::from_str(text).expect("the shipped profile parses");
            assert_eq!(parsed.machine.id, id);
        }
        assert!(profile("unknown").is_none());
    }

    #[test]
    fn a_stale_profile_gets_a_note() {
        let path = slicebear_core::paths::config_file("bearpole.toml");
        let shipped = slicebear_core::config::load_machine(&path).unwrap();
        assert!(drift_note(&shipped).is_none());

        let mut stale = shipped.clone();
        stale.bounds.max_z_mm = 336.999;
        stale.extruder.max_volumetric_flow_mm3_s = 14.3;
        if let Some(towers) = stale.bounds.towers.as_mut() {
            towers.a_position_endstop_mm += 0.125;
        }
        let note = drift_note(&stale).expect("a stale profile must be named");
        assert!(
            note.contains("max Z (mm) 336.999 (shipped 336.874)"),
            "{note}"
        );
        assert!(
            note.contains("flow limit (mm3/s) 14.3 (shipped 13.5)"),
            "{note}"
        );
        assert!(note.contains("tower A endstop (mm)"), "{note}");
    }
}
