//! Hotend volumetric flow throttling.
//!
//! A bead of cross-section `A` printed at `v` mm/s needs `A * v` mm³/s of melt. The
//! machine profile and the material profile each state a ceiling; the effective one is
//! the lower of the two. When a path would need more than that, the emitter slows the
//! path instead of pushing the hotend past its melt rate.

/// Result of one speed decision under the melt ceiling.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Throttle {
    /// Speed the shape and the profile asked for, mm/s.
    pub requested_mm_s: f64,
    /// Speed that fits the ceiling, mm/s.
    pub limited_mm_s: f64,
    /// Bead cross-section used for the decision, mm².
    pub bead_area_mm2: f64,
}

impl Throttle {
    /// Extrusion rate at the limited speed, mm³/s. This equals the ceiling when the
    /// path was slowed, and is below it otherwise.
    pub fn flow_mm3_s(&self) -> f64 {
        self.limited_mm_s * self.bead_area_mm2
    }

    /// True when the ceiling lowered the speed.
    pub fn limited(&self) -> bool {
        self.limited_mm_s < self.requested_mm_s - 1e-9
    }
}

/// Approximate the deposited bead as a rectangle with rounded lower corners. This is
/// used for both extrusion volume and the volumetric-flow cap, so variable-width paths
/// keep one consistent material model.
pub fn bead_area_mm2(width_mm: f64, height_mm: f64) -> f64 {
    let (width, height) = (width_mm.max(0.0), height_mm.max(0.0));
    (width * height - height * height * (1.0 - std::f64::consts::PI / 4.0)).max(0.0)
}

/// Slow a requested speed until the hotend can melt the bead. `max_flow_mm3_s` is the
/// effective ceiling, the lower of the machine and the material value.
pub fn throttle(
    requested_mm_s: f64,
    width_mm: f64,
    height_mm: f64,
    max_flow_mm3_s: f64,
) -> Throttle {
    let requested_mm_s = requested_mm_s.max(0.0);
    let bead_area_mm2 = bead_area_mm2(width_mm, height_mm);
    let limited_mm_s = if bead_area_mm2 > 1e-12 && max_flow_mm3_s > 0.0 {
        requested_mm_s.min(max_flow_mm3_s / bead_area_mm2)
    } else {
        requested_mm_s
    };
    Throttle {
        requested_mm_s,
        limited_mm_s,
        bead_area_mm2,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_wide_bead_is_slowed_to_the_melt_ceiling() {
        // TPU on a 0.4 mm nozzle: 3.5 mm³/s is well under the profile speeds.
        let throttle = throttle(180.0, 0.45, 0.2, 3.5);
        assert!(throttle.limited());
        assert!((throttle.bead_area_mm2 - 0.08141593).abs() < 1e-6);
        assert!(
            (throttle.limited_mm_s - 42.9891).abs() < 1e-3,
            "{}",
            throttle.limited_mm_s
        );
        assert!((throttle.flow_mm3_s() - 3.5).abs() < 1e-9);
    }

    #[test]
    fn a_ceiling_above_the_requested_flow_leaves_the_speed_alone() {
        // PLA on Bearpole: 24 mm³/s never binds at 180 mm/s with a 0.2 mm layer.
        let throttle = throttle(180.0, 0.45, 0.2, 24.0);
        assert!(!throttle.limited());
        assert!((throttle.limited_mm_s - 180.0).abs() < 1e-9);
    }

    #[test]
    fn a_thick_layer_hits_the_ceiling_at_a_lower_speed() {
        let thin = throttle(180.0, 0.6, 0.2, 24.0);
        let thick = throttle(180.0, 0.6, 0.3, 24.0);
        assert!(!thin.limited());
        assert!(thick.limited());
        assert!(thick.limited_mm_s < thin.limited_mm_s);
    }

    #[test]
    fn a_degenerate_bead_or_ceiling_keeps_the_requested_speed() {
        assert!(!throttle(50.0, 0.0, 0.2, 24.0).limited());
        assert!(!throttle(50.0, 0.45, 0.2, 0.0).limited());
        assert!(!throttle(50.0, 0.45, 0.0, 24.0).limited());
    }
}
