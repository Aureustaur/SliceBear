//! Re-launchable Printer Setup Wizard for creating stock/custom machine profiles.

use std::path::Path;

use eframe::egui::{self, Color32, RichText};
use slicebear_core::{Machine, MachineProfile};

use super::{Notice, SliceBearApp};
use crate::theme::UiPalette;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum StarterArchetype {
    BedSlinger,
    CoreXy,
    Delta,
}

impl StarterArchetype {
    fn label(self) -> &'static str {
        match self {
            Self::BedSlinger => "Generic Bed-Slinger (Ender / Prusa style)",
            Self::CoreXy => "Generic CoreXY (Voron / Bambu-class)",
            Self::Delta => "Generic Delta (FLSUN / Kossel style)",
        }
    }
}

pub(super) struct WizardState {
    pub archetype: StarterArchetype,
    pub id: String,
    pub name: String,
    pub firmware: String,
    pub drive_type: String,
    pub nozzle_mm: f64,
    pub bed_x_mm: f64,
    pub bed_y_mm: f64,
    pub bed_radius_mm: f64,
    pub delta_radius_mm: f64,
    pub arm_length_mm: f64,
    pub max_z_mm: f64,
    pub error: Option<String>,
}

impl Default for WizardState {
    fn default() -> Self {
        let mut s = Self {
            archetype: StarterArchetype::BedSlinger,
            id: String::new(),
            name: String::new(),
            firmware: String::new(),
            drive_type: String::new(),
            nozzle_mm: 0.4,
            bed_x_mm: 220.0,
            bed_y_mm: 220.0,
            bed_radius_mm: 130.0,
            delta_radius_mm: 150.0,
            arm_length_mm: 320.0,
            max_z_mm: 250.0,
            error: None,
        };
        s.apply_archetype(StarterArchetype::BedSlinger);
        s
    }
}

impl WizardState {
    pub fn apply_archetype(&mut self, archetype: StarterArchetype) {
        self.archetype = archetype;
        self.error = None;
        match archetype {
            StarterArchetype::BedSlinger => {
                self.id = "my_bedslinger".to_string();
                self.name = "My Bed-Slinger".to_string();
                self.firmware = "marlin".to_string();
                self.drive_type = "direct".to_string();
                self.nozzle_mm = 0.4;
                self.bed_x_mm = 220.0;
                self.bed_y_mm = 220.0;
                self.max_z_mm = 250.0;
            }
            StarterArchetype::CoreXy => {
                self.id = "my_corexy".to_string();
                self.name = "My CoreXY".to_string();
                self.firmware = "klipper".to_string();
                self.drive_type = "direct".to_string();
                self.nozzle_mm = 0.4;
                self.bed_x_mm = 250.0;
                self.bed_y_mm = 250.0;
                self.max_z_mm = 250.0;
            }
            StarterArchetype::Delta => {
                self.id = "my_delta".to_string();
                self.name = "My Delta".to_string();
                self.firmware = "klipper".to_string();
                self.drive_type = "direct".to_string();
                self.nozzle_mm = 0.4;
                self.bed_radius_mm = 130.0;
                self.delta_radius_mm = 150.0;
                self.arm_length_mm = 320.0;
                self.max_z_mm = 300.0;
            }
        }
    }

    fn render_toml(&self, clean_id: &str) -> Result<String, String> {
        let ext_w = (self.nozzle_mm * 1.125).max(0.2);
        let first_w = ext_w * 1.2;
        let retract = if self.drive_type == "bowden" {
            4.5
        } else {
            0.8
        };
        let retract_spd = if self.drive_type == "bowden" {
            45.0
        } else {
            35.0
        };
        let arc_enabled = self.firmware == "klipper";

        let (kinematics, bounds_block, motion_block, speeds_block, flow) = match self.archetype {
            StarterArchetype::BedSlinger => (
                "cartesian",
                format!(
                    "[bounds]\nshape = \"box\"\nbed_x_mm = {:.1}\nbed_y_mm = {:.1}\nmax_z_mm = {:.1}\n",
                    self.bed_x_mm, self.bed_y_mm, self.max_z_mm
                ),
                format!(
                    "[motion]\nmax_speed_xy_mm_s = 250.0\nmax_speed_z_mm_s = 10.0\nmax_print_speed_mm_s = 120.0\ntravel_speed_mm_s = 180.0\nmax_accel_mm_s2 = 2000.0\ngantry_clearance_mm = 0.0\nallow_z_hop = false\nz_hop_mm = 0.0\n\n[motion.arc_fitting]\nenabled = {arc_enabled}\nchordal_tolerance_mm = 0.025\n"
                ),
                "[speeds]\nperimeter_mm_s = 50.0\nexternal_perimeter_mm_s = 35.0\ninfill_mm_s = 70.0\nsolid_infill_mm_s = 40.0\nfirst_layer_mm_s = 20.0\n",
                10.0,
            ),
            StarterArchetype::CoreXy => (
                "cartesian",
                format!(
                    "[bounds]\nshape = \"box\"\nbed_x_mm = {:.1}\nbed_y_mm = {:.1}\nmax_z_mm = {:.1}\n",
                    self.bed_x_mm, self.bed_y_mm, self.max_z_mm
                ),
                format!(
                    "[motion]\nmax_speed_xy_mm_s = 400.0\nmax_speed_z_mm_s = 20.0\nmax_print_speed_mm_s = 250.0\ntravel_speed_mm_s = 350.0\nmax_accel_mm_s2 = 6000.0\ngantry_clearance_mm = 0.0\nallow_z_hop = true\nz_hop_mm = 0.4\n\n[motion.arc_fitting]\nenabled = {arc_enabled}\nchordal_tolerance_mm = 0.025\n"
                ),
                "[speeds]\nperimeter_mm_s = 150.0\nexternal_perimeter_mm_s = 100.0\ninfill_mm_s = 200.0\nsolid_infill_mm_s = 120.0\nfirst_layer_mm_s = 40.0\n",
                18.0,
            ),
            StarterArchetype::Delta => {
                if self.arm_length_mm <= self.delta_radius_mm {
                    return Err("Arm length must be greater than delta radius.".to_string());
                }
                if self.bed_radius_mm > self.delta_radius_mm {
                    return Err("Bed radius cannot exceed delta radius.".to_string());
                }
                let cone_start = self.max_z_mm
                    + (self.arm_length_mm.powi(2) - self.delta_radius_mm.powi(2)).sqrt()
                    - self.arm_length_mm;
                (
                    "delta",
                    format!(
                        "[bounds]\nshape = \"delta_cone\"\nbed_radius_mm = {:.1}\nmax_z_mm = {:.1}\ndelta_radius_mm = {:.1}\narm_length_mm = {:.1}\ncone_start_z_mm = {:.6}\ncone_top_radius_mm = 0.0\n\n[bounds.towers]\na_angle_deg = 210.0\nb_angle_deg = 330.0\nc_angle_deg = 90.0\na_position_endstop_mm = {:.1}\nb_position_endstop_mm = {:.1}\nc_position_endstop_mm = {:.1}\n",
                        self.bed_radius_mm,
                        self.max_z_mm,
                        self.delta_radius_mm,
                        self.arm_length_mm,
                        cone_start,
                        self.max_z_mm,
                        self.max_z_mm,
                        self.max_z_mm,
                    ),
                    format!(
                        "[motion]\nmax_speed_xy_mm_s = 300.0\nmax_speed_z_mm_s = 200.0\nmax_print_speed_mm_s = 150.0\ntravel_speed_mm_s = 250.0\nmax_accel_mm_s2 = 3000.0\ngantry_clearance_mm = 0.0\nallow_z_hop = false\nz_hop_mm = 0.0\n\n[motion.arc_fitting]\nenabled = {arc_enabled}\nchordal_tolerance_mm = 0.025\n"
                    ),
                    "[speeds]\nperimeter_mm_s = 100.0\nexternal_perimeter_mm_s = 60.0\ninfill_mm_s = 120.0\nsolid_infill_mm_s = 50.0\nfirst_layer_mm_s = 30.0\n",
                    12.0,
                )
            }
        };

        let gcode_block = if self.archetype == StarterArchetype::Delta {
            "[gcode]\nstart = \"\"\"\nG28\nM140 S{bed_temp}\nM104 S{nozzle_temp}\nM190 S{bed_temp}\nM109 S{nozzle_temp}\nG92 E0\nG1 Z5 F6000\nG1 X0 Y0 F3000\nG92 E0\nG1 E2 F300\nG92 E0\n\"\"\"\nend = \"\"\"\nM104 S0\nM140 S0\nG1 E-1 F1800\nG28\nM84\n\"\"\"\n"
        } else {
            "[gcode]\nstart = \"\"\"\nG21\nG90\nM107\nM140 S{bed_temp}\nM104 S{nozzle_temp}\nM190 S{bed_temp}\nM109 S{nozzle_temp}\nG28\nG92 E0\nG1 Z2 F600\nG1 X5 Y5 F3000\nG92 E0\nG1 E2 F300\nG92 E0\n\"\"\"\nend = \"\"\"\nM104 S0\nM140 S0\nG91\nG1 E-1 F300\nG90\nG1 Z{safe_z} F600\nG28 X0 Y0\nM84\n\"\"\"\n"
        };

        Ok(format!(
            "[machine]\nid = \"{clean_id}\"\nname = \"{}\"\nkinematics = \"{kinematics}\"\nfirmware = \"{}\"\nnozzle_diameter_mm = {:.2}\nfilament_diameter_mm = 1.75\nextrusion_width_mm = {:.2}\nfirst_layer_extrusion_width_mm = {:.3}\nfirst_layer_height_mm = 0.20\nmin_layer_height_mm = 0.12\nmax_layer_height_mm = 0.28\n\n{bounds_block}\n{motion_block}\n{speeds_block}\n[extruder]\ndrive_type = \"{}\"\nmodel = \"Generic {} drive\"\nmax_volumetric_flow_mm3_s = {:.1}\nbase_retract_mm = {:.1}\nretract_speed_mm_s = {:.1}\nretract_min_travel_mm = 1.5\nretract_on_crossing_only = false\n\n[cooling]\ntype = \"axial\"\nmin_spin_floor_pct = 0.0\nmax_power_cap_pct = 100.0\noverhang_boost_pct = 100.0\noverhang_boost_enabled = false\n\n[print]\ntop_solid_layers = 4\nbottom_solid_layers = 3\ninfill_overlap_pct = 15.0\n\n{gcode_block}",
            self.name.trim(),
            self.firmware,
            self.nozzle_mm,
            ext_w,
            first_w,
            self.drive_type,
            self.drive_type,
            flow,
            retract,
            retract_spd,
        ))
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
            .default_width(420.0)
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ctx, |ui| {
                let palette = UiPalette::from_visuals(ui.visuals());
                ui.label(
                    RichText::new("Pick a starter printer type and adjust your dimensions. You can re-launch this wizard anytime from the Printers tab.")
                        .color(palette.muted_text),
                );
                ui.add_space(8.0);

                ui.horizontal(|ui| {
                    for arch in [
                        StarterArchetype::BedSlinger,
                        StarterArchetype::CoreXy,
                        StarterArchetype::Delta,
                    ] {
                        let short = match arch {
                            StarterArchetype::BedSlinger => "Bed-Slinger",
                            StarterArchetype::CoreXy => "CoreXY",
                            StarterArchetype::Delta => "Delta",
                        };
                        let wiz_pal = crate::theme::UiPalette::from_visuals(ui.visuals()); if ui.add(crate::theme::toggle_button(self.wizard.archetype == arch, short, wiz_pal)).clicked() {
                            self.wizard.apply_archetype(arch);
                        }
                    }
                });
                ui.label(RichText::new(self.wizard.archetype.label()).small().color(palette.muted_text));
                ui.separator();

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
                            ui.selectable_value(&mut self.wizard.drive_type, "direct".to_string(), "Direct Drive");
                            ui.selectable_value(&mut self.wizard.drive_type, "bowden".to_string(), "Bowden");
                        });
                        ui.end_row();

                        ui.label("Nozzle (mm):");
                        ui.add(egui::DragValue::new(&mut self.wizard.nozzle_mm).speed(0.05).range(0.2..=1.2));
                        ui.end_row();

                        if self.wizard.archetype == StarterArchetype::Delta {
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
        assert!(
            !dir.join(format!("{id}.toml.tmp")).exists(),
            "the temporary file is renamed away"
        );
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
            .replace("Generic ", "Tuned ");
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
}
