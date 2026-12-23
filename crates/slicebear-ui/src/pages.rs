//! Dedicated PrusaSlicer-style settings pages (`Print Settings`, `Filaments`, `Printers`)
//! with dirty tracking, in-place TOML saving (preserving comments), Save As, and Revert.

use std::path::Path;

use eframe::egui::{self, RichText};
use serde::{Deserialize, Serialize};
use slicebear_core::{config, InfillPattern, MachineProfile, Material, Preset};

use crate::theme::UiPalette;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum WorkspaceTab {
    #[default]
    Plater,
    PrintSettings,
    Filaments,
    Spools,
    Printers,
    Calibrate,
    Settings,
    About,
}

impl WorkspaceTab {
    pub const ALL: [WorkspaceTab; 8] = [
        WorkspaceTab::Plater,
        WorkspaceTab::PrintSettings,
        WorkspaceTab::Filaments,
        WorkspaceTab::Spools,
        WorkspaceTab::Printers,
        WorkspaceTab::Calibrate,
        WorkspaceTab::Settings,
        WorkspaceTab::About,
    ];

    pub fn label(self) -> &'static str {
        match self {
            WorkspaceTab::Plater => "Plater",
            WorkspaceTab::PrintSettings => "Print Settings",
            WorkspaceTab::Filaments => "Filaments",
            WorkspaceTab::Spools => "Spools",
            WorkspaceTab::Printers => "Printers",
            WorkspaceTab::Calibrate => "Calibrate",
            WorkspaceTab::Settings => "Settings",
            WorkspaceTab::About => "About",
        }
    }

    pub fn as_key(self) -> &'static str {
        match self {
            WorkspaceTab::Plater => "plater",
            WorkspaceTab::PrintSettings => "print-settings",
            WorkspaceTab::Filaments => "filaments",
            WorkspaceTab::Spools => "spools",
            WorkspaceTab::Printers => "printers",
            WorkspaceTab::Calibrate => "calibrate",
            WorkspaceTab::Settings => "settings",
            WorkspaceTab::About => "about",
        }
    }

    pub fn from_key(key: &str) -> Self {
        match key.trim().to_ascii_lowercase().replace('_', "-").as_str() {
            "print-settings" | "printsettings" => WorkspaceTab::PrintSettings,
            "filaments" => WorkspaceTab::Filaments,
            "spools" => WorkspaceTab::Spools,
            "printers" => WorkspaceTab::Printers,
            "calibrate" | "calibration" => WorkspaceTab::Calibrate,
            "settings" => WorkspaceTab::Settings,
            "about" => WorkspaceTab::About,
            _ => WorkspaceTab::Plater,
        }
    }
}

/// Editable Print Settings state (overrides + profile-saved print parameters).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PrintEdits {
    pub layer_height_mm: f64,
    pub perimeters: u32,
    pub infill_density_pct: f64,
    pub infill_pattern: InfillPattern,
    pub top_solid_layers: u32,
    pub bottom_solid_layers: u32,
    pub infill_overlap_pct: f64,
    pub skirt_loops: u32,
    pub skirt_distance_mm: f64,
    pub brim_type: String,
    pub mouse_ear_radius_mm: f64,
    pub draft_shield: bool,
    /// Optional per-role extrusion widths (mm); 0.0 uses the machine default.
    pub outer_wall_width_mm: f64,
    pub inner_wall_width_mm: f64,
    pub infill_width_mm: f64,
    pub top_surface_width_mm: f64,
    /// Support style: `"tree"` or `"snug"`.
    pub support_style: String,
    pub overhang_cooling: bool,
    pub support_branch_spacing_mm: f64,
    pub support_trunk_diameter_mm: f64,
    pub support_max_tip_drift_mm: f64,
    pub support_clearance_mm: f64,
    pub support_build_plate_only: bool,
    pub support_min_overhang_area_mm2: f64,
    pub critical_overhang_deg: f64,
    pub perimeter_mm_s: f64,
    pub external_perimeter_mm_s: f64,
    pub infill_mm_s: f64,
    pub solid_infill_mm_s: f64,
    pub first_layer_mm_s: f64,
    pub small_perimeter_radius_mm: f64,
    pub small_perimeter_mm_s: f64,
    pub overhang_slowdown_enabled: bool,
    pub overhang_10_pct_mm_s: f64,
    pub overhang_25_pct_mm_s: f64,
    pub overhang_50_pct_mm_s: f64,
    pub overhang_75_pct_mm_s: f64,
    pub elephant_foot_compensation_mm: f64,
    pub xy_hole_compensation_mm: f64,
    pub xy_contour_compensation_mm: f64,
    pub extra_perimeters_on_overhangs: bool,
    pub ironing: bool,
    pub fuzzy_skin_thickness_mm: f64,
    pub fuzzy_skin_point_dist_mm: f64,
    pub fuzzy_skin_seed: u32,
    pub gradual_infill_steps: u32,
    pub gradual_infill_step_height_mm: f64,
    pub bridge_flow_ratio: f64,
    pub sequential: bool,
    pub retract_speed_mm_s: f64,
    pub retract_min_travel_mm: f64,
    pub retract_on_crossing_only: bool,
    /// The user changed a value in this session and has not saved it to the profile.
    /// Drives the unsaved marker only.
    pub dirty: bool,
    /// These values differ from the profile, so they are sent to the slicer as
    /// overrides. A restored session sets this without setting `dirty`.
    pub differs: bool,
}

impl Default for PrintEdits {
    fn default() -> Self {
        Self {
            layer_height_mm: 0.2,
            perimeters: 3,
            infill_density_pct: 20.0,
            infill_pattern: InfillPattern::Auto,
            top_solid_layers: 5,
            bottom_solid_layers: 4,
            infill_overlap_pct: 25.0,
            skirt_loops: 1,
            skirt_distance_mm: 3.0,
            brim_type: "full".to_string(),
            mouse_ear_radius_mm: 8.0,
            draft_shield: false,
            outer_wall_width_mm: 0.0,
            inner_wall_width_mm: 0.0,
            infill_width_mm: 0.0,
            top_surface_width_mm: 0.0,
            support_style: "tree".to_string(),
            overhang_cooling: false,
            support_branch_spacing_mm: 6.0,
            support_trunk_diameter_mm: 6.0,
            support_max_tip_drift_mm: 20.0,
            support_clearance_mm: 0.4,
            support_build_plate_only: false,
            support_min_overhang_area_mm2: 0.0,
            // Matches the core default in `config.rs`, so an unedited profile is not moved.
            critical_overhang_deg: 45.0,
            perimeter_mm_s: 120.0,
            external_perimeter_mm_s: 80.0,
            infill_mm_s: 150.0,
            solid_infill_mm_s: 120.0,
            first_layer_mm_s: 30.0,
            small_perimeter_radius_mm: 0.0,
            small_perimeter_mm_s: 25.0,
            overhang_slowdown_enabled: false,
            overhang_10_pct_mm_s: 60.0,
            overhang_25_pct_mm_s: 45.0,
            overhang_50_pct_mm_s: 30.0,
            overhang_75_pct_mm_s: 20.0,
            elephant_foot_compensation_mm: 0.0,
            xy_hole_compensation_mm: 0.0,
            xy_contour_compensation_mm: 0.0,
            extra_perimeters_on_overhangs: false,
            ironing: false,
            fuzzy_skin_thickness_mm: 0.0,
            fuzzy_skin_point_dist_mm: 0.8,
            fuzzy_skin_seed: 0,
            gradual_infill_steps: 0,
            gradual_infill_step_height_mm: 1.0,
            bridge_flow_ratio: 1.0,
            sequential: false,
            retract_speed_mm_s: 40.0,
            retract_min_travel_mm: 2.0,
            retract_on_crossing_only: false,
            dirty: false,
            differs: false,
        }
    }
}

impl PrintEdits {
    pub fn from_profile(profile: &MachineProfile, preset: Preset, material_id: &str) -> Self {
        let resolved = config::resolve_for_print(profile, preset.label(), material_id)
            .unwrap_or_else(|_| profile.clone());
        let preset_defaults = preset.params();
        let infill_pattern = resolved
            .print
            .infill_pattern
            .as_deref()
            .and_then(|s| InfillPattern::parse(s).ok())
            .unwrap_or(InfillPattern::Auto);
        Self {
            layer_height_mm: resolved
                .print
                .layer_height_mm
                .unwrap_or(preset_defaults.layer_height_mm),
            perimeters: resolved
                .print
                .perimeters
                .unwrap_or(preset_defaults.perimeters),
            infill_density_pct: resolved
                .print
                .infill_density_pct
                .unwrap_or(preset_defaults.infill_density * 100.0)
                .clamp(0.0, 100.0),
            infill_pattern,
            top_solid_layers: resolved.print.top_solid_layers,
            bottom_solid_layers: resolved.print.bottom_solid_layers,
            infill_overlap_pct: resolved.print.infill_overlap_pct,
            skirt_loops: resolved.print.skirt_loops,
            skirt_distance_mm: resolved.print.skirt_distance_mm,
            brim_type: resolved.print.brim_type.clone(),
            mouse_ear_radius_mm: resolved.print.mouse_ear_radius_mm,
            draft_shield: resolved.print.draft_shield,
            outer_wall_width_mm: resolved.print.outer_wall_width_mm.unwrap_or(0.0),
            inner_wall_width_mm: resolved.print.inner_wall_width_mm.unwrap_or(0.0),
            infill_width_mm: resolved.print.infill_width_mm.unwrap_or(0.0),
            top_surface_width_mm: resolved.print.top_surface_width_mm.unwrap_or(0.0),
            support_style: resolved.print.support_style.clone(),
            overhang_cooling: resolved.cooling.overhang_boost_enabled,
            support_branch_spacing_mm: resolved.print.tree_branch_spacing_mm,
            support_trunk_diameter_mm: resolved.print.tree_trunk_diameter_mm,
            support_max_tip_drift_mm: resolved.print.tree_max_tip_drift_mm,
            support_clearance_mm: resolved.print.tree_clearance_mm,
            support_build_plate_only: resolved.print.tree_build_plate_only,
            support_min_overhang_area_mm2: resolved.print.tree_min_overhang_area_mm2,
            critical_overhang_deg: resolved.print.critical_overhang_deg,
            perimeter_mm_s: resolved.speeds.perimeter_mm_s,
            external_perimeter_mm_s: resolved.speeds.external_perimeter_mm_s,
            infill_mm_s: resolved.speeds.infill_mm_s,
            solid_infill_mm_s: resolved.speeds.solid_infill_mm_s,
            first_layer_mm_s: resolved.speeds.first_layer_mm_s,
            small_perimeter_radius_mm: resolved.speeds.small_perimeter_radius_mm,
            small_perimeter_mm_s: resolved.speeds.small_perimeter_mm_s,
            overhang_slowdown_enabled: resolved.speeds.overhang_slowdown_enabled,
            overhang_10_pct_mm_s: resolved.speeds.overhang_10_pct_mm_s,
            overhang_25_pct_mm_s: resolved.speeds.overhang_25_pct_mm_s,
            overhang_50_pct_mm_s: resolved.speeds.overhang_50_pct_mm_s,
            overhang_75_pct_mm_s: resolved.speeds.overhang_75_pct_mm_s,
            elephant_foot_compensation_mm: resolved.print.elephant_foot_compensation_mm,
            xy_hole_compensation_mm: resolved.print.xy_hole_compensation_mm,
            xy_contour_compensation_mm: resolved.print.xy_contour_compensation_mm,
            extra_perimeters_on_overhangs: resolved.print.extra_perimeters_on_overhangs,
            ironing: resolved.print.ironing,
            fuzzy_skin_thickness_mm: resolved.print.fuzzy_skin_thickness_mm,
            fuzzy_skin_point_dist_mm: resolved.print.fuzzy_skin_point_dist_mm,
            fuzzy_skin_seed: resolved.print.fuzzy_skin_seed,
            gradual_infill_steps: resolved.print.gradual_infill_steps,
            gradual_infill_step_height_mm: resolved.print.gradual_infill_step_height_mm,
            bridge_flow_ratio: resolved.print.bridge_flow_ratio,
            sequential: resolved.print.sequential,
            retract_speed_mm_s: resolved.extruder.retract_speed_mm_s,
            retract_min_travel_mm: resolved.extruder.retract_min_travel_mm,
            retract_on_crossing_only: resolved.extruder.retract_on_crossing_only,
            dirty: false,
            differs: false,
        }
    }
}

/// Print settings that have no widget of their own in [`PrintEdits`]: they are chosen in
/// the workspace tabs and saved with the rest of the print settings.
#[derive(Debug, Clone, Copy)]
pub struct Stage5Settings<'a> {
    pub wall_ordering: &'a str,
    pub perimeter_engine: &'a str,
    pub reverse_on_odd_overhangs: bool,
    pub scarf_seams: bool,
    pub seam_position: &'a str,
    pub scarf_length_mm: f64,
    pub scarf_steps: u32,
}

/// Editable Filament profile state (backed by `configs/materials.toml`).
#[derive(Debug, Clone)]
pub struct FilamentEdits {
    /// Polymer family as written in the file (`pla`, `petg`, `abs_asa`, `tpu`). It selects
    /// the melt model's thermal constants, so the editor offers it for correction.
    pub polymer: String,
    pub nozzle_temp_c: u32,
    pub first_layer_nozzle_temp_c: u32,
    pub bed_temp_c: u32,
    pub first_layer_bed_temp_c: u32,
    pub max_volumetric_flow_mm3_s: f64,
    pub fan_min_pct: u32,
    pub fan_max_pct: u32,
    pub bridge_fan_pct: u32,
    pub disable_fan_first_layers: u32,
    pub retract_multiplier: f64,
    pub avoid_crossing_perimeters: bool,
    pub auto_brim_mm: f64,
    pub full_fan_speed_layer: u32,
    pub use_retract_override: bool,
    pub retract_override_mm: f64,
    pub use_linear_advance: bool,
    pub linear_advance_k: f64,
    pub first_layer_z_offset_mm: f64,
    pub flow_ratio: f64,
    pub first_layer_flow_ratio: f64,
    pub support_z_gap_mm: f64,
    pub support_interface_layers: u32,
    pub support_interface_spacing_mm: f64,
    pub aux_fan_pct: f64,
    pub exhaust_fan_pct: f64,
    pub end_exhaust_fan_pct: f64,
    pub chamber_temp_c: f64,
    pub heat_soak_min: f64,
    pub shrinkage_xy_pct: f64,
    pub dirty: bool,
}

impl Default for FilamentEdits {
    fn default() -> Self {
        Self {
            polymer: "pla".to_string(),
            nozzle_temp_c: 210,
            first_layer_nozzle_temp_c: 215,
            bed_temp_c: 60,
            first_layer_bed_temp_c: 60,
            max_volumetric_flow_mm3_s: 15.0,
            fan_min_pct: 35,
            fan_max_pct: 100,
            bridge_fan_pct: 100,
            disable_fan_first_layers: 3,
            retract_multiplier: 1.0,
            avoid_crossing_perimeters: false,
            auto_brim_mm: 0.0,
            full_fan_speed_layer: 4,
            use_retract_override: false,
            retract_override_mm: 0.8,
            use_linear_advance: false,
            linear_advance_k: 0.0,
            first_layer_z_offset_mm: 0.0,
            flow_ratio: 1.0,
            first_layer_flow_ratio: 1.05,
            support_z_gap_mm: 0.2,
            support_interface_layers: 3,
            support_interface_spacing_mm: 0.45,
            aux_fan_pct: 0.0,
            exhaust_fan_pct: 0.0,
            end_exhaust_fan_pct: 0.0,
            chamber_temp_c: 0.0,
            heat_soak_min: 0.0,
            shrinkage_xy_pct: 0.0,
            dirty: false,
        }
    }
}

impl FilamentEdits {
    pub fn from_material(material: &Material, machine_id: &str) -> Self {
        let r = material.resolved(machine_id);
        Self {
            polymer: r.polymer.as_str().to_string(),
            nozzle_temp_c: r.nozzle_temp_c.round() as u32,
            first_layer_nozzle_temp_c: r.first_layer_nozzle_temp_c.round() as u32,
            bed_temp_c: r.bed_temp_c.round() as u32,
            first_layer_bed_temp_c: r.first_layer_bed_temp_c.round() as u32,
            max_volumetric_flow_mm3_s: r.max_volumetric_flow_mm3_s,
            fan_min_pct: r.fan_min_pct.round() as u32,
            fan_max_pct: r.fan_max_pct.round() as u32,
            bridge_fan_pct: r.bridge_fan_pct.round() as u32,
            disable_fan_first_layers: r.disable_fan_first_layers,
            retract_multiplier: r.retract_multiplier,
            avoid_crossing_perimeters: r.avoid_crossing_perimeters,
            auto_brim_mm: r.auto_brim_mm,
            full_fan_speed_layer: r.full_fan_speed_layer,
            use_retract_override: r.retract_override_mm.is_some(),
            retract_override_mm: r.retract_override_mm.unwrap_or(0.8),
            use_linear_advance: r.linear_advance_k.is_some(),
            linear_advance_k: r.linear_advance_k.unwrap_or(0.0),
            first_layer_z_offset_mm: r.first_layer_z_offset_mm,
            flow_ratio: r.flow_ratio,
            first_layer_flow_ratio: r.first_layer_flow_ratio,
            support_z_gap_mm: r.support_z_gap_mm,
            support_interface_layers: r.support_interface_layers,
            support_interface_spacing_mm: r.support_interface_spacing_mm,
            aux_fan_pct: r.aux_fan_pct,
            exhaust_fan_pct: r.exhaust_fan_pct,
            end_exhaust_fan_pct: r.end_exhaust_fan_pct,
            chamber_temp_c: r.chamber_temp_c,
            heat_soak_min: r.heat_soak_min,
            shrinkage_xy_pct: r.shrinkage_xy_pct,
            dirty: false,
        }
    }
}

/// Editable Machine/Printer profile state (backed by `configs/<machine>.toml`).
#[derive(Debug, Clone)]
pub struct PrinterEdits {
    pub name: String,
    pub kinematics: String,
    pub firmware: String,
    pub nozzle_diameter_mm: f64,
    pub filament_diameter_mm: f64,
    pub extrusion_width_mm: f64,
    pub first_layer_extrusion_width_mm: f64,
    pub first_layer_height_mm: f64,
    pub min_layer_height_mm: f64,
    pub max_layer_height_mm: f64,
    pub bed_shape: String,
    pub bed_x_mm: f64,
    pub bed_y_mm: f64,
    pub bed_radius_mm: f64,
    pub max_z_mm: f64,
    pub max_speed_xy_mm_s: f64,
    pub max_speed_z_mm_s: f64,
    pub max_print_speed_mm_s: f64,
    pub travel_speed_mm_s: f64,
    pub max_accel_mm_s2: f64,
    pub gantry_clearance_mm: f64,
    pub use_adaptive_pa: bool,
    pub pa_outer_wall: f64,
    pub pa_inner_wall: f64,
    pub pa_infill: f64,
    pub pa_overhang: f64,
    pub pa_first_layer: f64,
    pub pa_smooth_time_s: f64,
    pub use_per_feature_accel: bool,
    pub accel_outer_wall_mm_s2: f64,
    pub accel_inner_wall_mm_s2: f64,
    pub accel_infill_mm_s2: f64,
    pub accel_first_layer_mm_s2: f64,
    pub accel_overhang_mm_s2: f64,
    pub arc_fitting_enabled: bool,
    pub arc_chordal_tolerance_mm: f64,
    pub zhop_type: String,
    pub zhop_height_mm: f64,
    pub zhop_spiral_radius_mm: f64,
    pub quantize_to_leadscrew: bool,
    pub leadscrew_step_mm: f64,
    pub probe_type: String,
    pub adaptive_mesh: bool,
    pub mesh_in_gcode: bool,
    pub adaptive_margin_mm: f64,
    pub power_device: String,
    pub max_volumetric_flow_mm3_s: f64,
    pub base_retract_mm: f64,
    pub cooling_type: String,
    pub min_spin_floor_pct: f64,
    pub max_power_cap_pct: f64,
    pub overhang_boost_pct: f64,
    pub fan_lead_time_ms: f64,
    pub min_layer_time_s: f64,
    pub min_print_speed_mm_s: f64,
    pub has_network: bool,
    pub network_protocol: String,
    pub network_host: String,
    pub network_port: u16,
    pub wake_on_upload: bool,
    pub auto_start_print: bool,
    pub start_gcode: String,
    pub end_gcode: String,
    pub pause_gcode: String,
    pub filament_change_gcode: String,
    pub save_as_name: String,
    pub save_as_open: bool,
    pub dirty: bool,
}

impl Default for PrinterEdits {
    fn default() -> Self {
        Self {
            name: String::new(),
            kinematics: "cartesian".to_string(),
            firmware: "klipper".to_string(),
            nozzle_diameter_mm: 0.4,
            filament_diameter_mm: 1.75,
            extrusion_width_mm: 0.45,
            first_layer_extrusion_width_mm: 0.50,
            first_layer_height_mm: 0.25,
            min_layer_height_mm: 0.08,
            max_layer_height_mm: 0.32,
            bed_shape: "box".to_string(),
            bed_x_mm: 220.0,
            bed_y_mm: 220.0,
            bed_radius_mm: 110.0,
            max_z_mm: 250.0,
            max_speed_xy_mm_s: 200.0,
            max_speed_z_mm_s: 20.0,
            max_print_speed_mm_s: 150.0,
            travel_speed_mm_s: 200.0,
            max_accel_mm_s2: 3000.0,
            gantry_clearance_mm: 0.0,
            use_adaptive_pa: false,
            pa_outer_wall: 0.035,
            pa_inner_wall: 0.045,
            pa_infill: 0.055,
            pa_overhang: 0.025,
            pa_first_layer: 0.030,
            pa_smooth_time_s: 0.040,
            use_per_feature_accel: false,
            accel_outer_wall_mm_s2: 2000.0,
            accel_inner_wall_mm_s2: 3000.0,
            accel_infill_mm_s2: 3000.0,
            accel_first_layer_mm_s2: 1000.0,
            accel_overhang_mm_s2: 1500.0,
            arc_fitting_enabled: false,
            arc_chordal_tolerance_mm: 0.008,
            zhop_type: "normal".to_string(),
            zhop_height_mm: 0.3,
            zhop_spiral_radius_mm: 0.5,
            quantize_to_leadscrew: false,
            leadscrew_step_mm: 0.04,
            probe_type: "none".to_string(),
            adaptive_mesh: false,
            mesh_in_gcode: false,
            adaptive_margin_mm: 5.0,
            power_device: String::new(),
            max_volumetric_flow_mm3_s: 15.0,
            base_retract_mm: 0.8,
            cooling_type: "radial".to_string(),
            min_spin_floor_pct: 0.0,
            max_power_cap_pct: 100.0,
            overhang_boost_pct: 100.0,
            fan_lead_time_ms: 0.0,
            min_layer_time_s: 0.0,
            min_print_speed_mm_s: 15.0,
            has_network: false,
            network_protocol: String::new(),
            network_host: String::new(),
            network_port: 7125,
            wake_on_upload: false,
            auto_start_print: false,
            start_gcode: "G28".to_string(),
            end_gcode: "M104 S0\nM140 S0".to_string(),
            pause_gcode: String::new(),
            filament_change_gcode: String::new(),
            save_as_name: String::new(),
            save_as_open: false,
            dirty: false,
        }
    }
}

impl PrinterEdits {
    pub fn from_profile(profile: &MachineProfile) -> Self {
        let (
            zhop_type,
            zhop_height_mm,
            zhop_spiral_radius_mm,
            quantize_to_leadscrew,
            leadscrew_step_mm,
        ) = profile
            .motion
            .zhop
            .as_ref()
            .map(|z| {
                (
                    z.hop_type.clone(),
                    z.height_mm,
                    z.spiral_radius_mm,
                    z.quantize_to_leadscrew,
                    z.leadscrew_step_mm,
                )
            })
            .unwrap_or_else(|| {
                (
                    "normal".to_string(),
                    profile.motion.z_hop_mm,
                    0.5,
                    false,
                    0.04,
                )
            });
        let (
            has_network,
            network_protocol,
            network_host,
            network_port,
            wake_on_upload,
            auto_start_print,
        ) = profile
            .network
            .as_ref()
            .map(|n| {
                (
                    true,
                    n.protocol.clone(),
                    n.host.clone().unwrap_or_default(),
                    n.port.unwrap_or(7125),
                    n.wake_on_upload,
                    n.auto_start_print,
                )
            })
            .unwrap_or_else(|| (false, String::new(), String::new(), 7125, false, false));
        let bed_shape = match profile.bounds.shape {
            config::BoundShape::Box => "box",
            config::BoundShape::DeltaCone => "delta_cone",
        }
        .to_string();
        Self {
            name: profile.machine.name.clone(),
            kinematics: format!("{:?}", profile.machine.kinematics),
            firmware: format!("{:?}", profile.machine.firmware),
            nozzle_diameter_mm: profile.machine.nozzle_diameter_mm,
            filament_diameter_mm: profile.machine.filament_diameter_mm,
            extrusion_width_mm: profile.machine.extrusion_width_mm,
            first_layer_extrusion_width_mm: profile.machine.first_layer_extrusion_width_mm,
            first_layer_height_mm: profile.machine.first_layer_height_mm,
            min_layer_height_mm: profile.machine.min_layer_height_mm,
            max_layer_height_mm: profile.machine.max_layer_height_mm,
            bed_shape,
            bed_x_mm: profile.bounds.bed_x_mm.unwrap_or(220.0),
            bed_y_mm: profile.bounds.bed_y_mm.unwrap_or(220.0),
            bed_radius_mm: profile.bounds.bed_radius_mm.unwrap_or(110.0),
            max_z_mm: profile.bounds.max_z_mm,
            max_speed_xy_mm_s: profile.motion.max_speed_xy_mm_s,
            max_speed_z_mm_s: profile.motion.max_speed_z_mm_s,
            max_print_speed_mm_s: profile.motion.max_print_speed_mm_s,
            travel_speed_mm_s: profile.motion.travel_speed_mm_s,
            max_accel_mm_s2: profile.motion.max_accel_mm_s2,
            gantry_clearance_mm: profile.motion.gantry_clearance_mm,
            use_adaptive_pa: profile.extruder.pressure_advance.is_enabled(),
            pa_outer_wall: profile
                .extruder
                .pressure_advance
                .outer_wall
                .unwrap_or(0.035),
            pa_inner_wall: profile
                .extruder
                .pressure_advance
                .inner_wall
                .unwrap_or(0.045),
            pa_infill: profile.extruder.pressure_advance.infill.unwrap_or(0.055),
            pa_overhang: profile.extruder.pressure_advance.overhang.unwrap_or(0.025),
            pa_first_layer: profile
                .extruder
                .pressure_advance
                .first_layer
                .unwrap_or(0.030),
            pa_smooth_time_s: profile
                .extruder
                .pressure_advance
                .smooth_time_s
                .unwrap_or(0.040),
            use_per_feature_accel: profile.motion.accel.outer_wall_mm_s2.is_some()
                || profile.motion.accel.inner_wall_mm_s2.is_some()
                || profile.motion.accel.infill_mm_s2.is_some()
                || profile.motion.accel.first_layer_mm_s2.is_some()
                || profile.motion.accel.overhang_mm_s2.is_some(),
            accel_outer_wall_mm_s2: profile.motion.accel.outer_wall_mm_s2.unwrap_or(
                (profile.motion.max_accel_mm_s2 * 0.5).clamp(50.0, profile.motion.max_accel_mm_s2),
            ),
            accel_inner_wall_mm_s2: profile.motion.accel.inner_wall_mm_s2.unwrap_or(
                (profile.motion.max_accel_mm_s2 * 0.75).clamp(50.0, profile.motion.max_accel_mm_s2),
            ),
            accel_infill_mm_s2: profile
                .motion
                .accel
                .infill_mm_s2
                .unwrap_or(profile.motion.max_accel_mm_s2),
            accel_first_layer_mm_s2: profile.motion.accel.first_layer_mm_s2.unwrap_or(
                (profile.motion.max_accel_mm_s2 * 0.35).clamp(50.0, profile.motion.max_accel_mm_s2),
            ),
            accel_overhang_mm_s2: profile.motion.accel.overhang_mm_s2.unwrap_or(
                (profile.motion.max_accel_mm_s2 * 0.4).clamp(50.0, profile.motion.max_accel_mm_s2),
            ),
            arc_fitting_enabled: profile.motion.arc_fitting.enabled,
            arc_chordal_tolerance_mm: profile.motion.arc_fitting.chordal_tolerance_mm,
            zhop_type,
            zhop_height_mm,
            zhop_spiral_radius_mm,
            quantize_to_leadscrew,
            leadscrew_step_mm,
            probe_type: profile.probe.probe_type.clone(),
            adaptive_mesh: profile.probe.adaptive_mesh,
            mesh_in_gcode: profile.probe.mesh_in_gcode,
            adaptive_margin_mm: profile.probe.adaptive_margin_mm,
            power_device: profile
                .network
                .as_ref()
                .and_then(|n| n.power_device.clone())
                .unwrap_or_default(),
            max_volumetric_flow_mm3_s: profile.extruder.max_volumetric_flow_mm3_s,
            base_retract_mm: profile.extruder.base_retract_mm,
            cooling_type: profile.cooling.cooling_type.clone(),
            min_spin_floor_pct: profile.cooling.min_spin_floor_pct,
            max_power_cap_pct: profile.cooling.max_power_cap_pct,
            overhang_boost_pct: profile.cooling.overhang_boost_pct,
            fan_lead_time_ms: profile.cooling.fan_lead_time_ms,
            min_layer_time_s: profile.cooling.min_layer_time_s,
            min_print_speed_mm_s: profile.cooling.min_print_speed_mm_s,
            has_network,
            network_protocol,
            network_host,
            network_port,
            wake_on_upload,
            auto_start_print,
            start_gcode: profile.gcode.start.clone(),
            end_gcode: profile.gcode.end.clone(),
            pause_gcode: profile.gcode.pause.clone(),
            filament_change_gcode: profile.gcode.filament_change.clone(),
            save_as_name: format!("{} Custom", profile.machine.name),
            save_as_open: false,
            dirty: false,
        }
    }
}

// One TOML writer for the whole app: the core owns the comment-preserving upsert.
pub use slicebear_core::config::upsert_toml_key;

/// Encode multiline G-code as a valid TOML string, using a literal block when safe.
fn toml_gcode_value(value: &str) -> String {
    let normalized = value.replace("\r\n", "\n").replace('\r', "\n");
    let trimmed = normalized.trim_matches('\n');
    if !trimmed.contains('\n') {
        let escaped = trimmed
            .replace('\\', "\\\\")
            .replace('"', "\\\"")
            .replace('\t', "\\t");
        return format!("\"{escaped}\"");
    }
    if !trimmed.contains("'''") {
        format!("'''\n{trimmed}'''")
    } else {
        let escaped = trimmed
            .replace('\\', "\\\\")
            .replace("\"\"\"", "\\\"\\\"\\\"");
        format!("\"\"\"\n{escaped}\"\"\"")
    }
}

pub fn save_print_edits_to_machine(
    config_dir: &Path,
    machine_id: &str,
    edits: &PrintEdits,
    adaptive: bool,
    supports: bool,
    stage5: &Stage5Settings<'_>,
) -> Result<(), String> {
    let path = config_dir.join(format!("{machine_id}.toml"));
    let mut text = std::fs::read_to_string(&path)
        .map_err(|e| format!("Cannot read {}: {e}", path.display()))?;

    text = upsert_toml_key(
        &text,
        "print",
        "layer_height_mm",
        &format!("{:.3}", edits.layer_height_mm),
    );
    text = upsert_toml_key(&text, "print", "perimeters", &edits.perimeters.to_string());
    text = upsert_toml_key(
        &text,
        "print",
        "infill_density_pct",
        &format!("{:.1}", edits.infill_density_pct.clamp(0.0, 100.0)),
    );
    text = upsert_toml_key(
        &text,
        "print",
        "infill_pattern",
        &format!("\"{}\"", infill_pattern_key(edits.infill_pattern)),
    );
    text = upsert_toml_key(
        &text,
        "print",
        "top_solid_layers",
        &edits.top_solid_layers.to_string(),
    );
    text = upsert_toml_key(
        &text,
        "print",
        "bottom_solid_layers",
        &edits.bottom_solid_layers.to_string(),
    );
    text = upsert_toml_key(
        &text,
        "print",
        "infill_overlap_pct",
        &format!("{:.1}", edits.infill_overlap_pct),
    );
    text = upsert_toml_key(
        &text,
        "print",
        "skirt_loops",
        &edits.skirt_loops.to_string(),
    );
    text = upsert_toml_key(
        &text,
        "print",
        "skirt_distance_mm",
        &format!("{:.1}", edits.skirt_distance_mm),
    );
    text = upsert_toml_key(
        &text,
        "print",
        "brim_type",
        &format!(
            "\"{}\"",
            if edits.brim_type == "mouse_ears" {
                "mouse_ears"
            } else {
                "full"
            }
        ),
    );
    text = upsert_toml_key(
        &text,
        "print",
        "mouse_ear_radius_mm",
        &format!("{:.1}", edits.mouse_ear_radius_mm.clamp(2.0, 25.0)),
    );
    text = upsert_toml_key(
        &text,
        "print",
        "draft_shield",
        if edits.draft_shield { "true" } else { "false" },
    );
    for (key, value) in [
        ("outer_wall_width_mm", edits.outer_wall_width_mm),
        ("inner_wall_width_mm", edits.inner_wall_width_mm),
        ("infill_width_mm", edits.infill_width_mm),
        ("top_surface_width_mm", edits.top_surface_width_mm),
    ] {
        if value > 0.0 {
            text = upsert_toml_key(&text, "print", key, &format!("{value:.3}"));
        }
    }
    text = upsert_toml_key(
        &text,
        "print",
        "support_style",
        &format!(
            "\"{}\"",
            if edits.support_style == "snug" {
                "snug"
            } else {
                "tree"
            }
        ),
    );
    text = upsert_toml_key(
        &text,
        "print",
        "ironing",
        if edits.ironing { "true" } else { "false" },
    );
    text = upsert_toml_key(
        &text,
        "print",
        "fuzzy_skin_thickness_mm",
        &format!("{:.2}", edits.fuzzy_skin_thickness_mm.clamp(0.0, 1.5)),
    );
    text = upsert_toml_key(
        &text,
        "print",
        "fuzzy_skin_point_dist_mm",
        &format!("{:.2}", edits.fuzzy_skin_point_dist_mm.clamp(0.1, 5.0)),
    );
    text = upsert_toml_key(
        &text,
        "print",
        "fuzzy_skin_seed",
        &edits.fuzzy_skin_seed.to_string(),
    );
    text = upsert_toml_key(
        &text,
        "print",
        "gradual_infill_steps",
        &edits.gradual_infill_steps.min(8).to_string(),
    );
    text = upsert_toml_key(
        &text,
        "print",
        "gradual_infill_step_height_mm",
        &format!(
            "{:.2}",
            edits.gradual_infill_step_height_mm.clamp(0.2, 20.0)
        ),
    );
    text = upsert_toml_key(
        &text,
        "print",
        "bridge_flow_ratio",
        &format!("{:.3}", edits.bridge_flow_ratio.clamp(0.5, 1.5)),
    );
    text = upsert_toml_key(
        &text,
        "print",
        "sequential",
        if edits.sequential { "true" } else { "false" },
    );
    text = upsert_toml_key(
        &text,
        "print",
        "adaptive_layer_height",
        if adaptive { "true" } else { "false" },
    );
    text = upsert_toml_key(
        &text,
        "print",
        "wall_ordering",
        &format!("\"{}\"", stage5.wall_ordering),
    );
    text = upsert_toml_key(
        &text,
        "print",
        "perimeter_engine",
        &format!("\"{}\"", stage5.perimeter_engine),
    );
    text = upsert_toml_key(
        &text,
        "print",
        "reverse_on_odd_overhangs",
        if stage5.reverse_on_odd_overhangs {
            "true"
        } else {
            "false"
        },
    );
    text = upsert_toml_key(
        &text,
        "print",
        "tree_supports",
        if supports { "true" } else { "false" },
    );
    text = upsert_toml_key(
        &text,
        "print",
        "tree_branch_spacing_mm",
        &format!("{:.2}", edits.support_branch_spacing_mm),
    );
    text = upsert_toml_key(
        &text,
        "print",
        "tree_trunk_diameter_mm",
        &format!("{:.2}", edits.support_trunk_diameter_mm),
    );
    text = upsert_toml_key(
        &text,
        "print",
        "tree_max_tip_drift_mm",
        &format!("{:.2}", edits.support_max_tip_drift_mm),
    );
    text = upsert_toml_key(
        &text,
        "print",
        "tree_clearance_mm",
        &format!("{:.2}", edits.support_clearance_mm),
    );
    text = upsert_toml_key(
        &text,
        "print",
        "tree_build_plate_only",
        if edits.support_build_plate_only {
            "true"
        } else {
            "false"
        },
    );
    text = upsert_toml_key(
        &text,
        "print",
        "tree_min_overhang_area_mm2",
        &format!(
            "{:.1}",
            edits.support_min_overhang_area_mm2.clamp(0.0, 500.0)
        ),
    );
    text = upsert_toml_key(
        &text,
        "print",
        "critical_overhang_deg",
        &format!("{:.1}", edits.critical_overhang_deg),
    );
    text = upsert_toml_key(
        &text,
        "speeds",
        "perimeter_mm_s",
        &format!("{:.1}", edits.perimeter_mm_s),
    );
    text = upsert_toml_key(
        &text,
        "speeds",
        "external_perimeter_mm_s",
        &format!(
            "{:.1}",
            edits.external_perimeter_mm_s.min(edits.perimeter_mm_s)
        ),
    );
    text = upsert_toml_key(
        &text,
        "speeds",
        "infill_mm_s",
        &format!("{:.1}", edits.infill_mm_s),
    );
    text = upsert_toml_key(
        &text,
        "speeds",
        "solid_infill_mm_s",
        &format!("{:.1}", edits.solid_infill_mm_s),
    );
    text = upsert_toml_key(
        &text,
        "speeds",
        "first_layer_mm_s",
        &format!("{:.1}", edits.first_layer_mm_s),
    );
    text = upsert_toml_key(
        &text,
        "speeds",
        "small_perimeter_radius_mm",
        &format!("{:.1}", edits.small_perimeter_radius_mm.clamp(0.0, 50.0)),
    );
    text = upsert_toml_key(
        &text,
        "speeds",
        "small_perimeter_mm_s",
        &format!("{:.1}", edits.small_perimeter_mm_s.clamp(1.0, 200.0)),
    );
    text = upsert_toml_key(
        &text,
        "speeds",
        "overhang_slowdown_enabled",
        if edits.overhang_slowdown_enabled {
            "true"
        } else {
            "false"
        },
    );
    for (key, val) in [
        ("overhang_10_pct_mm_s", edits.overhang_10_pct_mm_s),
        ("overhang_25_pct_mm_s", edits.overhang_25_pct_mm_s),
        ("overhang_50_pct_mm_s", edits.overhang_50_pct_mm_s),
        ("overhang_75_pct_mm_s", edits.overhang_75_pct_mm_s),
    ] {
        text = upsert_toml_key(
            &text,
            "speeds",
            key,
            &format!("{:.1}", val.clamp(1.0, 200.0)),
        );
    }
    text = upsert_toml_key(
        &text,
        "print",
        "xy_hole_compensation_mm",
        &format!("{:.2}", edits.xy_hole_compensation_mm.clamp(-1.0, 1.0)),
    );
    text = upsert_toml_key(
        &text,
        "print",
        "xy_contour_compensation_mm",
        &format!("{:.2}", edits.xy_contour_compensation_mm.clamp(-1.0, 1.0)),
    );
    text = upsert_toml_key(
        &text,
        "print",
        "elephant_foot_compensation_mm",
        &format!("{:.2}", edits.elephant_foot_compensation_mm.clamp(0.0, 1.0)),
    );
    text = upsert_toml_key(
        &text,
        "print",
        "extra_perimeters_on_overhangs",
        if edits.extra_perimeters_on_overhangs {
            "true"
        } else {
            "false"
        },
    );
    text = upsert_toml_key(
        &text,
        "extruder",
        "retract_speed_mm_s",
        &format!("{:.1}", edits.retract_speed_mm_s),
    );
    text = upsert_toml_key(
        &text,
        "extruder",
        "retract_min_travel_mm",
        &format!("{:.2}", edits.retract_min_travel_mm),
    );
    text = upsert_toml_key(
        &text,
        "extruder",
        "retract_on_crossing_only",
        if edits.retract_on_crossing_only {
            "true"
        } else {
            "false"
        },
    );

    text = upsert_toml_key(
        &text,
        "cooling",
        "overhang_boost_enabled",
        if edits.overhang_cooling {
            "true"
        } else {
            "false"
        },
    );

    text = upsert_toml_key(
        &text,
        "seam",
        "enabled",
        if stage5.scarf_seams { "true" } else { "false" },
    );
    text = upsert_toml_key(
        &text,
        "seam",
        "position",
        &format!("\"{}\"", stage5.seam_position),
    );
    text = upsert_toml_key(
        &text,
        "seam",
        "scarf_length_mm",
        &format!("{:.1}", stage5.scarf_length_mm),
    );
    text = upsert_toml_key(
        &text,
        "seam",
        "scarf_steps",
        &stage5.scarf_steps.to_string(),
    );

    std::fs::write(&path, text).map_err(|e| format!("Cannot write {}: {e}", path.display()))
}

/// Save material-scoped print settings into `[print.materials.<material_id>]` without
/// modifying the printer's global `[print]` or `[speeds]` tables.
pub fn save_print_edits_to_material(
    config_dir: &Path,
    machine_id: &str,
    material_id: &str,
    edits: &PrintEdits,
) -> Result<(), String> {
    let path = config_dir.join(format!("{machine_id}.toml"));
    let mut text = std::fs::read_to_string(&path)
        .map_err(|e| format!("Cannot read {}: {e}", path.display()))?;
    let section = format!("print.materials.{material_id}");
    text = upsert_toml_key(
        &text,
        &section,
        "layer_height_mm",
        &format!("{:.3}", edits.layer_height_mm),
    );
    text = upsert_toml_key(
        &text,
        &section,
        "top_solid_layers",
        &edits.top_solid_layers.to_string(),
    );
    text = upsert_toml_key(
        &text,
        &section,
        "bottom_solid_layers",
        &edits.bottom_solid_layers.to_string(),
    );
    text = upsert_toml_key(&text, &section, "perimeters", &edits.perimeters.to_string());
    text = upsert_toml_key(
        &text,
        &section,
        "infill_density_pct",
        &format!("{:.1}", edits.infill_density_pct.clamp(0.0, 100.0)),
    );
    text = upsert_toml_key(
        &text,
        &section,
        "infill_pattern",
        &format!("\"{}\"", infill_pattern_key(edits.infill_pattern)),
    );
    text = upsert_toml_key(
        &text,
        &section,
        "infill_overlap_pct",
        &format!("{:.1}", edits.infill_overlap_pct.clamp(0.0, 90.0)),
    );
    text = upsert_toml_key(
        &text,
        &section,
        "perimeter_mm_s",
        &format!("{:.1}", edits.perimeter_mm_s),
    );
    text = upsert_toml_key(
        &text,
        &section,
        "external_perimeter_mm_s",
        &format!(
            "{:.1}",
            edits.external_perimeter_mm_s.min(edits.perimeter_mm_s)
        ),
    );
    text = upsert_toml_key(
        &text,
        &section,
        "infill_mm_s",
        &format!("{:.1}", edits.infill_mm_s),
    );
    text = upsert_toml_key(
        &text,
        &section,
        "solid_infill_mm_s",
        &format!("{:.1}", edits.solid_infill_mm_s),
    );
    text = upsert_toml_key(
        &text,
        &section,
        "first_layer_mm_s",
        &format!("{:.1}", edits.first_layer_mm_s),
    );
    text = upsert_toml_key(
        &text,
        &section,
        "retract_on_crossing_only",
        if edits.retract_on_crossing_only {
            "true"
        } else {
            "false"
        },
    );
    let profile: MachineProfile =
        toml::from_str(&text).map_err(|e| format!("Invalid machine profile: {e}"))?;
    slicebear_core::Machine::new(profile).map_err(|e| format!("Invalid machine profile: {e}"))?;
    let tmp = path.with_extension("toml.tmp");
    std::fs::write(&tmp, &text).map_err(|e| format!("Cannot write {}: {e}", tmp.display()))?;
    std::fs::rename(&tmp, &path).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        format!("Cannot write {}: {e}", path.display())
    })
}

pub fn save_filament_edits(
    config_dir: &Path,
    material_id: &str,
    machine_id: &str,
    edits: &FilamentEdits,
) -> Result<(), String> {
    let path = config_dir.join("materials.toml");
    let mut text = std::fs::read_to_string(&path)
        .map_err(|e| format!("Cannot read {}: {e}", path.display()))?;
    let override_section = format!("materials.{material_id}.overrides.{machine_id}");
    let base_section = format!("materials.{material_id}");
    // The polymer belongs to the filament, not to one machine. It always goes into the base
    // table: an override does not accept a polymer key, so a file with one there would fail
    // to load.
    text = upsert_toml_key(
        &text,
        &base_section,
        "polymer",
        &format!("\"{}\"", edits.polymer),
    );
    let section = if text.contains(&format!("[{override_section}]")) {
        override_section
    } else {
        base_section
    };

    text = upsert_toml_key(
        &text,
        &section,
        "nozzle_temp_c",
        &edits.nozzle_temp_c.to_string(),
    );
    text = upsert_toml_key(
        &text,
        &section,
        "first_layer_nozzle_temp_c",
        &edits.first_layer_nozzle_temp_c.to_string(),
    );
    text = upsert_toml_key(&text, &section, "bed_temp_c", &edits.bed_temp_c.to_string());
    text = upsert_toml_key(
        &text,
        &section,
        "first_layer_bed_temp_c",
        &edits.first_layer_bed_temp_c.to_string(),
    );
    text = upsert_toml_key(
        &text,
        &section,
        "max_volumetric_flow_mm3_s",
        &format!("{:.1}", edits.max_volumetric_flow_mm3_s),
    );
    text = upsert_toml_key(
        &text,
        &section,
        "fan_min_pct",
        &edits.fan_min_pct.to_string(),
    );
    text = upsert_toml_key(
        &text,
        &section,
        "fan_max_pct",
        &edits.fan_max_pct.to_string(),
    );
    text = upsert_toml_key(
        &text,
        &section,
        "bridge_fan_pct",
        &edits.bridge_fan_pct.to_string(),
    );
    text = upsert_toml_key(
        &text,
        &section,
        "disable_fan_first_layers",
        &edits.disable_fan_first_layers.to_string(),
    );
    text = upsert_toml_key(
        &text,
        &section,
        "full_fan_speed_layer",
        &edits.full_fan_speed_layer.to_string(),
    );
    text = upsert_toml_key(
        &text,
        &section,
        "retract_multiplier",
        &format!("{:.2}", edits.retract_multiplier),
    );
    text = upsert_toml_key(
        &text,
        &section,
        "avoid_crossing_perimeters",
        if edits.avoid_crossing_perimeters {
            "true"
        } else {
            "false"
        },
    );
    text = upsert_toml_key(
        &text,
        &section,
        "auto_brim_mm",
        &format!("{:.1}", edits.auto_brim_mm),
    );
    text = upsert_toml_key(
        &text,
        &section,
        "first_layer_z_offset_mm",
        &format!("{:.3}", edits.first_layer_z_offset_mm.clamp(-0.2, 0.2)),
    );
    text = upsert_toml_key(
        &text,
        &section,
        "flow_ratio",
        &format!("{:.3}", edits.flow_ratio.clamp(0.5, 1.5)),
    );
    text = upsert_toml_key(
        &text,
        &section,
        "first_layer_flow_ratio",
        &format!("{:.3}", edits.first_layer_flow_ratio.clamp(0.5, 1.5)),
    );
    if edits.use_retract_override {
        text = upsert_toml_key(
            &text,
            &section,
            "retract_override_mm",
            &format!("{:.2}", edits.retract_override_mm.clamp(0.0, 5.0)),
        );
    }
    if edits.use_linear_advance {
        text = upsert_toml_key(
            &text,
            &section,
            "linear_advance_k",
            &format!("{:.3}", edits.linear_advance_k.clamp(0.0, 2.0)),
        );
    }
    text = upsert_toml_key(
        &text,
        &section,
        "support_z_gap_mm",
        &format!("{:.2}", edits.support_z_gap_mm),
    );
    text = upsert_toml_key(
        &text,
        &section,
        "support_interface_layers",
        &edits.support_interface_layers.to_string(),
    );
    text = upsert_toml_key(
        &text,
        &section,
        "support_interface_spacing_mm",
        &format!("{:.2}", edits.support_interface_spacing_mm),
    );
    text = upsert_toml_key(
        &text,
        &section,
        "aux_fan_pct",
        &format!("{:.1}", edits.aux_fan_pct.clamp(0.0, 100.0)),
    );
    text = upsert_toml_key(
        &text,
        &section,
        "exhaust_fan_pct",
        &format!("{:.1}", edits.exhaust_fan_pct.clamp(0.0, 100.0)),
    );
    text = upsert_toml_key(
        &text,
        &section,
        "end_exhaust_fan_pct",
        &format!("{:.1}", edits.end_exhaust_fan_pct.clamp(0.0, 100.0)),
    );
    text = upsert_toml_key(
        &text,
        &section,
        "chamber_temp_c",
        &format!("{:.1}", edits.chamber_temp_c.clamp(0.0, 90.0)),
    );
    text = upsert_toml_key(
        &text,
        &section,
        "heat_soak_min",
        &format!("{:.1}", edits.heat_soak_min.clamp(0.0, 60.0)),
    );
    text = upsert_toml_key(
        &text,
        &section,
        "shrinkage_xy_pct",
        &format!("{:.2}", edits.shrinkage_xy_pct.clamp(0.0, 5.0)),
    );

    std::fs::write(&path, text).map_err(|e| format!("Cannot write {}: {e}", path.display()))
}

pub fn save_printer_edits(
    config_dir: &Path,
    source_machine_id: &str,
    target_machine_id: &str,
    edits: &PrinterEdits,
) -> Result<(), String> {
    let source_path = config_dir.join(format!("{source_machine_id}.toml"));
    let target_path = config_dir.join(format!("{target_machine_id}.toml"));
    let mut text = std::fs::read_to_string(&source_path)
        .map_err(|e| format!("Cannot read {}: {e}", source_path.display()))?;

    text = upsert_toml_key(&text, "machine", "id", &format!("\"{target_machine_id}\""));
    text = upsert_toml_key(
        &text,
        "machine",
        "name",
        &format!("\"{}\"", edits.name.trim()),
    );
    text = upsert_toml_key(
        &text,
        "machine",
        "nozzle_diameter_mm",
        &format!("{:.2}", edits.nozzle_diameter_mm),
    );
    text = upsert_toml_key(
        &text,
        "machine",
        "filament_diameter_mm",
        &format!("{:.2}", edits.filament_diameter_mm.clamp(0.5, 5.0)),
    );
    text = upsert_toml_key(
        &text,
        "machine",
        "extrusion_width_mm",
        &format!("{:.2}", edits.extrusion_width_mm),
    );
    text = upsert_toml_key(
        &text,
        "machine",
        "first_layer_extrusion_width_mm",
        &format!("{:.3}", edits.first_layer_extrusion_width_mm),
    );
    text = upsert_toml_key(
        &text,
        "machine",
        "first_layer_height_mm",
        &format!("{:.2}", edits.first_layer_height_mm),
    );
    text = upsert_toml_key(
        &text,
        "machine",
        "min_layer_height_mm",
        &format!("{:.2}", edits.min_layer_height_mm),
    );
    text = upsert_toml_key(
        &text,
        "machine",
        "max_layer_height_mm",
        &format!("{:.2}", edits.max_layer_height_mm),
    );
    if edits.bed_shape == "delta_cone" {
        text = upsert_toml_key(
            &text,
            "bounds",
            "bed_radius_mm",
            &format!("{:.1}", edits.bed_radius_mm.clamp(10.0, 1000.0)),
        );
    } else {
        text = upsert_toml_key(
            &text,
            "bounds",
            "bed_x_mm",
            &format!("{:.1}", edits.bed_x_mm.clamp(20.0, 2000.0)),
        );
        text = upsert_toml_key(
            &text,
            "bounds",
            "bed_y_mm",
            &format!("{:.1}", edits.bed_y_mm.clamp(20.0, 2000.0)),
        );
    }
    text = upsert_toml_key(
        &text,
        "bounds",
        "max_z_mm",
        &format!("{:.1}", edits.max_z_mm.clamp(10.0, 2000.0)),
    );

    text = upsert_toml_key(
        &text,
        "motion",
        "max_speed_xy_mm_s",
        &format!("{:.1}", edits.max_speed_xy_mm_s),
    );
    text = upsert_toml_key(
        &text,
        "motion",
        "max_speed_z_mm_s",
        &format!("{:.1}", edits.max_speed_z_mm_s),
    );
    text = upsert_toml_key(
        &text,
        "motion",
        "max_print_speed_mm_s",
        &format!("{:.1}", edits.max_print_speed_mm_s),
    );
    text = upsert_toml_key(
        &text,
        "motion",
        "travel_speed_mm_s",
        &format!("{:.1}", edits.travel_speed_mm_s),
    );
    text = upsert_toml_key(
        &text,
        "motion",
        "max_accel_mm_s2",
        &format!("{:.1}", edits.max_accel_mm_s2),
    );
    text = upsert_toml_key(
        &text,
        "motion",
        "gantry_clearance_mm",
        &format!("{:.2}", edits.gantry_clearance_mm.clamp(0.0, 1000.0)),
    );
    if edits.use_adaptive_pa {
        for (key, val) in [
            ("outer_wall", edits.pa_outer_wall),
            ("inner_wall", edits.pa_inner_wall),
            ("infill", edits.pa_infill),
            ("overhang", edits.pa_overhang),
            ("first_layer", edits.pa_first_layer),
        ] {
            text = upsert_toml_key(
                &text,
                "extruder.pressure_advance",
                key,
                &format!("{:.4}", val.clamp(0.0, 2.0)),
            );
        }
        text = upsert_toml_key(
            &text,
            "extruder.pressure_advance",
            "smooth_time_s",
            &format!("{:.3}", edits.pa_smooth_time_s.clamp(0.005, 0.2)),
        );
    }
    if edits.use_per_feature_accel {
        let cap = edits.max_accel_mm_s2.max(50.0);
        for (key, val) in [
            ("outer_wall_mm_s2", edits.accel_outer_wall_mm_s2),
            ("inner_wall_mm_s2", edits.accel_inner_wall_mm_s2),
            ("infill_mm_s2", edits.accel_infill_mm_s2),
            ("first_layer_mm_s2", edits.accel_first_layer_mm_s2),
            ("overhang_mm_s2", edits.accel_overhang_mm_s2),
        ] {
            text = upsert_toml_key(
                &text,
                "motion.accel",
                key,
                &format!("{:.0}", val.clamp(50.0, cap)),
            );
        }
    }

    text = upsert_toml_key(
        &text,
        "motion.arc_fitting",
        "enabled",
        if edits.arc_fitting_enabled {
            "true"
        } else {
            "false"
        },
    );
    text = upsert_toml_key(
        &text,
        "motion.arc_fitting",
        "chordal_tolerance_mm",
        &format!("{:.4}", edits.arc_chordal_tolerance_mm),
    );

    if text.contains("[motion.zhop]") {
        text = upsert_toml_key(
            &text,
            "motion.zhop",
            "type",
            &format!("\"{}\"", edits.zhop_type),
        );
        text = upsert_toml_key(
            &text,
            "motion.zhop",
            "height_mm",
            &format!("{:.2}", edits.zhop_height_mm),
        );
        text = upsert_toml_key(
            &text,
            "motion.zhop",
            "spiral_radius_mm",
            &format!("{:.2}", edits.zhop_spiral_radius_mm.clamp(0.1, 5.0)),
        );
        text = upsert_toml_key(
            &text,
            "motion.zhop",
            "quantize_to_leadscrew",
            if edits.quantize_to_leadscrew {
                "true"
            } else {
                "false"
            },
        );
        text = upsert_toml_key(
            &text,
            "motion.zhop",
            "leadscrew_step_mm",
            &format!("{:.3}", edits.leadscrew_step_mm.clamp(0.001, 1.0)),
        );
    }

    text = upsert_toml_key(
        &text,
        "extruder",
        "max_volumetric_flow_mm3_s",
        &format!("{:.1}", edits.max_volumetric_flow_mm3_s),
    );
    text = upsert_toml_key(
        &text,
        "extruder",
        "base_retract_mm",
        &format!("{:.2}", edits.base_retract_mm),
    );
    let cooling_type = if edits.cooling_type.trim().is_empty() {
        "radial"
    } else {
        edits.cooling_type.trim()
    };
    let max_cap = edits.max_power_cap_pct.clamp(1.0, 100.0);
    let min_floor = edits
        .min_spin_floor_pct
        .clamp(0.0, (max_cap - 1.0).max(0.0));
    text = upsert_toml_key(&text, "cooling", "type", &format!("\"{cooling_type}\""));
    text = upsert_toml_key(
        &text,
        "cooling",
        "min_spin_floor_pct",
        &format!("{:.1}", min_floor),
    );
    text = upsert_toml_key(
        &text,
        "cooling",
        "max_power_cap_pct",
        &format!("{:.1}", max_cap),
    );
    text = upsert_toml_key(
        &text,
        "cooling",
        "overhang_boost_pct",
        &format!("{:.1}", edits.overhang_boost_pct.clamp(0.0, 100.0)),
    );
    text = upsert_toml_key(
        &text,
        "cooling",
        "fan_lead_time_ms",
        &format!("{:.0}", edits.fan_lead_time_ms.clamp(0.0, 2000.0)),
    );
    text = upsert_toml_key(
        &text,
        "cooling",
        "min_layer_time_s",
        &format!("{:.1}", edits.min_layer_time_s.clamp(0.0, 120.0)),
    );
    text = upsert_toml_key(
        &text,
        "cooling",
        "min_print_speed_mm_s",
        &format!("{:.1}", edits.min_print_speed_mm_s.clamp(1.0, 100.0)),
    );
    let probe_type = match edits.probe_type.as_str() {
        "bltouch" | "eddy" | "load_cell" => edits.probe_type.as_str(),
        _ => "none",
    };
    let mesh_in_gcode = edits.mesh_in_gcode && probe_type != "none";
    text = upsert_toml_key(&text, "probe", "type", &format!("\"{probe_type}\""));
    text = upsert_toml_key(
        &text,
        "probe",
        "adaptive_mesh",
        if edits.adaptive_mesh { "true" } else { "false" },
    );
    text = upsert_toml_key(
        &text,
        "probe",
        "mesh_in_gcode",
        if mesh_in_gcode { "true" } else { "false" },
    );
    text = upsert_toml_key(
        &text,
        "probe",
        "adaptive_margin_mm",
        &format!("{:.1}", edits.adaptive_margin_mm.clamp(0.0, 50.0)),
    );

    if edits.has_network {
        if !edits.power_device.trim().is_empty() {
            text = upsert_toml_key(
                &text,
                "network",
                "power_device",
                &format!("\"{}\"", edits.power_device.trim()),
            );
        }
        if !edits.network_host.trim().is_empty() {
            text = upsert_toml_key(
                &text,
                "network",
                "host",
                &format!("\"{}\"", edits.network_host.trim()),
            );
            text = upsert_toml_key(&text, "network", "port", &edits.network_port.to_string());
        }
        text = upsert_toml_key(
            &text,
            "network",
            "wake_on_upload",
            if edits.wake_on_upload {
                "true"
            } else {
                "false"
            },
        );
        text = upsert_toml_key(
            &text,
            "network",
            "auto_start_print",
            if edits.auto_start_print {
                "true"
            } else {
                "false"
            },
        );
    }

    text = upsert_toml_key(
        &text,
        "gcode",
        "start",
        &toml_gcode_value(&edits.start_gcode),
    );
    text = upsert_toml_key(&text, "gcode", "end", &toml_gcode_value(&edits.end_gcode));
    text = upsert_toml_key(
        &text,
        "gcode",
        "pause",
        &toml_gcode_value(&edits.pause_gcode),
    );
    text = upsert_toml_key(
        &text,
        "gcode",
        "filament_change",
        &toml_gcode_value(&edits.filament_change_gcode),
    );

    // Validate before writing so a bad value never corrupts a machine profile.
    let profile = toml::from_str::<MachineProfile>(&text)
        .map_err(|e| format!("Invalid machine profile: {e}"))?;
    profile
        .validate()
        .map_err(|e| format!("Invalid machine profile: {e}"))?;
    std::fs::write(&target_path, text)
        .map_err(|e| format!("Cannot write {}: {e}", target_path.display()))
}

pub fn sanitize_profile_id(name: &str) -> String {
    let mut id = String::new();
    let mut last_dash = false;
    for ch in name.trim().chars() {
        if ch.is_ascii_alphanumeric() {
            id.push(ch.to_ascii_lowercase());
            last_dash = false;
        } else if !last_dash && !id.is_empty() {
            id.push('-');
            last_dash = true;
        }
    }
    id.trim_matches('-').to_string()
}

pub fn infill_pattern_label(pattern: InfillPattern) -> &'static str {
    match pattern {
        InfillPattern::Auto => "Auto (material default)",
        InfillPattern::Rectilinear => "Rectilinear",
        InfillPattern::Grid => "Grid",
        InfillPattern::CrossHatch => "Cross-hatch",
        InfillPattern::Gyroid => "Gyroid",
        InfillPattern::AdaptiveCubic => "Adaptive cubic",
        InfillPattern::Lightning => "Lightning",
    }
}

pub fn infill_pattern_key(pattern: InfillPattern) -> &'static str {
    match pattern {
        InfillPattern::Auto => "auto",
        InfillPattern::Rectilinear => "rectilinear",
        InfillPattern::Grid => "grid",
        InfillPattern::CrossHatch => "cross-hatch",
        InfillPattern::Gyroid => "gyroid",
        InfillPattern::AdaptiveCubic => "adaptive-cubic",
        InfillPattern::Lightning => "lightning",
    }
}

/// Case-insensitive row filter for the settings pages.
///
/// The query is kept in egui's temporary store, keyed per page, so the pages need no
/// extra field on the application state.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SettingsSearch {
    query: String,
    /// Labels drawn in the current card's basic pass. The advanced pass skips them, so a
    /// row appears exactly once: in the basic view, or in the fold, never both.
    basics: std::cell::RefCell<Vec<String>>,
    advanced_pass: std::cell::Cell<bool>,
}

impl SettingsSearch {
    fn key(page: &str) -> egui::Id {
        egui::Id::new(("settings-search", page))
    }

    pub fn load(ctx: &egui::Context, page: &str) -> Self {
        let query = ctx
            .data(|data| data.get_temp::<String>(Self::key(page)))
            .unwrap_or_default();
        Self {
            query,
            ..Self::default()
        }
    }

    /// Start a card: forget the labels the previous card drew.
    pub fn start_card(&self) {
        self.basics.borrow_mut().clear();
        self.advanced_pass.set(false);
    }

    /// The advanced pass is about to run for this card.
    pub fn begin_advanced(&self) {
        self.advanced_pass.set(true);
    }

    /// Row admission for one pass: the query must match, and a label already drawn in the
    /// basic pass is skipped in the advanced pass.
    pub fn row_hit(&self, label: &str) -> bool {
        if !self.hit(label) {
            return false;
        }
        if self.advanced_pass.get() {
            return !self.basics.borrow().iter().any(|drawn| drawn == label);
        }
        let mut basics = self.basics.borrow_mut();
        if !basics.iter().any(|drawn| drawn == label) {
            basics.push(label.to_string());
        }
        true
    }

    /// Draw the search box and keep its text for the next frame.
    pub fn ui(&mut self, ui: &mut egui::Ui, page: &str) {
        ui.horizontal(|ui| {
            ui.label(RichText::new("Search").small());
            ui.add(
                egui::TextEdit::singleline(&mut self.query)
                    .hint_text("Filter rows by name")
                    .desired_width(260.0),
            );
            if !self.query.is_empty() && ui.button("Clear").clicked() {
                self.query.clear();
            }
        });
        let query = self.query.clone();
        ui.ctx()
            .data_mut(|data| data.insert_temp(Self::key(page), query));
    }

    pub fn active(&self) -> bool {
        !self.query.trim().is_empty()
    }

    /// True when the row may be drawn: always without a query, otherwise only on a match.
    pub fn hit(&self, label: &str) -> bool {
        if !self.active() {
            return true;
        }
        label
            .to_lowercase()
            .contains(&self.query.trim().to_lowercase())
    }

    /// True when the card holds at least one matching row.
    pub fn card(&self, labels: &[&str]) -> bool {
        !self.active() || labels.iter().any(|label| self.hit(label))
    }
}

/// A settings card with a `Reset` button and an `Advanced` fold.
///
/// `body` runs twice: once with `advanced = false` for the basic rows, then inside the
/// `Advanced` fold with `advanced = true`. Rows filter themselves through [`SettingsSearch`],
/// and the fold opens by itself while a query is active so a match is never hidden.
pub fn settings_card(
    ui: &mut egui::Ui,
    palette: UiPalette,
    title: &str,
    labels: &[&str],
    search: &SettingsSearch,
    reset: &mut bool,
    mut body: impl FnMut(&mut egui::Ui, bool),
) {
    if !search.card(labels) {
        return;
    }
    egui::Frame::NONE
        .fill(palette.card_fill)
        .stroke(egui::Stroke::new(1.25_f32, palette.card_stroke))
        .corner_radius(8.0)
        .inner_margin(egui::Margin::symmetric(14, 12))
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width().min(1040.0));
            ui.horizontal(|ui| {
                ui.label(RichText::new(title).size(15.0).strong());
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui
                        .button("Reset")
                        .on_hover_text(format!("Restore the {title} rows from the loaded profile"))
                        .clicked()
                    {
                        *reset = true;
                    }
                });
            });
            ui.add_space(6.0);
            search.start_card();
            body(ui, false);
            search.begin_advanced();
            let mut header = egui::CollapsingHeader::new(RichText::new("Advanced").size(13.0))
                .id_salt(("settings-advanced", title))
                .default_open(false);
            if search.active() {
                header = header.open(Some(true));
            }
            header.show(ui, |ui| body(ui, true));
        });
    ui.add_space(10.0);
}

pub fn section_card(
    ui: &mut egui::Ui,
    palette: UiPalette,
    title: &str,
    body: impl FnOnce(&mut egui::Ui),
) {
    egui::Frame::NONE
        .fill(palette.card_fill)
        .stroke(egui::Stroke::new(1.25_f32, palette.card_stroke))
        .corner_radius(8.0)
        .inner_margin(egui::Margin::symmetric(14, 12))
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width().min(1040.0));
            ui.label(RichText::new(title).size(15.0).strong());
            ui.add_space(6.0);
            body(ui);
        });
    ui.add_space(10.0);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_search_matches_rows_case_insensitively() {
        let search = SettingsSearch {
            query: "FAN".to_string(),
            ..SettingsSearch::default()
        };
        assert!(search.active());
        assert!(search.hit("Min fan speed"));
        assert!(!search.hit("Nozzle temperature"));
        assert!(search.card(&["Nozzle temperature", "Min fan speed"]));
        assert!(!search.card(&["Nozzle temperature", "Bed temperature"]));
    }

    #[test]
    fn a_row_is_drawn_in_one_pass_only() {
        let search = SettingsSearch::default();
        search.start_card();
        assert!(search.row_hit("Layer height"), "a basic row shows");
        search.begin_advanced();
        assert!(
            !search.row_hit("Layer height"),
            "a basic row must not repeat inside the fold"
        );
        assert!(
            search.row_hit("Top solid layers"),
            "an advanced row still shows in the fold"
        );
        search.start_card();
        assert!(
            search.row_hit("Layer height"),
            "the next card starts with a clean list"
        );
    }

    #[test]
    fn a_search_reaches_both_the_basic_and_the_advanced_rows() {
        let search = SettingsSearch {
            query: "layer".to_string(),
            ..SettingsSearch::default()
        };
        search.start_card();
        assert!(search.row_hit("Layer height"));
        search.begin_advanced();
        assert!(search.row_hit("Top solid layers"));
        assert!(!search.row_hit("Branch spacing"));
    }

    #[test]
    fn an_empty_search_shows_every_row() {
        let search = SettingsSearch::default();
        assert!(!search.active());
        assert!(search.hit("anything at all"));
        assert!(search.card(&[]));
    }

    #[test]
    fn the_ui_overhang_default_matches_the_core() {
        assert_eq!(PrintEdits::default().critical_overhang_deg, 45.0);
    }

    #[test]
    fn the_ui_fuzzy_gradual_and_bridge_defaults_match_the_core() {
        let edits = PrintEdits::default();
        assert_eq!(edits.fuzzy_skin_thickness_mm, 0.0);
        assert_eq!(edits.fuzzy_skin_point_dist_mm, 0.8);
        assert_eq!(edits.fuzzy_skin_seed, 0);
        assert_eq!(edits.gradual_infill_steps, 0);
        assert_eq!(edits.gradual_infill_step_height_mm, 1.0);
        assert_eq!(edits.bridge_flow_ratio, 1.0);
    }

    fn profile_dir(name: &str, text: &str) -> std::path::PathBuf {
        let dir =
            std::env::temp_dir().join(format!("slicebear-pages-{}-{name}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("test.toml"), text).unwrap();
        dir
    }

    #[test]
    fn saving_filament_edits_keeps_the_polymer() {
        let dir =
            std::env::temp_dir().join(format!("slicebear-pages-polymer-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("materials.toml");
        std::fs::write(
            &path,
            r#"[materials.petg]
name = "PETG"
polymer = "petg"
nozzle_temp_c = 240
first_layer_nozzle_temp_c = 245
bed_temp_c = 75
first_layer_bed_temp_c = 75
max_volumetric_flow_mm3_s = 15.0
# docs/SPEC.md: PETG runs with no part fan.
fan_min_pct = 0
fan_max_pct = 0
bridge_fan_pct = 0
disable_fan_first_layers = 2
full_fan_speed_layer = 0
retract_multiplier = 1.15
avoid_crossing_perimeters = true
preferred_infill = "gyroid"
support_z_gap_mm = 0.25
support_interface_layers = 3
support_interface_spacing_mm = 0.50
auto_brim_mm = 0.0
first_layer_z_offset_mm = 0.04

[materials.petg.overrides.bearpole]
nozzle_temp_c = 245
"#,
        )
        .unwrap();

        let library = slicebear_core::config::load_materials(&path).unwrap();
        let mut edits = FilamentEdits::from_material(library.get("petg").unwrap(), "bearpole");
        assert_eq!(edits.polymer, "petg", "the editor starts from the file");

        // The user corrects the polymer; the save must keep it.
        edits.polymer = "abs_asa".to_string();
        save_filament_edits(&dir, "petg", "bearpole", &edits).unwrap();

        // The reload also proves the placement: an override rejects unknown keys, so a
        // polymer written into `[materials.petg.overrides.bearpole]` would fail here.
        let library = slicebear_core::config::load_materials(&path).unwrap();
        assert_eq!(
            library.get("petg").unwrap().polymer,
            slicebear_core::config::Polymer::AbsAsa
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn saving_print_edits_writes_the_stage5_settings_and_keeps_comments() {
        let dir = profile_dir(
            "stage5",
            "[print]\nwall_ordering = \"inner_outer\" # keep this note\nperimeters = 4\n",
        );
        let stage5 = Stage5Settings {
            wall_ordering: "inner_outer_inner",
            perimeter_engine: "arachne",
            reverse_on_odd_overhangs: true,
            scarf_seams: true,
            seam_position: "rear",
            scarf_length_mm: 16.0,
            scarf_steps: 20,
        };
        let edits = PrintEdits {
            xy_hole_compensation_mm: 0.25,
            xy_contour_compensation_mm: -0.15,
            elephant_foot_compensation_mm: 0.1,
            fuzzy_skin_thickness_mm: 0.25,
            fuzzy_skin_point_dist_mm: 0.6,
            fuzzy_skin_seed: 11,
            gradual_infill_steps: 3,
            gradual_infill_step_height_mm: 0.8,
            bridge_flow_ratio: 0.85,
            ..PrintEdits::default()
        };
        let saved = save_print_edits_to_machine(&dir, "test", &edits, true, true, &stage5)
            .and_then(|()| {
                std::fs::read_to_string(dir.join("test.toml")).map_err(|error| error.to_string())
            })
            .unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        let profile: toml::Value = toml::from_str(&saved).unwrap();
        assert_eq!(
            profile["print"]["wall_ordering"].as_str(),
            Some("inner_outer_inner")
        );
        assert_eq!(
            profile["print"]["perimeter_engine"].as_str(),
            Some("arachne")
        );
        assert_eq!(
            profile["print"]["reverse_on_odd_overhangs"].as_bool(),
            Some(true)
        );
        assert_eq!(profile["seam"]["enabled"].as_bool(), Some(true));
        assert_eq!(profile["seam"]["position"].as_str(), Some("rear"));
        assert_eq!(profile["seam"]["scarf_length_mm"].as_float(), Some(16.0));
        assert_eq!(profile["seam"]["scarf_steps"].as_integer(), Some(20));
        assert_eq!(
            profile["print"]["xy_hole_compensation_mm"].as_float(),
            Some(0.25)
        );
        assert_eq!(
            profile["print"]["xy_contour_compensation_mm"].as_float(),
            Some(-0.15)
        );
        assert_eq!(
            profile["print"]["elephant_foot_compensation_mm"].as_float(),
            Some(0.1)
        );
        assert_eq!(
            profile["print"]["fuzzy_skin_thickness_mm"].as_float(),
            Some(0.25)
        );
        assert_eq!(
            profile["print"]["fuzzy_skin_point_dist_mm"].as_float(),
            Some(0.6)
        );
        assert_eq!(profile["print"]["fuzzy_skin_seed"].as_integer(), Some(11));
        assert_eq!(
            profile["print"]["gradual_infill_steps"].as_integer(),
            Some(3)
        );
        assert_eq!(
            profile["print"]["gradual_infill_step_height_mm"].as_float(),
            Some(0.8)
        );
        assert_eq!(profile["print"]["bridge_flow_ratio"].as_float(), Some(0.85));
        assert!(
            saved.contains("# keep this note"),
            "the comment on an unrelated key must survive: {saved}"
        );
    }

    #[test]
    fn saving_print_edits_reloads_through_core() {
        let dir = std::env::temp_dir().join(format!(
            "slicebear-pages-{}-print-roundtrip",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let src =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../configs/bearpole.toml");
        let dst = dir.join("bearpole.toml");
        std::fs::copy(&src, &dst).unwrap();

        let edits = PrintEdits {
            layer_height_mm: 0.16,
            perimeters: 4,
            ..Default::default()
        };
        let stage5 = Stage5Settings {
            wall_ordering: "inner_outer_inner",
            perimeter_engine: "arachne",
            reverse_on_odd_overhangs: true,
            scarf_seams: true,
            seam_position: "rear",
            scarf_length_mm: 16.0,
            scarf_steps: 20,
        };
        save_print_edits_to_machine(&dir, "bearpole", &edits, true, true, &stage5).unwrap();

        let loaded = slicebear_core::config::load_machine(&dst)
            .expect("saved machine profile must parse back cleanly");
        let _ = std::fs::remove_dir_all(&dir);
        assert!((loaded.print.layer_height_mm.unwrap() - 0.16).abs() < 1e-6);
        assert_eq!(loaded.print.perimeters, Some(4));
    }

    #[test]
    fn saving_printer_edits_roundtrips_volume_gcode_and_filament() {
        let dir = std::env::temp_dir().join(format!(
            "slicebear-pages-{}-printer-roundtrip",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../configs/3dls.toml");
        let dst = dir.join("3dls.toml");
        std::fs::copy(&src, &dst).unwrap();

        let original = slicebear_core::config::load_machine(&dst).unwrap();
        let mut edits = PrinterEdits::from_profile(&original);
        assert_eq!(edits.bed_shape, "box");
        edits.filament_diameter_mm = 2.85;
        edits.bed_x_mm = 300.0;
        edits.bed_y_mm = 250.0;
        edits.max_z_mm = 280.0;
        edits.start_gcode = "G28\nG1 Z{safe_z} F600".to_string();
        edits.end_gcode = "M104 S0\nM140 S0\nG28".to_string();
        edits.pause_gcode = "M117 Pause {material}".to_string();
        edits.filament_change_gcode = "M600".to_string();
        save_printer_edits(&dir, "3dls", "3dls", &edits).unwrap();

        let loaded = slicebear_core::config::load_machine(&dst)
            .expect("saved printer edits must parse and validate");
        assert!((loaded.machine.filament_diameter_mm - 2.85).abs() < 1e-6);
        assert_eq!(loaded.bounds.bed_x_mm, Some(300.0));
        assert_eq!(loaded.bounds.bed_y_mm, Some(250.0));
        assert_eq!(loaded.bounds.max_z_mm, 280.0);
        assert_eq!(loaded.gcode.start, edits.start_gcode);
        assert_eq!(loaded.gcode.end, edits.end_gcode);
        assert_eq!(loaded.gcode.pause, edits.pause_gcode);
        assert_eq!(loaded.gcode.filament_change, edits.filament_change_gcode);
        let saved = std::fs::read_to_string(&dst).unwrap();
        assert!(saved.contains("# Derived from [printer:3DLS Bondtech] start_gcode"));
        assert!(!saved.contains("M117 Homing..."));

        let before = saved.clone();
        let mut bad = edits.clone();
        bad.start_gcode = "G28\n{unknown}".to_string();
        let error = save_printer_edits(&dir, "3dls", "3dls", &bad).unwrap_err();
        assert!(error.contains("unknown placeholder"), "{error}");
        assert_eq!(std::fs::read_to_string(&dst).unwrap(), before);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn saving_print_edits_to_material_updates_override_without_clobbering_base_speeds() {
        let dir = std::env::temp_dir().join(format!(
            "slicebear-material-save-test-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let src = slicebear_core::paths::config_file("bearpole.toml");
        let dst = dir.join("bearpole.toml");
        std::fs::copy(&src, &dst).unwrap();

        let before = slicebear_core::config::load_machine(&dst).unwrap();
        let edits = PrintEdits {
            perimeters: 4,
            perimeter_mm_s: 72.0,
            external_perimeter_mm_s: 40.0,
            infill_mm_s: 95.0,
            solid_infill_mm_s: 55.0,
            first_layer_mm_s: 22.0,
            infill_density_pct: 30.0,
            infill_pattern: InfillPattern::Gyroid,
            top_solid_layers: 6,
            bottom_solid_layers: 5,
            retract_on_crossing_only: true,
            ..Default::default()
        };
        save_print_edits_to_material(&dir, "bearpole", "petg", &edits).unwrap();
        let after = slicebear_core::config::load_machine(&dst).unwrap();

        // Global base tables stay untouched.
        assert_eq!(after.speeds.perimeter_mm_s, before.speeds.perimeter_mm_s);
        assert_eq!(after.print.top_solid_layers, before.print.top_solid_layers);
        assert_eq!(after.print.tree_supports, before.print.tree_supports);

        // Material override reflects the saved values.
        let petg = after.for_material("petg");
        assert_eq!(petg.print.perimeters, Some(4));
        assert_eq!(petg.print.top_solid_layers, 6);
        assert_eq!(petg.print.infill_density_pct, Some(30.0));
        assert_eq!(petg.print.infill_pattern.as_deref(), Some("gyroid"));
        assert!((petg.speeds.perimeter_mm_s - 72.0).abs() < 1e-6);
        assert!(petg.extruder.retract_on_crossing_only);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
