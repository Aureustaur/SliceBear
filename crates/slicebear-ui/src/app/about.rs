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
                        ui.label("Morgan Lowe, Aureus K'Tharr");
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

                ui.add_space(10.0);

                egui::Frame::group(ui.style()).inner_margin(egui::Margin::same(14)).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.heading("Inventory & BenchBear");
                    ui.add_space(4.0);
                    ui.checkbox(&mut self.spools_tab_enabled, "Show persistent Spools tab in top bar");
                    ui.checkbox(&mut self.benchbear_auto_sync, "Auto-detect & auto-sync with BenchBear on launch");
                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        ui.label("BenchBear URL:");
                        ui.add(egui::TextEdit::singleline(&mut self.benchbear_url).desired_width(240.0));
                        let busy = self.benchbear_rx.is_some();
                        if ui.add_enabled(!busy, egui::Button::new("Test & Sync")).clicked() {
                            self.start_benchbear_sync(ctx, true);
                        }
                    });
                    let badge = match self.benchbear_detected {
                        Some(true) => "Status: BenchBear detected",
                        Some(false) => "Status: BenchBear offline",
                        None => "Status: Not checked yet",
                    };
                    ui.label(RichText::new(badge).small().color(palette.muted_text));
                    if let Some(status) = &self.benchbear_status {
                        ui.label(RichText::new(status).small().color(palette.muted_text));
                    }
                });

                ui.add_space(10.0);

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
            });
        });
    }
}
