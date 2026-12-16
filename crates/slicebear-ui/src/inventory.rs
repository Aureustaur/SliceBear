//! Filament spools that the user has in stock.
//!
//! The list is separate from the material profiles: a profile says how a polymer
//! prints, a spool says how much of a colour is left. The file lives next to
//! `ui.toml`, so it follows the same XDG config directory.

use std::collections::BTreeMap;
use std::path::Path;

use serde::{Deserialize, Serialize};

pub const DEFAULT_FULL_G: f64 = 1000.0;
pub const DEFAULT_COLOR: &str = "#C9CDD4";

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SpoolCalibration {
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

impl SpoolCalibration {
    pub fn normalize(&mut self) {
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

    pub fn is_empty(&self) -> bool {
        self.nozzle_temp_c.is_none()
            && self.bed_temp_c.is_none()
            && self.flow_ratio.is_none()
            && self.max_volumetric_flow_mm3_s.is_none()
            && self.pressure_advance.is_none()
            && self.retract_mm.is_none()
            && self.wipe_mm.is_none()
    }

    pub fn merged_with(&self, over: &Self) -> Self {
        Self {
            nozzle_temp_c: over.nozzle_temp_c.or(self.nozzle_temp_c),
            bed_temp_c: over.bed_temp_c.or(self.bed_temp_c),
            flow_ratio: over.flow_ratio.or(self.flow_ratio),
            max_volumetric_flow_mm3_s: over
                .max_volumetric_flow_mm3_s
                .or(self.max_volumetric_flow_mm3_s),
            pressure_advance: over.pressure_advance.or(self.pressure_advance),
            retract_mm: over.retract_mm.or(self.retract_mm),
            wipe_mm: over.wipe_mm.or(self.wipe_mm),
        }
    }

    pub fn summary(&self) -> Option<String> {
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
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub machines: BTreeMap<String, SpoolCalibration>,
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
            machines: BTreeMap::new(),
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
        let mut defaults = self.default_calibration();
        defaults.normalize();
        self.set_default_calibration(defaults);

        let existing = std::mem::take(&mut self.machines);
        for (raw_id, mut cal) in existing {
            let key = raw_id.trim().to_string();
            if key.is_empty() {
                continue;
            }
            cal.normalize();
            if !cal.is_empty() {
                self.machines.insert(key, cal);
            }
        }
    }

    pub fn default_calibration(&self) -> SpoolCalibration {
        SpoolCalibration {
            nozzle_temp_c: self.nozzle_temp_c,
            bed_temp_c: self.bed_temp_c,
            flow_ratio: self.flow_ratio,
            max_volumetric_flow_mm3_s: self.max_volumetric_flow_mm3_s,
            pressure_advance: self.pressure_advance,
            retract_mm: self.retract_mm,
            wipe_mm: self.wipe_mm,
        }
    }

    pub fn set_default_calibration(&mut self, cal: SpoolCalibration) {
        self.nozzle_temp_c = cal.nozzle_temp_c;
        self.bed_temp_c = cal.bed_temp_c;
        self.flow_ratio = cal.flow_ratio;
        self.max_volumetric_flow_mm3_s = cal.max_volumetric_flow_mm3_s;
        self.pressure_advance = cal.pressure_advance;
        self.retract_mm = cal.retract_mm;
        self.wipe_mm = cal.wipe_mm;
    }

    pub fn resolved_calibration(&self, machine_id: &str) -> SpoolCalibration {
        let base = self.default_calibration();
        if let Some(over) = self.machines.get(machine_id) {
            base.merged_with(over)
        } else {
            base
        }
    }

    pub fn calibration_summary(&self) -> Option<String> {
        self.default_calibration().summary()
    }

    pub fn calibration_summary_for(&self, machine_id: &str) -> Option<String> {
        self.resolved_calibration(machine_id).summary()
    }

    pub fn machine_summaries(&self) -> Vec<(String, String)> {
        self.machines
            .iter()
            .filter_map(|(id, cal)| cal.summary().map(|summary| (id.clone(), summary)))
            .collect()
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

    /// Check whether the selected spool has enough grams for the next print.
    /// Returns `None` when no spool is selected, the estimate is not positive, or
    /// the spool has enough filament.
    pub fn stock_warning(&self, needed_g: f64) -> Option<StockWarning> {
        if !needed_g.is_finite() || needed_g <= 0.0 {
            return None;
        }
        let spool = self.selected()?;
        let short_g = needed_g - spool.remaining_g;
        (short_g > 0.01).then(|| StockWarning {
            spool_name: spool.name.clone(),
            remaining_g: spool.remaining_g,
            needed_g,
            short_g,
        })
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

/// A selected spool that does not have enough filament for the estimated print.
#[derive(Debug, Clone, PartialEq)]
pub struct StockWarning {
    pub spool_name: String,
    pub remaining_g: f64,
    pub needed_g: f64,
    pub short_g: f64,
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
    fn stock_warning_reports_a_short_selected_spool() {
        let mut inventory = Inventory::default();
        assert!(inventory.stock_warning(50.0).is_none());
        let id = inventory.add(spool("PLA Black"));
        inventory.selected = Some(id);
        inventory.spools[0].remaining_g = 40.0;
        assert!(inventory.stock_warning(25.0).is_none());
        let warning = inventory.stock_warning(60.0).expect("short spool warning");
        assert_eq!(warning.spool_name, "PLA Black");
        assert_eq!(warning.remaining_g, 40.0);
        assert_eq!(warning.needed_g, 60.0);
        assert!((warning.short_g - 20.0).abs() < 1e-9);
        assert!(inventory.stock_warning(0.0).is_none());
        inventory.selected = None;
        assert!(inventory.stock_warning(60.0).is_none());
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

    #[test]
    fn per_machine_spool_calibration_overrides_defaults_and_prunes_empty() {
        let mut s = spool("Multi-printer PETG");
        s.nozzle_temp_c = Some(238.0);
        s.bed_temp_c = Some(80.0);
        s.machines.insert(
            "bearpole".to_string(),
            SpoolCalibration {
                nozzle_temp_c: Some(242.0),
                pressure_advance: Some(0.042),
                retract_mm: Some(3.0),
                ..SpoolCalibration::default()
            },
        );
        s.machines
            .insert("empty-printer".to_string(), SpoolCalibration::default());
        s.normalize();
        assert!(!s.machines.contains_key("empty-printer"));

        let bear = s.resolved_calibration("bearpole");
        assert_eq!(bear.nozzle_temp_c, Some(242.0));
        assert_eq!(bear.bed_temp_c, Some(80.0));
        assert_eq!(bear.pressure_advance, Some(0.042));
        assert_eq!(bear.retract_mm, Some(3.0));

        let other = s.resolved_calibration("3dls");
        assert_eq!(other.nozzle_temp_c, Some(238.0));
        assert_eq!(other.bed_temp_c, Some(80.0));
        assert_eq!(other.pressure_advance, None);

        let mut inv = Inventory::default();
        inv.add(s);
        let text = toml::to_string_pretty(&inv).expect("serialize per-machine");
        let mut back: Inventory = toml::from_str(&text).expect("parse per-machine");
        back.normalize();
        assert_eq!(
            back.spools[0].resolved_calibration("bearpole").retract_mm,
            Some(3.0)
        );
    }
}
