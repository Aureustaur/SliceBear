//! 1-Print Master Calibration Plate generator and multi-result profile writer.
//!
//! Because SliceBear emits procedural G-code directly, every zone on the plate gets
//! isolated parameters on the exact same layer (per-tile extrusion multiplier, scoped
//! `SET_PRESSURE_ADVANCE` / `M900` restored immediately after the PA chevron, per-zone
//! retract/wipe lengths, and per-wall speeds) inside a compact `<= 104 × 80 mm` layout
//! that fits 120×120 mm printers, deltas, and CoreXY machines.
//!
//! Two temperature strategies are supported:
//! - [`MasterCalMode::NewSpool`] (locked nozzle temp): First-Layer, Flow Ratio,
//!   Dimensional & Holes, PA Chevron, Retract & Wipe posts, plus optional Max Flow or
//!   VFA Speed Sweep fin.
//! - [`MasterCalMode::ColdStart`] (staged temp): flat coupons finish at locked nominal
//!   temp through `z = 4.0 mm`, then a 5-zone Temp & Bridge tower steps temperature
//!   above `4.0 mm`. PA, Retract, Max Flow, and VFA are disabled in this mode so they
//!   never fight changing temperature.

use std::fmt::Write as _;
use std::path::Path;

use crate::calibration::{
    self, cal_postamble, cal_preamble, clip_scanline_excluding_circles, emit_cal_layer_state,
    emit_cal_travel, emit_closed_rect_perimeter, emit_filled_rect, pa_command, CalibrationOutput,
    CalibrationParams, CalibrationResultKind, DimensionalCalibration, ProfileWrite,
};
use crate::config::MachineProfile;
use crate::error::{Error, Result};

const RETRACT_ZONES: usize = 5;
const TEMP_ZONES: usize = 5;
const MAX_FLOW_BANDS: usize = 6;
const VFA_BANDS: usize = 8;

/// Temperature strategy for the 1-Print Master Calibration Plate.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MasterCalMode {
    /// Locked nozzle temperature across all layers (cleanest physics).
    NewSpool,
    /// Flat coupons at nominal temp up to `4.0 mm`, then 5-zone Temp & Bridge tower above.
    ColdStart,
}

impl MasterCalMode {
    pub fn slug(self) -> &'static str {
        match self {
            Self::NewSpool => "new-spool",
            Self::ColdStart => "cold-start",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::NewSpool => "New Spool (Locked Temp)",
            Self::ColdStart => "Cold-Start (Temp Tower above 4 mm)",
        }
    }
}

/// Optional back-right single-wall test fin in [`MasterCalMode::NewSpool`] mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MasterOptionalFin {
    None,
    MaxFlow,
    VfaSweep,
}

impl MasterOptionalFin {
    pub fn label(self) -> &'static str {
        match self {
            Self::None => "Off",
            Self::MaxFlow => "Max Flow",
            Self::VfaSweep => "VFA Sweep",
        }
    }
}

/// Toggleable configuration and sweep ranges for a 1-Print Master Calibration Plate.
#[derive(Debug, Clone, PartialEq)]
pub struct MasterCalConfig {
    pub mode: MasterCalMode,
    pub include_first_layer: bool,
    pub include_flow_ratio: bool,
    pub include_dimensional: bool,
    pub include_pa: bool,
    pub include_retract: bool,
    pub optional_fin: MasterOptionalFin,
    pub first_layer_step_pct: f64,
    pub flow_ratio_step_pct: f64,
    pub pa_start: f64,
    pub pa_end: f64,
    pub pa_bands: usize,
    pub retract_start_mm: f64,
    pub retract_step_mm: f64,
    pub wipe_start_mm: f64,
    pub wipe_step_mm: f64,
    pub max_flow_start_mm3_s: f64,
    pub max_flow_end_mm3_s: f64,
    pub vfa_start_mm_s: f64,
    pub vfa_end_mm_s: f64,
    pub temp_start_c: f64,
    pub temp_step_c: f64,
}

impl MasterCalConfig {
    /// Locked-temperature preset for dialing in a new spool or filament brand.
    pub fn new_spool(params: &CalibrationParams) -> Self {
        let (pa_start, pa_end, _) = params.suggested_pa_range();
        let (flow_start, flow_end, _) = params.suggested_flow_range();
        let (ret_start, ret_step) = if params.is_bowden {
            (2.0, 0.75)
        } else {
            (0.4, 0.3)
        };
        Self {
            mode: MasterCalMode::NewSpool,
            include_first_layer: true,
            include_flow_ratio: true,
            include_dimensional: true,
            include_pa: true,
            include_retract: true,
            optional_fin: MasterOptionalFin::None,
            first_layer_step_pct: 2.0,
            flow_ratio_step_pct: 2.0,
            pa_start,
            pa_end,
            pa_bands: 8,
            retract_start_mm: ret_start,
            retract_step_mm: ret_step,
            wipe_start_mm: 0.0,
            wipe_step_mm: 0.5,
            max_flow_start_mm3_s: flow_start,
            max_flow_end_mm3_s: flow_end,
            vfa_start_mm_s: 40.0,
            vfa_end_mm_s: 180.0,
            temp_start_c: (params.nozzle_temp_c - 10.0).clamp(150.0, 280.0),
            temp_step_c: 5.0,
        }
    }

    /// Locked-temperature preset including the Max Volumetric Flow fin.
    pub fn full_machine_material(params: &CalibrationParams) -> Self {
        let mut cfg = Self::new_spool(params);
        cfg.optional_fin = MasterOptionalFin::MaxFlow;
        cfg
    }

    /// Staged cold-start preset: flat coupons at nominal temp, then 5-zone Temp & Bridge tower.
    pub fn cold_start(params: &CalibrationParams) -> Self {
        let mut cfg = Self::new_spool(params);
        cfg.mode = MasterCalMode::ColdStart;
        cfg.include_pa = false;
        cfg.include_retract = false;
        cfg.optional_fin = MasterOptionalFin::None;
        cfg
    }

    pub fn first_layer_ratios(&self, base: f64) -> [f64; 5] {
        let step = (self.first_layer_step_pct.abs() / 100.0).clamp(0.005, 0.1);
        [
            (base * (1.0 - 2.0 * step)).clamp(0.7, 1.5),
            (base * (1.0 - step)).clamp(0.7, 1.5),
            base.clamp(0.7, 1.5),
            (base * (1.0 + step)).clamp(0.7, 1.5),
            (base * (1.0 + 2.0 * step)).clamp(0.7, 1.5),
        ]
    }

    pub fn flow_ratios(&self, base: f64) -> [f64; 5] {
        let step = (self.flow_ratio_step_pct.abs() / 100.0).clamp(0.005, 0.1);
        [
            (base * (1.0 - 2.0 * step)).clamp(0.7, 1.3),
            (base * (1.0 - step)).clamp(0.7, 1.3),
            base.clamp(0.7, 1.3),
            (base * (1.0 + step)).clamp(0.7, 1.3),
            (base * (1.0 + 2.0 * step)).clamp(0.7, 1.3),
        ]
    }

    pub fn pa_values(&self) -> Vec<f64> {
        let count = self.pa_bands.clamp(4, 12);
        let lo = self.pa_start.max(0.0);
        let hi = self.pa_end.max(0.0);
        let denom = (count.saturating_sub(1)).max(1) as f64;
        (0..count)
            .map(|i| lo + (hi - lo) * (i as f64 / denom))
            .collect()
    }

    pub fn retract_wipe_zones(&self) -> [(f64, f64); RETRACT_ZONES] {
        let mut out = [(0.0, 0.0); RETRACT_ZONES];
        for (i, slot) in out.iter_mut().enumerate() {
            let ret = (self.retract_start_mm + self.retract_step_mm * i as f64).clamp(0.0, 5.0);
            let wipe = (self.wipe_start_mm + self.wipe_step_mm * i as f64).clamp(0.0, 6.0);
            *slot = (ret, wipe);
        }
        out
    }

    pub fn max_flow_values(&self) -> [f64; MAX_FLOW_BANDS] {
        let lo = self.max_flow_start_mm3_s.max(0.5);
        let hi = self.max_flow_end_mm3_s.max(lo);
        let denom = (MAX_FLOW_BANDS - 1) as f64;
        let mut out = [0.0; MAX_FLOW_BANDS];
        for (i, slot) in out.iter_mut().enumerate() {
            *slot = lo + (hi - lo) * (i as f64 / denom);
        }
        out
    }

    pub fn vfa_speeds(&self, max_speed: f64) -> [f64; VFA_BANDS] {
        let lo = self
            .vfa_start_mm_s
            .min(self.vfa_end_mm_s)
            .clamp(15.0, 350.0);
        let hi = self
            .vfa_end_mm_s
            .max(self.vfa_start_mm_s)
            .clamp(lo, max_speed.max(lo).min(400.0));
        let denom = (VFA_BANDS - 1) as f64;
        let mut out = [0.0; VFA_BANDS];
        for (i, slot) in out.iter_mut().enumerate() {
            *slot = lo + (hi - lo) * (i as f64 / denom);
        }
        out
    }

    pub fn temp_zones(&self) -> [f64; TEMP_ZONES] {
        let mut out = [0.0; TEMP_ZONES];
        for (i, slot) in out.iter_mut().enumerate() {
            *slot = (self.temp_start_c + self.temp_step_c * i as f64).clamp(150.0, 300.0);
        }
        out
    }
}

/// Measured results from a printed Master Calibration Plate. Only `Some(...)` fields are written.
#[derive(Debug, Clone, Default)]
pub struct MasterCalResults {
    pub first_layer_flow_ratio: Option<f64>,
    pub first_layer_z_offset_mm: Option<f64>,
    pub flow_ratio: Option<f64>,
    pub dimensional: Option<DimensionalCalibration>,
    pub pressure_advance: Option<f64>,
    pub retract_override_mm: Option<f64>,
    pub wipe_mm: Option<f64>,
    pub max_volumetric_flow_mm3_s: Option<f64>,
    pub vfa_band: Option<(f64, f64)>,
    pub nozzle_temp_c: Option<f64>,
}

/// Summary of every TOML key updated by [`write_master_results`].
#[derive(Debug, Clone)]
pub struct MasterWriteReport {
    pub writes: Vec<ProfileWrite>,
    pub vfa_band_saved: Option<(f64, f64)>,
}

/// Write every checked Master Plate measurement into `<machine>.toml` and/or `materials.toml`.
pub fn write_master_results(
    config_dir: &Path,
    machine: &MachineProfile,
    material_id: &str,
    results: &MasterCalResults,
) -> Result<MasterWriteReport> {
    let mut writes = Vec::new();
    let mut vfa_band_saved = None;

    let singles = [
        (CalibrationResultKind::NozzleTemp, results.nozzle_temp_c),
        (
            CalibrationResultKind::FirstLayerFlowRatio,
            results.first_layer_flow_ratio,
        ),
        (
            CalibrationResultKind::FirstLayerZOffset,
            results.first_layer_z_offset_mm,
        ),
        (CalibrationResultKind::FlowRatio, results.flow_ratio),
        (
            CalibrationResultKind::PressureAdvance,
            results.pressure_advance,
        ),
        (
            CalibrationResultKind::RetractOverride,
            results.retract_override_mm,
        ),
        (CalibrationResultKind::WipeMm, results.wipe_mm),
        (
            CalibrationResultKind::MaxFlow,
            results.max_volumetric_flow_mm3_s,
        ),
    ];
    for (kind, value) in singles {
        if let Some(v) = value {
            writes.push(calibration::write_result(
                config_dir,
                machine,
                material_id,
                kind,
                v,
            )?);
        }
    }
    if let Some(dim) = results.dimensional {
        writes.extend(calibration::write_dimensional_results(
            config_dir,
            machine,
            material_id,
            dim,
        )?);
    }
    if let Some((lo, hi)) = results.vfa_band {
        calibration::append_vfa_band(config_dir, machine, lo, hi)?;
        vfa_band_saved = Some((lo, hi));
    }
    if writes.is_empty() && vfa_band_saved.is_none() {
        return Err(Error::config(
            "no Master Calibration Plate results were selected to save",
        ));
    }
    Ok(MasterWriteReport {
        writes,
        vfa_band_saved,
    })
}

struct LayerCtx {
    layer: usize,
    lh: f64,
    lw: f64,
    first_h: f64,
    first_w: f64,
    fil_area: f64,
    travel_f: f64,
}

impl LayerCtx {
    fn height(&self) -> f64 {
        if self.layer == 0 {
            self.first_h
        } else {
            self.lh
        }
    }

    fn width(&self) -> f64 {
        if self.layer == 0 {
            self.first_w
        } else {
            self.lw
        }
    }

    fn e_per_mm(&self, flow_mult: f64) -> f64 {
        ((self.height() * self.width()) / self.fil_area) * flow_mult
    }
}

/// Generate a compact multi-zone Master Calibration Plate with isolated per-zone parameters.
pub fn generate_master_plate(
    params: &CalibrationParams,
    cfg: &MasterCalConfig,
) -> CalibrationOutput {
    let lh = params.layer_height_mm.clamp(0.05, 0.4);
    let first_h = params.first_layer_height_mm.clamp(0.05, 0.6);
    let lw = params.line_width_mm.clamp(0.2, 1.0);
    let first_w = params.first_layer_line_width_mm.clamp(0.2, 1.2);
    let fil_area = std::f64::consts::PI * (params.filament_diameter_mm * 0.5).powi(2);
    let travel_f = params.travel_speed_mm_s.max(30.0) * 60.0;
    let z_f = params
        .travel_speed_mm_s
        .min(params.max_z_speed_mm_s)
        .clamp(2.0, 40.0)
        * 60.0;

    let first_layer_ratios = cfg.first_layer_ratios(params.first_layer_flow_ratio);
    let flow_ratios = cfg.flow_ratios(params.flow_ratio);
    let pa_values = cfg.pa_values();
    let retract_zones = cfg.retract_wipe_zones();
    let max_flow_values = cfg.max_flow_values();
    let vfa_speeds = cfg.vfa_speeds(params.max_speed_mm_s.min(params.max_print_speed_mm_s));
    let temp_zones = cfg.temp_zones();

    let dim_layers = (4.0 / lh).round().max(6.0) as usize;
    let flow_layers = 5usize;
    let pa_layers_per_band = (2.0 / lh).round().max(4.0) as usize;
    let pa_total_layers = pa_values.len() * pa_layers_per_band;
    let ret_base_layers = (0.6 / lh).round().max(2.0) as usize;
    let ret_layers_per_zone = (3.0 / lh).round().max(6.0) as usize;
    let ret_total_layers = ret_base_layers + RETRACT_ZONES * ret_layers_per_zone;
    let max_flow_layers_per_band = (2.5 / lh).round().max(5.0) as usize;
    let max_flow_total_layers = MAX_FLOW_BANDS * max_flow_layers_per_band;
    let vfa_layers_per_band = (2.0 / lh).round().max(4.0) as usize;
    let vfa_total_layers = VFA_BANDS * vfa_layers_per_band;

    let temp_pedestal_layers = dim_layers;
    let temp_base_layers = (0.6 / lh).round().max(2.0) as usize;
    let temp_layers_per_zone = (5.0 / lh).round().max(10.0) as usize;
    let temp_total_layers = temp_pedestal_layers + TEMP_ZONES * temp_layers_per_zone;

    let is_new_spool = cfg.mode == MasterCalMode::NewSpool;
    let include_pa = is_new_spool && cfg.include_pa;
    let include_retract = is_new_spool && cfg.include_retract;
    let fin = if is_new_spool {
        cfg.optional_fin
    } else {
        MasterOptionalFin::None
    };

    let mut total_layers = 1usize;
    if cfg.include_first_layer {
        total_layers = total_layers.max(1);
    }
    if cfg.include_flow_ratio {
        total_layers = total_layers.max(flow_layers);
    }
    if cfg.include_dimensional {
        total_layers = total_layers.max(dim_layers);
    }
    if include_pa {
        total_layers = total_layers.max(pa_total_layers);
    }
    if include_retract {
        total_layers = total_layers.max(ret_total_layers);
    }
    match fin {
        MasterOptionalFin::None => {}
        MasterOptionalFin::MaxFlow => total_layers = total_layers.max(max_flow_total_layers),
        MasterOptionalFin::VfaSweep => total_layers = total_layers.max(vfa_total_layers),
    }
    if !is_new_spool {
        total_layers = total_layers.max(temp_total_layers);
    }

    let mut active_steps = 0usize;
    if cfg.include_first_layer {
        active_steps += 1;
    }
    if cfg.include_flow_ratio {
        active_steps += 1;
    }
    if cfg.include_dimensional {
        active_steps += 1;
    }
    if include_pa {
        active_steps += 1;
    }
    if include_retract {
        active_steps += 1;
    }
    if fin != MasterOptionalFin::None {
        active_steps += 1;
    }
    if !is_new_spool {
        active_steps += 1;
    }

    let mut out = String::with_capacity(192 * 1024);
    cal_preamble(
        &mut out,
        &format!("Master Calibration Plate ({})", cfg.mode.label()),
        params,
    );
    let _ = writeln!(out, "; master_mode={}", cfg.mode.slug());
    let _ = writeln!(
        out,
        "; bed centre: X{:.3} Y{:.3} (compact <= 104x80 mm layout)",
        params.center_x, params.center_y
    );
    if cfg.include_first_layer {
        let vals: Vec<String> = first_layer_ratios
            .iter()
            .map(|r| format!("{r:.3}"))
            .collect();
        let _ = writeln!(
            out,
            "; ZONE FRONT (FIRST_LAYER): 5 patches [{}]",
            vals.join(", ")
        );
    }
    if cfg.include_flow_ratio {
        let vals: Vec<String> = flow_ratios.iter().map(|r| format!("{r:.3}")).collect();
        let _ = writeln!(
            out,
            "; ZONE MID-LEFT (FLOW_RATIO): 5 tiles [{}]",
            vals.join(", ")
        );
    }
    if cfg.include_dimensional {
        let _ = writeln!(
            out,
            "; ZONE MID-RIGHT (DIMENSIONAL): 40.0x20.0x4.0 mm, bores 5.0 mm & 10.0 mm"
        );
    }
    if include_pa {
        let vals: Vec<String> = pa_values.iter().map(|v| format!("{v:.4}")).collect();
        let _ = writeln!(out, "; ZONE BACK-LEFT (PA): [{}]", vals.join(", "));
    }
    if include_retract {
        let vals: Vec<String> = retract_zones
            .iter()
            .enumerate()
            .map(|(i, (r, w))| format!("Z{}:{r:.2}mm/{w:.1}mm", i + 1))
            .collect();
        let _ = writeln!(out, "; ZONE BACK-CENTER (RETRACT): [{}]", vals.join(", "));
    }
    match fin {
        MasterOptionalFin::None => {}
        MasterOptionalFin::MaxFlow => {
            let vals: Vec<String> = max_flow_values.iter().map(|f| format!("{f:.1}")).collect();
            let _ = writeln!(
                out,
                "; ZONE BACK-RIGHT (MAX_FLOW mm3/s): [{}]",
                vals.join(", ")
            );
        }
        MasterOptionalFin::VfaSweep => {
            let vals: Vec<String> = vfa_speeds.iter().map(|s| format!("{s:.0}")).collect();
            let _ = writeln!(out, "; ZONE BACK-RIGHT (VFA mm/s): [{}]", vals.join(", "));
        }
    }
    if !is_new_spool {
        let vals: Vec<String> = temp_zones.iter().map(|t| format!("{t:.0}C")).collect();
        let _ = writeln!(
            out,
            "; ZONE BACK (TEMP & BRIDGE above 4.0 mm): [{}]",
            vals.join(", ")
        );
    }

    if let Some(pa) = params.pressure_advance {
        pa_command(
            &mut out,
            params.firmware,
            pa,
            params.pressure_advance_smooth_time_s,
        );
    }

    let cx = params.center_x;
    let cy = params.center_y;
    let mut last_fan = None;

    for layer in 0..total_layers {
        let z = first_h + layer as f64 * lh;
        let ctx = LayerCtx {
            layer,
            lh,
            lw,
            first_h,
            first_w,
            fil_area,
            travel_f,
        };
        let _ = writeln!(out, "; LAYER:{layer} Z={z:.3}");
        let _ = writeln!(out, "G0 Z{z:.3} F{z_f:.0}");
        emit_cal_layer_state(&mut out, params, layer, &mut last_fan);

        // Zone 1 — Front: First-Layer Squish Patches (Layer 0 only)
        if cfg.include_first_layer && layer == 0 {
            emit_first_layer_zone(&mut out, params, &ctx, cx, cy, &first_layer_ratios);
        }

        // Zone 2 — Mid-Left: Flow Ratio Tiles (Layers 0..5)
        if cfg.include_flow_ratio && layer < flow_layers {
            emit_flow_ratio_zone(&mut out, params, &ctx, cx, cy, &flow_ratios);
        }

        // Zone 3 — Mid-Right: Dimensional & Holes Coupon (4.0 mm tall)
        if cfg.include_dimensional && layer < dim_layers {
            emit_dimensional_zone(&mut out, params, &ctx, cx, cy, dim_layers);
        }

        if is_new_spool {
            // Zone 4 — Back-Left: Pressure / Linear Advance L-chevron with scoped PA/LA
            if include_pa && layer < pa_total_layers {
                let band = (layer / pa_layers_per_band).min(pa_values.len() - 1);
                let is_band_start = layer % pa_layers_per_band == 0;
                emit_pa_chevron_zone(
                    &mut out,
                    params,
                    &ctx,
                    cx,
                    cy,
                    band,
                    pa_values[band],
                    is_band_start && band > 0,
                );
            }

            // Zone 5 — Back-Center: Retraction & Wipe twin stringing posts with 1-5 spine ribs
            if include_retract && layer < ret_total_layers {
                emit_retract_zone(
                    &mut out,
                    params,
                    &ctx,
                    cx,
                    cy,
                    ret_base_layers,
                    ret_layers_per_zone,
                    &retract_zones,
                );
            }

            // Zone 6 — Back-Right: Optional Max Flow or VFA Speed Sweep fin
            match fin {
                MasterOptionalFin::None => {}
                MasterOptionalFin::MaxFlow if layer < max_flow_total_layers => {
                    let band = (layer / max_flow_layers_per_band).min(MAX_FLOW_BANDS - 1);
                    let target_flow = max_flow_values[band];
                    let flow_w = params.flow_test_line_width_mm(cfg.max_flow_end_mm3_s);
                    emit_max_flow_fin(&mut out, params, &ctx, cx, cy, band, target_flow, flow_w);
                }
                MasterOptionalFin::VfaSweep if layer < vfa_total_layers => {
                    let band = (layer / vfa_layers_per_band).min(VFA_BANDS - 1);
                    emit_vfa_fin(&mut out, params, &ctx, cx, cy, band, vfa_speeds[band]);
                }
                _ => {}
            }
        } else if layer < temp_total_layers {
            // Cold-Start Back Row: Twin-post pedestal at locked nominal temp through 4.0 mm,
            // then 5-zone Temp & Bridge tower above 4.0 mm.
            emit_cold_start_temp_zone(
                &mut out,
                params,
                &ctx,
                cx,
                cy,
                temp_base_layers,
                temp_pedestal_layers,
                temp_layers_per_zone,
                &temp_zones,
            );
        }
    }

    let total_h = first_h + (total_layers.saturating_sub(1)) as f64 * lh;
    cal_postamble(&mut out, params, total_h);
    CalibrationOutput {
        gcode: out,
        layers: total_layers,
        total_height_mm: total_h,
        steps: active_steps,
    }
}

fn emit_first_layer_zone(
    out: &mut String,
    params: &CalibrationParams,
    ctx: &LayerCtx,
    cx: f64,
    cy: f64,
    ratios: &[f64; 5],
) {
    let patch_w = 14.0;
    let gap = 3.0;
    let start_x = cx - ((patch_w * 5.0 + gap * 4.0) * 0.5);
    let y0 = cy - 41.0;
    let y1 = cy - 29.0;
    let print_f = params.first_layer_speed_mm_s * 60.0;
    for (i, &r) in ratios.iter().enumerate() {
        let _ = writeln!(
            out,
            "; MASTER_ZONE=FIRST_LAYER PATCH={} RATIO={r:.4}",
            i + 1
        );
        let x0 = start_x + i as f64 * (patch_w + gap);
        emit_filled_rect(
            out,
            params,
            x0,
            y0,
            x0 + patch_w,
            y1,
            ctx.first_w,
            ctx.e_per_mm(r),
            print_f,
            false,
        );
    }
}

fn emit_flow_ratio_zone(
    out: &mut String,
    params: &CalibrationParams,
    ctx: &LayerCtx,
    cx: f64,
    cy: f64,
    ratios: &[f64; 5],
) {
    let tile_w = 9.5;
    let gap = 2.0;
    let start_x = cx - 51.0;
    let y0 = cy - 21.0;
    let y1 = cy - 5.0;
    let speed = if ctx.layer == 0 {
        params.first_layer_speed_mm_s
    } else {
        params.base_speed_mm_s.min(60.0)
    };
    let print_f = speed * 60.0;
    for (i, &r) in ratios.iter().enumerate() {
        let _ = writeln!(out, "; MASTER_ZONE=FLOW_RATIO TILE={} RATIO={r:.4}", i + 1);
        let x0 = start_x + i as f64 * (tile_w + gap);
        emit_filled_rect(
            out,
            params,
            x0,
            y0,
            x0 + tile_w,
            y1,
            ctx.width(),
            ctx.e_per_mm(r),
            print_f,
            ctx.layer % 2 == 1,
        );
    }
}

fn emit_dimensional_zone(
    out: &mut String,
    params: &CalibrationParams,
    ctx: &LayerCtx,
    cx: f64,
    cy: f64,
    dim_layers: usize,
) {
    let dcx = cx + 30.0;
    let dcy = cy - 13.0;
    let ox = 40.0;
    let oy = 20.0;
    let hx = ox * 0.5;
    let hy = oy * 0.5;
    let w = ctx.width();
    let speed = if ctx.layer == 0 {
        params.first_layer_speed_mm_s
    } else {
        params.external_perimeter_speed_mm_s.min(60.0)
    };
    let flow = if ctx.layer == 0 {
        params.first_layer_flow_ratio
    } else {
        params.flow_ratio
    };
    let e_per_mm = ctx.e_per_mm(flow);
    let print_f = speed * 60.0;

    let _ = writeln!(out, "; MASTER_ZONE=DIMENSIONAL");
    let bores = [
        (dcx - ox * 0.22, dcy, 5.0 * 0.5 + w * 0.5),
        (dcx + ox * 0.20, dcy, 10.0 * 0.5 + w * 0.5),
    ];
    let keepouts: Vec<(f64, f64, f64)> = bores
        .iter()
        .map(|&(bx, by, r)| (bx, by, r + w * 1.5))
        .collect();

    // Two outer perimeter shells
    for ring in 0..2 {
        let inset = w * 0.5 + ring as f64 * w;
        emit_closed_rect_perimeter(
            out,
            params,
            dcx - hx + inset,
            dcy - hy + inset,
            dcx + hx - inset,
            dcy + hy - inset,
            e_per_mm,
            print_f,
        );
    }
    // Two shells around each reference bore
    let segs = 24usize;
    for &(bx, by, r_base) in &bores {
        for ring in 0..2 {
            let r = r_base + ring as f64 * w;
            for k in 0..=segs {
                let a = (k as f64 / segs as f64) * std::f64::consts::TAU;
                let px = bx + r * a.cos();
                let py = by + r * a.sin();
                if k == 0 {
                    emit_cal_travel(out, params, px, py);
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
    // Solid floor/top (3 layers each) or sparse connecting infill clipped around bores
    let is_solid = ctx.layer < 3 || ctx.layer + 3 >= dim_layers;
    let fill_spacing = if is_solid { w } else { 2.0 };
    let fill_x0 = dcx - hx + w * 2.0;
    let fill_x1 = dcx + hx - w * 2.0;
    let fill_y0 = dcy - hy + w * 2.0;
    let fill_y1 = dcy + hy - w * 2.0;
    let fill_speed_f = if ctx.layer == 0 {
        print_f
    } else {
        params.base_speed_mm_s.min(80.0) * 60.0
    };
    let mut y = fill_y0;
    while y <= fill_y1 + 1e-6 {
        for (a, b) in clip_scanline_excluding_circles(fill_x0, fill_x1, y, &keepouts) {
            emit_cal_travel(out, params, a, y);
            let _ = writeln!(
                out,
                "G1 X{b:.3} Y{y:.3} E{:.5} F{fill_speed_f:.0}",
                (b - a) * e_per_mm
            );
        }
        y += fill_spacing;
    }
}

fn emit_poly_pts(
    out: &mut String,
    params: &CalibrationParams,
    pts: &[[f64; 2]],
    e_per_mm: f64,
    print_f: f64,
) {
    if pts.len() < 2 {
        return;
    }
    emit_cal_travel(out, params, pts[0][0], pts[0][1]);
    for seg in pts.windows(2) {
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
fn emit_pa_chevron_zone(
    out: &mut String,
    params: &CalibrationParams,
    ctx: &LayerCtx,
    cx: f64,
    cy: f64,
    band: usize,
    band_pa: f64,
    notch_tick: bool,
) {
    let x0 = cx - 50.0;
    let x1 = cx - 22.0;
    let y0 = cy + 8.0;
    let y1 = cy + 32.0;
    let w = ctx.width();
    let speed = if ctx.layer == 0 {
        params.first_layer_speed_mm_s
    } else {
        params.external_perimeter_speed_mm_s.clamp(40.0, 120.0)
    };
    let flow = if ctx.layer == 0 {
        params.first_layer_flow_ratio
    } else {
        params.flow_ratio
    };
    let e_per_mm = ctx.e_per_mm(flow);
    let print_f = speed * 60.0;

    let _ = writeln!(out, "; MASTER_ZONE=PA BAND={} PA={band_pa:.4}", band + 1);
    if ctx.layer >= 1 {
        pa_command(
            out,
            params.firmware,
            band_pa,
            params.pressure_advance_smooth_time_s,
        );
    }

    if ctx.layer == 0 && params.brim_width_mm > 0.0 {
        for b in 1..=2 {
            let pad = b as f64 * w;
            let brim = [
                [x0 - pad, y0 - pad],
                [x1 + pad, y0 - pad],
                [x1 + pad, y0 + 8.0 + pad],
                [x0 + 8.0 + pad, y0 + 8.0 + pad],
                [x0 + 8.0 + pad, y1 + pad],
                [x0 - pad, y1 + pad],
                [x0 - pad, y0 - pad],
            ];
            emit_poly_pts(out, params, &brim, e_per_mm, print_f);
        }
    }

    // Two nested closed perimeters of the 6-vertex L-chevron
    for ring in 0..2 {
        let inset = ring as f64 * w;
        let pts = [
            [x0 + inset, y0 + inset],
            [x1 - inset, y0 + inset],
            [x1 - inset, y0 + 8.0 - inset],
            [x0 + 8.0 - inset, y0 + 8.0 - inset],
            [x0 + 8.0 - inset, y1 - inset],
            [x0 + inset, y1 - inset],
            [x0 + inset, y0 + inset],
        ];
        emit_poly_pts(out, params, &pts, e_per_mm, print_f);
    }

    // Visual 0.5 mm band boundary notch tick on the outer corner
    if notch_tick {
        let tick = [[x0, y0], [x0 - 0.5, y0 - 0.5]];
        emit_poly_pts(out, params, &tick, e_per_mm, print_f);
    }

    // Restore profile PA immediately so no other zone on the same layer is contaminated
    if ctx.layer >= 1 {
        pa_command(
            out,
            params.firmware,
            params.pressure_advance.unwrap_or(0.0),
            params.pressure_advance_smooth_time_s,
        );
    }
}

#[allow(clippy::too_many_arguments)]
fn emit_retract_travel(
    out: &mut String,
    params: &CalibrationParams,
    x: f64,
    y: f64,
    retract_mm: f64,
    wipe_mm: f64,
    wipe_limit_x: f64,
    travel_f: f64,
) {
    let ret = retract_mm.clamp(0.0, 5.0);
    let ret_f = params.retract_speed_mm_s.clamp(10.0, 80.0) * 60.0;
    if ret > 0.01 {
        let _ = writeln!(out, "G1 E-{ret:.3} F{ret_f:.0}");
    }
    if wipe_mm > 0.01 {
        let wx = wipe_limit_x;
        let _ = writeln!(out, "G1 X{wx:.3} Y{y:.3} F{ret_f:.0} ; master wipe");
    }
    let _ = writeln!(out, "G0 X{x:.3} Y{y:.3} F{travel_f:.0}");
    if ret > 0.01 {
        let _ = writeln!(out, "G1 E{ret:.3} F{ret_f:.0}");
    }
}

#[allow(clippy::too_many_arguments)]
fn emit_retract_zone(
    out: &mut String,
    params: &CalibrationParams,
    ctx: &LayerCtx,
    cx: f64,
    cy: f64,
    base_layers: usize,
    layers_per_zone: usize,
    zones: &[(f64, f64); RETRACT_ZONES],
) {
    let w = ctx.width();
    let speed = if ctx.layer == 0 {
        params.first_layer_speed_mm_s
    } else {
        params.external_perimeter_speed_mm_s.max(20.0)
    };
    let flow = if ctx.layer == 0 {
        params.first_layer_flow_ratio
    } else {
        params.flow_ratio
    };
    let e_per_mm = ctx.e_per_mm(flow);
    let print_f = speed * 60.0;

    if ctx.layer < base_layers {
        let _ = writeln!(out, "; MASTER_ZONE=RETRACT BASE");
        emit_filled_rect(
            out,
            params,
            cx - 16.0,
            cy + 13.0,
            cx + 12.0,
            cy + 25.0,
            w,
            e_per_mm,
            print_f,
            ctx.layer % 2 == 1,
        );
        return;
    }

    let rel = ctx.layer - base_layers;
    let zone = (rel / layers_per_zone).min(RETRACT_ZONES - 1);
    let z_layer = rel % layers_per_zone;
    let (ret, wipe) = zones[zone];
    let _ = writeln!(
        out,
        "; MASTER_ZONE=RETRACT ZONE={} RETRACT={ret:.2} WIPE={wipe:.1}",
        zone + 1
    );

    let rib_active = z_layer >= 2 && (z_layer - 2).is_multiple_of(2) && ((z_layer - 2) / 2) <= zone;

    // Left post: X in [cx-14, cx-8], Y in [cy+16, cy+22]
    let lx0 = cx - 14.0;
    let lx1 = cx - 8.0;
    let py0 = cy + 16.0;
    let py1 = cy + 22.0;
    let left_pts = if rib_active {
        vec![
            [lx0, py0],
            [lx1, py0],
            [lx1, py1],
            [lx0, py1],
            [lx0, py0 + 3.8],
            [lx0 - 0.8, py0 + 3.8],
            [lx0 - 0.8, py0 + 2.2],
            [lx0, py0 + 2.2],
            [lx0, py0],
        ]
    } else {
        vec![[lx0, py0], [lx1, py0], [lx1, py1], [lx0, py1], [lx0, py0]]
    };
    emit_poly_pts(out, params, &left_pts, e_per_mm, print_f);

    // Inter-post travel with zone-specific retract & wipe
    let rx0 = cx + 4.0;
    let rx1 = cx + 10.0;
    let right_wipe_x = (lx1 - wipe.min(3.0)).max(lx0 + 1.0);
    emit_retract_travel(out, params, rx0, py0, ret, wipe, right_wipe_x, ctx.travel_f);

    // Right post: X in [cx+4, cx+10], Y in [cy+16, cy+22]
    let right_pts = [[rx0, py0], [rx1, py0], [rx1, py1], [rx0, py1], [rx0, py0]];
    for seg in right_pts.windows(2) {
        let d = (seg[1][0] - seg[0][0]).hypot(seg[1][1] - seg[0][1]);
        let _ = writeln!(
            out,
            "G1 X{:.3} Y{:.3} E{:.5} F{print_f:.0}",
            seg[1][0],
            seg[1][1],
            d * e_per_mm
        );
    }

    // Trailing retract/wipe back to left post side
    let back_wipe_x = (rx0 + wipe.min(3.0)).min(rx1 - 1.0);
    emit_retract_travel(out, params, lx0, py0, ret, wipe, back_wipe_x, ctx.travel_f);
}

#[allow(clippy::too_many_arguments)]
fn emit_max_flow_fin(
    out: &mut String,
    params: &CalibrationParams,
    ctx: &LayerCtx,
    cx: f64,
    cy: f64,
    band: usize,
    target_flow_mm3_s: f64,
    flow_w: f64,
) {
    let x0 = cx + 18.0;
    let x1 = cx + 50.0;
    let y0 = cy + 10.0;
    let y1 = cy + 28.0;
    let max_speed = params
        .max_speed_mm_s
        .min(params.max_print_speed_mm_s)
        .max(10.0);
    let (w, speed, flow) = if ctx.layer == 0 {
        (
            ctx.first_w,
            params.first_layer_speed_mm_s,
            params.first_layer_flow_ratio,
        )
    } else {
        let req_speed = (target_flow_mm3_s / (ctx.lh * flow_w)).clamp(10.0, max_speed);
        (flow_w, req_speed, params.flow_ratio)
    };
    let e_per_mm = ((ctx.height() * w) / ctx.fil_area) * flow;
    let _ = writeln!(
        out,
        "; MASTER_ZONE=MAX_FLOW BAND={} FLOW={target_flow_mm3_s:.1} SPEED={speed:.1}",
        band + 1
    );
    if ctx.layer == 0 && params.brim_width_mm > 0.0 {
        for b in 1..=2 {
            let pad = b as f64 * w;
            emit_closed_rect_perimeter(
                out,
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
    emit_closed_rect_perimeter(out, params, x0, y0, x1, y1, e_per_mm, speed * 60.0);
}

#[allow(clippy::too_many_arguments)]
fn emit_vfa_fin(
    out: &mut String,
    params: &CalibrationParams,
    ctx: &LayerCtx,
    cx: f64,
    cy: f64,
    band: usize,
    band_speed: f64,
) {
    let x0 = cx + 18.0;
    let x1 = cx + 50.0;
    let y0 = cy + 10.0;
    let y1 = cy + 28.0;
    let w = ctx.width();
    let speed = if ctx.layer == 0 {
        params.first_layer_speed_mm_s
    } else {
        band_speed
    };
    let flow = if ctx.layer == 0 {
        params.first_layer_flow_ratio
    } else {
        params.flow_ratio
    };
    let e_per_mm = ctx.e_per_mm(flow);
    let _ = writeln!(out, "; MASTER_ZONE=VFA BAND={} SPEED={speed:.1}", band + 1);
    if ctx.layer == 0 && params.brim_width_mm > 0.0 {
        for b in 1..=2 {
            let pad = b as f64 * w;
            emit_closed_rect_perimeter(
                out,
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
    emit_closed_rect_perimeter(out, params, x0, y0, x1, y1, e_per_mm, speed * 60.0);
}

#[allow(clippy::too_many_arguments)]
fn emit_cold_start_temp_zone(
    out: &mut String,
    params: &CalibrationParams,
    ctx: &LayerCtx,
    cx: f64,
    cy: f64,
    base_layers: usize,
    pedestal_layers: usize,
    layers_per_zone: usize,
    temps: &[f64; TEMP_ZONES],
) {
    let w = ctx.width();
    let speed = if ctx.layer == 0 {
        params.first_layer_speed_mm_s
    } else {
        params.external_perimeter_speed_mm_s.max(20.0)
    };
    let flow = if ctx.layer == 0 {
        params.first_layer_flow_ratio
    } else {
        params.flow_ratio
    };
    let e_per_mm = ctx.e_per_mm(flow);
    let print_f = speed * 60.0;

    if ctx.layer < base_layers {
        let _ = writeln!(out, "; MASTER_ZONE=TEMP BASE");
        emit_filled_rect(
            out,
            params,
            cx - 22.0,
            cy + 10.0,
            cx + 22.0,
            cy + 26.0,
            w,
            e_per_mm,
            print_f,
            ctx.layer % 2 == 1,
        );
        return;
    }

    let (rib_zone, is_bridge) = if ctx.layer < pedestal_layers {
        let _ = writeln!(out, "; MASTER_ZONE=TEMP PEDESTAL");
        (None, false)
    } else {
        let rel = ctx.layer - pedestal_layers;
        let zone = (rel / layers_per_zone).min(TEMP_ZONES - 1);
        let z_layer = rel % layers_per_zone;
        let temp = temps[zone];
        let _ = writeln!(out, "; MASTER_ZONE=TEMP ZONE={} TEMP={temp:.0}", zone + 1);
        if z_layer == 0 {
            if zone == 0 && (temp - params.nozzle_temp_c).abs() > 2.0 {
                let _ = writeln!(out, "M109 S{temp:.0}");
            } else {
                let _ = writeln!(out, "M104 S{temp:.0}");
            }
        }
        let rib = z_layer >= 2 && (z_layer - 2).is_multiple_of(2) && ((z_layer - 2) / 2) <= zone;
        let bridge = z_layer + 2 >= layers_per_zone;
        (Some(rib), bridge)
    };

    // Twin 8x8 mm posts: [cx-16, cx-8] and [cx+8, cx+16], Y in [cy+14, cy+22]
    let py0 = cy + 14.0;
    let py1 = cy + 22.0;
    let lx0 = cx - 16.0;
    let lx1 = cx - 8.0;
    let left_pts = if rib_zone == Some(true) {
        vec![
            [lx0, py0],
            [lx1, py0],
            [lx1, py1],
            [lx0, py1],
            [lx0, py0 + 5.0],
            [lx0 - 0.8, py0 + 5.0],
            [lx0 - 0.8, py0 + 3.0],
            [lx0, py0 + 3.0],
            [lx0, py0],
        ]
    } else {
        vec![[lx0, py0], [lx1, py0], [lx1, py1], [lx0, py1], [lx0, py0]]
    };
    emit_poly_pts(out, params, &left_pts, e_per_mm, print_f);

    let rx0 = cx + 8.0;
    let rx1 = cx + 16.0;
    emit_closed_rect_perimeter(out, params, rx0, py0, rx1, py1, e_per_mm, print_f);

    if is_bridge {
        let b_fan = (params.bridge_fan_pct.clamp(0.0, 100.0) * 2.55).round() as u8;
        let _ = writeln!(out, "M106 S{b_fan} ; bridge fan");
        let mut y = py0 + w;
        while y <= py1 - w + 1e-6 {
            emit_cal_travel(out, params, lx1, y);
            let e = (rx0 - lx1) * e_per_mm;
            let _ = writeln!(out, "G1 X{rx0:.3} Y{y:.3} E{e:.5} F{print_f:.0}");
            y += w;
        }
        let normal_fan = (params.fan_pct(ctx.layer).clamp(0.0, 100.0) * 2.55).round() as u8;
        let _ = writeln!(out, "M106 S{normal_fan}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{load_machine, load_materials, resolve_for_print, Firmware};

    struct TestDir(std::path::PathBuf);
    impl Drop for TestDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn temp_config_dir(name: &str) -> TestDir {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "slicebear-master-cal-{name}-{}-{nanos}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        for file in ["bearpole.toml", "3dls.toml", "materials.toml"] {
            std::fs::copy(crate::paths::config_file(file), dir.join(file)).unwrap();
        }
        TestDir(dir)
    }

    fn params_for(machine_file: &str, mat_id: &str) -> CalibrationParams {
        let profile = load_machine(&crate::paths::config_file(machine_file)).unwrap();
        let resolved = resolve_for_print(&profile, "functional", mat_id).unwrap();
        let library = load_materials(&crate::paths::config_file("materials.toml")).unwrap();
        let material = library
            .materials
            .get(mat_id)
            .unwrap()
            .resolved(&profile.machine.id);
        CalibrationParams::from_profiles(&resolved, &material, "functional")
    }

    fn xy_bounds(gcode: &str, cx: f64, cy: f64) -> (f64, f64, f64, f64) {
        let start = gcode.find("; LAYER:0 ").unwrap_or(0);
        let end = gcode.rfind("\nM107\n").unwrap_or(gcode.len()).max(start);
        let body = &gcode[start..end];
        let (mut min_x, mut max_x, mut min_y, mut max_y) = (
            f64::INFINITY,
            f64::NEG_INFINITY,
            f64::INFINITY,
            f64::NEG_INFINITY,
        );
        for line in body.lines() {
            if !(line.starts_with("G0 ") || line.starts_with("G1 ")) {
                continue;
            }
            for tok in line.split_whitespace() {
                if let Some(v) = tok.strip_prefix('X').and_then(|s| s.parse::<f64>().ok()) {
                    let dx = v - cx;
                    min_x = min_x.min(dx);
                    max_x = max_x.max(dx);
                } else if let Some(v) = tok.strip_prefix('Y').and_then(|s| s.parse::<f64>().ok()) {
                    let dy = v - cy;
                    min_y = min_y.min(dy);
                    max_y = max_y.max(dy);
                }
            }
        }
        (min_x, max_x, min_y, max_y)
    }

    #[test]
    fn new_spool_master_fits_compact_bed_and_isolates_pa() {
        for (file, fw, cmd_prefix) in [
            ("bearpole.toml", Firmware::Klipper, "SET_PRESSURE_ADVANCE"),
            ("3dls.toml", Firmware::Marlin, "M900 K"),
        ] {
            let params = params_for(file, "pla");
            assert_eq!(params.firmware, fw);
            let cfg = MasterCalConfig::new_spool(&params);
            let out = generate_master_plate(&params, &cfg);
            assert!(out.layers > 50);
            assert_eq!(out.steps, 5);
            let (min_x, max_x, min_y, max_y) =
                xy_bounds(&out.gcode, params.center_x, params.center_y);
            assert!(
                min_x >= -53.0 && max_x <= 53.0 && min_y >= -43.0 && max_y <= 35.0,
                "{file} bounds out of compact envelope: X[{min_x:.2}, {max_x:.2}] Y[{min_y:.2}, {max_y:.2}]"
            );
            assert!(out.gcode.contains("; MASTER_ZONE=FIRST_LAYER"));
            assert!(out.gcode.contains("; MASTER_ZONE=FLOW_RATIO"));
            assert!(out.gcode.contains("; MASTER_ZONE=DIMENSIONAL"));
            assert!(out.gcode.contains("; MASTER_ZONE=PA"));
            assert!(out.gcode.contains("; MASTER_ZONE=RETRACT"));
            assert!(!out.gcode.contains("; MASTER_ZONE=TEMP"));

            // Every PA layer must emit band PA and restore default PA before Retract zone.
            let layer_lines: Vec<&str> = out
                .gcode
                .split("; LAYER:1 ")
                .nth(1)
                .unwrap()
                .lines()
                .collect();
            let pa_marker = layer_lines
                .iter()
                .position(|l| l.starts_with("; MASTER_ZONE=PA"))
                .unwrap();
            let ret_marker = layer_lines
                .iter()
                .position(|l| l.starts_with("; MASTER_ZONE=RETRACT"))
                .unwrap();
            let pa_cmds: Vec<&&str> = layer_lines[pa_marker..ret_marker]
                .iter()
                .filter(|l| l.starts_with(cmd_prefix))
                .collect();
            assert_eq!(
                pa_cmds.len(),
                2,
                "expected set + restore PA commands in {file}, got {pa_cmds:?}"
            );
        }
    }

    #[test]
    fn cold_start_master_locks_temp_during_flat_coupons_then_steps() {
        let params = params_for("bearpole.toml", "pla");
        let cfg = MasterCalConfig::cold_start(&params);
        let out = generate_master_plate(&params, &cfg);
        assert!(out.gcode.contains("; MASTER_ZONE=FIRST_LAYER"));
        assert!(out.gcode.contains("; MASTER_ZONE=FLOW_RATIO"));
        assert!(out.gcode.contains("; MASTER_ZONE=DIMENSIONAL"));
        assert!(out.gcode.contains("; MASTER_ZONE=TEMP ZONE=1"));
        assert!(!out.gcode.contains("; MASTER_ZONE=PA"));
        assert!(!out.gcode.contains("; MASTER_ZONE=RETRACT"));
        assert!(!out.gcode.contains("; MASTER_ZONE=MAX_FLOW"));
        assert!(!out.gcode.contains("; MASTER_ZONE=VFA"));

        // Verify no temp step occurs before the Dimensional coupon finishes (z <= 4.0 mm).
        let mut current_z = 0.0_f64;
        let mut first_zone_z = None;
        for line in out.gcode.lines() {
            if let Some(rest) = line.strip_prefix("; LAYER:") {
                if let Some(z_str) = rest.split("Z=").nth(1) {
                    current_z = z_str.trim().parse().unwrap_or(current_z);
                }
            }
            if line.starts_with("; MASTER_ZONE=TEMP ZONE=1") && first_zone_z.is_none() {
                first_zone_z = Some(current_z);
            }
            if current_z > 0.3 && first_zone_z.is_none() && line.starts_with("M109 ") {
                panic!("unexpected M109 during flat coupon phase at Z={current_z}");
            }
        }
        assert!(
            first_zone_z.unwrap_or(0.0) > 4.0,
            "expected temp tower sweep to start above 4.0 mm, got {first_zone_z:?}"
        );
    }

    #[test]
    fn module_toggles_and_optional_fins_emit_expected_zones() {
        let params = params_for("bearpole.toml", "pla");
        let mut cfg = MasterCalConfig::full_machine_material(&params);
        cfg.include_first_layer = false;
        cfg.include_dimensional = false;
        let out_flow = generate_master_plate(&params, &cfg);
        assert!(!out_flow.gcode.contains("; MASTER_ZONE=FIRST_LAYER"));
        assert!(!out_flow.gcode.contains("; MASTER_ZONE=DIMENSIONAL"));
        assert!(out_flow.gcode.contains("; MASTER_ZONE=FLOW_RATIO"));
        assert!(out_flow.gcode.contains("; MASTER_ZONE=MAX_FLOW"));
        assert!(!out_flow.gcode.contains("; MASTER_ZONE=VFA"));

        cfg.optional_fin = MasterOptionalFin::VfaSweep;
        let out_vfa = generate_master_plate(&params, &cfg);
        assert!(out_vfa.gcode.contains("; MASTER_ZONE=VFA"));
        assert!(!out_vfa.gcode.contains("; MASTER_ZONE=MAX_FLOW"));
    }

    #[test]
    fn write_master_results_writes_all_enabled_settings_and_validates() {
        let dir = temp_config_dir("write");
        let machine = load_machine(&dir.0.join("bearpole.toml")).unwrap();
        let res = MasterCalResults {
            first_layer_flow_ratio: Some(1.06),
            first_layer_z_offset_mm: Some(0.02),
            flow_ratio: Some(0.985),
            dimensional: Some(DimensionalCalibration {
                shrinkage_xy_pct: 0.45,
                xy_hole_compensation_mm: 0.12,
                elephant_foot_compensation_mm: 0.15,
            }),
            pressure_advance: Some(0.032),
            retract_override_mm: Some(0.65),
            wipe_mm: Some(0.8),
            max_volumetric_flow_mm3_s: Some(13.8),
            vfa_band: Some((70.0, 90.0)),
            nozzle_temp_c: Some(208.0),
        };
        let report = write_master_results(&dir.0, &machine, "pla", &res).unwrap();
        assert_eq!(report.vfa_band_saved, Some((70.0, 90.0)));
        assert!(report.writes.len() >= 10);

        let reloaded_mach = load_machine(&dir.0.join("bearpole.toml")).unwrap();
        assert_eq!(
            reloaded_mach.extruder.pressure_advance.outer_wall,
            Some(0.032)
        );
        assert_eq!(reloaded_mach.print.xy_hole_compensation_mm, 0.12);
        assert_eq!(reloaded_mach.print.elephant_foot_compensation_mm, 0.15);
        assert!(reloaded_mach
            .traits
            .as_ref()
            .and_then(|t| t.motion.as_ref())
            .is_some_and(|m| m.avoid_speed_bands.contains(&[70.0, 90.0])));

        let reloaded_lib = load_materials(&dir.0.join("materials.toml")).unwrap();
        let pla = reloaded_lib
            .materials
            .get("pla")
            .unwrap()
            .resolved("bearpole");
        assert_eq!(pla.nozzle_temp_c, 208.0);
        assert_eq!(pla.flow_ratio, 0.985);
        assert_eq!(pla.first_layer_flow_ratio, 1.06);
        assert_eq!(pla.first_layer_z_offset_mm, 0.02);
        assert_eq!(pla.retract_override_mm, Some(0.65));
        assert_eq!(pla.wipe_mm, 0.8);
        assert_eq!(pla.max_volumetric_flow_mm3_s, 13.8);
        assert_eq!(pla.shrinkage_xy_pct, 0.45);
    }
}
