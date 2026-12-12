//! Print, filament and printer settings pages for the desktop app.

use super::*;
use crate::pages::{
    infill_pattern_label, sanitize_profile_id, save_filament_edits, save_print_edits_to_machine,
    save_printer_edits, section_card, Stage5Settings,
};

impl SliceBearApp {
    pub(super) fn print_settings_page(&mut self, ctx: &egui::Context) {
        egui::CentralPanel::default().show(ctx, |ui| {
            let palette = UiPalette::from_visuals(ui.visuals());
            ui.horizontal(|ui| {
                ui.heading("Print Settings");
                let machine_name = self
                    .catalog
                    .as_ref()
                    .map(|c| c.machine_name(&self.machine_id).to_string())
                    .unwrap_or_else(|| self.machine_id.clone());
                ui.label(
                    RichText::new(format!("{machine_name}  |  {}", preset_label(self.preset)))
                        .color(palette.muted_text),
                );
                if self.print_edits.dirty {
                    ui.label(RichText::new("* unsaved changes").color(palette.warn_text));
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.button("Revert").clicked() {
                        self.sync_edits_from_catalog();
                        self.mark_settings_stale();
                        self.set_notice(Notice::Info("Reverted print settings".to_string()));
                    }
                    if ui
                        .add(
                            egui::Button::new(
                                RichText::new("Save to profile")
                                    .strong()
                                    .color(Color32::WHITE),
                            )
                            .fill(palette.primary_fill),
                        )
                        .clicked()
                    {
                        match save_print_edits_to_machine(
                            &self.config_dir,
                            &self.machine_id,
                            &self.print_edits,
                            self.adaptive,
                            self.supports,
                            &Stage5Settings {
                                wall_ordering: &self.wall_ordering,
                                perimeter_engine: &self.perimeter_engine,
                                reverse_on_odd_overhangs: self.reverse_on_odd_overhangs,
                                scarf_seams: self.scarf_seams,
                                seam_position: &self.seam_position,
                                scarf_length_mm: self.scarf_length_mm,
                                scarf_steps: self.scarf_steps,
                            },
                        ) {
                            Ok(()) => {
                                self.reload_catalog();
                                self.sync_edits_from_catalog();
                                self.set_notice(Notice::Info(format!(
                                    "Saved print settings to {}.toml",
                                    self.machine_id
                                )));
                            }
                            Err(error) => self.set_notice(Notice::Error(error)),
                        }
                    }
                });
            });
            ui.separator();
            ui.add_space(6.0);
            let mut changed = false;
            egui::ScrollArea::vertical()
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    section_card(ui, palette, "Layers & Perimeters", |ui| {
                        changed |= ui
                            .add(
                                egui::Slider::new(
                                    &mut self.print_edits.layer_height_mm,
                                    0.08..=0.32,
                                )
                                .step_by(0.01)
                                .suffix(" mm")
                                .text("Layer height"),
                            )
                            .changed();
                        changed |= ui
                            .checkbox(&mut self.adaptive, "Adaptive layer height")
                            .changed();
                        changed |= ui
                            .add(
                                egui::Slider::new(&mut self.print_edits.perimeters, 1..=8)
                                    .text("Perimeters (walls)"),
                            )
                            .changed();
                        changed |= ui
                            .add(
                                egui::Slider::new(&mut self.print_edits.top_solid_layers, 0..=12)
                                    .text("Top solid layers"),
                            )
                            .changed();
                        changed |= ui
                            .add(
                                egui::Slider::new(
                                    &mut self.print_edits.bottom_solid_layers,
                                    0..=12,
                                )
                                .text("Bottom solid layers"),
                            )
                            .changed();
                        let prev_wall = self.wall_ordering.clone();
                        egui::ComboBox::from_id_salt("ps-wall-ordering")
                            .selected_text(match self.wall_ordering.as_str() {
                                "outer_inner" => "Outer to inner",
                                "inner_outer_inner" => "Inner, outer, middle walls",
                                _ => "Inner to outer",
                            })
                            .show_ui(ui, |ui| {
                                ui.selectable_value(
                                    &mut self.wall_ordering,
                                    "inner_outer".to_string(),
                                    "Inner to outer",
                                );
                                ui.selectable_value(
                                    &mut self.wall_ordering,
                                    "outer_inner".to_string(),
                                    "Outer to inner",
                                );
                                ui.selectable_value(
                                    &mut self.wall_ordering,
                                    "inner_outer_inner".to_string(),
                                    "Inner, outer, middle walls",
                                );
                            });
                        if self.wall_ordering != prev_wall {
                            changed = true;
                        }
                        let prev_eng = self.perimeter_engine.clone();
                        egui::ComboBox::from_id_salt("ps-perimeter-engine")
                            .selected_text(if self.perimeter_engine == "arachne" {
                                "Arachne (variable thin walls)"
                            } else {
                                "Classic"
                            })
                            .show_ui(ui, |ui| {
                                ui.selectable_value(
                                    &mut self.perimeter_engine,
                                    "classic".to_string(),
                                    "Classic",
                                );
                                ui.selectable_value(
                                    &mut self.perimeter_engine,
                                    "arachne".to_string(),
                                    "Arachne (variable thin walls)",
                                );
                            });
                        if self.perimeter_engine != prev_eng {
                            changed = true;
                        }
                        changed |= ui
                            .checkbox(
                                &mut self.reverse_on_odd_overhangs,
                                "Reverse odd-layer overhang walls",
                            )
                            .changed();
                        changed |= ui
                            .checkbox(
                                &mut self.print_edits.overhang_cooling,
                                "CPAP overhang fan boost",
                            )
                            .changed();
                    });

                    section_card(ui, palette, "Infill", |ui| {
                        changed |= ui
                            .add(
                                egui::Slider::new(
                                    &mut self.print_edits.infill_density_pct,
                                    0.0..=100.0,
                                )
                                .fixed_decimals(0)
                                .suffix("%")
                                .text("Fill density"),
                            )
                            .changed();
                        let prev_pat = self.print_edits.infill_pattern;
                        egui::ComboBox::from_id_salt("ps-infill-pattern")
                            .selected_text(infill_pattern_label(self.print_edits.infill_pattern))
                            .show_ui(ui, |ui| {
                                for pat in [
                                    slicebear_core::InfillPattern::Auto,
                                    slicebear_core::InfillPattern::Rectilinear,
                                    slicebear_core::InfillPattern::Grid,
                                    slicebear_core::InfillPattern::CrossHatch,
                                    slicebear_core::InfillPattern::Gyroid,
                                    slicebear_core::InfillPattern::AdaptiveCubic,
                                    slicebear_core::InfillPattern::Lightning,
                                ] {
                                    ui.selectable_value(
                                        &mut self.print_edits.infill_pattern,
                                        pat,
                                        infill_pattern_label(pat),
                                    );
                                }
                            });
                        if self.print_edits.infill_pattern != prev_pat {
                            changed = true;
                        }
                        changed |= ui
                            .add(
                                egui::Slider::new(
                                    &mut self.print_edits.infill_overlap_pct,
                                    0.0..=50.0,
                                )
                                .fixed_decimals(0)
                                .suffix("%")
                                .text("Infill / perimeter overlap"),
                            )
                            .changed();
                        changed |= ui
                            .checkbox(
                                &mut self.print_edits.ironing,
                                "Iron top surfaces (low flow)",
                            )
                            .changed();
                        changed |= ui
                            .checkbox(
                                &mut self.print_edits.sequential,
                                "Print one object at a time",
                            )
                            .on_hover_text(
                                "Each part prints fully before the next one. The machine's gantry clearance is checked first.",
                            )
                            .changed();
                    });

                    section_card(ui, palette, "Tree Supports", |ui| {
                        changed |= ui
                            .checkbox(&mut self.supports, "Generate organic tree supports")
                            .changed();
                        changed |= ui
                            .add(
                                egui::Slider::new(
                                    &mut self.print_edits.support_branch_spacing_mm,
                                    2.0..=15.0,
                                )
                                .suffix(" mm")
                                .text("Branch spacing"),
                            )
                            .changed();
                        changed |= ui
                            .add(
                                egui::Slider::new(
                                    &mut self.print_edits.support_trunk_diameter_mm,
                                    2.0..=12.0,
                                )
                                .suffix(" mm")
                                .text("Trunk diameter"),
                            )
                            .changed();
                        changed |= ui
                            .add(
                                egui::Slider::new(
                                    &mut self.print_edits.support_max_tip_drift_mm,
                                    0.0..=40.0,
                                )
                                .suffix(" mm")
                                .text("Max branch lean drift"),
                            )
                            .changed();
                        changed |= ui
                            .add(
                                egui::Slider::new(
                                    &mut self.print_edits.support_clearance_mm,
                                    0.1..=2.0,
                                )
                                .suffix(" mm")
                                .text("XY model clearance"),
                            )
                            .changed();
                        changed |= ui
                            .checkbox(
                                &mut self.print_edits.support_build_plate_only,
                                "Build plate only",
                            )
                            .changed();
                        changed |= ui
                            .add(
                                egui::Slider::new(
                                    &mut self.print_edits.support_min_overhang_area_mm2,
                                    0.0..=50.0,
                                )
                                .fixed_decimals(1)
                                .suffix(" mm2")
                                .text("Min overhang area (0 = all)"),
                            )
                            .changed();
                        changed |= ui
                            .add(
                                egui::Slider::new(
                                    &mut self.print_edits.critical_overhang_deg,
                                    10.0..=80.0,
                                )
                                .fixed_decimals(0)
                                .suffix(" deg")
                                .text("Overhang angle threshold"),
                            )
                            .changed();
                    });
                    section_card(ui, palette, "Speeds", |ui| {
                        if ui
                            .add(
                                egui::Slider::new(
                                    &mut self.print_edits.perimeter_mm_s,
                                    10.0..=400.0,
                                )
                                .fixed_decimals(0)
                                .suffix(" mm/s")
                                .text("Perimeters"),
                            )
                            .changed()
                        {
                            if self.print_edits.external_perimeter_mm_s
                                > self.print_edits.perimeter_mm_s
                            {
                                self.print_edits.external_perimeter_mm_s =
                                    self.print_edits.perimeter_mm_s;
                            }
                            changed = true;
                        }
                        let max_ext = self.print_edits.perimeter_mm_s.max(10.0);
                        changed |= ui
                            .add(
                                egui::Slider::new(
                                    &mut self.print_edits.external_perimeter_mm_s,
                                    10.0..=max_ext,
                                )
                                .fixed_decimals(0)
                                .suffix(" mm/s")
                                .text("External perimeters"),
                            )
                            .changed();
                        changed |= ui
                            .add(
                                egui::Slider::new(&mut self.print_edits.infill_mm_s, 10.0..=500.0)
                                    .fixed_decimals(0)
                                    .suffix(" mm/s")
                                    .text("Sparse infill"),
                            )
                            .changed();
                        changed |= ui
                            .add(
                                egui::Slider::new(
                                    &mut self.print_edits.solid_infill_mm_s,
                                    10.0..=400.0,
                                )
                                .fixed_decimals(0)
                                .suffix(" mm/s")
                                .text("Solid infill"),
                            )
                            .changed();
                        changed |= ui
                            .add(
                                egui::Slider::new(
                                    &mut self.print_edits.first_layer_mm_s,
                                    5.0..=150.0,
                                )
                                .fixed_decimals(0)
                                .suffix(" mm/s")
                                .text("First layer"),
                            )
                            .changed();
                        changed |= ui
                            .add(
                                egui::Slider::new(
                                    &mut self.print_edits.small_perimeter_radius_mm,
                                    0.0..=20.0,
                                )
                                .fixed_decimals(1)
                                .suffix(" mm")
                                .text("Small perimeter radius (0 = off)"),
                            )
                            .changed();
                        if self.print_edits.small_perimeter_radius_mm > 0.0 {
                            changed |= ui
                                .add(
                                    egui::Slider::new(
                                        &mut self.print_edits.small_perimeter_mm_s,
                                        5.0..=120.0,
                                    )
                                    .fixed_decimals(0)
                                    .suffix(" mm/s")
                                    .text("Small perimeter speed"),
                                )
                                .changed();
                        }
                        changed |= ui
                            .checkbox(
                                &mut self.print_edits.overhang_slowdown_enabled,
                                "Graduated overhang slowdown",
                            )
                            .changed();
                        if self.print_edits.overhang_slowdown_enabled {
                            for (label, val) in [
                                (
                                    "Overhang 10-25% speed",
                                    &mut self.print_edits.overhang_10_pct_mm_s,
                                ),
                                (
                                    "Overhang 25-50% speed",
                                    &mut self.print_edits.overhang_25_pct_mm_s,
                                ),
                                (
                                    "Overhang 50-75% speed",
                                    &mut self.print_edits.overhang_50_pct_mm_s,
                                ),
                                (
                                    "Overhang 75%+ speed",
                                    &mut self.print_edits.overhang_75_pct_mm_s,
                                ),
                            ] {
                                changed |= ui
                                    .add(
                                        egui::Slider::new(val, 5.0..=150.0)
                                            .fixed_decimals(0)
                                            .suffix(" mm/s")
                                            .text(label),
                                    )
                                    .changed();
                            }
                        }
                        changed |= ui
                            .add(
                                egui::Slider::new(
                                    &mut self.print_edits.elephant_foot_compensation_mm,
                                    0.0..=1.0,
                                )
                                .fixed_decimals(2)
                                .suffix(" mm")
                                .text("Elephant-foot compensation"),
                            )
                            .changed();
                        changed |= ui
                            .checkbox(
                                &mut self.print_edits.extra_perimeters_on_overhangs,
                                "Extra perimeters on overhangs",
                            )
                            .changed();
                    });
                    section_card(ui, palette, "Retraction", |ui| {
                        changed |= ui
                            .add(
                                egui::Slider::new(
                                    &mut self.print_edits.retract_speed_mm_s,
                                    5.0..=150.0,
                                )
                                .fixed_decimals(0)
                                .suffix(" mm/s")
                                .text("Retract speed"),
                            )
                            .changed();
                        changed |= ui
                            .add(
                                egui::Slider::new(
                                    &mut self.print_edits.retract_min_travel_mm,
                                    0.0..=10.0,
                                )
                                .fixed_decimals(1)
                                .suffix(" mm")
                                .text("Minimum travel for retract"),
                            )
                            .changed();
                        changed |= ui
                            .checkbox(
                                &mut self.print_edits.retract_on_crossing_only,
                                "Only retract when crossing perimeters",
                            )
                            .changed();
                    });

                    section_card(ui, palette, "Seams & Plate", |ui| {
                        changed |= ui
                            .checkbox(&mut self.scarf_seams, "Scarf seams (experimental)")
                            .changed();
                        let prev_seam = self.seam_position.clone();
                        egui::ComboBox::from_id_salt("ps-seam-pos")
                            .selected_text(match self.seam_position.as_str() {
                                "aligned" => "Aligned between layers",
                                "rear" => "Rear",
                                _ => "Nearest nozzle position",
                            })
                            .show_ui(ui, |ui| {
                                ui.selectable_value(
                                    &mut self.seam_position,
                                    "nearest".to_string(),
                                    "Nearest nozzle position",
                                );
                                ui.selectable_value(
                                    &mut self.seam_position,
                                    "aligned".to_string(),
                                    "Aligned between layers",
                                );
                                ui.selectable_value(
                                    &mut self.seam_position,
                                    "rear".to_string(),
                                    "Rear",
                                );
                            });
                        if self.seam_position != prev_seam {
                            changed = true;
                        }
                        if self.scarf_seams {
                            changed |= ui
                                .add(
                                    egui::Slider::new(&mut self.scarf_length_mm, 1.0..=30.0)
                                        .suffix(" mm")
                                        .text("Scarf length"),
                                )
                                .changed();
                            changed |= ui
                                .add(
                                    egui::Slider::new(&mut self.scarf_steps, 4..=64)
                                        .text("Scarf steps"),
                                )
                                .changed();
                        }
                        if ui
                            .add(
                                egui::Slider::new(&mut self.gap_mm, 0.0..=20.0)
                                    .suffix(" mm")
                                    .text("Auto-arrange part gap"),
                            )
                            .changed()
                        {
                            self.queue_repack(false);
                        }
                    });
                });
            if changed {
                self.print_edits.dirty = true;
                self.mark_settings_stale();
            }
        });
    }

    pub(super) fn filaments_page(&mut self, ctx: &egui::Context) {
        egui::CentralPanel::default().show(ctx, |ui| {
            let palette = UiPalette::from_visuals(ui.visuals());
            ui.horizontal(|ui| {
                ui.heading("Filaments");
                let mat_name = self
                    .catalog
                    .as_ref()
                    .map(|c| c.material_name(&self.material_id).to_string())
                    .unwrap_or_else(|| self.material_id.clone());
                ui.label(
                    RichText::new(format!("{mat_name} (on {})", self.machine_id))
                        .color(palette.muted_text),
                );
                if self.filament_edits.dirty {
                    ui.label(RichText::new("* unsaved changes").color(palette.warn_text));
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.button("Revert").clicked() {
                        self.sync_edits_from_catalog();
                        self.set_notice(Notice::Info("Reverted filament settings".to_string()));
                    }
                    if ui
                        .add(
                            egui::Button::new(
                                RichText::new("Save filament")
                                    .strong()
                                    .color(Color32::WHITE),
                            )
                            .fill(palette.primary_fill),
                        )
                        .clicked()
                    {
                        match save_filament_edits(
                            &self.config_dir,
                            &self.material_id,
                            &self.machine_id,
                            &self.filament_edits,
                        ) {
                            Ok(()) => {
                                self.reload_catalog();
                                self.sync_edits_from_catalog();
                                self.mark_settings_stale();
                                self.set_notice(Notice::Info(format!(
                                    "Saved {} to materials.toml",
                                    self.material_id
                                )));
                            }
                            Err(error) => self.set_notice(Notice::Error(error)),
                        }
                    }
                });
            });
            ui.separator();
            ui.add_space(6.0);
            let mut changed = false;
            egui::ScrollArea::vertical()
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    section_card(ui, palette, "Temperatures & Flow", |ui| {
                        changed |= ui
                            .add(
                                egui::Slider::new(
                                    &mut self.filament_edits.nozzle_temp_c,
                                    160..=320,
                                )
                                .suffix(" C")
                                .text("Nozzle temperature"),
                            )
                            .changed();
                        changed |= ui
                            .add(
                                egui::Slider::new(
                                    &mut self.filament_edits.first_layer_nozzle_temp_c,
                                    160..=320,
                                )
                                .suffix(" C")
                                .text("First layer nozzle"),
                            )
                            .changed();
                        changed |= ui
                            .add(
                                egui::Slider::new(&mut self.filament_edits.bed_temp_c, 0..=130)
                                    .suffix(" C")
                                    .text("Bed temperature"),
                            )
                            .changed();
                        changed |= ui
                            .add(
                                egui::Slider::new(
                                    &mut self.filament_edits.first_layer_bed_temp_c,
                                    0..=130,
                                )
                                .suffix(" C")
                                .text("First layer bed"),
                            )
                            .changed();
                        changed |= ui
                            .add(
                                egui::Slider::new(
                                    &mut self.filament_edits.max_volumetric_flow_mm3_s,
                                    2.0..=45.0,
                                )
                                .suffix(" mm3/s")
                                .text("Max volumetric flow"),
                            )
                            .changed();
                    });

                    section_card(ui, palette, "Cooling", |ui| {
                        changed |= ui
                            .add(
                                egui::Slider::new(&mut self.filament_edits.fan_min_pct, 0..=100)
                                    .suffix("%")
                                    .text("Min fan speed"),
                            )
                            .changed();
                        changed |= ui
                            .add(
                                egui::Slider::new(&mut self.filament_edits.fan_max_pct, 0..=100)
                                    .suffix("%")
                                    .text("Max fan speed"),
                            )
                            .changed();
                        changed |= ui
                            .add(
                                egui::Slider::new(&mut self.filament_edits.bridge_fan_pct, 0..=100)
                                    .suffix("%")
                                    .text("Bridge fan speed"),
                            )
                            .changed();
                        changed |= ui
                            .add(
                                egui::Slider::new(
                                    &mut self.filament_edits.disable_fan_first_layers,
                                    0..=10,
                                )
                                .text("Disable fan for first N layers"),
                            )
                            .changed();
                        changed |= ui
                            .add(
                                egui::Slider::new(
                                    &mut self.filament_edits.full_fan_speed_layer,
                                    0..=20,
                                )
                                .text("Full fan speed at layer"),
                            )
                            .changed();
                    });

                    section_card(
                        ui,
                        palette,
                        "Adhesion, Retraction & Support Interface",
                        |ui| {
                            changed |= ui
                                .add(
                                    egui::Slider::new(
                                        &mut self.filament_edits.retract_multiplier,
                                        0.2..=3.0,
                                    )
                                    .text("Retraction multiplier"),
                                )
                                .changed();
                            changed |= ui
                                .checkbox(
                                    &mut self.filament_edits.avoid_crossing_perimeters,
                                    "Avoid crossing perimeters",
                                )
                                .changed();
                            changed |= ui
                                .add(
                                    egui::Slider::new(
                                        &mut self.filament_edits.auto_brim_mm,
                                        0.0..=15.0,
                                    )
                                    .suffix(" mm")
                                    .text("Auto model brim"),
                                )
                                .changed();
                            changed |= ui
                                .add(
                                    egui::Slider::new(
                                        &mut self.filament_edits.first_layer_z_offset_mm,
                                        -0.2..=0.2,
                                    )
                                    .fixed_decimals(3)
                                    .suffix(" mm")
                                    .text("First layer Z offset"),
                                )
                                .changed();
                            changed |= ui
                                .checkbox(
                                    &mut self.filament_edits.use_retract_override,
                                    "Override retraction distance",
                                )
                                .changed();
                            if self.filament_edits.use_retract_override {
                                changed |= ui
                                    .add(
                                        egui::Slider::new(
                                            &mut self.filament_edits.retract_override_mm,
                                            0.0..=5.0,
                                        )
                                        .fixed_decimals(2)
                                        .suffix(" mm")
                                        .text("Retraction override"),
                                    )
                                    .changed();
                            }
                            changed |= ui
                                .checkbox(
                                    &mut self.filament_edits.use_linear_advance,
                                    "Emit Marlin Linear Advance (M900)",
                                )
                                .changed();
                            if self.filament_edits.use_linear_advance {
                                changed |= ui
                                    .add(
                                        egui::Slider::new(
                                            &mut self.filament_edits.linear_advance_k,
                                            0.0..=2.0,
                                        )
                                        .fixed_decimals(3)
                                        .text("Linear Advance K"),
                                    )
                                    .changed();
                            }
                            changed |= ui
                                .add(
                                    egui::Slider::new(
                                        &mut self.filament_edits.support_z_gap_mm,
                                        0.05..=0.60,
                                    )
                                    .suffix(" mm")
                                    .text("Support Z contact gap"),
                                )
                                .changed();
                            changed |= ui
                                .add(
                                    egui::Slider::new(
                                        &mut self.filament_edits.support_interface_layers,
                                        0..=6,
                                    )
                                    .text("Support interface layers"),
                                )
                                .changed();
                            changed |= ui
                                .add(
                                    egui::Slider::new(
                                        &mut self.filament_edits.support_interface_spacing_mm,
                                        0.2..=2.0,
                                    )
                                    .suffix(" mm")
                                    .text("Support interface spacing"),
                                )
                                .changed();
                        },
                    );
                });
            if changed {
                self.filament_edits.dirty = true;
            }
        });
    }

    pub(super) fn printers_page(&mut self, ctx: &egui::Context) {
        egui::CentralPanel::default().show(ctx, |ui| {
            let palette = UiPalette::from_visuals(ui.visuals());
            ui.horizontal(|ui| {
                ui.heading("Printers");
                ui.label(
                    RichText::new(format!(
                        "{} ({} / {})",
                        self.machine_id, self.printer_edits.kinematics, self.printer_edits.firmware
                    ))
                    .color(palette.muted_text),
                );
                if self.printer_edits.dirty {
                    ui.label(RichText::new("* unsaved changes").color(palette.warn_text));
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.button("Revert").clicked() {
                        self.sync_edits_from_catalog();
                        self.set_notice(Notice::Info("Reverted printer profile".to_string()));
                    }
                    if ui.button("Setup wizard...").clicked() {
                        self.wizard_open = true;
                    }
                    if ui.button("Save as new...").clicked() {
                        self.printer_edits.save_as_open = !self.printer_edits.save_as_open;
                    }
                    if ui
                        .add(
                            egui::Button::new(
                                RichText::new("Save printer").strong().color(Color32::WHITE),
                            )
                            .fill(palette.primary_fill),
                        )
                        .clicked()
                    {
                        match save_printer_edits(
                            &self.config_dir,
                            &self.machine_id,
                            &self.machine_id,
                            &self.printer_edits,
                        ) {
                            Ok(()) => {
                                self.reload_catalog();
                                self.sync_edits_from_catalog();
                                self.mark_settings_stale();
                                self.set_notice(Notice::Info(format!(
                                    "Saved {}.toml",
                                    self.machine_id
                                )));
                            }
                            Err(error) => self.set_notice(Notice::Error(error)),
                        }
                    }
                });
            });
            if self.printer_edits.save_as_open {
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    ui.label("New printer name:");
                    ui.text_edit_singleline(&mut self.printer_edits.save_as_name);
                    if ui.button("Create profile").clicked() {
                        let new_id = sanitize_profile_id(&self.printer_edits.save_as_name);
                        if new_id.is_empty() {
                            self.set_notice(Notice::Error(
                                "Enter a valid name for the new printer profile".to_string(),
                            ));
                        } else {
                            let mut copy = self.printer_edits.clone();
                            copy.name = self.printer_edits.save_as_name.trim().to_string();
                            match save_printer_edits(
                                &self.config_dir,
                                &self.machine_id,
                                &new_id,
                                &copy,
                            ) {
                                Ok(()) => {
                                    self.machine_id = new_id.clone();
                                    self.reload_catalog();
                                    self.sync_edits_from_catalog();
                                    self.printer_edits.save_as_open = false;
                                    self.set_notice(Notice::Info(format!(
                                        "Created new printer profile {new_id}.toml"
                                    )));
                                }
                                Err(error) => self.set_notice(Notice::Error(error)),
                            }
                        }
                    }
                });
            }
            ui.separator();
            ui.add_space(6.0);
            let mut changed = false;
            egui::ScrollArea::vertical()
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    section_card(ui, palette, "Extruder & Nozzle", |ui| {
                        ui.horizontal(|ui| {
                            ui.label("Display name");
                            changed |= ui
                                .text_edit_singleline(&mut self.printer_edits.name)
                                .changed();
                        });
                        changed |= ui
                            .add(
                                egui::Slider::new(
                                    &mut self.printer_edits.nozzle_diameter_mm,
                                    0.2..=1.2,
                                )
                                .suffix(" mm")
                                .text("Nozzle diameter"),
                            )
                            .changed();
                        changed |= ui
                            .add(
                                egui::Slider::new(
                                    &mut self.printer_edits.extrusion_width_mm,
                                    0.2..=1.5,
                                )
                                .suffix(" mm")
                                .text("Extrusion width"),
                            )
                            .changed();
                        changed |= ui
                            .add(
                                egui::Slider::new(
                                    &mut self.printer_edits.first_layer_extrusion_width_mm,
                                    0.2..=1.5,
                                )
                                .suffix(" mm")
                                .text("First layer extrusion width"),
                            )
                            .changed();
                        changed |= ui
                            .add(
                                egui::Slider::new(
                                    &mut self.printer_edits.first_layer_height_mm,
                                    0.10..=0.40,
                                )
                                .suffix(" mm")
                                .text("First layer height"),
                            )
                            .changed();
                        changed |= ui
                            .add(
                                egui::Slider::new(
                                    &mut self.printer_edits.min_layer_height_mm,
                                    0.04..=0.20,
                                )
                                .suffix(" mm")
                                .text("Min adaptive layer height"),
                            )
                            .changed();
                        changed |= ui
                            .add(
                                egui::Slider::new(
                                    &mut self.printer_edits.max_layer_height_mm,
                                    0.16..=0.60,
                                )
                                .suffix(" mm")
                                .text("Max adaptive layer height"),
                            )
                            .changed();
                        changed |= ui
                            .add(
                                egui::Slider::new(
                                    &mut self.printer_edits.max_volumetric_flow_mm3_s,
                                    4.0..=50.0,
                                )
                                .suffix(" mm3/s")
                                .text("Hotend max flow"),
                            )
                            .changed();
                        changed |= ui
                            .add(
                                egui::Slider::new(
                                    &mut self.printer_edits.base_retract_mm,
                                    0.0..=8.0,
                                )
                                .suffix(" mm")
                                .text("Base retraction"),
                            )
                            .changed();
                    });

                    section_card(ui, palette, "Motion, Arc Fitting & Z-Hop", |ui| {
                        changed |= ui
                            .add(
                                egui::Slider::new(
                                    &mut self.printer_edits.max_print_speed_mm_s,
                                    20.0..=400.0,
                                )
                                .suffix(" mm/s")
                                .text("Max print speed"),
                            )
                            .changed();
                        changed |= ui
                            .add(
                                egui::Slider::new(
                                    &mut self.printer_edits.travel_speed_mm_s,
                                    40.0..=500.0,
                                )
                                .suffix(" mm/s")
                                .text("Travel speed"),
                            )
                            .changed();
                        changed |= ui
                            .add(
                                egui::Slider::new(
                                    &mut self.printer_edits.max_speed_xy_mm_s,
                                    40.0..=600.0,
                                )
                                .suffix(" mm/s")
                                .text("Max XY velocity"),
                            )
                            .changed();
                        changed |= ui
                            .add(
                                egui::Slider::new(
                                    &mut self.printer_edits.max_speed_z_mm_s,
                                    2.0..=300.0,
                                )
                                .suffix(" mm/s")
                                .text("Max Z velocity"),
                            )
                            .changed();
                        changed |= ui
                            .add(
                                egui::Slider::new(
                                    &mut self.printer_edits.max_accel_mm_s2,
                                    200.0..=15000.0,
                                )
                                .suffix(" mm/s2")
                                .text("Max acceleration"),
                            )
                            .changed();
                        changed |= ui
                            .add(
                                egui::Slider::new(
                                    &mut self.printer_edits.gantry_clearance_mm,
                                    0.0..=200.0,
                                )
                                .fixed_decimals(1)
                                .suffix(" mm")
                                .text("Gantry clearance (0 = not set)"),
                            )
                            .on_hover_text(
                                "Space under the gantry at bed height. Sequential printing rejects parts that do not fit under it.",
                            )
                            .changed();
                        changed |= ui
                            .checkbox(
                                &mut self.printer_edits.use_adaptive_pa,
                                "Adaptive Pressure Advance (SET_PRESSURE_ADVANCE / M900)",
                            )
                            .changed();
                        if self.printer_edits.use_adaptive_pa {
                            for (label, val) in [
                                ("Outer wall PA", &mut self.printer_edits.pa_outer_wall),
                                ("Inner wall PA", &mut self.printer_edits.pa_inner_wall),
                                ("Infill PA", &mut self.printer_edits.pa_infill),
                                ("Overhang PA", &mut self.printer_edits.pa_overhang),
                                ("First layer PA", &mut self.printer_edits.pa_first_layer),
                            ] {
                                changed |= ui
                                    .add(
                                        egui::Slider::new(val, 0.0..=0.20)
                                            .fixed_decimals(3)
                                            .text(label),
                                    )
                                    .changed();
                            }
                            changed |= ui
                                .add(
                                    egui::Slider::new(
                                        &mut self.printer_edits.pa_smooth_time_s,
                                        0.010..=0.100,
                                    )
                                    .fixed_decimals(3)
                                    .suffix(" s")
                                    .text("PA smooth time (Klipper)"),
                                )
                                .changed();
                        }
                        changed |= ui
                            .checkbox(
                                &mut self.printer_edits.use_per_feature_accel,
                                "Per-feature acceleration (SET_VELOCITY_LIMIT / M204)",
                            )
                            .changed();
                        if self.printer_edits.use_per_feature_accel {
                            let cap = self.printer_edits.max_accel_mm_s2.max(50.0);
                            changed |= ui
                                .add(
                                    egui::Slider::new(
                                        &mut self.printer_edits.accel_outer_wall_mm_s2,
                                        50.0..=cap,
                                    )
                                    .fixed_decimals(0)
                                    .suffix(" mm/s2")
                                    .text("Outer wall accel"),
                                )
                                .changed();
                            changed |= ui
                                .add(
                                    egui::Slider::new(
                                        &mut self.printer_edits.accel_inner_wall_mm_s2,
                                        50.0..=cap,
                                    )
                                    .fixed_decimals(0)
                                    .suffix(" mm/s2")
                                    .text("Inner wall accel"),
                                )
                                .changed();
                            changed |= ui
                                .add(
                                    egui::Slider::new(
                                        &mut self.printer_edits.accel_infill_mm_s2,
                                        50.0..=cap,
                                    )
                                    .fixed_decimals(0)
                                    .suffix(" mm/s2")
                                    .text("Infill accel"),
                                )
                                .changed();
                            changed |= ui
                                .add(
                                    egui::Slider::new(
                                        &mut self.printer_edits.accel_first_layer_mm_s2,
                                        50.0..=cap,
                                    )
                                    .fixed_decimals(0)
                                    .suffix(" mm/s2")
                                    .text("First layer accel"),
                                )
                                .changed();
                            changed |= ui
                                .add(
                                    egui::Slider::new(
                                        &mut self.printer_edits.accel_overhang_mm_s2,
                                        50.0..=cap,
                                    )
                                    .fixed_decimals(0)
                                    .suffix(" mm/s2")
                                    .text("Overhang accel"),
                                )
                                .changed();
                        }
                        changed |= ui
                            .checkbox(
                                &mut self.printer_edits.arc_fitting_enabled,
                                "Enable G2/G3 arc fitting",
                            )
                            .changed();
                        if self.printer_edits.arc_fitting_enabled {
                            changed |= ui
                                .add(
                                    egui::Slider::new(
                                        &mut self.printer_edits.arc_chordal_tolerance_mm,
                                        0.002..=0.05,
                                    )
                                    .suffix(" mm")
                                    .text("Arc chordal tolerance"),
                                )
                                .changed();
                        }
                        let prev_zhop = self.printer_edits.zhop_type.clone();
                        egui::ComboBox::from_id_salt("pr-zhop-type")
                            .selected_text(&self.printer_edits.zhop_type)
                            .show_ui(ui, |ui| {
                                ui.selectable_value(
                                    &mut self.printer_edits.zhop_type,
                                    "normal".to_string(),
                                    "normal",
                                );
                                ui.selectable_value(
                                    &mut self.printer_edits.zhop_type,
                                    "slope".to_string(),
                                    "slope",
                                );
                                ui.selectable_value(
                                    &mut self.printer_edits.zhop_type,
                                    "spiral".to_string(),
                                    "spiral",
                                );
                            });
                        if self.printer_edits.zhop_type != prev_zhop {
                            changed = true;
                        }
                        changed |= ui
                            .add(
                                egui::Slider::new(
                                    &mut self.printer_edits.zhop_height_mm,
                                    0.0..=2.0,
                                )
                                .suffix(" mm")
                                .text("Z-hop height"),
                            )
                            .changed();
                        if self.printer_edits.zhop_type == "spiral" {
                            changed |= ui
                                .add(
                                    egui::Slider::new(
                                        &mut self.printer_edits.zhop_spiral_radius_mm,
                                        0.1..=5.0,
                                    )
                                    .fixed_decimals(2)
                                    .suffix(" mm")
                                    .text("Spiral hop radius"),
                                )
                                .changed();
                        }
                        changed |= ui
                            .checkbox(
                                &mut self.printer_edits.quantize_to_leadscrew,
                                "Quantize Z to leadscrew step",
                            )
                            .changed();
                        if self.printer_edits.quantize_to_leadscrew {
                            changed |= ui
                                .add(
                                    egui::Slider::new(
                                        &mut self.printer_edits.leadscrew_step_mm,
                                        0.005..=0.5,
                                    )
                                    .fixed_decimals(3)
                                    .suffix(" mm")
                                    .text("Leadscrew step"),
                                )
                                .changed();
                        }
                    });
                    section_card(ui, palette, "Part Cooling & CPAP", |ui| {
                        ui.horizontal(|ui| {
                            ui.label("Blower type");
                            changed |= ui
                                .text_edit_singleline(&mut self.printer_edits.cooling_type)
                                .changed();
                        });
                        if ui
                            .add(
                                egui::Slider::new(
                                    &mut self.printer_edits.max_power_cap_pct,
                                    1.0..=100.0,
                                )
                                .fixed_decimals(0)
                                .suffix("%")
                                .text("Max power cap"),
                            )
                            .changed()
                        {
                            if self.printer_edits.min_spin_floor_pct
                                >= self.printer_edits.max_power_cap_pct
                            {
                                self.printer_edits.min_spin_floor_pct =
                                    (self.printer_edits.max_power_cap_pct - 1.0).max(0.0);
                            }
                            changed = true;
                        }
                        let max_floor = (self.printer_edits.max_power_cap_pct - 1.0).max(0.0);
                        changed |= ui
                            .add(
                                egui::Slider::new(
                                    &mut self.printer_edits.min_spin_floor_pct,
                                    0.0..=max_floor,
                                )
                                .fixed_decimals(0)
                                .suffix("%")
                                .text("Min spin floor"),
                            )
                            .changed();
                        changed |= ui
                            .add(
                                egui::Slider::new(
                                    &mut self.printer_edits.overhang_boost_pct,
                                    0.0..=100.0,
                                )
                                .fixed_decimals(0)
                                .suffix("%")
                                .text("Overhang boost"),
                            )
                            .changed();
                        changed |= ui
                            .add(
                                egui::Slider::new(
                                    &mut self.printer_edits.fan_lead_time_ms,
                                    0.0..=2000.0,
                                )
                                .fixed_decimals(0)
                                .suffix(" ms")
                                .text("Fan lead time"),
                            )
                            .changed();
                        changed |= ui
                            .add(
                                egui::Slider::new(
                                    &mut self.printer_edits.min_layer_time_s,
                                    0.0..=60.0,
                                )
                                .fixed_decimals(1)
                                .suffix(" s")
                                .text("Min layer time (0 = off)"),
                            )
                            .changed();
                        if self.printer_edits.min_layer_time_s > 0.0 {
                            changed |= ui
                                .add(
                                    egui::Slider::new(
                                        &mut self.printer_edits.min_print_speed_mm_s,
                                        1.0..=100.0,
                                    )
                                    .fixed_decimals(1)
                                    .suffix(" mm/s")
                                    .text("Min slowdown speed"),
                                )
                                .changed();
                        }
                    });
                    section_card(ui, palette, "Bed Probe & Mesh", |ui| {
                        let prev_probe = self.printer_edits.probe_type.clone();
                        egui::ComboBox::from_id_salt("pr-probe-type")
                            .selected_text(&self.printer_edits.probe_type)
                            .show_ui(ui, |ui| {
                                ui.selectable_value(
                                    &mut self.printer_edits.probe_type,
                                    "none".to_string(),
                                    "none",
                                );
                                ui.selectable_value(
                                    &mut self.printer_edits.probe_type,
                                    "bltouch".to_string(),
                                    "bltouch",
                                );
                                ui.selectable_value(
                                    &mut self.printer_edits.probe_type,
                                    "eddy".to_string(),
                                    "eddy",
                                );
                            });
                        if self.printer_edits.probe_type != prev_probe {
                            if self.printer_edits.probe_type == "none" {
                                self.printer_edits.mesh_in_gcode = false;
                            }
                            changed = true;
                        }
                        if self.printer_edits.probe_type != "none" {
                            changed |= ui
                                .checkbox(
                                    &mut self.printer_edits.adaptive_mesh,
                                    "Adaptive bed mesh",
                                )
                                .changed();
                            changed |= ui
                                .checkbox(
                                    &mut self.printer_edits.mesh_in_gcode,
                                    "Emit mesh command in G-code",
                                )
                                .changed();
                            changed |= ui
                                .add(
                                    egui::Slider::new(
                                        &mut self.printer_edits.adaptive_margin_mm,
                                        0.0..=50.0,
                                    )
                                    .fixed_decimals(1)
                                    .suffix(" mm")
                                    .text("Adaptive mesh margin"),
                                )
                                .changed();
                        }
                    });

                    if self.printer_edits.has_network {
                        section_card(ui, palette, "Network & Dispatch", |ui| {
                            ui.label(
                                RichText::new(format!(
                                    "Protocol: {}",
                                    self.printer_edits.network_protocol
                                ))
                                .small()
                                .color(palette.muted_text),
                            );
                            ui.horizontal(|ui| {
                                ui.label("Host");
                                changed |= ui
                                    .text_edit_singleline(&mut self.printer_edits.network_host)
                                    .changed();
                            });
                            ui.horizontal(|ui| {
                                ui.label("Port");
                                changed |= ui
                                    .add(
                                        egui::DragValue::new(&mut self.printer_edits.network_port)
                                            .range(1..=65535),
                                    )
                                    .changed();
                            });
                            changed |= ui
                                .checkbox(
                                    &mut self.printer_edits.wake_on_upload,
                                    "Wake printer on upload",
                                )
                                .changed();
                            if self.printer_edits.wake_on_upload {
                                ui.horizontal(|ui| {
                                    ui.label("Power device");
                                    changed |= ui
                                        .text_edit_singleline(&mut self.printer_edits.power_device)
                                        .changed();
                                });
                            }
                            changed |= ui
                                .checkbox(
                                    &mut self.printer_edits.auto_start_print,
                                    "Auto-start print after upload",
                                )
                                .changed();
                        });
                    }
                    let mut fw_updated = false;
                    if let Some(machine) = self.catalog.as_ref().and_then(|c| c.machine(&self.machine_id)) {
                        let toml_path = self.config_dir.join(format!("{}.toml", self.machine_id));
                        let profile = machine.profile.clone();
                        section_card(ui, palette, "Firmware Sync & Drift Guard", |ui| {
                            fw_updated = self.firmware_sync.show(ui, &profile, &toml_path);
                        });
                        section_card(ui, palette, "Mod & Hardware Physics Wizard", |ui| {
                            fw_updated |= self.mod_wizard.show(ui, &profile, &toml_path);
                        });
                    }
                    if fw_updated {
                        self.reload_catalog();
                        self.sync_edits_from_catalog();
                        self.mark_settings_stale();
                        self.set_notice(Notice::Info(format!(
                            "Synced firmware values into {}.toml",
                            self.machine_id
                        )));
                    }
                });
            if changed {
                self.printer_edits.dirty = true;
            }
        });
    }
}
