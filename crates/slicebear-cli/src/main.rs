//! SliceBear command line interface.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use clap::{Args, Parser, Subcommand, ValueEnum};

use slicebear_core::calibration::{self, CalibrationKind, CalibrationParams};
use slicebear_core::config::{self, Firmware};
use slicebear_core::gcode::{format_cost, format_duration};
use slicebear_core::mesh::Mesh;
use slicebear_core::planner::InfillPattern;
use slicebear_core::preset::Preset;
use slicebear_core::{slice, LayerMarker, LayerMarkerKind, Overrides, SliceReport, SliceRequest};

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
    Slice(Box<SliceArgs>),
    /// Generate a standalone calibration tower (temp, pa, or flow).
    Calibrate(Box<CalibrateArgs>),
    /// Repair an STL, OBJ or 3MF mesh and write a binary STL.
    Repair(RepairArgs),
}

#[derive(Args)]
struct RepairArgs {
    /// Input mesh: STL (binary or ASCII), OBJ, or 3MF.
    model: PathBuf,
    /// Output path for the repaired binary STL.
    #[arg(short, long)]
    output: PathBuf,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq, ValueEnum)]
enum CalibrateMode {
    Temp,
    Pa,
    Flow,
    Fingerprint,
    Master,
}

#[derive(Args)]
struct CalibrateArgs {
    /// Tower type: temp, pa, or flow.
    mode: CalibrateMode,
    /// Output G-code path.
    #[arg(short, long)]
    output: PathBuf,
    /// Directory containing <machine>.toml profiles and materials.toml.
    #[arg(long, default_value = "configs")]
    config_dir: PathBuf,
    /// Machine profile id; omit it when the directory holds exactly one profile.
    #[arg(long)]
    machine: Option<String>,
    /// Material id from materials.toml.
    #[arg(long)]
    material: Option<String>,
    /// Print preset: draft, functional, strong or fine.
    #[arg(long, default_value = "functional")]
    preset: String,
    /// Override the profile firmware: klipper or marlin.
    #[arg(long)]
    firmware: Option<String>,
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
    /// Override the profile's steady nozzle temperature in C.
    #[arg(long)]
    nozzle_temp: Option<f64>,
    /// Override the profile's first-layer bed temperature in C.
    #[arg(long)]
    bed_temp: Option<f64>,
    /// Override the profile's layer height in millimetres.
    #[arg(long)]
    layer_height: Option<f64>,
    /// Override the profile's line width in millimetres.
    #[arg(long)]
    line_width: Option<f64>,
    /// First-layer bed brim width in millimetres (0 disables).
    #[arg(long, default_value_t = 6.0)]
    brim_width: f64,
    /// Override the profile's Klipper PA smooth time in seconds.
    #[arg(long)]
    smooth_time: Option<f64>,
    /// Measured result to write into the selected profile.
    #[arg(long)]
    result: Option<f64>,
    /// Fingerprint: highest clean flow Z-height (mm).
    #[arg(long)]
    clean_flow_z: Option<f64>,
    /// Fingerprint: highest clean accel/ringing Z-height (mm).
    #[arg(long)]
    clean_accel_z: Option<f64>,
    /// Fingerprint: cleanest fan-lead band index (0-based).
    #[arg(long)]
    best_fan_band: Option<usize>,
    /// Master plate mode: new-spool (locked temp) or cold-start (temp tower above 4 mm).
    #[arg(long, default_value = "new-spool")]
    master_mode: String,
    /// Master plate optional back-right fin: none, max-flow, or vfa.
    #[arg(long, default_value = "none")]
    master_fin: String,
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

    /// Turn tree supports off even when the machine profile enables them.
    #[arg(long, conflicts_with = "supports")]
    no_supports: bool,

    /// Support style: tree or snug.
    #[arg(long, value_name = "STYLE")]
    support_style: Option<String>,

    /// Restrict supports to regions that reach the build plate directly.
    #[arg(long)]
    support_build_plate_only: bool,

    /// XY hole compensation in millimetres. Positive enlarges holes; negative shrinks them.
    #[arg(long, value_name = "MM", allow_negative_numbers = true)]
    xy_hole_compensation: Option<f64>,

    /// XY contour compensation in millimetres. Positive enlarges outer contours; negative shrinks them.
    #[arg(long, value_name = "MM", allow_negative_numbers = true)]
    xy_contour_compensation: Option<f64>,

    /// First-layer elephant-foot compensation inset in millimetres (0-1).
    #[arg(long, value_name = "MM")]
    elephant_foot_compensation: Option<f64>,

    /// Number of priming skirt loops on Layer 0 (0 disables).
    #[arg(long, value_name = "COUNT")]
    skirt_loops: Option<u32>,

    /// Brim style: full or mouse_ears.
    #[arg(long, value_name = "TYPE")]
    brim_type: Option<String>,

    /// Mouse-ear tab radius in millimetres when --brim-type mouse_ears is set.
    #[arg(long, value_name = "MM")]
    mouse_ear_radius: Option<f64>,

    /// Print a single-wall draft shield around the full height of the part.
    #[arg(long)]
    draft_shield: bool,

    /// Bed heat-soak dwell before printing, in minutes.
    #[arg(long, value_name = "MIN")]
    heat_soak_min: Option<f64>,

    /// Linear XY cooling shrinkage compensation percentage (e.g. 0.6 for ASA).
    #[arg(long, value_name = "PCT")]
    shrinkage_xy: Option<f64>,

    /// Run a low-flow ironing pass over exposed top solid surfaces.
    #[arg(long)]
    ironing: bool,

    /// Fuzzy skin amplitude on outer walls in millimetres (0 disables).
    #[arg(long, value_name = "MM")]
    fuzzy_skin_thickness: Option<f64>,

    /// Distance between fuzzy skin points in millimetres (0.1-5).
    #[arg(long, value_name = "MM")]
    fuzzy_skin_point_dist: Option<f64>,

    /// Seed for the deterministic fuzzy skin pattern.
    #[arg(long, value_name = "SEED")]
    fuzzy_skin_seed: Option<u32>,

    /// Number of gradual infill halving steps away from the skins (0 disables).
    #[arg(long, value_name = "COUNT")]
    gradual_infill_steps: Option<u32>,

    /// Height of each gradual infill step in millimetres (0.2-20).
    #[arg(long, value_name = "MM")]
    gradual_infill_step_height: Option<f64>,

    /// Extrusion multiplier for bridge paths (0.5-1.5).
    #[arg(long, value_name = "RATIO")]
    bridge_flow_ratio: Option<f64>,

    /// Print one object at a time instead of one layer across the whole plate.
    #[arg(long)]
    sequential: bool,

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

    /// Skip automatic 3D mesh repair before slicing.
    #[arg(long)]
    no_repair: bool,

    /// Pause at a zero-based layer boundary matching `; LAYER:<n>` (repeatable).
    #[arg(long, value_name = "LAYER")]
    pause_at: Vec<usize>,

    /// Manual filament color change at a zero-based `; LAYER:<n>` boundary (repeatable).
    #[arg(long, value_name = "LAYER")]
    color_change_at: Vec<usize>,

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
        Command::Slice(args) => run(*args),
        Command::Calibrate(args) => run_calibrate(*args),
        Command::Repair(args) => run_repair(args),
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

fn layer_markers_from_args(pause_at: &[usize], color_change_at: &[usize]) -> Vec<LayerMarker> {
    let mut markers = Vec::with_capacity(pause_at.len() + color_change_at.len());
    for &layer in pause_at {
        markers.push(LayerMarker {
            layer,
            kind: LayerMarkerKind::Pause,
        });
    }
    for &layer in color_change_at {
        markers.push(LayerMarker {
            layer,
            kind: LayerMarkerKind::FilamentChange,
        });
    }
    markers.sort_unstable();
    markers.dedup();
    markers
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
    if let Some(value) = args.xy_hole_compensation {
        if !(-1.0..=1.0).contains(&value) {
            anyhow::bail!("--xy-hole-compensation must be between -1 and 1 mm");
        }
    }
    if let Some(value) = args.xy_contour_compensation {
        if !(-1.0..=1.0).contains(&value) {
            anyhow::bail!("--xy-contour-compensation must be between -1 and 1 mm");
        }
    }
    if let Some(value) = args.elephant_foot_compensation {
        if !(0.0..=1.0).contains(&value) {
            anyhow::bail!("--elephant-foot-compensation must be between 0 and 1 mm");
        }
    }
    if let Some(value) = args.fuzzy_skin_thickness {
        if !(0.0..=1.5).contains(&value) {
            anyhow::bail!("--fuzzy-skin-thickness must be between 0 and 1.5 mm");
        }
    }
    if let Some(value) = args.fuzzy_skin_point_dist {
        if !(0.1..=5.0).contains(&value) {
            anyhow::bail!("--fuzzy-skin-point-dist must be between 0.1 and 5 mm");
        }
    }
    if let Some(value) = args.gradual_infill_steps {
        if value > 8 {
            anyhow::bail!("--gradual-infill-steps must be between 0 and 8");
        }
    }
    if let Some(value) = args.gradual_infill_step_height {
        if !(0.2..=20.0).contains(&value) {
            anyhow::bail!("--gradual-infill-step-height must be between 0.2 and 20 mm");
        }
    }
    if let Some(value) = args.bridge_flow_ratio {
        if !(0.5..=1.5).contains(&value) {
            anyhow::bail!("--bridge-flow-ratio must be between 0.5 and 1.5");
        }
    }
    let support_style = stage_five_choice(args.support_style, "support-style", &["tree", "snug"])?;
    let layer_markers = layer_markers_from_args(&args.pause_at, &args.color_change_at);

    let request = SliceRequest {
        model: args.model,
        config_dir: args.config_dir,
        machine_id: machine,
        material_id: material,
        preset,
        output: args.output,
        overrides: Overrides {
            brim_width_mm: None,
            support_style,
            support_build_plate_only: args.support_build_plate_only.then_some(true),
            outer_wall_width_mm: None,
            inner_wall_width_mm: None,
            infill_width_mm: None,
            top_surface_width_mm: None,
            brim_type: args.brim_type,
            mouse_ear_radius_mm: args.mouse_ear_radius,
            draft_shield: args.draft_shield.then_some(true),
            heat_soak_min: args.heat_soak_min,
            shrinkage_xy_pct: args.shrinkage_xy,
            skirt_loops: args.skirt_loops,
            xy_hole_compensation_mm: args.xy_hole_compensation,
            xy_contour_compensation_mm: args.xy_contour_compensation,
            elephant_foot_compensation_mm: args.elephant_foot_compensation,
            layer_height_mm: args.layer_height,
            perimeters: args.perimeters,
            infill_density,
            infill_pattern,
            adaptive: args.adaptive.then_some(true),
            overhang_cooling: args.overhang_cooling.then_some(true),
            supports: supports_override(args.supports, args.no_supports),
            ironing: args.ironing.then_some(true),
            fuzzy_skin_thickness_mm: args.fuzzy_skin_thickness,
            fuzzy_skin_point_dist_mm: args.fuzzy_skin_point_dist,
            fuzzy_skin_seed: args.fuzzy_skin_seed,
            gradual_infill_steps: args.gradual_infill_steps,
            gradual_infill_step_height_mm: args.gradual_infill_step_height,
            bridge_flow_ratio: args.bridge_flow_ratio,
            sequential: args.sequential.then_some(true),
            wall_ordering,
            perimeter_engine,
            reverse_on_odd_overhangs: args.reverse_on_odd_overhangs.then_some(true),
            scarf_seams: args.scarf_seams.then_some(true),
            scarf_length_mm: args.scarf_length,
            scarf_steps: args.scarf_steps,
            seam_position,
            auto_repair: args.no_repair.then_some(false),
            layer_markers,
            ..Overrides::default()
        },
        dispatch: args.dispatch,
    };

    let report = slice(&request).with_context(|| "slicing failed".to_string())?;
    if !args.quiet {
        print_report(&report);
    }
    Ok(())
}

fn run_repair(args: RepairArgs) -> Result<()> {
    let raw = Mesh::load(&args.model)
        .with_context(|| format!("could not load {}", args.model.display()))?;
    let info = raw.info(args.model.display().to_string());
    let (repaired, report) = raw.repair();
    if repaired.triangles.is_empty() {
        anyhow::bail!("repair produced an empty mesh");
    }
    repaired
        .write_binary_stl(&args.output)
        .with_context(|| format!("failed to write {}", args.output.display()))?;
    println!(
        "model      {} ({} triangles, {:.2} x {:.2} x {:.2} mm)",
        info.name, info.triangles, info.size_mm[0], info.size_mm[1], info.size_mm[2]
    );
    if report.changed() {
        println!("repaired   {}", report.summary());
    } else if report.after.needs_repair() {
        println!(
            "mesh       {} (automatic repair made no changes)",
            report.after.summary()
        );
    } else {
        println!("mesh       {}", report.after.summary());
    }
    let bytes = std::fs::metadata(&args.output).map_or(0, |meta| meta.len());
    println!(
        "output     {} ({} triangles, {} KiB)",
        args.output.display(),
        repaired.triangles.len(),
        bytes / 1024
    );
    Ok(())
}

/// The two support flags feed the one `Option<bool>` override: `--supports` is an
/// explicit yes, `--no-supports` an explicit no, and neither keeps the profile value.
fn supports_override(supports: bool, no_supports: bool) -> Option<bool> {
    if no_supports {
        Some(false)
    } else {
        supports.then_some(true)
    }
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
    if let Some(repair) = &report.mesh_repair {
        if repair.changed() {
            println!("repaired   {}", repair.summary());
        } else {
            println!(
                "mesh       {} (needs repair; automatic repair made no changes)",
                repair.after.summary()
            );
        }
    }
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
    for warning in &report.warnings {
        println!("warning    {warning}");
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
            "cooling    {} overhang path(s), {} boost(s)",
            report.stats.overhang_paths, report.stats.overhang_boosts
        );
    }
    if report.stats.bridge_boosts > 0 {
        println!("bridge     {} fan raise(s)", report.stats.bridge_boosts);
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
        "filament   {:.1} mm ({:.2} cm3, {:.2} g)",
        report.stats.filament_mm,
        report.stats.volume_mm3 / 1000.0,
        report.stats.filament_g
    );
    println!(
        "time       {} (estimate with acceleration, moves only)",
        format_duration(report.stats.print_seconds)
    );
    if report.stats.cost > 0.0 {
        println!(
            "cost       {} (material, rough)",
            format_cost(report.stats.cost, &report.material_currency)
        );
    } else {
        println!("cost       set cost_per_kg in the material to show a price");
    }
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
    let machine_id = match args.machine {
        Some(id) => id,
        None => single_machine(&args.config_dir)?,
    };
    let material_id = match args.material {
        Some(id) => id,
        None => default_material(&args.config_dir)?,
    };
    let preset = Preset::parse(&args.preset).map_err(|error| anyhow::anyhow!(error.to_string()))?;

    let machine_path = config::machine_path(&args.config_dir, &machine_id)?;
    let machine = config::load_machine(&machine_path)
        .with_context(|| format!("could not load {}", machine_path.display()))?;
    let materials_path = args.config_dir.join("materials.toml");
    let library = config::load_materials(&materials_path)
        .with_context(|| format!("could not load {}", materials_path.display()))?;
    let material = library.get(&material_id)?.resolved(&machine.machine.id);
    let profile = config::resolve_for_print(&machine, preset.label(), &material_id)?;
    let mut params = CalibrationParams::from_profiles(&profile, &material, preset.label());

    if let Some(firmware) = args.firmware.as_deref() {
        params.firmware = match firmware.to_ascii_lowercase().as_str() {
            "marlin" => Firmware::Marlin,
            "klipper" => Firmware::Klipper,
            other => anyhow::bail!("--firmware must be klipper or marlin (got '{other}')"),
        };
    }
    if let Some(value) = args.nozzle_temp {
        params.nozzle_temp_c = value;
    }
    if let Some(value) = args.bed_temp {
        params.bed_temp_c = value;
    }
    if let Some(value) = args.layer_height {
        params.layer_height_mm = value;
    }
    if let Some(value) = args.line_width {
        params.line_width_mm = value;
    }
    params.brim_width_mm = args.brim_width;
    if let Some(value) = args.smooth_time {
        params.pressure_advance_smooth_time_s = Some(value);
    }

    let fingerprint_plan = if matches!(args.mode, CalibrateMode::Fingerprint) {
        Some(slicebear_core::solver::fingerprint::build_fingerprint_plan(
            machine.traits.as_ref(),
            &material.polymer_thermal_props(),
        ))
    } else {
        None
    };
    let (suggested_start, suggested_end, suggested_step) = match args.mode {
        CalibrateMode::Temp => params.suggested_temp_range(),
        CalibrateMode::Pa => params.suggested_pa_range(),
        CalibrateMode::Flow => params.suggested_flow_range(),
        CalibrateMode::Fingerprint => {
            let plan = fingerprint_plan.as_ref().unwrap();
            (plan.flow_start_mm3_s, plan.flow_end_mm3_s, 5.0)
        }
        CalibrateMode::Master => (0.0, 0.0, 0.0),
    };
    let start = args.start.unwrap_or(suggested_start);
    let end = args.end.unwrap_or(suggested_end);
    let step = args.step.unwrap_or(suggested_step);
    let mut master_summary: Option<String> = None;
    let kind = match args.mode {
        CalibrateMode::Temp => CalibrationKind::TempTower {
            start_c: start,
            end_c: end,
            step_c: step,
            step_height_mm: args.step_height,
        },
        CalibrateMode::Pa => CalibrationKind::PressureAdvanceTower {
            start_pa: start,
            end_pa: end,
            step_pa: step,
            step_height_mm: args.step_height,
            smooth_time_s: params.pressure_advance_smooth_time_s,
        },
        CalibrateMode::Flow => CalibrationKind::MaxFlowTower {
            start_mm3_s: start,
            end_mm3_s: end,
            step_mm3_s: step,
            step_height_mm: args.step_height,
        },
        CalibrateMode::Fingerprint => CalibrationKind::HardwareFingerprint {
            plan: fingerprint_plan.clone().unwrap(),
        },
        CalibrateMode::Master => {
            use slicebear_core::master_cal::{MasterCalConfig, MasterOptionalFin};
            let mut cfg = match args.master_mode.to_ascii_lowercase().as_str() {
                "new-spool" | "new_spool" => MasterCalConfig::new_spool(&params),
                "cold-start" | "cold_start" => MasterCalConfig::cold_start(&params),
                other => {
                    anyhow::bail!("--master-mode must be new-spool or cold-start (got '{other}')")
                }
            };
            cfg.optional_fin = match args.master_fin.to_ascii_lowercase().as_str() {
                "none" | "off" => MasterOptionalFin::None,
                "max-flow" | "max_flow" => MasterOptionalFin::MaxFlow,
                "vfa" | "vfa-sweep" | "vfa_sweep" => MasterOptionalFin::VfaSweep,
                other => {
                    anyhow::bail!("--master-fin must be none, max-flow, or vfa (got '{other}')")
                }
            };
            master_summary = Some(format!(
                "mode={} fin={}",
                cfg.mode.slug(),
                cfg.optional_fin.label()
            ));
            CalibrationKind::MasterPlate {
                config: Box::new(cfg),
            }
        }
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
    println!(
        "profile    {} / {} / {} ({:?})",
        params.machine_name, params.material_name, params.preset_id, params.firmware
    );
    println!(
        "bed        centre X{:.1} Y{:.1}; nozzle {:.0} C; bed {:.0} C",
        params.center_x, params.center_y, params.nozzle_temp_c, params.bed_temp_c
    );
    let fan_full = params.full_fan_layer();
    println!(
        "fan        {:.0}-{:.0}% (off {} layers, full at {}); PA {}",
        params.fan_min_pct,
        params.fan_max_pct,
        params.disable_fan_first_layers,
        fan_full,
        params
            .pressure_advance
            .map(|pa| format!("{pa:.4}"))
            .unwrap_or_else(|| "not set".to_string())
    );
    println!(
        "speeds     base {:.0}, external {:.0} mm/s; flow limit {:.1} mm3/s; start/end macros from the profile",
        params.base_speed_mm_s, params.external_perimeter_speed_mm_s, params.flow_limit_mm3_s
    );
    if matches!(args.mode, CalibrateMode::Flow) {
        println!(
            "flow test  {:.2} mm test width; first layer {:.0} mm/s",
            params.flow_test_line_width_mm(end.max(start)),
            params.first_layer_speed_mm_s
        );
    }

    if let Some(summary) = &master_summary {
        println!("master     {summary}");
    }
    if let Some(plan) = &fingerprint_plan {
        println!(
            "fingerprint flow {:.1}..{:.1} mm3/s | accel {:.0}..{:.0} mm/s2 | fan_lead {:?} ms",
            plan.flow_start_mm3_s,
            plan.flow_end_mm3_s,
            plan.accel_start_mm_s2,
            plan.accel_end_mm_s2,
            plan.fan_lead_bands_ms
        );
        if let (Some(flow_z), Some(accel_z), Some(fan_band)) =
            (args.clean_flow_z, args.clean_accel_z, args.best_fan_band)
        {
            let meas = slicebear_core::solver::fingerprint::FingerprintMeasurement {
                clean_flow_z_mm: flow_z,
                clean_accel_z_mm: accel_z,
                best_fan_band_idx: fan_band,
            };
            let writes =
                calibration::write_fingerprint_result(&args.config_dir, &machine, plan, meas)?;
            for write in writes {
                println!(
                    "result     {} = {:.4} -> {} [{}]",
                    write.key,
                    write.value,
                    write.path.display(),
                    write.section
                );
            }
        }
    } else if matches!(args.mode, CalibrateMode::Master) {
        if args.result.is_some() {
            println!(
                "note       --result is ignored for master plate; enter individual measurements in the desktop Calibrate tab"
            );
        }
    } else if let Some(value) = args.result {
        let write = calibration::write_result(
            &args.config_dir,
            &machine,
            &material_id,
            kind.result_kind(),
            value,
        )?;
        println!(
            "result     {} = {:.4} -> {} [{}]",
            write.key,
            write.value,
            write.path.display(),
            write.section
        );
    }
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
# docs/SPEC.md: PETG runs with no part fan.
fan_min_pct = 0
fan_max_pct = 0
bridge_fan_pct = 0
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
    fn the_layer_marker_flags_parse_repeated_layers() {
        let cli = Cli::try_parse_from([
            "slicebear",
            "slice",
            "model.stl",
            "--output",
            "out.gcode",
            "--pause-at",
            "7",
            "--pause-at",
            "3",
            "--color-change-at",
            "5",
            "--color-change-at",
            "5",
        ])
        .unwrap();
        let Command::Slice(args) = cli.command else {
            panic!("expected the slice command")
        };
        assert_eq!(args.pause_at, vec![7, 3]);
        assert_eq!(args.color_change_at, vec![5, 5]);
        let markers = layer_markers_from_args(&args.pause_at, &args.color_change_at);
        assert_eq!(
            markers,
            vec![
                LayerMarker {
                    layer: 3,
                    kind: LayerMarkerKind::Pause,
                },
                LayerMarker {
                    layer: 5,
                    kind: LayerMarkerKind::FilamentChange,
                },
                LayerMarker {
                    layer: 7,
                    kind: LayerMarkerKind::Pause,
                },
            ]
        );
    }

    #[test]
    fn the_supports_flags_pick_all_three_states() {
        assert_eq!(supports_override(false, false), None);
        assert_eq!(supports_override(true, false), Some(true));
        assert_eq!(supports_override(false, true), Some(false));
    }

    #[test]
    fn the_compensation_flags_parse_positive_and_negative_values() {
        let cli = Cli::try_parse_from([
            "slicebear",
            "slice",
            "model.stl",
            "--output",
            "out.gcode",
            "--xy-hole-compensation",
            "-0.2",
            "--xy-contour-compensation",
            "0.3",
            "--elephant-foot-compensation",
            "0.15",
        ])
        .unwrap();
        let Command::Slice(args) = cli.command else {
            panic!("expected the slice command")
        };
        assert_eq!(args.xy_hole_compensation, Some(-0.2));
        assert_eq!(args.xy_contour_compensation, Some(0.3));
        assert_eq!(args.elephant_foot_compensation, Some(0.15));
    }

    #[test]
    fn the_repair_command_parses_input_and_output() {
        let cli =
            Cli::try_parse_from(["slicebear", "repair", "broken.stl", "-o", "fixed.stl"]).unwrap();
        let Command::Repair(args) = cli.command else {
            panic!("expected the repair command")
        };
        assert_eq!(args.model, PathBuf::from("broken.stl"));
        assert_eq!(args.output, PathBuf::from("fixed.stl"));
    }

    #[test]
    fn repair_command_writes_a_manifold_binary_stl() {
        let dir = std::env::temp_dir().join(format!("slicebear-cli-repair-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let input = dir.join("open-tetra.stl");
        let output = dir.join("repaired.stl");
        let faces = [
            [[0.0, 0.0, 0.0], [0.0, 10.0, 0.0], [10.0, 0.0, 0.0]],
            [[0.0, 0.0, 0.0], [0.0, 0.0, 10.0], [0.0, 10.0, 0.0]],
            [[0.0, 0.0, 0.0], [10.0, 0.0, 0.0], [0.0, 0.0, 10.0]],
        ];
        let mut stl = String::from("solid open\n");
        for face in faces {
            stl.push_str("facet normal 0 0 0\n  outer loop\n");
            for vertex in face {
                stl.push_str(&format!(
                    "    vertex {} {} {}\n",
                    vertex[0], vertex[1], vertex[2]
                ));
            }
            stl.push_str("  endloop\nendfacet\n");
        }
        stl.push_str("endsolid open\n");
        std::fs::write(&input, stl).unwrap();
        let raw = Mesh::load(&input).unwrap();
        assert!(!raw.diagnose().is_manifold());

        run_repair(RepairArgs {
            model: input,
            output: output.clone(),
        })
        .unwrap();
        let reloaded = Mesh::load(&output).unwrap();
        assert!(reloaded.diagnose().is_manifold());
        assert_eq!(reloaded.triangles.len(), 4);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_no_supports_flag_parses() {
        let cli = Cli::try_parse_from([
            "slicebear",
            "slice",
            "model.stl",
            "--output",
            "out.gcode",
            "--no-supports",
        ])
        .unwrap();
        let Command::Slice(args) = cli.command else {
            panic!("expected the slice command")
        };
        assert!(args.no_supports);
        assert!(!args.supports);
    }

    #[test]
    fn the_two_supports_flags_conflict() {
        let error = Cli::try_parse_from([
            "slicebear",
            "slice",
            "model.stl",
            "--output",
            "out.gcode",
            "--supports",
            "--no-supports",
        ])
        .err()
        .expect("the two support flags must conflict")
        .to_string();
        assert!(error.contains("--supports"), "{error}");
        assert!(error.contains("--no-supports"), "{error}");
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

    #[test]
    fn master_calibrate_cli_parses_mode_and_fin_flags() {
        let cli = Cli::try_parse_from([
            "slicebear",
            "calibrate",
            "master",
            "--master-mode",
            "cold-start",
            "--master-fin",
            "max-flow",
            "-o",
            "out.gcode",
        ])
        .unwrap();
        let Command::Calibrate(args) = cli.command else {
            panic!("expected calibrate command");
        };
        assert_eq!(args.mode, CalibrateMode::Master);
        assert_eq!(args.master_mode, "cold-start");
        assert_eq!(args.master_fin, "max-flow");
        assert_eq!(args.output, PathBuf::from("out.gcode"));
    }
}
