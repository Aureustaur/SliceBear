//! Calibration tower generators built from a machine and material profile.
//!
//! A tower uses the profile's bed centre, temperatures, fan curve, pressure advance,
//! speed and flow limits, layer geometry, and start/end macros. A temperature tower
//! waits at every band. The measured result can be written back into the profile.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use crate::config::{
    self, normalize_material_id, upsert_toml_key, Firmware, MachineProfile, Material,
};
use crate::error::{Error, Result};
use crate::gcode::render_template;

#[derive(Debug, Clone)]
pub enum CalibrationKind {
    TempTower {
        start_c: f64,
        end_c: f64,
        step_c: f64,
        step_height_mm: f64,
    },
    PressureAdvanceTower {
        start_pa: f64,
        end_pa: f64,
        step_pa: f64,
        step_height_mm: f64,
        smooth_time_s: Option<f64>,
    },
    MaxFlowTower {
        start_mm3_s: f64,
        end_mm3_s: f64,
        step_mm3_s: f64,
        step_height_mm: f64,
    },
    HardwareFingerprint {
        plan: crate::solver::fingerprint::FingerprintPlan,
    },
    QuickTuneTemp {
        start_c: f64,
        step_c: f64,
        retract_mm: f64,
        retract_speed_mm_s: f64,
    },
    QuickTuneRetract {
        nozzle_temp_c: f64,
        start_retract_mm: f64,
        step_retract_mm: f64,
        retract_speed_mm_s: f64,
        start_wipe_mm: f64,
        step_wipe_mm: f64,
    },
    FlowRatioTiles {
        base_flow_ratio: f64,
        step_pct: f64,
    },
    DimensionalCoupon {
        outer_x_mm: f64,
        outer_y_mm: f64,
        hole_small_mm: f64,
        hole_large_mm: f64,
    },
    FirstLayerPatch {
        base_flow_ratio: f64,
        step_pct: f64,
    },
    VfaSpeedSweep {
        start_mm_s: f64,
        end_mm_s: f64,
        step_mm_s: f64,
        band_height_mm: f64,
    },
    MasterPlate {
        config: Box<crate::master_cal::MasterCalConfig>,
    },
}

/// The value a tower measures. This picks the profile key that
/// [`write_result`] updates.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CalibrationResultKind {
    NozzleTemp,
    PressureAdvance,
    MaxFlow,
    HardwareFingerprint,
    RetractOverride,
    WipeMm,
    FlowRatio,
    FirstLayerFlowRatio,
    FirstLayerZOffset,
    Dimensional,
    VfaBand,
    MasterPlate,
}

impl CalibrationKind {
    pub fn result_kind(&self) -> CalibrationResultKind {
        match self {
            CalibrationKind::TempTower { .. } => CalibrationResultKind::NozzleTemp,
            CalibrationKind::PressureAdvanceTower { .. } => CalibrationResultKind::PressureAdvance,
            CalibrationKind::MaxFlowTower { .. } => CalibrationResultKind::MaxFlow,
            CalibrationKind::HardwareFingerprint { .. } => {
                CalibrationResultKind::HardwareFingerprint
            }
            CalibrationKind::QuickTuneTemp { .. } => CalibrationResultKind::NozzleTemp,
            CalibrationKind::QuickTuneRetract { .. } => CalibrationResultKind::RetractOverride,
            CalibrationKind::FlowRatioTiles { .. } => CalibrationResultKind::FlowRatio,
            CalibrationKind::DimensionalCoupon { .. } => CalibrationResultKind::Dimensional,
            CalibrationKind::FirstLayerPatch { .. } => CalibrationResultKind::FirstLayerFlowRatio,
            CalibrationKind::VfaSpeedSweep { .. } => CalibrationResultKind::VfaBand,
            CalibrationKind::MasterPlate { .. } => CalibrationResultKind::MasterPlate,
        }
    }
}

/// Everything a tower needs. Build it with [`CalibrationParams::from_profiles`] so the
/// tower follows the selected machine, material and preset.
#[derive(Debug, Clone)]
pub struct CalibrationParams {
    pub firmware: Firmware,
    pub center_x: f64,
    pub center_y: f64,
    pub nozzle_diameter_mm: f64,
    pub filament_diameter_mm: f64,
    pub layer_height_mm: f64,
    pub first_layer_height_mm: f64,
    pub line_width_mm: f64,
    pub first_layer_line_width_mm: f64,
    pub bed_temp_c: f64,
    pub nozzle_temp_c: f64,
    pub first_layer_nozzle_temp_c: f64,
    pub base_speed_mm_s: f64,
    pub external_perimeter_speed_mm_s: f64,
    pub first_layer_speed_mm_s: f64,
    pub travel_speed_mm_s: f64,
    pub max_speed_mm_s: f64,
    pub max_z_speed_mm_s: f64,
    pub max_print_speed_mm_s: f64,
    pub flow_limit_mm3_s: f64,
    pub fan_min_pct: f64,
    pub fan_max_pct: f64,
    pub disable_fan_first_layers: u32,
    pub full_fan_speed_layer: u32,
    pub pressure_advance: Option<f64>,
    pub pressure_advance_smooth_time_s: Option<f64>,
    pub start_gcode: String,
    pub end_gcode: String,
    pub machine_name: String,
    pub material_name: String,
    pub preset_id: String,
    pub max_z_mm: f64,
    pub brim_width_mm: f64,
    pub first_layer_accel_mm_s2: f64,
    pub max_accel_mm_s2: f64,
    pub flow_ratio: f64,
    pub first_layer_flow_ratio: f64,
    pub retract_mm: f64,
    pub retract_speed_mm_s: f64,
    pub wipe_mm: f64,
    pub bridge_fan_pct: f64,
    pub is_bowden: bool,
    pub material_id: String,
    pub has_aux_fan: bool,
    pub aux_fan_index: u8,
    pub has_exhaust_fan: bool,
    pub exhaust_fan_index: u8,
    pub has_chamber_heater: bool,
    pub aux_fan_pct: f64,
    pub exhaust_fan_pct: f64,
    pub end_exhaust_fan_pct: f64,
    pub chamber_temp_c: f64,
    pub heat_soak_min: f64,
}

impl Default for CalibrationParams {
    fn default() -> Self {
        Self {
            firmware: Firmware::Klipper,
            center_x: 0.0,
            center_y: 0.0,
            nozzle_diameter_mm: 0.4,
            filament_diameter_mm: 1.75,
            layer_height_mm: 0.2,
            first_layer_height_mm: 0.2,
            line_width_mm: 0.45,
            first_layer_line_width_mm: 0.45,
            bed_temp_c: 60.0,
            nozzle_temp_c: 210.0,
            first_layer_nozzle_temp_c: 215.0,
            base_speed_mm_s: 80.0,
            external_perimeter_speed_mm_s: 80.0,
            first_layer_speed_mm_s: 25.0,
            travel_speed_mm_s: 180.0,
            max_speed_mm_s: 350.0,
            max_z_speed_mm_s: 12.0,
            max_print_speed_mm_s: 180.0,
            flow_limit_mm3_s: 15.0,
            fan_min_pct: 35.0,
            fan_max_pct: 100.0,
            disable_fan_first_layers: 3,
            full_fan_speed_layer: 5,
            pressure_advance: None,
            pressure_advance_smooth_time_s: None,
            start_gcode: String::new(),
            end_gcode: String::new(),
            machine_name: "Generic".to_string(),
            material_name: "PLA".to_string(),
            preset_id: "functional".to_string(),
            max_z_mm: 250.0,
            brim_width_mm: 6.0,
            first_layer_accel_mm_s2: 500.0,
            max_accel_mm_s2: 2000.0,
            flow_ratio: 1.0,
            first_layer_flow_ratio: 1.05,
            retract_mm: 0.8,
            retract_speed_mm_s: 35.0,
            wipe_mm: 0.0,
            bridge_fan_pct: 100.0,
            is_bowden: false,
            material_id: "pla".to_string(),
            has_aux_fan: false,
            aux_fan_index: 2,
            has_exhaust_fan: false,
            exhaust_fan_index: 3,
            has_chamber_heater: false,
            aux_fan_pct: 0.0,
            exhaust_fan_pct: 0.0,
            end_exhaust_fan_pct: 0.0,
            chamber_temp_c: 0.0,
            heat_soak_min: 0.0,
        }
    }
}

impl CalibrationParams {
    /// Build from a print profile already resolved for the preset and material, and the
    /// material already resolved for this machine.
    pub fn from_profiles(profile: &MachineProfile, material: &Material, preset_id: &str) -> Self {
        let pa = &profile.extruder.pressure_advance;
        let base_pa = pa
            .outer_wall
            .or(pa.inner_wall)
            .or(pa.infill)
            .or(pa.overhang)
            .or(pa.first_layer)
            .or(material.linear_advance_k);
        Self {
            firmware: profile.machine.firmware,
            center_x: profile.bounds.center().0,
            center_y: profile.bounds.center().1,
            nozzle_diameter_mm: profile.machine.nozzle_diameter_mm,
            filament_diameter_mm: profile.machine.filament_diameter_mm,
            layer_height_mm: profile.print.layer_height_mm.unwrap_or(0.2),
            first_layer_height_mm: profile.machine.first_layer_height_mm,
            line_width_mm: profile.machine.extrusion_width_mm,
            first_layer_line_width_mm: profile.machine.first_layer_extrusion_width_mm,
            bed_temp_c: material.first_layer_bed_temp_c,
            nozzle_temp_c: material.nozzle_temp_c,
            first_layer_nozzle_temp_c: material.first_layer_nozzle_temp_c,
            base_speed_mm_s: profile.speeds.perimeter_mm_s,
            external_perimeter_speed_mm_s: profile.speeds.external_perimeter_mm_s,
            first_layer_speed_mm_s: profile.speeds.first_layer_mm_s,
            travel_speed_mm_s: profile.motion.travel_speed_mm_s,
            max_speed_mm_s: profile.motion.max_speed_xy_mm_s,
            max_z_speed_mm_s: profile.motion.max_speed_z_mm_s,
            max_print_speed_mm_s: profile.motion.max_print_speed_mm_s,
            flow_limit_mm3_s: profile
                .extruder
                .max_volumetric_flow_mm3_s
                .min(material.max_volumetric_flow_mm3_s),
            fan_min_pct: material.fan_min_pct,
            fan_max_pct: material.fan_max_pct,
            disable_fan_first_layers: material.disable_fan_first_layers,
            full_fan_speed_layer: material.full_fan_speed_layer,
            pressure_advance: base_pa,
            pressure_advance_smooth_time_s: pa.smooth_time_s,
            start_gcode: profile.gcode.start.clone(),
            end_gcode: profile.gcode.end.clone(),
            machine_name: profile.machine.name.clone(),
            material_name: material.name.clone(),
            preset_id: preset_id.to_string(),
            max_z_mm: profile.bounds.max_z_mm,
            brim_width_mm: 6.0,
            first_layer_accel_mm_s2: profile
                .motion
                .accel
                .first_layer_mm_s2
                .unwrap_or(500.0)
                .min(profile.motion.max_accel_mm_s2),
            max_accel_mm_s2: profile.motion.max_accel_mm_s2,
            flow_ratio: material.flow_ratio,
            first_layer_flow_ratio: material.first_layer_flow_ratio,
            retract_mm: material
                .retract_mm(profile.extruder.base_retract_mm)
                .clamp(0.0, 10.0),
            retract_speed_mm_s: profile.extruder.retract_speed_mm_s,
            wipe_mm: material.wipe_mm,
            bridge_fan_pct: material.bridge_fan_pct,
            is_bowden: profile.extruder.drive_type.eq_ignore_ascii_case("bowden"),
            material_id: normalize_material_id(&material.name),
            has_aux_fan: profile.cooling.has_aux_fan,
            aux_fan_index: profile.cooling.aux_fan_index,
            has_exhaust_fan: profile.cooling.has_exhaust_fan,
            exhaust_fan_index: profile.cooling.exhaust_fan_index,
            has_chamber_heater: profile.cooling.has_chamber_heater,
            aux_fan_pct: material.aux_fan_pct,
            exhaust_fan_pct: material.exhaust_fan_pct,
            end_exhaust_fan_pct: material.end_exhaust_fan_pct,
            chamber_temp_c: material.chamber_temp_c,
            heat_soak_min: material.heat_soak_min,
        }
    }

    /// Suggested temperature sweep around the material's nozzle temperature.
    pub fn suggested_temp_range(&self) -> (f64, f64, f64) {
        let nozzle = self.nozzle_temp_c.clamp(150.0, 300.0);
        ((nozzle + 10.0).min(300.0), (nozzle - 20.0).max(150.0), 5.0)
    }

    /// Suggested PA sweep around the profile's pressure advance.
    pub fn suggested_pa_range(&self) -> (f64, f64, f64) {
        match self.pressure_advance {
            Some(base) => (
                (base - 0.02).max(0.0),
                (base + 0.04).min(2.0),
                if self.is_bowden { 0.05 } else { 0.01 },
            ),
            None if self.is_bowden => (0.20, 0.80, 0.10),
            None => (0.0, 0.08, 0.01),
        }
    }

    /// Suggested max-flow sweep around the machine/material flow ceiling.
    ///
    /// The end is 15% above the limit when the machine can reach it. The test bead
    /// widens so the sweep stays inside the machine's print-speed ceiling.
    pub fn suggested_flow_range(&self) -> (f64, f64, f64) {
        let limit = self.flow_limit_mm3_s.max(1.0);
        let reachable = self.max_test_flow_mm3_s(self.max_test_line_width_mm());
        let start = (((limit * 0.6).min(reachable * 0.8)) / 0.5).floor() * 0.5;
        let end = (((limit * 1.15) / 0.5).ceil() * 0.5)
            .min(reachable)
            .max(start);
        (start.max(0.1), end, 2.5)
    }

    /// Wider bead for the max-flow bands, so they can reach the profile's flow
    /// ceiling at the machine's maximum print speed.
    pub fn flow_test_line_width_mm(&self, flow_mm3_s: f64) -> f64 {
        let needed = flow_mm3_s / (self.max_test_speed_mm_s() * self.layer_height_mm.max(0.05));
        self.line_width_mm
            .max(needed)
            .clamp(0.2, self.max_test_line_width_mm())
    }

    fn max_test_speed_mm_s(&self) -> f64 {
        self.max_print_speed_mm_s.min(self.max_speed_mm_s).max(1.0)
    }

    fn max_test_line_width_mm(&self) -> f64 {
        (self.nozzle_diameter_mm.max(0.1) * 2.5).clamp(0.2, 1.0)
    }

    fn max_test_flow_mm3_s(&self, width_mm: f64) -> f64 {
        self.max_test_speed_mm_s() * self.layer_height_mm.max(0.05) * width_mm
    }

    /// The layer at which the fan first runs at full speed.
    pub fn full_fan_layer(&self) -> u32 {
        if self.full_fan_speed_layer <= self.disable_fan_first_layers {
            self.disable_fan_first_layers
        } else {
            self.full_fan_speed_layer
        }
    }

    /// Fan percentage for a layer, following the material curve.
    pub fn fan_pct(&self, layer: usize) -> f64 {
        let disable = self.disable_fan_first_layers as usize;
        let full = self.full_fan_layer() as usize;
        if layer < disable {
            return 0.0;
        }
        if full == disable {
            return self.fan_max_pct.clamp(0.0, 100.0);
        }
        let t = ((layer - disable) as f64 / (full - disable) as f64).min(1.0);
        (self.fan_min_pct + (self.fan_max_pct - self.fan_min_pct) * t).clamp(0.0, 100.0)
    }

    fn bed_geometry(&self, layer: usize) -> (f64, f64) {
        if layer == 0 {
            (self.first_layer_height_mm, self.first_layer_line_width_mm)
        } else {
            (self.layer_height_mm, self.line_width_mm)
        }
    }
}

#[derive(Debug, Clone)]
pub struct CalibrationOutput {
    pub gcode: String,
    pub layers: usize,
    pub total_height_mm: f64,
    pub steps: usize,
}

pub fn generate(kind: &CalibrationKind, params: &CalibrationParams) -> CalibrationOutput {
    if let CalibrationKind::QuickTuneTemp {
        start_c,
        step_c,
        retract_mm,
        retract_speed_mm_s,
    } = kind
    {
        return crate::quick_tune::generate_temp_test(
            params,
            *start_c,
            *step_c,
            *retract_mm,
            *retract_speed_mm_s,
        );
    }
    if let CalibrationKind::QuickTuneRetract {
        nozzle_temp_c,
        start_retract_mm,
        step_retract_mm,
        retract_speed_mm_s,
        start_wipe_mm,
        step_wipe_mm,
    } = kind
    {
        return crate::quick_tune::generate_retract_test(
            params,
            *nozzle_temp_c,
            *start_retract_mm,
            *step_retract_mm,
            *retract_speed_mm_s,
            *start_wipe_mm,
            *step_wipe_mm,
        );
    }
    match kind {
        CalibrationKind::FlowRatioTiles {
            base_flow_ratio,
            step_pct,
        } => return generate_flow_ratio_tiles(params, *base_flow_ratio, *step_pct),
        CalibrationKind::DimensionalCoupon {
            outer_x_mm,
            outer_y_mm,
            hole_small_mm,
            hole_large_mm,
        } => {
            return generate_dimensional_coupon(
                params,
                *outer_x_mm,
                *outer_y_mm,
                *hole_small_mm,
                *hole_large_mm,
            )
        }
        CalibrationKind::FirstLayerPatch {
            base_flow_ratio,
            step_pct,
        } => return generate_first_layer_patch(params, *base_flow_ratio, *step_pct),
        CalibrationKind::VfaSpeedSweep {
            start_mm_s,
            end_mm_s,
            step_mm_s,
            band_height_mm,
        } => {
            return generate_vfa_speed_sweep(
                params,
                *start_mm_s,
                *end_mm_s,
                *step_mm_s,
                *band_height_mm,
            )
        }
        CalibrationKind::MasterPlate { config } => {
            return crate::master_cal::generate_master_plate(params, config)
        }
        _ => {}
    }
    let lh = params.layer_height_mm.clamp(0.05, 0.6);
    let first_h = params.first_layer_height_mm.clamp(0.05, 0.6);
    let lw = params.line_width_mm.clamp(0.2, 1.2);
    let first_w = params.first_layer_line_width_mm.clamp(0.2, 1.2);
    let fil_area = std::f64::consts::PI * (params.filament_diameter_mm * 0.5).powi(2);

    let (bands, step_h, width_x, depth_y, title) = match kind {
        CalibrationKind::TempTower {
            start_c,
            end_c,
            step_c,
            step_height_mm,
        } => {
            let step = step_c.abs().max(1.0);
            let count = (((start_c - end_c).abs() / step).floor() as usize) + 1;
            let dir = if end_c >= start_c { 1.0 } else { -1.0 };
            let vals: Vec<f64> = (0..count)
                .map(|i| start_c + dir * step * i as f64)
                .collect();
            (
                vals,
                step_height_mm.max(lh * 5.0),
                40.0,
                20.0,
                "Temperature Tower",
            )
        }
        CalibrationKind::PressureAdvanceTower {
            start_pa,
            end_pa,
            step_pa,
            step_height_mm,
            ..
        } => {
            let step = step_pa.abs().max(0.001);
            let count = (((end_pa - start_pa).abs() / step).floor() as usize) + 1;
            let dir = if end_pa >= start_pa { 1.0 } else { -1.0 };
            let vals: Vec<f64> = (0..count)
                .map(|i| (start_pa + dir * step * i as f64).max(0.0))
                .collect();
            (
                vals,
                step_height_mm.max(lh * 5.0),
                45.0,
                25.0,
                "Pressure Advance Tower",
            )
        }
        CalibrationKind::MaxFlowTower {
            start_mm3_s,
            end_mm3_s,
            step_mm3_s,
            step_height_mm,
        } => {
            let step = step_mm3_s.abs().max(0.5);
            let count = (((end_mm3_s - start_mm3_s).abs() / step).floor() as usize) + 1;
            let dir = if end_mm3_s >= start_mm3_s { 1.0 } else { -1.0 };
            let vals: Vec<f64> = (0..count)
                .map(|i| (start_mm3_s + dir * step * i as f64).max(0.1))
                .collect();
            (
                vals,
                step_height_mm.max(lh * 5.0),
                60.0,
                25.0,
                "Max Volumetric Flow Tower",
            )
        }
        CalibrationKind::HardwareFingerprint { plan } => {
            let count = plan.fan_lead_bands_ms.len().max(4);
            let step_h = (plan.flow_tower_height_mm / count as f64).max(lh * 5.0);
            let denom = (count.saturating_sub(1)).max(1) as f64;
            let vals: Vec<f64> = (0..count)
                .map(|i| {
                    let t = i as f64 / denom;
                    (plan.flow_start_mm3_s + t * (plan.flow_end_mm3_s - plan.flow_start_mm3_s))
                        .max(0.1)
                })
                .collect();
            (vals, step_h, 60.0, 25.0, "Hardware Fingerprint Tower")
        }
        CalibrationKind::QuickTuneTemp { .. }
        | CalibrationKind::QuickTuneRetract { .. }
        | CalibrationKind::FlowRatioTiles { .. }
        | CalibrationKind::DimensionalCoupon { .. }
        | CalibrationKind::FirstLayerPatch { .. }
        | CalibrationKind::VfaSpeedSweep { .. }
        | CalibrationKind::MasterPlate { .. } => {
            unreachable!()
        }
    };

    let layers_per_band = (step_h / lh).round().max(1.0) as usize;
    let total_layers = bands.len() * layers_per_band;
    let total_height_mm = first_h + (total_layers.saturating_sub(1)) as f64 * lh;
    let safe_z = (total_height_mm + 20.0).min(params.max_z_mm);
    let flow_width = match kind {
        CalibrationKind::MaxFlowTower { .. } | CalibrationKind::HardwareFingerprint { .. } => {
            let top = bands.last().copied().unwrap_or(params.flow_limit_mm3_s);
            params.flow_test_line_width_mm(top)
        }
        _ => lw,
    };
    let flow_reachable = params.max_test_flow_mm3_s(flow_width);

    let max_speed = params
        .max_speed_mm_s
        .min(params.max_print_speed_mm_s)
        .max(1.0);
    let travel_speed = params.travel_speed_mm_s.min(params.max_speed_mm_s).max(1.0);
    let travel_f = travel_speed * 60.0;
    let z_feed = params
        .travel_speed_mm_s
        .min(params.max_z_speed_mm_s)
        .min(params.max_speed_mm_s)
        .max(1.0)
        * 60.0;

    let initial_temp = match kind {
        CalibrationKind::TempTower { start_c, .. } => *start_c,
        _ => params.first_layer_nozzle_temp_c,
    };

    let mut out = String::with_capacity(total_layers * 700);
    let _ = writeln!(out, "; SliceBear Calibration: {title}");
    let mut thumbnail_layers = Vec::with_capacity(total_layers);
    for layer in 0..total_layers {
        let mut path = crate::planner::PlannedPath::infill(
            vec![
                [
                    params.center_x - width_x * 0.5,
                    params.center_y - depth_y * 0.5,
                ],
                [
                    params.center_x + width_x * 0.5,
                    params.center_y - depth_y * 0.5,
                ],
                [
                    params.center_x + width_x * 0.5,
                    params.center_y + depth_y * 0.5,
                ],
                [
                    params.center_x - width_x * 0.5,
                    params.center_y + depth_y * 0.5,
                ],
            ],
            crate::planner::Role::OuterPerimeter,
            lw,
        );
        path.closed = true;
        thumbnail_layers.push(crate::planner::PlannedLayer {
            index: layer,
            z: first_h + layer as f64 * lh,
            thickness_mm: lh,
            paths: vec![path],
            walls: Vec::new(),
            print_index: layer,
            safe_travel_z_mm: None,
            auto_infill_summary: None,
        });
    }
    crate::thumbnail::append_gcode(&mut out, &thumbnail_layers);
    let _ = writeln!(
        out,
        "; profile: {} / {} / {}",
        params.machine_name, params.material_name, params.preset_id
    );
    let _ = writeln!(
        out,
        "; firmware: {}",
        match params.firmware {
            Firmware::Klipper => "Klipper",
            Firmware::Marlin => "Marlin",
        }
    );
    let _ = writeln!(
        out,
        "; bands={} step_height_mm={:.2} layer_height_mm={:.3} first_layer_height_mm={:.3} line_width_mm={:.3} first_layer_line_width_mm={:.3}",
        bands.len(),
        step_h,
        lh,
        first_h,
        lw,
        first_w
    );
    let _ = writeln!(
        out,
        "; bed centre: X{:.3} Y{:.3}",
        params.center_x, params.center_y
    );
    let _ = writeln!(
        out,
        "; temperatures: profile nozzle {:.0} C, profile first layer {:.0} C, bed {:.0} C; tower starts at {:.0} C",
        params.nozzle_temp_c,
        params.first_layer_nozzle_temp_c,
        params.bed_temp_c,
        initial_temp
    );
    let fan_full = params.full_fan_layer();
    let _ = writeln!(
        out,
        "; fan: {:.0}..{:.0}%, off first {} layers, full at layer {}",
        params.fan_min_pct, params.fan_max_pct, params.disable_fan_first_layers, fan_full
    );
    if matches!(kind, CalibrationKind::MaxFlowTower { .. }) {
        let _ = writeln!(
            out,
            "; flow test line width: {flow_width:.3} mm (profile {lw:.3} mm); max test flow {flow_reachable:.1} mm3/s"
        );
        if params.flow_limit_mm3_s > flow_reachable + 1e-6 {
            let _ = writeln!(
                out,
                "; WARNING: the profile can reach only {flow_reachable:.1} mm3/s at {:.0} mm/s; the flow limit is {:.1} mm3/s",
                params.max_test_speed_mm_s(),
                params.flow_limit_mm3_s
            );
        }
    }
    let _ = writeln!(
        out,
        "; speeds: perimeter {:.1}, external {:.1}, first layer {:.1}, travel {:.1} mm/s; flow limit {:.1} mm3/s",
        params.base_speed_mm_s,
        params.external_perimeter_speed_mm_s,
        params.first_layer_speed_mm_s,
        params.travel_speed_mm_s,
        params.flow_limit_mm3_s
    );
    match params.pressure_advance {
        Some(pa) => {
            let _ = writeln!(out, "; pressure advance: {pa:.4} (profile)");
        }
        None => {
            let _ = writeln!(
                out,
                "; pressure advance: not set; the start macro or firmware value applies"
            );
        }
    }
    if total_height_mm > params.max_z_mm {
        let _ = writeln!(
            out,
            "; WARNING: tower height {:.1} mm exceeds the {:.1} mm Z ceiling",
            total_height_mm, params.max_z_mm
        );
    }

    let brim_w = params.brim_width_mm.clamp(0.0, 25.0);
    let _ = writeln!(out, "; brim width: {brim_w:.1} mm");
    let _ = writeln!(out, "G21 ; mm");
    let _ = writeln!(out, "G90 ; absolute positioning");
    let _ = writeln!(out, "M83 ; relative extrusion");
    let values = [
        ("bed_temp", format!("{:.0}", params.bed_temp_c)),
        ("nozzle_temp", format!("{:.0}", initial_temp)),
        ("safe_z", format!("{safe_z:.3}")),
        ("machine", params.machine_name.clone()),
        ("material", params.material_name.clone()),
    ];
    let start = render_template(&params.start_gcode, &values);
    if start.trim().is_empty() {
        let _ = writeln!(out, "M140 S{:.0}", params.bed_temp_c);
        let _ = writeln!(out, "M104 S{:.0}", initial_temp);
        let _ = writeln!(out, "G28");
    } else {
        out.push_str(start.trim_end());
        out.push('\n');
    }
    let _ = writeln!(out, "M83 ; relative extrusion for the tower");
    let _ = writeln!(out, "M190 S{:.0} ; wait for bed", params.bed_temp_c);
    let _ = writeln!(out, "M109 S{:.0} ; wait for nozzle", initial_temp);
    emit_enclosure_start(&mut out, params);

    if !matches!(kind, CalibrationKind::PressureAdvanceTower { .. }) {
        if let Some(pa) = params.pressure_advance {
            pa_command(
                &mut out,
                params.firmware,
                pa,
                params.pressure_advance_smooth_time_s,
            );
        }
    }

    let half_x = width_x * 0.5;
    let half_y = depth_y * 0.5;
    let mut last_fan: Option<u8> = None;

    for layer in 0..total_layers {
        let z = first_h + layer as f64 * lh;
        let band_idx = (layer / layers_per_band).min(bands.len() - 1);
        let band_val = bands[band_idx];
        let is_band_start = layer % layers_per_band == 0;
        let _ = writeln!(out, "; LAYER:{layer} Z={z:.3} BAND={band_idx}");

        let fan = (params.fan_pct(layer).clamp(0.0, 100.0) * 2.55).round() as u8;
        if last_fan != Some(fan) {
            let _ = writeln!(out, "M106 S{fan} ; fan {:.0}%", params.fan_pct(layer));
            last_fan = Some(fan);
        }

        if layer == 0 {
            let l0_accel = params.first_layer_accel_mm_s2.clamp(50.0, 5000.0);
            match params.firmware {
                Firmware::Klipper => {
                    let _ = writeln!(
                        out,
                        "SET_VELOCITY_LIMIT ACCEL={l0_accel:.0} ; first-layer accel cap"
                    );
                }
                Firmware::Marlin => {
                    let _ = writeln!(out, "M204 P{l0_accel:.0} ; first-layer accel cap");
                }
            }
        } else if layer == 1 && !matches!(kind, CalibrationKind::HardwareFingerprint { .. }) {
            let normal_accel = params.max_accel_mm_s2.clamp(50.0, 50000.0);
            match params.firmware {
                Firmware::Klipper => {
                    let _ = writeln!(out, "SET_VELOCITY_LIMIT ACCEL={normal_accel:.0}");
                }
                Firmware::Marlin => {
                    let _ = writeln!(out, "M204 P{normal_accel:.0}");
                }
            }
        }

        if is_band_start {
            match kind {
                CalibrationKind::TempTower { .. } => {
                    let _ = writeln!(out, "; CALIBRATION_TEMP={band_val:.0}C");
                    let _ = writeln!(out, "M104 S{band_val:.0}");
                    let _ = writeln!(out, "M109 S{band_val:.0} ; wait for the new temperature");
                }
                CalibrationKind::PressureAdvanceTower { smooth_time_s, .. } => {
                    let _ = writeln!(out, "; CALIBRATION_PA={band_val:.4}");
                    pa_command(
                        &mut out,
                        params.firmware,
                        band_val,
                        smooth_time_s.or(params.pressure_advance_smooth_time_s),
                    );
                }
                CalibrationKind::MaxFlowTower { .. } => {
                    if layer == 0 {
                        let _ = writeln!(
                            out,
                            "; CALIBRATION_FLOW={band_val:.1} mm3/s; first layer at {:.1} mm/s",
                            params.first_layer_speed_mm_s
                        );
                    } else {
                        let nominal = band_val / (lh * flow_width);
                        let _ = writeln!(
                            out,
                            "; CALIBRATION_FLOW={band_val:.1} mm3/s SPEED={nominal:.1} mm/s"
                        );
                        if nominal > max_speed + 1e-6 {
                            let _ = writeln!(
                                out,
                                "; target speed clipped to {max_speed:.1} mm/s (actual {:.1} mm3/s)",
                                max_speed * lh * flow_width
                            );
                        }
                    }
                }
                CalibrationKind::HardwareFingerprint { plan } => {
                    let denom = bands.len().saturating_sub(1).max(1) as f64;
                    let t = band_idx as f64 / denom;
                    let accel = plan.accel_start_mm_s2
                        + t * (plan.accel_end_mm_s2 - plan.accel_start_mm_s2);
                    let fan_lead = plan.fan_lead_bands_ms.get(band_idx).copied().unwrap_or(350);
                    let _ = writeln!(
                        out,
                        "; CALIBRATION_FINGERPRINT FLOW={band_val:.1}mm3/s ACCEL={accel:.0}mm/s2 FAN_LEAD={fan_lead}ms"
                    );
                    if layer > 0 {
                        match params.firmware {
                            Firmware::Klipper => {
                                let _ = writeln!(out, "SET_VELOCITY_LIMIT ACCEL={accel:.0}");
                            }
                            Firmware::Marlin => {
                                let _ = writeln!(out, "M204 P{accel:.0}");
                            }
                        }
                    }
                }
                CalibrationKind::QuickTuneTemp { .. }
                | CalibrationKind::QuickTuneRetract { .. }
                | CalibrationKind::FlowRatioTiles { .. }
                | CalibrationKind::DimensionalCoupon { .. }
                | CalibrationKind::FirstLayerPatch { .. }
                | CalibrationKind::VfaSpeedSweep { .. }
                | CalibrationKind::MasterPlate { .. } => {
                    unreachable!("handled by early return")
                }
            }
        }

        if layer == 1
            && matches!(kind, CalibrationKind::HardwareFingerprint { .. })
            && !is_band_start
        {
            if let CalibrationKind::HardwareFingerprint { plan } = &kind {
                let accel = plan.accel_start_mm_s2;
                match params.firmware {
                    Firmware::Klipper => {
                        let _ = writeln!(out, "SET_VELOCITY_LIMIT ACCEL={accel:.0}");
                    }
                    Firmware::Marlin => {
                        let _ = writeln!(out, "M204 P{accel:.0}");
                    }
                }
            }
        }

        if layer == 1
            && !matches!(kind, CalibrationKind::TempTower { .. })
            && (params.first_layer_nozzle_temp_c - params.nozzle_temp_c).abs() > 0.5
        {
            let _ = writeln!(
                out,
                "M104 S{:.0} ; transition to tower temperature without parking nozzle",
                params.nozzle_temp_c
            );
        }

        let (height, width) = if matches!(
            kind,
            CalibrationKind::MaxFlowTower { .. } | CalibrationKind::HardwareFingerprint { .. }
        ) && layer > 0
        {
            (lh, flow_width)
        } else {
            params.bed_geometry(layer)
        };
        let bead = height * width;
        let flow_cap = if params.flow_limit_mm3_s > 0.0 {
            params.flow_limit_mm3_s / bead
        } else {
            f64::INFINITY
        };
        let cap = |speed: f64| speed.min(max_speed).min(flow_cap).max(1.0);
        let (outer, inner) = match kind {
            CalibrationKind::MaxFlowTower { .. } | CalibrationKind::HardwareFingerprint { .. } => {
                let speed = if layer == 0 {
                    params.first_layer_speed_mm_s.min(max_speed).max(1.0)
                } else {
                    (band_val / (lh * flow_width)).min(max_speed).max(1.0)
                };
                (speed, speed)
            }
            _ if layer == 0 => {
                let speed = cap(params.first_layer_speed_mm_s);
                (speed, speed)
            }
            _ => (
                cap(params.external_perimeter_speed_mm_s),
                cap(params.base_speed_mm_s),
            ),
        };

        let _ = writeln!(out, "G0 Z{z:.3} F{z_feed:.0}");

        let layer_flow = if layer == 0 {
            params.flow_ratio * params.first_layer_flow_ratio
        } else {
            params.flow_ratio
        };

        if layer == 0 && brim_w >= width * 0.5 {
            let brim_loops = (brim_w / width).round().max(1.0) as usize;
            let brim_step = width * 0.95;
            let brim_f = outer * 60.0;
            let e_per_mm = ((height * width) / fil_area) * layer_flow;
            let _ = writeln!(out, "; brim: {brim_loops} loops ({brim_w:.1} mm)");
            for b in (1..=brim_loops).rev() {
                let outset = b as f64 * brim_step;
                let x0 = params.center_x - half_x - outset;
                let x1 = params.center_x + half_x + outset;
                let y0 = params.center_y - half_y - outset;
                let y1 = params.center_y + half_y + outset;
                let corners = [[x0, y0], [x1, y0], [x1, y1], [x0, y1], [x0, y0]];
                let _ = writeln!(
                    out,
                    "G0 X{:.3} Y{:.3} F{travel_f:.0}",
                    corners[0][0], corners[0][1]
                );
                for seg in corners.windows(2) {
                    let dx = seg[1][0] - seg[0][0];
                    let dy = seg[1][1] - seg[0][1];
                    let dist = dx.hypot(dy);
                    let e = dist * e_per_mm;
                    let _ = writeln!(
                        out,
                        "G1 X{:.3} Y{:.3} E{:.5} F{brim_f:.0}",
                        seg[1][0], seg[1][1], e
                    );
                }
            }
        }

        let band_layer = layer % layers_per_band;
        let groove_inset = if band_idx > 0 {
            if layers_per_band >= 6 {
                match band_layer {
                    0 | 2 => (width * 0.45).clamp(0.18, 0.30),
                    1 => (width * 0.90).clamp(0.36, 0.55),
                    _ => 0.0,
                }
            } else if layers_per_band >= 3 && band_layer == 0 {
                (width * 0.55).clamp(0.22, 0.35)
            } else {
                0.0
            }
        } else {
            0.0
        };
        if groove_inset > 0.0 {
            let _ = writeln!(
                out,
                "; band groove: band {band_idx} inset {groove_inset:.2} mm"
            );
        }

        for ring in 0..2 {
            let inset = groove_inset + ring as f64 * width;
            let x0 = params.center_x - half_x + inset;
            let x1 = params.center_x + half_x - inset;
            let y0 = params.center_y - half_y + inset;
            let y1 = params.center_y + half_y - inset;
            let speed = if ring == 0 { outer } else { inner };
            let print_f = speed * 60.0;
            let e_per_mm = ((height * width) / fil_area) * layer_flow;
            let corners = [[x0, y0], [x1, y0], [x1, y1], [x0, y1], [x0, y0]];

            let _ = writeln!(
                out,
                "G0 X{:.3} Y{:.3} F{travel_f:.0}",
                corners[0][0], corners[0][1]
            );
            for seg in corners.windows(2) {
                let dx = seg[1][0] - seg[0][0];
                let dy = seg[1][1] - seg[0][1];
                let dist = dx.hypot(dy);
                let e = dist * e_per_mm;
                let _ = writeln!(
                    out,
                    "G1 X{:.3} Y{:.3} E{:.5} F{print_f:.0}",
                    seg[1][0], seg[1][1], e
                );
            }
        }
    }

    let _ = writeln!(out, "M107 ; fan off");
    emit_enclosure_end(&mut out, params);
    let end = render_template(&params.end_gcode, &values);
    if end.trim().is_empty() {
        let _ = writeln!(out, "M104 S0 ; hotend off");
        let _ = writeln!(out, "M140 S0 ; bed off");
    } else {
        out.push_str(end.trim_end());
        out.push('\n');
    }

    CalibrationOutput {
        gcode: out,
        layers: total_layers,
        total_height_mm,
        steps: bands.len(),
    }
}

pub(crate) fn pa_command(
    out: &mut String,
    firmware: Firmware,
    pa: f64,
    smooth_time_s: Option<f64>,
) {
    let pa = pa.clamp(0.0, 2.0);
    match firmware {
        Firmware::Klipper => match smooth_time_s {
            Some(st) => {
                let _ = writeln!(
                    out,
                    "SET_PRESSURE_ADVANCE ADVANCE={pa:.4} SMOOTH_TIME={:.3}",
                    st.clamp(0.005, 0.2)
                );
            }
            None => {
                let _ = writeln!(out, "SET_PRESSURE_ADVANCE ADVANCE={pa:.4}");
            }
        },
        Firmware::Marlin => {
            let _ = writeln!(out, "M900 K{pa:.4}");
        }
    }
}

/// A value written back to a profile.
#[derive(Debug, Clone)]
pub struct ProfileWrite {
    pub path: PathBuf,
    pub section: String,
    pub key: String,
    pub value: f64,
}

fn atomic_write(path: &Path, text: &str) -> Result<()> {
    let file_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("config.toml");
    let temporary = path.with_file_name(format!(".{file_name}.tmp.{}", std::process::id()));
    std::fs::write(&temporary, text).map_err(|error| Error::io(path.display(), error))?;
    if let Err(error) = std::fs::rename(&temporary, path) {
        let _ = std::fs::remove_file(&temporary);
        return Err(Error::io(path.display(), error));
    }
    Ok(())
}

fn validate_machine_toml(path: &Path, text: &str) -> Result<()> {
    let profile: MachineProfile =
        toml::from_str(text).map_err(|error| Error::parse(path.display(), error))?;
    if let Some(stem) = path.file_stem().and_then(|stem| stem.to_str()) {
        if profile.machine.id != stem {
            return Err(Error::config(format!(
                "{}: [machine].id is '{}' but the file is named '{}'",
                path.display(),
                profile.machine.id,
                stem
            )));
        }
    }
    crate::Machine::new(profile)
        .map(|_| ())
        .map_err(|error| error.with_config_prefix(&path.display().to_string()))
}

fn validate_materials_toml(path: &Path, text: &str) -> Result<()> {
    let library: config::MaterialLibrary =
        toml::from_str(text).map_err(|error| Error::parse(path.display(), error))?;
    library
        .validate()
        .map_err(|error| error.with_config_prefix(&path.display().to_string()))
}

/// Write a calibration result into the selected machine or material TOML file.
///
/// Temperature and flow results go to the material's per-machine override. A Marlin
/// pressure-advance result writes `linear_advance_k` there too; a Klipper result writes
/// the machine's `[extruder.pressure_advance]` because Klipper reads pressure advance
/// from the machine profile.
pub fn write_result(
    config_dir: &Path,
    machine: &MachineProfile,
    material_id: &str,
    result: CalibrationResultKind,
    value: f64,
) -> Result<ProfileWrite> {
    let material_id = normalize_material_id(material_id);
    let material_path = config_dir.join("materials.toml");
    let override_section = format!("materials.{material_id}.overrides.{}", machine.machine.id);
    let (path, section, key, range, formatted, is_material) = match result {
        CalibrationResultKind::NozzleTemp => (
            material_path,
            override_section,
            "nozzle_temp_c".to_string(),
            150.0..=300.0,
            format!("{value:.0}"),
            true,
        ),
        CalibrationResultKind::MaxFlow => (
            material_path,
            override_section,
            "max_volumetric_flow_mm3_s".to_string(),
            0.1..=60.0,
            format!("{value:.1}"),
            true,
        ),
        CalibrationResultKind::RetractOverride => (
            material_path,
            override_section,
            "retract_override_mm".to_string(),
            0.0..=5.0,
            format!("{value:.2}"),
            true,
        ),
        CalibrationResultKind::WipeMm => (
            material_path,
            override_section,
            "wipe_mm".to_string(),
            0.0..=20.0,
            format!("{value:.2}"),
            true,
        ),
        CalibrationResultKind::FlowRatio => (
            material_path,
            override_section,
            "flow_ratio".to_string(),
            0.7..=1.3,
            format!("{value:.4}"),
            true,
        ),
        CalibrationResultKind::FirstLayerFlowRatio => (
            material_path,
            override_section,
            "first_layer_flow_ratio".to_string(),
            0.7..=1.5,
            format!("{value:.4}"),
            true,
        ),
        CalibrationResultKind::FirstLayerZOffset => (
            material_path,
            override_section,
            "first_layer_z_offset_mm".to_string(),
            -0.2..=0.2,
            format!("{value:.3}"),
            true,
        ),
        CalibrationResultKind::Dimensional => {
            return Err(Error::config(
                "use write_dimensional_results() for Dimensional calibration",
            ));
        }
        CalibrationResultKind::VfaBand => {
            return Err(Error::config(
                "use append_vfa_band() for VfaBand calibration",
            ));
        }
        CalibrationResultKind::HardwareFingerprint => {
            return Err(Error::config(
                "use write_fingerprint_result() for HardwareFingerprint calibration",
            ));
        }
        CalibrationResultKind::MasterPlate => {
            return Err(Error::config(
                "use master_cal::write_master_results() for MasterPlate calibration",
            ));
        }
        CalibrationResultKind::PressureAdvance => match machine.machine.firmware {
            Firmware::Klipper => (
                config::machine_path(config_dir, &machine.machine.id)?,
                "extruder.pressure_advance".to_string(),
                "outer_wall".to_string(),
                0.0..=2.0,
                format!("{value:.4}"),
                false,
            ),
            Firmware::Marlin => (
                material_path,
                override_section,
                "linear_advance_k".to_string(),
                0.0..=2.0,
                format!("{value:.4}"),
                true,
            ),
        },
    };

    if !value.is_finite() || !range.contains(&value) {
        return Err(Error::config(format!(
            "{key} must be within {}..={} (got {value})",
            range.start(),
            range.end()
        )));
    }

    let original =
        std::fs::read_to_string(&path).map_err(|error| Error::io(path.display(), error))?;
    let updated = upsert_toml_key(&original, &section, &key, &formatted);
    if is_material {
        validate_materials_toml(&path, &updated)?;
    } else {
        validate_machine_toml(&path, &updated)?;
    }
    atomic_write(&path, &updated)?;

    Ok(ProfileWrite {
        path,
        section,
        key,
        value,
    })
}

/// Write all three calibrated limits from a Hardware Fingerprint specimen back to `<machine>.toml`.
pub fn write_fingerprint_result(
    config_dir: &Path,
    machine: &MachineProfile,
    plan: &crate::solver::fingerprint::FingerprintPlan,
    meas: crate::solver::fingerprint::FingerprintMeasurement,
) -> Result<Vec<ProfileWrite>> {
    let resolved = crate::solver::fingerprint::resolve_fingerprint(plan, meas);
    let path = config::machine_path(config_dir, &machine.machine.id)?;
    let original =
        std::fs::read_to_string(&path).map_err(|error| Error::io(path.display(), error))?;
    let mut updated = original.clone();
    let mut writes = Vec::new();
    for (section, key, formatted) in resolved.to_toml_updates() {
        updated = upsert_toml_key(&updated, section, key, &formatted);
        let value = formatted.parse::<f64>().unwrap_or(0.0);
        writes.push(ProfileWrite {
            path: path.clone(),
            section: section.to_string(),
            key: key.to_string(),
            value,
        });
    }
    validate_machine_toml(&path, &updated)?;
    atomic_write(&path, &updated)?;
    Ok(writes)
}

/// Emit chamber temperature, heat-soak dwell, and aux/exhaust fan start commands.
pub(crate) fn emit_enclosure_start(out: &mut String, params: &CalibrationParams) {
    if params.chamber_temp_c > 0.0 {
        if params.has_chamber_heater {
            let _ = writeln!(out, "M141 S{:.0}", params.chamber_temp_c);
            let _ = writeln!(out, "M191 S{:.0}", params.chamber_temp_c);
        } else {
            let _ = writeln!(
                out,
                "; chamber target: {:.0} C (passive enclosure)",
                params.chamber_temp_c
            );
        }
    }
    if params.heat_soak_min > 0.0 {
        let ms = (params.heat_soak_min * 60_000.0).round() as u64;
        let _ = writeln!(
            out,
            "G4 P{ms} ; bed heat soak ({:.1} min)",
            params.heat_soak_min
        );
    }
    if params.has_aux_fan {
        let pwm = ((params.aux_fan_pct.clamp(0.0, 100.0) / 100.0) * 255.0).round() as u8;
        let _ = writeln!(out, "M106 P{} S{pwm}", params.aux_fan_index);
    }
    if params.has_exhaust_fan {
        let pwm = ((params.exhaust_fan_pct.clamp(0.0, 100.0) / 100.0) * 255.0).round() as u8;
        let _ = writeln!(out, "M106 P{} S{pwm}", params.exhaust_fan_index);
    }
}

/// Emit aux fan shutoff and chamber exhaust fume purge commands at print end.
pub(crate) fn emit_enclosure_end(out: &mut String, params: &CalibrationParams) {
    if params.has_aux_fan {
        let _ = writeln!(out, "M106 P{} S0", params.aux_fan_index);
    }
    if params.has_exhaust_fan {
        let pwm = ((params.end_exhaust_fan_pct.clamp(0.0, 100.0) / 100.0) * 255.0).round() as u8;
        let _ = writeln!(out, "M106 P{} S{pwm}", params.exhaust_fan_index);
    }
}

pub(crate) fn cal_preamble(out: &mut String, title: &str, params: &CalibrationParams) {
    let _ = writeln!(out, "; SliceBear {title}");
    let _ = writeln!(
        out,
        "; machine={} material={}",
        params.machine_name, params.material_name
    );
    let _ = writeln!(
        out,
        "G21 ; mm\nG90 ; absolute positioning\nM83 ; relative extrusion"
    );
    let tpl = [
        ("bed_temp", format!("{:.0}", params.bed_temp_c)),
        (
            "nozzle_temp",
            format!("{:.0}", params.first_layer_nozzle_temp_c),
        ),
        ("safe_z", format!("{:.3}", 15.0_f64.min(params.max_z_mm))),
        ("machine", params.machine_name.clone()),
        ("material", params.material_name.clone()),
    ];
    let start = render_template(&params.start_gcode, &tpl);
    if start.trim().is_empty() {
        let _ = writeln!(out, "M140 S{:.0}", params.bed_temp_c);
        let _ = writeln!(out, "M104 S{:.0}", params.first_layer_nozzle_temp_c);
        let _ = writeln!(out, "G28");
    } else {
        out.push_str(start.trim_end());
        out.push('\n');
    }
    let _ = writeln!(out, "M83");
    let _ = writeln!(out, "M190 S{:.0}", params.bed_temp_c);
    let _ = writeln!(out, "M109 S{:.0}", params.first_layer_nozzle_temp_c);
    emit_enclosure_start(out, params);
}

pub(crate) fn cal_postamble(out: &mut String, params: &CalibrationParams, total_h: f64) {
    let _ = writeln!(out, "M107");
    emit_enclosure_end(out, params);
    let tpl = [
        ("bed_temp", format!("{:.0}", params.bed_temp_c)),
        ("nozzle_temp", format!("{:.0}", params.nozzle_temp_c)),
        (
            "safe_z",
            format!("{:.3}", (total_h + 10.0).min(params.max_z_mm)),
        ),
        ("machine", params.machine_name.clone()),
        ("material", params.material_name.clone()),
    ];
    let end = render_template(&params.end_gcode, &tpl);
    if end.trim().is_empty() {
        let _ = writeln!(out, "M104 S0\nM140 S0");
    } else {
        out.push_str(end.trim_end());
        out.push('\n');
    }
}

pub(crate) fn emit_cal_layer_state(
    out: &mut String,
    params: &CalibrationParams,
    layer: usize,
    last_fan: &mut Option<u8>,
) {
    let accel = if layer == 0 {
        params.first_layer_accel_mm_s2
    } else {
        params.max_accel_mm_s2
    };
    match params.firmware {
        Firmware::Klipper => {
            let _ = writeln!(out, "SET_VELOCITY_LIMIT ACCEL={accel:.0}");
        }
        Firmware::Marlin => {
            let _ = writeln!(out, "M204 P{accel:.0}");
        }
    }
    if layer == 1 && (params.nozzle_temp_c - params.first_layer_nozzle_temp_c).abs() > 0.5 {
        let _ = writeln!(out, "M104 S{:.0}", params.nozzle_temp_c);
    }
    let fan_pct = params.fan_pct(layer).clamp(0.0, 100.0);
    let pwm = ((fan_pct / 100.0) * 255.0).round() as u8;
    if *last_fan != Some(pwm) {
        if pwm == 0 {
            let _ = writeln!(out, "M107");
        } else {
            let _ = writeln!(out, "M106 S{pwm}");
        }
        *last_fan = Some(pwm);
    }
}

pub(crate) fn emit_cal_travel(out: &mut String, params: &CalibrationParams, x: f64, y: f64) {
    let ret = params.retract_mm.clamp(0.0, 10.0);
    let ret_f = params.retract_speed_mm_s.max(5.0) * 60.0;
    let travel_f = params.travel_speed_mm_s * 60.0;
    if ret > 0.01 {
        let _ = writeln!(out, "G1 E-{ret:.4} F{ret_f:.0}");
    }
    let _ = writeln!(out, "G0 X{x:.3} Y{y:.3} F{travel_f:.0}");
    if ret > 0.01 {
        let _ = writeln!(out, "G1 E{ret:.4} F{ret_f:.0}");
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn emit_closed_rect_perimeter(
    out: &mut String,
    params: &CalibrationParams,
    x0: f64,
    y0: f64,
    x1: f64,
    y1: f64,
    e_per_mm: f64,
    print_f: f64,
) {
    let corners = [[x0, y0], [x1, y0], [x1, y1], [x0, y1], [x0, y0]];
    emit_cal_travel(out, params, corners[0][0], corners[0][1]);
    for seg in corners.windows(2) {
        let d = (seg[1][0] - seg[0][0]).hypot(seg[1][1] - seg[0][1]);
        let _ = writeln!(
            out,
            "G1 X{:.3} Y{:.3} E{:.5} F{print_f:.0}",
            seg[1][0],
            seg[1][1],
            d * e_per_mm
        );
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn emit_filled_rect(
    out: &mut String,
    params: &CalibrationParams,
    x0: f64,
    y0: f64,
    x1: f64,
    y1: f64,
    width: f64,
    e_per_mm: f64,
    print_f: f64,
    vertical: bool,
) {
    // Anchor scanlines inside a closed border perimeter.
    emit_closed_rect_perimeter(out, params, x0, y0, x1, y1, e_per_mm, print_f);
    let travel_f = params.travel_speed_mm_s * 60.0;
    let ix0 = x0 + width * 0.75;
    let iy0 = y0 + width * 0.75;
    let ix1 = x1 - width * 0.75;
    let iy1 = y1 - width * 0.75;
    if ix1 <= ix0 || iy1 <= iy0 {
        return;
    }
    let mut rev = false;
    if vertical {
        let mut x = ix0;
        let mut first = true;
        while x <= ix1 + 1e-6 {
            let (a, b) = if rev { (iy1, iy0) } else { (iy0, iy1) };
            if first {
                emit_cal_travel(out, params, x, a);
                first = false;
            } else {
                let _ = writeln!(out, "G0 X{x:.3} Y{a:.3} F{travel_f:.0}");
            }
            let e = (b - a).abs() * e_per_mm;
            let _ = writeln!(out, "G1 X{x:.3} Y{b:.3} E{e:.5} F{print_f:.0}");
            x += width;
            rev = !rev;
        }
    } else {
        let mut y = iy0;
        let mut first = true;
        while y <= iy1 + 1e-6 {
            let (a, b) = if rev { (ix1, ix0) } else { (ix0, ix1) };
            if first {
                emit_cal_travel(out, params, a, y);
                first = false;
            } else {
                let _ = writeln!(out, "G0 X{a:.3} Y{y:.3} F{travel_f:.0}");
            }
            let e = (b - a).abs() * e_per_mm;
            let _ = writeln!(out, "G1 X{b:.3} Y{y:.3} E{e:.5} F{print_f:.0}");
            y += width;
            rev = !rev;
        }
    }
}

pub(crate) fn clip_scanline_excluding_circles(
    x0: f64,
    x1: f64,
    y: f64,
    circles: &[(f64, f64, f64)],
) -> Vec<(f64, f64)> {
    let mut intervals = vec![(x0, x1)];
    for &(cx, cy, r) in circles {
        let dy = y - cy;
        if dy.abs() >= r {
            continue;
        }
        let dx = (r * r - dy * dy).sqrt();
        let cut_lo = cx - dx;
        let cut_hi = cx + dx;
        let mut next = Vec::with_capacity(intervals.len() + 1);
        for (a, b) in intervals {
            if cut_hi <= a || cut_lo >= b {
                next.push((a, b));
            } else {
                if cut_lo > a + 0.5 {
                    next.push((a, cut_lo));
                }
                if cut_hi < b - 0.5 {
                    next.push((cut_hi, b));
                }
            }
        }
        intervals = next;
    }
    intervals.into_iter().filter(|(a, b)| b - a > 0.5).collect()
}

fn generate_flow_ratio_tiles(
    params: &CalibrationParams,
    base_flow_ratio: f64,
    step_pct: f64,
) -> CalibrationOutput {
    let lh = params.layer_height_mm.clamp(0.05, 0.6);
    let lw = params.line_width_mm.clamp(0.2, 1.2);
    let fil_area = std::f64::consts::PI * (params.filament_diameter_mm * 0.5).powi(2);
    let step = (step_pct.abs() / 100.0).clamp(0.005, 0.1);
    let layers = 4usize;
    let mut out = String::with_capacity(48 * 1024);
    cal_preamble(&mut out, "Flow Ratio Tiles", params);
    let ratios: Vec<f64> = (-2..=2)
        .map(|i| (base_flow_ratio * (1.0 + i as f64 * step)).clamp(0.7, 1.3))
        .collect();
    for (i, r) in ratios.iter().enumerate() {
        let _ = writeln!(out, "; TILE {}: flow_ratio={r:.4}", i + 1);
    }
    let tile_w = 18.0;
    let gap = 4.0;
    let start_x = params.center_x - ((tile_w * 5.0 + gap * 4.0) * 0.5);
    let mut last_fan = None;
    for layer in 0..layers {
        let z = params.first_layer_height_mm + layer as f64 * lh;
        let speed = if layer == 0 {
            params.first_layer_speed_mm_s
        } else {
            params.base_speed_mm_s.min(60.0)
        };
        let _ = writeln!(
            out,
            "; LAYER:{layer} Z={z:.3}\nG0 Z{z:.3} F{:.0}",
            params.max_z_speed_mm_s.min(20.0) * 60.0
        );
        emit_cal_layer_state(&mut out, params, layer, &mut last_fan);
        let layer_h = if layer == 0 {
            params.first_layer_height_mm
        } else {
            lh
        };
        for (i, r) in ratios.iter().enumerate() {
            let x0 = start_x + i as f64 * (tile_w + gap);
            let e_per_mm = ((layer_h * lw) / fil_area) * r;
            emit_filled_rect(
                &mut out,
                params,
                x0,
                params.center_y - 9.0,
                x0 + tile_w,
                params.center_y + 9.0,
                lw,
                e_per_mm,
                speed * 60.0,
                layer % 2 == 1,
            );
        }
    }
    let total_h = params.first_layer_height_mm + (layers - 1) as f64 * lh;
    cal_postamble(&mut out, params, total_h);
    CalibrationOutput {
        gcode: out,
        layers,
        total_height_mm: total_h,
        steps: ratios.len(),
    }
}

fn generate_first_layer_patch(
    params: &CalibrationParams,
    base_flow_ratio: f64,
    step_pct: f64,
) -> CalibrationOutput {
    let lh = params.first_layer_height_mm.clamp(0.05, 0.6);
    let lw = params.first_layer_line_width_mm.clamp(0.2, 1.2);
    let fil_area = std::f64::consts::PI * (params.filament_diameter_mm * 0.5).powi(2);
    let step = (step_pct.abs() / 100.0).clamp(0.005, 0.1);
    let mut out = String::with_capacity(24 * 1024);
    cal_preamble(&mut out, "First Layer Squish Patches", params);
    let ratios: Vec<f64> = (-2..=2)
        .map(|i| (base_flow_ratio * (1.0 + i as f64 * step)).clamp(0.7, 1.5))
        .collect();
    let _ = writeln!(
        out,
        "; LAYER:0 Z={lh:.3}\nG0 Z{lh:.3} F{:.0}",
        params.max_z_speed_mm_s.min(20.0) * 60.0
    );
    let mut last_fan = None;
    emit_cal_layer_state(&mut out, params, 0, &mut last_fan);
    let patch_w = 20.0;
    let gap = 4.0;
    let start_x = params.center_x - ((patch_w * 5.0 + gap * 4.0) * 0.5);
    for (i, r) in ratios.iter().enumerate() {
        let _ = writeln!(out, "; PATCH {}: first_layer_flow_ratio={r:.4}", i + 1);
        let x0 = start_x + i as f64 * (patch_w + gap);
        let e_per_mm = ((lh * lw) / fil_area) * r;
        emit_filled_rect(
            &mut out,
            params,
            x0,
            params.center_y - 10.0,
            x0 + patch_w,
            params.center_y + 10.0,
            lw,
            e_per_mm,
            params.first_layer_speed_mm_s * 60.0,
            false,
        );
    }
    cal_postamble(&mut out, params, lh);
    CalibrationOutput {
        gcode: out,
        layers: 1,
        total_height_mm: lh,
        steps: ratios.len(),
    }
}

fn generate_dimensional_coupon(
    params: &CalibrationParams,
    outer_x_mm: f64,
    outer_y_mm: f64,
    hole_small_mm: f64,
    hole_large_mm: f64,
) -> CalibrationOutput {
    let lh = params.layer_height_mm.clamp(0.05, 0.6);
    let lw = params.line_width_mm.clamp(0.2, 1.2);
    let fil_area = std::f64::consts::PI * (params.filament_diameter_mm * 0.5).powi(2);
    let layers = (4.0 / lh).round().max(6.0) as usize;
    let ox = outer_x_mm.clamp(20.0, 100.0);
    let oy = outer_y_mm.clamp(12.0, 60.0);
    let mut out = String::with_capacity(96 * 1024);
    cal_preamble(&mut out, "Dimensional Accuracy Coupon", params);
    let _ = writeln!(
        out,
        "; target: outer={ox:.2}x{oy:.2} mm holes={hole_small_mm:.2}mm,{hole_large_mm:.2}mm"
    );
    let bores = [
        (
            params.center_x - ox * 0.22,
            params.center_y,
            hole_small_mm.clamp(2.0, oy * 0.7) * 0.5 + lw * 0.5,
        ),
        (
            params.center_x + ox * 0.20,
            params.center_y,
            hole_large_mm.clamp(3.0, oy * 0.75) * 0.5 + lw * 0.5,
        ),
    ];
    let keepouts: Vec<(f64, f64, f64)> = bores
        .iter()
        .map(|&(cx, cy, r)| (cx, cy, r + lw * 1.5))
        .collect();
    let mut last_fan = None;
    for layer in 0..layers {
        let z = params.first_layer_height_mm + layer as f64 * lh;
        let layer_h = if layer == 0 {
            params.first_layer_height_mm
        } else {
            lh
        };
        let speed = if layer == 0 {
            params.first_layer_speed_mm_s
        } else {
            params.external_perimeter_speed_mm_s.min(60.0)
        };
        let flow = if layer == 0 {
            params.first_layer_flow_ratio
        } else {
            params.flow_ratio
        };
        let e_per_mm = ((layer_h * lw) / fil_area) * flow;
        let print_f = speed * 60.0;
        let _ = writeln!(
            out,
            "; LAYER:{layer} Z={z:.3}\nG0 Z{z:.3} F{:.0}",
            params.max_z_speed_mm_s.min(20.0) * 60.0
        );
        emit_cal_layer_state(&mut out, params, layer, &mut last_fan);

        let hx = ox * 0.5;
        let hy = oy * 0.5;
        // Two outer perimeter shells
        for ring in 0..2 {
            let inset = lw * 0.5 + ring as f64 * lw;
            emit_closed_rect_perimeter(
                &mut out,
                params,
                params.center_x - hx + inset,
                params.center_y - hy + inset,
                params.center_x + hx - inset,
                params.center_y + hy - inset,
                e_per_mm,
                print_f,
            );
        }
        // Two shells around each reference bore
        let segs = 24usize;
        for &(cx, cy, r_base) in &bores {
            for ring in 0..2 {
                let r = r_base + ring as f64 * lw;
                for k in 0..=segs {
                    let a = (k as f64 / segs as f64) * std::f64::consts::TAU;
                    let px = cx + r * a.cos();
                    let py = cy + r * a.sin();
                    if k == 0 {
                        emit_cal_travel(&mut out, params, px, py);
                    } else {
                        let step_len = std::f64::consts::TAU * r / segs as f64;
                        let _ = writeln!(
                            out,
                            "G1 X{px:.3} Y{py:.3} E{:.5} F{print_f:.0}",
                            step_len * e_per_mm
                        );
                    }
                }
            }
        }
        // Solid floor/top (3 layers each) or sparse connecting infill clipped around bores.
        let is_solid = layer < 3 || layer + 3 >= layers;
        let fill_spacing = if is_solid { lw } else { 2.0 };
        let fill_x0 = params.center_x - hx + lw * 2.0;
        let fill_x1 = params.center_x + hx - lw * 2.0;
        let fill_y0 = params.center_y - hy + lw * 2.0;
        let fill_y1 = params.center_y + hy - lw * 2.0;
        let mut y = fill_y0;
        let fill_speed_f = if layer == 0 {
            print_f
        } else {
            params.base_speed_mm_s.min(80.0) * 60.0
        };
        while y <= fill_y1 + 1e-6 {
            for (a, b) in clip_scanline_excluding_circles(fill_x0, fill_x1, y, &keepouts) {
                emit_cal_travel(&mut out, params, a, y);
                let _ = writeln!(
                    out,
                    "G1 X{b:.3} Y{y:.3} E{:.5} F{fill_speed_f:.0}",
                    (b - a) * e_per_mm
                );
            }
            y += fill_spacing;
        }
    }
    let total_h = params.first_layer_height_mm + (layers - 1) as f64 * lh;
    cal_postamble(&mut out, params, total_h);
    CalibrationOutput {
        gcode: out,
        layers,
        total_height_mm: total_h,
        steps: 1,
    }
}

fn generate_vfa_speed_sweep(
    params: &CalibrationParams,
    start_mm_s: f64,
    end_mm_s: f64,
    step_mm_s: f64,
    band_height_mm: f64,
) -> CalibrationOutput {
    let lh = params.layer_height_mm.clamp(0.05, 0.6);
    let lw = params.line_width_mm.clamp(0.2, 1.2);
    let fil_area = std::f64::consts::PI * (params.filament_diameter_mm * 0.5).powi(2);
    let lo = start_mm_s.min(end_mm_s).clamp(15.0, 350.0);
    let hi = end_mm_s.max(start_mm_s).clamp(lo, 400.0);
    let step = step_mm_s.abs().max(5.0);
    let mut speeds = Vec::new();
    let mut v = lo;
    while v <= hi + 1e-6 {
        speeds.push(v);
        v += step;
    }
    let per_band = (band_height_mm.max(lh * 5.0) / lh).round().max(5.0) as usize;
    let total_layers = speeds.len() * per_band;
    let mut out = String::with_capacity(64 * 1024);
    cal_preamble(&mut out, "VFA Speed Sweep", params);
    let mut last_fan = None;
    for layer in 0..total_layers {
        let band_idx = (layer / per_band).min(speeds.len() - 1);
        let speed = if layer == 0 {
            params.first_layer_speed_mm_s
        } else {
            speeds[band_idx].min(params.max_speed_mm_s)
        };
        let z = params.first_layer_height_mm + layer as f64 * lh;
        let _ = writeln!(
            out,
            "; LAYER:{layer} Z={z:.3} BAND={band_idx} SPEED={speed:.1}\nG0 Z{z:.3} F{:.0}",
            params.max_z_speed_mm_s.min(20.0) * 60.0
        );
        emit_cal_layer_state(&mut out, params, layer, &mut last_fan);
        let layer_h = if layer == 0 {
            params.first_layer_height_mm
        } else {
            lh
        };
        let flow = if layer == 0 {
            params.first_layer_flow_ratio
        } else {
            params.flow_ratio
        };
        let e_per_mm = ((layer_h * lw) / fil_area) * flow;
        let x0 = params.center_x - 30.0;
        let x1 = params.center_x + 30.0;
        let y0 = params.center_y - 10.0;
        let y1 = params.center_y + 10.0;
        if layer == 0 && params.brim_width_mm > 0.0 {
            for b in 1..=2 {
                let pad = b as f64 * lw;
                emit_closed_rect_perimeter(
                    &mut out,
                    params,
                    x0 - pad,
                    y0 - pad,
                    x1 + pad,
                    y1 + pad,
                    e_per_mm,
                    params.first_layer_speed_mm_s * 60.0,
                );
            }
        }
        emit_closed_rect_perimeter(&mut out, params, x0, y0, x1, y1, e_per_mm, speed * 60.0);
    }
    let total_h = params.first_layer_height_mm + (total_layers.saturating_sub(1)) as f64 * lh;
    cal_postamble(&mut out, params, total_h);
    CalibrationOutput {
        gcode: out,
        layers: total_layers,
        total_height_mm: total_h,
        steps: speeds.len(),
    }
}

/// Caliper-derived dimensional calibration results.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DimensionalCalibration {
    pub shrinkage_xy_pct: f64,
    pub xy_hole_compensation_mm: f64,
    pub elephant_foot_compensation_mm: f64,
}

/// Compute XY shrinkage %, hole compensation, and elephant-foot inset from caliper readings.
pub fn compute_dimensional_calibration(
    target_outer_x_mm: f64,
    measured_outer_x_mm: f64,
    target_outer_y_mm: f64,
    measured_outer_y_mm: f64,
    target_hole_mm: f64,
    measured_hole_mm: f64,
    base_lip_extra_mm: f64,
) -> DimensionalCalibration {
    let rx = if target_outer_x_mm > 0.0 && measured_outer_x_mm > 0.0 {
        1.0 - (measured_outer_x_mm / target_outer_x_mm)
    } else {
        0.0
    };
    let ry = if target_outer_y_mm > 0.0 && measured_outer_y_mm > 0.0 {
        1.0 - (measured_outer_y_mm / target_outer_y_mm)
    } else {
        0.0
    };
    let avg_shrink = ((rx + ry) * 0.5 * 100.0).clamp(0.0, 5.0);
    // Positive hole compensation enlarges undersized bores (radius offset).
    let hole_err = if target_hole_mm > 0.0 && measured_hole_mm > 0.0 {
        (target_hole_mm - measured_hole_mm) * 0.5
    } else {
        0.0
    };
    DimensionalCalibration {
        shrinkage_xy_pct: (avg_shrink * 100.0).round() / 100.0,
        xy_hole_compensation_mm: (hole_err.clamp(-1.0, 1.0) * 1000.0).round() / 1000.0,
        elephant_foot_compensation_mm: ((base_lip_extra_mm.max(0.0) * 0.5).clamp(0.0, 1.0)
            * 1000.0)
            .round()
            / 1000.0,
    }
}

/// Write caliper-derived shrinkage (material override) and hole/elephant-foot offsets (`[print]`).
pub fn write_dimensional_results(
    config_dir: &Path,
    machine: &MachineProfile,
    material_id: &str,
    cal: DimensionalCalibration,
) -> Result<Vec<ProfileWrite>> {
    let material_id = normalize_material_id(material_id);
    let mat_path = config_dir.join("materials.toml");
    let mat_section = format!("materials.{material_id}.overrides.{}", machine.machine.id);
    let mat_orig =
        std::fs::read_to_string(&mat_path).map_err(|e| Error::io(mat_path.display(), e))?;
    let mat_upd = upsert_toml_key(
        &mat_orig,
        &mat_section,
        "shrinkage_xy_pct",
        &format!("{:.2}", cal.shrinkage_xy_pct),
    );
    validate_materials_toml(&mat_path, &mat_upd)?;
    atomic_write(&mat_path, &mat_upd)?;

    let mach_path = config::machine_path(config_dir, &machine.machine.id)?;
    let mach_orig =
        std::fs::read_to_string(&mach_path).map_err(|e| Error::io(mach_path.display(), e))?;
    let mut mach_upd = upsert_toml_key(
        &mach_orig,
        "print",
        "xy_hole_compensation_mm",
        &format!("{:.3}", cal.xy_hole_compensation_mm),
    );
    mach_upd = upsert_toml_key(
        &mach_upd,
        "print",
        "elephant_foot_compensation_mm",
        &format!("{:.3}", cal.elephant_foot_compensation_mm),
    );
    validate_machine_toml(&mach_path, &mach_upd)?;
    atomic_write(&mach_path, &mach_upd)?;

    Ok(vec![
        ProfileWrite {
            path: mat_path,
            section: mat_section,
            key: "shrinkage_xy_pct".to_string(),
            value: cal.shrinkage_xy_pct,
        },
        ProfileWrite {
            path: mach_path.clone(),
            section: "print".to_string(),
            key: "xy_hole_compensation_mm".to_string(),
            value: cal.xy_hole_compensation_mm,
        },
        ProfileWrite {
            path: mach_path,
            section: "print".to_string(),
            key: "elephant_foot_compensation_mm".to_string(),
            value: cal.elephant_foot_compensation_mm,
        },
    ])
}

/// Append a `[low_mm_s, high_mm_s]` VFA dodge band into `[traits.motion].avoid_speed_bands`.
pub fn append_vfa_band(
    config_dir: &Path,
    machine: &MachineProfile,
    low_mm_s: f64,
    high_mm_s: f64,
) -> Result<PathBuf> {
    if !low_mm_s.is_finite() || !high_mm_s.is_finite() || high_mm_s <= low_mm_s || low_mm_s <= 0.0 {
        return Err(Error::config(
            "VFA speed band must have 0 < low < high mm/s",
        ));
    }
    let path = config::machine_path(config_dir, &machine.machine.id)?;
    let original = std::fs::read_to_string(&path).map_err(|e| Error::io(path.display(), e))?;
    let mut bands = machine
        .traits
        .as_ref()
        .and_then(|t| t.motion.as_ref())
        .map(|m| m.avoid_speed_bands.clone())
        .unwrap_or_default();
    bands.push([low_mm_s, high_mm_s]);
    let encoded: Vec<String> = bands
        .iter()
        .map(|[a, b]| format!("[{a:.1}, {b:.1}]"))
        .collect();
    let updated = upsert_toml_key(
        &original,
        "traits.motion",
        "avoid_speed_bands",
        &format!("[{}]", encoded.join(", ")),
    );
    validate_machine_toml(&path, &updated)?;
    atomic_write(&path, &updated)?;
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{load_machine, load_materials, resolve_for_print};

    struct TestDir(PathBuf);

    impl TestDir {
        fn join(&self, name: &str) -> PathBuf {
            self.0.join(name)
        }
    }

    impl Drop for TestDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn test_config_dir(name: &str) -> TestDir {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "slicebear-calibration-{name}-{}-{nanos}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        for file in ["bearpole.toml", "3dls.toml", "materials.toml"] {
            std::fs::copy(crate::paths::config_file(file), dir.join(file)).unwrap();
        }
        TestDir(dir)
    }

    fn bear_params() -> CalibrationParams {
        let profile = load_machine(&crate::paths::config_file("bearpole.toml")).unwrap();
        let resolved = resolve_for_print(&profile, "functional", "pla").unwrap();
        let library = load_materials(&crate::paths::config_file("materials.toml")).unwrap();
        let material = library.materials.get("pla").unwrap().resolved("bearpole");
        CalibrationParams::from_profiles(&resolved, &material, "functional")
    }

    #[test]
    fn profile_params_follow_the_selected_machine_and_material() {
        let params = bear_params();
        assert_eq!(params.firmware, Firmware::Klipper);
        assert_eq!(params.center_x, 0.0);
        assert_eq!(params.center_y, 0.0);
        assert_eq!(params.nozzle_temp_c, 210.0);
        assert_eq!(params.first_layer_nozzle_temp_c, 225.0);
        assert_eq!(params.bed_temp_c, 65.0);
        assert_eq!(params.fan_min_pct, 4.0);
        assert_eq!(params.fan_max_pct, 8.0);
        assert_eq!(params.disable_fan_first_layers, 3);
        assert_eq!(params.full_fan_speed_layer, 5);
        assert_eq!(params.flow_limit_mm3_s, 14.1);
        assert_eq!(params.base_speed_mm_s, 120.0);
        assert_eq!(params.external_perimeter_speed_mm_s, 66.0);
        assert_eq!(params.first_layer_speed_mm_s, 25.0);
        assert_eq!(params.travel_speed_mm_s, 280.0);
        assert_eq!(params.max_speed_mm_s, 350.0);
        assert_eq!(params.max_print_speed_mm_s, 180.0);
        assert_eq!(params.max_z_speed_mm_s, 200.0);
        assert_eq!(params.layer_height_mm, 0.2);
        assert_eq!(params.first_layer_height_mm, 0.25);
        assert_eq!(params.line_width_mm, 0.45);
        assert_eq!(params.first_layer_line_width_mm, 0.50);
        assert!(params.start_gcode.contains("START_PRINT"));
        assert!(params.end_gcode.contains("AUTO_SHUTDOWN"));
        assert_eq!(params.preset_id, "functional");
    }

    #[test]
    fn a_box_bed_uses_its_physical_centre() {
        let profile = load_machine(&crate::paths::config_file("3dls.toml")).unwrap();
        let resolved = resolve_for_print(&profile, "functional", "pla").unwrap();
        let library = load_materials(&crate::paths::config_file("materials.toml")).unwrap();
        let material = library.materials.get("pla").unwrap().resolved("3dls");
        let params = CalibrationParams::from_profiles(&resolved, &material, "functional");
        assert_eq!(params.firmware, Firmware::Marlin);
        assert_eq!(params.center_x, 117.5);
        assert_eq!(params.center_y, 117.5);
        assert_eq!(params.flow_limit_mm3_s, 22.0);
        assert_eq!(params.max_z_speed_mm_s, 12.0);
    }

    #[test]
    fn suggested_ranges_follow_the_profile() {
        let params = bear_params();
        assert_eq!(params.suggested_temp_range(), (220.0, 190.0, 5.0));
        assert_eq!(params.suggested_pa_range(), (0.0, 0.08, 0.01));
        assert_eq!(params.suggested_flow_range(), (8.0, 16.5, 2.5));
    }

    #[test]
    fn low_flow_range_fits_the_editor() {
        let mut params = bear_params();
        params.flow_limit_mm3_s = 3.5;
        let (start, end, _) = params.suggested_flow_range();
        assert_eq!((start, end), (2.0, 4.5));
    }

    #[test]
    fn three_dls_flow_tower_reaches_its_limit() {
        let profile = load_machine(&crate::paths::config_file("3dls.toml")).unwrap();
        let resolved = resolve_for_print(&profile, "functional", "pla").unwrap();
        let library = load_materials(&crate::paths::config_file("materials.toml")).unwrap();
        let material = library.materials.get("pla").unwrap().resolved("3dls");
        let params = CalibrationParams::from_profiles(&resolved, &material, "functional");
        assert_eq!(params.full_fan_layer(), 3);
        let (start, end, step) = params.suggested_flow_range();
        assert_eq!((start, end, step), (13.0, 25.5, 2.5));
        let out = generate(
            &CalibrationKind::MaxFlowTower {
                start_mm3_s: start,
                end_mm3_s: end,
                step_mm3_s: step,
                step_height_mm: 5.0,
            },
            &params,
        );
        assert_eq!(out.steps, 6);
        assert!(out.gcode.contains("; flow test line width: 0.850 mm"));
        assert!(out
            .gcode
            .contains("; CALIBRATION_FLOW=25.5 mm3/s SPEED=150.0 mm/s"));
        assert!(!out.gcode.contains("target speed clipped"));
        let first_layer = out.gcode.split("; LAYER:1 ").next().unwrap();
        assert!(first_layer.contains("F1500"), "{first_layer}");
    }

    #[test]
    fn temp_tower_waits_at_every_step() {
        let out = generate(
            &CalibrationKind::TempTower {
                start_c: 220.0,
                end_c: 210.0,
                step_c: 10.0,
                step_height_mm: 5.0,
            },
            &bear_params(),
        );
        assert_eq!(out.steps, 2);
        assert!(out.gcode.contains("; profile: Bearpole / PLA / functional"));
        // One wait after the start macro and one at each temp band.
        assert_eq!(out.gcode.matches("M109 S").count(), 3);
        let blocks: Vec<&str> = out.gcode.split("; CALIBRATION_TEMP").skip(1).collect();
        assert_eq!(blocks.len(), 2);
        for block in blocks {
            assert!(
                block[..block.len().min(300)].contains("M109 S"),
                "band has no temperature wait: {block:?}"
            );
        }
    }

    #[test]
    fn calibration_gcode_has_client_thumbnails() {
        let out = generate(
            &CalibrationKind::TempTower {
                start_c: 220.0,
                end_c: 215.0,
                step_c: 5.0,
                step_height_mm: 5.0,
            },
            &bear_params(),
        );
        assert_eq!(out.gcode.matches("; thumbnail begin ").count(), 3);
        assert!(out.gcode.contains("; thumbnail begin 48x48 "));
        let lines: Vec<&str> = out.gcode.lines().collect();
        let first_command = lines
            .iter()
            .position(|line| {
                let line = line.trim();
                !line.is_empty() && !line.starts_with(';')
            })
            .unwrap();
        let last_end = lines
            .iter()
            .rposition(|line| *line == "; thumbnail end")
            .unwrap();
        assert!(last_end < first_command);
    }

    #[test]
    fn profile_macros_are_rendered_with_placeholder_values() {
        let params = CalibrationParams {
            machine_name: "Test".to_string(),
            bed_temp_c: 60.0,
            start_gcode: "M117 START BED={bed_temp} M={machine}".to_string(),
            end_gcode: "M117 END {material}".to_string(),
            ..CalibrationParams::default()
        };
        let out = generate(
            &CalibrationKind::TempTower {
                start_c: 220.0,
                end_c: 220.0,
                step_c: 10.0,
                step_height_mm: 5.0,
            },
            &params,
        );
        assert!(out.gcode.contains("M117 START BED=60 M=Test"));
        assert!(out.gcode.contains("M117 END PLA"));
        assert!(!out.gcode.contains("G28"), "fallback must not run");
    }

    #[test]
    fn fan_curve_uses_the_material_values() {
        let params = bear_params();
        assert_eq!(params.fan_pct(0), 0.0);
        assert_eq!(params.fan_pct(2), 0.0);
        assert!((params.fan_pct(3) - 4.0).abs() < 1e-9);
        assert!((params.fan_pct(4) - 6.0).abs() < 1e-9);
        assert!((params.fan_pct(5) - 8.0).abs() < 1e-9);
        let out = generate(
            &CalibrationKind::TempTower {
                start_c: 220.0,
                end_c: 215.0,
                step_c: 5.0,
                step_height_mm: 5.0,
            },
            &params,
        );
        assert!(out.gcode.contains("M106 S0"));
        assert!(out.gcode.contains("M106 S10"));
        assert!(out.gcode.contains("M106 S15"));
        assert!(out.gcode.contains("M106 S20"));
    }

    #[test]
    fn print_and_z_feeds_stay_within_the_profile_limits() {
        let mut params = bear_params();
        params.max_print_speed_mm_s = 100.0;
        params.max_speed_mm_s = 120.0;
        params.max_z_speed_mm_s = 12.0;
        params.travel_speed_mm_s = 180.0;
        params.base_speed_mm_s = 200.0;
        params.external_perimeter_speed_mm_s = 200.0;
        params.first_layer_speed_mm_s = 200.0;
        params.flow_limit_mm3_s = 15.0;
        let out = generate(
            &CalibrationKind::TempTower {
                start_c: 220.0,
                end_c: 215.0,
                step_c: 5.0,
                step_height_mm: 5.0,
            },
            &params,
        );
        for line in out.gcode.lines() {
            let feed = line
                .split_whitespace()
                .find_map(|token| token.strip_prefix('F'))
                .and_then(|value| value.parse::<f64>().ok());
            if line.starts_with("G1 ") {
                assert!(feed.unwrap() <= 100.0 * 60.0 + 1e-6, "{line}");
            }
            if line.starts_with("G0 Z") {
                assert!(feed.unwrap() <= 12.0 * 60.0 + 1e-6, "{line}");
            }
        }
    }

    #[test]
    fn max_flow_tower_reports_a_clipped_band() {
        let mut params = bear_params();
        params.max_print_speed_mm_s = 200.0;
        params.max_speed_mm_s = 350.0;
        params.layer_height_mm = 0.2;
        params.line_width_mm = 0.45;
        params.first_layer_height_mm = 0.2;
        params.first_layer_line_width_mm = 0.45;
        let out = generate(
            &CalibrationKind::MaxFlowTower {
                start_mm3_s: 10.0,
                end_mm3_s: 50.0,
                step_mm3_s: 10.0,
                step_height_mm: 5.0,
            },
            &params,
        );
        assert!(out.gcode.contains("target speed clipped to 200.0 mm/s"));
        assert!(out.gcode.contains("actual 40.0 mm3/s"));
    }

    #[test]
    fn writes_a_temperature_result_to_the_machine_override() {
        let dir = test_config_dir("temp");
        let machine = load_machine(&dir.join("bearpole.toml")).unwrap();
        let write = write_result(
            &dir.0,
            &machine,
            "pla",
            CalibrationResultKind::NozzleTemp,
            205.0,
        )
        .unwrap();
        assert_eq!(write.key, "nozzle_temp_c");
        let text = std::fs::read_to_string(&write.path).unwrap();
        assert!(text.contains("nozzle_temp_c = 205"));
        assert!(text.contains("# Lion PLA Delta temperature"));
        let library = load_materials(&dir.join("materials.toml")).unwrap();
        assert_eq!(
            library
                .materials
                .get("pla")
                .unwrap()
                .resolved("bearpole")
                .nozzle_temp_c,
            205.0
        );
    }

    #[test]
    fn writes_a_flow_result_to_the_machine_override() {
        let dir = test_config_dir("flow");
        let machine = load_machine(&dir.join("bearpole.toml")).unwrap();
        write_result(
            &dir.0,
            &machine,
            "pla",
            CalibrationResultKind::MaxFlow,
            16.5,
        )
        .unwrap();
        let library = load_materials(&dir.join("materials.toml")).unwrap();
        assert_eq!(
            library
                .materials
                .get("pla")
                .unwrap()
                .resolved("bearpole")
                .max_volumetric_flow_mm3_s,
            16.5
        );
    }

    #[test]
    fn writes_marlin_pressure_advance_to_the_material() {
        let dir = test_config_dir("pa-marlin");
        let machine = load_machine(&dir.join("3dls.toml")).unwrap();
        write_result(
            &dir.0,
            &machine,
            "pla",
            CalibrationResultKind::PressureAdvance,
            0.05,
        )
        .unwrap();
        let text = std::fs::read_to_string(dir.join("materials.toml")).unwrap();
        assert!(text.contains("linear_advance_k = 0.0500"));
        let library = load_materials(&dir.join("materials.toml")).unwrap();
        assert_eq!(
            library
                .materials
                .get("pla")
                .unwrap()
                .resolved("3dls")
                .linear_advance_k,
            Some(0.05)
        );
    }

    #[test]
    fn writes_klipper_pressure_advance_to_the_machine() {
        let dir = test_config_dir("pa-klipper");
        let machine = load_machine(&dir.join("bearpole.toml")).unwrap();
        write_result(
            &dir.0,
            &machine,
            "pla",
            CalibrationResultKind::PressureAdvance,
            0.04,
        )
        .unwrap();
        let text = std::fs::read_to_string(dir.join("bearpole.toml")).unwrap();
        assert!(text.contains("[extruder.pressure_advance]"));
        assert!(text.contains("outer_wall = 0.0400"));
        let reloaded = load_machine(&dir.join("bearpole.toml")).unwrap();
        assert_eq!(reloaded.extruder.pressure_advance.outer_wall, Some(0.04));
    }

    #[test]
    fn an_out_of_range_result_leaves_the_profile_unchanged() {
        let dir = test_config_dir("bad-result");
        let machine = load_machine(&dir.join("bearpole.toml")).unwrap();
        let path = dir.join("materials.toml");
        let before = std::fs::read_to_string(&path).unwrap();
        let error = write_result(
            &dir.0,
            &machine,
            "pla",
            CalibrationResultKind::NozzleTemp,
            400.0,
        )
        .unwrap_err()
        .to_string();
        assert!(error.contains("nozzle_temp_c"), "{error}");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), before);
    }

    #[test]
    fn temp_tower_emits_descending_temperatures() {
        let out = generate(
            &CalibrationKind::TempTower {
                start_c: 220.0,
                end_c: 190.0,
                step_c: 10.0,
                step_height_mm: 5.0,
            },
            &CalibrationParams::default(),
        );
        assert_eq!(out.steps, 4);
        assert!(out.gcode.contains("M104 S220"));
        assert!(out.gcode.contains("M104 S210"));
        assert!(out.gcode.contains("M104 S200"));
        assert!(out.gcode.contains("M104 S190"));
    }

    #[test]
    fn pa_tower_emits_klipper_and_marlin_commands() {
        let kind = CalibrationKind::PressureAdvanceTower {
            start_pa: 0.0,
            end_pa: 0.06,
            step_pa: 0.02,
            step_height_mm: 5.0,
            smooth_time_s: Some(0.04),
        };
        let klipper = generate(&kind, &CalibrationParams::default());
        assert_eq!(klipper.steps, 4);
        assert!(klipper
            .gcode
            .contains("SET_PRESSURE_ADVANCE ADVANCE=0.0400 SMOOTH_TIME=0.040"));

        let marlin_params = CalibrationParams {
            firmware: Firmware::Marlin,
            ..CalibrationParams::default()
        };
        let marlin = generate(&kind, &marlin_params);
        assert!(marlin.gcode.contains("M900 K0.0400"));
    }

    #[test]
    fn max_flow_tower_scales_feedrate_per_band() {
        let out = generate(
            &CalibrationKind::MaxFlowTower {
                start_mm3_s: 10.0,
                end_mm3_s: 20.0,
                step_mm3_s: 5.0,
                step_height_mm: 4.0,
            },
            &CalibrationParams::default(),
        );
        assert_eq!(out.steps, 3);
        assert!(out.gcode.contains("CALIBRATION_FLOW=10.0 mm3/s"));
        assert!(out.gcode.contains("CALIBRATION_FLOW=15.0 mm3/s"));
        assert!(out.gcode.contains("CALIBRATION_FLOW=20.0 mm3/s"));
    }

    #[test]
    fn calibration_tower_emits_brim_on_layer_zero_only() {
        let mut params = bear_params();
        params.brim_width_mm = 6.0;
        let kind = CalibrationKind::MaxFlowTower {
            start_mm3_s: 10.0,
            end_mm3_s: 15.0,
            step_mm3_s: 5.0,
            step_height_mm: 2.0,
        };
        let out = generate(&kind, &params);
        let l0_end = out.gcode.find("; LAYER:1 ").expect("layer 1 marker");
        assert!(out.gcode[..l0_end].contains("; brim:"));
        assert!(!out.gcode[l0_end..].contains("; brim:"));

        params.brim_width_mm = 0.0;
        let no_brim = generate(&kind, &params);
        assert!(!no_brim.gcode.contains("; brim:"));
    }

    #[test]
    fn calibration_tower_emits_tactile_band_grooves() {
        let params = bear_params();
        let kind = CalibrationKind::MaxFlowTower {
            start_mm3_s: 10.0,
            end_mm3_s: 15.0,
            step_mm3_s: 5.0,
            step_height_mm: 2.0,
        };
        let out = generate(&kind, &params);
        let b1 = out.gcode.find("BAND=1").expect("band 1 marker");
        assert!(!out.gcode[..b1].contains("; band groove:"));
        assert!(out.gcode[b1..].contains("; band groove: band 1"));
    }

    #[test]
    fn calibration_caps_first_layer_accel_and_detects_bowden_pa_range() {
        let mut params = bear_params();
        params.first_layer_accel_mm_s2 = 500.0;
        params.max_accel_mm_s2 = 4000.0;
        let out = generate(
            &CalibrationKind::TempTower {
                start_c: 220.0,
                end_c: 215.0,
                step_c: 5.0,
                step_height_mm: 5.0,
            },
            &params,
        );
        let l1 = out.gcode.find("; LAYER:1 ").unwrap();
        assert!(out.gcode[..l1].contains("SET_VELOCITY_LIMIT ACCEL=500"));
        assert!(out.gcode[l1..].contains("SET_VELOCITY_LIMIT ACCEL=4000"));

        let bowden = CalibrationParams {
            pressure_advance: None,
            is_bowden: true,
            ..CalibrationParams::default()
        };
        assert_eq!(bowden.suggested_pa_range(), (0.20, 0.80, 0.10));
    }

    #[test]
    fn enclosure_headers_and_four_new_calibrations_work() {
        let mut params = bear_params();
        params.has_aux_fan = true;
        params.aux_fan_index = 2;
        params.aux_fan_pct = 50.0;
        params.has_exhaust_fan = true;
        params.exhaust_fan_index = 3;
        params.end_exhaust_fan_pct = 80.0;
        params.chamber_temp_c = 50.0;
        params.heat_soak_min = 2.0;

        let flow_tiles = generate(
            &CalibrationKind::FlowRatioTiles {
                base_flow_ratio: 1.0,
                step_pct: 2.0,
            },
            &params,
        );
        assert_eq!(flow_tiles.steps, 5);
        assert!(flow_tiles.gcode.contains("G4 P120000"));
        assert!(flow_tiles.gcode.contains("M106 P2 S128"));
        assert!(flow_tiles.gcode.contains("M106 P3 S204"));
        assert!(flow_tiles.gcode.contains("passive enclosure"));

        let fl = generate(
            &CalibrationKind::FirstLayerPatch {
                base_flow_ratio: 1.05,
                step_pct: 2.0,
            },
            &params,
        );
        assert_eq!(fl.layers, 1);
        assert_eq!(fl.steps, 5);

        let dim = generate(
            &CalibrationKind::DimensionalCoupon {
                outer_x_mm: 40.0,
                outer_y_mm: 20.0,
                hole_small_mm: 5.0,
                hole_large_mm: 10.0,
            },
            &params,
        );
        assert!(dim.gcode.contains("target: outer=40.00x20.00"));
        let l0_end = dim.gcode.find("; LAYER:1 ").unwrap();
        assert!(dim.gcode[..l0_end].contains("SET_VELOCITY_LIMIT ACCEL=500"));
        assert!(dim.gcode[l0_end..].contains("SET_VELOCITY_LIMIT ACCEL=4000"));
        assert!(dim.gcode.contains("G1 E-"), "expected travel retractions");
        // Verify circle clipping excludes bore interiors while leaving solid fill segments.
        let clipped = clip_scanline_excluding_circles(-19.0, 19.0, 0.0, &[(-8.8, 0.0, 3.6)]);
        assert_eq!(clipped.len(), 2);
        assert!((clipped[0].1 - (-12.4)).abs() < 1e-6 && (clipped[1].0 - (-5.2)).abs() < 1e-6);
        // Flow tiles must emit part cooling updates on upper layers.
        assert!(flow_tiles.gcode.contains("M106 S") || flow_tiles.gcode.contains("M107"));

        let vfa = generate(
            &CalibrationKind::VfaSpeedSweep {
                start_mm_s: 40.0,
                end_mm_s: 120.0,
                step_mm_s: 20.0,
                band_height_mm: 2.0,
            },
            &params,
        );
        assert_eq!(vfa.steps, 5);

        let cal = compute_dimensional_calibration(40.0, 39.76, 20.0, 19.88, 10.0, 9.7, 0.2);
        assert!((cal.shrinkage_xy_pct - 0.6).abs() < 0.02);
        assert!((cal.xy_hole_compensation_mm - 0.15).abs() < 0.01);
        assert!((cal.elephant_foot_compensation_mm - 0.10).abs() < 0.01);

        let dir = test_config_dir("dim-vfa-write");
        let machine = load_machine(&dir.join("bearpole.toml")).unwrap();
        let writes = write_dimensional_results(&dir.0, &machine, "asa", cal).unwrap();
        assert_eq!(writes.len(), 3);
        let mats = load_materials(&dir.join("materials.toml")).unwrap();
        let asa = mats.get("asa").unwrap().resolved("bearpole");
        assert!((asa.shrinkage_xy_pct - cal.shrinkage_xy_pct).abs() < 1e-6);

        append_vfa_band(&dir.0, &machine, 70.0, 90.0).unwrap();
        let reloaded = load_machine(&dir.join("bearpole.toml")).unwrap();
        assert_eq!(
            reloaded.traits.unwrap().motion.unwrap().avoid_speed_bands,
            vec![[70.0, 90.0]]
        );
    }
}
