//! Fast, low-filament 2-pass procedural calibration tests with tactile 1-5 zone markings.
//!
//! - **Pass 1 (`QuickTuneTemp`)**: 5 zones x 5 mm (25 mm tall, ~4 g). Two 8x8 mm posts
//!   connected by a 16 mm bridge on the top two layers of each zone, sweeping nozzle temp.
//! - **Pass 2 (`QuickTuneRetract`)**: 5 zones x 3 mm (15 mm tall, ~2 g). Two 6x6 mm
//!   stringing posts locked to the winning temp, sweeping retraction length and wipe.
//!
//! Each zone prints 1-5 raised horizontal ribs on the left (-X) spine so zones can be
//! identified by sight or touch, plus a 45 deg chamfer on the front-left base corner.

use std::fmt::Write as _;

use crate::calibration::{CalibrationOutput, CalibrationParams};
use crate::gcode::render_template;

const ZONES: usize = 5;

/// Generate Pass 1: 5-zone temperature & bridge mini-tower.
pub fn generate_temp_test(
    params: &CalibrationParams,
    start_c: f64,
    step_c: f64,
    retract_mm: f64,
    retract_speed_mm_s: f64,
) -> CalibrationOutput {
    let temps: Vec<f64> = (0..ZONES)
        .map(|i| (start_c + step_c * i as f64).clamp(150.0, 300.0))
        .collect();
    let lh = params.layer_height_mm.clamp(0.05, 0.4);
    let first_h = params.first_layer_height_mm.clamp(0.05, 0.4);
    let lw = params.line_width_mm.clamp(0.2, 1.0);
    let fil_area = std::f64::consts::PI * (params.filament_diameter_mm * 0.5).powi(2);

    let zone_h = 5.0_f64;
    let base_layers = (0.6 / lh).round().max(2.0) as usize;
    let layers_per_zone = (zone_h / lh).round().max(10.0) as usize;
    let total_layers = base_layers + ZONES * layers_per_zone;
    let total_height_mm = first_h + (total_layers.saturating_sub(1)) as f64 * lh;

    let mut out = String::with_capacity(64 * 1024);
    write_header(
        &mut out,
        params,
        "Quick Filament Tune - Pass 1 (Temp & Bridge)",
        temps[0],
        total_height_mm,
        &temps,
        "C",
    );

    let travel_f = params.travel_speed_mm_s.max(30.0) * 60.0;
    let z_f = params.max_z_speed_mm_s.clamp(2.0, 40.0) * 60.0;
    let retract_f = retract_speed_mm_s.clamp(10.0, 80.0) * 60.0;
    let mut last_fan: Option<u8> = None;

    let cx = params.center_x;
    let cy = params.center_y;

    for layer in 0..total_layers {
        let z = first_h + layer as f64 * lh;
        let height = if layer == 0 { first_h } else { lh };
        let width = if layer == 0 {
            params.first_layer_line_width_mm.clamp(0.2, 1.2)
        } else {
            lw
        };
        let layer_flow = if layer == 0 {
            params.flow_ratio * params.first_layer_flow_ratio
        } else {
            params.flow_ratio
        };
        let e_per_mm = ((height * width) / fil_area) * layer_flow;
        let speed = if layer == 0 {
            params.first_layer_speed_mm_s.max(10.0)
        } else {
            params.external_perimeter_speed_mm_s.max(15.0)
        };
        let print_f = speed * 60.0;

        emit_layer_accel(&mut out, params, layer);

        let fan = (params.fan_pct(layer).clamp(0.0, 100.0) * 2.55).round() as u8;
        if last_fan != Some(fan) {
            let _ = writeln!(out, "M106 S{fan}");
            last_fan = Some(fan);
        }

        if layer < base_layers {
            let _ = writeln!(out, "; LAYER:{layer} Z={z:.3} BASE");
            let _ = writeln!(out, "G0 Z{z:.3} F{z_f:.0}");
            emit_chamfered_base(
                &mut out, cx, cy, 36.0, 16.0, width, e_per_mm, print_f, travel_f,
            );
            continue;
        }

        let rel = layer - base_layers;
        let zone = (rel / layers_per_zone).min(ZONES - 1);
        let z_layer = rel % layers_per_zone;
        let temp = temps[zone];
        let _ = writeln!(
            out,
            "; LAYER:{layer} Z={z:.3} ZONE={} TEMP={temp:.0}C",
            zone + 1
        );

        if z_layer == 0 {
            let _ = writeln!(out, "; QUICK_TUNE_ZONE={} TEMP={temp:.0}C", zone + 1);
            let _ = writeln!(out, "M104 S{temp:.0}");
        }

        let _ = writeln!(out, "G0 Z{z:.3} F{z_f:.0}");

        let rib_active =
            z_layer >= 2 && (z_layer - 2).is_multiple_of(2) && ((z_layer - 2) / 2) <= zone;

        emit_post(
            &mut out,
            cx - 16.0,
            cx - 8.0,
            cy - 4.0,
            cy + 4.0,
            width,
            e_per_mm,
            print_f,
            travel_f,
            rib_active,
        );

        if retract_mm > 0.0 {
            let _ = writeln!(out, "G1 E-{retract_mm:.3} F{retract_f:.0}");
        }
        let _ = writeln!(out, "G0 X{:.3} Y{:.3} F{travel_f:.0}", cx + 8.0, cy - 4.0);
        if retract_mm > 0.0 {
            let _ = writeln!(out, "G1 E{retract_mm:.3} F{retract_f:.0}");
        }

        emit_post(
            &mut out,
            cx + 8.0,
            cx + 16.0,
            cy - 4.0,
            cy + 4.0,
            width,
            e_per_mm,
            print_f,
            travel_f,
            false,
        );

        if z_layer + 2 >= layers_per_zone {
            let bridge_target = if params.bridge_fan_pct > 0.0 {
                params.fan_pct(layer).max(params.bridge_fan_pct.min(50.0))
            } else {
                0.0
            };
            let bridge_fan = (bridge_target.clamp(0.0, 100.0) * 2.55).round() as u8;
            if last_fan != Some(bridge_fan) {
                let _ = writeln!(out, "M106 S{bridge_fan}");
                last_fan = Some(bridge_fan);
            }
            // The same value as min(30).max(15) for every input: a NaN speed stays at
            // the top of the band, so a feedrate can never print as "NaN".
            let bridge_speed = if speed.is_nan() {
                30.0
            } else {
                speed.clamp(15.0, 30.0)
            };
            let bridge_f = bridge_speed * 60.0;
            for line_i in 0..6 {
                let y = cy - 2.5 + line_i as f64;
                let (x0, x1) = if line_i % 2 == 0 {
                    (cx - 8.0, cx + 8.0)
                } else {
                    (cx + 8.0, cx - 8.0)
                };
                if retract_mm > 0.0 {
                    let _ = writeln!(out, "G1 E-{retract_mm:.3} F{retract_f:.0}");
                }
                let _ = writeln!(out, "G0 X{x0:.3} Y{y:.3} F{travel_f:.0}");
                if retract_mm > 0.0 {
                    let _ = writeln!(out, "G1 E{retract_mm:.3} F{retract_f:.0}");
                }
                let e = (x1 - x0).abs() * e_per_mm;
                let _ = writeln!(out, "G1 X{x1:.3} Y{y:.3} E{e:.5} F{bridge_f:.0}");
            }
        }

        if retract_mm > 0.0 {
            let _ = writeln!(out, "G1 E-{retract_mm:.3} F{retract_f:.0}");
        }
        let _ = writeln!(out, "G0 X{:.3} Y{:.3} F{travel_f:.0}", cx - 16.0, cy - 4.0);
        if retract_mm > 0.0 {
            let _ = writeln!(out, "G1 E{retract_mm:.3} F{retract_f:.0}");
        }
    }

    write_footer(&mut out, params, total_height_mm);
    CalibrationOutput {
        gcode: out,
        layers: total_layers,
        total_height_mm,
        steps: ZONES,
    }
}

/// Generate Pass 2: 5-zone retraction & wipe stringing comb locked to the winning temp.
pub fn generate_retract_test(
    params: &CalibrationParams,
    nozzle_temp_c: f64,
    start_retract_mm: f64,
    step_retract_mm: f64,
    retract_speed_mm_s: f64,
    start_wipe_mm: f64,
    step_wipe_mm: f64,
) -> CalibrationOutput {
    let retracts: Vec<f64> = (0..ZONES)
        .map(|i| (start_retract_mm + step_retract_mm * i as f64).clamp(0.0, 8.0))
        .collect();
    let wipes: Vec<f64> = (0..ZONES)
        .map(|i| (start_wipe_mm + step_wipe_mm * i as f64).clamp(0.0, 6.0))
        .collect();

    let lh = params.layer_height_mm.clamp(0.05, 0.4);
    let first_h = params.first_layer_height_mm.clamp(0.05, 0.4);
    let lw = params.line_width_mm.clamp(0.2, 1.0);
    let fil_area = std::f64::consts::PI * (params.filament_diameter_mm * 0.5).powi(2);

    let zone_h = 3.0_f64;
    let base_layers = (0.6 / lh).round().max(2.0) as usize;
    let layers_per_zone = (zone_h / lh).round().max(10.0) as usize;
    let total_layers = base_layers + ZONES * layers_per_zone;
    let total_height_mm = first_h + (total_layers.saturating_sub(1)) as f64 * lh;

    let mut out = String::with_capacity(48 * 1024);
    write_header(
        &mut out,
        params,
        "Quick Filament Tune - Pass 2 (Retract & Wipe)",
        nozzle_temp_c,
        total_height_mm,
        &retracts,
        "mm",
    );

    let travel_f = params.travel_speed_mm_s.max(30.0) * 60.0;
    let z_f = params.max_z_speed_mm_s.clamp(2.0, 40.0) * 60.0;
    let retract_f = retract_speed_mm_s.clamp(10.0, 80.0) * 60.0;
    let mut last_fan: Option<u8> = None;

    let cx = params.center_x;
    let cy = params.center_y;

    for layer in 0..total_layers {
        let z = first_h + layer as f64 * lh;
        let height = if layer == 0 { first_h } else { lh };
        let width = if layer == 0 {
            params.first_layer_line_width_mm.clamp(0.2, 1.2)
        } else {
            lw
        };
        let layer_flow = if layer == 0 {
            params.flow_ratio * params.first_layer_flow_ratio
        } else {
            params.flow_ratio
        };
        let e_per_mm = ((height * width) / fil_area) * layer_flow;
        let speed = if layer == 0 {
            params.first_layer_speed_mm_s.max(10.0)
        } else {
            params.external_perimeter_speed_mm_s.max(15.0)
        };
        let print_f = speed * 60.0;

        emit_layer_accel(&mut out, params, layer);

        let fan = (params.fan_pct(layer).clamp(0.0, 100.0) * 2.55).round() as u8;
        if last_fan != Some(fan) {
            let _ = writeln!(out, "M106 S{fan}");
            last_fan = Some(fan);
        }

        if layer < base_layers {
            let _ = writeln!(out, "; LAYER:{layer} Z={z:.3} BASE");
            let _ = writeln!(out, "G0 Z{z:.3} F{z_f:.0}");
            emit_chamfered_base(
                &mut out, cx, cy, 32.0, 12.0, width, e_per_mm, print_f, travel_f,
            );
            continue;
        }

        let rel = layer - base_layers;
        let zone = (rel / layers_per_zone).min(ZONES - 1);
        let z_layer = rel % layers_per_zone;
        let retract = retracts[zone];
        let wipe = wipes[zone];
        let _ = writeln!(
            out,
            "; LAYER:{layer} Z={z:.3} ZONE={} RETRACT={retract:.2}mm WIPE={wipe:.2}mm",
            zone + 1
        );

        if z_layer == 0 {
            let _ = writeln!(
                out,
                "; QUICK_TUNE_ZONE={} RETRACT={retract:.2}mm WIPE={wipe:.2}mm",
                zone + 1
            );
        }

        let _ = writeln!(out, "G0 Z{z:.3} F{z_f:.0}");

        let rib_active =
            z_layer >= 1 && (z_layer - 1).is_multiple_of(2) && ((z_layer - 1) / 2) <= zone;

        emit_post(
            &mut out,
            cx - 14.0,
            cx - 8.0,
            cy - 3.0,
            cy + 3.0,
            width,
            e_per_mm,
            print_f,
            travel_f,
            rib_active,
        );

        if retract > 0.0 {
            let _ = writeln!(out, "G1 E-{retract:.3} F{retract_f:.0}");
        }
        if wipe > 0.0 {
            let wipe_x = (cx - 14.0 + wipe.min(5.0)).min(cx - 8.5);
            let _ = writeln!(
                out,
                "G1 X{wipe_x:.3} Y{:.3} F{retract_f:.0} ; wipe",
                cy - 3.0
            );
        }
        let _ = writeln!(out, "G0 X{:.3} Y{:.3} F{travel_f:.0}", cx + 8.0, cy - 3.0);
        if retract > 0.0 {
            let _ = writeln!(out, "G1 E{retract:.3} F{retract_f:.0}");
        }

        emit_post(
            &mut out,
            cx + 8.0,
            cx + 14.0,
            cy - 3.0,
            cy + 3.0,
            width,
            e_per_mm,
            print_f,
            travel_f,
            false,
        );

        if retract > 0.0 {
            let _ = writeln!(out, "G1 E-{retract:.3} F{retract_f:.0}");
        }
        if wipe > 0.0 {
            let wipe_x = (cx + 8.0 + wipe.min(5.0)).min(cx + 13.5);
            let _ = writeln!(
                out,
                "G1 X{wipe_x:.3} Y{:.3} F{retract_f:.0} ; wipe",
                cy - 3.0
            );
        }
        let _ = writeln!(out, "G0 X{:.3} Y{:.3} F{travel_f:.0}", cx - 14.0, cy - 3.0);
        if retract > 0.0 {
            let _ = writeln!(out, "G1 E{retract:.3} F{retract_f:.0}");
        }
    }

    write_footer(&mut out, params, total_height_mm);
    CalibrationOutput {
        gcode: out,
        layers: total_layers,
        total_height_mm,
        steps: ZONES,
    }
}

fn emit_layer_accel(out: &mut String, params: &CalibrationParams, layer: usize) {
    if layer == 0 {
        let l0_accel = params.first_layer_accel_mm_s2.clamp(50.0, 5000.0);
        match params.firmware {
            crate::config::Firmware::Klipper => {
                let _ = writeln!(out, "SET_VELOCITY_LIMIT ACCEL={l0_accel:.0}");
            }
            crate::config::Firmware::Marlin => {
                let _ = writeln!(out, "M204 P{l0_accel:.0}");
            }
        }
    } else if layer == 1 {
        let normal_accel = params.max_accel_mm_s2.clamp(50.0, 50000.0);
        match params.firmware {
            crate::config::Firmware::Klipper => {
                let _ = writeln!(out, "SET_VELOCITY_LIMIT ACCEL={normal_accel:.0}");
            }
            crate::config::Firmware::Marlin => {
                let _ = writeln!(out, "M204 P{normal_accel:.0}");
            }
        }
    }
}

fn write_header(
    out: &mut String,
    params: &CalibrationParams,
    title: &str,
    initial_temp: f64,
    total_height_mm: f64,
    values: &[f64],
    unit: &str,
) {
    let safe_z = (total_height_mm + 10.0).min(params.max_z_mm);
    let _ = writeln!(out, "; SliceBear {title}");
    let _ = writeln!(
        out,
        "; machine={} material={}",
        params.machine_name, params.material_name
    );
    for (i, v) in values.iter().enumerate() {
        let _ = writeln!(out, "; Zone {} ({} ribs): {:.2} {unit}", i + 1, i + 1, v);
    }
    let _ = writeln!(out, "G21 ; mm");
    let _ = writeln!(out, "G90 ; absolute positioning");
    let _ = writeln!(out, "M83 ; relative extrusion");
    let tpl = [
        ("bed_temp", format!("{:.0}", params.bed_temp_c)),
        ("nozzle_temp", format!("{:.0}", initial_temp)),
        ("safe_z", format!("{safe_z:.3}")),
        ("machine", params.machine_name.clone()),
        ("material", params.material_name.clone()),
    ];
    let start = render_template(&params.start_gcode, &tpl);
    if start.trim().is_empty() {
        let _ = writeln!(out, "M140 S{:.0}", params.bed_temp_c);
        let _ = writeln!(out, "M104 S{:.0}", initial_temp);
        let _ = writeln!(out, "G28");
    } else {
        out.push_str(start.trim_end());
        out.push(10 as char);
    }
    let _ = writeln!(out, "M83");
    let _ = writeln!(out, "M190 S{:.0}", params.bed_temp_c);
    let _ = writeln!(out, "M109 S{:.0}", initial_temp);
    crate::calibration::emit_enclosure_start(out, params);
}

fn write_footer(out: &mut String, params: &CalibrationParams, total_height_mm: f64) {
    crate::calibration::emit_enclosure_end(out, params);
    let safe_z = (total_height_mm + 10.0).min(params.max_z_mm);
    let tpl = [
        ("bed_temp", format!("{:.0}", params.bed_temp_c)),
        ("nozzle_temp", format!("{:.0}", params.nozzle_temp_c)),
        ("safe_z", format!("{safe_z:.3}")),
        ("machine", params.machine_name.clone()),
        ("material", params.material_name.clone()),
    ];
    let end = render_template(&params.end_gcode, &tpl);
    if end.trim().is_empty() {
        let _ = writeln!(out, "M107");
        let _ = writeln!(out, "M104 S0");
        let _ = writeln!(out, "M140 S0");
        let _ = writeln!(out, "G0 Z{safe_z:.3}");
    } else {
        out.push_str(end.trim_end());
        out.push(10 as char);
    }
}

#[allow(clippy::too_many_arguments)]
fn emit_chamfered_base(
    out: &mut String,
    cx: f64,
    cy: f64,
    w: f64,
    d: f64,
    lw: f64,
    e_per_mm: f64,
    print_f: f64,
    travel_f: f64,
) {
    let x0 = cx - w * 0.5;
    let x1 = cx + w * 0.5;
    let y0 = cy - d * 0.5;
    let y1 = cy + d * 0.5;
    let ch = 3.0;
    let pts = [
        [x0 + ch, y0],
        [x1, y0],
        [x1, y1],
        [x0, y1],
        [x0, y0 + ch],
        [x0 + ch, y0],
    ];
    emit_poly(out, &pts, e_per_mm, print_f, travel_f);

    let mut y = y0 + lw;
    let mut flip = false;
    while y < y1 - lw * 0.5 {
        let left_x = if y < y0 + ch {
            x0 + (y0 + ch - y) + lw
        } else {
            x0 + lw
        };
        let right_x = x1 - lw;
        if right_x > left_x {
            let (ax, bx) = if flip {
                (right_x, left_x)
            } else {
                (left_x, right_x)
            };
            let _ = writeln!(out, "G0 X{ax:.3} Y{y:.3} F{travel_f:.0}");
            let e = (bx - ax).abs() * e_per_mm;
            let _ = writeln!(out, "G1 X{bx:.3} Y{y:.3} E{e:.5} F{print_f:.0}");
            flip = !flip;
        }
        y += lw * 1.1;
    }
}

#[allow(clippy::too_many_arguments)]
fn emit_post(
    out: &mut String,
    x0: f64,
    x1: f64,
    y0: f64,
    y1: f64,
    lw: f64,
    e_per_mm: f64,
    print_f: f64,
    travel_f: f64,
    tactile_rib: bool,
) {
    let left_x = if tactile_rib { x0 - 1.2 } else { x0 };
    let outer = [[left_x, y0], [x1, y0], [x1, y1], [left_x, y1], [left_x, y0]];
    emit_poly(out, &outer, e_per_mm, print_f, travel_f);

    let ix0 = x0 + lw;
    let ix1 = x1 - lw;
    let iy0 = y0 + lw;
    let iy1 = y1 - lw;
    if ix1 > ix0 && iy1 > iy0 {
        let inner = [[ix0, iy0], [ix1, iy0], [ix1, iy1], [ix0, iy1], [ix0, iy0]];
        emit_poly(out, &inner, e_per_mm, print_f, travel_f);
    }
}

fn emit_poly(out: &mut String, pts: &[[f64; 2]], e_per_mm: f64, print_f: f64, travel_f: f64) {
    let _ = writeln!(out, "G0 X{:.3} Y{:.3} F{travel_f:.0}", pts[0][0], pts[0][1]);
    for seg in pts.windows(2) {
        let dist = (seg[1][0] - seg[0][0]).hypot(seg[1][1] - seg[0][1]);
        let e = dist * e_per_mm;
        let _ = writeln!(
            out,
            "G1 X{:.3} Y{:.3} E{e:.5} F{print_f:.0}",
            seg[1][0], seg[1][1]
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quick_tune_temp_generates_five_zones_and_tactile_ribs() {
        let params = CalibrationParams::default();
        let out = generate_temp_test(&params, 225.0, 5.0, 0.8, 40.0);
        assert_eq!(out.steps, 5);
        assert!(out.gcode.contains("QUICK_TUNE_ZONE=1 TEMP=225C"));
        assert!(out.gcode.contains("QUICK_TUNE_ZONE=5 TEMP=245C"));
        assert!(out.gcode.contains("Zone 5 (5 ribs): 245.00 C"));
        assert!(out.total_height_mm > 24.0 && out.total_height_mm < 27.0);
    }

    #[test]
    fn quick_tune_retract_sweeps_retract_and_wipe() {
        let params = CalibrationParams::default();
        let out = generate_retract_test(&params, 235.0, 0.4, 0.3, 40.0, 0.0, 1.0);
        assert_eq!(out.steps, 5);
        assert!(out
            .gcode
            .contains("QUICK_TUNE_ZONE=1 RETRACT=0.40mm WIPE=0.00mm"));
        assert!(out
            .gcode
            .contains("QUICK_TUNE_ZONE=5 RETRACT=1.60mm WIPE=4.00mm"));
        assert!(out.gcode.contains("; wipe"));
        assert!(out.total_height_mm > 14.0 && out.total_height_mm < 17.0);
    }

    #[test]
    fn quick_tune_caps_first_layer_accel_and_supports_bowden_and_petg_fan() {
        let params = CalibrationParams {
            first_layer_accel_mm_s2: 500.0,
            max_accel_mm_s2: 3000.0,
            bridge_fan_pct: 0.0,
            fan_min_pct: 0.0,
            fan_max_pct: 0.0,
            ..CalibrationParams::default()
        };
        let temp_out = generate_temp_test(&params, 230.0, 5.0, 0.8, 35.0);
        assert!(temp_out.gcode.contains("SET_VELOCITY_LIMIT ACCEL=500"));
        assert!(temp_out.gcode.contains("SET_VELOCITY_LIMIT ACCEL=3000"));
        assert!(!temp_out.gcode.contains("M106 S127"));

        let retract_out = generate_retract_test(&params, 210.0, 2.5, 1.0, 45.0, 0.0, 0.5);
        assert!(retract_out
            .gcode
            .contains("QUICK_TUNE_ZONE=5 RETRACT=6.50mm WIPE=2.00mm"));
    }
}
