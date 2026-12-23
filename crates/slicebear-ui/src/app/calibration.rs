//! Calibration tower state and workspace tab for the desktop app.
//!
//! The generator itself lives in `slicebear_core::calibration`; this module keeps the
//! widget state, toolpath preview loading, Moonraker dispatch, and result-writing flow
//! out of the application shell.

use super::*;
use slicebear_core::best_practices::{
    material_practice, DriveKind, MaterialKind, PrinterArchetype,
};
use slicebear_core::calibration::{self, CalibrationKind, CalibrationParams};
use slicebear_core::config::Firmware;
use slicebear_core::master_cal::{
    MasterCalConfig, MasterCalMode, MasterCalResults, MasterOptionalFin,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum CalibrationUiKind {
    MasterPlate,
    Temp,
    Pa,
    Flow,
    Fingerprint,
    QuickTemp,
    QuickRetract,
    FlowRatio,
    Dimensional,
    FirstLayer,
    VfaSweep,
}

impl CalibrationUiKind {
    pub(super) fn label(self) -> &'static str {
        match self {
            Self::MasterPlate => "Master calibration plate",
            Self::Temp => "Temperature",
            Self::Pa => "Pressure advance",
            Self::Flow => "Max flow",
            Self::Fingerprint => "Hardware fingerprint",
            Self::QuickTemp => "Quick tune 1: Temp",
            Self::QuickRetract => "Quick tune 2: Retract",
            Self::FlowRatio => "Flow ratio",
            Self::Dimensional => "Dimensional & holes",
            Self::FirstLayer => "First-layer patch",
            Self::VfaSweep => "VFA speed sweep",
        }
    }

    fn slug(self) -> &'static str {
        match self {
            Self::MasterPlate => "master-plate",
            Self::Temp => "temp",
            Self::Pa => "pa",
            Self::Flow => "flow",
            Self::Fingerprint => "fingerprint",
            Self::QuickTemp => "quick-temp",
            Self::QuickRetract => "quick-retract",
            Self::FlowRatio => "flow-ratio",
            Self::Dimensional => "dimensional",
            Self::FirstLayer => "first-layer",
            Self::VfaSweep => "vfa-sweep",
        }
    }

    fn hover_help(self) -> &'static str {
        match self {
            Self::MasterPlate => "1-Print Master Calibration Plate (<= 104x80 mm).\nCombines First-Layer, Flow Ratio, Dimensional & Holes, PA Chevron, and Retract/Wipe posts (+ optional Max Flow / VFA fin) in New Spool mode, or stages a 5-zone Temp & Bridge tower above 4 mm in Cold-Start mode. Every zone gets isolated G-code parameters and one unified Save button.",
            Self::Fingerprint => "Step 1 (run once per printer or after hardware mods).
Combines Max Flow, Max Accel/Ringing, and Fan Lead Time in a single 20 mm test tower and writes the limits to your printer TOML.",
            Self::Temp => "Step 2 (run once per new filament brand or polymer).
Steps nozzle temperature from bottom to top to find the cleanest walls, lowest stringing, and strongest layer bond.",
            Self::Pa => "Step 3 (run once per filament family: PLA, PETG, TPU).
Sweeps Pressure Advance (Klipper) or Linear Advance (Marlin) to eliminate bulged or gapped 90-degree corners.",
            Self::Flow => "Optional standalone test (run for a second filament without redoing Fingerprint).
Ramps volumetric melt rate to find the highest mm3/s before matte walls or under-extrusion.",
            Self::QuickTemp => "Fast 10-minute (~4 g) 5-zone temp & bridge test with 1-5 tactile spine ribs. Pick the cleanest zone to lock in nozzle_temp_c.",
            Self::QuickRetract => "Fast 6-minute (~2 g) 5-zone stringing comb locked to Pass 1 temp with 1-5 tactile spine ribs. Pick the cleanest zone to save retract_override_mm and wipe_mm.",
            Self::FlowRatio => "5 top-surface tiles at -4%, -2%, 0%, +2%, +4% flow. Pick the smoothest top surface to write flow_ratio.",
            Self::Dimensional => "40x20x4 mm block with 5 mm and 10 mm bores. Enter caliper readings to compute shrinkage_xy_pct, xy_hole_compensation_mm, and elephant_foot_compensation_mm.",
            Self::FirstLayer => "5 single-layer squish patches stepping first_layer_flow_ratio to dial bed adhesion.",
            Self::VfaSweep => "Single-wall speed-banded tower (40-200 mm/s). Mark noisy/ringing bands into [traits.motion].avoid_speed_bands.",
        }
    }
}

#[derive(Debug, Clone)]
pub(super) struct CalibrationState {
    kind: CalibrationUiKind,
    start: f64,
    end: f64,
    step: f64,
    step_height_mm: f64,
    nozzle_temp_c: f64,
    bed_temp_c: f64,
    layer_height_mm: f64,
    line_width_mm: f64,
    brim_width_mm: f64,
    result: f64,
    fp_plan: slicebear_core::solver::fingerprint::FingerprintPlan,
    fp_flow_z: f64,
    fp_accel_z: f64,
    fp_fan_band: usize,
    quick_zone: usize,
    quick_wipe_start: f64,
    quick_wipe_step: f64,
    dim_meas_x: f64,
    dim_meas_y: f64,
    dim_meas_hole: f64,
    dim_base_lip: f64,
    first_layer_z_offset_mm: f64,
    vfa_band_lo: f64,
    vfa_band_hi: f64,
    master_cfg: MasterCalConfig,
    master_save_first_layer: bool,
    master_first_layer_flow: f64,
    master_first_layer_z_offset: f64,
    master_save_flow_ratio: bool,
    master_flow_ratio: f64,
    master_save_dimensional: bool,
    master_dim_x: f64,
    master_dim_y: f64,
    master_dim_hole: f64,
    master_dim_lip: f64,
    master_save_pa: bool,
    master_pa: f64,
    master_save_retract: bool,
    master_retract_zone: usize,
    master_save_max_flow: bool,
    master_max_flow: f64,
    master_save_vfa: bool,
    master_vfa_lo: f64,
    master_vfa_hi: f64,
    master_save_temp: bool,
    master_temp_zone: usize,
    archetype: PrinterArchetype,
    drive: DriveKind,
    output_path: String,
    status: Option<String>,
    save_to_spool: bool,
    base: CalibrationParams,
    loaded_key: (String, String, String),
}

impl Default for CalibrationState {
    fn default() -> Self {
        let home = std::env::var("HOME").unwrap_or_else(|_| ".".to_string());
        Self {
            kind: CalibrationUiKind::Fingerprint,
            start: 220.0,
            end: 190.0,
            step: 5.0,
            step_height_mm: 5.0,
            nozzle_temp_c: 210.0,
            bed_temp_c: 60.0,
            layer_height_mm: 0.2,
            line_width_mm: 0.45,
            brim_width_mm: 6.0,
            result: 210.0,
            fp_plan: slicebear_core::solver::fingerprint::build_fingerprint_plan(
                None,
                &slicebear_core::physics::hotend_model::PolymerThermalProps::pla(210.0),
            ),
            fp_flow_z: 10.0,
            fp_accel_z: 10.0,
            fp_fan_band: 1,
            quick_zone: 2,
            quick_wipe_start: 0.0,
            quick_wipe_step: 1.0,
            dim_meas_x: 40.0,
            dim_meas_y: 20.0,
            dim_meas_hole: 10.0,
            dim_base_lip: 0.0,
            first_layer_z_offset_mm: 0.0,
            vfa_band_lo: 70.0,
            vfa_band_hi: 90.0,
            master_cfg: MasterCalConfig::new_spool(&CalibrationParams::default()),
            master_save_first_layer: true,
            master_first_layer_flow: 1.05,
            master_first_layer_z_offset: 0.0,
            master_save_flow_ratio: true,
            master_flow_ratio: 1.0,
            master_save_dimensional: true,
            master_dim_x: 40.0,
            master_dim_y: 20.0,
            master_dim_hole: 10.0,
            master_dim_lip: 0.0,
            master_save_pa: true,
            master_pa: 0.04,
            master_save_retract: true,
            master_retract_zone: 2,
            master_save_max_flow: false,
            master_max_flow: 15.0,
            master_save_vfa: false,
            master_vfa_lo: 70.0,
            master_vfa_hi: 90.0,
            master_save_temp: false,
            master_temp_zone: 2,
            archetype: PrinterArchetype::BedSlinger,
            drive: DriveKind::Direct,
            output_path: format!("{home}/slicebear-calibration.gcode"),
            status: None,
            save_to_spool: true,
            base: CalibrationParams::default(),
            loaded_key: (String::new(), String::new(), String::new()),
        }
    }
}

impl CalibrationState {
    fn load_from_profiles(
        &mut self,
        profile: &config::MachineProfile,
        material: &slicebear_core::Material,
        preset_id: &str,
    ) {
        self.archetype = PrinterArchetype::infer_from_profile(profile);
        self.drive = DriveKind::infer_from_profile(profile);
        self.base = CalibrationParams::from_profiles(profile, material, preset_id);
        self.nozzle_temp_c = self.base.nozzle_temp_c;
        self.bed_temp_c = self.base.bed_temp_c;
        self.layer_height_mm = self.base.layer_height_mm;
        self.line_width_mm = self.base.line_width_mm;
        self.brim_width_mm = self.base.brim_width_mm;
        self.fp_plan = slicebear_core::solver::fingerprint::build_fingerprint_plan(
            profile.traits.as_ref(),
            &material.polymer_thermal_props(),
        );
        self.fp_flow_z =
            (self.fp_plan.flow_tower_height_mm * 0.5).clamp(0.0, self.fp_plan.flow_tower_height_mm);
        self.fp_accel_z = (self.fp_plan.accel_tower_height_mm * 0.5)
            .clamp(0.0, self.fp_plan.accel_tower_height_mm);
        self.fp_fan_band = self
            .fp_plan
            .fan_lead_bands_ms
            .len()
            .min(2)
            .saturating_sub(1);
        self.seed_master_defaults();
        self.apply_kind_defaults();
        self.status = None;
    }

    fn seed_master_defaults(&mut self) {
        let practice = MaterialKind::from_id(&self.base.material_id)
            .or_else(|| MaterialKind::from_id(&self.base.material_name))
            .map(|mat| material_practice(self.archetype, self.drive, mat));
        let mut cfg = MasterCalConfig::new_spool(&self.base);
        if let Some(p) = practice {
            cfg.retract_start_mm = p.tuning.quick_retract_start_mm;
            cfg.retract_step_mm = p.tuning.quick_retract_step_mm;
            cfg.wipe_start_mm = p.tuning.quick_wipe_start_mm;
            cfg.wipe_step_mm = p.tuning.quick_wipe_step_mm;
        }
        self.master_cfg = cfg;
        self.master_first_layer_flow = self.base.first_layer_flow_ratio;
        self.master_first_layer_z_offset = 0.0;
        self.master_flow_ratio = self.base.flow_ratio;
        self.master_dim_x = 40.0;
        self.master_dim_y = 20.0;
        self.master_dim_hole = 10.0;
        self.master_dim_lip = 0.0;
        self.master_pa = self.base.pressure_advance.unwrap_or(0.04);
        self.master_retract_zone = 2;
        self.master_max_flow = self.base.flow_limit_mm3_s;
        self.master_vfa_lo = 70.0;
        self.master_vfa_hi = 90.0;
        self.master_temp_zone = 2;
        self.sync_master_save_flags();
    }

    fn sync_master_save_flags(&mut self) {
        let is_new_spool = self.master_cfg.mode == MasterCalMode::NewSpool;
        self.master_save_first_layer = self.master_cfg.include_first_layer;
        self.master_save_flow_ratio = self.master_cfg.include_flow_ratio;
        self.master_save_dimensional = self.master_cfg.include_dimensional;
        self.master_save_pa = is_new_spool && self.master_cfg.include_pa;
        self.master_save_retract = is_new_spool && self.master_cfg.include_retract;
        self.master_save_max_flow =
            is_new_spool && self.master_cfg.optional_fin == MasterOptionalFin::MaxFlow;
        self.master_save_vfa =
            is_new_spool && self.master_cfg.optional_fin == MasterOptionalFin::VfaSweep;
        self.master_save_temp = !is_new_spool;
    }

    fn apply_master_preset(&mut self, cfg: MasterCalConfig) {
        self.master_cfg = cfg;
        self.sync_master_save_flags();
    }

    fn apply_kind_defaults(&mut self) {
        let practice = MaterialKind::from_id(&self.base.material_id)
            .or_else(|| MaterialKind::from_id(&self.base.material_name))
            .map(|mat| material_practice(self.archetype, self.drive, mat));
        let (start, end, step) = match self.kind {
            CalibrationUiKind::MasterPlate => (0.0, 0.0, 0.0),
            CalibrationUiKind::Temp => self.base.suggested_temp_range(),
            CalibrationUiKind::Pa => self.base.suggested_pa_range(),
            CalibrationUiKind::Flow => self.base.suggested_flow_range(),
            CalibrationUiKind::Fingerprint => (
                self.fp_plan.flow_start_mm3_s,
                self.fp_plan.flow_end_mm3_s,
                5.0,
            ),
            CalibrationUiKind::QuickTemp => {
                let s = (self.nozzle_temp_c - 10.0).clamp(150.0, 280.0);
                (s, s + 20.0, 5.0)
            }
            CalibrationUiKind::QuickRetract => {
                if let Some(p) = practice {
                    self.quick_wipe_start = p.tuning.quick_wipe_start_mm;
                    self.quick_wipe_step = p.tuning.quick_wipe_step_mm;
                    let s = p.tuning.quick_retract_start_mm;
                    let st = p.tuning.quick_retract_step_mm;
                    (s, (s + st * 4.0).min(5.0), st)
                } else if self.drive == DriveKind::Bowden {
                    self.quick_wipe_start = 0.0;
                    self.quick_wipe_step = 0.5;
                    (2.0, 5.0, 0.75)
                } else {
                    self.quick_wipe_start = 0.0;
                    self.quick_wipe_step = 0.5;
                    (0.4, 1.6, 0.3)
                }
            }
            CalibrationUiKind::FlowRatio => (0.96, 1.04, 2.0),
            CalibrationUiKind::Dimensional => (40.0, 20.0, 1.0),
            CalibrationUiKind::FirstLayer => (1.01, 1.09, 2.0),
            CalibrationUiKind::VfaSweep => (40.0, 200.0, 20.0),
        };
        self.start = start;
        self.end = end;
        self.step = step;
        self.result = match self.kind {
            CalibrationUiKind::Temp => self.nozzle_temp_c,
            CalibrationUiKind::Pa => self.base.pressure_advance.unwrap_or(0.04),
            CalibrationUiKind::Flow => self.base.flow_limit_mm3_s,
            CalibrationUiKind::Fingerprint => self.fp_flow_z,
            CalibrationUiKind::QuickTemp => self.nozzle_temp_c,
            CalibrationUiKind::QuickRetract => (start + step * 2.0).min(5.0),
            CalibrationUiKind::FlowRatio => self.base.flow_ratio,
            CalibrationUiKind::FirstLayer => self.base.first_layer_flow_ratio,
            CalibrationUiKind::MasterPlate
            | CalibrationUiKind::Dimensional
            | CalibrationUiKind::VfaSweep => 0.0,
        };
    }

    fn suggest_output_path(&mut self, machine_id: &str, material_id: &str) {
        let home = std::env::var("HOME").unwrap_or_else(|_| ".".to_string());
        let safe_machine: String = machine_id
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || "-_".contains(c) {
                    c
                } else {
                    '_'
                }
            })
            .collect();
        let safe_mat: String = material_id
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || "-_".contains(c) {
                    c
                } else {
                    '_'
                }
            })
            .collect();
        self.output_path = format!(
            "{home}/{safe_machine}_{}_{safe_mat}.gcode",
            self.kind.slug()
        );
    }

    fn current_params(&self) -> CalibrationParams {
        let mut params = self.base.clone();
        params.nozzle_temp_c = self.nozzle_temp_c;
        params.bed_temp_c = self.bed_temp_c;
        params.layer_height_mm = self.layer_height_mm;
        params.line_width_mm = self.line_width_mm;
        params.brim_width_mm = self.brim_width_mm;
        params
    }

    fn current_kind(&self) -> CalibrationKind {
        match self.kind {
            CalibrationUiKind::MasterPlate => CalibrationKind::MasterPlate {
                config: Box::new(self.master_cfg.clone()),
            },
            CalibrationUiKind::Temp => CalibrationKind::TempTower {
                start_c: self.start,
                end_c: self.end,
                step_c: self.step,
                step_height_mm: self.step_height_mm,
            },
            CalibrationUiKind::Pa => CalibrationKind::PressureAdvanceTower {
                start_pa: self.start,
                end_pa: self.end,
                step_pa: self.step,
                step_height_mm: self.step_height_mm,
                smooth_time_s: self.base.pressure_advance_smooth_time_s,
            },
            CalibrationUiKind::Flow => CalibrationKind::MaxFlowTower {
                start_mm3_s: self.start,
                end_mm3_s: self.end,
                step_mm3_s: self.step,
                step_height_mm: self.step_height_mm,
            },
            CalibrationUiKind::Fingerprint => CalibrationKind::HardwareFingerprint {
                plan: self.fp_plan.clone(),
            },
            CalibrationUiKind::QuickTemp => CalibrationKind::QuickTuneTemp {
                start_c: self.start,
                step_c: self.step,
                retract_mm: self.base.retract_mm,
                retract_speed_mm_s: self.base.retract_speed_mm_s,
            },
            CalibrationUiKind::QuickRetract => CalibrationKind::QuickTuneRetract {
                nozzle_temp_c: self.nozzle_temp_c,
                start_retract_mm: self.start,
                step_retract_mm: self.step,
                retract_speed_mm_s: self.base.retract_speed_mm_s,
                start_wipe_mm: self.quick_wipe_start,
                step_wipe_mm: self.quick_wipe_step,
            },
            CalibrationUiKind::FlowRatio => CalibrationKind::FlowRatioTiles {
                base_flow_ratio: self.base.flow_ratio,
                step_pct: self.step,
            },
            CalibrationUiKind::Dimensional => CalibrationKind::DimensionalCoupon {
                outer_x_mm: 40.0,
                outer_y_mm: 20.0,
                hole_small_mm: 5.0,
                hole_large_mm: 10.0,
            },
            CalibrationUiKind::FirstLayer => CalibrationKind::FirstLayerPatch {
                base_flow_ratio: self.base.first_layer_flow_ratio,
                step_pct: self.step,
            },
            CalibrationUiKind::VfaSweep => CalibrationKind::VfaSpeedSweep {
                start_mm_s: self.start,
                end_mm_s: self.end,
                step_mm_s: self.step,
                band_height_mm: self.step_height_mm,
            },
        }
    }
}

impl SliceBearApp {
    /// Prepare one test for the guided setup and generate its G-code. Returns the status
    /// message that the wizard shows.
    pub(super) fn start_setup_test(
        &mut self,
        ctx: &egui::Context,
        kind: CalibrationUiKind,
        send: bool,
    ) -> String {
        let ready = self.catalog.as_ref().is_some_and(|catalog| {
            catalog.machine(&self.machine_id).is_some()
                && catalog.material(&self.material_id).is_some()
        });
        if !ready {
            return "Select a machine and a filament first.".to_string();
        }
        self.load_calibration_profile();
        self.calibration.kind = kind;
        self.calibration.apply_kind_defaults();
        self.generate_calibration_tower(ctx, false, send);
        self.calibration.status.clone().unwrap_or_default()
    }

    pub(super) fn calibration_output_path(&self) -> &str {
        &self.calibration.output_path
    }

    /// Write one measured result from the guided setup into the active profiles.
    pub(super) fn write_setup_result(
        &mut self,
        kind: CalibrationUiKind,
        value: f64,
        fingerprint: Option<(f64, f64, usize)>,
    ) -> String {
        self.load_calibration_profile();
        self.calibration.kind = kind;
        self.calibration.apply_kind_defaults();
        match kind {
            CalibrationUiKind::Fingerprint => {
                if let Some((flow_z, accel_z, fan_band)) = fingerprint {
                    self.calibration.fp_flow_z = flow_z;
                    self.calibration.fp_accel_z = accel_z;
                    self.calibration.fp_fan_band = fan_band;
                }
            }
            CalibrationUiKind::QuickTemp | CalibrationUiKind::QuickRetract => {
                self.calibration.quick_zone = (value.round() as usize).min(4);
            }
            _ => {
                self.calibration.result = value;
            }
        }
        self.write_calibration_result();
        self.calibration
            .status
            .clone()
            .unwrap_or_else(|| "No result was written.".to_string())
    }

    fn generate_calibration_tower(
        &mut self,
        ctx: &egui::Context,
        open_preview: bool,
        send_to_printer: bool,
    ) {
        let kind = self.calibration.current_kind();
        let params = self.calibration.current_params();
        let out = calibration::generate(&kind, &params);
        let target = PathBuf::from(self.calibration.output_path.trim());
        if target.as_os_str().is_empty() {
            self.calibration.status = Some("Enter an output G-code path first.".to_string());
            return;
        }
        if let Err(err) = std::fs::write(&target, &out.gcode) {
            self.calibration.status = Some(format!("Write failed: {err}"));
            return;
        }

        let preview = ToolpathPreview::parse(&out.gcode);
        self.layer = preview
            .layers
            .iter()
            .rposition(|layer| !layer.segments.is_empty())
            .unwrap_or(0);
        self.preview = Some(preview);
        self.show_layers = true;
        self.preview_generation = self.preview_generation.wrapping_add(1);

        let summary = format!(
            "Saved {} ({} bands, {} layers, {:.1} mm tall)",
            target.display(),
            out.steps,
            out.layers,
            out.total_height_mm
        );
        self.calibration.status = Some(summary.clone());
        self.set_notice(Notice::Info(summary));

        if send_to_printer {
            if self.dispatch_rx.is_some() {
                self.calibration.status =
                    Some("Wait for the current printer upload to finish.".to_string());
                return;
            }
            let Some(profile) = self
                .catalog
                .as_ref()
                .and_then(|c| c.machine(&self.machine_id))
                .map(|m| m.profile.clone())
            else {
                self.calibration.status = Some("No machine profile is loaded.".to_string());
                return;
            };
            if profile.network.is_none() {
                self.calibration.status =
                    Some("This printer has no [network] block configured.".to_string());
                return;
            }
            let file_name = target
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_else(|| target.display().to_string());
            let (tx, rx) = mpsc::channel();
            self.dispatch_rx = Some(rx);
            self.dispatch_saved = Some(target.clone());
            self.calibration.status = Some(format!(
                "Sending {file_name} to {}...",
                profile.machine.name
            ));
            self.set_notice(Notice::Info(format!("Sending {file_name}...")));
            let gcode = out.gcode;
            let ctx = ctx.clone();
            let auto_start = self.auto_start_on_send;
            std::thread::spawn(move || {
                let mut profile = profile;
                if let Some(net) = profile.network.as_mut() {
                    net.auto_start_print = auto_start;
                }
                let result =
                    dispatch::send(&profile, &gcode, &target).map_err(|error| error.to_string());
                let _ = tx.send(result);
                ctx.request_repaint();
            });
        } else if open_preview {
            self.active_tab = WorkspaceTab::Plater;
        }
    }

    pub(super) fn calibrate_page(&mut self, ctx: &egui::Context) {
        let current_key = (
            self.machine_id.clone(),
            self.material_id.clone(),
            self.preset.label().to_string(),
        );
        if self.calibration.loaded_key != current_key {
            self.load_calibration_profile();
        }

        let machine_choices: Vec<(String, String)> = self
            .catalog
            .as_ref()
            .map(|c| {
                c.machines
                    .iter()
                    .map(|m| (m.id.clone(), m.name.clone()))
                    .collect()
            })
            .unwrap_or_default();
        let material_choices: Vec<(String, String)> = self
            .catalog
            .as_ref()
            .map(|c| {
                c.materials
                    .iter()
                    .map(|m| (m.id.clone(), m.name.clone()))
                    .collect()
            })
            .unwrap_or_default();
        let has_network = self
            .catalog
            .as_ref()
            .and_then(|c| c.machine(&self.machine_id))
            .and_then(|m| m.profile.network.as_ref())
            .is_some();
        let presets: Vec<Preset> = ["draft", "functional", "strong", "fine"]
            .into_iter()
            .filter_map(|k| Preset::parse(k).ok())
            .collect();

        egui::CentralPanel::default().show(ctx, |ui| {
            egui::ScrollArea::vertical()
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    ui.set_max_width(1000.0);
                    ui.heading("Calibration Towers");
                    ui.label(
                        RichText::new("Hover over any button or slider for a plain-English explanation of what it does.")
                            .size(13.5),
                    );
                    ui.add_space(6.0);

                    // Always-visible quick workflow card
                    ui.group(|ui| {
                        ui.label(
                            RichText::new("Which Towers Do I Need? (2 to 3 Prints Total)")
                                .size(15.0)
                                .strong(),
                        );
                        ui.add_space(3.0);
                        ui.label(
                            RichText::new("Fastest path: Master Calibration Plate (1-Print) combines First-Layer, Flow Ratio, Dimensional, PA, and Retract/Wipe on one compact plate (or swaps PA/Retract for a staged Temp tower in Cold-Start mode).")
                                .size(13.5)
                                .strong(),
                        );
                        ui.label(
                            RichText::new("Or run individual towers:")
                                .size(13.0),
                        );
                        ui.label(
                            RichText::new("1. Hardware Fingerprint (Combo) -- Run ONCE per printer or after hotend/extruder/blower mods. Measures max flow, max accel, and fan spin-up lead in one print.")
                                .size(13.5),
                        );
                        ui.label(
                            RichText::new("2. Temperature Tower -- Run ONCE per new filament brand/type (skip if your current temp prints cleanly).")
                                .size(13.5),
                        );
                        ui.label(
                            RichText::new("3. Pressure Advance -- Run ONCE per filament family (PLA, PETG, TPU) for sharp corners with no bulges or seam gaps.")
                                .size(13.5),
                        );
                        ui.label(
                            RichText::new("Optional: Max Volumetric Flow -- Only needed to test a second filament max speed without reprinting Fingerprint.")
                                .size(13.5),
                        );
                    });

                    ui.add_space(6.0);
                    let active_mat = MaterialKind::from_id(&self.material_id);
                    let cal_pal = UiPalette::from_visuals(ui.visuals());
                    egui::CollapsingHeader::new(format!(
                        "Best-Practice Starting Table ({} / {})",
                        self.calibration.archetype.short_label(),
                        self.calibration.drive.label()
                    ))
                    .default_open(false)
                    .show(ui, |ui| {
                        ui.label(
                            RichText::new("First layer baseline: 20-25 mm/s, 500 mm/s² accel, 0.50 mm bead width (0.4 nozzle), 1.05x L0 flow, 0.00 mm Z offset, 1 skirt loop, 25% infill overlap.")
                                .small()
                                .color(cal_pal.muted_text),
                        );
                        ui.add_space(4.0);
                        egui::Grid::new("cal_best_practices_table")
                            .striped(true)
                            .spacing([10.0, 4.0])
                            .show(ui, |ui| {
                                for h in [
                                    "Material",
                                    "Temp / Bed",
                                    "Fan",
                                    "Perim / Ext / Infill",
                                    "Flow Cap",
                                    "Retract / Wipe",
                                    "PA Range",
                                    "Notes",
                                ] {
                                    ui.label(RichText::new(h).small().strong());
                                }
                                ui.end_row();
                                for mat in MaterialKind::ALL {
                                    let p = material_practice(
                                        self.calibration.archetype,
                                        self.calibration.drive,
                                        mat,
                                    );
                                    let is_cur = active_mat == Some(mat);
                                    let name_txt = if is_cur {
                                        RichText::new(format!("{} *", mat.name()))
                                            .small()
                                            .strong()
                                            .color(cal_pal.ok_text)
                                    } else {
                                        RichText::new(mat.name()).small().strong()
                                    };
                                    let base_ret = self
                                        .catalog
                                        .as_ref()
                                        .and_then(|c| c.machine(&self.machine_id))
                                        .map(|m| m.profile.extruder.base_retract_mm)
                                        .unwrap_or(if self.calibration.drive == DriveKind::Bowden {
                                            4.5
                                        } else {
                                            0.8
                                        });
                                    ui.label(name_txt);
                                    ui.label(RichText::new(format!("{} / {} C", p.nozzle_temp_c, p.bed_temp_c)).small());
                                    ui.label(RichText::new(format!("{}-{}%", p.fan_min_pct, p.fan_max_pct)).small());
                                    ui.label(RichText::new(format!("{:.0}/{:.0}/{:.0}", p.perimeter_mm_s, p.external_perimeter_mm_s, p.infill_mm_s)).small());
                                    ui.label(RichText::new(format!("{:.1} mm3/s", p.max_volumetric_flow_mm3_s)).small());
                                    ui.label(RichText::new(format!("{:.2} / {:.1} mm", p.effective_retract_mm(base_ret), p.wipe_mm)).small());
                                    ui.label(RichText::new(format!("{:.2}..{:.2}", p.tuning.pa_start, p.tuning.pa_end)).small());
                                    ui.label(RichText::new(p.note).small().color(cal_pal.muted_text));
                                    ui.end_row();
                                }
                            });
                    });

                    ui.add_space(8.0);

                    // Profile picker bar
                    let mut profile_changed = false;
                    ui.group(|ui| {
                        ui.horizontal_wrapped(|ui| {
                            ui.label(RichText::new("Printer:").strong());
                            let machine_label = machine_choices
                                .iter()
                                .find(|(id, _)| *id == self.machine_id)
                                .map(|(_, name)| name.as_str())
                                .unwrap_or(self.machine_id.as_str());
                            egui::ComboBox::from_id_salt("cal-machine")
                                .selected_text(machine_label)
                                .show_ui(ui, |ui| {
                                    for (id, name) in &machine_choices {
                                        if ui
                                            .selectable_value(&mut self.machine_id, id.clone(), name)
                                            .changed()
                                        {
                                            profile_changed = true;
                                        }
                                    }
                                })
                                .response
                                .on_hover_text("Select which printer profile to calibrate. Towers use this printer bed center, start/end macros, firmware dialect, and saved results write back to its TOML.");

                            ui.add_space(8.0);
                            ui.label(RichText::new("Material:").strong());
                            let material_label = material_choices
                                .iter()
                                .find(|(id, _)| *id == self.material_id)
                                .map(|(_, name)| name.as_str())
                                .unwrap_or(self.material_id.as_str());
                            egui::ComboBox::from_id_salt("cal-material")
                                .selected_text(material_label)
                                .show_ui(ui, |ui| {
                                    for (id, name) in &material_choices {
                                        if ui
                                            .selectable_value(&mut self.material_id, id.clone(), name)
                                            .changed()
                                        {
                                            profile_changed = true;
                                        }
                                    }
                                })
                                .response
                                .on_hover_text("Select the filament currently loaded in the printer. Controls nozzle/bed temps, fan curve, and polymer melt model.");

                            ui.add_space(8.0);
                            ui.label(RichText::new("Preset:").strong());
                            egui::ComboBox::from_id_salt("cal-preset")
                                .selected_text(self.preset.label())
                                .show_ui(ui, |ui| {
                                    for preset in &presets {
                                        if ui
                                            .selectable_value(&mut self.preset, *preset, preset.label())
                                            .changed()
                                        {
                                            profile_changed = true;
                                        }
                                    }
                                })
                                .response
                                .on_hover_text("Base print preset supplying default layer height, line width, and perimeter speeds.");
                        });

                        ui.add_space(4.0);
                        let fan_full = self.calibration.base.full_fan_layer();
                        let pa = self
                            .calibration
                            .base
                            .pressure_advance
                            .map(|v| format!("{v:.3}"))
                            .unwrap_or_else(|| "not set".to_string());
                        ui.label(
                            RichText::new(format!(
                                "{} | Bed center X{:.1} Y{:.1} | First layer {:.0} C / {:.0} C | Fan {:.0}-{:.0}% (off {}, full {}) | PA {} | Flow cap {:.1} mm3/s",
                                match self.calibration.base.firmware {
                                    Firmware::Klipper => "Klipper",
                                    Firmware::Marlin => "Marlin",
                                },
                                self.calibration.base.center_x,
                                self.calibration.base.center_y,
                                self.calibration.base.first_layer_nozzle_temp_c,
                                self.calibration.base.bed_temp_c,
                                self.calibration.base.fan_min_pct,
                                self.calibration.base.fan_max_pct,
                                self.calibration.base.disable_fan_first_layers,
                                fan_full,
                                pa,
                                self.calibration.base.flow_limit_mm3_s,
                            ))
                            .size(13.0),
                        );
                    });

                    if profile_changed {
                        if !self.print_edits.dirty
                            && !self.filament_edits.dirty
                            && !self.printer_edits.dirty
                        {
                            self.sync_edits_from_catalog();
                        }
                        self.load_calibration_profile();
                        self.queue_repack(false);
                    }

                    ui.add_space(8.0);

                    // Tower type selector with hover descriptions
                    ui.horizontal_wrapped(|ui| {
                        let kinds = [
                            (CalibrationUiKind::MasterPlate, "Master Calibration Plate (1-Print)"),
                            (CalibrationUiKind::Fingerprint, "1. Hardware Fingerprint (Combo)"),
                            (CalibrationUiKind::Temp, "2. Temperature Tower"),
                            (CalibrationUiKind::Pa, "3. Pressure Advance"),
                            (CalibrationUiKind::Flow, "Optional: Max Volumetric Flow"),
                            (CalibrationUiKind::QuickTemp, "Quick Tune 1: Temp & Bridge"),
                            (CalibrationUiKind::QuickRetract, "Quick Tune 2: Retract & Wipe"),
                            (CalibrationUiKind::FlowRatio, "Flow Ratio Tiles"),
                            (CalibrationUiKind::Dimensional, "Dimensional & Holes"),
                            (CalibrationUiKind::FirstLayer, "First-Layer Squish"),
                            (CalibrationUiKind::VfaSweep, "VFA Speed Sweep"),
                        ];
                        let cal_palette = UiPalette::from_visuals(ui.visuals());
                        for (kind, label) in kinds {
                            let active = self.calibration.kind == kind;
                            let btn = if active {
                                egui::Button::new(
                                    RichText::new(label)
                                        .size(14.5)
                                        .strong()
                                        .color(egui::Color32::WHITE),
                                )
                                .fill(cal_palette.primary_fill)
                                .stroke(egui::Stroke::new(1.5_f32, egui::Color32::from_rgb(185, 225, 255)))
                            } else {
                                egui::Button::new(RichText::new(label).size(14.5).strong())
                            };
                            let resp = ui.add(btn).on_hover_text(kind.hover_help());
                            if resp.clicked() {
                                self.calibration.kind = kind;
                                self.calibration.apply_kind_defaults();
                                self.calibration
                                    .suggest_output_path(&self.machine_id, &self.material_id);
                            }
                        }
                    });

                    ui.add_space(6.0);
                    let score_pal = UiPalette::from_visuals(ui.visuals());
                    self.draw_tuning_scorecard(ui, score_pal);

                    ui.add_space(8.0);

                    // Context-aware reading guide for the currently selected tower
                    ui.group(|ui| {
                        ui.label(
                            RichText::new("How to Read This Tower")
                                .size(15.0)
                                .strong()
                                .color(egui::Color32::from_rgb(120, 215, 255)),
                        );
                        ui.add_space(3.0);
                        match self.calibration.kind {
                            CalibrationUiKind::MasterPlate => {
                                let cfg = &self.calibration.master_cfg;
                                let is_new = cfg.mode == MasterCalMode::NewSpool;
                                ui.label(
                                    RichText::new(format!(
                                        "Compact <= 104x80 mm plate centered on bed ({}).",
                                        cfg.mode.label()
                                    ))
                                    .size(13.5),
                                );
                                if cfg.include_first_layer {
                                    let vals: Vec<String> = cfg
                                        .first_layer_ratios(self.calibration.base.first_layer_flow_ratio)
                                        .iter()
                                        .enumerate()
                                        .map(|(i, r)| format!("#{}: {r:.3}x", i + 1))
                                        .collect();
                                    ui.label(RichText::new(format!("- Front (First-Layer Squish, L0): {}", vals.join("  "))).small());
                                }
                                if cfg.include_flow_ratio {
                                    let vals: Vec<String> = cfg
                                        .flow_ratios(self.calibration.base.flow_ratio)
                                        .iter()
                                        .enumerate()
                                        .map(|(i, r)| format!("#{}: {r:.3}x", i + 1))
                                        .collect();
                                    ui.label(RichText::new(format!("- Mid-Left (Flow Ratio Tiles, 5 layers): {}", vals.join("  "))).small());
                                }
                                if cfg.include_dimensional {
                                    ui.label(RichText::new("- Mid-Right (Dimensional Coupon, 4 mm): 40x20 mm outer, 5 & 10 mm bores.").small());
                                }
                                if is_new {
                                    if cfg.include_pa {
                                        let vals: Vec<String> = cfg
                                            .pa_values()
                                            .iter()
                                            .enumerate()
                                            .map(|(i, v)| format!("B{}: {v:.3}", i + 1))
                                            .collect();
                                        ui.label(RichText::new(format!("- Back-Left (PA L-Chevron, scoped & restored): {}", vals.join("  "))).small());
                                    }
                                    if cfg.include_retract {
                                        let vals: Vec<String> = cfg
                                            .retract_wipe_zones()
                                            .iter()
                                            .enumerate()
                                            .map(|(i, (r, w))| format!("Z{}: {r:.2}/{w:.1}mm", i + 1))
                                            .collect();
                                        ui.label(RichText::new(format!("- Back-Center (Retract/Wipe, 1-5 ribs): {}", vals.join("  "))).small());
                                    }
                                    match cfg.optional_fin {
                                        MasterOptionalFin::None => {}
                                        MasterOptionalFin::MaxFlow => {
                                            let vals: Vec<String> = cfg
                                                .max_flow_values()
                                                .iter()
                                                .enumerate()
                                                .map(|(i, f)| format!("B{}: {f:.1}", i + 1))
                                                .collect();
                                            ui.label(RichText::new(format!("- Back-Right (Max Flow mm3/s): {}", vals.join("  "))).small());
                                        }
                                        MasterOptionalFin::VfaSweep => {
                                            let max_v = self.calibration.base.max_speed_mm_s.min(self.calibration.base.max_print_speed_mm_s);
                                            let vals: Vec<String> = cfg
                                                .vfa_speeds(max_v)
                                                .iter()
                                                .enumerate()
                                                .map(|(i, s)| format!("B{}: {s:.0}", i + 1))
                                                .collect();
                                            ui.label(RichText::new(format!("- Back-Right (VFA Sweep mm/s): {}", vals.join("  "))).small());
                                        }
                                    }
                                } else {
                                    let vals: Vec<String> = cfg
                                        .temp_zones()
                                        .iter()
                                        .enumerate()
                                        .map(|(i, t)| format!("Z{}: {t:.0}C", i + 1))
                                        .collect();
                                    ui.label(RichText::new(format!("- Back (Temp & Bridge above 4 mm, 1-5 ribs): {}", vals.join("  "))).small());
                                }
                            }
                            CalibrationUiKind::Fingerprint => {
                                let count = self.calibration.fp_plan.fan_lead_bands_ms.len().max(4);
                                let band_h = (self.calibration.fp_plan.flow_tower_height_mm
                                    / count as f64)
                                    .max(self.calibration.layer_height_mm * 5.0);
                                ui.label(
                                    RichText::new(format!(
                                        "Prints one {:.1} mm tall rectangle split into {count} bands (~{band_h:.1} mm each, Band 0 at bottom to Band {} at top) separated by tactile V-grooves you can see and feel.",
                                        self.calibration.fp_plan.flow_tower_height_mm,
                                        count.saturating_sub(1),
                                    ))
                                    .size(13.5),
                                );
                                ui.label(
                                    RichText::new(format!(
                                        "- Clean Flow Z ({:.1}..{:.1} mm3/s): Measure with calipers from the bed up to where the wall turns matte/dull, rough, or starts under-extruding.",
                                        self.calibration.fp_plan.flow_start_mm3_s,
                                        self.calibration.fp_plan.flow_end_mm3_s,
                                    ))
                                    .size(13.5),
                                );
                                ui.label(
                                    RichText::new(format!(
                                        "- Clean Accel Z ({:.0}..{:.0} mm/s2): Measure from the bed up to where rippling/ghosting appears after the corners.",
                                        self.calibration.fp_plan.accel_start_mm_s2,
                                        self.calibration.fp_plan.accel_end_mm_s2,
                                    ))
                                    .size(13.5),
                                );
                                ui.label(
                                    RichText::new(format!(
                                        "- Best Fan-Lead Band ({:?} ms): Pick the band index (0 = bottom) with the sharpest corners and cleanest surface.",
                                        self.calibration.fp_plan.fan_lead_bands_ms,
                                    ))
                                    .size(13.5),
                                );
                                ui.label(
                                    RichText::new("Saves: max_volumetric_flow_mm3_s, max_accel_mm_s2, and blower spinup_ms into your printer TOML.")
                                        .size(13.0),
                                );
                            }
                            CalibrationUiKind::Temp => {
                                ui.label(
                                    RichText::new(format!(
                                        "Starts at {:.0} C at the bottom and changes by {:.0} C every {:.1} mm up to {:.0} C at the top.",
                                        self.calibration.start,
                                        self.calibration.step,
                                        self.calibration.step_height_mm,
                                        self.calibration.end,
                                    ))
                                    .size(13.5),
                                );
                                ui.label(
                                    RichText::new("- Look for smooth walls with minimal stringing, then flex or snap the tower to confirm strong layer adhesion.")
                                        .size(13.5),
                                );
                                ui.label(
                                    RichText::new("Saves: nozzle temperature override for this printer + material in materials.toml.")
                                        .size(13.0),
                                );
                            }
                            CalibrationUiKind::Pa => {
                                ui.label(
                                    RichText::new(format!(
                                        "Starts at {:.3} at the bottom and steps by {:.3} every {:.1} mm up to {:.3} at the top.",
                                        self.calibration.start,
                                        self.calibration.step,
                                        self.calibration.step_height_mm,
                                        self.calibration.end,
                                    ))
                                    .size(13.5),
                                );
                                ui.label(
                                    RichText::new("- Inspect the 90-degree corners: too low = rounded bulges; too high = pinched corners or seam gaps. Pick the sharpest flat corner band.")
                                        .size(13.5),
                                );
                                ui.label(
                                    RichText::new("Saves: Klipper pressure_advance in printer TOML (or Marlin linear_advance_k in materials.toml).")
                                        .size(13.0),
                                );
                            }
                            CalibrationUiKind::QuickTemp => {
                                ui.label("Fast 5-zone temp & bridge test (~10 min, ~4 g). Front-left base chamfer marks orientation; count 1-5 raised ribs on the left spine to match each zone.");
                            }
                            CalibrationUiKind::QuickRetract => {
                                ui.label("Fast 5-zone retraction & wipe comb (~6 min, ~2 g) locked to your Pass 1 temperature. Count 1-5 raised ribs on the left spine to match each zone.");
                            }
                            CalibrationUiKind::FlowRatio => {
                                ui.label("Prints 5 flat top-surface tiles stepping flow_ratio around your current value. Pick the smoothest, gap-free top surface.");
                            }
                            CalibrationUiKind::Dimensional => {
                                ui.label("Prints a 40x20x4 mm coupon with 5 mm and 10 mm reference bores. Measure with calipers to compute exact XY shrinkage, hole, and elephant-foot compensation.");
                            }
                            CalibrationUiKind::FirstLayer => {
                                ui.label("Prints 5 single-layer squish patches stepping first_layer_flow_ratio to dial bed adhesion and line welding.");
                            }
                            CalibrationUiKind::VfaSweep => {
                                ui.label("Prints a single-wall tower stepping speed from bottom to top. Record any noisy/ringing speed range into [traits.motion].avoid_speed_bands.");
                            }
                            CalibrationUiKind::Flow => {
                                ui.label(
                                    RichText::new(format!(
                                        "Starts at {:.1} mm3/s at the bottom and steps by {:.1} mm3/s every {:.1} mm up to {:.1} mm3/s at the top.",
                                        self.calibration.start,
                                        self.calibration.step,
                                        self.calibration.step_height_mm,
                                        self.calibration.end,
                                    ))
                                    .size(13.5),
                                );
                                ui.label(
                                    RichText::new("- Pick the highest glossy, solid band just below where walls turn matte, rough, or start showing extrusion gaps.")
                                        .size(13.5),
                                );
                                ui.label(
                                    RichText::new("Saves: max_volumetric_flow_mm3_s override for this printer + material in materials.toml.")
                                        .size(13.0),
                                );
                            }
                        }
                    });

                    ui.add_space(8.0);

                    // Card 1: Tower parameters + Generate / Preview / Send
                    ui.group(|ui| {
                        ui.label(RichText::new("1. Generate Tower").size(15.0).strong());
                        ui.add_space(4.0);

                        if self.calibration.kind == CalibrationUiKind::MasterPlate {
                            ui.horizontal_wrapped(|ui| {
                                ui.label(RichText::new("Presets:").strong());
                                if ui.button("New Spool (Locked Temp)").clicked() {
                                    let mut cfg = MasterCalConfig::new_spool(&self.calibration.base);
                                    if let Some(p) = MaterialKind::from_id(&self.calibration.base.material_id)
                                        .map(|mat| material_practice(self.calibration.archetype, self.calibration.drive, mat))
                                    {
                                        cfg.retract_start_mm = p.tuning.quick_retract_start_mm;
                                        cfg.retract_step_mm = p.tuning.quick_retract_step_mm;
                                        cfg.wipe_start_mm = p.tuning.quick_wipe_start_mm;
                                        cfg.wipe_step_mm = p.tuning.quick_wipe_step_mm;
                                    }
                                    self.calibration.apply_master_preset(cfg);
                                }
                                if ui.button("Full Machine + Material").clicked() {
                                    let mut cfg = MasterCalConfig::full_machine_material(&self.calibration.base);
                                    if let Some(p) = MaterialKind::from_id(&self.calibration.base.material_id)
                                        .map(|mat| material_practice(self.calibration.archetype, self.calibration.drive, mat))
                                    {
                                        cfg.retract_start_mm = p.tuning.quick_retract_start_mm;
                                        cfg.retract_step_mm = p.tuning.quick_retract_step_mm;
                                        cfg.wipe_start_mm = p.tuning.quick_wipe_start_mm;
                                        cfg.wipe_step_mm = p.tuning.quick_wipe_step_mm;
                                    }
                                    self.calibration.apply_master_preset(cfg);
                                }
                                if ui.button("Cold-Start (With Temp)").clicked() {
                                    self.calibration.apply_master_preset(
                                        MasterCalConfig::cold_start(&self.calibration.base),
                                    );
                                }
                            });
                            let mut mode_changed = false;
                            ui.horizontal_wrapped(|ui| {
                                ui.label(RichText::new("Mode:").strong());
                                mode_changed |= ui
                                    .radio_value(
                                        &mut self.calibration.master_cfg.mode,
                                        MasterCalMode::NewSpool,
                                        MasterCalMode::NewSpool.label(),
                                    )
                                    .changed();
                                mode_changed |= ui
                                    .radio_value(
                                        &mut self.calibration.master_cfg.mode,
                                        MasterCalMode::ColdStart,
                                        MasterCalMode::ColdStart.label(),
                                    )
                                    .changed();
                            });
                            let mut toggles_changed = mode_changed;
                            ui.horizontal_wrapped(|ui| {
                                toggles_changed |= ui.checkbox(&mut self.calibration.master_cfg.include_first_layer, "First-Layer Squish").changed();
                                toggles_changed |= ui.checkbox(&mut self.calibration.master_cfg.include_flow_ratio, "Flow Ratio Tiles").changed();
                                toggles_changed |= ui.checkbox(&mut self.calibration.master_cfg.include_dimensional, "Dimensional & Holes").changed();
                            });
                            if self.calibration.master_cfg.mode == MasterCalMode::NewSpool {
                                ui.horizontal_wrapped(|ui| {
                                    toggles_changed |= ui.checkbox(&mut self.calibration.master_cfg.include_pa, "PA Chevron").changed();
                                    toggles_changed |= ui.checkbox(&mut self.calibration.master_cfg.include_retract, "Retract & Wipe Posts").changed();
                                    ui.label("Optional fin:");
                                    egui::ComboBox::from_id_salt("master-optional-fin")
                                        .selected_text(self.calibration.master_cfg.optional_fin.label())
                                        .show_ui(ui, |ui| {
                                            for opt in [
                                                MasterOptionalFin::None,
                                                MasterOptionalFin::MaxFlow,
                                                MasterOptionalFin::VfaSweep,
                                            ] {
                                                toggles_changed |= ui
                                                    .selectable_value(
                                                        &mut self.calibration.master_cfg.optional_fin,
                                                        opt,
                                                        opt.label(),
                                                    )
                                                    .changed();
                                            }
                                        });
                                });
                            } else {
                                ui.label(
                                    RichText::new("Cold-Start stages a 5-zone Temp & Bridge tower above 4.0 mm; PA, Retract, Max Flow, and VFA are locked out so they do not fight temperature changes.")
                                        .small()
                                        .color(Color32::from_rgb(235, 185, 80)),
                                );
                            }
                            if toggles_changed {
                                self.calibration.sync_master_save_flags();
                            }
                            egui::CollapsingHeader::new("Fine-tune module ranges")
                                .default_open(false)
                                .show(ui, |ui| {
                                    ui.horizontal_wrapped(|ui| {
                                        ui.add(egui::DragValue::new(&mut self.calibration.master_cfg.first_layer_step_pct).speed(0.2).range(0.5..=5.0).prefix("L0 step: ").suffix("%"));
                                        ui.add(egui::DragValue::new(&mut self.calibration.master_cfg.flow_ratio_step_pct).speed(0.2).range(0.5..=5.0).prefix("Flow step: ").suffix("%"));
                                    });
                                    if self.calibration.master_cfg.mode == MasterCalMode::NewSpool {
                                        ui.horizontal_wrapped(|ui| {
                                            ui.add(egui::DragValue::new(&mut self.calibration.master_cfg.pa_start).speed(0.002).range(0.0..=1.0).prefix("PA: "));
                                            ui.add(egui::DragValue::new(&mut self.calibration.master_cfg.pa_end).speed(0.002).range(0.0..=1.0).prefix("to "));
                                            ui.add(egui::DragValue::new(&mut self.calibration.master_cfg.pa_bands).range(4..=12).prefix("bands: "));
                                        });
                                        ui.horizontal_wrapped(|ui| {
                                            ui.add(egui::DragValue::new(&mut self.calibration.master_cfg.retract_start_mm).speed(0.05).range(0.0..=5.0).prefix("Retract: ").suffix(" mm"));
                                            ui.add(egui::DragValue::new(&mut self.calibration.master_cfg.retract_step_mm).speed(0.05).range(0.05..=1.5).prefix("step ").suffix(" mm"));
                                            ui.add(egui::DragValue::new(&mut self.calibration.master_cfg.wipe_start_mm).speed(0.1).range(0.0..=5.0).prefix("Wipe: ").suffix(" mm"));
                                            ui.add(egui::DragValue::new(&mut self.calibration.master_cfg.wipe_step_mm).speed(0.1).range(0.0..=2.0).prefix("step ").suffix(" mm"));
                                        });
                                        if self.calibration.master_cfg.optional_fin == MasterOptionalFin::MaxFlow {
                                            ui.horizontal_wrapped(|ui| {
                                                ui.add(egui::DragValue::new(&mut self.calibration.master_cfg.max_flow_start_mm3_s).speed(0.5).range(1.0..=50.0).prefix("MaxFlow: ").suffix(" mm3/s"));
                                                ui.add(egui::DragValue::new(&mut self.calibration.master_cfg.max_flow_end_mm3_s).speed(0.5).range(2.0..=60.0).prefix("to ").suffix(" mm3/s"));
                                            });
                                        } else if self.calibration.master_cfg.optional_fin == MasterOptionalFin::VfaSweep {
                                            ui.horizontal_wrapped(|ui| {
                                                ui.add(egui::DragValue::new(&mut self.calibration.master_cfg.vfa_start_mm_s).speed(2.0).range(15.0..=250.0).prefix("VFA: ").suffix(" mm/s"));
                                                ui.add(egui::DragValue::new(&mut self.calibration.master_cfg.vfa_end_mm_s).speed(2.0).range(30.0..=350.0).prefix("to ").suffix(" mm/s"));
                                            });
                                        }
                                    } else {
                                        ui.horizontal_wrapped(|ui| {
                                            ui.add(egui::DragValue::new(&mut self.calibration.master_cfg.temp_start_c).speed(1.0).range(150.0..=280.0).prefix("Temp start: ").suffix(" C"));
                                            ui.add(egui::DragValue::new(&mut self.calibration.master_cfg.temp_step_c).speed(1.0).range(1.0..=15.0).prefix("step: ").suffix(" C"));
                                        });
                                    }
                                });
                        } else if self.calibration.kind == CalibrationUiKind::Dimensional {
                            ui.label(
                                RichText::new(
                                    "Target coupon: 40.0 x 20.0 x 4.0 mm with 5.0 mm and 10.0 mm reference bores (solid floor/top + connecting infill).",
                                )
                                .size(13.5),
                            );
                        } else if matches!(
                            self.calibration.kind,
                            CalibrationUiKind::FlowRatio | CalibrationUiKind::FirstLayer
                        ) {
                            let base_ratio = if self.calibration.kind == CalibrationUiKind::FlowRatio
                            {
                                self.calibration.base.flow_ratio
                            } else {
                                self.calibration.base.first_layer_flow_ratio
                            };
                            ui.add(
                                egui::Slider::new(&mut self.calibration.step, 0.5..=5.0)
                                    .fixed_decimals(1)
                                    .suffix("%")
                                    .text("Step between tiles/patches"),
                            )
                            .on_hover_text("Percentage step between the 5 printed tiles (-2x, -1x, 0, +1x, +2x).");
                            let step = (self.calibration.step.abs() / 100.0).clamp(0.005, 0.1);
                            let summary: Vec<String> = (-2..=2)
                                .enumerate()
                                .map(|(idx, i)| {
                                    let r = (base_ratio * (1.0 + i as f64 * step)).clamp(0.7, 1.5);
                                    format!("#{}: {r:.3}x", idx + 1)
                                })
                                .collect();
                            ui.label(RichText::new(summary.join("   ")).small());
                        } else if self.calibration.kind != CalibrationUiKind::Fingerprint {
                            let (unit, range, step_range, decimals) = match self.calibration.kind {
                                CalibrationUiKind::Temp => (" C", 160.0..=300.0, 1.0..=20.0, 0),
                                CalibrationUiKind::Pa => ("", 0.0..=0.25, 0.002..=0.05, 3),
                                CalibrationUiKind::QuickTemp => (" C", 150.0..=280.0, 1.0..=15.0, 0),
                                CalibrationUiKind::QuickRetract => (" mm", 0.0..=5.0, 0.1..=1.5, 2),
                                CalibrationUiKind::VfaSweep => (" mm/s", 20.0..=300.0, 5.0..=50.0, 0),
                                CalibrationUiKind::Flow
                                | CalibrationUiKind::MasterPlate
                                | CalibrationUiKind::Fingerprint
                                | CalibrationUiKind::FlowRatio
                                | CalibrationUiKind::FirstLayer
                                | CalibrationUiKind::Dimensional => {
                                    (" mm3/s", 0.1..=60.0, 0.5..=10.0, 1)
                                }
                            };
                            ui.add(
                                egui::Slider::new(&mut self.calibration.start, range.clone())
                                    .fixed_decimals(decimals)
                                    .suffix(unit)
                                    .text("Start"),
                            )
                            .on_hover_text("Value printed on the bottom band (Band 0).");
                            ui.add(
                                egui::Slider::new(&mut self.calibration.end, range)
                                    .fixed_decimals(decimals)
                                    .suffix(unit)
                                    .text("End"),
                            )
                            .on_hover_text("Target value printed on the top band.");
                            ui.add(
                                egui::Slider::new(&mut self.calibration.step, step_range)
                                    .fixed_decimals(decimals)
                                    .suffix(unit)
                                    .text("Step"),
                            )
                            .on_hover_text("Amount changed between each vertical band.");
                            ui.add(
                                egui::Slider::new(&mut self.calibration.step_height_mm, 2.0..=15.0)
                                    .fixed_decimals(1)
                                    .suffix(" mm")
                                    .text("Band height"),
                            )
                            .on_hover_text("Vertical height of each test band in millimeters. Taller bands are easier to inspect and measure.");
                        }

                        if self.calibration.kind != CalibrationUiKind::Temp {
                            ui.add(
                                egui::Slider::new(&mut self.calibration.nozzle_temp_c, 160.0..=300.0)
                                    .fixed_decimals(0)
                                    .suffix(" C")
                                    .text("Nozzle temp"),
                            )
                            .on_hover_text("Steady nozzle temperature used from layer 1 onward during the tower print.");
                        }
                        ui.add(
                            egui::Slider::new(&mut self.calibration.bed_temp_c, 0.0..=120.0)
                                .fixed_decimals(0)
                                .suffix(" C")
                                .text("Bed temp"),
                        )
                        .on_hover_text("Heated bed temperature for the tower. Keep at your normal filament bed temp so the brim sticks.");
                        ui.add(
                            egui::Slider::new(&mut self.calibration.layer_height_mm, 0.08..=0.40)
                                .fixed_decimals(2)
                                .suffix(" mm")
                                .text("Layer height"),
                        )
                        .on_hover_text("Layer thickness for tower layers above the first layer (typically 0.20 mm for a 0.4 mm nozzle).");
                        ui.add(
                            egui::Slider::new(&mut self.calibration.line_width_mm, 0.25..=0.90)
                                .fixed_decimals(2)
                                .suffix(" mm")
                                .text("Line width"),
                        )
                        .on_hover_text("Extrusion track width for the two perimeter walls (Flow and Fingerprint towers may widen this automatically to hit high mm3/s within speed caps).");
                        ui.add(
                            egui::Slider::new(&mut self.calibration.brim_width_mm, 0.0..=15.0)
                                .fixed_decimals(1)
                                .suffix(" mm")
                                .text("Brim width (0 = off)"),
                        )
                        .on_hover_text("First-layer concentric anchor skirt fused to the outside of the tower base. Use 6 to 8 mm so narrow towers do not detach during high acceleration. Set to 0 to disable.");

                        if self.calibration.kind == CalibrationUiKind::Flow {
                            ui.label(
                                RichText::new(format!(
                                    "Flow bands use a {:.2} mm test width; first layer stays at {:.0} mm/s.",
                                    self.calibration.base.flow_test_line_width_mm(self.calibration.end),
                                    self.calibration.base.first_layer_speed_mm_s
                                ))
                                .size(13.0),
                            );
                        }

                        ui.add_space(6.0);
                        ui.horizontal(|ui| {
                            ui.label("Output file:");
                            ui.add(
                                egui::TextEdit::singleline(&mut self.calibration.output_path)
                                    .desired_width(460.0),
                            )
                            .on_hover_text("Local file path where the generated calibration G-code is written.");
                        });

                        ui.add_space(8.0);
                        let action_palette = UiPalette::from_visuals(ui.visuals());
                        ui.horizontal_wrapped(|ui| {
                            if ui
                                .add(
                                    egui::Button::new(
                                        RichText::new("Generate & Preview")
                                            .size(14.5)
                                            .strong()
                                            .color(egui::Color32::WHITE),
                                    )
                                    .fill(action_palette.primary_fill)
                                    .min_size(egui::vec2(168.0, 34.0)),
                                )
                                .on_hover_text("Generate the tower G-code, save it to the output path, and jump to the Plater layer preview so you can inspect the brim and toolpaths.")
                                .clicked()
                            {
                                self.generate_calibration_tower(ctx, true, false);
                            }
                            let send_label = if has_network {
                                format!("Generate & Send to {}", self.calibration.base.machine_name)
                            } else {
                                "No [network] configured".to_string()
                            };
                            let send_ready = has_network && self.dispatch_rx.is_none();
                            if ui
                                .add_enabled(
                                    send_ready,
                                    egui::Button::new(
                                        RichText::new(send_label)
                                            .size(14.5)
                                            .strong()
                                            .color(egui::Color32::WHITE),
                                    )
                                    .fill(if send_ready {
                                        action_palette.send_fill
                                    } else {
                                        egui::Color32::from_gray(68)
                                    })
                                    .min_size(egui::vec2(215.0, 34.0)),
                                )
                                .on_hover_text("Generate the tower G-code, save locally, and upload it straight to your printer via Moonraker/OctoPrint.")
                                .on_disabled_hover_text("Configure a [network] block in the Printers tab (or wait for the current upload to finish) to send directly.")
                                .clicked()
                            {
                                self.generate_calibration_tower(ctx, false, true);
                            }
                            if ui
                                .add(
                                    egui::Button::new(RichText::new("Save G-code Only").size(14.0).strong())
                                        .min_size(egui::vec2(148.0, 34.0)),
                                )
                                .on_hover_text("Generate and write the G-code file to disk without switching tabs or uploading.")
                                .clicked()
                            {
                                self.generate_calibration_tower(ctx, false, false);
                            }
                        });
                    });

                    ui.add_space(8.0);

                    // Card 2: Write measured results back to profile
                    ui.group(|ui| {
                        ui.label(
                            RichText::new("2. Write Measured Result to Profile")
                                .size(15.0)
                                .strong(),
                        );
                        ui.label(
                            RichText::new("After printing, enter your measured height or best band below and click Write Result to save it into your TOML profile.")
                                .size(13.5),
                        );
                        ui.add_space(4.0);

                        if self.calibration.kind == CalibrationUiKind::MasterPlate {
                            let cfg = &self.calibration.master_cfg;
                            let is_new = cfg.mode == MasterCalMode::NewSpool;
                            if cfg.include_first_layer {
                                let ratios = cfg.first_layer_ratios(self.calibration.base.first_layer_flow_ratio);
                                ui.checkbox(&mut self.calibration.master_save_first_layer, RichText::new("First-Layer Squish").strong());
                                ui.add_enabled_ui(self.calibration.master_save_first_layer, |ui| {
                                    ui.horizontal_wrapped(|ui| {
                                        for (idx, r) in ratios.iter().enumerate() {
                                            if ui.selectable_label((self.calibration.master_first_layer_flow - r).abs() < 0.001, format!("#{} ({r:.3}x)", idx + 1)).clicked() {
                                                self.calibration.master_first_layer_flow = *r;
                                            }
                                        }
                                        ui.add(egui::DragValue::new(&mut self.calibration.master_first_layer_flow).speed(0.005).range(0.7..=1.5).fixed_decimals(3).suffix("x"));
                                        ui.add(egui::DragValue::new(&mut self.calibration.master_first_layer_z_offset).speed(0.005).range(-0.2..=0.2).prefix("Z: ").suffix(" mm"));
                                    });
                                });
                            }
                            if cfg.include_flow_ratio {
                                let ratios = cfg.flow_ratios(self.calibration.base.flow_ratio);
                                ui.checkbox(&mut self.calibration.master_save_flow_ratio, RichText::new("Flow Ratio").strong());
                                ui.add_enabled_ui(self.calibration.master_save_flow_ratio, |ui| {
                                    ui.horizontal_wrapped(|ui| {
                                        for (idx, r) in ratios.iter().enumerate() {
                                            if ui.selectable_label((self.calibration.master_flow_ratio - r).abs() < 0.001, format!("#{} ({r:.3}x)", idx + 1)).clicked() {
                                                self.calibration.master_flow_ratio = *r;
                                            }
                                        }
                                        ui.add(egui::DragValue::new(&mut self.calibration.master_flow_ratio).speed(0.005).range(0.7..=1.3).fixed_decimals(3).suffix("x"));
                                    });
                                });
                            }
                            if cfg.include_dimensional {
                                ui.checkbox(&mut self.calibration.master_save_dimensional, RichText::new("Dimensional & Holes").strong());
                                ui.add_enabled_ui(self.calibration.master_save_dimensional, |ui| {
                                    ui.horizontal_wrapped(|ui| {
                                        ui.add(egui::DragValue::new(&mut self.calibration.master_dim_x).speed(0.02).range(20.0..=60.0).prefix("X: ").suffix(" mm"));
                                        ui.add(egui::DragValue::new(&mut self.calibration.master_dim_y).speed(0.02).range(10.0..=40.0).prefix("Y: ").suffix(" mm"));
                                        ui.add(egui::DragValue::new(&mut self.calibration.master_dim_hole).speed(0.02).range(5.0..=15.0).prefix("10mm bore: ").suffix(" mm"));
                                        ui.add(egui::DragValue::new(&mut self.calibration.master_dim_lip).speed(0.02).range(0.0..=2.0).prefix("Lip: ").suffix(" mm"));
                                    });
                                    let preview = calibration::compute_dimensional_calibration(
                                        40.0,
                                        self.calibration.master_dim_x,
                                        20.0,
                                        self.calibration.master_dim_y,
                                        10.0,
                                        self.calibration.master_dim_hole,
                                        self.calibration.master_dim_lip,
                                    );
                                    ui.label(
                                        RichText::new(format!(
                                            "Computed → shrink: {:.2}% · hole: {:.3} mm · elephant foot: {:.3} mm",
                                            preview.shrinkage_xy_pct,
                                            preview.xy_hole_compensation_mm,
                                            preview.elephant_foot_compensation_mm
                                        ))
                                        .small()
                                        .color(Color32::from_rgb(120, 215, 255)),
                                    );
                                });
                            }
                            if is_new && cfg.include_pa {
                                let vals = cfg.pa_values();
                                ui.checkbox(&mut self.calibration.master_save_pa, RichText::new("Pressure / Linear Advance").strong());
                                ui.add_enabled_ui(self.calibration.master_save_pa, |ui| {
                                    ui.horizontal_wrapped(|ui| {
                                        for (idx, v) in vals.iter().enumerate() {
                                            if ui.selectable_label((self.calibration.master_pa - v).abs() < 0.0005, format!("B{} ({v:.3})", idx + 1)).clicked() {
                                                self.calibration.master_pa = *v;
                                            }
                                        }
                                        ui.add(egui::DragValue::new(&mut self.calibration.master_pa).speed(0.001).range(0.0..=2.0).fixed_decimals(4));
                                    });
                                });
                            }
                            if is_new && cfg.include_retract {
                                let zones = cfg.retract_wipe_zones();
                                ui.checkbox(&mut self.calibration.master_save_retract, RichText::new("Retract & Wipe (1-5 spine ribs)").strong());
                                ui.add_enabled_ui(self.calibration.master_save_retract, |ui| {
                                    ui.horizontal_wrapped(|ui| {
                                        for (z, (r, w)) in zones.iter().enumerate() {
                                            ui.radio_value(&mut self.calibration.master_retract_zone, z, format!("Z{}: {r:.2}/{w:.1}mm", z + 1));
                                        }
                                    });
                                });
                            }
                            if is_new && cfg.optional_fin == MasterOptionalFin::MaxFlow {
                                let vals = cfg.max_flow_values();
                                ui.checkbox(&mut self.calibration.master_save_max_flow, RichText::new("Max Volumetric Flow").strong());
                                ui.add_enabled_ui(self.calibration.master_save_max_flow, |ui| {
                                    ui.horizontal_wrapped(|ui| {
                                        for (idx, v) in vals.iter().enumerate() {
                                            if ui.selectable_label((self.calibration.master_max_flow - v).abs() < 0.05, format!("B{} ({v:.1})", idx + 1)).clicked() {
                                                self.calibration.master_max_flow = *v;
                                            }
                                        }
                                        ui.add(egui::DragValue::new(&mut self.calibration.master_max_flow).speed(0.1).range(0.1..=60.0).fixed_decimals(1).suffix(" mm3/s"));
                                    });
                                });
                            }
                            if is_new && cfg.optional_fin == MasterOptionalFin::VfaSweep {
                                ui.checkbox(&mut self.calibration.master_save_vfa, RichText::new("VFA Avoid Band").strong());
                                ui.add_enabled_ui(self.calibration.master_save_vfa, |ui| {
                                    ui.horizontal(|ui| {
                                        ui.add(egui::DragValue::new(&mut self.calibration.master_vfa_lo).speed(1.0).range(10.0..=350.0).prefix("Avoid lo: ").suffix(" mm/s"));
                                        ui.add(egui::DragValue::new(&mut self.calibration.master_vfa_hi).speed(1.0).range(15.0..=400.0).prefix("hi: ").suffix(" mm/s"));
                                    });
                                });
                            }
                            if !is_new {
                                let temps = cfg.temp_zones();
                                ui.checkbox(&mut self.calibration.master_save_temp, RichText::new("Winning Nozzle Temp (1-5 spine ribs)").strong());
                                ui.add_enabled_ui(self.calibration.master_save_temp, |ui| {
                                    ui.horizontal_wrapped(|ui| {
                                        for (z, t) in temps.iter().enumerate() {
                                            ui.radio_value(&mut self.calibration.master_temp_zone, z, format!("Z{}: {t:.0} C", z + 1));
                                        }
                                    });
                                });
                            }
                        } else if self.calibration.kind == CalibrationUiKind::QuickTemp {
                            ui.label("Pick the zone (count the 1-5 ribs on the left spine) with the cleanest bridge and surface finish:");
                            for z in 0..5 {
                                let temp = (self.calibration.start + self.calibration.step * z as f64).clamp(150.0, 300.0);
                                let lbl = format!("Zone {} ({} ribs): {:.0} C", z + 1, z + 1, temp);
                                ui.radio_value(&mut self.calibration.quick_zone, z, lbl);
                            }
                            ui.horizontal(|ui| {
                                if ui.button("All too stringy / droopy (-10 C)").clicked() {
                                    self.calibration.start = (self.calibration.start - 10.0).max(150.0);
                                    self.calibration.end = self.calibration.start + self.calibration.step * 4.0;
                                    self.calibration.status = Some("Shifted temp range down 10 C. Regenerate and reprint Pass 1.".to_string());
                                }
                                if ui.button("All dull / weak (+10 C)").clicked() {
                                    self.calibration.start = (self.calibration.start + 10.0).min(280.0);
                                    self.calibration.end = self.calibration.start + self.calibration.step * 4.0;
                                    self.calibration.status = Some("Shifted temp range up 10 C. Regenerate and reprint Pass 1.".to_string());
                                }
                            });
                        } else if self.calibration.kind == CalibrationUiKind::QuickRetract {
                            ui.label("Pick the zone (count the 1-5 ribs on the left spine) with the least stringing and solid posts:");
                            for z in 0..5 {
                                let ret = (self.calibration.start + self.calibration.step * z as f64).clamp(0.0, 5.0);
                                let wipe = (self.calibration.quick_wipe_start + self.calibration.quick_wipe_step * z as f64).clamp(0.0, 6.0);
                                let lbl = format!("Zone {} ({} ribs): {:.2} mm retract, {:.1} mm wipe", z + 1, z + 1, ret, wipe);
                                ui.radio_value(&mut self.calibration.quick_zone, z, lbl);
                            }
                        } else if self.calibration.kind == CalibrationUiKind::Fingerprint {
                            ui.add(
                                egui::Slider::new(
                                    &mut self.calibration.fp_flow_z,
                                    0.0..=self.calibration.fp_plan.flow_tower_height_mm,
                                )
                                .fixed_decimals(1)
                                .suffix(" mm")
                                .text("Clean Flow Z (before under-extrusion)"),
                            )
                            .on_hover_text("Height in mm from the bed up to the last clean, glossy layer before matte texture or gaps appear. Converts automatically to max_volumetric_flow_mm3_s.");
                            ui.add(
                                egui::Slider::new(
                                    &mut self.calibration.fp_accel_z,
                                    0.0..=self.calibration.fp_plan.accel_tower_height_mm,
                                )
                                .fixed_decimals(1)
                                .suffix(" mm")
                                .text("Clean Accel Z (before ghosting)"),
                            )
                            .on_hover_text("Height in mm from the bed up to the last layer without corner ringing or ghosting. Converts automatically to max_accel_mm_s2.");
                            let max_band = self
                                .calibration
                                .fp_plan
                                .fan_lead_bands_ms
                                .len()
                                .saturating_sub(1);
                            let selected_ms = self
                                .calibration
                                .fp_plan
                                .fan_lead_bands_ms
                                .get(self.calibration.fp_fan_band)
                                .copied()
                                .unwrap_or(0);
                            ui.add(
                                egui::Slider::new(&mut self.calibration.fp_fan_band, 0..=max_band)
                                    .text(format!("Best Fan-Lead Band ({selected_ms} ms)")),
                            )
                            .on_hover_text("Zero-based band index (0 = bottom band, 3 = top band) with the cleanest cooling response. Writes blower spinup_ms to your printer profile.");
                        } else if self.calibration.kind == CalibrationUiKind::Dimensional {
                            ui.add(egui::DragValue::new(&mut self.calibration.dim_meas_x).speed(0.02).range(20.0..=60.0).prefix("Measured X: ").suffix(" mm"));
                            ui.add(egui::DragValue::new(&mut self.calibration.dim_meas_y).speed(0.02).range(10.0..=40.0).prefix("Measured Y: ").suffix(" mm"));
                            ui.add(egui::DragValue::new(&mut self.calibration.dim_meas_hole).speed(0.02).range(5.0..=15.0).prefix("10 mm Bore: ").suffix(" mm"));
                            ui.add(egui::DragValue::new(&mut self.calibration.dim_base_lip).speed(0.02).range(0.0..=2.0).prefix("Base lip flare: ").suffix(" mm"));
                            let preview = calibration::compute_dimensional_calibration(
                                40.0,
                                self.calibration.dim_meas_x,
                                20.0,
                                self.calibration.dim_meas_y,
                                10.0,
                                self.calibration.dim_meas_hole,
                                self.calibration.dim_base_lip,
                            );
                            ui.label(
                                RichText::new(format!(
                                    "Computed → shrinkage: {:.2}% · hole comp: {:.3} mm · elephant foot: {:.3} mm",
                                    preview.shrinkage_xy_pct,
                                    preview.xy_hole_compensation_mm,
                                    preview.elephant_foot_compensation_mm
                                ))
                                .small()
                                .color(Color32::from_rgb(120, 215, 255)),
                            );
                        } else if self.calibration.kind == CalibrationUiKind::FlowRatio {
                            let step = (self.calibration.step.abs() / 100.0).clamp(0.005, 0.1);
                            ui.horizontal_wrapped(|ui| {
                                ui.label("Quick pick:");
                                for (idx, i) in (-2..=2).enumerate() {
                                    let r = (self.calibration.base.flow_ratio
                                        * (1.0 + i as f64 * step))
                                        .clamp(0.7, 1.3);
                                    if ui
                                        .selectable_label(
                                            (self.calibration.result - r).abs() < 0.001,
                                            format!("#{} ({r:.3}x)", idx + 1),
                                        )
                                        .clicked()
                                    {
                                        self.calibration.result = r;
                                    }
                                }
                            });
                            ui.add(
                                egui::Slider::new(&mut self.calibration.result, 0.7..=1.3)
                                    .fixed_decimals(3)
                                    .suffix("x")
                                    .text("Measured best flow ratio"),
                            );
                        } else if self.calibration.kind == CalibrationUiKind::FirstLayer {
                            ui.add(
                                egui::Slider::new(&mut self.calibration.result, 0.7..=1.5)
                                    .fixed_decimals(3)
                                    .suffix("x")
                                    .text("First-layer flow ratio"),
                            );
                            ui.add(
                                egui::DragValue::new(&mut self.calibration.first_layer_z_offset_mm)
                                    .speed(0.005)
                                    .range(-0.2..=0.2)
                                    .prefix("Optional Z offset: ")
                                    .suffix(" mm"),
                            );
                        } else if self.calibration.kind == CalibrationUiKind::VfaSweep {
                            ui.horizontal(|ui| {
                                ui.add(egui::DragValue::new(&mut self.calibration.vfa_band_lo).speed(1.0).range(10.0..=350.0).prefix("Avoid lo: ").suffix(" mm/s"));
                                ui.add(egui::DragValue::new(&mut self.calibration.vfa_band_hi).speed(1.0).range(15.0..=400.0).prefix("hi: ").suffix(" mm/s"));
                            });
                        } else {
                            let (result_range, result_decimals, result_suffix) =
                                match self.calibration.kind {
                                    CalibrationUiKind::Temp => (150.0..=300.0, 0, " C"),
                                    CalibrationUiKind::Pa => (0.0..=0.2, 3, ""),
                                    CalibrationUiKind::FlowRatio => (0.7..=1.3, 3, "x"),
                                    CalibrationUiKind::FirstLayer => (0.7..=1.5, 3, "x"),
                                    CalibrationUiKind::Flow
                                    | CalibrationUiKind::MasterPlate
                                    | CalibrationUiKind::Fingerprint
                                    | CalibrationUiKind::QuickTemp
                                    | CalibrationUiKind::QuickRetract
                                    | CalibrationUiKind::Dimensional
                                    | CalibrationUiKind::VfaSweep => {
                                        (0.1..=60.0, 1, " mm3/s")
                                    }
                                };
                            ui.add(
                                egui::Slider::new(&mut self.calibration.result, result_range)
                                    .fixed_decimals(result_decimals)
                                    .suffix(result_suffix)
                                    .text("Measured best value"),
                            )
                            .on_hover_text("Enter the value from the cleanest band on your printed tower.");
                        }

                        ui.add_space(6.0);
                        if self.calibration.kind != CalibrationUiKind::Fingerprint {
                            let active_spool_name = self
                                .inventory
                                .selected()
                                .filter(|spool| spool.material.eq_ignore_ascii_case(&self.material_id))
                                .map(|spool| spool.name.clone());
                            if let Some(spool_name) = active_spool_name {
                                ui.checkbox(
                                    &mut self.calibration.save_to_spool,
                                    format!(
                                        "Also save calibrated value to active spool ({}) for {}",
                                        short_message(&spool_name, 26),
                                        self.calibration.base.machine_name
                                    ),
                                )
                                .on_hover_text(
                                    "Stores this spool's tuned setting under this printer in filament.toml so each printer keeps its own calibration.",
                                );
                            }
                        }
                        let write_palette = UiPalette::from_visuals(ui.visuals());
                        if ui
                            .add(
                                egui::Button::new(
                                    RichText::new("Write Result to Profile")
                                        .size(14.5)
                                        .strong()
                                        .color(egui::Color32::WHITE),
                                )
                                .fill(write_palette.success_fill)
                                .min_size(egui::vec2(205.0, 34.0)),
                            )
                            .on_hover_text("Backs up your TOML, writes the measured calibration value into the profile, and reloads the catalog immediately.")
                            .clicked()
                        {
                            self.write_calibration_result();
                        }
                    });

                    if let Some(msg) = &self.calibration.status {
                        ui.add_space(8.0);
                        ui.label(RichText::new(msg).size(14.0).strong());
                    }
                });
        });
    }

    fn apply_calibration_to_active_spool(
        &mut self,
        update: impl FnOnce(&mut crate::inventory::SpoolCalibration),
    ) -> Option<String> {
        if !self.calibration.save_to_spool {
            return None;
        }
        let machine_id = self.machine_id.trim().to_string();
        if machine_id.is_empty() {
            return None;
        }
        let id = self.inventory.selected?;
        let name = {
            let mut spool = self.inventory.get(id)?.clone();
            if !spool.material.eq_ignore_ascii_case(&self.material_id) {
                return None;
            }
            let entry = spool.machines.entry(machine_id.clone()).or_default();
            update(entry);
            spool.normalize();
            let name = spool.name.clone();
            self.inventory.update(spool);
            name
        };
        self.persist_inventory();
        Some(format!("{name} [{machine_id}]"))
    }

    fn write_calibration_result(&mut self) {
        if self.print_edits.dirty || self.filament_edits.dirty || self.printer_edits.dirty {
            self.calibration.status = Some(
                "Save or discard unsaved settings on the other tabs before writing the result."
                    .to_string(),
            );
            return;
        }
        let profile = self
            .catalog
            .as_ref()
            .and_then(|catalog| catalog.machine(&self.machine_id))
            .map(|machine| machine.profile.clone());
        let Some(profile) = profile else {
            self.calibration.status = Some("No machine profile is selected".to_string());
            return;
        };
        if self.calibration.kind == CalibrationUiKind::MasterPlate {
            let cfg = &self.calibration.master_cfg;
            let is_new = cfg.mode == MasterCalMode::NewSpool;
            let mut results = MasterCalResults::default();
            if cfg.include_first_layer && self.calibration.master_save_first_layer {
                results.first_layer_flow_ratio = Some(self.calibration.master_first_layer_flow);
                if self.calibration.master_first_layer_z_offset.abs() > 1e-4 {
                    results.first_layer_z_offset_mm =
                        Some(self.calibration.master_first_layer_z_offset);
                }
            }
            if cfg.include_flow_ratio && self.calibration.master_save_flow_ratio {
                results.flow_ratio = Some(self.calibration.master_flow_ratio);
            }
            if cfg.include_dimensional && self.calibration.master_save_dimensional {
                results.dimensional = Some(calibration::compute_dimensional_calibration(
                    40.0,
                    self.calibration.master_dim_x,
                    20.0,
                    self.calibration.master_dim_y,
                    10.0,
                    self.calibration.master_dim_hole,
                    self.calibration.master_dim_lip,
                ));
            }
            if is_new && cfg.include_pa && self.calibration.master_save_pa {
                results.pressure_advance = Some(self.calibration.master_pa);
            }
            if is_new && cfg.include_retract && self.calibration.master_save_retract {
                let zones = cfg.retract_wipe_zones();
                let (r, w) = zones[self.calibration.master_retract_zone.min(4)];
                results.retract_override_mm = Some(r);
                results.wipe_mm = Some(w);
            }
            if is_new
                && cfg.optional_fin == MasterOptionalFin::MaxFlow
                && self.calibration.master_save_max_flow
            {
                results.max_volumetric_flow_mm3_s = Some(self.calibration.master_max_flow);
            }
            if is_new
                && cfg.optional_fin == MasterOptionalFin::VfaSweep
                && self.calibration.master_save_vfa
            {
                results.vfa_band = Some((
                    self.calibration.master_vfa_lo,
                    self.calibration.master_vfa_hi,
                ));
            }
            if !is_new && self.calibration.master_save_temp {
                let temps = cfg.temp_zones();
                results.nozzle_temp_c = Some(temps[self.calibration.master_temp_zone.min(4)]);
            }
            match slicebear_core::master_cal::write_master_results(
                &self.config_dir,
                &profile,
                &self.material_id,
                &results,
            ) {
                Ok(report) => {
                    self.reload_catalog();
                    self.sync_edits_from_catalog();
                    self.mark_settings_stale();
                    self.load_calibration_profile();
                    let spool_note = self
                        .apply_calibration_to_active_spool(|spool| {
                            if let Some(v) = results.nozzle_temp_c {
                                spool.nozzle_temp_c = Some(v);
                            }
                            if let Some(v) = results.flow_ratio {
                                spool.flow_ratio = Some(v);
                            }
                            if let Some(v) = results.pressure_advance {
                                spool.pressure_advance = Some(v);
                            }
                            if let Some(v) = results.retract_override_mm {
                                spool.retract_mm = Some(v);
                            }
                            if let Some(v) = results.wipe_mm {
                                spool.wipe_mm = Some(v);
                            }
                            if let Some(v) = results.max_volumetric_flow_mm3_s {
                                spool.max_volumetric_flow_mm3_s = Some(v);
                            }
                        })
                        .map(|name| format!(" + spool '{name}'"))
                        .unwrap_or_default();
                    let keys: Vec<String> = report.writes.iter().map(|w| w.key.clone()).collect();
                    let vfa_note = report
                        .vfa_band_saved
                        .map(|(lo, hi)| format!(" + VFA [{lo:.0}, {hi:.0}]"))
                        .unwrap_or_default();
                    let msg = format!(
                        "Saved Master Plate ({}): {}{vfa_note}{spool_note}",
                        report.writes.len(),
                        keys.join(", ")
                    );
                    self.calibration.status = Some(msg.clone());
                    self.set_notice(Notice::Info(msg));
                }
                Err(error) => {
                    let msg = format!("Write failed: {error}");
                    self.calibration.status = Some(msg.clone());
                    self.set_notice(Notice::Error(msg));
                }
            }
            return;
        }
        if self.calibration.kind == CalibrationUiKind::QuickTemp {
            let temp = (self.calibration.start
                + self.calibration.step * self.calibration.quick_zone as f64)
                .clamp(150.0, 300.0);
            match calibration::write_result(
                &self.config_dir,
                &profile,
                &self.material_id,
                calibration::CalibrationResultKind::NozzleTemp,
                temp,
            ) {
                Ok(write) => {
                    self.calibration.nozzle_temp_c = temp;
                    self.reload_catalog();
                    self.sync_edits_from_catalog();
                    self.mark_settings_stale();
                    self.load_calibration_profile();
                    let spool_note = self
                        .apply_calibration_to_active_spool(|spool| {
                            spool.nozzle_temp_c = Some(write.value);
                        })
                        .map(|name| format!(" + spool '{name}'"))
                        .unwrap_or_default();
                    let msg = format!(
                        "Saved Zone {} ({:.0} C) to {} [{}]{spool_note}. Switch to Quick Tune 2 to tune retraction.",
                        self.calibration.quick_zone + 1,
                        write.value,
                        write.path.display(),
                        write.section
                    );
                    self.calibration.status = Some(msg.clone());
                    self.set_notice(Notice::Info(msg));
                }
                Err(error) => {
                    let msg = format!("Write failed: {error}");
                    self.calibration.status = Some(msg.clone());
                    self.set_notice(Notice::Error(msg));
                }
            }
            return;
        }
        if self.calibration.kind == CalibrationUiKind::QuickRetract {
            let ret = (self.calibration.start
                + self.calibration.step * self.calibration.quick_zone as f64)
                .clamp(0.0, 5.0);
            let wipe = (self.calibration.quick_wipe_start
                + self.calibration.quick_wipe_step * self.calibration.quick_zone as f64)
                .clamp(0.0, 20.0);
            let r1 = calibration::write_result(
                &self.config_dir,
                &profile,
                &self.material_id,
                calibration::CalibrationResultKind::RetractOverride,
                ret,
            );
            let r2 = calibration::write_result(
                &self.config_dir,
                &profile,
                &self.material_id,
                calibration::CalibrationResultKind::WipeMm,
                wipe,
            );
            match (r1, r2) {
                (Ok(w1), Ok(w2)) => {
                    self.reload_catalog();
                    self.sync_edits_from_catalog();
                    self.mark_settings_stale();
                    self.load_calibration_profile();
                    let spool_note = self
                        .apply_calibration_to_active_spool(|spool| {
                            spool.retract_mm = Some(w1.value);
                            spool.wipe_mm = Some(w2.value);
                        })
                        .map(|name| format!(" + spool '{name}'"))
                        .unwrap_or_default();
                    let msg = format!(
                        "Saved Zone {} (retract {:.2} mm, wipe {:.1} mm) to {} [{}]{spool_note}",
                        self.calibration.quick_zone + 1,
                        w1.value,
                        w2.value,
                        w1.path.display(),
                        w1.section
                    );
                    self.calibration.status = Some(msg.clone());
                    self.set_notice(Notice::Info(msg));
                }
                (Err(e), _) | (_, Err(e)) => {
                    let msg = format!("Write failed: {e}");
                    self.calibration.status = Some(msg.clone());
                    self.set_notice(Notice::Error(msg));
                }
            }
            return;
        }
        if self.calibration.kind == CalibrationUiKind::Dimensional {
            let cal = calibration::compute_dimensional_calibration(
                40.0,
                self.calibration.dim_meas_x,
                20.0,
                self.calibration.dim_meas_y,
                10.0,
                self.calibration.dim_meas_hole,
                self.calibration.dim_base_lip,
            );
            match calibration::write_dimensional_results(
                &self.config_dir,
                &profile,
                &self.material_id,
                cal,
            ) {
                Ok(_) => {
                    self.reload_catalog();
                    self.sync_edits_from_catalog();
                    self.mark_settings_stale();
                    let msg = format!(
                        "Saved shrinkage {:.2}%, hole comp {:.3} mm, elephant foot {:.3} mm",
                        cal.shrinkage_xy_pct,
                        cal.xy_hole_compensation_mm,
                        cal.elephant_foot_compensation_mm
                    );
                    self.calibration.status = Some(msg.clone());
                    self.set_notice(Notice::Info(msg));
                }
                Err(error) => {
                    self.calibration.status = Some(format!("Write failed: {error}"));
                }
            }
            return;
        }
        if self.calibration.kind == CalibrationUiKind::VfaSweep {
            match calibration::append_vfa_band(
                &self.config_dir,
                &profile,
                self.calibration.vfa_band_lo,
                self.calibration.vfa_band_hi,
            ) {
                Ok(_) => {
                    self.reload_catalog();
                    self.sync_edits_from_catalog();
                    self.mark_settings_stale();
                    let msg = format!(
                        "Added VFA dodge band [{:.1}, {:.1}] mm/s to {}.toml",
                        self.calibration.vfa_band_lo,
                        self.calibration.vfa_band_hi,
                        profile.machine.id
                    );
                    self.calibration.status = Some(msg.clone());
                    self.set_notice(Notice::Info(msg));
                }
                Err(error) => {
                    self.calibration.status = Some(format!("Write failed: {error}"));
                }
            }
            return;
        }
        if self.calibration.kind == CalibrationUiKind::Fingerprint {
            let meas = slicebear_core::solver::fingerprint::FingerprintMeasurement {
                clean_flow_z_mm: self.calibration.fp_flow_z,
                clean_accel_z_mm: self.calibration.fp_accel_z,
                best_fan_band_idx: self.calibration.fp_fan_band,
            };
            match calibration::write_fingerprint_result(
                &self.config_dir,
                &profile,
                &self.calibration.fp_plan,
                meas,
            ) {
                Ok(writes) => {
                    self.reload_catalog();
                    self.sync_edits_from_catalog();
                    self.mark_settings_stale();
                    self.load_calibration_profile();
                    self.calibration.status = Some(format!(
                        "Wrote {} fingerprint limits to {}.toml",
                        writes.len(),
                        profile.machine.id
                    ));
                }
                Err(error) => {
                    self.calibration.status = Some(format!("Write failed: {error}"));
                }
            }
            return;
        }
        let kind = self.calibration.current_kind();
        let value = self.calibration.result;
        match calibration::write_result(
            &self.config_dir,
            &profile,
            &self.material_id,
            kind.result_kind(),
            value,
        ) {
            Ok(write) => {
                let mut z_note = String::new();
                if self.calibration.kind == CalibrationUiKind::FirstLayer
                    && self.calibration.first_layer_z_offset_mm.abs() > 1e-4
                {
                    if let Ok(zw) = calibration::write_result(
                        &self.config_dir,
                        &profile,
                        &self.material_id,
                        calibration::CalibrationResultKind::FirstLayerZOffset,
                        self.calibration.first_layer_z_offset_mm,
                    ) {
                        z_note = format!(" + z_offset={:.3} mm", zw.value);
                    }
                }
                self.reload_catalog();
                self.sync_edits_from_catalog();
                self.mark_settings_stale();
                self.load_calibration_profile();
                let result_kind = kind.result_kind();
                let spool_note = self
                    .apply_calibration_to_active_spool(|spool| match result_kind {
                        calibration::CalibrationResultKind::NozzleTemp => {
                            spool.nozzle_temp_c = Some(write.value);
                        }
                        calibration::CalibrationResultKind::MaxFlow => {
                            spool.max_volumetric_flow_mm3_s = Some(write.value);
                        }
                        calibration::CalibrationResultKind::PressureAdvance => {
                            spool.pressure_advance = Some(write.value);
                        }
                        calibration::CalibrationResultKind::RetractOverride => {
                            spool.retract_mm = Some(write.value);
                        }
                        calibration::CalibrationResultKind::WipeMm => {
                            spool.wipe_mm = Some(write.value);
                        }
                        calibration::CalibrationResultKind::FlowRatio => {
                            spool.flow_ratio = Some(write.value);
                        }
                        calibration::CalibrationResultKind::FirstLayerFlowRatio
                        | calibration::CalibrationResultKind::FirstLayerZOffset
                        | calibration::CalibrationResultKind::Dimensional
                        | calibration::CalibrationResultKind::VfaBand
                        | calibration::CalibrationResultKind::HardwareFingerprint
                        | calibration::CalibrationResultKind::MasterPlate => {}
                    })
                    .map(|name| format!(" + spool '{name}'"))
                    .unwrap_or_default();
                self.calibration.status = Some(format!(
                    "Wrote {} = {:.4} to {} [{}]{z_note}{spool_note}",
                    write.key,
                    write.value,
                    write.path.display(),
                    write.section
                ));
            }
            Err(error) => {
                self.calibration.status = Some(format!("Write failed: {error}"));
            }
        }
    }

    pub(super) fn draw_tuning_scorecard(&mut self, ui: &mut egui::Ui, palette: UiPalette) {
        let Some(catalog) = &self.catalog else {
            return;
        };
        let Some(machine) = catalog.machine(&self.machine_id) else {
            return;
        };
        let Some(raw_mat) = catalog.material(&self.material_id) else {
            return;
        };
        let items =
            slicebear_core::tuning::tuning_scorecard(&machine.profile, raw_mat, &self.material_id);
        let tuned_count = items
            .iter()
            .filter(|i| i.status == slicebear_core::tuning::TuningCheckStatus::Calibrated)
            .count();
        let total = items.len();
        let mut launch_kind: Option<CalibrationUiKind> = None;
        let mut open_printers = false;
        egui::CollapsingHeader::new(format!(
            "Tuning Scorecard ({tuned_count}/{total} tuned for {} × {})",
            machine.profile.machine.name, raw_mat.name
        ))
        .default_open(false)
        .show(ui, |ui| {
            if ui
                .button("Launch 1-Print Master Plate")
                .on_hover_text("Tune multiple remaining defaults on one compact calibration plate.")
                .clicked()
            {
                launch_kind = Some(CalibrationUiKind::MasterPlate);
            }
            ui.add_space(4.0);
            egui::Grid::new("tuning-scorecard-grid")
                .striped(true)
                .num_columns(4)
                .spacing([12.0, 4.0])
                .show(ui, |ui| {
                    for item in items {
                        let (badge, color) = match item.status {
                            slicebear_core::tuning::TuningCheckStatus::Calibrated => {
                                ("✓ Tuned", Color32::from_rgb(110, 215, 130))
                            }
                            slicebear_core::tuning::TuningCheckStatus::Default => {
                                ("○ Default", Color32::from_rgb(235, 185, 80))
                            }
                        };
                        ui.label(RichText::new(badge).small().strong().color(color));
                        ui.label(RichText::new(item.label).small().strong());
                        ui.label(RichText::new(item.detail).small().color(palette.muted_text));
                        if ui.small_button("Tune").clicked() {
                            match item.action {
                                slicebear_core::tuning::TuningAction::FirmwareSync => {
                                    open_printers = true;
                                }
                                slicebear_core::tuning::TuningAction::Temp => {
                                    launch_kind = Some(CalibrationUiKind::Temp);
                                }
                                slicebear_core::tuning::TuningAction::MaxFlow => {
                                    launch_kind = Some(CalibrationUiKind::Flow);
                                }
                                slicebear_core::tuning::TuningAction::FlowRatio => {
                                    launch_kind = Some(CalibrationUiKind::FlowRatio);
                                }
                                slicebear_core::tuning::TuningAction::PressureAdvance => {
                                    launch_kind = Some(CalibrationUiKind::Pa);
                                }
                                slicebear_core::tuning::TuningAction::Retract => {
                                    launch_kind = Some(CalibrationUiKind::QuickRetract);
                                }
                                slicebear_core::tuning::TuningAction::Dimensional => {
                                    launch_kind = Some(CalibrationUiKind::Dimensional);
                                }
                                slicebear_core::tuning::TuningAction::FirstLayer => {
                                    launch_kind = Some(CalibrationUiKind::FirstLayer);
                                }
                            }
                        }
                        ui.end_row();
                    }
                });
        });
        if open_printers {
            self.active_tab = WorkspaceTab::Printers;
            self.setup_open = false;
        } else if let Some(kind) = launch_kind {
            self.calibration.kind = kind;
            self.calibration.apply_kind_defaults();
            self.calibration
                .suggest_output_path(&self.machine_id, &self.material_id);
            self.active_tab = WorkspaceTab::Calibrate;
            self.setup_open = false;
        }
    }

    pub(super) fn load_calibration_profile(&mut self) {
        let loaded = self.catalog.as_ref().and_then(|catalog| {
            let machine = catalog.machine(&self.machine_id)?;
            let material = catalog.material(&self.material_id)?;
            Some((
                machine.profile.clone(),
                material.resolved(&machine.profile.machine.id),
            ))
        });
        let Some((machine_profile, material)) = loaded else {
            self.calibration.status =
                Some("Cannot load the selected machine and material".to_string());
            return;
        };
        let profile = match config::resolve_for_print(
            &machine_profile,
            self.preset.label(),
            &self.material_id,
        ) {
            Ok(profile) => profile,
            Err(error) => {
                self.calibration.status = Some(format!("Profile error: {error}"));
                return;
            }
        };
        self.calibration
            .load_from_profiles(&profile, &material, self.preset.label());
        self.calibration
            .suggest_output_path(&self.machine_id, &self.material_id);
        self.calibration.loaded_key = (
            self.machine_id.clone(),
            self.material_id.clone(),
            self.preset.label().to_string(),
        );
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn calibration_follows_the_selected_profile() {
        let configs = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../configs");
        let profile = slicebear_core::config::load_machine(&configs.join("bearpole.toml")).unwrap();
        let resolved =
            slicebear_core::config::resolve_for_print(&profile, "functional", "pla").unwrap();
        let library =
            slicebear_core::config::load_materials(&configs.join("materials.toml")).unwrap();
        let material = library.materials.get("pla").unwrap().resolved("bearpole");
        let mut state = super::CalibrationState {
            kind: super::CalibrationUiKind::Temp,
            ..Default::default()
        };
        state.load_from_profiles(&resolved, &material, "functional");
        assert_eq!(state.nozzle_temp_c, 210.0);
        assert_eq!(state.bed_temp_c, 65.0);
        assert_eq!(state.base.center_x, 0.0);
        assert_eq!(state.base.fan_min_pct, 4.0);
        assert_eq!(state.start, 220.0);
        assert_eq!(state.end, 190.0);
        assert_eq!(state.result, 210.0);

        state.kind = super::CalibrationUiKind::Flow;
        state.apply_kind_defaults();
        assert_eq!(state.start, 8.0);
        assert_eq!(state.end, 16.5);
        assert_eq!(state.result, 14.1);
        let params = state.current_params();
        assert_eq!(params.center_x, 0.0);
        assert_eq!(params.fan_max_pct, 8.0);
    }

    #[test]
    fn low_flow_material_fits_the_flow_slider() {
        let configs = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../configs");
        let profile = slicebear_core::config::load_machine(&configs.join("bearpole.toml")).unwrap();
        let resolved =
            slicebear_core::config::resolve_for_print(&profile, "functional", "tpu").unwrap();
        let library =
            slicebear_core::config::load_materials(&configs.join("materials.toml")).unwrap();
        let material = library.materials.get("tpu").unwrap().resolved("bearpole");
        let mut state = super::CalibrationState::default();
        state.load_from_profiles(&resolved, &material, "functional");
        state.kind = super::CalibrationUiKind::Flow;
        state.apply_kind_defaults();
        assert_eq!(state.start, 2.0);
        assert_eq!(state.end, 4.5);
        assert!(state.start >= 0.1, "the flow slider starts at 0.1");
        assert_eq!(state.result, material.max_volumetric_flow_mm3_s);
    }

    #[test]
    fn master_plate_presets_seed_bearpole_defaults() {
        let configs = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../configs");
        let profile = slicebear_core::config::load_machine(&configs.join("bearpole.toml")).unwrap();
        let resolved =
            slicebear_core::config::resolve_for_print(&profile, "functional", "pla").unwrap();
        let library =
            slicebear_core::config::load_materials(&configs.join("materials.toml")).unwrap();
        let material = library.materials.get("pla").unwrap().resolved("bearpole");
        let mut state = super::CalibrationState {
            kind: super::CalibrationUiKind::MasterPlate,
            ..Default::default()
        };
        state.load_from_profiles(&resolved, &material, "functional");
        assert_eq!(state.master_cfg.mode, super::MasterCalMode::NewSpool);
        assert!(
            state.master_save_first_layer && state.master_save_flow_ratio && state.master_save_pa
        );
        assert!(!state.master_save_temp);

        state.apply_master_preset(super::MasterCalConfig::cold_start(&state.base));
        assert_eq!(state.master_cfg.mode, super::MasterCalMode::ColdStart);
        assert!(state.master_save_temp);
        assert!(!state.master_save_pa && !state.master_save_retract && !state.master_save_max_flow);
    }
}
