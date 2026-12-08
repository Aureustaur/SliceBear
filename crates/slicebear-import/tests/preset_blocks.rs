//! Preset blocks in generated machine files: the importer emits the ones it can reproduce
//! from intent-named print profiles, and refuses to overwrite a machine file that carries a
//! preset block it cannot, because the generated file would delete it.

use std::fs;
use std::path::{Path, PathBuf};

use slicebear_import::{inspect_paths, write_bundle, ImportOptions, WriteOptions};

fn temp_dir(name: &str) -> PathBuf {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("slicebear-preset-test-{name}-{nanos}"));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

/// A PrusaSlicer bundle shaped like the real reference bundle: a physical printer named
/// after its owner, a printer model, and print profiles named after the model with no
/// `compatible_printers` line. Two of them name the `FAST` and `STRONK` intents.
fn preset_bundle_fixture(dir: &Path) -> PathBuf {
    let ini_path = dir.join("bundle.ini");
    let mut circle_pts = Vec::new();
    for i in 0..72 {
        let ang = (i as f64) * std::f64::consts::TAU / 72.0;
        circle_pts.push(format!("{:.3}x{:.3}", 120.0 * ang.cos(), 120.0 * ang.sin()));
    }
    let ini = format!(
        r#"
[physical_printer:Bearpole]
preset_names = Delta Pro

[printer:Delta Pro]
bed_shape = {}
gcode_flavor = klipper
max_print_height = 300
nozzle_diameter = 0.4
filament_diameter = 1.75
max_layer_height = 0
min_layer_height = 0.07

[print:Delta Pro]
layer_height = 0.2
first_layer_height = 0.25
perimeters = 4
fill_density = 20%
fill_pattern = rectilinear
top_solid_layers = 4
bottom_solid_layers = 3
perimeter_speed = 120
external_perimeter_speed = 55%
infill_speed = 150
travel_speed = 280

[print:Delta Pro FAST]
layer_height = 0.2
perimeters = 3
fill_density = 2.5%
fill_pattern = honeycomb
perimeter_speed = 200
infill_speed = 250

[print:Delta Pro STRONK]
layer_height = 0.2
perimeters = 8
fill_density = 25%
fill_pattern = rectilinear
top_solid_layers = 15
bottom_solid_layers = 15
perimeter_speed = 65
"#,
        circle_pts.join(",")
    );
    fs::write(&ini_path, ini).unwrap();
    ini_path
}

/// Two printers of one make, each with print profiles named after its own model and no
/// `compatible_printers` line: matching by the family word alone would give both machines
/// one printer's profiles.
fn two_vendor_machines_fixture(dir: &Path, v400_fast: bool) -> PathBuf {
    let ini_path = dir.join("vendor.ini");
    let mut circle_pts = Vec::new();
    for i in 0..72 {
        let ang = (i as f64) * std::f64::consts::TAU / 72.0;
        circle_pts.push(format!("{:.3}x{:.3}", 120.0 * ang.cos(), 120.0 * ang.sin()));
    }
    let printers = [
        ("Bearpole", "FLSun Super Racer", 20.0, 3, 5.0),
        ("Shop", "FLSun V400", 25.0, 2, 8.0),
    ];
    let mut ini = String::new();
    for (owner, model, density, fast_perimeters, fast_density) in printers {
        ini.push_str(&format!(
            "\n[physical_printer:{owner}]\npreset_names = {model}\n\n\
             [printer:{model}]\nbed_shape = {}\ngcode_flavor = klipper\n\
             max_print_height = 300\nnozzle_diameter = 0.4\nfilament_diameter = 1.75\n\n\
             [print:{model}]\nlayer_height = 0.2\nperimeters = 4\nfill_density = {density}%\n\
             fill_pattern = rectilinear\ntop_solid_layers = 4\n",
            circle_pts.join(",")
        ));
        if model != "FLSun V400" || v400_fast {
            ini.push_str(&format!(
                "\n[print:{model} FAST]\nlayer_height = 0.2\nperimeters = {fast_perimeters}\n\
                 fill_density = {fast_density}%\nfill_pattern = rectilinear\n"
            ));
        }
    }
    fs::write(&ini_path, ini).unwrap();
    ini_path
}

fn write_options(config_dir: &Path) -> WriteOptions {
    WriteOptions {
        config_dir: config_dir.to_path_buf(),
        overwrite_machines: true,
        overwrite_materials: false,
        include_machines: true,
        include_materials: false,
        dry_run: false,
    }
}

#[test]
fn intent_named_print_profiles_become_preset_blocks() {
    let dir = temp_dir("emit");
    let ini = preset_bundle_fixture(&dir);
    let bundle = inspect_paths(&[ini], &ImportOptions::default()).unwrap();
    assert_eq!(bundle.machines.len(), 1);
    let machine = &bundle.machines[0];

    // FAST is the draft intent, STRONK the strong one; the plain profile is the base, and
    // none of the profiles carries a `compatible_printers` line, so the machine family is
    // what ties them together.
    assert!(bundle.machines[0].source_names[0].contains("Bearpole (Delta Pro)"));
    assert_eq!(machine.profile.print.presets.len(), 2);
    let draft = machine.profile.print.presets.get("draft").unwrap();
    assert_eq!(draft.perimeters, Some(3));
    assert_eq!(draft.infill_density_pct, Some(2.5));
    assert_eq!(draft.layer_height_mm, Some(0.2));
    let strong = machine.profile.print.presets.get("strong").unwrap();
    assert_eq!(strong.perimeters, Some(8));
    assert_eq!(strong.top_solid_layers, Some(15));
    // `max_layer_height = 0` means "no cap" in PrusaSlicer, so the 0.2 mm preset must not
    // be clamped down to the minimum. The nozzle default of 0.75 x 0.4 mm applies instead.
    assert_eq!(strong.layer_height_mm, Some(0.2));
    assert!(
        (machine.profile.machine.max_layer_height_mm - 0.3).abs() < 1e-9,
        "max layer height was {}",
        machine.profile.machine.max_layer_height_mm
    );

    let text = &machine.toml_text;
    assert!(text.contains("[print.presets.draft]"), "{text}");
    assert!(text.contains("[print.presets.strong]"), "{text}");
    assert!(text.contains("perimeters = 3"), "{text}");
    assert!(
        !text.contains("[print.presets.functional]"),
        "only profiles the bundle actually names become presets"
    );

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn machines_of_one_make_keep_their_own_profiles() {
    let dir = temp_dir("vendor");
    let ini = two_vendor_machines_fixture(&dir, true);
    let bundle = inspect_paths(&[ini], &ImportOptions::default()).unwrap();
    assert_eq!(bundle.machines.len(), 2);

    let find = |needle: &str| {
        bundle
            .machines
            .iter()
            .find(|m| m.id.contains(needle))
            .unwrap_or_else(|| panic!("no machine id containing {needle}"))
    };
    let racer = find("super_racer");
    let v400 = find("v400");

    // Each machine takes its own base profile and its own FAST profile as `draft`.
    assert_eq!(racer.profile.print.infill_density_pct, Some(20.0));
    assert_eq!(v400.profile.print.infill_density_pct, Some(25.0));
    assert_eq!(
        racer.profile.print.presets["draft"].perimeters,
        Some(3),
        "the Super Racer must not take the V400's FAST profile"
    );
    assert_eq!(v400.profile.print.presets["draft"].perimeters, Some(2));
    assert_eq!(
        racer.profile.print.presets["draft"].infill_density_pct,
        Some(5.0)
    );
    assert_eq!(
        v400.profile.print.presets["draft"].infill_density_pct,
        Some(8.0)
    );

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn another_printers_profile_is_not_filled_into_this_machine() {
    let dir = temp_dir("fill");
    let ini = two_vendor_machines_fixture(&dir, false);
    let bundle = inspect_paths(&[ini], &ImportOptions::default()).unwrap();
    assert_eq!(bundle.machines.len(), 2);
    let find = |needle: &str| {
        bundle
            .machines
            .iter()
            .find(|m| m.id.contains(needle))
            .unwrap_or_else(|| panic!("no machine id containing {needle}"))
    };

    // The Super Racer has a FAST profile, the V400 does not: the V400 must not inherit it.
    assert_eq!(
        find("super_racer").profile.print.presets["draft"].perimeters,
        Some(3)
    );
    assert!(
        !find("v400").profile.print.presets.contains_key("draft"),
        "the V400 inherited the Super Racer's FAST profile"
    );

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn a_filtered_import_still_respects_the_other_printers_profiles() {
    let dir = temp_dir("filter");
    let ini = two_vendor_machines_fixture(&dir, false);
    let options = ImportOptions {
        machine_filter: Some("FLSun V400".to_string()),
        ..ImportOptions::default()
    };
    let bundle = inspect_paths(&[ini], &options).unwrap();
    assert_eq!(bundle.machines.len(), 1);
    let v400 = &bundle.machines[0];
    assert!(v400.id.contains("v400"));

    // The Super Racer's FAST profile is not V400's, even when the V400 is imported alone.
    assert!(
        !v400.profile.print.presets.contains_key("draft"),
        "the filtered V400 inherited the Super Racer's FAST profile"
    );

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn overwrite_refuses_before_writing_any_machine() {
    let dir = temp_dir("atomic");
    let ini = two_vendor_machines_fixture(&dir, true);
    let bundle = inspect_paths(&[ini], &ImportOptions::default()).unwrap();
    let config_dir = dir.join("configs");
    let options = write_options(&config_dir);
    write_bundle(&bundle, &options).unwrap();

    let first = config_dir.join(format!("{}.toml", bundle.machines[0].id));
    let second = config_dir.join(format!("{}.toml", bundle.machines[1].id));
    let sentinel = format!("# hand edit\n{}", fs::read_to_string(&first).unwrap());
    fs::write(&first, &sentinel).unwrap();
    let seeded = format!(
        "{}\n[print.presets.fine]\nlayer_height_mm = 0.12\n",
        fs::read_to_string(&second).unwrap()
    );
    fs::write(&second, &seeded).unwrap();

    // The second machine is refused, so the first must not have been rewritten either.
    let error = write_bundle(&bundle, &options).unwrap_err().to_string();
    assert!(error.contains("print.presets.fine"), "{error}");
    assert_eq!(fs::read_to_string(&first).unwrap(), sentinel);
    assert_eq!(fs::read_to_string(&second).unwrap(), seeded);

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn overwrite_refuses_to_drop_a_preset_the_import_cannot_reproduce() {
    let dir = temp_dir("guard");
    let ini = preset_bundle_fixture(&dir);
    let bundle = inspect_paths(&[ini], &ImportOptions::default()).unwrap();
    let config_dir = dir.join("configs");
    let options = write_options(&config_dir);

    write_bundle(&bundle, &options).unwrap();
    let path = config_dir.join(format!("{}.toml", bundle.machines[0].id));
    let written = fs::read_to_string(&path).unwrap();
    assert!(written.contains("[print.presets.draft]"), "{written}");

    // A hand-tuned preset the importer has no source profile for: overwriting would delete
    // it, so the write is refused and the file is left exactly as it was.
    let seeded = format!("{written}\n[print.presets.fine]\nlayer_height_mm = 0.12\n");
    fs::write(&path, &seeded).unwrap();
    let error = write_bundle(&bundle, &options).unwrap_err().to_string();
    assert!(error.contains("print.presets.fine"), "{error}");
    assert!(
        !error.contains("print.presets.draft"),
        "the presets it does reproduce are not reported: {error}"
    );
    assert_eq!(fs::read_to_string(&path).unwrap(), seeded);

    // With only reproducible presets in the file, the same overwrite goes through.
    fs::write(&path, &written).unwrap();
    write_bundle(&bundle, &options).unwrap();
    assert_eq!(fs::read_to_string(&path).unwrap(), written);

    let _ = fs::remove_dir_all(&dir);
}
