//! End-to-end tests: real STL input, real profiles, real G-code output.

mod common;

use std::path::PathBuf;

use slicebear_core::config::{load_machine, InfillPattern};
use slicebear_core::machine::Machine;
use slicebear_core::mesh::Mesh;
use slicebear_core::paths;
use slicebear_core::placement::{merge_parts, pack_parts};
use slicebear_core::preset::Preset;
use slicebear_core::{
    slice, slice_file, slice_packed, slice_plate, slice_plate_painted, LayerMarker,
    LayerMarkerKind, ObjectOverride, Overrides, PaintKind, SliceReport, SliceRequest,
    ZRangeModifier,
};

/// A work directory that removes itself, so repeated runs leave no debris.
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

fn work_dir(name: &str) -> TempDir {
    let dir = std::env::temp_dir().join(format!("slicebear-test-{}-{name}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    TempDir(dir)
}

/// An ASCII STL box, which also proves the ASCII import path.
fn write_ascii_box(path: &PathBuf, sx: f64, sy: f64, sz: f64) {
    write_ascii_boxes(path, &[(sx, sy, sz, 0.0)]);
}

/// Several axis-aligned boxes in one ASCII STL. Each tuple is width, depth, height and
/// the Z offset of the box's bottom face. The boxes may overlap; the slicer unions the
/// resulting contours just as it unions a multi-part STL.
fn write_ascii_boxes(path: &PathBuf, boxes: &[(f64, f64, f64, f64)]) {
    let mut text = String::from("solid cube\n");
    for &(sx, sy, sz, z0) in boxes {
        let corners = [
            [0.0, 0.0, z0],
            [sx, 0.0, z0],
            [sx, sy, z0],
            [0.0, sy, z0],
            [0.0, 0.0, z0 + sz],
            [sx, 0.0, z0 + sz],
            [sx, sy, z0 + sz],
            [0.0, sy, z0 + sz],
        ];
        let quads = [
            [0usize, 3, 2, 1],
            [4, 5, 6, 7],
            [0, 1, 5, 4],
            [1, 2, 6, 5],
            [2, 3, 7, 6],
            [3, 0, 4, 7],
        ];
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
    }
    text.push_str("endsolid cube\n");
    std::fs::write(path, text).unwrap();
}

fn write_ascii_cube(path: &PathBuf, size: f64) {
    write_ascii_box(path, size, size, size);
}

/// A watertight mesh made from axis-aligned boxes at arbitrary positions. Each tuple is
/// the minimum X and Y, the width, depth and height, and the bottom Z. Used to build small
/// overhang patches that the automatic bridge check ignores.
fn offset_boxes_mesh(boxes: &[(f64, f64, f64, f64, f64, f64)]) -> Mesh {
    let mut triangles = Vec::new();
    for &(x0, y0, sx, sy, sz, z0) in boxes {
        let corners = [
            [x0, y0, z0],
            [x0 + sx, y0, z0],
            [x0 + sx, y0 + sy, z0],
            [x0, y0 + sy, z0],
            [x0, y0, z0 + sz],
            [x0 + sx, y0, z0 + sz],
            [x0 + sx, y0 + sy, z0 + sz],
            [x0, y0 + sy, z0 + sz],
        ];
        let quads = [
            [0usize, 3, 2, 1],
            [4, 5, 6, 7],
            [0, 1, 5, 4],
            [1, 2, 6, 5],
            [2, 3, 7, 6],
            [3, 0, 4, 7],
        ];
        for quad in quads {
            triangles.push([corners[quad[0]], corners[quad[1]], corners[quad[2]]]);
            triangles.push([corners[quad[0]], corners[quad[2]], corners[quad[3]]]);
        }
    }
    Mesh::new(triangles).expect("the test boxes form a valid mesh")
}

/// A high-resolution watertight cylinder, used to exercise G2/G3 arc fitting.
fn write_ascii_smooth_cylinder(path: &PathBuf, radius: f64, height: f64, segments: usize) {
    let mut text = String::from("solid cylinder\n");
    let ring: Vec<[f64; 3]> = (0..segments)
        .map(|index| {
            let angle = std::f64::consts::TAU * index as f64 / segments as f64;
            [radius * angle.cos(), radius * angle.sin(), 0.0]
        })
        .collect();
    let mut triangle = |a: [f64; 3], b: [f64; 3], c: [f64; 3]| {
        text.push_str("facet normal 0 0 0\n  outer loop\n");
        for point in [a, b, c] {
            text.push_str(&format!(
                "    vertex {} {} {}\n",
                point[0], point[1], point[2]
            ));
        }
        text.push_str("  endloop\nendfacet\n");
    };
    for index in 0..segments {
        let next = (index + 1) % segments;
        let a = ring[index];
        let b = ring[next];
        triangle(a, b, [b[0], b[1], height]);
        triangle(a, [b[0], b[1], height], [a[0], a[1], height]);
        triangle([0.0, 0.0, 0.0], b, a);
        triangle(
            [0.0, 0.0, height],
            [a[0], a[1], height],
            [b[0], b[1], height],
        );
    }
    text.push_str("endsolid cylinder\n");
    std::fs::write(path, text).unwrap();
}

/// A watertight square frame, used to exercise single-hole annular paths end to end.
fn write_ascii_ring(path: &PathBuf, outer: f64, wall: f64, height: f64) {
    let half = outer * 0.5;
    let inner = half - wall;
    let outer_ring = [[-half, -half], [half, -half], [half, half], [-half, half]];
    let inner_ring = [
        [-inner, -inner],
        [inner, -inner],
        [inner, inner],
        [-inner, inner],
    ];
    let mut triangles = Vec::new();
    let mut quad = |points: [[f64; 3]; 4]| {
        triangles.push([points[0], points[1], points[2]]);
        triangles.push([points[0], points[2], points[3]]);
    };
    for edge in 0..4 {
        let next = (edge + 1) % 4;
        quad([
            [outer_ring[edge][0], outer_ring[edge][1], 0.0],
            [outer_ring[next][0], outer_ring[next][1], 0.0],
            [outer_ring[next][0], outer_ring[next][1], height],
            [outer_ring[edge][0], outer_ring[edge][1], height],
        ]);
        quad([
            [inner_ring[edge][0], inner_ring[edge][1], 0.0],
            [inner_ring[edge][0], inner_ring[edge][1], height],
            [inner_ring[next][0], inner_ring[next][1], height],
            [inner_ring[next][0], inner_ring[next][1], 0.0],
        ]);
        quad([
            [outer_ring[edge][0], outer_ring[edge][1], 0.0],
            [inner_ring[edge][0], inner_ring[edge][1], 0.0],
            [inner_ring[next][0], inner_ring[next][1], 0.0],
            [outer_ring[next][0], outer_ring[next][1], 0.0],
        ]);
        quad([
            [outer_ring[edge][0], outer_ring[edge][1], height],
            [outer_ring[next][0], outer_ring[next][1], height],
            [inner_ring[next][0], inner_ring[next][1], height],
            [inner_ring[edge][0], inner_ring[edge][1], height],
        ]);
    }
    let mut text = String::from("solid ring\n");
    for triangle in triangles {
        text.push_str("facet normal 0 0 0\n  outer loop\n");
        for vertex in triangle {
            text.push_str(&format!(
                "    vertex {} {} {}\n",
                vertex[0], vertex[1], vertex[2]
            ));
        }
        text.push_str("  endloop\nendfacet\n");
    }
    text.push_str("endsolid ring\n");
    std::fs::write(path, text).unwrap();
}

/// An ASCII STL cylinder centred on the origin, for the round-part envelope tests.
fn write_ascii_cylinder(path: &PathBuf, radius: f64, height: f64) {
    const SEGMENTS: usize = 64;
    let ring = |z: f64| -> Vec<[f64; 3]> {
        (0..SEGMENTS)
            .map(|i| {
                let angle = std::f64::consts::TAU * i as f64 / SEGMENTS as f64;
                [radius * angle.cos(), radius * angle.sin(), z]
            })
            .collect()
    };
    let bottom = ring(0.0);
    let top = ring(height);
    let mut triangles: Vec<[[f64; 3]; 3]> = Vec::new();
    for i in 0..SEGMENTS {
        let j = (i + 1) % SEGMENTS;
        triangles.push([bottom[i], bottom[j], top[j]]);
        triangles.push([bottom[i], top[j], top[i]]);
        triangles.push([[0.0, 0.0, 0.0], bottom[j], bottom[i]]);
        triangles.push([[0.0, 0.0, height], top[i], top[j]]);
    }
    let mut text = String::from("solid cylinder\n");
    for tri in triangles {
        text.push_str("facet normal 0 0 0\n  outer loop\n");
        for v in tri {
            text.push_str(&format!("    vertex {} {} {}\n", v[0], v[1], v[2]));
        }
        text.push_str("  endloop\nendfacet\n");
    }
    text.push_str("endsolid cylinder\n");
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
    assert!(gcode.starts_with("; generated by SliceBear"));
    assert!(gcode.contains("M83"));
    for line in gcode
        .lines()
        .filter(|line| !line.trim_start().starts_with(';'))
    {
        assert!(!line.contains("NaN"), "non-finite coordinate: {line}");
        assert!(!line.contains("inf"), "non-finite coordinate: {line}");
    }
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
            assert!(
                feed.is_some_and(|f| f > 0.0),
                "move without feedrate: {line}"
            );
            if let Some(e) = extrusion {
                assert!(e > 0.0, "non-positive extrusion: {line}");
                extrusions += 1;
            }
        }
    }
    assert!(extrusions > 0, "the program contains no extrusion moves");
}

#[test]
fn gcode_has_client_thumbnails_before_the_first_command() {
    let dir = work_dir("thumbnails");
    let model = dir.join("cube20.stl");
    write_ascii_cube(&model, 20.0);
    let output = dir.join("thumbnails.gcode");
    slice_file(
        &model,
        paths::config_dir(),
        "3dls",
        "pla",
        Preset::Functional,
        &output,
    )
    .unwrap();
    let gcode = std::fs::read_to_string(&output).unwrap();
    let lines: Vec<&str> = gcode.lines().collect();
    assert_eq!(gcode.matches("; thumbnail begin ").count(), 3);
    assert!(gcode.contains("; thumbnail begin 32x32 "));
    assert!(gcode.contains("; thumbnail begin 48x48 "));
    assert!(gcode.contains("; thumbnail begin 300x300 "));
    let first_command = lines
        .iter()
        .position(|line| {
            let line = line.trim();
            !line.is_empty() && !line.starts_with(';')
        })
        .unwrap();
    let last_end = lines
        .iter()
        .rposition(|line| *line == "; thumbnail end")
        .unwrap();
    assert!(last_end < first_command, "thumbnails must be in the header");
}

#[test]
fn a_priced_material_reports_cost_in_the_header_and_stats() {
    let dir = work_dir("priced-material");
    let configs = common::copy_configs(&dir.0);
    common::patch_config(
        &configs,
        "materials.toml",
        "[materials.pla]",
        "[materials.pla]\ncost_per_kg = 25.0\ncurrency = \"EUR\"",
    );

    let model = dir.join("cube20.stl");
    write_ascii_cube(&model, 20.0);
    let output = dir.join("priced.gcode");
    let report = slice(&SliceRequest {
        model,
        config_dir: configs,
        machine_id: "bearpole".to_string(),
        material_id: "pla".to_string(),
        preset: Preset::Draft,
        output: output.clone(),
        overrides: Overrides::default(),
        dispatch: false,
    })
    .unwrap();
    let gcode = std::fs::read_to_string(&output).unwrap();

    assert!(report.stats.filament_g > 0.0);
    let expected = report.stats.filament_g / 1000.0 * 25.0;
    assert!((report.stats.cost - expected).abs() < 1e-9);
    assert_eq!(report.material_currency, "EUR");
    assert!(
        gcode.contains("cost about") && gcode.contains("EUR"),
        "the header states the cost"
    );
}

#[test]
fn slices_the_bundled_100mm_cube_on_bearpole() {
    let started = std::time::Instant::now();
    let (report, gcode) = slice_cube(
        "bearpole",
        "pla",
        Preset::Functional,
        &paths::test_model(),
        "bearpole-100",
    );
    let slice_elapsed = started.elapsed();
    eprintln!(
        "100 mm cube slice time with bridge sampling: {:.1} ms",
        slice_elapsed.as_secs_f64() * 1000.0
    );
    assert!(
        slice_elapsed < std::time::Duration::from_secs(60),
        "the 100 mm cube slice took {slice_elapsed:?}"
    );
    // 0.25 mm first layer, then 0.2 mm layers up to the 100 mm top face.
    assert_eq!(report.layers, 500);
    assert_eq!(report.open_chains, 0);
    assert!(report.stats.extrude_moves > 10_000);
    assert!(report.stats.filament_mm > 1000.0);
    assert!(report.stats.volume_mm3 > 0.0);
    assert!(report.stats.print_seconds > 0.0);
    assert!(report.stats.filament_g > 0.0);
    assert!(
        gcode.contains("estimate:"),
        "the header states the estimate"
    );

    assert!((report.stats.max_z_mm - 100.0).abs() < 1e-4);
    assert!(report.audit.max_z_feed_mm_s <= 200.0 + 1e-6);
    // Travels run at 280 mm/s against the 350 mm/s Klipper ceiling.
    assert!(report.audit.max_xy_feed_mm_s <= 350.0 + 1e-6);
    // Layer 0 prints a 3.0 mm priming skirt around the 100 mm cube:
    // corner arc radius = 50 * sqrt(2) + 3.0 + 0.5 * 0.50 = 73.961 mm.
    assert!(gcode.contains("; TYPE:skirt"));
    assert!((report.stats.max_radius_mm - 73.961).abs() < 0.15);

    assert_clean_gcode(&gcode);
    // The start macro parks at Z2, so the first layer must be commanded explicitly.
    let marker = gcode.find("; LAYER:0").expect("first layer marker");
    let first_z = marker
        + gcode[marker..]
            .find("G0 Z0.250")
            .expect("first layer Z move");
    let first_extrude = marker + gcode[marker..].find("G1 X").expect("first extrusion");
    assert!(
        first_z < first_extrude,
        "the first extrusion must follow Z0.25"
    );
    // only_retract_when_crossing_perimeters = 1 plus chained infill keeps travels and
    // retractions to a handful per layer (one per wall ring, one into the infill, plus
    // splits where an engraved side feature cuts the infill region) instead of one per line.
    assert!(report.stats.retractions < 3_000);
    assert!(report.stats.travel_moves < report.layers as u64 * 12);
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
    assert!(gcode.contains("; flow limit: 14.100 mm3/s"));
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
    assert_eq!(report.layers, 500);
    assert_eq!(report.open_chains, 0);
    assert!(report.stats.extrude_moves > 10_000);

    assert!((report.stats.max_z_mm - 100.0).abs() < 1e-4);
    // Leadscrew guard: no Z move may exceed 12 mm/s.
    assert!(report.audit.max_z_feed_mm_s <= 12.0 + 1e-6);
    assert!(report.audit.max_xy_feed_mm_s <= 300.0 + 1e-6);
    // The bed centre is (117.5, 117.5), the cube spans 67.5..167.5, and the 3.0 mm
    // Layer 0 skirt reaches 167.5 + 3.0 + 0.5 * 0.54 = 170.770 mm.
    assert!(gcode.contains("; TYPE:skirt"));
    assert!((report.stats.max_x_mm - 170.770).abs() < 0.05);
    assert!((report.stats.max_y_mm - 170.770).abs() < 0.05);

    assert_clean_gcode(&gcode);
    // The start macro parks at Z5, so the first layer must be commanded explicitly.
    let marker = gcode.find("; LAYER:0").expect("first layer marker");
    let first_z = marker
        + gcode[marker..]
            .find("G0 Z0.200")
            .expect("first layer Z move");
    let first_extrude = marker + gcode[marker..].find("G1 X").expect("first extrusion");
    assert!(
        first_z < first_extrude,
        "the first extrusion must follow Z0.2"
    );
    // only_retract_when_crossing_perimeters = 0 plus retract_before_travel = 0.5 mm
    // retracts on nearly every travel, but chained infill leaves only a handful of
    // travels per layer (one per perimeter ring and one into the infill).
    assert!(report.stats.travel_moves < report.layers as u64 * 12);
    assert!(report.stats.retractions < 6_000);
    assert!(gcode.contains("G1 Z5 F720"));
    assert!(gcode.contains("M140 S60"));
    assert!(gcode.contains("M104 S205"));
    assert!(!gcode.contains("AUTO_SHUTDOWN"));
    assert!(gcode.contains("; flow limit: 22.000 mm3/s"));
    // A sloped hop changes X, Y and Z in one move, so pure `G0 Z` lines are only the
    // layer changes.
    let z_moves = gcode
        .lines()
        .filter(|line| line.starts_with("G0 Z"))
        .count();
    assert_eq!(z_moves, report.layers, "unexpected vertical z-hop moves");
    assert!(
        report.stats.hop_moves > 0,
        "the sloped stage 6 hop must run"
    );
    // Every emitted Z word and reported layer height must land on a 0.04 mm step.
    for line in gcode.lines().filter(|line| line.starts_with("; Z:")) {
        let z = line[4..].trim().parse::<f64>().unwrap();
        let steps = z / 0.04;
        assert!(
            (steps - steps.round()).abs() < 1e-6,
            "reported layer Z {z} is not on a leadscrew step"
        );
    }
    for line in gcode.lines().filter(|line| {
        line.starts_with("G0 ") || line.starts_with("G1 ") || line.starts_with("G0 Z")
    }) {
        for token in line.split_whitespace() {
            if let Some(value) = token.strip_prefix('Z') {
                if let Ok(z) = value.parse::<f64>() {
                    let steps = z / 0.04;
                    assert!(
                        (steps - steps.round()).abs() < 1e-6,
                        "Z {z} is not on a leadscrew step in {line}"
                    );
                }
            }
        }
    }
}

#[test]
fn bear_pole_emits_audited_g2_g3_arcs_for_a_cylinder() {
    let dir = work_dir("arc-cylinder");
    let model = dir.join("cylinder.stl");
    write_ascii_smooth_cylinder(&model, 10.0, 10.0, 128);
    let output = dir.join("cylinder.gcode");
    let report = slice(&SliceRequest {
        model,
        config_dir: paths::config_dir(),
        machine_id: "bearpole".to_string(),
        material_id: "pla".to_string(),
        preset: Preset::Functional,
        output: output.clone(),
        overrides: Overrides::default(),
        dispatch: false,
    })
    .unwrap();
    assert!(
        report.stats.arc_moves > 0,
        "the profiled arc fitter did not run"
    );
    let gcode = std::fs::read_to_string(output).unwrap();
    assert!(
        gcode
            .lines()
            .any(|line| line.starts_with("G2 ") || line.starts_with("G3 ")),
        "no G2/G3 command was emitted"
    );
    for line in gcode
        .lines()
        .filter(|line| line.starts_with("G2 ") || line.starts_with("G3 "))
    {
        assert!(
            line.contains(" I") && line.contains(" J") && line.contains(" E"),
            "{line}"
        );
    }
    assert_clean_gcode(&gcode);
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
        assert_eq!(report.layers, 100, "{machine}: layer count");
        assert!(
            (report.stats.max_z_mm - 20.0).abs() < 1e-4,
            "{machine}: the last layer must reach the model top"
        );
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
fn a_packed_two_part_plate_slices_through_the_ui_pipeline() {
    let dir = work_dir("packed-plate");
    let model = dir.join("cube20.stl");
    write_ascii_cube(&model, 20.0);
    let mesh = Mesh::load(&model).unwrap();
    let machine = Machine::new(load_machine(&paths::config_file("3dls.toml")).unwrap()).unwrap();
    let parts = pack_parts(
        vec![
            ("left".to_string(), mesh.clone()),
            ("right".to_string(), mesh),
        ],
        &machine,
        2.0,
        true,
    )
    .unwrap();
    let merged = merge_parts(&parts).unwrap();
    assert_eq!(merged.triangles.len(), 24);
    let output = dir.join("plate.gcode");
    let request = SliceRequest {
        model,
        config_dir: paths::config_dir(),
        machine_id: "3dls".to_string(),
        material_id: "pla".to_string(),
        preset: Preset::Draft,
        output: output.clone(),
        overrides: Overrides::default(),
        dispatch: false,
    };
    let report = slice_packed(&request, merged, "two parts").unwrap();
    let gcode = std::fs::read_to_string(&output).unwrap();
    assert_eq!(report.model.name, "two parts");
    assert_eq!(report.model.triangles, 24);
    assert!(report.layers > 50);
    assert!(report.stats.max_x_mm <= 235.0);
    assert!(report.audit.max_xy_feed_mm_s <= 300.0 + 1e-6);
    assert_clean_gcode(&gcode);
}

#[test]
fn polymer_temperature_mismatch_surfaces_a_warning() {
    let dir = work_dir("polymer-warning");
    let model = dir.join("cube20.stl");
    write_ascii_cube(&model, 20.0);
    let request = SliceRequest {
        model,
        config_dir: paths::config_dir(),
        machine_id: "bearpole".to_string(),
        material_id: "asa".to_string(),
        preset: Preset::Draft,
        output: dir.join("asa.gcode"),
        overrides: Overrides {
            nozzle_temp_c: Some(210.0),
            bed_temp_c: Some(60.0),
            ..Overrides::default()
        },
        dispatch: false,
    };
    let report = slice(&request).unwrap();
    assert_eq!(report.warnings.len(), 2, "{:?}", report.warnings);
    assert!(
        report.warnings.iter().any(|warning| {
            warning.contains("ABS/ASA")
                && warning.contains("nozzle_temp_c")
                && warning.contains("210")
        }),
        "{:?}",
        report.warnings
    );
    assert!(
        report
            .warnings
            .iter()
            .any(|warning| warning.contains("bed_temp_c") && warning.contains("60")),
        "{:?}",
        report.warnings
    );
    let gcode = std::fs::read_to_string(&request.output).unwrap();
    assert_clean_gcode(&gcode);
}

#[test]
fn z_range_and_object_overrides_slice_a_two_part_plate() {
    let dir = work_dir("modifiers-plate");
    let model = dir.join("cube20.stl");
    write_ascii_cube(&model, 20.0);
    let mesh = Mesh::load(&model).unwrap();
    let machine = Machine::new(load_machine(&paths::config_file("3dls.toml")).unwrap()).unwrap();
    let parts = pack_parts(
        vec![
            ("left".to_string(), mesh.clone()),
            ("right".to_string(), mesh),
        ],
        &machine,
        2.0,
        true,
    )
    .unwrap();
    let output = dir.join("plate.gcode");
    let request = SliceRequest {
        model,
        config_dir: paths::config_dir(),
        machine_id: "3dls".to_string(),
        material_id: "pla".to_string(),
        preset: Preset::Draft,
        output: output.clone(),
        overrides: Overrides {
            z_range_modifiers: vec![ZRangeModifier {
                z_min_mm: 5.0,
                z_max_mm: 15.0,
                layer_height_mm: Some(0.3),
                perimeters: Some(4),
                infill_density: Some(0.5),
            }],
            object_overrides: vec![ObjectOverride {
                object: 1,
                perimeters: Some(1),
                infill_density: Some(0.1),
            }],
            ..Overrides::default()
        },
        dispatch: false,
    };
    let report = slice_plate(&request, &parts, "two parts").unwrap();
    let gcode = std::fs::read_to_string(&output).unwrap();
    assert!(report.layers > 20);
    assert!(
        report.layer_height_max_mm > 0.25,
        "the Z-band layer height must reach the report, got {:.3} mm",
        report.layer_height_max_mm
    );
    assert!(gcode.contains("M486 A\"part_1\""));
    assert!(gcode.contains("M486 A\"part_2\""));
    assert!(gcode.contains("M486 S1"));
    assert_clean_gcode(&gcode);

    let bad = SliceRequest {
        output: dir.join("bad.gcode"),
        overrides: Overrides {
            object_overrides: vec![ObjectOverride {
                object: 5,
                perimeters: Some(2),
                infill_density: None,
            }],
            ..Overrides::default()
        },
        ..request
    };
    let error = slice_plate(&bad, &parts, "bad").unwrap_err().to_string();
    assert!(error.contains("Object override"), "{error}");
    assert!(error.contains("part 6"), "{error}");
}

#[test]
fn sequential_printing_finishes_the_shorter_part_before_the_taller_one() {
    let dir = work_dir("sequential-plate");
    let short_model = dir.join("short.stl");
    let tall_model = dir.join("tall.stl");
    write_ascii_cube(&short_model, 10.0);
    // Taller than the 40 mm gantry clearance: allowed only because it prints last.
    write_ascii_cube(&tall_model, 50.0);
    let machine =
        Machine::new(load_machine(&paths::config_file("bearpole.toml")).unwrap()).unwrap();
    let parts = pack_parts(
        vec![
            ("short".to_string(), Mesh::load(&short_model).unwrap()),
            ("tall".to_string(), Mesh::load(&tall_model).unwrap()),
        ],
        &machine,
        2.0,
        true,
    )
    .unwrap();
    let output = dir.join("plate.gcode");
    let request = SliceRequest {
        model: short_model,
        config_dir: paths::config_dir(),
        machine_id: "bearpole".to_string(),
        material_id: "pla".to_string(),
        preset: Preset::Draft,
        output: output.clone(),
        overrides: Overrides {
            sequential: Some(true),
            ..Overrides::default()
        },
        dispatch: false,
    };
    let report = slice_plate(&request, &parts, "two parts").unwrap();
    let gcode = std::fs::read_to_string(&output).unwrap();
    assert_eq!(gcode.matches("; LAYER:0\n").count(), 1);
    assert!(gcode.matches("; LAYER:").count() > 100);
    let first_short = gcode.find("EXCLUDE_OBJECT_START NAME=part_1").unwrap();
    let end_short = gcode.find("EXCLUDE_OBJECT_END NAME=part_1").unwrap();
    let first_tall = gcode.find("EXCLUDE_OBJECT_START NAME=part_2").unwrap();
    assert!(first_short < end_short && end_short < first_tall);
    let lift = gcode.find("Z40.000").unwrap();
    assert!(first_short < lift && lift < first_tall);
    assert_eq!(gcode.matches("EXCLUDE_OBJECT_START NAME=").count(), 2);
    assert!(report.stats.max_z_mm >= 50.0);
    assert_clean_gcode(&gcode);
}

#[test]
fn sequential_printing_rejects_a_part_above_the_gantry_clearance() {
    let dir = work_dir("sequential-gantry");
    let model = dir.join("cube50.stl");
    write_ascii_cube(&model, 50.0);
    let mesh = Mesh::load(&model).unwrap();
    let machine = Machine::new(load_machine(&paths::config_file("3dls.toml")).unwrap()).unwrap();
    let parts = pack_parts(
        vec![
            ("left".to_string(), mesh.clone()),
            ("right".to_string(), mesh),
        ],
        &machine,
        2.0,
        true,
    )
    .unwrap();
    let request = SliceRequest {
        model,
        config_dir: paths::config_dir(),
        machine_id: "3dls".to_string(),
        material_id: "pla".to_string(),
        preset: Preset::Draft,
        output: dir.join("plate.gcode"),
        overrides: Overrides {
            sequential: Some(true),
            ..Overrides::default()
        },
        dispatch: false,
    };
    let error = slice_plate(&request, &parts, "two parts").unwrap_err();
    let message = error.to_string();
    assert!(message.contains("gantry clearance"), "{message}");
    assert!(message.contains("50.00 mm"), "{message}");
}

#[test]
fn a_painted_support_face_reaches_the_plate_pipeline() {
    let dir = work_dir("painted-support");
    // A 4 x 4 mm ledge at the corner of a short post. It is small enough to count as a
    // bridge, so only the painted face can ask for support.
    let mesh = offset_boxes_mesh(&[
        (0.0, 0.0, 14.0, 10.0, 8.0, 0.0),
        (18.5, 0.0, 14.0, 10.0, 8.0, 0.0),
        (13.5, 0.0, 5.5, 4.0, 2.0, 6.0),
    ]);
    let triangle = mesh
        .triangles
        .iter()
        .position(|tri| tri.iter().all(|point| (point[2] - 6.0).abs() < 1e-9))
        .expect("the bridge underside");
    let mut paint = vec![None; mesh.triangles.len()];
    paint[triangle] = Some(PaintKind::Support);

    let machine = Machine::new(load_machine(&paths::config_file("3dls.toml")).unwrap()).unwrap();
    // Keep the fixture orientation so the painted ledge face stays an underside.
    let parts = pack_parts(vec![("painted".to_string(), mesh)], &machine, 2.0, false).unwrap();
    let plain_output = dir.join("plain.gcode");
    let mut request = SliceRequest {
        model: dir.join("painted.stl"),
        config_dir: paths::config_dir(),
        machine_id: "3dls".to_string(),
        material_id: "pla".to_string(),
        preset: Preset::Draft,
        output: plain_output.clone(),
        overrides: Overrides {
            supports: Some(true),
            ..Overrides::default()
        },
        dispatch: false,
    };
    slice_plate(&request, &parts, "plain").expect("plain plate must slice");
    assert!(
        !std::fs::read_to_string(&plain_output)
            .unwrap()
            .contains("TYPE:support"),
        "the ledge should count as a bridge without paint"
    );

    let output = dir.join("painted.gcode");
    request.output = output.clone();
    slice_plate_painted(&request, &parts, std::slice::from_ref(&paint), "painted")
        .expect("painted plate must slice");
    let gcode = std::fs::read_to_string(&output).unwrap();
    assert!(
        gcode.contains("TYPE:support"),
        "the painted support face produced no support paths"
    );
}

#[test]
fn painted_seam_prefer_steers_gcode_seam_markers() {
    let dir = work_dir("painted-seam");
    let mesh = offset_boxes_mesh(&[(0.0, 0.0, 20.0, 20.0, 20.0, 0.0)]);
    let right_triangle = mesh
        .triangles
        .iter()
        .position(|tri| tri.iter().all(|point| (point[0] - 20.0).abs() < 1e-9))
        .expect("a triangle on the right face");
    let mut paint = vec![None; mesh.triangles.len()];
    paint[right_triangle] = Some(PaintKind::SeamPrefer);

    let machine = Machine::new(load_machine(&paths::config_file("3dls.toml")).unwrap()).unwrap();
    let parts = pack_parts(vec![("seam".to_string(), mesh)], &machine, 2.0, false).unwrap();
    let (_, bounds) = parts[0].mesh.bounds();
    let output = dir.join("painted-seam.gcode");
    let request = SliceRequest {
        model: dir.join("seam.stl"),
        config_dir: paths::config_dir(),
        machine_id: "3dls".to_string(),
        material_id: "pla".to_string(),
        preset: Preset::Draft,
        output,
        overrides: Overrides::default(),
        dispatch: false,
    };
    slice_plate_painted(&request, &parts, std::slice::from_ref(&paint), "painted")
        .expect("painted plate must slice");
    let gcode = std::fs::read_to_string(&request.output).unwrap();
    let seams: Vec<(f64, f64)> = gcode
        .lines()
        .filter_map(|line| line.trim().strip_prefix("; SEAM:"))
        .filter_map(|coords| {
            let mut words = coords.split_whitespace();
            let x = words.next()?.parse::<f64>().ok()?;
            let y = words.next()?.parse::<f64>().ok()?;
            Some((x, y))
        })
        .collect();
    assert!(!seams.is_empty(), "outer walls must emit seam markers");
    assert!(
        seams.iter().all(|(x, _)| *x > bounds[0] - 1.0),
        "every seam should sit on the painted right face near x={} : {seams:?}",
        bounds[0]
    );
}

#[test]
fn explicit_switches_beat_the_profile() {
    let dir = work_dir("switches-off");
    let configs = common::copy_configs(&dir.0);
    // The Bearpole profile with adaptive layers and the overhang boost on.
    common::upsert_config(
        &configs,
        "bearpole.toml",
        "print",
        "adaptive_layer_height",
        "true",
    );
    common::upsert_config(
        &configs,
        "bearpole.toml",
        "cooling",
        "overhang_boost_enabled",
        "true",
    );

    let model = dir.join("stepped.stl");
    write_ascii_boxes(&model, &[(20.0, 20.0, 4.0, 0.0), (30.0, 30.0, 4.0, 4.0)]);
    let slice_with = |adaptive: Option<bool>, cooling: Option<bool>, name: &str| {
        let output = dir.join(name);
        let report = slice(&SliceRequest {
            model: model.clone(),
            config_dir: configs.clone(),
            machine_id: "bearpole".to_string(),
            material_id: "pla".to_string(),
            preset: Preset::Functional,
            output: output.clone(),
            overrides: Overrides {
                adaptive,
                overhang_cooling: cooling,
                ..Overrides::default()
            },
            dispatch: false,
        })
        .unwrap();
        (report, std::fs::read_to_string(output).unwrap())
    };

    let (profile_report, profile_gcode) = slice_with(None, None, "profile.gcode");
    assert!(
        profile_report.adaptive,
        "the profile turns adaptive layers on"
    );
    assert!(profile_gcode.contains("adaptive layer height: on"));
    assert!(
        profile_gcode.contains("overhang boost"),
        "the profile turns the fan boost on"
    );

    let (off_report, off_gcode) = slice_with(Some(false), Some(false), "off.gcode");
    assert!(
        !off_report.adaptive,
        "an explicit no must turn adaptive layers off"
    );
    assert!(!off_gcode.contains("adaptive layer height: on"));
    assert!(
        !off_gcode.contains("overhang boost"),
        "an explicit no must turn the fan boost off"
    );
}

#[test]
fn an_explicit_no_supports_beats_the_profile() {
    let dir = work_dir("supports-off");
    let configs = common::copy_configs(&dir.0);
    // The Bearpole profile with tree supports on, the state the app's own profile
    // directory was in when the toggle could not turn them off.
    common::upsert_config(&configs, "bearpole.toml", "print", "tree_supports", "true");

    let model = dir.join("stepped.stl");
    write_ascii_boxes(&model, &[(20.0, 20.0, 4.0, 0.0), (30.0, 30.0, 4.0, 4.0)]);
    let slice_with = |supports: Option<bool>, name: &str| {
        let output = dir.join(name);
        slice(&SliceRequest {
            model: model.clone(),
            config_dir: configs.clone(),
            machine_id: "bearpole".to_string(),
            material_id: "pla".to_string(),
            preset: Preset::Functional,
            output: output.clone(),
            overrides: Overrides {
                supports,
                ..Overrides::default()
            },
            dispatch: false,
        })
        .unwrap();
        std::fs::read_to_string(output).unwrap()
    };
    let profile = slice_with(None, "profile.gcode");
    assert!(
        profile.contains("TYPE:support"),
        "the profile asks for tree supports"
    );
    assert!(profile.contains("; supports: on (tree"));
    assert!(profile.contains("; support body: "));
    let off = slice_with(Some(false), "off.gcode");
    assert!(
        !off.contains("TYPE:support"),
        "an explicit no must turn the profile supports off"
    );
    assert!(off.contains("; supports: off"));
}

#[test]
fn sequential_printing_rejects_supports() {
    let dir = work_dir("sequential-supports");
    let model = dir.join("cube20.stl");
    write_ascii_cube(&model, 20.0);
    let mesh = Mesh::load(&model).unwrap();
    let machine = Machine::new(load_machine(&paths::config_file("3dls.toml")).unwrap()).unwrap();
    let parts = pack_parts(
        vec![
            ("left".to_string(), mesh.clone()),
            ("right".to_string(), mesh),
        ],
        &machine,
        2.0,
        true,
    )
    .unwrap();
    let request = SliceRequest {
        model,
        config_dir: paths::config_dir(),
        machine_id: "3dls".to_string(),
        material_id: "pla".to_string(),
        preset: Preset::Draft,
        output: dir.join("plate.gcode"),
        overrides: Overrides {
            sequential: Some(true),
            supports: Some(true),
            ..Overrides::default()
        },
        dispatch: false,
    };
    let error = slice_plate(&request, &parts, "two parts").unwrap_err();
    assert!(error.to_string().contains("tree supports"), "{error}");
}

#[test]
fn a_two_part_plate_defines_klipper_objects_and_eddy_mesh_metadata() {
    let dir = work_dir("klipper-objects");
    let model = dir.join("cube20.stl");
    write_ascii_cube(&model, 20.0);
    let mesh = Mesh::load(&model).unwrap();
    let machine =
        Machine::new(load_machine(&paths::config_file("bearpole.toml")).unwrap()).unwrap();
    let parts = pack_parts(
        vec![
            ("left".to_string(), mesh.clone()),
            ("right".to_string(), mesh),
        ],
        &machine,
        2.0,
        true,
    )
    .unwrap();
    let output = dir.join("plate.gcode");
    let request = SliceRequest {
        model,
        config_dir: paths::config_dir(),
        machine_id: "bearpole".to_string(),
        material_id: "pla".to_string(),
        preset: Preset::Draft,
        output: output.clone(),
        overrides: Overrides::default(),
        dispatch: false,
    };
    let report = slice_plate(&request, &parts, "two parts").unwrap();
    let gcode = std::fs::read_to_string(&output).unwrap();
    assert_eq!(report.model.triangles, 24);
    assert!(gcode.contains("; objects: 2 (part_1, part_2)"));
    assert!(gcode.contains("EXCLUDE_OBJECT_DEFINE NAME=part_1 CENTER="));
    assert!(gcode.contains("EXCLUDE_OBJECT_DEFINE NAME=part_2 CENTER="));
    assert!(gcode.contains("POLYGON=[["));
    assert!(gcode.contains("EXCLUDE_OBJECT_START NAME=part_1"));
    assert!(gcode.contains("EXCLUDE_OBJECT_START NAME=part_2"));
    assert!(gcode.contains("EXCLUDE_OBJECT_END NAME=part_1"));
    assert!(gcode.contains("EXCLUDE_OBJECT_END NAME=part_2"));
    assert!(gcode.contains("; bed mesh area: x "));
    assert!(gcode.contains(
        "; bed mesh: BED_MESH_CALIBRATE ADAPTIVE=1 ADAPTIVE_MARGIN=5.0 (in G-code; the start macro must not mesh)"
    ));
    assert!(gcode.contains("BED_MESH_CALIBRATE ADAPTIVE=1 ADAPTIVE_MARGIN=5.0 ; bed mesh"));

    // The mesh runs after the start macro (which homes and heats) and before layer 0.
    let start_macro = gcode.find("START_PRINT").unwrap();
    let mesh = gcode
        .find("BED_MESH_CALIBRATE ADAPTIVE=1 ADAPTIVE_MARGIN=5.0 ; bed mesh")
        .unwrap();
    let first_layer = gcode.find("; LAYER:0").unwrap();
    assert!(start_macro < mesh && mesh < first_layer);

    // The definitions come before the first start, and the first start inside layer 0.
    let define = gcode.find("EXCLUDE_OBJECT_DEFINE NAME=part_1").unwrap();
    let start = gcode.find("EXCLUDE_OBJECT_START NAME=part_1").unwrap();
    let second_layer = gcode.find("; LAYER:1").unwrap();
    assert!(
        define < start && start < second_layer,
        "define {define}, start {start}, layer 1 {second_layer}"
    );

    // Object blocks never nest and none is left open at the end.
    let mut open: Option<&str> = None;
    for line in gcode.lines() {
        if let Some(name) = line.strip_prefix("EXCLUDE_OBJECT_START NAME=") {
            assert!(open.is_none(), "nested object block: {line}");
            open = Some(name);
        } else if let Some(name) = line.strip_prefix("EXCLUDE_OBJECT_END NAME=") {
            assert_eq!(open, Some(name), "unbalanced object block: {line}");
            open = None;
        }
    }
    assert!(open.is_none(), "an object block is left open");
    assert_clean_gcode(&gcode);
}

#[test]
fn a_single_part_plate_is_tagged_and_meshed_adaptively() {
    let dir = work_dir("single-part-mesh");
    let model = dir.join("cube20.stl");
    write_ascii_cube(&model, 20.0);
    let (_, gcode) = slice_cube("bearpole", "pla", Preset::Draft, &model, "single");
    assert!(gcode.contains("; speeds: perimeter "));
    assert!(gcode.contains("; fan: min "));
    assert!(gcode.contains("; retraction: G1 E-"));
    assert!(gcode.contains("; supports: off"));
    assert!(gcode.contains("; objects: 1 (part_1)"));
    assert!(gcode.contains("EXCLUDE_OBJECT_DEFINE NAME=part_1 CENTER="));
    assert!(gcode.contains("EXCLUDE_OBJECT_START NAME=part_1"));
    assert!(gcode.contains("EXCLUDE_OBJECT_END NAME=part_1"));
    assert!(gcode.contains("BED_MESH_CALIBRATE ADAPTIVE=1 ADAPTIVE_MARGIN=5.0 ; bed mesh"));
    assert_clean_gcode(&gcode);
}

#[test]
fn a_merged_plate_without_objects_meshes_the_whole_bed() {
    let dir = work_dir("merged-mesh");
    let model = dir.join("cube20.stl");
    write_ascii_cube(&model, 20.0);
    let mesh = Mesh::load(&model).unwrap();
    let output = dir.join("merged.gcode");
    let request = SliceRequest {
        model,
        config_dir: paths::config_dir(),
        machine_id: "bearpole".to_string(),
        material_id: "pla".to_string(),
        preset: Preset::Draft,
        output: output.clone(),
        overrides: Overrides::default(),
        dispatch: false,
    };
    slice_packed(&request, mesh, "merged").unwrap();
    let gcode = std::fs::read_to_string(&output).unwrap();
    assert!(gcode.contains("; bed mesh: BED_MESH_CALIBRATE (in G-code"));
    assert!(gcode.contains("BED_MESH_CALIBRATE ; bed mesh"));
    assert!(
        !gcode.contains("ADAPTIVE=1"),
        "a merged plate has no objects, so Klipper meshes the full bed"
    );
    assert!(!gcode.contains("EXCLUDE_OBJECT"));
    assert_clean_gcode(&gcode);
}

#[test]
fn a_two_part_plate_tags_marlin_objects_and_sets_linear_advance() {
    let dir = work_dir("marlin-objects");
    let model = dir.join("cube20.stl");
    write_ascii_cube(&model, 20.0);
    let mesh = Mesh::load(&model).unwrap();
    let machine = Machine::new(load_machine(&paths::config_file("3dls.toml")).unwrap()).unwrap();
    let parts = pack_parts(
        vec![
            ("left".to_string(), mesh.clone()),
            ("right".to_string(), mesh),
        ],
        &machine,
        2.0,
        true,
    )
    .unwrap();
    let output = dir.join("plate.gcode");
    let request = SliceRequest {
        model,
        config_dir: paths::config_dir(),
        machine_id: "3dls".to_string(),
        material_id: "pla".to_string(),
        preset: Preset::Draft,
        output: output.clone(),
        overrides: Overrides::default(),
        dispatch: false,
    };
    slice_plate(&request, &parts, "two parts").unwrap();
    let gcode = std::fs::read_to_string(&output).unwrap();
    assert!(
        !gcode.contains("M900") && !gcode.contains("; linear advance:"),
        "no linear advance value is set, so the firmware value must stay"
    );
    assert!(gcode.contains("M486 A\"part_1\""));
    assert!(gcode.contains("M486 A\"part_2\""));
    assert!(gcode.contains("M486 S0"));
    assert!(gcode.contains("M486 S1"));
    assert!(gcode.contains("M486 S-1 ; no object is printing"));
    assert!(
        !gcode.contains("EXCLUDE_OBJECT"),
        "Marlin must not get Klipper commands"
    );

    // The object list comes after the start macro and before the first layer.
    let start = gcode.find("M117 Building...").unwrap();
    let list = gcode.find("M486 A\"part_1\"").unwrap();
    let layer = gcode.find("; LAYER:0").unwrap();
    assert!(start < list && list < layer);

    // Part 1 prints before part 2, both inside the first layer.
    let s0 = gcode.find("M486 S0").unwrap();
    let s1 = gcode.find("M486 S1").unwrap();
    assert!(s0 < s1 && s1 < gcode.find("; LAYER:1").unwrap());

    // The object selection is cleared before the end macro.
    let clear = gcode.find("M486 S-1").unwrap();
    let end = gcode.rfind("M84").unwrap();
    assert!(clear < end);
    assert_clean_gcode(&gcode);
}

#[test]
fn linear_advance_is_emitted_only_when_the_material_sets_it() {
    let dir = work_dir("linear-advance");
    let configs = common::copy_configs(&dir.0);
    // The shipped library leaves the key unset; this copy sets it as a calibration would.
    common::patch_config(
        &configs,
        "materials.toml",
        "[materials.pla.overrides.3dls]\n",
        "[materials.pla.overrides.3dls]\nlinear_advance_k = 0.05\n",
    );

    let model = dir.join("cube20.stl");
    write_ascii_cube(&model, 20.0);
    let output = dir.join("k.gcode");
    let request = SliceRequest {
        model,
        config_dir: configs,
        machine_id: "3dls".to_string(),
        material_id: "pla".to_string(),
        preset: Preset::Draft,
        output: output.clone(),
        overrides: Overrides::default(),
        dispatch: false,
    };
    slice(&request).unwrap();
    let gcode = std::fs::read_to_string(&output).unwrap();
    assert!(gcode.contains("; linear advance: K 0.050"));
    assert!(gcode.contains("M900 K0.050 ; linear advance"));
}

#[test]
fn cross_hatch_infill_is_sliced_and_recorded() {
    let dir = work_dir("cross-hatch");
    let model = dir.join("cube20.stl");
    write_ascii_cube(&model, 20.0);
    let output = dir.join("hatch.gcode");
    let request = SliceRequest {
        model,
        config_dir: paths::config_dir(),
        machine_id: "bearpole".to_string(),
        material_id: "pla".to_string(),
        preset: Preset::Functional,
        output: output.clone(),
        overrides: Overrides {
            infill_pattern: Some(InfillPattern::CrossHatch),
            ..Overrides::default()
        },
        dispatch: false,
    };
    let report = slice(&request).unwrap();
    let gcode = std::fs::read_to_string(&output).unwrap();
    assert!(
        gcode.contains("20% cross-hatch"),
        "the header names the pattern"
    );
    assert!(report.stats.extrude_moves > 0);
    assert_clean_gcode(&gcode);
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
fn a_tall_model_survives_the_3dls_end_macro() {
    // The reference end macro lifts Z+20 relatively; from a 195 mm part that would
    // land at 214.8 mm, past the 210 mm ceiling. The emitted lift is absolute and
    // clamped, so the program stays valid.
    let dir = work_dir("tall-3dls");
    let model = dir.join("tower.stl");
    write_ascii_box(&model, 20.0, 20.0, 195.0);
    let output = dir.join("tower.gcode");
    let report = slice_file(
        &model,
        paths::config_dir(),
        "3dls",
        "pla",
        Preset::Draft,
        &output,
    )
    .unwrap_or_else(|error| panic!("195 mm tower: {error}"));
    assert!(report.layers > 500);
    let gcode = std::fs::read_to_string(&output).unwrap();
    assert!(
        gcode.contains("G1 Z210.000 F720"),
        "the end lift must clamp to the ceiling"
    );
}

#[test]
fn command_line_overrides_reach_the_plan() {
    let dir = work_dir("overrides");
    let model = dir.join("cube20.stl");
    write_ascii_cube(&model, 20.0);
    let output = dir.join("overrides.gcode");
    let report = slicebear_core::slice(&slicebear_core::SliceRequest {
        model,
        config_dir: paths::config_dir(),
        machine_id: "bearpole".to_string(),
        material_id: "pla".to_string(),
        preset: Preset::Functional,
        output: output.clone(),
        overrides: slicebear_core::Overrides {
            brim_width_mm: None,
            skirt_loops: None,
            layer_height_mm: Some(0.3),
            perimeters: Some(1),
            infill_density: Some(0.5),
            infill_pattern: Some(slicebear_core::InfillPattern::Grid),
            adaptive: Some(false),
            overhang_cooling: Some(false),
            supports: Some(false),
            ironing: None,
            sequential: None,
            wall_ordering: None,
            perimeter_engine: None,
            reverse_on_odd_overhangs: None,
            scarf_seams: None,
            scarf_length_mm: None,
            scarf_steps: None,
            seam_position: None,
            ..slicebear_core::Overrides::default()
        },
        dispatch: false,
    })
    .unwrap();
    let gcode = std::fs::read_to_string(&output).unwrap();
    assert!(
        report.layers < 80,
        "0.3 mm layers must replace the 0.2 mm preset"
    );
    assert!(gcode.contains("1 perimeters"));
    assert!(gcode.contains("50% grid"));
}

#[test]
fn scarf_override_emits_audited_z_ramp_segments() {
    let dir = work_dir("scarf");
    let model = dir.join("cube.stl");
    write_ascii_cube(&model, 20.0);
    let output = dir.join("scarf.gcode");
    slice(&SliceRequest {
        model,
        config_dir: paths::config_dir(),
        machine_id: "bearpole".to_string(),
        material_id: "pla".to_string(),
        preset: Preset::Functional,
        output: output.clone(),
        overrides: Overrides {
            scarf_seams: Some(true),
            scarf_length_mm: Some(12.0),
            scarf_steps: Some(14),
            seam_position: Some("rear".to_string()),
            ..Overrides::default()
        },
        dispatch: false,
    })
    .unwrap();
    let gcode = std::fs::read_to_string(output).unwrap();
    assert!(gcode.lines().any(|line| {
        line.starts_with("G1 X")
            && line.contains(" Y")
            && line.contains(" Z")
            && line.contains(" E")
    }));
}

#[test]
fn arachne_emits_toolpaths_for_a_sub_nozzle_thin_wall() {
    let dir = work_dir("arachne-thin-wall");
    let config_dir = dir.join("configs");
    std::fs::create_dir_all(&config_dir).unwrap();
    let source_configs = paths::config_dir();
    let mut profile = std::fs::read_to_string(source_configs.join("bearpole.toml")).unwrap();
    // A checkout with CRLF must still match the injected key.
    profile = profile.replace("\r\n", "\n");
    profile = slicebear_core::config::upsert_toml_key(
        &profile,
        "print",
        "perimeter_engine",
        "\"arachne\"",
    );
    std::fs::write(config_dir.join("bearpole.toml"), profile).unwrap();
    std::fs::copy(
        source_configs.join("materials.toml"),
        config_dir.join("materials.toml"),
    )
    .unwrap();
    let model = dir.join("thin-wall.stl");
    write_ascii_box(&model, 10.0, 0.35, 1.0);
    let output = dir.join("thin-wall.gcode");
    slice(&SliceRequest {
        model,
        config_dir,
        machine_id: "bearpole".to_string(),
        material_id: "pla".to_string(),
        preset: Preset::Functional,
        output: output.clone(),
        overrides: Overrides::default(),
        dispatch: false,
    })
    .unwrap();
    let gcode = std::fs::read_to_string(output).unwrap();
    let extrusion_moves = gcode
        .lines()
        .filter(|line| line.starts_with("G1 X") && line.contains(" E"))
        .count();
    assert!(
        extrusion_moves > 50,
        "thin-wall path was not emitted: {extrusion_moves}"
    );
    let mut last_xy: Option<(f64, f64)> = None;
    for line in gcode.lines().filter(|line| line.starts_with("G1 ")) {
        let axis = |letter: char| {
            line.split_whitespace()
                .find_map(|word| word.strip_prefix(letter))
                .and_then(|value| value.parse::<f64>().ok())
        };
        if let (Some(x), Some(y)) = (axis('X'), axis('Y')) {
            if line.contains(" E") {
                let e = axis('E').unwrap_or(0.0);
                assert!(e > 0.0, "non-positive extrusion in {line}");
                if let Some((previous_x, previous_y)) = last_xy {
                    assert!(
                        (x - previous_x).hypot(y - previous_y) > 1e-6,
                        "zero-length extrusion in {line}"
                    );
                }
            }
            last_xy = Some((x, y));
        }
    }
}

#[test]
fn arachne_emits_multiple_width_adjusted_beads_for_a_wider_thin_wall() {
    let dir = work_dir("arachne-double-wall");
    let config_dir = dir.join("configs");
    std::fs::create_dir_all(&config_dir).unwrap();
    let source_configs = paths::config_dir();
    let mut profile = std::fs::read_to_string(source_configs.join("bearpole.toml")).unwrap();
    // A checkout with CRLF must still match the injected key.
    profile = profile.replace("\r\n", "\n");
    profile = slicebear_core::config::upsert_toml_key(
        &profile,
        "print",
        "perimeter_engine",
        "\"arachne\"",
    );
    std::fs::write(config_dir.join("bearpole.toml"), profile).unwrap();
    std::fs::copy(
        source_configs.join("materials.toml"),
        config_dir.join("materials.toml"),
    )
    .unwrap();
    let model = dir.join("double-wall.stl");
    write_ascii_box(&model, 10.0, 0.7, 1.0);
    let output = dir.join("double-wall.gcode");
    slice(&SliceRequest {
        model,
        config_dir,
        machine_id: "bearpole".to_string(),
        material_id: "pla".to_string(),
        preset: Preset::Functional,
        output: output.clone(),
        overrides: Overrides::default(),
        dispatch: false,
    })
    .unwrap();
    let gcode = std::fs::read_to_string(output).unwrap();
    let extrusion_moves = gcode
        .lines()
        .filter(|line| line.starts_with("G1 X") && line.contains(" E"))
        .count();
    assert!(
        extrusion_moves > 300,
        "two variable-width paths were not emitted: {extrusion_moves}"
    );
}

#[test]
fn arachne_emits_a_scarfed_variable_width_loop_around_a_hole() {
    let dir = work_dir("arachne-annulus");
    let config_dir = dir.join("configs");
    std::fs::create_dir_all(&config_dir).unwrap();
    let source_configs = paths::config_dir();
    for name in ["bearpole.toml", "materials.toml"] {
        std::fs::copy(source_configs.join(name), config_dir.join(name)).unwrap();
    }
    let model = dir.join("ring.stl");
    write_ascii_ring(&model, 10.0, 0.4, 1.0);
    let output = dir.join("ring.gcode");
    slice(&SliceRequest {
        model,
        config_dir,
        machine_id: "bearpole".to_string(),
        material_id: "pla".to_string(),
        preset: Preset::Functional,
        output: output.clone(),
        overrides: Overrides {
            perimeter_engine: Some("arachne".to_string()),
            scarf_seams: Some(true),
            ..Overrides::default()
        },
        dispatch: false,
    })
    .unwrap();
    let gcode = std::fs::read_to_string(output).unwrap();
    let extrusion_moves: Vec<_> = gcode
        .lines()
        .filter(|line| line.starts_with("G1 X") && line.contains(" E"))
        .collect();
    assert!(extrusion_moves.len() > 100);
    assert!(extrusion_moves.iter().all(|line| {
        line.split_whitespace()
            .find_map(|word| word.strip_prefix('E'))
            .and_then(|value| value.parse::<f64>().ok())
            .is_some_and(|e| e > 0.0)
    }));
    assert!(extrusion_moves
        .iter()
        .any(|line| line.contains(" Z") && line.contains(" E")));
}

#[test]
fn layer_markers_land_at_requested_layer_boundaries_and_reject_out_of_range() {
    let dir = work_dir("layer-markers");
    let model = dir.join("box.stl");
    write_ascii_box(&model, 20.0, 20.0, 2.0);
    let output = dir.join("markers.gcode");
    let report = slice(&SliceRequest {
        model: model.clone(),
        config_dir: paths::config_dir(),
        machine_id: "bearpole".to_string(),
        material_id: "pla".to_string(),
        preset: Preset::Draft,
        output: output.clone(),
        overrides: Overrides {
            layer_height_mm: Some(0.3),
            layer_markers: vec![
                LayerMarker {
                    layer: 2,
                    kind: LayerMarkerKind::FilamentChange,
                },
                LayerMarker {
                    layer: 1,
                    kind: LayerMarkerKind::Pause,
                },
            ],
            ..Overrides::default()
        },
        dispatch: false,
    })
    .unwrap();
    assert!(report.layers > 2);
    let gcode = std::fs::read_to_string(&output).unwrap();
    assert!(gcode.contains("; layer markers: pause at layer 1, color change at layer 2"));
    let l1 = gcode.find("; LAYER:1\n").expect("layer 1 marker");
    let l2 = gcode.find("; LAYER:2\n").expect("layer 2 marker");
    let layer1 = &gcode[l1..l2];
    let layer2 = &gcode[l2..];
    assert!(layer1.contains("; PARK: layer 1 at z "));
    assert!(layer1.contains("PAUSE ; pause at layer 1"));
    assert!(layer1.contains("; RESUME: layer 1"));
    assert!(!layer1.contains("change filament at layer 2"));
    assert!(layer2.contains("; PARK: layer 2 at z "));
    assert!(layer2.contains("PAUSE ; change filament at layer 2"));
    assert!(layer2.contains("; RESUME: layer 2"));

    let bad_output = dir.join("bad.gcode");
    let error = slice(&SliceRequest {
        model,
        config_dir: paths::config_dir(),
        machine_id: "bearpole".to_string(),
        material_id: "pla".to_string(),
        preset: Preset::Draft,
        output: bad_output.clone(),
        overrides: Overrides {
            layer_height_mm: Some(0.3),
            layer_markers: vec![LayerMarker {
                layer: 999,
                kind: LayerMarkerKind::Pause,
            }],
            ..Overrides::default()
        },
        dispatch: false,
    })
    .expect_err("a marker past the last layer must fail")
    .to_string();
    assert!(error.contains("out of range"), "{error}");
    assert!(error.contains("999"), "{error}");
    assert!(!bad_output.exists());
}

#[test]
fn adaptive_layer_height_refines_a_tall_part_and_reaches_its_top() {
    let dir = work_dir("adaptive");
    let model = dir.join("tower20.stl");
    write_ascii_box(&model, 20.0, 20.0, 40.0);
    let output = dir.join("adaptive.gcode");
    let report = slice(&SliceRequest {
        model,
        config_dir: paths::config_dir(),
        machine_id: "bearpole".to_string(),
        material_id: "pla".to_string(),
        preset: Preset::Draft,
        output: output.clone(),
        overrides: Overrides {
            adaptive: Some(true),
            ..Overrides::default()
        },
        dispatch: false,
    })
    .unwrap();
    assert!(report.adaptive);
    assert!(report.layers > 10);
    assert!(
        report.layers < 200,
        "adaptive 0.08..0.32 mm layers must beat 200 fixed 0.2 mm layers (got {})",
        report.layers
    );
    assert!(
        report.layer_height_min_mm >= 0.08 - 1e-9 && report.layer_height_min_mm <= 0.1,
        "adaptive layers must stay at or above the 0.08 mm machine minimum (got {})",
        report.layer_height_min_mm
    );
    assert!(
        report.layer_height_max_mm >= 0.28 && report.layer_height_max_mm <= 0.32 + 1e-9,
        "adaptive must reach a coarse shell without exceeding 0.32 mm (got {})",
        report.layer_height_max_mm
    );
    assert!((report.stats.max_z_mm - 40.0).abs() < 1e-4);
    let gcode = std::fs::read_to_string(&output).unwrap();
    assert!(gcode.contains("; adaptive layer height: on"));
    assert!(gcode.contains("; layers: "));
}

#[test]
fn auto_infill_picks_a_pattern_for_the_preset() {
    let dir = work_dir("auto-infill");
    let model = dir.join("cube20.stl");
    write_ascii_cube(&model, 20.0);
    let output = dir.join("auto.gcode");
    let report = slice(&SliceRequest {
        model,
        config_dir: paths::config_dir(),
        machine_id: "bearpole".to_string(),
        material_id: "pla".to_string(),
        preset: Preset::Draft,
        output: output.clone(),
        overrides: Overrides {
            infill_pattern: Some(slicebear_core::InfillPattern::Auto),
            ..Overrides::default()
        },
        dispatch: false,
    })
    .unwrap();
    let gcode = std::fs::read_to_string(&output).unwrap();
    assert!(
        gcode.contains("AUTO_INFILL:"),
        "auto infill should emit per-layer AUTO_INFILL summaries"
    );
    assert!(report.layers > 0);
}

#[test]
fn adaptive_short_part_keeps_every_emitted_layer_in_range() {
    let dir = work_dir("adaptive-short");
    let model = dir.join("thin.stl");
    write_ascii_box(&model, 10.0, 10.0, 0.5);
    let output = dir.join("thin.gcode");
    let report = slice(&SliceRequest {
        model,
        config_dir: paths::config_dir(),
        machine_id: "3dls".to_string(),
        material_id: "pla".to_string(),
        preset: Preset::Draft,
        output: output.clone(),
        overrides: Overrides {
            adaptive: Some(true),
            ..Overrides::default()
        },
        dispatch: false,
    })
    .unwrap();
    assert!(report.adaptive);
    let gcode = std::fs::read_to_string(&output).unwrap();
    // Hop moves also contain Z words; the layer markers are the layer heights.
    let zs: Vec<f64> = gcode
        .lines()
        .filter_map(|line| line.strip_prefix("; Z:"))
        .filter_map(|value| value.parse::<f64>().ok())
        .collect();
    assert!(zs.len() >= 2, "expected at least two emitted layers");
    for pair in zs.windows(2) {
        let delta = pair[1] - pair[0];
        assert!(
            delta >= 0.07 - 1e-9,
            "adaptive short part layer {delta} is below the 3DLS minimum"
        );
        assert!(
            delta <= 0.30 + 1e-9,
            "adaptive short part layer {delta} is above the 3DLS maximum"
        );
    }
}

#[test]
fn adaptive_watertight_cube_emits_the_reported_layer_range() {
    let dir = work_dir("adaptive-watertight");
    let model = dir.join("cube100.stl");
    write_ascii_box(&model, 100.0, 100.0, 100.0);
    let output = dir.join("cube100.gcode");
    let report = slice(&SliceRequest {
        model,
        config_dir: paths::config_dir(),
        machine_id: "3dls".to_string(),
        material_id: "pla".to_string(),
        preset: Preset::Draft,
        output: output.clone(),
        overrides: Overrides {
            adaptive: Some(true),
            ..Overrides::default()
        },
        dispatch: false,
    })
    .unwrap();
    assert!(report.adaptive);
    let gcode = std::fs::read_to_string(&output).unwrap();
    let zs: Vec<f64> = gcode
        .lines()
        .filter_map(|line| line.strip_prefix("; Z:"))
        .filter_map(|value| value.parse::<f64>().ok())
        .collect();
    assert!(
        zs.len() >= 100,
        "expected an adaptive cube with many layers"
    );
    let min = zs
        .windows(2)
        .map(|pair| pair[1] - pair[0])
        .fold(f64::INFINITY, f64::min);
    let max = zs
        .windows(2)
        .map(|pair| pair[1] - pair[0])
        .fold(f64::NEG_INFINITY, f64::max);
    assert!((min - report.layer_height_min_mm).abs() < 2e-3);
    assert!((max - report.layer_height_max_mm).abs() < 2e-3);
    assert!(
        min >= 0.07 - 1e-9 && max <= 0.30 + 1e-9,
        "adaptive layer spacing {min:.3}..{max:.3} mm"
    );
}

#[test]
fn an_overhang_gets_the_cpap_fan_boost() {
    let dir = work_dir("overhang");
    let model = dir.join("stepped.stl");
    // A 20 mm lower block and a wider 30 mm upper block. The first layer above Z4
    // prints over air on all four sides of the step.
    write_ascii_boxes(&model, &[(20.0, 20.0, 4.0, 0.0), (30.0, 30.0, 4.0, 4.0)]);
    let output = dir.join("overhang.gcode");
    let report = slice(&SliceRequest {
        model,
        config_dir: paths::config_dir(),
        machine_id: "bearpole".to_string(),
        material_id: "pla".to_string(),
        preset: Preset::Functional,
        output: output.clone(),
        overrides: Overrides {
            overhang_cooling: Some(true),
            supports: Some(false),
            ..Overrides::default()
        },
        dispatch: false,
    })
    .unwrap();
    assert!(
        report.stats.overhang_paths > 0,
        "the stepped overhang was not detected"
    );
    assert!(
        report.stats.overhang_boosts > 0,
        "overhang paths did not raise the fan"
    );
    let gcode = std::fs::read_to_string(&output).unwrap();
    assert!(gcode.contains("; cooling: cpap (overhang boost 60%, blower lead 650 ms)"));
}

#[test]
fn fixed_slice_keeps_cpap_overhang_cooling_off_without_opt_in() {
    let dir = work_dir("overhang-default");
    let model = dir.join("stepped.stl");
    write_ascii_boxes(&model, &[(20.0, 20.0, 4.0, 0.0), (30.0, 30.0, 4.0, 4.0)]);
    let output = dir.join("fixed.gcode");
    let report = slice_file(
        &model,
        paths::config_dir(),
        "bearpole",
        "pla",
        Preset::Functional,
        &output,
    )
    .unwrap();
    assert_eq!(
        report.stats.overhang_paths, 0,
        "overhang cooling must be opt-in"
    );
    // No boost is requested, so the cooling header stays absent.
    let gcode = std::fs::read_to_string(&output).unwrap();
    assert!(!gcode.contains("; cooling:"));
}

#[test]
fn a_material_uses_the_print_profile_of_its_own_machine() {
    // PETG on the 3DLS runs [print:3DLS PETG]: 15% grid, 6/6 skin and the crossing-only
    // retraction policy, which PLA on the same machine does not use.
    let (petg, gcode) = slice_cube(
        "3dls",
        "petg",
        Preset::Functional,
        &paths::test_model(),
        "petg-3dls",
    );
    assert!(
        gcode.contains("15% grid"),
        "PETG fill comes from its print profile"
    );
    assert!(
        gcode.contains("skin 6/6"),
        "PETG skin comes from its print profile"
    );
    assert!(
        petg.stats.retractions * 2 < petg.stats.travel_moves,
        "crossing-only retraction should not fire on every travel ({} of {})",
        petg.stats.retractions,
        petg.stats.travel_moves
    );
    assert!((petg.flow.effective - 15.0).abs() < 1e-9);

    // TPU on the Bearpole runs [print:FLSun Super Racer TPU!!]: no infill and a 0.9 mm bead.
    let (tpu, gcode) = slice_cube(
        "bearpole",
        "tpu",
        Preset::Functional,
        &paths::test_model(),
        "tpu-bearpole",
    );
    assert!(gcode.contains("0% grid"), "TPU runs with no infill");
    assert!(
        gcode.contains("width 0.900 mm"),
        "TPU bead is 200% of the nozzle"
    );
    assert!((tpu.flow.effective - 3.5).abs() < 1e-9);
    assert!(tpu.layers > 0);
}

#[test]
fn a_preset_uses_the_print_profile_of_its_own_machine() {
    // [print:3DLS Strong]
    let (report, gcode) = slice_cube(
        "3dls",
        "pla",
        Preset::Strong,
        &paths::test_model(),
        "strong-3dls",
    );
    assert!(
        gcode.contains("5 perimeters"),
        "3DLS strong runs five walls"
    );
    assert!(gcode.contains("skin 10/10"));
    assert!(gcode.contains("F3600"), "its walls run at 60 mm/s");
    // The generic presets say 0.2/0.2 mm here; only the block's 0.25 mm first layer can
    // make the header read this way.
    assert!(gcode.contains("layer 0.200 mm, first layer 0.250 mm"));
    assert!(report.layers > 0);

    // [print:FLSun Super Racer STRONK]
    let (_, gcode) = slice_cube(
        "bearpole",
        "pla",
        Preset::Strong,
        &paths::test_model(),
        "strong-bearpole",
    );
    assert!(gcode.contains("7 perimeters"), "STRONK runs seven walls");
    assert!(gcode.contains("skin 15/15"));
    assert!(gcode.contains("F3900"), "STRONK walls run at 65 mm/s");

    // [print:FLSun Super Racer FAST]; the machine base is 4/3 skin, so 3/3 proves the
    // preset block applied rather than the generic draft numbers.
    let (_, gcode) = slice_cube(
        "bearpole",
        "pla",
        Preset::Draft,
        &paths::test_model(),
        "draft-bearpole",
    );
    assert!(gcode.contains("3 perimeters"));
    assert!(gcode.contains("skin 3/3"));
    assert!(!gcode.contains("skin 4/3"));
    assert!(gcode.contains("F12000"), "FAST walls run at 200 mm/s");
    // Generic draft is 0.28 mm; FAST pins 0.2, so this proves the block set the height.
    assert!(gcode.contains("layer 0.200 mm"));
}

#[test]
fn a_preset_without_a_block_keeps_the_generic_values() {
    // 3DLS tunes only `strong`, so `fine` still runs the generic 0.12 mm, four walls, 20%.
    let (_, gcode) = slice_cube(
        "3dls",
        "pla",
        Preset::Fine,
        &paths::test_model(),
        "fine-3dls",
    );
    assert!(gcode.contains("layer 0.120 mm"));
    assert!(gcode.contains("4 perimeters"));
    assert!(gcode.contains("20% rectilinear"));
}

#[test]
fn a_material_block_beats_the_preset_profile() {
    // [print:3DLS Strong] says five walls, but [print:3DLS PETG] keeps its three.
    let (_, gcode) = slice_cube(
        "3dls",
        "petg",
        Preset::Strong,
        &paths::test_model(),
        "strong-petg-3dls",
    );
    assert!(
        gcode.contains("3 perimeters"),
        "the PETG block owns the wall count"
    );
    assert!(gcode.contains("skin 6/6"));
    assert!(gcode.contains("15% grid"));
}

#[test]
fn petg_wipes_the_nozzle_tip_after_each_retraction() {
    let (_, petg) = slice_cube(
        "bearpole",
        "petg",
        Preset::Functional,
        &paths::test_model(),
        "wipe-petg",
    );
    assert!(
        petg.contains("; wipe: 0.500 mm back along the last printed path"),
        "the header must state the wipe length"
    );
    assert!(
        petg.contains("; fan: min 0%, max 4%, bridge 10%"),
        "Bearpole PETG keeps CPAP airflow gentler than PLA"
    );
    let lines: Vec<&str> = petg.lines().collect();
    let mut wipes = 0;
    for (index, line) in lines.iter().enumerate() {
        if line.ends_with("; wipe") {
            assert!(
                lines[index - 1].starts_with("G1 E-"),
                "a wipe must follow its retraction: {line}"
            );
            wipes += 1;
        }
    }
    assert!(wipes > 0, "the PETG slice has no wipe move");

    let (_, pla) = slice_cube(
        "bearpole",
        "pla",
        Preset::Functional,
        &paths::test_model(),
        "wipe-pla",
    );
    assert!(pla.contains("; wipe: off"), "PLA keeps the wipe off");
    assert!(
        !pla.lines().any(|line| line.ends_with("; wipe")),
        "PLA must not wipe"
    );
}

#[test]
fn an_explicit_flag_beats_the_preset_and_the_material_profile() {
    let dir = work_dir("flag-beats-preset");
    let request = SliceRequest {
        model: paths::test_model(),
        config_dir: paths::config_dir(),
        machine_id: "3dls".to_string(),
        material_id: "petg".to_string(),
        preset: Preset::Strong,
        output: dir.join("out.gcode"),
        overrides: Overrides {
            perimeters: Some(2),
            infill_density: Some(0.33),
            ..Overrides::default()
        },
        dispatch: false,
    };
    let report = slice(&request).unwrap();
    let gcode = std::fs::read_to_string(&report.output).unwrap();
    assert!(
        gcode.contains("2 perimeters"),
        "--perimeters wins over both blocks"
    );
    assert!(
        gcode.contains("33% grid"),
        "--infill wins the density; the PETG block still owns the pattern"
    );
    assert!(
        gcode.contains("skin 6/6"),
        "the PETG block still owns the skin"
    );
}

#[test]
fn the_machine_default_fill_applies_when_nothing_else_does() {
    let dir = work_dir("base-fill");
    for name in ["bearpole.toml", "3dls.toml", "materials.toml"] {
        std::fs::copy(paths::config_file(name), dir.join(name)).unwrap();
    }
    let path = dir.join("3dls.toml");
    // Windows checkouts may use CRLF; normalize before inserting the override
    // so the test exercises the fill precedence, not the checkout's line endings.
    let text = std::fs::read_to_string(&path)
        .unwrap()
        .replace("\r\n", "\n")
        .replace("[print]\n", "[print]\ninfill_density_pct = 33.0\n");
    std::fs::write(&path, text).unwrap();

    let model = dir.join("cube.stl");
    write_ascii_cube(&model, 20.0);
    let output = dir.join("out.gcode");
    let report = slice_file(
        &model,
        dir.0.clone(),
        "3dls",
        "pla",
        Preset::Functional,
        &output,
    )
    .unwrap();
    let gcode = std::fs::read_to_string(&report.output).unwrap();
    assert!(
        gcode.contains("33% rectilinear"),
        "the machine-wide fill should beat the preset default"
    );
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
fn dispatch_copies_a_finished_program_to_a_local_export_folder() {
    let dir = work_dir("dispatch-local");
    for name in ["bearpole.toml", "3dls.toml", "materials.toml"] {
        std::fs::copy(paths::config_file(name), dir.join(name)).unwrap();
    }
    let export = dir.join("watched");
    let profile = dir.join("3dls.toml");
    let text = std::fs::read_to_string(&profile)
        .unwrap()
        .replace("\r\n", "\n")
        .replace(
            "protocol = \"octoprint\"",
            &format!(
                "protocol = \"local_export\"\noutput_dir = {:?}",
                export.display().to_string()
            ),
        );
    std::fs::write(&profile, text).unwrap();
    let model = dir.join("cube20.stl");
    write_ascii_cube(&model, 20.0);
    let output = dir.join("dispatch.gcode");
    let report = slice(&SliceRequest {
        model,
        config_dir: dir.0.clone(),
        machine_id: "3dls".to_string(),
        material_id: "pla".to_string(),
        preset: Preset::Draft,
        output: output.clone(),
        overrides: Overrides::default(),
        dispatch: true,
    })
    .unwrap();
    let dispatch = report.dispatch.expect("dispatch report");
    assert_eq!(dispatch.protocol, "local_export");
    assert!(!dispatch.started);
    let copied = export.join("dispatch.gcode");
    assert!(copied.is_file(), "the finished program was not exported");
    assert!(std::fs::read_to_string(&copied)
        .unwrap()
        .starts_with("; generated by SliceBear"));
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
fn a_round_part_that_fits_the_delta_is_accepted() {
    // The bed is a 130 mm circle, so a 120 mm disc fits even though its bounding box
    // corners reach 169.7 mm.
    let dir = work_dir("disc");
    let model = dir.join("disc.stl");
    write_ascii_cylinder(&model, 120.0, 10.0);
    let output = dir.join("disc.gcode");
    let report = slice_file(
        &model,
        paths::config_dir(),
        "bearpole",
        "pla",
        Preset::Draft,
        &output,
    )
    .expect("a r=120 disc fits the r=130 delta bed");
    assert!(report.layers > 0);
    assert!(output.exists());
}

#[test]
fn a_part_drawn_exactly_to_the_bed_radius_is_accepted() {
    let dir = work_dir("disc-exact");
    let model = dir.join("disc.stl");
    write_ascii_cylinder(&model, 130.0, 10.0);
    let output = dir.join("disc.gcode");
    slice_file(
        &model,
        paths::config_dir(),
        "bearpole",
        "pla",
        Preset::Draft,
        &output,
    )
    .expect("a part drawn to the 130 mm bed radius must not be rejected for rounding");
}

#[test]
fn a_coarse_triangle_cannot_hide_a_chord_outside_the_cone() {
    // Every vertex is legal: two on the cone start radius and one at max Z, plus a keel
    // vertex on the bed so placement shifts nothing. The straight edge from the apex to
    // the cone start reaches r = 65 mm at z = 317.5, where the cone allows only ~43 mm.
    let dir = work_dir("sail");
    let model = dir.join("sail.stl");
    let facets = [
        [[130.0, 0.0, 298.0], [-130.0, 0.0, 298.0], [0.0, 0.0, 337.0]],
        [[130.0, 0.0, 298.0], [-130.0, 0.0, 298.0], [0.0, 0.0, 0.0]],
    ];
    let mut text = String::from("solid sail\n");
    for facet in facets {
        text.push_str("facet normal 0 0 0\n  outer loop\n");
        for v in facet {
            text.push_str(&format!("    vertex {} {} {}\n", v[0], v[1], v[2]));
        }
        text.push_str("  endloop\nendfacet\n");
    }
    text.push_str("endsolid sail\n");
    std::fs::write(&model, text).unwrap();
    let output = dir.join("sail.gcode");
    let error = slice_file(
        &model,
        paths::config_dir(),
        "bearpole",
        "pla",
        Preset::Draft,
        &output,
    )
    .unwrap_err();
    assert!(
        error.to_string().contains("does not fit"),
        "expected a fit error, got: {error}"
    );
}

#[test]
fn a_round_part_wider_than_the_delta_bed_is_rejected() {
    let dir = work_dir("disc-too-big");
    let model = dir.join("disc.stl");
    write_ascii_cylinder(&model, 140.0, 10.0);
    let output = dir.join("disc.gcode");
    let error = slice_file(
        &model,
        paths::config_dir(),
        "bearpole",
        "pla",
        Preset::Draft,
        &output,
    )
    .unwrap_err();
    assert!(error.to_string().contains("does not fit"));
    assert!(!output.exists());
}

/// Two 20 mm towers, 70 mm apart, so every layer needs a long travel between them.
fn write_two_towers(path: &PathBuf) {
    let mut text = String::from("solid towers\n");
    for x0 in [20.0_f64, 90.0] {
        let corners = [
            [x0, 20.0, 0.0],
            [x0 + 20.0, 20.0, 0.0],
            [x0 + 20.0, 40.0, 0.0],
            [x0, 40.0, 0.0],
            [x0, 20.0, 10.0],
            [x0 + 20.0, 20.0, 10.0],
            [x0 + 20.0, 40.0, 10.0],
            [x0, 40.0, 10.0],
        ];
        let quads = [
            [0usize, 3, 2, 1],
            [4, 5, 6, 7],
            [0, 1, 5, 4],
            [1, 2, 6, 5],
            [2, 3, 7, 6],
            [3, 0, 4, 7],
        ];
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
    }
    text.push_str("endsolid towers\n");
    std::fs::write(path, text).unwrap();
}

#[test]
fn tpu_lets_the_hotend_melt_ceiling_slow_the_paths() {
    let dir = work_dir("flow");
    let model = dir.join("cube.stl");
    write_ascii_box(&model, 20.0, 20.0, 6.0);
    let slice_with = |material: &str, name: &str| {
        let output = dir.join(name);
        let report = slice(&SliceRequest {
            model: model.clone(),
            config_dir: paths::config_dir(),
            machine_id: "3dls".to_string(),
            material_id: material.to_string(),
            preset: Preset::Functional,
            output: output.clone(),
            overrides: Overrides::default(),
            dispatch: false,
        })
        .unwrap();
        (report, std::fs::read_to_string(output).unwrap())
    };
    // Filament area of the 1.75 mm stock every profile uses, mm².
    const FILAMENT_AREA_MM2: f64 = std::f64::consts::PI * 0.875 * 0.875;
    // Peak melt rate over all extrusion moves, measured from the file itself: E per mm
    // of path times the feed. Segments shorter than 0.5 mm are skipped because the
    // three-decimal output noise dominates their rate.
    let peak_flow = |text: &str| {
        let mut last = (0.0f64, 0.0f64, 0.0f64);
        let mut peak = 0.0f64;
        for line in text
            .lines()
            .filter(|line| line.starts_with("G0 ") || line.starts_with("G1 "))
        {
            let word = |letter: char| {
                line.split_whitespace()
                    .find_map(|part| part.strip_prefix(letter))
                    .and_then(|value| value.parse::<f64>().ok())
            };
            let (x, y, e) = (
                word('X').unwrap_or(last.0),
                word('Y').unwrap_or(last.1),
                word('E').unwrap_or(last.2),
            );
            let feed = word('F').map(|feed| feed / 60.0).unwrap_or(0.0);
            let length = ((x - last.0).powi(2) + (y - last.1).powi(2)).sqrt();
            let extruded = if line.starts_with("G1 ") {
                e - last.2
            } else {
                0.0
            };
            if length >= 0.5 && extruded > 0.0 && feed > 0.0 {
                peak = peak.max(extruded / length * FILAMENT_AREA_MM2 * feed);
            }
            last = (x, y, e);
        }
        peak
    };
    // TPU melts at 3.5 mm³/s, so a 0.45 x 0.2 mm bead cannot run at the profile speed.
    let (tpu, tpu_gcode) = slice_with("tpu", "tpu.gcode");
    assert!(
        tpu.stats.flow_limited_paths > 0,
        "the hotend ceiling did not slow any path"
    );
    assert!(
        tpu.stats.flow_limited_min_mm_s > 0.5,
        "the limited speed must stay above the emitter floor"
    );
    assert!(
        tpu_gcode.contains("flow limit: 3.500 mm3/s"),
        "the header must state the effective ceiling"
    );
    // PLA on the same machine has 15 mm³/s of headroom, so nothing is slowed.
    let (pla, pla_gcode) = slice_with("pla", "pla.gcode");
    assert_eq!(
        pla.stats.flow_limited_paths, 0,
        "PLA must not be throttled on 3DLS"
    );
    // The file itself never asks the hotend for more melt than it can supply.
    assert!(
        peak_flow(&tpu_gcode) <= 3.5 * 1.01,
        "TPU still exceeds its melt ceiling: {:.3} mm3/s",
        peak_flow(&tpu_gcode)
    );
    // The same model in PLA runs a wall above 3.5 mm³/s, so the ceiling is what caps TPU.
    assert!(
        peak_flow(&pla_gcode) > 3.5,
        "the PLA control does not reach the TPU ceiling, so the check proves nothing"
    );
}

#[test]
fn overhang_cooling_raises_the_fan_before_the_overhang_run() {
    let dir = work_dir("overhang-lead");
    let model = dir.join("mushroom.stl");
    // A short stem with a wide cap: the first cap layer overhangs the stem, and the
    // plain fan ladder is still below full speed there, so the boost is visible.
    write_ascii_boxes(&model, &[(20.0, 20.0, 1.0, 0.0), (34.0, 34.0, 5.0, 1.0)]);
    let slice_with = |cooling: bool, name: &str| {
        let output = dir.join(name);
        let report = slice(&SliceRequest {
            model: model.clone(),
            config_dir: paths::config_dir(),
            machine_id: "bearpole".to_string(),
            material_id: "pla".to_string(),
            preset: Preset::Functional,
            output: output.clone(),
            overrides: Overrides {
                overhang_cooling: Some(cooling),
                ..Overrides::default()
            },
            dispatch: false,
        })
        .unwrap();
        (report, std::fs::read_to_string(output).unwrap())
    };
    let (plain_report, _plain) = slice_with(false, "plain.gcode");
    let (report, gcode) = slice_with(true, "cooling.gcode");
    assert_eq!(
        plain_report.stats.overhang_paths, 0,
        "no boost without the flag"
    );
    assert!(
        report.stats.overhang_paths > 0,
        "no overhang fan boost was counted"
    );
    assert!(
        gcode.contains("blower lead 650 ms"),
        "the header must state the blower lead time"
    );
    // Bridges raise the fan on both slices, so only the overhang counter may grow.
    assert!(
        report.stats.overhang_boosts > plain_report.stats.overhang_boosts,
        "the cooled slice must boost the fan more often than the plain one"
    );
    assert!(
        report.stats.bridge_boosts > 0 && plain_report.stats.bridge_boosts > 0,
        "the cap prints bridges, so both slices must raise the fan for them"
    );
    // On layer 4 (the first cap layer), Bearpole PLA ramps at 6%, so a 60% overhang boost
    // commands 62.4% (6 + (100 - 6) * 0.60 = 62.4 -> M106 S159, CPAP 53.0 deg).
    let boost = gcode
        .lines()
        .find(|line| line.starts_with("M106 S159"))
        .expect("a 60% overhang boost on layer 4 (62.4%, M106 S159)");
    assert!(
        boost.contains("CPAP 53.0 deg"),
        "the boost must use the mapped CPAP angle: {boost}"
    );
    // The lead-time placement itself is unit-tested in plan_fan_commands, because the
    // first cap layer is overhang from its first path and has nothing to look ahead at.
}

#[test]
fn a_one_millimetre_roof_gets_bridge_spans() {
    let dir = work_dir("thick-roof");
    // Two walls with a 10 mm gap and a 1 mm roof. The lowest roof layer sits outside the
    // top-solid band, so only the strip over the gap is solid, and its lines end on the
    // rim. They must still count as bridges.
    let mesh = offset_boxes_mesh(&[
        (0.0, 0.0, 30.0, 10.0, 10.0, 0.0),
        (0.0, 20.0, 30.0, 10.0, 10.0, 0.0),
        (0.0, 0.0, 30.0, 30.0, 1.0, 10.0),
    ]);
    let machine =
        Machine::new(load_machine(&paths::config_file("bearpole.toml")).unwrap()).unwrap();
    let parts = pack_parts(vec![("tunnel".to_string(), mesh)], &machine, 2.0, false).unwrap();
    let output = dir.join("tunnel.gcode");
    let request = SliceRequest {
        model: dir.join("tunnel.stl"),
        config_dir: paths::config_dir(),
        machine_id: "bearpole".to_string(),
        material_id: "pla".to_string(),
        preset: Preset::Functional,
        output: output.clone(),
        overrides: Overrides::default(),
        dispatch: false,
    };
    slice_plate(&request, &parts, "tunnel").expect("the tunnel must slice");
    let gcode = std::fs::read_to_string(&output).unwrap();
    let spans = gcode
        .lines()
        .filter(|line| line.trim() == "; TYPE:bridge")
        .count();
    assert!(
        spans > 0,
        "the 1 mm roof over the tunnel printed no bridge spans"
    );
}

#[test]
fn a_bridge_prints_the_bridge_fan_value() {
    let dir = work_dir("bridge-fan");
    let model = dir.join("mushroom.stl");
    // A short stem with a wide cap. The first cap layer crosses open air, so its solid
    // infill is a bridge. Bearpole PLA runs the layer fan at 75 % by then, and the copied
    // material lowers the bridge fan to 60 %, so the two values differ and a bridge that
    // missed its own fan would show the layer value instead.
    write_ascii_boxes(&model, &[(20.0, 20.0, 1.0, 0.0), (34.0, 34.0, 5.0, 1.0)]);
    let config_dir = dir.join("configs");
    std::fs::create_dir(&config_dir).unwrap();
    for entry in std::fs::read_dir(paths::config_dir()).unwrap() {
        let entry = entry.unwrap();
        if entry.path().is_file() {
            std::fs::copy(entry.path(), config_dir.join(entry.file_name())).unwrap();
        }
    }
    common::upsert_config(
        &config_dir,
        "materials.toml",
        "materials.pla.overrides.bearpole",
        "bridge_fan_pct",
        "60",
    );

    let output = dir.join("bridge.gcode");
    let report = slice(&SliceRequest {
        model,
        config_dir,
        machine_id: "bearpole".to_string(),
        material_id: "pla".to_string(),
        preset: Preset::Functional,
        output: output.clone(),
        overrides: Overrides::default(),
        dispatch: false,
    })
    .unwrap();
    assert!(
        report.stats.bridge_boosts > 0,
        "the bridge fan raise was not counted"
    );
    assert_eq!(
        report.stats.overhang_boosts, 0,
        "no overhang boost was requested, so that counter stays at zero"
    );
    let gcode = std::fs::read_to_string(output).unwrap();

    // 60 % of the fan scale is M106 S153; Bearpole's PLA layer fan is 8 %, or M106 S20.
    let mut fan = 0i32;
    let mut in_bridge = false;
    let mut sections = 0usize;
    for line in gcode.lines() {
        if let Some(rest) = line.strip_prefix("M106 S") {
            fan = rest
                .split(';')
                .next()
                .unwrap()
                .trim()
                .parse()
                .expect("a fan value");
            if in_bridge {
                assert_eq!(fan, 153, "a bridge run used the layer fan: {line}");
            }
        } else if let Some(kind) = line.strip_prefix("; TYPE:") {
            if in_bridge {
                assert_eq!(
                    fan, 153,
                    "the bridge section ended on the layer fan: {line}"
                );
            }
            in_bridge = kind.trim() == "bridge";
            if in_bridge {
                sections += 1;
            }
        }
    }
    assert!(sections > 0, "the cap printed no bridge paths");
    // The lead time can raise the fan before the first span, so a bridge section may
    // start at the bridge value and print no fan line of its own.
    assert!(
        gcode.contains("M106 S153"),
        "no run used the bridge fan, so the test proves nothing"
    );
    assert!(
        gcode.contains("M106 S20"),
        "the layer fan never ran at 8 %, so the bridge value is not distinct"
    );
}

#[test]
fn bridge_fan_holds_across_neighbouring_spans() {
    let dir = work_dir("bridge-hold");
    let model = dir.join("bridge.stl");
    // Three parallel piers under a single cap. Every solid fill pass across the middle
    // pier prints two bridge spans separated by a short (~6 mm, ~0.3 s) supported rib, so
    // BRIDGE_HOLD_S keeps M106 S255 held across neighbouring spans without dropping.
    let mut text = String::from("solid bridge\n");
    for &(x0, y0, z0, sx, sy, sz) in &[
        (0.0, 0.0, 0.0, 6.0, 20.0, 1.0),
        (14.0, 0.0, 0.0, 6.0, 20.0, 1.0),
        (28.0, 0.0, 0.0, 6.0, 20.0, 1.0),
        (0.0, 0.0, 1.0, 34.0, 20.0, 0.6),
    ] {
        let corners = [
            [x0, y0, z0],
            [x0 + sx, y0, z0],
            [x0 + sx, y0 + sy, z0],
            [x0, y0 + sy, z0],
            [x0, y0, z0 + sz],
            [x0 + sx, y0, z0 + sz],
            [x0 + sx, y0 + sy, z0 + sz],
            [x0, y0 + sy, z0 + sz],
        ];
        let quads = [
            [0usize, 3, 2, 1],
            [4, 5, 6, 7],
            [0, 1, 5, 4],
            [1, 2, 6, 5],
            [2, 3, 7, 6],
            [3, 0, 4, 7],
        ];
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
    }
    text.push_str("endsolid bridge\n");
    std::fs::write(&model, text).unwrap();
    let output = dir.join("bridge.gcode");
    slice(&SliceRequest {
        model,
        config_dir: paths::config_dir(),
        machine_id: "bearpole".to_string(),
        material_id: "pla".to_string(),
        preset: Preset::Functional,
        output: output.clone(),
        overrides: Overrides::default(),
        dispatch: false,
    })
    .unwrap();
    let gcode = std::fs::read_to_string(output).unwrap();
    assert!(
        gcode.contains("M106 S20"),
        "the layer fan never ran at 8 %, so a toggle would not show"
    );

    let mut layers: Vec<Vec<&str>> = Vec::new();
    let mut layer: Vec<&str> = Vec::new();
    for line in gcode.lines() {
        if line.starts_with("; LAYER:") && !layer.is_empty() {
            layers.push(std::mem::take(&mut layer));
        }
        layer.push(line);
    }
    layers.push(layer);

    // The layer with the most bridge sections shows the neighbouring spans best.
    let mut chosen = None;
    for (index, lines) in layers.iter().enumerate() {
        let first = lines
            .iter()
            .position(|line| line.starts_with("; TYPE:bridge"));
        let last = lines
            .iter()
            .rposition(|line| line.starts_with("; TYPE:bridge"));
        let count = lines
            .iter()
            .filter(|line| line.starts_with("; TYPE:bridge"))
            .count();
        if let (Some(first), Some(last)) = (first, last) {
            if chosen.is_none_or(|(best, _, _, _)| count > best) {
                chosen = Some((count, index, first, last));
            }
        }
    }
    let (count, index, first, last) = chosen.expect("the slab printed no bridge paths");
    assert!(
        count > 1,
        "the layer has one bridge span only, so the hold cannot be checked"
    );
    let lines = &layers[index];
    for line in &lines[first..=last] {
        if let Some(rest) = line.strip_prefix("M106 S") {
            let value: i32 = rest.split(';').next().unwrap().trim().parse().unwrap();
            assert_eq!(
                value, 38,
                "the fan dropped between neighbouring spans: {line}"
            );
        }
    }
}

#[test]
fn bearpole_spiral_hop_lifts_the_nozzle_in_a_helix() {
    let dir = work_dir("spiral-hop");
    let model = dir.join("two-towers.stl");
    write_two_towers(&model);
    let output = dir.join("spiral.gcode");
    slice(&SliceRequest {
        model,
        config_dir: paths::config_dir(),
        machine_id: "bearpole".to_string(),
        material_id: "pla".to_string(),
        preset: Preset::Draft,
        output: output.clone(),
        overrides: Overrides::default(),
        dispatch: false,
    })
    .unwrap();
    let gcode = std::fs::read_to_string(output).unwrap();
    let mut plane = 0.0;
    let mut helices = 0;
    for line in gcode.lines() {
        if let Some(rest) = line.strip_prefix("; Z:") {
            plane = rest.trim().parse::<f64>().unwrap_or(plane);
            continue;
        }
        if !line.starts_with("G0 ")
            || !line.contains(" Z")
            || (!line.contains(" X") && !line.contains(" Y"))
        {
            continue;
        }
        let z = line
            .split_whitespace()
            .find_map(|word| word.strip_prefix('Z'))
            .and_then(|value| value.parse::<f64>().ok());
        if let Some(z) = z {
            assert!(
                z <= plane + 0.3 + 1e-6,
                "hop {z} rises above the 0.3 mm lift over plane {plane}"
            );
            if z > plane + 1e-6 {
                helices += 1;
            }
        }
    }
    assert!(
        helices > 20,
        "only {helices} helical hop moves; the spiral hop did not run"
    );
}

#[test]
fn leadscrew_machine_keeps_every_z_on_its_step_grid() {
    let dir = work_dir("leadscrew-grid");
    let model = dir.join("two-towers.stl");
    write_two_towers(&model);
    let output = dir.join("grid.gcode");
    slice(&SliceRequest {
        model,
        config_dir: paths::config_dir(),
        machine_id: "3dls".to_string(),
        material_id: "pla".to_string(),
        preset: Preset::Draft,
        output: output.clone(),
        overrides: Overrides::default(),
        dispatch: false,
    })
    .unwrap();
    let gcode = std::fs::read_to_string(output).unwrap();
    let step = 0.04;
    let mut checked = 0;
    for line in gcode.lines() {
        let z = if let Some(rest) = line.strip_prefix("; Z:") {
            rest.trim().parse::<f64>().ok()
        } else if line.starts_with("G0 ") || line.starts_with("G1 ") {
            line.split_whitespace()
                .find_map(|word| word.strip_prefix('Z'))
                .and_then(|value| value.parse::<f64>().ok())
        } else {
            None
        };
        let Some(z) = z else { continue };
        // The end macros lift above the part by design; every Z that touches the part
        // must land on the leadscrew grid.
        if z > 11.0 {
            continue;
        }
        let steps = z / step;
        assert!(
            (steps - steps.round()).abs() < 1e-6,
            "Z {z} is not a multiple of the {step} mm leadscrew step"
        );
        checked += 1;
    }
    assert!(checked > 100, "only {checked} Z values were checked");
}

#[test]
fn arc_fitting_emits_g2_on_bearpole_and_keeps_lines_on_3dls() {
    let dir = work_dir("arc-fitting");
    let model = dir.join("disc.stl");
    write_ascii_cylinder(&model, 15.0, 10.0);

    let curved = dir.join("curved.gcode");
    slice(&SliceRequest {
        model: model.clone(),
        config_dir: paths::config_dir(),
        machine_id: "bearpole".to_string(),
        material_id: "pla".to_string(),
        preset: Preset::Functional,
        output: curved.clone(),
        overrides: Overrides::default(),
        dispatch: false,
    })
    .unwrap();
    let gcode = std::fs::read_to_string(&curved).unwrap();
    let arcs = gcode
        .lines()
        .filter(|line| line.starts_with("G2 ") || line.starts_with("G3 "))
        .count();
    assert!(arcs > 0, "a disc should emit G2/G3 arcs on Klipper");

    let linear = dir.join("linear.gcode");
    slice(&SliceRequest {
        model,
        config_dir: paths::config_dir(),
        machine_id: "3dls".to_string(),
        material_id: "pla".to_string(),
        preset: Preset::Functional,
        output: linear.clone(),
        overrides: Overrides::default(),
        dispatch: false,
    })
    .unwrap();
    let gcode = std::fs::read_to_string(&linear).unwrap();
    assert!(
        !gcode
            .lines()
            .any(|line| line.starts_with("G2 ") || line.starts_with("G3 ")),
        "Marlin keeps linear G1 segments"
    );
}

#[test]
fn decimation_shortens_a_3dls_polyline_without_moving_it() {
    let dir = work_dir("decimation");
    let config_dir = dir.join("configs");
    std::fs::create_dir_all(&config_dir).unwrap();
    let source = paths::config_dir();
    std::fs::copy(
        source.join("materials.toml"),
        config_dir.join("materials.toml"),
    )
    .unwrap();
    let machine_text = std::fs::read_to_string(source.join("3dls.toml")).unwrap();
    let model = dir.join("disc.stl");
    write_ascii_cylinder(&model, 15.0, 10.0);

    // One profile keeps the 0.005 mm decimation. The other turns it off by asking for a
    // zero tolerance, so the same part runs through the emitter with every point kept.
    let with_decimation = dir.join("decimated.gcode");
    std::fs::write(config_dir.join("3dls.toml"), &machine_text).unwrap();
    slice(&SliceRequest {
        model: model.clone(),
        config_dir: config_dir.clone(),
        machine_id: "3dls".to_string(),
        material_id: "pla".to_string(),
        preset: Preset::Functional,
        output: with_decimation.clone(),
        overrides: Overrides::default(),
        dispatch: false,
    })
    .unwrap();

    let plain = dir.join("plain.gcode");
    std::fs::write(
        config_dir.join("3dls.toml"),
        machine_text.replacen(
            "chordal_tolerance_mm = 0.005",
            "chordal_tolerance_mm = 0.0000001",
            1,
        ),
    )
    .unwrap();
    slice(&SliceRequest {
        model,
        config_dir,
        machine_id: "3dls".to_string(),
        material_id: "pla".to_string(),
        preset: Preset::Functional,
        output: plain.clone(),
        overrides: Overrides::default(),
        dispatch: false,
    })
    .unwrap();

    let count = |path: &std::path::PathBuf| {
        std::fs::read_to_string(path)
            .unwrap()
            .lines()
            .filter(|line| line.starts_with("G1 ") && line.contains(" E"))
            .count()
    };
    let decimated = count(&with_decimation);
    let plain = count(&plain);
    assert!(
        decimated < plain,
        "decimation kept {decimated} moves, plain run kept {plain}"
    );
}

#[test]
fn stage_five_header_records_ordering_scarf_and_overhang_reversal() {
    let dir = work_dir("stage5-header");
    let model = dir.join("cube.stl");
    write_ascii_cube(&model, 20.0);
    let output = dir.join("stage5.gcode");
    slice(&SliceRequest {
        model,
        config_dir: paths::config_dir(),
        machine_id: "bearpole".to_string(),
        material_id: "pla".to_string(),
        preset: Preset::Functional,
        output: output.clone(),
        overrides: Overrides {
            perimeter_engine: Some("classic".to_string()),
            wall_ordering: Some("inner_outer_inner".to_string()),
            reverse_on_odd_overhangs: Some(true),
            scarf_seams: Some(true),
            scarf_length_mm: Some(12.0),
            scarf_steps: Some(14),
            seam_position: Some("rear".to_string()),
            ..Overrides::default()
        },
        dispatch: false,
    })
    .unwrap();
    let gcode = std::fs::read_to_string(output).unwrap();
    assert!(gcode.contains("; perimeters: classic engine, inner-outer-inner ordering"));
    assert!(gcode.contains("; overhangs: outer wall reverses direction on odd layers"));
    assert!(gcode.contains("; scarf seams: 12.0 mm ramp, 14 steps, rear position"));
}

#[test]
fn scarf_seams_ramp_z_within_every_layer() {
    let dir = work_dir("scarf-z-ramp");
    let model = dir.join("cube.stl");
    write_ascii_cube(&model, 20.0);
    let output = dir.join("scarf-z.gcode");
    slice(&SliceRequest {
        model,
        config_dir: paths::config_dir(),
        machine_id: "bearpole".to_string(),
        material_id: "pla".to_string(),
        preset: Preset::Functional,
        output: output.clone(),
        overrides: Overrides {
            scarf_seams: Some(true),
            scarf_length_mm: Some(12.0),
            scarf_steps: Some(14),
            ..Overrides::default()
        },
        dispatch: false,
    })
    .unwrap();
    let gcode = std::fs::read_to_string(output).unwrap();
    // Each layer prints its outer loop as `; Z:<plane>` followed by extrude moves that
    // dip below the plane at the seam start and rise above it at the seam end.
    let mut ramp_layers = 0;
    let mut layer_z: Option<f64> = None;
    let mut printed: Vec<f64> = Vec::new();
    for line in gcode.lines() {
        if let Some(rest) = line.strip_prefix("; Z:") {
            if let Some(plane) = layer_z {
                let low = printed.iter().copied().fold(f64::INFINITY, f64::min);
                let high = printed.iter().copied().fold(f64::NEG_INFINITY, f64::max);
                if low < plane - 1e-6 && high > plane + 1e-6 {
                    ramp_layers += 1;
                }
            }
            layer_z = rest.trim().parse::<f64>().ok();
            printed.clear();
            continue;
        }
        if line.starts_with("G1 ") && line.contains(" E") {
            if let Some(z) = line
                .split_whitespace()
                .find_map(|word| word.strip_prefix('Z'))
                .and_then(|value| value.parse::<f64>().ok())
            {
                printed.push(z);
            }
        }
    }
    assert!(
        ramp_layers > 3,
        "only {ramp_layers} layers ramped Z; expected a scarf on every layer"
    );
}

/// An ASCII STL box with its top face removed, so the mesh has an open boundary.
fn write_open_top_cube(path: &PathBuf, size: f64) {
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
        [0, 1, 5, 4],
        [1, 2, 6, 5],
        [2, 3, 7, 6],
        [3, 0, 4, 7],
    ];
    let mut text = String::from("solid open_top\n");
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
    text.push_str("endsolid open_top\n");
    std::fs::write(path, text).unwrap();
}

#[test]
fn auto_repair_heals_a_broken_cube_and_no_repair_opts_out() {
    let dir = work_dir("mesh-repair-pipeline");
    let clean_path = dir.join("clean20.stl");
    write_ascii_cube(&clean_path, 20.0);
    let broken_path = dir.join("broken20.stl");
    write_open_top_cube(&broken_path, 20.0);

    let request = |model: &PathBuf, output: PathBuf, overrides: Overrides| SliceRequest {
        model: model.clone(),
        config_dir: paths::config_dir(),
        machine_id: "3dls".to_string(),
        material_id: "pla".to_string(),
        preset: Preset::Draft,
        output,
        overrides,
        dispatch: false,
    };

    let clean_out = dir.join("clean.gcode");
    let clean = slice(&request(
        &clean_path,
        clean_out.clone(),
        Overrides::default(),
    ))
    .unwrap();
    assert!(clean.mesh_repair.is_none());
    assert_eq!(clean.open_chains, 0);

    let clean_raw_out = dir.join("clean-raw.gcode");
    let clean_raw = slice(&request(
        &clean_path,
        clean_raw_out.clone(),
        Overrides {
            auto_repair: Some(false),
            ..Overrides::default()
        },
    ))
    .unwrap();
    assert!(clean_raw.mesh_repair.is_none());
    assert_eq!(
        std::fs::read_to_string(&clean_out).unwrap(),
        std::fs::read_to_string(&clean_raw_out).unwrap(),
        "a clean manifold must produce identical G-code with repair on or off"
    );

    let broken_out = dir.join("broken.gcode");
    let broken = slice(&request(&broken_path, broken_out, Overrides::default())).unwrap();
    let repair = broken.mesh_repair.as_ref().expect("repair report");
    assert!(repair.changed());
    assert_eq!(repair.holes_filled, 1);
    assert_eq!(repair.before.boundary_edges, 4);
    assert!(repair.after.is_manifold());
    assert_eq!(broken.open_chains, 0);
    assert_eq!(broken.layers, clean.layers);

    let raw_out = dir.join("broken-raw.gcode");
    let raw = slice(&request(
        &broken_path,
        raw_out,
        Overrides {
            auto_repair: Some(false),
            ..Overrides::default()
        },
    ))
    .unwrap();
    assert!(raw.mesh_repair.is_none());
    assert_ne!(
        std::fs::read_to_string(dir.join("broken-raw.gcode")).unwrap(),
        std::fs::read_to_string(dir.join("broken.gcode")).unwrap(),
        "--no-repair must slice the raw open mesh, not the healed one"
    );
}

#[test]
fn plate_repair_runs_before_merging_and_keeps_object_tags() {
    let dir = work_dir("plate-repair");
    let broken_path = dir.join("broken20.stl");
    write_open_top_cube(&broken_path, 20.0);
    let clean_path = dir.join("clean20.stl");
    write_ascii_cube(&clean_path, 20.0);
    let broken = Mesh::load(&broken_path).unwrap();
    let clean = Mesh::load(&clean_path).unwrap();
    let machine = Machine::new(load_machine(&paths::config_file("3dls.toml")).unwrap()).unwrap();
    let parts = pack_parts(
        vec![("healed".to_string(), broken), ("solid".to_string(), clean)],
        &machine,
        2.0,
        true,
    )
    .unwrap();
    let output = dir.join("plate.gcode");
    let report = slice_plate(
        &SliceRequest {
            model: clean_path,
            config_dir: paths::config_dir(),
            machine_id: "3dls".to_string(),
            material_id: "pla".to_string(),
            preset: Preset::Draft,
            output: output.clone(),
            overrides: Overrides::default(),
            dispatch: false,
        },
        &parts,
        "two parts",
    )
    .unwrap();
    let repair = report.mesh_repair.as_ref().expect("plate repair report");
    assert!(repair.changed());
    assert!(repair.after.is_manifold());
    assert_eq!(report.model.triangles, 24);
    assert_eq!(report.open_chains, 0);
    let gcode = std::fs::read_to_string(&output).unwrap();
    assert!(gcode.contains("; objects: 2 (part_1, part_2)"));
    assert!(gcode.contains("M486 S0"));
    assert_clean_gcode(&gcode);
}

#[test]
fn split_components_separates_multi_body_mesh_and_packs_cleanly() {
    let mesh = offset_boxes_mesh(&[
        (0.0, 0.0, 10.0, 10.0, 10.0, 0.0),
        (30.0, 0.0, 15.0, 15.0, 15.0, 0.0),
    ]);
    let parts = slicebear_core::split_components(&mesh);
    assert_eq!(parts.len(), 2);
    assert_eq!(parts[0].triangles.len(), 12);
    assert_eq!(parts[1].triangles.len(), 12);
    let combined: Vec<_> = parts
        .iter()
        .flat_map(|part| part.triangles.clone())
        .collect();
    assert_eq!(combined, mesh.triangles);
    assert!(parts.iter().all(|part| part.diagnose().is_manifold()));
    assert!(parts.iter().all(|part| part.diagnose().components == 1));

    let machine = Machine::new(load_machine(&paths::config_file("3dls.toml")).unwrap()).unwrap();
    let named: Vec<(String, Mesh)> = parts
        .into_iter()
        .enumerate()
        .map(|(index, part)| (format!("part_{}", index + 1), part))
        .collect();
    let packed = pack_parts(named, &machine, 2.0, true).unwrap();
    assert_eq!(packed.len(), 2);
    assert_eq!(
        packed
            .iter()
            .map(|part| part.mesh.triangles.len())
            .sum::<usize>(),
        mesh.triangles.len()
    );
}

#[test]
fn planar_cut_halves_pack_and_slice_as_two_parts() {
    let mesh = offset_boxes_mesh(&[(0.0, 0.0, 20.0, 20.0, 20.0, 0.0)]);
    let plane = slicebear_core::planar_cut::CutPlane::z(10.0).unwrap();
    let options = slicebear_core::planar_cut::CutOptions {
        dowel_sockets: Some(slicebear_core::planar_cut::DowelSockets {
            count: 2,
            diameter_mm: 4.0,
            depth_mm: 6.0,
        }),
    };
    let (negative, positive) =
        slicebear_core::planar_cut::cut_mesh_with_options(&mesh, &plane, &options).unwrap();
    assert!(negative.diagnose().is_manifold());
    assert!(positive.diagnose().is_manifold());
    assert!(negative.diagnose().components == 1);
    assert!(positive.diagnose().components == 1);
    let machine = Machine::new(load_machine(&paths::config_file("3dls.toml")).unwrap()).unwrap();
    let parts = pack_parts(
        vec![
            ("lower".to_string(), negative),
            ("upper".to_string(), positive),
        ],
        &machine,
        2.0,
        true,
    )
    .unwrap();
    assert_eq!(parts.len(), 2);
    let dir = work_dir("planar-cut");
    let model = dir.join("cube20.stl");
    write_ascii_cube(&model, 20.0);
    let output = dir.join("cut.gcode");
    let report = slice_plate(
        &SliceRequest {
            model,
            config_dir: paths::config_dir(),
            machine_id: "3dls".to_string(),
            material_id: "pla".to_string(),
            preset: Preset::Draft,
            output: output.clone(),
            overrides: Overrides::default(),
            dispatch: false,
        },
        &parts,
        "two cut halves",
    )
    .unwrap();
    let expected_triangles: usize = parts.iter().map(|part| part.mesh.triangles.len()).sum();
    assert_eq!(report.model.triangles, expected_triangles);
    assert_eq!(report.open_chains, 0);
    let gcode = std::fs::read_to_string(&output).unwrap();
    assert!(gcode.contains("; objects: 2 (part_1, part_2)"));
    assert_clean_gcode(&gcode);
}

#[test]
fn machine_builder_rejects_a_mismatched_kinematics_pair() {
    let mut profile = load_machine(&paths::config_file("3dls.toml")).unwrap();
    profile.machine.kinematics = slicebear_core::config::Kinematics::Delta;
    assert!(Machine::new(profile).is_err());
}

#[test]
fn asa_slices_cleanly_on_bearpole_3dls_and_k1() {
    let dir = work_dir("asa-fleet");
    let model = dir.join("cube20.stl");
    write_ascii_cube(&model, 20.0);

    for machine_id in ["bearpole", "3dls", "k1"] {
        let output = dir.join(&format!("{machine_id}-asa.gcode"));
        let report = slice_file(
            &model,
            paths::config_dir(),
            machine_id,
            "asa",
            Preset::Functional,
            &output,
        )
        .unwrap_or_else(|error| panic!("{machine_id} ASA: {error}"));
        assert!(report.layers > 0, "{machine_id} ASA produced no layers");
        let gcode = std::fs::read_to_string(&output).unwrap();
        assert_clean_gcode(&gcode);
        assert!(
            gcode.contains("; TYPE:brim"),
            "{machine_id} ASA must emit auto-brim"
        );
        match machine_id {
            "k1" => {
                assert!(
                    gcode.contains("START_PRINT EXTRUDER_TEMP=265 BED_TEMP=100"),
                    "K1 ASA start macro mismatch"
                );
                assert!(gcode.contains("END_PRINT"), "K1 ASA end macro missing");
                assert!(
                    gcode.contains("M106 P2 S0 ; aux fan off for first layers"),
                    "K1 ASA must disable aux fan"
                );
                assert!(
                    gcode.contains("M106 P3 S0 ; chamber exhaust fan"),
                    "K1 ASA must hold exhaust fan off during print"
                );
                assert!(
                    gcode.contains("M106 P3 S204 ; post-print fume exhaust"),
                    "K1 ASA must vent fumes at print end"
                );
                assert!(
                    gcode.contains("; chamber target: 50 C (passive enclosure)"),
                    "K1 ASA must note passive chamber target"
                );
            }
            "bearpole" => {
                assert!(
                    gcode.contains("START_PRINT BED=100 EXTRUDER=265"),
                    "Bearpole ASA start macro mismatch"
                );
            }
            _ => {}
        }
    }
}

#[test]
fn mouse_ear_brim_draft_shield_heat_soak_and_xy_shrinkage_work() {
    let dir = work_dir("asa-features");
    let model = dir.join("box100.stl");
    write_ascii_box(&model, 100.0, 100.0, 1.0);
    let output = dir.join("out.gcode");
    let report = slice(&SliceRequest {
        model,
        config_dir: paths::config_dir(),
        machine_id: "k1".to_string(),
        material_id: "asa".to_string(),
        preset: Preset::Functional,
        output: output.clone(),
        overrides: Overrides {
            brim_type: Some("mouse_ears".to_string()),
            mouse_ear_radius_mm: Some(8.0),
            draft_shield: Some(true),
            heat_soak_min: Some(1.0),
            shrinkage_xy_pct: Some(0.6),
            ..Overrides::default()
        },
        dispatch: false,
    })
    .unwrap();
    assert!(report.layers > 1);
    let gcode = std::fs::read_to_string(&output).unwrap();
    assert_clean_gcode(&gcode);
    assert!(
        gcode.contains("G4 P60000 ; bed heat soak (1.0 min)"),
        "heat soak dwell missing"
    );
    assert!(gcode.contains("; TYPE:brim"), "mouse-ear brim missing");
    // Draft shield emits a skirt loop on every layer, not only Layer 0.
    let skirt_sections = gcode.lines().filter(|l| l.trim() == "; TYPE:skirt").count();
    assert_eq!(
        skirt_sections, report.layers,
        "draft shield must emit skirt on every layer"
    );
    // 100 mm scaled by 1 / (1 - 0.006) ≈ 100.604 mm (+/- 50.302 mm around center 110).
    let max_x = gcode
        .lines()
        .filter(|l| l.starts_with("G1 X") && l.contains(" E"))
        .filter_map(|l| {
            l.split_whitespace()
                .find_map(|w| w.strip_prefix('X').and_then(|v| v.parse::<f64>().ok()))
        })
        .fold(f64::NEG_INFINITY, f64::max);
    assert!(
        max_x > 160.0,
        "expected XY shrinkage scaling to push outer wall beyond 160 mm, got {max_x}"
    );
}

#[test]
fn snug_supports_slice_cleanly_end_to_end() {
    let dir = work_dir("snug-supports");
    let model = dir.join("bridge_t.stl");
    // Tall column with wide cantilevered roof starting at Z=4 mm.
    write_ascii_boxes(&model, &[(6.0, 10.0, 4.0, 0.0), (26.0, 10.0, 2.0, 4.0)]);
    let output = dir.join("snug.gcode");
    let report = slice(&SliceRequest {
        model,
        config_dir: paths::config_dir(),
        machine_id: "bearpole".to_string(),
        material_id: "pla_plus".to_string(),
        preset: Preset::Functional,
        output: output.clone(),
        overrides: Overrides {
            supports: Some(true),
            support_style: Some("snug".to_string()),
            support_build_plate_only: Some(true),
            ..Overrides::default()
        },
        dispatch: false,
    })
    .unwrap();
    assert!(report.layers > 5);
    let gcode = std::fs::read_to_string(&output).unwrap();
    assert_clean_gcode(&gcode);
    assert!(
        gcode.contains("; TYPE:support"),
        "snug supports must emit support toolpaths"
    );
}
