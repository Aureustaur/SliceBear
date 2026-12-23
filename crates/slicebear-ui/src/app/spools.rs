//! Extracted spools helpers for `SliceBearApp`.

use super::*;

impl SliceBearApp {
    /// Save the spool list after a change. A failure keeps the list in memory and
    /// tells the user, so the current session still works.
    pub(super) fn persist_inventory(&mut self) {
        let Some(path) = self.inventory_path.clone() else {
            return;
        };
        if let Err(error) = self.inventory.save(&path) {
            self.set_notice(Notice::Error(format!(
                "Cannot save the filament inventory: {error}"
            )));
        }
    }

    /// The selected spool and the grams the last slice needs. Only a started print
    /// subtracts this from the stock.
    pub(super) fn spool_usage(&self) -> Option<(u64, f64)> {
        let id = self.inventory.selected?;
        let grams = self.report.as_ref()?.stats.filament_g;
        (grams > 0.0 && self.inventory.get(id).is_some()).then_some((id, grams))
    }

    pub(super) fn sync_logged_job_completion(
        profile: &config::MachineProfile,
        filename: &str,
        base_url: &str,
        job_id: i64,
    ) -> Result<String, String> {
        let timeout = std::time::Duration::from_secs(24 * 60 * 60);
        match dispatch::wait_for_completion(profile, filename, timeout) {
            PrintOutcome::Completed => benchbear::mark_print_job_done(base_url, job_id)
                .map(|_| format!("Marked BenchBear print job #{job_id} done"))
                .map_err(|error| format!("BenchBear completion sync failed: {error}")),
            PrintOutcome::Stopped(state) => Err(format!(
                "BenchBear print job #{job_id} not marked done: printer reported {state}"
            )),
            PrintOutcome::TimedOut => Err(format!(
                "BenchBear job #{job_id} was not marked done: no completion in 24 hours"
            )),
        }
    }

    pub(super) fn benchbear_base_url(&self) -> String {
        let base = std::env::var("BENCHBEAR_URL")
            .ok()
            .filter(|v| !v.trim().is_empty())
            .unwrap_or_else(|| {
                let u = self.benchbear_url.trim();
                if u.is_empty() {
                    "http://127.0.0.1:8090".to_string()
                } else {
                    u.to_string()
                }
            });
        base.trim_end_matches('/').to_string()
    }

    /// Append a late status to the visible info message, or show it when no notice is
    /// visible. A visible error stays in place.
    pub(super) fn append_notice(&mut self, detail: &str) {
        match &mut self.notice {
            Some(Notice::Info(text)) => {
                if !text.is_empty() {
                    text.push_str("; ");
                }
                text.push_str(detail);
            }
            Some(Notice::Error(_)) => {}
            None => self.notice = Some(Notice::Info(detail.to_string())),
        }
    }

    pub(super) fn poll_benchbear_job(&mut self) {
        let mut results = Vec::new();
        self.benchbear_job_rxs.retain(|rx| loop {
            match rx.try_recv() {
                Ok(result) => results.push(result),
                Err(mpsc::TryRecvError::Empty) => return true,
                Err(mpsc::TryRecvError::Disconnected) => return false,
            }
        });
        for result in results {
            match result {
                Ok(message) => {
                    self.benchbear_detected = Some(true);
                    self.benchbear_status = Some(message.clone());
                    self.append_notice(&message);
                }
                Err(error) => {
                    self.benchbear_status = Some(error.clone());
                    self.append_notice(&error);
                }
            }
        }
    }

    pub(super) fn start_benchbear_sync(&mut self, ctx: &egui::Context, push_from_benchbear: bool) {
        if self.benchbear_rx.is_some() {
            return;
        }
        if !push_from_benchbear {
            if let Some(path) = crate::prefs::inventory_path() {
                let _ = self.inventory.save(&path);
            }
        }
        let base = self.benchbear_base_url();
        let endpoint = if push_from_benchbear {
            format!("{base}/api/printing/slicebear/push")
        } else {
            format!("{base}/api/printing/slicebear/sync")
        };
        let (tx, rx) = mpsc::channel();
        self.benchbear_rx = Some(rx);
        self.benchbear_status = Some(if push_from_benchbear {
            "Getting spools from BenchBear...".to_string()
        } else {
            "Sending spools and printers to BenchBear...".to_string()
        });
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let agent = ureq::AgentBuilder::new()
                .timeout(std::time::Duration::from_secs(4))
                .build();
            let result = match agent.post(&endpoint).call() {
                Ok(_) => {
                    let msg = if push_from_benchbear {
                        "Merged spools from BenchBear and reloaded filament.toml.".to_string()
                    } else {
                        "Sent spools and printer profiles to BenchBear.".to_string()
                    };
                    Ok((push_from_benchbear, msg))
                }
                Err(ureq::Error::Status(code, resp)) => {
                    let detail = resp.into_string().unwrap_or_default();
                    let detail = detail.trim();
                    if detail.is_empty() {
                        Err(format!(
                            "BenchBear returned HTTP {code}. Local filament.toml was kept."
                        ))
                    } else {
                        Err(format!("BenchBear HTTP {code}: {detail}"))
                    }
                }
                Err(ureq::Error::Transport(_)) => Err(format!(
                    "BenchBear is offline at {base}. Local filament.toml was kept."
                )),
            };
            let _ = tx.send(result);
            ctx.request_repaint();
        });
    }

    pub(super) fn poll_benchbear(&mut self) {
        let Some(rx) = &self.benchbear_rx else {
            return;
        };
        match rx.try_recv() {
            Ok(Ok((reload, msg))) => {
                self.benchbear_rx = None;
                self.benchbear_detected = Some(true);
                if reload {
                    if let Some(path) = crate::prefs::inventory_path() {
                        self.inventory = Inventory::load(&path);
                    }
                }
                self.benchbear_status = Some(msg.clone());
                self.set_notice(Notice::Info(msg));
            }
            Ok(Err(err)) => {
                self.benchbear_rx = None;
                if err.contains("offline") {
                    self.benchbear_detected = Some(false);
                } else {
                    self.benchbear_detected = Some(true);
                }
                self.benchbear_status = Some(err.clone());
                self.set_notice(Notice::Error(err));
            }
            Err(mpsc::TryRecvError::Empty) => {}
            Err(mpsc::TryRecvError::Disconnected) => {
                self.benchbear_rx = None;
            }
        }
    }

    pub(super) fn poll_link_fetch(&mut self) {
        let result = self.link_fetch.as_ref().map(Receiver::try_recv);
        match result {
            Some(Ok(Ok(info))) => {
                self.link_fetch = None;
                self.apply_product_info(info);
            }
            Some(Ok(Err(error))) => {
                self.link_fetch = None;
                self.link_error = Some(error);
            }
            Some(Err(mpsc::TryRecvError::Disconnected)) => {
                self.link_fetch = None;
                self.link_error = Some("The link reader stopped".to_string());
            }
            Some(Err(mpsc::TryRecvError::Empty)) | None => {}
        }
    }

    pub(super) fn apply_product_info(&mut self, info: ProductInfo) {
        let material = self.catalog.as_ref().and_then(|catalog| {
            if info.material.is_empty() {
                return None;
            }
            catalog
                .materials
                .iter()
                .find(|material| {
                    material.id == info.material
                        || material.name.to_ascii_lowercase().contains(&info.material)
                })
                .map(|material| material.id.clone())
        });
        let Some(draft) = self.spool_edit.as_mut() else {
            return;
        };
        if !info.title.is_empty() {
            draft.name = info.title;
        }
        if !info.color_name.is_empty() {
            draft.color_name = info.color_name;
        }
        if !info.color_hex.is_empty() {
            draft.color = info.color_hex;
        }
        if let Some(id) = material {
            draft.material = id;
        }
        if let Some(weight) = info.weight_g {
            let was_full = draft.id.is_none() || (draft.remaining_g - draft.full_g).abs() < 0.01;
            draft.full_g = weight;
            if was_full {
                draft.remaining_g = weight;
            }
            draft.remaining_g = draft.remaining_g.min(weight);
        }
        self.link_error = None;
    }

    pub(super) fn draw_inventory(&mut self, ctx: &egui::Context) {
        if !self.inventory_open {
            return;
        }
        let mut open = true;
        egui::Window::new("Filament inventory")
            .id(Id::new("filament-inventory"))
            .open(&mut open)
            .default_width(500.0)
            .resizable(false)
            .collapsible(false)
            .show(ctx, |ui| {
                egui::ScrollArea::vertical()
                    .max_height(560.0)
                    .show(ui, |ui| self.inventory_body(ui, ctx));
            });
        self.inventory_open = open;
    }

    pub(super) fn spools_page(&mut self, ctx: &egui::Context) {
        egui::CentralPanel::default().show(ctx, |ui| {
            egui::ScrollArea::vertical().show(ui, |ui| {
                ui.set_max_width(760.0);
                ui.add_space(6.0);
                self.inventory_body(ui, ctx);
            });
        });
    }

    pub(super) fn inventory_body(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let palette = UiPalette::from_visuals(ui.visuals());
        ui.label(RichText::new("Spools").strong());
        ui.label(
            RichText::new("A print subtracts its estimated filament when the printer starts it.")
                .small()
                .color(palette.muted_text),
        );
        ui.add_space(4.0);
        let bb_busy = self.benchbear_rx.is_some();
        ui.horizontal(|ui| {
            if ui
                .add_enabled(!bb_busy, egui::Button::new("Send to BenchBear"))
                .on_hover_text("Import SliceBear spools and printer profiles into BenchBear (POST /api/printing/slicebear/sync)")
                .clicked()
            {
                self.start_benchbear_sync(ctx, false);
            }
            if ui
                .add_enabled(!bb_busy, egui::Button::new("Get from BenchBear"))
                .on_hover_text("Merge BenchBear spools into filament.toml and reload (POST /api/printing/slicebear/push)")
                .clicked()
            {
                self.start_benchbear_sync(ctx, true);
            }
        });
        if let Some(status) = &self.benchbear_status {
            ui.label(RichText::new(status).small().color(palette.muted_text));
        }
        ui.add_space(4.0);
        let spools = self.inventory.spools.clone();
        if spools.is_empty() {
            ui.label("No spools yet. Add one below.");
        }
        let mut edit: Option<Spool> = None;
        let mut delete: Option<u64> = None;
        let mut use_spool: Option<u64> = None;
        let mut confirm: Option<u64> = None;
        let mut cancel_delete = false;
        for spool in &spools {
            let material_name = self
                .catalog
                .as_ref()
                .map(|catalog| catalog.material_name(&spool.material).to_string())
                .unwrap_or_else(|| spool.material.clone());
            ui.horizontal(|ui| {
                spool_swatch(ui, spool.color32(), 12.0);
                ui.vertical(|ui| {
                    ui.label(RichText::new(short_message(&spool.name, 40)).strong())
                        .on_hover_text(&spool.name);
                    ui.label(
                        RichText::new(format!(
                            "{} · {:.0} / {:.0} g",
                            material_name, spool.remaining_g, spool.full_g
                        ))
                        .small()
                        .color(palette.muted_text),
                    );
                    if let Some(summary) = spool.calibration_summary() {
                        ui.label(
                            RichText::new(format!("Default: {summary}"))
                                .small()
                                .color(palette.ok_text),
                        );
                    }
                    for (machine_id, summary) in spool.machine_summaries() {
                        ui.label(
                            RichText::new(format!("{machine_id}: {summary}"))
                                .small()
                                .color(palette.ok_text),
                        );
                    }
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.small_button("Delete").clicked() {
                        delete = Some(spool.id);
                    }
                    if ui.small_button("Edit").clicked() {
                        edit = Some(spool.clone());
                    }
                    if ui.small_button("Use").clicked() {
                        use_spool = Some(spool.id);
                    }
                });
            });
            ui.add(
                egui::ProgressBar::new(spool.percent_left())
                    .text(format!("{:.0}% left", spool.percent_left() * 100.0)),
            );
            if !spool.link.is_empty() {
                ui.hyperlink_to("Product page", &spool.link);
            }
            if self.spool_delete == Some(spool.id) {
                ui.horizontal(|ui| {
                    ui.colored_label(palette.error_text, "Delete this spool?");
                    if ui.button("Yes, delete").clicked() {
                        confirm = Some(spool.id);
                    }
                    if ui.button("Cancel").clicked() {
                        cancel_delete = true;
                    }
                });
            }
            ui.separator();
        }
        if let Some(spool) = edit {
            self.spool_edit = Some(SpoolEdit::from_spool(&spool, &self.machine_id));
            self.link_error = None;
        }
        if let Some(id) = delete {
            self.spool_delete = Some(id);
        }
        if let Some(id) = use_spool {
            self.inventory.selected = Some(id);
            if let Some(material) = self.inventory.get(id).map(|spool| spool.material.clone()) {
                if !material.is_empty() && material != self.material_id {
                    self.material_id = material;
                    self.mark_settings_stale();
                }
            }
            self.persist_inventory();
        }
        if let Some(id) = confirm {
            self.inventory.remove(id);
            self.spool_delete = None;
            self.persist_inventory();
        }
        if cancel_delete {
            self.spool_delete = None;
        }
        ui.add_space(4.0);
        if self.spool_edit.is_none() && ui.button("+ Add spool").clicked() {
            self.spool_edit = Some(SpoolEdit::new(&self.material_id, &self.machine_id));
            self.link_error = None;
        }
        if let Some(draft) = self.spool_edit.take() {
            self.spool_form(ui, ctx, draft);
        }
        ui.add_space(12.0);
    }

    pub(super) fn spool_form(
        &mut self,
        ui: &mut egui::Ui,
        ctx: &egui::Context,
        mut draft: SpoolEdit,
    ) {
        let palette = UiPalette::from_visuals(ui.visuals());
        ui.separator();
        ui.label(
            RichText::new(if draft.id.is_some() {
                "Edit spool"
            } else {
                "New spool"
            })
            .strong(),
        );
        ui.horizontal(|ui| {
            ui.label("Name");
            ui.add(
                egui::TextEdit::singleline(&mut draft.name)
                    .desired_width((ui.available_width() - 8.0).max(140.0))
                    .hint_text("e.g. Prusament PLA Galaxy Black"),
            );
        });
        let materials = self
            .catalog
            .as_ref()
            .map(|catalog| {
                catalog
                    .materials
                    .iter()
                    .map(|material| (material.id.clone(), material.name.clone()))
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        let material_label = materials
            .iter()
            .find(|(id, _)| *id == draft.material)
            .map(|(_, name)| name.clone())
            .unwrap_or_else(|| draft.material.clone());
        ui.horizontal(|ui| {
            ui.label("Material");
            egui::ComboBox::from_id_salt("spool-material")
                .selected_text(material_label)
                .show_ui(ui, |ui| {
                    for (id, name) in &materials {
                        ui.selectable_value(&mut draft.material, id.clone(), name);
                    }
                });
        });
        ui.horizontal(|ui| {
            ui.label("Color");
            ui.add(
                egui::TextEdit::singleline(&mut draft.color_name)
                    .desired_width(110.0)
                    .hint_text("Black"),
            );
            let [r, g, b] = crate::inventory::hex_to_rgb(&draft.color).unwrap_or([201, 205, 212]);
            spool_swatch(ui, Color32::from_rgb(r, g, b), 12.0);
            ui.add(
                egui::TextEdit::singleline(&mut draft.color)
                    .desired_width(84.0)
                    .hint_text("#RRGGBB"),
            );
        });
        ui.horizontal(|ui| {
            ui.label("Full");
            ui.add(
                egui::DragValue::new(&mut draft.full_g)
                    .range(1.0..=100_000.0)
                    .suffix(" g")
                    .speed(10.0),
            );
            ui.label("Remaining");
            ui.add(
                egui::DragValue::new(&mut draft.remaining_g)
                    .range(0.0..=draft.full_g)
                    .suffix(" g")
                    .speed(10.0),
            );
        });
        ui.horizontal(|ui| {
            ui.label("Link");
            ui.add(
                egui::TextEdit::singleline(&mut draft.link)
                    .desired_width((ui.available_width() - 8.0).max(120.0))
                    .hint_text("https://..."),
            );
        });
        ui.horizontal(|ui| {
            let fetching = self.link_fetch.is_some();
            if ui
                .add_enabled(
                    !fetching && !draft.link.trim().is_empty(),
                    egui::Button::new(if fetching {
                        "Fetching..."
                    } else {
                        "Fetch details"
                    }),
                )
                .clicked()
            {
                let url = draft.link.trim().to_string();
                let (tx, rx) = mpsc::channel();
                self.link_fetch = Some(rx);
                self.link_error = None;
                let ctx = ctx.clone();
                std::thread::spawn(move || {
                    let result = product_link::fetch(&url);
                    let _ = tx.send(result);
                    ctx.request_repaint();
                });
            }
            if fetching {
                ui.spinner();
            }
            ui.label(
                RichText::new("Reads the page title. Some shops block it; check the result.")
                    .small()
                    .color(palette.muted_text),
            );
        });
        if let Some(error) = &self.link_error {
            ui.colored_label(palette.error_text, error);
        }
        egui::CollapsingHeader::new("Calibrated overrides (optional)")
            .id_salt(("spool-cal", draft.id.unwrap_or(0)))
            .show(ui, |ui| {
                ui.label(
                    RichText::new(
                        "Tune settings per printer (recommended) or as a spool-wide fallback.",
                    )
                    .small()
                    .color(palette.muted_text),
                );
                let mut scopes: Vec<(String, String)> =
                    vec![(String::new(), "All printers (spool default)".to_string())];
                if let Some(catalog) = &self.catalog {
                    for machine in &catalog.machines {
                        scopes.push((
                            machine.id.clone(),
                            format!("{} ({})", machine.name, machine.id),
                        ));
                    }
                }
                for key in draft.machines.keys() {
                    if !scopes.iter().any(|(id, _)| id == key) {
                        scopes.push((key.clone(), key.clone()));
                    }
                }
                let scope_label = scopes
                    .iter()
                    .find(|(id, _)| *id == draft.edit_scope)
                    .map(|(_, lbl)| lbl.clone())
                    .unwrap_or_else(|| draft.edit_scope.clone());
                ui.horizontal(|ui| {
                    ui.label("Printer scope");
                    egui::ComboBox::from_id_salt(("spool-cal-scope", draft.id.unwrap_or(0)))
                        .selected_text(scope_label)
                        .show_ui(ui, |ui| {
                            for (id, lbl) in &scopes {
                                ui.selectable_value(&mut draft.edit_scope, id.clone(), lbl);
                            }
                        });
                });
                let scope = draft.edit_scope.clone();
                let mut current = if scope.is_empty() {
                    draft.defaults.clone()
                } else {
                    draft.machines.get(&scope).cloned().unwrap_or_default()
                };
                let mut edit_opt = |label: &str,
                                    slot: &mut Option<f64>,
                                    default_val: f64,
                                    range: std::ops::RangeInclusive<f64>,
                                    speed: f64,
                                    suffix: &str,
                                    decimals: usize| {
                    ui.horizontal(|ui| {
                        let mut enabled = slot.is_some();
                        if ui.checkbox(&mut enabled, label).changed() {
                            *slot = enabled.then_some(default_val);
                        }
                        if let Some(val) = slot {
                            ui.add(
                                egui::DragValue::new(val)
                                    .range(range)
                                    .speed(speed)
                                    .fixed_decimals(decimals)
                                    .suffix(suffix),
                            );
                        }
                    });
                };
                edit_opt(
                    "Nozzle temp",
                    &mut current.nozzle_temp_c,
                    210.0,
                    150.0..=300.0,
                    1.0,
                    " °C",
                    0,
                );
                edit_opt(
                    "Bed temp",
                    &mut current.bed_temp_c,
                    60.0,
                    0.0..=130.0,
                    1.0,
                    " °C",
                    0,
                );
                edit_opt(
                    "Flow ratio",
                    &mut current.flow_ratio,
                    1.0,
                    0.5..=1.5,
                    0.01,
                    "",
                    2,
                );
                edit_opt(
                    "Max volumetric flow",
                    &mut current.max_volumetric_flow_mm3_s,
                    14.0,
                    0.1..=60.0,
                    0.2,
                    " mm³/s",
                    1,
                );
                edit_opt(
                    "Pressure advance",
                    &mut current.pressure_advance,
                    0.04,
                    0.0..=2.0,
                    0.002,
                    "",
                    3,
                );
                edit_opt(
                    "Retract",
                    &mut current.retract_mm,
                    1.0,
                    0.0..=5.0,
                    0.1,
                    " mm",
                    2,
                );
                edit_opt("Wipe", &mut current.wipe_mm, 1.0, 0.0..=20.0, 0.1, " mm", 1);
                if ui.small_button("Clear scope overrides").clicked() {
                    current = SpoolCalibration::default();
                }
                if scope.is_empty() {
                    draft.defaults = current;
                } else if current.is_empty() {
                    draft.machines.remove(&scope);
                } else {
                    draft.machines.insert(scope, current);
                }
            });
        let mut save = false;
        let mut cancel = false;
        ui.horizontal(|ui| {
            if ui
                .add(egui::Button::new(RichText::new("Save spool").strong()))
                .clicked()
            {
                save = true;
            }
            if ui.button("Cancel").clicked() {
                cancel = true;
            }
        });
        // Keep the buttons away from the window edge, so a frame or pause does not
        // take the click before the button sees it.
        ui.add_space(12.0);
        if cancel {
            self.spool_edit = None;
            self.link_error = None;
            return;
        }
        if save {
            let existing = draft.id;
            let material = draft.material.clone();
            let spool = draft.into_spool();
            let id = existing.unwrap_or(0);
            if existing.is_some() {
                let mut updated = spool;
                updated.id = id;
                self.inventory.update(updated);
                self.inventory.selected = Some(id);
            } else {
                let id = self.inventory.add(spool);
                self.inventory.selected = Some(id);
            }
            self.persist_inventory();
            if !material.is_empty() && material != self.material_id {
                self.material_id = material;
                self.mark_settings_stale();
            }
            self.spool_edit = None;
            self.link_error = None;
        } else {
            self.spool_edit = Some(draft);
        }
    }
}

/// Cut a long message so it fits one line. The full text stays in the tooltip.
/// A small crisp colour square for a spool. A glyph would show as a missing box
/// in some fonts, and a black glyph would vanish on the dark window.
pub(super) fn spool_swatch(ui: &mut egui::Ui, color: Color32, size: f32) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(size, size), Sense::hover());
    ui.painter().rect_filled(rect, 2.0, color);
    ui.painter().rect_stroke(
        rect,
        2.0,
        egui::Stroke::new(1.0_f32, Color32::from_gray(120)),
        egui::StrokeKind::Inside,
    );
}
