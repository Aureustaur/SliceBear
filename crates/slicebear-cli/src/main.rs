//! SliceBear command line interface.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use clap::{Args, Parser, Subcommand, ValueEnum};

use slicebear_core::calibration::{self, CalibrationKind, CalibrationParams};
use slicebear_core::config::Firmware;
use slicebear_core::planner::InfillPattern;
use slicebear_core::preset::Preset;
use slicebear_core::{slice, Overrides, SliceReport, SliceRequest};

#[derive(Parser)]
#[command(
    name = "slicebear",
    version,
    about = "Deterministic headless slicer for machines described in TOML (Cartesian or delta, Marlin or Klipper)"
)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Slice an STL, OBJ or 3MF mesh into machine-specific G-code.
    Slice(SliceArgs),
    /// Generate a standalone calibration tower (temp, pa, or flow).
    Calibrate(CalibrateArgs),
}

#[derive(Copy, Clone, Debug, ValueEnum)]
enum CalibrateMode {
    Temp,
    Pa,
    Flow,
}

#[derive(Args)]
struct CalibrateArgs {
    /// Tower type: temp, pa, or flow.
    mode: CalibrateMode,
    /// Output G-code path.
    #[arg(short, long)]
    output: PathBuf,
    /// Firmware flavor: klipper or marlin.
    #[arg(long, default_value = "klipper")]
    firmware: String,
    /// Starting value (temp C, PA factor, or flow mm3/s).
    #[arg(long)]
    start: Option<f64>,
    /// Ending value (temp C, PA factor, or flow mm3/s).
    #[arg(long)]
    end: Option<f64>,
    /// Step size per band.
    #[arg(long)]
    step: Option<f64>,
    /// Band height in millimetres.
    #[arg(long, default_value_t = 5.0)]
    step_height: f64,
    /// Nozzle temperature in C (used for PA and flow towers).
    #[arg(long, default_value_t = 210.0)]
    nozzle_temp: f64,
    /// Bed temperature in C.
    #[arg(long, default_value_t = 60.0)]
    bed_temp: f64,
    /// Layer height in millimetres.
    #[arg(long, default_value_t = 0.2)]
    layer_height: f64,
    /// Line width in millimetres.
    #[arg(long, default_value_t = 0.45)]
    line_width: f64,
    /// Optional Klipper PA smooth time in seconds.
    #[arg(long)]
    smooth_time: Option<f64>,
}

#[derive(Args)]
struct SliceArgs {
    /// Input mesh: STL (binary or ASCII), OBJ, or 3MF.
    model: PathBuf,

    /// Machine profile id: the file stem of `<id>.toml` in --config-dir. Omit it when the
    /// directory holds exactly one machine profile.
    #[arg(long)]
    machine: Option<String>,

    /// Material id from materials.toml. Omit it when the library defines pla (the default
    /// when present) or exactly one material.
    #[arg(long)]
    material: Option<String>,

    /// Print preset: draft, functional, strong or fine.
    #[arg(long, default_value = "functional")]
    preset: String,

    /// Output G-code path.
    #[arg(short, long)]
    output: PathBuf,

    /// Directory containing `<machine>.toml` profiles and materials.toml.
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

    /// Override the preset infill pattern: rectilinear, grid, cross-hatch, gyroid,
    /// adaptive-cubic, lightning or auto.
    #[arg(long)]
    infill_pattern: Option<String>,

    /// Use surface-slope adaptive layer heights. Fixed layers remain the default; the
    /// machine profile can also enable this with [print].adaptive_layer_height = true.
    #[arg(long)]
    adaptive: bool,

    /// Raise the CPAP fan on overhang paths. Off by default so fixed slices keep their
    /// existing fan program; the profile can also enable it with
    /// [cooling].overhang_boost_enabled = true.
    #[arg(long)]
    overhang_cooling: bool,

    /// Generate organic tree supports for overhangs.
    #[arg(long)]
    supports: bool,

    /// Perimeter sequence: inner-outer, outer-inner or inner-outer-inner.
    #[arg(long, value_name = "ORDER")]
    wall_ordering: Option<String>,

    /// Perimeter engine: classic or arachne (experimental variable-width thin walls).
    #[arg(long, value_name = "ENGINE")]
    perimeter_engine: Option<String>,

    /// Reverse closed outer walls on odd layers where they cross a new overhang.
    #[arg(long)]
    reverse_on_odd_overhangs: bool,

    /// Enable experimental scarf seams on closed outer perimeters.
    #[arg(long, alias = "scarf")]
    scarf_seams: bool,

    /// Scarf length in millimetres (1-30).
    #[arg(long, value_name = "MM")]
    scarf_length: Option<f64>,

    /// Number of Z-ramp steps in a scarf seam (4-64).
    #[arg(long, value_name = "COUNT")]
    scarf_steps: Option<u32>,

    /// Seam placement: nearest, aligned or rear.
    #[arg(long, value_name = "POSITION")]
    seam_position: Option<String>,

    /// Copy or upload the finished G-code using the machine's [network] transport.
    #[arg(long, alias = "upload")]
    dispatch: bool,

    /// Suppress the summary output.
    #[arg(long)]
    quiet: bool,
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    match cli.command {
        Command::Slice(args) => run(args),
        Command::Calibrate(args) => run_calibrate(args),
    }
}

/// The machine to use when `--machine` is omitted: the only profile in the config
/// directory. A directory with several profiles is an error rather than a silent guess.
fn single_machine(config_dir: &Path) -> Result<String> {
    let mut ids = slicebear_core::config::machine_ids(config_dir).with_context(|| {
        format!(
            "could not read the config directory {}",
            config_dir.display()
        )
    })?;
    match ids.len() {
        0 => anyhow::bail!(
            "no machine profiles in {}: add <id>.toml and pass --machine <id>",
            config_dir.display()
        ),
        1 => Ok(ids.remove(0)),
        _ => anyhow::bail!(
            "--machine is required: {} holds several profiles ({})",
            config_dir.display(),
            ids.join(", ")
        ),
    }
}

/// The material to use when `--material` is omitted: `pla` when the library defines it,
/// otherwise the only material it defines. Several materials without pla is an error
/// rather than a silent pick.
fn default_material(config_dir: &Path) -> Result<String> {
    let path = config_dir.join("materials.toml");
    let library = slicebear_core::config::load_materials(&path)
        .with_context(|| format!("could not load {}", path.display()))?;
    if library.materials.contains_key("pla") {
        return Ok("pla".to_string());
    }
    let mut ids: Vec<String> = library.materials.keys().cloned().collect();
    if ids.len() == 1 {
        return Ok(ids.remove(0));
    }
    anyhow::bail!(
        "--material is required: {} defines {}",
        path.display(),
        ids.join(", ")
    )
}

fn run(args: SliceArgs) -> Result<()> {
    let machine = match args.machine {
        Some(id) => id,
        None => single_machine(&args.config_dir)?,
    };
    let material = match args.material {
        Some(id) => id,
        None => default_material(&args.config_dir)?,
    };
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
    let wall_ordering = stage_five_choice(
        args.wall_ordering,
        "wall-ordering",
        &["inner_outer", "outer_inner", "inner_outer_inner"],
    )?;
    let perimeter_engine = stage_five_choice(
        args.perimeter_engine,
        "perimeter-engine",
        &["classic", "arachne"],
    )?;
    let seam_position = stage_five_choice(
        args.seam_position,
        "seam-position",
        &["nearest", "aligned", "rear"],
    )?;
    if let Some(length) = args.scarf_length {
        if !(1.0..=30.0).contains(&length) {
            anyhow::bail!("--scarf-length must be between 1 and 30 mm");
        }
    }
    if let Some(steps) = args.scarf_steps {
        if !(4..=64).contains(&steps) {
            anyhow::bail!("--scarf-steps must be between 4 and 64");
        }
    }

    let request = SliceRequest {
        model: args.model,
        config_dir: args.config_dir,
        machine_id: machine,
        material_id: material,
        preset,
        output: args.output,
        overrides: Overrides {
            layer_height_mm: args.layer_height,
            perimeters: args.perimeters,
            infill_density,
            infill_pattern,
            adaptive: args.adaptive,
            overhang_cooling: args.overhang_cooling,
            supports: args.supports,
            wall_ordering,
            perimeter_engine,
            reverse_on_odd_overhangs: args.reverse_on_odd_overhangs.then_some(true),
            scarf_seams: args.scarf_seams.then_some(true),
            scarf_length_mm: args.scarf_length,
            scarf_steps: args.scarf_steps,
            seam_position,
        },
        dispatch: args.dispatch,
    };

    let report = slice(&request).with_context(|| "slicing failed".to_string())?;
    if !args.quiet {
        print_report(&report);
    }
    Ok(())
}

/// Accept either CLI spelling (`inner-outer`) or profile spelling (`inner_outer`).
fn stage_five_choice(
    value: Option<String>,
    flag: &str,
    allowed: &[&str],
) -> Result<Option<String>> {
    let Some(value) = value else {
        return Ok(None);
    };
    let normalized = value.replace('-', "_");
    if allowed.contains(&normalized.as_str()) {
        Ok(Some(normalized))
    } else {
        anyhow::bail!(
            "--{flag} must be one of {} (got '{value}')",
            allowed.join(", ")
        )
    }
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
    if report.adaptive {
        println!(
            "layers     {} (adaptive {:.3}..{:.3} mm)",
            report.layers, report.layer_height_min_mm, report.layer_height_max_mm
        );
    } else {
        println!("layers     {}", report.layers);
    }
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
    if report.stats.overhang_paths > 0 {
        println!(
            "cooling    {} overhang path(s), {} CPAP boost(s)",
            report.stats.overhang_paths, report.stats.fan_boosts
        );
    }
    if report.stats.flow_limited_paths > 0 {
        println!(
            "flow       {} path(s) slowed by the hotend ceiling (slowest {:.1} mm/s)",
            report.stats.flow_limited_paths, report.stats.flow_limited_min_mm_s
        );
    }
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
    if let Some(dispatch) = &report.dispatch {
        println!(
            "dispatch   {} -> {} (started {}, woke {})",
            dispatch.protocol, dispatch.target, dispatch.started, dispatch.woke
        );
    }
}

fn run_calibrate(args: CalibrateArgs) -> Result<()> {
    let firmware = match args.firmware.to_ascii_lowercase().as_str() {
        "marlin" => Firmware::Marlin,
        _ => Firmware::Klipper,
    };
    let kind = match args.mode {
        CalibrateMode::Temp => CalibrationKind::TempTower {
            start_c: args.start.unwrap_or(220.0),
            end_c: args.end.unwrap_or(190.0),
            step_c: args.step.unwrap_or(5.0),
            step_height_mm: args.step_height,
        },
        CalibrateMode::Pa => CalibrationKind::PressureAdvanceTower {
            start_pa: args.start.unwrap_or(0.0),
            end_pa: args.end.unwrap_or(0.08),
            step_pa: args.step.unwrap_or(0.01),
            step_height_mm: args.step_height,
            smooth_time_s: args.smooth_time,
        },
        CalibrateMode::Flow => CalibrationKind::MaxFlowTower {
            start_mm3_s: args.start.unwrap_or(10.0),
            end_mm3_s: args.end.unwrap_or(25.0),
            step_mm3_s: args.step.unwrap_or(2.5),
            step_height_mm: args.step_height,
        },
    };
    let params = CalibrationParams {
        firmware,
        layer_height_mm: args.layer_height,
        line_width_mm: args.line_width,
        bed_temp_c: args.bed_temp,
        nozzle_temp_c: args.nozzle_temp,
        ..CalibrationParams::default()
    };
    let out = calibration::generate(&kind, &params);
    std::fs::write(&args.output, &out.gcode)
        .with_context(|| format!("failed to write {}", args.output.display()))?;
    println!(
        "Wrote {} ({} bands, {} layers, {:.1} mm tall)",
        args.output.display(),
        out.steps,
        out.layers,
        out.total_height_mm
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_config_dir(name: &str, files: &[&str]) -> PathBuf {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("slicebear-cli-{name}-{nanos}"));
        std::fs::create_dir_all(&dir).unwrap();
        for file in files {
            // A profile is any TOML with a `[machine]` table; the tests never parse these.
            let content = if *file == "materials.toml" {
                ""
            } else {
                "[machine]\n"
            };
            std::fs::write(dir.join(file), content).unwrap();
        }
        dir
    }

    const PETG: &str = r#"
[materials.petg]
name = "PETG"
nozzle_temp_c = 240
first_layer_nozzle_temp_c = 245
bed_temp_c = 80
first_layer_bed_temp_c = 80
max_volumetric_flow_mm3_s = 12.0
fan_min_pct = 20
fan_max_pct = 50
bridge_fan_pct = 60
disable_fan_first_layers = 3
full_fan_speed_layer = 6
retract_multiplier = 1.15
avoid_crossing_perimeters = true
preferred_infill = "grid"
support_z_gap_mm = 0.25
auto_brim_mm = 4.0
first_layer_z_offset_mm = 0.04
"#;

    const ASA: &str = r#"
[materials.asa]
name = "ASA"
nozzle_temp_c = 260
first_layer_nozzle_temp_c = 265
bed_temp_c = 100
first_layer_bed_temp_c = 100
max_volumetric_flow_mm3_s = 10.0
fan_min_pct = 10
fan_max_pct = 40
bridge_fan_pct = 50
disable_fan_first_layers = 4
full_fan_speed_layer = 8
retract_multiplier = 1.0
avoid_crossing_perimeters = true
preferred_infill = "rectilinear"
support_z_gap_mm = 0.25
auto_brim_mm = 5.0
first_layer_z_offset_mm = 0.0
"#;

    #[test]
    fn one_machine_is_selected_without_a_flag() {
        let dir = temp_config_dir("single", &["myprinter.toml", "materials.toml"]);
        assert_eq!(single_machine(&dir).unwrap(), "myprinter");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn several_machines_require_the_flag() {
        let dir = temp_config_dir("several", &["b.toml", "a.toml", "materials.toml"]);
        let error = single_machine(&dir).unwrap_err().to_string();
        assert!(error.contains("--machine"), "{error}");
        assert!(error.contains("a, b"), "{error}");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_directory_without_profiles_says_so() {
        let dir = temp_config_dir("empty", &["materials.toml"]);
        let error = single_machine(&dir).unwrap_err().to_string();
        assert!(error.contains("no machine profiles"), "{error}");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_notes_file_does_not_block_automatic_selection() {
        let dir = temp_config_dir("notes", &["myprinter.toml", "settings.toml"]);
        std::fs::write(dir.join("settings.toml"), "[ui]\ntheme = \"dark\"\n").unwrap();
        assert_eq!(single_machine(&dir).unwrap(), "myprinter");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_material_default_is_pla_when_the_library_has_it() {
        let dir = slicebear_core::paths::examples_dir();
        assert_eq!(default_material(&dir).unwrap(), "pla");
    }

    #[test]
    fn a_library_without_pla_selects_its_only_material() {
        let dir = temp_config_dir("petg", &["materials.toml"]);
        std::fs::write(dir.join("materials.toml"), PETG).unwrap();
        assert_eq!(default_material(&dir).unwrap(), "petg");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn several_materials_without_pla_require_the_flag() {
        let dir = temp_config_dir("ambiguous", &["materials.toml"]);
        std::fs::write(dir.join("materials.toml"), format!("{PETG}{ASA}")).unwrap();
        let error = default_material(&dir).unwrap_err().to_string();
        assert!(error.contains("--material"), "{error}");
        assert!(error.contains("asa, petg"), "{error}");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn stage_five_choices_accept_cli_and_profile_spellings() {
        assert_eq!(
            stage_five_choice(
                Some("inner-outer-inner".to_string()),
                "wall-ordering",
                &["inner_outer", "outer_inner", "inner_outer_inner"],
            )
            .unwrap()
            .as_deref(),
            Some("inner_outer_inner")
        );
        assert_eq!(
            stage_five_choice(
                Some("arachne".to_string()),
                "perimeter-engine",
                &["classic", "arachne"]
            )
            .unwrap()
            .as_deref(),
            Some("arachne")
        );
        let error = stage_five_choice(
            Some("left".to_string()),
            "seam-position",
            &["nearest", "aligned", "rear"],
        )
        .unwrap_err()
        .to_string();
        assert!(error.contains("--seam-position"), "{error}");
        assert!(error.contains("nearest, aligned, rear"), "{error}");
    }
}
