//! PrusaSlicer / SuperSlicer / Slic3r `.ini` and `.3mf` parser.

use std::collections::BTreeMap;

use slicebear_core::config::{Firmware, Kinematics};

use crate::model::{
    classify_material_id, is_secret_key, parse_abs_or_pct, parse_bool_flag, parse_first_number,
    ImportWarning, ParsedInputs, RawMachine, RawMaterial, RawPrintProfile, SourceFormat,
};
use crate::parsers::ini::{parse_ini, IniSection};

#[derive(Debug, Clone)]
struct PhysicalPrinter {
    name: String,
    preset_names: Vec<String>,
    host_type: Option<String>,
    print_host: Option<String>,
    saw_secret: bool,
}

pub fn parse_prusaslicer_ini(text: &str, source_label: &str, out: &mut ParsedInputs) {
    let doc = parse_ini(text, false, false);

    // Flat single-profile `.ini` or `.3mf` `Slic3r_PE.config` (all keys in root)
    if doc.sections.is_empty() && !doc.root.is_empty() {
        let mut machine = machine_from_map(
            source_label,
            &doc.root,
            SourceFormat::PrusaSlicer,
            &mut out.warnings,
        );
        machine.default_print_profile = Some(source_label.to_string());
        out.machines.push(machine);

        let print = print_from_map(source_label, &doc.root, SourceFormat::PrusaSlicer);
        out.prints.push(print);

        let material = material_from_map(
            source_label,
            &doc.root,
            SourceFormat::PrusaSlicer,
            &mut out.warnings,
        );
        out.materials.push(material);
        return;
    }

    // Index all sections by full name for `inherits` resolution
    let by_name: BTreeMap<String, &IniSection> =
        doc.sections.iter().map(|s| (s.name.clone(), s)).collect();

    let mut physicals = Vec::new();
    for sec in &doc.sections {
        if let Some(name) = sec.name.strip_prefix("physical_printer:") {
            let mut merged = resolve_inherits(sec, &by_name);
            let saw_secret = redact_secrets(&mut merged);
            if saw_secret {
                out.warnings.push(ImportWarning::info(
                    format!("physical_printer:{name}"),
                    "omitted API key/password from imported profile; configure credentials via environment variables",
                ));
            }
            let presets = merged
                .get("preset_names")
                .or_else(|| merged.get("preset_name"))
                .map(|v| {
                    v.split(';')
                        .map(|s| s.trim().trim_matches('"'))
                        .filter(|s| !s.is_empty())
                        .map(str::to_string)
                        .collect()
                })
                .unwrap_or_default();
            physicals.push(PhysicalPrinter {
                name: name.trim().to_string(),
                preset_names: presets,
                host_type: merged.get("host_type").cloned().filter(|s| !s.is_empty()),
                print_host: merged.get("print_host").cloned().filter(|s| !s.is_empty()),
                saw_secret,
            });
        }
    }

    for sec in &doc.sections {
        if let Some(name) = sec.name.strip_prefix("printer:") {
            let mut merged = resolve_inherits(sec, &by_name);
            let saw_secret = redact_secrets(&mut merged);
            let mut machine = machine_from_map(
                name.trim(),
                &merged,
                SourceFormat::PrusaSlicer,
                &mut out.warnings,
            );
            machine.saw_secret_key |= saw_secret;

            // Attach matching physical_printer host/protocol if present
            if let Some(phys) = physicals.iter().find(|p| {
                p.preset_names
                    .iter()
                    .any(|preset| preset.eq_ignore_ascii_case(name.trim()))
            }) {
                machine.network_protocol = phys.host_type.clone();
                machine.network_host = phys.print_host.clone();
                machine.saw_secret_key |= phys.saw_secret;
                if !phys.name.is_empty() {
                    machine.source_name = format!("{} ({})", phys.name, name.trim());
                }
            }
            out.machines.push(machine);
        } else if let Some(name) = sec.name.strip_prefix("print:") {
            let merged = resolve_inherits(sec, &by_name);
            out.prints.push(print_from_map(
                name.trim(),
                &merged,
                SourceFormat::PrusaSlicer,
            ));
        } else if let Some(name) = sec.name.strip_prefix("filament:") {
            let merged = resolve_inherits(sec, &by_name);
            out.materials.push(material_from_map(
                name.trim(),
                &merged,
                SourceFormat::PrusaSlicer,
                &mut out.warnings,
            ));
        }
    }
}

pub fn parse_prusaslicer_3mf(
    entries: &BTreeMap<String, Vec<u8>>,
    source_label: &str,
    out: &mut ParsedInputs,
) {
    for candidate in [
        "Metadata/Slic3r_PE.config",
        "Metadata/PrusaSlicer.config",
        "Metadata/SuperSlicer.config",
    ] {
        if let Some(bytes) = entries.get(candidate) {
            let text = String::from_utf8_lossy(bytes);
            // `.config` inside Prusa 3MF uses `; key = value` lines! Strip leading `; `
            let normalized = text
                .lines()
                .map(|l| l.strip_prefix("; ").unwrap_or(l))
                .collect::<Vec<_>>()
                .join("\n");
            parse_prusaslicer_ini(&normalized, source_label, out);
        }
    }
}

fn resolve_inherits(
    sec: &IniSection,
    by_name: &BTreeMap<String, &IniSection>,
) -> BTreeMap<String, String> {
    let mut visited = Vec::new();
    resolve_recursive(sec, by_name, &mut visited)
}

fn resolve_recursive(
    sec: &IniSection,
    by_name: &BTreeMap<String, &IniSection>,
    visited: &mut Vec<String>,
) -> BTreeMap<String, String> {
    if visited.contains(&sec.name) {
        return BTreeMap::new();
    }
    visited.push(sec.name.clone());

    let category = sec.name.split(':').next().unwrap_or("");
    let mut map = BTreeMap::new();
    if let Some(parent_raw) = sec.entries.get("inherits") {
        for parent_name in parent_raw
            .split(';')
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            let full = if parent_name.contains(':') {
                parent_name.to_string()
            } else {
                format!("{category}:{parent_name}")
            };
            if let Some(parent) = by_name.get(&full) {
                map.extend(resolve_recursive(parent, by_name, visited));
            }
        }
    }
    for (k, v) in &sec.entries {
        if k != "inherits" && (!v.is_empty() || !map.contains_key(k)) {
            map.insert(k.clone(), v.clone());
        }
    }
    map
}

fn redact_secrets(map: &mut BTreeMap<String, String>) -> bool {
    let secret_keys: Vec<String> = map.keys().filter(|k| is_secret_key(k)).cloned().collect();
    let mut saw = false;
    for k in secret_keys {
        if map.get(&k).is_some_and(|v| !v.trim().is_empty()) {
            saw = true;
        }
        map.remove(&k);
    }
    saw
}

fn machine_from_map(
    name: &str,
    map: &BTreeMap<String, String>,
    format: SourceFormat,
    warnings: &mut Vec<ImportWarning>,
) -> RawMachine {
    let mut m = RawMachine {
        source_name: name.to_string(),
        source_format: Some(format),
        ..Default::default()
    };

    if let Some(flavor) = map.get("gcode_flavor").map(|s| s.to_ascii_lowercase()) {
        if flavor.contains("klipper") {
            m.firmware = Some(Firmware::Klipper);
        } else if !flavor.is_empty() {
            m.firmware = Some(Firmware::Marlin);
        }
    }

    if let Some(shape_str) = map.get("bed_shape") {
        parse_bed_shape(shape_str, &mut m, warnings, name);
    }

    m.max_z_mm = map
        .get("max_print_height")
        .and_then(|v| parse_first_number(v));
    m.nozzle_diameter_mm = map
        .get("nozzle_diameter")
        .and_then(|v| parse_first_number(v));
    m.filament_diameter_mm = map
        .get("filament_diameter")
        .and_then(|v| parse_first_number(v));
    m.min_layer_height_mm = map
        .get("min_layer_height")
        .and_then(|v| parse_first_number(v));
    m.max_layer_height_mm = map
        .get("max_layer_height")
        .and_then(|v| parse_first_number(v));

    m.max_speed_xy_mm_s = map
        .get("machine_max_feedrate_x")
        .and_then(|v| parse_first_number(v));
    m.max_speed_z_mm_s = map
        .get("machine_max_feedrate_z")
        .and_then(|v| parse_first_number(v));
    m.max_accel_mm_s2 = map
        .get("machine_max_acceleration_extruding")
        .or_else(|| map.get("machine_max_acceleration_x"))
        .and_then(|v| parse_first_number(v));
    m.retract_lift_mm = map.get("retract_lift").and_then(|v| parse_first_number(v));
    m.retract_length_mm = map
        .get("retract_length")
        .and_then(|v| parse_first_number(v));
    m.retract_speed_mm_s = map.get("retract_speed").and_then(|v| parse_first_number(v));
    m.retract_min_travel_mm = map
        .get("retract_before_travel")
        .and_then(|v| parse_first_number(v));

    if let Some(v) = map.get("host_type").filter(|s| !s.is_empty()) {
        m.network_protocol = Some(v.clone());
    }
    if let Some(v) = map.get("print_host").filter(|s| !s.is_empty()) {
        m.network_host = Some(v.clone());
    }

    m.start_gcode = map
        .get("start_gcode")
        .cloned()
        .filter(|s| !s.trim().is_empty());
    m.end_gcode = map
        .get("end_gcode")
        .cloned()
        .filter(|s| !s.trim().is_empty());
    m.default_print_profile = map
        .get("default_print_profile")
        .cloned()
        .filter(|s| !s.trim().is_empty());

    m
}

fn print_from_map(
    name: &str,
    map: &BTreeMap<String, String>,
    format: SourceFormat,
) -> RawPrintProfile {
    let (ext_w, ext_w_pct) = map
        .get("extrusion_width")
        .map(|s| parse_abs_or_pct(s))
        .unwrap_or((None, None));
    let (fl_ext_w, fl_ext_w_pct) = map
        .get("first_layer_extrusion_width")
        .map(|s| parse_abs_or_pct(s))
        .unwrap_or((None, None));
    let (fl_h, fl_h_pct) = map
        .get("first_layer_height")
        .map(|s| parse_abs_or_pct(s))
        .unwrap_or((None, None));
    let (ext_p_spd, ext_p_pct) = map
        .get("external_perimeter_speed")
        .map(|s| parse_abs_or_pct(s))
        .unwrap_or((None, None));
    let (sol_spd, sol_pct) = map
        .get("solid_infill_speed")
        .map(|s| parse_abs_or_pct(s))
        .unwrap_or((None, None));
    let (fl_spd, fl_pct) = map
        .get("first_layer_speed")
        .map(|s| parse_abs_or_pct(s))
        .unwrap_or((None, None));

    let compat = map
        .get("compatible_printers")
        .map(|s| {
            s.split(';')
                .map(|item| item.trim().trim_matches('"').to_string())
                .filter(|item| !item.is_empty())
                .collect()
        })
        .unwrap_or_default();

    RawPrintProfile {
        name: name.to_string(),
        source_format: Some(format),
        compatible_printers: compat,
        top_solid_layers: map
            .get("top_solid_layers")
            .and_then(|v| parse_first_number(v))
            .map(|v| v.round() as u32),
        bottom_solid_layers: map
            .get("bottom_solid_layers")
            .and_then(|v| parse_first_number(v))
            .map(|v| v.round() as u32),
        infill_density_pct: map.get("fill_density").and_then(|v| parse_first_number(v)),
        infill_pattern: map
            .get("fill_pattern")
            .cloned()
            .filter(|s| !s.trim().is_empty()),
        infill_overlap_pct: map
            .get("infill_overlap")
            .and_then(|v| parse_first_number(v)),
        perimeter_mm_s: map
            .get("perimeter_speed")
            .and_then(|v| parse_first_number(v)),
        external_perimeter_mm_s: ext_p_spd,
        external_perimeter_pct: ext_p_pct,
        infill_mm_s: map.get("infill_speed").and_then(|v| parse_first_number(v)),
        solid_infill_mm_s: sol_spd,
        solid_infill_pct: sol_pct,
        first_layer_mm_s: fl_spd,
        first_layer_pct: fl_pct,
        max_print_speed_mm_s: map
            .get("max_print_speed")
            .and_then(|v| parse_first_number(v)),
        travel_speed_mm_s: map.get("travel_speed").and_then(|v| parse_first_number(v)),
        retract_on_crossing_only: map
            .get("only_retract_when_crossing_perimeters")
            .and_then(|v| parse_bool_flag(v)),
        retract_min_travel_mm: map
            .get("retract_before_travel")
            .and_then(|v| parse_first_number(v)),
        extrusion_width_mm: ext_w,
        extrusion_width_pct: ext_w_pct,
        first_layer_extrusion_width_mm: fl_ext_w,
        first_layer_extrusion_width_pct: fl_ext_w_pct,
        first_layer_height_mm: fl_h,
        first_layer_height_pct: fl_h_pct,
        layer_height_mm: map.get("layer_height").and_then(|v| parse_first_number(v)),
        perimeters: map
            .get("perimeters")
            .and_then(|v| parse_first_number(v))
            .map(|v| v.round() as u32),
        max_volumetric_flow_mm3_s: map
            .get("max_volumetric_speed")
            .and_then(|v| parse_first_number(v))
            .filter(|&v| v > 0.0),
    }
}

fn material_from_map(
    name: &str,
    map: &BTreeMap<String, String>,
    format: SourceFormat,
    warnings: &mut Vec<ImportWarning>,
) -> RawMaterial {
    let filament_type = map.get("filament_type").cloned().filter(|s| !s.is_empty());
    let (canonical_id, display_name) = classify_material_id(name, filament_type.as_deref());

    let compat = map
        .get("compatible_printers")
        .map(|s| {
            s.split(';')
                .map(|item| item.trim().trim_matches('"').to_string())
                .filter(|item| !item.is_empty())
                .collect()
        })
        .unwrap_or_default();

    // `cooling = 0` switches off PrusaSlicer's automatic fan modulation. With
    // `fan_always_on = 0` the fan never runs, so the stored band is dead data: import no
    // fan, which is what the vendor print does. With `fan_always_on = 1` the fan runs at
    // the minimum, so the band is real. A kept band can differ from the shipped material
    // (Lion PETG says 30-100 %), so warn when the fan is always on.
    let cooling_off = map.get("cooling").and_then(|v| parse_bool_flag(v)) == Some(false);
    let fan_always_on = map.get("fan_always_on").and_then(|v| parse_bool_flag(v)) == Some(true);
    let no_part_fan = cooling_off && !fan_always_on;
    let (fan_min, fan_max) = if no_part_fan {
        (Some(0.0), Some(0.0))
    } else {
        (
            map.get("min_fan_speed").and_then(|v| parse_first_number(v)),
            map.get("max_fan_speed").and_then(|v| parse_first_number(v)),
        )
    };
    if cooling_off && fan_always_on {
        let band = match (fan_min, fan_max) {
            (Some(min), Some(max)) if (min - max).abs() < 1e-9 => Some(format!("{min} %")),
            (Some(min), Some(max)) => Some(format!("{min}-{max} %")),
            (Some(min), None) => Some(format!("{min} % minimum")),
            (None, Some(max)) => Some(format!("{max} % maximum")),
            (None, None) => None,
        };
        if let Some(band) = band {
            warnings.push(ImportWarning::caution(
                name,
                format!(
                    "cooling is off in the vendor profile, but its fan band {band} was kept; \
                     check it before printing"
                ),
            ));
        }
    }

    RawMaterial {
        source_name: name.to_string(),
        canonical_id,
        display_name,
        source_format: Some(format),
        compatible_printers: compat,
        nozzle_temp_c: map.get("temperature").and_then(|v| parse_first_number(v)),
        first_layer_nozzle_temp_c: map
            .get("first_layer_temperature")
            .and_then(|v| parse_first_number(v)),
        bed_temp_c: map
            .get("bed_temperature")
            .and_then(|v| parse_first_number(v)),
        first_layer_bed_temp_c: map
            .get("first_layer_bed_temperature")
            .and_then(|v| parse_first_number(v)),
        max_volumetric_flow_mm3_s: map
            .get("filament_max_volumetric_speed")
            .and_then(|v| parse_first_number(v))
            .filter(|&v| v > 0.0),
        fan_min_pct: fan_min,
        fan_max_pct: fan_max,
        // PrusaSlicer writes `bridge_fan_speed = 0` for "no separate bridge speed", not for
        // "blow no air at a bridge". Leave it unset so the importer uses the fan maximum.
        // A profile with no part fan also gets no bridge burst; its maximum is 0.
        bridge_fan_pct: if no_part_fan {
            None
        } else {
            map.get("bridge_fan_speed")
                .and_then(|v| parse_first_number(v))
                .filter(|&v| v > 0.0)
        },
        disable_fan_first_layers: map
            .get("disable_fan_first_layers")
            .and_then(|v| parse_first_number(v))
            .map(|v| v.round() as u32),
        full_fan_speed_layer: map
            .get("full_fan_speed_layer")
            .and_then(|v| parse_first_number(v))
            .map(|v| v.round() as u32),
        retract_override_mm: map
            .get("filament_retract_length")
            .and_then(|v| parse_first_number(v)),
        retract_multiplier: None,
        avoid_crossing_perimeters: map
            .get("only_retract_when_crossing_perimeters")
            .and_then(|v| parse_bool_flag(v)),
        preferred_infill: None,
        support_z_gap_mm: None,
        auto_brim_mm: None,
        first_layer_z_offset_mm: None,
        filament_type,
    }
}

pub fn parse_bed_shape(
    raw: &str,
    machine: &mut RawMachine,
    warnings: &mut Vec<ImportWarning>,
    scope: &str,
) {
    let mut pts = Vec::new();
    for pair in raw.split(',').map(str::trim).filter(|s| !s.is_empty()) {
        if let Some((xs, ys)) = pair.split_once('x') {
            if let (Ok(x), Ok(y)) = (xs.trim().parse::<f64>(), ys.trim().parse::<f64>()) {
                if x.is_finite() && y.is_finite() {
                    pts.push((x, y));
                }
            }
        }
    }
    if pts.is_empty() {
        return;
    }

    let min_x = pts.iter().map(|p| p.0).fold(f64::INFINITY, f64::min);
    let max_x = pts.iter().map(|p| p.0).fold(f64::NEG_INFINITY, f64::max);
    let min_y = pts.iter().map(|p| p.1).fold(f64::INFINITY, f64::min);
    let max_y = pts.iter().map(|p| p.1).fold(f64::NEG_INFINITY, f64::max);

    // A circular delta plate has >= 16 points centered around (0, 0) with negative extents.
    if pts.len() >= 16 && min_x < -1.0 && min_y < -1.0 {
        let radius = pts
            .iter()
            .map(|(x, y)| (x * x + y * y).sqrt())
            .fold(0.0_f64, f64::max);
        machine.bed_is_circular = true;
        machine.bed_radius_mm = Some((radius * 1000.0).round() / 1000.0);
        machine.kinematics = Some(Kinematics::Delta);
    } else if pts.len() >= 4 {
        machine.bed_is_circular = false;
        machine.bed_x_mm = Some((max_x - min_x).abs());
        machine.bed_y_mm = Some((max_y - min_y).abs());
        machine.kinematics = Some(Kinematics::Cartesian);
    } else {
        warnings.push(ImportWarning::caution(
            scope,
            format!("unrecognized bed_shape '{raw}'; using default Cartesian dimensions"),
        ));
    }
}
