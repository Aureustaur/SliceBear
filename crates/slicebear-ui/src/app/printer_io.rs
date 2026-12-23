//! Extracted printer io helpers for `SliceBearApp`.

use super::*;

impl SliceBearApp {
    pub(super) fn drain_dispatch(&mut self) {
        let result = self.dispatch_rx.as_ref().map(Receiver::try_recv);
        let Some(result) = result else {
            return;
        };
        if matches!(result, Err(mpsc::TryRecvError::Empty)) {
            return;
        }
        let saved = self.dispatch_saved.take();
        let prompt_open = saved.as_ref().is_some_and(|saved| {
            self.save_prompt.as_ref().is_some_and(|prompt| {
                matches!(&prompt.source, SaveSource::Gcode { saved: target } if target == saved)
            })
        });
        match result {
            Ok(Ok(report)) => {
                self.dispatch_rx = None;
                if prompt_open {
                    self.save_prompt = None;
                }
                let mut message = format!("Sent {} to {}", report.filename, report.target);
                if report.woke {
                    message.push_str("; printer woken");
                }
                if report.started {
                    message.push_str("; print started");
                }
                if let Some((id, grams)) = self.pending_stock.take() {
                    if report.started {
                        if let Some(stock) = self.inventory.take_grams(id, grams) {
                            message.push_str(&format!(
                                "; used {:.1} g of {}, {:.0} g left",
                                stock.used_g, stock.name, stock.left_g
                            ));
                            if stock.short {
                                message.push_str(" (the spool is empty)");
                            }
                            if let Some(path) = self.inventory_path.clone() {
                                if let Err(error) = self.inventory.save(&path) {
                                    message.push_str(&format!(
                                        "; cannot save the spool list: {error}"
                                    ));
                                }
                            }
                        }
                    } else {
                        message.push_str("; stock not changed because the print did not start");
                    }
                }
                // Ask for the printer state at once so the panel shows the new job.
                self.printer_status = None;
                self.printer_error = None;
                self.status_poll_at = Some(std::time::Instant::now());
                // Replace an earlier send error so a successful retry is visible.
                self.notice = Some(Notice::Info(message));
            }
            Ok(Err(error)) => {
                self.dispatch_rx = None;
                self.pending_stock = None;
                let message = format!("Cannot send: {error}");
                if prompt_open {
                    if let Some(prompt) = self.save_prompt.as_mut() {
                        prompt.error = Some(message.clone());
                    }
                }
                self.set_notice(Notice::Error(message));
            }
            Err(mpsc::TryRecvError::Empty) => {}
            Err(mpsc::TryRecvError::Disconnected) => {
                self.dispatch_rx = None;
                self.pending_stock = None;
                let message = "The send stopped without a result".to_string();
                if prompt_open {
                    if let Some(prompt) = self.save_prompt.as_mut() {
                        prompt.error = Some(message.clone());
                    }
                }
                self.set_notice(Notice::Error(message));
            }
        }
    }

    /// The printer block: where the file goes, what the printer is doing, and the send
    /// button. Returns (send clicked, refresh clicked). Empty when the machine has no
    /// destination, so an offline profile shows nothing.
    pub(super) fn printer_panel(&mut self, ui: &mut egui::Ui) -> (bool, bool) {
        let send = false;
        let mut refresh = false;
        let Some(destination) = self.printer_destination() else {
            return (false, false);
        };
        let palette = UiPalette::from_visuals(ui.visuals());
        ui.add_space(6.0);
        ui.separator();
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            ui.label(RichText::new("Printer").strong());
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui
                    .add_enabled(
                        self.status_rx.is_none(),
                        egui::Button::new("Refresh").small(),
                    )
                    .on_hover_text("Ask the printer for its state now")
                    .clicked()
                {
                    refresh = true;
                }
                if self.dispatch_rx.is_some() {
                    ui.spinner();
                }
            });
        });
        ui.label(
            RichText::new(&destination)
                .small()
                .color(palette.muted_text),
        );
        match (&self.printer_status, &self.printer_error) {
            (Some(status), _) => {
                ui.colored_label(palette.ok_text, status_text(status));
            }
            (None, Some(error)) => {
                // Show the reason inline, not only on hover: a tooltip cannot be reached
                // from the keyboard and it is the one line the user needs.
                ui.colored_label(palette.warn_text, "Offline");
                ui.label(
                    RichText::new(short_message(error, 120))
                        .small()
                        .color(palette.subtle_text),
                )
                .on_hover_text(error);
            }
            (None, None) => {
                ui.label(
                    RichText::new("Checking...")
                        .small()
                        .color(palette.subtle_text),
                );
            }
        }
        (send, refresh)
    }

    /// Send the last slice without opening the save window. The upload uses the file
    /// written for the active plate, so a plate switch cannot send another plate's name.
    pub(super) fn send_current_slice(&mut self, ctx: &egui::Context) {
        if self.dispatch_rx.is_some() {
            self.set_notice(Notice::Info(
                "Wait for the current send to finish".to_string(),
            ));
            return;
        }
        let Some(target) = self.last_sliced_path() else {
            self.set_notice(Notice::Error("Slice a plate before sending".to_string()));
            return;
        };
        let Some(profile) = self
            .catalog
            .as_ref()
            .and_then(|catalog| catalog.machine(&self.machine_id))
            .map(|machine| machine.profile.clone())
        else {
            self.set_notice(Notice::Error(
                "The selected machine profile is not loaded".to_string(),
            ));
            return;
        };
        if profile.network.is_none() {
            self.set_notice(Notice::Error(
                "This machine has no [network] block to send to".to_string(),
            ));
            return;
        }
        let gcode = match std::fs::read_to_string(&target) {
            Ok(gcode) => gcode,
            Err(error) => {
                return self.set_notice(Notice::Error(format!(
                    "Cannot read {}: {error}",
                    target.display()
                )))
            }
        };
        let file_name = target
            .file_name()
            .map(|name| name.to_string_lossy().to_string())
            .unwrap_or_else(|| target.display().to_string());
        let auto_start = self.auto_start_on_send;
        let completion_sync = self.benchbear_sync_job_completion
            && matches!(
                profile
                    .network
                    .as_ref()
                    .map(|network| network.protocol.as_str()),
                Some("moonraker" | "octoprint")
            );
        self.pending_stock = self.spool_usage();
        let log_request = if self.benchbear_log_jobs {
            self.report.as_ref().map(|report| {
                let minutes = ((report.stats.print_seconds / 60.0).round() as i64).max(1);
                (
                    self.benchbear_base_url(),
                    benchbear::PrintJobLog {
                        title: file_name.clone(),
                        file_path: target.display().to_string(),
                        machine_id: self.machine_id.clone(),
                        spool_id: self.inventory.selected,
                        grams_used: report.stats.filament_g,
                        minutes,
                        started: auto_start,
                    },
                )
            })
        } else {
            None
        };
        let (log_tx, log_rx) = mpsc::channel();
        if log_request.is_some() {
            self.benchbear_job_rxs.push(log_rx);
        }
        let (tx, rx) = mpsc::channel();
        self.dispatch_rx = Some(rx);
        self.dispatch_saved = Some(target.clone());
        self.notice = Some(Notice::Info(format!("Sending {file_name}...")));
        let ctx = ctx.clone();
        let mut profile = profile;
        if let Some(net) = profile.network.as_mut() {
            net.auto_start_print = auto_start;
        }
        let log_request = log_request.map(|(base, job)| (base, job, log_tx));
        std::thread::spawn(move || {
            let outcome =
                dispatch::send(&profile, &gcode, &target).map_err(|error| error.to_string());
            let sent = outcome.is_ok();
            let started = outcome
                .as_ref()
                .map(|report| report.started)
                .unwrap_or(false);
            let _ = tx.send(outcome);
            ctx.request_repaint();
            if !sent {
                return;
            }
            if let Some((base, mut job, log_tx)) = log_request {
                job.started = started;
                match benchbear::log_print_job(&base, &job) {
                    Ok(logged) => {
                        let message = match logged.id {
                            Some(id) => format!("Logged print job to BenchBear (#{id})"),
                            None => "Logged print job to BenchBear".to_string(),
                        };
                        let _ = log_tx.send(Ok(message));
                        ctx.request_repaint();
                        if completion_sync {
                            if let Some(job_id) = logged.id {
                                let message = Self::sync_logged_job_completion(
                                    &profile, &job.title, &base, job_id,
                                );
                                let _ = log_tx.send(message);
                                ctx.request_repaint();
                            }
                        }
                    }
                    Err(error) => {
                        let _ = log_tx.send(Err(format!("BenchBear job log failed: {error}")));
                        ctx.request_repaint();
                    }
                }
            }
        });
    }

    /// Ask the selected printer what it is doing, at most once every ten seconds. A local
    /// folder export has no live state, so nothing is asked.
    pub(super) fn poll_status(&mut self, ctx: &egui::Context) {
        let has_network = self
            .catalog
            .as_ref()
            .and_then(|catalog| catalog.machine(&self.machine_id))
            .and_then(|machine| machine.profile.network.as_ref())
            .is_some();
        if !has_network {
            self.printer_status = None;
            self.printer_error = None;
            self.status_poll_at = None;
            return;
        }
        let now = std::time::Instant::now();
        if self.status_rx.is_none() && now >= self.status_poll_at.unwrap_or(now) {
            self.request_status(ctx);
        }
        ctx.request_repaint_after(std::time::Duration::from_secs(10));
    }

    pub(super) fn request_status(&mut self, ctx: &egui::Context) {
        if self.status_rx.is_some() {
            return;
        }
        let Some(profile) = self
            .catalog
            .as_ref()
            .and_then(|catalog| catalog.machine(&self.machine_id))
            .map(|machine| machine.profile.clone())
        else {
            return;
        };
        let (tx, rx) = mpsc::channel();
        self.status_rx = Some(rx);
        self.status_poll_at = Some(now_plus_ten_seconds());
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let result = dispatch::status(&profile).map_err(|error| error.to_string());
            let _ = tx.send(result);
            ctx.request_repaint();
        });
    }

    pub(super) fn drain_status(&mut self) {
        let result = self.status_rx.as_ref().map(Receiver::try_recv);
        let Some(result) = result else {
            return;
        };
        match result {
            Ok(Ok(status)) => {
                self.status_rx = None;
                self.printer_error = None;
                self.printer_status = status;
            }
            Ok(Err(error)) => {
                self.status_rx = None;
                self.printer_status = None;
                self.printer_error = Some(error);
            }
            Err(mpsc::TryRecvError::Empty) => {}
            Err(mpsc::TryRecvError::Disconnected) => {
                self.status_rx = None;
                self.printer_status = None;
                self.printer_error = Some("The printer status check stopped".to_string());
            }
        }
    }
}

/// A short label for the profile's dispatch target. The label never contains an API key.
pub(super) fn network_destination(network: &config::Network) -> Option<String> {
    match network.protocol.as_str() {
        "local_export" => network
            .output_dir
            .as_deref()
            .map(str::trim)
            .filter(|folder| !folder.is_empty())
            .map(|folder| format!("Local folder: {folder}")),
        "moonraker" => http_destination("Moonraker", network),
        "octoprint" => http_destination("OctoPrint", network),
        _ => None,
    }
}

pub(super) fn http_destination(label: &str, network: &config::Network) -> Option<String> {
    let host = network
        .host
        .as_deref()
        .map(str::trim)
        .filter(|host| host.starts_with("http://") || host.starts_with("https://"))?;
    let port = network.port.map(|port| format!(", port {port}"));
    Some(format!("{label} at {host}{}", port.unwrap_or_default()))
}

/// When the next printer status check is due.
pub(super) fn now_plus_ten_seconds() -> std::time::Instant {
    std::time::Instant::now() + std::time::Duration::from_secs(10)
}

/// One line for the live printer state. The label never contains an API key.
pub(super) fn status_text(status: &dispatch::PrinterStatus) -> String {
    let job = status.job.as_deref().unwrap_or("no file");
    match status.progress {
        Some(progress) => format!(
            "{}: {} {:.0}%",
            status.state,
            job,
            progress.clamp(0.0, 1.0) * 100.0
        ),
        None => format!("{}: {}", status.state, job),
    }
}

/// Copy a staged slice file to a user-chosen destination on drive without deleting
/// the staged copy, so the user can both Save to Drive and Send to Printer in any order.
pub(super) fn copy_slice_to_target(saved: &Path, target: &Path) -> Result<(), String> {
    if saved == target {
        return Ok(());
    }
    if let Some(folder) = target
        .parent()
        .filter(|folder| !folder.as_os_str().is_empty())
    {
        std::fs::create_dir_all(folder)
            .map_err(|error| format!("Cannot create {}: {error}", folder.display()))?;
    }
    std::fs::copy(saved, target)
        .map_err(|error| format!("Cannot save {}: {error}", target.display()))?;
    Ok(())
}
