//! Section 10.2: Hotend melt-capacity and thermal reservoir physics model.

use super::traits::{HotendTrait, NozzleMaterial};

/// Polymer family of a filament. The melt model's constants depend on it, so PETG or
/// ABS is not modelled as PLA. A material profile that omits the key is PLA.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Polymer {
    /// PLA and PLA blends: semi-crystalline, so the latent heat of fusion counts.
    #[default]
    Pla,
    /// PETG: amorphous copolyester, no latent heat.
    Petg,
    /// ABS and ASA: amorphous styrenics, one set of constants for both.
    AbsAsa,
    /// TPU and other flexible polyurethanes.
    Tpu,
}

impl Polymer {
    /// Name as written in a material profile.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Pla => "pla",
            Self::Petg => "petg",
            Self::AbsAsa => "abs_asa",
            Self::Tpu => "tpu",
        }
    }

    /// Read a polymer from a vendor filament label, for example "PETG", "ASA-Tuff" or
    /// "Lion TPU! Delta". PrusaSlicer writes `PET` for PETG, so that counts too. An
    /// unknown or empty label is PLA.
    pub fn from_label(label: &str) -> Self {
        let label = label.to_ascii_uppercase();
        if label.contains("PET") {
            Self::Petg
        } else if label.contains("ABS") || label.contains("ASA") {
            Self::AbsAsa
        } else if label.contains("TPU") || label.contains("FLEX") {
            Self::Tpu
        } else {
            Self::Pla
        }
    }

    /// Short label for warnings and reports.
    pub fn label(self) -> &'static str {
        match self {
            Self::Pla => "PLA",
            Self::Petg => "PETG",
            Self::AbsAsa => "ABS/ASA",
            Self::Tpu => "TPU",
        }
    }

    /// Print temperature window the model must stay inside (C).
    pub fn temperature_window_c(self) -> (f64, f64) {
        match self {
            Self::Pla => (185.0, 235.0),
            Self::Petg => (220.0, 265.0),
            Self::AbsAsa => (230.0, 285.0),
            Self::Tpu => (200.0, 250.0),
        }
    }

    /// Safe bed temperature window for this polymer (C).
    pub fn bed_temperature_window_c(self) -> (f64, f64) {
        match self {
            Self::Pla => (40.0, 75.0),
            Self::Petg => (60.0, 95.0),
            Self::AbsAsa => (75.0, 115.0),
            Self::Tpu => (25.0, 65.0),
        }
    }

    /// Thermal properties at a print temperature.
    pub fn thermal_props(self, print_temp_c: f64) -> PolymerThermalProps {
        PolymerThermalProps::for_polymer(self, print_temp_c)
    }
}

/// Thermal properties of a filament polymer for melt-rate estimation.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PolymerThermalProps {
    /// Specific heat capacity (J / (g * K)).
    pub specific_heat_j_g_k: f64,
    /// Density in g/cm^3 (equals mg/mm^3).
    pub density_g_cm3: f64,
    /// Latent heat of fusion (J/g); 0 for amorphous polymers (ABS/ASA/PETG).
    pub latent_heat_j_g: f64,
    /// Target print temperature (C).
    pub print_temp_c: f64,
    /// Ambient / incoming filament temperature (C).
    pub ambient_temp_c: f64,
}

impl PolymerThermalProps {
    /// Constants for the material's polymer family.
    pub fn for_polymer(polymer: Polymer, print_temp_c: f64) -> Self {
        match polymer {
            Polymer::Pla => Self::pla(print_temp_c),
            Polymer::Petg => Self::petg(print_temp_c),
            Polymer::AbsAsa => Self::abs_asa(print_temp_c),
            Polymer::Tpu => Self::tpu(print_temp_c),
        }
    }

    pub fn pla(print_temp_c: f64) -> Self {
        Self {
            specific_heat_j_g_k: 1.80,
            density_g_cm3: 1.24,
            latent_heat_j_g: 25.0,
            print_temp_c,
            ambient_temp_c: 25.0,
        }
    }

    pub fn petg(print_temp_c: f64) -> Self {
        Self {
            specific_heat_j_g_k: 1.30,
            density_g_cm3: 1.27,
            latent_heat_j_g: 0.0,
            print_temp_c,
            ambient_temp_c: 25.0,
        }
    }

    pub fn abs_asa(print_temp_c: f64) -> Self {
        Self {
            specific_heat_j_g_k: 1.50,
            density_g_cm3: 1.07,
            latent_heat_j_g: 0.0,
            print_temp_c,
            ambient_temp_c: 35.0,
        }
    }

    /// Flexible polyurethane: high specific heat, no latent heat.
    pub fn tpu(print_temp_c: f64) -> Self {
        Self {
            specific_heat_j_g_k: 2.00,
            density_g_cm3: 1.21,
            latent_heat_j_g: 0.0,
            print_temp_c,
            ambient_temp_c: 25.0,
        }
    }

    /// Energy required to heat and melt 1 mm^3 of filament (Joules / mm^3).
    pub fn energy_per_mm3_j(&self) -> f64 {
        let delta_t = (self.print_temp_c - self.ambient_temp_c).max(1.0);
        let mass_g_per_mm3 = self.density_g_cm3 * 1e-3;
        mass_g_per_mm3 * (self.specific_heat_j_g_k * delta_t + self.latent_heat_j_g)
    }
}

/// Estimated hotend flow limits and short-burst thermal buffer.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MeltCapacityEstimate {
    /// Sustainable steady-state volumetric flow (mm^3/s).
    pub steady_flow_mm3_s: f64,
    /// Short-burst volumetric flow before thermal droop (mm^3/s).
    pub burst_flow_mm3_s: f64,
    /// Available thermal reservoir energy for a 5 C droop budget (Joules).
    pub reservoir_energy_j: f64,
    /// Limiting factor ("heat_transfer" or "heater_power").
    pub bottleneck: &'static str,
}

/// Nozzle material multiplier relative to standard brass (1.0).
pub fn nozzle_conductivity_factor(mat: &NozzleMaterial) -> f64 {
    match mat {
        NozzleMaterial::Brass => 1.00,
        NozzleMaterial::Copper => 1.18,
        NozzleMaterial::HardenedSteel => 0.72,
        NozzleMaterial::TungstenCarbide => 1.08,
        NozzleMaterial::ChtBrass => 1.45,
        NozzleMaterial::ChtHardened => 1.15,
    }
}

/// Estimate steady-state and burst volumetric flow for a hotend + polymer pair.
pub fn estimate_melt_capacity(
    hotend: &HotendTrait,
    polymer: &PolymerThermalProps,
) -> MeltCapacityEstimate {
    // Geometry-limited heat transfer: baseline V6 (11.5 mm brass) ~ 12.5 mm^3/s on PLA.
    let k_nozzle = nozzle_conductivity_factor(&hotend.nozzle_material);
    let geom_flow = (hotend.melt_zone_mm / 11.5) * 12.5 * k_nozzle;

    // Heater-limited flow: assume 65% of cartridge watts reach the melt zone (rest is convective/radiative loss).
    let usable_watts = (hotend.heater_watts * 0.65).max(5.0);
    let j_per_mm3 = polymer.energy_per_mm3_j();
    let power_flow = usable_watts / j_per_mm3;

    let (steady, bottleneck) = if geom_flow <= power_flow {
        (geom_flow, "heat_transfer")
    } else {
        (power_flow, "heater_power")
    };

    // Thermal reservoir: 5 C allowable droop before visible viscosity spike.
    let reservoir_j = (hotend.thermal_mass_j_per_k * 5.0).max(0.0);
    // Burst flow assumes a 2-second peak extrusion window drawing from the reservoir.
    let burst_bonus = (reservoir_j / 2.0) / j_per_mm3;
    let burst = (steady + burst_bonus * 0.25).min(steady * 1.35);

    MeltCapacityEstimate {
        steady_flow_mm3_s: (steady * 10.0).round() / 10.0,
        burst_flow_mm3_s: (burst * 10.0).round() / 10.0,
        reservoir_energy_j: (reservoir_j * 10.0).round() / 10.0,
        bottleneck,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cht_high_flow_outperforms_standard_v6() {
        let pla = PolymerThermalProps::pla(210.0);
        let v6 = HotendTrait {
            melt_zone_mm: 11.5,
            heater_watts: 40.0,
            nozzle_material: NozzleMaterial::Brass,
            thermal_mass_j_per_k: 12.0,
            max_temp_c: 285.0,
        };
        let k1_cht = HotendTrait {
            melt_zone_mm: 23.0,
            heater_watts: 60.0,
            nozzle_material: NozzleMaterial::ChtBrass,
            thermal_mass_j_per_k: 10.0,
            max_temp_c: 300.0,
        };

        let est_v6 = estimate_melt_capacity(&v6, &pla);
        let est_k1 = estimate_melt_capacity(&k1_cht, &pla);

        assert!(est_v6.steady_flow_mm3_s >= 11.0 && est_v6.steady_flow_mm3_s <= 14.0);
        assert!(est_k1.steady_flow_mm3_s > est_v6.steady_flow_mm3_s * 2.0);
        assert!(est_k1.burst_flow_mm3_s > est_k1.steady_flow_mm3_s);
    }

    #[test]
    fn polymer_selects_its_own_constants() {
        let pla = PolymerThermalProps::for_polymer(Polymer::Pla, 210.0);
        let petg = PolymerThermalProps::for_polymer(Polymer::Petg, 240.0);
        assert_eq!(pla, PolymerThermalProps::pla(210.0));
        assert_eq!(petg, PolymerThermalProps::petg(240.0));
        assert_ne!(pla, petg);
        // PLA is semi-crystalline: it needs the latent heat on top of the specific heat.
        assert!(pla.latent_heat_j_g > petg.latent_heat_j_g);
        assert_eq!(
            PolymerThermalProps::for_polymer(Polymer::Tpu, 230.0).latent_heat_j_g,
            0.0
        );
    }

    #[test]
    fn heater_limited_flow_follows_the_polymer() {
        // A 6 W heater, not the melt-zone geometry, is the limit here, so the energy
        // per mm^3 decides how much the hotend can melt.
        let weak_hotend = HotendTrait {
            melt_zone_mm: 11.5,
            heater_watts: 6.0,
            nozzle_material: NozzleMaterial::Brass,
            thermal_mass_j_per_k: 12.0,
            max_temp_c: 285.0,
        };
        let pla = estimate_melt_capacity(&weak_hotend, &PolymerThermalProps::pla(210.0));
        let petg = estimate_melt_capacity(&weak_hotend, &PolymerThermalProps::petg(240.0));
        assert_eq!(pla.bottleneck, "heater_power");
        assert!(
            petg.steady_flow_mm3_s > pla.steady_flow_mm3_s,
            "PETG at 240 C needs less energy per mm^3 than PLA at 210 C: {} vs {}",
            petg.steady_flow_mm3_s,
            pla.steady_flow_mm3_s
        );
    }

    #[test]
    fn vendor_labels_map_to_polymers() {
        assert_eq!(Polymer::from_label("PETG"), Polymer::Petg);
        // PrusaSlicer writes PET for PETG.
        assert_eq!(Polymer::from_label("PET"), Polymer::Petg);
        assert_eq!(Polymer::from_label("Lion TPU! Delta"), Polymer::Tpu);
        assert_eq!(Polymer::from_label("FLEX"), Polymer::Tpu);
        assert_eq!(Polymer::from_label("ASA-Tuff"), Polymer::AbsAsa);
        assert_eq!(Polymer::from_label("Lion PLA Delta"), Polymer::Pla);
        assert_eq!(Polymer::from_label(""), Polymer::Pla);
    }

    #[test]
    fn hardened_steel_reduces_steady_flow_vs_brass() {
        let pla = PolymerThermalProps::pla(210.0);
        let brass = HotendTrait {
            melt_zone_mm: 15.0,
            heater_watts: 60.0,
            nozzle_material: NozzleMaterial::Brass,
            thermal_mass_j_per_k: 12.0,
            max_temp_c: 300.0,
        };
        let steel = HotendTrait {
            nozzle_material: NozzleMaterial::HardenedSteel,
            ..brass.clone()
        };
        assert!(
            estimate_melt_capacity(&steel, &pla).steady_flow_mm3_s
                < estimate_melt_capacity(&brass, &pla).steady_flow_mm3_s
        );
    }
}
