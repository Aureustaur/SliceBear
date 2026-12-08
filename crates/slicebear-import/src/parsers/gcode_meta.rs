//! Universal fallback parser extracting config headers/footers embedded in sliced `.gcode` files.

use std::collections::BTreeMap;

use crate::model::{
    classify_material_id, parse_first_number, ImportWarning, ParsedInputs, RawMachine, RawMaterial,
    RawPrintProfile, SourceFormat,
};
use crate::parsers::prusaslicer::parse_prusaslicer_ini;

pub fn parse_gcode_metadata(text: &str, source_label: &str, out: &mut ParsedInputs) {
    // Collect `; key = value` lines (used by PrusaSlicer, SuperSlicer, OrcaSlicer, Bambu Studio)
    let mut kv_lines = Vec::new();
    let mut fallback_nozzle_temp: Option<f64> = None;
    let mut fallback_bed_temp: Option<f64> = None;
    let mut fallback_layer_height: Option<f64> = None;

    for line in text.lines() {
        let trimmed = line.trim();
        if let Some(comment) = trimmed.strip_prefix(';') {
            let c = comment.trim();
            if let Some((k, v)) = c.split_once('=') {
                let key = k.trim();
                if !key.is_empty()
                    && key
                        .chars()
                        .all(|ch| ch.is_ascii_alphanumeric() || ch == '_')
                {
                    kv_lines.push(format!("{key} = {}", v.trim()));
                    continue;
                }
            }
            if let Some(lh) = c.strip_prefix("Layer height:") {
                fallback_layer_height = parse_first_number(lh);
            }
        } else if trimmed.starts_with("M104 ") || trimmed.starts_with("M109 ") {
            if let Some(t) = extract_s_param(trimmed) {
                if t >= 150.0 {
                    fallback_nozzle_temp.get_or_insert(t);
                }
            }
        } else if trimmed.starts_with("M140 ") || trimmed.starts_with("M190 ") {
            if let Some(t) = extract_s_param(trimmed) {
                if t >= 20.0 {
                    fallback_bed_temp.get_or_insert(t);
                }
            }
        }
    }

    if kv_lines.len() >= 5 {
        let joined = kv_lines.join("\n");
        let before_m = out.machines.len();
        parse_prusaslicer_ini(&joined, source_label, out);
        for m in &mut out.machines[before_m..] {
            m.source_format = Some(SourceFormat::GcodeMeta);
        }
        return;
    }

    // Minimal fallback when G-code lacks Prusa/Orca key-value footer (e.g. basic Cura/Marlin G-code)
    let mut cura_kv: BTreeMap<String, String> = BTreeMap::new();
    if let Some(t) = fallback_nozzle_temp {
        cura_kv.insert("nozzle_temp".to_string(), t.to_string());
    }
    if let Some(t) = fallback_bed_temp {
        cura_kv.insert("bed_temp".to_string(), t.to_string());
    }

    out.warnings.push(ImportWarning::caution(
        source_label,
        "G-code had sparse metadata; inferred basic machine/material defaults — review bed dimensions and speeds before printing",
    ));

    out.machines.push(RawMachine {
        source_name: source_label.to_string(),
        source_format: Some(SourceFormat::GcodeMeta),
        ..Default::default()
    });
    out.prints.push(RawPrintProfile {
        name: source_label.to_string(),
        source_format: Some(SourceFormat::GcodeMeta),
        layer_height_mm: fallback_layer_height,
        ..Default::default()
    });
    let (canonical_id, display_name) = classify_material_id(source_label, None);
    out.materials.push(RawMaterial {
        source_name: source_label.to_string(),
        canonical_id,
        display_name,
        source_format: Some(SourceFormat::GcodeMeta),
        nozzle_temp_c: fallback_nozzle_temp,
        first_layer_nozzle_temp_c: fallback_nozzle_temp,
        bed_temp_c: fallback_bed_temp,
        first_layer_bed_temp_c: fallback_bed_temp,
        ..Default::default()
    });
}

fn extract_s_param(gcode_line: &str) -> Option<f64> {
    for tok in gcode_line.split_whitespace() {
        if let Some(rest) = tok.strip_prefix('S').or_else(|| tok.strip_prefix('s')) {
            if let Ok(v) = rest.parse::<f64>() {
                return Some(v);
            }
        }
    }
    None
}
