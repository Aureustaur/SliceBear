//! Section 12.1: Thermal-lag lookahead dynamic print temperature solver.

use crate::physics::hotend_model::Polymer;
use crate::physics::traits::HotendTrait;

/// Configuration for dynamic temperature shifting.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DynamicTempConfig {
    /// Nominal material print temperature (C).
    pub base_temp_c: f64,
    /// Hard lower temperature bound for the material (C).
    pub min_temp_c: f64,
    /// Hard upper temperature bound for the material (C).
    pub max_temp_c: f64,
    /// Volumetric flow above which a temperature boost is desired (mm^3/s).
    pub high_flow_threshold_mm3_s: f64,
    /// Temperature boost during sustained high-flow runs (C).
    pub high_flow_boost_c: f64,
    /// Temperature drop during sustained overhangs/bridges (C).
    pub overhang_drop_c: f64,
    /// Minimum duration (seconds) a regime must last to justify a temp shift.
    pub min_regime_duration_s: f64,
}

impl DynamicTempConfig {
    /// Window and thresholds for the filament's polymer. The shift stays inside the
    /// polymer's own temperature window, so a PETG profile is not pushed below 220 C.
    pub fn for_polymer(base_temp_c: f64, polymer: Polymer) -> Self {
        let (window_low_c, window_high_c) = polymer.temperature_window_c();
        let min_temp_c = (base_temp_c - 15.0).max(window_low_c);
        let max_temp_c = (base_temp_c + 20.0).min(window_high_c).max(min_temp_c);
        let high_flow_threshold_mm3_s = match polymer {
            Polymer::Pla => 12.0,
            Polymer::Petg | Polymer::AbsAsa => 10.0,
            Polymer::Tpu => 4.0,
        };
        Self {
            base_temp_c,
            min_temp_c,
            max_temp_c,
            high_flow_threshold_mm3_s,
            high_flow_boost_c: 12.0,
            overhang_drop_c: 8.0,
            min_regime_duration_s: 4.0,
        }
    }

    pub fn pla_default(base_temp_c: f64) -> Self {
        Self::for_polymer(base_temp_c, Polymer::Pla)
    }
}

/// A planned path segment evaluated for temperature scheduling.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TempSegment {
    pub duration_s: f64,
    pub flow_mm3_s: f64,
    pub is_overhang_or_bridge: bool,
    pub is_outer_wall: bool,
}

/// A non-blocking `M104` command scheduled at a specific segment index.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TempCommand {
    pub segment_index: usize,
    pub target_temp_c: f64,
}

/// Estimate hotend heating and passive cooling rates (C/s) from `[traits.hotend]`.
pub fn estimate_slew_rates(hotend: &HotendTrait) -> (f64, f64) {
    let mass = hotend.thermal_mass_j_per_k.max(2.0);
    // Assume 65% of heater watts go into raising block temperature.
    let heat_rate = ((hotend.heater_watts * 0.65) / mass).clamp(0.8, 12.0);
    // Passive cooling scales inversely with thermal mass (~1.5 C/s for a 12 J/K block).
    let cool_rate = (1.5 * (12.0 / mass)).clamp(0.4, 5.0);
    (heat_rate, cool_rate)
}

/// Schedule lookahead `M104` temperature commands across a sequence of segments.
pub fn plan_dynamic_temps(
    segments: &[TempSegment],
    hotend: &HotendTrait,
    cfg: &DynamicTempConfig,
) -> Vec<TempCommand> {
    if segments.is_empty() {
        return Vec::new();
    }

    let (heat_rate, cool_rate) = estimate_slew_rates(hotend);
    let max_c = cfg.max_temp_c.min(hotend.max_temp_c);
    let min_c = cfg.min_temp_c.min(max_c);

    // 1. Raw desired temperature per segment.
    let raw: Vec<f64> = segments
        .iter()
        .map(|s| {
            let t = if s.is_overhang_or_bridge {
                cfg.base_temp_c - cfg.overhang_drop_c
            } else if !s.is_outer_wall && s.flow_mm3_s >= cfg.high_flow_threshold_mm3_s {
                cfg.base_temp_c + cfg.high_flow_boost_c
            } else {
                cfg.base_temp_c
            };
            t.clamp(min_c, max_c).round()
        })
        .collect();

    // 2. Collapse into contiguous runs and suppress short blips to prevent PID oscillation.
    let mut filtered = vec![cfg.base_temp_c.clamp(min_c, max_c).round(); segments.len()];
    let mut i = 0;
    while i < raw.len() {
        let target = raw[i];
        let start = i;
        let mut dur = 0.0;
        while i < raw.len() && (raw[i] - target).abs() < 0.5 {
            dur += segments[i].duration_s.max(0.0);
            i += 1;
        }
        let delta = (target - cfg.base_temp_c).abs();
        let slew = if target > cfg.base_temp_c {
            heat_rate
        } else {
            cool_rate
        };
        let min_needed = cfg.min_regime_duration_s.max(delta / slew);
        if dur >= min_needed {
            for slot in &mut filtered[start..i] {
                *slot = target;
            }
        }
    }

    // 3. Emit lookahead commands shifted backward by the thermal ramp time.
    let mut scheduled: Vec<(usize, f64)> = Vec::new();
    let mut current_cmd = cfg.base_temp_c.clamp(min_c, max_c).round();

    for (idx, next) in filtered.iter().copied().enumerate() {
        if (next - current_cmd).abs() >= 2.0 {
            let delta = (next - current_cmd).abs();
            let rate = if next > current_cmd {
                heat_rate
            } else {
                cool_rate
            };
            let lead_s = delta / rate;

            // Walk backward to find the segment where M104 should be emitted.
            let mut emit_idx = idx;
            let mut acc_s = 0.0;
            while emit_idx > 0 && acc_s < lead_s {
                emit_idx -= 1;
                acc_s += segments[emit_idx].duration_s.max(0.0);
            }

            scheduled.push((emit_idx, next));
            current_cmd = next;
        }
    }

    // Deduplicate commands landing on the same segment (keep latest) and sort.
    scheduled.sort_by_key(|(idx, _)| *idx);
    let mut out: Vec<TempCommand> = Vec::new();
    for (idx, temp) in scheduled {
        if let Some(last) = out.last_mut() {
            if last.segment_index == idx {
                last.target_temp_c = temp;
                continue;
            }
            if (last.target_temp_c - temp).abs() < 0.5 {
                continue;
            }
        }
        out.push(TempCommand {
            segment_index: idx,
            target_temp_c: temp,
        });
    }

    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::physics::traits::NozzleMaterial;

    fn fast_ceramic_hotend() -> HotendTrait {
        HotendTrait {
            melt_zone_mm: 23.0,
            heater_watts: 60.0,
            nozzle_material: NozzleMaterial::Brass,
            thermal_mass_j_per_k: 9.0,
            max_temp_c: 300.0,
        }
    }

    #[test]
    fn schedules_lead_boost_ahead_of_sustained_high_flow() {
        let hotend = fast_ceramic_hotend();
        let cfg = DynamicTempConfig::pla_default(210.0);
        let mut segs = vec![
            TempSegment {
                duration_s: 2.0,
                flow_mm3_s: 6.0,
                is_overhang_or_bridge: false,
                is_outer_wall: true
            };
            5
        ];
        // Sustained 10s high-flow infill starting at index 5
        segs.extend(vec![
            TempSegment {
                duration_s: 2.0,
                flow_mm3_s: 18.0,
                is_overhang_or_bridge: false,
                is_outer_wall: false
            };
            5
        ]);

        let cmds = plan_dynamic_temps(&segs, &hotend, &cfg);
        assert!(!cmds.is_empty());
        assert_eq!(cmds[0].target_temp_c, 222.0);
        // Must pre-trigger before index 5
        assert!(cmds[0].segment_index < 5);
    }

    #[test]
    fn temperature_window_follows_the_polymer() {
        let pla = DynamicTempConfig::for_polymer(210.0, Polymer::Pla);
        assert_eq!((pla.min_temp_c, pla.max_temp_c), (195.0, 230.0));

        // A PETG profile must not be dropped into the PLA window.
        let petg = DynamicTempConfig::for_polymer(240.0, Polymer::Petg);
        assert_eq!((petg.min_temp_c, petg.max_temp_c), (225.0, 260.0));
        assert_eq!(petg.high_flow_threshold_mm3_s, 10.0);

        let asa = DynamicTempConfig::for_polymer(260.0, Polymer::AbsAsa);
        assert_eq!((asa.min_temp_c, asa.max_temp_c), (245.0, 280.0));

        let tpu = DynamicTempConfig::for_polymer(230.0, Polymer::Tpu);
        assert_eq!((tpu.min_temp_c, tpu.max_temp_c), (215.0, 250.0));
        assert_eq!(tpu.high_flow_threshold_mm3_s, 4.0);
    }

    #[test]
    fn ignores_short_high_flow_blips() {
        let hotend = fast_ceramic_hotend();
        let cfg = DynamicTempConfig::pla_default(210.0);
        let segs = vec![
            TempSegment {
                duration_s: 2.0,
                flow_mm3_s: 6.0,
                is_overhang_or_bridge: false,
                is_outer_wall: true,
            },
            TempSegment {
                duration_s: 1.0,
                flow_mm3_s: 20.0,
                is_overhang_or_bridge: false,
                is_outer_wall: false,
            },
            TempSegment {
                duration_s: 2.0,
                flow_mm3_s: 6.0,
                is_overhang_or_bridge: false,
                is_outer_wall: true,
            },
        ];
        let cmds = plan_dynamic_temps(&segs, &hotend, &cfg);
        assert!(cmds.is_empty());
    }

    #[test]
    fn schedules_lead_drop_before_sustained_overhang() {
        let hotend = fast_ceramic_hotend();
        let cfg = DynamicTempConfig::pla_default(210.0);
        let mut segs = vec![
            TempSegment {
                duration_s: 2.0,
                flow_mm3_s: 6.0,
                is_overhang_or_bridge: false,
                is_outer_wall: true
            };
            4
        ];
        segs.extend(vec![
            TempSegment {
                duration_s: 2.0,
                flow_mm3_s: 5.0,
                is_overhang_or_bridge: true,
                is_outer_wall: true
            };
            5
        ]);
        let cmds = plan_dynamic_temps(&segs, &hotend, &cfg);
        assert!(!cmds.is_empty());
        assert_eq!(cmds[0].target_temp_c, 202.0);
        assert!(cmds[0].segment_index < 4);
    }
}
