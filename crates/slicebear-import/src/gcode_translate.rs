//! Translate start/end G-code macros from external slicers into SliceBear's
//! strict `{bed_temp}`, `{nozzle_temp}`, `{machine}`, `{material}`, and `{safe_z}`
//! placeholder contract.

use slicebear_core::config::{template_keys, Firmware, TEMPLATE_KEYS};

use crate::model::ImportWarning;

/// Unescape literal `\n` / `\r\n` sequences commonly emitted in PrusaSlicer/Orca configs.
pub fn unescape_gcode(raw: &str) -> String {
    let normalized = raw.replace("\\r\\n", "\n").replace("\\n", "\n");
    normalized
        .lines()
        .map(str::trim_end)
        .collect::<Vec<_>>()
        .join("\n")
        .trim()
        .to_string()
}

pub fn translate_start_gcode(
    raw: Option<&str>,
    firmware: Firmware,
    scope: &str,
    warnings: &mut Vec<ImportWarning>,
) -> String {
    let Some(raw_text) = raw.map(unescape_gcode).filter(|s| !s.is_empty()) else {
        warnings.push(ImportWarning::info(
            scope,
            "source profile had no start G-code; generated firmware default",
        ));
        return default_start_gcode(firmware);
    };

    let mut translated = replace_common_placeholders(&raw_text);
    sanitize_unsupported_placeholders(&mut translated, scope, "start", warnings);
    if translated.trim().is_empty() {
        default_start_gcode(firmware)
    } else {
        translated
    }
}

pub fn translate_end_gcode(
    raw: Option<&str>,
    firmware: Firmware,
    scope: &str,
    warnings: &mut Vec<ImportWarning>,
) -> String {
    let Some(raw_text) = raw.map(unescape_gcode).filter(|s| !s.is_empty()) else {
        warnings.push(ImportWarning::info(
            scope,
            "source profile had no end G-code; generated firmware default",
        ));
        return default_end_gcode(firmware);
    };

    let mut translated = replace_common_placeholders(&raw_text);
    sanitize_unsupported_placeholders(&mut translated, scope, "end", warnings);
    if translated.trim().is_empty() {
        default_end_gcode(firmware)
    } else {
        translated
    }
}

fn replace_common_placeholders(input: &str) -> String {
    let mut s = input.to_string();

    // PrusaSlicer / SuperSlicer `[...]` and Orca / Bambu `{...[0]}` nozzle & bed temps
    for pat in [
        "[first_layer_temperature[initial_tool]]",
        "[first_layer_temperature[0]]",
        "[first_layer_temperature]",
        "[nozzle_temperature_initial_layer]",
        "[temperature[0]]",
        "[temperature]",
        "{first_layer_temperature[initial_tool]}",
        "{first_layer_temperature[0]}",
        "{nozzle_temperature_initial_layer[initial_extruder]}",
        "{nozzle_temperature_initial_layer[0]}",
        "{nozzle_temperature_initial_layer}",
        "{nozzle_temperature[0]}",
        "{nozzle_temperature}",
        "{material_print_temperature_layer_0}",
        "{material_print_temperature}",
        "[extruder0_temperature]",
    ] {
        s = s.replace(pat, "{nozzle_temp}");
    }

    for pat in [
        "[first_layer_bed_temperature[initial_tool]]",
        "[first_layer_bed_temperature[0]]",
        "[first_layer_bed_temperature]",
        "[bed_temperature_initial_layer_single]",
        "[bed_temperature[0]]",
        "[bed_temperature]",
        "{first_layer_bed_temperature[0]}",
        "{bed_temperature_initial_layer_single}",
        "{hot_plate_temp_initial_layer[0]}",
        "{hot_plate_temp_initial_layer}",
        "{textured_plate_temp_initial_layer}",
        "{bed_temperature[0]}",
        "{bed_temperature}",
        "{material_bed_temperature_layer_0}",
        "{material_bed_temperature}",
        "[bed0_temperature]",
    ] {
        s = s.replace(pat, "{bed_temp}");
    }

    // Cura `{machine_...}` or Prusa `[printer_preset]`
    for pat in ["[printer_preset]", "{printer_model}"] {
        s = s.replace(pat, "{machine}");
    }
    for pat in ["[filament_preset]", "{filament_type[0]}", "{filament_type}"] {
        s = s.replace(pat, "{material}");
    }

    // Orca / Prusa `{max_print_height}` / `[max_print_height]` safe Z lift patterns
    for pat in ["{max_print_height}", "[max_print_height]"] {
        s = s.replace(pat, "{safe_z}");
    }

    // Neutralize remaining Prusa/S3D `[bracket]` expressions so Klipper/Marlin do not choke
    // if an unmapped Prusa expression like `{if layer_z < max_print_height}...` or
    // `[layer_z]` appears.
    s
}

fn sanitize_unsupported_placeholders(
    gcode: &mut String,
    scope: &str,
    kind: &str,
    warnings: &mut Vec<ImportWarning>,
) {
    // Line-by-line: if a line contains Prusa `[...]` expressions or unsupported `{...}`
    // expressions (such as `{if ...}` conditional blocks), comment that line out so
    // `GcodeConfig::validate()` passes cleanly and the user can see what was skipped.
    let mut kept_lines = Vec::new();
    let mut neutralized = 0usize;

    for line in gcode.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            kept_lines.push(String::new());
            continue;
        }
        if trimmed.starts_with(';') {
            kept_lines.push(line.to_string());
            continue;
        }

        let keys = template_keys(trimmed);
        let has_unknown_brace = keys.iter().any(|k| !TEMPLATE_KEYS.contains(&k.as_str()));
        let has_conditional_brace = trimmed.contains("{if ")
            || trimmed.contains("{elsif ")
            || trimmed.contains("{else}")
            || trimmed.contains("{endif}")
            || trimmed.contains("{min(")
            || trimmed.contains("{max(");
        let has_bracket_expr = trimmed.contains('[') && trimmed.contains(']');

        if has_unknown_brace || has_conditional_brace || has_bracket_expr {
            neutralized += 1;
            kept_lines.push(format!("; [slicebear-import skipped] {trimmed}"));
        } else {
            kept_lines.push(line.to_string());
        }
    }

    if neutralized > 0 {
        warnings.push(ImportWarning::caution(
            scope,
            format!(
                "commented out {neutralized} line(s) in {kind} G-code containing slicer-specific expressions not in SliceBear's template vocabulary"
            ),
        ));
    }

    // Ensure at least one active non-comment line remains so GcodeConfig::validate() passes.
    let has_active = kept_lines
        .iter()
        .any(|l| !l.trim().is_empty() && !l.trim_start().starts_with(';'));
    if !has_active {
        kept_lines.push("; fallback active command".to_string());
        kept_lines.push("G90".to_string());
    }

    *gcode = kept_lines.join("\n").trim().to_string();
}

pub fn default_start_gcode(firmware: Firmware) -> String {
    match firmware {
        Firmware::Klipper => "START_PRINT BED={bed_temp} EXTRUDER={nozzle_temp}".to_string(),
        Firmware::Marlin => [
            "G21",
            "G90",
            "M107",
            "M140 S{bed_temp}",
            "M104 S{nozzle_temp}",
            "M190 S{bed_temp}",
            "M109 S{nozzle_temp}",
            "G28",
            "G92 E0",
        ]
        .join("\n"),
    }
}

pub fn default_end_gcode(firmware: Firmware) -> String {
    match firmware {
        Firmware::Klipper => ["M104 S0", "M140 S0", "G92 E0", "G1 E-1 F1800", "G28"].join("\n"),
        Firmware::Marlin => [
            "M104 S0",
            "M140 S0",
            "G91",
            "G1 E-1 F300",
            "G90",
            "G1 Z{safe_z} F600",
            "G28 X0 Y0",
            "M84",
        ]
        .join("\n"),
    }
}
