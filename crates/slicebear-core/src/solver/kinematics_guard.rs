//! Section 12.4: Kinematics-aware envelope guards (delta outer-edge stiffness & leadscrew whip/backlash).

/// Kinematic geometry for envelope guard evaluation.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum EnvelopeKinematics {
    /// Delta printer with circular bed radius (mm) and outer-edge damping zone fraction (e.g. 0.20).
    Delta {
        bed_radius_mm: f64,
        outer_zone_fraction: f64,
        edge_accel_floor: f64,
    },
    /// Leadscrew-driven axis with screw pitch (mm/rev) and safe critical whip RPM ceiling.
    Leadscrew {
        pitch_mm: f64,
        max_safe_rpm: f64,
        backlash_mm: f64,
    },
    /// Standard belt-driven Cartesian / CoreXY (no envelope penalty).
    BeltCartesian,
}

/// Output caps for a move at a given XY position.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EnvelopeCap {
    /// Allowed acceleration (mm/s^2).
    pub accel_mm_s2: f64,
    /// Allowed linear speed (mm/s).
    pub speed_mm_s: f64,
    /// True if the move was damped by the kinematics envelope guard.
    pub damped: bool,
    /// Optional backlash pre-approach offset (mm) for tight-tolerance leadscrew features.
    pub backlash_approach_mm: f64,
}

/// Evaluate kinematics envelope limits for a move centered at `xy_mm`.
pub fn evaluate_envelope_guard(
    xy_mm: [f64; 2],
    requested_speed_mm_s: f64,
    requested_accel_mm_s2: f64,
    kinematics: EnvelopeKinematics,
) -> EnvelopeCap {
    let req_v = requested_speed_mm_s.max(1.0);
    let req_a = requested_accel_mm_s2.max(100.0);

    match kinematics {
        EnvelopeKinematics::Delta {
            bed_radius_mm,
            outer_zone_fraction,
            edge_accel_floor,
        } => {
            let r_max = bed_radius_mm.max(10.0);
            let r = (xy_mm[0].powi(2) + xy_mm[1].powi(2)).sqrt();
            let zone = outer_zone_fraction.clamp(0.05, 0.50);
            let start_r = r_max * (1.0 - zone);
            let floor = edge_accel_floor.clamp(0.30, 1.0);

            if r <= start_r {
                return EnvelopeCap {
                    accel_mm_s2: req_a,
                    speed_mm_s: req_v,
                    damped: false,
                    backlash_approach_mm: 0.0,
                };
            }

            let t = ((r - start_r) / (r_max - start_r).max(1.0)).clamp(0.0, 1.0);
            // Smooth quadratic rolloff toward the bed perimeter.
            let scale = 1.0 - (1.0 - floor) * (t * t);
            let accel = ((req_a * scale) * 10.0).round() / 10.0;
            // Mild speed taper at the extreme rim to keep arm-angle velocity spikes controlled.
            let speed = ((req_v * scale.sqrt()) * 10.0).round() / 10.0;

            EnvelopeCap {
                accel_mm_s2: accel,
                speed_mm_s: speed,
                damped: scale < 0.995,
                backlash_approach_mm: 0.0,
            }
        }
        EnvelopeKinematics::Leadscrew {
            pitch_mm,
            max_safe_rpm,
            backlash_mm,
        } => {
            let whip_cap_mm_s =
                ((pitch_mm.max(0.5) * max_safe_rpm.max(60.0)) / 60.0 * 10.0).round() / 10.0;
            let speed = req_v.min(whip_cap_mm_s);
            EnvelopeCap {
                accel_mm_s2: req_a,
                speed_mm_s: speed,
                damped: speed + 0.05 < req_v,
                backlash_approach_mm: backlash_mm.clamp(0.0, 1.0),
            }
        }
        EnvelopeKinematics::BeltCartesian => EnvelopeCap {
            accel_mm_s2: req_a,
            speed_mm_s: req_v,
            damped: false,
            backlash_approach_mm: 0.0,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn delta_keeps_full_accel_at_center_and_damps_outer_rim() {
        let delta = EnvelopeKinematics::Delta {
            bed_radius_mm: 130.0,
            outer_zone_fraction: 0.20,
            edge_accel_floor: 0.55,
        };
        let center = evaluate_envelope_guard([10.0, -15.0], 200.0, 5000.0, delta);
        let rim = evaluate_envelope_guard([130.0, 0.0], 200.0, 5000.0, delta);

        assert!(!center.damped);
        assert_eq!(center.accel_mm_s2, 5000.0);
        assert!(rim.damped);
        assert!(rim.accel_mm_s2 < 3000.0);
        assert!(rim.speed_mm_s < 200.0);
    }

    #[test]
    fn leadscrew_caps_speed_below_whip_rpm() {
        let screw = EnvelopeKinematics::Leadscrew {
            pitch_mm: 8.0,
            max_safe_rpm: 750.0, // 100 mm/s
            backlash_mm: 0.04,
        };
        let cap = evaluate_envelope_guard([50.0, 50.0], 180.0, 3000.0, screw);
        assert!(cap.damped);
        assert_eq!(cap.speed_mm_s, 100.0);
        assert_eq!(cap.backlash_approach_mm, 0.04);
    }
}
