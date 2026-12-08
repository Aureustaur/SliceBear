//! End-to-end tests: real STL input, real profiles, real G-code output.

use std::path::PathBuf;

use slicebear_core::config::load_machine;
use slicebear_core::machine::Machine;
use slicebear_core::paths;
use slicebear_core::preset::Preset;
use slicebear_core::{slice_file, SliceReport};

fn work_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "slicebear-test-{}-{name}",
        std::process::id()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// An ASCII STL cube, which also proves the ASCII import path.
fn write_ascii_cube(path: &PathBuf, size: f64) {
    let s = size;
    let corners = [
        [0.0, 0.0, 0.0],
        [s, 0.0, 0.0],
        [s, s, 0.0],
        [0.0, s, 0.0],
        [0.0, 0.0, s],
        [s, 0.0, s],
        [s, s, s],
        [0.0, s, s],
    ];
    let quads = [
        [0usize, 3, 2, 1],
        [4, 5, 6, 7],
        [0, 1, 5, 4],
        [1, 2, 6, 5],
        [2, 3, 7, 6],
        [3, 0, 4, 7],
    ];
    let mut text = String::from("solid cube\n");
    for quad in quads {
        for tri in [[quad[0], quad[1], quad[2]], [quad[0], quad[2], quad[3]]] {
            text.push_str("facet normal 0 0 0\n  outer loop\n");
            for index in tri {
                let v = corners[index];
                text.push_str(&format!("    vertex {} {} {}\n", v[0], v[1], v[2]));
            }
            text.push_str("  endloop\nendfacet\n");
        }
    }
    text.push_str("endsolid cube\n");
    std::fs::write(path, text).unwrap();
}

fn slice_cube(
    machine: &str,
    material: &str,
    preset: Preset,
    model: &PathBuf,
    name: &str,
) -> (SliceReport, String) {
    let dir = work_dir(name);
    let output = dir.join("out.gcode");
    let report = slice_file(
        model,
        paths::config_dir(),
        machine,
        material,
        preset,
        &output,
    )
    .unwrap_or_else(|error| panic!("{machine}/{material}: {error}"));
    let gcode = std::fs::read_to_string(&output).unwrap();
    (report, gcode)
}

fn assert_clean_gcode(gcode: &str) {
    assert!(gcode.starts_with("; SliceBear"));
    assert!(gcode.contains("M83"));
    assert!(!gcode.contains("NaN"));
    assert!(!gcode.contains("inf"));
    assert!(gcode.contains("; LAYER:0"));

    let mut extrusions = 0usize;
    for line in gcode.lines() {
        let Some(rest) = line.strip_prefix("G1 ") else {
            continue;
        };
        let mut has_x = false;
        let mut has_y = false;
        let mut feed = None;
        let mut extrusion = None;
        for token in rest.split_whitespace() {
            if let Some(value) = token.strip_prefix('X') {
                has_x = true;
                value.parse::<f64>().unwrap();
            } else if let Some(value) = token.strip_prefix('Y') {
                has_y = true;
                value.parse::<f64>().unwrap();
            } else if let Some(value) = token.strip_prefix('F') {
                feed = Some(value.parse::<f64>().unwrap());
            } else if let Some(value) = token.strip_prefix('E') {
                extrusion = Some(value.parse::<f64>().unwrap());
            }
        }
        if has_x && has_y {
            assert!(feed.is_some_and(|f| f > 0.0), "move without feedrate: {line}");
        }
        if has_x && has_y {
            if let Some(e) = extrusion {
                assert!(e > 0.0, "non-positive extrusion: {line}");
                extrusions += 1;
            }
        }
    }
    assert!(extrusions > 0, "the program contains no extrusion moves");
}

#[test]
fn slices_the_bundled_100mm_cube_on_bearpole() {
    let (report, gcode) = slice_cube(
        "bearpole",
        "pla",
        Preset::Functional,
        &paths::test_model(),
        "bearpole-100",
    );
    assert_eq!(report.layers, 499);
    assert_eq!(report.open_chains, 0);
    assert!(report.stats.extrude_moves > 10_000);
    assert!(report.stats.filament_mm > 1000.0);
    assert!(report.stats.volume_mm3 > 0.0);

    // First layer 0.25 mm then 0.2 mm layers, so the print top is 99.85 mm.
    assert!((report.stats.max_z_mm - 99.85).abs() < 1e-6);
    assert!(report.audit.max_z_feed_mm_s <= 200.0 + 1e-6);
    // The outer wall centreline is inset by half a bead: 49.775 * sqrt(2).
    assert!((report.stats.max_radius_mm - 70.392).abs() < 0.01);

    assert_clean_gcode(&gcode);
    // The start macro parks at Z2, so the first layer must be commanded explicitly.
    let marker = gcode.find("; LAYER:0").expect("first layer marker");
    let first_z = marker + gcode[marker..].find("G0 Z0.250").expect("first layer Z move");
    let first_extrude = marker + gcode[marker..].find("G1 X").expect("first extrusion");
    assert!(first_z < first_extrude, "the first extrusion must follow Z0.25");
    // only_retract_when_crossing_perimeters = 1 keeps infill travels dry: one
    // retraction per layer instead of one per infill line.
    assert!(report.stats.retractions < 3_000);
    assert!(gcode.contains("START_PRINT BED=65 EXTRUDER=225"));
    assert!(gcode.contains("AUTO_SHUTDOWN"));
    assert!(gcode.contains("; CPAP"));
    // Layer 1 drops the nozzle from the 225 C first layer to 210 C.
    assert!(gcode.contains("M104 S210"));
    // First three layers have the part fan disabled (Lion PLA Delta).
    let fan_lines: Vec<&str> = gcode
        .lines()
        .filter(|line| line.starts_with("M106 S") && !line.contains("S0 ;"))
        .collect();
    assert!(!fan_lines.is_empty());
    assert!(gcode.contains("; flow limit: 15.000 mm3/s"));
}

#[test]
fn slices_the_bundled_100mm_cube_on_3dls() {
    let (report, gcode) = slice_cube(
        "3dls",
        "pla",
        Preset::Functional,
        &paths::test_model(),
        "3dls-100",
    );
    assert_eq!(report.layers, 499);
    assert_eq!(report.open_chains, 0);
    assert!(report.stats.extrude_moves > 10_000);

    assert!((report.stats.max_z_mm - 99.8).abs() < 1e-6);
    // Leadscrew guard: no Z move may exceed 12 mm/s.
    assert!(report.audit.max_z_feed_mm_s <= 12.0 + 1e-6);
    // The bed centre is (117.5, 117.5), the cube spans 67.5..167.5 and the outer
    // wall centreline is inset by half a bead to 167.275.
    assert!((report.stats.max_x_mm - 167.275).abs() < 0.01);
    assert!((report.stats.max_y_mm - 167.275).abs() < 0.01);

    assert_clean_gcode(&gcode);
    // The start macro parks at Z5, so the first layer must be commanded explicitly.
    let marker = gcode.find("; LAYER:0").expect("first layer marker");
    let first_z = marker + gcode[marker..].find("G0 Z0.200").expect("first layer Z move");
    let first_extrude = marker + gcode[marker..].find("G1 X").expect("first extrusion");
    assert!(first_z < first_extrude, "the first extrusion must follow Z0.2");
    // only_retract_when_crossing_perimeters = 0 plus retract_before_travel = 0.5 mm
    // retracts on nearly every travel.
    assert!(report.stats.retractions > 10_000);
    assert!(gcode.contains("G1 Z5 F720"));
    assert!(gcode.contains("M140 S60"));
    assert!(gcode.contains("M104 S205"));
    assert!(!gcode.contains("AUTO_SHUTDOWN"));
    assert!(gcode.contains("; flow limit: 18.000 mm3/s"));
}

#[test]
fn twenty_mm_cube_slices_on_both_machines() {
    let dir = work_dir("20mm");
    let model = dir.join("cube20.stl");
    write_ascii_cube(&model, 20.0);

    for machine in ["bearpole", "3dls"] {
        let (report, gcode) = slice_cube(
            machine,
            "pla",
            Preset::Functional,
            &model,
            &format!("{machine}-20"),
        );
        assert_eq!(report.model.triangles, 12);
        assert!(
            (report.model.size_mm[0] - 20.0).abs() < 1e-6,
            "{machine}: model size"
        );
        assert_eq!(report.layers, 99, "{machine}: layer count");
        assert!(report.stats.extrude_moves > 0);
        assert!(report.stats.filament_mm > 0.0);
        assert_eq!(report.open_chains, 0);
        assert_clean_gcode(&gcode);
        assert!(report.audit.moves > 0);
        assert!(
            report.audit.extrusion_mm > 0.0,
            "{machine}: positive extrusion"
        );
    }
}

#[test]
fn output_is_deterministic() {
    let dir = work_dir("determinism");
    let first = dir.join("first.gcode");
    let second = dir.join("second.gcode");
    slice_file(
        paths::test_model(),
        paths::config_dir(),
        "bearpole",
        "pla",
        Preset::Functional,
        &first,
    )
    .unwrap();
    slice_file(
        paths::test_model(),
        paths::config_dir(),
        "bearpole",
        "pla",
        Preset::Functional,
        &second,
    )
    .unwrap();
    let a = std::fs::read(&first).unwrap();
    let b = std::fs::read(&second).unwrap();
    assert_eq!(a, b, "identical inputs must produce identical G-code");
}

#[test]
fn all_materials_slice_a_small_cube() {
    let dir = work_dir("materials");
    let model = dir.join("cube8.stl");
    write_ascii_cube(&model, 8.0);
    for machine in ["bearpole", "3dls"] {
        for material in ["pla", "pla_plus", "petg", "asa", "tpu"] {
            let (report, _) = slice_cube(
                machine,
                material,
                Preset::Draft,
                &model,
                &format!("{machine}-{material}-8"),
            );
            assert!(report.layers > 0, "{machine}/{material}");
            assert!(report.stats.filament_mm > 0.0, "{machine}/{material}");
        }
    }
}

#[test]
fn a_model_that_does_not_fit_is_rejected() {
    let dir = work_dir("too-big");
    let model = dir.join("huge.stl");
    write_ascii_cube(&model, 220.0);
    let output = dir.join("huge.gcode");
    let error = slice_file(
        &model,
        paths::config_dir(),
        "3dls",
        "pla",
        Preset::Draft,
        &output,
    )
    .unwrap_err();
    assert!(error.to_string().contains("does not fit"));
    assert!(!output.exists());
}

#[test]
fn delta_envelope_rejects_a_tall_wide_model() {
    // 200 mm footprint at 300 mm height leaves the cone: 100 mm radius against a
    // cone that is narrower than that above z = 308 mm.
    let dir = work_dir("cone");
    let model = dir.join("tall.stl");
    write_ascii_cube(&model, 200.0);
    let output = dir.join("tall.gcode");
    let error = slice_file(
        &model,
        paths::config_dir(),
        "bearpole",
        "pla",
        Preset::Functional,
        &output,
    )
    .unwrap_err();
    assert!(error.to_string().contains("does not fit"));
}

#[test]
fn machine_builder_rejects_a_mismatched_kinematics_pair() {
    let mut profile = load_machine(&paths::config_file("3dls.toml")).unwrap();
    profile.machine.kinematics = slicebear_core::config::Kinematics::Delta;
    assert!(Machine::new(profile).is_err());
}
