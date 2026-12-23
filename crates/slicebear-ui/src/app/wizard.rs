//! Re-launchable Printer Setup Wizard for creating stock/custom machine profiles.

use std::path::Path;

use eframe::egui::{self, Color32, RichText};
use slicebear_core::best_practices::{
    material_practice, printer_baseline, render_starter_machine_toml, CoolingKind, DriveKind,
    MaterialKind, PrinterArchetype, StarterProfileSpec,
};
use slicebear_core::config::Firmware;
use slicebear_core::{Machine, MachineProfile};

use super::{Notice, SliceBearApp};
use crate::theme::UiPalette;

pub(super) struct WizardState {
    pub archetype: PrinterArchetype,
    pub id: String,
    pub name: String,
    pub firmware: String,
    pub drive: DriveKind,
    pub cooling: CoolingKind,
    pub nozzle_mm: f64,
    pub bed_x_mm: f64,
    pub bed_y_mm: f64,
    pub bed_radius_mm: f64,
    pub delta_radius_mm: f64,
    pub arm_length_mm: f64,
    pub max_z_mm: f64,
    pub include_material_profiles: bool,
    pub has_aux_fan: bool,
    pub has_exhaust_fan: bool,
    pub has_chamber_heater: bool,
    pub probe_type: String,
    pub mesh_in_gcode: bool,
    pub firmware_url: String,
    pub firmware_paste: String,
    pub firmware_status: Option<String>,
    pub imported_from_fw: Option<StarterProfileSpec>,
    pub error: Option<String>,
}

impl Default for WizardState {
    fn default() -> Self {
        let mut s = Self {
            archetype: PrinterArchetype::BedSlinger,
            id: String::new(),
            name: String::new(),
            firmware: String::new(),
            drive: DriveKind::Direct,
            cooling: CoolingKind::Axial,
            nozzle_mm: 0.4,
            bed_x_mm: 220.0,
            bed_y_mm: 220.0,
            bed_radius_mm: 130.0,
            delta_radius_mm: 150.0,
            arm_length_mm: 320.0,
            max_z_mm: 250.0,
            include_material_profiles: true,
            has_aux_fan: false,
            has_exhaust_fan: false,
            has_chamber_heater: false,
            probe_type: "none".to_string(),
            mesh_in_gcode: false,
            firmware_url: String::new(),
            firmware_paste: String::new(),
            firmware_status: None,
            imported_from_fw: None,
            error: None,
        };
        s.apply_archetype(PrinterArchetype::BedSlinger);
        s
    }
}

impl WizardState {
    pub fn apply_archetype(&mut self, archetype: PrinterArchetype) {
        self.archetype = archetype;
        self.imported_from_fw = None;
        self.firmware_status = None;
        self.has_aux_fan = false;
        self.has_exhaust_fan = false;
        self.has_chamber_heater = false;
        self.probe_type = "none".to_string();
        self.mesh_in_gcode = false;
        self.error = None;
        match archetype {
            PrinterArchetype::BedSlinger => {
                self.id = "my_bedslinger".to_string();
                self.name = "My Bed-Slinger".to_string();
                self.firmware = "marlin".to_string();
                self.drive = DriveKind::Direct;
                self.cooling = CoolingKind::Axial;
                self.nozzle_mm = 0.4;
                self.bed_x_mm = 220.0;
                self.bed_y_mm = 220.0;
                self.max_z_mm = 250.0;
            }
            PrinterArchetype::CoreXy => {
                self.id = "my_corexy".to_string();
                self.name = "My CoreXY".to_string();
                self.firmware = "klipper".to_string();
                self.drive = DriveKind::Direct;
                self.cooling = CoolingKind::Single5015;
                self.nozzle_mm = 0.4;
                self.bed_x_mm = 250.0;
                self.bed_y_mm = 250.0;
                self.max_z_mm = 250.0;
            }
            PrinterArchetype::Delta => {
                self.id = "my_delta".to_string();
                self.name = "My Delta".to_string();
                self.firmware = "klipper".to_string();
                self.drive = DriveKind::Direct;
                self.cooling = CoolingKind::Single5015;
                self.nozzle_mm = 0.4;
                self.bed_radius_mm = 130.0;
                self.delta_radius_mm = 150.0;
                self.arm_length_mm = 320.0;
                self.max_z_mm = 300.0;
            }
        }
    }

    fn apply_firmware_snapshot(
        &mut self,
        snap: &slicebear_core::introspect::FirmwareSnapshot,
        moonraker_url: Option<&str>,
    ) {
        let spec = StarterProfileSpec::from_firmware_snapshot(
            self.id.clone(),
            self.name.clone(),
            snap,
            moonraker_url,
        );
        self.archetype = spec.archetype;
        self.firmware = if spec.firmware == Firmware::Klipper {
            "klipper".to_string()
        } else {
            "marlin".to_string()
        };
        self.drive = spec.drive;
        self.cooling = spec.cooling;
        self.nozzle_mm = spec.nozzle_mm;
        self.bed_x_mm = spec.bed_x_mm;
        self.bed_y_mm = spec.bed_y_mm;
        self.bed_radius_mm = spec.bed_radius_mm;
        self.delta_radius_mm = spec.delta_radius_mm;
        self.arm_length_mm = spec.arm_length_mm;
        self.max_z_mm = spec.max_z_mm;
        self.has_aux_fan = spec.has_aux_fan;
        self.has_exhaust_fan = spec.has_exhaust_fan;
        self.has_chamber_heater = spec.has_chamber_heater;
        self.probe_type = spec
            .probe_type
            .clone()
            .unwrap_or_else(|| "none".to_string());
        self.mesh_in_gcode = spec.mesh_in_gcode;
        self.imported_from_fw = Some(spec);
        self.error = None;
        let accel_note = snap
            .accelerometer
            .as_deref()
            .map(|a| format!(" · accel: {a}"))
            .unwrap_or_default();
        self.firmware_status = Some(format!(
            "Imported {} {} settings{accel_note}",
            snap.firmware,
            self.archetype.short_label()
        ));
    }

    fn render_toml(&self, clean_id: &str) -> Result<String, String> {
        let firmware = if self.firmware == "klipper" {
            Firmware::Klipper
        } else {
            Firmware::Marlin
        };
        let base_spec = self.imported_from_fw.clone().unwrap_or_default();
        let spec = StarterProfileSpec {
            id: clean_id.to_string(),
            name: self.name.clone(),
            archetype: self.archetype,
            firmware,
            drive: self.drive,
            cooling: self.cooling,
            nozzle_mm: self.nozzle_mm,
            bed_x_mm: self.bed_x_mm,
            bed_y_mm: self.bed_y_mm,
            bed_radius_mm: self.bed_radius_mm,
            delta_radius_mm: self.delta_radius_mm,
            arm_length_mm: self.arm_length_mm,
            max_z_mm: self.max_z_mm,
            include_material_profiles: self.include_material_profiles,
            has_aux_fan: self.has_aux_fan,
            has_exhaust_fan: self.has_exhaust_fan,
            has_chamber_heater: self.has_chamber_heater,
            probe_type: (self.probe_type != "none").then(|| self.probe_type.clone()),
            mesh_in_gcode: self.mesh_in_gcode,
            ..base_spec
        };
        render_starter_machine_toml(&spec)
    }

    pub fn save_profile(&self, config_dir: &Path) -> Result<String, String> {
        let clean_id: String = self
            .id
            .trim()
            .to_lowercase()
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
                    c
                } else {
                    '_'
                }
            })
            .collect();
        if clean_id.is_empty() {
            return Err("Profile ID cannot be empty.".to_string());
        }
        if self.name.trim().is_empty() {
            return Err("Display name cannot be empty.".to_string());
        }
        let toml_text = self.render_toml(&clean_id)?;
        // Validate the generated profile in memory. Nothing reaches the disk unless the
        // parser, the profile rules and the kinematics envelope all accept it.
        let profile: MachineProfile =
            toml::from_str(&toml_text).map_err(|e| format!("Invalid profile: {e}"))?;
        profile
            .validate()
            .map_err(|e| format!("Invalid profile: {e}"))?;
        Machine::new(profile).map_err(|e| format!("Invalid profile: {e}"))?;
        std::fs::create_dir_all(config_dir)
            .map_err(|e| format!("Cannot create config directory: {e}"))?;
        let target = config_dir.join(format!("{clean_id}.toml"));
        // Never replace a profile that already exists: it may be a tuned machine.
        if target.exists() {
            return Err(format!(
                "{} already exists. Choose another Profile ID; the existing file was not changed.",
                target.display()
            ));
        }
        write_new_profile(&target, &toml_text)?;
        Ok(clean_id)
    }
}

/// Write a brand-new profile through a temporary file, so a failed write never leaves a
/// half-written `.toml` behind. The caller checks that `path` does not exist yet.
fn write_new_profile(path: &Path, text: &str) -> Result<(), String> {
    let temporary = path.with_extension("toml.tmp");
    std::fs::write(&temporary, text)
        .map_err(|e| format!("Cannot write {}: {e}", temporary.display()))?;
    std::fs::rename(&temporary, path).map_err(|e| {
        let _ = std::fs::remove_file(&temporary);
        format!("Cannot write {}: {e}", path.display())
    })
}

impl SliceBearApp {
    pub(super) fn draw_wizard_window(&mut self, ctx: &egui::Context) {
        if !self.wizard_open {
            return;
        }
        let mut open = self.wizard_open;
        let mut created_id: Option<String> = None;

        egui::Window::new("Printer Setup Wizard")
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .default_width(580.0)
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ctx, |ui| {
                let palette = UiPalette::from_visuals(ui.visuals());
                ui.label(
                    RichText::new("Pick a starter printer type and adjust your dimensions. You can re-launch this wizard anytime from the Printers tab.")
                        .color(palette.muted_text),
                );
                ui.add_space(6.0);

                ui.horizontal(|ui| {
                    for arch in PrinterArchetype::ALL {
                        let wiz_pal = UiPalette::from_visuals(ui.visuals());
                        if ui
                            .add(crate::theme::toggle_button(
                                self.wizard.archetype == arch,
                                arch.short_label(),
                                wiz_pal,
                            ))
                            .clicked()
                        {
                            self.wizard.apply_archetype(arch);
                        }
                    }
                });
                ui.label(RichText::new(self.wizard.archetype.label()).small().color(palette.muted_text));
                ui.add_space(4.0);
                egui::CollapsingHeader::new("Import from Firmware (Moonraker URL or paste printer.cfg / M503)")
                    .default_open(false)
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.label("Moonraker:");
                            ui.add(
                                egui::TextEdit::singleline(&mut self.wizard.firmware_url)
                                    .hint_text("http://printer.local:7125")
                                    .desired_width(220.0),
                            );
                            if ui.button("Query Moonraker").clicked() {
                                let url = self.wizard.firmware_url.trim().to_string();
                                if url.is_empty() {
                                    self.wizard.error = Some("Enter a Moonraker URL first.".to_string());
                                } else {
                                    match slicebear_core::introspect::klipper::fetch_moonraker(&url, None) {
                                        Ok(snap) => self.wizard.apply_firmware_snapshot(&snap, Some(&url)),
                                        Err(e) => self.wizard.error = Some(e.to_string()),
                                    }
                                }
                            }
                        });
                        ui.add(
                            egui::TextEdit::multiline(&mut self.wizard.firmware_paste)
                                .desired_rows(3)
                                .desired_width(f32::INFINITY)
                                .hint_text("Or paste Klipper printer.cfg / Marlin M503 output..."),
                        );
                        if ui.button("Import Pasted Config").clicked() {
                            let text = self.wizard.firmware_paste.trim().to_string();
                            if text.is_empty() {
                                self.wizard.error = Some("Paste printer.cfg or M503 output first.".to_string());
                            } else {
                                let snap = if text.contains("[printer]") || text.contains("[extruder]") {
                                    slicebear_core::introspect::klipper::parse_printer_cfg(&text)
                                } else {
                                    slicebear_core::introspect::marlin::parse_m503(&text)
                                };
                                self.wizard.apply_firmware_snapshot(&snap, None);
                            }
                        }
                        if let Some(msg) = &self.wizard.firmware_status {
                            ui.label(RichText::new(msg).small().color(Color32::from_rgb(100, 210, 120)));
                        }
                    });
                ui.separator();

                egui::ScrollArea::vertical()
                    .max_height(480.0)
                    .show(ui, |ui| {
                        egui::Grid::new("wizard_grid")
                            .num_columns(2)
                            .spacing([12.0, 6.0])
                            .show(ui, |ui| {
                                ui.label("Profile ID (filename):");
                                ui.text_edit_singleline(&mut self.wizard.id);
                                ui.end_row();

                                ui.label("Display Name:");
                                ui.text_edit_singleline(&mut self.wizard.name);
                                ui.end_row();

                                ui.label("Firmware:");
                                ui.horizontal(|ui| {
                                    ui.selectable_value(&mut self.wizard.firmware, "marlin".to_string(), "Marlin");
                                    ui.selectable_value(&mut self.wizard.firmware, "klipper".to_string(), "Klipper");
                                });
                                ui.end_row();

                                ui.label("Extruder:");
                                ui.horizontal(|ui| {
                                    ui.selectable_value(&mut self.wizard.drive, DriveKind::Direct, "Direct Drive");
                                    ui.selectable_value(&mut self.wizard.drive, DriveKind::Bowden, "Bowden");
                                });
                                ui.end_row();

                                ui.label("Part Cooling:");
                                ui.horizontal_wrapped(|ui| {
                                    for ck in CoolingKind::ALL {
                                        ui.selectable_value(&mut self.wizard.cooling, ck, ck.label())
                                            .on_hover_text("Sets blower spin floor, power cap, and overhang fan lead time.");
                                    }
                                });
                                ui.end_row();

                                ui.label("Nozzle (mm):");
                                ui.add(egui::DragValue::new(&mut self.wizard.nozzle_mm).speed(0.05).range(0.2..=1.2));
                                ui.end_row();

                                if self.wizard.archetype == PrinterArchetype::Delta {
                                    ui.label("Bed Radius (mm):");
                                    ui.add(egui::DragValue::new(&mut self.wizard.bed_radius_mm).speed(1.0).range(50.0..=300.0));
                                    ui.end_row();

                                    ui.label("Delta Radius (mm):");
                                    ui.add(egui::DragValue::new(&mut self.wizard.delta_radius_mm).speed(1.0).range(60.0..=350.0));
                                    ui.end_row();

                                    ui.label("Arm Length (mm):");
                                    ui.add(egui::DragValue::new(&mut self.wizard.arm_length_mm).speed(1.0).range(100.0..=600.0));
                                    ui.end_row();
                                } else {
                                    ui.label("Bed X (mm):");
                                    ui.add(egui::DragValue::new(&mut self.wizard.bed_x_mm).speed(1.0).range(80.0..=1000.0));
                                    ui.end_row();

                                    ui.label("Bed Y (mm):");
                                    ui.add(egui::DragValue::new(&mut self.wizard.bed_y_mm).speed(1.0).range(80.0..=1000.0));
                                    ui.end_row();
                                }

                                ui.label("Max Z (mm):");
                                ui.add(egui::DragValue::new(&mut self.wizard.max_z_mm).speed(1.0).range(50.0..=1000.0));
                                ui.end_row();

                                ui.label("Probe:");
                                egui::ComboBox::from_id_salt("wizard_probe_type")
                                    .selected_text(match self.wizard.probe_type.as_str() {
                                        "eddy" => "Eddy scanner",
                                        "bltouch" => "BLTouch / CR Touch",
                                        "load_cell" => "Nozzle load cell",
                                        _ => "None",
                                    })
                                    .show_ui(ui, |ui| {
                                        for (k, lbl) in [
                                            ("none", "None"),
                                            ("eddy", "Eddy scanner"),
                                            ("bltouch", "BLTouch / CR Touch"),
                                            ("load_cell", "Nozzle load cell"),
                                        ] {
                                            ui.selectable_value(&mut self.wizard.probe_type, k.to_string(), lbl);
                                        }
                                    });
                                ui.end_row();

                                ui.label("Enclosure:");
                                ui.horizontal_wrapped(|ui| {
                                    ui.checkbox(&mut self.wizard.has_aux_fan, "Aux side fan");
                                    ui.checkbox(&mut self.wizard.has_exhaust_fan, "Exhaust fan");
                                    ui.checkbox(&mut self.wizard.has_chamber_heater, "Chamber heater");
                                });
                                ui.end_row();
                            });

                        ui.add_space(4.0);
                        ui.checkbox(
                            &mut self.wizard.include_material_profiles,
                            "Include per-material speed profiles (PETG, ASA, TPU)",
                        )
                        .on_hover_text("Writes tuned [print.materials.*] blocks for PETG, ASA, and TPU while leaving PLA/PLA+ responsive to Draft/Functional/Strong/Fine.");

                        ui.add_space(6.0);
                        let base = printer_baseline(
                            self.wizard.archetype,
                            self.wizard.drive,
                            self.wizard.cooling,
                            self.wizard.nozzle_mm,
                        );
                        egui::CollapsingHeader::new("Starting Best Practices for this Printer")
                            .default_open(true)
                            .show(ui, |ui| {
                                ui.label(
                                    RichText::new(format!(
                                        "First layer: {:.0} mm/s, {:.0} mm/s² accel, {:.2} mm width (1.05x flow) | Skirt: {} loop | Overlap: {:.0}% | Retract: {:.1} mm @ {:.0} mm/s | Fan lead: {:.0} ms",
                                        base.first_layer_mm_s,
                                        base.first_layer_accel_mm_s2,
                                        base.first_layer_extrusion_width_mm,
                                        base.skirt_loops,
                                        base.infill_overlap_pct,
                                        base.base_retract_mm,
                                        base.retract_speed_mm_s,
                                        base.fan_lead_time_ms,
                                    ))
                                    .small()
                                    .color(palette.muted_text),
                                );
                                ui.add_space(4.0);
                                egui::Grid::new("wizard_best_practices_table")
                                    .striped(true)
                                    .spacing([10.0, 4.0])
                                    .show(ui, |ui| {
                                        for col in ["Material", "Nozzle / Bed", "Fan", "Perim / Ext / Infill", "Retract / Wipe"] {
                                            ui.label(RichText::new(col).small().strong());
                                        }
                                        ui.end_row();
                                        for mat in MaterialKind::ALL {
                                            let p = material_practice(
                                                self.wizard.archetype,
                                                self.wizard.drive,
                                                mat,
                                            );
                                            let eff_ret = p.effective_retract_mm(base.base_retract_mm);
                                            ui.label(RichText::new(mat.name()).small().strong());
                                            ui.label(RichText::new(format!("{} / {} C", p.nozzle_temp_c, p.bed_temp_c)).small());
                                            ui.label(RichText::new(format!("{}-{}%", p.fan_min_pct, p.fan_max_pct)).small());
                                            ui.label(RichText::new(format!("{:.0}/{:.0}/{:.0} mm/s", p.perimeter_mm_s, p.external_perimeter_mm_s, p.infill_mm_s)).small());
                                            ui.label(RichText::new(format!("{eff_ret:.2} / {:.1} mm", p.wipe_mm)).small());
                                            ui.end_row();
                                        }
                                    });
                            });
                    });

                if let Some(err) = &self.wizard.error {
                    ui.add_space(6.0);
                    ui.label(RichText::new(err).color(Color32::from_rgb(235, 95, 95)));
                }

                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    if ui
                        .add(
                            egui::Button::new(RichText::new("Create Printer").strong().color(Color32::WHITE))
                                .fill(palette.primary_fill),
                        )
                        .clicked()
                    {
                        match self.wizard.save_profile(&self.config_dir) {
                            Ok(id) => created_id = Some(id),
                            Err(err) => self.wizard.error = Some(err),
                        }
                    }
                    if ui.button("Cancel").clicked() {
                        self.wizard_open = false;
                    }
                });
            });

        if !open {
            self.wizard_open = false;
        }
        if let Some(id) = created_id {
            self.wizard_open = false;
            self.wizard.error = None;
            self.machine_id = id.clone();
            self.reload_catalog();
            self.sync_edits_from_catalog();
            self.mark_settings_stale();
            self.set_notice(Notice::Info(format!(
                "Created and selected {id}.toml. Setup & tune is in the Printers tab."
            )));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(name: &str) -> std::path::PathBuf {
        let dir =
            std::env::temp_dir().join(format!("slicebear-wizard-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn saving_writes_a_profile_that_loads() {
        let dir = temp_dir("create");
        let wizard = WizardState::default();
        let id = wizard
            .save_profile(&dir)
            .expect("the starter profile saves");
        let path = dir.join(format!("{id}.toml"));
        let loaded = slicebear_core::config::load_machine(&path).expect("the profile loads back");
        assert_eq!(loaded.machine.id, id);
        assert_eq!(loaded.motion.accel.first_layer_mm_s2, Some(500.0));
        assert_eq!(loaded.print.infill_overlap_pct, 25.0);
        assert_eq!(loaded.print.skirt_loops, 1);
        assert!(loaded.speeds.first_layer_mm_s <= 25.0);
        assert!(loaded.print.materials.contains_key("petg"));
        assert!(
            !dir.join(format!("{id}.toml.tmp")).exists(),
            "the temporary file is renamed away"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn saving_all_archetypes_bowden_and_cpap_loads_cleanly() {
        let dir = temp_dir("archetypes");
        for (arch, drive, cooling, fw, id) in [
            (
                PrinterArchetype::BedSlinger,
                DriveKind::Bowden,
                CoolingKind::Axial,
                "marlin",
                "ender_bowden",
            ),
            (
                PrinterArchetype::CoreXy,
                DriveKind::Direct,
                CoolingKind::Dual5015,
                "klipper",
                "voron_direct",
            ),
            (
                PrinterArchetype::Delta,
                DriveKind::Direct,
                CoolingKind::CpapEsc,
                "klipper",
                "delta_cpap",
            ),
        ] {
            let mut wizard = WizardState::default();
            wizard.apply_archetype(arch);
            wizard.id = id.to_string();
            wizard.name = format!("Test {id}");
            wizard.drive = drive;
            wizard.cooling = cooling;
            wizard.firmware = fw.to_string();
            let saved_id = wizard.save_profile(&dir).expect("archetype saves");
            let loaded =
                slicebear_core::config::load_machine(&dir.join(format!("{saved_id}.toml")))
                    .expect("saved archetype loads");
            assert_eq!(loaded.machine.id, id);
            assert_eq!(loaded.extruder.drive_type, drive.as_str());
            assert_eq!(loaded.cooling.cooling_type, cooling.toml_type());
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn saving_refuses_to_replace_an_existing_profile() {
        let dir = temp_dir("replace");
        let wizard = WizardState::default();
        let id = wizard.save_profile(&dir).expect("the first save works");
        let path = dir.join(format!("{id}.toml"));
        let edited = std::fs::read_to_string(&path)
            .unwrap()
            .replace("My Bed-Slinger", "Tuned Bed-Slinger");
        std::fs::write(&path, &edited).unwrap();

        let error = wizard
            .save_profile(&dir)
            .expect_err("a second save must be refused");
        assert!(error.contains("already exists"), "{error}");
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            edited,
            "the existing profile must not change"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn switching_archetype_clears_imported_firmware_state() {
        let mut wizard = WizardState {
            imported_from_fw: Some(StarterProfileSpec {
                max_accel_mm_s2: Some(12000.0),
                has_aux_fan: true,
                probe_type: Some("load_cell".to_string()),
                ..StarterProfileSpec::default()
            }),
            has_aux_fan: true,
            probe_type: "load_cell".to_string(),
            mesh_in_gcode: true,
            ..Default::default()
        };

        wizard.apply_archetype(PrinterArchetype::Delta);
        assert!(wizard.imported_from_fw.is_none());
        assert!(!wizard.has_aux_fan);
        assert_eq!(wizard.probe_type, "none");
        assert!(!wizard.mesh_in_gcode);
    }
}
