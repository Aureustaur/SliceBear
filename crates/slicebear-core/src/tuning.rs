//! Effective tuning provenance inspector and per-(machine x material) tuning scorecard.

use crate::config::{self, normalize_material_id, MachineProfile, Material};

/// Which configuration layer supplied an effective value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TuningSource {
    MachineBase,
    Preset(String),
    MachineMaterial(String),
    MaterialBase(String),
    MaterialMachineOverride(String, String),
    ActiveSpool(String),
    HardwareTraits,
}

impl TuningSource {
    pub fn label(&self) -> String {
        match self {
            Self::MachineBase => "Machine base".to_string(),
            Self::Preset(p) => format!("Preset ({p})"),
            Self::MachineMaterial(m) => format!("Machine [{m}]"),
            Self::MaterialBase(m) => format!("Material base ({m})"),
            Self::MaterialMachineOverride(m, mach) => format!("Override ({m} @ {mach})"),
            Self::ActiveSpool(s) => format!("Spool ({s})"),
            Self::HardwareTraits => "Hardware traits".to_string(),
        }
    }
}

/// Active spool overrides fed into [`effective_tuning_report`].
#[derive(Debug, Clone, Default)]
pub struct SpoolTuningOverride {
    pub spool_name: String,
    pub nozzle_temp_c: Option<f64>,
    pub bed_temp_c: Option<f64>,
    pub flow_ratio: Option<f64>,
    pub max_volumetric_flow_mm3_s: Option<f64>,
    pub pressure_advance: Option<f64>,
    pub retract_mm: Option<f64>,
    pub wipe_mm: Option<f64>,
}

/// One resolved parameter row shown in the Effective Tuning Inspector.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EffectiveTuningRow {
    pub label: String,
    pub value: String,
    pub source: TuningSource,
}

/// Build an ordered list of effective slicing parameters paired with the exact layer
/// that set each value.
pub fn effective_tuning_report(
    base_machine: &MachineProfile,
    preset_id: &str,
    raw_material: &Material,
    material_id: &str,
    spool: Option<&SpoolTuningOverride>,
) -> Vec<EffectiveTuningRow> {
    let norm_mat = normalize_material_id(material_id);
    let mach_id = &base_machine.machine.id;
    let resolved_machine = config::resolve_for_print(base_machine, preset_id, &norm_mat)
        .unwrap_or_else(|_| base_machine.clone());
    let resolved_mat = raw_material.resolved(mach_id);

    let preset_block = base_machine.print.presets.get(preset_id);
    let mach_mat_block = base_machine.print.materials.get(&norm_mat);
    let mat_ov = raw_material.overrides.get(mach_id);

    let mat_src = |has_ov: bool| -> TuningSource {
        if has_ov {
            TuningSource::MaterialMachineOverride(norm_mat.clone(), mach_id.clone())
        } else {
            TuningSource::MaterialBase(norm_mat.clone())
        }
    };

    let mut rows = Vec::new();

    // Nozzle & bed temperatures
    let (nozzle_val, nozzle_src) =
        match spool.and_then(|s| s.nozzle_temp_c.map(|v| (v, &s.spool_name))) {
            Some((v, name)) => (v, TuningSource::ActiveSpool(name.clone())),
            None => (
                resolved_mat.nozzle_temp_c,
                mat_src(mat_ov.and_then(|o| o.nozzle_temp_c).is_some()),
            ),
        };
    rows.push(EffectiveTuningRow {
        label: "Nozzle temp".into(),
        value: format!(
            "{nozzle_val:.0} °C (L1: {:.0} °C)",
            resolved_mat.first_layer_nozzle_temp_c
        ),
        source: nozzle_src,
    });

    let (bed_val, bed_src) = match spool.and_then(|s| s.bed_temp_c.map(|v| (v, &s.spool_name))) {
        Some((v, name)) => (v, TuningSource::ActiveSpool(name.clone())),
        None => (
            resolved_mat.bed_temp_c,
            mat_src(mat_ov.and_then(|o| o.bed_temp_c).is_some()),
        ),
    };
    rows.push(EffectiveTuningRow {
        label: "Bed temp".into(),
        value: format!(
            "{bed_val:.0} °C (L1: {:.0} °C)",
            resolved_mat.first_layer_bed_temp_c
        ),
        source: bed_src,
    });

    // Effective max volumetric flow
    let mach_flow = base_machine.extruder.max_volumetric_flow_mm3_s;
    let mat_flow = resolved_mat.max_volumetric_flow_mm3_s;
    let (flow_val, flow_src) =
        match spool.and_then(|s| s.max_volumetric_flow_mm3_s.map(|v| (v, &s.spool_name))) {
            Some((v, name)) => (v.min(mach_flow), TuningSource::ActiveSpool(name.clone())),
            None if mat_flow <= mach_flow => (
                mat_flow,
                mat_src(mat_ov.and_then(|o| o.max_volumetric_flow_mm3_s).is_some()),
            ),
            None => (mach_flow, TuningSource::MachineBase),
        };
    rows.push(EffectiveTuningRow {
        label: "Max volumetric flow".into(),
        value: format!("{flow_val:.1} mm³/s"),
        source: flow_src,
    });

    // Flow ratio
    let (fr_val, fr_src) = match spool.and_then(|s| s.flow_ratio.map(|v| (v, &s.spool_name))) {
        Some((v, name)) => (v, TuningSource::ActiveSpool(name.clone())),
        None => (
            resolved_mat.flow_ratio,
            mat_src(mat_ov.and_then(|o| o.flow_ratio).is_some()),
        ),
    };
    rows.push(EffectiveTuningRow {
        label: "Flow ratio".into(),
        value: format!(
            "{fr_val:.3}x (L1: {:.2}x)",
            resolved_mat.first_layer_flow_ratio
        ),
        source: fr_src,
    });

    // Retraction & wipe
    let (ret_val, ret_src) = match spool.and_then(|s| s.retract_mm.map(|v| (v, &s.spool_name))) {
        Some((v, name)) => (v, TuningSource::ActiveSpool(name.clone())),
        None if mat_ov.and_then(|o| o.retract_override_mm).is_some() => (
            resolved_mat.retract_mm(base_machine.extruder.base_retract_mm),
            TuningSource::MaterialMachineOverride(norm_mat.clone(), mach_id.clone()),
        ),
        None if resolved_mat.retract_override_mm.is_some() => (
            resolved_mat.retract_mm(base_machine.extruder.base_retract_mm),
            TuningSource::MaterialBase(norm_mat.clone()),
        ),
        None => (
            resolved_mat.retract_mm(base_machine.extruder.base_retract_mm),
            TuningSource::MachineBase,
        ),
    };
    rows.push(EffectiveTuningRow {
        label: "Retract length".into(),
        value: format!(
            "{ret_val:.2} mm @ {:.0} mm/s",
            resolved_machine.extruder.retract_speed_mm_s
        ),
        source: ret_src,
    });

    let (wipe_val, wipe_src) = match spool.and_then(|s| s.wipe_mm.map(|v| (v, &s.spool_name))) {
        Some((v, name)) => (v, TuningSource::ActiveSpool(name.clone())),
        None => (
            resolved_mat.wipe_mm,
            mat_src(mat_ov.and_then(|o| o.wipe_mm).is_some()),
        ),
    };
    rows.push(EffectiveTuningRow {
        label: "Wipe".into(),
        value: format!("{wipe_val:.2} mm"),
        source: wipe_src,
    });

    // Pressure advance
    let (pa_str, pa_src) = match spool.and_then(|s| s.pressure_advance.map(|v| (v, &s.spool_name)))
    {
        Some((v, name)) => (format!("{v:.4}"), TuningSource::ActiveSpool(name.clone())),
        None if base_machine.extruder.pressure_advance.outer_wall.is_some() => (
            format!(
                "{:.4}",
                base_machine.extruder.pressure_advance.outer_wall.unwrap()
            ),
            TuningSource::MachineBase,
        ),
        None if resolved_mat.linear_advance_k.is_some() => (
            format!("{:.4}", resolved_mat.linear_advance_k.unwrap()),
            mat_src(mat_ov.and_then(|o| o.linear_advance_k).is_some()),
        ),
        None => ("firmware default".to_string(), TuningSource::MachineBase),
    };
    rows.push(EffectiveTuningRow {
        label: "Pressure advance".into(),
        value: pa_str,
        source: pa_src,
    });

    // Cooling fan band
    rows.push(EffectiveTuningRow {
        label: "Part cooling fan".into(),
        value: format!(
            "{:.0}–{:.0}% (bridge {:.0}%)",
            resolved_mat.fan_min_pct, resolved_mat.fan_max_pct, resolved_mat.bridge_fan_pct
        ),
        source: mat_src(mat_ov.is_some_and(|o| o.fan_min_pct.is_some() || o.fan_max_pct.is_some())),
    });

    // Enclosure controls when relevant
    if base_machine.cooling.has_aux_fan
        || base_machine.cooling.has_exhaust_fan
        || resolved_mat.chamber_temp_c > 0.0
    {
        rows.push(EffectiveTuningRow {
            label: "Enclosure / aux / exhaust".into(),
            value: format!(
                "chamber {:.0} °C · aux {:.0}% · exh {:.0}%/{:.0}%",
                resolved_mat.chamber_temp_c,
                resolved_mat.aux_fan_pct,
                resolved_mat.exhaust_fan_pct,
                resolved_mat.end_exhaust_fan_pct,
            ),
            source: mat_src(mat_ov.is_some_and(|o| {
                o.chamber_temp_c.is_some() || o.aux_fan_pct.is_some() || o.exhaust_fan_pct.is_some()
            })),
        });
    }

    // Speeds (MachineMaterial > Preset > MachineBase)
    let speed_src = |has_mm: bool, has_pr: bool| -> TuningSource {
        if has_mm {
            TuningSource::MachineMaterial(norm_mat.clone())
        } else if has_pr {
            TuningSource::Preset(preset_id.to_string())
        } else {
            TuningSource::MachineBase
        }
    };
    rows.push(EffectiveTuningRow {
        label: "Speeds (P / Ext / Inf)".into(),
        value: format!(
            "{:.0} / {:.0} / {:.0} mm/s",
            resolved_machine.speeds.perimeter_mm_s,
            resolved_machine.speeds.external_perimeter_mm_s,
            resolved_machine.speeds.infill_mm_s,
        ),
        source: speed_src(
            mach_mat_block.is_some_and(|b| {
                b.perimeter_mm_s.is_some()
                    || b.external_perimeter_mm_s.is_some()
                    || b.infill_mm_s.is_some()
            }),
            preset_block.is_some_and(|b| {
                b.perimeter_mm_s.is_some()
                    || b.external_perimeter_mm_s.is_some()
                    || b.infill_mm_s.is_some()
            }),
        ),
    });

    rows.push(EffectiveTuningRow {
        label: "Max acceleration".into(),
        value: format!("{:.0} mm/s²", resolved_machine.motion.max_accel_mm_s2),
        source: TuningSource::MachineBase,
    });

    if let Some(m) = base_machine.traits.as_ref().and_then(|t| t.motion.as_ref()) {
        if m.shaper_freq_x_hz.is_some() || m.shaper_freq_y_hz.is_some() {
            rows.push(EffectiveTuningRow {
                label: "Input shaper".into(),
                value: format!(
                    "X {} @ {:.1} Hz · Y {} @ {:.1} Hz",
                    m.shaper_type_x.as_deref().unwrap_or("?"),
                    m.shaper_freq_x_hz.unwrap_or(0.0),
                    m.shaper_type_y.as_deref().unwrap_or("?"),
                    m.shaper_freq_y_hz.unwrap_or(0.0),
                ),
                source: TuningSource::HardwareTraits,
            });
        }
    }

    rows.push(EffectiveTuningRow {
        label: "XY shrinkage".into(),
        value: format!("{:.2}%", resolved_mat.shrinkage_xy_pct),
        source: mat_src(mat_ov.and_then(|o| o.shrinkage_xy_pct).is_some()),
    });
    rows.push(EffectiveTuningRow {
        label: "Auto brim".into(),
        value: format!(
            "{:.1} mm ({})",
            resolved_mat.auto_brim_mm, resolved_machine.print.brim_type
        ),
        source: mat_src(mat_ov.and_then(|o| o.auto_brim_mm).is_some()),
    });

    rows
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TuningCheckStatus {
    Calibrated,
    Default,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TuningAction {
    FirmwareSync,
    Temp,
    MaxFlow,
    FlowRatio,
    PressureAdvance,
    Retract,
    Dimensional,
    FirstLayer,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TuningScorecardItem {
    pub label: String,
    pub status: TuningCheckStatus,
    pub detail: String,
    pub action: TuningAction,
}

/// Evaluate how completely a `(machine, material)` pair has been tuned.
pub fn tuning_scorecard(
    machine: &MachineProfile,
    raw_material: &Material,
    _material_id: &str,
) -> Vec<TuningScorecardItem> {
    let mach_id = &machine.machine.id;
    let ov = raw_material.overrides.get(mach_id);
    let resolved = raw_material.resolved(mach_id);
    let motion = machine.traits.as_ref().and_then(|t| t.motion.as_ref());
    let has_shaper =
        motion.is_some_and(|m| m.shaper_freq_x_hz.is_some() || m.shaper_freq_y_hz.is_some());
    let has_temp = ov.and_then(|o| o.nozzle_temp_c).is_some();
    let has_flow = ov.and_then(|o| o.max_volumetric_flow_mm3_s).is_some()
        || machine
            .traits
            .as_ref()
            .and_then(|t| t.hotend.as_ref())
            .is_some();
    let has_flow_ratio =
        ov.and_then(|o| o.flow_ratio).is_some() || (resolved.flow_ratio - 1.0).abs() > 1e-4;
    let pa = &machine.extruder.pressure_advance;
    let has_pa = pa.outer_wall.is_some()
        || pa.inner_wall.is_some()
        || pa.infill.is_some()
        || resolved.linear_advance_k.is_some();
    let has_retract = ov.is_some_and(|o| o.retract_override_mm.is_some() || o.wipe_mm.is_some())
        || resolved.wipe_mm > 0.0;
    let has_dim = resolved.shrinkage_xy_pct > 0.0
        || machine.print.xy_hole_compensation_mm.abs() > 1e-4
        || machine.print.elephant_foot_compensation_mm > 1e-4;
    let has_l1 = resolved.first_layer_z_offset_mm.abs() > 1e-4
        || ov.and_then(|o| o.first_layer_flow_ratio).is_some();

    let status = |ok: bool| {
        if ok {
            TuningCheckStatus::Calibrated
        } else {
            TuningCheckStatus::Default
        }
    };

    vec![
        TuningScorecardItem {
            label: "Input shaper".into(),
            status: status(has_shaper),
            detail: if has_shaper {
                "Synced to [traits.motion]".into()
            } else {
                "Not synced from firmware".into()
            },
            action: TuningAction::FirmwareSync,
        },
        TuningScorecardItem {
            label: "Temperature".into(),
            status: status(has_temp),
            detail: format!("{:.0} °C", resolved.nozzle_temp_c),
            action: TuningAction::Temp,
        },
        TuningScorecardItem {
            label: "Max volumetric flow".into(),
            status: status(has_flow),
            detail: format!(
                "{:.1} mm³/s",
                resolved
                    .max_volumetric_flow_mm3_s
                    .min(machine.extruder.max_volumetric_flow_mm3_s)
            ),
            action: TuningAction::MaxFlow,
        },
        TuningScorecardItem {
            label: "Flow ratio".into(),
            status: status(has_flow_ratio),
            detail: format!("{:.3}x", resolved.flow_ratio),
            action: TuningAction::FlowRatio,
        },
        TuningScorecardItem {
            label: "Pressure advance".into(),
            status: status(has_pa),
            detail: pa
                .outer_wall
                .or(resolved.linear_advance_k)
                .map(|v| format!("{v:.4}"))
                .unwrap_or_else(|| "Unset".into()),
            action: TuningAction::PressureAdvance,
        },
        TuningScorecardItem {
            label: "Retract & wipe".into(),
            status: status(has_retract),
            detail: format!(
                "{:.2} mm / {:.2} mm wipe",
                resolved.retract_mm(machine.extruder.base_retract_mm),
                resolved.wipe_mm
            ),
            action: TuningAction::Retract,
        },
        TuningScorecardItem {
            label: "Dimensional / XY".into(),
            status: status(has_dim),
            detail: format!(
                "shrink {:.2}%, hole {:.3} mm",
                resolved.shrinkage_xy_pct, machine.print.xy_hole_compensation_mm
            ),
            action: TuningAction::Dimensional,
        },
        TuningScorecardItem {
            label: "First layer".into(),
            status: status(has_l1),
            detail: format!(
                "flow {:.2}x, z {:.3} mm",
                resolved.first_layer_flow_ratio, resolved.first_layer_z_offset_mm
            ),
            action: TuningAction::FirstLayer,
        },
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn effective_tuning_report_tracks_layer_precedence() {
        let cfg_dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../configs");
        let bp = config::load_machine(&cfg_dir.join("bearpole.toml")).unwrap();
        let mats = config::load_materials(&cfg_dir.join("materials.toml")).unwrap();
        let pla_plus = mats.get("pla_plus").unwrap();

        let rows = effective_tuning_report(&bp, "functional", pla_plus, "pla_plus", None);
        let nozzle = rows.iter().find(|r| r.label == "Nozzle temp").unwrap();
        assert_eq!(
            nozzle.source,
            TuningSource::MaterialMachineOverride("pla_plus".into(), "bearpole".into())
        );
        assert!(rows
            .iter()
            .any(|r| r.label == "Input shaper" && r.source == TuningSource::HardwareTraits));

        let spool = SpoolTuningOverride {
            spool_name: "eSUN Red".into(),
            nozzle_temp_c: Some(218.0),
            ..Default::default()
        };
        let with_spool =
            effective_tuning_report(&bp, "functional", pla_plus, "pla_plus", Some(&spool));
        let nozzle_s = with_spool
            .iter()
            .find(|r| r.label == "Nozzle temp")
            .unwrap();
        assert_eq!(
            nozzle_s.source,
            TuningSource::ActiveSpool("eSUN Red".into())
        );
        assert!(nozzle_s.value.starts_with("218 °C"));
    }

    #[test]
    fn tuning_scorecard_reports_bearpole_shaper_and_pla_plus_temp() {
        let cfg_dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../configs");
        let bp = config::load_machine(&cfg_dir.join("bearpole.toml")).unwrap();
        let mats = config::load_materials(&cfg_dir.join("materials.toml")).unwrap();
        let pla_plus = mats.get("pla_plus").unwrap();

        let card = tuning_scorecard(&bp, pla_plus, "pla_plus");
        assert_eq!(
            card.iter()
                .find(|i| i.label == "Input shaper")
                .unwrap()
                .status,
            TuningCheckStatus::Calibrated
        );
        assert_eq!(
            card.iter()
                .find(|i| i.label == "Temperature")
                .unwrap()
                .status,
            TuningCheckStatus::Calibrated
        );
    }
}
