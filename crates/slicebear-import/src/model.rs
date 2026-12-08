//! Intermediate representation for imported slicer and firmware configs.

use std::path::PathBuf;

use slicebear_core::config::{
    normalize_material_id, Firmware, Kinematics, MachineProfile, Material,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum SourceFormat {
    PrusaSlicer,
    OrcaSlicer,
    Cura,
    Klipper,
    Moonraker,
    Simplify3D,
    GcodeMeta,
}

impl SourceFormat {
    pub fn parse(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().replace('-', "_").as_str() {
            "prusaslicer" | "prusa" | "superslicer" | "slic3r" => Some(Self::PrusaSlicer),
            "orcaslicer" | "orca" | "bambu" | "bambustudio" | "bambu_studio" => {
                Some(Self::OrcaSlicer)
            }
            "cura" | "ultimaker" | "ultimaker_cura" => Some(Self::Cura),
            "klipper" => Some(Self::Klipper),
            "moonraker" => Some(Self::Moonraker),
            "simplify3d" | "s3d" => Some(Self::Simplify3D),
            "gcode" | "gcode_meta" => Some(Self::GcodeMeta),
            _ => None,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::PrusaSlicer => "PrusaSlicer / SuperSlicer",
            Self::OrcaSlicer => "OrcaSlicer / Bambu Studio",
            Self::Cura => "UltiMaker Cura",
            Self::Klipper => "Klipper printer.cfg",
            Self::Moonraker => "Moonraker moonraker.conf",
            Self::Simplify3D => "Simplify3D (.fff)",
            Self::GcodeMeta => "G-code metadata",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BedShapeHint {
    Box { x_mm: i64, y_mm: i64 },
    Circle { radius_mm: i64 },
}

#[derive(Debug, Clone, Default)]
pub struct RawMachine {
    pub source_name: String,
    pub source_format: Option<SourceFormat>,
    pub kinematics: Option<Kinematics>,
    pub firmware: Option<Firmware>,
    pub nozzle_diameter_mm: Option<f64>,
    pub filament_diameter_mm: Option<f64>,
    pub extrusion_width_mm: Option<f64>,
    pub first_layer_extrusion_width_mm: Option<f64>,
    pub first_layer_height_mm: Option<f64>,
    pub min_layer_height_mm: Option<f64>,
    pub max_layer_height_mm: Option<f64>,

    // Bounds
    pub bed_x_mm: Option<f64>,
    pub bed_y_mm: Option<f64>,
    pub bed_radius_mm: Option<f64>,
    pub max_z_mm: Option<f64>,
    pub bed_is_circular: bool,

    // Motion
    pub max_speed_xy_mm_s: Option<f64>,
    pub max_speed_z_mm_s: Option<f64>,
    pub max_print_speed_mm_s: Option<f64>,
    pub travel_speed_mm_s: Option<f64>,
    pub max_accel_mm_s2: Option<f64>,
    pub retract_lift_mm: Option<f64>,

    // Extruder
    pub drive_type: Option<String>,
    pub extruder_model: Option<String>,
    pub max_volumetric_flow_mm3_s: Option<f64>,
    pub retract_length_mm: Option<f64>,
    pub retract_speed_mm_s: Option<f64>,
    pub retract_min_travel_mm: Option<f64>,
    pub retract_on_crossing_only: Option<bool>,

    // Network (never stores API keys)
    pub network_protocol: Option<String>,
    pub network_host: Option<String>,
    pub network_port: Option<u16>,
    pub saw_secret_key: bool,

    // Macros
    pub start_gcode: Option<String>,
    pub end_gcode: Option<String>,

    // Links to print profiles or physical printer host
    pub default_print_profile: Option<String>,
}

#[derive(Debug, Clone, Default)]
pub struct RawPrintProfile {
    pub name: String,
    pub source_format: Option<SourceFormat>,
    pub compatible_printers: Vec<String>,
    pub top_solid_layers: Option<u32>,
    pub bottom_solid_layers: Option<u32>,
    pub infill_density_pct: Option<f64>,
    pub infill_pattern: Option<String>,
    pub infill_overlap_pct: Option<f64>,
    pub perimeter_mm_s: Option<f64>,
    pub external_perimeter_mm_s: Option<f64>,
    pub external_perimeter_pct: Option<f64>,
    pub infill_mm_s: Option<f64>,
    pub solid_infill_mm_s: Option<f64>,
    pub solid_infill_pct: Option<f64>,
    pub first_layer_mm_s: Option<f64>,
    pub first_layer_pct: Option<f64>,
    pub max_print_speed_mm_s: Option<f64>,
    pub travel_speed_mm_s: Option<f64>,
    pub retract_on_crossing_only: Option<bool>,
    pub retract_min_travel_mm: Option<f64>,
    pub extrusion_width_mm: Option<f64>,
    pub extrusion_width_pct: Option<f64>,
    pub first_layer_extrusion_width_mm: Option<f64>,
    pub first_layer_extrusion_width_pct: Option<f64>,
    pub first_layer_height_mm: Option<f64>,
    pub first_layer_height_pct: Option<f64>,
    pub layer_height_mm: Option<f64>,
    pub perimeters: Option<u32>,
    pub max_volumetric_flow_mm3_s: Option<f64>,
}

#[derive(Debug, Clone, Default)]
pub struct RawMaterial {
    pub source_name: String,
    pub canonical_id: String,
    pub display_name: String,
    pub source_format: Option<SourceFormat>,
    pub compatible_printers: Vec<String>,
    pub nozzle_temp_c: Option<f64>,
    pub first_layer_nozzle_temp_c: Option<f64>,
    pub bed_temp_c: Option<f64>,
    pub first_layer_bed_temp_c: Option<f64>,
    pub max_volumetric_flow_mm3_s: Option<f64>,
    pub fan_min_pct: Option<f64>,
    pub fan_max_pct: Option<f64>,
    pub bridge_fan_pct: Option<f64>,
    pub disable_fan_first_layers: Option<u32>,
    pub full_fan_speed_layer: Option<u32>,
    pub retract_multiplier: Option<f64>,
    pub retract_override_mm: Option<f64>,
    pub avoid_crossing_perimeters: Option<bool>,
    pub preferred_infill: Option<String>,
    pub support_z_gap_mm: Option<f64>,
    pub auto_brim_mm: Option<f64>,
    pub first_layer_z_offset_mm: Option<f64>,
    pub filament_type: Option<String>,
}

#[derive(Debug, Clone, Default)]
pub struct RawTowerCalibration {
    pub a_angle_deg: Option<f64>,
    pub b_angle_deg: Option<f64>,
    pub c_angle_deg: Option<f64>,
    pub a_position_endstop_mm: Option<f64>,
    pub b_position_endstop_mm: Option<f64>,
    pub c_position_endstop_mm: Option<f64>,
    pub a_arm_length_mm: Option<f64>,
    pub b_arm_length_mm: Option<f64>,
    pub c_arm_length_mm: Option<f64>,
}

#[derive(Debug, Clone, Default)]
pub struct RawKlipperHardware {
    pub source_name: String,
    pub kinematics: Option<Kinematics>,
    pub max_velocity_mm_s: Option<f64>,
    pub max_z_velocity_mm_s: Option<f64>,
    pub max_accel_mm_s2: Option<f64>,
    pub delta_radius_mm: Option<f64>,
    pub arm_length_mm: Option<f64>,
    pub towers: RawTowerCalibration,
    pub nozzle_diameter_mm: Option<f64>,
    pub filament_diameter_mm: Option<f64>,
    pub firmware_retract_mm: Option<f64>,
    pub firmware_retract_speed_mm_s: Option<f64>,
    pub cpap_min_spin_pct: Option<f64>,
    pub cpap_max_power_pct: Option<f64>,
    pub has_start_print_macro: bool,
    pub has_auto_shutdown_macro: bool,
}

#[derive(Debug, Clone, Default)]
pub struct RawMoonraker {
    pub source_name: String,
    pub port: Option<u16>,
    pub wake_on_upload: bool,
    pub saw_secret_key: bool,
}

#[derive(Debug, Clone, Default)]
pub struct ParsedInputs {
    pub machines: Vec<RawMachine>,
    pub prints: Vec<RawPrintProfile>,
    pub materials: Vec<RawMaterial>,
    pub klipper: Option<RawKlipperHardware>,
    pub moonraker: Option<RawMoonraker>,
    pub warnings: Vec<ImportWarning>,
    pub detected_formats: Vec<SourceFormat>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WarningLevel {
    Info,
    Caution,
}

#[derive(Debug, Clone)]
pub struct ImportWarning {
    pub level: WarningLevel,
    pub scope: String,
    pub message: String,
}

impl ImportWarning {
    pub fn info(scope: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            level: WarningLevel::Info,
            scope: scope.into(),
            message: message.into(),
        }
    }

    pub fn caution(scope: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            level: WarningLevel::Caution,
            scope: scope.into(),
            message: message.into(),
        }
    }
}

#[derive(Debug, Clone)]
pub struct ImportedMachine {
    pub id: String,
    pub profile: MachineProfile,
    pub toml_text: String,
    pub source_names: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct ImportedMaterial {
    pub id: String,
    pub material: Material,
    pub source_names: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct ImportedBundle {
    pub detected_formats: Vec<SourceFormat>,
    pub machines: Vec<ImportedMachine>,
    pub materials: Vec<ImportedMaterial>,
    pub warnings: Vec<ImportWarning>,
}

#[derive(Debug, Clone)]
pub struct WriteOptions {
    pub config_dir: PathBuf,
    pub overwrite_machines: bool,
    pub overwrite_materials: bool,
    pub include_machines: bool,
    pub include_materials: bool,
    pub dry_run: bool,
}

#[derive(Debug, Clone, Default)]
pub struct WriteSummary {
    pub written_machines: Vec<PathBuf>,
    pub materials_path: Option<PathBuf>,
    pub added_materials: Vec<String>,
    pub updated_materials: Vec<String>,
    pub skipped_materials: Vec<String>,
    pub added_overrides: Vec<(String, String)>,
}

/// Convert any human profile name into a clean lowercase `[a-z0-9_]` SliceBear id.
pub fn slugify_id(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    let mut prev_underscore = false;
    for ch in name.chars() {
        let mapped = match ch {
            'A'..='Z' => Some(ch.to_ascii_lowercase()),
            'a'..='z' | '0'..='9' => Some(ch),
            '+' => {
                out.push_str("_plus");
                prev_underscore = false;
                None
            }
            _ => {
                if !prev_underscore && !out.is_empty() {
                    prev_underscore = true;
                    Some('_')
                } else {
                    None
                }
            }
        };
        if let Some(c) = mapped {
            if c != '_' {
                prev_underscore = false;
            }
            out.push(c);
        }
    }
    let trimmed = out.trim_matches('_').to_string();
    if trimmed.is_empty() {
        "imported".to_string()
    } else {
        trimmed
    }
}

/// Infer canonical SliceBear material id (`pla`, `pla_plus`, `petg`, `asa`, `tpu`) when
/// the profile name or filament_type clearly matches one of the built-in material families,
/// otherwise return a clean slug.
pub fn classify_material_id(name: &str, filament_type: Option<&str>) -> (String, String) {
    let norm_name = normalize_material_id(name);
    if matches!(
        norm_name.as_str(),
        "pla" | "pla_plus" | "petg" | "asa" | "tpu"
    ) {
        return (norm_name.clone(), canonical_display_name(&norm_name));
    }

    let name_lower = name.to_ascii_lowercase();
    let name_tokens: Vec<&str> = name_lower
        .split(|c: char| !c.is_ascii_alphanumeric() && c != '+')
        .filter(|s| !s.is_empty())
        .collect();
    let ft_lower = filament_type
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase();

    if name_lower.contains("pla+")
        || name_lower.contains("pla plus")
        || name_lower.contains("pla_plus")
        || ft_lower == "pla+"
    {
        return ("pla_plus".to_string(), "PLA+".to_string());
    }
    if ft_lower.starts_with("pet") || name_tokens.contains(&"petg") {
        return ("petg".to_string(), "PETG".to_string());
    }
    if matches!(ft_lower.as_str(), "tpu" | "tpe" | "flex")
        || name_tokens
            .iter()
            .any(|t| matches!(*t, "tpu" | "tpe" | "flex"))
    {
        return ("tpu".to_string(), "TPU".to_string());
    }
    if ft_lower == "asa" || name_tokens.contains(&"asa") {
        return ("asa".to_string(), "ASA".to_string());
    }
    if ft_lower == "abs" || name_tokens.contains(&"abs") {
        return ("abs".to_string(), "ABS".to_string());
    }
    if ft_lower == "pla" || name_tokens.contains(&"pla") {
        return ("pla".to_string(), "PLA".to_string());
    }

    let slug = slugify_id(name);
    let display = if name.trim().is_empty() {
        slug.to_ascii_uppercase()
    } else {
        name.trim().to_string()
    };
    (slug, display)
}

fn canonical_display_name(id: &str) -> String {
    match id {
        "pla" => "PLA".to_string(),
        "pla_plus" => "PLA+".to_string(),
        "petg" => "PETG".to_string(),
        "asa" => "ASA".to_string(),
        "tpu" => "TPU".to_string(),
        other => other.to_string(),
    }
}

/// Parse a numeric value from strings like `"0.4"`, `"0.4mm"`, `"1,2"`, `"55%"`.
pub fn parse_first_number(raw: &str) -> Option<f64> {
    let first = raw.split([',', ';']).next()?.trim();
    let cleaned = first
        .trim_end_matches("mm3/s")
        .trim_end_matches("mm/s")
        .trim_end_matches("mm")
        .trim_end_matches('%')
        .trim();
    cleaned.parse::<f64>().ok().filter(|v| v.is_finite())
}

/// Parse a value that may be either an absolute number or a percentage (`"55%"`).
pub fn parse_abs_or_pct(raw: &str) -> (Option<f64>, Option<f64>) {
    let first = match raw.split([',', ';']).next() {
        Some(v) => v.trim(),
        None => return (None, None),
    };
    if let Some(pct_str) = first.strip_suffix('%') {
        if let Ok(pct) = pct_str.trim().parse::<f64>() {
            if pct.is_finite() {
                return (None, Some(pct));
            }
        }
        (None, None)
    } else {
        (parse_first_number(first), None)
    }
}

pub fn parse_bool_flag(raw: &str) -> Option<bool> {
    match raw
        .split([',', ';'])
        .next()?
        .trim()
        .to_ascii_lowercase()
        .as_str()
    {
        "1" | "true" | "yes" | "on" | "enabled" => Some(true),
        "0" | "false" | "no" | "off" | "disabled" => Some(false),
        _ => None,
    }
}

pub fn is_secret_key(key: &str) -> bool {
    let k = key.trim().to_ascii_lowercase();
    k.contains("apikey")
        || k.contains("api_key")
        || k.contains("password")
        || k.contains("secret")
        || k.contains("token")
}
