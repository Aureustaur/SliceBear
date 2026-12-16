//! Part transform maths for the interactive viewport: rotation, scale, placement,
//! and the orthographic picking used to select a part or a face.
//!
//! The packed mesh is the source of truth for slicing, so every edit is baked into a
//! copy of that mesh. What the user sees is exactly what the slicer receives.

use eframe::egui;
use slicebear_core::mesh::Mesh;
use slicebear_core::placement::{Orientation, PackedPart, DELTA_EDGE_MARGIN_MM};

/// A user transform on top of the packed placement. All parts start at identity.
/// Mirror and scale act on the local axes, then rotation is applied X then Y then Z.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PartTransform {
    /// Offset from the packed footprint centre, in millimetres.
    pub offset_mm: [f64; 2],
    /// Rotation about each axis, in degrees, applied X then Y then Z.
    pub rotation_deg: [f64; 3],
    /// Scale about the footprint centre on each local axis.
    pub scale_xyz: [f64; 3],
    /// Mirror each local axis about the footprint centre.
    pub mirror: [bool; 3],
    /// Height above the bed, in millimetres.
    pub lift_mm: f64,
}

impl Default for PartTransform {
    fn default() -> Self {
        Self {
            offset_mm: [0.0; 2],
            rotation_deg: [0.0; 3],
            scale_xyz: [1.0; 3],
            mirror: [false; 3],
            lift_mm: 0.0,
        }
    }
}

impl PartTransform {
    pub fn is_identity(&self) -> bool {
        self.offset_mm == [0.0, 0.0]
            && self.rotation_deg == [0.0, 0.0, 0.0]
            && self
                .scale_xyz
                .iter()
                .all(|scale| (*scale - 1.0).abs() < 1e-9)
            && self.mirror == [false; 3]
            && self.lift_mm.abs() < 1e-9
    }
}

const IDENTITY: [[f64; 3]; 3] = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];

/// Rotation matrix for X, then Y, then Z, in the column-vector convention used by
/// `Mesh::transformed`.
pub fn rotation_matrix(degrees: [f64; 3]) -> [[f64; 3]; 3] {
    let [rx, ry, rz] = degrees.map(f64::to_radians);
    let (sx, cx) = rx.sin_cos();
    let (sy, cy) = ry.sin_cos();
    let (sz, cz) = rz.sin_cos();
    [
        [cz * cy, cz * sy * sx - sz * cx, cz * sy * cx + sz * sx],
        [sz * cy, sz * sy * sx + cz * cx, sz * sy * cx - cz * sx],
        [-sy, cy * sx, cy * cx],
    ]
}

/// Degrees around X, Y and Z that rebuild `matrix`.
pub fn matrix_to_euler(matrix: &[[f64; 3]; 3]) -> [f64; 3] {
    let sy = -matrix[2][0].clamp(-1.0, 1.0);
    let ry = sy.asin();
    let (rx, rz) = if sy.cos().abs() > 1e-6 {
        (
            matrix[2][1].atan2(matrix[2][2]),
            matrix[1][0].atan2(matrix[0][0]),
        )
    } else {
        ((-matrix[1][2]).atan2(matrix[1][1]), 0.0)
    };
    // Adding zero turns a negative zero into a plain zero for the input fields.
    [
        rx.to_degrees() + 0.0,
        ry.to_degrees() + 0.0,
        rz.to_degrees() + 0.0,
    ]
}

fn multiply(a: &[[f64; 3]; 3], b: &[[f64; 3]; 3]) -> [[f64; 3]; 3] {
    let mut out = [[0.0; 3]; 3];
    for (row, slot) in out.iter_mut().enumerate() {
        for (column, value) in slot.iter_mut().enumerate() {
            *value = (0..3).map(|k| a[row][k] * b[k][column]).sum();
        }
    }
    out
}

fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn normalized(v: [f64; 3]) -> Option<[f64; 3]> {
    let length = dot(v, v).sqrt();
    (length > 1e-12).then(|| [v[0] / length, v[1] / length, v[2] / length])
}

/// Rotation that turns `from` onto `to`. Used by Place on face to bring a picked
/// face normal down onto the bed.
pub fn rotation_from_to(from: [f64; 3], to: [f64; 3]) -> [[f64; 3]; 3] {
    let (Some(from), Some(to)) = (normalized(from), normalized(to)) else {
        return IDENTITY;
    };
    let cosine = dot(from, to).clamp(-1.0, 1.0);
    if cosine > 1.0 - 1e-9 {
        return IDENTITY;
    }
    let axis = cross(from, to);
    if cosine < -1.0 + 1e-9 {
        // Opposite directions: any axis perpendicular to `from` turns it by 180°.
        let helper = if from[0].abs() < 0.9 {
            [1.0, 0.0, 0.0]
        } else {
            [0.0, 1.0, 0.0]
        };
        let axis = normalized(cross(from, helper)).unwrap_or([0.0, 1.0, 0.0]);
        return axis_angle(axis, std::f64::consts::PI);
    }
    let axis = normalized(axis).unwrap_or([0.0, 0.0, 1.0]);
    axis_angle(axis, cosine.acos())
}

fn axis_angle(axis: [f64; 3], angle: f64) -> [[f64; 3]; 3] {
    let (s, c) = angle.sin_cos();
    let [x, y, z] = axis;
    let t = 1.0 - c;
    [
        [t * x * x + c, t * x * y - s * z, t * x * z + s * y],
        [t * x * y + s * z, t * y * y + c, t * y * z - s * x],
        [t * x * z - s * y, t * y * z + s * x, t * z * z + c],
    ]
}

/// Compose two rotations: `first`, then `second`.
pub fn compose(first: &[[f64; 3]; 3], second: &[[f64; 3]; 3]) -> [[f64; 3]; 3] {
    multiply(second, first)
}

/// Linear rotation, scale and mirror matrix for a part transform.
pub fn linear_matrix(transform: &PartTransform) -> [[f64; 3]; 3] {
    let mut matrix = rotation_matrix(transform.rotation_deg);
    for row in &mut matrix {
        for (column, value) in row.iter_mut().enumerate() {
            let sign = if transform.mirror[column] { -1.0 } else { 1.0 };
            *value *= transform.scale_xyz[column] * sign;
        }
    }
    matrix
}

/// Bake a transform into a copy of the packed part. The result keeps the packed
/// footprint centre unless the offset moves it, and always rests at `lift_mm`.
pub fn transformed_part(
    base: &PackedPart,
    transform: &PartTransform,
) -> Result<PackedPart, String> {
    if transform.is_identity() {
        return Ok(base.clone());
    }
    if transform
        .scale_xyz
        .iter()
        .any(|scale| !scale.is_finite() || *scale <= 0.0)
    {
        return Err("scale must be greater than zero".to_string());
    }
    let matrix = linear_matrix(transform);
    let mut mesh = base
        .mesh
        .transformed(&matrix, [0.0, 0.0, 0.0])
        .map_err(|error| error.to_string())?;
    // A reflection reverses winding. Flip once for an odd number of mirrored axes so
    // normals, overhang sampling and signed volume stay outward.
    if transform.mirror.iter().filter(|&&mirror| mirror).count() % 2 == 1 {
        for triangle in &mut mesh.triangles {
            triangle.swap(1, 2);
        }
    }
    mesh.drop_to_bed();
    let (min, max) = mesh.bounds();
    let centre = [(min[0] + max[0]) * 0.5, (min[1] + max[1]) * 0.5];
    let target = [
        base.position_mm[0] + transform.offset_mm[0],
        base.position_mm[1] + transform.offset_mm[1],
    ];
    mesh.translate([
        target[0] - centre[0],
        target[1] - centre[1],
        transform.lift_mm,
    ]);
    let (min, max) = mesh.bounds();
    Ok(PackedPart {
        name: base.name.clone(),
        footprint_mm: [max[0] - min[0], max[1] - min[1]],
        position_mm: [(min[0] + max[0]) * 0.5, (min[1] + max[1]) * 0.5],
        mesh,
        orientation: Orientation {
            matrix: base.orientation.matrix,
            overhang_mm2: base.orientation.overhang_mm2,
            support_mm3: base.orientation.support_mm3,
            contact_mm2: base.orientation.contact_mm2,
            center_of_mass_height_mm: base.orientation.center_of_mass_height_mm,
            height_mm: base.orientation.height_mm,
        },
    })
}

/// Orthographic ray through `pointer`. The direction points at the viewer, so a
/// larger hit distance is nearer the camera.
#[allow(clippy::too_many_arguments)]
pub fn ortho_ray(
    centre: [f32; 2],
    extent: f32,
    rect: egui::Rect,
    pan: egui::Vec2,
    pointer: egui::Pos2,
    yaw: f32,
    pitch: f32,
    zoom: f32,
) -> Option<([f64; 3], [f64; 3])> {
    let scale = (rect.width().min(rect.height()) * 0.68 / extent.max(1.0)) * zoom;
    if !scale.is_finite() || scale <= 0.0 {
        return None;
    }
    let sx = ((pointer.x - rect.center().x - pan.x) / scale) as f64;
    let up_screen = (-(pointer.y - rect.center().y - pan.y) / scale) as f64;
    let (sy, cy) = yaw.sin_cos();
    let (sp, cp) = pitch.sin_cos();
    let right = [cy as f64, -sy as f64, 0.0];
    let up = [(sy * cp) as f64, (cy * cp) as f64, sp as f64];
    let direction = [(-sy * sp) as f64, (-cy * sp) as f64, cp as f64];
    let origin = [
        centre[0] as f64 + sx * right[0] + up_screen * up[0],
        centre[1] as f64 + sx * right[1] + up_screen * up[1],
        sx * right[2] + up_screen * up[2],
    ];
    Some((origin, direction))
}

/// Distance to the box entry point, if the ray crosses it.
pub fn ray_hits_box(
    origin: [f64; 3],
    direction: [f64; 3],
    min: [f64; 3],
    max: [f64; 3],
) -> Option<f64> {
    let mut near = f64::NEG_INFINITY;
    let mut far = f64::INFINITY;
    for axis in 0..3 {
        let d = direction[axis];
        if d.abs() < 1e-12 {
            if origin[axis] < min[axis] || origin[axis] > max[axis] {
                return None;
            }
            continue;
        }
        let a = (min[axis] - origin[axis]) / d;
        let b = (max[axis] - origin[axis]) / d;
        near = near.max(a.min(b));
        far = far.min(a.max(b));
    }
    (near <= far).then_some(near)
}

/// Distance to a triangle with the Moller-Trumbore test.
pub fn ray_hits_triangle(
    origin: [f64; 3],
    direction: [f64; 3],
    triangle: &[[f64; 3]; 3],
) -> Option<f64> {
    let edge1 = [
        triangle[1][0] - triangle[0][0],
        triangle[1][1] - triangle[0][1],
        triangle[1][2] - triangle[0][2],
    ];
    let edge2 = [
        triangle[2][0] - triangle[0][0],
        triangle[2][1] - triangle[0][1],
        triangle[2][2] - triangle[0][2],
    ];
    let pvec = cross(direction, edge2);
    let det = dot(edge1, pvec);
    if det.abs() < 1e-12 {
        return None;
    }
    let inv = 1.0 / det;
    let tvec = [
        origin[0] - triangle[0][0],
        origin[1] - triangle[0][1],
        origin[2] - triangle[0][2],
    ];
    let u = dot(tvec, pvec) * inv;
    if !(0.0..=1.0).contains(&u) {
        return None;
    }
    let qvec = cross(tvec, edge1);
    let v = dot(direction, qvec) * inv;
    if v < 0.0 || u + v > 1.0 {
        return None;
    }
    Some(dot(edge2, qvec) * inv)
}

/// Outward normal of a triangle, or `None` for a degenerate one.
pub fn face_normal(triangle: &[[f64; 3]; 3]) -> Option<[f64; 3]> {
    let edge1 = [
        triangle[1][0] - triangle[0][0],
        triangle[1][1] - triangle[0][1],
        triangle[1][2] - triangle[0][2],
    ];
    let edge2 = [
        triangle[2][0] - triangle[0][0],
        triangle[2][1] - triangle[0][1],
        triangle[2][2] - triangle[0][2],
    ];
    normalized(cross(edge1, edge2))
}

/// Normal of the largest flat plane on the mesh. Coplanar triangles count together:
/// every triangle on that plane can rest on the bed at the same time.
pub fn largest_flat_face_normal(mesh: &Mesh) -> Option<[f64; 3]> {
    struct Plane {
        normal: [f64; 3],
        offset: f64,
        area: f64,
    }
    let mut planes: Vec<Plane> = Vec::new();
    for triangle in &mesh.triangles {
        let Some(normal) = face_normal(triangle) else {
            continue;
        };
        let edge1 = [
            triangle[1][0] - triangle[0][0],
            triangle[1][1] - triangle[0][1],
            triangle[1][2] - triangle[0][2],
        ];
        let edge2 = [
            triangle[2][0] - triangle[0][0],
            triangle[2][1] - triangle[0][1],
            triangle[2][2] - triangle[0][2],
        ];
        let cross = cross(edge1, edge2);
        let area = 0.5 * dot(cross, cross).sqrt();
        if area <= 1e-12 {
            continue;
        }
        let offset = dot(normal, triangle[0]);
        let mut found = false;
        for plane in &mut planes {
            let facing = dot(plane.normal, normal);
            let aligned = if facing >= 0.0 { offset } else { -offset };
            if facing.abs() > 0.999 && (plane.offset - aligned).abs() < 0.01 {
                plane.area += area;
                found = true;
                break;
            }
        }
        if !found {
            planes.push(Plane {
                normal,
                offset,
                area,
            });
        }
    }
    planes
        .into_iter()
        .max_by(|a, b| a.area.total_cmp(&b.area))
        .map(|plane| plane.normal)
}

/// Farthest XY distance from `centre` to a mesh vertex. A circle is convex, so
/// every edge and triangle between the vertices stays inside a circle of this
/// radius. Use the real shape instead of the bounding-box corner.
pub fn footprint_radius(mesh: &Mesh, centre: [f64; 2]) -> f64 {
    mesh.triangles
        .iter()
        .flat_map(|triangle| triangle.iter())
        .map(|vertex| (vertex[0] - centre[0]).hypot(vertex[1] - centre[1]))
        .fold(0.0, f64::max)
}

/// Keep a part footprint centre inside the printable area, so a drag cannot push
/// a part over the edge of the plate.
pub fn clamp_footprint_center(
    target: [f64; 2],
    half: [f64; 2],
    footprint_radius_mm: Option<f64>,
    bed: crate::preview::BedShape,
) -> [f64; 2] {
    match bed {
        crate::preview::BedShape::Box {
            width_mm,
            height_mm,
        } => [
            if width_mm <= half[0] * 2.0 {
                width_mm * 0.5
            } else {
                target[0].clamp(half[0], width_mm - half[0])
            },
            if height_mm <= half[1] * 2.0 {
                height_mm * 0.5
            } else {
                target[1].clamp(half[1], height_mm - half[1])
            },
        ],
        crate::preview::BedShape::Delta { radius_mm } => {
            // The limit must cover the farthest real vertex. Without the mesh, the
            // bounding-box corner is a safe fallback.
            let footprint = footprint_radius_mm.unwrap_or_else(|| half[0].hypot(half[1]));
            let limit = (radius_mm - footprint).max(0.0);
            let distance = (target[0] * target[0] + target[1] * target[1]).sqrt();
            if distance > limit && distance > 0.0 {
                [target[0] / distance * limit, target[1] / distance * limit]
            } else {
                target
            }
        }
    }
}

/// Offset for a dragged part, kept inside the usable plate area. On the round bed the
/// clamp keeps the same rim margin the packer leaves, so a dragged part cannot reach
/// the rim and make the slice audit refuse the G-code it just wrote.
pub fn clamp_drag_offset(
    base: [f64; 2],
    footprint_mm: [f64; 2],
    footprint_radius_mm: Option<f64>,
    offset: [f64; 2],
    bed: crate::preview::BedShape,
) -> [f64; 2] {
    let bed = match bed {
        crate::preview::BedShape::Delta { radius_mm } => crate::preview::BedShape::Delta {
            radius_mm: (radius_mm - DELTA_EDGE_MARGIN_MM).max(0.0),
        },
        boxed => boxed,
    };
    let half = [footprint_mm[0] * 0.5, footprint_mm[1] * 0.5];
    let target = [base[0] + offset[0], base[1] + offset[1]];
    let clamped = clamp_footprint_center(target, half, footprint_radius_mm, bed);
    [clamped[0] - base[0], clamped[1] - base[1]]
}

/// World XY move that matches a screen drag on the bed plane.
pub fn bed_drag_delta(delta: egui::Vec2, yaw: f32, pitch: f32, scale: f32) -> Option<[f64; 2]> {
    if !scale.is_finite() || scale <= 0.0 {
        return None;
    }
    let (sy, cy) = yaw.sin_cos();
    let cp = pitch.cos();
    let right = [cy as f64, -sy as f64];
    let up = [(sy * cp) as f64, (cy * cp) as f64];
    let det = right[0] * up[1] - right[1] * up[0];
    if det.abs() < 1e-6 {
        return None;
    }
    let screen_x = delta.x as f64 / scale as f64;
    let screen_y = -(delta.y as f64) / scale as f64;
    let dx = (screen_x * up[1] - right[1] * screen_y) / det;
    let dy = (right[0] * screen_y - up[0] * screen_x) / det;
    Some([dx, dy])
}

/// True 3D bounding-box centre of a packed part in world millimetres.
pub fn part_center_3d(part: &PackedPart) -> [f32; 3] {
    let (min, max) = part.mesh.bounds();
    [
        ((min[0] + max[0]) * 0.5) as f32,
        ((min[1] + max[1]) * 0.5) as f32,
        ((min[2] + max[2]) * 0.5) as f32,
    ]
}

/// Convert a screen drag `delta` into millimetres along an axis whose 1 mm world step
/// projects to `axis_screen_per_mm` in screen pixels.
pub fn axis_drag_mm(delta: egui::Vec2, axis_screen_per_mm: egui::Vec2) -> Option<f64> {
    let len_sq = axis_screen_per_mm.length_sq();
    if !len_sq.is_finite() || len_sq < 1e-4 {
        return None;
    }
    Some((delta.dot(axis_screen_per_mm) / len_sq) as f64)
}

/// Uniform scale multiplier from a screen drag: dragging up or right grows the part.
pub fn scale_drag_factor(delta: egui::Vec2) -> f64 {
    (1.0 + (delta.x - delta.y) as f64 * 0.006).clamp(0.85, 1.15)
}

/// Snap a coordinate or offset to the nearest multiple of `step`.
pub fn snap_mm(value: f64, step: f64) -> f64 {
    if step <= 0.0 || !step.is_finite() {
        return value;
    }
    (value / step).round() * step
}

#[cfg(test)]
mod tests {
    use super::*;
    use slicebear_core::mesh::Mesh;

    fn cube_part() -> PackedPart {
        let (a, b) = ([0.0, 0.0, 0.0], [20.0, 10.0, 5.0]);
        let triangles = vec![
            [[a[0], a[1], a[2]], [b[0], a[1], a[2]], [b[0], b[1], a[2]]],
            [[a[0], a[1], a[2]], [b[0], b[1], a[2]], [a[0], b[1], a[2]]],
            [[a[0], a[1], b[2]], [b[0], b[1], b[2]], [b[0], a[1], b[2]]],
            [[a[0], a[1], b[2]], [a[0], b[1], b[2]], [b[0], b[1], b[2]]],
        ];
        let mesh = Mesh::new(triangles).expect("a valid test mesh");
        PackedPart {
            name: "cube".to_string(),
            footprint_mm: [20.0, 10.0],
            position_mm: [10.0, 5.0],
            mesh,
            orientation: Orientation {
                matrix: IDENTITY,
                overhang_mm2: 0.0,
                support_mm3: 0.0,
                contact_mm2: 0.0,
                center_of_mass_height_mm: 0.0,
                height_mm: 5.0,
            },
        }
    }

    fn closed_cube_part() -> PackedPart {
        let triangles = vec![
            [[0.0, 0.0, 0.0], [0.0, 10.0, 0.0], [20.0, 10.0, 0.0]],
            [[0.0, 0.0, 0.0], [20.0, 10.0, 0.0], [20.0, 0.0, 0.0]],
            [[0.0, 0.0, 5.0], [20.0, 0.0, 5.0], [20.0, 10.0, 5.0]],
            [[0.0, 0.0, 5.0], [20.0, 10.0, 5.0], [0.0, 10.0, 5.0]],
            [[0.0, 0.0, 0.0], [20.0, 0.0, 0.0], [20.0, 0.0, 5.0]],
            [[0.0, 0.0, 0.0], [20.0, 0.0, 5.0], [0.0, 0.0, 5.0]],
            [[0.0, 10.0, 0.0], [20.0, 10.0, 5.0], [20.0, 10.0, 0.0]],
            [[0.0, 10.0, 0.0], [0.0, 10.0, 5.0], [20.0, 10.0, 5.0]],
            [[0.0, 0.0, 0.0], [0.0, 0.0, 5.0], [0.0, 10.0, 5.0]],
            [[0.0, 0.0, 0.0], [0.0, 10.0, 5.0], [0.0, 10.0, 0.0]],
            [[20.0, 0.0, 0.0], [20.0, 10.0, 0.0], [20.0, 10.0, 5.0]],
            [[20.0, 0.0, 0.0], [20.0, 10.0, 5.0], [20.0, 0.0, 5.0]],
        ];
        PackedPart {
            name: "closed cube".to_string(),
            footprint_mm: [20.0, 10.0],
            position_mm: [10.0, 5.0],
            mesh: Mesh::new(triangles).expect("a closed test mesh"),
            orientation: Orientation {
                matrix: IDENTITY,
                overhang_mm2: 0.0,
                support_mm3: 0.0,
                contact_mm2: 0.0,
                center_of_mass_height_mm: 0.0,
                height_mm: 5.0,
            },
        }
    }

    #[test]
    fn rotation_matrix_turns_x_towards_y_for_ninety_degrees() {
        let matrix = rotation_matrix([0.0, 0.0, 90.0]);
        let point = [matrix[0][0] * 1.0, matrix[1][0] * 1.0, matrix[2][0] * 1.0];
        assert!(point[0].abs() < 1e-9);
        assert!((point[1] - 1.0).abs() < 1e-9);
    }

    #[test]
    fn euler_round_trip_keeps_the_rotation() {
        let degrees = [12.0, -34.0, 56.0];
        let matrix = rotation_matrix(degrees);
        let back = rotation_matrix(matrix_to_euler(&matrix));
        for row in 0..3 {
            for column in 0..3 {
                assert!((matrix[row][column] - back[row][column]).abs() < 1e-9);
            }
        }
    }

    #[test]
    fn identity_transform_returns_the_packed_part() {
        let part = cube_part();
        let same = transformed_part(&part, &PartTransform::default()).expect("identity");
        assert_eq!(same.mesh.bounds(), part.mesh.bounds());
    }

    #[test]
    fn a_move_and_a_scale_are_baked_into_the_mesh() {
        let part = cube_part();
        let transform = PartTransform {
            offset_mm: [30.0, -5.0],
            scale_xyz: [2.0; 3],
            ..PartTransform::default()
        };
        let moved = transformed_part(&part, &transform).expect("transform");
        assert!((moved.position_mm[0] - 40.0).abs() < 1e-6);
        assert!((moved.position_mm[1] - 0.0).abs() < 1e-6);
        assert!((moved.footprint_mm[0] - 40.0).abs() < 1e-6);
        let (min, _) = moved.mesh.bounds();
        assert!(min[2].abs() < 1e-6, "the part stays on the bed");
    }

    #[test]
    fn non_uniform_scale_changes_each_axis_before_rotation() {
        let part = cube_part();
        let scaled = transformed_part(
            &part,
            &PartTransform {
                scale_xyz: [2.0, 0.5, 3.0],
                ..PartTransform::default()
            },
        )
        .expect("transform");
        assert!((scaled.footprint_mm[0] - 40.0).abs() < 1e-6);
        assert!((scaled.footprint_mm[1] - 5.0).abs() < 1e-6);
        let (min, max) = scaled.mesh.bounds();
        assert!((max[2] - min[2] - 15.0).abs() < 1e-6);

        let rotated = transformed_part(
            &part,
            &PartTransform {
                rotation_deg: [0.0, 0.0, 90.0],
                scale_xyz: [2.0, 0.5, 1.0],
                ..PartTransform::default()
            },
        )
        .expect("rotate");
        assert!((rotated.footprint_mm[0] - 5.0).abs() < 1e-6);
        assert!((rotated.footprint_mm[1] - 40.0).abs() < 1e-6);
    }

    #[test]
    fn mirror_flips_winding_only_for_an_odd_number_of_axes() {
        let part = closed_cube_part();
        for mirror in [
            [true, false, false],
            [true, true, false],
            [true, true, true],
        ] {
            let mirrored = transformed_part(
                &part,
                &PartTransform {
                    mirror,
                    ..PartTransform::default()
                },
            )
            .expect("mirror");
            let diagnostics = mirrored.mesh.diagnose();
            assert_eq!(
                diagnostics.inverted_components, 0,
                "mirror {mirror:?} must keep outward normals"
            );
            assert!(
                diagnostics.is_manifold(),
                "mirror {mirror:?} must keep closed geometry: {diagnostics:?}"
            );
            assert_ne!(
                mirrored.mesh.triangles, part.mesh.triangles,
                "mirror {mirror:?} must change the geometry"
            );
            assert!((mirrored.footprint_mm[0] - 20.0).abs() < 1e-6);
            assert!((mirrored.footprint_mm[1] - 10.0).abs() < 1e-6);
        }
    }

    #[test]
    fn a_lift_raises_the_part_without_changing_its_footprint() {
        let part = cube_part();
        let lifted = transformed_part(
            &part,
            &PartTransform {
                lift_mm: 3.0,
                ..PartTransform::default()
            },
        )
        .expect("transform");
        let (min, _) = lifted.mesh.bounds();
        assert!((min[2] - 3.0).abs() < 1e-6);
        assert!((lifted.footprint_mm[0] - part.footprint_mm[0]).abs() < 1e-6);
    }

    #[test]
    fn place_on_face_turns_a_normal_onto_the_bed() {
        let matrix = rotation_from_to([0.0, 1.0, 0.0], [0.0, 0.0, -1.0]);
        let mapped = [matrix[0][1], matrix[1][1], matrix[2][1]];
        assert!(mapped[0].abs() < 1e-9);
        assert!(mapped[1].abs() < 1e-9);
        assert!((mapped[2] + 1.0).abs() < 1e-9);
    }

    #[test]
    fn the_pick_ray_hits_a_box_at_the_pointer() {
        let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(400.0, 400.0));
        let (origin, direction) = ortho_ray(
            [100.0, 100.0],
            200.0,
            rect,
            egui::Vec2::ZERO,
            rect.center(),
            0.0,
            0.75,
            1.0,
        )
        .expect("a ray");
        assert!(
            ray_hits_box(origin, direction, [80.0, 80.0, 0.0], [120.0, 120.0, 20.0]).is_some(),
            "the centre ray must reach a part under the pointer"
        );
        assert!(
            ray_hits_box(origin, direction, [300.0, 300.0, 0.0], [320.0, 320.0, 20.0]).is_none()
        );
    }

    #[test]
    fn a_drag_stops_at_the_edges_of_the_plate() {
        let bed = crate::preview::BedShape::Box {
            width_mm: 200.0,
            height_mm: 200.0,
        };
        let clamped = clamp_footprint_center([300.0, -40.0], [10.0, 5.0], None, bed);
        assert!((clamped[0] - 190.0).abs() < 1e-9);
        assert!((clamped[1] - 5.0).abs() < 1e-9);
        let inside = clamp_footprint_center([100.0, 100.0], [10.0, 5.0], None, bed);
        assert_eq!(inside, [100.0, 100.0]);
    }

    #[test]
    fn a_round_plate_keeps_the_part_inside_the_radius() {
        let bed = crate::preview::BedShape::Delta { radius_mm: 110.0 };
        let clamped = clamp_footprint_center([200.0, 0.0], [10.0, 10.0], None, bed);
        let limit = 110.0 - 10.0f64.hypot(10.0);
        assert!((clamped[0] - limit).abs() < 1e-9);
        assert!(clamped[1].abs() < 1e-9);
        let corner = [clamped[0] + 10.0, clamped[1] + 10.0];
        assert!(corner[0].hypot(corner[1]) <= 110.0 + 1e-9);
        // A round part with radius 10 reaches 100 mm, while a box corner only reaches
        // 95.86 mm. The real footprint must allow the closer spot.
        let round = clamp_footprint_center([200.0, 0.0], [10.0, 10.0], Some(10.0), bed);
        assert!((round[0] - 100.0).abs() < 1e-9);
        assert!(round[0] > clamped[0] + 4.0);
    }

    #[test]
    fn a_drag_past_the_rim_stops_at_the_rim_margin() {
        let bed = crate::preview::BedShape::Delta { radius_mm: 130.0 };
        let base = [40.0, -10.0];
        let radius = 25.0;
        let dragged = clamp_drag_offset(base, [50.0, 50.0], Some(radius), [500.0, 300.0], bed);
        let centre = [base[0] + dragged[0], base[1] + dragged[1]];
        let limit = 130.0 - DELTA_EDGE_MARGIN_MM - radius;
        assert!((centre[0].hypot(centre[1]) - limit).abs() < 1e-9);
        // The farthest point of the part now stops 2.5 mm inside the bed edge.
        let farthest = centre[0].hypot(centre[1]) + radius;
        assert!((farthest - (130.0 - DELTA_EDGE_MARGIN_MM)).abs() < 1e-9);
        // The drag keeps its direction, so the part slides along the rim, not to one side.
        assert!((centre[1] / centre[0] - 290.0 / 540.0).abs() < 1e-9);
    }

    #[test]
    fn a_small_drag_on_the_round_plate_is_not_moved() {
        let bed = crate::preview::BedShape::Delta { radius_mm: 130.0 };
        let offset = [2.0, -3.0];
        assert_eq!(
            clamp_drag_offset([0.0; 2], [40.0, 40.0], Some(28.3), offset, bed),
            offset
        );
    }

    #[test]
    fn the_rim_margin_does_not_apply_to_a_box_plate() {
        let bed = crate::preview::BedShape::Box {
            width_mm: 200.0,
            height_mm: 200.0,
        };
        let dragged = clamp_drag_offset([0.0; 2], [20.0, 20.0], None, [500.0, 0.0], bed);
        assert!((dragged[0] - 190.0).abs() < 1e-9);
    }

    #[test]
    fn the_footprint_radius_uses_the_real_vertices() {
        let part = cube_part();
        let (min, max) = part.mesh.bounds();
        let centre = [(min[0] + max[0]) * 0.5, (min[1] + max[1]) * 0.5];
        let radius = footprint_radius(&part.mesh, centre);
        let half = [(max[0] - min[0]) * 0.5, (max[1] - min[1]) * 0.5];
        assert!((radius - half[0].hypot(half[1])).abs() < 1e-6);
    }

    #[test]
    fn a_screen_drag_maps_back_to_the_bed_plane() {
        let delta = bed_drag_delta(egui::vec2(20.0, 0.0), 0.0, 0.75, 4.0).expect("a delta");
        assert!(delta[0] > 0.0, "a rightward drag moves the part in +X");
        assert!(delta[1].abs() < 1e-9);
    }

    #[test]
    fn the_largest_flat_face_is_the_wide_side_of_a_box() {
        let normal = largest_flat_face_normal(&cube_part().mesh).expect("a flat face");
        assert!(
            normal[2].abs() > 0.99,
            "the 20 x 10 top or bottom must win over the 20 x 5 and 10 x 5 sides"
        );
    }

    #[test]
    fn a_triangle_hit_reports_its_face_normal() {
        let triangle = [[0.0, 0.0, 0.0], [10.0, 0.0, 0.0], [0.0, 10.0, 0.0]];
        let normal = face_normal(&triangle).expect("a normal");
        assert!((normal[2] - 1.0).abs() < 1e-9);
        let hit = ray_hits_triangle([2.0, 2.0, 5.0], [0.0, 0.0, -1.0], &triangle);
        assert!((hit.expect("a hit") - 5.0).abs() < 1e-9);
    }

    #[test]
    fn gizmo_helpers_compute_center_axis_drag_scale_and_snap() {
        let part = cube_part();
        assert_eq!(part_center_3d(&part), [10.0, 5.0, 2.5]);

        let moved = axis_drag_mm(egui::vec2(20.0, 0.0), egui::vec2(4.0, 0.0)).unwrap();
        assert!((moved - 5.0).abs() < 1e-6);
        assert!(axis_drag_mm(egui::vec2(10.0, 0.0), egui::vec2(0.0, 0.0)).is_none());

        assert!(scale_drag_factor(egui::vec2(0.0, -10.0)) > 1.0);
        assert!(scale_drag_factor(egui::vec2(10.0, 0.0)) > 1.0);
        assert!(scale_drag_factor(egui::vec2(0.0, 10.0)) < 1.0);
        assert!((snap_mm(12.3, 5.0) - 10.0).abs() < 1e-9);
        assert!((snap_mm(12.6, 5.0) - 15.0).abs() < 1e-9);
    }
}
