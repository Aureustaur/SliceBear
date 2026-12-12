//! Klipper `printer.cfg` (including `#*# SAVE_CONFIG`) and Moonraker `moonraker.conf` parser.

use slicebear_core::config::{Firmware, Kinematics};

use crate::model::{
    is_secret_key, parse_bool_flag, parse_first_number, ImportWarning, ParsedInputs,
    RawKlipperHardware, RawMachine, RawMoonraker, SourceFormat,
};
use crate::parsers::ini::parse_ini;

pub fn parse_klipper_cfg(text: &str, source_label: &str, out: &mut ParsedInputs) {
    let doc = parse_ini(text, true, true);
    let mut hw = out.klipper.take().unwrap_or_else(|| RawKlipperHardware {
        source_name: source_label.to_string(),
        ..Default::default()
    });

    for sec in &doc.sections {
        if sec.name == "printer" {
            if let Some(kin) = sec
                .entries
                .get("kinematics")
                .map(|s| s.to_ascii_lowercase())
            {
                if kin.contains("delta") {
                    hw.kinematics = Some(Kinematics::Delta);
                } else {
                    hw.kinematics = Some(Kinematics::Cartesian);
                }
            }
            if let Some(v) = sec
                .entries
                .get("max_velocity")
                .and_then(|s| parse_first_number(s))
            {
                hw.max_velocity_mm_s = Some(v);
            }
            if let Some(v) = sec
                .entries
                .get("max_z_velocity")
                .and_then(|s| parse_first_number(s))
            {
                hw.max_z_velocity_mm_s = Some(v);
            }
            if let Some(v) = sec
                .entries
                .get("max_accel")
                .and_then(|s| parse_first_number(s))
            {
                hw.max_accel_mm_s2 = Some(v);
            }
            if let Some(v) = sec
                .entries
                .get("delta_radius")
                .and_then(|s| parse_first_number(s))
            {
                hw.delta_radius_mm = Some(v);
            }
        } else if sec.name == "stepper_a" {
            if let Some(v) = sec.entries.get("angle").and_then(|s| parse_first_number(s)) {
                hw.towers.a_angle_deg = Some(v);
            }
            if let Some(v) = sec
                .entries
                .get("position_endstop")
                .and_then(|s| parse_first_number(s))
            {
                hw.towers.a_position_endstop_mm = Some(v);
            }
            if let Some(v) = sec
                .entries
                .get("arm_length")
                .and_then(|s| parse_first_number(s))
            {
                hw.towers.a_arm_length_mm = Some(v);
                hw.arm_length_mm = Some(v);
            }
        } else if sec.name == "stepper_b" {
            if let Some(v) = sec.entries.get("angle").and_then(|s| parse_first_number(s)) {
                hw.towers.b_angle_deg = Some(v);
            }
            if let Some(v) = sec
                .entries
                .get("position_endstop")
                .and_then(|s| parse_first_number(s))
            {
                hw.towers.b_position_endstop_mm = Some(v);
            }
            if let Some(v) = sec
                .entries
                .get("arm_length")
                .and_then(|s| parse_first_number(s))
            {
                hw.towers.b_arm_length_mm = Some(v);
                hw.arm_length_mm = hw.arm_length_mm.or(Some(v));
            }
        } else if sec.name == "stepper_c" {
            if let Some(v) = sec.entries.get("angle").and_then(|s| parse_first_number(s)) {
                hw.towers.c_angle_deg = Some(v);
            }
            if let Some(v) = sec
                .entries
                .get("position_endstop")
                .and_then(|s| parse_first_number(s))
            {
                hw.towers.c_position_endstop_mm = Some(v);
            }
            if let Some(v) = sec
                .entries
                .get("arm_length")
                .and_then(|s| parse_first_number(s))
            {
                hw.towers.c_arm_length_mm = Some(v);
                hw.arm_length_mm = hw.arm_length_mm.or(Some(v));
            }
        } else if sec.name == "extruder" {
            if let Some(v) = sec
                .entries
                .get("nozzle_diameter")
                .and_then(|s| parse_first_number(s))
            {
                hw.nozzle_diameter_mm = Some(v);
            }
            if let Some(v) = sec
                .entries
                .get("filament_diameter")
                .and_then(|s| parse_first_number(s))
            {
                hw.filament_diameter_mm = Some(v);
            }
        } else if sec.name == "firmware_retraction" {
            if let Some(v) = sec
                .entries
                .get("retract_length")
                .and_then(|s| parse_first_number(s))
            {
                hw.firmware_retract_mm = Some(v);
            }
            if let Some(v) = sec
                .entries
                .get("retract_speed")
                .and_then(|s| parse_first_number(s))
            {
                hw.firmware_retract_speed_mm_s = Some(v);
            }
        } else if sec.name == "gcode_macro START_PRINT" {
            hw.has_start_print_macro = true;
        } else if sec.name == "gcode_macro AUTO_SHUTDOWN" {
            hw.has_auto_shutdown_macro = true;
        } else if sec.name.contains("SYNC_CPAP_ESC") || sec.name.contains("cpap") {
            // Detect CPAP servo bounds (e.g., min_angle = 21.6, max_angle = 72.0 of 180)
            if let Some(gcode) = sec.entries.get("gcode") {
                extract_cpap_from_macro(gcode, &mut hw);
            }
        }
    }

    out.klipper = Some(hw);
}

fn extract_cpap_from_macro(gcode: &str, hw: &mut RawKlipperHardware) {
    // Look for `min_angle = 21.6` / `max_angle = 72.0` or `12.0`..`40.0` percentages
    let mut min_angle = None;
    let mut max_angle = None;
    let mut max_servo_angle = 180.0_f64;

    for line in gcode.lines() {
        let lower = line.to_ascii_lowercase();
        if let Some(rhs) = lower.split('=').nth(1) {
            let num = rhs.split_whitespace().next().and_then(|t| {
                t.trim_matches(|c: char| !c.is_ascii_digit() && c != '.')
                    .parse::<f64>()
                    .ok()
            });
            if lower.contains("min_angle") {
                min_angle = num;
            } else if lower.contains("max_angle") {
                max_angle = num;
            } else if lower.contains("maximum_servo_angle") {
                if let Some(v) = num {
                    max_servo_angle = v;
                }
            }
        }
    }

    if let (Some(lo), Some(hi)) = (min_angle, max_angle) {
        if max_servo_angle > 0.0 && hi > lo {
            hw.cpap_min_spin_pct = Some(((lo / max_servo_angle) * 1000.0).round() / 10.0);
            hw.cpap_max_power_pct = Some(((hi / max_servo_angle) * 1000.0).round() / 10.0);
        }
    }
}

pub fn parse_moonraker_conf(text: &str, source_label: &str, out: &mut ParsedInputs) {
    let doc = parse_ini(text, true, false);
    let mut mr = out.moonraker.take().unwrap_or_else(|| RawMoonraker {
        source_name: source_label.to_string(),
        ..Default::default()
    });

    for sec in &doc.sections {
        for (k, v) in &sec.entries {
            if is_secret_key(k) && !v.trim().is_empty() {
                mr.saw_secret_key = true;
            }
        }
        if sec.name == "server" {
            let port = sec
                .entries
                .get("port")
                .and_then(|s| s.trim().parse::<u16>().ok());
            if let Some(port) = port {
                mr.port = Some(port);
            }
        } else if sec.name.starts_with("power ") {
            let wakes_on_job = sec
                .entries
                .get("on_when_job_queued")
                .and_then(|s| parse_bool_flag(s))
                == Some(true);
            if wakes_on_job {
                mr.wake_on_upload = true;
            }
        }
    }

    if mr.saw_secret_key {
        out.warnings.push(ImportWarning::info(
            source_label,
            "redacted Moonraker API key/secret; configure via environment variable instead",
        ));
    }

    out.moonraker = Some(mr);
}

/// Build a standalone `RawMachine` when the user imports only Klipper `printer.cfg` (+ optional `moonraker.conf`).
pub fn machine_from_klipper_only(hw: &RawKlipperHardware, mr: Option<&RawMoonraker>) -> RawMachine {
    let mut m = RawMachine {
        source_name: hw.source_name.clone(),
        source_format: Some(SourceFormat::Klipper),
        kinematics: hw.kinematics.or(Some(Kinematics::Cartesian)),
        firmware: Some(Firmware::Klipper),
        nozzle_diameter_mm: hw.nozzle_diameter_mm,
        filament_diameter_mm: hw.filament_diameter_mm,
        max_speed_xy_mm_s: hw.max_velocity_mm_s,
        max_speed_z_mm_s: hw.max_z_velocity_mm_s,
        max_accel_mm_s2: hw.max_accel_mm_s2,
        retract_length_mm: hw.firmware_retract_mm,
        retract_speed_mm_s: hw.firmware_retract_speed_mm_s,
        ..Default::default()
    };

    if hw.kinematics == Some(Kinematics::Delta) {
        m.bed_is_circular = true;
        if let Some(dr) = hw.delta_radius_mm {
            // Reasonable default bed radius slightly inside delta_radius
            m.bed_radius_mm = Some((dr * 0.85).round().max(50.0));
        }
        let endstops = [
            hw.towers.a_position_endstop_mm,
            hw.towers.b_position_endstop_mm,
            hw.towers.c_position_endstop_mm,
        ];
        if let [Some(a), Some(b), Some(c)] = endstops {
            m.max_z_mm = Some(a.min(b).min(c));
        }
    }

    if let Some(mr) = mr {
        m.network_protocol = Some("moonraker".to_string());
        m.network_port = mr.port;
        m.saw_secret_key = mr.saw_secret_key;
    }

    m
}
