//! Built-in hardware presets for common aftermarket hotends and extruders.

use super::traits::{DriveTopology, NozzleMaterial};

/// Preset physical parameters for a hotend assembly.
#[derive(Debug, Clone, PartialEq)]
pub struct HotendPreset {
    pub id: &'static str,
    pub label: &'static str,
    pub melt_zone_mm: f64,
    pub heater_watts: f64,
    pub thermal_mass_j_per_k: f64,
    pub max_temp_c: f64,
    pub nozzle_material: NozzleMaterial,
}

/// Preset physical parameters for an extruder drive assembly.
#[derive(Debug, Clone, PartialEq)]
pub struct ExtruderPreset {
    pub id: &'static str,
    pub label: &'static str,
    pub topology: DriveTopology,
    pub gear_ratio: f64,
    pub filament_path_mm: f64,
    pub max_push_force_n: f64,
}

pub const HOTEND_PRESETS: &[HotendPreset] = &[
    HotendPreset {
        id: "v6_standard",
        label: "E3D V6 Standard (11.5 mm, 40 W)",
        melt_zone_mm: 11.5,
        heater_watts: 40.0,
        thermal_mass_j_per_k: 12.0,
        max_temp_c: 290.0,
        nozzle_material: NozzleMaterial::Brass,
    },
    HotendPreset {
        id: "biqu_h2_v2s",
        label: "BIQU H2 V2S (14.5 mm, 40 W)",
        melt_zone_mm: 14.5,
        heater_watts: 40.0,
        thermal_mass_j_per_k: 11.0,
        max_temp_c: 270.0,
        nozzle_material: NozzleMaterial::Brass,
    },
    HotendPreset {
        id: "e3d_revo",
        label: "E3D Revo (12.0 mm, 40 W)",
        melt_zone_mm: 12.0,
        heater_watts: 40.0,
        thermal_mass_j_per_k: 8.0,
        max_temp_c: 300.0,
        nozzle_material: NozzleMaterial::Brass,
    },
    HotendPreset {
        id: "tz_v6",
        label: "Bambu / TZ V6 Ceramic (15.0 mm, 60 W)",
        melt_zone_mm: 15.0,
        heater_watts: 60.0,
        thermal_mass_j_per_k: 7.5,
        max_temp_c: 300.0,
        nozzle_material: NozzleMaterial::HardenedSteel,
    },
    HotendPreset {
        id: "volcano",
        label: "E3D Volcano (20.0 mm, 50 W)",
        melt_zone_mm: 20.0,
        heater_watts: 50.0,
        thermal_mass_j_per_k: 18.0,
        max_temp_c: 300.0,
        nozzle_material: NozzleMaterial::Brass,
    },
    HotendPreset {
        id: "k1_ceramic",
        label: "Creality K1 Ceramic (23.0 mm, 60 W)",
        melt_zone_mm: 23.0,
        heater_watts: 60.0,
        thermal_mass_j_per_k: 9.0,
        max_temp_c: 300.0,
        nozzle_material: NozzleMaterial::Copper,
    },
    HotendPreset {
        id: "rapido_2_uhf",
        label: "Phaetus Rapido 2 UHF (24.0 mm, 70 W)",
        melt_zone_mm: 24.0,
        heater_watts: 70.0,
        thermal_mass_j_per_k: 11.5,
        max_temp_c: 350.0,
        nozzle_material: NozzleMaterial::Copper,
    },
];

pub const EXTRUDER_PRESETS: &[ExtruderPreset] = &[
    ExtruderPreset {
        id: "biqu_h2_v2s",
        label: "BIQU H2 V2S Direct (7:1)",
        topology: DriveTopology::DirectDrive,
        gear_ratio: 7.0,
        filament_path_mm: 32.0,
        max_push_force_n: 70.0,
    },
    ExtruderPreset {
        id: "orbiter_2",
        label: "Orbiter 2.0 Direct (7.5:1)",
        topology: DriveTopology::DirectDrive,
        gear_ratio: 7.5,
        filament_path_mm: 40.0,
        max_push_force_n: 65.0,
    },
    ExtruderPreset {
        id: "sherpa_mini",
        label: "Sherpa Mini Direct (5:1)",
        topology: DriveTopology::DirectDrive,
        gear_ratio: 5.0,
        filament_path_mm: 45.0,
        max_push_force_n: 50.0,
    },
    ExtruderPreset {
        id: "k1_direct",
        label: "Creality K1 Direct (3.5:1)",
        topology: DriveTopology::DirectDrive,
        gear_ratio: 3.5,
        filament_path_mm: 38.0,
        max_push_force_n: 55.0,
    },
    ExtruderPreset {
        id: "bmg_direct",
        label: "BMG Direct (3:1)",
        topology: DriveTopology::DirectDrive,
        gear_ratio: 3.0,
        filament_path_mm: 50.0,
        max_push_force_n: 55.0,
    },
    ExtruderPreset {
        id: "bmg_bowden",
        label: "BMG Bowden (3:1, 450 mm)",
        topology: DriveTopology::Bowden,
        gear_ratio: 3.0,
        filament_path_mm: 450.0,
        max_push_force_n: 50.0,
    },
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catalog_presets_have_valid_positive_physical_values() {
        assert!(HOTEND_PRESETS.len() >= 6);
        assert!(EXTRUDER_PRESETS.len() >= 5);
        for h in HOTEND_PRESETS {
            assert!(h.melt_zone_mm > 5.0 && h.heater_watts >= 20.0);
        }
        for e in EXTRUDER_PRESETS {
            assert!(e.gear_ratio >= 1.0 && e.filament_path_mm >= 15.0);
        }
    }
}
