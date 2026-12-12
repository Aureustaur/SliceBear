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
            status_msg: None,
            error_msg: None,
        }
    }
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
        fs::write(toml_path, text)
            .map_err(|e| format!("Failed to write {}: {e}", toml_path.display()))?;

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
                ui.add(egui::DragValue::new(&mut self.melt_zone_mm).speed(0.5).range(8.0..=35.0));
                ui.end_row();

                ui.label("Heater power (W):");
                ui.add(egui::DragValue::new(&mut self.heater_watts).speed(1.0).range(20.0..=120.0));
                ui.end_row();

                ui.label("Filament path (mm):");
                ui.add(egui::DragValue::new(&mut self.filament_path_mm).speed(2.0).range(15.0..=700.0));
                ui.end_row();

                ui.label("Moving mass (g):");
                ui.add(egui::DragValue::new(&mut self.moving_mass_g).speed(5.0).range(60.0..=1200.0));
                ui.end_row();

                ui.label("Shaper freq (Hz):");
                ui.add(egui::DragValue::new(&mut self.shaper_freq_hz).speed(0.5).range(0.0..=120.0));
                ui.end_row();

                ui.label("Blower spinup (ms):");
                ui.add(egui::DragValue::new(&mut self.spinup_ms).speed(10).range(50..=1500));
                ui.end_row();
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
