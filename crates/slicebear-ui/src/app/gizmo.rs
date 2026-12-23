//! Extracted gizmo helpers for `SliceBearApp`.

use super::*;

impl SliceBearApp {
    pub(super) fn open_cut_dialog(&mut self, index: usize) {
        if self.slicing {
            self.set_notice(Notice::Error(
                "Cancel the slice before cutting a mesh".to_string(),
            ));
            return;
        }
        let Some(model) = self.models.get(index) else {
            return;
        };
        let (min, max) = model.mesh.bounds();
        let sockets = DowelSockets::default();
        self.cut_dialog = Some(CutDialog {
            model_index: index,
            normal: [0.0, 0.0, 1.0],
            distance: (min[2] + max[2]) * 0.5,
            dowel_sockets: false,
            socket_count: sockets.count,
            socket_diameter_mm: sockets.diameter_mm,
            socket_depth_mm: sockets.depth_mm,
            error: None,
        });
    }

    pub(super) fn draw_cut_window(&mut self, ctx: &egui::Context) {
        let Some(mut dialog) = self.cut_dialog.take() else {
            return;
        };
        let Some(model) = self.models.get(dialog.model_index) else {
            self.set_notice(Notice::Info(
                "The part to cut is no longer on the plate".to_string(),
            ));
            return;
        };
        let name = model.name();
        let bounds = model.mesh.bounds();
        let slicing = self.slicing;
        let mut window_open = true;
        let mut cancel = false;
        let mut submit = false;
        egui::Window::new("Planar cut")
            .open(&mut window_open)
            .resizable(false)
            .collapsible(false)
            .default_width(340.0)
            .show(ctx, |ui| {
                ui.label(RichText::new(&name).strong());
                ui.label(format!(
                    "Bounds {:.1} × {:.1} × {:.1} mm",
                    bounds.1[0] - bounds.0[0],
                    bounds.1[1] - bounds.0[1],
                    bounds.1[2] - bounds.0[2]
                ));
                ui.label("The plane is in part coordinates before transforms.");
                ui.label("The part splits into two watertight halves, each seated at Z = 0.");
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    for (label, axis) in [("X mid", 0usize), ("Y mid", 1), ("Z mid", 2)] {
                        if ui.button(label).clicked() {
                            let mut normal = [0.0; 3];
                            normal[axis] = 1.0;
                            dialog.normal = normal;
                            dialog.distance = (bounds.0[axis] + bounds.1[axis]) * 0.5;
                            dialog.error = None;
                        }
                    }
                });
                ui.horizontal(|ui| {
                    ui.label("Normal");
                    for value in &mut dialog.normal {
                        ui.add(
                            egui::DragValue::new(value)
                                .speed(0.1)
                                .fixed_decimals(2),
                        );
                    }
                });
                ui.horizontal(|ui| {
                    ui.label("Distance");
                    ui.add(
                        egui::DragValue::new(&mut dialog.distance)
                            .speed(0.5)
                            .fixed_decimals(2)
                            .suffix(" mm"),
                    );
                });
                let length = (dialog.normal[0] * dialog.normal[0]
                    + dialog.normal[1] * dialog.normal[1]
                    + dialog.normal[2] * dialog.normal[2])
                    .sqrt();
                if let Some((min, max)) = cut_plane_span(&model.mesh, dialog.normal) {
                    let normalized = if length > 1e-12 {
                        dialog.distance / length
                    } else {
                        f64::NAN
                    };
                    if normalized >= min && normalized <= max {
                        ui.label(
                            RichText::new(format!(
                                "Part spans {min:.1} to {max:.1} along this normal"
                            ))
                            .small()
                            .color(Color32::from_gray(155)),
                        );
                    } else {
                        ui.label(
                            RichText::new(format!(
                                "Plane outside the part bounds ({min:.1} to {max:.1} along this normal)"
                            ))
                            .small()
                            .color(Color32::from_rgb(255, 175, 90)),
                        );
                    }
                } else {
                    ui.label(
                        RichText::new("Normal must not be zero")
                            .small()
                            .color(Color32::from_rgb(255, 125, 125)),
                    );
                }
                ui.add_space(4.0);
                ui.checkbox(&mut dialog.dowel_sockets, "Dowel sockets")
                    .on_hover_text("Add matching blind holes to both cut faces for separate alignment pins");
                if dialog.dowel_sockets {
                    ui.horizontal(|ui| {
                        ui.label("Sockets");
                        ui.add(
                            egui::DragValue::new(&mut dialog.socket_count)
                                .speed(1)
                                .range(1..=4),
                        );
                        ui.label("Diameter");
                        ui.add(
                            egui::DragValue::new(&mut dialog.socket_diameter_mm)
                                .speed(0.1)
                                .range(0.5..=50.0)
                                .fixed_decimals(1)
                                .suffix(" mm"),
                        );
                    });
                    ui.horizontal(|ui| {
                        ui.label("Depth");
                        ui.add(
                            egui::DragValue::new(&mut dialog.socket_depth_mm)
                                .speed(0.1)
                                .range(0.5..=200.0)
                                .fixed_decimals(1)
                                .suffix(" mm"),
                        );
                    });
                    ui.label(
                        RichText::new(
                            "Matching blind holes in both cut faces. Use separate dowel pins. Keeps 1 mm wall clearance.",
                        )
                        .small()
                        .color(Color32::from_gray(155)),
                    );
                }
                if let Some(error) = &dialog.error {
                    ui.colored_label(Color32::from_rgb(255, 125, 125), error);
                }
                ui.add_space(6.0);
                ui.add_enabled_ui(!slicing, |ui| {
                    ui.horizontal(|ui| {
                        if ui
                            .button("Slice in half")
                            .on_hover_text("Replace the part with two closed halves")
                            .clicked()
                        {
                            submit = true;
                        }
                        if ui.button("Cancel").clicked() {
                            cancel = true;
                        }
                    });
                });
            });
        if !window_open || cancel {
            self.cut_dialog = None;
            return;
        }
        if submit {
            let plane = match CutPlane::new(dialog.normal, dialog.distance) {
                Ok(plane) => plane,
                Err(error) => {
                    dialog.error = Some(error.to_string());
                    self.cut_dialog = Some(dialog);
                    return;
                }
            };
            let options = cut_options_from_dialog(&dialog);
            match cut_models_at_with_options(&mut self.models, dialog.model_index, &plane, &options)
            {
                Ok(action) => {
                    let socket_note = if options.dowel_sockets.is_some() {
                        " with dowel sockets"
                    } else {
                        ""
                    };
                    self.undo = Some(action);
                    self.redo = None;
                    self.drop_plate_view();
                    self.refresh_auto_output();
                    self.queue_repack(true);
                    self.set_notice(Notice::Info(format!(
                        "Cut {name} into 2 halves{socket_note}"
                    )));
                }
                Err(error) => {
                    dialog.error = Some(error);
                    self.cut_dialog = Some(dialog);
                }
            }
            return;
        }
        self.cut_dialog = Some(dialog);
    }

    /// Numeric X/Y/Z, rotation and scale fields for the selected part. Returns true
    /// when a value changed and the meshes were re-baked.
    pub(super) fn transform_inputs(&mut self, ui: &mut egui::Ui, index: usize) -> bool {
        if index >= self.transforms.len() || index >= self.packed_base.len() {
            return false;
        }
        let base = self.packed_base[index].position_mm;
        if let Some(part) = self.packed.get(index) {
            let (pmin, pmax) = part.mesh.bounds();
            ui.label(
                RichText::new(format!(
                    "Size: {:.1} × {:.1} × {:.1} mm",
                    pmax[0] - pmin[0],
                    pmax[1] - pmin[1],
                    pmax[2] - pmin[2]
                ))
                .small()
                .color(Color32::from_gray(175)),
            );
        }
        // Why auto-orientation picked this pose. The numbers come from the base part, before
        // any manual turn of the part.
        let (support, detail) = orientation_lines(&self.packed_base[index].orientation);
        ui.add_space(4.0);
        ui.label(RichText::new("Auto-orientation").strong());
        ui.label(support).on_hover_text(
            "Each overhang face adds its area times the mean drop to the highest surface under it, and the bed is the lowest surface. The lowest estimate wins; overhang area, bed contact, centre of mass and height break ties.",
        );
        ui.label(RichText::new(detail).small().color(Color32::from_gray(150)));
        let current = self.transforms[index];
        let mut next = current;
        let mut changed = false;
        let mut snapshot = false;
        ui.add_space(4.0);
        ui.label(RichText::new("Transform").strong());
        let mut position = [
            base[0] + current.offset_mm[0],
            base[1] + current.offset_mm[1],
        ];
        for (axis, label) in ["X (mm)", "Y (mm)"].into_iter().enumerate() {
            let resp = ui
                .horizontal(|ui| {
                    ui.label(label);
                    ui.add(
                        egui::DragValue::new(&mut position[axis])
                            .speed(0.5)
                            .fixed_decimals(1),
                    )
                })
                .inner;
            snapshot |= resp.drag_started() || (resp.changed() && !resp.dragged());
            if resp.changed() {
                next.offset_mm[axis] = position[axis] - base[axis];
                changed = true;
            }
        }
        let lift_resp = ui
            .horizontal(|ui| {
                ui.label("Z (mm)");
                ui.add(
                    egui::DragValue::new(&mut next.lift_mm)
                        .speed(0.5)
                        .fixed_decimals(1)
                        .range(0.0..=300.0),
                )
            })
            .inner;
        snapshot |= lift_resp.drag_started() || (lift_resp.changed() && !lift_resp.dragged());
        changed |= lift_resp.changed();
        let labels = ["Rotate X (°)", "Rotate Y (°)", "Rotate Z (°)"];
        for (value, label) in next.rotation_deg.iter_mut().zip(labels) {
            let resp = ui
                .horizontal(|ui| {
                    ui.label(label);
                    ui.add(egui::DragValue::new(value).speed(1.0).range(-360.0..=360.0))
                })
                .inner;
            snapshot |= resp.drag_started() || (resp.changed() && !resp.dragged());
            changed |= resp.changed();
        }
        ui.checkbox(&mut self.scale_uniform, "Lock uniform scale")
            .on_hover_text("Edit X, Y and Z scale together");
        for (axis, label) in ["Scale X (%)", "Scale Y (%)", "Scale Z (%)"]
            .into_iter()
            .enumerate()
        {
            let mut percent = next.scale_xyz[axis] * 100.0;
            let scale_resp = ui
                .horizontal(|ui| {
                    ui.label(label);
                    ui.add(
                        egui::DragValue::new(&mut percent)
                            .speed(1.0)
                            .range(10.0..=1000.0),
                    )
                })
                .inner;
            snapshot |=
                scale_resp.drag_started() || (scale_resp.changed() && !scale_resp.dragged());
            if scale_resp.changed() {
                let value = percent / 100.0;
                if self.scale_uniform {
                    next.scale_xyz = [value; 3];
                } else {
                    next.scale_xyz[axis] = value;
                }
                changed = true;
            }
        }
        if snapshot {
            self.snapshot_transforms();
        }
        if changed {
            self.transforms[index] = next;
            self.apply_transform(index);
        }
        ui.add_space(4.0);
        ui.horizontal_wrapped(|ui| {
            if ui.small_button("Center").clicked() {
                self.center_selected(self.bed());
            }
            if ui
                .add_enabled(current.lift_mm > 1e-4, egui::Button::new("Drop").small())
                .clicked()
            {
                self.drop_selected();
            }
            if ui.small_button("+90° X").clicked() {
                self.rotate_selected_90(0);
            }
            if ui.small_button("+90° Y").clicked() {
                self.rotate_selected_90(1);
            }
            if ui.small_button("+90° Z").clicked() {
                self.rotate_selected_90(2);
            }
            for (axis, label) in ["Mirror X", "Mirror Y", "Mirror Z"].into_iter().enumerate() {
                if ui
                    .selectable_label(current.mirror[axis], label)
                    .on_hover_text("Flip the part on this local axis")
                    .clicked()
                {
                    self.mirror_selected(axis);
                }
            }
            if ui
                .add_enabled(!current.is_identity(), egui::Button::new("Reset").small())
                .clicked()
            {
                self.reset_selected_transform();
            }
            if ui
                .add_enabled(!self.slicing, egui::Button::new("Planar cut...").small())
                .on_hover_text("Slice this part in half along a plane")
                .clicked()
            {
                if let Some(global) = self.active_model_index(index) {
                    self.open_cut_dialog(global);
                }
            }
        });
        ui.add_space(4.0);
        let mut object_override =
            self.object_overrides
                .get(&index)
                .copied()
                .unwrap_or(ObjectOverride {
                    object: index,
                    ..ObjectOverride::default()
                });
        object_override.object = index;
        let mut object_changed = false;
        let mut z_changed = false;
        let mut z_modifiers = self.z_range_modifiers.clone();
        let job_perimeters = self.print_edits.perimeters;
        let job_infill_pct = self.print_edits.infill_density_pct;
        let job_layer_height = self.print_edits.layer_height_mm;
        egui::CollapsingHeader::new("Modifiers")
            .id_salt("part-modifiers")
            .default_open(false)
            .show(ui, |ui| {
                ui.label(RichText::new("Object override").strong());
                let mut use_perimeters = object_override.perimeters.is_some();
                let mut perimeters = object_override.perimeters.unwrap_or(job_perimeters);
                if ui.checkbox(&mut use_perimeters, "Perimeters").changed() {
                    object_changed = true;
                }
                if use_perimeters {
                    if ui
                        .add(egui::Slider::new(&mut perimeters, 1..=16).text("Walls"))
                        .changed()
                    {
                        object_changed = true;
                    }
                    object_override.perimeters = Some(perimeters);
                } else {
                    object_override.perimeters = None;
                }
                let mut use_infill = object_override.infill_density.is_some();
                let mut infill_pct = object_override
                    .infill_density
                    .map(|density| density * 100.0)
                    .unwrap_or(job_infill_pct);
                if ui.checkbox(&mut use_infill, "Infill density").changed() {
                    object_changed = true;
                }
                if use_infill {
                    if ui
                        .add(
                            egui::Slider::new(&mut infill_pct, 0.0..=100.0)
                                .fixed_decimals(0)
                                .suffix("%")
                                .text("Infill"),
                        )
                        .changed()
                    {
                        object_changed = true;
                    }
                    object_override.infill_density = Some((infill_pct / 100.0).clamp(0.0, 1.0));
                } else {
                    object_override.infill_density = None;
                }

                ui.add_space(6.0);
                ui.separator();
                ui.label(RichText::new("Height range bands").strong());
                let mut remove_band = None;
                for (band_index, modifier) in z_modifiers.iter_mut().enumerate() {
                    ui.group(|ui| {
                        ui.horizontal(|ui| {
                            ui.label(format!("Band {}", band_index + 1));
                            if ui.small_button("Remove").clicked() {
                                remove_band = Some(band_index);
                            }
                        });
                        ui.horizontal(|ui| {
                            ui.label("Z");
                            if ui
                                .add(
                                    egui::DragValue::new(&mut modifier.z_min_mm)
                                        .speed(0.1)
                                        .range(0.0..=1000.0)
                                        .fixed_decimals(1),
                                )
                                .changed()
                            {
                                z_changed = true;
                            }
                            ui.label("to");
                            if ui
                                .add(
                                    egui::DragValue::new(&mut modifier.z_max_mm)
                                        .speed(0.1)
                                        .range(0.0..=1000.0)
                                        .fixed_decimals(1),
                                )
                                .changed()
                            {
                                z_changed = true;
                            }
                            ui.label("mm");
                        });
                        let mut use_layer = modifier.layer_height_mm.is_some();
                        let mut layer_height = modifier.layer_height_mm.unwrap_or(job_layer_height);
                        if ui.checkbox(&mut use_layer, "Layer height").changed() {
                            z_changed = true;
                        }
                        if use_layer {
                            if ui
                                .add(
                                    egui::DragValue::new(&mut layer_height)
                                        .speed(0.01)
                                        .range(0.05..=0.6)
                                        .fixed_decimals(2)
                                        .suffix(" mm"),
                                )
                                .changed()
                            {
                                z_changed = true;
                            }
                            modifier.layer_height_mm = Some(layer_height);
                        } else {
                            modifier.layer_height_mm = None;
                        }
                        let mut use_perimeters = modifier.perimeters.is_some();
                        let mut perimeters = modifier.perimeters.unwrap_or(job_perimeters);
                        if ui.checkbox(&mut use_perimeters, "Perimeters").changed() {
                            z_changed = true;
                        }
                        if use_perimeters {
                            if ui
                                .add(egui::Slider::new(&mut perimeters, 1..=16).text("Walls"))
                                .changed()
                            {
                                z_changed = true;
                            }
                            modifier.perimeters = Some(perimeters);
                        } else {
                            modifier.perimeters = None;
                        }
                        let mut use_infill = modifier.infill_density.is_some();
                        let mut infill_pct = modifier
                            .infill_density
                            .map(|density| density * 100.0)
                            .unwrap_or(job_infill_pct);
                        if ui.checkbox(&mut use_infill, "Infill density").changed() {
                            z_changed = true;
                        }
                        if use_infill {
                            if ui
                                .add(
                                    egui::Slider::new(&mut infill_pct, 0.0..=100.0)
                                        .fixed_decimals(0)
                                        .suffix("%")
                                        .text("Infill"),
                                )
                                .changed()
                            {
                                z_changed = true;
                            }
                            modifier.infill_density = Some((infill_pct / 100.0).clamp(0.0, 1.0));
                        } else {
                            modifier.infill_density = None;
                        }
                    });
                }
                if let Some(index) = remove_band {
                    z_modifiers.remove(index);
                    z_changed = true;
                }
                if ui.small_button("Add height band").clicked() {
                    z_modifiers.push(ZRangeModifier {
                        z_min_mm: 0.0,
                        z_max_mm: 10.0,
                        ..ZRangeModifier::default()
                    });
                    z_changed = true;
                }
                ui.label(
                    RichText::new(
                        "Z bands apply to the whole plate. Object overrides win inside a band.",
                    )
                    .small()
                    .color(UiPalette::from_visuals(ui.visuals()).muted_text),
                );
            });
        if object_changed {
            match normalize_object_override(index, object_override) {
                Some(value) => {
                    self.object_overrides.insert(index, value);
                }
                None => {
                    self.object_overrides.remove(&index);
                }
            }
        }
        if z_changed {
            self.z_range_modifiers = z_modifiers;
        }
        if object_changed || z_changed {
            self.mark_settings_stale();
        }
        changed
    }

    pub(super) fn pick_ray(
        &self,
        pointer: egui::Pos2,
        rect: egui::Rect,
        bed: BedShape,
    ) -> Option<([f64; 3], [f64; 3])> {
        let (centre, extent) = Self::bed_center_extent(bed);
        ortho_ray(
            centre,
            extent,
            rect,
            self.view_pan,
            pointer,
            self.view_yaw,
            self.view_pitch,
            self.view_zoom,
        )
    }

    /// Nearest part along the view ray, if any. A pointer up to 14 px outside a part
    /// still picks it, so small parts are easy to grab.
    pub(super) fn pick_part_at(
        &self,
        pointer: egui::Pos2,
        rect: egui::Rect,
        bed: BedShape,
    ) -> Option<usize> {
        let (origin, direction) = self.pick_ray(pointer, rect, bed)?;
        let mut best: Option<(usize, f64)> = None;
        for (index, part) in self.packed.iter().enumerate() {
            let (min, max) = part.mesh.bounds();
            if let Some(t) = ray_hits_box(origin, direction, min, max) {
                if best.is_none_or(|(_, nearest)| t > nearest) {
                    best = Some((index, t));
                }
            }
        }
        if let Some((index, _)) = best {
            return Some(index);
        }
        let mut nearest: Option<(f32, usize)> = None;
        for (index, part) in self.packed.iter().enumerate() {
            let (min, max) = part.mesh.bounds();
            let mut screen_min = [f32::INFINITY; 2];
            let mut screen_max = [f32::NEG_INFINITY; 2];
            for x in [min[0], max[0]] {
                for y in [min[1], max[1]] {
                    for z in [min[2], max[2]] {
                        let point = self.view_point(bed, rect, [x as f32, y as f32, z as f32]);
                        screen_min[0] = screen_min[0].min(point.x);
                        screen_min[1] = screen_min[1].min(point.y);
                        screen_max[0] = screen_max[0].max(point.x);
                        screen_max[1] = screen_max[1].max(point.y);
                    }
                }
            }
            let dx = (screen_min[0] - pointer.x)
                .max(pointer.x - screen_max[0])
                .max(0.0);
            let dy = (screen_min[1] - pointer.y)
                .max(pointer.y - screen_max[1])
                .max(0.0);
            let distance = dx.hypot(dy);
            if distance <= 14.0 && nearest.is_none_or(|(best, _)| distance < best) {
                nearest = Some((distance, index));
            }
        }
        nearest.map(|(_, index)| index)
    }

    /// Nearest triangle under the pointer across every part. Paint needs the actual
    /// triangle, not only its plane, so a stroke stays inside the surface it started on.
    /// Place on face uses the same pick, so it turns the face under the cursor.
    pub(super) fn pick_paint_hit(
        &self,
        pointer: egui::Pos2,
        rect: egui::Rect,
        bed: BedShape,
    ) -> Option<(usize, usize, [f64; 3], [f64; 3])> {
        type PaintHit = (f64, usize, usize, [f64; 3], [f64; 3]);
        let (origin, direction) = self.pick_ray(pointer, rect, bed)?;
        let mut best: Option<PaintHit> = None;
        for (part_index, part) in self.packed.iter().enumerate() {
            for (triangle_index, triangle) in part.mesh.triangles.iter().enumerate() {
                let Some(t) = ray_hits_triangle(origin, direction, triangle) else {
                    continue;
                };
                if best.is_none_or(|(nearest, _, _, _, _)| t > nearest) {
                    if let Some(normal) = face_normal(triangle) {
                        let hit = [
                            origin[0] + direction[0] * t,
                            origin[1] + direction[1] * t,
                            origin[2] + direction[2] * t,
                        ];
                        best = Some((t, part_index, triangle_index, normal, hit));
                    }
                }
            }
        }
        best.map(|(_, part, triangle, normal, hit)| (part, triangle, normal, hit))
    }

    /// Keep a drag inside the printable area, with the same rim margin the packer
    /// leaves. `clamp_drag_offset` holds the rule and its tests.
    pub(super) fn clear_measurement(&mut self) {
        self.measure_start = None;
        self.measure_end = None;
        self.measure_hover = None;
    }

    pub(super) fn toggle_measure_mode(&mut self) {
        if self.measure_mode {
            self.measure_mode = false;
            self.clear_measurement();
            return;
        }
        if self.show_layers || self.packed.is_empty() {
            self.set_notice(Notice::Info(
                "Switch to Model view with a model to measure".to_string(),
            ));
            return;
        }
        self.measure_mode = true;
        self.clear_measurement();
        self.paint_mode = PaintMode::Off;
        self.painting = false;
        self.pending_face = false;
        self.part_context_menu = None;
        self.drag_part = None;
        self.gizmo_handle = GizmoHandle::None;
        self.set_notice(Notice::Info(
            "Measure: click two points on the model. T or Esc ends.".to_string(),
        ));
    }

    pub(super) fn pick_measure_point(
        &self,
        pointer: egui::Pos2,
        rect: egui::Rect,
        bed: BedShape,
    ) -> Option<MeasurePoint> {
        let (part_index, triangle_index, _, hit) = self.pick_paint_hit(pointer, rect, bed)?;
        let triangle = self
            .packed
            .get(part_index)?
            .mesh
            .triangles
            .get(triangle_index)?;
        Some(snap_measure_triangle(triangle, hit, pointer, |point| {
            self.view_point(bed, rect, measure_point_f32(point))
        }))
    }

    pub(super) fn measure_click(&mut self, pointer: egui::Pos2, rect: egui::Rect, bed: BedShape) {
        let Some(point) = self.pick_measure_point(pointer, rect, bed) else {
            return;
        };
        if self.measure_start.is_none() || self.measure_end.is_some() {
            self.measure_start = Some(point);
            self.measure_end = None;
        } else {
            self.measure_end = Some(point);
        }
        self.measure_hover = Some(point);
    }

    pub(super) fn draw_measure_overlay(
        &self,
        painter: &egui::Painter,
        rect: egui::Rect,
        bed: BedShape,
    ) {
        if !self.measure_mode {
            return;
        }
        let accent = Color32::from_rgb(110, 220, 255);
        let end = self.measure_end.or(self.measure_hover);
        if let (Some(start), Some(end)) = (self.measure_start, end) {
            let start_pos = self.view_point(bed, rect, measure_point_f32(start.point));
            let end_pos = self.view_point(bed, rect, measure_point_f32(end.point));
            let preview = self.measure_end.is_none();
            let line_color = if preview {
                Color32::from_rgba_unmultiplied(150, 220, 240, 190)
            } else {
                accent
            };
            painter.line_segment(
                [start_pos, end_pos],
                egui::Stroke::new(if preview { 1.5_f32 } else { 2.4_f32 }, line_color),
            );
            for (pos, label, color) in [
                (start_pos, "A", Color32::from_rgb(255, 214, 102)),
                (end_pos, "B", line_color),
            ] {
                painter.circle_filled(pos, 6.0, Color32::from_rgba_unmultiplied(15, 20, 28, 220));
                painter.circle_stroke(pos, 6.0, egui::Stroke::new(2.0_f32, color));
                painter.circle_filled(pos, 2.2, color);
                painter.text(
                    pos + egui::vec2(9.0, -16.0),
                    egui::Align2::LEFT_TOP,
                    label,
                    egui::FontId::proportional(13.0),
                    color,
                );
            }
        } else if let Some(start) = self.measure_start {
            let pos = self.view_point(bed, rect, measure_point_f32(start.point));
            let color = Color32::from_rgb(255, 214, 102);
            painter.circle_filled(pos, 6.0, Color32::from_rgba_unmultiplied(15, 20, 28, 220));
            painter.circle_stroke(pos, 6.0, egui::Stroke::new(2.0_f32, color));
            painter.circle_filled(pos, 2.2, color);
        }
        if let Some(hover) = self.measure_hover {
            let pos = self.view_point(bed, rect, measure_point_f32(hover.point));
            let color = measure_snap_color(hover.snap);
            let radius = match hover.snap {
                MeasureSnap::Vertex => 8.0,
                MeasureSnap::Edge => 6.0,
                MeasureSnap::Face => 4.0,
            };
            painter.circle_stroke(pos, radius, egui::Stroke::new(2.0_f32, color));
            painter.circle_filled(pos, 2.2, color);
        }

        let has_result = self.measure_start.is_some() && end.is_some();
        let heading = if self.measure_end.is_some() {
            "Measure · Click a new point to start again"
        } else if self.measure_start.is_some() {
            "Measure · Click the second point"
        } else {
            "Measure · Click the first point"
        };
        let panel_size = egui::vec2(
            (rect.width() - 24.0).clamp(220.0, 430.0),
            if has_result { 74.0 } else { 46.0 },
        );
        let panel = egui::Rect::from_min_size(rect.left_top() + egui::vec2(12.0, 12.0), panel_size);
        painter.rect_filled(panel, 6.0, Color32::from_rgba_unmultiplied(15, 20, 28, 215));
        painter.rect_stroke(
            panel,
            6.0,
            egui::Stroke::new(1.0_f32, Color32::from_rgb(90, 120, 155)),
            egui::StrokeKind::Inside,
        );
        let x = panel.left() + 10.0;
        painter.text(
            egui::pos2(x, panel.top() + 7.0),
            egui::Align2::LEFT_TOP,
            heading,
            egui::FontId::proportional(12.0),
            Color32::from_gray(205),
        );
        if let (Some(start), Some(end)) = (self.measure_start, end) {
            let delta = measure_delta(start.point, end.point);
            painter.text(
                egui::pos2(x, panel.top() + 25.0),
                egui::Align2::LEFT_TOP,
                format!("Distance {}", measure_distance_text(start.point, end.point)),
                egui::FontId::proportional(17.0),
                Color32::WHITE,
            );
            painter.text(
                egui::pos2(x, panel.top() + 50.0),
                egui::Align2::LEFT_TOP,
                format!(
                    "{}  ·  {} → {}",
                    format_measure_axes(delta),
                    start.snap.label(),
                    end.snap.label()
                ),
                egui::FontId::proportional(11.5),
                Color32::from_gray(205),
            );
        }
    }

    pub(super) fn clamp_offset(&self, bed: BedShape, index: usize, offset: [f64; 2]) -> [f64; 2] {
        let (Some(base), Some(part)) = (self.packed_base.get(index), self.packed.get(index)) else {
            return offset;
        };
        let radius = footprint_radius(&part.mesh, part.position_mm);
        clamp_drag_offset(
            base.position_mm,
            part.footprint_mm,
            Some(radius),
            offset,
            bed,
        )
    }

    /// Clear every transform and let the packer lay the plate out again.
    pub(super) fn auto_arrange(&mut self) {
        self.snapshot_transforms();
        for transform in &mut self.transforms {
            *transform = PartTransform::default();
        }
        self.rebuild_packed();
        self.queue_repack(true);
        self.set_notice(Notice::Info("Auto-arranged the plate".to_string()));
    }

    pub(super) fn place_selected_on_face(
        &mut self,
        pointer: egui::Pos2,
        rect: egui::Rect,
        bed: BedShape,
    ) {
        // Use the same exact surface pick as painting. The old part-box pick plus the
        // ring of shifted rays could choose a face away from the pointer.
        let Some((index, _, normal, _)) = self.pick_paint_hit(pointer, rect, bed) else {
            self.set_notice(Notice::Error(
                "Click a face of a part to place it on the bed".to_string(),
            ));
            return;
        };
        self.selected = Some(index);
        self.turn_face_down(index, normal);
    }

    /// Turn one part so `normal` points at the bed.
    pub(super) fn turn_face_down(&mut self, index: usize, normal: [f64; 3]) {
        let Some(transform) = self.transforms.get(index).copied() else {
            return;
        };
        self.snapshot_transforms();
        let current = rotation_matrix(transform.rotation_deg);
        let align = rotation_from_to(normal, [0.0, 0.0, -1.0]);
        let mut next = transform;
        next.rotation_deg = matrix_to_euler(&compose(&current, &align));
        next.lift_mm = 0.0;
        if let Some(slot) = self.transforms.get_mut(index) {
            *slot = next;
        }
        self.apply_transform(index);
        self.invalidate_preview();
    }

    /// Turn the selected part so its largest flat surface rests on the bed.
    pub(super) fn place_largest_face_down(&mut self) {
        let Some(index) = self.selected else {
            self.set_notice(Notice::Info("Select a part first".to_string()));
            return;
        };
        let Some(normal) = self
            .packed
            .get(index)
            .and_then(|part| largest_flat_face_normal(&part.mesh))
        else {
            self.set_notice(Notice::Info(
                "No flat face was found on this part".to_string(),
            ));
            return;
        };
        self.turn_face_down(index, normal);
    }

    /// Paint one brush stamp on the nearest face. The hit triangle is always included;
    /// nearby triangles on the same side of the surface join it inside the brush radius.
    pub(super) fn paint_at(&mut self, pointer: egui::Pos2, rect: egui::Rect, bed: BedShape) {
        if self.paint_mode == PaintMode::Off || self.slicing || self.packing {
            return;
        }
        if self.packed.len() != self.active_models().len() {
            return;
        }
        let Some((part, hit_triangle, hit_normal, hit)) = self.pick_paint_hit(pointer, rect, bed)
        else {
            return;
        };
        let Some(mesh) = self.packed.get(part).map(|part| &part.mesh) else {
            return;
        };
        let brush = self.paint_brush_mm.max(0.0);
        let mut triangles = Vec::new();
        for (index, triangle) in mesh.triangles.iter().enumerate() {
            if index != hit_triangle {
                let Some(normal) = face_normal(triangle) else {
                    continue;
                };
                let facing = normal[0] * hit_normal[0]
                    + normal[1] * hit_normal[1]
                    + normal[2] * hit_normal[2];
                if facing < 0.35 {
                    continue;
                }
                let centroid = [
                    (triangle[0][0] + triangle[1][0] + triangle[2][0]) / 3.0,
                    (triangle[0][1] + triangle[1][1] + triangle[2][1]) / 3.0,
                    (triangle[0][2] + triangle[1][2] + triangle[2][2]) / 3.0,
                ];
                let distance = ((centroid[0] - hit[0]).powi(2)
                    + (centroid[1] - hit[1]).powi(2)
                    + (centroid[2] - hit[2]).powi(2))
                .sqrt();
                if distance > brush {
                    continue;
                }
            }
            triangles.push(index);
        }
        let Some(target) = paint_target(self.paint_mode) else {
            return;
        };
        let Some(global) = self.active_model_index(part) else {
            return;
        };
        let Some(model) = self.models.get_mut(global) else {
            return;
        };
        if model.paint.len() != model.mesh.triangles.len() {
            model.paint.resize(model.mesh.triangles.len(), None);
        }
        let mut changed = false;
        for index in triangles {
            if model.paint.get(index).copied().flatten() != target {
                model.paint[index] = target;
                changed = true;
            }
        }
        if changed {
            self.selected = Some(part);
            self.refresh_mesh_cache();
            self.mark_settings_stale();
            self.invalidate_preview();
        }
    }

    pub(super) fn selected_paint_count(&self) -> usize {
        self.selected
            .and_then(|local| self.active_model(local))
            .map_or(0, |model| model.paint.iter().flatten().count())
    }

    pub(super) fn clear_selected_paint(&mut self) {
        let Some(index) = self
            .selected
            .and_then(|local| self.active_model_index(local))
        else {
            return;
        };
        let Some(model) = self.models.get_mut(index) else {
            return;
        };
        if model.paint.iter().all(Option::is_none) {
            return;
        }
        model.paint.fill(None);
        self.refresh_mesh_cache();
        self.mark_settings_stale();
        self.invalidate_preview();
    }

    pub(super) fn has_paint(&self) -> bool {
        self.models
            .iter()
            .any(|model| model.paint.iter().any(Option::is_some))
    }

    pub(super) fn painted_labels(&self) -> Vec<Vec<Option<PaintKind>>> {
        self.active_models()
            .iter()
            .filter_map(|index| self.models.get(*index))
            .map(|model| model.paint.clone())
            .collect()
    }

    pub(super) fn gizmo_center_radius(&self, index: usize) -> ([f32; 3], f32) {
        match self.packed.get(index) {
            Some(part) => {
                let centre = part_center_3d(part);
                let (min, max) = part.mesh.bounds();
                let dx = (max[0] - min[0]) as f32;
                let dy = (max[1] - min[1]) as f32;
                let dz = (max[2] - min[2]) as f32;
                let radius = (dx.max(dy).max(dz) * 0.55).max(12.0);
                (centre, radius)
            }
            None => ([0.0, 0.0, 0.0], 12.0),
        }
    }

    pub(super) fn pick_gizmo_handle(
        &self,
        index: usize,
        pointer: egui::Pos2,
        rect: egui::Rect,
        bed: BedShape,
    ) -> GizmoHandle {
        let (centre, radius) = self.gizmo_center_radius(index);
        let origin = self.view_point(bed, rect, centre);
        match self.transform_mode {
            TransformMode::Move => {
                let handles = [
                    (GizmoHandle::MoveX, [radius * 1.4, 0.0, 0.0]),
                    (GizmoHandle::MoveY, [0.0, radius * 1.4, 0.0]),
                    (GizmoHandle::MoveZ, [0.0, 0.0, radius * 0.9]),
                ];
                let mut best = (12.0_f32, GizmoHandle::None);
                for (handle, offset) in handles {
                    let tip = self.view_point(
                        bed,
                        rect,
                        [
                            centre[0] + offset[0],
                            centre[1] + offset[1],
                            centre[2] + offset[2],
                        ],
                    );
                    if (tip - origin).length() < 8.0 {
                        continue;
                    }
                    let d = distance_to_segment(pointer, origin, tip);
                    if d < best.0 {
                        best = (d, handle);
                    }
                }
                best.1
            }
            TransformMode::Rotate => {
                let mut best = (14.0_f32, GizmoHandle::None);
                for axis in 0..3 {
                    let d = self.ring_distance(index, axis, pointer, rect, bed);
                    if d < best.0 {
                        best = (d, GizmoHandle::RotateAxis(axis));
                    }
                }
                best.1
            }
            TransformMode::Scale => {
                let handles = [
                    [radius * 1.4, 0.0, 0.0],
                    [0.0, radius * 1.4, 0.0],
                    [0.0, 0.0, radius * 0.9],
                ];
                for offset in handles {
                    let tip = self.view_point(
                        bed,
                        rect,
                        [
                            centre[0] + offset[0],
                            centre[1] + offset[1],
                            centre[2] + offset[2],
                        ],
                    );
                    if (tip - origin).length() >= 8.0
                        && distance_to_segment(pointer, origin, tip) < 12.0
                    {
                        return GizmoHandle::Scale;
                    }
                }
                GizmoHandle::None
            }
        }
    }

    pub(super) fn begin_part_drag(
        &mut self,
        index: usize,
        handle: GizmoHandle,
        pointer: Option<egui::Pos2>,
        rect: egui::Rect,
        bed: BedShape,
    ) {
        self.snapshot_transforms();
        self.drag_part = Some(index);
        if let Some(t) = self.transforms.get(index).copied() {
            self.drag_start_offset = t.offset_mm;
            self.drag_start_lift = t.lift_mm;
        }
        match self.transform_mode {
            TransformMode::Move => {
                self.gizmo_handle = match handle {
                    GizmoHandle::MoveX | GizmoHandle::MoveY | GizmoHandle::MoveZ => handle,
                    _ => GizmoHandle::MovePlane,
                };
            }
            TransformMode::Rotate => {
                let axis = match handle {
                    GizmoHandle::RotateAxis(a) => a.min(2),
                    _ => self.nearest_ring_axis(index, pointer, rect, bed),
                };
                self.rotate_axis = axis;
                self.gizmo_handle = GizmoHandle::RotateAxis(axis);
                self.rotate_snap =
                    pointer.is_some_and(|p| self.ring_distance(index, axis, p, rect, bed) < 30.0);
                let (centre, _) = self.gizmo_center_radius(index);
                let origin = self.view_point(bed, rect, centre);
                self.rotate_start_angle = pointer
                    .map(|p| ((p.y - origin.y) as f64).atan2((p.x - origin.x) as f64))
                    .unwrap_or(0.0);
                self.rotate_base_deg = self
                    .transforms
                    .get(index)
                    .map_or(0.0, |t| t.rotation_deg[axis]);
            }
            TransformMode::Scale => {
                self.gizmo_handle = GizmoHandle::Scale;
            }
        }
    }

    /// Project a bed-space point with the current camera.
    pub(super) fn view_point(
        &self,
        bed: BedShape,
        rect: egui::Rect,
        point: [f32; 3],
    ) -> egui::Pos2 {
        let (centre, extent) = Self::bed_center_extent(bed);
        let scale = (rect.width().min(rect.height()) * 0.68 / extent.max(1.0)) * self.view_zoom;
        rect.center()
            + camera_screen_offset(point, centre, self.view_yaw, self.view_pitch, scale)
            + self.view_pan
    }

    pub(super) fn ring_point(&self, index: usize, axis: usize, angle: f32) -> [f32; 3] {
        let (centre, radius) = self.gizmo_center_radius(index);
        let (s, c) = angle.sin_cos();
        match axis {
            0 => [centre[0], centre[1] + radius * c, centre[2] + radius * s],
            1 => [centre[0] + radius * c, centre[1], centre[2] + radius * s],
            _ => [centre[0] + radius * c, centre[1] + radius * s, centre[2]],
        }
    }

    /// Distance in pixels from the pointer to a projected rotation ring.
    pub(super) fn ring_distance(
        &self,
        index: usize,
        axis: usize,
        pointer: egui::Pos2,
        rect: egui::Rect,
        bed: BedShape,
    ) -> f32 {
        let mut nearest = f32::INFINITY;
        let mut previous = self.view_point(bed, rect, self.ring_point(index, axis, 0.0));
        for step in 1..=48 {
            let angle = std::f32::consts::TAU * step as f32 / 48.0;
            let point = self.view_point(bed, rect, self.ring_point(index, axis, angle));
            nearest = nearest.min(distance_to_segment(pointer, previous, point));
            previous = point;
        }
        nearest
    }

    pub(super) fn nearest_ring_axis(
        &self,
        index: usize,
        pointer: Option<egui::Pos2>,
        rect: egui::Rect,
        bed: BedShape,
    ) -> usize {
        let Some(pointer) = pointer else {
            return 2;
        };
        let mut best = (f32::INFINITY, 2usize);
        for axis in 0..3 {
            let distance = self.ring_distance(index, axis, pointer, rect, bed);
            if distance < best.0 {
                best = (distance, axis);
            }
        }
        best.1
    }

    pub(super) fn drag_transform(
        &mut self,
        index: usize,
        delta: egui::Vec2,
        pointer: Option<egui::Pos2>,
        modifiers: egui::Modifiers,
        rect: egui::Rect,
        bed: BedShape,
    ) {
        let Some(transform) = self.transforms.get(index).copied() else {
            return;
        };
        let mut next = transform;
        let (_, extent) = Self::bed_center_extent(bed);
        let scale = (rect.width().min(rect.height()) * 0.68 / extent.max(1.0)) * self.view_zoom;
        let (centre_3d, _) = self.gizmo_center_radius(index);
        let origin_2d = self.view_point(bed, rect, centre_3d);
        match self.transform_mode {
            TransformMode::Move => match self.gizmo_handle {
                GizmoHandle::MoveX => {
                    let axis_px = self.view_point(
                        bed,
                        rect,
                        [centre_3d[0] + 1.0, centre_3d[1], centre_3d[2]],
                    ) - origin_2d;
                    if let Some(dx) = axis_drag_mm(delta, axis_px) {
                        let mut off_x = transform.offset_mm[0] + dx;
                        if modifiers.shift {
                            if let Some(base) = self.packed_base.get(index) {
                                off_x =
                                    snap_mm(base.position_mm[0] + off_x, 5.0) - base.position_mm[0];
                            }
                        }
                        next.offset_mm =
                            self.clamp_offset(bed, index, [off_x, transform.offset_mm[1]]);
                    }
                }
                GizmoHandle::MoveY => {
                    let axis_px = self.view_point(
                        bed,
                        rect,
                        [centre_3d[0], centre_3d[1] + 1.0, centre_3d[2]],
                    ) - origin_2d;
                    if let Some(dy) = axis_drag_mm(delta, axis_px) {
                        let mut off_y = transform.offset_mm[1] + dy;
                        if modifiers.shift {
                            if let Some(base) = self.packed_base.get(index) {
                                off_y =
                                    snap_mm(base.position_mm[1] + off_y, 5.0) - base.position_mm[1];
                            }
                        }
                        next.offset_mm =
                            self.clamp_offset(bed, index, [transform.offset_mm[0], off_y]);
                    }
                }
                GizmoHandle::MoveZ => {
                    let axis_px = self.view_point(
                        bed,
                        rect,
                        [centre_3d[0], centre_3d[1], centre_3d[2] + 1.0],
                    ) - origin_2d;
                    if let Some(dz) = axis_drag_mm(delta, axis_px) {
                        let max_z = self
                            .limits_view()
                            .map_or(300.0, |m| m.profile.bounds.max_z_mm);
                        let mut lift = (transform.lift_mm + dz).clamp(0.0, max_z);
                        if modifiers.shift {
                            lift = snap_mm(lift, 1.0).clamp(0.0, max_z);
                        } else if lift < 0.5 {
                            lift = 0.0;
                        }
                        next.lift_mm = lift;
                    }
                }
                _ => {
                    if let Some(world) =
                        bed_drag_delta(delta, self.view_yaw, self.view_pitch, scale)
                    {
                        let mut offset = [
                            transform.offset_mm[0] + world[0],
                            transform.offset_mm[1] + world[1],
                        ];
                        if modifiers.shift {
                            if let Some(base) = self.packed_base.get(index) {
                                offset[0] = snap_mm(base.position_mm[0] + offset[0], 5.0)
                                    - base.position_mm[0];
                                offset[1] = snap_mm(base.position_mm[1] + offset[1], 5.0)
                                    - base.position_mm[1];
                            }
                        }
                        next.offset_mm = self.clamp_offset(bed, index, offset);
                    }
                }
            },
            TransformMode::Rotate => {
                let axis = self.rotate_axis.min(2);
                let raw = if let Some(p) = pointer {
                    let cur_angle = ((p.y - origin_2d.y) as f64).atan2((p.x - origin_2d.x) as f64);
                    let mut diff = (cur_angle - self.rotate_start_angle).to_degrees();
                    while diff > 180.0 {
                        diff -= 360.0;
                    }
                    while diff < -180.0 {
                        diff += 360.0;
                    }
                    self.rotate_base_deg - diff
                } else {
                    transform.rotation_deg[axis] + delta.x as f64 * 0.6
                };
                let snap_active = self.rotate_snap && !modifiers.shift;
                next.rotation_deg[axis] = if snap_active {
                    (raw / 15.0).round() * 15.0
                } else {
                    raw
                };
            }
            TransformMode::Scale => {
                let factor = scale_drag_factor(delta);
                next.scale_xyz = transform.scale_xyz.map(|scale| {
                    let scaled = (scale * factor).clamp(0.1, 10.0);
                    if modifiers.shift {
                        (scaled * 20.0).round() / 20.0
                    } else {
                        scaled
                    }
                });
            }
        }
        if let Some(slot) = self.transforms.get_mut(index) {
            *slot = next;
        }
        self.apply_transform(index);
    }

    /// Draw the interactive move/rotate/scale handles and live drag readout of the selected part.
    pub(super) fn draw_transform_gizmo(
        &self,
        painter: &egui::Painter,
        rect: egui::Rect,
        bed: BedShape,
    ) {
        let Some(index) = self.selected else {
            return;
        };
        let Some(part) = self.packed.get(index) else {
            return;
        };
        let (centre, radius) = self.gizmo_center_radius(index);
        let origin = self.view_point(bed, rect, centre);
        let active_handle = if self.drag_part == Some(index) {
            self.gizmo_handle
        } else {
            self.hovered_gizmo
        };
        painter.circle_filled(origin, 3.5, Color32::WHITE);
        match self.transform_mode {
            TransformMode::Move | TransformMode::Scale => {
                let axes = [
                    (
                        GizmoHandle::MoveX,
                        [radius * 1.4, 0.0, 0.0],
                        Color32::from_rgb(232, 96, 96),
                        "X",
                    ),
                    (
                        GizmoHandle::MoveY,
                        [0.0, radius * 1.4, 0.0],
                        Color32::from_rgb(104, 200, 120),
                        "Y",
                    ),
                    (
                        GizmoHandle::MoveZ,
                        [0.0, 0.0, radius * 0.9],
                        Color32::from_rgb(104, 152, 240),
                        "Z",
                    ),
                ];
                for (handle, offset, colour, lbl) in axes {
                    let highlighted = if self.transform_mode == TransformMode::Scale {
                        active_handle == GizmoHandle::Scale
                    } else {
                        active_handle == handle
                    };
                    let tip = self.view_point(
                        bed,
                        rect,
                        [
                            centre[0] + offset[0],
                            centre[1] + offset[1],
                            centre[2] + offset[2],
                        ],
                    );
                    let width = if highlighted { 3.5_f32 } else { 2.2_f32 };
                    let draw_col = if highlighted { Color32::WHITE } else { colour };
                    painter.line_segment([origin, tip], egui::Stroke::new(width, draw_col));
                    if self.transform_mode == TransformMode::Scale {
                        let sz = if highlighted { 9.0 } else { 7.0 };
                        painter.rect_filled(
                            egui::Rect::from_center_size(tip, egui::vec2(sz, sz)),
                            1.0,
                            draw_col,
                        );
                    } else {
                        let dir = (tip - origin).normalized();
                        let perp = egui::vec2(-dir.y, dir.x);
                        let head = [
                            tip,
                            tip - dir * 9.0 + perp * 4.5,
                            tip - dir * 9.0 - perp * 4.5,
                        ];
                        if (tip - origin).length() > 10.0 {
                            painter.add(egui::Shape::convex_polygon(
                                head.to_vec(),
                                draw_col,
                                egui::Stroke::NONE,
                            ));
                        } else {
                            painter.circle_filled(tip, 3.5, draw_col);
                        }
                    }
                    painter.text(
                        tip + egui::vec2(5.0, -5.0),
                        Align2::LEFT_BOTTOM,
                        lbl,
                        FontId::monospace(10.5),
                        colour,
                    );
                }
            }
            TransformMode::Rotate => {
                for (axis, colour) in [
                    (0usize, Color32::from_rgb(232, 96, 96)),
                    (1, Color32::from_rgb(104, 200, 120)),
                    (2, Color32::from_rgb(104, 152, 240)),
                ] {
                    let points: Vec<egui::Pos2> = (0..=64)
                        .map(|step| {
                            let angle = std::f32::consts::TAU * step as f32 / 64.0;
                            self.view_point(bed, rect, self.ring_point(index, axis, angle))
                        })
                        .collect();
                    let active = active_handle == GizmoHandle::RotateAxis(axis)
                        || (self.drag_part == Some(index) && axis == self.rotate_axis);
                    let width: f32 = if active { 3.0 } else { 1.3 };
                    let stroke_col = if active { Color32::WHITE } else { colour };
                    painter.add(egui::Shape::closed_line(
                        points,
                        egui::Stroke::new(width, stroke_col),
                    ));
                }
            }
        }

        if self.drag_part == Some(index) {
            if let Some(t) = self.transforms.get(index) {
                let text = match self.transform_mode {
                    TransformMode::Move => {
                        if self.gizmo_handle == GizmoHandle::MoveZ {
                            format!("Z lift: {:.1} mm", t.lift_mm)
                        } else {
                            let dx = t.offset_mm[0] - self.drag_start_offset[0];
                            let dy = t.offset_mm[1] - self.drag_start_offset[1];
                            format!(
                                "X {:.1}  Y {:.1} mm  (Δ {:+.1}, {:+.1})",
                                part.position_mm[0], part.position_mm[1], dx, dy
                            )
                        }
                    }
                    TransformMode::Rotate => {
                        let axis_name = ["X", "Y", "Z"][self.rotate_axis.min(2)];
                        format!(
                            "Rotate {axis_name}: {:.0}°{}",
                            t.rotation_deg[self.rotate_axis.min(2)],
                            if self.rotate_snap { " (snap 15°)" } else { "" }
                        )
                    }
                    TransformMode::Scale => {
                        let (min, max) = part.mesh.bounds();
                        let [sx, sy, sz] = t.scale_xyz.map(|scale| scale * 100.0);
                        let scale_text = if (sx - sy).abs() < 0.05 && (sx - sz).abs() < 0.05 {
                            format!("{sx:.0}%")
                        } else {
                            format!("{sx:.0}/{sy:.0}/{sz:.0}%")
                        };
                        format!(
                            "Scale: {scale_text}  ({:.1} × {:.1} × {:.1} mm)",
                            max[0] - min[0],
                            max[1] - min[1],
                            max[2] - min[2]
                        )
                    }
                };
                let pill_pos = origin + egui::vec2(16.0, -28.0);
                let galley = painter.layout_no_wrap(
                    text,
                    FontId::monospace(11.5),
                    Color32::from_rgb(245, 248, 252),
                );
                let pill_rect =
                    egui::Rect::from_min_size(pill_pos, galley.size() + egui::vec2(12.0, 6.0));
                painter.rect_filled(
                    pill_rect,
                    5.0,
                    Color32::from_rgba_unmultiplied(15, 20, 28, 225),
                );
                painter.rect_stroke(
                    pill_rect,
                    5.0,
                    egui::Stroke::new(1.0_f32, Color32::from_rgb(90, 120, 155)),
                    egui::StrokeKind::Inside,
                );
                painter.galley(pill_pos + egui::vec2(6.0, 3.0), galley, Color32::WHITE);
            }
        }
    }

    /// Keyboard editing: M move, R rotate, S scale, H overhangs, A auto-arrange, Shift+F
    /// place on face, Ctrl+D duplicate, and Ctrl+Z / Ctrl+Y for the transform history.
    pub(super) fn apply_part_keys(&mut self, ui: &egui::Ui) {
        let (mode, arrange, face, overhangs, duplicate, undo, redo) = ui.input(|input| {
            let command = input.modifiers.command;
            (
                if input.key_pressed(egui::Key::M) {
                    Some(TransformMode::Move)
                } else if input.key_pressed(egui::Key::R) {
                    Some(TransformMode::Rotate)
                } else if input.key_pressed(egui::Key::S) {
                    Some(TransformMode::Scale)
                } else {
                    None
                },
                input.key_pressed(egui::Key::A),
                input.modifiers.shift && input.key_pressed(egui::Key::F),
                !input.modifiers.command && !input.modifiers.alt && input.key_pressed(egui::Key::H),
                command && input.key_pressed(egui::Key::D),
                command && input.key_pressed(egui::Key::Z),
                command && input.key_pressed(egui::Key::Y),
            )
        });
        if let Some(mode) = mode {
            self.transform_mode = mode;
        }
        if arrange {
            self.auto_arrange();
        }
        if face {
            self.pending_face = true;
            self.measure_mode = false;
            self.clear_measurement();
            self.set_notice(Notice::Info(
                "Click a face to place it on the bed".to_string(),
            ));
        }
        if overhangs && !self.show_layers && !self.packed.is_empty() {
            self.show_overhangs = !self.show_overhangs;
        }
        if duplicate {
            self.duplicate_selected();
        }
        if undo && !self.undo_transform() && !self.apply_undo() {
            self.set_notice(Notice::Info("Nothing to undo".to_string()));
        }
        if redo && !self.redo_transform() && !self.apply_redo() {
            self.set_notice(Notice::Info("Nothing to redo".to_string()));
        }
    }
}

/// Shortest distance from `point` to the segment from `a` to `b`.
pub(super) fn distance_to_segment(point: egui::Pos2, a: egui::Pos2, b: egui::Pos2) -> f32 {
    let ab = b - a;
    let length_sq = ab.length_sq();
    if length_sq <= f32::EPSILON {
        return (point - a).length();
    }
    let t = ((point - a).dot(ab) / length_sq).clamp(0.0, 1.0);
    (point - (a + ab * t)).length()
}
