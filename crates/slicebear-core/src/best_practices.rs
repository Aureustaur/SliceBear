//! Printer × Material starting best practices and starter profile generator.
//!
//! Centralizes the empirically validated print-reliability baselines (first-layer speed,
//! acceleration, bead width, flow multiplier, wall-fill overlap, skirt priming, tree
//! support geometry, drive-aware retraction/PA, and material cooling/speed limits) so the
//! Add Printer Wizard, Setup & Tune guide, Calibration generators, and example templates
//! all pull from one table.

use crate::config::{self, Firmware, Kinematics, MachineProfile};

/// Broad printer motion & stiffness class used for starting baselines.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PrinterArchetype {
    BedSlinger,
    CoreXy,
    Delta,
}

impl PrinterArchetype {
    pub const ALL: [PrinterArchetype; 3] = [
        PrinterArchetype::BedSlinger,
        PrinterArchetype::CoreXy,
        PrinterArchetype::Delta,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::BedSlinger => "Generic Bed-Slinger (Ender / Prusa style)",
            Self::CoreXy => "Generic CoreXY (Voron / Bambu-class)",
            Self::Delta => "Generic Delta (FLSUN / Kossel style)",
        }
    }

    pub fn short_label(self) -> &'static str {
        match self {
            Self::BedSlinger => "Bed-Slinger",
            Self::CoreXy => "CoreXY",
            Self::Delta => "Delta",
        }
    }

    /// Infer the printer archetype from an existing `MachineProfile`.
    pub fn infer_from_profile(profile: &MachineProfile) -> Self {
        match profile.machine.kinematics {
            Kinematics::Delta => Self::Delta,
            Kinematics::Cartesian => {
                if profile.motion.max_accel_mm_s2 >= 3500.0
                    || profile.motion.max_speed_xy_mm_s >= 350.0
                {
                    Self::CoreXy
                } else {
                    Self::BedSlinger
                }
            }
        }
    }
}

/// Extruder drive topology.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DriveKind {
    Direct,
    Bowden,
}

impl DriveKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Direct => "Direct Drive",
            Self::Bowden => "Bowden",
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Direct => "direct",
            Self::Bowden => "bowden",
        }
    }

    pub fn from_str_lossy(value: &str) -> Self {
        if value.trim().eq_ignore_ascii_case("bowden") {
            Self::Bowden
        } else {
            Self::Direct
        }
    }

    pub fn infer_from_profile(profile: &MachineProfile) -> Self {
        Self::from_str_lossy(&profile.extruder.drive_type)
    }
}

/// Part-cooling blower hardware class.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CoolingKind {
    Axial,
    Single5015,
    Dual5015,
    CpapEsc,
}

impl CoolingKind {
    pub const ALL: [CoolingKind; 4] = [
        CoolingKind::Axial,
        CoolingKind::Single5015,
        CoolingKind::Dual5015,
        CoolingKind::CpapEsc,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Axial => "Axial (4010/4020)",
            Self::Single5015 => "Single 5015",
            Self::Dual5015 => "Dual 5015",
            Self::CpapEsc => "CPAP ESC",
        }
    }

    pub fn toml_type(self) -> &'static str {
        match self {
            Self::Axial => "axial",
            Self::Single5015 => "radial5015",
            Self::Dual5015 => "dual5015",
            Self::CpapEsc => "cpap",
        }
    }

    pub fn min_spin_floor_pct(self) -> f64 {
        match self {
            Self::Axial => 0.0,
            Self::Single5015 | Self::Dual5015 => 10.0,
            Self::CpapEsc => 12.0,
        }
    }

    pub fn max_power_cap_pct(self) -> f64 {
        match self {
            Self::CpapEsc => 40.0,
            Self::Axial | Self::Single5015 | Self::Dual5015 => 100.0,
        }
    }

    pub fn fan_lead_time_ms(self) -> f64 {
        match self {
            Self::Axial => 250.0,
            Self::Single5015 | Self::Dual5015 => 350.0,
            Self::CpapEsc => 650.0,
        }
    }

    pub fn infer_from_profile(profile: &MachineProfile) -> Self {
        let ty = profile.cooling.cooling_type.trim().to_ascii_lowercase();
        if ty.contains("cpap") {
            Self::CpapEsc
        } else if ty.contains("dual") {
            Self::Dual5015
        } else if ty.contains("5015") || ty.contains("radial") {
            Self::Single5015
        } else {
            Self::Axial
        }
    }
}

/// Core supported material families.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MaterialKind {
    Pla,
    PlaPlus,
    Petg,
    Asa,
    Tpu,
}

impl MaterialKind {
    pub const ALL: [MaterialKind; 5] = [
        MaterialKind::Pla,
        MaterialKind::PlaPlus,
        MaterialKind::Petg,
        MaterialKind::Asa,
        MaterialKind::Tpu,
    ];

    pub fn id(self) -> &'static str {
        match self {
            Self::Pla => "pla",
            Self::PlaPlus => "pla_plus",
            Self::Petg => "petg",
            Self::Asa => "asa",
            Self::Tpu => "tpu",
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Pla => "PLA",
            Self::PlaPlus => "PLA+",
            Self::Petg => "PETG",
            Self::Asa => "ASA",
            Self::Tpu => "TPU",
        }
    }

    pub fn polymer(self) -> &'static str {
        match self {
            Self::Pla | Self::PlaPlus => "pla",
            Self::Petg => "petg",
            Self::Asa => "abs_asa",
            Self::Tpu => "tpu",
        }
    }

    /// Resolve a material id or display name onto a core `MaterialKind`.
    pub fn from_id(id: &str) -> Option<Self> {
        let norm = config::normalize_material_id(id);
        match norm.as_str() {
            "pla" => Some(Self::Pla),
            "pla_plus" => Some(Self::PlaPlus),
            "petg" => Some(Self::Petg),
            "asa" | "abs" | "abs_asa" => Some(Self::Asa),
            "tpu" => Some(Self::Tpu),
            _ => {
                if norm.starts_with("pla+")
                    || norm.starts_with("pla_plus")
                    || norm.starts_with("pla-plus")
                {
                    Some(Self::PlaPlus)
                } else if norm.starts_with("pla") {
                    Some(Self::Pla)
                } else if norm.starts_with("petg") {
                    Some(Self::Petg)
                } else if norm.starts_with("asa") || norm.starts_with("abs") {
                    Some(Self::Asa)
                } else if norm.starts_with("tpu") || norm.starts_with("tpe") {
                    Some(Self::Tpu)
                } else {
                    None
                }
            }
        }
    }
}

/// Machine-side starting baseline derived from printer archetype, drive, cooling, and nozzle.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PrinterBaseline {
    pub extrusion_width_mm: f64,
    pub first_layer_extrusion_width_mm: f64,
    pub first_layer_height_mm: f64,
    pub min_layer_height_mm: f64,
    pub max_layer_height_mm: f64,
    pub max_speed_xy_mm_s: f64,
    pub max_speed_z_mm_s: f64,
    pub max_print_speed_mm_s: f64,
    pub travel_speed_mm_s: f64,
    pub max_accel_mm_s2: f64,
    pub first_layer_accel_mm_s2: f64,
    pub zhop_type: &'static str,
    pub zhop_height_mm: f64,
    pub zhop_spiral_radius_mm: f64,
    pub quantize_to_leadscrew: bool,
    pub perimeter_mm_s: f64,
    pub external_perimeter_mm_s: f64,
    pub infill_mm_s: f64,
    pub solid_infill_mm_s: f64,
    pub first_layer_mm_s: f64,
    pub max_volumetric_flow_mm3_s: f64,
    pub base_retract_mm: f64,
    pub retract_speed_mm_s: f64,
    pub retract_min_travel_mm: f64,
    pub cooling_type: &'static str,
    pub min_spin_floor_pct: f64,
    pub max_power_cap_pct: f64,
    pub fan_lead_time_ms: f64,
    pub top_solid_layers: u32,
    pub bottom_solid_layers: u32,
    pub infill_overlap_pct: f64,
    pub skirt_loops: u32,
    pub skirt_distance_mm: f64,
    pub tree_branch_spacing_mm: f64,
    pub tree_trunk_diameter_mm: f64,
    pub tree_max_tip_drift_mm: f64,
    pub tree_clearance_mm: f64,
}

/// Recommended calibration sweep starting points for a Printer × Material combination.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TuningRange {
    pub quick_temp_start_c: f64,
    pub quick_temp_step_c: f64,
    pub quick_retract_start_mm: f64,
    pub quick_retract_step_mm: f64,
    pub quick_retract_speed_mm_s: f64,
    pub quick_wipe_start_mm: f64,
    pub quick_wipe_step_mm: f64,
    pub pa_start: f64,
    pub pa_end: f64,
    pub pa_step: f64,
}

/// Complete Printer × Material starting best-practice row.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MaterialPractice {
    pub material: MaterialKind,
    // Filament-side parameters
    pub nozzle_temp_c: u32,
    pub first_layer_nozzle_temp_c: u32,
    pub bed_temp_c: u32,
    pub first_layer_bed_temp_c: u32,
    pub max_volumetric_flow_mm3_s: f64,
    pub fan_min_pct: u32,
    pub fan_max_pct: u32,
    pub bridge_fan_pct: u32,
    pub disable_fan_first_layers: u32,
    pub full_fan_speed_layer: u32,
    pub retract_multiplier: f64,
    pub retract_override_mm: Option<f64>,
    pub wipe_mm: f64,
    pub avoid_crossing_perimeters: bool,
    pub preferred_infill: &'static str,
    pub support_z_gap_mm: f64,
    pub support_interface_layers: u32,
    pub support_interface_spacing_mm: f64,
    pub auto_brim_mm: f64,
    pub first_layer_z_offset_mm: f64,
    pub flow_ratio: f64,
    pub first_layer_flow_ratio: f64,
    pub density_g_cm3: f64,
    // Machine-side [print.materials.<id>] parameters
    pub perimeters: u32,
    pub top_solid_layers: u32,
    pub bottom_solid_layers: u32,
    pub infill_density_pct: f64,
    pub infill_pattern: &'static str,
    pub infill_overlap_pct: f64,
    pub perimeter_mm_s: f64,
    pub external_perimeter_mm_s: f64,
    pub infill_mm_s: f64,
    pub solid_infill_mm_s: f64,
    pub first_layer_mm_s: f64,
    pub max_print_speed_mm_s: f64,
    pub travel_speed_mm_s: f64,
    pub retract_on_crossing_only: bool,
    // Calibration & practical notes
    pub tuning: TuningRange,
    pub note: &'static str,
}

impl MaterialPractice {
    /// Effective starting retraction length (mm) for a given base machine retraction.
    pub fn effective_retract_mm(&self, base_retract_mm: f64) -> f64 {
        self.retract_override_mm
            .unwrap_or(base_retract_mm * self.retract_multiplier)
    }
}

fn round_2(v: f64) -> f64 {
    (v * 100.0).round() / 100.0
}

/// Compute the starting machine baseline for an archetype, drive, cooling setup, and nozzle.
pub fn printer_baseline(
    archetype: PrinterArchetype,
    drive: DriveKind,
    cooling: CoolingKind,
    nozzle_mm: f64,
) -> PrinterBaseline {
    let nozzle = nozzle_mm.clamp(0.15, 1.5);
    let extrusion_width_mm = round_2((nozzle * 1.125).max(0.2));
    let first_layer_extrusion_width_mm = round_2((nozzle * 1.25).max(0.22));
    let min_layer_height_mm = round_2((nozzle * 0.20).max(0.05));
    let max_layer_height_mm = round_2((nozzle * 0.75).min(0.90)).max(min_layer_height_mm);
    let raw_l0 = match archetype {
        PrinterArchetype::Delta => round_2(nozzle * 0.625),
        PrinterArchetype::BedSlinger | PrinterArchetype::CoreXy => round_2(nozzle * 0.50),
    };
    let first_layer_height_mm = raw_l0.clamp(min_layer_height_mm, max_layer_height_mm);

    let (
        max_speed_xy_mm_s,
        max_speed_z_mm_s,
        max_print_speed_mm_s,
        travel_speed_mm_s,
        max_accel_mm_s2,
        zhop_type,
        zhop_height_mm,
        zhop_spiral_radius_mm,
        quantize_to_leadscrew,
        perimeter_mm_s,
        external_perimeter_mm_s,
        infill_mm_s,
        solid_infill_mm_s,
        first_layer_mm_s,
        max_volumetric_flow_mm3_s,
    ) = match archetype {
        PrinterArchetype::BedSlinger => (
            250.0, 10.0, 120.0, 180.0, 2000.0, "sloped", 0.3, 0.0, true, 60.0, 40.0, 80.0, 45.0,
            20.0, 12.0,
        ),
        PrinterArchetype::CoreXy => (
            400.0, 20.0, 250.0, 350.0, 5000.0, "sloped", 0.3, 0.0, false, 140.0, 90.0, 180.0,
            100.0, 25.0, 18.0,
        ),
        PrinterArchetype::Delta => (
            350.0, 200.0, 180.0, 250.0, 3500.0, "spiral", 0.3, 0.4, false, 120.0, 65.0, 150.0,
            70.0, 25.0, 14.0,
        ),
    };

    let (base_retract_mm, retract_speed_mm_s, retract_min_travel_mm) = match drive {
        DriveKind::Direct => (0.8, 35.0, 1.5),
        DriveKind::Bowden => (4.5, 45.0, 2.0),
    };

    PrinterBaseline {
        extrusion_width_mm,
        first_layer_extrusion_width_mm,
        first_layer_height_mm,
        min_layer_height_mm,
        max_layer_height_mm,
        max_speed_xy_mm_s,
        max_speed_z_mm_s,
        max_print_speed_mm_s,
        travel_speed_mm_s,
        max_accel_mm_s2,
        first_layer_accel_mm_s2: 500.0,
        zhop_type,
        zhop_height_mm,
        zhop_spiral_radius_mm,
        quantize_to_leadscrew,
        perimeter_mm_s,
        external_perimeter_mm_s,
        infill_mm_s,
        solid_infill_mm_s,
        first_layer_mm_s,
        max_volumetric_flow_mm3_s,
        base_retract_mm,
        retract_speed_mm_s,
        retract_min_travel_mm,
        cooling_type: cooling.toml_type(),
        min_spin_floor_pct: cooling.min_spin_floor_pct(),
        max_power_cap_pct: cooling.max_power_cap_pct(),
        fan_lead_time_ms: cooling.fan_lead_time_ms(),
        top_solid_layers: 4,
        bottom_solid_layers: 3,
        infill_overlap_pct: 25.0,
        skirt_loops: 1,
        skirt_distance_mm: 3.0,
        tree_branch_spacing_mm: 6.0,
        tree_trunk_diameter_mm: 6.0,
        tree_max_tip_drift_mm: 20.0,
        tree_clearance_mm: 0.6,
    }
}

/// Return the starting best-practice parameters for `(archetype, drive, material)`.
pub fn material_practice(
    archetype: PrinterArchetype,
    drive: DriveKind,
    material: MaterialKind,
) -> MaterialPractice {
    let (
        perimeters,
        top_solid_layers,
        bottom_solid_layers,
        infill_density_pct,
        infill_pattern,
        perimeter_mm_s,
        external_perimeter_mm_s,
        infill_mm_s,
        solid_infill_mm_s,
        first_layer_mm_s,
        max_print_speed_mm_s,
        travel_speed_mm_s,
        retract_on_crossing_only,
    ) = match (archetype, material) {
        (PrinterArchetype::BedSlinger, MaterialKind::Pla | MaterialKind::PlaPlus) => (
            3,
            4,
            3,
            15.0,
            "rectilinear",
            60.0,
            40.0,
            80.0,
            45.0,
            20.0,
            100.0,
            180.0,
            false,
        ),
        (PrinterArchetype::BedSlinger, MaterialKind::Petg) => (
            3, 5, 4, 15.0, "grid", 50.0, 35.0, 65.0, 40.0, 20.0, 80.0, 180.0, true,
        ),
        (PrinterArchetype::BedSlinger, MaterialKind::Asa) => (
            3,
            4,
            4,
            20.0,
            "rectilinear",
            50.0,
            35.0,
            65.0,
            40.0,
            20.0,
            80.0,
            180.0,
            false,
        ),
        (PrinterArchetype::BedSlinger, MaterialKind::Tpu) => (
            3, 3, 3, 15.0, "gyroid", 30.0, 25.0, 35.0, 25.0, 15.0, 40.0, 150.0, true,
        ),
        (PrinterArchetype::CoreXy, MaterialKind::Pla | MaterialKind::PlaPlus) => (
            3,
            4,
            3,
            15.0,
            "rectilinear",
            140.0,
            90.0,
            180.0,
            100.0,
            25.0,
            220.0,
            350.0,
            false,
        ),
        (PrinterArchetype::CoreXy, MaterialKind::Petg) => (
            3, 5, 4, 15.0, "grid", 90.0, 55.0, 110.0, 65.0, 25.0, 130.0, 250.0, true,
        ),
        (PrinterArchetype::CoreXy, MaterialKind::Asa) => (
            3,
            4,
            4,
            20.0,
            "rectilinear",
            100.0,
            60.0,
            130.0,
            75.0,
            25.0,
            150.0,
            280.0,
            false,
        ),
        (PrinterArchetype::CoreXy, MaterialKind::Tpu) => (
            3, 3, 3, 15.0, "gyroid", 35.0, 25.0, 40.0, 30.0, 20.0, 45.0, 200.0, true,
        ),
        (PrinterArchetype::Delta, MaterialKind::Pla | MaterialKind::PlaPlus) => (
            3,
            4,
            3,
            15.0,
            "rectilinear",
            120.0,
            65.0,
            150.0,
            70.0,
            25.0,
            180.0,
            250.0,
            false,
        ),
        (PrinterArchetype::Delta, MaterialKind::Petg) => (
            3, 5, 4, 15.0, "grid", 80.0, 45.0, 100.0, 60.0, 25.0, 120.0, 200.0, true,
        ),
        (PrinterArchetype::Delta, MaterialKind::Asa) => (
            3,
            4,
            4,
            20.0,
            "rectilinear",
            80.0,
            50.0,
            100.0,
            60.0,
            25.0,
            120.0,
            220.0,
            false,
        ),
        (PrinterArchetype::Delta, MaterialKind::Tpu) => (
            3, 3, 3, 15.0, "gyroid", 35.0, 25.0, 40.0, 25.0, 20.0, 45.0, 180.0, true,
        ),
    };

    let (
        nozzle_temp_c,
        first_layer_nozzle_temp_c,
        bed_temp_c,
        first_layer_bed_temp_c,
        max_volumetric_flow_mm3_s,
        fan_min_pct,
        fan_max_pct,
        bridge_fan_pct,
        disable_fan_first_layers,
        full_fan_speed_layer,
        retract_multiplier,
        retract_override_mm,
        wipe_mm,
        avoid_crossing_perimeters,
        preferred_infill,
        support_z_gap_mm,
        support_interface_layers,
        support_interface_spacing_mm,
        auto_brim_mm,
        density_g_cm3,
        note,
    ) = match material {
        MaterialKind::Pla => (
            210,
            215,
            60,
            60,
            20.0,
            35,
            100,
            100,
            3,
            5,
            1.0,
            None,
            0.0,
            false,
            "rectilinear",
            0.20,
            3,
            0.45,
            0.0,
            1.24,
            "High cooling after layer 3; L0 at 20-25 mm/s and 500 mm/s2 accel.",
        ),
        MaterialKind::PlaPlus => (
            220,
            225,
            60,
            60,
            18.0,
            30,
            100,
            100,
            3,
            5,
            1.0,
            None,
            0.0,
            false,
            "gyroid",
            0.20,
            3,
            0.45,
            0.0,
            1.24,
            "Slightly hotter than PLA for layer shear strength; full fan by layer 5.",
        ),
        MaterialKind::Petg => (
            240,
            245,
            75,
            75,
            14.0,
            0,
            0,
            0,
            2,
            0,
            1.15,
            None,
            2.0,
            true,
            "gyroid",
            0.25,
            3,
            0.50,
            0.0,
            1.27,
            "Keep part fan off (0%) to avoid delamination, Z offset 0.0 mm for squish, 2 mm wipe.",
        ),
        MaterialKind::Asa => (
            260,
            265,
            95,
            95,
            15.0,
            0,
            20,
            15,
            4,
            6,
            1.0,
            None,
            1.0,
            false,
            "rectilinear",
            0.22,
            3,
            0.50,
            5.0,
            1.07,
            "Heat-soak bed at 95 C; 5 mm auto-brim and low 0-20% fan prevent warping.",
        ),
        MaterialKind::Tpu => (
            230,
            235,
            45,
            45,
            3.5,
            40,
            60,
            80,
            0,
            0,
            0.3,
            Some(match drive {
                DriveKind::Direct => 0.2,
                DriveKind::Bowden => 1.5,
            }),
            0.0,
            true,
            "gyroid",
            0.25,
            3,
            0.50,
            0.0,
            1.21,
            "Cap flow <= 3.5 mm3/s and use tiny retraction to prevent extruder buckling.",
        ),
    };

    let (
        quick_retract_start_mm,
        quick_retract_step_mm,
        quick_retract_speed_mm_s,
        quick_wipe_start_mm,
    ) = match (drive, material) {
        (DriveKind::Direct, MaterialKind::Tpu) => (0.0, 0.2, 25.0, 0.0),
        (DriveKind::Direct, MaterialKind::Petg) => (0.6, 0.3, 35.0, 0.5),
        (DriveKind::Direct, _) => (0.4, 0.3, 35.0, 0.0),
        (DriveKind::Bowden, MaterialKind::Tpu) => (0.5, 0.5, 25.0, 0.0),
        (DriveKind::Bowden, MaterialKind::Petg) => (2.6, 0.6, 45.0, 0.5),
        (DriveKind::Bowden, _) => (2.0, 0.75, 45.0, 0.0),
    };

    let (pa_start, pa_end, pa_step) = match (drive, material) {
        (DriveKind::Direct, MaterialKind::Tpu) => (0.0, 0.12, 0.02),
        (DriveKind::Direct, _) => (0.0, 0.08, 0.01),
        (DriveKind::Bowden, _) => (0.20, 0.80, 0.10),
    };

    let tuning = TuningRange {
        quick_temp_start_c: (nozzle_temp_c as f64 - 10.0).clamp(150.0, 280.0),
        quick_temp_step_c: 5.0,
        quick_retract_start_mm,
        quick_retract_step_mm,
        quick_retract_speed_mm_s,
        quick_wipe_start_mm,
        quick_wipe_step_mm: 0.5,
        pa_start,
        pa_end,
        pa_step,
    };

    MaterialPractice {
        material,
        nozzle_temp_c,
        first_layer_nozzle_temp_c,
        bed_temp_c,
        first_layer_bed_temp_c,
        max_volumetric_flow_mm3_s,
        fan_min_pct,
        fan_max_pct,
        bridge_fan_pct,
        disable_fan_first_layers,
        full_fan_speed_layer,
        retract_multiplier,
        retract_override_mm,
        wipe_mm,
        avoid_crossing_perimeters,
        preferred_infill,
        support_z_gap_mm,
        support_interface_layers,
        support_interface_spacing_mm,
        auto_brim_mm,
        first_layer_z_offset_mm: 0.0,
        flow_ratio: 1.0,
        first_layer_flow_ratio: 1.05,
        density_g_cm3,
        perimeters,
        top_solid_layers,
        bottom_solid_layers,
        infill_density_pct,
        infill_pattern,
        infill_overlap_pct: 25.0,
        perimeter_mm_s,
        external_perimeter_mm_s,
        infill_mm_s,
        solid_infill_mm_s,
        first_layer_mm_s,
        max_print_speed_mm_s,
        travel_speed_mm_s,
        retract_on_crossing_only,
        tuning,
        note,
    }
}

/// Inputs required to render a complete starter machine TOML from the wizard.
#[derive(Debug, Clone)]
pub struct StarterProfileSpec {
    pub id: String,
    pub name: String,
    pub archetype: PrinterArchetype,
    pub firmware: Firmware,
    pub drive: DriveKind,
    pub cooling: CoolingKind,
    pub nozzle_mm: f64,
    pub bed_x_mm: f64,
    pub bed_y_mm: f64,
    pub bed_radius_mm: f64,
    pub delta_radius_mm: f64,
    pub arm_length_mm: f64,
    pub max_z_mm: f64,
    pub include_material_profiles: bool,
}

/// Render a validated starter machine TOML populated with the best-practices baseline.
pub fn render_starter_machine_toml(spec: &StarterProfileSpec) -> Result<String, String> {
    let base = printer_baseline(spec.archetype, spec.drive, spec.cooling, spec.nozzle_mm);
    let arc_enabled = spec.firmware == Firmware::Klipper;
    let firmware_str = match spec.firmware {
        Firmware::Marlin => "marlin",
        Firmware::Klipper => "klipper",
    };

    let (kinematics, bounds_block) = match spec.archetype {
        PrinterArchetype::BedSlinger | PrinterArchetype::CoreXy => (
            "cartesian",
            format!(
                "[bounds]\nshape = \"box\"\nbed_x_mm = {:.1}\nbed_y_mm = {:.1}\nmax_z_mm = {:.1}\n",
                spec.bed_x_mm, spec.bed_y_mm, spec.max_z_mm
            ),
        ),
        PrinterArchetype::Delta => {
            if spec.arm_length_mm <= spec.delta_radius_mm {
                return Err("Arm length must be greater than delta radius.".to_string());
            }
            if spec.bed_radius_mm > spec.delta_radius_mm {
                return Err("Bed radius cannot exceed delta radius.".to_string());
            }
            let cone_start = spec.max_z_mm
                + (spec.arm_length_mm.powi(2) - spec.delta_radius_mm.powi(2)).sqrt()
                - spec.arm_length_mm;
            (
                "delta",
                format!(
                    "[bounds]\nshape = \"delta_cone\"\nbed_radius_mm = {:.1}\nmax_z_mm = {:.1}\ndelta_radius_mm = {:.1}\narm_length_mm = {:.1}\ncone_start_z_mm = {:.6}\ncone_top_radius_mm = 0.0\n\n[bounds.towers]\na_angle_deg = 210.0\nb_angle_deg = 330.0\nc_angle_deg = 90.0\na_position_endstop_mm = {:.1}\nb_position_endstop_mm = {:.1}\nc_position_endstop_mm = {:.1}\n",
                    spec.bed_radius_mm,
                    spec.max_z_mm,
                    spec.delta_radius_mm,
                    spec.arm_length_mm,
                    cone_start,
                    spec.max_z_mm,
                    spec.max_z_mm,
                    spec.max_z_mm,
                ),
            )
        }
    };

    let mut motion_block = format!(
        "[motion]\nmax_speed_xy_mm_s = {:.1}\nmax_speed_z_mm_s = {:.1}\nmax_print_speed_mm_s = {:.1}\ntravel_speed_mm_s = {:.1}\nmax_accel_mm_s2 = {:.1}\ngantry_clearance_mm = 0.0\nallow_z_hop = false\nz_hop_mm = 0.0\n\n[motion.arc_fitting]\nenabled = {arc_enabled}\nchordal_tolerance_mm = 0.025\n\n[motion.zhop]\ntype = \"{}\"\nheight_mm = {:.1}\n",
        base.max_speed_xy_mm_s,
        base.max_speed_z_mm_s,
        base.max_print_speed_mm_s,
        base.travel_speed_mm_s,
        base.max_accel_mm_s2,
        base.zhop_type,
        base.zhop_height_mm,
    );
    if base.zhop_spiral_radius_mm > 0.0 {
        motion_block.push_str(&format!(
            "spiral_radius_mm = {:.1}\n",
            base.zhop_spiral_radius_mm
        ));
    }
    motion_block.push_str(&format!(
        "quantize_to_leadscrew = {}\nleadscrew_step_mm = 0.04\n\n[motion.accel]\nfirst_layer_mm_s2 = {:.1}\n",
        base.quantize_to_leadscrew,
        base.first_layer_accel_mm_s2,
    ));

    let speeds_block = format!(
        "[speeds]\nperimeter_mm_s = {:.1}\nexternal_perimeter_mm_s = {:.1}\ninfill_mm_s = {:.1}\nsolid_infill_mm_s = {:.1}\nfirst_layer_mm_s = {:.1}\n",
        base.perimeter_mm_s,
        base.external_perimeter_mm_s,
        base.infill_mm_s,
        base.solid_infill_mm_s,
        base.first_layer_mm_s,
    );

    let mut material_blocks = String::new();
    if spec.include_material_profiles {
        // Only emit [print.materials.*] overrides for materials that diverge from PLA's
        // base speeds/cooling/skin so PLA and PLA+ keep responding to Draft/Functional/Strong/Fine.
        material_blocks.push_str(
            "\n# Per-material speed & skin overrides (applied over Draft/Functional/Strong/Fine).\n# PLA and PLA+ follow the active preset on base [speeds] above.\n",
        );
        for mat in [MaterialKind::Petg, MaterialKind::Asa, MaterialKind::Tpu] {
            let p = material_practice(spec.archetype, spec.drive, mat);
            material_blocks.push_str(&format!(
                "\n[print.materials.{}]\ntop_solid_layers = {}\nbottom_solid_layers = {}\nperimeters = {}\ninfill_density_pct = {:.1}\ninfill_pattern = \"{}\"\ninfill_overlap_pct = {:.1}\nperimeter_mm_s = {:.1}\nexternal_perimeter_mm_s = {:.1}\ninfill_mm_s = {:.1}\nsolid_infill_mm_s = {:.1}\nfirst_layer_mm_s = {:.1}\nmax_print_speed_mm_s = {:.1}\ntravel_speed_mm_s = {:.1}\nretract_on_crossing_only = {}\n",
                mat.id(),
                p.top_solid_layers,
                p.bottom_solid_layers,
                p.perimeters,
                p.infill_density_pct,
                p.infill_pattern,
                p.infill_overlap_pct,
                p.perimeter_mm_s,
                p.external_perimeter_mm_s,
                p.infill_mm_s,
                p.solid_infill_mm_s,
                p.first_layer_mm_s,
                p.max_print_speed_mm_s,
                p.travel_speed_mm_s,
                p.retract_on_crossing_only,
            ));
        }
    }

    let gcode_block = if spec.archetype == PrinterArchetype::Delta {
        "[gcode]\nstart = \"\"\"\nG28\nM140 S{bed_temp}\nM104 S{nozzle_temp}\nM190 S{bed_temp}\nM109 S{nozzle_temp}\nG92 E0\nG1 Z5 F6000\nG1 X0 Y0 F3000\nG92 E0\nG1 E2 F300\nG92 E0\n\"\"\"\nend = \"\"\"\nM104 S0\nM140 S0\nG1 E-1 F1800\nG28\nM84\n\"\"\"\n"
    } else {
        let z_f = (base.max_speed_z_mm_s.min(20.0) * 60.0).round();
        let park_f = if spec.archetype == PrinterArchetype::CoreXy {
            6000
        } else {
            3000
        };
        &format!(
            "[gcode]\nstart = \"\"\"\nG21\nG90\nM107\nM140 S{{bed_temp}}\nM104 S{{nozzle_temp}}\nM190 S{{bed_temp}}\nM109 S{{nozzle_temp}}\nG28\nG92 E0\nG1 Z2 F{z_f:.0}\nG1 X5 Y5 F{park_f}\nG92 E0\nG1 E2 F300\nG92 E0\n\"\"\"\nend = \"\"\"\nM104 S0\nM140 S0\nG91\nG1 E-1 F300\nG90\nG1 Z{{safe_z}} F{z_f:.0}\nG28 X0 Y0\nM84\n\"\"\"\n"
        )
    };

    Ok(format!(
        "[machine]\nid = \"{}\"\nname = \"{}\"\nkinematics = \"{kinematics}\"\nfirmware = \"{firmware_str}\"\nnozzle_diameter_mm = {:.2}\nfilament_diameter_mm = 1.75\nextrusion_width_mm = {:.2}\nfirst_layer_extrusion_width_mm = {:.2}\nfirst_layer_height_mm = {:.2}\nmin_layer_height_mm = {:.2}\nmax_layer_height_mm = {:.2}\n\n{bounds_block}\n{motion_block}\n{speeds_block}\n[extruder]\ndrive_type = \"{}\"\nmodel = \"Generic {} drive\"\nmax_volumetric_flow_mm3_s = {:.1}\nbase_retract_mm = {:.1}\nretract_speed_mm_s = {:.1}\nretract_min_travel_mm = {:.1}\nretract_on_crossing_only = false\n\n[cooling]\ntype = \"{}\"\nmin_spin_floor_pct = {:.1}\nmax_power_cap_pct = {:.1}\noverhang_boost_pct = 100.0\noverhang_boost_enabled = false\nfan_lead_time_ms = {:.1}\n\n[print]\ntop_solid_layers = {}\nbottom_solid_layers = {}\ninfill_overlap_pct = {:.1}\nskirt_loops = {}\nskirt_distance_mm = {:.1}\ntree_branch_spacing_mm = {:.1}\ntree_trunk_diameter_mm = {:.1}\ntree_max_tip_drift_mm = {:.1}\ntree_clearance_mm = {:.1}\n{material_blocks}\n{gcode_block}",
        spec.id,
        spec.name.trim(),
        spec.nozzle_mm,
        base.extrusion_width_mm,
        base.first_layer_extrusion_width_mm,
        base.first_layer_height_mm,
        base.min_layer_height_mm,
        base.max_layer_height_mm,
        spec.drive.as_str(),
        spec.drive.as_str(),
        base.max_volumetric_flow_mm3_s,
        base.base_retract_mm,
        base.retract_speed_mm_s,
        base.retract_min_travel_mm,
        base.cooling_type,
        base.min_spin_floor_pct,
        base.max_power_cap_pct,
        base.fan_lead_time_ms,
        base.top_solid_layers,
        base.bottom_solid_layers,
        base.infill_overlap_pct,
        base.skirt_loops,
        base.skirt_distance_mm,
        base.tree_branch_spacing_mm,
        base.tree_trunk_diameter_mm,
        base.tree_max_tip_drift_mm,
        base.tree_clearance_mm,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::resolve_for_print;
    use crate::machine::Machine;
    use crate::preset::Preset;

    #[test]
    fn all_wizard_combinations_validate_and_resolve_all_presets_and_materials() {
        for archetype in PrinterArchetype::ALL {
            for firmware in [Firmware::Marlin, Firmware::Klipper] {
                for drive in [DriveKind::Direct, DriveKind::Bowden] {
                    for cooling in CoolingKind::ALL {
                        for nozzle_mm in [0.4, 0.6] {
                            let spec = StarterProfileSpec {
                                id: "test_printer".to_string(),
                                name: "Test Printer".to_string(),
                                archetype,
                                firmware,
                                drive,
                                cooling,
                                nozzle_mm,
                                bed_x_mm: 235.0,
                                bed_y_mm: 235.0,
                                bed_radius_mm: 130.0,
                                delta_radius_mm: 150.0,
                                arm_length_mm: 320.0,
                                max_z_mm: 250.0,
                                include_material_profiles: true,
                            };
                            let toml_text = render_starter_machine_toml(&spec)
                                .expect("starter TOML renders cleanly");
                            let profile: MachineProfile = toml::from_str(&toml_text)
                                .expect("starter TOML parses as MachineProfile");
                            profile.validate().expect("starter profile validates");
                            Machine::new(profile.clone()).expect("Machine builds envelope");

                            for preset in Preset::ALL {
                                for mat in MaterialKind::ALL {
                                    resolve_for_print(&profile, preset.label(), mat.id())
                                        .unwrap_or_else(|e| {
                                            panic!(
                                                "{archetype:?}/{firmware:?}/{drive:?}/{cooling:?}/{}mm {}/{}: {e}",
                                                nozzle_mm,
                                                preset.label(),
                                                mat.id()
                                            )
                                        });
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn starter_baseline_incorporates_reliability_lessons() {
        let base = printer_baseline(
            PrinterArchetype::Delta,
            DriveKind::Direct,
            CoolingKind::CpapEsc,
            0.40,
        );
        assert_eq!(base.first_layer_extrusion_width_mm, 0.50);
        assert_eq!(base.first_layer_mm_s, 25.0);
        assert_eq!(base.first_layer_accel_mm_s2, 500.0);
        assert_eq!(base.infill_overlap_pct, 25.0);
        assert_eq!(base.skirt_loops, 1);
        assert_eq!(base.tree_trunk_diameter_mm, 6.0);
        assert_eq!(base.tree_max_tip_drift_mm, 20.0);

        let petg = material_practice(
            PrinterArchetype::Delta,
            DriveKind::Direct,
            MaterialKind::Petg,
        );
        assert_eq!(petg.first_layer_z_offset_mm, 0.0);
        assert_eq!(petg.first_layer_flow_ratio, 1.05);
        assert_eq!(petg.fan_min_pct, 0);
        assert_eq!(petg.fan_max_pct, 0);
        assert_eq!(petg.bridge_fan_pct, 0);
        assert_eq!(petg.wipe_mm, 2.0);
        assert_eq!(petg.auto_brim_mm, 0.0);
    }

    #[test]
    fn material_kind_parses_aliases() {
        assert_eq!(MaterialKind::from_id("PLA+"), Some(MaterialKind::PlaPlus));
        assert_eq!(
            MaterialKind::from_id("pla-plus"),
            Some(MaterialKind::PlaPlus)
        );
        assert_eq!(MaterialKind::from_id("PETG"), Some(MaterialKind::Petg));
        assert_eq!(MaterialKind::from_id("ABS"), Some(MaterialKind::Asa));
        assert_eq!(MaterialKind::from_id("tpu"), Some(MaterialKind::Tpu));
    }
}
