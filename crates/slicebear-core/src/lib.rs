//! SliceBear core: a deterministic, headless slicing engine for 3D printers described by
//! TOML machine profiles — delta and Cartesian kinematics, Klipper and Marlin G-code.
//! The `configs/` profiles are example machines; `examples/` ships generic templates.
//!
//! Pipeline: TOML profiles -> STL import -> fixed-height slicing -> perimeter and
//! infill planning with `i_overlay` -> envelope-checked G-code -> audit.

pub mod arc_fitting;
pub mod benchbear;
pub mod best_practices;
pub mod calibration;
pub mod config;
pub mod dispatch;
pub mod error;
pub mod gcode;
pub mod geom;
pub mod infill;
pub mod introspect;
pub mod machine;
pub mod master_cal;
pub mod mesh;
pub mod mesh_repair;
pub mod objects;
pub mod paint;
pub mod physics;
pub mod placement;
pub mod planar_cut;
pub mod planner;
pub mod preset;
pub mod quick_tune;
mod roof;
pub mod slicer;
pub mod solver;
pub mod support;
pub mod thermal;
pub mod thumbnail;
pub mod tuning;
pub mod updater;

pub use benchbear::{LoggedPrintJob, PrintJobLog};
pub use config::{FlowLimit, MachineProfile, Material, MaterialLibrary};
pub use dispatch::{DispatchReport, PrintOutcome};
pub use error::{Error, Result};
pub use gcode::{Audit, Stats};
pub use machine::{Machine, Point3};
pub use mesh::{Mesh, ModelInfo};
pub use mesh_repair::{split_components, split_components_indexed, MeshDiagnostics, RepairReport};
pub use paint::{PaintKind, PaintedFace};
pub use placement::{orient, overlapping_pairs, pack_parts, pack_plates, PackedPart, PackedPlate};
pub use planar_cut::{cut_mesh, cut_mesh_with_options, CutOptions, CutPlane, DowelSockets};
pub use planner::{InfillPattern, PlanSettings, PlannedLayer};
pub use preset::{Preset, PresetParams};

use std::path::{Path, PathBuf};

/// Locations of the bundled configuration and test fixtures.
pub mod paths {
    use std::path::PathBuf;

    pub fn project_root() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
    }

    pub fn config_dir() -> PathBuf {
        project_root().join("configs")
    }

    pub fn config_file(name: &str) -> PathBuf {
        config_dir().join(name)
    }

    /// Generic, copyable machine profiles and their starter material library.
    pub fn examples_dir() -> PathBuf {
        project_root().join("examples")
    }

    pub fn test_model() -> PathBuf {
        project_root().join("tests").join("100mm_test_cube.stl")
    }
}

/// The kind of manual intervention requested at a layer boundary.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum LayerMarkerKind {
    Pause,
    FilamentChange,
}

impl LayerMarkerKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Pause => "pause",
            Self::FilamentChange => "color change",
        }
    }
}

/// A pause or filament swap at a zero-based `; LAYER:<n>` boundary.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct LayerMarker {
    pub layer: usize,
    pub kind: LayerMarkerKind,
}

/// Overrides for one Z band of the print.
///
/// A layer belongs to the band when its top Z is at least `z_min_mm` and less than
/// `z_max_mm`. Bands apply in list order; a later value wins over an earlier one.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct ZRangeModifier {
    pub z_min_mm: f64,
    pub z_max_mm: f64,
    pub layer_height_mm: Option<f64>,
    pub perimeters: Option<u32>,
    pub infill_density: Option<f64>,
}

/// Overrides for one part on the plate.
///
/// `object` is the zero-based part index on the active plate. Printer paths are
/// matched to the part hull, and the override wins over a Z-band value.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct ObjectOverride {
    pub object: usize,
    pub perimeters: Option<u32>,
    pub infill_density: Option<f64>,
}

/// Optional command line overrides applied on top of the preset.
#[derive(Debug, Clone, Default)]
pub struct Overrides {
    pub layer_height_mm: Option<f64>,
    pub perimeters: Option<u32>,
    pub infill_density: Option<f64>,
    pub infill_pattern: Option<InfillPattern>,
    /// Surface-slope adaptive layer height. `None` keeps the machine profile value;
    /// `Some` turns it on or off, so an explicit choice wins in both directions.
    pub adaptive: Option<bool>,
    /// Raise the fan on overhang paths. `None` keeps the machine profile value;
    /// `Some` turns it on or off.
    pub overhang_cooling: Option<bool>,
    /// Turn tree supports on or off. `None` keeps the machine profile value, so an
    /// explicit choice wins in both directions.
    pub supports: Option<bool>,
    pub support_style: Option<String>,
    pub support_build_plate_only: Option<bool>,
    pub outer_wall_width_mm: Option<f64>,
    pub inner_wall_width_mm: Option<f64>,
    pub infill_width_mm: Option<f64>,
    pub top_surface_width_mm: Option<f64>,
    pub brim_width_mm: Option<f64>,
    pub brim_type: Option<String>,
    pub mouse_ear_radius_mm: Option<f64>,
    pub draft_shield: Option<bool>,
    pub heat_soak_min: Option<f64>,
    pub shrinkage_xy_pct: Option<f64>,
    pub skirt_loops: Option<u32>,
    /// Optional runtime override for XY hole compensation in millimetres.
    pub xy_hole_compensation_mm: Option<f64>,
    /// Optional runtime override for XY contour compensation in millimetres.
    pub xy_contour_compensation_mm: Option<f64>,
    /// Optional runtime override for first-layer elephant-foot compensation.
    pub elephant_foot_compensation_mm: Option<f64>,
    /// Run or skip the low-flow ironing pass. `None` keeps the profile value.
    pub ironing: Option<bool>,
    /// Outer-wall fuzzy skin amplitude, distance and seed. `None` keeps the profile value.
    pub fuzzy_skin_thickness_mm: Option<f64>,
    pub fuzzy_skin_point_dist_mm: Option<f64>,
    pub fuzzy_skin_seed: Option<u32>,
    /// Gradual sparse-infill halving steps and step height.
    pub gradual_infill_steps: Option<u32>,
    pub gradual_infill_step_height_mm: Option<f64>,
    /// Bridge extrusion multiplier. `None` keeps the profile value.
    pub bridge_flow_ratio: Option<f64>,
    /// Print one object at a time. `None` keeps the profile value.
    pub sequential: Option<bool>,
    /// Optional runtime override for the perimeter path sequence.
    pub wall_ordering: Option<String>,
    pub perimeter_engine: Option<String>,
    pub reverse_on_odd_overhangs: Option<bool>,
    /// Optional runtime override for experimental scarf seams.
    pub scarf_seams: Option<bool>,
    pub scarf_length_mm: Option<f64>,
    pub scarf_steps: Option<u32>,
    pub seam_position: Option<String>,
    /// Automatic 3D mesh repair before slicing. `None` defaults to `true`.
    pub auto_repair: Option<bool>,
    /// Optional per-spool / per-job runtime calibration overrides.
    pub nozzle_temp_c: Option<f64>,
    pub bed_temp_c: Option<f64>,
    pub flow_ratio: Option<f64>,
    pub max_volumetric_flow_mm3_s: Option<f64>,
    pub pressure_advance: Option<f64>,
    pub retract_override_mm: Option<f64>,
    pub wipe_mm: Option<f64>,
    /// Pause and manual filament change markers, indexed like `; LAYER:<n>`.
    pub layer_markers: Vec<LayerMarker>,
    /// Per-Z-band layer height, perimeter and infill overrides.
    pub z_range_modifiers: Vec<ZRangeModifier>,
    /// Per-part perimeter and infill overrides, keyed by plate part index.
    pub object_overrides: Vec<ObjectOverride>,
}

#[derive(Debug, Clone)]
pub struct SliceRequest {
    pub model: PathBuf,
    pub config_dir: PathBuf,
    pub machine_id: String,
    pub material_id: String,
    pub preset: Preset,
    pub output: PathBuf,
    pub overrides: Overrides,
    /// Upload/copy the finished G-code using the machine's `[network]` block.
    pub dispatch: bool,
}

#[derive(Debug, Clone)]
pub struct SliceReport {
    pub machine_name: String,
    pub machine_id: String,
    pub material_name: String,
    /// Currency label for the rough material cost, empty when the material has none.
    pub material_currency: String,
    pub preset: Preset,
    pub flow: FlowLimit,
    pub model: ModelInfo,
    pub mesh_repair: Option<RepairReport>,
    pub layers: usize,
    pub open_chains: usize,
    /// Non-fatal profile warnings, such as a polymer and temperature mismatch.
    pub warnings: Vec<String>,
    pub adaptive: bool,
    pub layer_height_min_mm: f64,
    pub layer_height_max_mm: f64,
    pub envelope: String,
    pub stats: Stats,
    pub audit: Audit,
    pub output: PathBuf,
    pub output_bytes: u64,
    pub dispatch: Option<DispatchReport>,
}

/// Slice a model from disk and write the G-code.
pub fn slice(request: &SliceRequest) -> Result<SliceReport> {
    let model = mesh::Mesh::load(&request.model)?;
    let file_name = request
        .model
        .file_name()
        .map(|name| name.to_string_lossy().to_string())
        .unwrap_or_else(|| request.model.display().to_string());
    slice_mesh(request, model, file_name)
}

/// Slice a mesh that has not yet been placed. The CLI's [`slice`] is the one-file wrapper
/// around this function; [`slice_plate`] is the corresponding entry point for the UI's
/// already positioned plate.
pub fn slice_mesh(
    request: &SliceRequest,
    model: mesh::Mesh,
    file_name: impl Into<String>,
) -> Result<SliceReport> {
    let (model, mesh_repair) = repair_mesh_for_slice(request, model);
    slice_impl(request, model, file_name, true, None, None, mesh_repair)
}

/// Repair one mesh before slicing when automatic repair is on. A clean manifold takes
/// the no-op fast path. Unfixable defects are kept so callers can report them.
fn repair_mesh_for_slice(
    request: &SliceRequest,
    mesh: mesh::Mesh,
) -> (mesh::Mesh, Option<RepairReport>) {
    if !request.overrides.auto_repair.unwrap_or(true) {
        return (mesh, None);
    }
    let (repaired, report) = mesh.repair();
    let keep = report.changed() || report.after.needs_repair();
    (repaired, keep.then_some(report))
}

/// Repair each packed part before merging, so object bounds and painted faces describe
/// the geometry that is actually sliced.
fn repair_parts_for_slice(
    request: &SliceRequest,
    parts: &[placement::PackedPart],
) -> (Vec<placement::PackedPart>, Option<RepairReport>) {
    if !request.overrides.auto_repair.unwrap_or(true) {
        return (parts.to_vec(), None);
    }
    let mut repaired_parts = parts.to_vec();
    let mut combined = RepairReport::default();
    let mut keep = false;
    for part in &mut repaired_parts {
        let (repaired, report) = part.mesh.repair();
        if report.changed() {
            part.mesh = repaired;
        }
        keep |= report.changed() || report.after.needs_repair();
        combined.before = add_diagnostics(&combined.before, &report.before);
        combined.after = add_diagnostics(&combined.after, &report.after);
        combined.welded_vertices += report.welded_vertices;
        combined.removed_degenerate += report.removed_degenerate;
        combined.removed_duplicates += report.removed_duplicates;
        combined.flipped_triangles += report.flipped_triangles;
        combined.holes_filled += report.holes_filled;
        combined.added_triangles += report.added_triangles;
    }
    (repaired_parts, keep.then_some(combined))
}

fn add_diagnostics(a: &MeshDiagnostics, b: &MeshDiagnostics) -> MeshDiagnostics {
    MeshDiagnostics {
        triangles: a.triangles + b.triangles,
        degenerate_triangles: a.degenerate_triangles + b.degenerate_triangles,
        duplicate_triangles: a.duplicate_triangles + b.duplicate_triangles,
        boundary_edges: a.boundary_edges + b.boundary_edges,
        non_manifold_edges: a.non_manifold_edges + b.non_manifold_edges,
        inconsistent_edges: a.inconsistent_edges + b.inconsistent_edges,
        open_loops: a.open_loops + b.open_loops,
        components: a.components + b.components,
        inverted_components: a.inverted_components + b.inverted_components,
    }
}

/// Slice a mesh whose parts are already positioned on the bed. Auto-orientation and
/// packing in [`placement`] produce this form, so the pipeline must not centre the merged
/// plate again (that would undo the packing). A merged plate has lost its parts, so it
/// cannot be tagged: use [`slice_plate`] to keep one object per part.
pub fn slice_packed(
    request: &SliceRequest,
    model: mesh::Mesh,
    file_name: impl Into<String>,
) -> Result<SliceReport> {
    let (model, mesh_repair) = repair_mesh_for_slice(request, model);
    slice_impl(
        request,
        model,
        file_name,
        false,
        Some(Vec::new()),
        None,
        mesh_repair,
    )
}

/// Slice a packed plate and keep the identity of each part, so the firmware can cancel
/// or exclude one object and mesh only the printed area.
pub fn slice_plate(
    request: &SliceRequest,
    parts: &[placement::PackedPart],
    file_name: impl Into<String>,
) -> Result<SliceReport> {
    let (parts, mesh_repair) = repair_parts_for_slice(request, parts);
    let model = placement::merge_parts(&parts)?;
    slice_impl(
        request,
        model,
        file_name,
        false,
        Some(objects::from_parts(&parts)),
        None,
        mesh_repair,
    )
}

/// Slice a packed plate with face paint labels. `paint` has one label list per part,
/// parallel to the part triangles. Painted `Support` faces force supports below them;
/// painted `Block` faces clear supports below them. Painted `SeamPrefer` faces pull
/// outer-wall seams toward them, and painted `SeamBlock` faces keep seams away.
pub fn slice_plate_painted(
    request: &SliceRequest,
    parts: &[placement::PackedPart],
    paint: &[Vec<Option<PaintKind>>],
    file_name: impl Into<String>,
) -> Result<SliceReport> {
    let (parts, mesh_repair) = repair_parts_for_slice(request, parts);
    let model = placement::merge_parts(&parts)?;
    let painted: Vec<PaintedFace> = parts
        .iter()
        .zip(paint.iter())
        .flat_map(|(part, labels)| {
            labels.iter().enumerate().filter_map(|(index, kind)| {
                let triangle = *part.mesh.triangles.get(index)?;
                kind.map(|kind| PaintedFace { triangle, kind })
            })
        })
        .collect();
    let painted = (!painted.is_empty()).then_some(painted.as_slice());
    slice_impl(
        request,
        model,
        file_name,
        false,
        Some(objects::from_parts(&parts)),
        painted,
        mesh_repair,
    )
}

/// `objects` is `None` when the model is one part: the object is then derived from the
/// placed mesh. `Some` carries the caller's list, which may be empty when the parts are
/// unknown.
fn slice_impl(
    request: &SliceRequest,
    mut model: mesh::Mesh,
    file_name: impl Into<String>,
    place: bool,
    objects: Option<Vec<objects::PlateObject>>,
    painted: Option<&[PaintedFace]>,
    mesh_repair: Option<RepairReport>,
) -> Result<SliceReport> {
    let profile = config::load_machine(&config::machine_path(
        &request.config_dir,
        &request.machine_id,
    )?)?;
    let library = config::load_materials(&request.config_dir.join("materials.toml"))?;
    let mut material = library
        .get(&request.material_id)?
        .resolved(&profile.machine.id);
    if let Some(temp) = request.overrides.nozzle_temp_c.filter(|v| v.is_finite()) {
        let clamped = temp.clamp(150.0, 300.0);
        let delta = clamped - material.nozzle_temp_c;
        material.first_layer_nozzle_temp_c =
            (material.first_layer_nozzle_temp_c + delta).clamp(150.0, 300.0);
        material.nozzle_temp_c = clamped;
    }
    if let Some(temp) = request.overrides.bed_temp_c.filter(|v| v.is_finite()) {
        let clamped = temp.clamp(0.0, 130.0);
        let delta = clamped - material.bed_temp_c;
        material.first_layer_bed_temp_c =
            (material.first_layer_bed_temp_c + delta).clamp(0.0, 130.0);
        material.bed_temp_c = clamped;
    }
    if let Some(flow_ratio) = request.overrides.flow_ratio.filter(|v| v.is_finite()) {
        material.flow_ratio = flow_ratio.clamp(0.5, 1.5);
    }
    if let Some(max_flow) = request
        .overrides
        .max_volumetric_flow_mm3_s
        .filter(|v| v.is_finite())
    {
        material.max_volumetric_flow_mm3_s = max_flow.clamp(0.1, 60.0);
    }
    if let Some(retract_mm) = request
        .overrides
        .retract_override_mm
        .filter(|v| v.is_finite())
    {
        material.retract_override_mm = Some(retract_mm.clamp(0.0, 5.0));
    }
    if let Some(wipe_mm) = request.overrides.wipe_mm.filter(|v| v.is_finite()) {
        material.wipe_mm = wipe_mm.clamp(0.0, 20.0);
    }
    if let Some(pa) = request.overrides.pressure_advance.filter(|v| v.is_finite()) {
        if profile.machine.firmware == config::Firmware::Marlin {
            material.linear_advance_k = Some(pa.clamp(0.0, 2.0));
        }
    }
    if let Some(heat_soak) = request.overrides.heat_soak_min {
        material.heat_soak_min = heat_soak;
    }
    if let Some(shrink) = request.overrides.shrinkage_xy_pct {
        material.shrinkage_xy_pct = shrink;
    }
    material.validate()?;
    let warnings = material.temperature_warnings();
    // A [print.materials.*] block that names no material would be dead weight and, worse,
    // silent: that filament would print with the machine's PLA defaults.
    config::validate_material_profiles(&profile, &library)?;

    // Speeds and retraction policy are per machine *and* filament in the reference bundle,
    // so resolve the profile this machine uses for this material before anything reads it.
    let mut profile =
        config::resolve_for_print(&profile, request.preset.label(), &request.material_id)?;
    if let Some(pa) = request.overrides.pressure_advance.filter(|v| v.is_finite()) {
        if profile.machine.firmware == config::Firmware::Klipper {
            let clamped = pa.clamp(0.0, 2.0);
            let pa_cfg = &mut profile.extruder.pressure_advance;
            let delta = clamped - pa_cfg.outer_wall.unwrap_or(clamped);
            pa_cfg.outer_wall = Some(clamped);
            if let Some(v) = &mut pa_cfg.inner_wall {
                *v = (*v + delta).clamp(0.0, 2.0);
            }
            if let Some(v) = &mut pa_cfg.infill {
                *v = (*v + delta).clamp(0.0, 2.0);
            }
            if let Some(v) = &mut pa_cfg.overhang {
                *v = (*v + delta).clamp(0.0, 2.0);
            }
            if let Some(v) = &mut pa_cfg.first_layer {
                *v = (*v + delta).clamp(0.0, 2.0);
            }
        }
    }
    let machine = Machine::new(profile)?;
    let overhang_cooling = request
        .overrides
        .overhang_cooling
        .unwrap_or(machine.profile.cooling.overhang_boost_enabled);
    let params = resolve_params(&machine.profile, request)?;

    if place {
        model.place(machine.target_center());
    }
    let objects = objects.unwrap_or_else(|| vec![objects::from_mesh(&model)]);
    validate_modifiers(&request.overrides, &machine, objects.len())?;
    if request
        .overrides
        .sequential
        .unwrap_or(machine.profile.print.sequential)
        && objects.is_empty()
    {
        return Err(Error::config(
            "sequential printing needs one object per part; use the packed-part plate slicer",
        ));
    }
    let sequential_order = if request
        .overrides
        .sequential
        .unwrap_or(machine.profile.print.sequential)
        && objects.len() > 1
    {
        Some(check_sequential_gantry(
            &objects,
            machine.profile.motion.gantry_clearance_mm,
            machine.profile.bounds.max_z_mm,
            &machine.profile.machine.name,
        )?)
    } else {
        None
    };
    let info = model.info(file_name);
    check_footprint(&machine, &model)?;

    let height = model.bounds().1[2];
    let band_layer_height = request
        .overrides
        .z_range_modifiers
        .iter()
        .any(|modifier| modifier.layer_height_mm.is_some());
    let adaptive = request
        .overrides
        .adaptive
        .unwrap_or(machine.profile.print.adaptive_layer_height)
        && !band_layer_height;
    let planes = if adaptive {
        adaptive_layer_planes(
            &model,
            machine.profile.machine.first_layer_height_mm,
            machine.profile.machine.min_layer_height_mm,
            machine.profile.machine.max_layer_height_mm,
            params.layer_height_mm,
            height,
        )
    } else {
        layer_planes_with_modifiers(
            machine.profile.machine.first_layer_height_mm,
            params.layer_height_mm,
            height,
            &request.overrides.z_range_modifiers,
        )
    };
    // Snap the slice planes, not only the emitted Z words: otherwise the reported layer
    // heights and the physical layer heights disagree on a leadscrew machine.
    let mut planes = if let Some(zhop) = machine
        .profile
        .motion
        .zhop
        .as_ref()
        .filter(|zhop| zhop.quantize_to_leadscrew)
    {
        quantize_planes(
            &planes,
            zhop.leadscrew_step_mm,
            machine.profile.machine.min_layer_height_mm,
            machine.profile.machine.max_layer_height_mm,
            height,
        )
    } else {
        planes
    };
    planes.retain(|z| *z > 1e-9);
    // A plane exactly on the top face yields no contours. Keep the final slice just
    // below the top; the emitted final layer is set to the true (quantized) height below.
    if let Some(last) = planes.last_mut() {
        if *last >= height - 1e-9 {
            *last = (height - 0.001).max(0.0);
        }
    }
    let mut raw_layers = slicer::slice_mesh(&model, &planes);
    // The final plane is sliced a whisker below the top face (a plane exactly on the
    // face collapses to degenerate contours); it is printed at the true model height.
    if let Some(last) = raw_layers.last_mut() {
        last.z = machine.profile.motion.quantize_z_floor(height);
    }
    raw_layers.dedup_by(|a, b| (a.z - b.z).abs() < 1e-9);
    let open_chains: usize = raw_layers.iter().map(|layer| layer.open_chains).sum();

    let settings = PlanSettings {
        layer_height_mm: params.layer_height_mm,
        first_layer_height_mm: machine.profile.machine.first_layer_height_mm,
        width_mm: machine.profile.machine.extrusion_width_mm,
        first_layer_width_mm: machine.profile.machine.first_layer_extrusion_width_mm,
        outer_wall_width_mm: request
            .overrides
            .outer_wall_width_mm
            .or(machine.profile.print.outer_wall_width_mm),
        inner_wall_width_mm: request
            .overrides
            .inner_wall_width_mm
            .or(machine.profile.print.inner_wall_width_mm),
        infill_width_mm: request
            .overrides
            .infill_width_mm
            .or(machine.profile.print.infill_width_mm),
        top_surface_width_mm: request
            .overrides
            .top_surface_width_mm
            .or(machine.profile.print.top_surface_width_mm),
        perimeters: params.perimeters,
        infill_density: params.infill_density,
        infill_pattern: params.infill_pattern,
        draft_auto_infill: request.preset == Preset::Draft,
        top_solid_layers: machine.profile.print.top_solid_layers,
        bottom_solid_layers: machine.profile.print.bottom_solid_layers,
        infill_overlap_pct: machine.profile.print.infill_overlap_pct,
        wall_ordering: match request
            .overrides
            .wall_ordering
            .as_deref()
            .unwrap_or(&machine.profile.print.wall_ordering)
        {
            "outer_inner" => planner::WallOrdering::OuterInner,
            "inner_outer_inner" => planner::WallOrdering::InnerOuterInner,
            _ => planner::WallOrdering::InnerOuter,
        },
        arachne: request
            .overrides
            .perimeter_engine
            .as_deref()
            .unwrap_or(&machine.profile.print.perimeter_engine)
            == "arachne",
        nozzle_diameter_mm: machine.profile.machine.nozzle_diameter_mm,
        min_feature_size_ratio: machine.profile.print.min_feature_size_ratio,
        max_line_width_ratio: machine.profile.print.max_line_width_ratio,
        reverse_on_odd_overhangs: request
            .overrides
            .reverse_on_odd_overhangs
            .unwrap_or(machine.profile.print.reverse_on_odd_overhangs),
        elephant_foot_compensation_mm: request
            .overrides
            .elephant_foot_compensation_mm
            .unwrap_or(machine.profile.print.elephant_foot_compensation_mm),
        xy_hole_compensation_mm: request
            .overrides
            .xy_hole_compensation_mm
            .unwrap_or(machine.profile.print.xy_hole_compensation_mm),
        xy_contour_compensation_mm: request
            .overrides
            .xy_contour_compensation_mm
            .unwrap_or(machine.profile.print.xy_contour_compensation_mm),
        extra_perimeters_on_overhangs: machine.profile.print.extra_perimeters_on_overhangs,
        ironing: request
            .overrides
            .ironing
            .unwrap_or(machine.profile.print.ironing),
        ironing_spacing_mm: machine.profile.print.ironing_spacing_mm,
        ironing_flow_pct: machine.profile.print.ironing_flow_pct,
        fuzzy_skin_thickness_mm: request
            .overrides
            .fuzzy_skin_thickness_mm
            .unwrap_or(machine.profile.print.fuzzy_skin_thickness_mm),
        fuzzy_skin_point_dist_mm: request
            .overrides
            .fuzzy_skin_point_dist_mm
            .unwrap_or(machine.profile.print.fuzzy_skin_point_dist_mm),
        fuzzy_skin_seed: request
            .overrides
            .fuzzy_skin_seed
            .unwrap_or(machine.profile.print.fuzzy_skin_seed),
        gradual_infill_steps: request
            .overrides
            .gradual_infill_steps
            .unwrap_or(machine.profile.print.gradual_infill_steps),
        gradual_infill_step_height_mm: request
            .overrides
            .gradual_infill_step_height_mm
            .unwrap_or(machine.profile.print.gradual_infill_step_height_mm),
        bridge_flow_ratio: request
            .overrides
            .bridge_flow_ratio
            .unwrap_or(machine.profile.print.bridge_flow_ratio),
        scarf_seams: request
            .overrides
            .scarf_seams
            .unwrap_or(machine.profile.seam.enabled),
        seam_position: match request
            .overrides
            .seam_position
            .as_deref()
            .unwrap_or(&machine.profile.seam.position)
        {
            "aligned" => planner::SeamPosition::Aligned,
            "rear" => planner::SeamPosition::Rear,
            _ => planner::SeamPosition::Nearest,
        },
        scarf_length_mm: request
            .overrides
            .scarf_length_mm
            .unwrap_or(machine.profile.seam.scarf_length_mm),
        scarf_steps: request
            .overrides
            .scarf_steps
            .unwrap_or(machine.profile.seam.scarf_steps),
        scarf_z_ramp_start_ratio: machine.profile.seam.z_ramp_start_ratio,
        support_interface_spacing_mm: material.support_interface_spacing_mm.clamp(0.1, 5.0),
        auto_brim_mm: request
            .overrides
            .brim_width_mm
            .unwrap_or(material.auto_brim_mm)
            .clamp(0.0, 20.0),
        brim_type: match request
            .overrides
            .brim_type
            .as_deref()
            .unwrap_or(&machine.profile.print.brim_type)
        {
            "mouse_ears" => planner::BrimType::MouseEars,
            _ => planner::BrimType::Full,
        },
        mouse_ear_radius_mm: request
            .overrides
            .mouse_ear_radius_mm
            .unwrap_or(machine.profile.print.mouse_ear_radius_mm)
            .clamp(2.0, 25.0),
        draft_shield: request
            .overrides
            .draft_shield
            .unwrap_or(machine.profile.print.draft_shield),
        shrinkage_xy_pct: material.shrinkage_xy_pct.clamp(0.0, 5.0),
        skirt_loops: request
            .overrides
            .skirt_loops
            .unwrap_or(machine.profile.print.skirt_loops)
            .min(10),
        skirt_distance_mm: machine.profile.print.skirt_distance_mm.clamp(0.5, 25.0),
        first_layer_z_offset_mm: material.first_layer_z_offset_mm.clamp(-0.2, 0.2),
        avoid_crossing_perimeters: material.avoid_crossing_perimeters,
        plate: Some(machine.plate()),
        objects: objects.clone(),
        z_range_modifiers: request.overrides.z_range_modifiers.clone(),
        object_overrides: request.overrides.object_overrides.clone(),
    };
    let mut support_settings =
        support::SupportSettings::from_config(&machine.profile, &material, params.layer_height_mm);
    if let Some(supports) = request.overrides.supports {
        support_settings.enabled = supports;
    }
    if let Some(style) = request.overrides.support_style.as_deref() {
        support_settings.style = match style {
            "snug" => support::SupportStyle::Snug,
            _ => support::SupportStyle::Tree,
        };
    }
    if let Some(plate_only) = request.overrides.support_build_plate_only {
        support_settings.build_plate_only = plate_only;
    }
    // Painting support is an explicit request even when the profile has automatic
    // supports off. A blocker alone does not need a support pass.
    support_settings.enabled |=
        painted.is_some_and(|faces| faces.iter().any(|face| face.kind == PaintKind::Support));
    if sequential_order.is_some() && support_settings.enabled {
        return Err(Error::config(
            "sequential printing does not support tree supports; disable supports for this print",
        ));
    }
    let support_regions = if support_settings.enabled {
        let mut overhangs = support::classify_overhangs(&raw_layers, &support_settings);
        if let Some(painted) = painted {
            support::add_painted_supports(&mut overhangs, &raw_layers, painted);
        }
        let mut regions = match support_settings.style {
            support::SupportStyle::Tree => {
                let trees =
                    support::grow_trees(&raw_layers, &overhangs, &machine, &support_settings);
                support::support_regions_per_layer(
                    &trees,
                    &overhangs,
                    &raw_layers,
                    &support_settings,
                )
            }
            support::SupportStyle::Snug => {
                support::generate_snug_regions(&overhangs, &raw_layers, &support_settings)
            }
        };
        if let Some(painted) = painted {
            let blockers = support::painted_blockers(&raw_layers, painted);
            support::apply_painted_blockers(&mut regions, &blockers);
        }
        Some(regions)
    } else {
        None
    };
    let planned =
        planner::plan_with_paint(&raw_layers, &settings, support_regions.as_ref(), painted);
    let planned = match sequential_order {
        Some(order) => {
            sequential_planned_layers(planned, &order, machine.profile.motion.gantry_clearance_mm)
        }
        None => planned,
    };
    let layer_height_min_mm = planned
        .iter()
        .map(|layer| layer.thickness_mm)
        .fold(f64::INFINITY, f64::min);
    let layer_height_max_mm = planned
        .iter()
        .map(|layer| layer.thickness_mm)
        .fold(f64::NEG_INFINITY, f64::max);
    let mut layer_markers = request.overrides.layer_markers.clone();
    layer_markers.sort_unstable();
    layer_markers.dedup();
    if let Some(marker) = layer_markers
        .iter()
        .find(|marker| marker.layer >= planned.len())
    {
        let valid = if planned.is_empty() {
            "the print has no layers".to_string()
        } else {
            format!(
                "the print has {} layer(s), indexed 0..={}",
                planned.len(),
                planned.len().saturating_sub(1)
            )
        };
        return Err(Error::config(format!(
            "layer marker at layer {} ({}) is out of range: {valid}; ; LAYER:<n> uses the same zero-based index",
            marker.layer,
            marker.kind.label()
        )));
    }

    let flow = FlowLimit::resolve(
        machine.profile.extruder.max_volumetric_flow_mm3_s,
        material.max_volumetric_flow_mm3_s,
    );

    let input = gcode::GcodeInput {
        machine: &machine,
        material: &material,
        preset: request.preset,
        flow,
        model: &info,
        settings: &settings,
        adaptive,
        overhang_cooling,
        objects: &objects,
        support: &support_settings,
        markers: &layer_markers,
    };
    let (gcode, stats) = gcode::emit(&input, &planned)?;
    let audit = gcode::audit(&gcode, &machine)?;

    std::fs::write(&request.output, gcode.as_bytes())
        .map_err(|error| Error::io(request.output.display(), error))?;
    let output_bytes = gcode.len() as u64;
    let dispatch = if request.dispatch {
        Some(dispatch::send(&machine.profile, &gcode, &request.output)?)
    } else {
        None
    };

    Ok(SliceReport {
        machine_name: machine.profile.machine.name.clone(),
        machine_id: machine.profile.machine.id.clone(),
        material_name: material.name.clone(),
        material_currency: material.currency.clone(),
        preset: request.preset,
        flow,
        model: info,
        mesh_repair,
        layers: stats.layers,
        open_chains,
        warnings,
        adaptive,
        layer_height_min_mm: if layer_height_min_mm.is_finite() {
            layer_height_min_mm
        } else {
            0.0
        },
        layer_height_max_mm: if layer_height_max_mm.is_finite() {
            layer_height_max_mm
        } else {
            0.0
        },
        envelope: machine.envelope_summary(),
        stats,
        audit,
        output: request.output.clone(),
        output_bytes,
        dispatch,
    })
}

const GANTRY_CLEARANCE_MARGIN_MM: f64 = 1.0;

/// Sort the parts by height so the tallest part prints last. A part that is already
/// finished must fit under the gantry while the next part prints at low Z.
fn sequential_order(objects: &[objects::PlateObject]) -> Vec<usize> {
    let mut order: Vec<usize> = (0..objects.len()).collect();
    order.sort_by(|&a, &b| {
        objects[a]
            .height_mm
            .total_cmp(&objects[b].height_mm)
            .then(a.cmp(&b))
    });
    order
}

fn check_sequential_gantry(
    objects: &[objects::PlateObject],
    clearance_mm: f64,
    max_z_mm: f64,
    machine_name: &str,
) -> Result<Vec<usize>> {
    if clearance_mm <= 0.0 {
        return Err(Error::config(format!(
            "sequential printing needs motion.gantry_clearance_mm for {machine_name}"
        )));
    }
    if clearance_mm > max_z_mm + 1e-9 {
        return Err(Error::config(format!(
            "motion.gantry_clearance_mm ({clearance_mm:.2} mm) is above the build height of {machine_name} ({max_z_mm:.2} mm)"
        )));
    }
    let order = sequential_order(objects);
    for &index in order.iter().take(order.len().saturating_sub(1)) {
        let part = &objects[index];
        if part.height_mm + GANTRY_CLEARANCE_MARGIN_MM > clearance_mm + 1e-9 {
            return Err(Error::config(format!(
                "sequential printing: {} is {:.2} mm tall, above the {:.2} mm gantry clearance of {machine_name}; print it last or lower it",
                part.name, part.height_mm, clearance_mm
            )));
        }
    }
    Ok(order)
}

/// Rebuild the planned layers object by object. Each object keeps its own layer
/// thickness and paths. The first layer after an object lifts to the machine's gantry
/// clearance, travels at that Z, then descends at the next part.
fn sequential_planned_layers(
    planned: Vec<PlannedLayer>,
    order: &[usize],
    clearance_mm: f64,
) -> Vec<PlannedLayer> {
    let mut out = Vec::with_capacity(planned.len());
    for &object in order {
        let mut print_index = 0;
        for layer in &planned {
            let paths: Vec<_> = layer
                .paths
                .iter()
                .filter(|path| path.object == Some(object))
                .cloned()
                .collect();
            if paths.is_empty() {
                continue;
            }
            let mut layer = layer.clone();
            layer.paths = paths;
            layer.index = out.len();
            layer.print_index = print_index;
            layer.safe_travel_z_mm = if out.is_empty() {
                None
            } else if print_index == 0 {
                Some(clearance_mm)
            } else {
                None
            };
            out.push(layer);
            print_index += 1;
        }
    }
    out
}

/// Quantize layer planes to physical leadscrew steps while keeping every layer between
/// the machine's minimum and maximum height. Quantizing absolute planes independently can
/// turn a legal 0.28 mm layer into 0.32 mm after rounding; quantizing each gap avoids that.
fn quantize_planes(planes: &[f64], step_mm: f64, min_mm: f64, max_mm: f64, top: f64) -> Vec<f64> {
    if step_mm <= 0.0 {
        return planes.to_vec();
    }
    let min_steps = ((min_mm / step_mm).ceil() as i64).max(1);
    let max_steps = ((max_mm / step_mm).floor() as i64).max(min_steps);
    let mut quantized = Vec::with_capacity(planes.len());
    let mut previous_raw = 0.0;
    let mut previous_quantized = 0.0;
    for raw in planes {
        let delta = (*raw - previous_raw).max(0.0);
        let steps = ((delta / step_mm).round() as i64).clamp(min_steps, max_steps);
        let z = previous_quantized + steps as f64 * step_mm;
        quantized.push(z);
        previous_raw = *raw;
        previous_quantized = z;
    }

    // Rounding every raw gap down (for example 0.30 -> 0.28) would leave the top
    // short. Fill the remainder with legal grid steps so the final layer still reaches
    // the model, without ever emitting a height outside the machine's range.
    let top = (top / step_mm).floor() * step_mm;
    if let Some(&tail) = quantized.last() {
        let mut last = tail;
        let mut gap_steps = ((top - last) / step_mm).round() as i64;
        if gap_steps > 0 {
            let mut appended = Vec::new();
            while gap_steps > max_steps {
                appended.push(max_steps);
                gap_steps -= max_steps;
            }
            if gap_steps >= min_steps {
                appended.push(gap_steps);
            } else if let Some(previous) = appended.pop() {
                // The remainder alone is too thin. Split the last legal layer and the
                // remainder into two layers that are both inside the range.
                let total = previous + gap_steps;
                let first = (total / 2).clamp(min_steps, max_steps);
                let second = total - first;
                if (min_steps..=max_steps).contains(&second) {
                    appended.extend([first, second]);
                } else {
                    appended.push(previous);
                }
            }
            for units in appended {
                last += units as f64 * step_mm;
                quantized.push(last);
            }
        }
    }
    quantized
}

fn resolve_params(profile: &MachineProfile, request: &SliceRequest) -> Result<PresetParams> {
    validate_recipe_overrides(&request.overrides)?;
    let mut params = request.preset.params();
    // Precedence: this machine's proven values for the selected preset, then its block for
    // this material (for example [print:3DLS PETG] running 15%), beat the generic preset
    // defaults; an explicit --layer-height/--perimeters/--infill/--pattern beats all of them.
    if let Some(value) = profile.print.layer_height_mm {
        params.layer_height_mm = value;
    }
    if let Some(value) = profile.print.perimeters {
        params.perimeters = value;
    }
    if let Some(pct) = profile.print.infill_density_pct {
        params.infill_density = pct / 100.0;
    }
    if let Some(pattern) = profile.print.infill_pattern.as_deref() {
        params.infill_pattern = InfillPattern::parse(pattern)?;
    }
    if let Some(value) = request.overrides.layer_height_mm {
        params.layer_height_mm = value;
    }
    if let Some(value) = request.overrides.perimeters {
        params.perimeters = value;
    }
    if let Some(value) = request.overrides.infill_density {
        params.infill_density = value;
    }
    if let Some(value) = request.overrides.infill_pattern {
        params.infill_pattern = value;
    }
    let machine = &profile.machine;
    if !params.layer_height_mm.is_finite()
        || params.layer_height_mm < machine.min_layer_height_mm - 1e-9
        || params.layer_height_mm > machine.max_layer_height_mm + 1e-9
    {
        return Err(Error::config(format!(
            "layer height {:.3} mm is outside the {} range {:.3}..{:.3} mm",
            params.layer_height_mm,
            machine.name,
            machine.min_layer_height_mm,
            machine.max_layer_height_mm
        )));
    }
    if params.perimeters == 0 || params.perimeters > 16 {
        return Err(Error::config(format!(
            "perimeters must be within 1..=16 (got {})",
            params.perimeters
        )));
    }
    // 0% is legal: the reference prints TPU on Bearpole with no infill at all.
    if !(0.0..=1.0).contains(&params.infill_density) {
        return Err(Error::config(format!(
            "infill density must be within 0%..100% (got {:.1}%)",
            params.infill_density * 100.0
        )));
    }
    Ok(params)
}

/// Check the runtime scalars that feed fuzzy skin, gradual infill and bridge flow.
fn validate_recipe_overrides(overrides: &Overrides) -> Result<()> {
    if let Some(value) = overrides.fuzzy_skin_thickness_mm {
        if !value.is_finite() || !(0.0..=1.5).contains(&value) {
            return Err(Error::config(format!(
                "fuzzy skin thickness must be within 0..=1.5 mm (got {value})"
            )));
        }
    }
    if let Some(value) = overrides.fuzzy_skin_point_dist_mm {
        if !value.is_finite() || !(0.1..=5.0).contains(&value) {
            return Err(Error::config(format!(
                "fuzzy skin point distance must be within 0.1..=5.0 mm (got {value})"
            )));
        }
    }
    if let Some(value) = overrides.gradual_infill_steps {
        if value > 8 {
            return Err(Error::config(format!(
                "gradual infill steps must be within 0..=8 (got {value})"
            )));
        }
    }
    if let Some(value) = overrides.gradual_infill_step_height_mm {
        if !value.is_finite() || !(0.2..=20.0).contains(&value) {
            return Err(Error::config(format!(
                "gradual infill step height must be within 0.2..=20 mm (got {value})"
            )));
        }
    }
    if let Some(value) = overrides.bridge_flow_ratio {
        if !value.is_finite() || !(0.5..=1.5).contains(&value) {
            return Err(Error::config(format!(
                "bridge flow ratio must be within 0.5..=1.5 (got {value})"
            )));
        }
    }
    Ok(())
}

/// Resolve `--infill-pattern auto`. Structural materials with a gyroid preference keep
/// gyroid; a large draft part uses Lightning's sparse support skeleton, while a small
/// draft part uses the cubic lattice for speed. Strong keeps a grid, fine uses the
/// simplest deterministic rectilinear fill, and functional honours the material
/// preference. Model size is deliberately part of the rule: Lightning is a material-saving
/// draft strategy, not a substitute for a structural interior. An explicit pattern always
/// wins.
#[cfg(test)]
fn auto_infill_pattern(
    material: &Material,
    preset: Preset,
    size_mm: [f64; 3],
) -> Result<InfillPattern> {
    let preferred = InfillPattern::parse(&material.preferred_infill)?;
    let large_draft = size_mm[0].max(size_mm[1]) > 60.0 && size_mm[2] > 40.0;
    let pattern = match preset {
        Preset::Draft => match preferred {
            InfillPattern::Gyroid => InfillPattern::Gyroid,
            InfillPattern::Lightning => InfillPattern::Lightning,
            _ if large_draft => InfillPattern::Lightning,
            _ => InfillPattern::AdaptiveCubic,
        },
        Preset::Strong => match preferred {
            InfillPattern::Gyroid => InfillPattern::Gyroid,
            _ => InfillPattern::Grid,
        },
        Preset::Fine => InfillPattern::Rectilinear,
        Preset::Functional => match preferred {
            InfillPattern::Auto => InfillPattern::Rectilinear,
            other => other,
        },
    };
    Ok(pattern)
}

/// Adaptive planes follow the local surface slope. A horizontal face gets a fine layer
/// (a 0.08 mm cusp, clamped to the machine minimum), a vertical wall gets the machine's
/// coarse cap, and the change between consecutive layers is limited so the flow never
/// jumps by more than 1.6x at once.
///
/// `nominal` is the preset's requested layer height. The adaptive coarse cap is the
/// machine's maximum, so a fine preset can still reach a coarse vertical shell; transition
/// smoothing prevents a sudden flow jump. The first layer stays at its proven height, and
/// the final plane is placed just below the top face exactly like [`layer_planes`].
pub fn adaptive_layer_planes(
    mesh: &mesh::Mesh,
    first_layer_height: f64,
    min_layer_height: f64,
    max_layer_height: f64,
    nominal: f64,
    height: f64,
) -> Vec<f64> {
    const TOP_EPS: f64 = 1e-3;
    // A horizontal face is read at the finest layer the machine supports (0.08 mm on
    // the example profiles). A machine with a coarser minimum simply clamps here.
    const CUSP_MM: f64 = 0.08;
    let mut planes = Vec::new();
    if height <= 1e-9 || min_layer_height <= 0.0 {
        return planes;
    }
    let top = height - TOP_EPS;
    let coarse = max_layer_height.clamp(min_layer_height, max_layer_height);
    let mut z = first_layer_height.min(top);
    let mut previous = nominal.clamp(min_layer_height, coarse);

    while z < top - 1e-9 {
        planes.push(z);
        let horizontal = surface_horizontalness(mesh, z, coarse * 0.75);
        let mut height = if horizontal > 1e-6 {
            (CUSP_MM / horizontal).clamp(min_layer_height, coarse)
        } else {
            coarse
        };
        // Transition smoothing: no more than 1.6x up or 0.625x down between layers.
        height = height
            .clamp(previous * 0.625, previous * 1.6)
            .clamp(min_layer_height, coarse);
        if z + height >= top - 1e-9 {
            break;
        }
        z += height;
        previous = height;
    }

    if planes.last().is_none_or(|last| top - *last > 1e-9) {
        planes.push(top);
    }
    repair_final_adaptive_plane(&mut planes, top, min_layer_height, max_layer_height);
    planes
}

/// The adaptive loop can leave a final remainder shorter than the machine minimum. Remove
/// that plane and, when the resulting gap is above the maximum, resample only the final
/// segment at equal intervals. This keeps every emitted layer inside the machine range
/// without changing any earlier layer.
fn repair_final_adaptive_plane(planes: &mut Vec<f64>, top: f64, min: f64, max: f64) {
    if planes.len() < 2 {
        return;
    }
    while planes.len() >= 2 {
        let last = planes.len() - 2;
        let gap = top - planes[last];
        if gap >= min - 1e-9 {
            if gap <= max + 1e-9 {
                return;
            }
            // A final gap above the machine maximum gets equal-length layers. If the
            // machine's min/max ratio admits no such split, drop an earlier plane and
            // retry with a larger segment rather than emitting an out-of-range layer.
            if split_final_gap(planes, last, top, min, max) {
                return;
            }
            planes.remove(last);
            if planes.len() < 2 {
                return;
            }
            continue;
        }

        // Prefer moving the last plane down to a full minimum-height top layer; this
        // preserves a fine top surface instead of merging it into the coarse layer. The
        // move is only legal when the gap it creates above is also inside the range.
        if planes.len() >= 3 {
            let previous = planes[planes.len() - 3];
            let target = top - min;
            let previous_gap = target - previous;
            if previous_gap >= min - 1e-9 && previous_gap <= max + 1e-9 {
                planes[last] = target;
                return;
            }
        }
        planes.remove(last);
    }
}

/// Split the gap from `planes[start]` to `top` into equal layers that are all within
/// `[min, max]`. Returns false when no integer layer count satisfies both bounds.
fn split_final_gap(planes: &mut Vec<f64>, start: usize, top: f64, min: f64, max: f64) -> bool {
    let begin = planes[start];
    let gap = top - begin;
    let lower = (gap / max).ceil() as usize;
    let upper = (gap / min).floor() as usize;
    if lower == 0 || lower > upper {
        return false;
    }
    let step = gap / lower as f64;
    if step < min - 1e-9 || step > max + 1e-9 {
        return false;
    }
    planes.truncate(start + 1);
    for index in 1..lower {
        planes.push(begin + step * index as f64);
    }
    planes.push(top);
    true
}

fn surface_horizontalness(mesh: &mesh::Mesh, z: f64, window: f64) -> f64 {
    let mut best: f64 = 0.0;
    for triangle in &mesh.triangles {
        let z_min = triangle.iter().map(|v| v[2]).fold(f64::INFINITY, f64::min);
        let z_max = triangle
            .iter()
            .map(|v| v[2])
            .fold(f64::NEG_INFINITY, f64::max);
        if z_max < z - window || z_min > z + window {
            continue;
        }
        let u = [
            triangle[1][0] - triangle[0][0],
            triangle[1][1] - triangle[0][1],
            triangle[1][2] - triangle[0][2],
        ];
        let v = [
            triangle[2][0] - triangle[0][0],
            triangle[2][1] - triangle[0][1],
            triangle[2][2] - triangle[0][2],
        ];
        let normal = [
            u[1] * v[2] - u[2] * v[1],
            u[2] * v[0] - u[0] * v[2],
            u[0] * v[1] - u[1] * v[0],
        ];
        let length = (normal[0] * normal[0] + normal[1] * normal[1] + normal[2] * normal[2]).sqrt();
        if length > 1e-12 {
            best = best.max((normal[2] / length).abs());
        }
    }
    best
}

fn check_footprint(machine: &Machine, model: &mesh::Mesh) -> Result<()> {
    machine.check_model(model).map_err(|error| {
        Error::bounds(format!(
            "the model does not fit the {} envelope: {error}",
            machine.profile.machine.name
        ))
    })
}

/// Planes are nozzle heights: layer 0 sits `first_layer_height` above the bed and every
/// later plane is one layer height above the previous one. The model top always gets
/// its own plane, sliced a whisker below the face, so the last bead reaches the top
/// surface instead of stopping one layer short.
#[cfg(test)]
fn layer_planes(first_layer_height: f64, layer_height: f64, height: f64) -> Vec<f64> {
    layer_planes_with_modifiers(first_layer_height, layer_height, height, &[])
}

/// Layer planes with optional per-Z-band layer heights. The layer that starts at Z
/// uses the first modifier whose band contains Z. A first-layer height is unchanged
/// unless a band starts on the first plane.
fn layer_planes_with_modifiers(
    first_layer_height: f64,
    layer_height: f64,
    height: f64,
    modifiers: &[ZRangeModifier],
) -> Vec<f64> {
    const TOP_EPS: f64 = 1e-3;
    let mut planes = Vec::new();
    if height <= 1e-9 {
        return planes;
    }
    let mut z = first_layer_height.min(height);
    while z < height - TOP_EPS {
        planes.push(z);
        let step = modifiers
            .iter()
            .find(|modifier| {
                modifier.layer_height_mm.is_some()
                    && z >= modifier.z_min_mm - 1e-9
                    && z < modifier.z_max_mm - 1e-9
            })
            .and_then(|modifier| modifier.layer_height_mm)
            .unwrap_or(layer_height)
            .max(0.01);
        z += step;
    }
    let top = height - TOP_EPS;
    if planes.last().is_none_or(|last| top - last > 1e-9) {
        planes.push(top);
    }
    planes
}

fn validate_modifiers(overrides: &Overrides, machine: &Machine, object_count: usize) -> Result<()> {
    for (index, modifier) in overrides.z_range_modifiers.iter().enumerate() {
        if !modifier.z_min_mm.is_finite()
            || !modifier.z_max_mm.is_finite()
            || modifier.z_min_mm < 0.0
            || modifier.z_max_mm <= modifier.z_min_mm
        {
            return Err(Error::config(format!(
                "Z-range modifier {} needs 0 <= z_min < z_max (got {:.2}..{:.2} mm)",
                index + 1,
                modifier.z_min_mm,
                modifier.z_max_mm
            )));
        }
        if let Some(height) = modifier.layer_height_mm {
            let limits = &machine.profile.machine;
            if !height.is_finite()
                || height < limits.min_layer_height_mm - 1e-9
                || height > limits.max_layer_height_mm + 1e-9
            {
                return Err(Error::config(format!(
                    "Z-range modifier {} layer height {:.3} mm is outside the {} range {:.3}..{:.3} mm",
                    index + 1,
                    height,
                    limits.name,
                    limits.min_layer_height_mm,
                    limits.max_layer_height_mm
                )));
            }
        }
        if let Some(perimeters) = modifier.perimeters {
            if perimeters == 0 || perimeters > 16 {
                return Err(Error::config(format!(
                    "Z-range modifier {} perimeters must be within 1..=16 (got {perimeters})",
                    index + 1
                )));
            }
        }
        if let Some(density) = modifier.infill_density {
            if !(0.0..=1.0).contains(&density) {
                return Err(Error::config(format!(
                    "Z-range modifier {} infill density must be within 0%..100% (got {:.1}%)",
                    index + 1,
                    density * 100.0
                )));
            }
        }
    }
    let mut seen_objects = Vec::new();
    for (index, object) in overrides.object_overrides.iter().enumerate() {
        if object.object >= object_count {
            return Err(Error::config(format!(
                "Object override {} refers to part {} but the plate has {object_count} part(s)",
                index + 1,
                object.object + 1
            )));
        }
        if seen_objects.contains(&object.object) {
            return Err(Error::config(format!(
                "Object override {} repeats part {}; keep one override per part",
                index + 1,
                object.object + 1
            )));
        }
        seen_objects.push(object.object);
        if let Some(perimeters) = object.perimeters {
            if perimeters == 0 || perimeters > 16 {
                return Err(Error::config(format!(
                    "Object override {} perimeters must be within 1..=16 (got {perimeters})",
                    index + 1
                )));
            }
        }
        if let Some(density) = object.infill_density {
            if !(0.0..=1.0).contains(&density) {
                return Err(Error::config(format!(
                    "Object override {} infill density must be within 0%..100% (got {:.1}%)",
                    index + 1,
                    density * 100.0
                )));
            }
        }
    }
    Ok(())
}

/// Convenience wrapper used by the CLI and the integration tests.
pub fn slice_file(
    model: impl AsRef<Path>,
    config_dir: impl AsRef<Path>,
    machine_id: &str,
    material_id: &str,
    preset: Preset,
    output: impl AsRef<Path>,
) -> Result<SliceReport> {
    slice(&SliceRequest {
        model: model.as_ref().to_path_buf(),
        config_dir: config_dir.as_ref().to_path_buf(),
        machine_id: machine_id.to_string(),
        material_id: material_id.to_string(),
        preset,
        output: output.as_ref().to_path_buf(),
        overrides: Overrides::default(),
        dispatch: false,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layer_planes_start_at_the_first_layer_height() {
        let planes = layer_planes(0.25, 0.2, 1.0);
        assert_eq!(planes.len(), 5);
        assert!((planes[0] - 0.25).abs() < 1e-12);
        assert!((planes[3] - 0.85).abs() < 1e-9);
        // The top plane is sliced a whisker below the face.
        assert!((planes[4] - 1.0).abs() < 2e-3);
    }

    #[test]
    fn layer_planes_use_the_z_range_layer_height_inside_the_band() {
        let planes = layer_planes_with_modifiers(
            0.2,
            0.2,
            2.0,
            &[ZRangeModifier {
                z_min_mm: 0.8,
                z_max_mm: 1.4,
                layer_height_mm: Some(0.4),
                perimeters: None,
                infill_density: None,
            }],
        );
        assert!(planes
            .windows(2)
            .any(|pair| { (pair[0] - 0.8).abs() < 1e-9 && (pair[1] - 1.2).abs() < 1e-9 }));
        assert!(planes
            .windows(2)
            .any(|pair| { (pair[0] - 1.2).abs() < 1e-9 && (pair[1] - 1.6).abs() < 1e-9 }));
        assert!(planes
            .windows(2)
            .any(|pair| ((pair[1] - pair[0]) - 0.2).abs() < 1e-9));
        assert!((planes.last().unwrap() - 1.999).abs() < 2e-3);
    }

    #[test]
    fn modifier_validation_rejects_bad_bands_and_parts() {
        let machine =
            Machine::new(config::load_machine(&paths::config_file("bearpole.toml")).unwrap())
                .unwrap();
        let bad_band = Overrides {
            z_range_modifiers: vec![ZRangeModifier {
                z_min_mm: 2.0,
                z_max_mm: 1.0,
                ..ZRangeModifier::default()
            }],
            ..Overrides::default()
        };
        assert!(validate_modifiers(&bad_band, &machine, 1).is_err());
        let bad_height = Overrides {
            z_range_modifiers: vec![ZRangeModifier {
                z_min_mm: 0.0,
                z_max_mm: 2.0,
                layer_height_mm: Some(5.0),
                ..ZRangeModifier::default()
            }],
            ..Overrides::default()
        };
        assert!(validate_modifiers(&bad_height, &machine, 1).is_err());
        let bad_object = Overrides {
            object_overrides: vec![ObjectOverride {
                object: 2,
                perimeters: Some(2),
                infill_density: None,
            }],
            ..Overrides::default()
        };
        assert!(validate_modifiers(&bad_object, &machine, 2).is_err());
        let duplicate = Overrides {
            object_overrides: vec![
                ObjectOverride {
                    object: 1,
                    perimeters: Some(2),
                    infill_density: None,
                },
                ObjectOverride {
                    object: 1,
                    perimeters: Some(3),
                    infill_density: None,
                },
            ],
            ..Overrides::default()
        };
        assert!(validate_modifiers(&duplicate, &machine, 2).is_err());
        let good = Overrides {
            z_range_modifiers: vec![ZRangeModifier {
                z_min_mm: 1.0,
                z_max_mm: 2.0,
                layer_height_mm: Some(0.3),
                perimeters: Some(2),
                infill_density: Some(0.5),
            }],
            object_overrides: vec![ObjectOverride {
                object: 1,
                perimeters: Some(1),
                infill_density: Some(0.4),
            }],
            ..Overrides::default()
        };
        assert!(validate_modifiers(&good, &machine, 2).is_ok());
    }

    #[test]
    fn layer_planes_cover_a_short_model() {
        let planes = layer_planes(0.25, 0.2, 0.1);
        assert_eq!(planes.len(), 1);
        assert!((planes[0] - 0.1).abs() < 2e-3);
    }

    #[test]
    fn layer_planes_always_reach_the_model_top() {
        let planes = layer_planes(0.2, 0.2, 20.0);
        assert_eq!(planes.len(), 100);
        assert!((planes.last().unwrap() - 20.0).abs() < 2e-3);
    }

    #[test]
    fn adaptive_planes_stay_in_range_and_reach_the_top() {
        let mesh = mesh::Mesh::load(&crate::paths::test_model()).unwrap();
        let planes = adaptive_layer_planes(&mesh, 0.25, 0.08, 0.32, 0.2, 100.0);
        assert!(planes.len() > 10);
        assert!((planes[0] - 0.25).abs() < 1e-12);
        assert!((planes.last().unwrap() - 99.999).abs() < 2e-3);
        for pair in planes.windows(2) {
            let delta = pair[1] - pair[0];
            assert!(delta >= 0.08 - 1e-9, "layer {delta} is below the minimum");
            assert!(delta <= 0.32 + 1e-9, "layer {delta} is above the maximum");
        }
        let min_delta = planes
            .windows(2)
            .map(|pair| pair[1] - pair[0])
            .fold(f64::INFINITY, f64::min);
        let max_delta = planes
            .windows(2)
            .map(|pair| pair[1] - pair[0])
            .fold(f64::NEG_INFINITY, f64::max);
        assert!(
            min_delta <= 0.1,
            "fine layers must approach the cusp: {min_delta}"
        );
        assert!(
            max_delta >= 0.28,
            "vertical shells must reach the coarse cap: {max_delta}"
        );
    }

    #[test]
    fn adaptive_planes_cover_a_short_model() {
        let mesh = mesh::Mesh::load(&crate::paths::test_model()).unwrap();
        let planes = adaptive_layer_planes(&mesh, 0.25, 0.08, 0.32, 0.2, 0.1);
        assert_eq!(planes.len(), 1);
        assert!((planes[0] - 0.099).abs() < 2e-3);
    }

    #[test]
    fn auto_infill_changes_with_size_and_material() {
        let library = config::load_materials(&crate::paths::config_file("materials.toml")).unwrap();
        let pla = library.get("pla").unwrap();
        assert_eq!(
            auto_infill_pattern(pla, Preset::Draft, [20.0, 20.0, 20.0]).unwrap(),
            InfillPattern::AdaptiveCubic
        );
        assert_eq!(
            auto_infill_pattern(pla, Preset::Draft, [100.0, 100.0, 100.0]).unwrap(),
            InfillPattern::Lightning
        );
        let mut lightning = pla.clone();
        lightning.preferred_infill = "lightning".to_string();
        assert_eq!(
            auto_infill_pattern(&lightning, Preset::Draft, [20.0, 20.0, 20.0]).unwrap(),
            InfillPattern::Lightning
        );
        let petg = library.get("petg").unwrap();
        assert_eq!(
            auto_infill_pattern(petg, Preset::Functional, [20.0, 20.0, 20.0]).unwrap(),
            InfillPattern::Gyroid
        );
    }

    #[test]
    fn runtime_material_overrides_apply_to_resolved_slice_report_and_gcode() {
        let dir = std::env::temp_dir().join(format!(
            "slicebear-runtime-overrides-{}",
            std::process::id()
        ));
        let _ = std::fs::create_dir_all(&dir);
        let out = dir.join("out.gcode");
        let req = SliceRequest {
            model: crate::paths::test_model(),
            config_dir: crate::paths::config_dir(),
            machine_id: "bearpole".to_string(),
            material_id: "pla".to_string(),
            preset: Preset::Draft,
            output: out.clone(),
            overrides: Overrides {
                nozzle_temp_c: Some(218.0),
                max_volumetric_flow_mm3_s: Some(11.5),
                pressure_advance: Some(0.055),
                retract_override_mm: Some(2.4),
                ..Overrides::default()
            },
            dispatch: false,
        };
        let report = slice(&req).expect("slice with runtime overrides");
        assert!((report.flow.material - 11.5).abs() < 1e-6);
        let gcode = std::fs::read_to_string(&out).expect("gcode");
        assert!(
            gcode.contains("S218"),
            "expected overridden nozzle temp 218 in G-code"
        );
        assert!(
            gcode.contains("ADVANCE=0.055"),
            "expected overridden PA 0.055 in Klipper G-code"
        );
        assert!(
            gcode.contains("G1 E-2.400"),
            "expected overridden 2.4 mm retraction in G-code"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
