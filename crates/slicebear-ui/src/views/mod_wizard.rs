//! Section 10.4: Mod & Custom Hardware Wizard UI.

use std::fs;
use std::path::Path;

use eframe::egui::{self, Color32, RichText};
use slicebear_core::config::{upsert_toml_key, MachineProfile};
use slicebear_core::physics::{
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
    pub melt_zone_mm: f64,
    pub heater_watts: f64,
    pub nozzle_material: NozzleMaterial,
    pub topology: DriveTopology,
    pub gear_ratio: f64,
    pub filament_path_mm: f64,
    pub moving_mass_g: f64,
    pub leadscrew_pitch_mm: f64,
    pub shaper_freq_hz: f64,
    pub blower_type: BlowerType,
    pub spinup_ms: u32,
    pub min_pwm_pct: f64,
    pub max_cfm: f64,
    pub duct_mode: u8, // 0=360 ring, 1=single, 2=dual opposing
    pub duct_angle_deg: f64,
    pub duct_spread_deg: f64,
    pub status_msg: Option<String>,
    pub error_msg: Option<String>,
}

impl Default for ModWizardState {
    fn default() -> Self {
        Self {
            seeded_machine: String::new(),
            melt_zone_mm: 15.0,
            heater_watts: 50.0,
            nozzle_material: NozzleMaterial::Brass,
            topology: DriveTopology::DirectDrive,
            gear_ratio: 3.5,
            filament_path_mm: 40.0,
            moving_mass_g: 250.0,
            leadscrew_pitch_mm: 0.0,
            shaper_freq_hz: 45.0,
            blower_type: BlowerType::Radial5015,
            spinup_ms: 350,
            min_pwm_pct: 15.0,
            max_cfm: 4.5,
            duct_mode: 0,
            duct_angle_deg: 270.0,
            duct_spread_deg: 65.0,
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
        self.seeded_machine = profile.machine.id.clone();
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
                self.shaper_freq_hz = m.shaper_freq_x_hz.or(m.shaper_freq_y_hz).unwrap_or(45.0);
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
            }
        }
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
            shaper_freq_x_hz: (self.shaper_freq_hz > 0.0).then_some(self.shaper_freq_hz),
            shaper_freq_y_hz: (self.shaper_freq_hz > 0.0).then_some(self.shaper_freq_hz),
            avoid_speed_bands: Vec::new(),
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
        text = upsert_toml_key(&text, "traits.cooling", "blower_type", blower_str);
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
        text = upsert_toml_key(&text, "traits.cooling", "duct_angles_deg", &angles_toml);
        text = upsert_toml_key(
            &text,
            "traits.cooling",
            "duct_spread_deg",
            &format!("{:.1}", self.duct_spread_deg),
        );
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
                ui.label("Melt zone (mm):");
                ui.add(
                    egui::DragValue::new(&mut self.melt_zone_mm)
                        .speed(0.5)
                        .range(8.0..=35.0),
                );
                ui.end_row();

                ui.label("Heater power (W):");
                ui.add(
                    egui::DragValue::new(&mut self.heater_watts)
                        .speed(1.0)
                        .range(20.0..=120.0),
                );
                ui.end_row();

                ui.label("Filament path (mm):");
                ui.add(
                    egui::DragValue::new(&mut self.filament_path_mm)
                        .speed(2.0)
                        .range(15.0..=700.0),
                );
                ui.end_row();

                ui.label("Moving mass (g):");
                ui.add(
                    egui::DragValue::new(&mut self.moving_mass_g)
                        .speed(5.0)
                        .range(60.0..=1200.0),
                );
                ui.end_row();

                ui.label("Shaper freq (Hz):");
                ui.add(
                    egui::DragValue::new(&mut self.shaper_freq_hz)
                        .speed(0.5)
                        .range(0.0..=120.0),
                );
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
                    });
                ui.end_row();

                ui.label("Max airflow (CFM):");
                ui.add(
                    egui::DragValue::new(&mut self.max_cfm)
                        .speed(0.5)
                        .range(1.0..=30.0),
                );
                ui.end_row();

                ui.label("Blower spinup (ms):");
                ui.add(
                    egui::DragValue::new(&mut self.spinup_ms)
                        .speed(10)
                        .range(50..=1500),
                );
                ui.end_row();

                ui.label("Duct layout:");
                ui.horizontal(|ui| {
                    ui.selectable_value(&mut self.duct_mode, 0, "360 Ring");
                    ui.selectable_value(&mut self.duct_mode, 1, "Single");
                    ui.selectable_value(&mut self.duct_mode, 2, "Dual");
                });
                ui.end_row();

                if self.duct_mode > 0 {
                    ui.label("Duct angle (deg):");
                    ui.add(
                        egui::DragValue::new(&mut self.duct_angle_deg)
                            .speed(5.0)
                            .range(0.0..=359.0)
                            .suffix("°"),
                    );
                    ui.end_row();

                    ui.label("Cone spread (deg):");
                    ui.add(
                        egui::DragValue::new(&mut self.duct_spread_deg)
                            .speed(2.0)
                            .range(20.0..=150.0)
                            .suffix("°"),
                    );
                    ui.end_row();
                }
            });

        // Live 2D nozzle airflow preview (click or drag to aim duct)
        let (rect, resp) =
            ui.allocate_exact_size(egui::vec2(110.0, 110.0), egui::Sense::click_and_drag());
        let p = ui.painter();
        let c = rect.center();
        let r = 40.0_f32;
        if self.duct_mode > 0 && (resp.clicked() || resp.dragged()) {
            if let Some(pos) = resp.interact_pointer_pos() {
                let v = pos - c;
                if v.length_sq() > 4.0 {
                    self.duct_angle_deg =
                        (-v.y).atan2(v.x).to_degrees().rem_euclid(360.0).round() as f64;
                }
            }
        }
        p.circle_stroke(c, r, egui::Stroke::new(1.0_f32, Color32::from_gray(90)));
        let label_font = egui::FontId::proportional(9.5);
        let label_col = Color32::from_gray(150);
        p.text(egui::pos2(c.x, c.y - r - 7.0), egui::Align2::CENTER_CENTER, "B", label_font.clone(), label_col);
        p.text(egui::pos2(c.x, c.y + r + 7.0), egui::Align2::CENTER_CENTER, "F", label_font.clone(), label_col);
        p.text(egui::pos2(c.x - r - 7.0, c.y), egui::Align2::CENTER_CENTER, "L", label_font.clone(), label_col);
        p.text(egui::pos2(c.x + r + 7.0, c.y), egui::Align2::CENTER_CENTER, "R", label_font, label_col);
        if self.duct_mode == 0 {
            p.circle_filled(
                c,
                r - 2.0,
                Color32::from_rgba_unmultiplied(70, 200, 140, 65),
            );
        } else {
            let angles: Vec<f64> = if self.duct_mode == 1 {
                vec![self.duct_angle_deg]
            } else {
                vec![self.duct_angle_deg, (self.duct_angle_deg + 180.0) % 360.0]
            };
            let fill = Color32::from_rgba_unmultiplied(70, 200, 140, 65);
            for deg in angles {
                let rad = (deg as f32).to_radians();
                let spread = (self.duct_spread_deg as f32).to_radians();
                let a1 = rad - spread;
                let a2 = rad + spread;
                let steps = 12;
                for i in 0..steps {
                    let t0 = a1 + (a2 - a1) * (i as f32 / steps as f32);
                    let t1 = a1 + (a2 - a1) * ((i + 1) as f32 / steps as f32);
                    let q0 = egui::pos2(c.x + r * t0.cos(), c.y - r * t0.sin());
                    let q1 = egui::pos2(c.x + r * t1.cos(), c.y - r * t1.sin());
                    p.add(egui::Shape::convex_polygon(
                        vec![c, q0, q1],
                        fill,
                        egui::Stroke::NONE,
                    ));
                }
                let p1 = egui::pos2(c.x + r * a1.cos(), c.y - r * a1.sin());
                let p2 = egui::pos2(c.x + r * a2.cos(), c.y - r * a2.sin());
                p.line_segment(
                    [c, p1],
                    egui::Stroke::new(1.5_f32, Color32::from_rgb(70, 210, 140)),
                );
                p.line_segment(
                    [c, p2],
                    egui::Stroke::new(1.5_f32, Color32::from_rgb(70, 210, 140)),
                );
                let mid = egui::pos2(c.x + r * rad.cos(), c.y - r * rad.sin());
                p.line_segment(
                    [mid, c],
                    egui::Stroke::new(2.0_f32, Color32::from_rgb(90, 230, 160)),
                );
            }
        }
        p.circle_filled(c, 4.0, Color32::from_rgb(240, 190, 70));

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
            shaper_freq_x_hz: (self.shaper_freq_hz > 0.0).then_some(self.shaper_freq_hz),
            shaper_freq_y_hz: (self.shaper_freq_hz > 0.0).then_some(self.shaper_freq_hz),
            avoid_speed_bands: Vec::new(),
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
        if ui.button("Apply Physics Baselines to Profile").clicked() {
            match self.apply_to_toml(toml_path) {
                Ok(()) => updated = true,
                Err(e) => self.error_msg = Some(e),
            }
        }

        if let Some(msg) = &self.status_msg {
            ui.label(RichText::new(msg).color(Color32::from_rgb(100, 210, 120)));
        }
        if let Some(err) = &self.error_msg {
            ui.label(RichText::new(err).color(Color32::from_rgb(235, 95, 95)));
        }

        updated
    }
}
