//! Print presets. These are the four user-facing intents and their generic starting values;
//! a machine overrides them in `[print.presets.<id>]` (a `config::MaterialPrint` block) and
//! a filament in `[print.materials.<id>]`.

use crate::error::{Error, Result};
use crate::planner::InfillPattern;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Preset {
    Draft,
    Functional,
    Strong,
    Fine,
}

#[derive(Debug, Clone, Copy)]
pub struct PresetParams {
    pub layer_height_mm: f64,
    pub perimeters: u32,
    pub infill_density: f64,
    pub infill_pattern: InfillPattern,
}

impl Preset {
    pub const ALL: [Preset; 4] = [
        Preset::Draft,
        Preset::Functional,
        Preset::Strong,
        Preset::Fine,
    ];

    pub fn parse(value: &str) -> Result<Self> {
        let key = value.trim().to_ascii_lowercase().replace('_', "-");
        match key.as_str() {
            "draft" | "fast" | "fast-draft" => Ok(Preset::Draft),
            "functional" | "standard" => Ok(Preset::Functional),
            "strong" => Ok(Preset::Strong),
            "fine" | "fine-detail" | "detail" => Ok(Preset::Fine),
            other => Err(Error::config(format!(
                "unknown preset '{other}': use draft, functional, strong or fine"
            ))),
        }
    }

    /// The preset's canonical name, used both in the G-code header and as its
    /// `[print.presets.<label>]` key.
    pub fn label(&self) -> &'static str {
        match self {
            Preset::Draft => "draft",
            Preset::Functional => "functional",
            Preset::Strong => "strong",
            Preset::Fine => "fine",
        }
    }

    pub fn params(&self) -> PresetParams {
        match self {
            Preset::Draft => PresetParams {
                layer_height_mm: 0.28,
                perimeters: 2,
                infill_density: 0.10,
                infill_pattern: InfillPattern::Rectilinear,
            },
            Preset::Functional => PresetParams {
                layer_height_mm: 0.20,
                perimeters: 3,
                infill_density: 0.20,
                infill_pattern: InfillPattern::Rectilinear,
            },
            Preset::Strong => PresetParams {
                layer_height_mm: 0.20,
                perimeters: 4,
                infill_density: 0.40,
                infill_pattern: InfillPattern::Grid,
            },
            Preset::Fine => PresetParams {
                layer_height_mm: 0.12,
                perimeters: 4,
                infill_density: 0.20,
                infill_pattern: InfillPattern::Rectilinear,
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preset_aliases_parse() {
        assert_eq!(Preset::parse("functional").unwrap(), Preset::Functional);
        assert_eq!(Preset::parse("Fast_Draft").unwrap(), Preset::Draft);
        assert_eq!(Preset::parse("fine-detail").unwrap(), Preset::Fine);
        assert!(Preset::parse("ultra").is_err());
    }

    #[test]
    fn presets_stay_inside_the_machine_layer_ranges() {
        for preset in [
            Preset::Draft,
            Preset::Functional,
            Preset::Strong,
            Preset::Fine,
        ] {
            let params = preset.params();
            assert!(params.layer_height_mm >= 0.07);
            assert!(params.layer_height_mm <= 0.30);
            assert!(params.perimeters >= 1);
            assert!(params.infill_density > 0.0 && params.infill_density <= 1.0);
        }
    }
}
