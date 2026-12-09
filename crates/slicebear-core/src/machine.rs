//! Machine envelopes and hardware safety guards.
//!
//! The delta envelope reproduces Klipper's own boundary check so that no emitted
//! coordinate can ever produce a "Move out of range" on the printer:
//!
//! ```text
//! abs_endstop_i  = position_endstop_i + sqrt(arm_length^2 - delta_radius^2)
//! max_z          = min(position_endstop_i)
//! limit_z        = min(abs_endstop_i - arm_length)
//! allowed_radius = delta_radius - sqrt(arm_length^2 - (arm_length - (z - limit_z))^2)
//! ```
//!
//! The declared cone in the TOML is recomputed here and rejected if it does not
//! match, so a hand edit cannot silently widen the printable envelope.

use crate::config::{BoundShape, BoundsConfig, Kinematics, MachineProfile};
use crate::error::{Error, Result};

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Point3 {
    pub x: f64,
    pub y: f64,
    pub z: f64,
}

impl Point3 {
    pub const fn new(x: f64, y: f64, z: f64) -> Self {
        Self { x, y, z }
    }

    pub fn radius(&self) -> f64 {
        (self.x * self.x + self.y * self.y).sqrt()
    }

    pub fn distance(&self, other: &Point3) -> f64 {
        ((self.x - other.x).powi(2) + (self.y - other.y).powi(2) + (self.z - other.z).powi(2))
            .sqrt()
    }

    pub fn lerp(&self, other: &Point3, t: f64) -> Point3 {
        Point3::new(
            self.x + (other.x - self.x) * t,
            self.y + (other.y - self.y) * t,
            self.z + (other.z - self.z) * t,
        )
    }

    pub fn is_finite(&self) -> bool {
        self.x.is_finite() && self.y.is_finite() && self.z.is_finite()
    }
}

/// The model-fit check allows 0.01 mm of slack in XY so a part drawn exactly to the bed
/// radius is not rejected for a rounding shift in placement. Z is checked exactly: nothing
/// above the ceiling can print, and the per-move check stays exact either way.
fn fit_probe(p: Point3) -> Point3 {
    const SLACK: f64 = 0.01;
    let radius = p.radius();
    if radius <= SLACK {
        return Point3::new(0.0, 0.0, p.z);
    }
    let scale = (radius - SLACK) / radius;
    Point3::new(p.x * scale, p.y * scale, p.z)
}

#[derive(Debug, Clone, Copy)]
pub struct Tower {
    pub angle_deg: f64,
    pub angle_rad: f64,
    pub position_endstop_mm: f64,
    pub abs_endstop_mm: f64,
}

#[derive(Debug, Clone)]
pub struct DeltaEnvelope {
    pub bed_radius_mm: f64,
    pub max_z_mm: f64,
    pub delta_radius_mm: f64,
    pub arm_length_mm: f64,
    pub cone_start_z_mm: f64,
    pub cone_top_radius_mm: f64,
    pub towers: [Tower; 3],
}

#[derive(Debug, Clone)]
pub struct BoxEnvelope {
    pub bed_x_mm: f64,
    pub bed_y_mm: f64,
    pub max_z_mm: f64,
}

#[derive(Debug, Clone)]
pub enum Envelope {
    Delta(DeltaEnvelope),
    Box(BoxEnvelope),
}

#[derive(Debug, Clone)]
pub struct Machine {
    pub profile: MachineProfile,
    pub envelope: Envelope,
}

const TOL: f64 = 1e-6;

impl DeltaEnvelope {
    pub fn from_config(bounds: &BoundsConfig) -> Result<Self> {
        let radius = bounds
            .delta_radius_mm
            .ok_or_else(|| Error::config("delta_radius_mm is required"))?;
        let arm = bounds
            .arm_length_mm
            .ok_or_else(|| Error::config("arm_length_mm is required"))?;
        let bed_radius = bounds
            .bed_radius_mm
            .ok_or_else(|| Error::config("bed_radius_mm is required"))?;
        let towers = bounds
            .towers
            .as_ref()
            .ok_or_else(|| Error::config("bounds.towers is required"))?;

        if arm <= radius {
            return Err(Error::config(format!(
                "arm_length_mm ({arm}) must exceed delta_radius_mm ({radius})"
            )));
        }
        if bed_radius > radius + TOL {
            return Err(Error::config(format!(
                "bed_radius_mm ({bed_radius}) exceeds the tower radius ({radius})"
            )));
        }

        let root = (arm * arm - radius * radius).sqrt();
        let towers = [
            Tower {
                angle_deg: towers.a_angle_deg,
                angle_rad: towers.a_angle_deg.to_radians(),
                position_endstop_mm: towers.a_position_endstop_mm,
                abs_endstop_mm: towers.a_position_endstop_mm + root,
            },
            Tower {
                angle_deg: towers.b_angle_deg,
                angle_rad: towers.b_angle_deg.to_radians(),
                position_endstop_mm: towers.b_position_endstop_mm,
                abs_endstop_mm: towers.b_position_endstop_mm + root,
            },
            Tower {
                angle_deg: towers.c_angle_deg,
                angle_rad: towers.c_angle_deg.to_radians(),
                position_endstop_mm: towers.c_position_endstop_mm,
                abs_endstop_mm: towers.c_position_endstop_mm + root,
            },
        ];

        for (i, a) in towers.iter().enumerate() {
            for b in towers.iter().skip(i + 1) {
                if (a.angle_deg - b.angle_deg).abs() < 1.0 {
                    return Err(Error::config(format!(
                        "delta tower angles must differ by at least 1 degree ({} and {})",
                        a.angle_deg, b.angle_deg
                    )));
                }
            }
            if a.position_endstop_mm <= 0.0 {
                return Err(Error::config(
                    "delta position_endstop values must be positive",
                ));
            }
        }

        let min_endstop = towers
            .iter()
            .map(|t| t.position_endstop_mm)
            .fold(f64::INFINITY, f64::min);
        if bounds.max_z_mm > min_endstop + TOL {
            return Err(Error::config(format!(
                "max_z_mm ({}) exceeds the lowest tower endstop ({min_endstop})",
                bounds.max_z_mm
            )));
        }

        let limit_z = towers
            .iter()
            .map(|t| t.abs_endstop_mm - arm)
            .fold(f64::INFINITY, f64::min);

        let mut envelope = DeltaEnvelope {
            bed_radius_mm: bed_radius,
            max_z_mm: bounds.max_z_mm,
            delta_radius_mm: radius,
            arm_length_mm: arm,
            cone_start_z_mm: limit_z,
            cone_top_radius_mm: 0.0,
            towers,
        };
        envelope.cone_top_radius_mm = envelope.cone_radius_at(envelope.max_z_mm);

        let declared_start = bounds
            .cone_start_z_mm
            .ok_or_else(|| Error::config("cone_start_z_mm is required"))?;
        if (declared_start - envelope.cone_start_z_mm).abs() > 0.01 {
            return Err(Error::config(format!(
                "cone_start_z_mm ({declared_start}) does not match the hardware cone start ({}); \
                 Klipper derives it as min(abs_endstop - arm_length)",
                envelope.cone_start_z_mm
            )));
        }
        let declared_top = bounds
            .cone_top_radius_mm
            .ok_or_else(|| Error::config("cone_top_radius_mm is required"))?;
        if (declared_top - envelope.cone_top_radius_mm).abs() > 0.01 {
            return Err(Error::config(format!(
                "cone_top_radius_mm ({declared_top}) does not match the hardware cone ({}) at max_z_mm",
                envelope.cone_top_radius_mm
            )));
        }

        Ok(envelope)
    }

    /// Cone radius at `z`, before the bed radius is applied.
    pub fn cone_radius_at(&self, z: f64) -> f64 {
        if z <= self.cone_start_z_mm {
            return self.delta_radius_mm;
        }
        let above = z - self.cone_start_z_mm;
        let term = self.arm_length_mm * self.arm_length_mm - (self.arm_length_mm - above).powi(2);
        if term <= 0.0 {
            0.0
        } else {
            (self.delta_radius_mm - term.sqrt()).max(0.0)
        }
    }

    /// Largest radius the effector may occupy at `z`.
    pub fn allowed_radius(&self, z: f64) -> f64 {
        self.cone_radius_at(z).min(self.bed_radius_mm)
    }

    pub fn check(&self, p: Point3) -> Result<()> {
        if !p.is_finite() {
            return Err(Error::bounds("non-finite coordinate"));
        }
        if p.z < -TOL || p.z > self.max_z_mm + TOL {
            return Err(Error::bounds(format!(
                "z {:.3} mm is outside the delta ceiling 0..{:.3} mm",
                p.z, self.max_z_mm
            )));
        }
        let radius = p.radius();
        let allowed = self.allowed_radius(p.z);
        if radius > allowed + 1e-6 {
            return Err(Error::bounds(format!(
                "radius {:.3} mm exceeds the {:.3} mm delta envelope at z {:.3} mm",
                radius, allowed, p.z
            )));
        }
        for (index, tower) in self.towers.iter().enumerate() {
            let projection = p.x * tower.angle_rad.cos() + p.y * tower.angle_rad.sin();
            let horizontal = self.delta_radius_mm - projection;
            let term = self.arm_length_mm * self.arm_length_mm - horizontal * horizontal;
            if term < 0.0 {
                return Err(Error::bounds(format!(
                    "tower {} cannot reach ({:.3}, {:.3}) at z {:.3} mm",
                    index, p.x, p.y, p.z
                )));
            }
            let carriage = p.z + term.sqrt();
            if carriage > tower.abs_endstop_mm + 1e-6 {
                return Err(Error::bounds(format!(
                    "tower {} carriage {:.3} mm exceeds its endstop {:.3} mm at ({:.3}, {:.3}, {:.3})",
                    index, carriage, tower.abs_endstop_mm, p.x, p.y, p.z
                )));
            }
        }
        Ok(())
    }
}

impl BoxEnvelope {
    pub fn check(&self, p: Point3) -> Result<()> {
        if !p.is_finite() {
            return Err(Error::bounds("non-finite coordinate"));
        }
        if p.x < -TOL || p.x > self.bed_x_mm + TOL {
            return Err(Error::bounds(format!(
                "x {:.3} mm is outside 0..{:.3} mm",
                p.x, self.bed_x_mm
            )));
        }
        if p.y < -TOL || p.y > self.bed_y_mm + TOL {
            return Err(Error::bounds(format!(
                "y {:.3} mm is outside 0..{:.3} mm",
                p.y, self.bed_y_mm
            )));
        }
        if p.z < -TOL || p.z > self.max_z_mm + TOL {
            return Err(Error::bounds(format!(
                "z {:.3} mm is outside 0..{:.3} mm",
                p.z, self.max_z_mm
            )));
        }
        Ok(())
    }
}

impl Machine {
    pub fn new(profile: MachineProfile) -> Result<Self> {
        profile.validate()?;
        let envelope = match profile.bounds.shape {
            BoundShape::DeltaCone => {
                if profile.machine.kinematics != Kinematics::Delta {
                    return Err(Error::config(
                        "a delta_cone envelope requires kinematics = \"delta\"",
                    ));
                }
                Envelope::Delta(DeltaEnvelope::from_config(&profile.bounds)?)
            }
            BoundShape::Box => {
                if profile.machine.kinematics != Kinematics::Cartesian {
                    return Err(Error::config(
                        "a box envelope requires kinematics = \"cartesian\"",
                    ));
                }
                Envelope::Box(BoxEnvelope {
                    bed_x_mm: profile.bounds.bed_x_mm.unwrap(),
                    bed_y_mm: profile.bounds.bed_y_mm.unwrap(),
                    max_z_mm: profile.bounds.max_z_mm,
                })
            }
        };
        Ok(Machine { profile, envelope })
    }

    pub fn check_point(&self, p: Point3) -> Result<()> {
        match &self.envelope {
            Envelope::Delta(delta) => delta.check(p),
            Envelope::Box(boxed) => boxed.check(p),
        }
    }

    /// Printable XY area of the plate. The planner clips a brim to this outline so a
    /// brim can never reach past the edge of the bed and fail the envelope audit.
    pub fn plate(&self) -> crate::geom::PlateBoundary {
        match &self.envelope {
            Envelope::Delta(delta) => crate::geom::PlateBoundary::Circle {
                center: [0.0, 0.0],
                radius: delta.bed_radius_mm,
            },
            Envelope::Box(boxed) => crate::geom::PlateBoundary::Rect {
                min: [0.0, 0.0],
                max: [boxed.bed_x_mm, boxed.bed_y_mm],
            },
        }
    }

    /// Check a whole model against the envelope. Every triangle vertex and a Z-stepped
    /// sample of every edge must fit: exact for a box, and fine enough for the delta cone
    /// that neither a round part nor a coarse triangle can hide a chord outside it.
    pub fn check_model(&self, mesh: &crate::mesh::Mesh) -> Result<()> {
        for triangle in &mesh.triangles {
            let corners = triangle.map(|v| Point3::new(v[0], v[1], v[2]));
            for corner in corners {
                self.check_point(fit_probe(corner))?;
            }
            for index in 0..3 {
                let (start, end) = (corners[index], corners[(index + 1) % 3]);
                // The cone tapers about 3 mm of radius per mm of Z, so a 1 mm step keeps
                // the sampled chord within a few tenths of a millimetre of the envelope.
                let steps = ((end.z - start.z).abs().ceil()).clamp(1.0, 256.0) as usize;
                for step in 1..steps {
                    let t = step as f64 / steps as f64;
                    self.check_point(fit_probe(start.lerp(&end, t)))?;
                }
            }
        }
        Ok(())
    }

    /// Check a straight move by sampling it. A delta envelope is not convex in Z,
    /// so checking only the endpoints would miss a chord that leaves the cone.
    /// A 0.5 mm step keeps the chord within roughly 0.03 mm of the true cone even
    /// where the taper is steepest (2 mm was measured at 0.53 mm).
    pub fn check_move(&self, from: Point3, to: Point3) -> Result<()> {
        let distance = from.distance(&to);
        let steps = ((distance / 0.5).ceil() as usize).clamp(1, 16_384);
        for step in 0..=steps {
            let t = step as f64 / steps as f64;
            self.check_point(from.lerp(&to, t)).map_err(|error| {
                Error::bounds(format!(
                    "move ({:.3}, {:.3}, {:.3}) -> ({:.3}, {:.3}, {:.3}): {error}",
                    from.x, from.y, from.z, to.x, to.y, to.z
                ))
            })?;
        }
        Ok(())
    }

    /// Hard Z feedrate ceiling for this machine (mm/s).
    pub fn max_z_feed_mm_s(&self) -> f64 {
        self.profile
            .motion
            .max_speed_z_mm_s
            .min(self.profile.motion.travel_speed_mm_s)
    }

    pub fn max_z_feed_mm_min(&self) -> f64 {
        self.max_z_feed_mm_s() * 60.0
    }

    pub fn is_cpap(&self) -> bool {
        self.profile
            .cooling
            .cooling_type
            .eq_ignore_ascii_case("cpap")
    }

    /// ESC throttle percentage for a slicer fan command, honouring the spin floor.
    /// A zero command stops the blower (armed at 1000 us), anything above zero is
    /// mapped into `[min_spin_floor, max_power_cap]` so the turbine cannot stall.
    pub fn cpap_esc_percent(&self, fan_pct: f64) -> f64 {
        let floor = self.profile.cooling.min_spin_floor_pct;
        let cap = self.profile.cooling.max_power_cap_pct;
        if fan_pct <= 0.0 {
            return 0.0;
        }
        floor + (fan_pct.clamp(0.0, 100.0) / 100.0) * (cap - floor)
    }

    /// Servo angle in degrees for a slicer fan command (180 deg maps to 2000 us).
    pub fn cpap_angle_deg(&self, fan_pct: f64) -> f64 {
        self.cpap_esc_percent(fan_pct) / 100.0 * 180.0
    }

    /// Where the model origin should be placed.
    pub fn target_center(&self) -> [f64; 2] {
        match &self.envelope {
            Envelope::Delta(_) => [0.0, 0.0],
            Envelope::Box(boxed) => [boxed.bed_x_mm * 0.5, boxed.bed_y_mm * 0.5],
        }
    }

    pub fn envelope_summary(&self) -> String {
        match &self.envelope {
            Envelope::Delta(delta) => format!(
                "cylinder r <= {:.3} mm to z {:.3} mm, cone to r {:.3} mm at z {:.3} mm",
                delta.bed_radius_mm,
                delta.cone_start_z_mm,
                delta.cone_top_radius_mm,
                delta.max_z_mm
            ),
            Envelope::Box(boxed) => format!(
                "box {:.1} x {:.1} x {:.1} mm",
                boxed.bed_x_mm, boxed.bed_y_mm, boxed.max_z_mm
            ),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{load_machine, Firmware};

    fn bearpole() -> Machine {
        Machine::new(load_machine(&crate::paths::config_file("bearpole.toml")).unwrap()).unwrap()
    }

    fn three_dls() -> Machine {
        Machine::new(load_machine(&crate::paths::config_file("3dls.toml")).unwrap()).unwrap()
    }

    #[test]
    fn delta_envelope_is_derived_from_klipper_geometry() {
        let machine = bearpole();
        let Envelope::Delta(delta) = &machine.envelope else {
            panic!("expected a delta envelope");
        };
        assert!((delta.cone_start_z_mm - 298.0242).abs() < 0.001);
        assert!((delta.cone_top_radius_mm - 0.0).abs() < 0.001);
        assert!((delta.allowed_radius(0.0) - 130.0).abs() < 1e-9);
        assert!((delta.allowed_radius(298.0) - 130.0).abs() < 1e-9);
        assert!(delta.allowed_radius(336.999) < 0.01);
    }

    #[test]
    fn delta_accepts_inside_points() {
        let machine = bearpole();
        assert!(machine.check_point(Point3::new(0.0, 0.0, 0.2)).is_ok());
        assert!(machine.check_point(Point3::new(129.0, 0.0, 0.2)).is_ok());
        assert!(machine
            .check_point(Point3::new(-50.0, -50.0, 100.0))
            .is_ok());
        assert!(machine.check_point(Point3::new(0.0, 0.0, 336.9)).is_ok());
    }

    #[test]
    fn delta_rejects_outside_points() {
        let machine = bearpole();
        assert!(machine.check_point(Point3::new(131.0, 0.0, 0.2)).is_err());
        assert!(machine.check_point(Point3::new(0.0, 0.0, 337.5)).is_err());
        assert!(machine.check_point(Point3::new(0.0, 0.0, -0.5)).is_err());
        assert!(machine.check_point(Point3::new(120.0, 0.0, 320.0)).is_err());
    }

    #[test]
    fn delta_cone_taper_is_enforced() {
        let machine = bearpole();
        let Envelope::Delta(delta) = &machine.envelope else {
            panic!("expected a delta envelope");
        };
        let allowed = delta.allowed_radius(320.0);
        assert!(
            allowed < 60.0,
            "cone radius at z=320 should be tight, got {allowed}"
        );
        assert!(machine
            .check_point(Point3::new(0.0, allowed - 1.0, 320.0))
            .is_ok());
        assert!(machine
            .check_point(Point3::new(0.0, allowed + 1.0, 320.0))
            .is_err());
    }

    #[test]
    fn delta_move_sampling_catches_a_chord_leaving_the_cone() {
        let machine = bearpole();
        // Both endpoints sit on the cone surface, the chord between them does not.
        let low = Point3::new(130.0, 0.0, 298.0);
        let high = Point3::new(0.0, 0.0, 336.999);
        assert!(machine.check_point(low).is_ok());
        assert!(machine.check_point(high).is_ok());
        assert!(machine.check_move(low, high).is_err());
    }

    #[test]
    fn a_hand_edited_cone_is_rejected() {
        let mut start = load_machine(&crate::paths::config_file("bearpole.toml")).unwrap();
        start.bounds.cone_start_z_mm = Some(250.0);
        let error = DeltaEnvelope::from_config(&start.bounds).unwrap_err();
        assert!(error.to_string().contains("cone_start_z_mm"));

        let mut top = load_machine(&crate::paths::config_file("bearpole.toml")).unwrap();
        top.bounds.cone_top_radius_mm = Some(40.0);
        let error = DeltaEnvelope::from_config(&top.bounds).unwrap_err();
        assert!(error.to_string().contains("cone_top_radius_mm"));
    }

    #[test]
    fn either_firmware_can_drive_either_envelope_shape() {
        // The guards are geometric and the emitter only records the firmware in the header,
        // so a Klipper Cartesian (Voron, Klipper Ender) and a Marlin delta are both valid.
        let mut cartesian = load_machine(&crate::paths::config_file("3dls.toml")).unwrap();
        cartesian.machine.firmware = Firmware::Klipper;
        Machine::new(cartesian).unwrap();

        let mut delta = load_machine(&crate::paths::config_file("bearpole.toml")).unwrap();
        delta.machine.firmware = Firmware::Marlin;
        Machine::new(delta).unwrap();
    }

    #[test]
    fn three_dls_enforces_the_leadscrew_z_ceiling() {
        let machine = three_dls();
        assert!((machine.max_z_feed_mm_s() - 12.0).abs() < 1e-9);
        assert!((machine.max_z_feed_mm_min() - 720.0).abs() < 1e-9);
        assert!(machine
            .check_point(Point3::new(117.5, 117.5, 200.0))
            .is_ok());
        assert!(machine
            .check_point(Point3::new(236.0, 117.5, 10.0))
            .is_err());
        assert!(machine
            .check_point(Point3::new(117.5, 117.5, 211.0))
            .is_err());
    }

    #[test]
    fn cpap_curve_respects_the_floor_and_cap() {
        let machine = bearpole();
        assert_eq!(machine.cpap_esc_percent(0.0), 0.0);
        assert!((machine.cpap_esc_percent(1.0) - 12.28).abs() < 0.01);
        assert!((machine.cpap_esc_percent(100.0) - 40.0).abs() < 1e-9);
        assert!((machine.cpap_angle_deg(100.0) - 72.0).abs() < 1e-9);
        assert!((machine.cpap_angle_deg(25.0) - 34.2).abs() < 0.01);
        // Monotonic across the whole slider.
        let mut previous = 0.0;
        for step in 0..=100 {
            let angle = machine.cpap_angle_deg(step as f64);
            assert!(angle >= previous);
            previous = angle;
        }
    }
}
