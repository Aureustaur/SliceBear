//! Moonraker live query and offline Klipper `printer.cfg` parser.

use std::collections::HashMap;
use std::time::Duration;

use serde_json::Value;

use super::FirmwareSnapshot;
use crate::error::{Error, Result};

/// Query a live Moonraker instance for Klipper's active `configfile.settings`.
pub fn fetch_moonraker(base_url: &str, api_key: Option<&str>) -> Result<FirmwareSnapshot> {
    let url = format!(
        "{}/printer/objects/query?configfile",
        base_url.trim_end_matches('/')
    );
    let agent = ureq::AgentBuilder::new()
        .redirects(0)
        .timeout_connect(Duration::from_secs(10))
        .timeout_read(Duration::from_secs(15))
        .build();
    let mut req = agent.get(&url);
    if let Some(key) = api_key {
        req = req.set("X-Api-Key", key);
    }
    let resp = req
        .call()
        .map_err(|e| Error::Dispatch(format!("moonraker query failed ({url}): {e}")))?;
    let body = resp
        .into_string()
        .map_err(|e| Error::Dispatch(format!("moonraker response read failed: {e}")))?;
    parse_moonraker_configfile(&body)
}

/// Parse the JSON returned by `/printer/objects/query?configfile`.
pub fn parse_moonraker_configfile(json: &str) -> Result<FirmwareSnapshot> {
    let root: Value = serde_json::from_str(json)
        .map_err(|e| Error::Dispatch(format!("invalid moonraker configfile json: {e}")))?;
    let settings = root
        .pointer("/result/status/configfile/settings")
        .ok_or_else(|| {
            Error::Dispatch(
                "missing result.status.configfile.settings in moonraker response".into(),
            )
        })?;

    let mut snap = FirmwareSnapshot {
        firmware: "klipper".into(),
        ..Default::default()
    };

    if let Some(p) = settings.get("printer") {
        snap.kinematics = jstr(p, "kinematics");
        snap.max_velocity_mm_s = jf64(p, "max_velocity");
        snap.max_accel_mm_s2 = jf64(p, "max_accel");
        snap.max_z_velocity_mm_s = jf64(p, "max_z_velocity");
        snap.max_z_accel_mm_s2 = jf64(p, "max_z_accel");
        snap.square_corner_velocity_mm_s = jf64(p, "square_corner_velocity");
        snap.delta_radius_mm = jf64(p, "delta_radius");
        snap.print_radius_mm = jf64(p, "print_radius");
    }
    if let Some(e) = settings.get("extruder") {
        snap.nozzle_diameter_mm = jf64(e, "nozzle_diameter");
        snap.filament_diameter_mm = jf64(e, "filament_diameter");
        snap.pressure_advance = jf64(e, "pressure_advance");
        snap.extruder_max_temp_c = jf64(e, "max_temp");
    }
    if let Some(b) = settings.get("heater_bed") {
        snap.bed_max_temp_c = jf64(b, "max_temp");
    }
    if let Some(sp) = settings.get("gcode_macro start_print") {
        if let Some(gcode) = jstr(sp, "gcode") {
            snap.start_print_meshes_bed = gcode.to_ascii_lowercase().contains("bed_mesh_calibrate");
        }
    }
    if let Some(r) = settings.get("firmware_retraction") {
        snap.retract_length_mm = jf64(r, "retract_length");
        snap.retract_speed_mm_s = jf64(r, "retract_speed");
        snap.unretract_speed_mm_s = jf64(r, "unretract_speed");
    }
    if let Some(s) = settings.get("input_shaper") {
        snap.input_shaper_type_x = jstr(s, "shaper_type_x").or_else(|| jstr(s, "shaper_type"));
        snap.input_shaper_freq_x = jf64(s, "shaper_freq_x");
        snap.input_shaper_type_y = jstr(s, "shaper_type_y").or_else(|| jstr(s, "shaper_type"));
        snap.input_shaper_freq_y = jf64(s, "shaper_freq_y");
    }
    snap.accelerometer = settings
        .get("resonance_tester")
        .and_then(|r| jstr(r, "accel_chip"))
        .or_else(|| {
            settings.as_object()?.keys().find_map(|k| {
                let lower = k.to_ascii_lowercase();
                if lower == "lis2dw"
                    || lower.starts_with("lis2dw ")
                    || lower == "adxl345"
                    || lower.starts_with("adxl345 ")
                    || lower == "mpu9250"
                    || lower.starts_with("mpu9250 ")
                {
                    Some(k.clone())
                } else {
                    None
                }
            })
        });
    Ok(snap)
}

/// Parse an offline Klipper `printer.cfg` file into a `FirmwareSnapshot`.
pub fn parse_printer_cfg(cfg: &str) -> FirmwareSnapshot {
    let mut sections: HashMap<String, HashMap<String, String>> = HashMap::new();
    let mut current = String::new();

    for raw in cfg.lines() {
        // Klipper SAVE_CONFIG blocks live under `#*#` comment prefixes and override
        // earlier defaults in the same file.
        let unprefixed = raw.trim_start();
        let unprefixed = unprefixed.strip_prefix("#*#").unwrap_or(unprefixed);
        let line = unprefixed
            .split('#')
            .next()
            .unwrap_or("")
            .split(';')
            .next()
            .unwrap_or("")
            .trim();
        if line.is_empty() {
            continue;
        }
        if line.starts_with('[') && line.ends_with(']') {
            current = line[1..line.len() - 1].trim().to_ascii_lowercase();
            continue;
        }
        if current.is_empty() {
            continue;
        }
        if current == "gcode_macro start_print"
            && line.to_ascii_lowercase().contains("bed_mesh_calibrate")
        {
            sections
                .entry(current.clone())
                .or_default()
                .insert("_meshes_bed".to_string(), "true".to_string());
        }
        if let Some((k, v)) = line.split_once(':').or_else(|| line.split_once('=')) {
            sections
                .entry(current.clone())
                .or_default()
                .insert(k.trim().to_ascii_lowercase(), v.trim().to_string());
        }
    }

    let get_str = |sec: &str, key: &str| -> Option<String> { sections.get(sec)?.get(key).cloned() };
    let get_f64 =
        |sec: &str, key: &str| -> Option<f64> { sections.get(sec)?.get(key)?.parse::<f64>().ok() };

    let accelerometer = get_str("resonance_tester", "accel_chip").or_else(|| {
        sections.keys().find_map(|k| {
            if k == "lis2dw"
                || k.starts_with("lis2dw ")
                || k == "adxl345"
                || k.starts_with("adxl345 ")
                || k == "mpu9250"
                || k.starts_with("mpu9250 ")
            {
                Some(k.clone())
            } else {
                None
            }
        })
    });

    FirmwareSnapshot {
        firmware: "klipper".into(),
        kinematics: get_str("printer", "kinematics"),
        max_velocity_mm_s: get_f64("printer", "max_velocity"),
        max_accel_mm_s2: get_f64("printer", "max_accel"),
        max_z_velocity_mm_s: get_f64("printer", "max_z_velocity"),
        max_z_accel_mm_s2: get_f64("printer", "max_z_accel"),
        square_corner_velocity_mm_s: get_f64("printer", "square_corner_velocity"),
        nozzle_diameter_mm: get_f64("extruder", "nozzle_diameter"),
        filament_diameter_mm: get_f64("extruder", "filament_diameter"),
        pressure_advance: get_f64("extruder", "pressure_advance"),
        retract_length_mm: get_f64("firmware_retraction", "retract_length"),
        retract_speed_mm_s: get_f64("firmware_retraction", "retract_speed"),
        unretract_speed_mm_s: get_f64("firmware_retraction", "unretract_speed"),
        delta_radius_mm: get_f64("printer", "delta_radius"),
        print_radius_mm: get_f64("printer", "print_radius"),
        input_shaper_type_x: get_str("input_shaper", "shaper_type_x")
            .or_else(|| get_str("input_shaper", "shaper_type")),
        input_shaper_freq_x: get_f64("input_shaper", "shaper_freq_x"),
        input_shaper_type_y: get_str("input_shaper", "shaper_type_y")
            .or_else(|| get_str("input_shaper", "shaper_type")),
        input_shaper_freq_y: get_f64("input_shaper", "shaper_freq_y"),
        accelerometer,
        extruder_max_temp_c: get_f64("extruder", "max_temp"),
        bed_max_temp_c: get_f64("heater_bed", "max_temp"),
        start_print_meshes_bed: get_str("gcode_macro start_print", "_meshes_bed").is_some(),
    }
}

fn jstr(obj: &Value, key: &str) -> Option<String> {
    obj.get(key)?.as_str().map(|s| s.to_string())
}

fn jf64(obj: &Value, key: &str) -> Option<f64> {
    obj.get(key)?.as_f64()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_moonraker_configfile_json() {
        let json = r#"{
            "result": {
                "status": {
                    "configfile": {
                        "settings": {
                            "printer": {
                                "kinematics": "delta",
                                "max_velocity": 300.0,
                                "max_accel": 4500.0,
                                "print_radius": 130.0
                            },
                            "extruder": {
                                "nozzle_diameter": 0.4,
                                "filament_diameter": 1.75,
                                "pressure_advance": 0.045
                            },
                            "firmware_retraction": {
                                "retract_length": 1.2,
                                "retract_speed": 35.0
                            },
                            "input_shaper": {
                                "shaper_type_x": "mzv",
                                "shaper_freq_x": 48.2,
                                "shaper_type_y": "ei",
                                "shaper_freq_y": 51.4
                            }
                        }
                    }
                }
            }
        }"#;
        let snap = parse_moonraker_configfile(json).unwrap();
        assert_eq!(snap.firmware, "klipper");
        assert_eq!(snap.kinematics.as_deref(), Some("delta"));
        assert_eq!(snap.max_accel_mm_s2, Some(4500.0));
        assert_eq!(snap.print_radius_mm, Some(130.0));
        assert_eq!(snap.pressure_advance, Some(0.045));
        assert_eq!(snap.retract_length_mm, Some(1.2));
        assert_eq!(snap.input_shaper_type_x.as_deref(), Some("mzv"));
        assert_eq!(snap.input_shaper_freq_y, Some(51.4));
    }

    #[test]
    fn parses_offline_printer_cfg() {
        let cfg = r#"
[printer]
kinematics: delta
max_velocity: 300 # mm/s
max_accel = 4000
print_radius: 130

[extruder]
nozzle_diameter: 0.400
pressure_advance: 0.04

[firmware_retraction]
retract_length: 1.2
retract_speed: 35
"#;
        let snap = parse_printer_cfg(cfg);
        assert_eq!(snap.kinematics.as_deref(), Some("delta"));
        assert_eq!(snap.max_velocity_mm_s, Some(300.0));
        assert_eq!(snap.max_accel_mm_s2, Some(4000.0));
        assert_eq!(snap.nozzle_diameter_mm, Some(0.4));
        assert_eq!(snap.retract_length_mm, Some(1.2));
    }

    #[test]
    fn extracts_temp_limits_and_start_print_bed_mesh() {
        let json = r#"{
            "result": {
                "status": {
                    "configfile": {
                        "settings": {
                            "extruder": { "max_temp": 270.0 },
                            "heater_bed": { "max_temp": 130.0 },
                            "gcode_macro start_print": {
                                "gcode": "G28\nBED_MESH_CALIBRATE METHOD=rapid_scan\n"
                            }
                        }
                    }
                }
            }
        }"#;
        let snap = parse_moonraker_configfile(json).unwrap();
        assert_eq!(snap.extruder_max_temp_c, Some(270.0));
        assert_eq!(snap.bed_max_temp_c, Some(130.0));
        assert!(snap.start_print_meshes_bed);

        let cfg = r#"
[gcode_macro START_PRINT]
gcode:
    G28
    BED_MESH_CALIBRATE METHOD=rapid_scan

[extruder]
max_temp: 270

[heater_bed]
max_temp: 130
"#;
        let snap_cfg = parse_printer_cfg(cfg);
        assert_eq!(snap_cfg.extruder_max_temp_c, Some(270.0));
        assert_eq!(snap_cfg.bed_max_temp_c, Some(130.0));
        assert!(snap_cfg.start_print_meshes_bed);
    }

    #[test]
    fn parses_save_config_input_shaper_and_accelerometer() {
        let cfg = r#"
[lis2dw]
cs_pin: EBBCan:PB1

[resonance_tester]
accel_chip: lis2dw

#*# <---------------------- SAVE_CONFIG ---------------------->
#*# [input_shaper]
#*# shaper_type_x = 2hump_ei
#*# shaper_freq_x = 39.6
#*# shaper_type_y = 2hump_ei
#*# shaper_freq_y = 39.2
"#;
        let snap = parse_printer_cfg(cfg);
        assert_eq!(snap.accelerometer.as_deref(), Some("lis2dw"));
        assert_eq!(snap.input_shaper_type_x.as_deref(), Some("2hump_ei"));
        assert_eq!(snap.input_shaper_freq_x, Some(39.6));
        assert_eq!(snap.input_shaper_type_y.as_deref(), Some("2hump_ei"));
        assert_eq!(snap.input_shaper_freq_y, Some(39.2));

        let bearpole_cfg = include_str!("../../../../reference/printer_updated-v2.cfg");
        let bp = parse_printer_cfg(bearpole_cfg);
        assert_eq!(bp.accelerometer.as_deref(), Some("lis2dw"));
        assert_eq!(bp.input_shaper_type_x.as_deref(), Some("2hump_ei"));
        assert_eq!(bp.input_shaper_freq_x, Some(39.6));
        assert_eq!(bp.input_shaper_type_y.as_deref(), Some("2hump_ei"));
        assert_eq!(bp.input_shaper_freq_y, Some(39.2));
    }
}
