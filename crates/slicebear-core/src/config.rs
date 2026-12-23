//! Typed TOML configuration and strict validation.
//!
//! Every value that can be derived from the hardware (the delta cone, for example)
//! is cross-checked in [`crate::machine::Machine::new`] rather than trusted blindly.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::error::{Error, Result};
use crate::preset::Preset;

/// Placeholders that may appear inside a `[gcode]` template.
pub const TEMPLATE_KEYS: &[&str] = &["bed_temp", "nozzle_temp", "machine", "material", "safe_z"];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kinematics {
    Delta,
    Cartesian,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Firmware {
    Klipper,
    Marlin,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BoundShape {
    DeltaCone,
    Box,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MachineProfile {
    pub machine: MachineInfo,
    pub bounds: BoundsConfig,
    pub motion: Motion,
    pub speeds: Speeds,
    pub extruder: Extruder,
    pub cooling: Cooling,
    pub print: PrintConfig,
    #[serde(default)]
    pub seam: SeamConfig,
    #[serde(default)]
    pub probe: ProbeConfig,
    #[serde(default)]
    pub network: Option<Network>,
    pub gcode: GcodeConfig,
    #[serde(default)]
    pub traits: Option<crate::physics::traits::HardwareTraits>,
}

/// The bed probe. `eddy` is the BTT Eddy V2/Duo eddy-current scanner, which can mesh
/// only the printed objects when Klipper has their `EXCLUDE_OBJECT` definitions.
#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ProbeConfig {
    #[serde(rename = "type")]
    pub probe_type: String,
    /// Probe only the area of the defined objects instead of the whole bed.
    pub adaptive_mesh: bool,
    /// Run the mesh from the G-code. The start macro must then not mesh, or the bed is
    /// probed twice.
    pub mesh_in_gcode: bool,
    /// Margin around the printed objects, in mm.
    pub adaptive_margin_mm: f64,
}

impl Default for ProbeConfig {
    fn default() -> Self {
        ProbeConfig {
            probe_type: "none".to_string(),
            adaptive_mesh: false,
            mesh_in_gcode: false,
            adaptive_margin_mm: 5.0,
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct SeamConfig {
    pub enabled: bool,
    pub position: String,
    pub scarf_length_mm: f64,
    pub scarf_steps: u32,
    pub z_ramp_start_ratio: f64,
}

impl Default for SeamConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            position: "nearest".to_string(),
            scarf_length_mm: 12.0,
            scarf_steps: 14,
            z_ramp_start_ratio: 0.5,
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MachineInfo {
    pub id: String,
    pub name: String,
    pub kinematics: Kinematics,
    pub firmware: Firmware,
    pub nozzle_diameter_mm: f64,
    pub filament_diameter_mm: f64,
    pub extrusion_width_mm: f64,
    pub first_layer_extrusion_width_mm: f64,
    pub first_layer_height_mm: f64,
    pub min_layer_height_mm: f64,
    pub max_layer_height_mm: f64,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BoundsConfig {
    pub shape: BoundShape,
    #[serde(default)]
    pub bed_radius_mm: Option<f64>,
    pub max_z_mm: f64,
    #[serde(default)]
    pub delta_radius_mm: Option<f64>,
    #[serde(default)]
    pub arm_length_mm: Option<f64>,
    #[serde(default)]
    pub cone_start_z_mm: Option<f64>,
    #[serde(default)]
    pub cone_top_radius_mm: Option<f64>,
    #[serde(default)]
    pub towers: Option<Towers>,
    #[serde(default)]
    pub bed_x_mm: Option<f64>,
    #[serde(default)]
    pub bed_y_mm: Option<f64>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Towers {
    pub a_angle_deg: f64,
    pub b_angle_deg: f64,
    pub c_angle_deg: f64,
    pub a_position_endstop_mm: f64,
    pub b_position_endstop_mm: f64,
    pub c_position_endstop_mm: f64,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Motion {
    pub max_speed_xy_mm_s: f64,
    pub max_speed_z_mm_s: f64,
    pub max_print_speed_mm_s: f64,
    pub travel_speed_mm_s: f64,
    pub max_accel_mm_s2: f64,
    pub allow_z_hop: bool,
    pub z_hop_mm: f64,
    /// Height under the X gantry when the nozzle is at the bed, in millimetres.
    /// Sequential printing rejects a part that the gantry cannot pass over.
    #[serde(default)]
    pub gantry_clearance_mm: f64,
    #[serde(default)]
    pub arc_fitting: ArcFittingConfig,
    #[serde(default)]
    pub zhop: Option<ZHopConfig>,
    #[serde(default)]
    pub accel: AccelConfig,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct AccelConfig {
    pub outer_wall_mm_s2: Option<f64>,
    pub inner_wall_mm_s2: Option<f64>,
    pub infill_mm_s2: Option<f64>,
    pub first_layer_mm_s2: Option<f64>,
    pub overhang_mm_s2: Option<f64>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ArcFittingConfig {
    pub enabled: bool,
    pub chordal_tolerance_mm: f64,
    pub min_radius_mm: f64,
    pub max_radius_mm: f64,
}

impl Default for ArcFittingConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            chordal_tolerance_mm: 0.008,
            min_radius_mm: 1.0,
            max_radius_mm: 1000.0,
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ZHopConfig {
    #[serde(rename = "type")]
    pub hop_type: String,
    pub height_mm: f64,
    #[serde(default)]
    pub spiral_radius_mm: f64,
    #[serde(default)]
    pub quantize_to_leadscrew: bool,
    #[serde(default = "default_leadscrew_step")]
    pub leadscrew_step_mm: f64,
}

fn default_leadscrew_step() -> f64 {
    0.04
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Speeds {
    pub perimeter_mm_s: f64,
    pub external_perimeter_mm_s: f64,
    pub infill_mm_s: f64,
    pub solid_infill_mm_s: f64,
    pub first_layer_mm_s: f64,
    /// Closed perimeters with effective radius <= this value (mm) slow down to
    /// `small_perimeter_mm_s`. 0 disables small-perimeter slowdown.
    #[serde(default)]
    pub small_perimeter_radius_mm: f64,
    /// Speed cap for small closed perimeters (bolt holes, bosses), in mm/s.
    #[serde(default = "default_small_perimeter_mm_s")]
    pub small_perimeter_mm_s: f64,
    /// Enable graduated speed caps for overhanging perimeters (10/25/50/75% tiers).
    #[serde(default)]
    pub overhang_slowdown_enabled: bool,
    #[serde(default = "default_overhang_10_pct_mm_s")]
    pub overhang_10_pct_mm_s: f64,
    #[serde(default = "default_overhang_25_pct_mm_s")]
    pub overhang_25_pct_mm_s: f64,
    #[serde(default = "default_overhang_50_pct_mm_s")]
    pub overhang_50_pct_mm_s: f64,
    #[serde(default = "default_overhang_75_pct_mm_s")]
    pub overhang_75_pct_mm_s: f64,
}

fn default_small_perimeter_mm_s() -> f64 {
    25.0
}

fn default_overhang_10_pct_mm_s() -> f64 {
    60.0
}

fn default_overhang_25_pct_mm_s() -> f64 {
    45.0
}

fn default_overhang_50_pct_mm_s() -> f64 {
    30.0
}

fn default_overhang_75_pct_mm_s() -> f64 {
    20.0
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Extruder {
    pub drive_type: String,
    pub model: String,
    pub max_volumetric_flow_mm3_s: f64,
    pub base_retract_mm: f64,
    pub retract_speed_mm_s: f64,
    pub retract_min_travel_mm: f64,
    /// PrusaSlicer `only_retract_when_crossing_perimeters`.
    pub retract_on_crossing_only: bool,
    /// Optional per-feature Pressure Advance (Klipper SET_PRESSURE_ADVANCE / Marlin M900).
    #[serde(default)]
    pub pressure_advance: PressureAdvanceConfig,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PressureAdvanceConfig {
    pub outer_wall: Option<f64>,
    pub inner_wall: Option<f64>,
    pub infill: Option<f64>,
    pub overhang: Option<f64>,
    pub first_layer: Option<f64>,
    pub smooth_time_s: Option<f64>,
}

impl PressureAdvanceConfig {
    pub fn is_enabled(&self) -> bool {
        self.outer_wall.is_some()
            || self.inner_wall.is_some()
            || self.infill.is_some()
            || self.overhang.is_some()
            || self.first_layer.is_some()
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Cooling {
    #[serde(rename = "type")]
    pub cooling_type: String,
    pub min_spin_floor_pct: f64,
    pub max_power_cap_pct: f64,
    /// Fan target for overhang paths, as a percentage of the gap from the current fan
    /// speed to 100%. Enabling the boost is separate: an existing 100% setting must not
    /// change the output of a fixed-layer, offline slice.
    pub overhang_boost_pct: f64,
    #[serde(default)]
    pub overhang_boost_enabled: bool,
    /// Time the blower needs to reach a new speed, in milliseconds. A CPAP turbine takes
    /// about 80 ms; a small radial fan takes about 350 ms. The emitter raises the blower
    /// this much before an overhang starts, when the path before it is long enough.
    #[serde(default)]
    pub fan_lead_time_ms: f64,
    /// Minimum time a layer should take to print, in seconds. 0 disables slowdown.
    #[serde(default)]
    pub min_layer_time_s: f64,
    /// Speed floor when slowing a layer down to meet `min_layer_time_s`, in mm/s.
    #[serde(default = "default_min_print_speed_mm_s")]
    pub min_print_speed_mm_s: f64,
    /// Enclosed CoreXY auxiliary side fan (e.g., Creality K1 `M106 P2`).
    #[serde(default)]
    pub has_aux_fan: bool,
    #[serde(default = "default_aux_fan_index")]
    pub aux_fan_index: u8,
    /// Chamber exhaust fan (e.g., Creality K1 `M106 P3`).
    #[serde(default)]
    pub has_exhaust_fan: bool,
    #[serde(default = "default_exhaust_fan_index")]
    pub exhaust_fan_index: u8,
    /// Active chamber heater controlled via `M141` / `M191`.
    #[serde(default)]
    pub has_chamber_heater: bool,
}

fn default_min_print_speed_mm_s() -> f64 {
    15.0
}

fn default_aux_fan_index() -> u8 {
    2
}

fn default_exhaust_fan_index() -> u8 {
    3
}

fn default_brim_type() -> String {
    "full".to_string()
}

fn default_mouse_ear_radius_mm() -> f64 {
    8.0
}

fn default_support_style() -> String {
    "tree".to_string()
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PrintConfig {
    pub top_solid_layers: u32,
    pub bottom_solid_layers: u32,
    pub infill_overlap_pct: f64,
    /// Number of priming skirt loops printed around the first layer when no brim is active.
    #[serde(default = "default_skirt_loops")]
    pub skirt_loops: u32,
    /// Clearance between the part outline and the first skirt loop (mm).
    #[serde(default = "default_skirt_distance_mm")]
    pub skirt_distance_mm: f64,
    /// Downward-facing surfaces steeper than this angle from vertical are scored as
    /// overhangs by the auto-orientation pass. 45 degrees is the conventional FDM
    /// threshold and is used when a profile does not state one.
    #[serde(default = "default_overhang_angle")]
    pub critical_overhang_deg: f64,
    /// Surface-slope adaptive layer height. Off by default so existing fixed-layer
    /// profiles and deterministic fixtures keep their exact output; enable it here or
    /// with `--adaptive`.
    #[serde(default)]
    pub adaptive_layer_height: bool,
    /// Perimeter sequencing policy. `inner_outer` remains the compatibility default.
    #[serde(default = "default_wall_ordering")]
    pub wall_ordering: String,
    #[serde(default = "default_perimeter_engine")]
    pub perimeter_engine: String,
    #[serde(default = "default_min_feature_ratio")]
    pub min_feature_size_ratio: f64,
    #[serde(default = "default_max_line_ratio")]
    pub max_line_width_ratio: f64,
    #[serde(default)]
    pub reverse_on_odd_overhangs: bool,
    /// First-layer XY inward inset (mm) to counter elephant-foot squish. 0 disables it.
    #[serde(default)]
    pub elephant_foot_compensation_mm: f64,
    /// XY hole compensation in millimetres. Positive enlarges holes; negative shrinks them.
    #[serde(default)]
    pub xy_hole_compensation_mm: f64,
    /// XY contour compensation in millimetres. Positive enlarges outer contours; negative shrinks them.
    #[serde(default)]
    pub xy_contour_compensation_mm: f64,
    /// Add an extra backing inner perimeter on layers with overhangs.
    #[serde(default)]
    pub extra_perimeters_on_overhangs: bool,
    /// Run a low-flow ironing pass over exposed top skins. Off by default so existing
    /// slices keep their toolpaths.
    #[serde(default)]
    pub ironing: bool,
    /// Print one part at a time instead of one layer across the whole plate. Off by
    /// default; requires one object per part and no supports.
    #[serde(default)]
    pub sequential: bool,
    /// Distance between ironing lines in millimetres.
    #[serde(default = "default_ironing_spacing")]
    pub ironing_spacing_mm: f64,
    /// Extrusion percentage for the ironing pass.
    #[serde(default = "default_ironing_flow_pct")]
    pub ironing_flow_pct: f64,
    /// Outer-wall fuzzy skin amplitude in millimetres. 0 disables the modulation.
    #[serde(default)]
    pub fuzzy_skin_thickness_mm: f64,
    /// Distance between generated fuzzy-skin points in millimetres.
    #[serde(default = "default_fuzzy_skin_point_dist_mm")]
    pub fuzzy_skin_point_dist_mm: f64,
    /// Seed for the deterministic fuzzy-skin point modulation.
    #[serde(default)]
    pub fuzzy_skin_seed: u32,
    /// Number of halving steps for sparse infill away from the top and bottom skins.
    /// 0 keeps the base infill density on every layer.
    #[serde(default)]
    pub gradual_infill_steps: u32,
    /// Height of each gradual-infill step in millimetres.
    #[serde(default = "default_gradual_infill_step_height_mm")]
    pub gradual_infill_step_height_mm: f64,
    /// Extrusion multiplier for bridge paths (solid infill over open air).
    #[serde(default = "default_bridge_flow_ratio")]
    pub bridge_flow_ratio: f64,
    /// Brim style: `"full"` wraps the entire footprint; `"mouse_ears"` places circular
    /// tabs only at sharp convex outer corners.
    #[serde(default = "default_brim_type")]
    pub brim_type: String,
    /// Radius of each mouse-ear corner tab in millimetres when `brim_type = "mouse_ears"`.
    #[serde(default = "default_mouse_ear_radius_mm")]
    pub mouse_ear_radius_mm: f64,
    /// Print a single-wall draft shield around the part's full-height footprint.
    #[serde(default)]
    pub draft_shield: bool,
    /// Optional per-role extrusion widths (mm) for layers above Layer 0. `None` uses the
    /// machine's `extrusion_width_mm`.
    #[serde(default)]
    pub outer_wall_width_mm: Option<f64>,
    #[serde(default)]
    pub inner_wall_width_mm: Option<f64>,
    #[serde(default)]
    pub infill_width_mm: Option<f64>,
    #[serde(default)]
    pub top_surface_width_mm: Option<f64>,
    /// Support generation style: `"tree"` (organic branches) or `"snug"` (straight columns).
    #[serde(default = "default_support_style")]
    pub support_style: String,
    /// Generate organic (tree) supports under unsupported overhangs. Off by default so
    /// fixed slices keep their existing toolpaths; enable it here or with `--supports`.
    #[serde(default)]
    pub tree_supports: bool,
    /// Trunk spacing for tree supports in millimetres: the grid pitch at which branches
    /// are seeded under an overhang region. Larger values mean fewer, thicker trees.
    #[serde(default = "default_tree_branch_spacing")]
    pub tree_branch_spacing_mm: f64,
    /// Diameter of a tree trunk at the build plate in millimetres.
    #[serde(default = "default_tree_trunk_diameter")]
    pub tree_trunk_diameter_mm: f64,
    /// Maximum lateral travel a branch may make from its tip to its base, in millimetres.
    /// Branches lean toward a shared gather centre so they merge into trunks; a longer
    /// offset would print a wall too slanting to carry the overhang.
    #[serde(default = "default_tree_max_tip_drift")]
    pub tree_max_tip_drift_mm: f64,
    /// Layout margin kept between a support structure and the model in millimetres.
    #[serde(default = "default_tree_clearance")]
    pub tree_clearance_mm: f64,
    /// Only keep tree supports that reach the build plate (layer 0).
    #[serde(default)]
    pub tree_build_plate_only: bool,
    /// Skip overhang islands smaller than this area (mm^2) to avoid tiny support wisps.
    #[serde(default)]
    pub tree_min_overhang_area_mm2: f64,
    /// Fill on this machine when neither the material nor the caller picks one.
    #[serde(default)]
    pub infill_density_pct: Option<f64>,
    #[serde(default)]
    pub infill_pattern: Option<String>,
    /// Machine-level default layer height and wall count under `[print]`;
    /// `[print.presets.*]` and `[print.materials.*]` blocks override these when set.
    #[serde(default)]
    pub layer_height_mm: Option<f64>,
    #[serde(default)]
    pub perimeters: Option<u32>,
    /// Proven print values this machine uses for one of the four presets, keyed by
    /// `draft`, `functional`, `strong` or `fine`. Carries the same fields as a material
    /// block and is applied before it.
    #[serde(default)]
    pub presets: BTreeMap<String, MaterialPrint>,
    /// Print settings this machine uses for a specific material, keyed by canonical
    /// material id (see [`normalize_material_id`]).
    #[serde(default)]
    pub materials: BTreeMap<String, MaterialPrint>,
}

fn default_overhang_angle() -> f64 {
    45.0
}

fn default_skirt_loops() -> u32 {
    1
}

fn default_skirt_distance_mm() -> f64 {
    3.0
}

fn default_ironing_spacing() -> f64 {
    0.1
}

fn default_ironing_flow_pct() -> f64 {
    10.0
}

fn default_fuzzy_skin_point_dist_mm() -> f64 {
    0.8
}

fn default_gradual_infill_step_height_mm() -> f64 {
    1.0
}

fn default_bridge_flow_ratio() -> f64 {
    1.0
}

fn default_tree_branch_spacing() -> f64 {
    6.0
}

fn default_tree_trunk_diameter() -> f64 {
    6.0
}

fn default_tree_max_tip_drift() -> f64 {
    20.0
}

fn default_tree_clearance() -> f64 {
    0.6
}

fn default_support_interface_layers() -> u32 {
    3
}

fn default_material_density() -> f64 {
    1.24
}

fn default_support_interface_spacing_mm() -> f64 {
    0.45
}

fn default_wall_ordering() -> String {
    "inner_outer".to_string()
}
fn default_perimeter_engine() -> String {
    "classic".to_string()
}
fn default_min_feature_ratio() -> f64 {
    0.65
}
fn default_max_line_ratio() -> f64 {
    1.35
}
fn default_flow_ratio() -> f64 {
    1.0
}
fn default_first_layer_flow_ratio() -> f64 {
    1.05
}

/// Canonical material id: case-insensitive, with the common PLA+ spellings folded onto
/// `pla_plus`. Any other id is kept as written (lower-cased), so a library can define names
/// such as `pa-cf` or `petg-hf` and still be reached with `--material`.
/// Update or insert `key = value` inside `[section]` of a TOML document while preserving
/// comments and all other keys. A missing section is added at the end.
pub fn upsert_toml_key(text: &str, section: &str, key: &str, value: &str) -> String {
    let header = format!("[{section}]");
    let mut lines: Vec<String> = text.lines().map(str::to_string).collect();
    let mut in_section = false;
    let mut section_end = None;
    let mut found_section = false;

    for (index, line) in lines.iter().enumerate() {
        let trimmed = line.trim();
        if trimmed.starts_with('[') && trimmed.ends_with(']') {
            if in_section {
                section_end = Some(index);
                break;
            }
            if trimmed == header {
                in_section = true;
                found_section = true;
            }
            continue;
        }
        if !in_section || trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        if let Some((existing_key, existing_value)) = trimmed.split_once('=') {
            if existing_key.trim() == key {
                let value_part = existing_value.trim_start();
                let multiline = if value_part.starts_with("\"\"\"") {
                    Some("\"\"\"")
                } else if value_part.starts_with("'''") {
                    Some("'''")
                } else {
                    None
                };
                let end_index = match multiline {
                    Some(delim) if !value_part[delim.len()..].contains(delim) => {
                        let mut end = index + 1;
                        while end < lines.len() && !lines[end].contains(delim) {
                            end += 1;
                        }
                        end.min(lines.len().saturating_sub(1))
                    }
                    _ => index,
                };
                let comment = if end_index == index {
                    line.find('#')
                        .map(|pos| format!("  {}", &line[pos..]))
                        .unwrap_or_default()
                } else {
                    String::new()
                };
                lines.splice(
                    index..=end_index,
                    std::iter::once(format!("{key} = {value}{comment}")),
                );
                let mut out = lines.join("\n");
                if text.ends_with('\n') {
                    out.push('\n');
                }
                return out;
            }
        }
    }

    if found_section {
        let insert_at = section_end.unwrap_or(lines.len());
        lines.insert(insert_at, format!("{key} = {value}"));
    } else {
        if !lines.is_empty() && !lines.last().unwrap().is_empty() {
            lines.push(String::new());
        }
        lines.push(header);
        lines.push(format!("{key} = {value}"));
    }
    let mut out = lines.join("\n");
    if text.ends_with('\n') || !out.ends_with('\n') {
        out.push('\n');
    }
    out
}

pub fn normalize_material_id(id: &str) -> String {
    let key = id.trim().to_ascii_lowercase();
    match key.as_str() {
        "pla+" | "plaplus" | "pla_plus" | "pla-plus" => "pla_plus".to_string(),
        _ => key,
    }
}

/// Resolve the profile a print request actually uses: the machine's `[print]` base, then its
/// `[print.presets.<preset>]` values, then its `[print.materials.<id>]` block. Explicit
/// request flags are applied later, over the result.
///
/// A block that breaks a rule is reported against the block rather than the base key it
/// overrode, which is where the reader would look for it.
pub fn resolve_for_print(
    profile: &MachineProfile,
    preset_id: &str,
    material_id: &str,
) -> Result<MachineProfile> {
    let preset_id = preset_id.trim().to_string();
    let material_id = normalize_material_id(material_id);

    // The base profile must be valid on its own before a block is layered over it,
    // otherwise an invalid base would let every block through unchecked. The error is
    // returned against the base, which is where the reader has to fix it.
    profile.validate()?;

    let with_preset = profile.for_preset(&preset_id);
    if profile.print.presets.contains_key(&preset_id) {
        with_preset
            .validate()
            .map_err(|error| error.with_config_prefix(&format!("print.presets.{preset_id}")))?;
    }

    let resolved = with_preset.for_material(&material_id);
    if with_preset.print.materials.contains_key(&material_id) {
        resolved
            .validate()
            .map_err(|error| error.with_config_prefix(&format!("print.materials.{material_id}")))?;
    }
    Ok(resolved)
}

/// Every `[print.materials.<id>]` block must name a material the library knows: a typo
/// would otherwise fall back to the machine's PLA defaults without a word.
pub fn validate_material_profiles(
    profile: &MachineProfile,
    library: &MaterialLibrary,
) -> Result<()> {
    for id in profile.print.materials.keys() {
        if !library.materials.contains_key(id.as_str()) {
            return Err(Error::config(format!(
                "print.materials.{id}: no such material in materials.toml"
            )));
        }
    }
    Ok(())
}

/// Infill patterns available to the planner. `Auto` is resolved to a concrete pattern
/// from the material and preset before planning; it never reaches the planner itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum InfillPattern {
    Rectilinear,
    Grid,
    CrossHatch,
    Gyroid,
    AdaptiveCubic,
    Lightning,
    Auto,
}

impl InfillPattern {
    pub fn parse(value: &str) -> Result<Self> {
        match value.trim().to_ascii_lowercase().replace('_', "-").as_str() {
            "rectilinear" | "lines" | "grid-lines" => Ok(InfillPattern::Rectilinear),
            "grid" => Ok(InfillPattern::Grid),
            "cross-hatch" | "crosshatch" | "hatch" => Ok(InfillPattern::CrossHatch),
            "gyroid" => Ok(InfillPattern::Gyroid),
            "adaptive-cubic" | "adaptivecubic" | "cubic" => Ok(InfillPattern::AdaptiveCubic),
            "lightning" => Ok(InfillPattern::Lightning),
            "auto" | "automatic" => Ok(InfillPattern::Auto),
            other => Err(Error::config(format!(
                "unknown infill pattern '{other}': use rectilinear, grid, cross-hatch, gyroid, adaptive-cubic, lightning or auto"
            ))),
        }
    }

    pub fn label(&self) -> &'static str {
        match self {
            InfillPattern::Rectilinear => "rectilinear",
            InfillPattern::Grid => "grid",
            InfillPattern::CrossHatch => "cross-hatch",
            InfillPattern::Gyroid => "gyroid",
            InfillPattern::AdaptiveCubic => "adaptive-cubic",
            InfillPattern::Lightning => "lightning",
            InfillPattern::Auto => "auto",
        }
    }
}

/// The print settings a machine uses for one filament. The reference bundle carries a
/// separate print profile per printer *and* filament (`[print:3DLS PETG]`,
/// `[print:FLSun Super Racer PETG Speed]`, `[print:FLSun Super Racer TPU!!]`), so speeds
/// and retraction policy belong to the machine/material pair, never to the machine alone.
///
/// The same fields describe the machine's `[print.presets.*]` blocks, which is why one type
/// serves both: a preset block is a material block applied one stage earlier.
#[derive(Debug, Clone, Default, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct MaterialPrint {
    pub top_solid_layers: Option<u32>,
    pub bottom_solid_layers: Option<u32>,
    pub infill_density_pct: Option<f64>,
    pub infill_pattern: Option<String>,
    pub infill_overlap_pct: Option<f64>,
    pub perimeter_mm_s: Option<f64>,
    pub external_perimeter_mm_s: Option<f64>,
    pub infill_mm_s: Option<f64>,
    pub solid_infill_mm_s: Option<f64>,
    pub first_layer_mm_s: Option<f64>,
    pub travel_speed_mm_s: Option<f64>,
    pub max_print_speed_mm_s: Option<f64>,
    pub retract_on_crossing_only: Option<bool>,
    pub retract_min_travel_mm: Option<f64>,
    pub extrusion_width_mm: Option<f64>,
    pub first_layer_extrusion_width_mm: Option<f64>,
    pub first_layer_height_mm: Option<f64>,
    pub layer_height_mm: Option<f64>,
    pub perimeters: Option<u32>,
    pub adaptive_layer_height: Option<bool>,
}

impl MachineProfile {
    /// The print profile this machine uses for `preset_id`: the machine base overridden by
    /// its `[print.presets.<preset_id>]` block, when it has one.
    ///
    /// Infallible by design; call [`resolve_for_print`] before printing, so a block that
    /// breaks a rule is reported against the block rather than the base key it overrode.
    pub fn for_preset(&self, preset_id: &str) -> MachineProfile {
        let mut profile = self.clone();
        let Some(over) = self.print.presets.get(preset_id.trim()) else {
            return profile;
        };
        profile.apply_print_overrides(over);
        profile
    }

    /// The print profile this machine uses for `material_id`, over whatever preset profile
    /// it was derived from. One filament can change speeds, skin, fill, bead width and
    /// retraction policy without touching another machine or the PLA defaults.
    ///
    /// Infallible by design; call [`resolve_for_print`] before printing, so a block that
    /// breaks a rule is reported against the block rather than the base key it overrode.
    pub fn for_material(&self, material_id: &str) -> MachineProfile {
        let mut profile = self.clone();
        if let Some(over) = self
            .print
            .materials
            .get(&normalize_material_id(material_id))
        {
            profile.apply_print_overrides(over);
        }
        profile
    }

    /// Apply one print block over this profile. Shared by `[print.presets.*]` and
    /// `[print.materials.*]`, so a new field only has to be wired once.
    fn apply_print_overrides(&mut self, over: &MaterialPrint) {
        if let Some(value) = over.top_solid_layers {
            self.print.top_solid_layers = value;
        }
        if let Some(value) = over.bottom_solid_layers {
            self.print.bottom_solid_layers = value;
        }
        if let Some(value) = over.infill_overlap_pct {
            self.print.infill_overlap_pct = value;
        }
        if let Some(value) = over.infill_density_pct {
            self.print.infill_density_pct = Some(value);
        }
        if let Some(pattern) = &over.infill_pattern {
            self.print.infill_pattern = Some(pattern.clone());
        }
        if let Some(value) = over.layer_height_mm {
            self.print.layer_height_mm = Some(value);
        }
        if let Some(value) = over.perimeters {
            self.print.perimeters = Some(value);
        }
        if let Some(value) = over.adaptive_layer_height {
            self.print.adaptive_layer_height = value;
        }
        if let Some(value) = over.perimeter_mm_s {
            self.speeds.perimeter_mm_s = value;
        }
        if let Some(value) = over.external_perimeter_mm_s {
            self.speeds.external_perimeter_mm_s = value;
        }
        if let Some(value) = over.infill_mm_s {
            self.speeds.infill_mm_s = value;
        }
        if let Some(value) = over.solid_infill_mm_s {
            self.speeds.solid_infill_mm_s = value;
        }
        if let Some(value) = over.first_layer_mm_s {
            self.speeds.first_layer_mm_s = value;
        }
        if let Some(value) = over.travel_speed_mm_s {
            self.motion.travel_speed_mm_s = value;
        }
        if let Some(value) = over.max_print_speed_mm_s {
            self.motion.max_print_speed_mm_s = value;
        }
        if let Some(value) = over.retract_on_crossing_only {
            self.extruder.retract_on_crossing_only = value;
        }
        if let Some(value) = over.retract_min_travel_mm {
            self.extruder.retract_min_travel_mm = value;
        }
        if let Some(value) = over.extrusion_width_mm {
            self.machine.extrusion_width_mm = value;
        }
        if let Some(value) = over.first_layer_extrusion_width_mm {
            self.machine.first_layer_extrusion_width_mm = value;
        }
        if let Some(value) = over.first_layer_height_mm {
            self.machine.first_layer_height_mm = value;
        }
    }
}

/// The transports a `[network]` block may select. Only `local_export` works without a
/// network: it copies the finished G-code into `output_dir`.
pub const NETWORK_PROTOCOLS: [&str; 3] = ["moonraker", "octoprint", "local_export"];

/// Where an opt-in dispatch sends the G-code. Slicing never opens a socket; the dispatcher
/// runs only after the requested output file has passed its audit.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Network {
    /// One of [`NETWORK_PROTOCOLS`].
    pub protocol: String,
    /// Base URL for the HTTP transports, for example `http://printer.local`.
    #[serde(default)]
    pub host: Option<String>,
    #[serde(default)]
    pub port: Option<u16>,
    /// Destination directory for `local_export`: the transport for printers reached by
    /// removable media, a mounted share, or a watched folder (docs/SPEC.md, "local storage
    /// export"). No network is involved, which is why it stays supported alongside the
    /// HTTP transports. The path is used literally: `~` and environment variables are not
    /// expanded; dispatch rejects a blank value.
    #[serde(default)]
    pub output_dir: Option<String>,
    /// HTTP transports only; both flags are inert beside `local_export`.
    #[serde(default)]
    pub wake_on_upload: bool,
    #[serde(default)]
    pub auto_start_print: bool,
    /// Moonraker power device to switch on before an upload when `wake_on_upload`
    /// is set (for example `"Printer"`). OctoPrint wakes with `M80` instead.
    #[serde(default)]
    pub power_device: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GcodeConfig {
    pub start: String,
    pub end: String,
    /// Optional custom pause macro. Empty uses the firmware's built-in pause.
    #[serde(default)]
    pub pause: String,
    /// Optional custom filament-change macro. Empty uses the firmware's built-in command.
    #[serde(default)]
    pub filament_change: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MaterialLibrary {
    pub materials: BTreeMap<String, Material>,
}

pub use crate::physics::hotend_model::Polymer;

/// A material profile. `preferred_infill` feeds `--infill-pattern auto`; the support
/// interface values are used when tree supports are enabled. `auto_brim_mm` adds
/// first-layer brim loops, `first_layer_z_offset_mm` shifts the first layer's Z,
/// `avoid_crossing_perimeters` routes travels around the part, and `bridge_fan_pct`
/// sets the part-cooling fan while a bridge prints.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Material {
    pub name: String,
    /// Polymer family. It selects the melt model's thermal constants, so PETG or ABS
    /// is not modelled as PLA. A profile that omits the key is PLA.
    #[serde(default)]
    pub polymer: Polymer,
    pub nozzle_temp_c: f64,
    pub first_layer_nozzle_temp_c: f64,
    pub bed_temp_c: f64,
    pub first_layer_bed_temp_c: f64,
    pub max_volumetric_flow_mm3_s: f64,
    pub fan_min_pct: f64,
    pub fan_max_pct: f64,
    pub bridge_fan_pct: f64,
    pub disable_fan_first_layers: u32,
    pub full_fan_speed_layer: u32,
    pub retract_multiplier: f64,
    #[serde(default)]
    pub retract_override_mm: Option<f64>,
    /// Wipe length in millimetres after each retraction. The nozzle drags backward along
    /// the last printed segment at the retract speed, so the blob on the tip stays on the
    /// part instead of being carried to the next one. 0 is off.
    #[serde(default)]
    pub wipe_mm: f64,
    /// Marlin linear advance `K`. `None` leaves the firmware value alone, so no `M900`
    /// is emitted. Klipper uses pressure advance in its start macro instead.
    #[serde(default)]
    pub linear_advance_k: Option<f64>,
    pub avoid_crossing_perimeters: bool,
    pub preferred_infill: String,
    pub support_z_gap_mm: f64,
    #[serde(default = "default_support_interface_layers")]
    pub support_interface_layers: u32,
    #[serde(default = "default_support_interface_spacing_mm")]
    pub support_interface_spacing_mm: f64,
    pub auto_brim_mm: f64,
    pub first_layer_z_offset_mm: f64,
    /// Auxiliary side-fan speed percentage (0..=100) for printers with `has_aux_fan = true`.
    #[serde(default)]
    pub aux_fan_pct: f64,
    /// Chamber exhaust fan speed percentage (0..=100) during printing.
    #[serde(default)]
    pub exhaust_fan_pct: f64,
    /// Chamber exhaust fan speed percentage (0..=100) at print end for fume purge.
    #[serde(default)]
    pub end_exhaust_fan_pct: f64,
    /// Target chamber temperature in °C (0 disables). Active heaters emit `M141`/`M191`.
    #[serde(default)]
    pub chamber_temp_c: f64,
    /// Bed heat-soak dwell before printing, in minutes (0 disables).
    #[serde(default)]
    pub heat_soak_min: f64,
    /// Linear XY cooling shrinkage compensation percentage (0..=5%, e.g. 0.6 for ASA).
    #[serde(default)]
    pub shrinkage_xy_pct: f64,
    /// Extrusion multiplier applied to all layers (1.0 = 100%).
    #[serde(default = "default_flow_ratio")]
    pub flow_ratio: f64,
    /// Additional extrusion multiplier applied to the first layer only (1.05 = 105%).
    #[serde(default = "default_first_layer_flow_ratio")]
    pub first_layer_flow_ratio: f64,
    /// Filament density in g/cm3, used for the grams and cost estimate.
    #[serde(default = "default_material_density")]
    pub density_g_cm3: f64,
    /// Filament price in the owner's currency, used for the rough material cost.
    /// 0 hides the cost line.
    #[serde(default)]
    pub cost_per_kg: f64,
    /// Currency label for the cost line, for example "EUR". Empty shows the number alone.
    #[serde(default)]
    pub currency: String,
    #[serde(default)]
    pub overrides: BTreeMap<String, MaterialOverride>,
}

/// Optional per-machine deltas applied on top of a material base profile.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MaterialOverride {
    #[serde(default)]
    pub nozzle_temp_c: Option<f64>,
    #[serde(default)]
    pub first_layer_nozzle_temp_c: Option<f64>,
    #[serde(default)]
    pub bed_temp_c: Option<f64>,
    #[serde(default)]
    pub first_layer_bed_temp_c: Option<f64>,
    #[serde(default)]
    pub max_volumetric_flow_mm3_s: Option<f64>,
    #[serde(default)]
    pub fan_min_pct: Option<f64>,
    #[serde(default)]
    pub fan_max_pct: Option<f64>,
    #[serde(default)]
    pub bridge_fan_pct: Option<f64>,
    #[serde(default)]
    pub disable_fan_first_layers: Option<u32>,
    #[serde(default)]
    pub full_fan_speed_layer: Option<u32>,
    #[serde(default)]
    pub retract_multiplier: Option<f64>,
    #[serde(default)]
    pub retract_override_mm: Option<f64>,
    #[serde(default)]
    pub wipe_mm: Option<f64>,
    #[serde(default)]
    pub linear_advance_k: Option<f64>,
    #[serde(default)]
    pub avoid_crossing_perimeters: Option<bool>,
    #[serde(default)]
    pub preferred_infill: Option<String>,
    #[serde(default)]
    pub support_z_gap_mm: Option<f64>,
    #[serde(default)]
    pub support_interface_layers: Option<u32>,
    #[serde(default)]
    pub support_interface_spacing_mm: Option<f64>,
    #[serde(default)]
    pub auto_brim_mm: Option<f64>,
    #[serde(default)]
    pub first_layer_z_offset_mm: Option<f64>,
    #[serde(default)]
    pub flow_ratio: Option<f64>,
    #[serde(default)]
    pub first_layer_flow_ratio: Option<f64>,
    #[serde(default)]
    pub aux_fan_pct: Option<f64>,
    #[serde(default)]
    pub exhaust_fan_pct: Option<f64>,
    #[serde(default)]
    pub end_exhaust_fan_pct: Option<f64>,
    #[serde(default)]
    pub chamber_temp_c: Option<f64>,
    #[serde(default)]
    pub heat_soak_min: Option<f64>,
    #[serde(default)]
    pub shrinkage_xy_pct: Option<f64>,
}

fn require(condition: bool, message: impl Into<String>) -> Result<()> {
    if condition {
        Ok(())
    } else {
        Err(Error::config(message.into()))
    }
}

fn positive(value: f64, what: &str) -> Result<()> {
    require(
        value.is_finite() && value > 0.0,
        format!("{what} must be a finite positive number (got {value})"),
    )
}

fn in_range(value: f64, min: f64, max: f64, what: &str) -> Result<()> {
    require(
        value.is_finite() && value >= min && value <= max,
        format!("{what} must be within {min}..={max} (got {value})"),
    )
}

/// One value where the active machine profile differs from the copy this build ships.
#[derive(Debug, Clone, PartialEq)]
pub struct ProfileDrift {
    /// Label with its unit, as shown to the user.
    pub field: &'static str,
    /// The value the slicer will use, from the active file.
    pub active: String,
    /// The value in the shipped profile.
    pub shipped: String,
}

/// Compare the Z limits, the flow cap and the tower endstops of two profiles. Those
/// values set hard machine limits and change when a printer is calibrated, so a stale
/// copy of the file can slice with the wrong ceiling or flow.
pub fn profile_drift(active: &MachineProfile, shipped: &MachineProfile) -> Vec<ProfileDrift> {
    let mut drift = Vec::new();
    push_drift(
        &mut drift,
        "max Z (mm)",
        active.bounds.max_z_mm,
        shipped.bounds.max_z_mm,
    );
    if let (Some(active), Some(shipped)) = (
        active.bounds.cone_start_z_mm,
        shipped.bounds.cone_start_z_mm,
    ) {
        push_drift(&mut drift, "cone start Z (mm)", active, shipped);
    }
    push_drift(
        &mut drift,
        "flow limit (mm3/s)",
        active.extruder.max_volumetric_flow_mm3_s,
        shipped.extruder.max_volumetric_flow_mm3_s,
    );
    if let (Some(active), Some(shipped)) = (
        active.bounds.towers.as_ref(),
        shipped.bounds.towers.as_ref(),
    ) {
        push_drift(
            &mut drift,
            "tower A endstop (mm)",
            active.a_position_endstop_mm,
            shipped.a_position_endstop_mm,
        );
        push_drift(
            &mut drift,
            "tower B endstop (mm)",
            active.b_position_endstop_mm,
            shipped.b_position_endstop_mm,
        );
        push_drift(
            &mut drift,
            "tower C endstop (mm)",
            active.c_position_endstop_mm,
            shipped.c_position_endstop_mm,
        );
    }
    drift
}

fn push_drift(drift: &mut Vec<ProfileDrift>, field: &'static str, active: f64, shipped: f64) {
    if (active - shipped).abs() > 1e-6 {
        drift.push(ProfileDrift {
            field,
            active: format_limit(active),
            shipped: format_limit(shipped),
        });
    }
}

fn format_limit(value: f64) -> String {
    let text = format!("{value:.4}");
    text.trim_end_matches('0').trim_end_matches('.').to_string()
}

fn load_toml<T: for<'de> Deserialize<'de>>(path: &Path) -> Result<T> {
    let text = std::fs::read_to_string(path).map_err(|e| Error::io(path.display(), e))?;
    toml::from_str(&text).map_err(|e| Error::parse(path.display(), e))
}

pub fn load_machine(path: &Path) -> Result<MachineProfile> {
    let profile: MachineProfile = load_toml(path)?;
    // `--machine` finds the profile by file stem, while material overrides and reports key
    // on `[machine].id`; two names for one machine would drift silently.
    if let Some(stem) = path.file_stem().and_then(|stem| stem.to_str()) {
        if profile.machine.id != stem {
            return Err(Error::config(format!(
                "{}: [machine].id is '{}' but the file is named '{}'; set [machine].id = \"{stem}\" or rename the file",
                path.display(),
                profile.machine.id,
                stem
            )));
        }
    }
    profile
        .validate()
        .map_err(|e| e.with_config_prefix(&path.display().to_string()))?;
    Ok(profile)
}

pub fn load_materials(path: &Path) -> Result<MaterialLibrary> {
    let library: MaterialLibrary = load_toml(path)?;
    library
        .validate()
        .map_err(|e| e.with_config_prefix(&path.display().to_string()))?;
    Ok(library)
}

/// Path of a machine profile inside a config directory.
pub fn machine_path(config_dir: &Path, machine_id: &str) -> Result<PathBuf> {
    let candidate = config_dir.join(format!("{machine_id}.toml"));
    if candidate.is_file() {
        Ok(candidate)
    } else {
        Err(Error::config(format!(
            "unknown machine '{machine_id}': expected {}",
            candidate.display()
        )))
    }
}

/// One TOML file in a config directory that could not be used as a machine profile.
/// `reason` names the file and the parse or validation error.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkippedProfile {
    pub path: PathBuf,
    pub reason: String,
}

/// One file in a config directory that is shaped like a machine profile.
struct ProfileFile {
    stem: String,
    path: PathBuf,
    text: String,
}

/// Every `.toml` file in the config directory that carries a `[machine]` table, in file
/// name order. `materials.toml` is the shared library, not a machine, so it is skipped.
/// A file that cannot be read or parsed is returned as an error entry, because it may
/// have been a profile with a typo; a file without a `[machine]` table is a notes file
/// and is not returned at all.
fn profile_files(config_dir: &Path) -> Result<(Vec<ProfileFile>, Vec<SkippedProfile>)> {
    let entries =
        std::fs::read_dir(config_dir).map_err(|error| Error::io(config_dir.display(), error))?;
    let mut files = Vec::new();
    let mut broken = Vec::new();
    for entry in entries {
        let path = entry
            .map_err(|error| Error::io(config_dir.display(), error))?
            .path();
        if path.extension().and_then(|ext| ext.to_str()) != Some("toml") {
            continue;
        }
        let Some(stem) = path.file_stem().and_then(|stem| stem.to_str()) else {
            continue;
        };
        if stem == "materials" {
            continue;
        }
        let text = match std::fs::read_to_string(&path) {
            Ok(text) => text,
            Err(error) => {
                broken.push(SkippedProfile {
                    path: path.clone(),
                    reason: format!("{}: {error}", path.display()),
                });
                continue;
            }
        };
        // Parse the document rather than sniff the text: `[ machine ]` is legal TOML, and
        // a comment mentioning `[machine]` does not make a notes file a profile.
        match text.parse::<toml::Table>() {
            Ok(document) => {
                if document
                    .get("machine")
                    .and_then(toml::Value::as_table)
                    .is_none()
                {
                    continue;
                }
            }
            Err(error) => {
                broken.push(SkippedProfile {
                    path: path.clone(),
                    reason: format!("{}: {error}", path.display()),
                });
                continue;
            }
        }
        files.push(ProfileFile {
            stem: stem.to_string(),
            path: path.clone(),
            text,
        });
    }
    files.sort_by(|left, right| left.stem.cmp(&right.stem));
    broken.sort_by(|left, right| left.path.cmp(&right.path));
    Ok((files, broken))
}

/// Sorted ids of the machine profiles in a config directory. `materials.toml` is the shared
/// library, not a machine, so it is never reported. This keeps the original rule: a TOML
/// file with a `[machine]` table is a profile. A profile that fails to load is left out
/// without a word; use [`machine_ids_reporting`] to show the user why.
pub fn machine_ids(config_dir: &Path) -> Result<Vec<String>> {
    let (files, _) = profile_files(config_dir)?;
    Ok(files.into_iter().map(|file| file.stem).collect())
}

/// The same list as [`machine_ids`], plus one entry for every file that was meant to be a
/// machine profile but does not load, so a picker can say `bearpole.toml: line 4: ...`
/// instead of hiding the machine. Files that fail to parse or fail the value checks are
/// reported and left out of the id list.
pub fn machine_ids_reporting(config_dir: &Path) -> Result<(Vec<String>, Vec<SkippedProfile>)> {
    let (files, mut skipped) = profile_files(config_dir)?;
    let mut ids = Vec::new();
    for file in files {
        match toml::from_str::<MachineProfile>(&file.text) {
            Ok(profile) => match profile.validate() {
                Ok(()) => ids.push(file.stem),
                Err(error) => skipped.push(SkippedProfile {
                    path: file.path.clone(),
                    reason: format!("{}: {error}", file.path.display()),
                }),
            },
            Err(error) => skipped.push(SkippedProfile {
                path: file.path.clone(),
                reason: format!("{}: {error}", file.path.display()),
            }),
        }
    }
    ids.sort();
    skipped.sort_by(|left, right| left.path.cmp(&right.path));
    Ok((ids, skipped))
}

/// Brace expressions in a template, in order, without their braces. Both the public
/// `template_keys` helper and the validator scan through this, so they cannot drift.
fn brace_expressions(template: &str) -> Vec<&str> {
    let mut expressions = Vec::new();
    let mut rest = template;
    while let Some(open) = rest.find('{') {
        let after = &rest[open + 1..];
        let Some(close) = after.find('}') else {
            break;
        };
        expressions.push(&after[..close]);
        rest = &after[close + 1..];
    }
    expressions
}

/// Extract `{placeholder}` names from a G-code template.
pub fn template_keys(template: &str) -> Vec<String> {
    brace_expressions(template)
        .into_iter()
        .filter(|key| !key.is_empty() && key.chars().all(|c| c.is_ascii_alphanumeric() || c == '_'))
        .map(str::to_string)
        .collect()
}

impl MachineProfile {
    pub fn validate(&self) -> Result<()> {
        let m = &self.machine;
        require(!m.id.is_empty(), "machine.id must not be empty")?;
        require(!m.name.is_empty(), "machine.name must not be empty")?;
        positive(m.nozzle_diameter_mm, "machine.nozzle_diameter_mm")?;
        positive(m.filament_diameter_mm, "machine.filament_diameter_mm")?;
        positive(m.extrusion_width_mm, "machine.extrusion_width_mm")?;
        positive(
            m.first_layer_extrusion_width_mm,
            "machine.first_layer_extrusion_width_mm",
        )?;
        in_range(
            m.extrusion_width_mm,
            m.nozzle_diameter_mm * 0.5,
            m.nozzle_diameter_mm * 2.5,
            "machine.extrusion_width_mm",
        )?;
        in_range(
            m.first_layer_extrusion_width_mm,
            m.nozzle_diameter_mm * 0.5,
            m.nozzle_diameter_mm * 3.0,
            "machine.first_layer_extrusion_width_mm",
        )?;
        positive(m.min_layer_height_mm, "machine.min_layer_height_mm")?;
        positive(m.max_layer_height_mm, "machine.max_layer_height_mm")?;
        require(
            m.min_layer_height_mm <= m.max_layer_height_mm,
            "machine.min_layer_height_mm must not exceed max_layer_height_mm",
        )?;
        in_range(
            m.first_layer_height_mm,
            m.min_layer_height_mm,
            m.max_layer_height_mm,
            "machine.first_layer_height_mm",
        )?;

        self.bounds.validate()?;
        self.motion.validate(m)?;
        self.speeds.validate(&self.motion)?;
        self.extruder.validate()?;
        self.cooling.validate()?;
        self.print.validate()?;
        for (name, opt) in [
            ("print.outer_wall_width_mm", self.print.outer_wall_width_mm),
            ("print.inner_wall_width_mm", self.print.inner_wall_width_mm),
            ("print.infill_width_mm", self.print.infill_width_mm),
            (
                "print.top_surface_width_mm",
                self.print.top_surface_width_mm,
            ),
        ] {
            if let Some(w) = opt {
                let lo = m.nozzle_diameter_mm * 0.5;
                let hi = m.nozzle_diameter_mm * 2.5;
                in_range(w, lo, hi, name)?;
            }
        }
        in_range(self.seam.scarf_length_mm, 1.0, 30.0, "seam.scarf_length_mm")?;
        if !matches!(self.seam.position.as_str(), "nearest" | "aligned" | "rear") {
            return Err(Error::config(
                "seam.position must be 'nearest', 'aligned' or 'rear'",
            ));
        }
        if !(4..=64).contains(&self.seam.scarf_steps) {
            return Err(Error::config("seam.scarf_steps must be within 4..=64"));
        }
        in_range(
            self.seam.z_ramp_start_ratio,
            0.0,
            1.0,
            "seam.z_ramp_start_ratio",
        )?;
        // A block's layer height has to fit this machine, not just the generic range.
        let blocks = self
            .print
            .presets
            .iter()
            .map(|(id, over)| (format!("print.presets.{id}"), over))
            .chain(
                self.print
                    .materials
                    .iter()
                    .map(|(id, over)| (format!("print.materials.{id}"), over)),
            );
        for (block, over) in blocks {
            if let Some(value) = over.layer_height_mm {
                in_range(
                    value,
                    m.min_layer_height_mm,
                    m.max_layer_height_mm,
                    &format!("{block}.layer_height_mm"),
                )?;
            }
        }
        if let Some(network) = &self.network {
            network.validate()?;
        }
        require(
            matches!(
                self.probe.probe_type.as_str(),
                "none" | "bltouch" | "eddy" | "load_cell"
            ),
            "probe.type must be 'none', 'bltouch', 'eddy' or 'load_cell'",
        )?;
        in_range(
            self.probe.adaptive_margin_mm,
            0.0,
            50.0,
            "probe.adaptive_margin_mm",
        )?;
        require(
            !self.probe.mesh_in_gcode || self.probe.probe_type != "none",
            "probe.mesh_in_gcode needs a probe: set probe.type to 'bltouch', 'eddy' or 'load_cell'",
        )?;
        self.gcode.validate()?;
        Ok(())
    }
}

impl BoundsConfig {
    /// Centre of the printable bed. A delta is centred on the origin; a box bed runs
    /// from `0,0` to `bed_x_mm,bed_y_mm`.
    pub fn center(&self) -> (f64, f64) {
        match self.shape {
            BoundShape::DeltaCone => (0.0, 0.0),
            BoundShape::Box => (
                self.bed_x_mm.unwrap_or(0.0) * 0.5,
                self.bed_y_mm.unwrap_or(0.0) * 0.5,
            ),
        }
    }

    fn validate(&self) -> Result<()> {
        positive(self.max_z_mm, "bounds.max_z_mm")?;
        match self.shape {
            BoundShape::DeltaCone => {
                positive(
                    self.bed_radius_mm.ok_or_else(|| {
                        Error::config("bounds.bed_radius_mm is required for delta_cone")
                    })?,
                    "bounds.bed_radius_mm",
                )?;
                positive(
                    self.delta_radius_mm.ok_or_else(|| {
                        Error::config("bounds.delta_radius_mm is required for delta_cone")
                    })?,
                    "bounds.delta_radius_mm",
                )?;
                positive(
                    self.arm_length_mm.ok_or_else(|| {
                        Error::config("bounds.arm_length_mm is required for delta_cone")
                    })?,
                    "bounds.arm_length_mm",
                )?;
                positive(
                    self.cone_start_z_mm.ok_or_else(|| {
                        Error::config("bounds.cone_start_z_mm is required for delta_cone")
                    })?,
                    "bounds.cone_start_z_mm",
                )?;
                require(
                    self.cone_top_radius_mm.is_some(),
                    "bounds.cone_top_radius_mm is required for delta_cone",
                )?;
                require(
                    self.towers.is_some(),
                    "bounds.towers is required for delta_cone",
                )?;
                require(
                    self.bed_x_mm.is_none() && self.bed_y_mm.is_none(),
                    "bounds.bed_x_mm/bed_y_mm are only valid for a box envelope",
                )?;
            }
            BoundShape::Box => {
                positive(
                    self.bed_x_mm
                        .ok_or_else(|| Error::config("bounds.bed_x_mm is required for box"))?,
                    "bounds.bed_x_mm",
                )?;
                positive(
                    self.bed_y_mm
                        .ok_or_else(|| Error::config("bounds.bed_y_mm is required for box"))?,
                    "bounds.bed_y_mm",
                )?;
                require(
                    self.delta_radius_mm.is_none() && self.arm_length_mm.is_none(),
                    "delta geometry is only valid for a delta_cone envelope",
                )?;
                require(
                    self.towers.is_none(),
                    "bounds.towers is only valid for a delta_cone envelope",
                )?;
            }
        }
        Ok(())
    }
}

impl Motion {
    /// The hop height in effect. A `[motion.zhop]` block replaces the older scalar
    /// `allow_z_hop` / `z_hop_mm` pair without breaking existing profiles.
    pub fn hop_height_mm(&self) -> f64 {
        self.zhop
            .as_ref()
            .map(|zhop| zhop.height_mm)
            .unwrap_or(if self.allow_z_hop { self.z_hop_mm } else { 0.0 })
    }

    pub fn hop_type(&self) -> &str {
        self.zhop
            .as_ref()
            .map(|zhop| zhop.hop_type.as_str())
            .unwrap_or("vertical")
    }

    pub fn spiral_radius_mm(&self) -> f64 {
        self.zhop
            .as_ref()
            .map(|zhop| zhop.spiral_radius_mm)
            .unwrap_or(0.0)
    }

    /// Snap a Z coordinate to the configured leadscrew step. The stage 6 option lives
    /// under `[motion.zhop]`, because the hop is the only Z move that is not already a
    /// layer plane.
    pub fn quantize_z(&self, z: f64) -> f64 {
        match &self.zhop {
            Some(zhop) if zhop.quantize_to_leadscrew && zhop.leadscrew_step_mm > 0.0 => {
                (z / zhop.leadscrew_step_mm).round() * zhop.leadscrew_step_mm
            }
            _ => z,
        }
    }

    /// Floor variant for the model top: a final plane must not move above the part.
    pub fn quantize_z_floor(&self, z: f64) -> f64 {
        match &self.zhop {
            Some(zhop) if zhop.quantize_to_leadscrew && zhop.leadscrew_step_mm > 0.0 => {
                (z / zhop.leadscrew_step_mm).floor() * zhop.leadscrew_step_mm
            }
            _ => z,
        }
    }

    fn validate(&self, machine: &MachineInfo) -> Result<()> {
        positive(self.max_speed_xy_mm_s, "motion.max_speed_xy_mm_s")?;
        positive(self.max_speed_z_mm_s, "motion.max_speed_z_mm_s")?;
        positive(self.max_print_speed_mm_s, "motion.max_print_speed_mm_s")?;
        positive(self.travel_speed_mm_s, "motion.travel_speed_mm_s")?;
        positive(self.max_accel_mm_s2, "motion.max_accel_mm_s2")?;
        for (name, value) in [
            ("motion.accel.outer_wall_mm_s2", self.accel.outer_wall_mm_s2),
            ("motion.accel.inner_wall_mm_s2", self.accel.inner_wall_mm_s2),
            ("motion.accel.infill_mm_s2", self.accel.infill_mm_s2),
            (
                "motion.accel.first_layer_mm_s2",
                self.accel.first_layer_mm_s2,
            ),
            ("motion.accel.overhang_mm_s2", self.accel.overhang_mm_s2),
        ] {
            if let Some(v) = value {
                in_range(v, 50.0, self.max_accel_mm_s2, name)?;
            }
        }
        require(
            self.travel_speed_mm_s <= self.max_speed_xy_mm_s,
            format!(
                "motion.travel_speed_mm_s ({}) exceeds motion.max_speed_xy_mm_s ({})",
                self.travel_speed_mm_s, self.max_speed_xy_mm_s
            ),
        )?;
        require(
            self.max_print_speed_mm_s <= self.max_speed_xy_mm_s,
            format!(
                "motion.max_print_speed_mm_s ({}) exceeds motion.max_speed_xy_mm_s ({})",
                self.max_print_speed_mm_s, self.max_speed_xy_mm_s
            ),
        )?;
        // A delta moves Z with all three carriages, so Klipper's max_z_velocity may sit
        // near max_velocity. A leadscrew Cartesian must stay in a low-speed regime.
        let z_ceiling = match machine.kinematics {
            Kinematics::Delta => self.max_speed_xy_mm_s,
            Kinematics::Cartesian => 60.0,
        };
        require(
            self.max_speed_z_mm_s <= z_ceiling,
            format!(
                "motion.max_speed_z_mm_s ({}) exceeds the credible ceiling ({z_ceiling})",
                self.max_speed_z_mm_s
            ),
        )?;
        in_range(
            self.gantry_clearance_mm,
            0.0,
            1000.0,
            "motion.gantry_clearance_mm",
        )?;
        in_range(self.z_hop_mm, 0.0, 5.0, "motion.z_hop_mm")?;
        if !self.allow_z_hop {
            require(
                self.z_hop_mm == 0.0,
                "motion.z_hop_mm must be 0 when allow_z_hop is false",
            )?;
        }
        require(
            machine.kinematics == Kinematics::Delta || self.z_hop_mm <= 1.0,
            "a Cartesian machine may not hop more than 1 mm",
        )?;
        if self.arc_fitting.enabled {
            in_range(
                self.arc_fitting.chordal_tolerance_mm,
                0.001,
                0.1,
                "motion.arc_fitting.chordal_tolerance_mm",
            )?;
            positive(
                self.arc_fitting.min_radius_mm,
                "motion.arc_fitting.min_radius_mm",
            )?;
            positive(
                self.arc_fitting.max_radius_mm,
                "motion.arc_fitting.max_radius_mm",
            )?;
            require(
                self.arc_fitting.min_radius_mm < self.arc_fitting.max_radius_mm,
                "motion.arc_fitting.min_radius_mm must be less than max_radius_mm",
            )?;
        }
        if let Some(zhop) = &self.zhop {
            require(
                matches!(zhop.hop_type.as_str(), "vertical" | "sloped" | "spiral"),
                "motion.zhop.type must be 'vertical', 'sloped' or 'spiral'",
            )?;
            in_range(zhop.height_mm, 0.0, 5.0, "motion.zhop.height_mm")?;
            in_range(
                zhop.spiral_radius_mm,
                0.0,
                5.0,
                "motion.zhop.spiral_radius_mm",
            )?;
            if zhop.hop_type == "spiral" && zhop.height_mm > 0.0 {
                positive(zhop.spiral_radius_mm, "motion.zhop.spiral_radius_mm")?;
            }
            if zhop.quantize_to_leadscrew {
                in_range(
                    zhop.leadscrew_step_mm,
                    0.001,
                    1.0,
                    "motion.zhop.leadscrew_step_mm",
                )?;
            }
            require(
                machine.kinematics == Kinematics::Delta || zhop.height_mm <= 1.0,
                "a Cartesian machine may not hop more than 1 mm",
            )?;
        }
        Ok(())
    }
}

impl Speeds {
    fn validate(&self, motion: &Motion) -> Result<()> {
        for (value, name) in [
            (self.perimeter_mm_s, "speeds.perimeter_mm_s"),
            (
                self.external_perimeter_mm_s,
                "speeds.external_perimeter_mm_s",
            ),
            (self.infill_mm_s, "speeds.infill_mm_s"),
            (self.solid_infill_mm_s, "speeds.solid_infill_mm_s"),
            (self.first_layer_mm_s, "speeds.first_layer_mm_s"),
        ] {
            positive(value, name)?;
            in_range(
                self.small_perimeter_radius_mm,
                0.0,
                50.0,
                "speeds.small_perimeter_radius_mm",
            )?;
            in_range(
                self.small_perimeter_mm_s,
                1.0,
                200.0,
                "speeds.small_perimeter_mm_s",
            )?;
            in_range(
                self.overhang_10_pct_mm_s,
                1.0,
                200.0,
                "speeds.overhang_10_pct_mm_s",
            )?;
            in_range(
                self.overhang_25_pct_mm_s,
                1.0,
                200.0,
                "speeds.overhang_25_pct_mm_s",
            )?;
            in_range(
                self.overhang_50_pct_mm_s,
                1.0,
                200.0,
                "speeds.overhang_50_pct_mm_s",
            )?;
            in_range(
                self.overhang_75_pct_mm_s,
                1.0,
                200.0,
                "speeds.overhang_75_pct_mm_s",
            )?;
            require(
                value <= motion.max_speed_xy_mm_s,
                format!("{name} ({value}) exceeds motion.max_speed_xy_mm_s"),
            )?;
        }
        require(
            self.external_perimeter_mm_s <= self.perimeter_mm_s,
            "speeds.external_perimeter_mm_s should not exceed speeds.perimeter_mm_s",
        )?;
        Ok(())
    }
}

impl Extruder {
    fn validate(&self) -> Result<()> {
        require(
            !self.drive_type.is_empty(),
            "extruder.drive_type must not be empty",
        )?;
        require(!self.model.is_empty(), "extruder.model must not be empty")?;
        positive(
            self.max_volumetric_flow_mm3_s,
            "extruder.max_volumetric_flow_mm3_s",
        )?;
        in_range(
            self.max_volumetric_flow_mm3_s,
            0.1,
            60.0,
            "extruder.max_volumetric_flow_mm3_s",
        )?;
        in_range(self.base_retract_mm, 0.0, 10.0, "extruder.base_retract_mm")?;
        positive(self.retract_speed_mm_s, "extruder.retract_speed_mm_s")?;
        in_range(
            self.retract_speed_mm_s,
            1.0,
            200.0,
            "extruder.retract_speed_mm_s",
        )?;
        in_range(
            self.retract_min_travel_mm,
            0.0,
            20.0,
            "extruder.retract_min_travel_mm",
        )?;
        Ok(())
    }
}

impl Cooling {
    fn validate(&self) -> Result<()> {
        require(
            !self.cooling_type.is_empty(),
            "cooling.type must not be empty",
        )?;
        in_range(
            self.min_spin_floor_pct,
            0.0,
            100.0,
            "cooling.min_spin_floor_pct",
        )?;
        in_range(
            self.max_power_cap_pct,
            0.0,
            100.0,
            "cooling.max_power_cap_pct",
        )?;
        in_range(
            self.min_layer_time_s,
            0.0,
            120.0,
            "cooling.min_layer_time_s",
        )?;
        in_range(
            self.min_print_speed_mm_s,
            1.0,
            100.0,
            "cooling.min_print_speed_mm_s",
        )?;
        require(
            self.min_spin_floor_pct < self.max_power_cap_pct,
            "cooling.min_spin_floor_pct must be below cooling.max_power_cap_pct",
        )?;
        in_range(
            self.overhang_boost_pct,
            0.0,
            100.0,
            "cooling.overhang_boost_pct",
        )?;
        in_range(
            self.fan_lead_time_ms,
            0.0,
            2000.0,
            "cooling.fan_lead_time_ms",
        )?;
        Ok(())
    }
}

impl PrintConfig {
    fn validate(&self) -> Result<()> {
        require(
            (1..=50).contains(&self.top_solid_layers),
            "print.top_solid_layers must be within 1..=50",
        )?;
        require(
            (1..=50).contains(&self.bottom_solid_layers),
            "print.bottom_solid_layers must be within 1..=50",
        )?;
        in_range(
            self.infill_overlap_pct,
            0.0,
            90.0,
            "print.infill_overlap_pct",
        )?;
        require(
            self.skirt_loops <= 10,
            "print.skirt_loops must be within 0..=10",
        )?;
        in_range(self.skirt_distance_mm, 0.5, 25.0, "print.skirt_distance_mm")?;
        in_range(
            self.ironing_spacing_mm,
            0.05,
            2.0,
            "print.ironing_spacing_mm",
        )?;
        in_range(self.ironing_flow_pct, 1.0, 100.0, "print.ironing_flow_pct")?;
        in_range(
            self.fuzzy_skin_thickness_mm,
            0.0,
            1.5,
            "print.fuzzy_skin_thickness_mm",
        )?;
        in_range(
            self.fuzzy_skin_point_dist_mm,
            0.1,
            5.0,
            "print.fuzzy_skin_point_dist_mm",
        )?;
        require(
            self.gradual_infill_steps <= 8,
            "print.gradual_infill_steps must be within 0..=8",
        )?;
        in_range(
            self.gradual_infill_step_height_mm,
            0.2,
            20.0,
            "print.gradual_infill_step_height_mm",
        )?;
        in_range(self.bridge_flow_ratio, 0.5, 1.5, "print.bridge_flow_ratio")?;
        require(
            matches!(self.brim_type.as_str(), "full" | "mouse_ears"),
            "print.brim_type must be 'full' or 'mouse_ears'",
        )?;
        in_range(
            self.mouse_ear_radius_mm,
            2.0,
            25.0,
            "print.mouse_ear_radius_mm",
        )?;
        require(
            matches!(self.support_style.as_str(), "tree" | "snug"),
            "print.support_style must be 'tree' or 'snug'",
        )?;
        in_range(
            self.tree_min_overhang_area_mm2,
            0.0,
            500.0,
            "print.tree_min_overhang_area_mm2",
        )?;
        in_range(
            self.critical_overhang_deg,
            0.0,
            89.0,
            "print.critical_overhang_deg",
        )?;
        if !matches!(
            self.wall_ordering.as_str(),
            "inner_outer" | "outer_inner" | "inner_outer_inner"
        ) {
            return Err(Error::config(format!(
                "print.wall_ordering must be 'inner_outer', 'outer_inner' or 'inner_outer_inner' (got '{}')",
                self.wall_ordering
            )));
        }
        if !matches!(self.perimeter_engine.as_str(), "classic" | "arachne") {
            return Err(Error::config(
                "print.perimeter_engine must be 'classic' or 'arachne'",
            ));
        }
        in_range(
            self.min_feature_size_ratio,
            0.3,
            1.0,
            "print.min_feature_size_ratio",
        )?;
        in_range(
            self.max_line_width_ratio,
            1.0,
            2.0,
            "print.max_line_width_ratio",
        )?;
        in_range(
            self.elephant_foot_compensation_mm,
            0.0,
            1.0,
            "print.elephant_foot_compensation_mm",
        )?;
        in_range(
            self.xy_hole_compensation_mm,
            -1.0,
            1.0,
            "print.xy_hole_compensation_mm",
        )?;
        in_range(
            self.xy_contour_compensation_mm,
            -1.0,
            1.0,
            "print.xy_contour_compensation_mm",
        )?;
        require(
            self.min_feature_size_ratio < self.max_line_width_ratio,
            "print.min_feature_size_ratio must be less than max_line_width_ratio",
        )?;
        if self.tree_branch_spacing_mm < 1.0 || self.tree_branch_spacing_mm > 40.0 {
            return Err(Error::config(format!(
                "print.tree_branch_spacing_mm must be within 1..=40 mm (got {:.2})",
                self.tree_branch_spacing_mm
            )));
        }
        if self.tree_trunk_diameter_mm < 0.8 || self.tree_trunk_diameter_mm > 20.0 {
            return Err(Error::config(format!(
                "print.tree_trunk_diameter_mm must be within 0.8..=20 mm (got {:.2})",
                self.tree_trunk_diameter_mm
            )));
        }
        if self.tree_max_tip_drift_mm < 0.0 || self.tree_max_tip_drift_mm > 100.0 {
            return Err(Error::config(format!(
                "print.tree_max_tip_drift_mm must be within 0..=100 mm (got {:.2})",
                self.tree_max_tip_drift_mm
            )));
        }
        if self.tree_clearance_mm < 0.0 || self.tree_clearance_mm > 4.0 {
            return Err(Error::config(format!(
                "print.tree_clearance_mm must be within 0..=4 mm (got {:.2})",
                self.tree_clearance_mm
            )));
        }
        if let Some(value) = self.infill_density_pct {
            in_range(value, 0.0, 100.0, "print.infill_density_pct")?;
        }
        if let Some(pattern) = self.infill_pattern.as_deref() {
            InfillPattern::parse(pattern)?;
        }
        for id in self.presets.keys() {
            require(
                Preset::ALL.iter().any(|preset| preset.label() == id),
                format!(
                    "print.presets.{id}: not a preset; use one of {}",
                    Preset::ALL.map(|preset| preset.label()).join(", ")
                ),
            )?;
        }
        for id in self.materials.keys() {
            // A non-canonical key is never matched by for_material, which would silently
            // print that filament with the machine defaults instead of this block.
            require(
                normalize_material_id(id) == *id,
                format!(
                    "print.materials.{id}: key must be the canonical id '{}'",
                    normalize_material_id(id)
                ),
            )?;
        }
        // A preset block and a material block carry the same print fields, so they share one
        // set of rules; only the key is checked differently. Layer height is checked against
        // the machine that owns the block, in MachineProfile::validate.
        let blocks = self
            .presets
            .iter()
            .map(|(id, over)| (format!("print.presets.{id}"), over))
            .chain(
                self.materials
                    .iter()
                    .map(|(id, over)| (format!("print.materials.{id}"), over)),
            );
        for (block, over) in blocks {
            let what = |key: &str| format!("{block}.{key}");
            if let Some(value) = over.perimeters {
                require(
                    (1..=16).contains(&value),
                    format!("{} must be within 1..=16", what("perimeters")),
                )?;
            }
            for (key, value) in [
                ("top_solid_layers", over.top_solid_layers),
                ("bottom_solid_layers", over.bottom_solid_layers),
            ] {
                if let Some(value) = value {
                    require(
                        (1..=50).contains(&value),
                        format!("{} must be within 1..=50", what(key)),
                    )?;
                }
            }
            if let Some(value) = over.infill_density_pct {
                in_range(value, 0.0, 100.0, &what("infill_density_pct"))?;
            }
            if let Some(pattern) = over.infill_pattern.as_deref() {
                InfillPattern::parse(pattern).map_err(|_| {
                    Error::config(format!(
                        "{} must be rectilinear, grid, gyroid, adaptive-cubic, lightning or auto (got '{pattern}')",
                        what("infill_pattern")
                    ))
                })?;
            }
            if let Some(value) = over.infill_overlap_pct {
                in_range(value, 0.0, 90.0, &what("infill_overlap_pct"))?;
            }
            for (key, value) in [
                ("perimeter_mm_s", over.perimeter_mm_s),
                ("external_perimeter_mm_s", over.external_perimeter_mm_s),
                ("infill_mm_s", over.infill_mm_s),
                ("solid_infill_mm_s", over.solid_infill_mm_s),
                ("first_layer_mm_s", over.first_layer_mm_s),
                ("travel_speed_mm_s", over.travel_speed_mm_s),
                ("max_print_speed_mm_s", over.max_print_speed_mm_s),
                ("extrusion_width_mm", over.extrusion_width_mm),
                (
                    "first_layer_extrusion_width_mm",
                    over.first_layer_extrusion_width_mm,
                ),
                ("first_layer_height_mm", over.first_layer_height_mm),
            ] {
                if let Some(value) = value {
                    positive(value, &what(key))?;
                }
            }
            if let Some(value) = over.retract_min_travel_mm {
                in_range(value, 0.0, 20.0, &what("retract_min_travel_mm"))?;
            }
        }
        Ok(())
    }
}

impl Network {
    fn validate(&self) -> Result<()> {
        if !NETWORK_PROTOCOLS.contains(&self.protocol.as_str()) {
            return Err(Error::config(format!(
                "network.protocol must be one of {} (got '{}')",
                NETWORK_PROTOCOLS.join(", "),
                self.protocol
            )));
        }
        match self.protocol.as_str() {
            "moonraker" => {
                require(
                    self.host.is_some(),
                    "network.host is required for the moonraker protocol",
                )?;
                require(
                    self.port.is_some(),
                    "network.port is required for the moonraker protocol",
                )?;
            }
            "octoprint" => {
                require(
                    self.host.is_some(),
                    "network.host is required for the octoprint protocol",
                )?;
            }
            // local_export: the only transport that needs neither host nor port. A blank
            // path still loads, as it always did; dispatch rejects it before writing.
            "local_export" => {
                require(
                    self.output_dir.is_some(),
                    "network.output_dir is required for the local_export protocol",
                )?;
            }
            // Any further transport added to NETWORK_PROTOCOLS has no extra requirement.
            _ => {}
        }
        Ok(())
    }
}

impl GcodeConfig {
    fn validate(&self) -> Result<()> {
        require(
            !self.start.trim().is_empty(),
            "gcode.start must not be empty",
        )?;
        require(!self.end.trim().is_empty(), "gcode.end must not be empty")?;
        for template in [&self.start, &self.end, &self.pause, &self.filament_change] {
            // Every brace expression is checked, including non-identifier shapes such as
            // `{bed temp}`: the renderer would otherwise emit it verbatim.
            for expression in brace_expressions(template) {
                require(
                    TEMPLATE_KEYS.contains(&expression),
                    format!("gcode template uses unknown placeholder '{{{expression}}}'"),
                )?;
            }
        }
        Ok(())
    }
}

impl MaterialLibrary {
    pub fn validate(&self) -> Result<()> {
        require(!self.materials.is_empty(), "materials must not be empty")?;
        for (id, material) in &self.materials {
            material
                .validate()
                .map_err(|e| e.with_config_prefix(&format!("materials.{id}")))?;
        }
        Ok(())
    }

    /// Look up a material, accepting the common aliases for PLA+.
    pub fn get(&self, id: &str) -> Result<&Material> {
        let key = normalize_material_id(id);
        self.materials.get(key.as_str()).ok_or_else(|| {
            let known: Vec<&str> = self.materials.keys().map(|k| k.as_str()).collect();
            Error::config(format!(
                "unknown material '{id}': known materials are {}",
                known.join(", ")
            ))
        })
    }
}

/// Warn when the polymer family does not match the nozzle or bed temperature.
///
/// The words are user-facing, so they name the profile keys to check.
pub fn polymer_temperature_warnings(
    polymer: Polymer,
    nozzle_temp_c: f64,
    bed_temp_c: f64,
) -> Vec<String> {
    let mut warnings = Vec::new();
    let name = polymer.label();
    let (low, high) = polymer.temperature_window_c();
    if !nozzle_temp_c.is_finite() || nozzle_temp_c < low - 1e-9 || nozzle_temp_c > high + 1e-9 {
        warnings.push(format!(
            "polymer {name} conflicts with nozzle_temp_c {nozzle_temp_c:.0} °C; stay within {low:.0}-{high:.0} °C or check the polymer"
        ));
    }
    let (low, high) = polymer.bed_temperature_window_c();
    if !bed_temp_c.is_finite() || bed_temp_c < low - 1e-9 || bed_temp_c > high + 1e-9 {
        warnings.push(format!(
            "polymer {name} conflicts with bed_temp_c {bed_temp_c:.0} °C; stay within {low:.0}-{high:.0} °C or check the polymer"
        ));
    }
    warnings
}

impl Material {
    /// Warnings when the polymer and the configured temperatures do not match.
    pub fn temperature_warnings(&self) -> Vec<String> {
        polymer_temperature_warnings(self.polymer, self.nozzle_temp_c, self.bed_temp_c)
    }

    /// Thermal properties the melt model uses for this filament at its print temperature.
    pub fn polymer_thermal_props(&self) -> crate::physics::hotend_model::PolymerThermalProps {
        crate::physics::hotend_model::PolymerThermalProps::for_polymer(
            self.polymer,
            self.nozzle_temp_c,
        )
    }

    pub fn validate(&self) -> Result<()> {
        require(!self.name.is_empty(), "name must not be empty")?;
        in_range(self.nozzle_temp_c, 150.0, 300.0, "nozzle_temp_c")?;
        in_range(
            self.first_layer_nozzle_temp_c,
            150.0,
            300.0,
            "first_layer_nozzle_temp_c",
        )?;
        in_range(self.bed_temp_c, 0.0, 130.0, "bed_temp_c")?;
        in_range(
            self.first_layer_bed_temp_c,
            0.0,
            130.0,
            "first_layer_bed_temp_c",
        )?;
        in_range(
            self.max_volumetric_flow_mm3_s,
            0.1,
            60.0,
            "max_volumetric_flow_mm3_s",
        )?;
        in_range(self.fan_min_pct, 0.0, 100.0, "fan_min_pct")?;
        in_range(self.fan_max_pct, 0.0, 100.0, "fan_max_pct")?;
        require(
            self.fan_min_pct <= self.fan_max_pct,
            "fan_min_pct must not exceed fan_max_pct",
        )?;
        in_range(self.bridge_fan_pct, 0.0, 100.0, "bridge_fan_pct")?;
        in_range(self.retract_multiplier, 0.0, 3.0, "retract_multiplier")?;
        if let Some(value) = self.retract_override_mm {
            in_range(value, 0.0, 5.0, "retract_override_mm")?;
        }
        in_range(self.wipe_mm, 0.0, 20.0, "wipe_mm")?;
        if let Some(value) = self.linear_advance_k {
            in_range(value, 0.0, 2.0, "linear_advance_k")?;
        }
        require(
            !self.preferred_infill.is_empty(),
            "preferred_infill must not be empty",
        )?;
        InfillPattern::parse(&self.preferred_infill)
            .map_err(|_| Error::config("preferred_infill must be a known infill pattern"))?;
        in_range(self.support_z_gap_mm, 0.0, 1.0, "support_z_gap_mm")?;
        require(
            (1..=20).contains(&self.support_interface_layers),
            "support_interface_layers must be within 1..=20",
        )?;
        in_range(
            self.support_interface_spacing_mm,
            0.1,
            5.0,
            "support_interface_spacing_mm",
        )?;
        in_range(self.auto_brim_mm, 0.0, 20.0, "auto_brim_mm")?;
        in_range(self.aux_fan_pct, 0.0, 100.0, "aux_fan_pct")?;
        in_range(self.exhaust_fan_pct, 0.0, 100.0, "exhaust_fan_pct")?;
        in_range(self.end_exhaust_fan_pct, 0.0, 100.0, "end_exhaust_fan_pct")?;
        in_range(self.chamber_temp_c, 0.0, 90.0, "chamber_temp_c")?;
        in_range(self.heat_soak_min, 0.0, 60.0, "heat_soak_min")?;
        in_range(self.shrinkage_xy_pct, 0.0, 5.0, "shrinkage_xy_pct")?;
        in_range(
            self.first_layer_z_offset_mm,
            -0.2,
            0.2,
            "first_layer_z_offset_mm",
        )?;
        in_range(self.flow_ratio, 0.5, 1.5, "flow_ratio")?;
        in_range(
            self.first_layer_flow_ratio,
            0.5,
            1.5,
            "first_layer_flow_ratio",
        )?;
        in_range(self.density_g_cm3, 0.5, 3.0, "density_g_cm3")?;
        require(
            self.cost_per_kg.is_finite() && self.cost_per_kg >= 0.0,
            "cost_per_kg must be a finite number >= 0",
        )?;
        require(
            self.currency.chars().count() <= 8,
            "currency must be at most 8 characters",
        )?;
        require(
            !self.currency.chars().any(char::is_control),
            "currency must not contain control characters",
        )?;
        for (machine, over) in &self.overrides {
            require(!machine.is_empty(), "override keys must name a machine id")?;
            if let Some(value) = over.nozzle_temp_c {
                in_range(value, 150.0, 300.0, "override nozzle_temp_c")?;
            }
            if let Some(value) = over.first_layer_nozzle_temp_c {
                in_range(value, 150.0, 300.0, "override first_layer_nozzle_temp_c")?;
            }
            if let Some(value) = over.bed_temp_c {
                in_range(value, 0.0, 130.0, "override bed_temp_c")?;
            }
            if let Some(value) = over.first_layer_bed_temp_c {
                in_range(value, 0.0, 130.0, "override first_layer_bed_temp_c")?;
            }
            if let Some(value) = over.max_volumetric_flow_mm3_s {
                in_range(value, 0.1, 60.0, "override max_volumetric_flow_mm3_s")?;
            }
            if let Some(value) = over.fan_min_pct {
                in_range(value, 0.0, 100.0, "override fan_min_pct")?;
            }
            if let Some(value) = over.fan_max_pct {
                in_range(value, 0.0, 100.0, "override fan_max_pct")?;
            }
            if let Some(value) = over.bridge_fan_pct {
                in_range(value, 0.0, 100.0, "override bridge_fan_pct")?;
            }
            if let Some(value) = over.retract_multiplier {
                in_range(value, 0.0, 3.0, "override retract_multiplier")?;
            }
            if let Some(value) = over.retract_override_mm {
                in_range(value, 0.0, 5.0, "override retract_override_mm")?;
            }
            if let Some(value) = over.wipe_mm {
                in_range(value, 0.0, 20.0, "override wipe_mm")?;
            }
            if let Some(value) = over.linear_advance_k {
                in_range(value, 0.0, 2.0, "override linear_advance_k")?;
            }
            if let Some(value) = over.support_z_gap_mm {
                in_range(value, 0.0, 1.0, "override support_z_gap_mm")?;
            }
            if let Some(value) = over.support_interface_layers {
                require(
                    (1..=20).contains(&value),
                    "override support_interface_layers must be within 1..=20",
                )?;
            }
            if let Some(value) = over.support_interface_spacing_mm {
                in_range(value, 0.1, 5.0, "override support_interface_spacing_mm")?;
            }
            if let Some(value) = over.auto_brim_mm {
                in_range(value, 0.0, 20.0, "override auto_brim_mm")?;
            }
            if let Some(value) = over.first_layer_z_offset_mm {
                in_range(value, -0.2, 0.2, "override first_layer_z_offset_mm")?;
            }
            if let Some(value) = over.flow_ratio {
                in_range(value, 0.5, 1.5, "override flow_ratio")?;
            }
            if let Some(value) = over.first_layer_flow_ratio {
                in_range(value, 0.5, 1.5, "override first_layer_flow_ratio")?;
            }
            if let Some(value) = over.aux_fan_pct {
                in_range(value, 0.0, 100.0, "override aux_fan_pct")?;
            }
            if let Some(value) = over.exhaust_fan_pct {
                in_range(value, 0.0, 100.0, "override exhaust_fan_pct")?;
            }
            if let Some(value) = over.end_exhaust_fan_pct {
                in_range(value, 0.0, 100.0, "override end_exhaust_fan_pct")?;
            }
            if let Some(value) = over.chamber_temp_c {
                in_range(value, 0.0, 90.0, "override chamber_temp_c")?;
            }
            if let Some(value) = over.heat_soak_min {
                in_range(value, 0.0, 60.0, "override heat_soak_min")?;
            }
            if let Some(value) = over.shrinkage_xy_pct {
                in_range(value, 0.0, 5.0, "override shrinkage_xy_pct")?;
            }
        }
        Ok(())
    }

    /// Merge the per-machine overrides into a fully resolved material.
    pub fn resolved(&self, machine_id: &str) -> Material {
        let mut material = self.clone();
        if let Some(over) = self.overrides.get(machine_id) {
            if let Some(v) = over.nozzle_temp_c {
                material.nozzle_temp_c = v;
            }
            if let Some(v) = over.first_layer_nozzle_temp_c {
                material.first_layer_nozzle_temp_c = v;
            }
            if let Some(v) = over.bed_temp_c {
                material.bed_temp_c = v;
            }
            if let Some(v) = over.first_layer_bed_temp_c {
                material.first_layer_bed_temp_c = v;
            }
            if let Some(v) = over.max_volumetric_flow_mm3_s {
                material.max_volumetric_flow_mm3_s = v;
            }
            if let Some(v) = over.fan_min_pct {
                material.fan_min_pct = v;
            }
            if let Some(v) = over.fan_max_pct {
                material.fan_max_pct = v;
            }
            if let Some(v) = over.bridge_fan_pct {
                material.bridge_fan_pct = v;
            }
            if let Some(v) = over.disable_fan_first_layers {
                material.disable_fan_first_layers = v;
            }
            if let Some(v) = over.full_fan_speed_layer {
                material.full_fan_speed_layer = v;
            }
            if let Some(v) = over.retract_multiplier {
                material.retract_multiplier = v;
            }
            if let Some(v) = over.retract_override_mm {
                material.retract_override_mm = Some(v);
            }
            if let Some(v) = over.wipe_mm {
                material.wipe_mm = v;
            }
            if let Some(v) = over.linear_advance_k {
                material.linear_advance_k = Some(v);
            }
            if let Some(v) = over.avoid_crossing_perimeters {
                material.avoid_crossing_perimeters = v;
            }
            if let Some(v) = &over.preferred_infill {
                material.preferred_infill = v.clone();
            }
            if let Some(v) = over.support_z_gap_mm {
                material.support_z_gap_mm = v;
            }
            if let Some(v) = over.support_interface_layers {
                material.support_interface_layers = v;
            }
            if let Some(v) = over.support_interface_spacing_mm {
                material.support_interface_spacing_mm = v;
            }
            if let Some(v) = over.auto_brim_mm {
                material.auto_brim_mm = v;
            }
            if let Some(v) = over.first_layer_z_offset_mm {
                material.first_layer_z_offset_mm = v;
            }
            if let Some(v) = over.flow_ratio {
                material.flow_ratio = v;
            }
            if let Some(v) = over.first_layer_flow_ratio {
                material.first_layer_flow_ratio = v;
            }
            if let Some(v) = over.aux_fan_pct {
                material.aux_fan_pct = v;
            }
            if let Some(v) = over.exhaust_fan_pct {
                material.exhaust_fan_pct = v;
            }
            if let Some(v) = over.end_exhaust_fan_pct {
                material.end_exhaust_fan_pct = v;
            }
            if let Some(v) = over.chamber_temp_c {
                material.chamber_temp_c = v;
            }
            if let Some(v) = over.heat_soak_min {
                material.heat_soak_min = v;
            }
            if let Some(v) = over.shrinkage_xy_pct {
                material.shrinkage_xy_pct = v;
            }
        }
        material.overrides.clear();
        material
    }

    /// Retraction distance for a machine, honouring an absolute override.
    pub fn retract_mm(&self, base_retract_mm: f64) -> f64 {
        match self.retract_override_mm {
            Some(value) => value,
            None => base_retract_mm * self.retract_multiplier,
        }
    }
}

/// Volumetric flow ceiling after clamping the material against the machine.
#[derive(Debug, Clone, Copy)]
pub struct FlowLimit {
    pub machine: f64,
    pub material: f64,
    pub effective: f64,
}

impl FlowLimit {
    pub fn resolve(machine: f64, material: f64) -> Self {
        FlowLimit {
            machine,
            material,
            effective: machine.min(material),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_broken_profile_is_reported_with_its_file_name() {
        let dir =
            std::env::temp_dir().join(format!("slicebear-machine-ids-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let source = std::fs::read_to_string(crate::paths::config_file("bearpole.toml")).unwrap();
        std::fs::write(dir.join("bearpole.toml"), source).unwrap();
        // A profile with a syntax error, and a notes file that is not a profile.
        std::fs::write(
            dir.join("broken.toml"),
            "[machine]\nid = \"broken\"\nnozzle =\n",
        )
        .unwrap();
        std::fs::write(
            dir.join("notes.toml"),
            "text = \"remember to level the bed\"\n",
        )
        .unwrap();

        let ids = machine_ids(&dir).unwrap();
        assert_eq!(ids, vec!["bearpole".to_string()]);
        let (reported, skipped) = machine_ids_reporting(&dir).unwrap();
        assert_eq!(reported, ids, "both calls agree on what loads");
        assert_eq!(skipped.len(), 1, "{skipped:?}");
        assert!(
            skipped[0].reason.contains("broken.toml"),
            "the reason names the file: {}",
            skipped[0].reason
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn polymer_temperature_guards_warn_on_mismatch() {
        let library = load_materials(&crate::paths::config_file("materials.toml")).unwrap();
        for material in library.materials.values() {
            assert!(
                material.temperature_warnings().is_empty(),
                "{}: {:?}",
                material.name,
                material.temperature_warnings()
            );
        }
        let mut asa = library.get("asa").unwrap().clone();
        asa.nozzle_temp_c = 210.0;
        asa.bed_temp_c = 60.0;
        let warnings = asa.temperature_warnings();
        assert_eq!(warnings.len(), 2, "{warnings:?}");
        assert!(
            warnings.iter().any(|warning| {
                warning.contains("ABS/ASA")
                    && warning.contains("nozzle_temp_c")
                    && warning.contains("210")
            }),
            "{warnings:?}"
        );
        assert!(
            warnings.iter().any(|warning| {
                warning.contains("ABS/ASA")
                    && warning.contains("bed_temp_c")
                    && warning.contains("60")
            }),
            "{warnings:?}"
        );
        assert!(library
            .get("petg")
            .unwrap()
            .temperature_warnings()
            .is_empty());
    }

    #[test]
    fn flow_limit_uses_the_tighter_cap() {
        let flow = FlowLimit::resolve(15.0, 18.0);
        assert_eq!(flow.effective, 15.0);
        let flow = FlowLimit::resolve(22.0, 15.0);
        assert_eq!(flow.effective, 15.0);
    }

    #[test]
    fn template_keys_are_extracted() {
        let keys = template_keys("START_PRINT BED={bed_temp} EXTRUDER={nozzle_temp}");
        assert_eq!(keys, vec!["bed_temp", "nozzle_temp"]);
    }

    #[test]
    fn a_material_error_carries_one_prefix() {
        let dir =
            std::env::temp_dir().join(format!("slicebear-material-prefix-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("materials.toml");
        let source =
            std::fs::read_to_string(crate::paths::examples_dir().join("materials.toml")).unwrap();
        let text = source.replacen("nozzle_temp_c = ", "nozzle_temp_c = 999  # ", 1);
        std::fs::write(&path, text).unwrap();
        let error = load_materials(&path).unwrap_err().to_string();
        assert_eq!(error.matches("invalid configuration").count(), 1, "{error}");
        assert!(error.contains("nozzle_temp_c"), "{error}");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_malformed_placeholder_is_rejected() {
        let mut profile = load_machine(&crate::paths::config_file("bearpole.toml")).unwrap();
        profile.gcode.start = "M140 S{bed temp}".to_string();
        let error = profile.validate().unwrap_err().to_string();
        assert!(error.contains("bed temp"), "{error}");
    }

    #[test]
    fn all_stage_five_wall_orders_validate_and_unknown_order_fails() {
        for ordering in ["inner_outer", "outer_inner", "inner_outer_inner"] {
            let mut profile = load_machine(&crate::paths::config_file("bearpole.toml")).unwrap();
            profile.print.wall_ordering = ordering.to_string();
            profile.validate().unwrap();
        }
        let mut profile = load_machine(&crate::paths::config_file("bearpole.toml")).unwrap();
        profile.print.wall_ordering = "random".to_string();
        assert!(profile
            .validate()
            .unwrap_err()
            .to_string()
            .contains("wall_ordering"));
        let mut profile = load_machine(&crate::paths::config_file("bearpole.toml")).unwrap();
        for position in ["nearest", "aligned", "rear"] {
            profile.seam.position = position.to_string();
            profile.validate().unwrap();
        }
        profile.seam.position = "left".to_string();
        assert!(profile
            .validate()
            .unwrap_err()
            .to_string()
            .contains("seam.position"));
    }

    #[test]
    fn stage_six_motion_profiles_validate() {
        let bearpole = load_machine(&crate::paths::config_file("bearpole.toml")).unwrap();
        assert!(bearpole.motion.arc_fitting.enabled);
        assert_eq!(bearpole.motion.hop_type(), "spiral");
        assert!((bearpole.motion.hop_height_mm() - 0.3).abs() < 1e-9);

        let three_dls = load_machine(&crate::paths::config_file("3dls.toml")).unwrap();
        assert!(!three_dls.motion.arc_fitting.enabled);
        assert_eq!(three_dls.motion.hop_type(), "sloped");
        assert!((three_dls.motion.quantize_z(0.31) - 0.32).abs() < 1e-9);
        assert!((three_dls.motion.quantize_z_floor(0.31) - 0.28).abs() < 1e-9);

        let mut bad = bearpole.clone();
        bad.motion.zhop.as_mut().unwrap().hop_type = "teleport".to_string();
        assert!(bad
            .validate()
            .unwrap_err()
            .to_string()
            .contains("motion.zhop.type"));

        let mut bad = three_dls.clone();
        bad.motion.zhop.as_mut().unwrap().leadscrew_step_mm = 0.0;
        assert!(bad
            .validate()
            .unwrap_err()
            .to_string()
            .contains("leadscrew_step_mm"));
    }

    #[test]
    fn dashed_material_ids_survive_normalization() {
        assert_eq!(normalize_material_id("PA-CF"), "pa-cf");
        assert_eq!(normalize_material_id("petg-hf"), "petg-hf");
        for alias in ["pla+", "PLA+", "plaplus", "pla_plus", "PLA-PLUS"] {
            assert_eq!(normalize_material_id(alias), "pla_plus");
        }
    }

    #[test]
    fn a_dashed_material_id_is_reachable() {
        let text = r#"
[materials.pa-cf]
name = "PA-CF"
nozzle_temp_c = 260
first_layer_nozzle_temp_c = 265
bed_temp_c = 90
first_layer_bed_temp_c = 90
max_volumetric_flow_mm3_s = 10.0
fan_min_pct = 20
fan_max_pct = 60
bridge_fan_pct = 50
disable_fan_first_layers = 4
full_fan_speed_layer = 8
retract_multiplier = 1.0
avoid_crossing_perimeters = true
preferred_infill = "grid"
support_z_gap_mm = 0.25
auto_brim_mm = 5.0
first_layer_z_offset_mm = 0.0
"#;
        let library: MaterialLibrary = toml::from_str(text).unwrap();
        library.validate().unwrap();
        assert_eq!(library.get("PA-CF").unwrap().name, "PA-CF");
    }

    #[test]
    fn machine_ids_lists_profiles_and_skips_the_material_library() {
        let ids = machine_ids(&crate::paths::config_dir()).unwrap();
        assert!(ids.contains(&"bearpole".to_string()));
        assert!(ids.contains(&"3dls".to_string()));
        assert!(!ids.contains(&"materials".to_string()));
        assert!(ids.windows(2).all(|pair| pair[0] <= pair[1]));
    }

    #[test]
    fn machine_ids_ignores_toml_files_that_are_not_profiles() {
        let dir = std::env::temp_dir().join(format!("slicebear-config-ids-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("settings.toml"), "[ui]\ntheme = \"dark\"\n").unwrap();
        std::fs::write(
            dir.join("notes.toml"),
            "# [machine] in a comment is not a table\n",
        )
        .unwrap();
        std::fs::copy(
            crate::paths::config_file("3dls.toml"),
            dir.join("3dls.toml"),
        )
        .unwrap();
        let spaced = std::fs::read_to_string(crate::paths::config_file("3dls.toml"))
            .unwrap()
            .replacen("[machine]", "[ machine ]", 1);
        std::fs::write(dir.join("spaced.toml"), spaced).unwrap();
        std::fs::copy(
            crate::paths::config_file("materials.toml"),
            dir.join("materials.toml"),
        )
        .unwrap();
        assert_eq!(
            machine_ids(&dir).unwrap(),
            vec!["3dls".to_string(), "spaced".to_string()]
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_machine_id_must_match_its_file_stem() {
        let dir = std::env::temp_dir().join(format!("slicebear-config-id-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("renamed.toml");
        std::fs::copy(crate::paths::config_file("bearpole.toml"), &path).unwrap();
        let error = load_machine(&path).unwrap_err().to_string();
        assert!(error.contains("[machine].id"), "{error}");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn material_aliases_resolve() {
        let library = load_materials(&crate::paths::config_file("materials.toml")).unwrap();
        assert_eq!(library.get("PLA+").unwrap().name, "PLA+");
        assert_eq!(library.get("pla_plus").unwrap().name, "PLA+");
        assert!(library.get("unobtainium").is_err());
    }

    #[test]
    fn material_print_profiles_follow_the_material_alias() {
        let mut profile = load_machine(&crate::paths::config_file("bearpole.toml")).unwrap();
        profile.print.materials.insert(
            "pla_plus".to_string(),
            MaterialPrint {
                infill_density_pct: Some(5.0),
                ..MaterialPrint::default()
            },
        );
        // Every spelling of the alias reaches the same block.
        for id in ["pla+", "PLA+", "pla_plus", "PLA_PLUS", "plaplus"] {
            assert_eq!(
                profile.for_material(id).print.infill_density_pct,
                Some(5.0),
                "{id} must resolve the pla_plus print profile"
            );
        }
        // ... and a material without a block keeps the machine default.
        assert_eq!(
            profile.for_material("petg").print.infill_density_pct,
            Some(15.0)
        );
    }

    #[test]
    fn a_material_print_profile_is_validated() {
        for (over, needle) in [
            (
                MaterialPrint {
                    infill_pattern: Some("honeycomb".to_string()),
                    ..MaterialPrint::default()
                },
                "infill_pattern",
            ),
            (
                MaterialPrint {
                    infill_density_pct: Some(140.0),
                    ..MaterialPrint::default()
                },
                "infill_density_pct",
            ),
            (
                MaterialPrint {
                    perimeter_mm_s: Some(-5.0),
                    ..MaterialPrint::default()
                },
                "perimeter_mm_s",
            ),
        ] {
            let mut profile = load_machine(&crate::paths::config_file("3dls.toml")).unwrap();
            profile.print.materials.insert("petg".to_string(), over);
            let error = profile.validate().unwrap_err().to_string();
            assert!(error.contains(needle), "expected {needle} in: {error}");
        }
    }

    #[test]
    fn each_machine_keeps_its_own_preset_profiles() {
        let bearpole = load_machine(&crate::paths::config_file("bearpole.toml")).unwrap();
        let three_dls = load_machine(&crate::paths::config_file("3dls.toml")).unwrap();

        // [print:FLSun Super Racer FAST] is this machine's draft.
        let draft = bearpole.for_preset("draft");
        assert_eq!(draft.print.perimeters, Some(3));
        assert_eq!(draft.print.layer_height_mm, Some(0.2));
        assert!((draft.machine.first_layer_height_mm - 0.25).abs() < 1e-9);
        assert!((draft.print.infill_density_pct.unwrap() - 2.5).abs() < 1e-9);
        assert!((draft.speeds.perimeter_mm_s - 200.0).abs() < 1e-9);
        assert!((draft.speeds.infill_mm_s - 250.0).abs() < 1e-9);
        assert!((draft.machine.first_layer_extrusion_width_mm - 0.50).abs() < 1e-9);

        // [print:FLSun Super Racer STRONK] is its strong.
        let strong = bearpole.for_preset("strong");
        assert_eq!(strong.print.perimeters, Some(7));
        assert_eq!(strong.print.top_solid_layers, 15);
        assert_eq!(strong.print.bottom_solid_layers, 15);
        assert!((strong.print.infill_density_pct.unwrap() - 25.0).abs() < 1e-9);
        assert!((strong.speeds.perimeter_mm_s - 65.0).abs() < 1e-9);
        assert!((strong.speeds.external_perimeter_mm_s - 32.5).abs() < 1e-9);

        // [print:3DLS Strong]: its own numbers, not Bearpole's.
        let strong_3dls = three_dls.for_preset("strong");
        assert_eq!(strong_3dls.print.perimeters, Some(5));
        assert_eq!(strong_3dls.print.top_solid_layers, 10);
        assert!((strong_3dls.print.infill_density_pct.unwrap() - 20.0).abs() < 1e-9);
        assert!((strong_3dls.speeds.perimeter_mm_s - 60.0).abs() < 1e-9);
        assert!((strong_3dls.motion.travel_speed_mm_s - 100.0).abs() < 1e-9);
        assert!(strong_3dls.extruder.retract_on_crossing_only);
        assert!(!three_dls.extruder.retract_on_crossing_only);

        // A preset this machine does not tune keeps its base profile.
        let fine = three_dls.for_preset("fine");
        assert_eq!(fine.print.perimeters, None);
        assert_eq!(
            fine.print.top_solid_layers,
            three_dls.print.top_solid_layers
        );
        assert!((fine.speeds.perimeter_mm_s - three_dls.speeds.perimeter_mm_s).abs() < 1e-9);
    }

    #[test]
    fn a_material_block_overrides_the_preset_profile() {
        let three_dls = load_machine(&crate::paths::config_file("3dls.toml")).unwrap();

        let strong_pla = resolve_for_print(&three_dls, "strong", "pla").unwrap();
        assert_eq!(strong_pla.print.perimeters, Some(5)); // from the preset block
        assert_eq!(strong_pla.print.top_solid_layers, 10);
        assert!((strong_pla.print.infill_density_pct.unwrap() - 20.0).abs() < 1e-9);

        // The PETG block wins on walls, skin, fill and speeds: [print:3DLS PETG] keeps three.
        let strong_petg = resolve_for_print(&three_dls, "strong", "petg").unwrap();
        assert_eq!(strong_petg.print.perimeters, Some(3));
        assert_eq!(strong_petg.print.top_solid_layers, 6);
        assert!((strong_petg.print.infill_density_pct.unwrap() - 15.0).abs() < 1e-9);
        assert!((strong_petg.speeds.perimeter_mm_s - 50.0).abs() < 1e-9);

        // `functional` has no preset block on this machine, but the PETG block still owns
        // its three walls and 6/6 skin.
        let functional_petg = resolve_for_print(&three_dls, "functional", "petg").unwrap();
        assert_eq!(functional_petg.print.perimeters, Some(3));
        assert_eq!(functional_petg.print.top_solid_layers, 6);
    }

    #[test]
    fn a_material_block_can_pin_the_layer_height() {
        let mut three_dls = load_machine(&crate::paths::config_file("3dls.toml")).unwrap();
        three_dls.print.presets.insert(
            "draft".to_string(),
            MaterialPrint {
                layer_height_mm: Some(0.28),
                ..MaterialPrint::default()
            },
        );
        three_dls
            .print
            .materials
            .get_mut("petg")
            .unwrap()
            .layer_height_mm = Some(0.2);

        // base -> preset -> material: the filament profile pins the layer height.
        let draft_petg = resolve_for_print(&three_dls, "draft", "petg").unwrap();
        assert_eq!(draft_petg.print.layer_height_mm, Some(0.2));
        let draft_pla = resolve_for_print(&three_dls, "draft", "pla").unwrap();
        assert_eq!(draft_pla.print.layer_height_mm, Some(0.28));
    }

    #[test]
    fn a_preset_block_is_validated() {
        for (id, over, needle) in [
            ("stronk", MaterialPrint::default(), "not a preset"),
            (
                "strong",
                MaterialPrint {
                    perimeters: Some(0),
                    ..MaterialPrint::default()
                },
                "perimeters",
            ),
            (
                "strong",
                MaterialPrint {
                    layer_height_mm: Some(0.5),
                    ..MaterialPrint::default()
                },
                "layer_height_mm",
            ),
            (
                "strong",
                MaterialPrint {
                    infill_density_pct: Some(140.0),
                    ..MaterialPrint::default()
                },
                "infill_density_pct",
            ),
        ] {
            let mut profile = load_machine(&crate::paths::config_file("bearpole.toml")).unwrap();
            profile.print.presets.insert(id.to_string(), over);
            let error = profile.validate().unwrap_err().to_string();
            assert!(error.contains(needle), "expected {needle} in: {error}");
        }
    }

    #[test]
    fn the_machine_default_fill_is_validated() {
        let mut profile = load_machine(&crate::paths::config_file("bearpole.toml")).unwrap();
        profile.print.infill_density_pct = Some(120.0);
        let error = profile.validate().unwrap_err().to_string();
        assert!(error.contains("print.infill_density_pct"), "{error}");

        let mut profile = load_machine(&crate::paths::config_file("bearpole.toml")).unwrap();
        profile.print.infill_pattern = Some("honeycomb".to_string());
        let error = profile.validate().unwrap_err().to_string();
        assert!(error.contains("infill pattern"), "{error}");
    }

    #[test]
    fn compensation_settings_are_validated() {
        let mut profile = load_machine(&crate::paths::config_file("bearpole.toml")).unwrap();
        assert_eq!(profile.print.xy_hole_compensation_mm, 0.0);
        assert_eq!(profile.print.xy_contour_compensation_mm, 0.0);
        assert_eq!(profile.print.elephant_foot_compensation_mm, 0.0);

        profile.print.xy_hole_compensation_mm = 1.5;
        let error = profile.validate().unwrap_err().to_string();
        assert!(error.contains("print.xy_hole_compensation_mm"), "{error}");

        let mut profile = load_machine(&crate::paths::config_file("bearpole.toml")).unwrap();
        profile.print.xy_contour_compensation_mm = -1.5;
        let error = profile.validate().unwrap_err().to_string();
        assert!(
            error.contains("print.xy_contour_compensation_mm"),
            "{error}"
        );

        let mut profile = load_machine(&crate::paths::config_file("bearpole.toml")).unwrap();
        profile.print.elephant_foot_compensation_mm = 1.5;
        let error = profile.validate().unwrap_err().to_string();
        assert!(
            error.contains("print.elephant_foot_compensation_mm"),
            "{error}"
        );
    }

    #[test]
    fn a_material_block_that_breaks_a_rule_names_itself() {
        let mut profile = load_machine(&crate::paths::config_file("bearpole.toml")).unwrap();
        profile.print.materials.insert(
            "tpu".to_string(),
            MaterialPrint {
                first_layer_height_mm: Some(1.5),
                travel_speed_mm_s: Some(500.0),
                ..MaterialPrint::default()
            },
        );
        let error = resolve_for_print(&profile, "functional", "tpu")
            .unwrap_err()
            .to_string();
        assert!(error.contains("print.materials.tpu"), "{error}");
        assert!(error.contains("first_layer_height_mm"), "{error}");
    }

    #[test]
    fn a_non_canonical_material_block_is_rejected() {
        let mut profile = load_machine(&crate::paths::config_file("3dls.toml")).unwrap();
        profile.print.materials.insert(
            "PETG".to_string(),
            MaterialPrint {
                infill_density_pct: Some(15.0),
                ..MaterialPrint::default()
            },
        );
        let error = profile.validate().unwrap_err().to_string();
        assert!(error.contains("print.materials.PETG"), "{error}");
    }

    #[test]
    fn toml_upsert_preserves_comments_and_creates_sections() {
        let text = "[materials.pla]\nname = \"PLA\" # keep\n\n[materials.pla.overrides.bearpole]\nnozzle_temp_c = 210  # tuned\n";
        let out = upsert_toml_key(
            text,
            "materials.pla.overrides.bearpole",
            "nozzle_temp_c",
            "205",
        );
        assert!(out.contains("nozzle_temp_c = 205  # tuned"), "{out}");
        assert!(out.contains("# keep"), "{out}");
        let added = upsert_toml_key(&out, "extruder.pressure_advance", "outer_wall", "0.0400");
        assert!(
            added.contains("[extruder.pressure_advance]\nouter_wall = 0.0400"),
            "{added}"
        );
    }

    #[test]
    fn a_currency_with_a_line_break_is_rejected() {
        let mut library = load_materials(&crate::paths::config_file("materials.toml")).unwrap();
        library.materials.get_mut("pla").unwrap().currency = "EUR\nG28".to_string();
        let error = library.validate().unwrap_err().to_string();
        assert!(error.contains("currency"), "{error}");
    }

    #[test]
    fn a_material_block_must_name_a_real_material() {
        let library = load_materials(&crate::paths::config_file("materials.toml")).unwrap();
        let mut profile = load_machine(&crate::paths::config_file("3dls.toml")).unwrap();
        validate_material_profiles(&profile, &library).unwrap();
        profile
            .print
            .materials
            .insert("unobtainium".to_string(), MaterialPrint::default());
        let error = validate_material_profiles(&profile, &library)
            .unwrap_err()
            .to_string();
        assert!(error.contains("unobtainium"), "{error}");
    }

    #[test]
    fn a_local_export_config_loads_the_way_it_always_did() {
        // The shape an existing config may already have: a no-network transport that copies
        // the G-code to a mounted folder (docs/SPEC.md, "local storage export"). It needs
        // no host and no port.
        let network: Network =
            toml::from_str("protocol = \"local_export\"\noutput_dir = \"/media/usb/slicebear\"\n")
                .unwrap();
        network.validate().unwrap();
        assert!(network.host.is_none());
        assert_eq!(network.output_dir.as_deref(), Some("/media/usb/slicebear"));

        // A blank destination still loads; dispatch rejects it before writing, so a profile
        // that is never dispatched does not fail at load time.
        let blank: Network =
            toml::from_str("protocol = \"local_export\"\noutput_dir = \"\"\n").unwrap();
        blank.validate().unwrap();

        // Missing is different: the transport would have nowhere to write.
        let missing: Network = toml::from_str("protocol = \"local_export\"\n").unwrap();
        let error = missing.validate().unwrap_err().to_string();
        assert!(error.contains("network.output_dir"), "{error}");
    }

    #[test]
    fn an_unknown_network_protocol_lists_the_supported_ones() {
        let mut profile = load_machine(&crate::paths::config_file("bearpole.toml")).unwrap();
        profile.network.as_mut().unwrap().protocol = "ftp".to_string();
        let error = profile.validate().unwrap_err().to_string();
        for protocol in NETWORK_PROTOCOLS {
            assert!(error.contains(protocol), "expected {protocol} in: {error}");
        }
    }

    #[test]
    fn octoprint_without_a_host_is_rejected() {
        let mut profile = load_machine(&crate::paths::config_file("3dls.toml")).unwrap();
        profile.network.as_mut().unwrap().host = None;
        let error = profile.validate().unwrap_err().to_string();
        assert!(
            error.contains("octoprint"),
            "expected an octoprint error: {error}"
        );
    }

    #[test]
    fn documented_printer_toml_matches_the_config_schema() {
        let docs = include_str!("../../../docs/PRINTERS.md");
        let mut blocks = Vec::new();
        let mut lines = docs.lines();
        while let Some(line) = lines.next() {
            if line.trim() != "```toml" {
                continue;
            }
            let mut block = String::new();
            for line in lines.by_ref() {
                if line.trim() == "```" {
                    break;
                }
                block.push_str(line);
                block.push('\n');
            }
            blocks.push(block);
        }
        assert!(
            blocks.len() >= 5,
            "docs/PRINTERS.md should keep the full example and the optional sections"
        );

        // The first block is a complete profile. The rest are fragments that document
        // optional tables; append them to the full profile so deny_unknown_fields checks
        // every documented key against the real config types.
        let full: MachineProfile = toml::from_str(&blocks[0]).expect("documented profile parses");
        full.validate().expect("documented profile validates");
        let mut combined = blocks[0].clone();
        for block in &blocks[1..] {
            combined.push('\n');
            combined.push_str(block);
        }
        let profile: MachineProfile =
            toml::from_str(&combined).expect("documented optional sections parse");
        profile
            .validate()
            .expect("documented optional sections validate");
    }

    #[test]
    fn fuzzy_gradual_and_bridge_print_settings_are_validated() {
        let base = load_machine(&crate::paths::config_file("bearpole.toml")).unwrap();
        assert_eq!(base.print.fuzzy_skin_thickness_mm, 0.0);
        assert_eq!(base.print.fuzzy_skin_point_dist_mm, 0.8);
        assert_eq!(base.print.fuzzy_skin_seed, 0);
        assert_eq!(base.print.gradual_infill_steps, 0);
        assert_eq!(base.print.gradual_infill_step_height_mm, 1.0);
        assert_eq!(base.print.bridge_flow_ratio, 1.0);

        for (label, mutate) in [
            (
                "print.fuzzy_skin_thickness_mm",
                Box::new(|profile: &mut MachineProfile| {
                    profile.print.fuzzy_skin_thickness_mm = 1.6;
                }) as Box<dyn Fn(&mut MachineProfile)>,
            ),
            (
                "print.fuzzy_skin_point_dist_mm",
                Box::new(|profile: &mut MachineProfile| {
                    profile.print.fuzzy_skin_point_dist_mm = 0.05;
                }),
            ),
            (
                "print.gradual_infill_steps",
                Box::new(|profile: &mut MachineProfile| {
                    profile.print.gradual_infill_steps = 9;
                }),
            ),
            (
                "print.gradual_infill_step_height_mm",
                Box::new(|profile: &mut MachineProfile| {
                    profile.print.gradual_infill_step_height_mm = 0.1;
                }),
            ),
            (
                "print.bridge_flow_ratio",
                Box::new(|profile: &mut MachineProfile| {
                    profile.print.bridge_flow_ratio = 1.6;
                }),
            ),
        ] {
            let mut profile = base.clone();
            mutate(&mut profile);
            let error = profile.validate().unwrap_err().to_string();
            assert!(error.contains(label), "expected {label} in: {error}");
        }

        let mut profile = base;
        profile.print.fuzzy_skin_thickness_mm = 0.3;
        profile.print.fuzzy_skin_point_dist_mm = 0.5;
        profile.print.fuzzy_skin_seed = 42;
        profile.print.gradual_infill_steps = 4;
        profile.print.gradual_infill_step_height_mm = 0.8;
        profile.print.bridge_flow_ratio = 0.9;
        profile.validate().unwrap();
    }

    #[test]
    fn retract_override_wins() {
        let library = load_materials(&crate::paths::config_file("materials.toml")).unwrap();
        let tpu = library.get("tpu").unwrap().resolved("bearpole");
        assert!((tpu.retract_mm(1.2) - 0.2).abs() < 1e-9);
        let pla = library.get("pla").unwrap().resolved("bearpole");
        assert!((pla.retract_mm(1.2) - 1.2).abs() < 1e-9);
    }
}
