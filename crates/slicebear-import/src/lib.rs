//! Universal slicer and firmware config importer for SliceBear.
//!
//! Converts profiles from PrusaSlicer, SuperSlicer, OrcaSlicer, Bambu Studio,
//! UltiMaker Cura, Simplify3D, Klipper (`printer.cfg`), Moonraker (`moonraker.conf`),
//! and sliced `.gcode` metadata into strictly validated SliceBear TOML profiles.

pub mod cli;
pub mod detect;
pub mod emit;
pub mod error;
pub mod gcode_translate;
pub mod model;
pub mod parsers;
pub mod reconcile;
pub mod zip_read;

use std::path::PathBuf;

pub use emit::write_bundle;
pub use error::{ImportError, Result};
pub use model::{
    ImportWarning, ImportedBundle, ImportedMachine, ImportedMaterial, SourceFormat, WarningLevel,
    WriteOptions, WriteSummary,
};
pub use reconcile::ReconcileOptions;

#[derive(Debug, Clone, Default)]
pub struct ImportOptions {
    pub forced_format: Option<SourceFormat>,
    pub klipper_cfg: Option<PathBuf>,
    pub moonraker_conf: Option<PathBuf>,
    pub machine_filter: Option<String>,
    pub machine_id_override: Option<String>,
}

/// Inspect and convert one or more slicer/firmware config paths into a validated
/// [`ImportedBundle`] without writing anything to disk.
pub fn inspect_paths(paths: &[PathBuf], options: &ImportOptions) -> Result<ImportedBundle> {
    let files = detect::collect_input_paths(paths)?;
    let mut payloads = Vec::with_capacity(files.len());

    for file in files {
        payloads.push(detect::load_and_detect(&file, options.forced_format)?);
    }
    if let Some(klipper_path) = &options.klipper_cfg {
        payloads.push(detect::load_and_detect(
            klipper_path,
            Some(SourceFormat::Klipper),
        )?);
    }
    if let Some(moonraker_path) = &options.moonraker_conf {
        payloads.push(detect::load_and_detect(
            moonraker_path,
            Some(SourceFormat::Moonraker),
        )?);
    }

    let parsed = parsers::parse_payloads(&payloads);
    reconcile::reconcile(
        &parsed,
        &ReconcileOptions {
            machine_filter: options.machine_filter.clone(),
            machine_id_override: options.machine_id_override.clone(),
        },
    )
}

/// Inspect, validate, and write imported profiles into `write_options.config_dir`.
pub fn import_paths(
    paths: &[PathBuf],
    import_options: &ImportOptions,
    write_options: &WriteOptions,
) -> Result<(ImportedBundle, WriteSummary)> {
    let bundle = inspect_paths(paths, import_options)?;
    let summary = write_bundle(&bundle, write_options)?;
    Ok((bundle, summary))
}
