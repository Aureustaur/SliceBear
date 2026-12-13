//! Comprehensive tests covering every supported slicer/firmware format, secret
//! redaction, safe `materials.toml` merging, and end-to-end slicing of imported profiles.

use std::fs;
use std::path::{Path, PathBuf};

use slicebear_core::config::{Firmware, Kinematics};
use slicebear_core::preset::Preset;
use slicebear_import::{
    import_paths, inspect_paths, ImportOptions, SourceFormat, WarningLevel, WriteOptions,
};

fn temp_dir(name: &str) -> PathBuf {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("slicebear-import-test-{name}-{nanos}"));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

/// Build an uncompressed (Stored method 0) valid ZIP archive in memory for testing
/// `.3mf`, `.curaprofile`, and `.orca_printer` inputs.
fn build_stored_zip(entries: &[(&str, &[u8])]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut cd = Vec::new();

    for (name, data) in entries {
        let local_offset = out.len() as u32;
        let name_bytes = name.as_bytes();
        let crc = crc32(data);
        let size = data.len() as u32;

        // Local file header
        out.extend_from_slice(&[0x50, 0x4b, 0x03, 0x04]);
        out.extend_from_slice(&20u16.to_le_bytes()); // version needed
        out.extend_from_slice(&0u16.to_le_bytes()); // flags
        out.extend_from_slice(&0u16.to_le_bytes()); // method: stored
        out.extend_from_slice(&0u16.to_le_bytes()); // mod time
        out.extend_from_slice(&0u16.to_le_bytes()); // mod date
        out.extend_from_slice(&crc.to_le_bytes());
        out.extend_from_slice(&size.to_le_bytes());
        out.extend_from_slice(&size.to_le_bytes());
        out.extend_from_slice(&(name_bytes.len() as u16).to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes()); // extra len
        out.extend_from_slice(name_bytes);
        out.extend_from_slice(data);

        // Central directory header
        cd.extend_from_slice(&[0x50, 0x4b, 0x01, 0x02]);
        cd.extend_from_slice(&20u16.to_le_bytes());
        cd.extend_from_slice(&20u16.to_le_bytes());
        cd.extend_from_slice(&0u16.to_le_bytes());
        cd.extend_from_slice(&0u16.to_le_bytes());
        cd.extend_from_slice(&0u16.to_le_bytes());
        cd.extend_from_slice(&0u16.to_le_bytes());
        cd.extend_from_slice(&crc.to_le_bytes());
        cd.extend_from_slice(&size.to_le_bytes());
        cd.extend_from_slice(&size.to_le_bytes());
        cd.extend_from_slice(&(name_bytes.len() as u16).to_le_bytes());
        cd.extend_from_slice(&0u16.to_le_bytes()); // extra
        cd.extend_from_slice(&0u16.to_le_bytes()); // comment
        cd.extend_from_slice(&0u16.to_le_bytes()); // disk
        cd.extend_from_slice(&0u16.to_le_bytes()); // int attrs
        cd.extend_from_slice(&0u32.to_le_bytes()); // ext attrs
        cd.extend_from_slice(&local_offset.to_le_bytes());
        cd.extend_from_slice(name_bytes);
    }

    let cd_offset = out.len() as u32;
    let cd_size = cd.len() as u32;
    out.extend_from_slice(&cd);

    // End of central directory
    let count = entries.len() as u16;
    out.extend_from_slice(&[0x50, 0x4b, 0x05, 0x06]);
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&count.to_le_bytes());
    out.extend_from_slice(&count.to_le_bytes());
    out.extend_from_slice(&cd_size.to_le_bytes());
    out.extend_from_slice(&cd_offset.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());

    out
}

fn crc32(data: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for &b in data {
        crc ^= u32::from(b);
        for _ in 0..8 {
            let mask = (crc & 1).wrapping_neg();
            crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
        }
    }
    !crc
}

/// Write a watertight 20x20x20 mm binary STL cube centered around origin.
fn write_20mm_cube_stl(path: &Path) {
    let min = -10.0f32;
    let max = 10.0f32;
    let v = [
        [min, min, 0.0],
        [max, min, 0.0],
        [max, max, 0.0],
        [min, max, 0.0],
        [min, min, 20.0],
        [max, min, 20.0],
        [max, max, 20.0],
        [min, max, 20.0],
    ];
    let tris = [
        // bottom
        ([0.0, 0.0, -1.0], v[0], v[2], v[1]),
        ([0.0, 0.0, -1.0], v[0], v[3], v[2]),
        // top
        ([0.0, 0.0, 1.0], v[4], v[5], v[6]),
        ([0.0, 0.0, 1.0], v[4], v[6], v[7]),
        // front
        ([0.0, -1.0, 0.0], v[0], v[1], v[5]),
        ([0.0, -1.0, 0.0], v[0], v[5], v[4]),
        // back
        ([0.0, 1.0, 0.0], v[2], v[3], v[7]),
        ([0.0, 1.0, 0.0], v[2], v[7], v[6]),
        // left
        ([-1.0, 0.0, 0.0], v[3], v[0], v[4]),
        ([-1.0, 0.0, 0.0], v[3], v[4], v[7]),
        // right
        ([1.0, 0.0, 0.0], v[1], v[2], v[6]),
        ([1.0, 0.0, 0.0], v[1], v[6], v[5]),
    ];

    let mut buf = Vec::with_capacity(84 + tris.len() * 50);
    buf.extend_from_slice(&[0u8; 80]);
    buf.extend_from_slice(&(tris.len() as u32).to_le_bytes());
    for (n, a, b, c) in tris {
        for p in [n, a, b, c] {
            for f in p {
                buf.extend_from_slice(&f.to_le_bytes());
            }
        }
        buf.extend_from_slice(&0u16.to_le_bytes());
    }
    fs::write(path, buf).unwrap();
}

#[test]
fn prusaslicer_bundle_imports_and_redacts_secrets() {
    let dir = temp_dir("prusa");
    let ini_path = dir.join("bundle.ini");
    let mut circle_pts = Vec::new();
    for i in 0..72 {
        let ang = (i as f64) * std::f64::consts::TAU / 72.0;
        circle_pts.push(format!("{:.3}x{:.3}", 130.0 * ang.cos(), 130.0 * ang.sin()));
    }
    let ini = format!(
        r#"
[physical_printer:My Delta]
host_type = moonraker
preset_names = Custom Delta
print_host = 10.200.254.50
printhost_apikey = SECRET_SHOULD_NEVER_APPEAR_987654

[printer:Custom Delta]
bed_shape = {}
gcode_flavor = klipper
max_print_height = 330
nozzle_diameter = 0.4
filament_diameter = 1.75
retract_length = 1.2
retract_speed = 35
start_gcode = START_PRINT BED=[first_layer_bed_temperature] EXTRUDER=[first_layer_temperature]\nG92 E0
end_gcode = M104 S0\nM140 S0\nG28

[print:Custom Delta]
compatible_printers = Custom Delta
layer_height = 0.2
first_layer_height = 0.25
extrusion_width = 0.45
first_layer_extrusion_width = 200%
perimeter_speed = 120
external_perimeter_speed = 55%
infill_speed = 150
travel_speed = 280
fill_density = 20%
fill_pattern = gyroid
top_solid_layers = 4
bottom_solid_layers = 3

[print:Custom Delta PETG]
compatible_printers = Custom Delta
perimeter_speed = 50
external_perimeter_speed = 50%
fill_density = 15%
fill_pattern = honeycomb
only_retract_when_crossing_perimeters = 1

[filament:PLA]
filament_type = PLA
temperature = 210
first_layer_temperature = 220
bed_temperature = 60
first_layer_bed_temperature = 65
filament_max_volumetric_speed = 15
min_fan_speed = 25
max_fan_speed = 75

[filament:PETG]
filament_type = PETG
temperature = 240
first_layer_temperature = 245
bed_temperature = 75
first_layer_bed_temperature = 75
filament_max_volumetric_speed = 15
min_fan_speed = 10
max_fan_speed = 30
"#,
        circle_pts.join(",")
    );
    fs::write(&ini_path, ini).unwrap();

    let bundle = inspect_paths(&[ini_path], &ImportOptions::default()).unwrap();
    assert_eq!(bundle.machines.len(), 1);
    let m = &bundle.machines[0];
    assert_eq!(m.profile.machine.kinematics, Kinematics::Delta);
    assert_eq!(m.profile.machine.firmware, Firmware::Klipper);
    assert!((m.profile.machine.first_layer_extrusion_width_mm - 0.8).abs() < 1e-6);
    assert!((m.profile.speeds.external_perimeter_mm_s - 66.0).abs() < 1e-6);
    assert!(m.profile.print.materials.contains_key("petg"));
    assert_eq!(m.profile.network.as_ref().unwrap().protocol, "moonraker");
    assert!(!m.toml_text.contains("SECRET_SHOULD_NEVER_APPEAR_987654"));
    for w in &bundle.warnings {
        assert!(!w.message.contains("SECRET_SHOULD_NEVER_APPEAR_987654"));
    }

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn prusaslicer_auto_infill_is_kept_as_auto() {
    let dir = temp_dir("auto_infill");
    let ini_path = dir.join("auto.ini");
    let ini = r#"
[printer:AutoTest]
bed_shape = 0x0,200x0,200x200,0x200
gcode_flavor = marlin
max_print_height = 200
nozzle_diameter = 0.4
filament_diameter = 1.75

[print:AutoTest]
compatible_printers = AutoTest
layer_height = 0.2
fill_density = 20%
fill_pattern = auto

[filament:PLA]
filament_type = PLA
temperature = 210
bed_temperature = 60
"#;
    fs::write(&ini_path, ini).unwrap();

    let bundle = inspect_paths(&[ini_path], &ImportOptions::default()).unwrap();
    let machine = &bundle.machines[0];

    // The vendor asked the slicer to choose the fill. Keep that choice instead of
    // pinning the profile to one pattern.
    assert!(
        machine.toml_text.contains("infill_pattern = \"auto\""),
        "imported TOML lost the auto pattern:\n{}",
        machine.toml_text
    );
    assert!(
        !bundle.warnings.iter().any(|w| w.message.contains("infill")),
        "auto should not need a translation note: {:?}",
        bundle.warnings
    );

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn unknown_vendor_infill_falls_back_to_auto() {
    let dir = temp_dir("unknown_infill");
    let ini_path = dir.join("unknown.ini");
    let ini = r#"
[printer:OddFill]
bed_shape = 0x0,200x0,200x200,0x200
gcode_flavor = marlin
max_print_height = 200
nozzle_diameter = 0.4
filament_diameter = 1.75

[print:OddFill]
compatible_printers = OddFill
layer_height = 0.2
fill_density = 20%
fill_pattern = hilbertcurve

[filament:PLA]
filament_type = PLA
temperature = 210
bed_temperature = 60
"#;
    fs::write(&ini_path, ini).unwrap();

    let bundle = inspect_paths(&[ini_path], &ImportOptions::default()).unwrap();
    let machine = &bundle.machines[0];

    // SliceBear has no Hilbert curve. Rather than pin the profile to grid, let the
    // per-island solver choose.
    assert!(
        machine.toml_text.contains("infill_pattern = \"auto\""),
        "an unknown pattern should fall back to auto:\n{}",
        machine.toml_text
    );
    assert!(
        bundle
            .warnings
            .iter()
            .any(|w| w.message.contains("hilbertcurve") && w.message.contains("auto")),
        "the import should say what it did with the pattern: {:?}",
        bundle.warnings
    );

    let _ = fs::remove_dir_all(&dir);
}

/// Write a minimal PrusaSlicer bundle with the reference Lion PETG filament.
///
/// Auto cooling is off, the stored band is 30-100 %, and there is no separate bridge
/// speed. The always-on switch decides whether the vendor print runs that band.
fn lion_petg_ini(dir: &Path, fan_always_on: u8) -> PathBuf {
    let ini_path = dir.join("petg.ini");
    let ini = format!(
        r#"
[printer:PetgFan]
bed_shape = 0x0,220x0,220x220,0x220
gcode_flavor = marlin
max_print_height = 250
nozzle_diameter = 0.4
filament_diameter = 1.75

[print:PetgFan]
compatible_printers = PetgFan
layer_height = 0.2
fill_density = 20%
fill_pattern = gyroid

[filament:Lion PETG]
cooling = 0
fan_always_on = {fan_always_on}
min_fan_speed = 30
max_fan_speed = 100
bridge_fan_speed = 0
"#
    );
    fs::write(&ini_path, ini).unwrap();
    ini_path
}

#[test]
fn prusaslicer_cooling_off_imports_no_part_fan() {
    let dir = temp_dir("petg_fan");
    let ini_path = lion_petg_ini(&dir, 0);
    let bundle = inspect_paths(&[ini_path], &ImportOptions::default()).unwrap();
    let petg = bundle
        .materials
        .iter()
        .find(|m| m.id == "petg")
        .expect("the PETG filament should import");

    assert_eq!(
        petg.material.fan_min_pct, 0.0,
        "auto cooling off and no always-on fan means no part fan"
    );
    assert_eq!(petg.material.fan_max_pct, 0.0, "no part fan at all");
    assert_eq!(
        petg.material.bridge_fan_pct, 0.0,
        "a profile with no part fan gets no bridge burst"
    );
    assert!(
        !bundle
            .warnings
            .iter()
            .any(|w| w.message.contains("cooling is off")),
        "an import that matches the vendor print needs no cooling note"
    );

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn prusaslicer_fan_always_on_keeps_the_band_when_cooling_is_off() {
    let dir = temp_dir("petg_fan_always_on");
    let ini_path = lion_petg_ini(&dir, 1);
    let bundle = inspect_paths(&[ini_path], &ImportOptions::default()).unwrap();
    let petg = bundle
        .materials
        .iter()
        .find(|m| m.id == "petg")
        .expect("the PETG filament should import");

    assert_eq!(petg.material.fan_min_pct, 30.0, "the always-on fan is real");
    assert_eq!(petg.material.fan_max_pct, 100.0);
    // 0 means "no separate bridge speed" in the vendor file, so the maximum applies.
    assert_eq!(
        petg.material.bridge_fan_pct, 100.0,
        "a bridge still needs air"
    );
    let note = bundle
        .warnings
        .iter()
        .find(|w| w.scope == "Lion PETG" && w.message.contains("cooling is off"))
        .expect("a note about the cooling flag");
    assert_eq!(note.level, WarningLevel::Caution);
    assert!(
        note.message.contains("30-100 %"),
        "the note must state the kept band: {}",
        note.message
    );

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn prusaslicer_cooling_on_has_no_fan_band_note() {
    let dir = temp_dir("fan_note_on");
    let ini_path = dir.join("cooling.ini");
    let ini = r#"
[printer:Warm]
bed_shape = 0x0,220x0,220x220,0x220
max_print_height = 250
nozzle_diameter = 0.4

[print:Warm]
compatible_printers = Warm
layer_height = 0.2

[filament:Lion PLA]
filament_type = PLA
cooling = 1
min_fan_speed = 35
max_fan_speed = 100
"#;
    fs::write(&ini_path, ini).unwrap();

    let bundle = inspect_paths(&[ini_path], &ImportOptions::default()).unwrap();
    assert_eq!(bundle.materials.len(), 1);
    assert_eq!(bundle.materials[0].material.fan_min_pct, 35.0);
    assert!(
        !bundle
            .warnings
            .iter()
            .any(|w| w.message.contains("cooling is off")),
        "cooling on must not warn about the band"
    );

    let _ = fs::remove_dir_all(&dir);
}

/// Every key name in a TOML document, including the last part of each table header.
fn toml_key_names(value: &toml::Value, out: &mut Vec<String>) {
    match value {
        toml::Value::Table(table) => {
            for (key, child) in table {
                out.push(key.clone());
                toml_key_names(child, out);
            }
        }
        toml::Value::Array(items) => {
            for item in items {
                toml_key_names(item, out);
            }
        }
        _ => {}
    }
}

#[test]
fn imported_profile_has_no_slicebear_only_keys() {
    let dir = temp_dir("slicebear_only_keys");
    let ini_path = dir.join("prusa.ini");
    let ini = r#"
[printer:Plain]
bed_shape = 0x0,220x0,220x220,0x220
gcode_flavor = marlin
max_print_height = 250
nozzle_diameter = 0.4
filament_diameter = 1.75
retract_length = 0.8

[print:Plain]
compatible_printers = Plain
layer_height = 0.2
fill_density = 20%
fill_pattern = gyroid
perimeters = 3

[filament:PLA]
filament_type = PLA
temperature = 210
bed_temperature = 60
"#;
    fs::write(&ini_path, ini).unwrap();

    let bundle = inspect_paths(&[ini_path], &ImportOptions::default()).unwrap();
    assert!(!bundle.machines.is_empty(), "the fixture should import");

    // No vendor bundle has these keys, so the import sets each one to the value a
    // profile gets when the key is missing. The emitted file must leave them out. If
    // the emitter starts writing one, an imported machine would look as if the vendor
    // bundle asked for that value, and a later change to the schema default would never
    // reach the imported profile.
    const SLICEBEAR_ONLY: &[&str] = &[
        "gantry_clearance_mm",
        "fan_lead_time_ms",
        "tree_supports",
        "tree_branch_spacing_mm",
        "tree_trunk_diameter_mm",
        "sequential",
        "extra_perimeters_on_overhangs",
        "min_layer_time_s",
        "min_print_speed_mm_s",
        "overhang_boost_enabled",
        "arc_fitting",
        "zhop",
    ];

    for machine in &bundle.machines {
        let parsed: toml::Value = toml::from_str(&machine.toml_text).unwrap();
        let mut names = Vec::new();
        toml_key_names(&parsed, &mut names);

        // The document must be the imported profile, or the check below proves nothing.
        for supplied in ["nozzle_diameter_mm", "firmware", "kinematics"] {
            assert!(
                names.iter().any(|name| name == supplied),
                "imported {} lost the key {supplied}:\n{}",
                machine.id,
                machine.toml_text
            );
        }

        for key in SLICEBEAR_ONLY {
            assert!(
                !names.iter().any(|name| name.as_str() == *key),
                "imported {} wrote the SliceBear-only key {key}; a vendor bundle has no such \
                 value:\n{}",
                machine.id,
                machine.toml_text
            );
        }
    }

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn orca_json_with_inherits_and_3mf_import_cleanly() {
    let dir = temp_dir("orca");
    let base_json = dir.join("base_printer.json");
    let child_json = dir.join("voron_trident.json");
    let proc_json = dir.join("process_020.json");
    let fil_json = dir.join("orca_asa.json");

    fs::write(
        &base_json,
        r#"{
  "type": "machine",
  "name": "Base CoreXY",
  "instantiation": "false",
  "gcode_flavor": "klipper",
  "printable_area": ["0x0", "250x0", "250x250", "0x250"],
  "printable_height": "250",
  "nozzle_diameter": ["0.4"],
  "filament_diameter": ["1.75"],
  "machine_max_speed_x": ["300"],
  "machine_max_speed_z": ["20"],
  "machine_start_gcode": "START_PRINT BED={bed_temperature[0]} EXTRUDER={nozzle_temperature_initial_layer[0]}",
  "machine_end_gcode": "M104 S0\nM140 S0\nG28 X0 Y0"
}"#,
    )
    .unwrap();

    fs::write(
        &child_json,
        r#"{
  "type": "machine",
  "name": "Voron Trident 250",
  "inherits": "Base CoreXY",
  "retraction_length": ["0.6"],
  "retraction_speed": ["40"]
}"#,
    )
    .unwrap();

    fs::write(
        &proc_json,
        r#"{
  "type": "process",
  "name": "0.20mm Standard @Voron",
  "compatible_printers": ["Voron Trident 250"],
  "layer_height": "0.2",
  "initial_layer_print_height": "0.25",
  "line_width": "0.45",
  "wall_loops": "3",
  "top_shell_layers": "4",
  "bottom_shell_layers": "4",
  "sparse_infill_density": "20%",
  "sparse_infill_pattern": "gyroid",
  "inner_wall_speed": "120",
  "outer_wall_speed": "80",
  "sparse_infill_speed": "150",
  "travel_speed": "250"
}"#,
    )
    .unwrap();

    fs::write(
        &fil_json,
        r#"{
  "type": "filament",
  "name": "Polymaker ASA",
  "filament_type": ["ASA"],
  "nozzle_temperature": ["260"],
  "nozzle_temperature_initial_layer": ["265"],
  "hot_plate_temp": ["100"],
  "hot_plate_temp_initial_layer": ["105"],
  "filament_max_volumetric_speed": ["16"],
  "fan_min_speed": ["0"],
  "fan_max_speed": ["15"]
}"#,
    )
    .unwrap();

    let bundle = inspect_paths(std::slice::from_ref(&dir), &ImportOptions::default()).unwrap();
    assert!(bundle.detected_formats.contains(&SourceFormat::OrcaSlicer));
    assert_eq!(bundle.machines.len(), 1);
    let m = &bundle.machines[0];
    assert_eq!(m.id, "voron_trident_250");
    assert_eq!(m.profile.bounds.bed_x_mm, Some(250.0));
    assert_eq!(m.profile.machine.firmware, Firmware::Marlin);
    assert!(bundle
        .warnings
        .iter()
        .any(|w| w.message.contains("box envelopes")));
    assert!(m.profile.gcode.start.contains("BED={bed_temp}"));
    assert!(m.profile.gcode.start.contains("EXTRUDER={nozzle_temp}"));
    assert_eq!(bundle.materials.len(), 1);
    assert_eq!(bundle.materials[0].id, "asa");

    // Also test .3mf Orca archive
    let orca_3mf = dir.join("test_orca.3mf");
    let proj_cfg = br#"{
  "name": "Bambu A1 Mini",
  "printable_area": ["0x0", "180x0", "180x180", "0x180"],
  "printable_height": "180",
  "nozzle_diameter": ["0.4"],
  "layer_height": "0.2",
  "wall_loops": "2",
  "nozzle_temperature": ["220"],
  "hot_plate_temp": ["65"],
  "filament_type": ["PLA"]
}"#;
    fs::write(
        &orca_3mf,
        build_stored_zip(&[("Metadata/project_settings.config", proj_cfg)]),
    )
    .unwrap();
    let b3mf = inspect_paths(&[orca_3mf], &ImportOptions::default()).unwrap();
    assert_eq!(b3mf.machines[0].profile.bounds.bed_x_mm, Some(180.0));
    assert_eq!(b3mf.materials[0].id, "pla");

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn cura_curaprofile_and_def_json_import_cleanly() {
    let dir = temp_dir("cura");
    let def_path = dir.join("ender3.def.json");
    fs::write(
        &def_path,
        r#"{
  "name": "Creality Ender-3",
  "settings": {
    "machine_width": { "default_value": 235 },
    "machine_depth": { "default_value": 235 },
    "machine_height": { "default_value": 250 },
    "machine_nozzle_size": { "default_value": 0.4 },
    "material_diameter": { "default_value": 1.75 },
    "machine_start_gcode": { "default_value": "G28\nM109 S{material_print_temperature_layer_0}" },
    "machine_end_gcode": { "default_value": "M104 S0\nG28 X0 Y0\nM84" }
  }
}"#,
    )
    .unwrap();

    let cura_zip = dir.join("quality.curaprofile");
    let quality_cfg = b"[general]\nversion = 4\nname = Fine PLA\n\n[metadata]\ntype = quality_changes\n\n[values]\nlayer_height = 0.16\nspeed_print = 65\nspeed_wall_0 = 40\nspeed_travel = 160\ninfill_sparse_density = 25\nmaterial_print_temperature = 212\nmaterial_bed_temperature = 60\n";
    fs::write(
        &cura_zip,
        build_stored_zip(&[("creality_ender3_fine.inst.cfg", quality_cfg)]),
    )
    .unwrap();

    let bundle = inspect_paths(&[def_path, cura_zip], &ImportOptions::default()).unwrap();
    assert!(bundle.detected_formats.contains(&SourceFormat::Cura));
    assert_eq!(bundle.machines.len(), 1);
    assert_eq!(bundle.machines[0].profile.bounds.bed_x_mm, Some(235.0));
    assert_eq!(bundle.machines[0].profile.bounds.max_z_mm, 250.0);
    assert!(bundle.machines[0]
        .profile
        .gcode
        .start
        .contains("{nozzle_temp}"));
    assert_eq!(bundle.materials[0].material.nozzle_temp_c, 212.0);

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn simplify3d_fff_and_gcode_meta_import_cleanly() {
    let dir = temp_dir("s3d_gcode");
    let fff_path = dir.join("printer.fff");
    fs::write(
        &fff_path,
        r#"<profile name="S3D Workshop">
  <filamentDiameter>1.75</filamentDiameter>
  <extruder name="Primary">
    <diameter>0.4</diameter>
    <extrusionWidth>0.44</extrusionWidth>
    <retractionDistance>0.8</retractionDistance>
    <retractionSpeed>2400</retractionSpeed>
  </extruder>
  <layerHeight>0.2</layerHeight>
  <topSolidLayers>4</topSolidLayers>
  <bottomSolidLayers>3</bottomSolidLayers>
  <perimeterOutlines>3</perimeterOutlines>
  <infillPercentage>20</infillPercentage>
  <defaultSpeed>3600</defaultSpeed>
  <rapidXYspeed>9000</rapidXYspeed>
  <rapidZspeed>600</rapidZspeed>
  <buildVolumeX>240</buildVolumeX>
  <buildVolumeY>240</buildVolumeY>
  <buildVolumeZ>260</buildVolumeZ>
  <startingGcode>G28&lt;br/&gt;M109 S[extruder0_temperature]</startingGcode>
  <endingGcode>M104 S0&#10;G28 X0</endingGcode>
  <autoConfigureMaterial name="PETG">
    <temperatureController name="Primary Extruder">
      <setpoint layer="1" temperature="242"/>
    </temperatureController>
    <temperatureController name="Heated Bed">
      <setpoint layer="1" temperature="80"/>
    </temperatureController>
    <fanSpeed>
      <setpoint layer="1" speed="0"/>
      <setpoint layer="2" speed="25"/>
    </fanSpeed>
  </autoConfigureMaterial>
</profile>"#,
    )
    .unwrap();

    let s3d = inspect_paths(&[fff_path], &ImportOptions::default()).unwrap();
    assert_eq!(s3d.machines.len(), 1);
    assert!((s3d.machines[0].profile.speeds.perimeter_mm_s - 60.0).abs() < 1e-6);
    assert!((s3d.machines[0].profile.motion.travel_speed_mm_s - 150.0).abs() < 1e-6);
    assert_eq!(s3d.materials[0].id, "petg");
    assert_eq!(s3d.materials[0].material.nozzle_temp_c, 242.0);
    assert_eq!(s3d.materials[0].material.bed_temp_c, 80.0);

    // G-code metadata fallback test
    let gcode_path = dir.join("benchy_pla.gcode");
    fs::write(
        &gcode_path,
        ";Layer height: 0.2\nM140 S60\nM104 S215\nG28\nG1 X10 Y10 E1.2 F1200\n",
    )
    .unwrap();
    let gmeta = inspect_paths(&[gcode_path], &ImportOptions::default()).unwrap();
    assert_eq!(gmeta.machines.len(), 1);
    assert_eq!(gmeta.materials[0].id, "pla");
    assert_eq!(gmeta.materials[0].material.nozzle_temp_c, 215.0);

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn klipper_save_config_standalone_and_safe_materials_merge_and_e2e_slice() {
    let dir = temp_dir("e2e");
    let cfg_dir = dir.join("configs");
    fs::create_dir_all(&cfg_dir).unwrap();

    // Pre-existing materials.toml with a user comment & custom PLA temp that must NOT be clobbered
    let existing_mat = r#"# User custom material library
[materials.pla]
name = "PLA"
nozzle_temp_c = 207.0
first_layer_nozzle_temp_c = 212.0
bed_temp_c = 60.0
first_layer_bed_temp_c = 60.0
max_volumetric_flow_mm3_s = 20.0
fan_min_pct = 35.0
fan_max_pct = 100.0
bridge_fan_pct = 100.0
disable_fan_first_layers = 3
full_fan_speed_layer = 5
retract_multiplier = 1.0
avoid_crossing_perimeters = false
preferred_infill = "rectilinear"
support_z_gap_mm = 0.2
auto_brim_mm = 0.0
first_layer_z_offset_mm = 0.0
"#;
    fs::write(cfg_dir.join("materials.toml"), existing_mat).unwrap();

    // Create a Klipper delta printer.cfg with SAVE_CONFIG + an Orca filament JSON
    let klipper_path = dir.join("printer.cfg");
    fs::write(
        &klipper_path,
        r#"[printer]
kinematics: delta
max_velocity: 320
max_z_velocity: 200
max_accel: 3500

[extruder]
nozzle_diameter: 0.4
filament_diameter: 1.75

[firmware_retraction]
retract_length: 1.1
retract_speed: 35

#*# <---------------------- SAVE_CONFIG ---------------------->
#*# [printer]
#*# delta_radius = 150.0
#*# [stepper_a]
#*# angle = 210.0
#*# arm_length = 315.0
#*# position_endstop = 335.0
#*# [stepper_b]
#*# angle = 330.0
#*# arm_length = 315.0
#*# position_endstop = 335.0
#*# [stepper_c]
#*# angle = 90.0
#*# arm_length = 315.0
#*# position_endstop = 335.0
"#,
    )
    .unwrap();

    let asa_json = dir.join("asa.json");
    fs::write(
        &asa_json,
        r#"{
  "type": "filament",
  "name": "Shop ASA",
  "filament_type": ["ASA"],
  "nozzle_temperature": ["255"],
  "nozzle_temperature_initial_layer": ["260"],
  "hot_plate_temp": ["100"],
  "hot_plate_temp_initial_layer": ["100"],
  "filament_max_volumetric_speed": ["16"],
  "fan_min_speed": ["0"],
  "fan_max_speed": ["20"]
}"#,
    )
    .unwrap();

    let write_opts = WriteOptions {
        config_dir: cfg_dir.clone(),
        overwrite_machines: false,
        overwrite_materials: false,
        include_machines: true,
        include_materials: true,
        dry_run: false,
    };

    let (bundle, summary) = import_paths(
        &[klipper_path, asa_json],
        &ImportOptions {
            machine_id_override: Some("kossel_delta".to_string()),
            ..Default::default()
        },
        &write_opts,
    )
    .unwrap();

    assert_eq!(bundle.machines.len(), 1);
    assert_eq!(summary.written_machines.len(), 1);
    assert_eq!(summary.added_materials, vec!["asa".to_string()]);

    let merged_mat = fs::read_to_string(cfg_dir.join("materials.toml")).unwrap();
    assert!(merged_mat.contains("# User custom material library"));
    assert!(merged_mat.contains("nozzle_temp_c = 207.0"));
    assert!(merged_mat.contains("[materials.asa]"));

    // End-to-end: slice a 20mm cube using the imported machine + material!
    let cube_stl = dir.join("cube20.stl");
    let out_gcode = dir.join("cube20.gcode");
    write_20mm_cube_stl(&cube_stl);

    let report = slicebear_core::slice_file(
        &cube_stl,
        &cfg_dir,
        "kossel_delta",
        "asa",
        Preset::Functional,
        &out_gcode,
    )
    .expect("imported profile should slice cleanly end-to-end");

    assert_eq!(report.layers, 100);
    assert!(out_gcode.exists());

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn reference_bundle_with_klipper_and_moonraker_inspects_cleanly() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let prusa = root.join("reference/PrusaSlicer_config_bundle_wake-v2.ini");
    let klipper = root.join("reference/printer_updated-v2.cfg");
    let moonraker = root.join("reference/moonraker_updated-v2.conf");
    if !(prusa.is_file() && klipper.is_file() && moonraker.is_file()) {
        return;
    }

    let bundle = inspect_paths(
        &[prusa],
        &ImportOptions {
            klipper_cfg: Some(klipper),
            moonraker_conf: Some(moonraker),
            ..Default::default()
        },
    )
    .expect("reference bundle should reconcile cleanly");

    assert!(bundle.machines.len() >= 2);
    assert!(!bundle.materials.is_empty());
}
