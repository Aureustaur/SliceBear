//! SliceBear core: a deterministic, headless slicing engine for the Bearpole delta
//! (Klipper) and the 3DLS leadscrew Cartesian (Marlin).
//!
//! Pipeline: TOML profiles -> STL import -> fixed-height slicing -> perimeter and
//! infill planning with `i_overlay` -> envelope-checked G-code -> audit.

pub mod config;
pub mod error;
pub mod geom;
pub mod gcode;
pub mod infill;
pub mod machine;
pub mod mesh;
pub mod planner;
pub mod preset;
pub mod slicer;

pub use config::{FlowLimit, MachineProfile, Material, MaterialLibrary};
pub use error::{Error, Result};
pub use gcode::{Audit, Stats};
pub use machine::{Machine, Point3};
pub use mesh::ModelInfo;
pub use planner::{InfillPattern, PlanSettings, PlannedLayer};
pub use preset::{Preset, PresetParams};

use std::path::{Path, PathBuf};

/// Locations of the bundled configuration and test fixtures.
pub mod paths {
    use std::path::PathBuf;

    pub fn project_root() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..").join("..")
    }

    pub fn config_dir() -> PathBuf {
        project_root().join("configs")
    }

    pub fn config_file(name: &str) -> PathBuf {
        config_dir().join(name)
    }

    pub fn test_model() -> PathBuf {
        project_root().join("tests").join("100mm_test_cube.stl")
    }
}

/// Optional command line overrides applied on top of the preset.
#[derive(Debug, Clone, Default)]
pub struct Overrides {
    pub layer_height_mm: Option<f64>,
    pub perimeters: Option<u32>,
    pub infill_density: Option<f64>,
    pub infill_pattern: Option<InfillPattern>,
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
}

#[derive(Debug, Clone)]
pub struct SliceReport {
    pub machine_name: String,
    pub machine_id: String,
    pub material_name: String,
    pub preset: Preset,
    pub flow: FlowLimit,
    pub model: ModelInfo,
    pub layers: usize,
    pub open_chains: usize,
    pub envelope: String,
    pub stats: Stats,
    pub audit: Audit,
    pub output: PathBuf,
    pub output_bytes: u64,
}

/// Slice a model and write the G-code.
pub fn slice(request: &SliceRequest) -> Result<SliceReport> {
    let profile = config::load_machine(&config::machine_path(
        &request.config_dir,
        &request.machine_id,
    )?)?;
    let library = config::load_materials(&request.config_dir.join("materials.toml"))?;
    let material = library.get(&request.material_id)?.resolved(&profile.machine.id);
    material.validate()?;

    let machine = Machine::new(profile)?;
    let params = resolve_params(&machine.profile, request)?;

    let mut model = mesh::Mesh::load(&request.model)?;
    let file_name = request
        .model
        .file_name()
        .map(|name| name.to_string_lossy().to_string())
        .unwrap_or_else(|| request.model.display().to_string());
    model.place(machine.target_center());
    let info = model.info(file_name);
    check_footprint(&machine, &model)?;

    let height = model.bounds().1[2];
    let planes = layer_planes(
        machine.profile.machine.first_layer_height_mm,
        params.layer_height_mm,
        height,
    );
    let raw_layers = slicer::slice_mesh(&model, &planes);
    let open_chains: usize = raw_layers.iter().map(|layer| layer.open_chains).sum();

    let settings = PlanSettings {
        layer_height_mm: params.layer_height_mm,
        first_layer_height_mm: machine.profile.machine.first_layer_height_mm,
        width_mm: machine.profile.machine.extrusion_width_mm,
        first_layer_width_mm: machine.profile.machine.first_layer_extrusion_width_mm,
        perimeters: params.perimeters,
        infill_density: params.infill_density,
        infill_pattern: params.infill_pattern,
        top_solid_layers: machine.profile.print.top_solid_layers,
        bottom_solid_layers: machine.profile.print.bottom_solid_layers,
        infill_overlap_pct: machine.profile.print.infill_overlap_pct,
    };
    let planned = planner::plan(&raw_layers, &settings);

    let flow = FlowLimit::resolve(
        machine.profile.extruder.max_volumetric_flow_mm3_s,
        material.max_volumetric_flow_mm3_s,
    );

    let input = gcode::GcodeInput {
        machine: &machine,
        material: &material,
        material_id: &request.material_id,
        preset: request.preset,
        flow,
        model: &info,
        settings: &settings,
    };
    let (gcode, stats) = gcode::emit(&input, &planned)?;
    let audit = gcode::audit(&gcode, &machine)?;

    std::fs::write(&request.output, gcode.as_bytes())
        .map_err(|error| Error::io(request.output.display(), error))?;
    let output_bytes = gcode.len() as u64;

    Ok(SliceReport {
        machine_name: machine.profile.machine.name.clone(),
        machine_id: machine.profile.machine.id.clone(),
        material_name: material.name.clone(),
        preset: request.preset,
        flow,
        model: info,
        layers: stats.layers,
        open_chains,
        envelope: machine.envelope_summary(),
        stats,
        audit,
        output: request.output.clone(),
        output_bytes,
    })
}

fn resolve_params(profile: &MachineProfile, request: &SliceRequest) -> Result<PresetParams> {
    let mut params = request.preset.params();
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
    if !(0.01..=1.0).contains(&params.infill_density) {
        return Err(Error::config(format!(
            "infill density must be within 1%..100% (got {:.1}%)",
            params.infill_density * 100.0
        )));
    }
    Ok(params)
}

fn check_footprint(machine: &Machine, model: &mesh::Mesh) -> Result<()> {
    let (min, max) = model.bounds();
    let corners = [
        [min[0], min[1]],
        [max[0], min[1]],
        [max[0], max[1]],
        [min[0], max[1]],
    ];
    for z in [0.0, max[2]] {
        for corner in corners {
            machine
                .check_point(Point3::new(corner[0], corner[1], z))
                .map_err(|error| {
                    Error::bounds(format!(
                        "the model does not fit the {} envelope: {error}",
                        machine.profile.machine.name
                    ))
                })?;
        }
    }
    Ok(())
}

fn layer_planes(first_layer_height: f64, layer_height: f64, height: f64) -> Vec<f64> {
    let mut planes = Vec::new();
    let mut z = first_layer_height;
    while z < height - 1e-9 {
        planes.push(z);
        z += layer_height;
    }
    if planes.is_empty() {
        if height > 1e-6 {
            planes.push(height * 0.5);
        } else {
            return Vec::new();
        }
    }
    planes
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
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layer_planes_start_at_the_first_layer_height() {
        let planes = layer_planes(0.25, 0.2, 1.0);
        assert_eq!(planes.len(), 4);
        assert!((planes[0] - 0.25).abs() < 1e-12);
        assert!((planes[3] - 0.85).abs() < 1e-12);
    }

    #[test]
    fn layer_planes_cover_a_short_model() {
        let planes = layer_planes(0.25, 0.2, 0.1);
        assert_eq!(planes.len(), 1);
        assert!((planes[0] - 0.05).abs() < 1e-12);
    }
}
