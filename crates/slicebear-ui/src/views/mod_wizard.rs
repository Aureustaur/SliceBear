//! Section 10.4: Mod & Custom Hardware Wizard UI.

use std::fs;
use std::path::Path;

use eframe::egui::{self, Color32, RichText};
use slicebear_core::config::{upsert_toml_key, MachineProfile};
use slicebear_core::physics::{
    catalog::{EXTRUDER_PRESETS, HOTEND_PRESETS},
    cooling_model::estimate_cooling_dynamics,
    hotend_model::{estimate_melt_capacity, PolymerThermalProps},
    motion_model::{estimate_extruder_dynamics, estimate_motion_limits},
    traits::{
        BlowerType, CoolingTrait, DriveTopology, ExtruderTrait, HotendTrait, MotionTrait,
        NozzleMaterial,
    },
};

pub struct ModWizardState {
    pub seeded_machine: String,
    pub selected_hotend_preset: String,
    pub selected_extruder_preset: String,
    pub melt_zone_mm: f64,
    pub heater_watts: f64,
    pub nozzle_material: NozzleMaterial,
    pub topology: DriveTopology,
    pub gear_ratio: f64,
    pub filament_path_mm: f64,
    pub moving_mass_g: f64,
    pub leadscrew_pitch_mm: f64,
    pub shaper_type_x: Option<String>,
    pub shaper_type_y: Option<String>,
    pub shaper_freq_x_hz: f64,
    pub shaper_freq_y_hz: f64,
    pub avoid_speed_bands: Vec<[f64; 2]>,
    pub blower_type: BlowerType,
    pub spinup_ms: u32,
    pub min_pwm_pct: f64,
    pub max_cfm: f64,
    pub duct_mode: u8, // 0=360 ring, 1=single, 2=dual opposing
    pub duct_angle_deg: f64,
    pub duct_spread_deg: f64,
    pub duct_sectors: [bool; 36], // 36 x 10-degree active airflow sectors (0=+X right, 90=+Y rear)
    pub duct_paint_active: bool,
    pub status_msg: Option<String>,
    pub error_msg: Option<String>,
}

impl Default for ModWizardState {
    fn default() -> Self {
        Self {
            seeded_machine: String::new(),
            selected_hotend_preset: "Custom".to_string(),
            selected_extruder_preset: "Custom".to_string(),
            melt_zone_mm: 15.0,
            heater_watts: 50.0,
            nozzle_material: NozzleMaterial::Brass,
            topology: DriveTopology::DirectDrive,
            gear_ratio: 3.5,
            filament_path_mm: 40.0,
            moving_mass_g: 250.0,
            leadscrew_pitch_mm: 0.0,
            shaper_type_x: None,
            shaper_type_y: None,
            shaper_freq_x_hz: 45.0,
            shaper_freq_y_hz: 45.0,
            avoid_speed_bands: Vec::new(),
            blower_type: BlowerType::Radial5015,
            spinup_ms: 350,
            min_pwm_pct: 15.0,
            max_cfm: 4.5,
            duct_mode: 0,
            duct_angle_deg: 270.0,
            duct_spread_deg: 65.0,
            duct_sectors: [true; 36],
            duct_paint_active: false,
            status_msg: None,
            error_msg: None,
        }
    }
}

/// Keep the old profile as `<name>.toml.bak`, write the new text beside it, then rename it
/// into place. A failed write leaves the original file untouched.
fn write_with_backup(path: &Path, text: &str) -> Result<(), String> {
    if path.exists() {
        let backup = path.with_extension("toml.bak");
        fs::copy(path, &backup)
            .map_err(|e| format!("Failed to back up {}: {e}", path.display()))?;
    }
    let temporary = path.with_extension("toml.tmp");
    fs::write(&temporary, text)
        .map_err(|e| format!("Failed to write {}: {e}", temporary.display()))?;
    fs::rename(&temporary, path).map_err(|e| {
        let _ = fs::remove_file(&temporary);
        format!("Failed to write {}: {e}", path.display())
    })
}

impl ModWizardState {
    pub fn seed_from_profile(&mut self, profile: &MachineProfile) {
        if self.seeded_machine == profile.machine.id {
            return;
        }
        *self = Self::default();
        self.seeded_machine = profile.machine.id.clone();
        self.topology = if profile.extruder.drive_type.eq_ignore_ascii_case("bowden") {
            DriveTopology::Bowden
        } else {
            DriveTopology::DirectDrive
        };
        let cooling_lower = profile.cooling.cooling_type.to_ascii_lowercase();
        let (blower_type, max_cfm) = if profile.cooling.cooling_type.eq_ignore_ascii_case("cpap") {
            (BlowerType::CpapEsc, 14.0)
        } else if cooling_lower.contains("axial") {
            (BlowerType::Axial, 3.0)
        } else if cooling_lower.contains("dual") {
            (BlowerType::Dual5015, 8.5)
        } else {
            (BlowerType::Radial5015, 4.5)
        };
        self.blower_type = blower_type;
        self.max_cfm = max_cfm;
        self.spinup_ms = profile.cooling.fan_lead_time_ms.round().clamp(50.0, 2000.0) as u32;
        self.min_pwm_pct = profile.cooling.min_spin_floor_pct.clamp(0.0, 50.0);
        if let Some(t) = &profile.traits {
            if let Some(h) = &t.hotend {
                self.melt_zone_mm = h.melt_zone_mm;
                self.heater_watts = h.heater_watts;
                self.nozzle_material = h.nozzle_material.clone();
            }
            if let Some(e) = &t.extruder {
                self.topology = e.topology.clone();
                self.gear_ratio = e.gear_ratio;
                self.filament_path_mm = e.filament_path_mm;
            }
            if let Some(m) = &t.motion {
                self.moving_mass_g = m.moving_mass_g;
                self.leadscrew_pitch_mm = m.leadscrew_pitch_mm.unwrap_or(0.0);
                self.shaper_type_x = m.shaper_type_x.clone();
                self.shaper_type_y = m.shaper_type_y.clone();
                self.shaper_freq_x_hz = m.shaper_freq_x_hz.unwrap_or(0.0);
                self.shaper_freq_y_hz = m.shaper_freq_y_hz.unwrap_or(0.0);
                self.avoid_speed_bands = m.avoid_speed_bands.clone();
            }
            if let Some(c) = &t.cooling {
                self.blower_type = c.blower_type.clone();
                self.spinup_ms = c.spinup_ms;
                self.min_pwm_pct = c.min_pwm_pct;
                self.max_cfm = c.max_cfm;
                self.duct_spread_deg = c.duct_spread_deg;
                if c.duct_angles_deg.is_empty() {
                    self.duct_mode = 0;
                } else if c.duct_angles_deg.len() == 1 {
                    self.duct_mode = 1;
                    self.duct_angle_deg = c.duct_angles_deg[0];
                } else {
                    self.duct_mode = 2;
                    self.duct_angle_deg = c.duct_angles_deg[0];
                }
                if !c.duct_arcs_deg.is_empty() {
                    for (i, sector) in self.duct_sectors.iter_mut().enumerate() {
                        let mid = i as f64 * 10.0 + 5.0;
                        *sector = c.duct_arcs_deg.iter().any(|&[start, end]| {
                            let span = (end - start).clamp(0.0, 360.0);
                            span > 1e-6 && (mid - start).rem_euclid(360.0) <= span
                        });
                    }
                } else {
                    self.sync_sectors_from_preset();
                }
                self.duct_paint_active = self.duct_mode != 0;
            }
        }
    }

    pub fn sync_sectors_from_preset(&mut self) {
        if self.duct_mode == 0 {
            self.duct_sectors = [true; 36];
            return;
        }
        let centers: Vec<f64> = if self.duct_mode == 1 {
            vec![self.duct_angle_deg.rem_euclid(360.0)]
        } else {
            vec![
                self.duct_angle_deg.rem_euclid(360.0),
                (self.duct_angle_deg + 180.0).rem_euclid(360.0),
            ]
        };
        let spread = self.duct_spread_deg.clamp(10.0, 180.0);
        for (i, sector) in self.duct_sectors.iter_mut().enumerate() {
            let mid = i as f64 * 10.0 + 5.0;
            *sector = centers.iter().any(|&c| {
                let mut d = (mid - c).rem_euclid(360.0);
                if d > 180.0 {
                    d = 360.0 - d;
                }
                d <= spread
            });
        }
    }

    pub fn sectors_to_arcs(&self) -> Vec<[f64; 2]> {
        if self.duct_sectors.iter().all(|&b| b) {
            return Vec::new();
        }
        let Some(gap) = self.duct_sectors.iter().position(|&b| !b) else {
            return Vec::new();
        };
        if self.duct_sectors.iter().all(|&b| !b) {
            return vec![[0.0, 0.0]];
        }
        let mut arcs = Vec::new();
        let mut i = 0;
        while i < 36 {
            let idx = (gap + 1 + i) % 36;
            if self.duct_sectors[idx] {
                let start = idx as f64 * 10.0;
                let mut len = 0usize;
                while i < 36 && self.duct_sectors[(gap + 1 + i) % 36] {
                    len += 1;
                    i += 1;
                }
                arcs.push([start, start + len as f64 * 10.0]);
            } else {
                i += 1;
            }
        }
        arcs
    }

    fn upsert_cooling_traits(&self, text: &str) -> String {
        let angles_toml = match self.duct_mode {
            1 => format!("[{:.1}]", self.duct_angle_deg.rem_euclid(360.0)),
            2 => format!(
                "[{:.1}, {:.1}]",
                self.duct_angle_deg.rem_euclid(360.0),
                (self.duct_angle_deg + 180.0).rem_euclid(360.0)
            ),
            _ => "[]".to_string(),
        };
        let blower_str = match self.blower_type {
            BlowerType::Axial => r#""axial""#,
            BlowerType::Radial5015 => r#""radial5015""#,
            BlowerType::Dual5015 => r#""dual5015""#,
            BlowerType::CpapEsc => r#""cpap_esc""#,
        };
        let mut text = upsert_toml_key(text, "traits.cooling", "blower_type", blower_str);
        text = upsert_toml_key(
            &text,
            "traits.cooling",
            "max_cfm",
            &format!("{:.1}", self.max_cfm),
        );
        text = upsert_toml_key(
            &text,
            "traits.cooling",
            "spinup_ms",
            &format!("{}", self.spinup_ms),
        );
        text = upsert_toml_key(
            &text,
            "traits.cooling",
            "min_pwm_pct",
            &format!("{:.1}", self.min_pwm_pct),
        );
        let arcs = self.sectors_to_arcs();
        let arcs_toml = if arcs.is_empty() {
            "[]".to_string()
        } else {
            let parts: Vec<String> = arcs
                .iter()
                .map(|&[a, b]| format!("[{:.1}, {:.1}]", a, b))
                .collect();
            format!("[{}]", parts.join(", "))
        };
        text = upsert_toml_key(&text, "traits.cooling", "duct_angles_deg", &angles_toml);
        text = upsert_toml_key(
            &text,
            "traits.cooling",
            "duct_spread_deg",
            &format!("{:.1}", self.duct_spread_deg),
        );
        upsert_toml_key(&text, "traits.cooling", "duct_arcs_deg", &arcs_toml)
    }

    pub fn apply_cooling_to_toml(&mut self, toml_path: &Path) -> Result<(), String> {
        let text = fs::read_to_string(toml_path)
            .map_err(|e| format!("Failed to read {}: {e}", toml_path.display()))?;
        let text = self.upsert_cooling_traits(&text);
        let profile: MachineProfile = toml::from_str(&text)
            .map_err(|e| format!("Updated profile would be invalid; nothing was written: {e}"))?;
        profile
            .validate()
            .map_err(|e| format!("Updated profile would be invalid; nothing was written: {e}"))?;
        write_with_backup(toml_path, &text)?;

        self.error_msg = None;
        self.status_msg = Some("Saved cooling & duct layout to profile".to_string());
        Ok(())
    }

    fn upsert_motion_traits(&self, mut text: String) -> String {
        text = upsert_toml_key(
            &text,
            "traits.motion",
            "moving_mass_g",
            &format!("{:.1}", self.moving_mass_g),
        );
        if self.leadscrew_pitch_mm > 0.0 {
            text = upsert_toml_key(
                &text,
                "traits.motion",
                "leadscrew_pitch_mm",
                &format!("{:.2}", self.leadscrew_pitch_mm),
            );
        }
        if let Some(tx) = &self.shaper_type_x {
            text = upsert_toml_key(
                &text,
                "traits.motion",
                "shaper_type_x",
                &format!("\"{tx}\""),
            );
        }
        if let Some(ty) = &self.shaper_type_y {
            text = upsert_toml_key(
                &text,
                "traits.motion",
                "shaper_type_y",
                &format!("\"{ty}\""),
            );
        }
        if self.shaper_freq_x_hz > 0.0 {
            text = upsert_toml_key(
                &text,
                "traits.motion",
                "shaper_freq_x_hz",
                &format!("{:.1}", self.shaper_freq_x_hz),
            );
        }
        if self.shaper_freq_y_hz > 0.0 {
            text = upsert_toml_key(
                &text,
                "traits.motion",
                "shaper_freq_y_hz",
                &format!("{:.1}", self.shaper_freq_y_hz),
            );
        }
        let bands: Vec<String> = self
            .avoid_speed_bands
            .iter()
            .filter(|[a, b]| b > a && *b > 0.0)
            .map(|[a, b]| format!("[{a:.1}, {b:.1}]"))
            .collect();
        text = upsert_toml_key(
            &text,
            "traits.motion",
            "avoid_speed_bands",
            &format!("[{}]", bands.join(", ")),
        );
        text
    }

    pub fn apply_hotend_extruder_to_toml(&mut self, toml_path: &Path) -> Result<(), String> {
        let mut text = fs::read_to_string(toml_path)
            .map_err(|e| format!("Failed to read {}: {e}", toml_path.display()))?;
        let nozzle_mat = match self.nozzle_material {
            NozzleMaterial::Brass => "brass",
            NozzleMaterial::Copper => "copper",
            NozzleMaterial::HardenedSteel => "hardened_steel",
            NozzleMaterial::TungstenCarbide => "tungsten_carbide",
            NozzleMaterial::ChtBrass => "cht_brass",
            NozzleMaterial::ChtHardened => "cht_hardened",
        };
        let topo = match self.topology {
            DriveTopology::DirectDrive => "direct_drive",
            DriveTopology::Bowden => "bowden",
            DriveTopology::RemoteDirect => "remote_direct",
        };
        text = upsert_toml_key(
            &text,
            "traits.hotend",
            "melt_zone_mm",
            &format!("{:.1}", self.melt_zone_mm),
        );
        text = upsert_toml_key(
            &text,
            "traits.hotend",
            "heater_watts",
            &format!("{:.1}", self.heater_watts),
        );
        text = upsert_toml_key(
            &text,
            "traits.hotend",
            "nozzle_material",
            &format!("\"{nozzle_mat}\""),
        );
        text = upsert_toml_key(&text, "traits.extruder", "topology", &format!("\"{topo}\""));
        text = upsert_toml_key(
            &text,
            "traits.extruder",
            "gear_ratio",
            &format!("{:.2}", self.gear_ratio),
        );
        text = upsert_toml_key(
            &text,
            "traits.extruder",
            "filament_path_mm",
            &format!("{:.1}", self.filament_path_mm),
        );
        let profile: MachineProfile = toml::from_str(&text)
            .map_err(|e| format!("Updated profile would be invalid; nothing was written: {e}"))?;
        profile
            .validate()
            .map_err(|e| format!("Updated profile would be invalid; nothing was written: {e}"))?;
        write_with_backup(toml_path, &text)?;

        self.error_msg = None;
        self.status_msg = Some("Saved hotend & extruder traits to profile".to_string());
        Ok(())
    }

    pub fn apply_motion_to_toml(&mut self, toml_path: &Path) -> Result<(), String> {
        let text = fs::read_to_string(toml_path)
            .map_err(|e| format!("Failed to read {}: {e}", toml_path.display()))?;
        let text = self.upsert_motion_traits(text);
        let profile: MachineProfile = toml::from_str(&text)
            .map_err(|e| format!("Updated profile would be invalid; nothing was written: {e}"))?;
        profile
            .validate()
            .map_err(|e| format!("Updated profile would be invalid; nothing was written: {e}"))?;
        write_with_backup(toml_path, &text)?;

        self.error_msg = None;
        self.status_msg = Some("Saved motion & shaper traits to profile".to_string());
        Ok(())
    }

    pub fn apply_to_toml(&mut self, toml_path: &Path) -> Result<(), String> {
        let hotend = HotendTrait {
            melt_zone_mm: self.melt_zone_mm,
            heater_watts: self.heater_watts,
            nozzle_material: self.nozzle_material.clone(),
            thermal_mass_j_per_k: 12.0,
            max_temp_c: 300.0,
        };
        let ext = ExtruderTrait {
            topology: self.topology.clone(),
            gear_ratio: self.gear_ratio,
            filament_path_mm: self.filament_path_mm,
            max_push_force_n: 55.0,
        };
        let motion = MotionTrait {
            moving_mass_g: self.moving_mass_g,
            leadscrew_pitch_mm: (self.leadscrew_pitch_mm > 0.0).then_some(self.leadscrew_pitch_mm),
            shaper_type_x: self.shaper_type_x.clone(),
            shaper_type_y: self.shaper_type_y.clone(),
            shaper_freq_x_hz: (self.shaper_freq_x_hz > 0.0).then_some(self.shaper_freq_x_hz),
            shaper_freq_y_hz: (self.shaper_freq_y_hz > 0.0).then_some(self.shaper_freq_y_hz),
            avoid_speed_bands: self.avoid_speed_bands.clone(),
        };

        let melt = estimate_melt_capacity(&hotend, &PolymerThermalProps::pla(210.0));
        let ext_dyn = estimate_extruder_dynamics(&ext);
        let mot_lim = estimate_motion_limits(&motion);

        let mut text = fs::read_to_string(toml_path)
            .map_err(|e| format!("Failed to read {}: {e}", toml_path.display()))?;
        text = upsert_toml_key(
            &text,
            "extruder",
            "max_volumetric_flow_mm3_s",
            &format!("{:.1}", melt.steady_flow_mm3_s),
        );
        text = upsert_toml_key(
            &text,
            "extruder",
            "base_retract_mm",
            &format!("{:.1}", ext_dyn.suggested_retract_mm),
        );
        text = upsert_toml_key(
            &text,
            "extruder",
            "retract_speed_mm_s",
            &format!("{:.1}", ext_dyn.suggested_retract_speed_mm_s),
        );
        text = upsert_toml_key(
            &text,
            "motion",
            "max_accel_mm_s2",
            &format!("{:.1}", mot_lim.recommended_accel_mm_s2),
        );
        text = self.upsert_cooling_traits(&text);
        text = self.upsert_motion_traits(text);
        // Refuse to write a profile that would no longer load: the machine would vanish
        // from every picker with no message.
        let profile: MachineProfile = toml::from_str(&text)
            .map_err(|e| format!("Updated profile would be invalid; nothing was written: {e}"))?;
        profile
            .validate()
            .map_err(|e| format!("Updated profile would be invalid; nothing was written: {e}"))?;
        write_with_backup(toml_path, &text)?;

        self.error_msg = None;
        self.status_msg = Some(format!(
            "Applied physics baselines (flow {:.1} mm3/s, accel {:.0} mm/s2, retract {:.1} mm)",
            melt.steady_flow_mm3_s, mot_lim.recommended_accel_mm_s2, ext_dyn.suggested_retract_mm
        ));
        Ok(())
    }

    pub fn show(&mut self, ui: &mut egui::Ui, profile: &MachineProfile, toml_path: &Path) -> bool {
        self.seed_from_profile(profile);
        let mut updated = false;

        egui::Grid::new("mod_wizard_grid")
            .num_columns(2)
            .spacing([12.0, 4.0])
            .show(ui, |ui| {
                ui.label("Hotend preset:");
                egui::ComboBox::from_id_salt("mod_wizard_hotend_preset")
                    .selected_text(&self.selected_hotend_preset)
                    .show_ui(ui, |ui| {
                        for preset in HOTEND_PRESETS {
                            if ui
                                .selectable_label(
                                    self.selected_hotend_preset == preset.label,
                                    preset.label,
                                )
                                .clicked()
                            {
                                self.selected_hotend_preset = preset.label.to_string();
                                self.melt_zone_mm = preset.melt_zone_mm;
                                self.heater_watts = preset.heater_watts;
                                self.nozzle_material = preset.nozzle_material.clone();
                            }
                        }
                    });
                ui.end_row();

                ui.label("Extruder preset:");
                egui::ComboBox::from_id_salt("mod_wizard_extruder_preset")
                    .selected_text(&self.selected_extruder_preset)
                    .show_ui(ui, |ui| {
                        for preset in EXTRUDER_PRESETS {
                            if ui
                                .selectable_label(
                                    self.selected_extruder_preset == preset.label,
                                    preset.label,
                                )
                                .clicked()
                            {
                                self.selected_extruder_preset = preset.label.to_string();
                                self.topology = preset.topology.clone();
                                self.gear_ratio = preset.gear_ratio;
                                self.filament_path_mm = preset.filament_path_mm;
                            }
                        }
                    });
                ui.end_row();

                ui.label("Melt zone (mm):");
                ui.add(
                    egui::DragValue::new(&mut self.melt_zone_mm)
                        .speed(0.5)
                        .range(8.0..=35.0),
                ).on_hover_text("Heated melt-zone length of the hotend in mm (e.g., 12 mm standard, 21 mm Volcano). Longer zones melt more mm3/s.");
                ui.end_row();

                ui.label("Heater power (W):");
                ui.add(
                    egui::DragValue::new(&mut self.heater_watts)
                        .speed(1.0)
                        .range(20.0..=120.0),
                ).on_hover_text("Hotend heater cartridge wattage (e.g., 40 W to 70 W). Caps sustained volumetric melt rate.");
                ui.end_row();

                ui.label("Filament path (mm):");
                ui.add(
                    egui::DragValue::new(&mut self.filament_path_mm)
                        .speed(2.0)
                        .range(15.0..=700.0),
                ).on_hover_text("Distance in mm from extruder gears to the nozzle tip. Shorter paths need less retraction and lower Pressure Advance.");
                ui.end_row();

                ui.label("Moving mass (g):");
                ui.add(
                    egui::DragValue::new(&mut self.moving_mass_g)
                        .speed(5.0)
                        .range(60.0..=1200.0),
                ).on_hover_text("Total moving toolhead/effector mass in grams. Lighter toolheads sustain higher acceleration without ringing.");
                ui.end_row();

                ui.label("Shaper freq X / Y (Hz):");
                ui.horizontal(|ui| {
                    ui.add(
                        egui::DragValue::new(&mut self.shaper_freq_x_hz)
                            .speed(0.5)
                            .range(0.0..=120.0)
                            .prefix("X "),
                    );
                    ui.add(
                        egui::DragValue::new(&mut self.shaper_freq_y_hz)
                            .speed(0.5)
                            .range(0.0..=120.0)
                            .prefix("Y "),
                    );
                })
                .response
                .on_hover_text("Measured Klipper Input Shaper resonance frequencies in Hz (0 if unmeasured). Higher frequency allows cleaner high accel.");
                ui.end_row();

                ui.label("VFA avoid bands (mm/s):");
                ui.vertical(|ui| {
                    let mut remove_idx = None;
                    for (idx, band) in self.avoid_speed_bands.iter_mut().enumerate() {
                        ui.horizontal(|ui| {
                            ui.add(
                                egui::DragValue::new(&mut band[0])
                                    .speed(1.0)
                                    .range(5.0..=500.0)
                                    .prefix("lo "),
                            );
                            ui.add(
                                egui::DragValue::new(&mut band[1])
                                    .speed(1.0)
                                    .range(5.0..=500.0)
                                    .prefix("hi "),
                            );
                            if ui.small_button("×").clicked() {
                                remove_idx = Some(idx);
                            }
                        });
                    }
                    if let Some(idx) = remove_idx {
                        self.avoid_speed_bands.remove(idx);
                    }
                    if ui.small_button("+ Add band").clicked() {
                        self.avoid_speed_bands.push([65.0, 85.0]);
                    }
                });
                ui.end_row();

                ui.label("Blower type:");
                egui::ComboBox::from_id_salt("mod_wizard_blower")
                    .selected_text(match self.blower_type {
                        BlowerType::Axial => "Axial (4010/4020)",
                        BlowerType::Radial5015 => "Single 5015",
                        BlowerType::Dual5015 => "Dual 5015",
                        BlowerType::CpapEsc => "CPAP ESC",
                    })
                    .show_ui(ui, |ui| {
                        if ui
                            .selectable_value(
                                &mut self.blower_type,
                                BlowerType::Axial,
                                "Axial (4010/4020)",
                            )
                            .clicked()
                        {
                            self.max_cfm = 2.5;
                            self.spinup_ms = 250;
                        }
                        if ui
                            .selectable_value(
                                &mut self.blower_type,
                                BlowerType::Radial5015,
                                "Single 5015",
                            )
                            .clicked()
                        {
                            self.max_cfm = 4.5;
                            self.spinup_ms = 350;
                        }
                        if ui
                            .selectable_value(
                                &mut self.blower_type,
                                BlowerType::Dual5015,
                                "Dual 5015",
                            )
                            .clicked()
                        {
                            self.max_cfm = 9.0;
                            self.spinup_ms = 350;
                        }
                        if ui
                            .selectable_value(
                                &mut self.blower_type,
                                BlowerType::CpapEsc,
                                "CPAP ESC",
                            )
                            .clicked()
                        {
                            self.max_cfm = 14.0;
                            self.spinup_ms = 650;
                        }
                    }).response.on_hover_text("Select your part-cooling fan or CPAP blower hardware. Sets airflow capacity and spin-up lead time.");
                ui.end_row();

                ui.label("Max airflow (CFM):");
                ui.add(
                    egui::DragValue::new(&mut self.max_cfm)
                        .speed(0.5)
                        .range(1.0..=30.0),
                ).on_hover_text("Estimated peak airflow in CFM delivered at the nozzle tip by your blower and duct.");
                ui.end_row();

                ui.label("Blower spinup (ms):");
                ui.add(
                    egui::DragValue::new(&mut self.spinup_ms)
                        .speed(10)
                        .range(50..=1500),
                ).on_hover_text("Time in milliseconds for the blower/ESC to spin up to target speed. Sets overhang fan lead time.");
                ui.end_row();

                ui.label("Duct layout:");
                let prev_mode = self.duct_mode;
                ui.horizontal(|ui| {
                    ui.selectable_value(&mut self.duct_mode, 0, "360 Ring").on_hover_text("Even cooling all around the nozzle (use the wheel below to paint out probe cutouts).");
                    ui.selectable_value(&mut self.duct_mode, 1, "Single").on_hover_text("Single-sided duct blowing from one direction.");
                    ui.selectable_value(&mut self.duct_mode, 2, "Dual").on_hover_text("Opposing dual-sided ducts blowing from two sides of the nozzle.");
                });
                if self.duct_mode != prev_mode {
                    self.sync_sectors_from_preset();
                    self.duct_paint_active = self.duct_mode != 0;
                }
                ui.end_row();

                if self.duct_mode > 0 {
                    ui.label("Duct angle (deg):");
                    if ui
                        .add(
                            egui::DragValue::new(&mut self.duct_angle_deg)
                                .speed(5.0)
                                .range(0.0..=359.0)
                                .suffix("°"),
                        )
                        .changed()
                    {
                        self.sync_sectors_from_preset();
                    }
                    ui.end_row();

                    ui.label("Cone spread (deg):");
                    if ui
                        .add(
                            egui::DragValue::new(&mut self.duct_spread_deg)
                                .speed(2.0)
                                .range(20.0..=150.0)
                                .suffix("°"),
                        )
                        .changed()
                    {
                        self.sync_sectors_from_preset();
                    }
                    ui.end_row();
                }
            });

        ui.add_space(8.0);
        ui.label(
            RichText::new("Nozzle Airflow Map (Top-Down Bed View — Nozzle at Center)")
                .size(14.5)
                .strong(),
        );
        ui.add_space(4.0);

        // Large, high-contrast 36-sector (10 deg) paintable nozzle airflow configurator
        ui.horizontal_top(|ui| {
            let (rect, resp) =
                ui.allocate_exact_size(egui::vec2(280.0, 250.0), egui::Sense::click_and_drag());
            let p = ui.painter();
            let c = rect.center();
            let r = 92.0_f32;

            let hovered_idx = resp.hover_pos().and_then(|pos| {
                let v = pos - c;
                if v.length_sq() > 100.0 && v.length() <= r + 14.0 {
                    let deg = (-v.y).atan2(v.x).to_degrees().rem_euclid(360.0);
                    Some(((deg / 10.0).floor() as usize) % 36)
                } else {
                    None
                }
            });

            let primary = resp.clicked_by(egui::PointerButton::Primary)
                || resp.dragged_by(egui::PointerButton::Primary);
            let secondary = resp.clicked_by(egui::PointerButton::Secondary)
                || resp.dragged_by(egui::PointerButton::Secondary);
            if primary || secondary {
                if let Some(pos) = resp.interact_pointer_pos() {
                    let v = pos - c;
                    if v.length_sq() > 100.0 {
                        let deg = (-v.y).atan2(v.x).to_degrees().rem_euclid(360.0);
                        let idx = ((deg / 10.0).floor() as usize) % 36;
                        self.duct_sectors[idx] = if primary {
                            self.duct_paint_active
                        } else {
                            !self.duct_paint_active
                        };
                    }
                }
            }

            let active_fill = Color32::from_rgba_unmultiplied(55, 205, 125, 150);
            let active_edge = egui::Stroke::new(3.0_f32, Color32::from_rgb(80, 240, 155));
            let blocked_fill = Color32::from_rgba_unmultiplied(210, 65, 65, 125);
            let blocked_edge = egui::Stroke::new(3.0_f32, Color32::from_rgb(245, 95, 95));

            for (i, &active) in self.duct_sectors.iter().enumerate() {
                let a0 = (i as f32 * 10.0).to_radians();
                let a1 = ((i + 1) as f32 * 10.0).to_radians();
                let q0 = egui::pos2(c.x + r * a0.cos(), c.y - r * a0.sin());
                let q1 = egui::pos2(c.x + r * a1.cos(), c.y - r * a1.sin());
                let (fill, edge) = if active {
                    (active_fill, active_edge)
                } else {
                    (blocked_fill, blocked_edge)
                };
                p.add(egui::Shape::convex_polygon(
                    vec![c, q0, q1],
                    fill,
                    egui::Stroke::NONE,
                ));
                p.line_segment([q0, q1], edge);
            }

            // 10-degree wedge dividers (stronger every 30 degrees)
            for i in 0..36 {
                let a = (i as f32 * 10.0).to_radians();
                let outer = egui::pos2(c.x + r * a.cos(), c.y - r * a.sin());
                let stroke = if i % 3 == 0 {
                    egui::Stroke::new(1.2_f32, Color32::from_rgba_unmultiplied(220, 220, 220, 95))
                } else {
                    egui::Stroke::new(0.6_f32, Color32::from_rgba_unmultiplied(200, 200, 200, 35))
                };
                p.line_segment([c, outer], stroke);
            }

            // Highlight hovered 10-degree wedge
            if let Some(hi) = hovered_idx {
                let a0 = (hi as f32 * 10.0).to_radians();
                let a1 = ((hi + 1) as f32 * 10.0).to_radians();
                let q0 = egui::pos2(c.x + r * a0.cos(), c.y - r * a0.sin());
                let q1 = egui::pos2(c.x + r * a1.cos(), c.y - r * a1.sin());
                p.add(egui::Shape::convex_polygon(
                    vec![c, q0, q1],
                    Color32::from_rgba_unmultiplied(255, 255, 255, 55),
                    egui::Stroke::new(2.0_f32, Color32::from_rgb(255, 235, 120)),
                ));
            }

            p.circle_stroke(c, r, egui::Stroke::new(1.5_f32, Color32::from_gray(180)));
            let label_font = egui::FontId::proportional(13.5);
            let label_col = Color32::from_gray(235);
            p.text(egui::pos2(c.x, c.y - r - 16.0), egui::Align2::CENTER_CENTER, "BACK", label_font.clone(), label_col);
            p.text(egui::pos2(c.x, c.y + r + 16.0), egui::Align2::CENTER_CENTER, "FRONT", label_font.clone(), label_col);
            p.text(egui::pos2(c.x - r - 28.0, c.y), egui::Align2::CENTER_CENTER, "LEFT", label_font.clone(), label_col);
            p.text(egui::pos2(c.x + r + 28.0, c.y), egui::Align2::CENTER_CENTER, "RIGHT", label_font, label_col);
            p.circle_filled(c, 7.5, Color32::from_rgb(245, 195, 70));
            p.circle_stroke(c, 7.5, egui::Stroke::new(1.5_f32, Color32::from_gray(35)));

            ui.add_space(8.0);
            ui.vertical(|ui| {
                let active_deg = self.duct_sectors.iter().filter(|&&b| b).count() * 10;
                let blocked_deg = 360 - active_deg;
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(format!("Airflow: {active_deg}°"))
                            .size(14.0)
                            .strong()
                            .color(Color32::from_rgb(95, 235, 160)),
                    );
                    ui.label(RichText::new("|").size(14.0));
                    ui.label(
                        RichText::new(format!("Blocked: {blocked_deg}°"))
                            .size(14.0)
                            .strong()
                            .color(Color32::from_rgb(245, 115, 115)),
                    );
                });
                ui.add_space(6.0);

                ui.label(RichText::new("Left-click brush:").size(13.5).strong());
                ui.horizontal(|ui| {
                    ui.selectable_value(
                        &mut self.duct_paint_active,
                        false,
                        RichText::new("Exclude / Dead Zone (Red)").size(13.0),
                    );
                    ui.selectable_value(
                        &mut self.duct_paint_active,
                        true,
                        RichText::new("Paint Airflow (Green)").size(13.0),
                    );
                });
                ui.add_space(8.0);

                let text_col = Color32::from_gray(225);
                ui.label(
                    RichText::new("• Green = active duct airflow")
                        .size(13.0)
                        .color(text_col),
                );
                ui.label(
                    RichText::new("• Red = blocked / dead zone (e.g. probe cutout)")
                        .size(13.0)
                        .color(text_col),
                );
                ui.label(
                    RichText::new("• Left-drag applies brush; right-drag does opposite")
                        .size(13.0)
                        .color(text_col),
                );
                ui.label(
                    RichText::new("• Each wedge is 10° — click Apply below to save")
                        .size(13.0)
                        .color(text_col),
                );

                if let Some(hi) = hovered_idx {
                    let a0 = hi * 10;
                    let a1 = a0 + 10;
                    ui.add_space(4.0);
                    ui.label(
                        RichText::new(format!("Pointer: {a0}°–{a1}°"))
                            .size(13.0)
                            .strong()
                            .color(Color32::from_rgb(255, 230, 120)),
                    );
                }

                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    if ui.button("Reset Preset").on_hover_text("Restore the 36-sector nozzle airflow map to the selected duct preset.").clicked() {
                        self.sync_sectors_from_preset();
                    }
                    if ui.button("Fill 360°").on_hover_text("Mark all 36 sectors (full 360 degrees) as cooled around the nozzle.").clicked() {
                        self.duct_sectors = [true; 36];
                    }
                    if ui.button("Clear All").on_hover_text("Clear every sector so you can paint only the exact angles where your duct blows.").clicked() {
                        self.duct_sectors = [false; 36];
                    }
                });
            });
        });

        let hotend = HotendTrait {
            melt_zone_mm: self.melt_zone_mm,
            heater_watts: self.heater_watts,
            nozzle_material: self.nozzle_material.clone(),
            thermal_mass_j_per_k: 12.0,
            max_temp_c: 300.0,
        };
        let ext = ExtruderTrait {
            topology: self.topology.clone(),
            gear_ratio: self.gear_ratio,
            filament_path_mm: self.filament_path_mm,
            max_push_force_n: 55.0,
        };
        let motion = MotionTrait {
            moving_mass_g: self.moving_mass_g,
            leadscrew_pitch_mm: (self.leadscrew_pitch_mm > 0.0).then_some(self.leadscrew_pitch_mm),
            shaper_type_x: self.shaper_type_x.clone(),
            shaper_type_y: self.shaper_type_y.clone(),
            shaper_freq_x_hz: (self.shaper_freq_x_hz > 0.0).then_some(self.shaper_freq_x_hz),
            shaper_freq_y_hz: (self.shaper_freq_y_hz > 0.0).then_some(self.shaper_freq_y_hz),
            avoid_speed_bands: self.avoid_speed_bands.clone(),
        };
        let cooling = CoolingTrait {
            blower_type: self.blower_type.clone(),
            spinup_ms: self.spinup_ms,
            spindown_ms: 500,
            min_pwm_pct: self.min_pwm_pct,
            max_cfm: self.max_cfm,
            duct_angles_deg: match self.duct_mode {
                1 => vec![self.duct_angle_deg],
                2 => vec![self.duct_angle_deg, (self.duct_angle_deg + 180.0) % 360.0],
                _ => Vec::new(),
            },
            duct_spread_deg: self.duct_spread_deg,
            duct_arcs_deg: self.sectors_to_arcs(),
        };

        let melt = estimate_melt_capacity(&hotend, &PolymerThermalProps::pla(210.0));
        let ext_dyn = estimate_extruder_dynamics(&ext);
        let mot_lim = estimate_motion_limits(&motion);
        let cool_dyn = estimate_cooling_dynamics(&cooling);

        ui.add_space(6.0);
        ui.label(
            RichText::new(format!(
                "Predicted: {:.1} mm3/s steady ({:.1} burst) | Accel {:.0} mm/s2 | PA {:.3} | Retract {:.1} mm | Fan lead {:.2}s",
                melt.steady_flow_mm3_s,
                melt.burst_flow_mm3_s,
                mot_lim.recommended_accel_mm_s2,
                ext_dyn.suggested_pa,
                ext_dyn.suggested_retract_mm,
                cool_dyn.pre_trigger_lead_s,
            ))
            .strong(),
        );

        ui.add_space(4.0);
        ui.horizontal(|ui| {
            if ui
                .button("Save Duct & Cooling Only")
                .on_hover_text("Save only [traits.cooling] (blower type, CFM, spin-up, min PWM, and duct arcs) without changing calibrated flow, retract, or acceleration limits.")
                .clicked()
            {
                match self.apply_cooling_to_toml(toml_path) {
                    Ok(()) => updated = true,
                    Err(e) => self.error_msg = Some(e),
                }
            }
            if ui
                .button("Save Motion & Shaper Only")
                .on_hover_text("Save only [traits.motion] (moving mass, leadscrew pitch, and input-shaper frequencies/types) without changing calibrated flow, retract, or cooling limits.")
                .clicked()
            {
                match self.apply_motion_to_toml(toml_path) {
                    Ok(()) => updated = true,
                    Err(e) => self.error_msg = Some(e),
                }
            }
            if ui
                .button("Save Hotend & Extruder Only")
                .on_hover_text("Save only [traits.hotend] and [traits.extruder] without changing calibrated flow, retract, cooling, or motion limits.")
                .clicked()
            {
                match self.apply_hotend_extruder_to_toml(toml_path) {
                    Ok(()) => updated = true,
                    Err(e) => self.error_msg = Some(e),
                }
            }
            if ui
                .button("Apply Physics Baselines to Profile")
                .on_hover_text("Compute safe melt flow, motion, and cooling baselines from your hardware and write them to the printer profile.")
                .clicked()
            {
                match self.apply_to_toml(toml_path) {
                    Ok(()) => updated = true,
                    Err(e) => self.error_msg = Some(e),
                }
            }
        });

        if let Some(msg) = &self.status_msg {
            ui.label(RichText::new(msg).color(Color32::from_rgb(100, 210, 120)));
        }
        if let Some(err) = &self.error_msg {
            ui.label(RichText::new(err).color(Color32::from_rgb(235, 95, 95)));
        }

        updated
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn seeding_from_cpap_profile_without_traits_selects_cpap_esc_and_resets_across_machines() {
        let mut cpap_profile: MachineProfile =
            toml::from_str(include_str!("../../../../configs/bearpole.toml")).unwrap();
        cpap_profile.traits = None;
        let axial_profile: MachineProfile =
            toml::from_str(include_str!("../../../../configs/3dls.toml")).unwrap();

        let mut wizard = ModWizardState {
            melt_zone_mm: 99.0,
            moving_mass_g: 999.0,
            ..Default::default()
        };
        wizard.seed_from_profile(&cpap_profile);
        assert_eq!(wizard.blower_type, BlowerType::CpapEsc);
        assert!((wizard.max_cfm - 14.0).abs() < 1e-6);
        assert_eq!(wizard.spinup_ms, 650);
        assert!((wizard.min_pwm_pct - 12.0).abs() < 1e-6);
        assert!((wizard.melt_zone_mm - 15.0).abs() < 1e-6);

        wizard.seed_from_profile(&axial_profile);
        assert_eq!(wizard.blower_type, BlowerType::Axial);
        assert!((wizard.max_cfm - 3.0).abs() < 1e-6);
        assert_eq!(wizard.spinup_ms, 350);
        assert!((wizard.min_pwm_pct - 0.0).abs() < 1e-6);
    }

    #[test]
    fn apply_cooling_to_toml_preserves_calibrated_extruder_and_motion_limits() {
        let dir =
            std::env::temp_dir().join(format!("slicebear-mod-wizard-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("bearpole.toml");
        let base_text = include_str!("../../../../configs/bearpole.toml");
        fs::write(&path, base_text).unwrap();

        let mut wizard = ModWizardState {
            blower_type: BlowerType::CpapEsc,
            max_cfm: 14.0,
            spinup_ms: 650,
            min_pwm_pct: 12.0,
            duct_sectors: [true; 36],
            ..Default::default()
        };
        wizard.duct_sectors[26] = false;
        wizard.duct_sectors[27] = false;

        let before = slicebear_core::config::load_machine(&path).unwrap();
        wizard.apply_cooling_to_toml(&path).unwrap();
        let after = slicebear_core::config::load_machine(&path).unwrap();

        assert_eq!(after.motion.max_accel_mm_s2, before.motion.max_accel_mm_s2);
        assert_eq!(
            after.extruder.max_volumetric_flow_mm3_s,
            before.extruder.max_volumetric_flow_mm3_s
        );
        assert_eq!(
            after.extruder.base_retract_mm,
            before.extruder.base_retract_mm
        );
        let cooling = after.traits.as_ref().unwrap().cooling.as_ref().unwrap();
        assert_eq!(cooling.blower_type, BlowerType::CpapEsc);
        assert!((cooling.max_cfm - 14.0).abs() < 1e-6);
        assert_eq!(cooling.spinup_ms, 650);
        assert!((cooling.min_pwm_pct - 12.0).abs() < 1e-6);
        assert_eq!(cooling.duct_arcs_deg, vec![[280.0, 620.0]]);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn apply_motion_to_toml_preserves_calibrated_cooling_and_extruder() {
        let dir = std::env::temp_dir().join(format!(
            "slicebear-mod-wizard-motion-test-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("bearpole.toml");
        fs::write(&path, include_str!("../../../../configs/bearpole.toml")).unwrap();

        let before = slicebear_core::config::load_machine(&path).unwrap();
        let mut wizard = ModWizardState {
            moving_mass_g: 340.0,
            shaper_type_x: Some("2hump_ei".to_string()),
            shaper_type_y: Some("2hump_ei".to_string()),
            shaper_freq_x_hz: 39.6,
            shaper_freq_y_hz: 39.2,
            ..Default::default()
        };
        wizard.apply_motion_to_toml(&path).unwrap();
        let after = slicebear_core::config::load_machine(&path).unwrap();

        assert_eq!(
            after.extruder.max_volumetric_flow_mm3_s,
            before.extruder.max_volumetric_flow_mm3_s
        );
        assert_eq!(
            after.extruder.base_retract_mm,
            before.extruder.base_retract_mm
        );
        assert_eq!(
            after.traits.as_ref().unwrap().cooling,
            before.traits.as_ref().unwrap().cooling
        );
        let motion = after.traits.as_ref().unwrap().motion.as_ref().unwrap();
        assert!((motion.moving_mass_g - 340.0).abs() < 1e-6);
        assert_eq!(motion.shaper_type_x.as_deref(), Some("2hump_ei"));
        assert_eq!(motion.shaper_freq_x_hz, Some(39.6));
        assert_eq!(motion.shaper_freq_y_hz, Some(39.2));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn apply_hotend_extruder_and_vfa_bands_preserve_unrelated_limits() {
        let dir = std::env::temp_dir().join(format!(
            "slicebear-mod-wizard-hotend-test-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("bearpole.toml");
        fs::write(&path, include_str!("../../../../configs/bearpole.toml")).unwrap();

        let before = slicebear_core::config::load_machine(&path).unwrap();
        let mut wizard = ModWizardState {
            melt_zone_mm: 23.0,
            heater_watts: 60.0,
            nozzle_material: NozzleMaterial::Copper,
            topology: DriveTopology::DirectDrive,
            gear_ratio: 7.0,
            filament_path_mm: 32.0,
            avoid_speed_bands: vec![[65.0, 85.0]],
            ..Default::default()
        };
        wizard.apply_hotend_extruder_to_toml(&path).unwrap();
        wizard.apply_motion_to_toml(&path).unwrap();
        let after = slicebear_core::config::load_machine(&path).unwrap();

        assert_eq!(
            after.extruder.max_volumetric_flow_mm3_s,
            before.extruder.max_volumetric_flow_mm3_s
        );
        assert_eq!(
            after.traits.as_ref().unwrap().cooling,
            before.traits.as_ref().unwrap().cooling
        );
        let hotend = after.traits.as_ref().unwrap().hotend.as_ref().unwrap();
        assert!((hotend.melt_zone_mm - 23.0).abs() < 1e-6);
        assert_eq!(hotend.nozzle_material, NozzleMaterial::Copper);
        let motion = after.traits.as_ref().unwrap().motion.as_ref().unwrap();
        assert_eq!(motion.avoid_speed_bands, vec![[65.0, 85.0]]);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn apply_to_toml_preserves_vfa_bands_and_shaper_types() {
        let dir = std::env::temp_dir().join(format!(
            "slicebear-mod-wizard-apply-all-test-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("bearpole.toml");
        fs::write(&path, include_str!("../../../../configs/bearpole.toml")).unwrap();

        let mut wizard = ModWizardState {
            moving_mass_g: 340.0,
            shaper_type_x: Some("2hump_ei".to_string()),
            shaper_type_y: Some("2hump_ei".to_string()),
            shaper_freq_x_hz: 39.6,
            shaper_freq_y_hz: 39.2,
            avoid_speed_bands: vec![[70.0, 88.0]],
            ..Default::default()
        };
        wizard.apply_to_toml(&path).unwrap();
        let after = slicebear_core::config::load_machine(&path).unwrap();
        let motion = after.traits.as_ref().unwrap().motion.as_ref().unwrap();
        assert_eq!(motion.shaper_type_x.as_deref(), Some("2hump_ei"));
        assert_eq!(motion.shaper_type_y.as_deref(), Some("2hump_ei"));
        assert_eq!(motion.avoid_speed_bands, vec![[70.0, 88.0]]);

        let _ = fs::remove_dir_all(&dir);
    }
}
