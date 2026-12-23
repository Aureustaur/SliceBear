//! Stage 9: Live firmware introspection and profile drift detection.

pub mod diff;
pub mod klipper;
pub mod marlin;

/// Normalized machine parameters extracted from live firmware or a config dump.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct FirmwareSnapshot {
    pub firmware: String,
    pub kinematics: Option<String>,
    pub max_velocity_mm_s: Option<f64>,
    pub max_accel_mm_s2: Option<f64>,
    pub max_z_velocity_mm_s: Option<f64>,
    pub max_z_accel_mm_s2: Option<f64>,
    pub square_corner_velocity_mm_s: Option<f64>,
    pub nozzle_diameter_mm: Option<f64>,
    pub filament_diameter_mm: Option<f64>,
    pub pressure_advance: Option<f64>,
    pub retract_length_mm: Option<f64>,
    pub retract_speed_mm_s: Option<f64>,
    pub unretract_speed_mm_s: Option<f64>,
    pub delta_radius_mm: Option<f64>,
    pub print_radius_mm: Option<f64>,
    pub input_shaper_type_x: Option<String>,
    pub input_shaper_freq_x: Option<f64>,
    pub input_shaper_type_y: Option<String>,
    pub input_shaper_freq_y: Option<f64>,
    /// Detected resonance accelerometer chip name (e.g. `lis2dw`, `adxl345`, `mpu9250`).
    pub accelerometer: Option<String>,
    pub extruder_max_temp_c: Option<f64>,
    pub bed_max_temp_c: Option<f64>,
    pub start_print_meshes_bed: bool,
    pub bed_x_mm: Option<f64>,
    pub bed_y_mm: Option<f64>,
    pub max_z_mm: Option<f64>,
    pub arm_length_mm: Option<f64>,
    pub tower_angles_deg: Option<[f64; 3]>,
    pub tower_endstops_mm: Option<[f64; 3]>,
    pub probe_type: Option<String>,
    pub has_aux_fan: bool,
    pub has_exhaust_fan: bool,
    pub has_chamber_heater: bool,
    pub start_print_macro: Option<String>,
}
