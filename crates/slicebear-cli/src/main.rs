//! SliceBear command line interface.

use std::path::PathBuf;

use anyhow::{Context, Result};
use clap::{Args, Parser, Subcommand};

use slicebear_core::planner::InfillPattern;
use slicebear_core::preset::Preset;
use slicebear_core::{slice, Overrides, SliceReport, SliceRequest};

#[derive(Parser)]
#[command(
    name = "slicebear",
    version,
    about = "Deterministic headless slicer for Bearpole (Klipper delta) and 3DLS (Marlin Cartesian)"
)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Slice an STL file into machine-specific G-code.
    Slice(SliceArgs),
}

#[derive(Args)]
struct SliceArgs {
    /// Input STL file (binary or ASCII).
    model: PathBuf,

    /// Machine profile id: bearpole or 3dls.
    #[arg(long, default_value = "bearpole")]
    machine: String,

    /// Material id: pla, pla_plus, petg, asa or tpu.
    #[arg(long, default_value = "pla")]
    material: String,

    /// Print preset: draft, functional, strong or fine.
    #[arg(long, default_value = "functional")]
    preset: String,

    /// Output G-code path.
    #[arg(short, long)]
    output: PathBuf,

    /// Directory containing bearpole.toml, 3dls.toml and materials.toml.
    #[arg(long, default_value = "configs")]
    config_dir: PathBuf,

    /// Override the preset layer height in millimetres.
    #[arg(long)]
    layer_height: Option<f64>,

    /// Override the preset perimeter count.
    #[arg(long)]
    perimeters: Option<u32>,

    /// Override the fill density as a percentage (0-100; 0 is walls and skin only).
    #[arg(long)]
    infill: Option<f64>,

    /// Override the preset infill pattern: rectilinear or grid.
    #[arg(long)]
    infill_pattern: Option<String>,

    /// Suppress the summary output.
    #[arg(long)]
    quiet: bool,
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    match cli.command {
        Command::Slice(args) => run(args),
    }
}

fn run(args: SliceArgs) -> Result<()> {
    let preset = Preset::parse(&args.preset).map_err(|error| anyhow::anyhow!(error.to_string()))?;
    let infill_pattern = match &args.infill_pattern {
        Some(value) => {
            Some(InfillPattern::parse(value).map_err(|error| anyhow::anyhow!(error.to_string()))?)
        }
        None => None,
    };
    let infill_density = match args.infill {
        Some(percent) => {
            if !(0.0..=100.0).contains(&percent) {
                anyhow::bail!("--infill must be a percentage between 0 and 100");
            }
            Some(percent / 100.0)
        }
        None => None,
    };

    let request = SliceRequest {
        model: args.model,
        config_dir: args.config_dir,
        machine_id: args.machine,
        material_id: args.material,
        preset,
        output: args.output,
        overrides: Overrides {
            layer_height_mm: args.layer_height,
            perimeters: args.perimeters,
            infill_density,
            infill_pattern,
        },
    };

    let report = slice(&request).with_context(|| "slicing failed".to_string())?;
    if !args.quiet {
        print_report(&report);
    }
    Ok(())
}

fn print_report(report: &SliceReport) {
    println!("machine    {} ({})", report.machine_name, report.machine_id);
    println!(
        "material   {} (flow {:.2} mm3/s, machine {:.2}, material {:.2})",
        report.material_name, report.flow.effective, report.flow.machine, report.flow.material
    );
    println!("preset     {}", report.preset.label());
    println!(
        "model      {} ({} triangles, {:.2} x {:.2} x {:.2} mm)",
        report.model.name,
        report.model.triangles,
        report.model.size_mm[0],
        report.model.size_mm[1],
        report.model.size_mm[2]
    );
    println!("layers     {}", report.layers);
    if report.open_chains > 0 {
        println!(
            "warning    {} open contour(s); the mesh may not be watertight at some planes",
            report.open_chains
        );
    }
    println!(
        "moves      {} ({} extrude, {} travel, {} retract)",
        report.stats.moves,
        report.stats.extrude_moves,
        report.stats.travel_moves,
        report.stats.retractions
    );
    println!(
        "path       {:.1} mm of extrusion, {:.1} mm of travel",
        report.stats.path_mm, report.stats.travel_mm
    );
    println!(
        "filament   {:.1} mm ({:.2} cm3)",
        report.stats.filament_mm,
        report.stats.volume_mm3 / 1000.0
    );
    println!("envelope   {}", report.envelope);
    println!(
        "extents    |x| {:.3} mm, |y| {:.3} mm, radius {:.3} mm, z {:.3} mm, fastest z {:.3} mm/s",
        report.stats.max_x_mm,
        report.stats.max_y_mm,
        report.stats.max_radius_mm,
        report.stats.max_z_mm,
        report.audit.max_z_feed_mm_s
    );
    println!(
        "output     {} ({} KiB)",
        report.output.display(),
        report.output_bytes / 1024
    );
}
