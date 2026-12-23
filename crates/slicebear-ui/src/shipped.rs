//! The machine profiles that ship with this build, embedded at compile time.
//!
//! The app can run from a config directory that holds an older copy of a profile.
//! Embedding the shipped text lets the app compare the two and warn without
//! touching the file, which may hold calibration.

use std::path::Path;

/// The shipped TOML for a machine id, if this build knows it.
pub fn profile(machine_id: &str) -> Option<&'static str> {
    match machine_id {
        "bearpole" => Some(include_str!("../../../configs/bearpole.toml")),
        "3dls" => Some(include_str!("../../../configs/3dls.toml")),
        "k1" => Some(include_str!("../../../configs/k1.toml")),
        _ => None,
    }
}

/// True when `path` holds exactly the profile this build ships, so the UI can call it an
/// example. A saved edit makes the file the user's own copy.
pub fn is_shipped_copy(path: &Path, machine_id: &str) -> bool {
    let Some(text) = profile(machine_id) else {
        return false;
    };
    std::fs::read_to_string(path).is_ok_and(|active| active == text)
}

/// The label for the machine picker while the active file is the shipped example.
pub fn example_label(path: &Path, machine_id: &str) -> Option<&'static str> {
    is_shipped_copy(path, machine_id).then_some("Shipped example profile")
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
        for id in ["bearpole", "3dls", "k1"] {
            let text = profile(id).expect("a shipped profile");
            let parsed: slicebear_core::config::MachineProfile =
                toml::from_str(text).expect("the shipped profile parses");
            assert_eq!(parsed.machine.id, id);
        }
        assert!(profile("unknown").is_none());
    }

    #[test]
    fn only_an_unchanged_shipped_file_is_an_example() {
        let shipped = slicebear_core::paths::config_file("bearpole.toml");
        assert!(is_shipped_copy(&shipped, "bearpole"));
        assert!(!is_shipped_copy(&shipped, "3dls"));
        assert!(!is_shipped_copy(&shipped, "unknown"));

        let dir = std::env::temp_dir().join(format!("slicebear-example-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let edited = dir.join("bearpole.toml");
        let text = std::fs::read_to_string(&shipped).unwrap().replacen(
            "name = \"Bearpole\"",
            "name = \"Mine\"",
            1,
        );
        std::fs::write(&edited, text).unwrap();
        assert!(!is_shipped_copy(&edited, "bearpole"));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_example_label_follows_the_file() {
        let dir = std::env::temp_dir().join(format!("slicebear-label-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("bearpole.toml");
        std::fs::write(&path, profile("bearpole").unwrap()).unwrap();
        assert_eq!(
            example_label(&path, "bearpole"),
            Some("Shipped example profile"),
            "an exact copy must show the label"
        );

        let edits = crate::pages::PrintEdits {
            layer_height_mm: 0.16,
            perimeters: 4,
            ..Default::default()
        };
        let stage5 = crate::pages::Stage5Settings {
            wall_ordering: "inner_outer_inner",
            perimeter_engine: "arachne",
            reverse_on_odd_overhangs: true,
            scarf_seams: true,
            seam_position: "rear",
            scarf_length_mm: 16.0,
            scarf_steps: 20,
        };
        crate::pages::save_print_edits_to_machine(&dir, "bearpole", &edits, true, true, &stage5)
            .expect("the example copy must save");
        assert_eq!(
            example_label(&path, "bearpole"),
            None,
            "a save must hide the label"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_stale_profile_gets_a_note() {
        let path = slicebear_core::paths::config_file("bearpole.toml");
        let shipped = slicebear_core::config::load_machine(&path).unwrap();
        assert!(drift_note(&shipped).is_none());

        let mut stale = shipped.clone();
        stale.bounds.max_z_mm = 336.749;
        stale.extruder.max_volumetric_flow_mm3_s = 14.3;
        if let Some(towers) = stale.bounds.towers.as_mut() {
            towers.a_position_endstop_mm += 0.125;
        }
        let note = drift_note(&stale).expect("a stale profile must be named");
        assert!(
            note.contains("max Z (mm) 336.749 (shipped 336.999)"),
            "{note}"
        );
        assert!(
            note.contains("flow limit (mm3/s) 14.3 (shipped 14.1)"),
            "{note}"
        );
        assert!(note.contains("tower A endstop (mm)"), "{note}");
    }
}
