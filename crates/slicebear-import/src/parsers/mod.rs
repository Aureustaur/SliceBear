//! Dispatch detected input payloads to format-specific parsers.

pub mod cura;
pub mod gcode_meta;
pub mod ini;
pub mod klipper;
pub mod orca;
pub mod prusaslicer;
pub mod simplify3d;

use serde_json::Value;

use crate::detect::InputPayload;
use crate::model::{ImportWarning, ParsedInputs, SourceFormat};

pub fn parse_payloads(payloads: &[InputPayload]) -> ParsedInputs {
    let mut out = ParsedInputs::default();
    let mut orca_jsons: Vec<(String, Value)> = Vec::new();

    for payload in payloads {
        match payload {
            InputPayload::Text {
                path,
                format,
                content,
            } => {
                if !out.detected_formats.contains(format) {
                    out.detected_formats.push(*format);
                }
                let label = path
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .unwrap_or("imported")
                    .to_string();

                match format {
                    SourceFormat::PrusaSlicer => {
                        prusaslicer::parse_prusaslicer_ini(content, &label, &mut out);
                    }
                    SourceFormat::OrcaSlicer => match serde_json::from_str::<Value>(content) {
                        Ok(val) => orca_jsons.push((label, val)),
                        Err(e) => out.warnings.push(ImportWarning::caution(
                            label,
                            format!("invalid OrcaSlicer/Bambu JSON: {e}"),
                        )),
                    },
                    SourceFormat::Cura => {
                        if path
                            .extension()
                            .and_then(|e| e.to_str())
                            .is_some_and(|e| e.eq_ignore_ascii_case("json"))
                            || content.trim_start().starts_with('{')
                        {
                            cura::parse_cura_def_json(content, &label, &mut out);
                        } else {
                            cura::parse_cura_cfg(content, &label, &mut out);
                        }
                    }
                    SourceFormat::Klipper => {
                        klipper::parse_klipper_cfg(content, &label, &mut out);
                    }
                    SourceFormat::Moonraker => {
                        klipper::parse_moonraker_conf(content, &label, &mut out);
                    }
                    SourceFormat::Simplify3D => {
                        simplify3d::parse_simplify3d_fff(content, &label, &mut out);
                    }
                    SourceFormat::GcodeMeta => {
                        gcode_meta::parse_gcode_metadata(content, &label, &mut out);
                    }
                }
            }
            InputPayload::Archive {
                path,
                format,
                entries,
            } => {
                if !out.detected_formats.contains(format) {
                    out.detected_formats.push(*format);
                }
                let label = path
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .unwrap_or("imported")
                    .to_string();

                match format {
                    SourceFormat::PrusaSlicer => {
                        prusaslicer::parse_prusaslicer_3mf(entries, &label, &mut out);
                    }
                    SourceFormat::OrcaSlicer => {
                        orca::parse_orca_archive(entries, &label, &mut out);
                    }
                    SourceFormat::Cura => {
                        cura::parse_cura_archive(entries, &label, &mut out);
                    }
                    _ => {}
                }
            }
        }
    }

    if !orca_jsons.is_empty() {
        orca::parse_orca_json_batch(&orca_jsons, &mut out);
    }

    // If only Klipper (+ optional Moonraker) was supplied with no slicer machine profile,
    // synthesize a standalone machine directly from Klipper hardware.
    if out.machines.is_empty() {
        if let Some(hw) = &out.klipper {
            out.machines.push(klipper::machine_from_klipper_only(
                hw,
                out.moonraker.as_ref(),
            ));
        }
    }

    out
}
