//! Theme preference (`System`, `Dark`, `Light`) and theme-aware UI accent colors.
//! The preference is persisted with the rest of the session in `prefs.rs`.

use eframe::egui::{self, Color32};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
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
    pub muted_text: Color32,
    pub subtle_text: Color32,
    pub error_text: Color32,
    pub ok_text: Color32,
    pub warn_text: Color32,
    pub card_fill: Color32,
    pub card_stroke: Color32,
    pub primary_fill: Color32,
}

impl UiPalette {
    pub fn from_visuals(visuals: &egui::Visuals) -> Self {
        if visuals.dark_mode {
            Self {
                muted_text: Color32::from_gray(155),
                subtle_text: Color32::from_gray(130),
                error_text: Color32::from_rgb(255, 125, 125),
                ok_text: Color32::from_rgb(139, 196, 148),
                warn_text: Color32::from_rgb(255, 198, 110),
                card_fill: Color32::from_rgba_unmultiplied(20, 25, 33, 232),
                card_stroke: Color32::from_gray(58),
                primary_fill: Color32::from_rgb(38, 128, 224),
            }
        } else {
            Self {
                muted_text: Color32::from_gray(95),
                subtle_text: Color32::from_gray(115),
                error_text: Color32::from_rgb(192, 42, 42),
                ok_text: Color32::from_rgb(28, 128, 62),
                warn_text: Color32::from_rgb(176, 104, 12),
                card_fill: Color32::from_rgba_unmultiplied(248, 250, 252, 238),
                card_stroke: Color32::from_gray(196),
                primary_fill: Color32::from_rgb(28, 114, 212),
            }
        }
    }
}

/// Draw a tiny crisp color swatch square without relying on Unicode box/circle glyphs.
pub fn color_swatch(ui: &mut egui::Ui, color: Color32, size: f32) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(size, size), egui::Sense::hover());
    ui.painter().rect_filled(rect, 2.0, color);
}
