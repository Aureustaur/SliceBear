//! Auto-detection of slicer config formats, archives, and directory trees.

use std::path::{Path, PathBuf};

use crate::error::{ImportError, Result};
use crate::model::SourceFormat;
use crate::zip_read;

#[derive(Debug, Clone)]
pub enum InputPayload {
    Text {
        path: PathBuf,
        format: SourceFormat,
        content: String,
    },
    Archive {
        path: PathBuf,
        format: SourceFormat,
        entries: std::collections::BTreeMap<String, Vec<u8>>,
    },
}

/// Collect candidate config files from paths (files or directories up to depth 2).
pub fn collect_input_paths(paths: &[PathBuf]) -> Result<Vec<PathBuf>> {
    let mut out = Vec::new();
    for path in paths {
        if path.is_file() {
            out.push(path.clone());
        } else if path.is_dir() {
            collect_dir(path, 0, 2, &mut out)?;
        } else {
            return Err(ImportError::io(
                path.display().to_string(),
                std::io::Error::new(std::io::ErrorKind::NotFound, "path does not exist"),
            ));
        }
    }
    out.sort();
    out.dedup();
    Ok(out)
}

fn collect_dir(dir: &Path, depth: usize, max_depth: usize, out: &mut Vec<PathBuf>) -> Result<()> {
    let entries =
        std::fs::read_dir(dir).map_err(|e| ImportError::io(dir.display().to_string(), e))?;
    for entry in entries {
        let entry = entry.map_err(|e| ImportError::io(dir.display().to_string(), e))?;
        let p = entry.path();
        if p.is_dir() {
            if depth < max_depth {
                collect_dir(&p, depth + 1, max_depth, out)?;
            }
        } else if p.is_file() && looks_like_candidate_ext(&p) {
            out.push(p);
        }
    }
    Ok(())
}

fn looks_like_candidate_ext(path: &Path) -> bool {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();
    matches!(
        ext.as_str(),
        "ini"
            | "json"
            | "cfg"
            | "conf"
            | "fff"
            | "3mf"
            | "curaprofile"
            | "orca_printer"
            | "bbsflmt"
            | "gcode"
            | "gco"
    )
}

pub fn load_and_detect(path: &Path, forced: Option<SourceFormat>) -> Result<InputPayload> {
    let bytes = std::fs::read(path).map_err(|e| ImportError::io(path.display().to_string(), e))?;
    let label = path.display().to_string();

    let is_zip = bytes.len() >= 4 && bytes[0..4] == [0x50, 0x4b, 0x03, 0x04];
    if is_zip {
        let entries = zip_read::read_zip_entries(&bytes, &label)?;
        let format = forced
            .or_else(|| detect_zip_format(path, &entries))
            .ok_or_else(|| ImportError::UnsupportedFormat {
                path: label.clone(),
            })?;
        return Ok(InputPayload::Archive {
            path: path.to_path_buf(),
            format,
            entries,
        });
    }

    let content = String::from_utf8_lossy(&bytes).into_owned();
    let format = forced
        .or_else(|| detect_text_format(path, &content))
        .ok_or_else(|| ImportError::UnsupportedFormat { path: label })?;
    Ok(InputPayload::Text {
        path: path.to_path_buf(),
        format,
        content,
    })
}

fn detect_zip_format(
    path: &Path,
    entries: &std::collections::BTreeMap<String, Vec<u8>>,
) -> Option<SourceFormat> {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();

    if ext == "curaprofile" || entries.keys().any(|k| k.starts_with("Cura/")) {
        return Some(SourceFormat::Cura);
    }
    if ext == "orca_printer"
        || ext == "bbsflmt"
        || entries.keys().any(|k| {
            k == "Metadata/project_settings.config"
                || k.starts_with("Metadata/machine_")
                || k.starts_with("Metadata/filament_")
                || k.starts_with("Metadata/process_")
        })
    {
        return Some(SourceFormat::OrcaSlicer);
    }
    if entries.keys().any(|k| {
        matches!(
            k.as_str(),
            "Metadata/Slic3r_PE.config"
                | "Metadata/PrusaSlicer.config"
                | "Metadata/SuperSlicer.config"
        )
    }) {
        return Some(SourceFormat::PrusaSlicer);
    }
    // Check root .json or .inst.cfg inside ZIP
    if entries
        .keys()
        .any(|k| k.ends_with(".inst.cfg") || k.ends_with(".def.json"))
    {
        return Some(SourceFormat::Cura);
    }
    if entries.keys().any(|k| k.ends_with(".json")) {
        return Some(SourceFormat::OrcaSlicer);
    }
    None
}

pub fn detect_text_format(path: &Path, text: &str) -> Option<SourceFormat> {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();
    let fname = path
        .file_name()
        .and_then(|n| n.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();

    if ext == "fff" || text.contains("<profile ") || text.contains("<startingGcode>") {
        return Some(SourceFormat::Simplify3D);
    }
    if matches!(ext.as_str(), "gcode" | "gco") {
        return Some(SourceFormat::GcodeMeta);
    }
    if ext == "json" || text.trim_start().starts_with('{') {
        if text.contains("\"setting_version\"")
            || text.contains("\"default_value\"")
            || fname.ends_with(".def.json")
        {
            return Some(SourceFormat::Cura);
        }
        return Some(SourceFormat::OrcaSlicer);
    }
    if fname.contains("moonraker")
        || text.contains("[server]") && text.contains("klippy_uds_address")
        || text.contains("[octoprint_compat]")
    {
        return Some(SourceFormat::Moonraker);
    }
    if text.contains("[general]") && text.contains("[values]") && text.contains("definition =") {
        return Some(SourceFormat::Cura);
    }
    if text.contains("[stepper_a]")
        || text.contains("[stepper_x]")
        || text.contains("[firmware_retraction]")
        || (text.contains("[printer]") && text.contains("kinematics"))
    {
        return Some(SourceFormat::Klipper);
    }
    if text.contains("[printer:")
        || text.contains("[print:")
        || text.contains("[filament:")
        || text.contains("[physical_printer:")
        || text.contains("PrusaSlicer")
        || text.contains("SuperSlicer")
        || text.contains("Slic3r")
        || (ext == "ini"
            && (text.contains("nozzle_diameter")
                || text.contains("bed_shape")
                || text.contains("perimeter_speed")))
    {
        return Some(SourceFormat::PrusaSlicer);
    }
    if ext == "cfg" {
        if text.contains("[values]") {
            return Some(SourceFormat::Cura);
        }
        return Some(SourceFormat::Klipper);
    }
    if ext == "conf" {
        return Some(SourceFormat::Moonraker);
    }
    None
}
