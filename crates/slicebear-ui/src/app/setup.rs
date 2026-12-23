//! Optional guided setup and tune wizard.
//!
//! The guide walks through the machine profile, the filament profile, the four test
//! prints, and the measured results. It reuses the existing editors, the calibration
//! generators, and the result writers; it does not add a second copy of their rules.

use eframe::egui::{self, Color32, RichText};
use slicebear_core::best_practices::{
    material_practice, DriveKind, MaterialKind, PrinterArchetype,
};

use super::calibration::CalibrationUiKind;
use super::{Notice, SliceBearApp};
use crate::pages::save_filament_edits;
use crate::theme::UiPalette;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(super) enum SetupPage {
    #[default]
    Overview,
    Machine,
    Filament,
    Tests,
    Results,
    Done,
}

impl SetupPage {
    fn step(self) -> Option<usize> {
        match self {
            Self::Overview => Some(1),
            Self::Machine => Some(2),
            Self::Filament => Some(3),
            Self::Tests => Some(4),
            Self::Results => Some(5),
            Self::Done => None,
        }
    }

    fn next(self) -> Self {
        match self {
            Self::Overview => Self::Machine,
            Self::Machine => Self::Filament,
            Self::Filament => Self::Tests,
            Self::Tests => Self::Results,
            Self::Results | Self::Done => Self::Done,
        }
    }

    fn back(self) -> Self {
        match self {
            Self::Overview => Self::Overview,
            Self::Machine => Self::Overview,
            Self::Filament => Self::Machine,
            Self::Tests => Self::Filament,
            Self::Results => Self::Tests,
            Self::Done => Self::Results,
        }
    }
}

#[derive(Debug, Clone)]
pub(super) struct SetupState {
    page: SetupPage,
    result_kind: CalibrationUiKind,
    temp_result: f64,
    pa_result: f64,
    flow_result: f64,
    fp_flow_z: f64,
    fp_accel_z: f64,
    fp_fan_band: usize,
    quick_zone: usize,
    status: Option<String>,
}

impl Default for SetupState {
    fn default() -> Self {
        Self {
            page: SetupPage::Overview,
            result_kind: CalibrationUiKind::Fingerprint,
            temp_result: 210.0,
            pa_result: 0.04,
            flow_result: 14.1,
            fp_flow_z: 10.0,
            fp_accel_z: 10.0,
            fp_fan_band: 1,
            quick_zone: 2,
            status: None,
        }
    }
}

fn setup_primary(ui: &mut egui::Ui, palette: &UiPalette, text: &str) -> egui::Response {
    ui.add(
        egui::Button::new(RichText::new(text).strong().color(Color32::WHITE))
            .fill(palette.primary_fill),
    )
}

impl SliceBearApp {
    pub(super) fn open_setup(&mut self) {
        self.setup = SetupState::default();
        self.setup_open = true;
    }

    fn set_setup_page(&mut self, page: SetupPage) {
        self.setup.page = page;
        self.setup.status = None;
        if matches!(page, SetupPage::Tests | SetupPage::Results) {
            self.load_calibration_profile();
        }
    }

    pub(super) fn draw_setup_window(&mut self, ctx: &egui::Context) {
        if !self.setup_open {
            return;
        }
        let mut open = self.setup_open;
        egui::Window::new("Setup & Tune")
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .fixed_size(egui::vec2(680.0, 620.0))
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ctx, |ui| {
                let palette = UiPalette::from_visuals(ui.visuals());
                let caption = self
                    .setup
                    .page
                    .step()
                    .map(|step| format!("Step {step} of 5"))
                    .unwrap_or_else(|| "Complete".to_string());
                ui.label(RichText::new(caption).small().color(palette.muted_text));
                ui.separator();
                egui::ScrollArea::vertical()
                    .max_height(520.0)
                    .show(ui, |ui| match self.setup.page {
                        SetupPage::Overview => self.setup_overview(ui, palette),
                        SetupPage::Machine => self.setup_machine(ui, palette),
                        SetupPage::Filament => self.setup_filament(ui, palette),
                        SetupPage::Tests => self.setup_tests(ui, ctx, palette),
                        SetupPage::Results => self.setup_results(ui, palette),
                        SetupPage::Done => self.setup_done(ui, palette),
                    });
                ui.separator();
                self.setup_footer(ui, palette);
            });
        if !open {
            self.setup_open = false;
        }
    }

    fn setup_footer(&mut self, ui: &mut egui::Ui, palette: UiPalette) {
        ui.horizontal(|ui| {
            let page = self.setup.page;
            if !matches!(page, SetupPage::Overview | SetupPage::Done) && ui.button("Back").clicked()
            {
                self.set_setup_page(page.back());
            }
            ui.with_layout(
                egui::Layout::right_to_left(egui::Align::Center),
                |ui| match page {
                    SetupPage::Overview => {
                        if setup_primary(ui, &palette, "Start").clicked() {
                            self.set_setup_page(SetupPage::Machine);
                        }
                        if ui.button("Skip for now").clicked() {
                            self.setup_open = false;
                        }
                    }
                    SetupPage::Done => {
                        if setup_primary(ui, &palette, "Close").clicked() {
                            self.setup_open = false;
                        }
                        if ui.button("Run again").clicked() {
                            self.setup = SetupState::default();
                        }
                    }
                    _ => {
                        if setup_primary(ui, &palette, "Continue").clicked() {
                            self.set_setup_page(page.next());
                        }
                    }
                },
            );
        });
    }

    fn setup_overview(&mut self, ui: &mut egui::Ui, palette: UiPalette) {
        ui.label(
            RichText::new(
                "This guide sets up one printer and one filament. It then helps you print \
                 the test towers, read them, and write the measured values into your profiles.",
            )
            .size(14.0),
        );
        ui.add_space(8.0);
        ui.label(RichText::new("The steps").strong());
        ui.label("1. Check the machine profile.");
        ui.label("2. Check the filament profile.");
        ui.label("3. Print the tests: hardware fingerprint, temperature, pressure advance, and max flow.");
        ui.label("4. Enter the results.");
        ui.add_space(6.0);
        self.draw_tuning_scorecard(ui, palette);
        ui.add_space(8.0);
        egui::Frame::group(ui.style()).show(ui, |ui| {
            ui.label(
                RichText::new("This can take a while")
                    .strong()
                    .color(palette.warn_text),
            );
            ui.label(
                "The test prints can take a few hours. The exact time depends on your printer, \
                 the material, and how long you inspect each tower. You can stop at any time.",
            );
            ui.label(
                RichText::new("Your profiles change only when you press Save or Write.")
                    .small()
                    .color(palette.muted_text),
            );
        });
        ui.add_space(8.0);
        ui.label(
            RichText::new("This guide is optional. Open it again from Printers > Setup & tune.")
                .small()
                .color(palette.muted_text),
        );
    }

    fn setup_machine(&mut self, ui: &mut egui::Ui, palette: UiPalette) {
        let machines: Vec<(String, String)> = self
            .catalog
            .as_ref()
            .map(|catalog| {
                catalog
                    .machines
                    .iter()
                    .map(|machine| (machine.id.clone(), machine.name.clone()))
                    .collect()
            })
            .unwrap_or_default();
        if machines.is_empty() {
            ui.label(
                RichText::new("No machine profile is loaded.")
                    .strong()
                    .color(palette.warn_text),
            );
            ui.label("Create one, or check the config folder on the Printers tab.");
        } else {
            ui.label(RichText::new("Active printer").strong());
            let current = self
                .catalog
                .as_ref()
                .map(|catalog| catalog.machine_name(&self.machine_id).to_string())
                .unwrap_or_else(|| self.machine_id.clone());
            let mut changed = false;
            egui::ComboBox::from_id_salt("setup-machine")
                .width(420.0)
                .selected_text(current)
                .show_ui(ui, |ui| {
                    for (id, name) in &machines {
                        if ui
                            .selectable_value(&mut self.machine_id, id.clone(), name)
                            .changed()
                        {
                            changed = true;
                        }
                    }
                });
            if changed {
                self.sync_edits_from_catalog();
                self.refresh_profile_drift();
                self.load_calibration_profile();
                self.queue_repack(true);
            }
            ui.label(format!(
                "{} / {}",
                self.printer_edits.kinematics, self.printer_edits.firmware
            ));
            if let Some(label) = self.profile_example {
                ui.label(
                    RichText::new(format!(
                        "{label}. Set your own machine limits before printing."
                    ))
                    .color(palette.warn_text),
                );
            }
        }
        ui.add_space(8.0);
        if ui.button("Create a printer profile...").clicked() {
            self.wizard_open = true;
        }
        ui.label(
            RichText::new("This opens the starter template. Your current profile is not changed.")
                .small()
                .color(palette.muted_text),
        );
        ui.label(
            RichText::new("You can edit the full machine on the Printers tab.")
                .small()
                .color(palette.muted_text),
        );
    }

    fn setup_filament(&mut self, ui: &mut egui::Ui, palette: UiPalette) {
        let materials: Vec<(String, String)> = self
            .catalog
            .as_ref()
            .map(|catalog| {
                catalog
                    .materials
                    .iter()
                    .map(|material| (material.id.clone(), material.name.clone()))
                    .collect()
            })
            .unwrap_or_default();
        if materials.is_empty() {
            ui.label(
                RichText::new("No filament profile is loaded.")
                    .strong()
                    .color(palette.warn_text),
            );
        } else {
            ui.label(RichText::new("Filament to tune").strong());
            let current = self
                .catalog
                .as_ref()
                .map(|catalog| catalog.material_name(&self.material_id).to_string())
                .unwrap_or_else(|| self.material_id.clone());
            let mut changed = false;
            egui::ComboBox::from_id_salt("setup-material")
                .width(420.0)
                .selected_text(current)
                .show_ui(ui, |ui| {
                    for (id, name) in &materials {
                        if ui
                            .selectable_value(&mut self.material_id, id.clone(), name)
                            .changed()
                        {
                            changed = true;
                        }
                    }
                });
            if changed {
                self.sync_edits_from_catalog();
                self.mark_settings_stale();
                self.load_calibration_profile();
            }
        }
        ui.add_space(6.0);
        ui.label(RichText::new("Saved values").strong());
        egui::Grid::new("setup-filament-grid")
            .num_columns(2)
            .spacing([12.0, 6.0])
            .show(ui, |ui| {
                ui.label("Nozzle temperature (C)");
                if ui
                    .add(
                        egui::DragValue::new(&mut self.filament_edits.nozzle_temp_c)
                            .range(150..=300),
                    )
                    .changed()
                {
                    self.filament_edits.dirty = true;
                }
                ui.end_row();
                ui.label("Bed temperature (C)");
                if ui
                    .add(egui::DragValue::new(&mut self.filament_edits.bed_temp_c).range(0..=120))
                    .changed()
                {
                    self.filament_edits.dirty = true;
                }
                ui.end_row();
                ui.label("Max flow (mm3/s)");
                if ui
                    .add(
                        egui::DragValue::new(&mut self.filament_edits.max_volumetric_flow_mm3_s)
                            .speed(0.1)
                            .range(0.1..=60.0)
                            .fixed_decimals(1),
                    )
                    .changed()
                {
                    self.filament_edits.dirty = true;
                }
                ui.end_row();
                ui.label("First-layer flow multiplier");
                if ui
                    .add(
                        egui::DragValue::new(&mut self.filament_edits.first_layer_flow_ratio)
                            .speed(0.01)
                            .range(0.5..=1.5)
                            .fixed_decimals(2),
                    )
                    .changed()
                {
                    self.filament_edits.dirty = true;
                }
                ui.end_row();
                ui.label("First-layer Z offset (mm)");
                if ui
                    .add(
                        egui::DragValue::new(&mut self.filament_edits.first_layer_z_offset_mm)
                            .speed(0.01)
                            .range(-0.2..=0.2)
                            .fixed_decimals(2),
                    )
                    .changed()
                {
                    self.filament_edits.dirty = true;
                }
                ui.end_row();
            });
        for warning in slicebear_core::config::polymer_temperature_warnings(
            slicebear_core::config::Polymer::from_label(&self.filament_edits.polymer),
            self.filament_edits.nozzle_temp_c as f64,
            self.filament_edits.bed_temp_c as f64,
        ) {
            ui.label(RichText::new(warning).color(palette.warn_text));
        }
        if let Some(machine) = self
            .catalog
            .as_ref()
            .and_then(|catalog| catalog.machine(&self.machine_id))
        {
            let cap = machine.profile.extruder.max_volumetric_flow_mm3_s;
            let effective = cap.min(self.filament_edits.max_volumetric_flow_mm3_s);
            ui.label(
                RichText::new(format!(
                    "Effective limit: {effective:.1} mm3/s (machine cap {cap:.1})."
                ))
                .small()
                .color(palette.muted_text),
            );
            if let Some(mat_kind) = MaterialKind::from_id(&self.material_id) {
                let arch = PrinterArchetype::infer_from_profile(&machine.profile);
                let drive = DriveKind::infer_from_profile(&machine.profile);
                let p = material_practice(arch, drive, mat_kind);
                ui.add_space(6.0);
                egui::Frame::group(ui.style()).show(ui, |ui| {
                    ui.label(
                        RichText::new(format!(
                            "Best-practice starting point ({} / {} + {})",
                            arch.short_label(),
                            drive.label(),
                            mat_kind.name()
                        ))
                        .strong(),
                    );
                    ui.label(
                        RichText::new(format!(
                            "Nozzle {} C (L0 {} C) | Bed {} C | Fan {}-{}% (bridge {}%) | Flow {:.1} mm3/s | L0 flow {:.2}x, Z off {:.2} mm | Wipe {:.1} mm",
                            p.nozzle_temp_c,
                            p.first_layer_nozzle_temp_c,
                            p.bed_temp_c,
                            p.fan_min_pct,
                            p.fan_max_pct,
                            p.bridge_fan_pct,
                            p.max_volumetric_flow_mm3_s,
                            p.first_layer_flow_ratio,
                            p.first_layer_z_offset_mm,
                            p.wipe_mm,
                        ))
                        .small(),
                    );
                    ui.label(RichText::new(p.note).small().color(palette.muted_text));
                    if ui.button("Apply recommended starting values").clicked() {
                        self.filament_edits.polymer = mat_kind.polymer().to_string();
                        self.filament_edits.nozzle_temp_c = p.nozzle_temp_c;
                        self.filament_edits.first_layer_nozzle_temp_c = p.first_layer_nozzle_temp_c;
                        self.filament_edits.bed_temp_c = p.bed_temp_c;
                        self.filament_edits.first_layer_bed_temp_c = p.first_layer_bed_temp_c;
                        self.filament_edits.max_volumetric_flow_mm3_s = p.max_volumetric_flow_mm3_s;
                        self.filament_edits.fan_min_pct = p.fan_min_pct;
                        self.filament_edits.fan_max_pct = p.fan_max_pct;
                        self.filament_edits.bridge_fan_pct = p.bridge_fan_pct;
                        self.filament_edits.disable_fan_first_layers = p.disable_fan_first_layers;
                        self.filament_edits.full_fan_speed_layer = p.full_fan_speed_layer;
                        self.filament_edits.retract_multiplier = p.retract_multiplier;
                        self.filament_edits.avoid_crossing_perimeters = p.avoid_crossing_perimeters;
                        self.filament_edits.auto_brim_mm = p.auto_brim_mm;
                        self.filament_edits.first_layer_z_offset_mm = p.first_layer_z_offset_mm;
                        self.filament_edits.flow_ratio = p.flow_ratio;
                        self.filament_edits.first_layer_flow_ratio = p.first_layer_flow_ratio;
                        self.filament_edits.support_z_gap_mm = p.support_z_gap_mm;
                        self.filament_edits.support_interface_layers = p.support_interface_layers;
                        self.filament_edits.support_interface_spacing_mm = p.support_interface_spacing_mm;
                        if let Some(ov) = p.retract_override_mm {
                            self.filament_edits.use_retract_override = true;
                            self.filament_edits.retract_override_mm = ov;
                        } else {
                            self.filament_edits.use_retract_override = false;
                        }
                        self.filament_edits.dirty = true;
                        self.setup.status = Some(
                            "Applied recommended starting values. Click Save filament to write them."
                                .to_string(),
                        );
                    }
                });
            }
        }
        if self.filament_edits.dirty {
            ui.label(
                RichText::new("Unsaved changes. The tests use the saved file.")
                    .color(palette.warn_text),
            );
        }
        if !materials.is_empty() && ui.button("Save filament").clicked() {
            match save_filament_edits(
                &self.config_dir,
                &self.material_id,
                &self.machine_id,
                &self.filament_edits,
            ) {
                Ok(()) => {
                    let id = self.material_id.clone();
                    self.reload_catalog();
                    self.sync_edits_from_catalog();
                    self.mark_settings_stale();
                    self.setup.status = Some(format!("Saved {id} in materials.toml"));
                    self.set_notice(Notice::Info(format!("Saved {id} in materials.toml")));
                }
                Err(error) => self.setup.status = Some(error),
            }
        }
        if let Some(status) = &self.setup.status {
            ui.label(status);
        }
        ui.label(
            RichText::new(
                "The shipped materials are examples. Check the temperatures and flow for your filament.",
            )
            .small()
            .color(palette.muted_text),
        );
    }

    fn setup_tests(&mut self, ui: &mut egui::Ui, ctx: &egui::Context, palette: UiPalette) {
        ui.label(RichText::new("Print the tests in this order.").strong());
        ui.label(
            "Start with the hardware fingerprint. It measures flow, acceleration, and fan spin-up.",
        );
        if self.print_edits.dirty || self.filament_edits.dirty || self.printer_edits.dirty {
            ui.label(
                RichText::new(
                    "Save or discard edits on the other tabs first. The tests use the saved profiles.",
                )
                .color(palette.warn_text),
            );
        }
        let ready = self.catalog.as_ref().is_some_and(|catalog| {
            catalog.machine(&self.machine_id).is_some()
                && catalog.material(&self.material_id).is_some()
        });
        if !ready {
            ui.label(
                RichText::new("Select a machine and a filament first.").color(palette.warn_text),
            );
        }
        let has_network = self
            .catalog
            .as_ref()
            .and_then(|catalog| catalog.machine(&self.machine_id))
            .and_then(|machine| machine.profile.network.as_ref())
            .is_some();
        ui.label(
            RichText::new(format!("Files: {}", self.calibration_output_path()))
                .small()
                .color(palette.muted_text),
        );
        ui.label(
            RichText::new(format!("Preset: {}", self.preset.label()))
                .small()
                .color(palette.muted_text),
        );
        ui.add_space(4.0);

        let tests = [
            (
                CalibrationUiKind::MasterPlate,
                "0. 1-Print Master Calibration Plate",
                "Compact plate combining First-Layer, Flow Ratio, Dimensional, PA & Retract/Wipe (or staged Temp tower in Cold-Start mode).",
            ),
            (
                CalibrationUiKind::Fingerprint,
                "1. Hardware fingerprint",
                "One tower for flow, acceleration, and fan spin-up. Run it once per printer.",
            ),
            (
                CalibrationUiKind::QuickTemp,
                "2a. Quick Tune 1: Temp & Bridge (~10 min, ~4 g)",
                "Fast 5-zone test with 1-5 tactile spine ribs. Recommended starting temp sweep.",
            ),
            (
                CalibrationUiKind::QuickRetract,
                "2b. Quick Tune 2: Retract & Wipe (~6 min, ~2 g)",
                "Fast 5-zone stringing comb locked to your tuned temp (drive-aware retract & wipe).",
            ),
            (
                CalibrationUiKind::Temp,
                "3. Full Temperature Tower",
                "Larger step tower if you want a wider temperature sweep.",
            ),
            (
                CalibrationUiKind::Pa,
                "4. Pressure advance",
                "Run it once for each filament family (PLA, PETG, TPU).",
            ),
            (
                CalibrationUiKind::Flow,
                "5. Max flow",
                "Optional. Use it for another filament without a new fingerprint.",
            ),
        ];
        for (kind, title, note) in tests {
            egui::Frame::group(ui.style()).show(ui, |ui| {
                ui.label(RichText::new(title).strong());
                ui.label(RichText::new(note).small().color(palette.muted_text));
                ui.horizontal(|ui| {
                    if ui
                        .add_enabled(ready, egui::Button::new("Create G-code"))
                        .clicked()
                    {
                        let status = self.start_setup_test(ctx, kind, false);
                        self.setup.status = Some(status);
                    }
                    if has_network
                        && ui
                            .add_enabled(ready, egui::Button::new("Create & Send"))
                            .clicked()
                    {
                        let status = self.start_setup_test(ctx, kind, true);
                        self.setup.status = Some(status);
                    }
                });
            });
            ui.add_space(4.0);
        }
        if !has_network {
            ui.label(
                RichText::new(
                    "This printer has no network block. Copy the G-code file to the printer yourself.",
                )
                .small()
                .color(palette.muted_text),
            );
        }
        if let Some(status) = &self.setup.status {
            ui.add_space(4.0);
            ui.label(RichText::new(status).strong());
        }
    }

    fn setup_results(&mut self, ui: &mut egui::Ui, palette: UiPalette) {
        ui.label(
            RichText::new("Enter only the values you measured. A wrong value changes the profile.")
                .strong(),
        );
        ui.horizontal_wrapped(|ui| {
            for kind in [
                CalibrationUiKind::Fingerprint,
                CalibrationUiKind::QuickTemp,
                CalibrationUiKind::QuickRetract,
                CalibrationUiKind::Temp,
                CalibrationUiKind::Pa,
                CalibrationUiKind::Flow,
            ] {
                ui.selectable_value(&mut self.setup.result_kind, kind, kind.label());
            }
        });
        ui.add_space(6.0);
        let kind = self.setup.result_kind;
        egui::Grid::new("setup-results-grid")
            .num_columns(2)
            .spacing([12.0, 6.0])
            .show(ui, |ui| match kind {
                CalibrationUiKind::Fingerprint => {
                    ui.label("Clean flow tower height (mm)");
                    ui.add(
                        egui::DragValue::new(&mut self.setup.fp_flow_z)
                            .speed(0.5)
                            .range(0.0..=300.0)
                            .fixed_decimals(1),
                    );
                    ui.end_row();
                    ui.label("Clean acceleration tower height (mm)");
                    ui.add(
                        egui::DragValue::new(&mut self.setup.fp_accel_z)
                            .speed(0.5)
                            .range(0.0..=300.0)
                            .fixed_decimals(1),
                    );
                    ui.end_row();
                    ui.label("Best fan band (0 = bottom)");
                    ui.add(egui::DragValue::new(&mut self.setup.fp_fan_band).range(0..=3));
                    ui.end_row();
                }
                CalibrationUiKind::QuickTemp | CalibrationUiKind::QuickRetract => {
                    ui.label("Winning zone (1-5 tactile spine ribs)");
                    ui.horizontal(|ui| {
                        for z in 0..5 {
                            ui.radio_value(
                                &mut self.setup.quick_zone,
                                z,
                                format!("Zone {}", z + 1),
                            );
                        }
                    });
                    ui.end_row();
                }
                CalibrationUiKind::Temp => {
                    ui.label("Measured nozzle temperature (C)");
                    ui.add(
                        egui::DragValue::new(&mut self.setup.temp_result)
                            .range(150.0..=300.0)
                            .suffix(" C"),
                    );
                    ui.end_row();
                }
                CalibrationUiKind::Pa => {
                    ui.label("Measured pressure advance (K)");
                    ui.add(
                        egui::DragValue::new(&mut self.setup.pa_result)
                            .speed(0.001)
                            .range(0.0..=2.0)
                            .fixed_decimals(3),
                    );
                    ui.end_row();
                }
                CalibrationUiKind::Flow => {
                    ui.label("Measured max flow (mm3/s)");
                    ui.add(
                        egui::DragValue::new(&mut self.setup.flow_result)
                            .speed(0.1)
                            .range(0.1..=60.0)
                            .fixed_decimals(1)
                            .suffix(" mm3/s"),
                    );
                    ui.end_row();
                }
                CalibrationUiKind::MasterPlate
                | CalibrationUiKind::FlowRatio
                | CalibrationUiKind::Dimensional
                | CalibrationUiKind::FirstLayer
                | CalibrationUiKind::VfaSweep => {
                    ui.label("Use the Calibration tab to enter readings for this test.");
                    ui.end_row();
                }
            });
        ui.add_space(6.0);
        if setup_primary(ui, &palette, "Write result").clicked() {
            let message = match kind {
                CalibrationUiKind::Fingerprint => self.write_setup_result(
                    kind,
                    0.0,
                    Some((
                        self.setup.fp_flow_z,
                        self.setup.fp_accel_z,
                        self.setup.fp_fan_band,
                    )),
                ),
                CalibrationUiKind::QuickTemp | CalibrationUiKind::QuickRetract => {
                    self.write_setup_result(kind, self.setup.quick_zone as f64, None)
                }
                CalibrationUiKind::Temp => {
                    self.write_setup_result(kind, self.setup.temp_result, None)
                }
                CalibrationUiKind::Pa => self.write_setup_result(kind, self.setup.pa_result, None),
                CalibrationUiKind::Flow => {
                    self.write_setup_result(kind, self.setup.flow_result, None)
                }
                CalibrationUiKind::MasterPlate
                | CalibrationUiKind::FlowRatio
                | CalibrationUiKind::Dimensional
                | CalibrationUiKind::FirstLayer
                | CalibrationUiKind::VfaSweep => {
                    "Open the Calibration tab to save this test's results.".to_string()
                }
            };
            self.setup.status = Some(message);
        }
        if let Some(status) = &self.setup.status {
            ui.label(status);
        }
        ui.label(
            RichText::new("The app keeps a .bak copy of the file it changes.")
                .small()
                .color(palette.muted_text),
        );
    }

    fn setup_done(&mut self, ui: &mut egui::Ui, palette: UiPalette) {
        let machine = self
            .catalog
            .as_ref()
            .map(|catalog| catalog.machine_name(&self.machine_id).to_string())
            .unwrap_or_else(|| self.machine_id.clone());
        let filament = self
            .catalog
            .as_ref()
            .map(|catalog| catalog.material_name(&self.material_id).to_string())
            .unwrap_or_else(|| self.material_id.clone());
        ui.heading("Setup complete");
        ui.label("Your machine and filament choices are ready.");
        ui.add_space(6.0);
        ui.label(format!("Machine: {machine}"));
        ui.label(format!("Filament: {filament}"));
        ui.label(format!("Config folder: {}", self.config_dir.display()));
        ui.add_space(6.0);
        ui.label(
            RichText::new(
                "You can change any value later on the Printers, Filaments, or Calibrate tabs.",
            )
            .small()
            .color(palette.muted_text),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_guide_walks_every_step() {
        let mut page = SetupPage::Overview;
        for expected in [
            SetupPage::Machine,
            SetupPage::Filament,
            SetupPage::Tests,
            SetupPage::Results,
            SetupPage::Done,
        ] {
            page = page.next();
            assert_eq!(page, expected);
        }
        assert_eq!(page.next(), SetupPage::Done);
        assert_eq!(SetupPage::Results.back(), SetupPage::Tests);
        assert_eq!(SetupPage::Machine.back(), SetupPage::Overview);
    }
}
