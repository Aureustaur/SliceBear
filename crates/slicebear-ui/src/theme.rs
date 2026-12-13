//! Theme preference (`System`, `Dark`, `High Contrast`, `Light`) and high-contrast UI visuals.
//! The preference is persisted with the rest of the session in `prefs.rs`.

use eframe::egui::{self, Color32, CornerRadius, FontId, Stroke, TextStyle};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ThemeMode {
    #[default]
    System,
    Dark,
    #[serde(rename = "high_contrast")]
    HighContrast,
    Light,
}

impl ThemeMode {
    pub const ALL: [ThemeMode; 4] = [
        ThemeMode::System,
        ThemeMode::Dark,
        ThemeMode::HighContrast,
        ThemeMode::Light,
    ];

    pub fn label(self) -> &'static str {
        match self {
            ThemeMode::System => "System",
            ThemeMode::Dark => "Dark",
            ThemeMode::HighContrast => "High Contrast",
            ThemeMode::Light => "Light",
        }
    }

    pub fn apply(self, ctx: &egui::Context) {
        let high_contrast = matches!(self, ThemeMode::HighContrast);
        ctx.set_visuals_of(egui::Theme::Dark, dark_visuals(high_contrast));
        ctx.set_visuals_of(egui::Theme::Light, light_visuals());
        ctx.style_mut_of(egui::Theme::Dark, apply_typography);
        ctx.style_mut_of(egui::Theme::Light, apply_typography);

        let pref = match self {
            ThemeMode::System => egui::ThemePreference::System,
            ThemeMode::Dark | ThemeMode::HighContrast => egui::ThemePreference::Dark,
            ThemeMode::Light => egui::ThemePreference::Light,
        };
        ctx.set_theme(pref);
    }
}

fn apply_typography(style: &mut egui::Style) {
    style
        .text_styles
        .insert(TextStyle::Heading, FontId::proportional(20.0));
    style
        .text_styles
        .insert(TextStyle::Body, FontId::proportional(15.0));
    style
        .text_styles
        .insert(TextStyle::Button, FontId::proportional(15.0));
    style
        .text_styles
        .insert(TextStyle::Monospace, FontId::monospace(14.0));
    style
        .text_styles
        .insert(TextStyle::Small, FontId::proportional(12.5));
    style.spacing.button_padding = egui::vec2(10.0, 5.0);
    style.spacing.item_spacing = egui::vec2(8.0, 6.0);
}

fn dark_visuals(high_contrast: bool) -> egui::Visuals {
    let mut v = egui::Visuals::dark();
    let radius = CornerRadius::same(5);

    if high_contrast {
        v.override_text_color = Some(Color32::WHITE);
        v.panel_fill = Color32::from_rgb(9, 11, 15);
        v.window_fill = Color32::from_rgb(12, 15, 22);
        v.window_stroke = Stroke::new(2.0_f32, Color32::from_rgb(140, 200, 255));
        v.extreme_bg_color = Color32::BLACK;
        v.faint_bg_color = Color32::from_rgb(20, 25, 34);
        v.code_bg_color = Color32::from_rgb(16, 20, 28);
        v.selection.bg_fill = Color32::from_rgb(0, 122, 235);
        v.selection.stroke = Stroke::new(2.0_f32, Color32::WHITE);

        v.widgets.noninteractive.bg_fill = Color32::from_rgb(14, 18, 24);
        v.widgets.noninteractive.weak_bg_fill = Color32::from_rgb(14, 18, 24);
        v.widgets.noninteractive.bg_stroke = Stroke::new(1.5_f32, Color32::from_rgb(135, 152, 178));
        v.widgets.noninteractive.fg_stroke = Stroke::new(1.2_f32, Color32::WHITE);

        v.widgets.inactive.weak_bg_fill = Color32::from_rgb(36, 46, 62);
        v.widgets.inactive.bg_fill = Color32::from_rgb(50, 64, 86);
        v.widgets.inactive.bg_stroke = Stroke::new(1.75_f32, Color32::from_rgb(185, 204, 230));
        v.widgets.inactive.fg_stroke = Stroke::new(1.75_f32, Color32::WHITE);
        v.widgets.inactive.corner_radius = radius;

        v.widgets.hovered.weak_bg_fill = Color32::from_rgb(56, 74, 102);
        v.widgets.hovered.bg_fill = Color32::from_rgb(68, 92, 128);
        v.widgets.hovered.bg_stroke = Stroke::new(2.0_f32, Color32::from_rgb(255, 220, 90));
        v.widgets.hovered.fg_stroke = Stroke::new(2.0_f32, Color32::WHITE);
        v.widgets.hovered.corner_radius = radius;

        v.widgets.active.weak_bg_fill = Color32::from_rgb(0, 122, 235);
        v.widgets.active.bg_fill = Color32::from_rgb(0, 122, 235);
        v.widgets.active.bg_stroke = Stroke::new(2.0_f32, Color32::WHITE);
        v.widgets.active.fg_stroke = Stroke::new(2.0_f32, Color32::WHITE);
        v.widgets.active.corner_radius = radius;

        v.widgets.open.weak_bg_fill = Color32::from_rgb(46, 62, 86);
        v.widgets.open.bg_fill = Color32::from_rgb(46, 62, 86);
        v.widgets.open.bg_stroke = Stroke::new(2.0_f32, Color32::from_rgb(255, 220, 90));
        v.widgets.open.fg_stroke = Stroke::new(1.75_f32, Color32::WHITE);
        v.widgets.open.corner_radius = radius;
    } else {
        v.override_text_color = Some(Color32::from_rgb(236, 241, 248));
        v.panel_fill = Color32::from_rgb(20, 24, 31);
        v.window_fill = Color32::from_rgb(16, 20, 27);
        v.window_stroke = Stroke::new(1.5_f32, Color32::from_rgb(96, 156, 224));
        v.extreme_bg_color = Color32::from_rgb(11, 14, 19);
        v.faint_bg_color = Color32::from_rgb(28, 34, 44);
        v.code_bg_color = Color32::from_rgb(24, 30, 40);
        v.selection.bg_fill = Color32::from_rgb(34, 124, 224);
        v.selection.stroke = Stroke::new(1.5_f32, Color32::WHITE);

        v.widgets.noninteractive.bg_fill = Color32::from_rgb(24, 29, 38);
        v.widgets.noninteractive.weak_bg_fill = Color32::from_rgb(24, 29, 38);
        v.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, Color32::from_rgb(78, 92, 112));
        v.widgets.noninteractive.fg_stroke = Stroke::new(1.0_f32, Color32::from_rgb(236, 241, 248));

        v.widgets.inactive.weak_bg_fill = Color32::from_rgb(46, 56, 72);
        v.widgets.inactive.bg_fill = Color32::from_rgb(58, 72, 92);
        v.widgets.inactive.bg_stroke = Stroke::new(1.25_f32, Color32::from_rgb(122, 142, 170));
        v.widgets.inactive.fg_stroke = Stroke::new(1.5_f32, Color32::from_rgb(245, 249, 255));
        v.widgets.inactive.corner_radius = radius;

        v.widgets.hovered.weak_bg_fill = Color32::from_rgb(64, 82, 108);
        v.widgets.hovered.bg_fill = Color32::from_rgb(76, 98, 130);
        v.widgets.hovered.bg_stroke = Stroke::new(1.5_f32, Color32::from_rgb(115, 190, 255));
        v.widgets.hovered.fg_stroke = Stroke::new(1.75_f32, Color32::WHITE);
        v.widgets.hovered.corner_radius = radius;

        v.widgets.active.weak_bg_fill = Color32::from_rgb(34, 124, 224);
        v.widgets.active.bg_fill = Color32::from_rgb(34, 124, 224);
        v.widgets.active.bg_stroke = Stroke::new(1.5_f32, Color32::from_rgb(185, 225, 255));
        v.widgets.active.fg_stroke = Stroke::new(2.0_f32, Color32::WHITE);
        v.widgets.active.corner_radius = radius;

        v.widgets.open.weak_bg_fill = Color32::from_rgb(54, 70, 94);
        v.widgets.open.bg_fill = Color32::from_rgb(54, 70, 94);
        v.widgets.open.bg_stroke = Stroke::new(1.5_f32, Color32::from_rgb(115, 190, 255));
        v.widgets.open.fg_stroke = Stroke::new(1.5_f32, Color32::WHITE);
        v.widgets.open.corner_radius = radius;
    }
    v
}

fn light_visuals() -> egui::Visuals {
    let mut v = egui::Visuals::light();
    let radius = CornerRadius::same(5);
    v.override_text_color = Some(Color32::from_rgb(18, 24, 34));
    v.widgets.inactive.weak_bg_fill = Color32::from_rgb(230, 236, 244);
    v.widgets.inactive.bg_stroke = Stroke::new(1.25_f32, Color32::from_rgb(120, 136, 158));
    v.widgets.inactive.corner_radius = radius;
    v.widgets.hovered.bg_stroke = Stroke::new(1.5_f32, Color32::from_rgb(24, 108, 210));
    v.widgets.hovered.corner_radius = radius;
    v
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
    pub send_fill: Color32,
    pub success_fill: Color32,
}

impl UiPalette {
    pub fn from_visuals(visuals: &egui::Visuals) -> Self {
        if visuals.dark_mode {
            let high_contrast = visuals.panel_fill.r() <= 12;
            if high_contrast {
                Self {
                    muted_text: Color32::from_gray(232),
                    subtle_text: Color32::from_gray(214),
                    error_text: Color32::from_rgb(255, 115, 115),
                    ok_text: Color32::from_rgb(120, 240, 150),
                    warn_text: Color32::from_rgb(255, 218, 95),
                    card_fill: Color32::from_rgb(16, 20, 28),
                    card_stroke: Color32::from_rgb(160, 180, 210),
                    primary_fill: Color32::from_rgb(0, 122, 235),
                    send_fill: Color32::from_rgb(232, 106, 22),
                    success_fill: Color32::from_rgb(28, 152, 82),
                }
            } else {
                Self {
                    muted_text: Color32::from_gray(204),
                    subtle_text: Color32::from_gray(184),
                    error_text: Color32::from_rgb(255, 130, 130),
                    ok_text: Color32::from_rgb(130, 222, 150),
                    warn_text: Color32::from_rgb(255, 208, 112),
                    card_fill: Color32::from_rgb(28, 34, 44),
                    card_stroke: Color32::from_rgb(92, 108, 132),
                    primary_fill: Color32::from_rgb(34, 124, 224),
                    send_fill: Color32::from_rgb(224, 104, 28),
                    success_fill: Color32::from_rgb(36, 146, 86),
                }
            }
        } else {
            Self {
                muted_text: Color32::from_gray(60),
                subtle_text: Color32::from_gray(82),
                error_text: Color32::from_rgb(192, 32, 32),
                ok_text: Color32::from_rgb(20, 128, 56),
                warn_text: Color32::from_rgb(168, 94, 8),
                card_fill: Color32::from_rgb(246, 249, 253),
                card_stroke: Color32::from_rgb(152, 166, 186),
                primary_fill: Color32::from_rgb(24, 110, 212),
                send_fill: Color32::from_rgb(212, 92, 18),
                success_fill: Color32::from_rgb(28, 134, 72),
            }
        }
    }
}

/// Draw a tiny crisp color swatch square without relying on Unicode box/circle glyphs.
pub fn color_swatch(ui: &mut egui::Ui, color: Color32, size: f32) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(size, size), egui::Sense::hover());
    ui.painter().rect_filled(rect, 2.0, color);
}

/// Framed toggle button that looks clearly clickable whether selected or not.
pub fn toggle_button(
    selected: bool,
    label: impl Into<String>,
    palette: UiPalette,
) -> egui::Button<'static> {
    let text = label.into();
    if selected {
        egui::Button::new(egui::RichText::new(text).strong().color(Color32::WHITE))
            .fill(palette.primary_fill)
            .stroke(Stroke::new(1.5_f32, Color32::from_rgb(185, 225, 255)))
    } else {
        egui::Button::new(egui::RichText::new(text))
    }
}
