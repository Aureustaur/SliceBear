//! Reusable CLI definitions for `slicebear-import` (and future `slicebear import` integration).

use std::path::PathBuf;

use anyhow::{Context, Result};
use clap::{Args, Parser, Subcommand};

use crate::{
    import_paths, inspect_paths, ImportOptions, ImportedBundle, SourceFormat, WarningLevel,
    WriteOptions, WriteSummary,
};

#[derive(Parser)]
#[command(
    name = "slicebear-import",
    version,
    about = "Import slicer and Klipper/Moonraker configs from other slicers into SliceBear TOML"
)]
pub struct ImportCli {
    #[command(subcommand)]
    pub command: ImportCommand,
}

#[derive(Subcommand)]
pub enum ImportCommand {
    /// Inspect and preview what would be imported without writing files.
    Inspect(InspectArgs),
    /// Import configs into a SliceBear config directory.
    Import(ImportArgs),
}

#[derive(Args)]
pub struct InspectArgs {
    /// Input config files, .3mf/.curaprofile/.orca_printer archives, .gcode files, or directories.
    #[arg(required = true)]
    pub inputs: Vec<PathBuf>,

    /// Force input format: prusaslicer, orcaslicer, cura, klipper, moonraker, simplify3d, gcode.
    #[arg(long)]
    pub format: Option<String>,

    /// Optional Klipper printer.cfg to supply exact kinematics, tower calibration, and CPAP curve.
    #[arg(long)]
    pub klipper: Option<PathBuf>,

    /// Optional Moonraker moonraker.conf to supply port and wake-on-upload settings.
    #[arg(long)]
    pub moonraker: Option<PathBuf>,

    /// Filter to a single machine profile by name or id.
    #[arg(long)]
    pub machine: Option<String>,

    /// Override the generated machine id slug.
    #[arg(long)]
    pub machine_id: Option<String>,

    /// Print the full generated TOML previews.
    #[arg(long)]
    pub show_toml: bool,
}

#[derive(Args)]
pub struct ImportArgs {
    /// Input config files, .3mf/.curaprofile/.orca_printer archives, .gcode files, or directories.
    #[arg(required = true)]
    pub inputs: Vec<PathBuf>,

    /// Target SliceBear config directory.
    #[arg(long, default_value = "configs")]
    pub config_dir: PathBuf,

    /// Force input format: prusaslicer, orcaslicer, cura, klipper, moonraker, simplify3d, gcode.
    #[arg(long)]
    pub format: Option<String>,

    /// Optional Klipper printer.cfg to supply exact kinematics, tower calibration, and CPAP curve.
    #[arg(long)]
    pub klipper: Option<PathBuf>,

    /// Optional Moonraker moonraker.conf to supply port and wake-on-upload settings.
    #[arg(long)]
    pub moonraker: Option<PathBuf>,

    /// Filter to a single machine profile by name or id.
    #[arg(long)]
    pub machine: Option<String>,

    /// Override the generated machine id slug.
    #[arg(long)]
    pub machine_id: Option<String>,

    /// Overwrite existing `<machine>.toml` files in `--config-dir`.
    #[arg(long)]
    pub overwrite: bool,

    /// Replace matching material entries in `materials.toml` (default preserves existing bases and appends new overrides).
    #[arg(long)]
    pub overwrite_materials: bool,

    /// Skip writing machine `.toml` files (import materials only).
    #[arg(long)]
    pub no_machines: bool,

    /// Skip updating `materials.toml` (import machines only).
    #[arg(long)]
    pub no_materials: bool,

    /// Validate and preview changes without modifying `--config-dir`.
    #[arg(long)]
    pub dry_run: bool,
}

pub fn run_cli(cli: ImportCli) -> Result<()> {
    match cli.command {
        ImportCommand::Inspect(args) => run_inspect(args),
        ImportCommand::Import(args) => run_import(args),
    }
}

fn parse_format(raw: Option<&str>) -> Result<Option<SourceFormat>> {
    match raw {
        Some(s) => SourceFormat::parse(s)
            .map(Some)
            .ok_or_else(|| anyhow::anyhow!("unknown --format '{s}'")),
        None => Ok(None),
    }
}

fn run_inspect(args: InspectArgs) -> Result<()> {
    let opts = ImportOptions {
        forced_format: parse_format(args.format.as_deref())?,
        klipper_cfg: args.klipper,
        moonraker_conf: args.moonraker,
        machine_filter: args.machine,
        machine_id_override: args.machine_id,
    };
    let bundle = inspect_paths(&args.inputs, &opts).context("inspection failed")?;
    print_bundle(&bundle, None, args.show_toml);
    Ok(())
}

fn run_import(args: ImportArgs) -> Result<()> {
    let opts = ImportOptions {
        forced_format: parse_format(args.format.as_deref())?,
        klipper_cfg: args.klipper,
        moonraker_conf: args.moonraker,
        machine_filter: args.machine,
        machine_id_override: args.machine_id,
    };
    let write_opts = WriteOptions {
        config_dir: args.config_dir,
        overwrite_machines: args.overwrite,
        overwrite_materials: args.overwrite_materials,
        include_machines: !args.no_machines,
        include_materials: !args.no_materials,
        dry_run: args.dry_run,
    };
    let (bundle, summary) =
        import_paths(&args.inputs, &opts, &write_opts).context("import failed")?;
    print_bundle(&bundle, Some(&summary), false);
    Ok(())
}

fn print_bundle(bundle: &ImportedBundle, summary: Option<&WriteSummary>, show_toml: bool) {
    let fmts: Vec<&str> = bundle.detected_formats.iter().map(|f| f.label()).collect();
    println!("formats    {}", fmts.join(", "));
    println!("machines   {}", bundle.machines.len());
    for m in &bundle.machines {
        let p = &m.profile;
        println!(
            "  - {} ({}) [{:?}/{:?}] nozzle {:.2} mm, retract {:.2} mm, {} material print override(s)",
            m.id,
            p.machine.name,
            p.machine.kinematics,
            p.machine.firmware,
            p.machine.nozzle_diameter_mm,
            p.extruder.base_retract_mm,
            p.print.materials.len(),
        );
        if show_toml {
            println!("--- {}.toml ---\n{}", m.id, m.toml_text);
        }
    }

    println!("materials  {}", bundle.materials.len());
    for mat in &bundle.materials {
        println!(
            "  - {} ({}) nozzle {:.0}/{:.0} C, bed {:.0} C, flow {:.1} mm3/s, {} machine override(s)",
            mat.id,
            mat.material.name,
            mat.material.first_layer_nozzle_temp_c,
            mat.material.nozzle_temp_c,
            mat.material.bed_temp_c,
            mat.material.max_volumetric_flow_mm3_s,
            mat.material.overrides.len(),
        );
    }

    if let Some(sum) = summary {
        for p in &sum.written_machines {
            println!("wrote      {}", p.display());
        }
        if let Some(mp) = &sum.materials_path {
            println!(
                "materials  {} (added: {}, updated: {}, new overrides: {}, skipped existing: {})",
                mp.display(),
                sum.added_materials.len(),
                sum.updated_materials.len(),
                sum.added_overrides.len(),
                sum.skipped_materials.len(),
            );
        }
    }

    if !bundle.warnings.is_empty() {
        println!("notes      {}", bundle.warnings.len());
        for w in &bundle.warnings {
            let tag = match w.level {
                WarningLevel::Info => "info",
                WarningLevel::Caution => "caution",
            };
            println!("  [{tag}] {}: {}", w.scope, w.message);
        }
    }
}
