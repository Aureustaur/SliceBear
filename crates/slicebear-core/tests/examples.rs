//! The shipped example profiles are generic starting points for printers that are not the
//! reference fleet: they must load, build their envelope, and slice the bundled cube like
//! any other machine, or they are not usable as templates.

use std::path::PathBuf;

use slicebear_core::config::{load_machine, load_materials};
use slicebear_core::machine::Machine;
use slicebear_core::paths;
use slicebear_core::preset::Preset;
use slicebear_core::slice_file;

struct TempDir(PathBuf);

impl TempDir {
    fn join(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// An ASCII STL box, used for the near-ceiling part test.
fn write_ascii_box(path: &PathBuf, sx: f64, sy: f64, sz: f64) {
    let corners = [
        [0.0, 0.0, 0.0],
        [sx, 0.0, 0.0],
        [sx, sy, 0.0],
        [0.0, sy, 0.0],
        [0.0, 0.0, sz],
        [sx, 0.0, sz],
        [sx, sy, sz],
        [0.0, sy, sz],
    ];
    let quads = [
        [0usize, 3, 2, 1],
        [4, 5, 6, 7],
        [0, 1, 5, 4],
        [1, 2, 6, 5],
        [2, 3, 7, 6],
        [3, 0, 4, 7],
    ];
    let mut text = String::from("solid box\n");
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
    text.push_str("endsolid box\n");
    std::fs::write(path, text).unwrap();
}

fn work_dir(name: &str) -> TempDir {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("slicebear-examples-{name}-{nanos}"));
    std::fs::create_dir_all(&dir).unwrap();
    TempDir(dir)
}

#[test]
fn the_example_machines_validate_and_build_envelopes() {
    let materials = load_materials(&paths::examples_dir().join("materials.toml"))
        .expect("examples/materials.toml must validate");
    assert!(materials.materials.contains_key("pla"));

    for name in ["cartesian.toml", "corexy.toml", "delta.toml"] {
        let path = paths::examples_dir().join(name);
        let profile = load_machine(&path).unwrap_or_else(|error| panic!("{name}: {error}"));
        assert_ne!(profile.machine.id, "bearpole", "{name} is a template");
        assert_ne!(profile.machine.id, "3dls", "{name} is a template");
        assert!(!profile.machine.name.is_empty());
        Machine::new(profile).unwrap_or_else(|error| panic!("{name}: {error}"));
    }
}

#[test]
fn each_example_machine_slices_the_bundled_cube() {
    let dir = work_dir("slice");
    for machine in ["cartesian", "corexy", "delta"] {
        let output = dir.join(&format!("{machine}.gcode"));
        let report = slice_file(
            paths::test_model(),
            paths::examples_dir(),
            machine,
            "pla",
            Preset::Functional,
            &output,
        )
        .unwrap_or_else(|error| panic!("{machine}: {error}"));
        assert_eq!(report.layers, 500, "{machine}: layer count");
        assert_eq!(report.open_chains, 0, "{machine}: open contours");
        assert!(report.stats.extrude_moves > 0, "{machine}: extrusions");

        let gcode = std::fs::read_to_string(&output).unwrap();
        assert!(gcode.starts_with("; SliceBear"), "{machine}: header");
        for line in gcode
            .lines()
            .filter(|line| !line.trim_start().starts_with(';'))
        {
            assert!(
                !line.contains("NaN"),
                "{machine}: non-finite coordinate: {line}"
            );
        }
    }
}

#[test]
fn the_examples_slice_with_the_other_firmware() {
    // Neither guard is about firmware: the envelope math is geometric and the emitter only
    // records firmware in the header, so a Klipper Cartesian and a Marlin delta must work.
    let dir = work_dir("firmware");
    for (source, id, from, to) in [
        ("cartesian.toml", "corexy", "marlin", "klipper"),
        ("delta.toml", "marlindelta", "klipper", "marlin"),
    ] {
        let text = std::fs::read_to_string(paths::examples_dir().join(source)).unwrap();
        let text = text
            .replacen(
                &format!("id = \"{}\"", source.trim_end_matches(".toml")),
                &format!("id = \"{id}\""),
                1,
            )
            .replacen(
                &format!("firmware = \"{from}\""),
                &format!("firmware = \"{to}\""),
                1,
            );
        assert!(text.contains(&format!("firmware = \"{to}\"")), "{source}");
        std::fs::write(dir.join(&format!("{id}.toml")), text).unwrap();
    }
    std::fs::copy(
        paths::examples_dir().join("materials.toml"),
        dir.join("materials.toml"),
    )
    .unwrap();

    for (machine, firmware) in [("corexy", "klipper"), ("marlindelta", "marlin")] {
        let output = dir.join(&format!("{machine}.gcode"));
        let report = slice_file(
            paths::test_model(),
            dir.0.clone(),
            machine,
            "pla",
            Preset::Draft,
            &output,
        )
        .unwrap_or_else(|error| panic!("{machine}: {error}"));
        assert!(report.layers > 0, "{machine}: no layers");
        let gcode = std::fs::read_to_string(&output).unwrap();
        assert!(
            gcode.contains(&format!("/ {firmware})")),
            "{machine}: header does not record {firmware}"
        );
    }
}

#[test]
fn each_example_machine_finishes_a_part_near_its_ceiling() {
    // The end templates must not lift Z past the ceiling: a relative +10 mm lift fails a
    // part that ends within 10 mm of max_z, and only a near-ceiling part catches that.
    let dir = work_dir("tall");
    for (machine, height) in [("cartesian", 241.0), ("corexy", 241.0), ("delta", 290.0)] {
        let model = dir.join(&format!("{machine}-tall.stl"));
        write_ascii_box(&model, 10.0, 10.0, height);
        let output = dir.join(&format!("{machine}-tall.gcode"));
        let report = slice_file(
            &model,
            paths::examples_dir(),
            machine,
            "pla",
            Preset::Draft,
            &output,
        )
        .unwrap_or_else(|error| panic!("{machine} at {height} mm: {error}"));
        assert!(report.layers > 0, "{machine}: no layers");
        assert!(output.exists(), "{machine}: no G-code written");
    }
}
