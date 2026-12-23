//! Section 10.1: Composable `[traits.*]` hardware schema for modded printers.

use serde::{Deserialize, Serialize};

/// Optional physical hardware traits attached to a `MachineProfile`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HardwareTraits {
    #[serde(default)]
    pub hotend: Option<HotendTrait>,
    #[serde(default)]
    pub extruder: Option<ExtruderTrait>,
    #[serde(default)]
    pub motion: Option<MotionTrait>,
    #[serde(default)]
    pub cooling: Option<CoolingTrait>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum NozzleMaterial {
    #[default]
    Brass,
    Copper,
    HardenedSteel,
    TungstenCarbide,
    ChtBrass,
    ChtHardened,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HotendTrait {
    /// Heated melt-zone length in millimetres (e.g. 11.5 V6, 20.0 Volcano, 23.0 K1/UHF).
    pub melt_zone_mm: f64,
    /// Heater cartridge / ceramic ring power in watts.
    pub heater_watts: f64,
    #[serde(default)]
    pub nozzle_material: NozzleMaterial,
    /// Approximate heat-block thermal mass in J/K (lower = faster response, less buffer).
    #[serde(default = "default_thermal_mass")]
    pub thermal_mass_j_per_k: f64,
    #[serde(default = "default_max_temp")]
    pub max_temp_c: f64,
}

fn default_thermal_mass() -> f64 {
    12.0
}
fn default_max_temp() -> f64 {
    300.0
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum DriveTopology {
    #[default]
    DirectDrive,
    Bowden,
    RemoteDirect,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ExtruderTrait {
    #[serde(default)]
    pub topology: DriveTopology,
    /// Gear reduction ratio (e.g. 7.0 for BIQU H2 V2S, 3.0 for BMG).
    #[serde(default = "default_gear_ratio")]
    pub gear_ratio: f64,
    /// Constrained filament path length from drive gears to melt zone (mm).
    #[serde(default = "default_path_mm")]
    pub filament_path_mm: f64,
    /// Peak filament push force in Newtons before skipping/grinding.
    #[serde(default = "default_push_force")]
    pub max_push_force_n: f64,
}

fn default_gear_ratio() -> f64 {
    3.5
}
fn default_path_mm() -> f64 {
    45.0
}
fn default_push_force() -> f64 {
    45.0
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MotionTrait {
    /// Moving effector / toolhead mass in grams. Defaults to 250 g when omitted so
    /// firmware-synced input-shaper tables load cleanly before weighing the toolhead.
    #[serde(default = "default_moving_mass_g")]
    pub moving_mass_g: f64,
    /// Optional leadscrew pitch in mm/rev for leadscrew-driven axes (e.g. 3DLS).
    #[serde(default)]
    pub leadscrew_pitch_mm: Option<f64>,
    /// Measured input shaper types (e.g. `"mzv"`, `"ei"`, `"2hump_ei"`).
    #[serde(default)]
    pub shaper_type_x: Option<String>,
    #[serde(default)]
    pub shaper_type_y: Option<String>,
    /// Measured input shaper resonance frequencies (Hz).
    #[serde(default)]
    pub shaper_freq_x_hz: Option<f64>,
    #[serde(default)]
    pub shaper_freq_y_hz: Option<f64>,
    /// Speed ranges (mm/s) that excite VFAs or frame resonance, e.g. [[65.0, 85.0]].
    #[serde(default)]
    pub avoid_speed_bands: Vec<[f64; 2]>,
}

fn default_moving_mass_g() -> f64 {
    250.0
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum BlowerType {
    Axial,
    #[default]
    Radial5015,
    Dual5015,
    CpapEsc,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CoolingTrait {
    #[serde(default)]
    pub blower_type: BlowerType,
    /// Time for blower to reach target airflow from idle (ms).
    #[serde(default = "default_spinup")]
    pub spinup_ms: u32,
    /// Time for blower to coast down after command drop (ms).
    #[serde(default = "default_spindown")]
    pub spindown_ms: u32,
    /// Minimum PWM percentage where the fan/ESC reliably spins (0..100).
    #[serde(default = "default_min_pwm")]
    pub min_pwm_pct: f64,
    /// Peak airflow rating in CFM.
    #[serde(default = "default_cfm")]
    pub max_cfm: f64,
    /// Angles (deg, 0=+X right, 90=+Y rear, 270=-Y front) that ducts blow FROM. Empty = 360 ring.
    #[serde(default)]
    pub duct_angles_deg: Vec<f64>,
    /// Half-angle (deg) of each duct's effective airflow cone.
    #[serde(default = "default_duct_spread")]
    pub duct_spread_deg: f64,
    /// Optional painted active airflow arcs `[start_deg, end_deg]` (0=+X right, 90=+Y rear, 270=-Y front).
    /// When non-empty, overrides `duct_angles_deg` and `duct_spread_deg` so 360 rings can carry
    /// excluded dead zones and custom layouts can define arbitrary active sectors.
    #[serde(default)]
    pub duct_arcs_deg: Vec<[f64; 2]>,
}

fn default_duct_spread() -> f64 {
    65.0
}

fn default_spinup() -> u32 {
    350
}
fn default_spindown() -> u32 {
    500
}
fn default_min_pwm() -> f64 {
    15.0
}
fn default_cfm() -> f64 {
    4.5
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_composable_hardware_traits_toml() {
        let toml_str = r#"
[hotend]
melt_zone_mm = 22.0
heater_watts = 60.0
nozzle_material = "cht_brass"

[extruder]
topology = "direct_drive"
gear_ratio = 7.0
filament_path_mm = 28.0

[motion]
moving_mass_g = 240.0
shaper_freq_x_hz = 48.2

[cooling]
blower_type = "cpap_esc"
spinup_ms = 650
spindown_ms = 900
min_pwm_pct = 12.0
max_cfm = 14.0
"#;
        let traits: HardwareTraits = toml::from_str(toml_str).unwrap();
        let hotend = traits.hotend.unwrap();
        assert_eq!(hotend.melt_zone_mm, 22.0);
        assert_eq!(hotend.nozzle_material, NozzleMaterial::ChtBrass);
        assert_eq!(traits.extruder.unwrap().gear_ratio, 7.0);
        assert_eq!(traits.motion.unwrap().moving_mass_g, 240.0);
        let cooling = traits.cooling.unwrap();
        assert_eq!(cooling.blower_type, BlowerType::CpapEsc);
        assert_eq!(cooling.spinup_ms, 650);
    }
}
