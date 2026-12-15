//! Filament spools that the user has in stock.
//!
//! The list is separate from the material profiles: a profile says how a polymer
//! prints, a spool says how much of a colour is left. The file lives next to
//! `ui.toml`, so it follows the same XDG config directory.

use std::path::Path;

use serde::{Deserialize, Serialize};

pub const DEFAULT_FULL_G: f64 = 1000.0;
pub const DEFAULT_COLOR: &str = "#C9CDD4";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Spool {
    pub id: u64,
    pub name: String,
    /// Material profile id, for example `pla` or `petg`.
    pub material: String,
    pub color_name: String,
    /// `#RRGGBB`. The picker shows this colour.
    pub color: String,
    pub full_g: f64,
    pub remaining_g: f64,
    pub link: String,
    #[serde(default)]
    pub notes: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub nozzle_temp_c: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bed_temp_c: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub flow_ratio: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_volumetric_flow_mm3_s: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pressure_advance: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retract_mm: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wipe_mm: Option<f64>,
}

impl Default for Spool {
    fn default() -> Self {
        Self {
            id: 0,
            name: String::new(),
            material: String::new(),
            color_name: String::new(),
            color: DEFAULT_COLOR.to_string(),
            full_g: DEFAULT_FULL_G,
            remaining_g: DEFAULT_FULL_G,
            link: String::new(),
            notes: String::new(),
            nozzle_temp_c: None,
            bed_temp_c: None,
            flow_ratio: None,
            max_volumetric_flow_mm3_s: None,
            pressure_advance: None,
            retract_mm: None,
            wipe_mm: None,
        }
    }
}

impl Spool {
    pub fn color32(&self) -> eframe::egui::Color32 {
        let [r, g, b] = hex_to_rgb(&self.color).unwrap_or([201, 205, 212]);
        eframe::egui::Color32::from_rgb(r, g, b)
    }

    /// How much of the spool is left, 0..=1.
    pub fn percent_left(&self) -> f32 {
        if self.full_g <= 0.0 {
            return 0.0;
        }
        (self.remaining_g / self.full_g).clamp(0.0, 1.0) as f32
    }

    /// Clamp values that could come from a hand-edited file or an old version.
    pub fn normalize(&mut self) {
        self.full_g = self.full_g.clamp(1.0, 100_000.0);
        self.remaining_g = self.remaining_g.clamp(0.0, self.full_g);
        if normalize_hex(&self.color).is_none() {
            self.color = DEFAULT_COLOR.to_string();
        }
        self.nozzle_temp_c = self
            .nozzle_temp_c
            .filter(|v| v.is_finite())
            .map(|v| v.clamp(150.0, 300.0));
        self.bed_temp_c = self
            .bed_temp_c
            .filter(|v| v.is_finite())
            .map(|v| v.clamp(0.0, 130.0));
        self.flow_ratio = self
            .flow_ratio
            .filter(|v| v.is_finite())
            .map(|v| v.clamp(0.5, 1.5));
        self.max_volumetric_flow_mm3_s = self
            .max_volumetric_flow_mm3_s
            .filter(|v| v.is_finite())
            .map(|v| v.clamp(0.1, 60.0));
        self.pressure_advance = self
            .pressure_advance
            .filter(|v| v.is_finite())
            .map(|v| v.clamp(0.0, 2.0));
        self.retract_mm = self
            .retract_mm
            .filter(|v| v.is_finite())
            .map(|v| v.clamp(0.0, 5.0));
        self.wipe_mm = self
            .wipe_mm
            .filter(|v| v.is_finite())
            .map(|v| v.clamp(0.0, 20.0));
    }

    pub fn calibration_summary(&self) -> Option<String> {
        let mut parts = Vec::new();
        if let Some(v) = self.nozzle_temp_c {
            parts.push(format!("{v:.0}°C"));
        }
        if let Some(v) = self.bed_temp_c {
            parts.push(format!("Bed {v:.0}°C"));
        }
        if let Some(v) = self.flow_ratio {
            parts.push(format!("Flow {:.0}%", v * 100.0));
        }
        if let Some(v) = self.max_volumetric_flow_mm3_s {
            parts.push(format!("Max {v:.1} mm³/s"));
        }
        if let Some(v) = self.pressure_advance {
            parts.push(format!("PA {v:.3}"));
        }
        if let Some(v) = self.retract_mm {
            parts.push(format!("Ret {v:.1} mm"));
        }
        if let Some(v) = self.wipe_mm {
            parts.push(format!("Wipe {v:.1} mm"));
        }
        (!parts.is_empty()).then(|| parts.join(" · "))
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Inventory {
    pub spools: Vec<Spool>,
    /// The spool chosen for the next slice.
    pub selected: Option<u64>,
    pub next_id: u64,
}

impl Inventory {
    pub fn load(path: &Path) -> Self {
        let mut inventory: Inventory = std::fs::read_to_string(path)
            .ok()
            .and_then(|text| toml::from_str(&text).ok())
            .unwrap_or_default();
        inventory.normalize();
        inventory
    }

    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let text = toml::to_string_pretty(self).map_err(std::io::Error::other)?;
        let temporary = path.with_extension("tmp");
        std::fs::write(&temporary, text)?;
        std::fs::rename(&temporary, path)
    }

    pub fn normalize(&mut self) {
        for spool in &mut self.spools {
            spool.normalize();
        }
        let highest = self.spools.iter().map(|spool| spool.id).max().unwrap_or(0);
        self.next_id = self.next_id.max(highest + 1).max(1);
        if self
            .selected
            .is_some_and(|id| !self.spools.iter().any(|spool| spool.id == id))
        {
            self.selected = None;
        }
    }

    pub fn add(&mut self, mut spool: Spool) -> u64 {
        let id = self.next_id.max(1);
        self.next_id = id + 1;
        spool.id = id;
        self.spools.push(spool);
        id
    }

    pub fn update(&mut self, spool: Spool) {
        if let Some(slot) = self.spools.iter_mut().find(|slot| slot.id == spool.id) {
            *slot = spool;
        }
    }

    pub fn remove(&mut self, id: u64) {
        self.spools.retain(|spool| spool.id != id);
        if self.selected == Some(id) {
            self.selected = None;
        }
    }

    pub fn get(&self, id: u64) -> Option<&Spool> {
        self.spools.iter().find(|spool| spool.id == id)
    }

    pub fn selected(&self) -> Option<&Spool> {
        self.get(self.selected?)
    }

    /// Subtract the used filament from a spool. The result names the spool so the
    /// caller can put it in the notice.
    pub fn take_grams(&mut self, id: u64, grams: f64) -> Option<StockUse> {
        let spool = self.spools.iter_mut().find(|spool| spool.id == id)?;
        let requested = grams.max(0.0);
        let used = requested.min(spool.remaining_g);
        spool.remaining_g = (spool.remaining_g - used).max(0.0);
        Some(StockUse {
            name: spool.name.clone(),
            used_g: used,
            left_g: spool.remaining_g,
            short: used + 0.01 < requested,
        })
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct StockUse {
    pub name: String,
    pub used_g: f64,
    pub left_g: f64,
    pub short: bool,
}

pub fn hex_to_rgb(text: &str) -> Option<[u8; 3]> {
    let text = normalize_hex(text)?;
    let value = u32::from_str_radix(&text[1..], 16).ok()?;
    Some([
        ((value >> 16) & 0xff) as u8,
        ((value >> 8) & 0xff) as u8,
        (value & 0xff) as u8,
    ])
}

/// Accept `#RGB` and `#RRGGBB` with an optional leading `#`, and return `#RRGGBB`.
pub fn normalize_hex(text: &str) -> Option<String> {
    let text = text.trim().trim_start_matches('#');
    let expanded = match text.len() {
        3 => text.chars().flat_map(|c| [c, c]).collect::<String>(),
        6 => text.to_string(),
        _ => return None,
    };
    if !expanded.chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    Some(format!("#{}", expanded.to_ascii_uppercase()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spool(name: &str) -> Spool {
        Spool {
            name: name.to_string(),
            material: "pla".to_string(),
            color: "#112233".to_string(),
            ..Spool::default()
        }
    }

    #[test]
    fn a_spool_survives_a_toml_round_trip() {
        let mut inventory = Inventory::default();
        let id = inventory.add(spool("PLA Black"));
        assert_eq!(inventory.selected, None);
        inventory.selected = Some(id);
        let text = toml::to_string(&inventory).expect("toml");
        let mut back: Inventory = toml::from_str(&text).expect("parse");
        back.normalize();
        assert_eq!(back.spools.len(), 1);
        assert_eq!(back.selected, Some(id));
        assert_eq!(back.spools[0].name, "PLA Black");
        assert_eq!(back.spools[0].color, "#112233");
    }

    #[test]
    fn taking_filament_stops_at_zero() {
        let mut inventory = Inventory::default();
        let id = inventory.add(spool("PLA Black"));
        let first = inventory.take_grams(id, 250.0).expect("a spool");
        assert!((first.left_g - 750.0).abs() < 1e-9);
        assert!(!first.short);
        let second = inventory.take_grams(id, 900.0).expect("a spool");
        assert!((second.used_g - 750.0).abs() < 1e-9);
        assert!((second.left_g).abs() < 1e-9);
        assert!(second.short);
    }

    #[test]
    fn a_bad_color_becomes_the_default() {
        let mut spool = spool("Old file");
        spool.color = "not a color".to_string();
        spool.normalize();
        assert_eq!(spool.color, DEFAULT_COLOR);
        assert_eq!(
            spool.color32(),
            eframe::egui::Color32::from_rgb(201, 205, 212)
        );
    }

    #[test]
    fn hex_colors_accept_short_and_long_forms() {
        assert_eq!(normalize_hex("#abc").as_deref(), Some("#AABBCC"));
        assert_eq!(normalize_hex("A1b2C3").as_deref(), Some("#A1B2C3"));
        assert_eq!(hex_to_rgb("#112233"), Some([0x11, 0x22, 0x33]));
    }

    #[test]
    fn the_spool_file_is_written_and_read_back() {
        let unique = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|duration| duration.as_nanos())
            .unwrap_or(0);
        let path = std::env::temp_dir().join(format!(
            "slicebear-filament-{}-{unique}.toml",
            std::process::id()
        ));
        let mut inventory = Inventory::default();
        let id = inventory.add(spool("PLA Black"));
        inventory.selected = Some(id);
        inventory.save(&path).expect("save the spool file");
        let back = Inventory::load(&path);
        assert_eq!(back.spools.len(), 1);
        assert_eq!(back.spools[0].name, "PLA Black");
        assert_eq!(back.selected, Some(id));
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn removing_the_selected_spool_clears_the_choice() {
        let mut inventory = Inventory::default();
        let id = inventory.add(spool("PLA Black"));
        inventory.selected = Some(id);
        inventory.remove(id);
        assert!(inventory.spools.is_empty());
        assert_eq!(inventory.selected, None);
    }

    #[test]
    fn spool_calibration_fields_round_trip_and_clamp() {
        let mut s = spool("Tuned PETG");
        s.nozzle_temp_c = Some(242.0);
        s.flow_ratio = Some(2.4);
        s.max_volumetric_flow_mm3_s = Some(13.5);
        s.pressure_advance = Some(0.045);
        s.retract_mm = Some(3.2);
        s.wipe_mm = Some(1.5);
        s.normalize();
        assert_eq!(s.flow_ratio, Some(1.5));
        assert!(s.calibration_summary().is_some());
        assert!(s.calibration_summary().expect("summary").contains("242°C"));

        let mut inv = Inventory::default();
        inv.add(s);
        let text = toml::to_string_pretty(&inv).expect("serialize");
        let mut back: Inventory = toml::from_str(&text).expect("parse");
        back.normalize();
        let parsed = &back.spools[0];
        assert_eq!(parsed.nozzle_temp_c, Some(242.0));
        assert_eq!(parsed.flow_ratio, Some(1.5));
        assert_eq!(parsed.max_volumetric_flow_mm3_s, Some(13.5));
        assert_eq!(parsed.pressure_advance, Some(0.045));
        assert_eq!(parsed.retract_mm, Some(3.2));
        assert_eq!(parsed.wipe_mm, Some(1.5));

        // Legacy spool TOML without calibration fields loads cleanly.
        let legacy = r#"
next_id = 2
[[spools]]
id = 1
name = "Old PLA"
material = "pla"
"#;
        let legacy_inv: Inventory = toml::from_str(legacy).expect("legacy parse");
        assert_eq!(legacy_inv.spools.len(), 1);
        assert!(legacy_inv.spools[0].calibration_summary().is_none());
    }
}
