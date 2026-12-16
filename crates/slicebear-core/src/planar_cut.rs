//! Planar cuts: split a closed manifold mesh with a plane and cap both halves.
//!
//! The plane is `normal · p = distance`, with a unit normal. Each triangle is
//! clipped against both half-spaces. The open boundary loops on the plane are
//! closed by `mesh_repair::repair`, which welds the shared cut vertices and fills
//! the caps with ear clipping. Both output halves are watertight manifolds and
//! sit with their lowest point at `z = 0`.

use crate::error::{Error, Result};
use crate::mesh::{Mesh, Tri, Vec3};

const PLANE_EPS: f64 = 1e-9;
const SOCKET_WALL_CLEARANCE_MM: f64 = 1.0;
const SOCKET_BOTTOM_CLEARANCE_MM: f64 = 1.0;
const SOCKET_SPACING_CLEARANCE_MM: f64 = 1.0;
const SOCKET_SEGMENTS: usize = 32;
const MAX_DOWEL_SOCKETS: usize = 8;

/// A plane used to cut a mesh in two: `normal · p = distance`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CutPlane {
    /// Unit normal pointing to the positive half.
    pub normal: Vec3,
    /// Signed distance from the origin along `normal`.
    pub distance: f64,
}

impl CutPlane {
    /// Build a plane from a normal and a distance. The normal is normalized,
    /// and the distance is divided by the normal length so the same plane is
    /// described in every scale.
    pub fn new(normal: Vec3, distance: f64) -> Result<Self> {
        if !normal.iter().all(|value| value.is_finite()) || !distance.is_finite() {
            return Err(Error::mesh("cut plane values must be finite"));
        }
        let length = (normal[0] * normal[0] + normal[1] * normal[1] + normal[2] * normal[2]).sqrt();
        if length <= 1e-12 {
            return Err(Error::mesh("cut plane normal must not be zero"));
        }
        Ok(Self {
            normal: [normal[0] / length, normal[1] / length, normal[2] / length],
            distance: distance / length,
        })
    }

    /// A horizontal plane at the given Z height.
    pub fn z(height: f64) -> Result<Self> {
        Self::new([0.0, 0.0, 1.0], height)
    }

    /// Signed distance from a point to the plane. Positive points sit on the
    /// positive half-space side.
    pub fn signed_distance(&self, point: Vec3) -> f64 {
        self.normal[0] * point[0] + self.normal[1] * point[1] + self.normal[2] * point[2]
            - self.distance
    }
}

/// Optional cylindrical alignment dowel sockets for a planar cut.
///
/// Each half gets matching blind holes in its cut face at the same cross-section
/// positions. Use separate dowel pins to align the halves.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DowelSockets {
    /// Number of sockets in each half (1 through 8).
    pub count: usize,
    /// Socket diameter in millimetres.
    pub diameter_mm: f64,
    /// Blind depth of each socket in millimetres.
    pub depth_mm: f64,
}

impl Default for DowelSockets {
    fn default() -> Self {
        Self {
            count: 2,
            diameter_mm: 4.0,
            depth_mm: 6.0,
        }
    }
}

/// Options for a planar cut.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct CutOptions {
    /// Optional matching dowel sockets in both cut faces.
    pub dowel_sockets: Option<DowelSockets>,
}

/// Cut a closed manifold mesh with `plane`.
///
/// Returns `(negative, positive)`: the half on `normal · p <= distance` first,
/// then the half on `normal · p >= distance`. Both halves are watertight
/// manifolds and each is translated down so its minimum Z is `0`.
pub fn cut_mesh(mesh: &Mesh, plane: &CutPlane) -> Result<(Mesh, Mesh)> {
    cut_mesh_with_options(mesh, plane, &CutOptions::default())
}

/// Cut a closed manifold mesh with `plane` and optional dowel sockets.
///
/// Dowel sockets are matching blind cylindrical holes in both cut faces. They
/// keep at least 1 mm of wall clearance to the cross-section boundary, 1 mm
/// between sockets and 1 mm of bottom wall.
pub fn cut_mesh_with_options(
    mesh: &Mesh,
    plane: &CutPlane,
    options: &CutOptions,
) -> Result<(Mesh, Mesh)> {
    if !mesh.diagnose().is_manifold() {
        return Err(Error::mesh(
            "planar cut needs a watertight manifold mesh; repair it first",
        ));
    }
    let mut min_side = f64::INFINITY;
    let mut max_side = f64::NEG_INFINITY;
    for triangle in &mesh.triangles {
        for &point in triangle {
            let side = plane.signed_distance(point);
            min_side = min_side.min(side);
            max_side = max_side.max(side);
        }
    }
    if min_side >= -1e-6 || max_side <= 1e-6 {
        return Err(Error::mesh("the cut plane does not pass through the solid"));
    }

    let (negative, positive) = if let Some(sockets) = options.dowel_sockets {
        validate_dowel_sockets(&sockets)?;
        let (u_axis, v_axis, origin) = plane_basis(plane);
        let segments = section_segments(mesh, plane, u_axis, v_axis, origin);
        let centers = place_socket_centers(&segments, &sockets)?;
        validate_socket_depth(mesh, plane, u_axis, v_axis, origin, &centers, &sockets)?;
        let mut negative_tris = clip_half(mesh, plane, false);
        let mut positive_tris = clip_half(mesh, plane, true);
        let outward_negative = plane.normal;
        let outward_positive = [-plane.normal[0], -plane.normal[1], -plane.normal[2]];
        negative_tris.extend(socket_triangles(
            u_axis,
            v_axis,
            origin,
            &centers,
            &sockets,
            outward_negative,
        ));
        positive_tris.extend(socket_triangles(
            u_axis,
            v_axis,
            origin,
            &centers,
            &sockets,
            outward_positive,
        ));
        (
            finish_half(negative_tris, "negative")?,
            finish_half(positive_tris, "positive")?,
        )
    } else {
        (
            finish_half(clip_half(mesh, plane, false), "negative")?,
            finish_half(clip_half(mesh, plane, true), "positive")?,
        )
    };
    Ok((negative, positive))
}

fn validate_dowel_sockets(sockets: &DowelSockets) -> Result<()> {
    if sockets.count == 0 || sockets.count > MAX_DOWEL_SOCKETS {
        return Err(Error::mesh(format!(
            "dowel socket count must be between 1 and {MAX_DOWEL_SOCKETS}"
        )));
    }
    if !sockets.diameter_mm.is_finite() || sockets.diameter_mm <= 0.0 {
        return Err(Error::mesh(
            "dowel socket diameter must be greater than zero",
        ));
    }
    if !sockets.depth_mm.is_finite() || sockets.depth_mm <= 0.0 {
        return Err(Error::mesh("dowel socket depth must be greater than zero"));
    }
    Ok(())
}

fn plane_basis(plane: &CutPlane) -> (Vec3, Vec3, Vec3) {
    let n = plane.normal;
    let reference = if n[0].abs() < 0.8 {
        [1.0, 0.0, 0.0]
    } else {
        [0.0, 1.0, 0.0]
    };
    let u_raw = cross(reference, n);
    let length = dot(u_raw, u_raw).sqrt();
    let u_axis = [u_raw[0] / length, u_raw[1] / length, u_raw[2] / length];
    let v_axis = cross(n, u_axis);
    let origin = [
        n[0] * plane.distance,
        n[1] * plane.distance,
        n[2] * plane.distance,
    ];
    (u_axis, v_axis, origin)
}

type SectionSegment = ([f64; 2], [f64; 2]);

fn project_plane_point(point: Vec3, origin: Vec3, u_axis: Vec3, v_axis: Vec3) -> [f64; 2] {
    let delta = sub(point, origin);
    [dot(delta, u_axis), dot(delta, v_axis)]
}

fn section_point(points: &mut Vec<Vec3>, point: Vec3) {
    if points
        .iter()
        .all(|existing| distance(*existing, point) > 1e-7)
    {
        points.push(point);
    }
}

fn section_segments(
    mesh: &Mesh,
    plane: &CutPlane,
    u_axis: Vec3,
    v_axis: Vec3,
    origin: Vec3,
) -> Vec<SectionSegment> {
    let mut segments = Vec::new();
    for triangle in &mesh.triangles {
        let side = [
            plane.signed_distance(triangle[0]),
            plane.signed_distance(triangle[1]),
            plane.signed_distance(triangle[2]),
        ];
        let mut points = Vec::new();
        for corner in 0..3 {
            if side[corner].abs() <= PLANE_EPS {
                section_point(&mut points, triangle[corner]);
            }
        }
        for edge in 0..3 {
            let next = (edge + 1) % 3;
            let crosses = (side[edge] > PLANE_EPS && side[next] < -PLANE_EPS)
                || (side[edge] < -PLANE_EPS && side[next] > PLANE_EPS);
            if crosses {
                section_point(
                    &mut points,
                    intersection(
                        triangle[edge],
                        triangle[next],
                        side[edge],
                        side[next],
                        plane,
                    ),
                );
            }
        }
        let mut best = (0usize, 1usize, 0.0_f64);
        for i in 0..points.len() {
            for j in (i + 1)..points.len() {
                let d2 = distance_sq(points[i], points[j]);
                if d2 > best.2 {
                    best = (i, j, d2);
                }
            }
        }
        if points.len() < 2 || best.2 <= 1e-14 {
            continue;
        }
        let mut a = points[best.0];
        let mut b = points[best.1];
        let normal = cross(sub(triangle[1], triangle[0]), sub(triangle[2], triangle[0]));
        let tangent = cross(plane.normal, normal);
        if dot(sub(b, a), tangent) < 0.0 {
            std::mem::swap(&mut a, &mut b);
        }
        let a2 = project_plane_point(a, origin, u_axis, v_axis);
        let b2 = project_plane_point(b, origin, u_axis, v_axis);
        if distance2(a2, b2) > 1e-7 {
            segments.push((a2, b2));
        }
    }
    segments
}

fn orient2d(a: [f64; 2], b: [f64; 2], c: [f64; 2]) -> f64 {
    (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0])
}

fn point_in_section(point: [f64; 2], segments: &[SectionSegment]) -> bool {
    let mut winding = 0i32;
    for &(a, b) in segments {
        if a[1] <= point[1] {
            if b[1] > point[1] && orient2d(a, b, point) > 0.0 {
                winding += 1;
            }
        } else if b[1] <= point[1] && orient2d(a, b, point) < 0.0 {
            winding -= 1;
        }
    }
    winding != 0
}

fn point_segment_distance_sq(point: [f64; 2], a: [f64; 2], b: [f64; 2]) -> f64 {
    let dx = b[0] - a[0];
    let dy = b[1] - a[1];
    let length_sq = dx * dx + dy * dy;
    if length_sq <= 1e-18 {
        return distance2(point, a);
    }
    let t = (((point[0] - a[0]) * dx + (point[1] - a[1]) * dy) / length_sq).clamp(0.0, 1.0);
    let closest = [a[0] + dx * t, a[1] + dy * t];
    distance2(point, closest)
}

fn distance2(a: [f64; 2], b: [f64; 2]) -> f64 {
    let dx = a[0] - b[0];
    let dy = a[1] - b[1];
    dx * dx + dy * dy
}

fn no_socket_room(sockets: &DowelSockets) -> Error {
    Error::mesh(format!(
        "no room for {} dowel socket{} of {:.1} mm diameter with {:.1} mm wall clearance in the cut cross-section",
        sockets.count,
        if sockets.count == 1 { "" } else { "s" },
        sockets.diameter_mm,
        SOCKET_WALL_CLEARANCE_MM
    ))
}

fn place_socket_centers(
    segments: &[SectionSegment],
    sockets: &DowelSockets,
) -> Result<Vec<[f64; 2]>> {
    if segments.is_empty() {
        return Err(no_socket_room(sockets));
    }
    let mut min_x = f64::INFINITY;
    let mut max_x = f64::NEG_INFINITY;
    let mut min_y = f64::INFINITY;
    let mut max_y = f64::NEG_INFINITY;
    for &(a, b) in segments {
        for point in [a, b] {
            min_x = min_x.min(point[0]);
            max_x = max_x.max(point[0]);
            min_y = min_y.min(point[1]);
            max_y = max_y.max(point[1]);
        }
    }
    let radius = sockets.diameter_mm * 0.5;
    let margin = radius + SOCKET_WALL_CLEARANCE_MM;
    let min_spacing = sockets.diameter_mm + SOCKET_SPACING_CLEARANCE_MM;
    let mid_x = (min_x + max_x) * 0.5;
    let mid_y = (min_y + max_y) * 0.5;
    let half_x = (max_x - min_x) * 0.5 - margin;
    let half_y = (max_y - min_y) * 0.5 - margin;
    if half_x < 0.0 || half_y < 0.0 {
        return Err(no_socket_room(sockets));
    }

    let base_step = (sockets.diameter_mm * 0.5).clamp(0.5, 2.0);
    let intervals_x = if half_x <= 1e-9 {
        0
    } else {
        ((half_x / base_step).ceil() as usize).clamp(1, 32)
    };
    let intervals_y = if half_y <= 1e-9 {
        0
    } else {
        ((half_y / base_step).ceil() as usize).clamp(1, 32)
    };
    let axis = |mid: f64, half: f64, intervals: usize| -> Vec<f64> {
        if intervals == 0 {
            vec![mid]
        } else {
            let step = half / intervals as f64;
            (0..=intervals * 2)
                .map(|index| mid + (index as f64 - intervals as f64) * step)
                .collect()
        }
    };
    let xs = axis(mid_x, half_x, intervals_x);
    let ys = axis(mid_y, half_y, intervals_y);
    let nx = xs.len();
    let ny = ys.len();
    let required_sq = margin * margin;
    let mut grid: Vec<Option<f64>> = vec![None; nx * ny];
    for (iy, &y) in ys.iter().enumerate() {
        for (ix, &x) in xs.iter().enumerate() {
            let point = [x, y];
            if !point_in_section(point, segments) {
                continue;
            }
            let min_d2 = segments
                .iter()
                .map(|&(a, b)| point_segment_distance_sq(point, a, b))
                .fold(f64::INFINITY, f64::min);
            if min_d2 + 1e-7 < required_sq {
                continue;
            }
            grid[iy * nx + ix] = Some(min_d2.sqrt());
        }
    }
    let valid: Vec<(usize, usize, f64)> = (0..nx * ny)
        .filter_map(|index| grid[index].map(|clearance| (index % nx, index / nx, clearance)))
        .collect();
    if valid.len() < sockets.count {
        return Err(no_socket_room(sockets));
    }

    let mut chosen: Vec<[f64; 2]> = Vec::new();
    if sockets.count == 1 {
        let mut best: Option<(f64, [f64; 2])> = None;
        for &(ix, iy, clearance) in &valid {
            let point = [xs[ix], ys[iy]];
            let replace = best.is_none_or(|(best_clearance, best_point)| {
                clearance > best_clearance + 1e-9
                    || ((clearance - best_clearance).abs() <= 1e-9 && point < best_point)
            });
            if replace {
                best = Some((clearance, point));
            }
        }
        if let Some((_, point)) = best {
            chosen.push(point);
        }
    } else if sockets.count == 2 {
        let mut best_pair: Option<(f64, f64, [f64; 2], [f64; 2])> = None;
        for &(ix, iy, clearance) in &valid {
            let mirror_x = nx - 1 - ix;
            let mirror_y = ny - 1 - iy;
            let mirror_index = mirror_y * nx + mirror_x;
            if iy * nx + ix >= mirror_index {
                continue;
            }
            let Some(mirror_clearance) = grid[mirror_index] else {
                continue;
            };
            let point = [xs[ix], ys[iy]];
            let mirror = [xs[mirror_x], ys[mirror_y]];
            let separation_sq = distance2(point, mirror);
            if separation_sq + 1e-7 < min_spacing * min_spacing {
                continue;
            }
            let min_clearance = clearance.min(mirror_clearance);
            let replace = best_pair.is_none_or(|(best_clearance, best_sep, _, _)| {
                min_clearance > best_clearance + 1e-9
                    || ((min_clearance - best_clearance).abs() <= 1e-9
                        && separation_sq > best_sep + 1e-9)
            });
            if replace {
                best_pair = Some((min_clearance, separation_sq, point, mirror));
            }
        }
        if let Some((_, _, first, second)) = best_pair {
            chosen.push(first);
            chosen.push(second);
        }
    }

    if chosen.is_empty() {
        let mut best: Option<(f64, [f64; 2])> = None;
        for &(ix, iy, clearance) in &valid {
            let point = [xs[ix], ys[iy]];
            let replace = best.is_none_or(|(best_clearance, best_point)| {
                clearance > best_clearance + 1e-9
                    || ((clearance - best_clearance).abs() <= 1e-9 && point < best_point)
            });
            if replace {
                best = Some((clearance, point));
            }
        }
        if let Some((_, point)) = best {
            chosen.push(point);
        }
    }
    while chosen.len() < sockets.count {
        let mut best: Option<(f64, f64, [f64; 2])> = None;
        for &(ix, iy, clearance) in &valid {
            let point = [xs[ix], ys[iy]];
            let closest = chosen
                .iter()
                .map(|selected| distance2(point, *selected).sqrt())
                .fold(f64::INFINITY, f64::min);
            if closest + 1e-7 < min_spacing {
                continue;
            }
            let replace = best.is_none_or(|(best_distance, best_clearance, best_point)| {
                closest > best_distance + 1e-9
                    || ((closest - best_distance).abs() <= 1e-9
                        && (clearance > best_clearance + 1e-9
                            || ((clearance - best_clearance).abs() <= 1e-9 && point < best_point)))
            });
            if replace {
                best = Some((closest, clearance, point));
            }
        }
        match best {
            Some((_, _, point)) => chosen.push(point),
            None => return Err(no_socket_room(sockets)),
        }
    }
    Ok(chosen)
}

fn ray_triangle_distance(origin: Vec3, direction: Vec3, triangle: &Tri) -> Option<f64> {
    let edge1 = sub(triangle[1], triangle[0]);
    let edge2 = sub(triangle[2], triangle[0]);
    let pvec = cross(direction, edge2);
    let determinant = dot(edge1, pvec);
    if determinant.abs() <= 1e-12 {
        return None;
    }
    let inverse = 1.0 / determinant;
    let tvec = sub(origin, triangle[0]);
    let u = dot(tvec, pvec) * inverse;
    if !(-1e-9..=1.0 + 1e-9).contains(&u) {
        return None;
    }
    let qvec = cross(tvec, edge1);
    let v = dot(direction, qvec) * inverse;
    if v < -1e-9 || u + v > 1.0 + 1e-9 {
        return None;
    }
    let t = dot(edge2, qvec) * inverse;
    (t > 1e-6).then_some(t)
}

fn first_hit_distance(mesh: &Mesh, origin: Vec3, direction: Vec3) -> Option<f64> {
    let mut best = f64::INFINITY;
    for triangle in &mesh.triangles {
        if let Some(t) = ray_triangle_distance(origin, direction, triangle) {
            best = best.min(t);
        }
    }
    best.is_finite().then_some(best)
}

fn validate_socket_depth(
    mesh: &Mesh,
    plane: &CutPlane,
    u_axis: Vec3,
    v_axis: Vec3,
    origin: Vec3,
    centers: &[[f64; 2]],
    sockets: &DowelSockets,
) -> Result<()> {
    let radius = sockets.diameter_mm * 0.5;
    let along_negative = [-plane.normal[0], -plane.normal[1], -plane.normal[2]];
    let along_positive = plane.normal;
    let mut min_thickness = f64::INFINITY;
    for &center in centers {
        let base = [
            origin[0] + u_axis[0] * center[0] + v_axis[0] * center[1],
            origin[1] + u_axis[1] * center[0] + v_axis[1] * center[1],
            origin[2] + u_axis[2] * center[0] + v_axis[2] * center[1],
        ];
        let mut samples = Vec::with_capacity(9);
        samples.push(base);
        for step in 0..8 {
            let angle = std::f64::consts::TAU * step as f64 / 8.0;
            let cos = angle.cos();
            let sin = angle.sin();
            samples.push([
                base[0] + radius * (u_axis[0] * cos + v_axis[0] * sin),
                base[1] + radius * (u_axis[1] * cos + v_axis[1] * sin),
                base[2] + radius * (u_axis[2] * cos + v_axis[2] * sin),
            ]);
        }
        for &sample in &samples {
            for &direction in &[along_negative, along_positive] {
                let thickness = first_hit_distance(mesh, sample, direction).ok_or_else(|| {
                    Error::mesh("could not measure material depth for dowel sockets")
                })?;
                min_thickness = min_thickness.min(thickness);
            }
        }
    }
    let required = sockets.depth_mm + SOCKET_BOTTOM_CLEARANCE_MM;
    if min_thickness + 1e-6 < required {
        let maximum = (min_thickness - SOCKET_BOTTOM_CLEARANCE_MM).max(0.0);
        return Err(Error::mesh(format!(
            "dowel sockets need {:.1} mm depth plus {:.1} mm bottom wall, but only {:.1} mm of material is available (maximum depth {:.1} mm)",
            sockets.depth_mm, SOCKET_BOTTOM_CLEARANCE_MM, min_thickness, maximum
        )));
    }
    Ok(())
}

fn socket_triangles(
    u_axis: Vec3,
    v_axis: Vec3,
    origin: Vec3,
    centers: &[[f64; 2]],
    sockets: &DowelSockets,
    outward: Vec3,
) -> Vec<Tri> {
    let radius = sockets.diameter_mm * 0.5;
    let depth = sockets.depth_mm;
    let into = [-outward[0], -outward[1], -outward[2]];
    let e1 = u_axis;
    let e2 = if dot(cross(u_axis, v_axis), outward) >= 0.0 {
        v_axis
    } else {
        [-v_axis[0], -v_axis[1], -v_axis[2]]
    };
    let mut triangles = Vec::new();
    for &center in centers {
        let top_center = [
            origin[0] + u_axis[0] * center[0] + v_axis[0] * center[1],
            origin[1] + u_axis[1] * center[0] + v_axis[1] * center[1],
            origin[2] + u_axis[2] * center[0] + v_axis[2] * center[1],
        ];
        let bottom_center = [
            top_center[0] + into[0] * depth,
            top_center[1] + into[1] * depth,
            top_center[2] + into[2] * depth,
        ];
        let mut top = Vec::with_capacity(SOCKET_SEGMENTS);
        let mut bottom = Vec::with_capacity(SOCKET_SEGMENTS);
        for step in 0..SOCKET_SEGMENTS {
            let angle = std::f64::consts::TAU * step as f64 / SOCKET_SEGMENTS as f64;
            let cos = angle.cos();
            let sin = angle.sin();
            let top_point = [
                top_center[0] + radius * (e1[0] * cos + e2[0] * sin),
                top_center[1] + radius * (e1[1] * cos + e2[1] * sin),
                top_center[2] + radius * (e1[2] * cos + e2[2] * sin),
            ];
            top.push(top_point);
            bottom.push([
                top_point[0] + into[0] * depth,
                top_point[1] + into[1] * depth,
                top_point[2] + into[2] * depth,
            ]);
        }
        for step in 0..SOCKET_SEGMENTS {
            let next = (step + 1) % SOCKET_SEGMENTS;
            triangles.push([top[step], top[next], bottom[next]]);
            triangles.push([top[step], bottom[next], bottom[step]]);
            triangles.push([bottom_center, bottom[step], bottom[next]]);
        }
    }
    triangles
}

fn distance_sq(a: Vec3, b: Vec3) -> f64 {
    let d = sub(a, b);
    dot(d, d)
}

fn clip_half(mesh: &Mesh, plane: &CutPlane, positive: bool) -> Vec<Tri> {
    let mut out = Vec::new();
    for triangle in &mesh.triangles {
        let side = [
            plane.signed_distance(triangle[0]),
            plane.signed_distance(triangle[1]),
            plane.signed_distance(triangle[2]),
        ];
        if side.iter().all(|value| value.abs() <= PLANE_EPS) {
            // A face lying on the cut plane belongs to neither half; the cap
            // closes the cut surface cleanly.
            continue;
        }
        let inside = |value: f64| {
            if positive {
                value >= -PLANE_EPS
            } else {
                value <= PLANE_EPS
            }
        };
        let mut polygon: Vec<Vec3> = Vec::with_capacity(4);
        for index in 0..3 {
            let previous = (index + 2) % 3;
            let current = index;
            let sp = side[previous];
            let sc = side[current];
            let a = triangle[previous];
            let b = triangle[current];
            if inside(sc) {
                if !inside(sp) {
                    polygon.push(intersection(a, b, sp, sc, plane));
                }
                polygon.push(b);
            } else if inside(sp) {
                polygon.push(intersection(a, b, sp, sc, plane));
            }
        }
        let polygon = clean_polygon(polygon);
        if polygon.len() < 3 {
            continue;
        }
        for index in 1..polygon.len() - 1 {
            let tri = [polygon[0], polygon[index], polygon[index + 1]];
            let normal = cross(sub(tri[1], tri[0]), sub(tri[2], tri[0]));
            if dot(normal, normal) > 1e-18 {
                out.push(tri);
            }
        }
    }
    out
}

fn intersection(a: Vec3, b: Vec3, sa: f64, sb: f64, plane: &CutPlane) -> Vec3 {
    let denominator = sa - sb;
    if denominator.abs() <= 1e-15 {
        return a;
    }
    let t = (sa / denominator).clamp(0.0, 1.0);
    let mut point = [
        a[0] + (b[0] - a[0]) * t,
        a[1] + (b[1] - a[1]) * t,
        a[2] + (b[2] - a[2]) * t,
    ];
    let side = plane.signed_distance(point);
    point[0] -= plane.normal[0] * side;
    point[1] -= plane.normal[1] * side;
    point[2] -= plane.normal[2] * side;
    point
}

fn clean_polygon(points: Vec<Vec3>) -> Vec<Vec3> {
    let mut out: Vec<Vec3> = Vec::with_capacity(points.len());
    for point in points {
        if out
            .last()
            .is_none_or(|last| distance(*last, point) > PLANE_EPS)
        {
            out.push(point);
        }
    }
    while out.len() > 1 && distance(out[0], *out.last().unwrap()) <= PLANE_EPS {
        out.pop();
    }
    out
}

fn finish_half(triangles: Vec<Tri>, label: &str) -> Result<Mesh> {
    if triangles.is_empty() {
        return Err(Error::mesh(format!(
            "the {label} cut half has no triangles"
        )));
    }
    let raw = Mesh::new(triangles)
        .map_err(|error| Error::mesh(format!("the {label} cut half is invalid: {error}")))?;
    let (repaired, report) = raw.repair();
    if !report.after.is_manifold() {
        return Err(Error::mesh(format!(
            "the {label} cut half could not be closed: {}",
            report.after.summary()
        )));
    }
    let (min, _) = repaired.bounds();
    let mut settled = repaired;
    settled.translate([0.0, 0.0, -min[2]]);
    Ok(settled)
}

fn sub(a: Vec3, b: Vec3) -> Vec3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn cross(a: Vec3, b: Vec3) -> Vec3 {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn dot(a: Vec3, b: Vec3) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn distance(a: Vec3, b: Vec3) -> f64 {
    let d = sub(a, b);
    dot(d, d).sqrt()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cube(size: f64) -> Mesh {
        let s = size;
        let p = [
            [0.0, 0.0, 0.0],
            [s, 0.0, 0.0],
            [s, s, 0.0],
            [0.0, s, 0.0],
            [0.0, 0.0, s],
            [s, 0.0, s],
            [s, s, s],
            [0.0, s, s],
        ];
        let quads = [
            [0, 3, 2, 1],
            [4, 5, 6, 7],
            [0, 1, 5, 4],
            [1, 2, 6, 5],
            [2, 3, 7, 6],
            [3, 0, 4, 7],
        ];
        let mut triangles = Vec::new();
        for q in quads {
            triangles.push([p[q[0]], p[q[1]], p[q[2]]]);
            triangles.push([p[q[0]], p[q[2]], p[q[3]]]);
        }
        Mesh::new(triangles).unwrap()
    }

    fn volume(mesh: &Mesh) -> f64 {
        mesh.triangles
            .iter()
            .map(|tri| dot(tri[0], cross(tri[1], tri[2])) / 6.0)
            .sum()
    }

    fn square_tube(outer: f64, inner: f64, height: f64) -> Mesh {
        let half = outer * 0.5;
        let inner_half = inner * 0.5;
        let outer_ring = [[-half, -half], [half, -half], [half, half], [-half, half]];
        let inner_ring = [
            [-inner_half, -inner_half],
            [inner_half, -inner_half],
            [inner_half, inner_half],
            [-inner_half, inner_half],
        ];
        let mut triangles: Vec<Tri> = Vec::new();
        let mut quad = |points: [Vec3; 4]| {
            triangles.push([points[0], points[1], points[2]]);
            triangles.push([points[0], points[2], points[3]]);
        };
        for edge in 0..4 {
            let next = (edge + 1) % 4;
            quad([
                [outer_ring[edge][0], outer_ring[edge][1], 0.0],
                [outer_ring[next][0], outer_ring[next][1], 0.0],
                [outer_ring[next][0], outer_ring[next][1], height],
                [outer_ring[edge][0], outer_ring[edge][1], height],
            ]);
            quad([
                [inner_ring[edge][0], inner_ring[edge][1], 0.0],
                [inner_ring[edge][0], inner_ring[edge][1], height],
                [inner_ring[next][0], inner_ring[next][1], height],
                [inner_ring[next][0], inner_ring[next][1], 0.0],
            ]);
            quad([
                [outer_ring[edge][0], outer_ring[edge][1], 0.0],
                [inner_ring[edge][0], inner_ring[edge][1], 0.0],
                [inner_ring[next][0], inner_ring[next][1], 0.0],
                [outer_ring[next][0], outer_ring[next][1], 0.0],
            ]);
            quad([
                [outer_ring[edge][0], outer_ring[edge][1], height],
                [outer_ring[next][0], outer_ring[next][1], height],
                [inner_ring[next][0], inner_ring[next][1], height],
                [inner_ring[edge][0], inner_ring[edge][1], height],
            ]);
        }
        Mesh::new(triangles).unwrap()
    }

    #[test]
    fn hollow_tube_cut_keeps_the_bore_open_and_manifold() {
        let mesh = square_tube(20.0, 10.0, 20.0);
        let (negative, positive) = cut_mesh(&mesh, &CutPlane::z(10.0).unwrap()).unwrap();
        assert!(
            negative.diagnose().is_manifold(),
            "{:?}",
            negative.diagnose()
        );
        assert!(
            positive.diagnose().is_manifold(),
            "{:?}",
            positive.diagnose()
        );
        let half_expected = (20.0 * 20.0 - 10.0 * 10.0) * 10.0;
        let neg_volume = volume(&negative);
        let pos_volume = volume(&positive);
        assert!(
            (neg_volume - half_expected).abs() < 1e-2,
            "negative half volume {neg_volume}"
        );
        assert!(
            (pos_volume - half_expected).abs() < 1e-2,
            "positive half volume {pos_volume}"
        );
    }

    #[test]
    fn z_cut_produces_two_manifold_halves_seated_at_zero() {
        let mesh = cube(20.0);
        let (negative, positive) = cut_mesh(&mesh, &CutPlane::z(10.0).unwrap()).unwrap();
        for half in [&negative, &positive] {
            assert!(half.diagnose().is_manifold(), "{:?}", half.diagnose());
            let (min, max) = half.bounds();
            assert!(min[2].abs() < 1e-6, "half must sit at z=0, got {}", min[2]);
            assert!((max[2] - 10.0).abs() < 1e-6, "half height {}", max[2]);
        }
        let total = volume(&negative) + volume(&positive);
        assert!((total - 8000.0).abs() < 1e-3, "total volume {total}");
    }

    #[test]
    fn oblique_plane_cut_produces_two_manifold_halves() {
        let mesh = cube(20.0);
        let plane = CutPlane::new([1.0, 1.0, 1.0], 30.0).unwrap();
        let (negative, positive) = cut_mesh(&mesh, &plane).unwrap();
        assert!(
            negative.diagnose().is_manifold(),
            "{:?}",
            negative.diagnose()
        );
        assert!(
            positive.diagnose().is_manifold(),
            "{:?}",
            positive.diagnose()
        );
        let (neg_min, _) = negative.bounds();
        let (pos_min, _) = positive.bounds();
        assert!(neg_min[2].abs() < 1e-6);
        assert!(pos_min[2].abs() < 1e-6);
        let total = volume(&negative) + volume(&positive);
        assert!((total - 8000.0).abs() < 1e-3, "total volume {total}");
    }

    fn socket_triangle_volume(sockets: &DowelSockets) -> f64 {
        let radius = sockets.diameter_mm * 0.5;
        let area = 0.5
            * SOCKET_SEGMENTS as f64
            * radius
            * radius
            * (std::f64::consts::TAU / SOCKET_SEGMENTS as f64).sin();
        area * sockets.depth_mm
    }

    #[test]
    fn z_cut_with_dowel_sockets_makes_matching_manifold_halves() {
        let mesh = cube(20.0);
        let sockets = DowelSockets {
            count: 2,
            diameter_mm: 4.0,
            depth_mm: 6.0,
        };
        let options = CutOptions {
            dowel_sockets: Some(sockets),
        };
        let (negative, positive) =
            cut_mesh_with_options(&mesh, &CutPlane::z(10.0).unwrap(), &options).unwrap();
        let expected = 4000.0 - sockets.count as f64 * socket_triangle_volume(&sockets);
        for half in [&negative, &positive] {
            assert!(half.diagnose().is_manifold(), "{:?}", half.diagnose());
            assert_eq!(half.diagnose().components, 1);
            let (min, max) = half.bounds();
            assert!(min[2].abs() < 1e-6, "half must sit at z=0, got {}", min[2]);
            assert!((max[2] - 10.0).abs() < 1e-6, "half height {}", max[2]);
            let half_volume = volume(half);
            assert!(
                (half_volume - expected).abs() < 0.05,
                "half volume {half_volume}, expected {expected}"
            );
        }
    }

    #[test]
    fn one_dowel_socket_is_supported() {
        let mesh = cube(20.0);
        let sockets = DowelSockets {
            count: 1,
            diameter_mm: 5.0,
            depth_mm: 4.0,
        };
        let options = CutOptions {
            dowel_sockets: Some(sockets),
        };
        let (negative, positive) =
            cut_mesh_with_options(&mesh, &CutPlane::z(10.0).unwrap(), &options).unwrap();
        let expected = 4000.0 - socket_triangle_volume(&sockets);
        assert!(negative.diagnose().is_manifold());
        assert!(positive.diagnose().is_manifold());
        assert!((volume(&negative) - expected).abs() < 0.05);
        assert!((volume(&positive) - expected).abs() < 0.05);
    }

    #[test]
    fn four_dowel_sockets_stay_manifold() {
        let mesh = cube(20.0);
        let sockets = DowelSockets {
            count: 4,
            diameter_mm: 3.0,
            depth_mm: 4.0,
        };
        let options = CutOptions {
            dowel_sockets: Some(sockets),
        };
        let (negative, positive) =
            cut_mesh_with_options(&mesh, &CutPlane::z(10.0).unwrap(), &options).unwrap();
        let expected = 4000.0 - sockets.count as f64 * socket_triangle_volume(&sockets);
        for half in [&negative, &positive] {
            assert!(half.diagnose().is_manifold(), "{:?}", half.diagnose());
            assert_eq!(half.diagnose().components, 1);
            let half_volume = volume(half);
            assert!(
                (half_volume - expected).abs() < 0.05,
                "half volume {half_volume}, expected {expected}"
            );
        }
    }

    #[test]
    fn oblique_cut_with_dowel_sockets_stays_manifold() {
        let mesh = cube(20.0);
        let sockets = DowelSockets {
            count: 2,
            diameter_mm: 3.0,
            depth_mm: 4.0,
        };
        let options = CutOptions {
            dowel_sockets: Some(sockets),
        };
        let plane = CutPlane::new([1.0, 1.0, 1.0], 30.0).unwrap();
        let (negative, positive) = cut_mesh_with_options(&mesh, &plane, &options).unwrap();
        assert!(
            negative.diagnose().is_manifold(),
            "{:?}",
            negative.diagnose()
        );
        assert!(
            positive.diagnose().is_manifold(),
            "{:?}",
            positive.diagnose()
        );
        let expected = 8000.0 - 2.0 * sockets.count as f64 * socket_triangle_volume(&sockets);
        let total = volume(&negative) + volume(&positive);
        assert!(
            (total - expected).abs() < 0.1,
            "total volume {total}, expected {expected}"
        );
    }

    #[test]
    fn dowel_sockets_reject_bad_parameters() {
        let mesh = cube(20.0);
        let plane = CutPlane::z(10.0).unwrap();
        for sockets in [
            DowelSockets {
                count: 0,
                diameter_mm: 4.0,
                depth_mm: 4.0,
            },
            DowelSockets {
                count: 1,
                diameter_mm: 0.0,
                depth_mm: 4.0,
            },
            DowelSockets {
                count: 1,
                diameter_mm: 4.0,
                depth_mm: 0.0,
            },
        ] {
            let error = cut_mesh_with_options(
                &mesh,
                &plane,
                &CutOptions {
                    dowel_sockets: Some(sockets),
                },
            )
            .unwrap_err();
            assert!(
                error.to_string().contains("dowel socket"),
                "unexpected error: {error}"
            );
        }
    }

    #[test]
    fn dowel_sockets_reject_a_depth_that_breaks_through() {
        let mesh = cube(20.0);
        let sockets = DowelSockets {
            count: 1,
            diameter_mm: 4.0,
            depth_mm: 11.0,
        };
        let error = cut_mesh_with_options(
            &mesh,
            &CutPlane::z(10.0).unwrap(),
            &CutOptions {
                dowel_sockets: Some(sockets),
            },
        )
        .unwrap_err();
        assert!(
            error.to_string().contains("material is available"),
            "{error}"
        );
    }

    #[test]
    fn dowel_sockets_reject_a_small_cross_section() {
        let mesh = cube(6.0);
        let sockets = DowelSockets::default();
        let error = cut_mesh_with_options(
            &mesh,
            &CutPlane::z(3.0).unwrap(),
            &CutOptions {
                dowel_sockets: Some(sockets),
            },
        )
        .unwrap_err();
        assert!(
            error.to_string().contains("no room for 2 dowel sockets"),
            "{error}"
        );
    }

    #[test]
    fn plane_outside_the_mesh_is_rejected() {
        let mesh = cube(20.0);
        let error = cut_mesh(&mesh, &CutPlane::z(30.0).unwrap()).unwrap_err();
        assert!(
            error.to_string().contains("does not pass through"),
            "{error}"
        );
    }

    #[test]
    fn zero_normal_is_rejected() {
        let error = CutPlane::new([0.0, 0.0, 0.0], 1.0).unwrap_err();
        assert!(error.to_string().contains("must not be zero"), "{error}");
    }
}
