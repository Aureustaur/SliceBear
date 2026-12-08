//! Simplify3D `.fff` XML profile parser (lightweight tag extraction, zero XML crate deps).

use slicebear_core::config::{Firmware, Kinematics};

use crate::model::{
    classify_material_id, parse_first_number, ImportWarning, ParsedInputs, RawMachine, RawMaterial,
    RawPrintProfile, SourceFormat,
};

pub fn parse_simplify3d_fff(text: &str, source_label: &str, out: &mut ParsedInputs) {
    let profile_name =
        extract_attr(text, "profile", "name").unwrap_or_else(|| source_label.to_string());

    let mut m = RawMachine {
        source_name: profile_name.clone(),
        source_format: Some(SourceFormat::Simplify3D),
        kinematics: Some(Kinematics::Cartesian),
        firmware: Some(Firmware::Marlin),
        ..Default::default()
    };

    m.nozzle_diameter_mm = tag_f64(text, "diameter");
    m.filament_diameter_mm = tag_f64(text, "filamentDiameter");
    m.bed_x_mm = tag_f64(text, "buildVolumeX");
    m.bed_y_mm = tag_f64(text, "buildVolumeY");
    m.max_z_mm = tag_f64(text, "buildVolumeZ");

    if tag_text(text, "applyToModels").as_deref() == Some("delta")
        || text.to_ascii_lowercase().contains("delta")
            && tag_f64(text, "originOffsetX").is_some_and(|v| v > 10.0)
            && tag_f64(text, "originOffsetY").is_some_and(|v| v > 10.0)
            && m.bed_x_mm == m.bed_y_mm
    {
        if let Some(d) = m.bed_x_mm {
            // Only treat as circular delta if explicit machine shape/offset hints delta
            if text.to_ascii_lowercase().contains("circular") {
                m.bed_is_circular = true;
                m.bed_radius_mm = Some(d / 2.0);
                m.kinematics = Some(Kinematics::Delta);
            }
        }
    }

    m.retract_length_mm = tag_f64(text, "retractionDistance");
    m.retract_speed_mm_s = tag_f64(text, "retractionSpeed").map(s3d_speed_to_mm_s);
    m.retract_lift_mm = tag_f64(text, "retractionZHop");

    let print_speed = tag_f64(text, "defaultSpeed").map(s3d_speed_to_mm_s);
    let travel_speed = tag_f64(text, "rapidXYspeed").map(s3d_speed_to_mm_s);
    m.travel_speed_mm_s = travel_speed;
    m.max_print_speed_mm_s = print_speed;
    m.max_speed_xy_mm_s = travel_speed.or(print_speed).map(|v| v.max(150.0));
    m.max_speed_z_mm_s = tag_f64(text, "rapidZspeed").map(s3d_speed_to_mm_s);
    m.extrusion_width_mm = tag_f64(text, "extrusionWidth").or_else(|| tag_f64(text, "strokeWidth"));

    m.start_gcode = tag_text(text, "startingGcode").map(|s| decode_xml_entities(&s));
    m.end_gcode = tag_text(text, "endingGcode").map(|s| decode_xml_entities(&s));

    // Base print profile
    let mut print = RawPrintProfile {
        name: profile_name.clone(),
        source_format: Some(SourceFormat::Simplify3D),
        layer_height_mm: tag_f64(text, "layerHeight"),
        first_layer_height_pct: tag_f64(text, "firstLayerHeightPercentage"),
        first_layer_extrusion_width_pct: tag_f64(text, "firstLayerWidthPercentage"),
        perimeters: tag_f64(text, "perimeterOutlines").map(|v| v.round() as u32),
        top_solid_layers: tag_f64(text, "topSolidLayers").map(|v| v.round() as u32),
        bottom_solid_layers: tag_f64(text, "bottomSolidLayers").map(|v| v.round() as u32),
        infill_density_pct: tag_f64(text, "infillPercentage"),
        infill_pattern: tag_text(text, "internalInfillPattern"),
        infill_overlap_pct: tag_f64(text, "outlineOverlapPercentage"),
        perimeter_mm_s: print_speed,
        external_perimeter_pct: tag_f64(text, "outlineUnderspeed").map(|v| v * 100.0),
        infill_mm_s: print_speed,
        solid_infill_pct: tag_f64(text, "solidInfillUnderspeed").map(|v| v * 100.0),
        first_layer_pct: tag_f64(text, "firstLayerUnderspeed").map(|v| v * 100.0),
        travel_speed_mm_s: travel_speed,
        max_print_speed_mm_s: print_speed,
        extrusion_width_mm: m.extrusion_width_mm,
        ..Default::default()
    };
    if let Some(p) = &print.infill_pattern {
        if p.eq_ignore_ascii_case("rectilinear") {
            print.infill_pattern = Some("rectilinear".to_string());
        }
    }

    out.machines.push(m);
    out.prints.push(print);

    // Parse `<autoConfigureMaterial name="...">...</autoConfigureMaterial>` blocks
    let mut rest = text;
    let mut found_materials = false;
    while let Some(start) = rest.find("<autoConfigureMaterial") {
        let after = &rest[start..];
        let Some(end) = after.find("</autoConfigureMaterial>") else {
            break;
        };
        let block = &after[..end];
        let mat_name = extract_attr(block, "autoConfigureMaterial", "name")
            .unwrap_or_else(|| "PLA".to_string());
        let (canonical_id, display_name) = classify_material_id(&mat_name, Some(&mat_name));
        let nozzle_temp = extract_setpoint_temp(block, "Extruder")
            .or_else(|| tag_f64(block, "temperatureSetpoint"));
        let bed_temp = extract_setpoint_temp(block, "Bed");
        let fan_max = extract_fan_speed(block);

        out.materials.push(RawMaterial {
            source_name: mat_name,
            canonical_id,
            display_name,
            source_format: Some(SourceFormat::Simplify3D),
            nozzle_temp_c: nozzle_temp,
            first_layer_nozzle_temp_c: nozzle_temp,
            bed_temp_c: bed_temp,
            first_layer_bed_temp_c: bed_temp,
            fan_min_pct: fan_max.map(|v| (v * 0.5).round()),
            fan_max_pct: fan_max,
            ..Default::default()
        });
        found_materials = true;
        rest = &after[end + "</autoConfigureMaterial>".len()..];
    }

    if !found_materials {
        let nozzle_temp = extract_setpoint_temp(text, "Extruder");
        let bed_temp = extract_setpoint_temp(text, "Bed");
        if nozzle_temp.is_some() || bed_temp.is_some() {
            let (canonical_id, display_name) = classify_material_id(&profile_name, None);
            out.materials.push(RawMaterial {
                source_name: profile_name,
                canonical_id,
                display_name,
                source_format: Some(SourceFormat::Simplify3D),
                nozzle_temp_c: nozzle_temp,
                first_layer_nozzle_temp_c: nozzle_temp,
                bed_temp_c: bed_temp,
                first_layer_bed_temp_c: bed_temp,
                ..Default::default()
            });
        } else {
            out.warnings.push(ImportWarning::info(
                source_label,
                "Simplify3D profile had no <autoConfigureMaterial> blocks",
            ));
        }
    }
}

/// Simplify3D stores speeds in mm/min (`3600` = `60 mm/s`). Values > 300 are converted from mm/min.
fn s3d_speed_to_mm_s(val: f64) -> f64 {
    if val > 300.0 {
        (val / 60.0 * 10.0).round() / 10.0
    } else {
        val
    }
}

fn tag_text(xml: &str, tag: &str) -> Option<String> {
    let open_prefix = format!("<{tag}");
    let start = xml.find(&open_prefix)?;
    let after_open = &xml[start + open_prefix.len()..];
    let gt = after_open.find('>')?;
    let body_start = &after_open[gt + 1..];
    let close_tag = format!("</{tag}>");
    let end = body_start.find(&close_tag)?;
    let content = body_start[..end].trim();
    if content.is_empty() {
        None
    } else {
        Some(content.to_string())
    }
}

fn tag_f64(xml: &str, tag: &str) -> Option<f64> {
    tag_text(xml, tag).and_then(|s| parse_first_number(&s))
}

fn extract_attr(xml: &str, tag: &str, attr: &str) -> Option<String> {
    let open_prefix = format!("<{tag}");
    let start = xml.find(&open_prefix)?;
    let after = &xml[start..];
    let gt = after.find('>')?;
    let header = &after[..gt];
    let needle = format!("{attr}=\"");
    let a_start = header.find(&needle)? + needle.len();
    let rest = &header[a_start..];
    let a_end = rest.find('"')?;
    Some(rest[..a_end].trim().to_string())
}

fn extract_setpoint_temp(xml: &str, kind_hint: &str) -> Option<f64> {
    let mut rest = xml;
    while let Some(pos) = rest.find("<temperatureController") {
        let after = &rest[pos..];
        let end = after.find("</temperatureController>")?;
        let block = &after[..end];
        let name = extract_attr(block, "temperatureController", "name").unwrap_or_default();
        if name
            .to_ascii_lowercase()
            .contains(&kind_hint.to_ascii_lowercase())
        {
            if let Some(t) =
                extract_attr(block, "setpoint", "temperature").and_then(|v| parse_first_number(&v))
            {
                return Some(t);
            }
        }
        rest = &after[end + 1..];
    }
    None
}

fn extract_fan_speed(xml: &str) -> Option<f64> {
    if let Some(pos) = xml.find("<fanSpeed>") {
        let after = &xml[pos..];
        if let Some(end) = after.find("</fanSpeed>") {
            let block = &after[..end];
            // Pick highest setpoint speed in the block
            let mut max_spd: Option<f64> = None;
            let mut rest = block;
            while let Some(sp) = rest.find("<setpoint") {
                let s_after = &rest[sp..];
                if let Some(val) =
                    extract_attr(s_after, "setpoint", "speed").and_then(|v| parse_first_number(&v))
                {
                    max_spd = Some(max_spd.map_or(val, |m| m.max(val)));
                }
                rest = &s_after[9..];
            }
            return max_spd;
        }
    }
    None
}

fn decode_xml_entities(s: &str) -> String {
    s.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&amp;", "&")
        .replace("&quot;", "\"")
        .replace("&#10;", "\n")
}
