//! Theme preference (`System`, `Dark`, `Light`) with lightweight persistence in
//! `$XDG_CONFIG_HOME/slicebear/ui.toml` and theme-aware UI accent colors.

use std::path::PathBuf;

use eframe::egui::{self, Color32};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ThemeMode {
    #[default]
    System,
    Dark,
    Light,
}

impl ThemeMode {
    pub const ALL: [ThemeMode; 3] = [ThemeMode::System, ThemeMode::Dark, ThemeMode::Light];

    pub fn label(self) -> &'static str {
        match self {
            ThemeMode::System => "System",
            ThemeMode::Dark => "Dark",
            ThemeMode::Light => "Light",
        }
    }

    pub fn as_key(self) -> &'static str {
        match self {
            ThemeMode::System => "system",
            ThemeMode::Dark => "dark",
            ThemeMode::Light => "light",
        }
    }

    pub fn from_key(key: &str) -> Self {
        match key.trim().to_ascii_lowercase().as_str() {
            "dark" => ThemeMode::Dark,
            "light" => ThemeMode::Light,
            _ => ThemeMode::System,
        }
    }

    pub fn apply(self, ctx: &egui::Context) {
        let pref = match self {
            ThemeMode::System => egui::ThemePreference::System,
            ThemeMode::Dark => egui::ThemePreference::Dark,
            ThemeMode::Light => egui::ThemePreference::Light,
        };
        ctx.set_theme(pref);
    }
}

/// Theme-aware palette for subtle text, cards, warnings, and accents.
#[derive(Debug, Clone, Copy)]
pub struct UiPalette {
    pub dark: bool,
    pub muted_text: Color32,
    pub subtle_text: Color32,
    pub error_text: Color32,
    pub ok_text: Color32,
    pub warn_text: Color32,
    pub card_fill: Color32,
    pub card_stroke: Color32,
    pub primary_fill: Color32,
    pub secondary_fill: Color32,
    pub disabled_fill: Color32,
    pub disabled_text: Color32,
}

impl UiPalette {
    pub fn from_visuals(visuals: &egui::Visuals) -> Self {
        if visuals.dark_mode {
            Self {
                dark: true,
                muted_text: Color32::from_gray(155),
                subtle_text: Color32::from_gray(130),
                error_text: Color32::from_rgb(255, 125, 125),
                ok_text: Color32::from_rgb(139, 196, 148),
                warn_text: Color32::from_rgb(255, 198, 110),
                card_fill: Color32::from_rgba_unmultiplied(20, 25, 33, 232),
                card_stroke: Color32::from_gray(58),
                primary_fill: Color32::from_rgb(38, 128, 224),
                secondary_fill: Color32::from_rgb(218, 108, 32),
                disabled_fill: Color32::from_gray(52),
                disabled_text: Color32::from_gray(145),
            }
        } else {
            Self {
                dark: false,
                muted_text: Color32::from_gray(95),
                subtle_text: Color32::from_gray(115),
                error_text: Color32::from_rgb(192, 42, 42),
                ok_text: Color32::from_rgb(28, 128, 62),
                warn_text: Color32::from_rgb(176, 104, 12),
                card_fill: Color32::from_rgba_unmultiplied(248, 250, 252, 238),
                card_stroke: Color32::from_gray(196),
                primary_fill: Color32::from_rgb(28, 114, 212),
                secondary_fill: Color32::from_rgb(212, 98, 24),
                disabled_fill: Color32::from_gray(214),
                disabled_text: Color32::from_gray(130),
            }
        }
    }
}

fn prefs_path() -> Option<PathBuf> {
    if let Ok(xdg) = std::env::var("XDG_CONFIG_HOME") {
        if !xdg.trim().is_empty() {
            return Some(PathBuf::from(xdg).join("slicebear").join("ui.toml"));
        }
    }
    std::env::var("HOME")
        .ok()
        .filter(|h| !h.trim().is_empty())
        .map(|home| {
            PathBuf::from(home)
                .join(".config")
                .join("slicebear")
                .join("ui.toml")
        })
}

pub fn load_theme_mode() -> ThemeMode {
    let Some(path) = prefs_path() else {
        return ThemeMode::System;
    };
    let Ok(text) = std::fs::read_to_string(path) else {
        return ThemeMode::System;
    };
    for line in text.lines() {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix("theme") {
            if let Some((_, val)) = rest.split_once('=') {
                return ThemeMode::from_key(val.trim().trim_matches('"'));
            }
        }
    }
    ThemeMode::System
}

pub fn save_theme_mode(mode: ThemeMode) {
    let Some(path) = prefs_path() else {
        return;
    };
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let content = format!("theme = \"{}\"\n", mode.as_key());
    let _ = std::fs::write(path, content);
}

/// Draw a tiny crisp color swatch square without relying on Unicode box/circle glyphs.
pub fn color_swatch(ui: &mut egui::Ui, color: Color32, size: f32) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(size, size), egui::Sense::hover());
    ui.painter().rect_filled(rect, 2.0, color);
}
