//! Session preferences that survive a restart, stored in
//! `$XDG_CONFIG_HOME/slicebear/ui.toml` (or `~/.config/slicebear/ui.toml`).
//!
//! The file keeps the last machine, material and preset, the Quick settings and every
//! Print Settings value, so the app opens where the user left it.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::pages::{PrintEdits, WorkspaceTab};
use crate::preview::PreviewColor;
use crate::theme::ThemeMode;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct UiPrefs {
    pub theme: ThemeMode,
    /// Empty means no saved choice; a missing profile is handled on restore.
    pub machine: String,
    pub material: String,
    pub preset: String,
    pub auto_prepare: bool,
    pub auto_repair: bool,
    pub adaptive: bool,
    pub supports: bool,
    pub brim: bool,
    pub brim_width_mm: f64,
    pub show_travel: bool,
    pub layers_3d: bool,
    pub legend_open: bool,
    pub preview_color: String,
    pub active_tab: String,
    /// Interface text scale. 1.0 is the platform default.
    pub ui_scale: f32,
    /// Opt-in GitHub release check on startup (off by default).
    pub check_updates_on_launch: bool,
    /// Show the persistent Spools tab in the top bar.
    pub spools_tab_enabled: bool,
    /// Auto-detect BenchBear on startup and auto-sync spools when available.
    pub benchbear_auto_sync: bool,
    /// Log sent print jobs to BenchBear with `POST /api/printing/jobs`.
    pub benchbear_log_jobs: bool,
    /// Mark logged BenchBear jobs done when the printer reports completion.
    pub benchbear_sync_job_completion: bool,
    /// Base URL for local BenchBear instance.
    pub benchbear_url: String,
    /// Only set when the Print Settings differ from the profile.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub print: Option<PrintEdits>,
}

impl Default for UiPrefs {
    fn default() -> Self {
        Self {
            theme: ThemeMode::System,
            machine: String::new(),
            material: String::new(),
            preset: String::new(),
            auto_prepare: true,
            auto_repair: true,
            adaptive: false,
            supports: false,
            brim: false,
            brim_width_mm: 5.0,
            show_travel: true,
            layers_3d: true,
            legend_open: true,
            preview_color: PreviewColor::Role.as_key().to_string(),
            active_tab: WorkspaceTab::Plater.as_key().to_string(),
            ui_scale: 1.0,
            check_updates_on_launch: false,
            spools_tab_enabled: true,
            benchbear_auto_sync: false,
            benchbear_log_jobs: false,
            benchbear_sync_job_completion: false,
            benchbear_url: "http://127.0.0.1:8090".to_string(),
            print: None,
        }
    }
}

pub fn prefs_path() -> Option<PathBuf> {
    if let Ok(xdg) = std::env::var("XDG_CONFIG_HOME") {
        if !xdg.trim().is_empty() {
            return Some(PathBuf::from(xdg).join("slicebear").join("ui.toml"));
        }
    }
    std::env::var("HOME")
        .ok()
        .filter(|home| !home.trim().is_empty())
        .map(|home| {
            PathBuf::from(home)
                .join(".config")
                .join("slicebear")
                .join("ui.toml")
        })
}

/// The spool list lives in the same config folder as `ui.toml`.
pub fn inventory_path() -> Option<PathBuf> {
    prefs_path().map(|path| path.with_file_name("filament.toml"))
}

pub fn load_prefs() -> UiPrefs {
    prefs_path()
        .and_then(|path| load_from(&path))
        .unwrap_or_default()
}

fn load_from(path: &Path) -> Option<UiPrefs> {
    let text = std::fs::read_to_string(path).ok()?;
    Some(parse_prefs(&text))
}

fn parse_prefs(text: &str) -> UiPrefs {
    toml::from_str(text).unwrap_or_default()
}

pub fn save_prefs(prefs: &UiPrefs) {
    if let Some(path) = prefs_path() {
        let _ = save_to(&path, prefs);
    }
}

fn save_to(path: &Path, prefs: &UiPrefs) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let text = toml::to_string_pretty(prefs).map_err(std::io::Error::other)?;
    // Write beside the target and rename, so a crash cannot leave a half-written file.
    let temporary = path.with_extension("tmp");
    std::fs::write(&temporary, text)?;
    std::fs::rename(&temporary, path)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_prefs() -> UiPrefs {
        UiPrefs {
            theme: ThemeMode::Light,
            check_updates_on_launch: true,
            spools_tab_enabled: true,
            benchbear_auto_sync: true,
            benchbear_log_jobs: true,
            benchbear_sync_job_completion: true,
            benchbear_url: "http://127.0.0.1:8090".to_string(),
            machine: "bearpole".to_string(),
            material: "pla".to_string(),
            preset: "draft".to_string(),
            auto_prepare: false,
            auto_repair: false,
            adaptive: true,
            supports: true,
            brim: true,
            brim_width_mm: 6.0,
            show_travel: false,
            layers_3d: false,
            legend_open: false,
            preview_color: "flow".to_string(),
            active_tab: "print-settings".to_string(),
            ui_scale: 1.2,
            print: Some(PrintEdits {
                infill_density_pct: 42.0,
                dirty: true,
                ..PrintEdits::default()
            }),
        }
    }

    #[test]
    fn a_theme_only_file_keeps_the_other_defaults() {
        let prefs = parse_prefs("theme = \"dark\"\n");
        assert_eq!(prefs.theme, ThemeMode::Dark);
        assert_eq!(prefs.machine, "");
        assert!(prefs.auto_prepare, "the Quick setting default is on");
        assert!(!prefs.benchbear_log_jobs, "print job logging is opt-in");
        assert!(
            !prefs.benchbear_sync_job_completion,
            "completion sync is opt-in"
        );
        assert!(prefs.print.is_none());
    }

    #[test]
    fn session_prefs_round_trip_through_toml() {
        let prefs = sample_prefs();
        let text = toml::to_string_pretty(&prefs).expect("serialize the prefs");
        assert_eq!(parse_prefs(&text), prefs);
    }

    #[test]
    fn default_prefs_serialize_and_parse_back() {
        let prefs = UiPrefs::default();
        let text = toml::to_string_pretty(&prefs).expect("serialize the default prefs");
        assert_eq!(parse_prefs(&text), prefs);
    }

    #[test]
    fn a_saved_file_loads_back_without_leaving_a_temp_file() {
        let dir = std::env::temp_dir().join(format!("slicebear-prefs-{}", std::process::id()));
        let path = dir.join("ui.toml");
        let prefs = sample_prefs();
        save_to(&path, &prefs).expect("save the prefs");
        assert_eq!(load_from(&path), Some(prefs));
        assert!(
            !path.with_extension("tmp").exists(),
            "the temp file is gone"
        );
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_missing_file_has_no_prefs() {
        let path = std::env::temp_dir().join("slicebear-prefs-missing/ui.toml");
        assert_eq!(load_from(&path), None);
    }

    #[test]
    fn a_damaged_file_falls_back_to_defaults() {
        assert_eq!(parse_prefs("theme = [broken"), UiPrefs::default());
    }

    #[test]
    fn tab_and_colour_keys_round_trip() {
        for tab in WorkspaceTab::ALL {
            assert_eq!(WorkspaceTab::from_key(tab.as_key()), tab);
        }
        for color in PreviewColor::ALL {
            assert_eq!(PreviewColor::from_key(color.as_key()), color);
        }
    }
}
