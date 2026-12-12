//! Marlin `M503` settings dump parser.

use super::FirmwareSnapshot;

/// Parse the text output of a Marlin `M503` command into a `FirmwareSnapshot`.
pub fn parse_m503(output: &str) -> FirmwareSnapshot {
    let mut snap = FirmwareSnapshot {
        firmware: "marlin".into(),
        ..Default::default()
    };

    for raw in output.lines() {
        let line = raw
            .trim()
            .trim_start_matches("echo:")
            .trim();
        let line = line.split(';').next().unwrap_or("").trim();
        if line.is_empty() {
            continue;
        }
        let mut tokens = line.split_whitespace();
        let Some(cmd) = tokens.next() else {
            continue;
        };
        let params: Vec<&str> = tokens.collect();

        match cmd {
            // Maximum feedrates (mm/s): M203 X300.00 Y300.00 Z12.00 E50.00
            "M203" => {
                let x = param_f64(&params, 'X');
                let y = param_f64(&params, 'Y');
                snap.max_velocity_mm_s = min_opt(x, y);
                snap.max_z_velocity_mm_s = param_f64(&params, 'Z');
            }
            // Maximum acceleration (mm/s^2): M201 X3000.00 Y3000.00 Z100.00 E5000.00
            "M201" => {
                let x = param_f64(&params, 'X');
                let y = param_f64(&params, 'Y');
                if snap.max_accel_mm_s2.is_none() {
                    snap.max_accel_mm_s2 = min_opt(x, y);
                }
                snap.max_z_accel_mm_s2 = param_f64(&params, 'Z');
            }
            // Print/retract/travel acceleration: M204 P1500.00 R1500.00 T2000.00
            "M204" => {
                if let Some(p) = param_f64(&params, 'P') {
                    snap.max_accel_mm_s2 = Some(p);
                }
            }
            // Advanced: M205 B20000 S0.00 T0.00 J0.04 (or X8.00 Y8.00 jerk)
            "M205" => {
                if let Some(x) = param_f64(&params, 'X') {
                    let y = param_f64(&params, 'Y');
                    snap.square_corner_velocity_mm_s = min_opt(Some(x), y);
                }
            }
            // Firmware retraction: M207 S1.00 W13.00 F2100.00 Z0.20 (F is mm/min)
            "M207" => {
                snap.retract_length_mm = param_f64(&params, 'S');
                snap.retract_speed_mm_s = param_f64(&params, 'F').map(|f| f / 60.0);
            }
            // Firmware recover: M208 S0.00 W0.00 F1800.00 (F is mm/min)
            "M208" => {
                snap.unretract_speed_mm_s = param_f64(&params, 'F').map(|f| f / 60.0);
            }
            // Linear Advance: M900 K0.05
            "M900" => {
                snap.pressure_advance = param_f64(&params, 'K');
            }
            // Input Shaping: M593 X F42.5 D0.15
            "M593" => {
                let has_x = params.iter().any(|t| *t == "X");
                let has_y = params.iter().any(|t| *t == "Y");
                if let Some(freq) = param_f64(&params, 'F') {
                    if has_x || (!has_x && !has_y) {
                        snap.input_shaper_type_x = Some("zv".into());
                        snap.input_shaper_freq_x = Some(freq);
                    }
                    if has_y || (!has_x && !has_y) {
                        snap.input_shaper_type_y = Some("zv".into());
                        snap.input_shaper_freq_y = Some(freq);
                    }
                }
            }
            _ => {}
        }
    }

    snap
}

fn param_f64(params: &[&str], prefix: char) -> Option<f64> {
    params
        .iter()
        .find_map(|tok| tok.strip_prefix(prefix)?.parse::<f64>().ok())
}

fn min_opt(a: Option<f64>, b: Option<f64>) -> Option<f64> {
    match (a, b) {
        (Some(x), Some(y)) => Some(x.min(y)),
        (Some(x), None) | (None, Some(x)) => Some(x),
        (None, None) => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_marlin_m503_dump() {
        let dump = r#"
echo:  G21    ; Units in mm (mm)
echo:; Maximum feedrates (units/s):
echo:  M203 X300.00 Y250.00 Z12.00 E50.00
echo:; Maximum Acceleration (units/s2):
echo:  M201 X3000.00 Y2800.00 Z100.00 E5000.00
echo:; Acceleration (units/s2) (P<print-accel> R<retract-accel> T<travel-accel>):
echo:  M204 P1800.00 R2000.00 T2500.00
echo:; Advanced (B<min_segment_time_us> S<min_feedrate> T<min_travel_feedrate> X<max_x_jerk> Y<max_y_jerk>):
echo:  M205 B20000.00 S0.00 T0.00 X8.00 Y7.00 Z0.40 E5.00
echo:; Retract: S<length> F<units/m> Z<lift>
echo:  M207 S1.20 W13.00 F2100.00 Z0.20
echo:  M208 S0.00 W0.00 F1800.00
echo:; Linear Advance:
echo:  M900 K0.06
echo:; Input Shaping:
echo:  M593 X F44.2 D0.15
echo:  M593 Y F39.8 D0.15
"#;
        let snap = parse_m503(dump);
        assert_eq!(snap.firmware, "marlin");
        assert_eq!(snap.max_velocity_mm_s, Some(250.0));
        assert_eq!(snap.max_z_velocity_mm_s, Some(12.0));
        assert_eq!(snap.max_accel_mm_s2, Some(1800.0));
        assert_eq!(snap.max_z_accel_mm_s2, Some(100.0));
        assert_eq!(snap.square_corner_velocity_mm_s, Some(7.0));
        assert_eq!(snap.retract_length_mm, Some(1.2));
        assert_eq!(snap.retract_speed_mm_s, Some(35.0));
        assert_eq!(snap.unretract_speed_mm_s, Some(30.0));
        assert_eq!(snap.pressure_advance, Some(0.06));
        assert_eq!(snap.input_shaper_freq_x, Some(44.2));
        assert_eq!(snap.input_shaper_freq_y, Some(39.8));
    }
}
