//! Session preferences that survive a restart, stored in
//! `$XDG_CONFIG_HOME/slicebear/ui.toml` (or `~/.config/slicebear/ui.toml`).
//!
//! The file keeps the last machine, material and preset, the Quick settings and every
//! Print Settings value, so the app opens where the user left it.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::pages::PrintEdits;
use crate::theme::ThemeMode;

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct UiPrefs {
    pub theme: ThemeMode,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub machine: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub material: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub preset: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub auto_prepare: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub adaptive: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub supports: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub show_travel: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub layers_3d: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub legend_open: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub preview_color: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub active_tab: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub print: Option<PrintEdits>,
}

fn prefs_path() -> Option<PathBuf> {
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

pub fn load_prefs() -> UiPrefs {
    let Some(path) = prefs_path() else {
        return UiPrefs::default();
    };
    match std::fs::read_to_string(path) {
        Ok(text) => parse_prefs(&text),
        Err(_) => UiPrefs::default(),
    }
}

fn parse_prefs(text: &str) -> UiPrefs {
    toml::from_str(text).unwrap_or_default()
}

pub fn save_prefs(prefs: &UiPrefs) {
    let Some(path) = prefs_path() else {
        return;
    };
    let Some(parent) = path.parent() else {
        return;
    };
    if std::fs::create_dir_all(parent).is_err() {
        return;
    }
    let Ok(text) = toml::to_string_pretty(prefs) else {
        return;
    };
    // Write beside the target and rename, so a crash cannot leave a half-written file.
    let temporary = path.with_extension("toml.tmp");
    if std::fs::write(&temporary, text).is_ok() {
        let _ = std::fs::rename(&temporary, &path);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pages::WorkspaceTab;
    use crate::preview::PreviewColor;

    #[test]
    fn a_theme_only_file_keeps_the_other_defaults() {
        let prefs = parse_prefs("theme = \"dark\"\n");
        assert_eq!(prefs.theme, ThemeMode::Dark);
        assert!(prefs.machine.is_none());
        assert!(prefs.print.is_none());
    }

    #[test]
    fn session_prefs_round_trip_through_toml() {
        let prefs = UiPrefs {
            theme: ThemeMode::Light,
            machine: Some("bearpole".to_string()),
            material: Some("pla".to_string()),
            preset: Some("draft".to_string()),
            auto_prepare: Some(false),
            adaptive: Some(true),
            supports: Some(true),
            show_travel: Some(false),
            layers_3d: Some(false),
            legend_open: Some(false),
            preview_color: Some("flow".to_string()),
            active_tab: Some("print-settings".to_string()),
            print: Some(PrintEdits {
                infill_density_pct: 42.0,
                dirty: true,
                ..PrintEdits::default()
            }),
        };
        let text = toml::to_string_pretty(&prefs).expect("serialize the prefs");
        assert_eq!(parse_prefs(&text), prefs);
    }

    #[test]
    fn default_prefs_serialize_and_parse_back() {
        let prefs = UiPrefs::default();
        let text = toml::to_string_pretty(&prefs).expect("serialize the default prefs");
        assert_eq!(parse_prefs(&text), prefs);
        assert!(!text.contains("machine"), "defaults stay out of the file");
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
