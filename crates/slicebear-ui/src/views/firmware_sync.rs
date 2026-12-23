//! Section 9.4: Firmware Telemetry & Drift Reconciliation UI.

use std::fs;
use std::path::Path;

use eframe::egui::{self, Color32, RichText};
use slicebear_core::config::{upsert_toml_key, MachineProfile};
use slicebear_core::introspect::{
    diff::{diff_profile, preflight_warnings, toml_updates_from_drift, DriftItem, DriftSeverity},
    klipper, marlin, FirmwareSnapshot,
};

#[derive(Default)]
pub struct FirmwareSyncState {
    pub moonraker_url: String,
    pub paste_input: String,
    pub snapshot: Option<FirmwareSnapshot>,
    pub drifts: Vec<DriftItem>,
    pub preflight: Vec<String>,
    pub status_msg: Option<String>,
    pub error_msg: Option<String>,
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

impl FirmwareSyncState {
    pub fn seed_url_from_profile(&mut self, profile: &MachineProfile) {
        if self.moonraker_url.is_empty() {
            if let Some(net) = &profile.network {
                if let Some(host) = net.host.as_deref().filter(|h| !h.is_empty()) {
                    self.moonraker_url = if let Some(port) = net.port {
                        format!("{}:{}", host.trim_end_matches('/'), port)
                    } else {
                        host.to_string()
                    };
                }
            }
        }
    }

    pub fn fetch_moonraker(&mut self, profile: &MachineProfile) {
        self.error_msg = None;
        self.status_msg = None;
        let url = self.moonraker_url.trim();
        if url.is_empty() {
            self.error_msg =
                Some("Enter a Moonraker URL first (e.g. http://bearpole.local:7125)".into());
            return;
        }
        let api_key = profile.network.as_ref().and_then(|n| {
            let env_name = slicebear_core::dispatch::api_key_env(&profile.machine.id, &n.protocol);
            std::env::var(env_name).ok()
        });
        match klipper::fetch_moonraker(url, api_key.as_deref()) {
            Ok(snap) => {
                self.drifts = diff_profile(profile, &snap);
                self.status_msg = Some(format!(
                    "Synced Klipper from {url} ({} drift item(s))",
                    self.drifts.len()
                ));
                self.snapshot = Some(snap);
            }
            Err(e) => self.error_msg = Some(e.to_string()),
        }
    }

    pub fn parse_pasted(&mut self, profile: &MachineProfile) {
        self.error_msg = None;
        self.status_msg = None;
        let text = self.paste_input.trim();
        if text.is_empty() {
            self.error_msg = Some("Paste Klipper printer.cfg or Marlin M503 output first.".into());
            return;
        }
        let snap = if text.contains("[printer]") || text.contains("[extruder]") {
            klipper::parse_printer_cfg(text)
        } else {
            marlin::parse_m503(text)
        };
        self.drifts = diff_profile(profile, &snap);
        self.status_msg = Some(format!(
            "Parsed {} dump ({} drift item(s))",
            snap.firmware,
            self.drifts.len()
        ));
        self.snapshot = Some(snap);
    }

    pub fn apply_all_drifts(&mut self, toml_path: &Path) -> Result<usize, String> {
        let updates = toml_updates_from_drift(&self.drifts);
        if updates.is_empty() {
            return Ok(0);
        }
        let mut text = fs::read_to_string(toml_path)
            .map_err(|e| format!("Failed to read {}: {e}", toml_path.display()))?;
        for (section, key, val) in &updates {
            text = upsert_toml_key(&text, section, key, val);
        }
        if updates.iter().any(|(s, _, _)| s == "traits.motion") {
            if let Some(snap) = &self.snapshot {
                if let Some(tx) = &snap.input_shaper_type_x {
                    text = upsert_toml_key(
                        &text,
                        "traits.motion",
                        "shaper_type_x",
                        &format!("\"{tx}\""),
                    );
                }
                if let Some(ty) = &snap.input_shaper_type_y {
                    text = upsert_toml_key(
                        &text,
                        "traits.motion",
                        "shaper_type_y",
                        &format!("\"{ty}\""),
                    );
                }
            }
        }
        // Refuse to write a profile that would no longer load: the machine would vanish
        // from every picker with no message.
        let profile: MachineProfile = toml::from_str(&text)
            .map_err(|e| format!("Updated profile would be invalid; nothing was written: {e}"))?;
        profile
            .validate()
            .map_err(|e| format!("Updated profile would be invalid; nothing was written: {e}"))?;
        write_with_backup(toml_path, &text)?;
        let count = updates.len();
        self.drifts.clear();
        self.status_msg = Some(format!(
            "Applied {count} firmware value(s) to {}",
            toml_path.display()
        ));
        Ok(count)
    }

    /// Renders the Firmware Sync & Drift Guard panel. Returns `true` if the profile TOML was updated.
    pub fn show(
        &mut self,
        ui: &mut egui::Ui,
        profile: &MachineProfile,
        material: Option<&slicebear_core::config::Material>,
        toml_path: &Path,
    ) -> bool {
        self.seed_url_from_profile(profile);
        let mut profile_updated = false;

        ui.horizontal(|ui| {
            ui.label("Moonraker URL:");
            ui.add(
                egui::TextEdit::singleline(&mut self.moonraker_url)
                    .hint_text("http://bearpole.local:7125")
                    .desired_width(240.0),
            );
            if ui.button("Query Moonraker").clicked() {
                self.fetch_moonraker(profile);
            }
        });

        ui.add_space(4.0);
        ui.collapsing("Offline paste (Klipper printer.cfg or Marlin M503)", |ui| {
            ui.add(
                egui::TextEdit::multiline(&mut self.paste_input)
                    .desired_rows(5)
                    .desired_width(f32::INFINITY)
                    .hint_text("Paste printer.cfg or M503 output here..."),
            );
            if ui.button("Parse & Check Drift").clicked() {
                self.parse_pasted(profile);
            }
        });

        if let Some(msg) = &self.status_msg {
            ui.label(RichText::new(msg).color(Color32::from_rgb(100, 210, 120)));
        }
        if let Some(err) = &self.error_msg {
            ui.label(RichText::new(err).color(Color32::from_rgb(235, 95, 95)));
        }

        if let Some(snap) = &self.snapshot {
            let mut meta_parts = Vec::new();
            if let Some(accel) = &snap.accelerometer {
                meta_parts.push(format!("Accelerometer: {accel}"));
            }
            let mut shaper_parts = Vec::new();
            if let Some(fx) = snap.input_shaper_freq_x {
                let label = snap
                    .input_shaper_type_x
                    .as_deref()
                    .map(|t| format!("X {t} @ {fx:.1} Hz"))
                    .unwrap_or_else(|| format!("X {fx:.1} Hz"));
                shaper_parts.push(label);
            }
            if let Some(fy) = snap.input_shaper_freq_y {
                let label = snap
                    .input_shaper_type_y
                    .as_deref()
                    .map(|t| format!("Y {t} @ {fy:.1} Hz"))
                    .unwrap_or_else(|| format!("Y {fy:.1} Hz"));
                shaper_parts.push(label);
            }
            if !shaper_parts.is_empty() {
                meta_parts.push(format!("Input shaper: {}", shaper_parts.join(", ")));
            }
            if !meta_parts.is_empty() {
                ui.add_space(4.0);
                ui.label(
                    RichText::new(meta_parts.join(" · "))
                        .small()
                        .color(Color32::from_rgb(160, 195, 225)),
                );
            }
            self.preflight = material
                .map(|m| preflight_warnings(profile, m, snap))
                .unwrap_or_default();
        } else {
            self.preflight.clear();
        }

        if !self.preflight.is_empty() {
            ui.add_space(6.0);
            ui.label(
                RichText::new("Pre-flight safety warnings:")
                    .strong()
                    .color(Color32::from_rgb(235, 185, 70)),
            );
            for w in &self.preflight {
                ui.label(RichText::new(format!("• {w}")).color(Color32::from_rgb(245, 200, 110)));
            }
        }

        if !self.drifts.is_empty() {
            ui.add_space(6.0);
            for d in &self.drifts {
                let (tag, color) = match d.severity {
                    DriftSeverity::Critical => ("CRITICAL", Color32::from_rgb(235, 85, 85)),
                    DriftSeverity::Warning => ("WARN", Color32::from_rgb(235, 185, 70)),
                    DriftSeverity::Info => ("INFO", Color32::from_rgb(130, 185, 235)),
                };
                ui.horizontal(|ui| {
                    ui.label(RichText::new(format!("[{tag}]")).strong().color(color));
                    ui.label(&d.message);
                });
            }
            ui.add_space(4.0);
            if ui.button("Apply All Firmware Values to Profile").clicked() {
                match self.apply_all_drifts(toml_path) {
                    Ok(n) if n > 0 => profile_updated = true,
                    Ok(_) => {}
                    Err(e) => self.error_msg = Some(e),
                }
            }
        } else if self.snapshot.is_some() {
            ui.label(
                RichText::new("No profile drift detected.").color(Color32::from_rgb(100, 210, 120)),
            );
        }

        profile_updated
    }
}
