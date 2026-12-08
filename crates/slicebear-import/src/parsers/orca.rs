//! OrcaSlicer / Bambu Studio `.json`, `.orca_printer`, `.bbsflmt`, and `.3mf` parser.

use std::collections::BTreeMap;

use serde_json::{Map, Value};
use slicebear_core::config::{Firmware, Kinematics};

use crate::model::{
    classify_material_id, is_secret_key, parse_abs_or_pct, parse_bool_flag, parse_first_number,
    ImportWarning, ParsedInputs, RawMachine, RawMaterial, RawPrintProfile, SourceFormat,
};
use crate::parsers::prusaslicer::parse_bed_shape;

/// Parse a collection of Orca/Bambu JSON documents together so `"inherits"` chains
/// resolve across files in the same directory or archive.
pub fn parse_orca_json_batch(docs: &[(String, Value)], out: &mut ParsedInputs) {
    let mut by_name: BTreeMap<String, &Map<String, Value>> = BTreeMap::new();
    for (label, val) in docs {
        if let Some(obj) = val.as_object() {
            let name = json_str(obj, "name").unwrap_or_else(|| label.clone());
            by_name.insert(name, obj);
        }
    }

    for (label, val) in docs {
        let Some(obj) = val.as_object() else {
            continue;
        };
        // Skip abstract base templates unless it is the only file supplied
        if json_str(obj, "instantiation").as_deref() == Some("false") && docs.len() > 1 {
            continue;
        }
        let resolved = resolve_json_inherits(obj, &by_name);
        let name = json_str(&resolved, "name").unwrap_or_else(|| label.clone());
        let ptype = json_str(&resolved, "type")
            .unwrap_or_default()
            .to_ascii_lowercase();

        match ptype.as_str() {
            "machine" | "printer" => {
                out.machines
                    .push(machine_from_json(&name, &resolved, &mut out.warnings));
            }
            "process" | "print" => {
                out.prints.push(print_from_json(&name, &resolved));
            }
            "filament" => {
                out.materials.push(material_from_json(&name, &resolved));
            }
            _ => {
                // Combined project_settings.config (contains machine + process + filament keys)
                if resolved.contains_key("printable_area")
                    || resolved.contains_key("nozzle_diameter")
                {
                    out.machines
                        .push(machine_from_json(&name, &resolved, &mut out.warnings));
                }
                if resolved.contains_key("layer_height") || resolved.contains_key("wall_loops") {
                    out.prints.push(print_from_json(&name, &resolved));
                }
                if resolved.contains_key("nozzle_temperature")
                    || resolved.contains_key("filament_type")
                {
                    out.materials.push(material_from_json(&name, &resolved));
                }
            }
        }
    }
}

pub fn parse_orca_archive(
    entries: &BTreeMap<String, Vec<u8>>,
    source_label: &str,
    out: &mut ParsedInputs,
) {
    let mut docs = Vec::new();
    for (name, bytes) in entries {
        let is_orca_json = name.ends_with(".json")
            || name == "Metadata/project_settings.config"
            || name.ends_with(".config");
        if !is_orca_json {
            continue;
        }
        if let Ok(val) = serde_json::from_slice::<Value>(bytes) {
            let label = format!("{source_label}:{name}");
            docs.push((label, val));
        }
    }
    parse_orca_json_batch(&docs, out);
}

fn resolve_json_inherits(
    obj: &Map<String, Value>,
    by_name: &BTreeMap<String, &Map<String, Value>>,
) -> Map<String, Value> {
    let mut visited = Vec::new();
    resolve_json_recursive(obj, by_name, &mut visited)
}

fn resolve_json_recursive(
    obj: &Map<String, Value>,
    by_name: &BTreeMap<String, &Map<String, Value>>,
    visited: &mut Vec<String>,
) -> Map<String, Value> {
    let name = json_str(obj, "name").unwrap_or_default();
    if !name.is_empty() {
        if visited.contains(&name) {
            return Map::new();
        }
        visited.push(name);
    }

    let mut out = Map::new();
    if let Some(parent_name) = json_str(obj, "inherits") {
        if let Some(parent) = by_name.get(&parent_name) {
            out.extend(resolve_json_recursive(parent, by_name, visited));
        }
    }
    for (k, v) in obj {
        if k != "inherits" && !is_secret_key(k) {
            out.insert(k.clone(), v.clone());
        }
    }
    out
}

fn json_str(obj: &Map<String, Value>, key: &str) -> Option<String> {
    match obj.get(key)? {
        Value::String(s) => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        Value::Bool(b) => Some(b.to_string()),
        Value::Array(arr) => arr.first().and_then(|v| match v {
            Value::String(s) => Some(s.clone()),
            Value::Number(n) => Some(n.to_string()),
            Value::Bool(b) => Some(b.to_string()),
            _ => None,
        }),
        _ => None,
    }
}

fn json_f64(obj: &Map<String, Value>, key: &str) -> Option<f64> {
    json_str(obj, key).and_then(|s| parse_first_number(&s))
}

fn machine_from_json(
    name: &str,
    obj: &Map<String, Value>,
    warnings: &mut Vec<ImportWarning>,
) -> RawMachine {
    let mut m = RawMachine {
        source_name: name.to_string(),
        source_format: Some(SourceFormat::OrcaSlicer),
        ..Default::default()
    };

    if let Some(flavor) = json_str(obj, "gcode_flavor").map(|s| s.to_ascii_lowercase()) {
        if flavor.contains("klipper") {
            m.firmware = Some(Firmware::Klipper);
        } else if !flavor.is_empty() {
            m.firmware = Some(Firmware::Marlin);
        }
    }

    if let Some(Value::Array(pts)) = obj.get("printable_area") {
        let joined: Vec<String> = pts
            .iter()
            .filter_map(|v| v.as_str().map(str::to_string))
            .collect();
        if !joined.is_empty() {
            parse_bed_shape(&joined.join(","), &mut m, warnings, name);
        }
    } else if let Some(s) = json_str(obj, "printable_area") {
        parse_bed_shape(&s, &mut m, warnings, name);
    }

    m.max_z_mm = json_f64(obj, "printable_height");
    m.nozzle_diameter_mm = json_f64(obj, "nozzle_diameter");
    m.filament_diameter_mm = json_f64(obj, "filament_diameter");
    m.min_layer_height_mm = json_f64(obj, "min_layer_height");
    m.max_layer_height_mm = json_f64(obj, "max_layer_height");

    m.max_speed_xy_mm_s = json_f64(obj, "machine_max_speed_x");
    m.max_speed_z_mm_s = json_f64(obj, "machine_max_speed_z");
    m.max_accel_mm_s2 = json_f64(obj, "machine_max_acceleration_extruding")
        .or_else(|| json_f64(obj, "machine_max_acceleration_x"));
    m.retract_lift_mm = json_f64(obj, "z_hop");
    m.retract_length_mm = json_f64(obj, "retraction_length");
    m.retract_speed_mm_s = json_f64(obj, "retraction_speed");
    m.retract_min_travel_mm = json_f64(obj, "retraction_minimum_travel");
    m.start_gcode = json_str(obj, "machine_start_gcode").filter(|s| !s.trim().is_empty());
    m.end_gcode = json_str(obj, "machine_end_gcode").filter(|s| !s.trim().is_empty());
    m.network_host = json_str(obj, "print_host").filter(|s| !s.trim().is_empty());
    m.network_protocol = json_str(obj, "host_type").filter(|s| !s.trim().is_empty());
    m.default_print_profile = json_str(obj, "default_print_profile");

    // Bambu / CoreXY machines with square printable_area default to Cartesian
    if m.kinematics.is_none() && m.bed_x_mm.is_some() {
        m.kinematics = Some(Kinematics::Cartesian);
    }

    m
}

fn print_from_json(name: &str, obj: &Map<String, Value>) -> RawPrintProfile {
    let (ext_w, ext_w_pct) = json_str(obj, "line_width")
        .map(|s| parse_abs_or_pct(&s))
        .unwrap_or((None, None));
    let (fl_ext_w, fl_ext_w_pct) = json_str(obj, "initial_layer_line_width")
        .map(|s| parse_abs_or_pct(&s))
        .unwrap_or((None, None));
    let (fl_h, fl_h_pct) = json_str(obj, "initial_layer_print_height")
        .map(|s| parse_abs_or_pct(&s))
        .unwrap_or((None, None));

    let compat = obj
        .get("compatible_printers")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|x| x.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default();

    RawPrintProfile {
        name: name.to_string(),
        source_format: Some(SourceFormat::OrcaSlicer),
        compatible_printers: compat,
        top_solid_layers: json_f64(obj, "top_shell_layers").map(|v| v.round() as u32),
        bottom_solid_layers: json_f64(obj, "bottom_shell_layers").map(|v| v.round() as u32),
        infill_density_pct: json_f64(obj, "sparse_infill_density"),
        infill_pattern: json_str(obj, "sparse_infill_pattern").filter(|s| !s.is_empty()),
        infill_overlap_pct: json_f64(obj, "infill_wall_overlap"),
        perimeter_mm_s: json_f64(obj, "inner_wall_speed"),
        external_perimeter_mm_s: json_f64(obj, "outer_wall_speed"),
        external_perimeter_pct: None,
        infill_mm_s: json_f64(obj, "sparse_infill_speed"),
        solid_infill_mm_s: json_f64(obj, "internal_solid_infill_speed")
            .or_else(|| json_f64(obj, "top_surface_speed")),
        solid_infill_pct: None,
        first_layer_mm_s: json_f64(obj, "initial_layer_speed"),
        first_layer_pct: None,
        max_print_speed_mm_s: json_f64(obj, "default_acceleration")
            .map(|_| 200.0)
            .or(None),
        travel_speed_mm_s: json_f64(obj, "travel_speed"),
        retract_on_crossing_only: json_str(obj, "reduce_crossing_wall")
            .and_then(|s| parse_bool_flag(&s)),
        retract_min_travel_mm: json_f64(obj, "retraction_minimum_travel"),
        extrusion_width_mm: ext_w,
        extrusion_width_pct: ext_w_pct,
        first_layer_extrusion_width_mm: fl_ext_w,
        first_layer_extrusion_width_pct: fl_ext_w_pct,
        first_layer_height_mm: fl_h,
        first_layer_height_pct: fl_h_pct,
        layer_height_mm: json_f64(obj, "layer_height"),
        perimeters: json_f64(obj, "wall_loops").map(|v| v.round() as u32),
        max_volumetric_flow_mm3_s: None,
    }
}

fn material_from_json(name: &str, obj: &Map<String, Value>) -> RawMaterial {
    let filament_type = json_str(obj, "filament_type").filter(|s| !s.is_empty());
    let (canonical_id, display_name) = classify_material_id(name, filament_type.as_deref());

    let compat = obj
        .get("compatible_printers")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|x| x.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default();

    let bed = json_f64(obj, "hot_plate_temp")
        .or_else(|| json_f64(obj, "textured_plate_temp"))
        .or_else(|| json_f64(obj, "bed_temperature"));
    let bed_l1 = json_f64(obj, "hot_plate_temp_initial_layer")
        .or_else(|| json_f64(obj, "textured_plate_temp_initial_layer"))
        .or(bed);

    RawMaterial {
        source_name: name.to_string(),
        canonical_id,
        display_name,
        source_format: Some(SourceFormat::OrcaSlicer),
        compatible_printers: compat,
        nozzle_temp_c: json_f64(obj, "nozzle_temperature"),
        first_layer_nozzle_temp_c: json_f64(obj, "nozzle_temperature_initial_layer"),
        bed_temp_c: bed,
        first_layer_bed_temp_c: bed_l1,
        max_volumetric_flow_mm3_s: json_f64(obj, "filament_max_volumetric_speed")
            .filter(|&v| v > 0.0),
        fan_min_pct: json_f64(obj, "fan_min_speed"),
        fan_max_pct: json_f64(obj, "fan_max_speed"),
        bridge_fan_pct: json_f64(obj, "overhang_fan_speed"),
        disable_fan_first_layers: json_f64(obj, "close_fan_the_first_x_layers")
            .map(|v| v.round() as u32),
        full_fan_speed_layer: json_f64(obj, "full_fan_speed_layer").map(|v| v.round() as u32),
        retract_multiplier: None,
        retract_override_mm: json_f64(obj, "filament_retraction_length"),
        avoid_crossing_perimeters: None,
        preferred_infill: None,
        support_z_gap_mm: None,
        auto_brim_mm: None,
        first_layer_z_offset_mm: None,
        filament_type,
    }
}
