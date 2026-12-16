use std::sync::mpsc;

use eframe::egui::{self, RichText};
use slicebear_core::updater::{
    self, InstallReport, ReleaseInfo, UpdateCheck, CURRENT_VERSION, REPO_URL,
};

use super::SliceBearApp;
use crate::branding::LOGO_ASPECT;
use crate::theme::UiPalette;

#[derive(Debug, Clone, Default)]
pub(super) enum UpdateStatus {
    #[default]
    Idle,
    Checking,
    UpToDate(String),
    Available(ReleaseInfo),
    Installing(String),
    Installed(InstallReport),
    Error(String),
}

pub(super) enum UpdateEvent {
    Checked(Result<UpdateCheck, String>),
    Installed(Result<InstallReport, String>),
}

impl SliceBearApp {
    pub(super) fn trigger_update_check(&mut self) {
        if matches!(
            self.update_status,
            UpdateStatus::Checking | UpdateStatus::Installing(_)
        ) {
            return;
        }
        let (tx, rx) = mpsc::channel();
        self.update_rx = Some(rx);
        self.update_status = UpdateStatus::Checking;
        std::thread::spawn(move || {
            let _ = tx.send(UpdateEvent::Checked(updater::check_latest_release()));
        });
    }

    pub(super) fn trigger_update_install(&mut self, release: ReleaseInfo) {
        if matches!(
            self.update_status,
            UpdateStatus::Checking | UpdateStatus::Installing(_)
        ) {
            return;
        }
        let version = release.version.clone();
        let (tx, rx) = mpsc::channel();
        self.update_rx = Some(rx);
        self.update_status = UpdateStatus::Installing(version);
        std::thread::spawn(move || {
            let _ = tx.send(UpdateEvent::Installed(updater::install_release(&release)));
        });
    }

    pub(super) fn poll_update_events(&mut self) {
        let Some(rx) = &self.update_rx else {
            return;
        };
        let Ok(event) = rx.try_recv() else {
            return;
        };
        self.update_rx = None;
        match event {
            UpdateEvent::Checked(Ok(UpdateCheck::UpToDate { latest, .. })) => {
                self.update_status = UpdateStatus::UpToDate(latest);
            }
            UpdateEvent::Checked(Ok(UpdateCheck::Available { release, .. })) => {
                self.update_status = UpdateStatus::Available(release);
            }
            UpdateEvent::Checked(Err(err)) | UpdateEvent::Installed(Err(err)) => {
                self.update_status = UpdateStatus::Error(err);
            }
            UpdateEvent::Installed(Ok(report)) => {
                self.update_status = UpdateStatus::Installed(report);
            }
        }
    }

    pub(super) fn settings_page(&mut self, ctx: &egui::Context) {
        let palette = UiPalette::from_visuals(&ctx.style().visuals);
        egui::CentralPanel::default().show(ctx, |ui| {
            egui::ScrollArea::vertical().show(ui, |ui| {
                ui.set_max_width(760.0);
                ui.add_space(6.0);

                // 1. UI & Theme
                egui::Frame::group(ui.style()).inner_margin(egui::Margin::same(14)).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.heading("Interface & Theme");
                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        ui.label("Theme:");
                        egui::ComboBox::from_id_salt("settings_theme_mode")
                            .selected_text(self.theme_mode.label())
                            .show_ui(ui, |ui| {
                                for mode in crate::theme::ThemeMode::ALL {
                                    if ui
                                        .selectable_value(&mut self.theme_mode, mode, mode.label())
                                        .changed()
                                    {
                                        self.theme_mode.apply(ctx);
                                        self.prefs_changed_at = Some(std::time::Instant::now());
                                    }
                                }
                            });
                    });
                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        ui.label("UI scale:");
                        let mut changed = false;
                        if ui.button("A-").clicked() {
                            self.ui_scale = (self.ui_scale - 0.1).clamp(0.8, 1.8);
                            changed = true;
                        }
                        ui.label(format!("{:.0}%", self.ui_scale * 100.0));
                        if ui.button("A+").clicked() {
                            self.ui_scale = (self.ui_scale + 0.1).clamp(0.8, 1.8);
                            changed = true;
                        }
                        if ui.button("Reset").clicked() {
                            self.ui_scale = 1.0;
                            changed = true;
                        }
                        if changed {
                            ctx.set_zoom_factor(self.ui_scale);
                            self.prefs_changed_at = Some(std::time::Instant::now());
                        }
                    });
                    ui.add_space(4.0);
                    if ui
                        .checkbox(&mut self.spools_tab_enabled, "Show persistent Spools tab in top bar")
                        .changed()
                    {
                        self.prefs_changed_at = Some(std::time::Instant::now());
                    }
                    ui.add_space(4.0);
                    if ui
                        .checkbox(
                            &mut self.auto_repair,
                            "Auto-repair non-manifold meshes on import",
                        )
                        .changed()
                    {
                        self.prefs_changed_at = Some(std::time::Instant::now());
                    }
                });

                ui.add_space(10.0);

                // 2. BenchBear Integration
                egui::Frame::group(ui.style()).inner_margin(egui::Margin::same(14)).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.heading("BenchBear Integration");
                    ui.add_space(4.0);
                    if ui
                        .checkbox(
                            &mut self.benchbear_auto_sync,
                            "Auto-detect & auto-sync with BenchBear on launch",
                        )
                        .changed()
                    {
                        self.prefs_changed_at = Some(std::time::Instant::now());
                    }
                    if ui
                        .checkbox(
                            &mut self.benchbear_log_jobs,
                            "Log print jobs to BenchBear when sending",
                        )
                        .on_hover_text(
                            "Create a BenchBear print job when Send to Printer succeeds. Offline BenchBear never blocks the send.",
                        )
                        .changed()
                    {
                        self.prefs_changed_at = Some(std::time::Instant::now());
                    }
                    if ui
                        .add_enabled(
                            self.benchbear_log_jobs,
                            egui::Checkbox::new(
                                &mut self.benchbear_sync_job_completion,
                                "Mark logged jobs done when the printer reports completion",
                            ),
                        )
                        .on_hover_text(
                            "Poll Moonraker or OctoPrint while SliceBear stays open and mark the logged BenchBear job done when the print completes. BenchBear deducts the linked spool once.",
                        )
                        .changed()
                    {
                        self.prefs_changed_at = Some(std::time::Instant::now());
                    }
                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        ui.label("BenchBear URL:");
                        if ui
                            .add(egui::TextEdit::singleline(&mut self.benchbear_url).desired_width(240.0))
                            .changed()
                        {
                            self.prefs_changed_at = Some(std::time::Instant::now());
                        }
                        let busy = self.benchbear_rx.is_some();
                        if ui.add_enabled(!busy, egui::Button::new("Test & Sync")).clicked() {
                            self.start_benchbear_sync(ctx, true);
                        }
                    });
                    let badge = match self.benchbear_detected {
                        Some(true) => "Status: BenchBear detected",
                        Some(false) => "Status: BenchBear not detected (offline or not installed)",
                        None => "Status: Not checked yet",
                    };
                    ui.label(RichText::new(badge).small().color(palette.muted_text));
                    if let Some(status) = &self.benchbear_status {
                        ui.label(RichText::new(status).small().color(palette.muted_text));
                    }

                    if self.benchbear_detected != Some(true) {
                        ui.add_space(8.0);
                        ui.separator();
                        ui.add_space(6.0);
                        ui.label(RichText::new("What BenchBear offers").strong());
                        ui.label(
                            RichText::new(
                                "BenchBear is a local-first parts inventory, filament spool tracker, and thermal barcode hub. Connecting it lets SliceBear two-way sync spools, track remaining filament weight, and share printer profiles locally with zero cloud.",
                            )
                            .small()
                            .color(palette.muted_text),
                        );
                        ui.add_space(6.0);
                        ui.label(RichText::new("Quick setup").strong());
                        ui.label(
                            RichText::new(
                                "1. Install BenchBear from GitHub.\n2. Run: benchbear serve --port 8090\n3. Click \"Test & Sync\" above (or enable auto-sync on launch).",
                            )
                            .small()
                            .color(palette.muted_text),
                        );
                        ui.add_space(4.0);
                        ui.horizontal_wrapped(|ui| {
                            ui.label(RichText::new("GitHub:").strong());
                            ui.hyperlink_to(
                                "https://github.com/Aureustaur/BenchBear",
                                "https://github.com/Aureustaur/BenchBear",
                            );
                        });
                    }
                });

                ui.add_space(10.0);

                // 3. Storage
                egui::Frame::group(ui.style()).inner_margin(egui::Margin::same(14)).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.heading("Storage");
                    ui.add_space(4.0);
                    ui.horizontal_wrapped(|ui| {
                        ui.label(RichText::new("Profiles directory:").strong());
                        ui.monospace(self.config_dir.display().to_string());
                    });
                    if let Some(inv_path) = &self.inventory_path {
                        ui.horizontal_wrapped(|ui| {
                            ui.label(RichText::new("Spools file:").strong());
                            ui.monospace(inv_path.display().to_string());
                        });
                    }
                    if let Some(prefs_path) = crate::prefs::prefs_path() {
                        ui.horizontal_wrapped(|ui| {
                            ui.label(RichText::new("UI preferences:").strong());
                            ui.monospace(prefs_path.display().to_string());
                        });
                    }
                });

                ui.add_space(10.0);

                // 4. Updates
                self.updates_card(ui, ctx, &palette);
            });
        });
    }

    fn updates_card(&mut self, ui: &mut egui::Ui, ctx: &egui::Context, palette: &UiPalette) {
        egui::Frame::group(ui.style()).inner_margin(egui::Margin::same(14)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.heading("Updates");
            ui.label(
                RichText::new(
                    "SliceBear never contacts the internet unless you enable launch checks or click Check for updates.",
                )
                .small()
                .color(palette.muted_text),
            );
            ui.add_space(6.0);

            let changed = ui
                .checkbox(
                    &mut self.check_updates_on_launch,
                    "Check for updates on launch (GitHub Releases)",
                )
                .on_hover_text(
                    "When enabled, SliceBear checks GitHub Releases once in the background at startup.",
                )
                .changed();
            if changed {
                self.prefs_changed_at = Some(std::time::Instant::now());
            }

            ui.add_space(8.0);
            let busy = matches!(
                self.update_status,
                UpdateStatus::Checking | UpdateStatus::Installing(_)
            );
            ui.horizontal_wrapped(|ui| {
                if ui
                    .add_enabled(!busy, egui::Button::new("Check for updates"))
                    .clicked()
                {
                    self.trigger_update_check();
                }
                if ui.button("Open Releases Page").clicked() {
                    ctx.open_url(egui::OpenUrl::new_tab(format!("{REPO_URL}/releases")));
                }
            });

            ui.add_space(8.0);
            let status_snapshot = self.update_status.clone();
            match status_snapshot {
                UpdateStatus::Idle => {
                    ui.label(
                        RichText::new(format!(
                            "Installed version: v{CURRENT_VERSION} (not checked this session)"
                        ))
                        .color(palette.muted_text),
                    );
                }
                UpdateStatus::Checking => {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label("Checking GitHub Releases...");
                    });
                }
                UpdateStatus::UpToDate(latest) => {
                    ui.label(
                        RichText::new(format!(
                            "Up to date (installed v{CURRENT_VERSION}, latest v{latest})."
                        ))
                        .color(palette.ok_text),
                    );
                }
                UpdateStatus::Available(release) => {
                    ui.label(
                        RichText::new(format!(
                            "Update available: v{} (installed v{CURRENT_VERSION})",
                            release.version
                        ))
                        .strong()
                        .color(ui.visuals().selection.stroke.color),
                    );
                    ui.add_space(6.0);
                    ui.horizontal_wrapped(|ui| {
                        if release.asset_url.is_some()
                            && ui
                                .button(format!("Install v{}", release.version))
                                .on_hover_text(
                                    "Download the GitHub release archive and replace SliceBear binaries in place.",
                                )
                                .clicked()
                        {
                            self.trigger_update_install(release.clone());
                        }
                        if ui.button("Open Release Notes").clicked() {
                            ctx.open_url(egui::OpenUrl::new_tab(release.html_url.clone()));
                        }
                    });
                    if !release.notes.is_empty() {
                        ui.add_space(6.0);
                        ui.label(RichText::new("Release Notes").strong());
                        ui.label(RichText::new(release.notes).small());
                    }
                }
                UpdateStatus::Installing(ver) => {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label(format!("Downloading and installing v{ver}..."));
                    });
                }
                UpdateStatus::Installed(report) => {
                    ui.label(
                        RichText::new(format!(
                            "Installed v{} to {} ({})",
                            report.version,
                            report.install_dir.display(),
                            report.updated_binaries.join(", ")
                        ))
                        .color(palette.ok_text),
                    );
                    ui.add_space(6.0);
                    if ui
                        .button("Restart SliceBear")
                        .on_hover_text("Launch the newly installed binary and close this window.")
                        .clicked()
                    {
                        if let Ok(exe) = std::env::current_exe() {
                            let _ = std::process::Command::new(exe).spawn();
                            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                        }
                    }
                }
                UpdateStatus::Error(err) => {
                    ui.label(RichText::new(err).color(palette.error_text));
                }
            }
        });
    }

    pub(super) fn about_page(&mut self, ctx: &egui::Context) {
        let palette = UiPalette::from_visuals(&ctx.style().visuals);
        egui::CentralPanel::default().show(ctx, |ui| {
            egui::ScrollArea::vertical().show(ui, |ui| {
                ui.set_max_width(760.0);
                ui.add_space(6.0);

                egui::Frame::group(ui.style()).inner_margin(egui::Margin::same(14)).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    if let Some(logo) = &self.logo {
                        let width = 220.0_f32.min(ui.available_width());
                        let size = egui::vec2(width, width / LOGO_ASPECT);
                        ui.add(egui::Image::new(egui::load::SizedTexture::new(
                            logo.id(),
                            size,
                        )));
                        ui.add_space(6.0);
                    }
                    ui.heading(format!("SliceBear v{CURRENT_VERSION}"));
                    ui.label(
                        RichText::new(
                            "Local-first, deterministic Rust 3D slicer for modified and custom printers.",
                        )
                        .color(palette.muted_text),
                    );
                    ui.add_space(6.0);
                    ui.horizontal_wrapped(|ui| {
                        ui.label(RichText::new("Authors:").strong());
                        ui.label("Morgan Lowe, Aureus K\x27Tharr");
                        ui.separator();
                        ui.label(RichText::new("License:").strong());
                        ui.label("MIT");
                    });
                    ui.add_space(4.0);
                    ui.horizontal_wrapped(|ui| {
                        ui.label(RichText::new("Repository:").strong());
                        ui.hyperlink_to(REPO_URL, REPO_URL);
                    });
                });
            });
        });
    }
}
