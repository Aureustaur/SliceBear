//! Typed TOML configuration and strict validation.
//!
//! Every value that can be derived from the hardware (the delta cone, for example)
//! is cross-checked in [`crate::machine::Machine::new`] rather than trusted blindly.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::Deserialize;

use crate::error::{Error, Result};

/// Placeholders that may appear inside a `[gcode]` template.
pub const TEMPLATE_KEYS: &[&str] = &["bed_temp", "nozzle_temp", "machine", "material"];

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
    pub network: Option<Network>,
    pub gcode: GcodeConfig,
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
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Speeds {
    pub perimeter_mm_s: f64,
    pub external_perimeter_mm_s: f64,
    pub infill_mm_s: f64,
    pub solid_infill_mm_s: f64,
    pub first_layer_mm_s: f64,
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
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Cooling {
    #[serde(rename = "type")]
    pub cooling_type: String,
    pub min_spin_floor_pct: f64,
    pub max_power_cap_pct: f64,
    pub overhang_boost_pct: f64,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PrintConfig {
    pub top_solid_layers: u32,
    pub bottom_solid_layers: u32,
    pub infill_overlap_pct: f64,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Network {
    pub protocol: String,
    #[serde(default)]
    pub host: Option<String>,
    #[serde(default)]
    pub port: Option<u16>,
    #[serde(default)]
    pub output_dir: Option<String>,
    #[serde(default)]
    pub wake_on_upload: bool,
    #[serde(default)]
    pub auto_start_print: bool,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GcodeConfig {
    pub start: String,
    pub end: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MaterialLibrary {
    pub materials: BTreeMap<String, Material>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Material {
    pub name: String,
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
    pub avoid_crossing_perimeters: bool,
    pub preferred_infill: String,
    pub support_z_gap_mm: f64,
    pub auto_brim_mm: f64,
    pub first_layer_z_offset_mm: f64,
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
    pub avoid_crossing_perimeters: Option<bool>,
    #[serde(default)]
    pub preferred_infill: Option<String>,
    #[serde(default)]
    pub support_z_gap_mm: Option<f64>,
    #[serde(default)]
    pub auto_brim_mm: Option<f64>,
    #[serde(default)]
    pub first_layer_z_offset_mm: Option<f64>,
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

fn load_toml<T: for<'de> Deserialize<'de>>(path: &Path) -> Result<T> {
    let text = std::fs::read_to_string(path).map_err(|e| Error::io(path.display(), e))?;
    toml::from_str(&text).map_err(|e| Error::parse(path.display(), e))
}

pub fn load_machine(path: &Path) -> Result<MachineProfile> {
    let profile: MachineProfile = load_toml(path)?;
    profile.validate().map_err(|e| Error::config(format!("{}: {e}", path.display())))?;
    Ok(profile)
}

pub fn load_materials(path: &Path) -> Result<MaterialLibrary> {
    let library: MaterialLibrary = load_toml(path)?;
    library
        .validate()
        .map_err(|e| Error::config(format!("{}: {e}", path.display())))?;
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

/// Extract `{placeholder}` names from a G-code template.
pub fn template_keys(template: &str) -> Vec<String> {
    let mut keys = Vec::new();
    let mut rest = template;
    while let Some(open) = rest.find('{') {
        let after = &rest[open + 1..];
        let Some(close) = after.find('}') else { break };
        let key = &after[..close];
        if !key.is_empty() && key.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
            keys.push(key.to_string());
        }
        rest = &after[close + 1..];
    }
    keys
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
        if let Some(network) = &self.network {
            network.validate()?;
        }
        self.gcode.validate()?;
        Ok(())
    }
}

impl BoundsConfig {
    fn validate(&self) -> Result<()> {
        positive(self.max_z_mm, "bounds.max_z_mm")?;
        match self.shape {
            BoundShape::DeltaCone => {
                positive(
                    self.bed_radius_mm.ok_or_else(|| Error::config("bounds.bed_radius_mm is required for delta_cone"))?,
                    "bounds.bed_radius_mm",
                )?;
                positive(
                    self.delta_radius_mm
                        .ok_or_else(|| Error::config("bounds.delta_radius_mm is required for delta_cone"))?,
                    "bounds.delta_radius_mm",
                )?;
                positive(
                    self.arm_length_mm
                        .ok_or_else(|| Error::config("bounds.arm_length_mm is required for delta_cone"))?,
                    "bounds.arm_length_mm",
                )?;
                positive(
                    self.cone_start_z_mm
                        .ok_or_else(|| Error::config("bounds.cone_start_z_mm is required for delta_cone"))?,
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
                    self.bed_x_mm.ok_or_else(|| Error::config("bounds.bed_x_mm is required for box"))?,
                    "bounds.bed_x_mm",
                )?;
                positive(
                    self.bed_y_mm.ok_or_else(|| Error::config("bounds.bed_y_mm is required for box"))?,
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
    fn validate(&self, machine: &MachineInfo) -> Result<()> {
        positive(self.max_speed_xy_mm_s, "motion.max_speed_xy_mm_s")?;
        positive(self.max_speed_z_mm_s, "motion.max_speed_z_mm_s")?;
        positive(self.max_print_speed_mm_s, "motion.max_print_speed_mm_s")?;
        positive(self.travel_speed_mm_s, "motion.travel_speed_mm_s")?;
        positive(self.max_accel_mm_s2, "motion.max_accel_mm_s2")?;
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
        Ok(())
    }
}

impl Speeds {
    fn validate(&self, motion: &Motion) -> Result<()> {
        for (value, name) in [
            (self.perimeter_mm_s, "speeds.perimeter_mm_s"),
            (self.external_perimeter_mm_s, "speeds.external_perimeter_mm_s"),
            (self.infill_mm_s, "speeds.infill_mm_s"),
            (self.solid_infill_mm_s, "speeds.solid_infill_mm_s"),
            (self.first_layer_mm_s, "speeds.first_layer_mm_s"),
        ] {
            positive(value, name)?;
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
        require(!self.drive_type.is_empty(), "extruder.drive_type must not be empty")?;
        require(!self.model.is_empty(), "extruder.model must not be empty")?;
        positive(self.max_volumetric_flow_mm3_s, "extruder.max_volumetric_flow_mm3_s")?;
        in_range(self.max_volumetric_flow_mm3_s, 0.1, 60.0, "extruder.max_volumetric_flow_mm3_s")?;
        in_range(self.base_retract_mm, 0.0, 10.0, "extruder.base_retract_mm")?;
        positive(self.retract_speed_mm_s, "extruder.retract_speed_mm_s")?;
        in_range(self.retract_speed_mm_s, 1.0, 200.0, "extruder.retract_speed_mm_s")?;
        in_range(self.retract_min_travel_mm, 0.0, 20.0, "extruder.retract_min_travel_mm")?;
        Ok(())
    }
}

impl Cooling {
    fn validate(&self) -> Result<()> {
        require(!self.cooling_type.is_empty(), "cooling.type must not be empty")?;
        in_range(self.min_spin_floor_pct, 0.0, 100.0, "cooling.min_spin_floor_pct")?;
        in_range(self.max_power_cap_pct, 0.0, 100.0, "cooling.max_power_cap_pct")?;
        require(
            self.min_spin_floor_pct < self.max_power_cap_pct,
            "cooling.min_spin_floor_pct must be below cooling.max_power_cap_pct",
        )?;
        in_range(self.overhang_boost_pct, 0.0, 100.0, "cooling.overhang_boost_pct")?;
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
        in_range(self.infill_overlap_pct, 0.0, 90.0, "print.infill_overlap_pct")?;
        Ok(())
    }
}

impl Network {
    fn validate(&self) -> Result<()> {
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
            "local_export" => {
                require(
                    self.output_dir.is_some(),
                    "network.output_dir is required for local_export",
                )?;
            }
            other => {
                return Err(Error::config(format!(
                    "network.protocol must be moonraker or local_export (got '{other}')"
                )))
            }
        }
        Ok(())
    }
}

impl GcodeConfig {
    fn validate(&self) -> Result<()> {
        require(!self.start.trim().is_empty(), "gcode.start must not be empty")?;
        require(!self.end.trim().is_empty(), "gcode.end must not be empty")?;
        for template in [&self.start, &self.end] {
            for key in template_keys(template) {
                require(
                    TEMPLATE_KEYS.contains(&key.as_str()),
                    format!("gcode template uses unknown placeholder '{{{key}}}'"),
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
                .map_err(|e| Error::config(format!("materials.{id}: {e}")))?;
        }
        Ok(())
    }

    /// Look up a material, accepting the common aliases for PLA+.
    pub fn get(&self, id: &str) -> Result<&Material> {
        let key = id.trim().to_ascii_lowercase().replace('-', "_");
        let key = match key.as_str() {
            "pla+" | "plaplus" | "pla_plus" => "pla_plus",
            other => other,
        };
        self.materials
            .get(key)
            .ok_or_else(|| {
                let known: Vec<&str> = self.materials.keys().map(|k| k.as_str()).collect();
                Error::config(format!(
                    "unknown material '{id}': known materials are {}",
                    known.join(", ")
                ))
            })
    }
}

impl Material {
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
        in_range(self.first_layer_bed_temp_c, 0.0, 130.0, "first_layer_bed_temp_c")?;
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
        require(!self.preferred_infill.is_empty(), "preferred_infill must not be empty")?;
        in_range(self.support_z_gap_mm, 0.0, 1.0, "support_z_gap_mm")?;
        in_range(self.auto_brim_mm, 0.0, 20.0, "auto_brim_mm")?;
        in_range(self.first_layer_z_offset_mm, -0.2, 0.2, "first_layer_z_offset_mm")?;
        for (machine, over) in &self.overrides {
            require(
                !machine.is_empty(),
                "override keys must name a machine id",
            )?;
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
            if let Some(value) = over.support_z_gap_mm {
                in_range(value, 0.0, 1.0, "override support_z_gap_mm")?;
            }
            if let Some(value) = over.auto_brim_mm {
                in_range(value, 0.0, 20.0, "override auto_brim_mm")?;
            }
            if let Some(value) = over.first_layer_z_offset_mm {
                in_range(value, -0.2, 0.2, "override first_layer_z_offset_mm")?;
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
            if let Some(v) = over.avoid_crossing_perimeters {
                material.avoid_crossing_perimeters = v;
            }
            if let Some(v) = &over.preferred_infill {
                material.preferred_infill = v.clone();
            }
            if let Some(v) = over.support_z_gap_mm {
                material.support_z_gap_mm = v;
            }
            if let Some(v) = over.auto_brim_mm {
                material.auto_brim_mm = v;
            }
            if let Some(v) = over.first_layer_z_offset_mm {
                material.first_layer_z_offset_mm = v;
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
    fn material_aliases_resolve() {
        let library = load_materials(&crate::paths::config_file("materials.toml")).unwrap();
        assert_eq!(library.get("PLA+").unwrap().name, "PLA+");
        assert_eq!(library.get("pla_plus").unwrap().name, "PLA+");
        assert!(library.get("unobtainium").is_err());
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
