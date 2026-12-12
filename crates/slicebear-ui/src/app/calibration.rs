//! Calibration tower state and window for the desktop app.
//!
//! The generator itself lives in `slicebear_core::calibration`; this module keeps the
//! widget state and result-writing flow out of the application shell.

use super::*;
use slicebear_core::calibration::{self, CalibrationKind, CalibrationParams};
use slicebear_core::config::Firmware;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum CalibrationUiKind {
    Temp,
    Pa,
    Flow,
    Fingerprint,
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
    result: f64,
    fp_plan: slicebear_core::solver::fingerprint::FingerprintPlan,
    fp_flow_z: f64,
    fp_accel_z: f64,
    fp_fan_band: usize,
    output_path: String,
    status: Option<String>,
    base: CalibrationParams,
}

impl Default for CalibrationState {
    fn default() -> Self {
        let home = std::env::var("HOME").unwrap_or_else(|_| ".".to_string());
        Self {
            kind: CalibrationUiKind::Temp,
            start: 220.0,
            end: 190.0,
            step: 5.0,
            step_height_mm: 5.0,
            nozzle_temp_c: 210.0,
            bed_temp_c: 60.0,
            layer_height_mm: 0.2,
            line_width_mm: 0.45,
            result: 210.0,
            fp_plan: slicebear_core::solver::fingerprint::build_fingerprint_plan(
                None,
                &slicebear_core::physics::hotend_model::PolymerThermalProps::pla(210.0),
            ),
            fp_flow_z: 10.0,
            fp_accel_z: 10.0,
            fp_fan_band: 1,
            output_path: format!("{home}/slicebear-calibration.gcode"),
            status: None,
            base: CalibrationParams::default(),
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
        self.base = CalibrationParams::from_profiles(profile, material, preset_id);
        self.nozzle_temp_c = self.base.nozzle_temp_c;
        self.bed_temp_c = self.base.bed_temp_c;
        self.layer_height_mm = self.base.layer_height_mm;
        self.line_width_mm = self.base.line_width_mm;
        self.apply_kind_defaults();
        self.status = None;
    }

    fn apply_kind_defaults(&mut self) {
        let (start, end, step) = match self.kind {
            CalibrationUiKind::Temp => self.base.suggested_temp_range(),
            CalibrationUiKind::Pa => self.base.suggested_pa_range(),
            CalibrationUiKind::Flow => self.base.suggested_flow_range(),
            CalibrationUiKind::Fingerprint => (
                self.fp_plan.flow_start_mm3_s,
                self.fp_plan.flow_end_mm3_s,
                5.0,
            ),
        };
        self.start = start;
        self.end = end;
        self.step = step;
        self.result = match self.kind {
            CalibrationUiKind::Temp => self.nozzle_temp_c,
            CalibrationUiKind::Pa => self.base.pressure_advance.unwrap_or(0.04),
            CalibrationUiKind::Flow => self.base.flow_limit_mm3_s,
            CalibrationUiKind::Fingerprint => self.fp_flow_z,
        };
    }

    fn current_params(&self) -> CalibrationParams {
        let mut params = self.base.clone();
        params.nozzle_temp_c = self.nozzle_temp_c;
        params.bed_temp_c = self.bed_temp_c;
        params.layer_height_mm = self.layer_height_mm;
        params.line_width_mm = self.line_width_mm;
        params
    }

    fn current_kind(&self) -> CalibrationKind {
        match self.kind {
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
        }
    }
}

impl SliceBearApp {
    pub(super) fn draw_calibration_window(&mut self, ctx: &egui::Context) {
        if !self.calibration_open {
            return;
        }
        let mut open = self.calibration_open;
        egui::Window::new("Calibration Tower Generator")
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .default_width(420.0)
            .show(ctx, |ui| {
                ui.label(
                    RichText::new(format!(
                        "{} / {} / {}",
                        self.calibration.base.machine_name,
                        self.calibration.base.material_name,
                        self.calibration.base.preset_id
                    ))
                    .strong(),
                );
                ui.label(
                    RichText::new(format!(
                        "{} firmware | bed centre X{:.1} Y{:.1}",
                        match self.calibration.base.firmware {
                            Firmware::Klipper => "Klipper",
                            Firmware::Marlin => "Marlin",
                        },
                        self.calibration.base.center_x,
                        self.calibration.base.center_y
                    ))
                    .small(),
                );
                ui.horizontal(|ui| {
                    if ui
                        .selectable_label(self.calibration.kind == CalibrationUiKind::Temp, "Temp")
                        .clicked()
                    {
                        self.calibration.kind = CalibrationUiKind::Temp;
                        self.calibration.apply_kind_defaults();
                    }
                    if ui
                        .selectable_label(
                            self.calibration.kind == CalibrationUiKind::Pa,
                            "Pressure Advance",
                        )
                        .clicked()
                    {
                        self.calibration.kind = CalibrationUiKind::Pa;
                        self.calibration.apply_kind_defaults();
                    }
                    if ui
                        .selectable_label(
                            self.calibration.kind == CalibrationUiKind::Flow,
                            "Max Flow",
                        )
                        .clicked()
                    {
                        self.calibration.kind = CalibrationUiKind::Flow;
                        self.calibration.apply_kind_defaults();
                    }
                    if ui
                        .selectable_label(
                            self.calibration.kind == CalibrationUiKind::Fingerprint,
                            "Fingerprint",
                        )
                        .clicked()
                    {
                        if let Some(profile) = self
                            .catalog
                            .as_ref()
                            .and_then(|c| c.machine(&self.machine_id))
                            .map(|m| &m.profile)
                        {
                            // The flow tower follows the selected filament's polymer.
                            let polymer = self
                                .catalog
                                .as_ref()
                                .and_then(|c| c.material(&self.material_id))
                                .map(|m| m.polymer_thermal_props());
                            let fallback = || {
                                slicebear_core::physics::hotend_model::PolymerThermalProps::pla(
                                    210.0,
                                )
                            };
                            self.calibration.fp_plan =
                                slicebear_core::solver::fingerprint::build_fingerprint_plan(
                                    profile.traits.as_ref(),
                                    &polymer.unwrap_or_else(fallback),
                                );
                        }
                        self.calibration.kind = CalibrationUiKind::Fingerprint;
                        self.calibration.apply_kind_defaults();
                    }
                });
                ui.separator();
                let fan_full = self.calibration.base.full_fan_layer();
                ui.label(
                    RichText::new(format!(
                        "Fan {:.0}-{:.0}% (off {} layers, full at {}); speeds base {:.0}, external {:.0} mm/s; flow limit {:.1} mm3/s",
                        self.calibration.base.fan_min_pct,
                        self.calibration.base.fan_max_pct,
                        self.calibration.base.disable_fan_first_layers,
                        fan_full,
                        self.calibration.base.base_speed_mm_s,
                        self.calibration.base.external_perimeter_speed_mm_s,
                        self.calibration.base.flow_limit_mm3_s
                    ))
                    .small(),
                );
                let pa = self
                    .calibration
                    .base
                    .pressure_advance
                    .map(|value| format!("{value:.3}"))
                    .unwrap_or_else(|| "not set".to_string());
                ui.label(
                    RichText::new(format!(
                        "Pressure advance {pa}; start/end macros from the profile"
                    ))
                    .small(),
                );
                ui.label(
                    RichText::new(format!(
                        "Profile first layer: {:.0} C nozzle, {:.0} C bed",
                        self.calibration.base.first_layer_nozzle_temp_c,
                        self.calibration.base.bed_temp_c
                    ))
                    .small(),
                );

                let (unit, range, step_range, decimals) = match self.calibration.kind {
                    CalibrationUiKind::Temp => (" C", 160.0..=300.0, 1.0..=20.0, 0),
                    CalibrationUiKind::Pa => ("", 0.0..=0.25, 0.002..=0.05, 3),
                    CalibrationUiKind::Flow | CalibrationUiKind::Fingerprint => {
                        (" mm3/s", 0.1..=60.0, 0.5..=10.0, 1)
                    }
                };
                ui.add(
                    egui::Slider::new(&mut self.calibration.start, range.clone())
                        .fixed_decimals(decimals)
                        .suffix(unit)
                        .text("Start"),
                );
                ui.add(
                    egui::Slider::new(&mut self.calibration.end, range)
                        .fixed_decimals(decimals)
                        .suffix(unit)
                        .text("End"),
                );
                ui.add(
                    egui::Slider::new(&mut self.calibration.step, step_range)
                        .fixed_decimals(decimals)
                        .suffix(unit)
                        .text("Step"),
                );
                ui.add(
                    egui::Slider::new(&mut self.calibration.step_height_mm, 2.0..=15.0)
                        .fixed_decimals(1)
                        .suffix(" mm")
                        .text("Band height"),
                );
                if self.calibration.kind != CalibrationUiKind::Temp {
                    ui.add(
                        egui::Slider::new(&mut self.calibration.nozzle_temp_c, 160.0..=300.0)
                            .fixed_decimals(0)
                            .suffix(" C")
                            .text("Nozzle temp"),
                    );
                }
                ui.add(
                    egui::Slider::new(&mut self.calibration.bed_temp_c, 0.0..=120.0)
                        .fixed_decimals(0)
                        .suffix(" C")
                        .text("Bed temp"),
                );
                ui.add(
                    egui::Slider::new(&mut self.calibration.layer_height_mm, 0.08..=0.40)
                        .fixed_decimals(2)
                        .suffix(" mm")
                        .text("Layer height"),
                );
                ui.add(
                    egui::Slider::new(&mut self.calibration.line_width_mm, 0.25..=0.90)
                        .fixed_decimals(2)
                        .suffix(" mm")
                        .text("Line width"),
                );
                if self.calibration.kind == CalibrationUiKind::Flow {
                    ui.label(
                        RichText::new(format!(
                            "Flow bands use a {:.2} mm test width; the first layer stays at {:.0} mm/s.",
                            self.calibration.base.flow_test_line_width_mm(self.calibration.end),
                            self.calibration.base.first_layer_speed_mm_s
                        ))
                        .small(),
                    );
                }
                ui.horizontal(|ui| {
                    ui.label("Output:");
                    ui.text_edit_singleline(&mut self.calibration.output_path);
                });
                ui.add_space(6.0);
                if ui.button("Generate G-code").clicked() {
                    let kind = self.calibration.current_kind();
                    let params = self.calibration.current_params();
                    let out = calibration::generate(&kind, &params);
                    match std::fs::write(&self.calibration.output_path, &out.gcode) {
                        Ok(()) => {
                            self.calibration.status = Some(format!(
                                "Saved {} bands ({} layers, {:.1} mm)",
                                out.steps, out.layers, out.total_height_mm
                            ));
                        }
                        Err(err) => {
                            self.calibration.status = Some(format!("Write failed: {err}"));
                        }
                    }
                }
                ui.add_space(6.0);
                ui.separator();
                ui.label(RichText::new("Result").strong());
                ui.label(
                    RichText::new(
                        "Print the tower, read the best band, then write that value to the selected profile.",
                    )
                    .small(),
                );
                let (result_range, result_decimals, result_suffix) = match self.calibration.kind {
                    CalibrationUiKind::Temp => (150.0..=300.0, 0, " C"),
                    CalibrationUiKind::Pa => (0.0..=0.2, 3, ""),
                    CalibrationUiKind::Flow | CalibrationUiKind::Fingerprint => {
                        (0.1..=60.0, 1, " mm3/s")
                    }
                };
                if self.calibration.kind == CalibrationUiKind::Fingerprint {
                    ui.label(
                        RichText::new(format!(
                            "Plan: flow {:.1}..{:.1} mm3/s | accel {:.0}..{:.0} mm/s2 | fan lead {:?} ms",
                            self.calibration.fp_plan.flow_start_mm3_s,
                            self.calibration.fp_plan.flow_end_mm3_s,
                            self.calibration.fp_plan.accel_start_mm_s2,
                            self.calibration.fp_plan.accel_end_mm_s2,
                            self.calibration.fp_plan.fan_lead_bands_ms,
                        ))
                        .small(),
                    );
                    ui.add(
                        egui::Slider::new(
                            &mut self.calibration.fp_flow_z,
                            0.0..=self.calibration.fp_plan.flow_tower_height_mm,
                        )
                        .fixed_decimals(1)
                        .suffix(" mm")
                        .text("Clean Flow Z"),
                    );
                    ui.add(
                        egui::Slider::new(
                            &mut self.calibration.fp_accel_z,
                            0.0..=self.calibration.fp_plan.accel_tower_height_mm,
                        )
                        .fixed_decimals(1)
                        .suffix(" mm")
                        .text("Clean Accel Z"),
                    );
                    let max_band = self
                        .calibration
                        .fp_plan
                        .fan_lead_bands_ms
                        .len()
                        .saturating_sub(1);
                    ui.add(
                        egui::Slider::new(&mut self.calibration.fp_fan_band, 0..=max_band)
                            .text("Best Fan Band"),
                    );
                } else {
                    ui.add(
                        egui::Slider::new(&mut self.calibration.result, result_range)
                            .fixed_decimals(result_decimals)
                            .suffix(result_suffix)
                            .text("Measured"),
                    );
                }
                if ui.button("Write result to profile").clicked() {
                    if self.print_edits.dirty
                        || self.filament_edits.dirty
                        || self.printer_edits.dirty
                    {
                        self.calibration.status = Some(
                            "Save or discard the unsaved settings before you write the result."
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
                        self.calibration.status =
                            Some("No machine profile is selected".to_string());
                        return;
                    };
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
                            self.reload_catalog();
                            self.sync_edits_from_catalog();
                            self.mark_settings_stale();
                            self.calibration.status = Some(format!(
                                "Wrote {} = {:.4} to {} [{}]",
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
                if let Some(msg) = &self.calibration.status {
                    ui.label(msg);
                }
            });
        self.calibration_open = open;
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
        let mut state = super::CalibrationState::default();
        state.load_from_profiles(&resolved, &material, "functional");
        assert_eq!(state.nozzle_temp_c, 210.0);
        assert_eq!(state.bed_temp_c, 65.0);
        assert_eq!(state.base.center_x, 0.0);
        assert_eq!(state.base.fan_min_pct, 25.0);
        assert_eq!(state.start, 220.0);
        assert_eq!(state.end, 190.0);
        assert_eq!(state.result, 210.0);

        state.kind = super::CalibrationUiKind::Flow;
        state.apply_kind_defaults();
        assert_eq!(state.start, 9.0);
        assert_eq!(state.end, 17.5);
        assert_eq!(state.result, 15.0);
        let params = state.current_params();
        assert_eq!(params.center_x, 0.0);
        assert_eq!(params.fan_max_pct, 75.0);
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
}
