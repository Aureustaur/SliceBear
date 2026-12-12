//! Section 10.2: Hotend melt-capacity and thermal reservoir physics model.

use super::traits::{HotendTrait, NozzleMaterial};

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
