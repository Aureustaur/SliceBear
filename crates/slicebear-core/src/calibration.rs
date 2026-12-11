//! Built-in calibration tower generators (Temperature, Pressure Advance, Max Flow).

use std::f64::consts::PI;
use std::fmt::Write as _;

use crate::config::Firmware;

#[derive(Debug, Clone)]
pub enum CalibrationKind {
    TempTower {
        start_c: f64,
        end_c: f64,
        step_c: f64,
        step_height_mm: f64,
    },
    PressureAdvanceTower {
        start_pa: f64,
        end_pa: f64,
        step_pa: f64,
        step_height_mm: f64,
        smooth_time_s: Option<f64>,
    },
    MaxFlowTower {
        start_mm3_s: f64,
        end_mm3_s: f64,
        step_mm3_s: f64,
        step_height_mm: f64,
    },
}

#[derive(Debug, Clone)]
pub struct CalibrationParams {
    pub firmware: Firmware,
    pub center_x: f64,
    pub center_y: f64,
    pub nozzle_diameter_mm: f64,
    pub filament_diameter_mm: f64,
    pub layer_height_mm: f64,
    pub line_width_mm: f64,
    pub bed_temp_c: f64,
    pub nozzle_temp_c: f64,
    pub base_speed_mm_s: f64,
    pub first_layer_speed_mm_s: f64,
    pub travel_speed_mm_s: f64,
    pub fan_pct: f64,
}

impl Default for CalibrationParams {
    fn default() -> Self {
        Self {
            firmware: Firmware::Klipper,
            center_x: 0.0,
            center_y: 0.0,
            nozzle_diameter_mm: 0.4,
            filament_diameter_mm: 1.75,
            layer_height_mm: 0.2,
            line_width_mm: 0.45,
            bed_temp_c: 60.0,
            nozzle_temp_c: 210.0,
            base_speed_mm_s: 80.0,
            first_layer_speed_mm_s: 25.0,
            travel_speed_mm_s: 180.0,
            fan_pct: 100.0,
        }
    }
}

#[derive(Debug, Clone)]
pub struct CalibrationOutput {
    pub gcode: String,
    pub layers: usize,
    pub total_height_mm: f64,
    pub steps: usize,
}

pub fn generate(kind: &CalibrationKind, params: &CalibrationParams) -> CalibrationOutput {
    let lh = params.layer_height_mm.clamp(0.05, 0.6);
    let lw = params.line_width_mm.clamp(0.2, 1.2);
    let fil_area = PI * (params.filament_diameter_mm * 0.5).powi(2);
    let e_per_mm = (lh * lw) / fil_area;

    let (bands, step_h, width_x, depth_y, title) = match kind {
        CalibrationKind::TempTower {
            start_c,
            end_c,
            step_c,
            step_height_mm,
        } => {
            let step = step_c.abs().max(1.0);
            let count = (((start_c - end_c).abs() / step).floor() as usize) + 1;
            let dir = if end_c >= start_c { 1.0 } else { -1.0 };
            let vals: Vec<f64> = (0..count)
                .map(|i| start_c + dir * step * i as f64)
                .collect();
            (
                vals,
                step_height_mm.max(lh * 5.0),
                40.0,
                20.0,
                "Temperature Tower",
            )
        }
        CalibrationKind::PressureAdvanceTower {
            start_pa,
            end_pa,
            step_pa,
            step_height_mm,
            ..
        } => {
            let step = step_pa.abs().max(0.001);
            let count = (((end_pa - start_pa).abs() / step).floor() as usize) + 1;
            let dir = if end_pa >= start_pa { 1.0 } else { -1.0 };
            let vals: Vec<f64> = (0..count)
                .map(|i| (start_pa + dir * step * i as f64).max(0.0))
                .collect();
            (
                vals,
                step_height_mm.max(lh * 5.0),
                45.0,
                25.0,
                "Pressure Advance Tower",
            )
        }
        CalibrationKind::MaxFlowTower {
            start_mm3_s,
            end_mm3_s,
            step_mm3_s,
            step_height_mm,
        } => {
            let step = step_mm3_s.abs().max(0.5);
            let count = (((end_mm3_s - start_mm3_s).abs() / step).floor() as usize) + 1;
            let dir = if end_mm3_s >= start_mm3_s { 1.0 } else { -1.0 };
            let vals: Vec<f64> = (0..count)
                .map(|i| (start_mm3_s + dir * step * i as f64).max(1.0))
                .collect();
            (
                vals,
                step_height_mm.max(lh * 5.0),
                60.0,
                25.0,
                "Max Volumetric Flow Tower",
            )
        }
    };

    let layers_per_band = (step_h / lh).round().max(1.0) as usize;
    let total_layers = bands.len() * layers_per_band;
    let total_height_mm = total_layers as f64 * lh;

    let mut out = String::with_capacity(total_layers * 512);
    let _ = writeln!(out, "; SliceBear Calibration: {title}");
    let _ = writeln!(
        out,
        "; bands={} step_height_mm={:.2} layer_height_mm={:.2} line_width_mm={:.2}",
        bands.len(),
        step_h,
        lh,
        lw
    );
    let _ = writeln!(out, "G21 ; mm");
    let _ = writeln!(out, "G90 ; absolute positioning");
    let _ = writeln!(out, "M83 ; relative extrusion");
    let initial_temp = match kind {
        CalibrationKind::TempTower { start_c, .. } => *start_c,
        _ => params.nozzle_temp_c,
    };
    let _ = writeln!(out, "M140 S{:.0}", params.bed_temp_c);
    let _ = writeln!(out, "M104 S{:.0}", initial_temp);
    let _ = writeln!(out, "G28");
    let _ = writeln!(out, "M190 S{:.0}", params.bed_temp_c);
    let _ = writeln!(out, "M109 S{:.0}", initial_temp);

    let travel_f = params.travel_speed_mm_s * 60.0;
    let half_x = width_x * 0.5;
    let half_y = depth_y * 0.5;

    for layer in 0..total_layers {
        let z = (layer + 1) as f64 * lh;
        let band_idx = (layer / layers_per_band).min(bands.len() - 1);
        let band_val = bands[band_idx];
        let is_band_start = layer % layers_per_band == 0;

        let _ = writeln!(out, "; LAYER:{layer} Z={z:.3} BAND={band_idx}");
        if layer == 1 && params.fan_pct > 0.0 {
            let pwm = ((params.fan_pct.clamp(0.0, 100.0) / 100.0) * 255.0).round() as u8;
            let _ = writeln!(out, "M106 S{pwm}");
        }

        let mut layer_speed_mm_s = if layer == 0 {
            params.first_layer_speed_mm_s
        } else {
            params.base_speed_mm_s
        };

        if is_band_start {
            match kind {
                CalibrationKind::TempTower { .. } => {
                    let _ = writeln!(out, "; CALIBRATION_TEMP={band_val:.0}C");
                    let _ = writeln!(out, "M104 S{band_val:.0}");
                }
                CalibrationKind::PressureAdvanceTower { smooth_time_s, .. } => {
                    let _ = writeln!(out, "; CALIBRATION_PA={band_val:.4}");
                    match params.firmware {
                        Firmware::Klipper => match smooth_time_s {
                            Some(st) => {
                                let _ = writeln!(
                                    out,
                                    "SET_PRESSURE_ADVANCE ADVANCE={band_val:.4} SMOOTH_TIME={st:.3}"
                                );
                            }
                            None => {
                                let _ = writeln!(out, "SET_PRESSURE_ADVANCE ADVANCE={band_val:.4}");
                            }
                        },
                        Firmware::Marlin => {
                            let _ = writeln!(out, "M900 K{band_val:.4}");
                        }
                    }
                }
                CalibrationKind::MaxFlowTower { .. } => {
                    let flow_speed = band_val / (lh * lw);
                    let _ = writeln!(
                        out,
                        "; CALIBRATION_FLOW={band_val:.1} mm3/s SPEED={flow_speed:.1} mm/s"
                    );
                }
            }
        }

        if let CalibrationKind::MaxFlowTower { .. } = kind {
            if layer > 0 {
                layer_speed_mm_s = (band_val / (lh * lw)).max(10.0);
            }
        }

        let print_f = layer_speed_mm_s * 60.0;
        let _ = writeln!(out, "G0 Z{z:.3} F{travel_f:.0}");

        // Two concentric rectangular perimeters per layer.
        for ring in 0..2 {
            let inset = ring as f64 * lw;
            let x0 = params.center_x - half_x + inset;
            let x1 = params.center_x + half_x - inset;
            let y0 = params.center_y - half_y + inset;
            let y1 = params.center_y + half_y - inset;
            let corners = [[x0, y0], [x1, y0], [x1, y1], [x0, y1], [x0, y0]];

            let _ = writeln!(
                out,
                "G0 X{:.3} Y{:.3} F{travel_f:.0}",
                corners[0][0], corners[0][1]
            );
            for seg in corners.windows(2) {
                let dx = seg[1][0] - seg[0][0];
                let dy = seg[1][1] - seg[0][1];
                let dist = dx.hypot(dy);
                let e = dist * e_per_mm;
                let _ = writeln!(
                    out,
                    "G1 X{:.3} Y{:.3} E{:.5} F{:.0}",
                    seg[1][0], seg[1][1], e, print_f
                );
            }
        }
    }

    let _ = writeln!(out, "M107 ; fan off");
    let _ = writeln!(out, "M104 S0 ; hotend off");
    let _ = writeln!(out, "M140 S0 ; bed off");

    CalibrationOutput {
        gcode: out,
        layers: total_layers,
        total_height_mm,
        steps: bands.len(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn temp_tower_emits_descending_temperatures() {
        let out = generate(
            &CalibrationKind::TempTower {
                start_c: 220.0,
                end_c: 190.0,
                step_c: 10.0,
                step_height_mm: 5.0,
            },
            &CalibrationParams::default(),
        );
        assert_eq!(out.steps, 4);
        assert!(out.gcode.contains("M104 S220"));
        assert!(out.gcode.contains("M104 S210"));
        assert!(out.gcode.contains("M104 S200"));
        assert!(out.gcode.contains("M104 S190"));
    }

    #[test]
    fn pa_tower_emits_klipper_and_marlin_commands() {
        let kind = CalibrationKind::PressureAdvanceTower {
            start_pa: 0.0,
            end_pa: 0.06,
            step_pa: 0.02,
            step_height_mm: 5.0,
            smooth_time_s: Some(0.04),
        };
        let klipper = generate(&kind, &CalibrationParams::default());
        assert_eq!(klipper.steps, 4);
        assert!(klipper
            .gcode
            .contains("SET_PRESSURE_ADVANCE ADVANCE=0.0400 SMOOTH_TIME=0.040"));

        let marlin_params = CalibrationParams {
            firmware: Firmware::Marlin,
            ..CalibrationParams::default()
        };
        let marlin = generate(&kind, &marlin_params);
        assert!(marlin.gcode.contains("M900 K0.0400"));
    }

    #[test]
    fn max_flow_tower_scales_feedrate_per_band() {
        let out = generate(
            &CalibrationKind::MaxFlowTower {
                start_mm3_s: 10.0,
                end_mm3_s: 20.0,
                step_mm3_s: 5.0,
                step_height_mm: 4.0,
            },
            &CalibrationParams::default(),
        );
        assert_eq!(out.steps, 3);
        assert!(out.gcode.contains("CALIBRATION_FLOW=10.0 mm3/s"));
        assert!(out.gcode.contains("CALIBRATION_FLOW=15.0 mm3/s"));
        assert!(out.gcode.contains("CALIBRATION_FLOW=20.0 mm3/s"));
    }
}
