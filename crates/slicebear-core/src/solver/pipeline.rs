//! Unified Stage 11-12 physics solver pass for G-code emission.

use crate::physics::{
    hotend_model::{Polymer, PolymerThermalProps},
    traits::HardwareTraits,
};
use crate::solver::{
    directional_cooling::evaluate_overhang_cooling,
    dynamic_temp::{plan_dynamic_temps, DynamicTempConfig, TempCommand, TempSegment},
    kinematics_guard::{evaluate_envelope_guard, EnvelopeKinematics},
    layer_balance::{plan_layer_cooling, CoolingSegment, LayerBalancePlan},
    thermal_reservoir::{ThermalMove, ThermalReservoirSolver},
    vfa_dodge::dodge_vfa_speed,
    weld_time::{WeldTimeConfig, WeldTimeGrid},
};

/// Input summary for a single planned path evaluated by the unified solver.
#[derive(Debug, Clone, Copy)]
pub struct PathEvalInput {
    pub centroid_xy: [f64; 2],
    pub length_mm: f64,
    pub width_mm: f64,
    pub layer_height_mm: f64,
    pub requested_speed_mm_s: f64,
    pub requested_accel_mm_s2: f64,
    pub is_outer_wall: bool,
    pub is_overhang_or_bridge: bool,
    pub overhang_normal_xy: [f64; 2],
}

/// Solved per-path overrides returned to `gcode::Emitter`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PathEvalOutput {
    pub speed_mm_s: f64,
    pub accel_mm_s2: f64,
    pub fan_delta_pct: f64,
    pub flow_multiplier: f64,
}

/// Stateful cross-layer solver coordinating Stage 11 & 12 passes.
pub struct SolverPipeline {
    traits: Option<HardwareTraits>,
    kinematics: EnvelopeKinematics,
    weld_grid: WeldTimeGrid,
    reservoir: Option<ThermalReservoirSolver>,
    /// Polymer of the material being printed. The melt model and the temperature pass
    /// both read it, so a PETG print is not modelled with PLA constants.
    polymer: Polymer,
    elapsed_s: f64,
}

impl SolverPipeline {
    pub fn new(
        traits: Option<HardwareTraits>,
        kinematics: EnvelopeKinematics,
        base_temp_c: f64,
        polymer: Polymer,
    ) -> Self {
        let props = PolymerThermalProps::for_polymer(polymer, base_temp_c);
        let reservoir = traits
            .as_ref()
            .and_then(|t| t.hotend.as_ref())
            .map(|h| ThermalReservoirSolver::new(h, &props));

        Self {
            traits,
            kinematics,
            weld_grid: WeldTimeGrid::new(WeldTimeConfig::default()),
            reservoir,
            polymer,
            elapsed_s: 0.0,
        }
    }

    /// Recharge the thermal reservoir during a non-extruding travel move.
    pub fn record_travel(&mut self, duration_s: f64) {
        let dt = duration_s.max(0.0);
        self.elapsed_s += dt;
        if let Some(res) = &mut self.reservoir {
            let _ = res.step(ThermalMove {
                length_mm: dt * 100.0,
                requested_speed_mm_s: 100.0,
                cross_section_mm2: 0.0,
            });
        }
    }

    /// Evaluate all active Stage 11-12 physics passes for a single extrusion path.
    pub fn evaluate_path(&mut self, inp: PathEvalInput) -> PathEvalOutput {
        self.evaluate_path_with_points(inp, &[], false)
    }

    /// Evaluate all active Stage 11-12 physics passes using the path polyline for curvature caps.
    pub fn evaluate_path_with_points(
        &mut self,
        inp: PathEvalInput,
        points: &[[f64; 2]],
        closed: bool,
    ) -> PathEvalOutput {
        let mut speed = inp.requested_speed_mm_s.max(5.0);
        let mut accel = inp.requested_accel_mm_s2.max(100.0);
        let mut fan_delta = 0.0;
        let mut flow_mult = 1.0;

        // 1. Kinematics envelope guard (delta outer rim / leadscrew whip)
        if self.traits.as_ref().is_some_and(|t| t.motion.is_some()) {
            let env = evaluate_envelope_guard(inp.centroid_xy, speed, accel, self.kinematics);
            speed = env.speed_mm_s;
            accel = env.accel_mm_s2;
        }

        // 1b. Curvature-coupled acceleration & input-shaper damping along the polyline
        if points.len() >= 3 {
            if let Some(motion) = self.traits.as_ref().and_then(|t| t.motion.as_ref()) {
                let (shaper_freq, shaper_type) =
                    match (motion.shaper_freq_x_hz, motion.shaper_freq_y_hz) {
                        (Some(fx), Some(fy)) => {
                            let ax = fx
                                * fx
                                * super::curvature_accel::shaper_accel_factor(
                                    motion.shaper_type_x.as_deref(),
                                );
                            let ay = fy
                                * fy
                                * super::curvature_accel::shaper_accel_factor(
                                    motion.shaper_type_y.as_deref(),
                                );
                            if ax <= ay {
                                (Some(fx), motion.shaper_type_x.as_deref())
                            } else {
                                (Some(fy), motion.shaper_type_y.as_deref())
                            }
                        }
                        (Some(fx), None) => (Some(fx), motion.shaper_type_x.as_deref()),
                        (None, Some(fy)) => (Some(fy), motion.shaper_type_y.as_deref()),
                        (None, None) => (None, None),
                    };
                let closed_pts;
                let pts = if closed {
                    let mut v = points.to_vec();
                    v.push(points[0]);
                    closed_pts = v;
                    closed_pts.as_slice()
                } else {
                    points
                };
                let caps = super::curvature_accel::solve_curvature_caps_typed(
                    pts,
                    accel,
                    speed,
                    shaper_freq,
                    shaper_type,
                );
                if !caps.is_empty() {
                    let min_speed = caps
                        .iter()
                        .map(|c| c.speed_mm_s)
                        .fold(f64::INFINITY, f64::min);
                    let min_accel = caps
                        .iter()
                        .map(|c| c.accel_mm_s2)
                        .fold(f64::INFINITY, f64::min);
                    speed = speed.min(min_speed).max(5.0);
                    accel = accel.min(min_accel).max(100.0);
                }
            }
        }

        // 1c. VFA / frame-resonance deadband speed dodging
        if let Some(motion) = self.traits.as_ref().and_then(|t| t.motion.as_ref()) {
            if !motion.avoid_speed_bands.is_empty() {
                let dodged = super::vfa_dodge::dodge_vfa_speed(
                    speed,
                    10.0,
                    inp.requested_speed_mm_s.max(10.0),
                    &motion.avoid_speed_bands,
                    1.5,
                );
                speed = dodged.speed_mm_s;
            }
        }

        // 2. Directional cooling vector for overhangs/bridges
        if inp.is_overhang_or_bridge {
            if let Some(cooling) = self.traits.as_ref().and_then(|t| t.cooling.as_ref()) {
                let exp = evaluate_overhang_cooling(inp.overhang_normal_xy, cooling);
                speed *= exp.speed_scale;
                fan_delta += exp.fan_boost_pct;
            }
        }

        // 3. Local XY weld-time grid
        if self.traits.as_ref().is_some_and(|t| t.hotend.is_some()) {
            let weld = self
                .weld_grid
                .evaluate_and_stamp(inp.centroid_xy, self.elapsed_s);
            speed *= weld.speed_scale;
            fan_delta += weld.fan_delta_pct;
            flow_mult *= weld.flow_multiplier;
        }

        // 4. Thermal reservoir melt-flow throttling
        let area = inp.width_mm.max(0.1) * inp.layer_height_mm.max(0.04);
        if let Some(res) = &mut self.reservoir {
            let step = res.step(ThermalMove {
                length_mm: inp.length_mm.max(0.0),
                requested_speed_mm_s: speed,
                cross_section_mm2: area,
            });
            speed = step.allowed_speed_mm_s.max(5.0);
        }

        // 5. VFA resonance speed dodging on outer walls
        if inp.is_outer_wall {
            if let Some(motion) = self.traits.as_ref().and_then(|t| t.motion.as_ref()) {
                if !motion.avoid_speed_bands.is_empty() {
                    let dodged =
                        dodge_vfa_speed(speed, 10.0, speed, &motion.avoid_speed_bands, 2.0);
                    speed = dodged.speed_mm_s;
                }
            }
        }

        let final_dt = inp.length_mm.max(0.0) / speed.max(1.0);
        self.elapsed_s += final_dt;

        PathEvalOutput {
            speed_mm_s: (speed * 10.0).round() / 10.0,
            accel_mm_s2: (accel * 10.0).round() / 10.0,
            fan_delta_pct: (fan_delta * 10.0).round() / 10.0,
            flow_multiplier: (flow_mult * 1000.0).round() / 1000.0,
        }
    }

    /// Compute lookahead `M104` temperature commands for a layer's path sequence.
    pub fn plan_layer_temps(&self, segments: &[TempSegment], base_temp_c: f64) -> Vec<TempCommand> {
        let Some(hotend) = self.traits.as_ref().and_then(|t| t.hotend.as_ref()) else {
            return Vec::new();
        };
        let cfg = DynamicTempConfig::for_polymer(base_temp_c, self.polymer);
        plan_dynamic_temps(segments, hotend, &cfg)
    }

    /// Compute blower-aware pre-triggered fan commands and min-layer-time speed scale.
    pub fn plan_layer_cooling(
        &self,
        segments: &[CoolingSegment],
        min_layer_time_s: f64,
        min_speed_scale: f64,
    ) -> Option<LayerBalancePlan> {
        self.traits
            .as_ref()
            .and_then(|t| t.cooling.as_ref())
            .map(|cooling| plan_layer_cooling(segments, cooling, min_layer_time_s, min_speed_scale))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::physics::traits::{
        BlowerType, CoolingTrait, HotendTrait, MotionTrait, NozzleMaterial,
    };

    #[test]
    fn unified_pipeline_damps_delta_rim_and_wind_shadow_overhang() {
        let traits = HardwareTraits {
            hotend: Some(HotendTrait {
                melt_zone_mm: 23.0,
                heater_watts: 60.0,
                nozzle_material: NozzleMaterial::Brass,
                thermal_mass_j_per_k: 9.0,
                max_temp_c: 300.0,
            }),
            extruder: None,
            motion: Some(MotionTrait {
                moving_mass_g: 220.0,
                leadscrew_pitch_mm: None,
                shaper_type_x: None,
                shaper_type_y: None,
                shaper_freq_x_hz: Some(50.0),
                shaper_freq_y_hz: Some(50.0),
                avoid_speed_bands: vec![[65.0, 85.0]],
            }),
            cooling: Some(CoolingTrait {
                blower_type: BlowerType::Radial5015,
                spinup_ms: 400,
                spindown_ms: 500,
                min_pwm_pct: 15.0,
                max_cfm: 4.5,
                duct_angles_deg: vec![270.0],
                duct_spread_deg: 60.0,
                duct_arcs_deg: Vec::new(),
            }),
        };

        let kin = EnvelopeKinematics::Delta {
            bed_radius_mm: 130.0,
            outer_zone_fraction: 0.20,
            edge_accel_floor: 0.55,
        };
        let mut pipe = SolverPipeline::new(Some(traits), kin, 210.0, Polymer::Pla);

        let out = pipe.evaluate_path(PathEvalInput {
            centroid_xy: [130.0, 0.0],
            length_mm: 20.0,
            width_mm: 0.45,
            layer_height_mm: 0.2,
            requested_speed_mm_s: 120.0,
            requested_accel_mm_s2: 5000.0,
            is_outer_wall: true,
            is_overhang_or_bridge: true,
            overhang_normal_xy: [0.0, 1.0], // wind shadow behind front duct
        });

        assert!(out.accel_mm_s2 < 3000.0);
        assert!(out.speed_mm_s < 100.0);
        assert!(out.fan_delta_pct > 10.0);
    }

    #[test]
    fn melt_throttle_follows_the_material() {
        // A 6 W heater is the flow limit here, so the polymer's energy per mm^3 decides
        // what the reservoir allows. Both printers use the same hardware traits.
        let traits = HardwareTraits {
            hotend: Some(HotendTrait {
                melt_zone_mm: 11.5,
                heater_watts: 6.0,
                nozzle_material: NozzleMaterial::Brass,
                thermal_mass_j_per_k: 12.0,
                max_temp_c: 285.0,
            }),
            extruder: None,
            motion: None,
            cooling: None,
        };
        let kin = EnvelopeKinematics::BeltCartesian;
        let mut pla = SolverPipeline::new(Some(traits.clone()), kin, 210.0, Polymer::Pla);
        let mut petg = SolverPipeline::new(Some(traits), kin, 240.0, Polymer::Petg);

        let input = PathEvalInput {
            centroid_xy: [0.0, 0.0],
            length_mm: 400.0,
            width_mm: 0.45,
            layer_height_mm: 0.2,
            requested_speed_mm_s: 200.0,
            requested_accel_mm_s2: 1000.0,
            is_outer_wall: false,
            is_overhang_or_bridge: false,
            overhang_normal_xy: [0.0, 1.0],
        };
        let pla_out = pla.evaluate_path(input);
        let petg_out = petg.evaluate_path(input);

        assert!(
            petg_out.speed_mm_s > pla_out.speed_mm_s,
            "PETG needs less heat per mm^3, so it throttles later: PETG {:?} vs PLA {:?}",
            petg_out.speed_mm_s,
            pla_out.speed_mm_s
        );
    }

    #[test]
    fn curvature_pass_throttles_tight_curve_more_than_straight_line() {
        let traits = HardwareTraits {
            hotend: None,
            extruder: None,
            motion: Some(MotionTrait {
                moving_mass_g: 220.0,
                leadscrew_pitch_mm: None,
                shaper_type_x: None,
                shaper_type_y: None,
                shaper_freq_x_hz: Some(45.0),
                shaper_freq_y_hz: Some(45.0),
                avoid_speed_bands: Vec::new(),
            }),
            cooling: None,
        };
        let mut pipe = SolverPipeline::new(
            Some(traits),
            EnvelopeKinematics::BeltCartesian,
            210.0,
            Polymer::Pla,
        );
        let input = PathEvalInput {
            centroid_xy: [0.0, 0.0],
            length_mm: 10.0,
            width_mm: 0.45,
            layer_height_mm: 0.2,
            requested_speed_mm_s: 200.0,
            requested_accel_mm_s2: 4000.0,
            is_outer_wall: true,
            is_overhang_or_bridge: false,
            overhang_normal_xy: [0.0, 1.0],
        };
        let straight = [[0.0, 0.0], [5.0, 0.0], [10.0, 0.0]];
        let curve: Vec<[f64; 2]> = (0..=8)
            .map(|i| {
                let a = (i as f64 / 8.0) * std::f64::consts::FRAC_PI_2;
                [2.0 * a.cos(), 2.0 * a.sin()]
            })
            .collect();
        let straight_out = pipe.evaluate_path_with_points(input, &straight, false);
        let curve_out = pipe.evaluate_path_with_points(input, &curve, false);
        assert!(curve_out.speed_mm_s < straight_out.speed_mm_s);
        assert!(curve_out.accel_mm_s2 < straight_out.accel_mm_s2);
    }

    #[test]
    fn vfa_avoid_speed_band_nudges_requested_speed() {
        let traits = HardwareTraits {
            hotend: None,
            extruder: None,
            motion: Some(MotionTrait {
                moving_mass_g: 250.0,
                leadscrew_pitch_mm: None,
                shaper_type_x: Some("mzv".into()),
                shaper_type_y: Some("mzv".into()),
                shaper_freq_x_hz: None,
                shaper_freq_y_hz: None,
                avoid_speed_bands: vec![[65.0, 85.0]],
            }),
            cooling: None,
        };
        let mut pipe = SolverPipeline::new(
            Some(traits),
            EnvelopeKinematics::BeltCartesian,
            210.0,
            Polymer::Pla,
        );
        let inp = PathEvalInput {
            centroid_xy: [0.0, 0.0],
            length_mm: 20.0,
            width_mm: 0.45,
            layer_height_mm: 0.2,
            requested_speed_mm_s: 75.0,
            requested_accel_mm_s2: 3000.0,
            is_outer_wall: true,
            is_overhang_or_bridge: false,
            overhang_normal_xy: [0.0, 1.0],
        };
        let out = pipe.evaluate_path(inp);
        assert!(
            out.speed_mm_s < 65.0 || out.speed_mm_s > 85.0,
            "expected VFA dodge outside [65, 85], got {}",
            out.speed_mm_s
        );
    }

    #[test]
    fn layer_cooling_plan_pretriggers_when_cooling_trait_present_and_none_without() {
        let bare =
            SolverPipeline::new(None, EnvelopeKinematics::BeltCartesian, 210.0, Polymer::Pla);
        let segs = vec![
            CoolingSegment {
                duration_s: 0.4,
                target_fan_pct: 30.0,
                is_overhang_or_bridge: false,
            },
            CoolingSegment {
                duration_s: 0.5,
                target_fan_pct: 100.0,
                is_overhang_or_bridge: true,
            },
        ];
        assert!(bare.plan_layer_cooling(&segs, 10.0, 0.2).is_none());

        let traits = HardwareTraits {
            hotend: None,
            extruder: None,
            motion: None,
            cooling: Some(CoolingTrait {
                blower_type: BlowerType::CpapEsc,
                spinup_ms: 650,
                spindown_ms: 900,
                min_pwm_pct: 15.0,
                max_cfm: 14.0,
                duct_angles_deg: Vec::new(),
                duct_spread_deg: 65.0,
                duct_arcs_deg: Vec::new(),
            }),
        };
        let with_cooling = SolverPipeline::new(
            Some(traits),
            EnvelopeKinematics::BeltCartesian,
            210.0,
            Polymer::Pla,
        );
        let plan = with_cooling
            .plan_layer_cooling(&segs, 10.0, 0.2)
            .expect("cooling trait enables layer balance");
        assert!(plan.speed_scale < 1.0);
        assert_eq!(plan.segment_pwm_pct[0], 100.0);
    }

    #[test]
    fn cooling_only_traits_leave_non_overhang_speed_accel_and_fan_unchanged() {
        let cooling_only = HardwareTraits {
            hotend: None,
            extruder: None,
            motion: None,
            cooling: Some(CoolingTrait {
                blower_type: BlowerType::CpapEsc,
                spinup_ms: 650,
                spindown_ms: 900,
                min_pwm_pct: 12.0,
                max_cfm: 14.0,
                duct_angles_deg: Vec::new(),
                duct_spread_deg: 65.0,
                duct_arcs_deg: vec![[280.0, 620.0]],
            }),
        };
        let kin = EnvelopeKinematics::Delta {
            bed_radius_mm: 130.0,
            outer_zone_fraction: 0.20,
            edge_accel_floor: 0.55,
        };
        let mut pipe = SolverPipeline::new(Some(cooling_only), kin, 210.0, Polymer::Pla);
        let input = PathEvalInput {
            centroid_xy: [120.0, 0.0],
            length_mm: 20.0,
            width_mm: 0.45,
            layer_height_mm: 0.2,
            requested_speed_mm_s: 65.0,
            requested_accel_mm_s2: 4000.0,
            is_outer_wall: true,
            is_overhang_or_bridge: false,
            overhang_normal_xy: [0.0, -1.0],
        };
        let first = pipe.evaluate_path(input);
        let second = pipe.evaluate_path(input);
        for out in [first, second] {
            assert_eq!(out.speed_mm_s, 65.0);
            assert_eq!(out.accel_mm_s2, 4000.0);
            assert_eq!(out.fan_delta_pct, 0.0);
            assert_eq!(out.flow_multiplier, 1.0);
        }
    }
}
