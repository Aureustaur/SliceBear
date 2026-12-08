//! UltiMaker Cura `.inst.cfg`, `.curaprofile`, `.def.json`, and `.3mf` parser.

use std::collections::BTreeMap;

use serde_json::{Map, Value};
use slicebear_core::config::{Firmware, Kinematics};

use crate::model::{
    classify_material_id, parse_bool_flag, parse_first_number, ImportWarning, ParsedInputs,
    RawMachine, RawMaterial, RawPrintProfile, SourceFormat,
};
use crate::parsers::ini::parse_ini;

pub fn parse_cura_cfg(text: &str, source_label: &str, out: &mut ParsedInputs) {
    let doc = parse_ini(text, false, false);
    let general = doc.find_section("general").map(|s| &s.entries);
    let metadata = doc.find_section("metadata").map(|s| &s.entries);
    let values = doc.find_section("values").map(|s| &s.entries);

    let name = general
        .and_then(|g| g.get("name"))
        .cloned()
        .unwrap_or_else(|| source_label.to_string());
    let profile_type = metadata
        .and_then(|m| m.get("type"))
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();

    let Some(vals) = values else {
        return;
    };

    if profile_type == "material" {
        out.materials.push(material_from_cura_map(&name, vals));
        return;
    }

    // Machine-like cfg or quality cfg
    if vals.contains_key("machine_width")
        || vals.contains_key("machine_height")
        || profile_type == "definition_changes"
        || profile_type == "machine"
    {
        out.machines
            .push(machine_from_cura_map(&name, vals, &mut out.warnings));
    }

    if vals.contains_key("layer_height")
        || vals.contains_key("speed_print")
        || vals.contains_key("infill_sparse_density")
        || profile_type == "quality_changes"
        || profile_type == "quality"
    {
        out.prints.push(print_from_cura_map(&name, vals));
    }

    // Quality/project cfg often includes material temperatures too
    if vals.contains_key("material_print_temperature")
        || vals.contains_key("material_bed_temperature")
    {
        out.materials.push(material_from_cura_map(&name, vals));
    }
}

pub fn parse_cura_def_json(text: &str, source_label: &str, out: &mut ParsedInputs) {
    let Ok(val) = serde_json::from_str::<Value>(text) else {
        out.warnings.push(ImportWarning::caution(
            source_label,
            "failed to parse Cura .def.json as JSON",
        ));
        return;
    };
    let Some(obj) = val.as_object() else {
        return;
    };
    let name = obj
        .get("name")
        .and_then(|v| v.as_str())
        .unwrap_or(source_label)
        .to_string();

    let mut flat = BTreeMap::new();
    if let Some(settings) = obj.get("settings").and_then(|v| v.as_object()) {
        flatten_cura_settings(settings, &mut flat);
    }
    if let Some(overrides) = obj.get("overrides").and_then(|v| v.as_object()) {
        flatten_cura_settings(overrides, &mut flat);
    }
    if !flat.is_empty() {
        out.machines
            .push(machine_from_cura_map(&name, &flat, &mut out.warnings));
        out.prints.push(print_from_cura_map(&name, &flat));
    }
}

pub fn parse_cura_archive(
    entries: &BTreeMap<String, Vec<u8>>,
    source_label: &str,
    out: &mut ParsedInputs,
) {
    for (name, bytes) in entries {
        if name.ends_with(".cfg") || name.ends_with(".inst.cfg") {
            let text = String::from_utf8_lossy(bytes);
            parse_cura_cfg(&text, &format!("{source_label}:{name}"), out);
        } else if name.ends_with(".def.json") {
            let text = String::from_utf8_lossy(bytes);
            parse_cura_def_json(&text, &format!("{source_label}:{name}"), out);
        }
    }
}

fn flatten_cura_settings(map: &Map<String, Value>, out: &mut BTreeMap<String, String>) {
    for (k, v) in map {
        if let Some(sub) = v.as_object() {
            if let Some(def) = sub.get("default_value") {
                match def {
                    Value::String(s) => {
                        out.insert(k.clone(), s.clone());
                    }
                    Value::Number(n) => {
                        out.insert(k.clone(), n.to_string());
                    }
                    Value::Bool(b) => {
                        out.insert(k.clone(), b.to_string());
                    }
                    _ => {}
                }
            }
            if let Some(children) = sub.get("children").and_then(|c| c.as_object()) {
                flatten_cura_settings(children, out);
            }
        }
    }
}

fn machine_from_cura_map(
    name: &str,
    vals: &BTreeMap<String, String>,
    warnings: &mut Vec<ImportWarning>,
) -> RawMachine {
    let mut m = RawMachine {
        source_name: name.to_string(),
        source_format: Some(SourceFormat::Cura),
        ..Default::default()
    };

    let shape = vals
        .get("machine_shape")
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();
    let w = vals
        .get("machine_width")
        .and_then(|v| parse_first_number(v));
    let d = vals
        .get("machine_depth")
        .and_then(|v| parse_first_number(v));
    if shape == "elliptic" {
        m.bed_is_circular = true;
        m.kinematics = Some(Kinematics::Delta);
        if let Some(diam) = w.or(d) {
            m.bed_radius_mm = Some(diam / 2.0);
        }
    } else {
        m.bed_is_circular = false;
        m.kinematics = Some(Kinematics::Cartesian);
        m.bed_x_mm = w;
        m.bed_y_mm = d;
    }

    m.max_z_mm = vals
        .get("machine_height")
        .and_then(|v| parse_first_number(v));
    m.nozzle_diameter_mm = vals
        .get("machine_nozzle_size")
        .and_then(|v| parse_first_number(v));
    m.filament_diameter_mm = vals
        .get("material_diameter")
        .and_then(|v| parse_first_number(v));
    m.max_speed_xy_mm_s = vals
        .get("machine_max_feedrate_x")
        .and_then(|v| parse_first_number(v));
    m.max_speed_z_mm_s = vals
        .get("machine_max_feedrate_z")
        .and_then(|v| parse_first_number(v));
    m.max_accel_mm_s2 = vals
        .get("machine_max_acceleration_x")
        .and_then(|v| parse_first_number(v));
    m.retract_length_mm = vals
        .get("retraction_amount")
        .and_then(|v| parse_first_number(v));
    m.retract_speed_mm_s = vals
        .get("retraction_speed")
        .and_then(|v| parse_first_number(v));
    m.retract_min_travel_mm = vals
        .get("retraction_min_travel")
        .and_then(|v| parse_first_number(v));
    if vals
        .get("retraction_hop_enabled")
        .and_then(|v| parse_bool_flag(v))
        == Some(true)
    {
        m.retract_lift_mm = vals
            .get("retraction_hop")
            .and_then(|v| parse_first_number(v));
    }

    if let Some(flavor) = vals
        .get("machine_gcode_flavor")
        .map(|s| s.to_ascii_lowercase())
    {
        if flavor.contains("klipper") {
            m.firmware = Some(Firmware::Klipper);
        } else if !flavor.is_empty() {
            m.firmware = Some(Firmware::Marlin);
        }
    }

    m.start_gcode = vals
        .get("machine_start_gcode")
        .cloned()
        .filter(|s| !s.trim().is_empty());
    m.end_gcode = vals
        .get("machine_end_gcode")
        .cloned()
        .filter(|s| !s.trim().is_empty());

    if m.bed_x_mm.is_none() && m.bed_radius_mm.is_none() {
        warnings.push(ImportWarning::info(
            name,
            "Cura profile lacked bed dimensions; defaulted to 220 x 220 mm",
        ));
    }
    m
}

fn print_from_cura_map(name: &str, vals: &BTreeMap<String, String>) -> RawPrintProfile {
    RawPrintProfile {
        name: name.to_string(),
        source_format: Some(SourceFormat::Cura),
        top_solid_layers: vals
            .get("top_layers")
            .and_then(|v| parse_first_number(v))
            .map(|v| v.round() as u32),
        bottom_solid_layers: vals
            .get("bottom_layers")
            .and_then(|v| parse_first_number(v))
            .map(|v| v.round() as u32),
        infill_density_pct: vals
            .get("infill_sparse_density")
            .and_then(|v| parse_first_number(v)),
        infill_pattern: vals.get("infill_pattern").cloned(),
        infill_overlap_pct: vals
            .get("infill_overlap")
            .and_then(|v| parse_first_number(v)),
        perimeter_mm_s: vals
            .get("speed_wall")
            .or_else(|| vals.get("speed_wall_x"))
            .or_else(|| vals.get("speed_print"))
            .and_then(|v| parse_first_number(v)),
        external_perimeter_mm_s: vals.get("speed_wall_0").and_then(|v| parse_first_number(v)),
        infill_mm_s: vals
            .get("speed_infill")
            .or_else(|| vals.get("speed_print"))
            .and_then(|v| parse_first_number(v)),
        solid_infill_mm_s: vals
            .get("speed_topbottom")
            .and_then(|v| parse_first_number(v)),
        first_layer_mm_s: vals
            .get("speed_layer_0")
            .and_then(|v| parse_first_number(v)),
        max_print_speed_mm_s: vals.get("speed_print").and_then(|v| parse_first_number(v)),
        travel_speed_mm_s: vals.get("speed_travel").and_then(|v| parse_first_number(v)),
        extrusion_width_mm: vals.get("line_width").and_then(|v| parse_first_number(v)),
        first_layer_height_mm: vals
            .get("layer_height_0")
            .and_then(|v| parse_first_number(v)),
        layer_height_mm: vals.get("layer_height").and_then(|v| parse_first_number(v)),
        perimeters: vals
            .get("wall_line_count")
            .and_then(|v| parse_first_number(v))
            .map(|v| v.round() as u32),
        ..Default::default()
    }
}

fn material_from_cura_map(name: &str, vals: &BTreeMap<String, String>) -> RawMaterial {
    let ftype = vals
        .get("material_type")
        .or_else(|| vals.get("material"))
        .cloned();
    let (canonical_id, display_name) = classify_material_id(name, ftype.as_deref());

    RawMaterial {
        source_name: name.to_string(),
        canonical_id,
        display_name,
        source_format: Some(SourceFormat::Cura),
        nozzle_temp_c: vals
            .get("material_print_temperature")
            .and_then(|v| parse_first_number(v)),
        first_layer_nozzle_temp_c: vals
            .get("material_print_temperature_layer_0")
            .and_then(|v| parse_first_number(v)),
        bed_temp_c: vals
            .get("material_bed_temperature")
            .and_then(|v| parse_first_number(v)),
        first_layer_bed_temp_c: vals
            .get("material_bed_temperature_layer_0")
            .and_then(|v| parse_first_number(v)),
        fan_min_pct: vals
            .get("cool_fan_speed_min")
            .or_else(|| vals.get("cool_fan_speed"))
            .and_then(|v| parse_first_number(v)),
        fan_max_pct: vals
            .get("cool_fan_speed_max")
            .or_else(|| vals.get("cool_fan_speed"))
            .and_then(|v| parse_first_number(v)),
        retract_override_mm: vals
            .get("retraction_amount")
            .and_then(|v| parse_first_number(v)),
        filament_type: ftype,
        ..Default::default()
    }
}
