//! G-code emission and audit.
//!
//! Every move is validated against the machine envelope *before* it is written, and
//! [`audit`] re-parses the finished program as an independent check that no move and
//! no Z feedrate violates the hardware limits.

use crate::arc_fitting::{self, ArcDirection, FittedGeometry};
use crate::config::{Firmware, FlowLimit, Kinematics, Material};
use crate::error::{Error, Result};
use crate::geom::Point;
use crate::machine::{Machine, Point3};
use crate::mesh::ModelInfo;
use crate::planner::{PlanSettings, PlannedLayer, Role, SUPPORT_BRIM_MM};
use crate::preset::Preset;
use crate::support::SupportSettings;
use crate::{LayerMarker, LayerMarkerKind};

pub struct GcodeInput<'a> {
    pub machine: &'a Machine,
    pub material: &'a Material,
    pub preset: Preset,
    pub flow: FlowLimit,
    pub model: &'a ModelInfo,
    pub settings: &'a PlanSettings,
    pub adaptive: bool,
    pub overhang_cooling: bool,
    /// Parts on the plate, for firmware object tagging. Empty for a single part.
    pub objects: &'a [crate::objects::PlateObject],
    /// The support settings the planner used, so the header can state them.
    pub support: &'a SupportSettings,
    /// Sorted, deduplicated pause and filament change markers.
    pub markers: &'a [LayerMarker],
}

/// Toolpath role groups for the time and filament breakdown.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RoleCategory {
    OuterWall,
    InnerWall,
    Infill,
    Solid,
    Support,
    Travel,
}

impl RoleCategory {
    pub const ALL: [RoleCategory; 6] = [
        Self::OuterWall,
        Self::InnerWall,
        Self::Infill,
        Self::Solid,
        Self::Support,
        Self::Travel,
    ];

    pub const fn index(self) -> usize {
        match self {
            Self::OuterWall => 0,
            Self::InnerWall => 1,
            Self::Infill => 2,
            Self::Solid => 3,
            Self::Support => 4,
            Self::Travel => 5,
        }
    }

    pub const fn key(self) -> &'static str {
        match self {
            Self::OuterWall => "outer_wall",
            Self::InnerWall => "inner_wall",
            Self::Infill => "infill",
            Self::Solid => "solid",
            Self::Support => "support",
            Self::Travel => "travel",
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::OuterWall => "Outer wall",
            Self::InnerWall => "Inner wall",
            Self::Infill => "Infill",
            Self::Solid => "Solid",
            Self::Support => "Support",
            Self::Travel => "Travel",
        }
    }

    pub const fn from_role(role: Role) -> Self {
        match role {
            Role::OuterPerimeter | Role::Skirt | Role::Brim => Self::OuterWall,
            Role::InnerPerimeter => Self::InnerWall,
            Role::SparseInfill => Self::Infill,
            Role::SolidInfill | Role::Ironing => Self::Solid,
            Role::Support | Role::SupportInterface => Self::Support,
        }
    }
}

/// Estimated time and filament use for one [`RoleCategory`].
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct RoleStats {
    pub seconds: f64,
    pub filament_mm: f64,
    pub filament_g: f64,
}

#[derive(Debug, Clone, Default)]
pub struct Stats {
    pub layers: usize,
    pub moves: u64,
    pub extrude_moves: u64,
    pub travel_moves: u64,
    pub retractions: u64,
    pub path_mm: f64,
    pub filament_mm: f64,
    pub travel_mm: f64,
    pub volume_mm3: f64,
    /// Estimated print time for the emitted moves, in seconds. Start/end macros and
    /// heating are excluded.
    pub print_seconds: f64,
    /// Filament mass from the emitted filament length and the material density, in grams.
    pub filament_g: f64,
    /// Rough material cost from the filament mass and the material price.
    pub cost: f64,
    pub max_radius_mm: f64,
    pub max_x_mm: f64,
    pub max_y_mm: f64,
    pub max_z_mm: f64,
    pub overhang_paths: u64,
    /// Fan raises that came from the overhang boost.
    pub overhang_boosts: u64,
    /// Fan raises that came from the bridge fan: a span, or the hold after one.
    pub bridge_boosts: u64,
    /// Paths the hotend melt ceiling slowed down.
    pub flow_limited_paths: u64,
    /// Slowest speed the melt ceiling forced, mm/s. Zero until a path is limited.
    pub flow_limited_min_mm_s: f64,
    pub arc_moves: u64,
    pub hop_moves: u64,
    /// Time and filament split by toolpath role. The sum matches the totals above.
    pub role_stats: [RoleStats; RoleCategory::ALL.len()],
}

/// Independent re-parse of an emitted program.
#[derive(Debug, Clone, Default)]
pub struct Audit {
    pub moves: u64,
    pub extrude_moves: u64,
    pub max_radius_mm: f64,
    pub min_z_mm: f64,
    pub max_z_mm: f64,
    pub max_z_feed_mm_s: f64,
    pub max_xy_feed_mm_s: f64,
    pub extrusion_mm: f64,
}

/// The printer only ever sees three decimals, so the emitter does its length and
/// volume math on the same rounded coordinates that are written to the file.
fn round_coord(value: f64) -> f64 {
    let rounded = (value * 1000.0).round() / 1000.0;
    if rounded.abs() < 5e-4 {
        0.0
    } else {
        rounded
    }
}

fn fmt_coord(value: f64) -> String {
    format!("{:.3}", round_coord(value))
}

fn fmt_e(value: f64) -> String {
    let value = if value.abs() < 5e-6 { 0.0 } else { value };
    format!("{value:.5}")
}

fn fmt_feed(value: f64) -> String {
    format!("{:.0}", value.round())
}

/// A print time in hours, minutes or seconds for the reports and the G-code header.
pub fn format_duration(seconds: f64) -> String {
    let total = seconds.max(0.0).round() as u64;
    let hours = total / 3600;
    let minutes = (total % 3600) / 60;
    let rest = total % 60;
    if hours > 0 {
        format!("{hours} h {minutes} min")
    } else if minutes > 0 {
        format!("{minutes} min {rest} s")
    } else {
        format!("{rest} s")
    }
}

/// A material cost with its currency label. An empty label shows the number alone.
pub fn format_cost(cost: f64, currency: &str) -> String {
    if currency.is_empty() {
        format!("{cost:.2}")
    } else {
        format!("{cost:.2} {currency}")
    }
}

/// Time for one move that starts and ends at rest, in seconds. A short move is
/// acceleration limited; a long move reaches its speed, cruises and stops.
fn move_seconds(distance_mm: f64, speed_mm_s: f64, accel_mm_s2: f64) -> f64 {
    if distance_mm <= 1e-9 || speed_mm_s <= 0.0 || accel_mm_s2 <= 0.0 {
        return 0.0;
    }
    let ramp = speed_mm_s / accel_mm_s2;
    let ramp_distance = 0.5 * speed_mm_s * ramp;
    if distance_mm >= 2.0 * ramp_distance {
        distance_mm / speed_mm_s + ramp
    } else {
        2.0 * (distance_mm / accel_mm_s2).sqrt()
    }
}

/// Time for a travel. A sloped or spiral hop is one continuous move split into
/// segments, so a segment runs at cruise; a separate travel starts and stops.
fn travel_seconds(distance_mm: f64, speed_mm_s: f64, accel_mm_s2: f64, hop: bool) -> f64 {
    if hop {
        if distance_mm <= 1e-9 || speed_mm_s <= 0.0 {
            0.0
        } else {
            distance_mm / speed_mm_s
        }
    } else {
        move_seconds(distance_mm, speed_mm_s, accel_mm_s2)
    }
}

/// Prefix every line with a comment marker, so a profile value with a line break
/// cannot start a G-code command.
fn comment_text(text: &str) -> String {
    let mut out = String::new();
    for line in text.split('\n') {
        out.push_str("; ");
        out.push_str(line);
        out.push('\n');
    }
    out
}

/// Filament mass in grams from the extruded length, the filament cross-section and
/// the material density.
fn filament_grams(filament_mm: f64, filament_area_mm2: f64, density_g_cm3: f64) -> f64 {
    filament_mm * filament_area_mm2 / 1000.0 * density_g_cm3
}

/// One path's fan need and how long it lasts, used to place the fan commands.
#[derive(Debug, Clone, Copy)]
pub struct FanStep {
    pub fan: f64,
    pub duration_s: f64,
}

/// Why the fan sits above the layer base on one planned path.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FanReason {
    Base,
    Overhang,
    Bridge,
}

/// Place the fan commands for one layer and fold in the blower lead time. A path that
/// needs more air raises the blower during the path before it when that path is long
/// enough for the air to arrive by the time the overhang starts. A lower need is never
/// early, because extra air over a supported run costs nothing.
pub fn plan_fan_commands(paths: &[FanStep], lead_s: f64) -> Vec<f64> {
    let mut commands: Vec<f64> = paths.iter().map(|step| step.fan).collect();
    if lead_s <= 0.0 {
        return commands;
    }
    for index in 0..paths.len().saturating_sub(1) {
        let next = paths[index + 1].fan;
        if next > paths[index].fan + 1e-9 && paths[index].duration_s >= lead_s {
            commands[index] = commands[index].max(next);
        }
    }
    commands
}

/// The actual fan schedule, written to the G-code header. The emitter keeps the fan
/// off for the first layers, then either jumps to max or ramps from min to max.
fn fan_schedule(disable_layers: u32, full_fan_layer: u32, min_pct: f64, max_pct: f64) -> String {
    if max_pct <= 0.5 {
        return "layer fan off".to_string();
    }
    if full_fan_layer <= disable_layers {
        return if disable_layers == 0 {
            format!("max {max_pct:.0}% from the first layer")
        } else {
            format!("off first {disable_layers} layer(s), then max {max_pct:.0}%")
        };
    }
    let ramp = format!(
        "{min_pct:.0}% ramping to {max_pct:.0}% over {} layer(s)",
        full_fan_layer - disable_layers
    );
    if disable_layers == 0 {
        ramp
    } else {
        format!("off first {disable_layers} layer(s), then {ramp}")
    }
}

/// Split an open path at each change of the per-point overhang flag, so every run is
/// printed with one fan value. Closed loops, and paths without per-point flags, stay
/// whole.
pub fn overhang_runs(path: &crate::planner::PlannedPath) -> Vec<crate::planner::PlannedPath> {
    if path.closed || path.points.len() < 2 || path.point_overhang.len() != path.points.len() {
        return vec![path.clone()];
    }
    let last = path.points.len() - 1;
    let mut runs = Vec::new();
    let mut start = 0;
    while start < last {
        let flag = path.point_overhang[start];
        let mut end = start + 1;
        while end < last && path.point_overhang[end] == flag {
            end += 1;
        }
        let mut run = path.clone();
        run.points = path.points[start..=end].to_vec();
        run.point_widths_mm = if path.point_widths_mm.len() == path.points.len() {
            path.point_widths_mm[start..=end].to_vec()
        } else {
            Vec::new()
        };
        run.point_z_mm = if path.point_z_mm.len() == path.points.len() {
            path.point_z_mm[start..=end].to_vec()
        } else {
            Vec::new()
        };
        run.point_overhang = vec![flag; run.points.len()];
        run.overhang = flag;
        run.overhang_ratio = if flag { 1.0 } else { 0.0 };
        run.closed = false;
        run.scarf_seam = false;
        // A bridge keeps its mark on the run that crosses the air: that is the span the
        // bridge fan has to cool. A path with no split runs keeps the mark whole.
        run.bridge = path.bridge && (flag || (start == 0 && end == last));
        run.crosses_boundary = path.crosses_boundary && start == 0;
        start = end;
        runs.push(run);
    }
    runs
}

/// Part-cooling fan for one path. A bridge uses its own material speed; otherwise an
/// overhang can push the layer fan toward 100% on CPAP machines.
fn path_fan(
    base: f64,
    bridge: bool,
    boosted: bool,
    bridge_fan_pct: f64,
    overhang_boost_pct: f64,
) -> f64 {
    if bridge {
        return bridge_fan_pct.clamp(0.0, 100.0);
    }
    if !boosted {
        return base;
    }
    let boost = overhang_boost_pct.clamp(0.0, 100.0);
    (base + (100.0 - base) * boost / 100.0).clamp(0.0, 100.0)
}

/// Convert a logical fan percentage (0..100) to an 8-bit `M106 S` PWM value.
fn fan_pwm(percent: f64) -> i32 {
    (percent.clamp(0.0, 100.0) * 2.55).round() as i32
}

/// The fan after the weld-time solver's boost. The boost may not push the fan past the
/// material's ceiling, may not switch the fan on when the schedule keeps it off, and
/// never changes a bridge run, which keeps the bridge fan.
fn solver_fan(planned: f64, delta: f64, fan_max_pct: f64, bridge: bool) -> f64 {
    if bridge || planned <= 0.5 {
        return planned;
    }
    // A bridge hold can leave the planned value above the material ceiling; keep it.
    (planned + delta).clamp(0.0, fan_max_pct.max(planned))
}

/// Route from `start` to `end` along the outside of `boundary`. An empty result means
/// the straight travel is already clear of the part's walls.
fn boundary_route(start: Point, end: Point, boundary: &[Point], margin: f64) -> Vec<Point> {
    if boundary.len() < 3 || boundary.len() > 4096 {
        return Vec::new();
    }
    if !segment_crosses_polygon(start, end, boundary) {
        return Vec::new();
    }
    let centroid = polygon_centroid(boundary);
    let outside = |point: Point| {
        let dx = point[0] - centroid[0];
        let dy = point[1] - centroid[1];
        let length = (dx * dx + dy * dy).sqrt();
        if length < 1e-9 {
            point
        } else {
            [
                point[0] + dx / length * margin,
                point[1] + dy / length * margin,
            ]
        }
    };
    let nearest = |point: Point| {
        boundary
            .iter()
            .enumerate()
            .min_by(|(_, a), (_, b)| {
                crate::geom::distance(**a, point).total_cmp(&crate::geom::distance(**b, point))
            })
            .map(|(index, _)| index)
            .unwrap_or(0)
    };
    let first = nearest(start);
    let last = nearest(end);
    let count = boundary.len();
    let forward: Vec<usize> = (1..count)
        .map(|step| (first + step) % count)
        .take_while(|index| *index != last)
        .collect();
    let backward: Vec<usize> = (1..count)
        .map(|step| (first + count - step) % count)
        .take_while(|index| *index != last)
        .collect();
    let arc = |route: &[usize]| {
        let mut total = 0.0;
        let mut previous = boundary[first];
        for index in route {
            total += crate::geom::distance(previous, boundary[*index]);
            previous = boundary[*index];
        }
        total + crate::geom::distance(previous, boundary[last])
    };
    let route = if arc(&forward) <= arc(&backward) {
        forward
    } else {
        backward
    };
    // The last vertex is always part of the route: without it the caller would fall
    // back to the straight line that this function exists to avoid.
    route
        .into_iter()
        .chain(std::iter::once(last))
        .map(|index| outside(boundary[index]))
        .collect()
}

fn polygon_centroid(points: &[Point]) -> Point {
    let count = points.len().max(1) as f64;
    let sum = points.iter().fold([0.0, 0.0], |acc, point| {
        [acc[0] + point[0], acc[1] + point[1]]
    });
    [sum[0] / count, sum[1] / count]
}

fn segment_crosses_polygon(a: Point, b: Point, polygon: &[Point]) -> bool {
    (0..polygon.len())
        .any(|i| segments_intersect(a, b, polygon[i], polygon[(i + 1) % polygon.len()]))
}

/// Proper crossing only: touching a vertex or running along an edge is not a crossing.
fn segments_intersect(a: Point, b: Point, c: Point, d: Point) -> bool {
    let cross = |o: Point, p: Point, q: Point| {
        (p[0] - o[0]) * (q[1] - o[1]) - (p[1] - o[1]) * (q[0] - o[0])
    };
    let d1 = cross(c, d, a);
    let d2 = cross(c, d, b);
    let d3 = cross(a, b, c);
    let d4 = cross(a, b, d);
    ((d1 > 0.0 && d2 < 0.0) || (d1 < 0.0 && d2 > 0.0))
        && ((d3 > 0.0 && d4 < 0.0) || (d3 < 0.0 && d4 > 0.0))
}

fn distance2(a: Point, b: Point) -> f64 {
    ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2)).sqrt()
}

/// Approximate the deposited bead as a rectangle with rounded lower corners. This is
/// used for both extrusion volume and the volumetric-flow speed cap, so variable-width
/// paths keep one consistent material model.
fn bead_cross_section_mm2(width: f64, height: f64) -> f64 {
    crate::thermal::volumetric::bead_area_mm2(width, height)
}

/// Width one path prints at after the solver's weld-time flow boost. The scale is
/// clamped to `0.5..=1.5`, so a bad solve can never turn a bead into a blob or a
/// thread. Passed through the same bead-area function as everything else, so the
/// emitted `E` and the melt ceiling always agree.
fn flow_scaled_width(width_mm: f64, flow_multiplier: f64) -> f64 {
    width_mm * flow_multiplier.clamp(0.5, 1.5)
}

fn scarf_modulation(
    progress: f64,
    ramp_fraction: f64,
    z_ratio: f64,
    height: f64,
    steps: u32,
) -> (f64, f64) {
    if progress < ramp_fraction {
        let raw = (progress / ramp_fraction.max(1e-9)).clamp(0.0, 1.0);
        let t = (raw * steps.max(1) as f64).round() / steps.max(1) as f64;
        (0.15 + 0.85 * t, -height * z_ratio * (1.0 - t))
    } else if progress > 1.0 - ramp_fraction {
        let raw = ((1.0 - progress) / ramp_fraction.max(1e-9)).clamp(0.0, 1.0);
        let t = (raw * steps.max(1) as f64).round() / steps.max(1) as f64;
        (0.15 + 0.85 * t, height * z_ratio * (1.0 - t))
    } else {
        (1.0, 0.0)
    }
}

fn scarf_edge_cuts(along: f64, length: f64, total: f64, ramp: f64, steps: u32) -> Vec<f64> {
    let mut cuts = vec![0.0, 1.0];
    if length <= 1e-12 || ramp <= 1e-12 || total <= 1e-12 {
        return cuts;
    }
    let steps = steps.max(1);
    for step in 1..=steps {
        let distance = ramp * step as f64 / steps as f64;
        for boundary in [distance, total - distance] {
            let t = (boundary - along) / length;
            if t > 1e-9 && t < 1.0 - 1e-9 {
                cuts.push(t);
            }
        }
    }
    cuts.sort_by(f64::total_cmp);
    cuts.dedup_by(|a, b| (*a - *b).abs() < 1e-9);
    cuts
}

/// Replace `{placeholder}` tokens in a G-code template.
pub fn render_template(template: &str, values: &[(&str, String)]) -> String {
    let mut out = String::with_capacity(template.len() + 16);
    let mut rest = template;
    while let Some(open) = rest.find('{') {
        out.push_str(&rest[..open]);
        let after = &rest[open + 1..];
        match after.find('}') {
            Some(close) => {
                let key = &after[..close];
                if let Some((_, value)) = values.iter().find(|(name, _)| *name == key) {
                    out.push_str(value);
                } else {
                    out.push('{');
                    out.push_str(key);
                    out.push('}');
                }
                rest = &after[close + 1..];
            }
            None => {
                out.push_str(&rest[open..]);
                rest = "";
                break;
            }
        }
    }
    out.push_str(rest);
    out.trim().to_string()
}

/// Emit a complete program.
pub fn emit(input: &GcodeInput, layers: &[PlannedLayer]) -> Result<(String, Stats)> {
    let mut emitter = Emitter::new(input);
    emitter.run(layers)?;
    Ok((emitter.out, emitter.stats))
}

struct Emitter<'a> {
    input: &'a GcodeInput<'a>,
    out: String,
    pos: Option<Point3>,
    layer_z: f64,
    retracted: bool,
    hopped: bool,
    /// Unit XY direction and length of the last printed segment, for the wipe move.
    last_extrusion: Option<([f64; 2], f64)>,
    had_extrusion: bool,
    fan: i32,
    /// Every wall of the current layer, for travel avoidance.
    layer_walls: Vec<Vec<Point>>,
    filament_area: f64,
    retract_mm: f64,
    layer_index: usize,
    /// Object whose block is open, for `EXCLUDE_OBJECT_START` and `M486 S`.
    current_object: Option<usize>,
    /// Feature type last written via `; TYPE:...`, emitted only when the role changes.
    current_type: Option<&'static str>,
    current_accel: Option<f64>,
    current_pa: Option<f64>,
    layer_speed_scale: f64,
    path_speed_cap: Option<f64>,
    /// Bead-width scale the solver asked for on the current path. 1.0 outside a
    /// solver-evaluated path.
    path_flow_scale: f64,
    /// True while the current path is a bridge, for bridge flow scaling.
    path_bridge: bool,
    solver: Option<crate::solver::pipeline::SolverPipeline>,
    solver_temp_c: Option<f64>,
    stats: Stats,
}

impl<'a> Emitter<'a> {
    fn new(input: &'a GcodeInput<'a>) -> Self {
        let filament_area = std::f64::consts::PI
            * (input.machine.profile.machine.filament_diameter_mm * 0.5).powi(2);
        let retract_mm = input
            .material
            .retract_mm(input.machine.profile.extruder.base_retract_mm);
        Emitter {
            input,
            out: String::with_capacity(1 << 20),
            pos: None,
            layer_z: 0.0,
            retracted: false,
            hopped: false,
            last_extrusion: None,
            had_extrusion: false,
            fan: i32::MIN,
            layer_walls: Vec::new(),
            filament_area,
            retract_mm,
            layer_index: 0,
            current_object: None,
            current_type: None,
            current_accel: None,
            current_pa: None,
            layer_speed_scale: 1.0,
            path_speed_cap: None,
            path_flow_scale: 1.0,
            path_bridge: false,
            solver: input.machine.profile.traits.clone().map(|traits| {
                let kin = if let Some(pitch) =
                    traits.motion.as_ref().and_then(|m| m.leadscrew_pitch_mm)
                {
                    crate::solver::kinematics_guard::EnvelopeKinematics::Leadscrew {
                        pitch_mm: pitch,
                        max_safe_rpm: 750.0,
                        backlash_mm: 0.04,
                    }
                } else if let Some(r) = input.machine.profile.bounds.bed_radius_mm {
                    crate::solver::kinematics_guard::EnvelopeKinematics::Delta {
                        bed_radius_mm: r,
                        outer_zone_fraction: 0.20,
                        edge_accel_floor: 0.55,
                    }
                } else {
                    crate::solver::kinematics_guard::EnvelopeKinematics::BeltCartesian
                };
                crate::solver::pipeline::SolverPipeline::new(
                    Some(traits),
                    kin,
                    input.material.nozzle_temp_c,
                    input.material.polymer,
                )
            }),
            solver_temp_c: None,
            stats: Stats::default(),
        }
    }

    fn line(&mut self, line: impl AsRef<str>) {
        self.out.push_str(line.as_ref());
        self.out.push('\n');
    }

    fn comment(&mut self, text: impl AsRef<str>) {
        self.out.push_str(&comment_text(text.as_ref()));
    }

    fn run(&mut self, layers: &[PlannedLayer]) -> Result<()> {
        self.define_objects();
        let start = self.render(&self.input.machine.profile.gcode.start);
        let end = self.render(&self.input.machine.profile.gcode.end);
        self.out.push_str(&start);
        self.out.push('\n');
        let cooling = &self.input.machine.profile.cooling;
        let material = self.input.material;
        if material.chamber_temp_c > 0.5 {
            if cooling.has_chamber_heater {
                self.line(format!("M141 S{:.0}", material.chamber_temp_c));
                self.line(format!(
                    "M191 S{:.0} ; wait for chamber",
                    material.chamber_temp_c
                ));
            } else {
                self.comment(format!(
                    "chamber target: {:.0} C (passive enclosure)",
                    material.chamber_temp_c
                ));
            }
        }
        if material.heat_soak_min > 0.01 {
            let soak_ms = (material.heat_soak_min * 60_000.0).round() as u64;
            self.line(format!(
                "G4 P{soak_ms} ; bed heat soak ({:.1} min)",
                material.heat_soak_min
            ));
        }
        if cooling.has_aux_fan {
            self.line(format!(
                "M106 P{} S0 ; aux fan off for first layers",
                cooling.aux_fan_index
            ));
        }
        if cooling.has_exhaust_fan {
            let pwm = fan_pwm(material.exhaust_fan_pct);
            self.line(format!(
                "M106 P{} S{pwm} ; chamber exhaust fan",
                cooling.exhaust_fan_index
            ));
        }
        // The start macro homes and heats, so the mesh runs after it. The macro must not
        // mesh too, or the bed is probed twice.
        if self.input.machine.profile.probe.mesh_in_gcode {
            let command = self.bed_mesh_command();
            self.line(format!("{command} ; bed mesh"));
        }
        self.line("M83 ; relative extrusion for the whole print");
        self.line("G92 E0");
        self.linear_advance();
        self.declare_objects();

        for (index, layer) in layers.iter().enumerate() {
            if let Some(safe_z) = layer.safe_travel_z_mm {
                if self.had_extrusion && !self.retracted {
                    self.retract()?;
                }
                let safe_z = self.quantize_z(safe_z);
                let safe_z = self.pos.map(|point| point.z.max(safe_z)).unwrap_or(safe_z);
                self.move_z(safe_z)?;
                if let Some(first) = layer.paths.first().and_then(|path| path.points.first()) {
                    self.travel_to(
                        Point3::new(first[0], first[1], safe_z),
                        self.travel_feed_mm_min(),
                        false,
                    )?;
                }
            }
            let print_index = layer.print_index;
            self.layer_index = print_index;
            let layer_z = self.quantize_z(layer.z);
            self.comment(format!("LAYER:{index}"));
            self.layer_marker_block(index, layer_z, layer)?;
            self.comment(format!("Z:{layer_z:.3}"));
            if let Some(summary) = &layer.auto_infill_summary {
                self.comment(format!("AUTO_INFILL:{summary}"));
            }
            self.layer_walls = layer.walls.clone();
            if self.pos.is_none() {
                if let Some(first_pt) = layer.paths.first().and_then(|p| p.points.first()).copied()
                {
                    let x = round_coord(first_pt[0]);
                    let y = round_coord(first_pt[1]);
                    let check = Point3::new(x, y, layer_z);
                    self.input.machine.check_point(check)?;
                    let feed = self.travel_feed_mm_min();
                    self.line(format!(
                        "G0 X{} Y{} F{}",
                        fmt_coord(x),
                        fmt_coord(y),
                        fmt_feed(feed)
                    ));
                    self.pos = Some(Point3::new(x, y, 0.0));
                    let dist = (x * x + y * y).sqrt();
                    self.stats.travel_moves += 1;
                    self.stats.travel_mm += dist;
                    self.stats.moves += 1;
                    let seconds = travel_seconds(dist, feed / 60.0, self.accel_mm_s2(), false);
                    self.add_role_time(RoleCategory::Travel, seconds);
                    self.stats.max_radius_mm = self.stats.max_radius_mm.max(check.radius());
                    self.stats.max_x_mm = self.stats.max_x_mm.max(x.abs());
                    self.stats.max_y_mm = self.stats.max_y_mm.max(y.abs());
                }
            }
            self.set_layer(layer_z)?;
            let base_fan = self.fan_pct(print_index);
            self.set_fan(base_fan)?;
            if self.input.machine.profile.cooling.has_aux_fan
                && print_index == self.input.material.disable_fan_first_layers as usize
                && self.input.material.aux_fan_pct > 0.5
            {
                let aux_idx = self.input.machine.profile.cooling.aux_fan_index;
                let aux_pwm = fan_pwm(self.input.material.aux_fan_pct);
                self.line(format!("M106 P{aux_idx} S{aux_pwm} ; aux fan"));
            }
            let bridge_fan = self.input.material.bridge_fan_pct.clamp(0.0, 100.0);
            let boost_pct = self.input.machine.profile.cooling.overhang_boost_pct;
            let lead_s = self.input.machine.profile.cooling.fan_lead_time_ms.max(0.0) / 1000.0;
            // Emit per-segment runs so the fan can follow an overhang across a path.
            let mut runs: Vec<crate::planner::PlannedPath> = Vec::with_capacity(layer.paths.len());
            for path in &layer.paths {
                runs.extend(overhang_runs(path));
            }
            let mut steps = Vec::with_capacity(runs.len());
            let mut reasons = Vec::with_capacity(runs.len());
            let mut boosted_runs = 0;
            for run in &runs {
                let boosted = self.input.overhang_cooling && run.overhang && boost_pct > 0.0;
                if boosted {
                    boosted_runs += 1;
                }
                reasons.push(if run.bridge {
                    FanReason::Bridge
                } else if boosted {
                    FanReason::Overhang
                } else {
                    FanReason::Base
                });
                let throttle = crate::thermal::volumetric::throttle(
                    self.requested_feed_for(run.role),
                    run.width_mm,
                    layer.thickness_mm,
                    self.input.flow.effective / self.material_flow(),
                );
                if throttle.limited() {
                    self.stats.flow_limited_paths += 1;
                    if self.stats.flow_limited_paths == 1
                        || throttle.limited_mm_s < self.stats.flow_limited_min_mm_s
                    {
                        self.stats.flow_limited_min_mm_s = throttle.limited_mm_s;
                    }
                }
                steps.push(FanStep {
                    fan: path_fan(base_fan, run.bridge, boosted, bridge_fan, boost_pct),
                    duration_s: self.path_duration_s(run, layer.thickness_mm),
                });
            }
            // One bridging region prints as short runs (a supported piece, a span, another
            // supported piece, ...). Hold the bridge fan across a run that follows a span
            // within about one blower response time, so the fan does not drop and spin up
            // again between neighbouring spans. The hold never lowers a run either.
            const BRIDGE_HOLD_S: f64 = 1.0;
            let mut last_bridge_end: Option<f64> = None;
            let mut elapsed_s = 0.0;
            for (index, (run, step)) in runs.iter().zip(steps.iter_mut()).enumerate() {
                if run.bridge {
                    step.fan = bridge_fan;
                    last_bridge_end = Some(elapsed_s + step.duration_s);
                } else if last_bridge_end.is_some_and(|end| elapsed_s - end <= BRIDGE_HOLD_S)
                    && step.fan < bridge_fan
                {
                    // The hold raises this run to the bridge fan, so it is a bridge raise.
                    step.fan = bridge_fan;
                    reasons[index] = FanReason::Bridge;
                }
                elapsed_s += step.duration_s;
            }
            let min_layer_time_s = self.input.machine.profile.cooling.min_layer_time_s;
            let raw_layer_time_s: f64 = steps.iter().map(|s| s.duration_s).sum();
            self.layer_speed_scale = if print_index > 0
                && min_layer_time_s > 0.0
                && raw_layer_time_s > 1e-6
                && raw_layer_time_s < min_layer_time_s
            {
                let scale = (raw_layer_time_s / min_layer_time_s).clamp(0.05, 1.0);
                for step in &mut steps {
                    step.duration_s /= scale;
                }
                scale
            } else {
                1.0
            };
            let commands = plan_fan_commands(&steps, lead_s);
            // The lead time can raise the fan on the path before the one that needs it.
            // Give that command the reason of the path it prepares for, so each counter
            // names the cause and not the path that carries the command.
            let mut command_reasons = reasons.clone();
            for index in 0..steps.len().saturating_sub(1) {
                if steps[index + 1].fan > steps[index].fan + 1e-9
                    && steps[index].duration_s >= lead_s
                {
                    command_reasons[index] = reasons[index + 1];
                }
            }
            self.stats.overhang_paths += boosted_runs;
            let base_temp_c = self.input.material.nozzle_temp_c;
            let temp_cmds = if print_index > 0 && self.solver.is_some() {
                let temp_segs: Vec<crate::solver::dynamic_temp::TempSegment> = runs
                    .iter()
                    .zip(&steps)
                    .map(|(run, step)| {
                        let mut len_mm: f64 =
                            run.points.windows(2).map(|w| distance2(w[0], w[1])).sum();
                        if run.closed && run.points.len() >= 2 {
                            len_mm += distance2(*run.points.last().unwrap(), run.points[0]);
                        }
                        let flow_mm3_s = if step.duration_s > 1e-6 {
                            (len_mm * run.width_mm * layer.thickness_mm) / step.duration_s
                        } else {
                            0.0
                        };
                        crate::solver::dynamic_temp::TempSegment {
                            duration_s: step.duration_s,
                            flow_mm3_s,
                            is_overhang_or_bridge: run.overhang || run.bridge,
                            is_outer_wall: matches!(run.role, Role::OuterPerimeter),
                        }
                    })
                    .collect();
                self.solver
                    .as_ref()
                    .map(|s| s.plan_layer_temps(&temp_segs, base_temp_c))
                    .unwrap_or_default()
            } else {
                Vec::new()
            };
            let mut temp_cmd_idx = 0usize;
            for (run_idx, (run, fan)) in runs.iter().zip(commands.iter()).enumerate() {
                while temp_cmd_idx < temp_cmds.len()
                    && temp_cmds[temp_cmd_idx].segment_index <= run_idx
                {
                    let target = temp_cmds[temp_cmd_idx].target_temp_c;
                    let cur = self.solver_temp_c.unwrap_or(base_temp_c);
                    if (target - cur).abs() >= 0.5 {
                        self.line(format!("M104 S{target:.0} ; dynamic temp lookahead"));
                        self.solver_temp_c = Some(target);
                    }
                    temp_cmd_idx += 1;
                }
                // Mark feature roles so the preview can colour outer walls, inner walls,
                // solid/sparse infill, overhangs, bridges, brim, and tree supports apart.
                let feature_type = match run.role {
                    Role::Support => "support",
                    Role::SupportInterface => "support_interface",
                    Role::Ironing => "ironing",
                    Role::Skirt => "skirt",
                    Role::Brim => "brim",
                    _ if run.bridge => "bridge",
                    Role::OuterPerimeter if run.overhang => "overhang",
                    Role::OuterPerimeter => "outer_wall",
                    Role::InnerPerimeter => "inner_wall",
                    Role::SolidInfill => "solid_fill",
                    Role::SparseInfill => "sparse_fill",
                };
                if self.current_type != Some(feature_type) {
                    self.comment(format!("TYPE:{feature_type}"));
                    self.current_type = Some(feature_type);
                }
                self.select_object(run.object);
                if self.fan_differs(*fan) {
                    self.set_fan(*fan)?;
                    if *fan > base_fan + 0.5 {
                        match command_reasons[run_idx] {
                            FanReason::Overhang => self.stats.overhang_boosts += 1,
                            FanReason::Bridge => self.stats.bridge_boosts += 1,
                            FanReason::Base => {}
                        }
                    }
                }
                let accel_cfg = &self.input.machine.profile.motion.accel;
                let feature_accel = if print_index == 0 && accel_cfg.first_layer_mm_s2.is_some() {
                    accel_cfg.first_layer_mm_s2
                } else {
                    match run.role {
                        Role::OuterPerimeter if run.overhang => {
                            accel_cfg.overhang_mm_s2.or(accel_cfg.outer_wall_mm_s2)
                        }
                        Role::OuterPerimeter | Role::Skirt | Role::Brim => {
                            accel_cfg.outer_wall_mm_s2
                        }
                        Role::InnerPerimeter => accel_cfg.inner_wall_mm_s2,
                        Role::SolidInfill
                        | Role::SparseInfill
                        | Role::Support
                        | Role::SupportInterface
                        | Role::Ironing => accel_cfg.infill_mm_s2,
                    }
                };
                let target_accel = feature_accel.or_else(|| {
                    self.current_accel
                        .map(|_| self.input.machine.profile.motion.max_accel_mm_s2)
                });
                if let Some(accel) = target_accel {
                    self.set_accel(accel);
                }
                if let Some(pa) = feature_pressure_advance(
                    index,
                    run.role,
                    run.overhang,
                    &self.input.machine.profile.extruder.pressure_advance,
                ) {
                    self.set_pressure_advance(pa);
                }
                self.path_speed_cap = if print_index > 0 {
                    path_speed_cap_for(run, &self.input.machine.profile.speeds)
                } else {
                    None
                };
                if print_index > 0 && self.solver.is_some() && !run.points.is_empty() {
                    let n_pts = run.points.len() as f64;
                    let cx = run.points.iter().map(|p| p[0]).sum::<f64>() / n_pts;
                    let cy = run.points.iter().map(|p| p[1]).sum::<f64>() / n_pts;
                    let mut length_mm: f64 =
                        run.points.windows(2).map(|w| distance2(w[0], w[1])).sum();
                    if run.closed && run.points.len() >= 2 {
                        length_mm += distance2(*run.points.last().unwrap(), run.points[0]);
                    }
                    let p0 = run.points[0];
                    let p1 = *run.points.last().unwrap_or(&p0);
                    let dx = p1[0] - p0[0];
                    let dy = p1[1] - p0[1];
                    let overhang_normal_xy = if dx * dx + dy * dy > 1e-6 {
                        [dy, -dx]
                    } else {
                        [cx, cy]
                    };
                    let est_t = self.path_time_s(run, layer.thickness_mm).max(1e-4);
                    let req_speed = (length_mm / est_t).clamp(5.0, 1000.0);
                    let req_accel =
                        target_accel.unwrap_or(self.input.machine.profile.motion.max_accel_mm_s2);
                    let eval = self.solver.as_mut().map(|s| {
                        s.evaluate_path_with_points(
                            crate::solver::pipeline::PathEvalInput {
                                centroid_xy: [cx, cy],
                                length_mm,
                                width_mm: run.width_mm,
                                layer_height_mm: layer.thickness_mm,
                                requested_speed_mm_s: req_speed,
                                requested_accel_mm_s2: req_accel,
                                is_outer_wall: matches!(run.role, Role::OuterPerimeter),
                                is_overhang_or_bridge: run.overhang || run.bridge,
                                overhang_normal_xy,
                            },
                            &run.points,
                            run.closed,
                        )
                    });
                    if let Some(out) = eval {
                        if out.speed_mm_s < req_speed - 0.1 {
                            self.path_speed_cap = Some(match self.path_speed_cap {
                                Some(cap) => cap.min(out.speed_mm_s),
                                None => out.speed_mm_s,
                            });
                        }
                        // Weld-time flow boost: a wider bead on this path, so the
                        // emitted `E` and the melt ceiling both use it.
                        self.path_flow_scale = out.flow_multiplier;
                        if (out.accel_mm_s2 - req_accel).abs() > 1.0 {
                            self.set_accel(out.accel_mm_s2);
                        }
                        if out.fan_delta_pct.abs() > 0.5 {
                            let adj_fan = solver_fan(
                                *fan,
                                out.fan_delta_pct,
                                self.input.material.fan_max_pct,
                                run.bridge,
                            );
                            if self.fan_differs(adj_fan) {
                                self.set_fan(adj_fan)?;
                            }
                        }
                    }
                }
                if run.closed && run.role == Role::OuterPerimeter {
                    if let Some(seam) = run.points.first() {
                        self.comment(format!(
                            "SEAM: {:.3} {:.3}",
                            round_coord(seam[0]),
                            round_coord(seam[1])
                        ));
                    }
                }
                self.path_bridge = run.bridge;
                self.emit_path(run, layer.thickness_mm)?;
                self.path_speed_cap = None;
                self.path_flow_scale = 1.0;
                self.path_bridge = false;
            }
            if self.fan_differs(base_fan) {
                self.set_fan(base_fan)?;
            }
            if print_index > 0 {
                if let Some(cur) = self.solver_temp_c {
                    if (cur - base_temp_c).abs() >= 0.5 {
                        self.line(format!("M104 S{base_temp_c:.0} ; restore base temp"));
                        self.solver_temp_c = Some(base_temp_c);
                    }
                }
            }
            if print_index == 0 {
                self.first_layer_temperature_drop();
            }
            self.layer_speed_scale = 1.0;
            self.stats.layers += 1;
            self.stats.max_z_mm = self.stats.max_z_mm.max(layer.z);
        }

        self.close_object();
        if !self.input.objects.is_empty()
            && self.input.machine.profile.machine.firmware == Firmware::Marlin
        {
            self.line("M486 S-1 ; no object is printing");
        }
        if self.input.machine.profile.cooling.has_aux_fan {
            self.line(format!(
                "M106 P{} S0 ; aux fan off",
                self.input.machine.profile.cooling.aux_fan_index
            ));
        }
        if self.input.machine.profile.cooling.has_exhaust_fan {
            let end_pwm = fan_pwm(self.input.material.end_exhaust_fan_pct);
            self.line(format!(
                "M106 P{} S{end_pwm} ; post-print fume exhaust",
                self.input.machine.profile.cooling.exhaust_fan_index
            ));
        }
        self.out.push_str(&end);
        self.out.push('\n');
        // The header states the estimate, so the body is written first and the header is
        // put in front of it once the time, mass and cost totals are known.
        self.finish_estimate();
        let body = std::mem::take(&mut self.out);
        self.header(layers);
        self.out.push_str(&body);
        Ok(())
    }

    /// True when the mesh covers only the printed objects: Klipper, an Eddy probe, the
    /// adaptive flag and at least one defined object. Without objects Klipper falls back
    /// to the full bed, so the plain command is used instead. Only called when
    /// `probe.mesh_in_gcode` is set.
    fn adaptive_mesh(&self) -> bool {
        let probe = &self.input.machine.profile.probe;
        matches!(probe.probe_type.as_str(), "eddy" | "load_cell")
            && probe.adaptive_mesh
            && self.input.machine.profile.machine.firmware == Firmware::Klipper
            && !self.input.objects.is_empty()
    }

    /// The mesh command this file runs. Klipper probes with `BED_MESH_CALIBRATE`,
    /// Marlin with `G29`.
    fn bed_mesh_command(&self) -> String {
        match self.input.machine.profile.machine.firmware {
            Firmware::Klipper => {
                if self.adaptive_mesh() {
                    format!(
                        "BED_MESH_CALIBRATE ADAPTIVE=1 ADAPTIVE_MARGIN={:.1}",
                        self.input.machine.profile.probe.adaptive_margin_mm
                    )
                } else {
                    "BED_MESH_CALIBRATE".to_string()
                }
            }
            Firmware::Marlin => "G29".to_string(),
        }
    }

    /// Klipper needs every object defined before the first `EXCLUDE_OBJECT_START`, and
    /// the definitions are what make `BED_MESH_CALIBRATE ADAPTIVE=1` probe only the
    /// printed area. Marlin gets its object list after the start macro instead.
    fn define_objects(&mut self) {
        let objects = self.input.objects;
        if objects.is_empty() {
            return;
        }
        if self.input.machine.profile.machine.firmware != Firmware::Klipper {
            return;
        }
        for object in objects {
            self.line(format!(
                "EXCLUDE_OBJECT_DEFINE NAME={} CENTER={} POLYGON={}",
                object.name,
                object.center_text(),
                object.polygon()
            ));
        }
    }

    /// Marlin needs its object list after the start macro, before the first move that
    /// prints an object. `M486 A` names the objects in plate order.
    fn declare_objects(&mut self) {
        if self.input.objects.is_empty()
            || self.input.machine.profile.machine.firmware != Firmware::Marlin
        {
            return;
        }
        for object in self.input.objects {
            self.line(format!("M486 A\"{}\"", object.name));
        }
    }

    /// Marlin linear advance from the material profile. Klipper sets pressure advance in
    /// its start macro, so nothing is emitted there.
    fn linear_advance(&mut self) {
        if self.input.machine.profile.machine.firmware != Firmware::Marlin {
            return;
        }
        if let Some(k) = self.input.material.linear_advance_k {
            self.line(format!("M900 K{k:.3} ; linear advance"));
        }
    }

    /// Open the block for one object, closing the previous one first. A path with no
    /// object (support) closes the block and prints outside every object.
    fn select_object(&mut self, object: Option<usize>) {
        if object == self.current_object {
            return;
        }
        self.close_object();
        if let Some(index) = object {
            if let Some(plate_object) = self.input.objects.get(index) {
                match self.input.machine.profile.machine.firmware {
                    Firmware::Klipper => {
                        self.line(format!("EXCLUDE_OBJECT_START NAME={}", plate_object.name));
                    }
                    Firmware::Marlin => {
                        self.line(format!("M486 S{index}"));
                    }
                }
            }
        }
        self.current_object = object;
    }

    fn close_object(&mut self) {
        if let Some(index) = self.current_object.take() {
            if let Some(plate_object) = self.input.objects.get(index) {
                if self.input.machine.profile.machine.firmware == Firmware::Klipper {
                    self.line(format!("EXCLUDE_OBJECT_END NAME={}", plate_object.name));
                }
            }
        }
    }

    fn render(&self, template: &str) -> String {
        let material = self.input.material;
        // End macros lift to the model top plus 20 mm, clamped to the machine ceiling,
        // so a relative +20 can never push Z out of range on a tall part.
        let safe_z =
            (self.input.model.size_mm[2] + 20.0).min(self.input.machine.profile.bounds.max_z_mm);
        render_template(
            template,
            &[
                (
                    "bed_temp",
                    format!("{:.0}", material.first_layer_bed_temp_c),
                ),
                (
                    "nozzle_temp",
                    format!("{:.0}", material.first_layer_nozzle_temp_c),
                ),
                ("safe_z", format!("{safe_z:.3}")),
                ("machine", self.input.machine.profile.machine.name.clone()),
                ("material", material.name.clone()),
            ],
        )
    }

    fn header(&mut self, layers: &[PlannedLayer]) {
        let layer_count = layers.len();
        let machine = &self.input.machine.profile.machine;
        let material = self.input.material;
        let kinematics = match machine.kinematics {
            Kinematics::Delta => "delta",
            Kinematics::Cartesian => "cartesian",
        };
        let firmware = match machine.firmware {
            Firmware::Klipper => "klipper",
            Firmware::Marlin => "marlin",
        };
        let settings = self.input.settings;
        let speeds = &self.input.machine.profile.speeds;
        let motion = &self.input.machine.profile.motion;
        let extruder = &self.input.machine.profile.extruder;
        self.comment(format!(
            "generated by SliceBear {}",
            env!("CARGO_PKG_VERSION")
        ));
        self.comment(format!(
            "speeds: perimeter {:.1} mm/s, outer {:.1}, infill {:.1}, solid {:.1}, first layer {:.1}, travel {:.1}, max {:.1}",
            speeds.perimeter_mm_s,
            speeds.external_perimeter_mm_s,
            speeds.infill_mm_s,
            speeds.solid_infill_mm_s,
            speeds.first_layer_mm_s,
            motion.travel_speed_mm_s,
            motion.max_print_speed_mm_s
        ));
        if material.fan_max_pct <= 0.5 && material.bridge_fan_pct <= 0.5 {
            self.comment("fan: off for every layer");
        } else {
            self.comment(format!(
                "fan: min {:.0}%, max {:.0}%, bridge {:.0}%, {}",
                material.fan_min_pct,
                material.fan_max_pct,
                material.bridge_fan_pct,
                fan_schedule(
                    material.disable_fan_first_layers,
                    material.full_fan_speed_layer,
                    material.fan_min_pct,
                    material.fan_max_pct
                )
            ));
        }
        if self.retract_mm > 0.0 {
            self.comment(format!(
                "retraction: G1 E- {:.3} mm at {:.1} mm/s, min travel {:.2} mm, crossing only {}, z-hop {:.3} mm (explicit; firmware retraction not used)",
                self.retract_mm,
                extruder.retract_speed_mm_s,
                extruder.retract_min_travel_mm,
                extruder.retract_on_crossing_only,
                motion.hop_height_mm()
            ));
            if material.wipe_mm > 0.0 {
                self.comment(format!(
                    "wipe: {:.3} mm back along the last printed path after each retraction at {:.1} mm/s",
                    material.wipe_mm, extruder.retract_speed_mm_s
                ));
            } else {
                self.comment("wipe: off");
            }
        } else {
            self.comment("retraction: off");
        }
        let support = self.input.support;
        if support.enabled {
            self.comment(format!(
                "supports: on (tree, trunk {:.1} mm, branch spacing {:.1} mm, tip drift {:.1} mm, clearance {:.1} mm, z gap {:.2} mm, overhang {:.0} deg)",
                support.trunk_diameter_mm,
                support.branch_spacing_mm,
                support.max_tip_drift_mm,
                support.clearance_mm,
                support.z_gap_mm,
                support.critical_overhang_deg
            ));
            self.comment(format!(
                "support body: hollow shell (2 walls on trunks, 1 wall on tips, {:.3} mm line), solid first-layer pad + {:.1} mm brim; body speed {:.1} mm/s; interface {} layer(s) at {:.2} mm spacing ({:.1} mm/s)",
                support.extrusion_width_mm,
                SUPPORT_BRIM_MM,
                speeds.perimeter_mm_s,
                support.interface_layers,
                support.interface_spacing_mm,
                speeds.solid_infill_mm_s
            ));
        } else {
            self.comment("supports: off");
        }
        // Keep the thumbnails near the top: Mainsail, Fluidd and KlipperScreen read only
        // the header when Moonraker builds file metadata.
        crate::thumbnail::append_gcode(&mut self.out, layers);
        self.comment(format!(
            "machine: {} ({} / {})",
            machine.name, kinematics, firmware
        ));
        self.comment(format!(
            "material: {} (nozzle {:.0} C, first layer {:.0} C, bed {:.0} C, first layer bed {:.0} C)",
            material.name,
            material.nozzle_temp_c,
            material.first_layer_nozzle_temp_c,
            material.bed_temp_c,
            material.first_layer_bed_temp_c
        ));
        self.comment(format!(
            "preset: {} (layer {:.3} mm, first layer {:.3} mm, {} perimeters, {:.0}% {}, skin {}/{})",
            self.input.preset.label(),
            settings.layer_height_mm,
            settings.first_layer_height_mm,
            settings.perimeters,
            settings.infill_density * 100.0,
            settings.infill_pattern.label(),
            settings.top_solid_layers,
            settings.bottom_solid_layers
        ));
        self.comment(format!(
            "perimeters: {} engine, {} ordering",
            if settings.arachne {
                "arachne"
            } else {
                "classic"
            },
            settings.wall_ordering.label()
        ));
        if settings.scarf_seams {
            self.comment(format!(
                "scarf seams: {:.1} mm ramp, {} steps, {} position",
                settings.scarf_length_mm,
                settings.scarf_steps,
                settings.seam_position.label()
            ));
        }
        if settings.reverse_on_odd_overhangs {
            self.comment("overhangs: outer wall reverses direction on odd layers");
        }
        if self.input.adaptive {
            self.comment("adaptive layer height: on (surface-slope)");
        }
        if settings.auto_brim_mm > 0.0 {
            self.comment(format!("brim: {:.2} mm", settings.auto_brim_mm));
        }
        if settings.first_layer_z_offset_mm.abs() > 1e-9 {
            self.comment(format!(
                "first layer z offset: {:.3} mm",
                settings.first_layer_z_offset_mm
            ));
        }
        if settings.avoid_crossing_perimeters {
            self.comment("travel: avoids crossing perimeters");
        }
        if (self.input.material.flow_ratio - 1.0).abs() > 1e-4
            || (self.input.material.first_layer_flow_ratio - 1.0).abs() > 1e-4
        {
            self.comment(format!(
                "extrusion: width {:.3} mm, first layer width {:.3} mm, filament {:.3} mm, flow {:.0}% (first layer {:.0}%)",
                settings.width_mm,
                settings.first_layer_width_mm,
                machine.filament_diameter_mm,
                self.input.material.flow_ratio * 100.0,
                self.input.material.flow_ratio * self.input.material.first_layer_flow_ratio * 100.0
            ));
        } else {
            self.comment(format!(
                "extrusion: width {:.3} mm, first layer width {:.3} mm, filament {:.3} mm",
                settings.width_mm, settings.first_layer_width_mm, machine.filament_diameter_mm
            ));
        }
        self.comment(format!(
            "flow limit: {:.3} mm3/s (machine {:.3}, material {:.3})",
            self.input.flow.effective, self.input.flow.machine, self.input.flow.material
        ));
        if self.input.machine.profile.machine.firmware == Firmware::Marlin {
            if let Some(k) = self.input.material.linear_advance_k {
                self.comment(format!("linear advance: K {k:.3}"));
            }
        }
        if !self.input.objects.is_empty() {
            let names: Vec<&str> = self
                .input
                .objects
                .iter()
                .map(|object| object.name.as_str())
                .collect();
            self.comment(format!("objects: {} ({})", names.len(), names.join(", ")));
        }
        if self.input.machine.profile.probe.mesh_in_gcode {
            self.comment(format!(
                "bed mesh: {} (in G-code; the start macro must not mesh)",
                self.bed_mesh_command()
            ));
            if self.adaptive_mesh() {
                let min_x = self
                    .input
                    .objects
                    .iter()
                    .map(|object| object.min[0])
                    .fold(f64::INFINITY, f64::min);
                let max_x = self
                    .input
                    .objects
                    .iter()
                    .map(|object| object.max[0])
                    .fold(f64::NEG_INFINITY, f64::max);
                let min_y = self
                    .input
                    .objects
                    .iter()
                    .map(|object| object.min[1])
                    .fold(f64::INFINITY, f64::min);
                let max_y = self
                    .input
                    .objects
                    .iter()
                    .map(|object| object.max[1])
                    .fold(f64::NEG_INFINITY, f64::max);
                self.comment(format!(
                    "bed mesh area: x {min_x:.3}..{max_x:.3}, y {min_y:.3}..{max_y:.3} ({} object(s))",
                    self.input.objects.len()
                ));
            }
        }
        self.comment(format!(
            "envelope: {}",
            self.input.machine.envelope_summary()
        ));
        self.comment(format!(
            "z ceiling: {:.3} mm/s",
            self.input.machine.max_z_feed_mm_s()
        ));
        if self.input.overhang_cooling {
            self.comment(format!(
                "cooling: {} (overhang boost {:.0}%, blower lead {:.0} ms)",
                self.input.machine.profile.cooling.cooling_type,
                self.input.machine.profile.cooling.overhang_boost_pct,
                self.input.machine.profile.cooling.fan_lead_time_ms
            ));
        }
        if motion.arc_fitting.enabled {
            self.comment(format!(
                "arc fitting: on (chordal tolerance {:.3} mm, radius {:.1}..{:.1} mm)",
                motion.arc_fitting.chordal_tolerance_mm,
                motion.arc_fitting.min_radius_mm,
                motion.arc_fitting.max_radius_mm
            ));
        }
        if motion.hop_height_mm() > 0.0 {
            self.comment(format!(
                "z-hop: {} {:.3} mm{}",
                motion.hop_type(),
                motion.hop_height_mm(),
                if motion
                    .zhop
                    .as_ref()
                    .is_some_and(|zhop| zhop.quantize_to_leadscrew)
                {
                    format!(
                        " (leadscrew step {:.3} mm)",
                        motion.zhop.as_ref().unwrap().leadscrew_step_mm
                    )
                } else {
                    String::new()
                }
            ));
        }
        self.comment(format!(
            "model: {} ({} triangles, {:.3} x {:.3} x {:.3} mm)",
            self.input.model.name,
            self.input.model.triangles,
            self.input.model.size_mm[0],
            self.input.model.size_mm[1],
            self.input.model.size_mm[2]
        ));
        self.comment(format!("layers: {layer_count}"));
        if !self.input.markers.is_empty() {
            let markers: Vec<String> = self
                .input
                .markers
                .iter()
                .map(|marker| format!("{} at layer {}", marker.kind.label(), marker.layer))
                .collect();
            self.comment(format!("layer markers: {}", markers.join(", ")));
        }
        let cost = if self.stats.cost > 0.0 {
            format!(
                ", cost about {}",
                format_cost(self.stats.cost, &material.currency)
            )
        } else {
            String::new()
        };
        self.comment(format!(
            "estimate: {} print, {:.2} g filament{} (moves only; start/end macros and heating excluded)",
            format_duration(self.stats.print_seconds),
            self.stats.filament_g,
            cost
        ));
    }

    fn first_layer_temperature_drop(&mut self) {
        let material = self.input.material;
        if (material.nozzle_temp_c - material.first_layer_nozzle_temp_c).abs() > 0.5 {
            let value = format!("M104 S{:.0}", material.nozzle_temp_c);
            self.line(value);
        }
        if (material.bed_temp_c - material.first_layer_bed_temp_c).abs() > 0.5 {
            let value = format!("M140 S{:.0}", material.bed_temp_c);
            self.line(value);
        }
    }

    fn fan_pct(&self, index: usize) -> f64 {
        let material = self.input.material;
        let disable = material.disable_fan_first_layers as usize;
        let full = material.full_fan_speed_layer as usize;
        if index < disable {
            return 0.0;
        }
        if full <= disable {
            return material.fan_max_pct;
        }
        let span = (full - disable) as f64;
        let t = ((index - disable) as f64 / span).min(1.0);
        material.fan_min_pct + (material.fan_max_pct - material.fan_min_pct) * t
    }

    fn fan_differs(&self, percent: f64) -> bool {
        fan_pwm(percent) != self.fan
    }

    fn set_fan(&mut self, percent: f64) -> Result<()> {
        let percent = percent.clamp(0.0, 100.0);
        let value = fan_pwm(percent);
        if value == self.fan {
            return Ok(());
        }
        self.fan = value;
        let mut line = format!("M106 S{value}");
        if self.input.machine.is_cpap() && value > 0 {
            line.push_str(&format!(
                " ; CPAP {:.1} deg",
                self.input.machine.cpap_angle_deg(percent)
            ));
        }
        self.line(line);
        Ok(())
    }

    fn travel_feed_mm_min(&self) -> f64 {
        self.input.machine.profile.motion.travel_speed_mm_s * 60.0
    }

    fn retract_feed_mm_min(&self) -> f64 {
        self.input.machine.profile.extruder.retract_speed_mm_s * 60.0
    }

    fn quantize_z(&self, z: f64) -> f64 {
        self.input.machine.profile.motion.quantize_z(z)
    }

    /// Park safely and emit the requested pause or filament swap commands at the
    /// start of a layer. The next layer's first path is reached above the print,
    /// then `set_layer` lowers the nozzle to the layer height.
    fn layer_marker_block(
        &mut self,
        index: usize,
        layer_z: f64,
        layer: &PlannedLayer,
    ) -> Result<()> {
        let mut markers: Vec<LayerMarker> = self
            .input
            .markers
            .iter()
            .copied()
            .filter(|marker| marker.layer == index)
            .collect();
        markers.sort_unstable();
        markers.dedup();
        if markers.is_empty() {
            return Ok(());
        }
        self.close_object();
        if self.had_extrusion && !self.retracted {
            self.retract()?;
        }
        self.hopped = false;
        let center = self.input.machine.target_center();
        let park_xy = [round_coord(center[0]), round_coord(center[1])];
        let ceiling = self.input.machine.profile.bounds.max_z_mm;
        let mut park_z = self.quantize_z((layer_z + 20.0).min(ceiling));
        if park_z < layer_z {
            park_z = layer_z;
        }
        let from = self.pos.unwrap_or(Point3::new(0.0, 0.0, layer_z));
        while park_z > layer_z + 1e-9 {
            let target = Point3::new(from.x, from.y, park_z);
            if self.input.machine.check_move(from, target).is_ok() {
                break;
            }
            park_z = self.quantize_z(park_z - 1.0);
        }
        self.comment(format!(
            "PARK: layer {index} at z {park_z:.3} xy {:.3} {:.3}",
            park_xy[0], park_xy[1]
        ));
        self.move_z(park_z)?;
        self.travel_to(
            Point3::new(park_xy[0], park_xy[1], park_z),
            self.travel_feed_mm_min(),
            false,
        )?;
        let firmware = self.input.machine.profile.machine.firmware;
        for marker in &markers {
            self.comment(format!(
                "MARKER: {} at layer {}",
                marker.kind.label(),
                marker.layer
            ));
            self.line("M400 ; wait for moves before layer marker");
            let custom = match marker.kind {
                LayerMarkerKind::Pause => self.input.machine.profile.gcode.pause.trim().to_string(),
                LayerMarkerKind::FilamentChange => self
                    .input
                    .machine
                    .profile
                    .gcode
                    .filament_change
                    .trim()
                    .to_string(),
            };
            if !custom.is_empty() {
                let rendered = self.render(&custom);
                for line in rendered.trim_matches('\n').lines() {
                    self.line(line);
                }
            } else {
                match (firmware, marker.kind) {
                    (Firmware::Klipper, LayerMarkerKind::Pause) => {
                        self.line(format!(
                            "PAUSE ; pause at layer {} (send RESUME to continue)",
                            marker.layer
                        ));
                    }
                    (Firmware::Klipper, LayerMarkerKind::FilamentChange) => {
                        self.line(format!(
                            "PAUSE ; change filament at layer {}, then send RESUME",
                            marker.layer
                        ));
                    }
                    (Firmware::Marlin, LayerMarkerKind::Pause) => {
                        self.line(format!(
                            "M0 Pause at layer {} ; resume from the printer display",
                            marker.layer
                        ));
                    }
                    (Firmware::Marlin, LayerMarkerKind::FilamentChange) => {
                        self.line(format!("M600 ; change filament at layer {}", marker.layer));
                    }
                }
            }
        }
        self.line("G90 ; restore absolute XYZ after layer marker");
        self.line("M83 ; restore relative extrusion after layer marker");
        if let Some(first) = layer.paths.first().and_then(|path| path.points.first()) {
            let first = [round_coord(first[0]), round_coord(first[1])];
            let center_point = self
                .pos
                .unwrap_or(Point3::new(park_xy[0], park_xy[1], park_z));
            let mut resume_z = park_z;
            while resume_z > layer_z + 1e-9
                && self
                    .input
                    .machine
                    .check_move(center_point, Point3::new(first[0], first[1], resume_z))
                    .is_err()
            {
                resume_z = self.quantize_z(resume_z - 1.0);
            }
            if resume_z < layer_z {
                resume_z = layer_z;
            }
            if (resume_z - park_z).abs() > 1e-9 {
                self.move_z(resume_z)?;
            }
            self.travel_to(
                Point3::new(first[0], first[1], resume_z),
                self.travel_feed_mm_min(),
                false,
            )?;
        }
        self.comment(format!("RESUME: layer {index}"));
        self.hopped = false;
        Ok(())
    }

    fn set_layer(&mut self, z: f64) -> Result<()> {
        // Seal the previous layer before the Z move so the seam cannot ooze.
        if self.had_extrusion && !self.retracted {
            self.retract()?;
        }
        self.hopped = false;
        // A new layer has no printed segment at this Z, so its first travel has nothing
        // to wipe against.
        self.last_extrusion = None;
        self.layer_z = self.quantize_z(z);
        self.move_z(self.layer_z)
    }

    fn move_z(&mut self, z: f64) -> Result<()> {
        let z = self.quantize_z(z);
        let feed = self.input.machine.max_z_feed_mm_min();
        let mut distance = 0.0;
        match self.pos {
            Some(from) => {
                if (from.z - z).abs() < 1e-9 {
                    return Ok(());
                }
                distance = (from.z - z).abs();
                let to = Point3::new(from.x, from.y, z);
                self.input.machine.check_move(from, to)?;
                self.line(format!("G0 Z{} F{}", fmt_coord(z), fmt_feed(feed)));
                self.pos = Some(to);
            }
            None => {
                // The start macro leaves the nozzle at an unknown height, so the first
                // layer must always be commanded explicitly.
                self.input.machine.check_point(Point3::new(0.0, 0.0, z))?;
                self.line(format!("G0 Z{} F{}", fmt_coord(z), fmt_feed(feed)));
                self.pos = Some(Point3::new(0.0, 0.0, z));
            }
        }
        self.stats.moves += 1;
        let seconds = move_seconds(distance, feed / 60.0, self.accel_mm_s2());
        self.add_role_time(RoleCategory::Travel, seconds);
        Ok(())
    }

    fn travel(&mut self, to: Point, crosses_boundary: bool) -> Result<()> {
        let Some(from) = self.pos else {
            return Ok(());
        };
        let to = [round_coord(to[0]), round_coord(to[1])];
        let distance = distance2([from.x, from.y], to);
        if distance < 1e-9 {
            return Ok(());
        }
        let travel_mm_s = (self.travel_feed_mm_min() / 60.0).max(1.0);
        if let Some(solver) = &mut self.solver {
            solver.record_travel(distance / travel_mm_s);
        }
        let extruder = &self.input.machine.profile.extruder;
        let retract_min = extruder.retract_min_travel_mm;
        let first_layer_micro_step = self.layer_index == 0
            && !crosses_boundary
            && distance <= self.input.settings.first_layer_width_mm * 2.5;
        let wants_retract =
            (!extruder.retract_on_crossing_only || crosses_boundary) && !first_layer_micro_step;
        let motion = &self.input.machine.profile.motion;
        let hop_height = motion.hop_height_mm();
        // Choose the route before the hop: a sloped or spiral hop writes its own moves and
        // would otherwise leave the detour unused.
        if self.input.settings.avoid_crossing_perimeters && self.had_extrusion {
            let target = Point3::new(to[0], to[1], self.layer_z);
            let waypoints = self.boundary_detour(from, target);
            if !waypoints.is_empty() {
                if self.had_extrusion && distance > retract_min && wants_retract {
                    self.retract()?;
                    self.wipe()?;
                    if let Some(high) = self.hop_target(hop_height) {
                        self.move_z(high)?;
                        self.stats.hop_moves += 1;
                        self.hopped = true;
                    }
                }
                let z = self.pos.map(|point| point.z).unwrap_or(from.z);
                for waypoint in waypoints {
                    self.travel_to(
                        Point3::new(waypoint.x, waypoint.y, z),
                        self.travel_feed_mm_min(),
                        false,
                    )?;
                }
                self.travel_to(
                    Point3::new(to[0], to[1], z),
                    self.travel_feed_mm_min(),
                    false,
                )?;
                return Ok(());
            }
        }
        if self.had_extrusion && distance > retract_min && wants_retract {
            self.retract()?;
            self.wipe()?;
            if hop_height > 0.0 {
                let target = Point3::new(to[0], to[1], self.layer_z);
                match motion.hop_type() {
                    "sloped" => return self.sloped_travel(from, target, hop_height),
                    "spiral" if motion.spiral_radius_mm() > 0.0 => {
                        return self.spiral_travel(
                            from,
                            target,
                            hop_height,
                            motion.spiral_radius_mm(),
                        )
                    }
                    _ => {
                        if let Some(high) = self.hop_target(hop_height) {
                            self.move_z(high)?;
                            self.stats.hop_moves += 1;
                            self.hopped = true;
                        }
                    }
                }
            }
        }
        let from = self.pos.unwrap_or(from);
        let target = Point3::new(to[0], to[1], from.z);
        self.travel_to(target, self.travel_feed_mm_min(), false)?;
        Ok(())
    }

    /// Waypoints that walk around the outside of the part when a straight travel would
    /// cross a printed wall. Iterating the emitted file alone cannot repair a path that
    /// dives through a perimeter, so the detour is chosen before the move is written.
    fn boundary_detour(&self, from: Point3, target: Point3) -> Vec<Point3> {
        let start = [from.x, from.y];
        let end = [target.x, target.y];
        let margin = self.input.settings.width_mm.max(0.2);
        // The first wall the straight travel crosses is the one to walk around, so a
        // hole is skirted along the hole and an outline along the outside of the part.
        for wall in &self.layer_walls {
            let route = boundary_route(start, end, wall, margin);
            if route.is_empty() {
                continue;
            }
            return route
                .into_iter()
                .map(|point| Point3::new(round_coord(point[0]), round_coord(point[1]), from.z))
                .collect();
        }
        Vec::new()
    }

    /// Move without extrusion. The Z component is capped so a sloped move cannot
    /// exceed the machine's audited Z feedrate ceiling. Hop segments are counted apart
    /// from ordinary travel so existing per-layer travel estimates stay meaningful.
    fn travel_to(&mut self, target: Point3, feed_mm_min: f64, hop: bool) -> Result<()> {
        let Some(from) = self.pos else {
            return Ok(());
        };
        let target = Point3::new(
            round_coord(target.x),
            round_coord(target.y),
            self.quantize_z(target.z),
        );
        let distance = from.distance(&target);
        if distance < 1e-9 {
            return Ok(());
        }
        self.input.machine.check_move(from, target)?;
        let mut feed = feed_mm_min;
        if (target.z - from.z).abs() > 1e-9 {
            let z_component = (target.z - from.z).abs() / distance;
            // F is written as an integer. Round the capped feed down so the Z component
            // can never exceed the ceiling after formatting.
            feed = (feed.min(self.input.machine.max_z_feed_mm_min() / z_component)).floor();
        }
        let mut command = format!("G0 X{} Y{}", fmt_coord(target.x), fmt_coord(target.y));
        if (target.z - from.z).abs() > 1e-6 {
            command.push_str(&format!(" Z{}", fmt_coord(target.z)));
        }
        command.push_str(&format!(" F{}", fmt_feed(feed)));
        self.line(command);
        self.pos = Some(target);
        if hop {
            self.stats.hop_moves += 1;
        } else {
            self.stats.travel_moves += 1;
        }
        self.stats.travel_mm += distance2([from.x, from.y], [target.x, target.y]);
        self.stats.moves += 1;
        let seconds = travel_seconds(distance, feed / 60.0, self.accel_mm_s2(), hop);
        self.add_role_time(RoleCategory::Travel, seconds);
        self.stats.max_radius_mm = self.stats.max_radius_mm.max(target.radius());
        self.stats.max_x_mm = self.stats.max_x_mm.max(target.x.abs());
        self.stats.max_y_mm = self.stats.max_y_mm.max(target.y.abs());
        Ok(())
    }

    /// Remember the direction and length of a printed segment, so the next retraction
    /// can drag the nozzle tip back along it.
    fn remember_extrusion(&mut self, from: Point3, to: Point3) {
        let dx = to.x - from.x;
        let dy = to.y - from.y;
        let length = (dx * dx + dy * dy).sqrt();
        if length > 1e-6 {
            self.last_extrusion = Some(([dx / length, dy / length], length));
        }
    }

    /// Drag the nozzle backward along the last printed segment after a retraction, so the
    /// blob on the tip stays on the part instead of being carried to the next object.
    fn wipe(&mut self) -> Result<()> {
        let Some(from) = self.pos else {
            return Ok(());
        };
        let Some((direction, segment_mm)) = self.last_extrusion else {
            return Ok(());
        };
        let distance = self.input.material.wipe_mm.min(segment_mm);
        if distance < 0.05 {
            return Ok(());
        }
        let target = Point3::new(
            round_coord(from.x - direction[0] * distance),
            round_coord(from.y - direction[1] * distance),
            from.z,
        );
        self.input.machine.check_move(from, target)?;
        let feed = self.retract_feed_mm_min();
        self.line(format!(
            "G1 X{} Y{} F{} ; wipe",
            fmt_coord(target.x),
            fmt_coord(target.y),
            fmt_feed(feed)
        ));
        self.pos = Some(target);
        self.stats.moves += 1;
        let seconds = move_seconds(distance, feed / 60.0, self.accel_mm_s2());
        self.add_role_time(RoleCategory::Travel, seconds);
        Ok(())
    }

    fn hop_target(&self, height: f64) -> Option<f64> {
        let ceiling = self.input.machine.profile.bounds.max_z_mm;
        let target = self.quantize_z((self.layer_z + height).min(ceiling));
        (target > self.layer_z + 1e-9).then_some(target)
    }

    fn sloped_travel(&mut self, from: Point3, target: Point3, height: f64) -> Result<()> {
        let Some(high) = self.hop_target(height) else {
            return self.vertical_fallback(from, target, height);
        };
        let distance = distance2([from.x, from.y], [target.x, target.y]);
        if distance < 1e-9 {
            return Ok(());
        }
        let ramp = (distance * 0.2).clamp(0.2, distance * 0.5);
        let t = ramp / distance;
        let lift = Point3::new(
            round_coord(from.x + (target.x - from.x) * t),
            round_coord(from.y + (target.y - from.y) * t),
            high,
        );
        let lower = Point3::new(
            round_coord(from.x + (target.x - from.x) * (1.0 - t)),
            round_coord(from.y + (target.y - from.y) * (1.0 - t)),
            high,
        );
        self.travel_to(lift, self.travel_feed_mm_min(), true)?;
        self.travel_to(lower, self.travel_feed_mm_min(), true)?;
        self.travel_to(target, self.travel_feed_mm_min(), true)?;
        self.stats.travel_moves += 1;
        self.hopped = false;
        Ok(())
    }

    /// A small helix at each end of the travel. The helix starts and ends at the nozzle
    /// position, so it does not add a horizontal jump to the first travel segment.
    fn spiral_travel(
        &mut self,
        from: Point3,
        target: Point3,
        height: f64,
        radius: f64,
    ) -> Result<()> {
        let Some(high) = self.hop_target(height) else {
            return self.vertical_fallback(from, target, height);
        };
        let helix = |center: Point3, start_z: f64, end_z: f64| {
            // Keep the loop inside the point's own radius from the bed centre. A loop
            // that points outward would push a part at the bed edge out of the envelope.
            let radial = center.radius();
            let outward = if radial > 1e-9 {
                [center.x / radial, center.y / radial]
            } else {
                [1.0, 0.0]
            };
            let circle_center = [
                center.x - outward[0] * radius,
                center.y - outward[1] * radius,
            ];
            let start_angle = outward[1].atan2(outward[0]);
            (0..=24)
                .map(|index| {
                    let t = index as f64 / 24.0;
                    let angle = start_angle + std::f64::consts::TAU * t;
                    Point3::new(
                        circle_center[0] + radius * angle.cos(),
                        circle_center[1] + radius * angle.sin(),
                        start_z + (end_z - start_z) * t,
                    )
                })
                .collect::<Vec<_>>()
        };
        let up = helix(from, self.layer_z, high);
        let down = helix(target, high, self.layer_z);
        let safe = up
            .iter()
            .chain(down.iter())
            .all(|point| self.input.machine.check_point(*point).is_ok());
        if !safe {
            return self.vertical_fallback(from, target, height);
        }
        for point in up {
            self.travel_to(point, self.travel_feed_mm_min(), true)?;
        }
        self.travel_to(
            Point3::new(target.x, target.y, high),
            self.travel_feed_mm_min(),
            true,
        )?;
        for point in down {
            self.travel_to(point, self.travel_feed_mm_min(), true)?;
        }
        self.stats.travel_moves += 1;
        self.hopped = false;
        Ok(())
    }

    fn vertical_fallback(&mut self, from: Point3, target: Point3, height: f64) -> Result<()> {
        if let Some(high) = self.hop_target(height) {
            self.move_z(high)?;
            self.stats.hop_moves += 1;
            self.hopped = true;
        }
        let from = self.pos.unwrap_or(from);
        self.travel_to(
            Point3::new(target.x, target.y, from.z),
            self.travel_feed_mm_min(),
            false,
        )?;
        if self.hopped {
            self.move_z(self.layer_z)?;
            self.hopped = false;
        }
        Ok(())
    }

    fn ensure_ready(&mut self) -> Result<()> {
        if self.hopped {
            self.move_z(self.layer_z)?;
            self.stats.hop_moves += 1;
            self.hopped = false;
        }
        if self.retracted {
            self.unretract()?;
        }
        Ok(())
    }

    fn retract(&mut self) -> Result<()> {
        if self.retracted {
            return Ok(());
        }
        if self.retract_mm > 0.0 {
            self.line(format!(
                "G1 E-{} F{}",
                fmt_e(self.retract_mm),
                fmt_feed(self.retract_feed_mm_min())
            ));
            self.stats.retractions += 1;
            let seconds = move_seconds(
                self.retract_mm,
                self.retract_feed_mm_min() / 60.0,
                self.accel_mm_s2(),
            );
            self.add_role_time(RoleCategory::Travel, seconds);
        }
        self.retracted = true;
        Ok(())
    }

    fn unretract(&mut self) -> Result<()> {
        if !self.retracted {
            return Ok(());
        }
        if self.retract_mm > 0.0 {
            self.line(format!(
                "G1 E{} F{}",
                fmt_e(self.retract_mm),
                fmt_feed(self.retract_feed_mm_min())
            ));
            let seconds = move_seconds(
                self.retract_mm,
                self.retract_feed_mm_min() / 60.0,
                self.accel_mm_s2(),
            );
            self.add_role_time(RoleCategory::Travel, seconds);
        }
        self.retracted = false;
        Ok(())
    }

    /// Time the nozzle spends on one path at its own print speed. The fan lead time is
    /// compared against this, so a short path cannot pre-raise the blower in time.
    fn path_duration_s(&self, path: &crate::planner::PlannedPath, height: f64) -> f64 {
        let mut feed = self.feed_for(path.role, path.width_mm, height).max(0.5);
        let length: f64 = if path.closed {
            (0..path.points.len())
                .map(|i| distance2(path.points[i], path.points[(i + 1) % path.points.len()]))
                .sum()
        } else {
            path.points
                .windows(2)
                .map(|pair| distance2(pair[0], pair[1]))
                .sum()
        };
        let speeds = &self.input.machine.profile.speeds;
        if let Some(cap) = path_speed_cap_for(path, speeds) {
            feed = feed.min(cap.max(0.5));
        }
        length / feed
    }

    /// The acceleration in force for the current path. The profile ceiling is used
    /// until a per-feature value is set.
    fn accel_mm_s2(&self) -> f64 {
        self.current_accel
            .unwrap_or(self.input.machine.profile.motion.max_accel_mm_s2)
            .max(50.0)
    }

    /// Rough time for one printed path: its length at the path feed and one
    /// acceleration ramp at each end. The path is one continuous move, so a polyline
    /// of short segments is not charged a full stop at every point. Corners and
    /// junction speeds are not modelled.
    fn path_time_s(&self, path: &crate::planner::PlannedPath, height: f64) -> f64 {
        let width = if path.point_widths_mm.is_empty() {
            path.width_mm
        } else {
            path.point_widths_mm.iter().sum::<f64>() / path.point_widths_mm.len() as f64
        };
        let speed = self
            .feed_for(path.role, self.bead_width(width), height)
            .max(0.5);
        let length: f64 = if path.closed {
            (0..path.points.len())
                .map(|i| distance2(path.points[i], path.points[(i + 1) % path.points.len()]))
                .sum()
        } else {
            path.points
                .windows(2)
                .map(|pair| distance2(pair[0], pair[1]))
                .sum()
        };
        move_seconds(length, speed, self.accel_mm_s2())
    }

    fn add_role_time(&mut self, category: RoleCategory, seconds: f64) {
        self.stats.print_seconds += seconds;
        self.stats.role_stats[category.index()].seconds += seconds;
    }

    fn add_role_filament(&mut self, category: RoleCategory, filament_mm: f64) {
        self.stats.filament_mm += filament_mm;
        self.stats.role_stats[category.index()].filament_mm += filament_mm;
    }

    /// Fill the mass and cost from the emitted filament. The header is written after
    /// this, so its estimate line can state them.
    fn finish_estimate(&mut self) {
        let material = self.input.material;
        self.stats.filament_g = filament_grams(
            self.stats.filament_mm,
            self.filament_area,
            material.density_g_cm3,
        );
        for entry in &mut self.stats.role_stats {
            entry.filament_g = filament_grams(
                entry.filament_mm,
                self.filament_area,
                material.density_g_cm3,
            );
        }
        self.stats.cost = self.stats.filament_g / 1000.0 * material.cost_per_kg.max(0.0);
    }

    /// Print speed for a role before the melt ceiling, mm/s.
    fn requested_feed_for(&self, role: Role) -> f64 {
        let profile = &self.input.machine.profile;
        let base = match role {
            Role::OuterPerimeter => profile.speeds.external_perimeter_mm_s,
            Role::InnerPerimeter => profile.speeds.perimeter_mm_s,
            Role::SolidInfill => profile.speeds.solid_infill_mm_s,
            Role::SparseInfill => profile.speeds.infill_mm_s,
            // Tree trunks print at perimeter speed; only the dense contact roof and ironing
            // print at the slower solid-infill speed for clean overhang landing.
            Role::Support => profile.speeds.perimeter_mm_s,
            Role::SupportInterface | Role::Ironing => profile.speeds.solid_infill_mm_s,
            // The skirt and brim are first-layer priming/adhesion walls, so they print at the
            // external perimeter speed and drop to the first-layer ceiling like every other path.
            Role::Skirt | Role::Brim => profile.speeds.external_perimeter_mm_s,
        };
        let speed = base
            .min(profile.motion.max_print_speed_mm_s)
            .min(profile.motion.max_speed_xy_mm_s);
        if self.layer_index == 0 {
            speed.min(profile.speeds.first_layer_mm_s)
        } else {
            speed
        }
    }

    /// Ironing uses a small fraction of the normal bead cross-section. Its path keeps
    /// the profile width, so the nozzle presses the existing top skin flat instead of
    /// laying a full-height bead.
    fn role_flow(&self, role: Role) -> f64 {
        if role == Role::SolidInfill && self.path_bridge {
            return self.input.settings.bridge_flow_ratio.clamp(0.5, 1.5);
        }
        match role {
            Role::Ironing => (self.input.settings.ironing_flow_pct / 100.0).clamp(0.0, 1.0),
            _ => 1.0,
        }
    }

    /// Material extrusion multiplier (base flow ratio, plus first-layer flow ratio on layer 0).
    fn material_flow(&self) -> f64 {
        let base = self.input.material.flow_ratio.clamp(0.5, 1.5);
        if self.layer_index == 0 {
            base * self.input.material.first_layer_flow_ratio.clamp(0.5, 1.5)
        } else {
            base
        }
    }

    /// Width one path prints at after the solver's flow scale.
    fn bead_width(&self, width: f64) -> f64 {
        flow_scaled_width(width, self.path_flow_scale)
    }

    fn feed_for(&self, role: Role, width: f64, height: f64) -> f64 {
        let throttle = crate::thermal::volumetric::throttle(
            self.requested_feed_for(role),
            width,
            height,
            self.input.flow.effective / self.material_flow(),
        );
        let mut base = throttle.limited_mm_s.max(0.5);
        if let Some(cap) = self.path_speed_cap {
            base = base.min(cap.max(0.5));
        }
        if self.layer_speed_scale < 0.999 {
            let floor = self
                .input
                .machine
                .profile
                .cooling
                .min_print_speed_mm_s
                .min(base);
            (base * self.layer_speed_scale).max(floor)
        } else {
            base
        }
    }

    fn set_accel(&mut self, accel_mm_s2: f64) {
        let clamped = accel_mm_s2
            .clamp(50.0, self.input.machine.profile.motion.max_accel_mm_s2)
            .round();
        if self
            .current_accel
            .is_some_and(|c| (c - clamped).abs() < 0.5)
        {
            return;
        }
        match self.input.machine.profile.machine.firmware {
            Firmware::Klipper => self.line(format!("SET_VELOCITY_LIMIT ACCEL={clamped:.0}")),
            Firmware::Marlin => self.line(format!("M204 P{clamped:.0}")),
        }
        self.current_accel = Some(clamped);
    }

    fn set_pressure_advance(&mut self, pa: f64) {
        let clamped = pa.clamp(0.0, 2.0);
        if self
            .current_pa
            .is_some_and(|prev| (prev - clamped).abs() < 1e-4)
        {
            return;
        }
        let smooth = self
            .input
            .machine
            .profile
            .extruder
            .pressure_advance
            .smooth_time_s
            .map(|s| s.clamp(0.005, 0.2));
        match self.input.machine.profile.machine.firmware {
            Firmware::Klipper => match smooth {
                Some(st) => self.line(format!(
                    "SET_PRESSURE_ADVANCE ADVANCE={clamped:.4} SMOOTH_TIME={st:.3}"
                )),
                None => self.line(format!("SET_PRESSURE_ADVANCE ADVANCE={clamped:.4}")),
            },
            Firmware::Marlin => self.line(format!("M900 K{clamped:.4}")),
        }
        self.current_pa = Some(clamped);
    }

    fn emit_path(&mut self, path: &crate::planner::PlannedPath, height: f64) -> Result<()> {
        if path.points.is_empty() {
            return Ok(());
        }
        let thickness = self.input.settings.fuzzy_skin_thickness_mm.clamp(0.0, 1.5);
        let fuzzy_active = path.role == Role::OuterPerimeter
            && !path.scarf_seam
            && thickness > 0.0
            && path.points.len() >= 2;
        let mut fuzzy_storage = None;
        if fuzzy_active {
            let spacing = self.input.settings.fuzzy_skin_point_dist_mm.clamp(0.1, 5.0);
            let seed = self.input.settings.fuzzy_skin_seed;
            let z = self.layer_z;
            let machine = self.input.machine;
            let points = fuzzy_skin_points(
                &path.points,
                path.closed,
                spacing,
                thickness,
                seed,
                z,
                |point| {
                    machine
                        .check_point(Point3::new(point[0], point[1], z))
                        .is_ok()
                },
            );
            fuzzy_storage = Some(crate::planner::PlannedPath {
                points,
                ..path.clone()
            });
        }
        let path = fuzzy_storage.as_ref().unwrap_or(path);
        let seconds = self.path_time_s(path, height);
        self.add_role_time(RoleCategory::from_role(path.role), seconds);
        let uniform_width = path.point_widths_mm.is_empty()
            || path
                .point_widths_mm
                .iter()
                .all(|width| (width - path.width_mm).abs() <= 1e-6);
        // Every uniform-width path goes through the fitter. On a machine with arc
        // fitting it becomes G2/G3 arcs; on 3DLS the fitter only drops collinear
        // points and keeps linear G1 segments. Scarf seams, fuzzy skin and
        // variable-width Arachne beads need their own point-by-point emission.
        let has_point_z = path.point_z_mm.len() == path.points.len() && !path.point_z_mm.is_empty();
        if !path.scarf_seam && uniform_width && !has_point_z && !fuzzy_active {
            return self.emit_fitted_path(path, height);
        }
        self.travel(path.points[0], path.crosses_boundary)?;
        if path.closed {
            // Decimate uniform-width scarf loops within the machine's chordal tolerance
            // so raw 0.01 mm STL micro-facets don't bloat G-code outside the ramp.
            let decimated_ring: Option<Vec<Point>> =
                if !fuzzy_active && uniform_width && path.points.len() > 3 {
                    let tol = self
                        .input
                        .machine
                        .profile
                        .motion
                        .arc_fitting
                        .chordal_tolerance_mm;
                    let mut pts = arc_fitting::decimate(&path.points, tol, true);
                    if pts.len() > 1 && distance2(pts[0], *pts.last().unwrap()) <= 1e-9 {
                        pts.pop();
                    }
                    (pts.len() >= 3).then_some(pts)
                } else {
                    None
                };
            let ring_points: &[Point] = decimated_ring.as_deref().unwrap_or(&path.points);
            let total = (0..ring_points.len())
                .map(|i| distance2(ring_points[i], ring_points[(i + 1) % ring_points.len()]))
                .sum::<f64>();
            let seam_len = if path.scarf_seam {
                self.input.settings.scarf_length_mm.min(total * 0.4)
            } else {
                0.0
            };
            let ramp = seam_len * 0.5;
            let mut along = 0.0;
            for i in 0..ring_points.len() {
                let to = ring_points[(i + 1) % ring_points.len()];
                let from = ring_points[i];
                let length = distance2(from, to);
                let width = if decimated_ring.is_none()
                    && path.point_widths_mm.len() == ring_points.len()
                {
                    (path.point_widths_mm[i] + path.point_widths_mm[(i + 1) % ring_points.len()])
                        * 0.5
                } else {
                    path.width_mm
                };
                let cuts = if ramp > 1e-6 {
                    scarf_edge_cuts(along, length, total, ramp, self.input.settings.scarf_steps)
                } else {
                    vec![0.0, 1.0]
                };
                for pair in cuts.windows(2) {
                    let t0 = pair[0];
                    let t1 = pair[1];
                    let midpoint = along + length * (t0 + t1) * 0.5;
                    let (flow, z_offset) = if ramp > 1e-6 {
                        let (flow, _) = scarf_modulation(
                            midpoint / total.max(1e-9),
                            ramp / total.max(1e-9),
                            self.input.settings.scarf_z_ramp_start_ratio,
                            height,
                            self.input.settings.scarf_steps,
                        );
                        // Flow is averaged over this split segment, while Z is a
                        // coordinate and must land on the exact ramp boundary.
                        let (_, z_offset) = scarf_modulation(
                            (along + length * t1) / total.max(1e-9),
                            ramp / total.max(1e-9),
                            self.input.settings.scarf_z_ramp_start_ratio,
                            height,
                            self.input.settings.scarf_steps,
                        );
                        (flow, z_offset)
                    } else {
                        (1.0, 0.0)
                    };
                    let endpoint = [
                        from[0] + (to[0] - from[0]) * t1,
                        from[1] + (to[1] - from[1]) * t1,
                    ];
                    self.extrude_at_z(
                        endpoint,
                        width,
                        height,
                        path.role,
                        self.layer_z + z_offset,
                        flow,
                    )?;
                }
                along += length;
            }
        } else {
            for (index, to) in path.points.iter().enumerate().skip(1) {
                let width = if path.point_widths_mm.len() == path.points.len() {
                    (path.point_widths_mm[index - 1] + path.point_widths_mm[index]) * 0.5
                } else {
                    path.width_mm
                };
                if has_point_z {
                    self.extrude_at_z(*to, width, height, path.role, path.point_z_mm[index], 1.0)?;
                } else {
                    self.extrude(*to, width, height, path.role)?;
                }
            }
        }
        Ok(())
    }

    fn emit_fitted_path(&mut self, path: &crate::planner::PlannedPath, height: f64) -> Result<()> {
        self.travel(path.points[0], path.crosses_boundary)?;
        let width = if path.point_widths_mm.is_empty() {
            path.width_mm
        } else {
            path.point_widths_mm.iter().sum::<f64>() / path.point_widths_mm.len() as f64
        };
        let moves = arc_fitting::fit_path(
            &path.points,
            path.closed,
            &self.input.machine.profile.motion.arc_fitting,
        );
        for fitted in moves {
            match fitted.geometry {
                FittedGeometry::Line => {
                    self.extrude(fitted.to, width, height, path.role)?;
                }
                FittedGeometry::Arc {
                    center,
                    direction,
                    radius_mm,
                    sweep_rad,
                    length_mm,
                } => {
                    self.extrude_arc(
                        fitted.to, center, direction, radius_mm, sweep_rad, length_mm, width,
                        height, path.role,
                    )?;
                }
            }
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn extrude_arc(
        &mut self,
        to: Point,
        center: Point,
        direction: ArcDirection,
        radius_mm: f64,
        sweep_rad: f64,
        length_mm: f64,
        width: f64,
        height: f64,
        role: Role,
    ) -> Result<()> {
        self.ensure_ready()?;
        let to = [round_coord(to[0]), round_coord(to[1])];
        let from = self.pos.unwrap_or(Point3::new(to[0], to[1], self.layer_z));
        if (from.z - self.layer_z).abs() > 1e-6 {
            self.move_z(self.layer_z)?;
        }
        let from = self.pos.unwrap_or(from);
        let target = Point3::new(to[0], to[1], self.layer_z);
        // The fitted geometry carries both the radius/sweep and their product. Use the
        // product for extrusion volume and keep the components for the safety checks.
        let expected = radius_mm * sweep_rad;
        if length_mm <= 1e-9 || (expected - length_mm).abs() > 1e-6 {
            return Ok(());
        }
        // Guard against 3-decimal coordinate rounding turning a short/large-radius arc
        // into a full 360° wrap-around in Klipper or sample_arc.
        let rounded_ok = arc_fitting::arc_sweep([from.x, from.y], to, center, direction)
            .is_some_and(|(_, rounded_sweep)| (rounded_sweep - sweep_rad).abs() <= 0.05);
        if !rounded_ok {
            return self.extrude(to, width, height, role);
        }
        let samples = arc_fitting::sample_arc([from.x, from.y], to, center, direction, 0.5);
        let mut previous = from;
        for sample in samples {
            let point = Point3::new(sample[0], sample[1], self.layer_z);
            self.input.machine.check_move(previous, point)?;
            previous = point;
        }
        self.input.machine.check_move(from, target)?;
        self.remember_extrusion(from, target);
        let width = self.bead_width(width);
        let volume = length_mm
            * bead_cross_section_mm2(width, height)
            * self.role_flow(role)
            * self.material_flow();
        let filament = volume / self.filament_area;
        let feed = self.feed_for(role, width, height);
        let code = match direction {
            ArcDirection::Clockwise => "G2",
            ArcDirection::CounterClockwise => "G3",
        };
        self.line(format!(
            "{code} X{} Y{} I{} J{} E{} F{}",
            fmt_coord(to[0]),
            fmt_coord(to[1]),
            fmt_coord(center[0] - from.x),
            fmt_coord(center[1] - from.y),
            fmt_e(filament),
            fmt_feed(feed * 60.0)
        ));
        self.pos = Some(target);
        self.had_extrusion = true;
        self.stats.extrude_moves += 1;
        self.stats.arc_moves += 1;
        self.stats.moves += 1;
        self.stats.path_mm += length_mm;
        self.add_role_filament(RoleCategory::from_role(role), filament);
        self.stats.volume_mm3 += volume;
        self.stats.max_radius_mm = self.stats.max_radius_mm.max(target.radius());
        self.stats.max_x_mm = self.stats.max_x_mm.max(target.x.abs());
        self.stats.max_y_mm = self.stats.max_y_mm.max(target.y.abs());
        Ok(())
    }

    fn extrude(&mut self, to: Point, width: f64, height: f64, role: Role) -> Result<()> {
        self.extrude_at_z(to, width, height, role, self.layer_z, 1.0)
    }

    fn extrude_at_z(
        &mut self,
        to: Point,
        width: f64,
        height: f64,
        role: Role,
        z: f64,
        flow: f64,
    ) -> Result<()> {
        self.ensure_ready()?;
        let to = [round_coord(to[0]), round_coord(to[1])];
        let z = self.quantize_z(z);
        let from = self.pos.unwrap_or(Point3::new(to[0], to[1], self.layer_z));
        let xy_length = distance2([from.x, from.y], to);
        let dz = z - from.z;
        let length = (xy_length * xy_length + dz * dz).sqrt();
        if length < 1e-9 {
            return Ok(());
        }
        let target = Point3::new(to[0], to[1], z);
        self.input.machine.check_move(from, target)?;
        self.remember_extrusion(from, target);
        let width = self.bead_width(width);
        let volume = length
            * bead_cross_section_mm2(width, height)
            * flow.clamp(0.0, 1.0)
            * self.role_flow(role)
            * self.material_flow();
        let filament = volume / self.filament_area;
        let mut feed = self.feed_for(role, width, height);
        if dz.abs() > 1e-9 {
            // The motion feed is along the sloped segment, so cap it such that its
            // vertical component still respects the machine's audited Z limit.
            let z_cap = self.input.machine.profile.motion.max_speed_z_mm_s;
            feed = feed.min(z_cap * length / dz.abs());
        }
        let mut command = format!("G1 X{} Y{}", fmt_coord(to[0]), fmt_coord(to[1]),);
        if (z - from.z).abs() > 1e-6 {
            command.push_str(&format!(" Z{}", fmt_coord(z)));
        }
        command.push_str(&format!(" E{} F{}", fmt_e(filament), fmt_feed(feed * 60.0)));
        self.line(command);
        self.pos = Some(target);
        self.had_extrusion = true;
        self.stats.extrude_moves += 1;
        self.stats.moves += 1;
        self.stats.path_mm += length;
        self.add_role_filament(RoleCategory::from_role(role), filament);
        self.stats.volume_mm3 += volume;
        self.stats.max_radius_mm = self.stats.max_radius_mm.max(target.radius());
        self.stats.max_x_mm = self.stats.max_x_mm.max(target.x.abs());
        self.stats.max_y_mm = self.stats.max_y_mm.max(target.y.abs());
        Ok(())
    }
}

/// Re-parse a finished program and verify it against the machine limits.
pub fn audit(gcode: &str, machine: &Machine) -> Result<Audit> {
    let mut absolute = true;
    let mut pos = Point3::new(0.0, 0.0, 0.0);
    let mut feed = 0.0;
    let mut audit = Audit::default();
    let mut min_z = f64::INFINITY;
    let mut max_z = f64::NEG_INFINITY;

    for (index, raw) in gcode.lines().enumerate() {
        let code = raw.split(';').next().unwrap_or("").trim();
        if code.is_empty() {
            continue;
        }
        let mut tokens = code.split_whitespace();
        let command = tokens.next().unwrap_or("").to_ascii_uppercase();
        if command == "G90" {
            absolute = true;
            continue;
        }
        if command == "G91" {
            absolute = false;
            continue;
        }
        let is_arc = command == "G2" || command == "G3";
        if !is_arc && command != "G0" && command != "G1" {
            continue;
        }

        let mut x = None;
        let mut y = None;
        let mut z = None;
        let mut e = None;
        let mut i = None;
        let mut j = None;
        for token in tokens {
            if token.len() < 2 {
                continue;
            }
            let (key, value) = token.split_at(1);
            let Ok(value) = value.parse::<f64>() else {
                continue;
            };
            match key.to_ascii_uppercase().as_str() {
                "X" => x = Some(value),
                "Y" => y = Some(value),
                "Z" => z = Some(value),
                "E" => e = Some(value),
                "I" => i = Some(value),
                "J" => j = Some(value),
                "F" => feed = value,
                _ => {}
            }
        }

        let target = Point3::new(
            x.map(|v| if absolute { v } else { pos.x + v })
                .unwrap_or(pos.x),
            y.map(|v| if absolute { v } else { pos.y + v })
                .unwrap_or(pos.y),
            z.map(|v| if absolute { v } else { pos.z + v })
                .unwrap_or(pos.z),
        );

        if is_arc {
            let (Some(i), Some(j)) = (i, j) else {
                return Err(Error::bounds(format!(
                    "generated line {}: arc is missing I or J",
                    index + 1
                )));
            };
            if (target.z - pos.z).abs() > 1e-6 {
                return Err(Error::bounds(format!(
                    "generated line {}: helical arcs are not supported",
                    index + 1
                )));
            }
            let center = [pos.x + i, pos.y + j];
            let direction = if command == "G2" {
                ArcDirection::Clockwise
            } else {
                ArcDirection::CounterClockwise
            };
            let Some((_radius, _sweep)) =
                arc_fitting::arc_sweep([pos.x, pos.y], [target.x, target.y], center, direction)
            else {
                return Err(Error::bounds(format!(
                    "generated line {}: arc endpoint does not lie on the I/J circle",
                    index + 1
                )));
            };
            let samples = arc_fitting::sample_arc(
                [pos.x, pos.y],
                [target.x, target.y],
                center,
                direction,
                0.25,
            );
            let mut previous = pos;
            for sample in samples {
                let point = Point3::new(sample[0], sample[1], pos.z);
                machine.check_move(previous, point).map_err(|error| {
                    Error::bounds(format!("generated line {}: {error}", index + 1))
                })?;
                audit.max_radius_mm = audit.max_radius_mm.max(point.radius());
                previous = point;
            }
            if feed > 0.0 {
                let speed = feed / 60.0;
                audit.max_xy_feed_mm_s = audit.max_xy_feed_mm_s.max(speed);
                if speed > machine.profile.motion.max_speed_xy_mm_s + 1e-6 {
                    return Err(Error::bounds(format!(
                        "generated line {}: arc feed {:.3} mm/s exceeds the {:.3} mm/s XY ceiling",
                        index + 1,
                        speed,
                        machine.profile.motion.max_speed_xy_mm_s
                    )));
                }
            }
            audit.moves += 1;
            if let Some(e) = e {
                if e > 0.0 {
                    audit.extrusion_mm += e;
                    audit.extrude_moves += 1;
                }
            }
            pos = target;
            min_z = min_z.min(pos.z);
            max_z = max_z.max(pos.z);
            audit.max_radius_mm = audit.max_radius_mm.max(pos.radius());
            continue;
        }

        if x.is_some() || y.is_some() || z.is_some() {
            machine
                .check_point(target)
                .map_err(|error| Error::bounds(format!("generated line {}: {error}", index + 1)))?;
            let distance = pos.distance(&target);
            if distance > 1e-9 && feed > 0.0 {
                let speed = feed / 60.0;
                let z_speed = speed * (target.z - pos.z).abs() / distance;
                let xy_speed = speed
                    * ((target.x - pos.x).powi(2) + (target.y - pos.y).powi(2)).sqrt()
                    / distance;
                if z_speed > audit.max_z_feed_mm_s {
                    audit.max_z_feed_mm_s = z_speed;
                }
                if xy_speed > audit.max_xy_feed_mm_s {
                    audit.max_xy_feed_mm_s = xy_speed;
                }
                if z_speed > machine.max_z_feed_mm_s() + 1e-6 {
                    return Err(Error::bounds(format!(
                        "generated line {}: Z component {:.3} mm/s exceeds the {:.3} mm/s ceiling",
                        index + 1,
                        z_speed,
                        machine.max_z_feed_mm_s()
                    )));
                }
                if xy_speed > machine.profile.motion.max_speed_xy_mm_s + 1e-6 {
                    return Err(Error::bounds(format!(
                        "generated line {}: XY component {:.3} mm/s exceeds the {:.3} mm/s ceiling",
                        index + 1,
                        xy_speed,
                        machine.profile.motion.max_speed_xy_mm_s
                    )));
                }
            }
            audit.moves += 1;
        }

        if let Some(e) = e {
            if e > 0.0 && (x.is_some() || y.is_some()) {
                audit.extrusion_mm += e;
                audit.extrude_moves += 1;
            }
        }

        pos = target;
        min_z = min_z.min(pos.z);
        max_z = max_z.max(pos.z);
        audit.max_radius_mm = audit.max_radius_mm.max(pos.radius());
    }

    audit.min_z_mm = if min_z.is_finite() { min_z } else { 0.0 };
    audit.max_z_mm = if max_z.is_finite() { max_z } else { 0.0 };
    Ok(audit)
}

/// Deterministic signed fuzzy-skin offset in -1..=1 for one point and seed.
fn fuzzy_noise(seed: u32, x: f64, y: f64, z: f64) -> f64 {
    let quantize = |value: f64| (value * 1000.0).round() as i64 as u64;
    let mut hash = (seed as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15)
        ^ quantize(x).wrapping_mul(0xBF58_476D_1CE4_E5B9)
        ^ quantize(y)
            .rotate_left(23)
            .wrapping_mul(0x94D0_49BB_1331_11EB)
        ^ quantize(z).rotate_left(47);
    hash ^= hash >> 30;
    hash = hash.wrapping_mul(0xBF58_476D_1CE4_E5B9);
    hash ^= hash >> 27;
    hash = hash.wrapping_mul(0x94D0_49BB_1331_11EB);
    hash ^= hash >> 31;
    let unit = (hash >> 11) as f64 / (1u64 << 53) as f64;
    let wave = ((x * 0.731 + y * 1.137 + z * 0.619 + seed as f64 * 0.618_033_988_749_894_9)
        * std::f64::consts::TAU)
        .sin();
    (unit * 1.2 - 0.6 + wave * 0.4).clamp(-1.0, 1.0)
}

/// Resample a path at `spacing_mm` and offset each point along the local normal by
/// a deterministic fuzzy-skin amount. Points are only kept when `inside` accepts the
/// offset position; otherwise the unperturbed point is used so the machine envelope
/// remains valid.
fn fuzzy_skin_points(
    points: &[Point],
    closed: bool,
    spacing_mm: f64,
    thickness_mm: f64,
    seed: u32,
    z: f64,
    inside: impl Fn(Point) -> bool,
) -> Vec<Point> {
    if points.len() < 2 || thickness_mm <= 0.0 {
        return points.to_vec();
    }
    let spacing = spacing_mm.max(0.05);
    let segments = if closed {
        points.len()
    } else {
        points.len() - 1
    };
    let mut out = Vec::new();
    for index in 0..segments {
        let from = points[index];
        let to = points[(index + 1) % points.len()];
        let dx = to[0] - from[0];
        let dy = to[1] - from[1];
        let length = (dx * dx + dy * dy).sqrt();
        if length <= 1e-9 {
            continue;
        }
        let steps = ((length / spacing).ceil() as usize).max(1);
        let normal = [-dy / length, dx / length];
        let last = if closed || index + 1 < segments {
            steps.saturating_sub(1)
        } else {
            steps
        };
        for step in 0..=last {
            let t = step as f64 / steps as f64;
            let base = [from[0] + dx * t, from[1] + dy * t];
            let noise = fuzzy_noise(seed, base[0], base[1], z);
            let candidate = [
                base[0] + normal[0] * thickness_mm * noise,
                base[1] + normal[1] * thickness_mm * noise,
            ];
            out.push(if inside(candidate) { candidate } else { base });
        }
    }
    if out.is_empty() {
        points.to_vec()
    } else {
        out
    }
}

fn small_perimeter_cap(
    closed: bool,
    role: Role,
    points: &[Point],
    speeds: &crate::config::Speeds,
) -> Option<f64> {
    if !closed
        || !matches!(role, Role::OuterPerimeter | Role::InnerPerimeter)
        || speeds.small_perimeter_radius_mm <= 0.0
        || points.len() < 2
    {
        return None;
    }
    let len: f64 = (0..points.len())
        .map(|i| distance2(points[i], points[(i + 1) % points.len()]))
        .sum();
    if len <= std::f64::consts::TAU * speeds.small_perimeter_radius_mm {
        Some(speeds.small_perimeter_mm_s)
    } else {
        None
    }
}

fn overhang_speed_cap(
    role: Role,
    overhang_ratio: f64,
    bridge: bool,
    speeds: &crate::config::Speeds,
) -> Option<f64> {
    if !speeds.overhang_slowdown_enabled
        || bridge
        || !matches!(role, Role::OuterPerimeter | Role::InnerPerimeter)
        || overhang_ratio < 0.10
    {
        return None;
    }
    if overhang_ratio >= 0.75 {
        Some(speeds.overhang_75_pct_mm_s)
    } else if overhang_ratio >= 0.50 {
        Some(speeds.overhang_50_pct_mm_s)
    } else if overhang_ratio >= 0.25 {
        Some(speeds.overhang_25_pct_mm_s)
    } else {
        Some(speeds.overhang_10_pct_mm_s)
    }
}

fn path_speed_cap_for(
    path: &crate::planner::PlannedPath,
    speeds: &crate::config::Speeds,
) -> Option<f64> {
    let small = small_perimeter_cap(path.closed, path.role, &path.points, speeds);
    let overhang = overhang_speed_cap(path.role, path.overhang_ratio, path.bridge, speeds);
    match (small, overhang) {
        (Some(a), Some(b)) => Some(a.min(b)),
        (a, b) => a.or(b),
    }
}

fn feature_pressure_advance(
    layer_index: usize,
    role: Role,
    overhang: bool,
    pa: &crate::config::PressureAdvanceConfig,
) -> Option<f64> {
    if !pa.is_enabled() {
        return None;
    }
    if layer_index == 0 && pa.first_layer.is_some() {
        return pa.first_layer;
    }
    match role {
        Role::OuterPerimeter if overhang => pa.overhang.or(pa.outer_wall),
        Role::OuterPerimeter | Role::Skirt | Role::Brim => pa.outer_wall,
        Role::InnerPerimeter => pa.inner_wall.or(pa.outer_wall),
        Role::SolidInfill
        | Role::SparseInfill
        | Role::Support
        | Role::SupportInterface
        | Role::Ironing => pa.infill.or(pa.inner_wall).or(pa.outer_wall),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scarf_ramp_tapers_extrusion_and_ramps_z_at_both_loop_ends() {
        let (start_flow, start_z) = scarf_modulation(0.0, 0.1, 0.5, 0.2, 14);
        let (body_flow, body_z) = scarf_modulation(0.5, 0.1, 0.5, 0.2, 14);
        let (end_flow, end_z) = scarf_modulation(1.0, 0.1, 0.5, 0.2, 14);
        assert!((start_flow - 0.15).abs() < 1e-9);
        assert!((end_flow - 0.15).abs() < 1e-9);
        assert_eq!(body_flow, 1.0);
        assert!((start_z + 0.1).abs() < 1e-9);
        assert_eq!(body_z, 0.0);
        assert!((end_z - 0.1).abs() < 1e-9);
    }

    #[test]
    fn fan_schedule_comment_matches_the_emitter() {
        assert_eq!(
            fan_schedule(2, 0, 10.0, 30.0),
            "off first 2 layer(s), then max 30%"
        );
        assert_eq!(
            fan_schedule(0, 0, 10.0, 30.0),
            "max 30% from the first layer"
        );
        assert_eq!(
            fan_schedule(2, 6, 10.0, 30.0),
            "off first 2 layer(s), then 10% ramping to 30% over 4 layer(s)"
        );
        assert_eq!(
            fan_schedule(0, 4, 10.0, 30.0),
            "10% ramping to 30% over 4 layer(s)"
        );
        assert_eq!(fan_schedule(2, 0, 0.0, 0.0), "layer fan off");
    }

    #[test]
    fn solver_fan_boost_stays_inside_the_material_band() {
        // PETG: a 30 % ceiling, so the boost cannot reach the 51 % the old code emitted.
        assert_eq!(solver_fan(30.0, 21.0, 30.0, false), 30.0);
        assert_eq!(solver_fan(30.0, -5.0, 30.0, false), 25.0);
        // A no-fan layer stays off even when the weld cell is crowded.
        assert_eq!(solver_fan(0.0, 20.0, 30.0, false), 0.0);
        // A bridge keeps its bridge fan.
        assert_eq!(solver_fan(60.0, 20.0, 30.0, true), 60.0);
        // PLA keeps the headroom its profile allows (75 % on Bearpole).
        assert_eq!(solver_fan(50.0, 20.0, 75.0, false), 70.0);
    }

    #[test]
    fn fan_commands_follow_the_lead_time() {
        let steps = [
            FanStep {
                fan: 40.0,
                duration_s: 0.20,
            },
            FanStep {
                fan: 100.0,
                duration_s: 0.02,
            },
            FanStep {
                fan: 40.0,
                duration_s: 0.20,
            },
        ];
        // No lead time: every path changes at its own start.
        assert_eq!(plan_fan_commands(&steps, 0.0), vec![40.0, 100.0, 40.0]);
        // 80 ms lead and a 200 ms path before the overhang: the blower starts early.
        assert_eq!(plan_fan_commands(&steps, 0.08), vec![100.0, 100.0, 40.0]);
        // A 30 ms path is too short to spin the blower up, so the change waits.
        let quick = [
            FanStep {
                fan: 40.0,
                duration_s: 0.03,
            },
            FanStep {
                fan: 100.0,
                duration_s: 0.50,
            },
        ];
        assert_eq!(plan_fan_commands(&quick, 0.35), vec![40.0, 100.0]);
        // A drop to a lower fan is never early.
        let drop = [
            FanStep {
                fan: 100.0,
                duration_s: 1.0,
            },
            FanStep {
                fan: 40.0,
                duration_s: 1.0,
            },
        ];
        assert_eq!(plan_fan_commands(&drop, 0.35), vec![100.0, 40.0]);
    }

    #[test]
    fn an_open_path_splits_into_overhang_runs() {
        let path = crate::planner::PlannedPath {
            role: Role::SolidInfill,
            points: vec![
                [0.0, 0.0],
                [1.0, 0.0],
                [2.0, 0.0],
                [3.0, 0.0],
                [4.0, 0.0],
                [5.0, 0.0],
            ],
            closed: false,
            width_mm: 0.45,
            crosses_boundary: false,
            overhang: true,
            overhang_ratio: 0.0,
            bridge: false,
            scarf_seam: false,
            object: None,
            point_overhang: vec![false, false, true, true, false, false],
            point_widths_mm: Vec::new(),
            point_z_mm: Vec::new(),
        };
        let runs = overhang_runs(&path);
        assert_eq!(runs.len(), 3, "supported, overhang, supported");
        assert!(!runs[0].overhang);
        assert!(runs[1].overhang);
        assert!(!runs[2].overhang);
        assert_eq!(
            runs[0].points.len(),
            3,
            "the shared vertex starts the next run"
        );
        assert_eq!(runs[1].points.len(), 3);
        assert_eq!(runs[2].points.len(), 2);
        assert!(runs
            .iter()
            .all(|run| run.point_overhang.len() == run.points.len()));
        // The runs cover the whole path in order.
        assert_eq!(runs[0].points.first(), path.points.first());
        assert_eq!(runs[2].points.last(), path.points.last());

        // A bridge keeps its mark on the run that crosses the air, not on its supports.
        let mut bridge = path.clone();
        bridge.bridge = true;
        let runs = overhang_runs(&bridge);
        assert_eq!(
            runs.iter().map(|run| run.bridge).collect::<Vec<_>>(),
            vec![false, true, false]
        );
    }

    #[test]
    fn fuzzy_skin_points_are_deterministic_bounded_and_fallback_safely() {
        let square = vec![[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0]];
        let first = fuzzy_skin_points(&square, true, 0.5, 0.3, 7, 0.4, |_| true);
        let second = fuzzy_skin_points(&square, true, 0.5, 0.3, 7, 0.4, |_| true);
        assert_eq!(
            first, second,
            "same seed and points must give the same path"
        );
        assert_ne!(first, square, "fuzzy skin must offset the outer wall");
        let other_seed = fuzzy_skin_points(&square, true, 0.5, 0.3, 8, 0.4, |_| true);
        assert_ne!(first, other_seed, "a new seed must change the pattern");
        for point in &first {
            let edge_distance = point[0]
                .abs()
                .min((point[0] - 10.0).abs())
                .min(point[1].abs())
                .min((point[1] - 10.0).abs());
            assert!(
                edge_distance <= 0.3 + 1e-9,
                "offset point {point:?} left the thickness envelope"
            );
        }
        let fallback = fuzzy_skin_points(&square, true, 0.5, 0.3, 7, 0.4, |_| false);
        assert!(!fallback.is_empty());
        for point in &fallback {
            assert!(
                point[0].abs() < 1e-9
                    || (point[0] - 10.0).abs() < 1e-9
                    || point[1].abs() < 1e-9
                    || (point[1] - 10.0).abs() < 1e-9,
                "fallback point {point:?} must stay on the unperturbed wall"
            );
        }
    }

    #[test]
    fn fuzzy_skin_emission_is_deterministic_per_seed_and_audits_clean() {
        let mut profile =
            crate::config::load_machine(&crate::paths::config_file("bearpole.toml")).unwrap();
        profile.print.fuzzy_skin_thickness_mm = 0.3;
        profile.print.fuzzy_skin_point_dist_mm = 0.5;
        profile.print.fuzzy_skin_seed = 7;
        let machine = Machine::new(profile.clone()).unwrap();
        let (first, _) =
            emit_test_box_stats_with_profile(profile.clone(), 1.0, false, &[0.25, 0.45], &[]);
        let (second, _) =
            emit_test_box_stats_with_profile(profile.clone(), 1.0, false, &[0.25, 0.45], &[]);
        assert_eq!(first, second, "fuzzy emission must be deterministic");
        audit(&first, &machine).unwrap();
        let mut other_seed = profile.clone();
        other_seed.print.fuzzy_skin_seed = 8;
        let (seeded, _) =
            emit_test_box_stats_with_profile(other_seed, 1.0, false, &[0.25, 0.45], &[]);
        assert_ne!(
            first, seeded,
            "different seeds must produce different G-code"
        );
        let mut off = profile;
        off.print.fuzzy_skin_thickness_mm = 0.0;
        let (plain, _) = emit_test_box_stats_with_profile(off, 1.0, false, &[0.25, 0.45], &[]);
        assert_ne!(
            first, plain,
            "fuzzy G-code must differ from fuzzy-off G-code"
        );
    }

    #[test]
    fn bridge_flow_ratio_scales_bridge_extrusion_and_audits_clean() {
        let profile =
            crate::config::load_machine(&crate::paths::config_file("bearpole.toml")).unwrap();
        let (plain, machine_plain) = emit_test_bridge(profile.clone(), 1.0);
        let (reduced, machine_reduced) = emit_test_bridge(profile.clone(), 0.8);
        audit(&plain, &machine_plain).unwrap();
        audit(&reduced, &machine_reduced).unwrap();
        let total_e = |gcode: &str| -> f64 {
            gcode
                .lines()
                .filter(|line| {
                    line.starts_with("G1 ") && line.contains(" X") && line.contains(" E")
                })
                .filter_map(|line| {
                    line.split_whitespace()
                        .find_map(|token| token.strip_prefix('E'))
                        .and_then(|value| value.parse::<f64>().ok())
                })
                .map(f64::abs)
                .sum()
        };
        let full_e = total_e(&plain);
        let reduced_e = total_e(&reduced);
        assert!(full_e > 0.0, "the bridge must extrude material");
        assert!(
            reduced_e < full_e * 0.9 && reduced_e > full_e * 0.65,
            "bridge flow ratio 0.8 must reduce bridge E: {reduced_e} vs {full_e}"
        );
    }

    #[test]
    fn a_closed_loop_is_not_split_for_cooling() {
        let path = crate::planner::PlannedPath {
            role: Role::OuterPerimeter,
            points: vec![[0.0, 0.0], [1.0, 0.0], [1.0, 1.0]],
            closed: true,
            width_mm: 0.45,
            crosses_boundary: false,
            overhang: true,
            overhang_ratio: 0.0,
            bridge: false,
            scarf_seam: false,
            object: None,
            point_overhang: vec![true, false, true],
            point_widths_mm: Vec::new(),
            point_z_mm: Vec::new(),
        };
        assert_eq!(overhang_runs(&path).len(), 1);
    }

    #[test]
    fn a_bridge_uses_its_own_fan_speed() {
        assert_eq!(path_fan(40.0, true, true, 100.0, 50.0), 100.0);
        assert_eq!(path_fan(40.0, true, false, 25.0, 50.0), 25.0);
        assert_eq!(path_fan(40.0, false, false, 100.0, 50.0), 40.0);
        assert_eq!(path_fan(40.0, false, true, 100.0, 50.0), 70.0);
        assert_eq!(path_fan(90.0, false, true, 100.0, 50.0), 95.0);
    }

    #[test]
    fn a_clear_travel_needs_no_detour() {
        let square = [[-10.0, -10.0], [10.0, -10.0], [10.0, 10.0], [-10.0, 10.0]];
        assert!(boundary_route([-5.0, 0.0], [5.0, 0.0], &square, 0.5).is_empty());
    }

    #[test]
    fn a_travel_that_crosses_a_wall_walks_around_the_outline() {
        let square = [[-10.0, -10.0], [10.0, -10.0], [10.0, 10.0], [-10.0, 10.0]];
        let route = boundary_route([0.0, 0.0], [20.0, 0.0], &square, 0.5);
        assert!(!route.is_empty(), "the travel must leave the part");
        for point in &route {
            assert!(
                point[0].abs() > 9.9 || point[1].abs() > 9.9,
                "waypoint {point:?} sits inside the part"
            );
        }
        let last = *route.last().unwrap();
        assert!(
            last[0] >= 10.0,
            "the route ends on the target side, got {last:?}"
        );
    }

    #[test]
    fn crossing_segments_are_detected() {
        assert!(segments_intersect(
            [0.0, 0.0],
            [10.0, 10.0],
            [0.0, 10.0],
            [10.0, 0.0]
        ));
        assert!(!segments_intersect(
            [0.0, 0.0],
            [5.0, 0.0],
            [0.0, 10.0],
            [10.0, 10.0]
        ));
    }

    #[test]
    fn a_solver_flow_boost_widens_the_bead_and_keeps_the_melt_ceiling() {
        let plain = flow_scaled_width(0.45, 1.0);
        let boosted = flow_scaled_width(0.45, 1.04);
        assert!((plain - 0.45).abs() < 1e-12);
        assert!((boosted - 0.468).abs() < 1e-9);
        assert!(
            bead_cross_section_mm2(boosted, 0.2) > bead_cross_section_mm2(plain, 0.2),
            "the boosted bead deposits more plastic"
        );
        // The melt ceiling is computed from the same bead, so a boosted path is never
        // printed faster than the plain one at the same ceiling.
        let plain_speed = crate::thermal::volumetric::throttle(180.0, plain, 0.2, 3.5).limited_mm_s;
        let boosted_speed =
            crate::thermal::volumetric::throttle(180.0, boosted, 0.2, 3.5).limited_mm_s;
        assert!(boosted_speed < plain_speed);
        // A wild solve is clamped, so the bead stays within half to 1.5x the width.
        assert!((flow_scaled_width(0.45, 9.0) - 0.675).abs() < 1e-9);
        assert!((flow_scaled_width(0.45, 0.0) - 0.225).abs() < 1e-9);
    }

    #[test]
    fn bead_cross_section_uses_the_rounded_bead_area() {
        let height = 0.2;
        let circle_area = std::f64::consts::PI * height * height / 4.0;
        assert!((bead_cross_section_mm2(height, height) - circle_area).abs() < 1e-12);
        let width = 0.5;
        let expected = width * height - height * height * (1.0 - std::f64::consts::PI / 4.0);
        assert!((bead_cross_section_mm2(width, height) - expected).abs() < 1e-12);
    }

    #[test]
    fn scarf_splits_long_edges_at_each_ramp_step() {
        let cuts = scarf_edge_cuts(0.0, 20.0, 20.0, 4.0, 4);
        assert_eq!(
            cuts,
            vec![0.0, 0.05, 0.1, 0.15, 0.2, 0.8, 0.85, 0.9, 0.95, 1.0]
        );
    }

    #[test]
    fn hop_segments_use_cruise_time() {
        // 10 mm at 100 mm/s and 1000 mm/s^2: a stopped move takes 0.2 s, a hop
        // segment of the same length 0.1 s.
        assert!((move_seconds(10.0, 100.0, 1000.0) - 0.2).abs() < 1e-9);
        assert!((travel_seconds(10.0, 100.0, 1000.0, true) - 0.1).abs() < 1e-9);
        assert!((travel_seconds(10.0, 100.0, 1000.0, false) - 0.2).abs() < 1e-9);
    }

    #[test]
    fn comment_text_keeps_every_line_a_comment() {
        assert_eq!(comment_text("EUR\nG28"), "; EUR\n; G28\n");
        assert!(comment_text("EUR\nG28")
            .lines()
            .all(|line| line.starts_with("; ")));
    }

    #[test]
    fn template_rendering_substitutes_known_keys() {
        let rendered = render_template(
            "START_PRINT BED={bed_temp} EXTRUDER={nozzle_temp}",
            &[("bed_temp", "65".into()), ("nozzle_temp", "225".into())],
        );
        assert_eq!(rendered, "START_PRINT BED=65 EXTRUDER=225");
    }

    #[test]
    fn template_rendering_keeps_unknown_keys() {
        let rendered = render_template("M117 {unknown}", &[]);
        assert_eq!(rendered, "M117 {unknown}");
    }

    #[test]
    fn audit_rejects_an_out_of_range_move() {
        let machine = Machine::new(
            crate::config::load_machine(&crate::paths::config_file("3dls.toml")).unwrap(),
        )
        .unwrap();
        let error = audit("G90\nG1 X300 Y10 F3000\n", &machine).unwrap_err();
        assert!(error.to_string().contains("outside"));
    }

    #[test]
    fn audit_rejects_an_over_fast_z_move() {
        let machine = Machine::new(
            crate::config::load_machine(&crate::paths::config_file("3dls.toml")).unwrap(),
        )
        .unwrap();
        let error = audit("G90\nG1 Z20 F6000\n", &machine).unwrap_err();
        assert!(error.to_string().contains("Z component"));
    }

    #[test]
    fn audit_rejects_an_over_fast_xy_move() {
        let machine = Machine::new(
            crate::config::load_machine(&crate::paths::config_file("3dls.toml")).unwrap(),
        )
        .unwrap();
        let error = audit("G90\nG1 X10 Y10 F20000\n", &machine).unwrap_err();
        assert!(error.to_string().contains("XY component"));
    }

    #[test]
    fn audit_samples_an_arc_instead_of_only_its_endpoint() {
        let machine = Machine::new(
            crate::config::load_machine(&crate::paths::config_file("3dls.toml")).unwrap(),
        )
        .unwrap();
        // A full circle whose start and end are both inside the box, but whose radius
        // leaves the bed. Only arc sampling can catch this.
        let error = audit(
            "G90\nG1 X10 Y10 F3000\nG3 X10 Y10 I300 J0 F3000\n",
            &machine,
        )
        .unwrap_err()
        .to_string();
        assert!(error.contains("outside"), "{error}");
    }

    #[test]
    fn audit_accepts_a_capped_z_move() {
        let machine = Machine::new(
            crate::config::load_machine(&crate::paths::config_file("3dls.toml")).unwrap(),
        )
        .unwrap();
        let audit = audit("G90\nG1 Z20 F720\n", &machine).unwrap();
        assert!((audit.max_z_feed_mm_s - 12.0).abs() < 1e-6);
    }

    #[test]
    fn small_perimeter_cap_slows_only_small_closed_perimeters() {
        let mut speeds = crate::config::load_machine(&crate::paths::config_file("3dls.toml"))
            .unwrap()
            .speeds;
        let small_loop = vec![[0.0, 0.0], [3.0, 0.0], [3.0, 3.0], [0.0, 3.0]];
        let large_loop = vec![[0.0, 0.0], [30.0, 0.0], [30.0, 30.0], [0.0, 30.0]];

        // Disabled by default (radius == 0).
        speeds.small_perimeter_radius_mm = 0.0;
        assert_eq!(
            small_perimeter_cap(true, Role::OuterPerimeter, &small_loop, &speeds),
            None
        );

        // Enabled for radius <= 4 mm: slows small closed perimeters, ignores large/open/infill.
        speeds.small_perimeter_radius_mm = 4.0;
        speeds.small_perimeter_mm_s = 22.0;
        assert_eq!(
            small_perimeter_cap(true, Role::OuterPerimeter, &small_loop, &speeds),
            Some(22.0)
        );
        assert_eq!(
            small_perimeter_cap(true, Role::InnerPerimeter, &small_loop, &speeds),
            Some(22.0)
        );
        assert_eq!(
            small_perimeter_cap(true, Role::OuterPerimeter, &large_loop, &speeds),
            None
        );
        assert_eq!(
            small_perimeter_cap(false, Role::OuterPerimeter, &small_loop, &speeds),
            None
        );
        assert_eq!(
            small_perimeter_cap(true, Role::SparseInfill, &small_loop, &speeds),
            None
        );
    }

    #[test]
    fn overhang_speed_cap_steps_down_by_tier() {
        let mut speeds = crate::config::load_machine(&crate::paths::config_file("3dls.toml"))
            .unwrap()
            .speeds;
        // Off by default.
        assert_eq!(
            overhang_speed_cap(Role::OuterPerimeter, 0.80, false, &speeds),
            None
        );

        speeds.overhang_slowdown_enabled = true;
        speeds.overhang_10_pct_mm_s = 60.0;
        speeds.overhang_25_pct_mm_s = 45.0;
        speeds.overhang_50_pct_mm_s = 30.0;
        speeds.overhang_75_pct_mm_s = 20.0;

        assert_eq!(
            overhang_speed_cap(Role::OuterPerimeter, 0.05, false, &speeds),
            None
        );
        assert_eq!(
            overhang_speed_cap(Role::OuterPerimeter, 0.15, false, &speeds),
            Some(60.0)
        );
        assert_eq!(
            overhang_speed_cap(Role::InnerPerimeter, 0.30, false, &speeds),
            Some(45.0)
        );
        assert_eq!(
            overhang_speed_cap(Role::OuterPerimeter, 0.55, false, &speeds),
            Some(30.0)
        );
        assert_eq!(
            overhang_speed_cap(Role::OuterPerimeter, 0.85, false, &speeds),
            Some(20.0)
        );
        // Bridges and infill are not capped by overhang tiers.
        assert_eq!(
            overhang_speed_cap(Role::OuterPerimeter, 0.85, true, &speeds),
            None
        );
        assert_eq!(
            overhang_speed_cap(Role::SparseInfill, 0.85, false, &speeds),
            None
        );
    }

    #[test]
    fn feature_pressure_advance_selects_role_and_falls_back() {
        let mut pa = crate::config::PressureAdvanceConfig::default();
        assert_eq!(
            feature_pressure_advance(1, Role::OuterPerimeter, false, &pa),
            None
        );

        pa.outer_wall = Some(0.035);
        pa.inner_wall = Some(0.045);
        pa.infill = Some(0.055);
        pa.overhang = Some(0.025);
        pa.first_layer = Some(0.030);

        assert_eq!(
            feature_pressure_advance(0, Role::OuterPerimeter, false, &pa),
            Some(0.030)
        );
        assert_eq!(
            feature_pressure_advance(1, Role::OuterPerimeter, false, &pa),
            Some(0.035)
        );
        assert_eq!(
            feature_pressure_advance(1, Role::OuterPerimeter, true, &pa),
            Some(0.025)
        );
        assert_eq!(
            feature_pressure_advance(1, Role::InnerPerimeter, false, &pa),
            Some(0.045)
        );
        assert_eq!(
            feature_pressure_advance(1, Role::SparseInfill, false, &pa),
            Some(0.055)
        );
    }

    #[test]
    fn move_time_has_an_acceleration_ramp() {
        // 100 mm at 100 mm/s with 1000 mm/s2: 0.1 s to reach speed, 0.9 s cruise,
        // and the same 0.1 s is the extra time the stop takes over pure cruise.
        assert!((move_seconds(100.0, 100.0, 1000.0) - 1.1).abs() < 1e-9);
        // A move shorter than the ramp never reaches the speed.
        let short = move_seconds(0.5, 100.0, 1000.0);
        assert!((short - 2.0 * (0.5f64 / 1000.0).sqrt()).abs() < 1e-9);
        assert_eq!(move_seconds(0.0, 100.0, 1000.0), 0.0);
    }

    #[test]
    fn duration_and_cost_read_well() {
        assert_eq!(format_duration(0.0), "0 s");
        assert_eq!(format_duration(95.0), "1 min 35 s");
        assert_eq!(format_duration(3725.0), "1 h 2 min");
        assert_eq!(format_cost(1.234, ""), "1.23");
        assert_eq!(format_cost(1.234, "EUR"), "1.23 EUR");
        // 1000 mm of 1.75 mm filament is 2.405 cm3; PLA at 1.24 g/cm3 is 2.98 g.
        let grams = filament_grams(1000.0, std::f64::consts::PI * 0.875 * 0.875, 1.24);
        assert!((grams - 2.982).abs() < 1e-3, "got {grams}");
    }

    fn emit_two_layer_box(flow_l0: f64, avoid_crossing: bool) -> String {
        emit_test_box("bearpole.toml", flow_l0, avoid_crossing, &[0.25, 0.45], &[])
    }

    fn emit_test_box(
        machine_file: &str,
        flow_l0: f64,
        avoid_crossing: bool,
        heights: &[f64],
        markers: &[LayerMarker],
    ) -> String {
        emit_test_box_stats(machine_file, flow_l0, avoid_crossing, heights, markers).0
    }

    fn emit_test_box_stats(
        machine_file: &str,
        flow_l0: f64,
        avoid_crossing: bool,
        heights: &[f64],
        markers: &[LayerMarker],
    ) -> (String, Stats) {
        let profile =
            crate::config::load_machine(&crate::paths::config_file(machine_file)).unwrap();
        emit_test_box_stats_with_profile(profile, flow_l0, avoid_crossing, heights, markers)
    }

    fn emit_test_box_stats_with_profile(
        profile: crate::config::MachineProfile,
        flow_l0: f64,
        avoid_crossing: bool,
        heights: &[f64],
        markers: &[LayerMarker],
    ) -> (String, Stats) {
        let machine = Machine::new(profile).unwrap();
        let machine_id = machine.profile.machine.id.clone();
        let mut material =
            crate::config::load_materials(&crate::paths::config_file("materials.toml"))
                .unwrap()
                .get("pla")
                .unwrap()
                .resolved(&machine_id);
        material.flow_ratio = 1.0;
        material.first_layer_flow_ratio = flow_l0;
        material.avoid_crossing_perimeters = avoid_crossing;
        let top = heights.iter().copied().fold(0.0f64, f64::max);

        let info = crate::mesh::ModelInfo {
            name: "box.stl".to_string(),
            triangles: 12,
            size_mm: [20.0, 20.0, top],
        };
        let settings = PlanSettings {
            layer_height_mm: 0.2,
            first_layer_height_mm: 0.25,
            width_mm: 0.45,
            first_layer_width_mm: 0.50,
            outer_wall_width_mm: None,
            inner_wall_width_mm: None,
            infill_width_mm: None,
            top_surface_width_mm: None,
            perimeters: 1,
            infill_density: 0.2,
            infill_pattern: crate::config::InfillPattern::Rectilinear,
            draft_auto_infill: false,
            top_solid_layers: 1,
            bottom_solid_layers: 1,
            infill_overlap_pct: 25.0,
            wall_ordering: crate::planner::WallOrdering::InnerOuter,
            arachne: false,
            nozzle_diameter_mm: 0.4,
            min_feature_size_ratio: 0.65,
            max_line_width_ratio: 1.35,
            reverse_on_odd_overhangs: false,
            elephant_foot_compensation_mm: 0.0,
            xy_hole_compensation_mm: 0.0,
            xy_contour_compensation_mm: 0.0,
            extra_perimeters_on_overhangs: false,
            ironing: false,
            ironing_spacing_mm: 0.1,
            ironing_flow_pct: 10.0,
            fuzzy_skin_thickness_mm: machine.profile.print.fuzzy_skin_thickness_mm,
            fuzzy_skin_point_dist_mm: machine.profile.print.fuzzy_skin_point_dist_mm,
            fuzzy_skin_seed: machine.profile.print.fuzzy_skin_seed,
            gradual_infill_steps: machine.profile.print.gradual_infill_steps,
            gradual_infill_step_height_mm: machine.profile.print.gradual_infill_step_height_mm,
            bridge_flow_ratio: machine.profile.print.bridge_flow_ratio,
            scarf_seams: false,
            seam_position: crate::planner::SeamPosition::Nearest,
            scarf_length_mm: 12.0,
            scarf_steps: 14,
            scarf_z_ramp_start_ratio: 0.5,
            support_interface_spacing_mm: 0.45,
            auto_brim_mm: 0.0,
            brim_type: crate::planner::BrimType::Full,
            mouse_ear_radius_mm: 8.0,
            draft_shield: false,
            shrinkage_xy_pct: 0.0,
            skirt_loops: 0,
            skirt_distance_mm: 3.0,
            first_layer_z_offset_mm: 0.0,
            avoid_crossing_perimeters: avoid_crossing,
            plate: Some(machine.plate()),
            objects: Vec::new(),
            z_range_modifiers: Vec::new(),
            object_overrides: Vec::new(),
        };
        let [cx, cy] = machine.target_center();
        let sq = vec![vec![
            [cx - 10.0, cy - 10.0],
            [cx + 10.0, cy - 10.0],
            [cx + 10.0, cy + 10.0],
            [cx - 10.0, cy + 10.0],
        ]];
        let raw: Vec<crate::slicer::RawLayer> = heights
            .iter()
            .map(|z| crate::slicer::RawLayer {
                z: *z,
                shapes: vec![sq.clone()],
                open_chains: 0,
            })
            .collect();
        let planned = crate::planner::plan(&raw, &settings, None);
        let support = crate::support::SupportSettings::from_config(
            &machine.profile,
            &material,
            settings.layer_height_mm,
        );
        let flow = crate::config::FlowLimit::resolve(
            machine.profile.extruder.max_volumetric_flow_mm3_s,
            material.max_volumetric_flow_mm3_s,
        );
        let input = GcodeInput {
            machine: &machine,
            material: &material,
            preset: crate::preset::Preset::Functional,
            flow,
            model: &info,
            settings: &settings,
            adaptive: false,
            overhang_cooling: false,
            objects: &[],
            support: &support,
            markers,
        };
        emit(&input, &planned).unwrap()
    }

    fn emit_test_bridge(profile: crate::config::MachineProfile, ratio: f64) -> (String, Machine) {
        let mut profile = profile;
        profile.print.bridge_flow_ratio = ratio;
        let machine = Machine::new(profile).unwrap();
        let machine_id = machine.profile.machine.id.clone();
        let material = crate::config::load_materials(&crate::paths::config_file("materials.toml"))
            .unwrap()
            .get("pla")
            .unwrap()
            .resolved(&machine_id);
        let info = crate::mesh::ModelInfo {
            name: "bridge.stl".to_string(),
            triangles: 12,
            size_mm: [20.0, 20.0, 0.2],
        };
        let settings = PlanSettings {
            layer_height_mm: 0.2,
            first_layer_height_mm: 0.2,
            width_mm: 0.45,
            first_layer_width_mm: 0.45,
            outer_wall_width_mm: None,
            inner_wall_width_mm: None,
            infill_width_mm: None,
            top_surface_width_mm: None,
            perimeters: 1,
            infill_density: 0.0,
            infill_pattern: crate::config::InfillPattern::Rectilinear,
            draft_auto_infill: false,
            top_solid_layers: 1,
            bottom_solid_layers: 1,
            infill_overlap_pct: 25.0,
            wall_ordering: crate::planner::WallOrdering::InnerOuter,
            arachne: false,
            nozzle_diameter_mm: 0.4,
            min_feature_size_ratio: 0.65,
            max_line_width_ratio: 1.35,
            reverse_on_odd_overhangs: false,
            elephant_foot_compensation_mm: 0.0,
            xy_hole_compensation_mm: 0.0,
            xy_contour_compensation_mm: 0.0,
            extra_perimeters_on_overhangs: false,
            ironing: false,
            ironing_spacing_mm: 0.1,
            ironing_flow_pct: 10.0,
            fuzzy_skin_thickness_mm: 0.0,
            fuzzy_skin_point_dist_mm: 0.8,
            fuzzy_skin_seed: 0,
            gradual_infill_steps: 0,
            gradual_infill_step_height_mm: 1.0,
            bridge_flow_ratio: ratio,
            scarf_seams: false,
            seam_position: crate::planner::SeamPosition::Nearest,
            scarf_length_mm: 12.0,
            scarf_steps: 14,
            scarf_z_ramp_start_ratio: 0.5,
            support_interface_spacing_mm: 0.45,
            auto_brim_mm: 0.0,
            brim_type: crate::planner::BrimType::Full,
            mouse_ear_radius_mm: 8.0,
            draft_shield: false,
            shrinkage_xy_pct: 0.0,
            skirt_loops: 0,
            skirt_distance_mm: 3.0,
            first_layer_z_offset_mm: 0.0,
            avoid_crossing_perimeters: false,
            plate: Some(machine.plate()),
            objects: Vec::new(),
            z_range_modifiers: Vec::new(),
            object_overrides: Vec::new(),
        };
        let [cx, cy] = machine.target_center();
        let path = crate::planner::PlannedPath {
            role: Role::SolidInfill,
            points: vec![[cx - 5.0, cy], [cx + 5.0, cy]],
            closed: false,
            width_mm: 0.45,
            crosses_boundary: false,
            overhang: true,
            overhang_ratio: 1.0,
            bridge: true,
            scarf_seam: false,
            object: None,
            point_overhang: Vec::new(),
            point_widths_mm: Vec::new(),
            point_z_mm: Vec::new(),
        };
        let layer = PlannedLayer {
            index: 0,
            z: 0.2,
            thickness_mm: 0.2,
            paths: vec![path],
            walls: Vec::new(),
            print_index: 0,
            safe_travel_z_mm: None,
            auto_infill_summary: None,
        };
        let support = crate::support::SupportSettings::from_config(
            &machine.profile,
            &material,
            settings.layer_height_mm,
        );
        let flow = crate::config::FlowLimit::resolve(
            machine.profile.extruder.max_volumetric_flow_mm3_s,
            material.max_volumetric_flow_mm3_s,
        );
        let input = GcodeInput {
            machine: &machine,
            material: &material,
            preset: crate::preset::Preset::Functional,
            flow,
            model: &info,
            settings: &settings,
            adaptive: false,
            overhang_cooling: false,
            objects: &[],
            support: &support,
            markers: &[],
        };
        let (gcode, _) = emit(&input, &[layer]).unwrap();
        (gcode, machine)
    }

    #[test]
    fn role_breakdown_sums_to_total_time_and_filament() {
        let (_, stats) = emit_test_box_stats("bearpole.toml", 1.0, false, &[0.25, 0.45], &[]);
        let time: f64 = stats.role_stats.iter().map(|role| role.seconds).sum();
        let filament: f64 = stats.role_stats.iter().map(|role| role.filament_mm).sum();
        let grams: f64 = stats.role_stats.iter().map(|role| role.filament_g).sum();
        assert!(stats.print_seconds > 0.0);
        assert!((time - stats.print_seconds).abs() < 1e-6);
        assert!((filament - stats.filament_mm).abs() < 1e-6);
        assert!((grams - stats.filament_g).abs() < 1e-6);
        assert_eq!(
            stats.role_stats[RoleCategory::Travel.index()].filament_mm,
            0.0
        );
        assert!(stats.role_stats[RoleCategory::Travel.index()].seconds > 0.0);
        assert!(
            stats.role_stats[RoleCategory::OuterWall.index()].filament_g > 0.0,
            "the box has printed walls"
        );
    }

    #[test]
    fn role_categories_map_every_toolpath_role_and_key() {
        let keys: Vec<&str> = RoleCategory::ALL.iter().map(|role| role.key()).collect();
        assert_eq!(
            keys,
            [
                "outer_wall",
                "inner_wall",
                "infill",
                "solid",
                "support",
                "travel"
            ]
        );
        for (index, category) in RoleCategory::ALL.into_iter().enumerate() {
            assert_eq!(category.index(), index);
            assert!(!category.label().is_empty());
        }
        assert_eq!(
            RoleCategory::from_role(Role::OuterPerimeter),
            RoleCategory::OuterWall
        );
        assert_eq!(
            RoleCategory::from_role(Role::Skirt),
            RoleCategory::OuterWall
        );
        assert_eq!(RoleCategory::from_role(Role::Brim), RoleCategory::OuterWall);
        assert_eq!(
            RoleCategory::from_role(Role::InnerPerimeter),
            RoleCategory::InnerWall
        );
        assert_eq!(
            RoleCategory::from_role(Role::SparseInfill),
            RoleCategory::Infill
        );
        assert_eq!(
            RoleCategory::from_role(Role::SolidInfill),
            RoleCategory::Solid
        );
        assert_eq!(RoleCategory::from_role(Role::Ironing), RoleCategory::Solid);
        assert_eq!(
            RoleCategory::from_role(Role::Support),
            RoleCategory::Support
        );
        assert_eq!(
            RoleCategory::from_role(Role::SupportInterface),
            RoleCategory::Support
        );
    }

    #[test]
    fn first_layer_moves_xy_before_lowering_z() {
        let gcode = emit_two_layer_box(1.0, false);
        let m83 = gcode.find("M83").unwrap();
        let g92 = gcode[m83..].find("G92 E0").map(|i| m83 + i).unwrap();
        let l0 = gcode.find("; LAYER:0").unwrap();
        assert!(
            m83 < g92 && g92 < l0,
            "G92 E0 must follow M83 before LAYER:0"
        );
        let first_xy = l0 + gcode[l0..].find("G0 X").unwrap();
        let first_z = l0 + gcode[l0..].find("G0 Z").unwrap();
        assert!(first_xy < first_z, "Layer 0 must move XY before lowering Z");
    }

    #[test]
    fn first_layer_flow_ratio_boosts_layer_zero_only() {
        let g100 = emit_two_layer_box(1.0, false);
        let g110 = emit_two_layer_box(1.10, false);
        let sum_e = |txt: &str, start: &str, end: Option<&str>| -> f64 {
            let s = txt.find(start).unwrap();
            let sub = match end.and_then(|e| txt[s..].find(e)) {
                Some(len) => &txt[s..s + len],
                None => &txt[s..],
            };
            sub.lines()
                .filter(|l| l.starts_with("G1 ") && l.contains(" X") && l.contains(" E"))
                .filter_map(|l| {
                    l.split_whitespace()
                        .find_map(|t| t.strip_prefix('E'))
                        .and_then(|v| v.parse::<f64>().ok())
                })
                .sum()
        };
        let l0_100 = sum_e(&g100, "; LAYER:0", Some("; LAYER:1"));
        let l0_110 = sum_e(&g110, "; LAYER:0", Some("; LAYER:1"));
        let l1_100 = sum_e(&g100, "; LAYER:1", None);
        let l1_110 = sum_e(&g110, "; LAYER:1", None);
        assert!(
            ((l0_110 / l0_100) - 1.10).abs() < 1e-3,
            "expected 10% boost on layer 0: {l0_100} -> {l0_110}"
        );
        assert!(
            (l1_110 - l1_100).abs() < 1e-3,
            "layer 1 must remain unchanged: {l1_100} vs {l1_110}"
        );
    }

    #[test]
    fn avoid_crossing_does_not_detour_before_first_extrusion() {
        let gcode = emit_two_layer_box(1.0, true);
        let l0 = gcode.find("; LAYER:0").unwrap();
        let first_extrude = l0 + gcode[l0..].find("G1 X").unwrap();
        let pre_extrude = &gcode[l0..first_extrude];
        let xy_travels = pre_extrude
            .lines()
            .filter(|l| l.starts_with("G0 X"))
            .count();
        assert_eq!(
            xy_travels, 1,
            "expected only the single initial XY approach before first extrusion:\n{pre_extrude}"
        );
    }

    #[test]
    fn layer_markers_emit_klipper_pause_and_color_change_at_exact_layers() {
        let markers = [
            LayerMarker {
                layer: 1,
                kind: LayerMarkerKind::Pause,
            },
            LayerMarker {
                layer: 2,
                kind: LayerMarkerKind::FilamentChange,
            },
        ];
        let gcode = emit_test_box("bearpole.toml", 1.0, false, &[0.25, 0.45, 0.65], &markers);
        let machine = Machine::new(
            crate::config::load_machine(&crate::paths::config_file("bearpole.toml")).unwrap(),
        )
        .unwrap();
        audit(&gcode, &machine).unwrap();
        assert!(gcode.contains("; layer markers: pause at layer 1, color change at layer 2"));
        let l0 = gcode.find("; LAYER:0\n").unwrap();
        let l1 = gcode.find("; LAYER:1\n").unwrap();
        let l2 = gcode.find("; LAYER:2\n").unwrap();
        let layer0 = &gcode[l0..l1];
        let layer1 = &gcode[l1..l2];
        let layer2 = &gcode[l2..];
        assert!(!layer0.contains("; MARKER:"));
        assert!(!layer0.contains("PAUSE"));
        let retract1 = layer1.find("G1 E-").expect("retract before park");
        let park1 = layer1.find("; PARK: layer 1 at z ").expect("park comment");
        let marker1 = layer1
            .find("; MARKER: pause at layer 1")
            .expect("pause marker");
        let wait1 = layer1
            .find("M400 ; wait for moves before layer marker")
            .expect("move wait before pause");
        let pause1 = layer1
            .find("PAUSE ; pause at layer 1 (send RESUME to continue)")
            .expect("Klipper PAUSE");
        let restore_xyz = layer1
            .find("G90 ; restore absolute XYZ after layer marker")
            .expect("XY mode restore");
        let restore_e = layer1
            .find("M83 ; restore relative extrusion after layer marker")
            .expect("extrusion mode restore");
        let resume1 = layer1.find("; RESUME: layer 1").expect("resume comment");
        let first_type1 = layer1.find("; TYPE:").expect("first path after resume");
        assert!(retract1 < park1);
        assert!(park1 < marker1 && marker1 < wait1 && wait1 < pause1);
        assert!(pause1 < restore_xyz && restore_xyz < restore_e && restore_e < resume1);
        assert!(resume1 < first_type1);
        assert!(layer2.contains("; MARKER: color change at layer 2"));
        assert!(layer2.contains("PAUSE ; change filament at layer 2, then send RESUME"));
        assert!(layer2.contains("; PARK: layer 2 at z "));
        assert!(layer2.contains("; RESUME: layer 2"));
        assert!(!layer2.contains("pause at layer 1"));
        assert_eq!(gcode.matches("PAUSE ;").count(), 2);
        assert!(!gcode.contains("M600"));
        assert!(!gcode.contains("\nM0 "));
    }

    #[test]
    fn layer_markers_emit_marlin_m0_and_m600_at_exact_layers() {
        let markers = [
            LayerMarker {
                layer: 1,
                kind: LayerMarkerKind::Pause,
            },
            LayerMarker {
                layer: 2,
                kind: LayerMarkerKind::FilamentChange,
            },
        ];
        let gcode = emit_test_box("3dls.toml", 1.0, false, &[0.25, 0.45, 0.65], &markers);
        let machine = Machine::new(
            crate::config::load_machine(&crate::paths::config_file("3dls.toml")).unwrap(),
        )
        .unwrap();
        audit(&gcode, &machine).unwrap();
        assert!(gcode.contains("; layer markers: pause at layer 1, color change at layer 2"));
        let l1 = gcode.find("; LAYER:1\n").unwrap();
        let l2 = gcode.find("; LAYER:2\n").unwrap();
        let layer1 = &gcode[l1..l2];
        let layer2 = &gcode[l2..];
        assert!(layer1.contains("; PARK: layer 1 at z "));
        assert!(layer1.contains("M400 ; wait for moves before layer marker"));
        assert!(layer1.contains("M0 Pause at layer 1 ; resume from the printer display"));
        assert!(layer1.contains("G90 ; restore absolute XYZ after layer marker"));
        assert!(layer1.contains("M83 ; restore relative extrusion after layer marker"));
        assert!(layer1.contains("; RESUME: layer 1"));
        assert!(!layer1.contains("M600"));
        assert!(!layer1.contains("PAUSE"));
        assert!(layer2.contains("; PARK: layer 2 at z "));
        assert!(layer2.contains("M600 ; change filament at layer 2"));
        assert!(layer2.contains("; RESUME: layer 2"));
        assert!(!layer2.contains("M0 Pause"));
        assert!(!layer2.contains("\nPAUSE"));
        assert_eq!(gcode.matches("M600 ;").count(), 1);
    }

    #[test]
    fn custom_layer_marker_gcode_replaces_firmware_defaults() {
        let markers = [
            LayerMarker {
                layer: 1,
                kind: LayerMarkerKind::Pause,
            },
            LayerMarker {
                layer: 2,
                kind: LayerMarkerKind::FilamentChange,
            },
        ];
        let mut profile =
            crate::config::load_machine(&crate::paths::config_file("bearpole.toml")).unwrap();
        profile.gcode.pause = "M117 Pause bed={bed_temp}".to_string();
        profile.gcode.filament_change = "M600\nM117 Change {material}".to_string();
        let (gcode, _) =
            emit_test_box_stats_with_profile(profile, 1.0, false, &[0.25, 0.45, 0.65], &markers);
        assert!(gcode.contains("\nM117 Pause bed="));
        assert!(gcode.contains("\nM600\nM117 Change PLA"));
        assert_eq!(gcode.matches("M600\nM117 Change").count(), 1);
    }

    #[test]
    fn support_body_uses_perimeter_speed_while_interface_uses_solid_speed() {
        let mut raw_profile =
            crate::config::load_machine(&crate::paths::config_file("bearpole.toml"))
                .unwrap()
                .for_material("petg");
        raw_profile.speeds.perimeter_mm_s = 80.0;
        raw_profile.speeds.solid_infill_mm_s = 45.0;
        raw_profile.speeds.first_layer_mm_s = 25.0;
        raw_profile.extruder.max_volumetric_flow_mm3_s = 25.0;
        raw_profile.cooling.min_layer_time_s = 0.0;
        raw_profile.traits = None;
        let machine = Machine::new(raw_profile).unwrap();
        let material = crate::config::load_materials(&crate::paths::config_file("materials.toml"))
            .unwrap()
            .get("petg")
            .unwrap()
            .resolved("bearpole");
        let support =
            crate::support::SupportSettings::from_config(&machine.profile, &material, 0.2);
        let settings = PlanSettings {
            layer_height_mm: 0.2,
            first_layer_height_mm: 0.25,
            width_mm: 0.45,
            first_layer_width_mm: 0.50,
            outer_wall_width_mm: None,
            inner_wall_width_mm: None,
            infill_width_mm: None,
            top_surface_width_mm: None,
            perimeters: 1,
            infill_density: 0.2,
            infill_pattern: crate::config::InfillPattern::Rectilinear,
            draft_auto_infill: false,
            top_solid_layers: 1,
            bottom_solid_layers: 1,
            infill_overlap_pct: 25.0,
            wall_ordering: crate::planner::WallOrdering::InnerOuter,
            arachne: false,
            nozzle_diameter_mm: 0.4,
            min_feature_size_ratio: 0.65,
            max_line_width_ratio: 1.35,
            reverse_on_odd_overhangs: false,
            elephant_foot_compensation_mm: 0.0,
            xy_hole_compensation_mm: 0.0,
            xy_contour_compensation_mm: 0.0,
            extra_perimeters_on_overhangs: false,
            ironing: false,
            ironing_spacing_mm: 0.1,
            ironing_flow_pct: 10.0,
            fuzzy_skin_thickness_mm: machine.profile.print.fuzzy_skin_thickness_mm,
            fuzzy_skin_point_dist_mm: machine.profile.print.fuzzy_skin_point_dist_mm,
            fuzzy_skin_seed: machine.profile.print.fuzzy_skin_seed,
            gradual_infill_steps: machine.profile.print.gradual_infill_steps,
            gradual_infill_step_height_mm: machine.profile.print.gradual_infill_step_height_mm,
            bridge_flow_ratio: machine.profile.print.bridge_flow_ratio,
            scarf_seams: false,
            seam_position: crate::planner::SeamPosition::Nearest,
            scarf_length_mm: 12.0,
            scarf_steps: 14,
            scarf_z_ramp_start_ratio: 0.5,
            support_interface_spacing_mm: 0.45,
            auto_brim_mm: 0.0,
            brim_type: crate::planner::BrimType::Full,
            mouse_ear_radius_mm: 8.0,
            draft_shield: false,
            shrinkage_xy_pct: 0.0,
            skirt_loops: 0,
            skirt_distance_mm: 3.0,
            first_layer_z_offset_mm: 0.0,
            avoid_crossing_perimeters: false,
            plate: Some(machine.plate()),
            objects: Vec::new(),
            z_range_modifiers: Vec::new(),
            object_overrides: Vec::new(),
        };
        let raw = vec![
            crate::slicer::RawLayer {
                z: 0.25,
                shapes: Vec::new(),
                open_chains: 0,
            },
            crate::slicer::RawLayer {
                z: 0.45,
                shapes: Vec::new(),
                open_chains: 0,
            },
        ];
        let body_sq = vec![vec![[0.0, 0.0], [20.0, 0.0], [20.0, 20.0], [0.0, 20.0]]];
        let iface_sq = vec![vec![[30.0, 0.0], [40.0, 0.0], [40.0, 10.0], [30.0, 10.0]]];
        let sup_regions = crate::support::SupportRegions {
            body: vec![vec![body_sq.clone()], vec![body_sq]],
            interface: vec![vec![iface_sq.clone()], vec![iface_sq]],
        };
        let planned = crate::planner::plan(&raw, &settings, Some(&sup_regions));
        let info = crate::mesh::ModelInfo {
            name: "sup-speed".to_string(),
            triangles: 12,
            size_mm: [40.0, 20.0, 0.45],
        };
        let input = GcodeInput {
            machine: &machine,
            material: &material,
            preset: crate::preset::Preset::Functional,
            flow: crate::config::FlowLimit::resolve(25.0, 25.0),
            model: &info,
            settings: &settings,
            adaptive: false,
            overhang_cooling: false,
            objects: &[],
            support: &support,
            markers: &[],
        };
        let (gcode, _) = emit(&input, &planned).unwrap();
        let l0_end = gcode.find("; LAYER:1").unwrap();
        let l0 = &gcode[gcode.find("; LAYER:0").unwrap()..l0_end];
        let l1 = &gcode[l0_end..];

        // Layer 0 clamps both to first_layer_mm_s (25 * 60 = F1500).
        let l0_sup = l0.split("; TYPE:support\n").nth(1).unwrap();
        assert!(
            l0_sup.contains("F1500"),
            "layer 0 support must clamp to F1500:\n{l0_sup}"
        );

        // Layer 1 prints support body at perimeter speed (80 * 60 = F4800)
        // and support interface at solid infill speed (45 * 60 = F2700).
        let l1_sup = l1
            .split("; TYPE:support\n")
            .nth(1)
            .unwrap()
            .split("; TYPE:")
            .next()
            .unwrap();
        let l1_iface = l1.split("; TYPE:support_interface\n").nth(1).unwrap();
        assert!(
            l1_sup.contains("F4800"),
            "layer 1 support must use F4800:\n{l1_sup}"
        );
        assert!(
            l1_iface.contains("F2700"),
            "layer 1 support interface must use F2700:\n{l1_iface}"
        );
    }
}
