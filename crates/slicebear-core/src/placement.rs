//! Build-plate preparation for the desktop UI: deterministic auto-orientation and
//! boundary-aware packing for both Cartesian boxes and circular delta beds.
//!
//! The slicer itself remains headless. This module only chooses a rigid rotation and a
//! translation for each imported triangle soup; the resulting parts are merged into the
//! same mesh the existing slice pipeline already understands.

use crate::error::{Error, Result};
use crate::machine::{Envelope, Machine};
use crate::mesh::{Mesh, Vec3};

pub const DEFAULT_PART_GAP_MM: f64 = 2.0;

/// Space the packer keeps free between a part and the rim of a round bed. The G-code can
/// leave the model outline: a support foot flares up to 2.4 mm past its trunk, and the
/// wall and the arc fitter add a few hundredths of a millimetre. A part that touches the
/// rim can therefore make the slicer refuse the program it just wrote (a 6-part Bearpole
/// plate was refused at 130.039 mm on a 130 mm bed). Packing parts just inside the rim
/// keeps that output inside the envelope.
pub const DELTA_EDGE_MARGIN_MM: f64 = 2.5;

#[derive(Debug, Clone)]
pub struct Orientation {
    /// Column-vector rotation applied before the part is dropped onto the bed.
    pub matrix: [[f64; 3]; 3],
    pub overhang_mm2: f64,
    /// Estimated support material (mm³). Every overhang triangle adds its area times the
    /// mean distance from the facet down to the highest upward-facing surface below it,
    /// and the bed counts as the lowest surface. So an overhang that rests on the part
    /// costs nothing, one over a 2 mm ledge needs a 2 mm column, and only an overhang over
    /// air pays the full height. Each facet is sampled at its three corners and its
    /// centroid, so read the value as a cost, not a measurement.
    pub support_mm3: f64,
    pub contact_mm2: f64,
    pub center_of_mass_height_mm: f64,
    pub height_mm: f64,
}

#[derive(Debug, Clone)]
pub struct PackedPart {
    pub name: String,
    /// Mesh in final bed coordinates, with its lowest point at z = 0.
    pub mesh: Mesh,
    pub footprint_mm: [f64; 2],
    /// For a box this is the lower-left footprint corner; for a delta bed it is the
    /// centre of the part's bounding circle.
    pub position_mm: [f64; 2],
    pub orientation: Orientation,
}

/// One build plate from an automatic split. `model_indices` points at the input model
/// list, and `parts[i]` belongs to `model_indices[i]`.
#[derive(Debug, Clone)]
pub struct PackedPlate {
    pub model_indices: Vec<usize>,
    pub parts: Vec<PackedPart>,
}

/// Evaluate the 24 proper axis-aligned rotations of a mesh and return the one that needs
/// the least support material. Ties prefer a smaller unsupported overhang area, then more
/// bed contact, then a lower centre of mass, then a shorter part. Iteration order is
/// fixed, so equal models choose the same orientation on every run.
pub fn orient(
    mesh: &Mesh,
    name: impl Into<String>,
    overhang_threshold_deg: f64,
) -> Result<PackedPart> {
    if !(0.0..89.0).contains(&overhang_threshold_deg) {
        return Err(Error::config(format!(
            "overhang threshold must be within 0..89 degrees (got {overhang_threshold_deg})"
        )));
    }
    let mut best: Option<(Orientation, Mesh)> = None;
    for matrix in rotations() {
        let mut oriented = mesh.transformed(&matrix, [0.0, 0.0, 0.0])?;
        oriented.drop_to_bed();
        let orientation = measure(&oriented, matrix, overhang_threshold_deg);
        let replace = best
            .as_ref()
            .is_none_or(|(current, _)| better(&orientation, current));
        if replace {
            best = Some((orientation, oriented));
        }
    }
    let (orientation, mesh) = best.ok_or_else(|| Error::mesh("no stable orientation found"))?;
    let (min, max) = mesh.bounds();
    Ok(PackedPart {
        name: name.into(),
        footprint_mm: [max[0] - min[0], max[1] - min[1]],
        position_mm: [(min[0] + max[0]) * 0.5, (min[1] + max[1]) * 0.5],
        mesh,
        orientation,
    })
}

/// Orient (when enabled) and pack every model onto the machine's bed.
///
/// Cartesian beds use a descending-area shelf pack. Delta beds use deterministic shelf
/// layouts that are centred on the bed, with each part represented by its circumscribed
/// footprint circle, which is deliberately conservative around the circular envelope.
///
/// Parts are returned in the same order as the input models, including models that
/// share a filename.
pub fn pack_parts(
    models: Vec<(String, Mesh)>,
    machine: &Machine,
    gap_mm: f64,
    auto_orient: bool,
) -> Result<Vec<PackedPart>> {
    let parts = orient_models(models, machine, auto_orient)?;
    pack_oriented(parts, machine, gap_mm)
}

/// Orient (when enabled) and pack every model, splitting the set across more than one
/// plate when one plate cannot hold it. A job that fits on one plate stays on one plate.
///
/// The split follows the input order. Each plate is packed with the same rules as
/// [`pack_parts`], and parts keep the order of their models. A single model that is too
/// large for the bed is an error, not a plate of its own.
pub fn pack_plates(
    models: Vec<(String, Mesh)>,
    machine: &Machine,
    gap_mm: f64,
    auto_orient: bool,
) -> Result<Vec<PackedPlate>> {
    let parts = orient_models(models, machine, auto_orient)?;
    let count = parts.len();
    if let Ok(packed) = pack_oriented(parts.clone(), machine, gap_mm) {
        return Ok(vec![PackedPlate {
            model_indices: (0..count).collect(),
            parts: packed,
        }]);
    }

    let mut plates = Vec::new();
    let mut current_indices: Vec<usize> = Vec::new();
    let mut current_parts: Vec<PackedPart> = Vec::new();
    let mut current_packed: Vec<PackedPart> = Vec::new();
    for (index, part) in parts.into_iter().enumerate() {
        if current_indices.is_empty() {
            current_packed = pack_one(&part, machine, gap_mm)?;
            current_indices.push(index);
            current_parts.push(part);
            continue;
        }
        let mut candidate = current_parts.clone();
        candidate.push(part.clone());
        match pack_oriented(candidate, machine, gap_mm) {
            Ok(packed) => {
                current_indices.push(index);
                current_parts.push(part);
                current_packed = packed;
            }
            Err(_) => {
                plates.push(PackedPlate {
                    model_indices: std::mem::take(&mut current_indices),
                    parts: std::mem::take(&mut current_packed),
                });
                current_packed = pack_one(&part, machine, gap_mm)?;
                current_indices.push(index);
                current_parts = vec![part];
            }
        }
    }
    if !current_indices.is_empty() {
        plates.push(PackedPlate {
            model_indices: current_indices,
            parts: current_packed,
        });
    }
    Ok(plates)
}

/// Place new models around the parts already on one plate. The existing parts keep
/// their exact position. Each new part is oriented with the same rules as a normal
/// pack, then moved to the free spot nearest the bed centre that keeps the gap.
/// An error means the part does not fit beside the existing parts; the caller can put
/// it on a new plate.
pub fn add_parts(
    existing: &[PackedPart],
    models: Vec<(String, Mesh)>,
    machine: &Machine,
    gap_mm: f64,
    auto_orient: bool,
) -> Result<Vec<PackedPart>> {
    let gap = if gap_mm.is_finite() {
        gap_mm.max(0.0)
    } else {
        DEFAULT_PART_GAP_MM
    };
    let threshold = machine.profile.print.critical_overhang_deg;
    let mut occupied: Vec<([f64; 3], [f64; 3])> =
        existing.iter().map(|part| part.mesh.bounds()).collect();
    let mut placed = Vec::with_capacity(models.len());
    for (name, mesh) in models {
        let mut part = if auto_orient {
            orient(&mesh, name, threshold)?
        } else {
            identity_part(&mesh, name, threshold)?
        };
        let (min, max) = part.mesh.bounds();
        let size = [max[0] - min[0], max[1] - min[1]];
        let spot = free_spot(machine, size, &occupied, gap).ok_or_else(|| {
            Error::bounds(format!(
                "{} does not fit beside the parts on the {} bed",
                part.name, machine.profile.machine.name
            ))
        })?;
        place_at_corner(&mut part, spot[0], spot[1])?;
        let (min, max) = part.mesh.bounds();
        occupied.push((min, max));
        placed.push(part);
    }
    check_parts(&placed, machine)?;
    Ok(placed)
}

/// Top-left footprint corner nearest the bed centre that keeps the gap and stays
/// inside the printable area.
fn free_spot(
    machine: &Machine,
    size: [f64; 2],
    occupied: &[([f64; 3], [f64; 3])],
    gap: f64,
) -> Option<[f64; 2]> {
    match &machine.envelope {
        Envelope::Box(boxed) => {
            if size[0] > boxed.bed_x_mm + BED_EPS || size[1] > boxed.bed_y_mm + BED_EPS {
                return None;
            }
            nearest_free_spot(
                [0.0; 2],
                [boxed.bed_x_mm - size[0], boxed.bed_y_mm - size[1]],
                size,
                occupied,
                gap,
                [boxed.bed_x_mm * 0.5, boxed.bed_y_mm * 0.5],
                |_| true,
            )
        }
        Envelope::Delta(delta) => {
            let limit = (delta.bed_radius_mm - DELTA_EDGE_MARGIN_MM).max(0.0);
            if size[0] > 2.0 * limit + BED_EPS || size[1] > 2.0 * limit + BED_EPS {
                return None;
            }
            nearest_free_spot(
                [-limit; 2],
                [limit - size[0], limit - size[1]],
                size,
                occupied,
                gap,
                [0.0; 2],
                |spot| {
                    let corners = [
                        [spot[0], spot[1]],
                        [spot[0] + size[0], spot[1]],
                        [spot[0], spot[1] + size[1]],
                        [spot[0] + size[0], spot[1] + size[1]],
                    ];
                    corners.iter().all(|corner| {
                        corner[0] * corner[0] + corner[1] * corner[1] <= limit * limit + BED_EPS
                    })
                },
            )
        }
    }
}

fn nearest_free_spot(
    min: [f64; 2],
    max: [f64; 2],
    size: [f64; 2],
    occupied: &[([f64; 3], [f64; 3])],
    gap: f64,
    centre: [f64; 2],
    inside: impl Fn([f64; 2]) -> bool,
) -> Option<[f64; 2]> {
    const STEP: f64 = 1.0;
    let mut best: Option<([f64; 2], f64)> = None;
    let mut y = min[1];
    while y <= max[1] + BED_EPS {
        let mut x = min[0];
        while x <= max[0] + BED_EPS {
            let spot = [x, y];
            if inside(spot) && free_at(spot, size, occupied, gap) {
                let dx = x + size[0] * 0.5 - centre[0];
                let dy = y + size[1] * 0.5 - centre[1];
                let distance = dx * dx + dy * dy;
                if best.is_none_or(|(_, nearest)| distance < nearest) {
                    best = Some((spot, distance));
                }
            }
            x += STEP;
        }
        y += STEP;
    }
    best.map(|(spot, _)| spot)
}

fn free_at(spot: [f64; 2], size: [f64; 2], occupied: &[([f64; 3], [f64; 3])], gap: f64) -> bool {
    let left = spot[0];
    let right = spot[0] + size[0];
    let bottom = spot[1];
    let top = spot[1] + size[1];
    occupied.iter().all(|(min, max)| {
        right + gap <= min[0] + BED_EPS
            || left - gap >= max[0] - BED_EPS
            || top + gap <= min[1] + BED_EPS
            || bottom - gap >= max[1] - BED_EPS
    })
}

fn pack_one(part: &PackedPart, machine: &Machine, gap_mm: f64) -> Result<Vec<PackedPart>> {
    pack_oriented(vec![part.clone()], machine, gap_mm).map_err(|error| {
        Error::bounds(format!(
            "{} cannot fit on the {} bed: {error}",
            part.name, machine.profile.machine.name
        ))
    })
}

fn orient_models(
    models: Vec<(String, Mesh)>,
    machine: &Machine,
    auto_orient: bool,
) -> Result<Vec<PackedPart>> {
    if models.is_empty() {
        return Err(Error::mesh("add at least one model before packing"));
    }
    let threshold = machine.profile.print.critical_overhang_deg;
    let mut parts = Vec::with_capacity(models.len());
    for (name, mesh) in models {
        let part = if auto_orient {
            orient(&mesh, name, threshold)?
        } else {
            identity_part(&mesh, name, threshold)?
        };
        parts.push(part);
    }
    Ok(parts)
}

fn pack_oriented(
    mut parts: Vec<PackedPart>,
    machine: &Machine,
    gap_mm: f64,
) -> Result<Vec<PackedPart>> {
    let gap = if gap_mm.is_finite() {
        gap_mm.max(0.0)
    } else {
        DEFAULT_PART_GAP_MM
    };
    match &machine.envelope {
        Envelope::Box(_) => pack_box(&mut parts, machine, gap),
        Envelope::Delta(_) => pack_delta(&mut parts, machine, gap),
    }
}

/// Flatten a packed plate into the single triangle soup consumed by `slice_mesh`.
pub fn merge_parts(parts: &[PackedPart]) -> Result<Mesh> {
    let mut iter = parts.iter();
    let first = iter
        .next()
        .ok_or_else(|| Error::mesh("the build plate is empty"))?;
    let mut merged = first.mesh.clone();
    for part in iter {
        merged.merge(&part.mesh);
    }
    Ok(merged)
}

fn identity_part(mesh: &Mesh, name: String, threshold: f64) -> Result<PackedPart> {
    let mut mesh = mesh.clone();
    mesh.drop_to_bed();
    let orientation = measure(&mesh, IDENTITY, threshold);
    let (min, max) = mesh.bounds();
    Ok(PackedPart {
        name,
        footprint_mm: [max[0] - min[0], max[1] - min[1]],
        position_mm: [(min[0] + max[0]) * 0.5, (min[1] + max[1]) * 0.5],
        mesh,
        orientation,
    })
}

const IDENTITY: [[f64; 3]; 3] = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
const BED_EPS: f64 = 1e-6;

fn better(candidate: &Orientation, current: &Orientation) -> bool {
    // Support material is the first cost. An overhang a few layers above the bed needs
    // almost no support, while the same overhang near the top needs a tall column, and a
    // plain overhang area cannot tell the two apart.
    let support = candidate.support_mm3 - current.support_mm3;
    if support.abs() > 1e-6 {
        return support < 0.0;
    }
    let overhang = candidate.overhang_mm2 - current.overhang_mm2;
    if overhang.abs() > 1e-6 {
        return overhang < 0.0;
    }
    let contact = candidate.contact_mm2 - current.contact_mm2;
    if contact.abs() > 1e-6 {
        return contact > 0.0;
    }
    let com = candidate.center_of_mass_height_mm - current.center_of_mass_height_mm;
    if com.abs() > 1e-6 {
        return com < 0.0;
    }
    candidate.height_mm < current.height_mm
}

fn measure(mesh: &Mesh, matrix: [[f64; 3]; 3], threshold_deg: f64) -> Orientation {
    let (min, max) = mesh.bounds();
    let floor = min[2] + BED_EPS;
    let cos_threshold = threshold_deg.to_radians().cos();
    let mut overhang = 0.0;
    let mut contact = 0.0;
    let mut volume = 0.0;
    let mut weighted_z = 0.0;
    let mut upward = Vec::with_capacity(mesh.triangles.len());
    let mut facets: Vec<([[f64; 3]; 3], f64)> = Vec::new();
    for triangle in &mesh.triangles {
        let area = triangle_area(triangle);
        let normal = normal(triangle);
        upward.push(normal[2] > 1e-6);
        if area <= 1e-12 {
            continue;
        }
        let bottom = triangle.iter().all(|vertex| vertex[2] <= floor);
        if bottom {
            contact += area;
        } else if normal[2] < -cos_threshold {
            overhang += area;
            facets.push((*triangle, area));
        }
        let signed = dot(triangle[0], cross(triangle[1], triangle[2])) / 6.0;
        volume += signed;
        weighted_z += signed * (triangle[0][2] + triangle[1][2] + triangle[2][2]) / 4.0;
    }
    let support = support_volume(mesh, &upward, &facets);
    let com_height = if volume.abs() > 1e-9 {
        weighted_z / volume
    } else {
        (min[2] + max[2]) * 0.5
    };
    Orientation {
        matrix,
        overhang_mm2: overhang,
        support_mm3: support,
        contact_mm2: contact,
        center_of_mass_height_mm: com_height.max(0.0),
        height_mm: max[2] - min[2],
    }
}

/// Support material under the overhang facets. Each facet is sampled at its three corners
/// and its centroid, and every sample drops to the highest upward-facing surface below it.
fn support_volume(mesh: &Mesh, upward: &[bool], facets: &[([[f64; 3]; 3], f64)]) -> f64 {
    if facets.is_empty() {
        return 0.0;
    }
    let supports = Supports::new(mesh, upward);
    let mut support = 0.0;
    for (triangle, area) in facets {
        let corner_sum: Vec3 = [
            triangle[0][0] + triangle[1][0] + triangle[2][0],
            triangle[0][1] + triangle[1][1] + triangle[2][1],
            triangle[0][2] + triangle[1][2] + triangle[2][2],
        ];
        let centroid = [
            corner_sum[0] / 3.0,
            corner_sum[1] / 3.0,
            corner_sum[2] / 3.0,
        ];
        let mut column = 0.0;
        for sample in [triangle[0], triangle[1], triangle[2], centroid] {
            column += (sample[2] - supports.highest_below(mesh, sample)).max(0.0);
        }
        support += area * column / 4.0;
    }
    support
}

/// Upward-facing triangles binned on a coarse XY grid, so a sample only tests the
/// triangles near its column instead of the whole mesh.
struct Supports {
    min: [f64; 2],
    cell: f64,
    cols: usize,
    rows: usize,
    cells: Vec<Vec<u32>>,
}

const GRID_SPAN: usize = 64;

impl Supports {
    fn new(mesh: &Mesh, upward: &[bool]) -> Self {
        let (min, max) = mesh.bounds();
        let extent = (max[0] - min[0]).max(max[1] - min[1]).max(1e-3);
        let cell = (extent / GRID_SPAN as f64).max(1e-3);
        let cols = span_count(max[0] - min[0], cell);
        let rows = span_count(max[1] - min[1], cell);
        let mut cells = vec![Vec::new(); cols * rows];
        for (index, triangle) in mesh.triangles.iter().enumerate() {
            if !upward.get(index).copied().unwrap_or(false) {
                continue;
            }
            let x = axis_span(min[0], cell, cols, triangle, 0);
            let y = axis_span(min[1], cell, rows, triangle, 1);
            for row in y.0..=y.1 {
                for col in x.0..=x.1 {
                    cells[row * cols + col].push(index as u32);
                }
            }
        }
        Self {
            min: [min[0], min[1]],
            cell,
            cols,
            rows,
            cells,
        }
    }

    /// The highest upward-facing surface under `point`, or the bed (z = 0) when the
    /// column meets no surface.
    fn highest_below(&self, mesh: &Mesh, point: Vec3) -> f64 {
        let col = clamp_index((point[0] - self.min[0]) / self.cell, self.cols);
        let row = clamp_index((point[1] - self.min[1]) / self.cell, self.rows);
        let mut highest = 0.0;
        for &index in &self.cells[row * self.cols + col] {
            if let Some(z) = plane_height(&mesh.triangles[index as usize], point) {
                if z <= point[2] + 1e-6 && z > highest {
                    highest = z;
                }
            }
        }
        highest
    }
}

fn span_count(extent: f64, cell: f64) -> usize {
    ((extent / cell).ceil() as usize).clamp(1, GRID_SPAN + 1)
}

fn clamp_index(value: f64, len: usize) -> usize {
    (value.floor().max(0.0) as usize).min(len - 1)
}

fn axis_span(
    min: f64,
    cell: f64,
    len: usize,
    triangle: &[[f64; 3]; 3],
    axis: usize,
) -> (usize, usize) {
    let low = triangle
        .iter()
        .fold(f64::INFINITY, |acc, v| acc.min(v[axis]));
    let high = triangle
        .iter()
        .fold(f64::NEG_INFINITY, |acc, v| acc.max(v[axis]));
    (
        clamp_index((low - min) / cell, len),
        clamp_index((high - min) / cell, len),
    )
}

/// Height of the triangle's plane at the (x, y) of `point`, when that point lies inside the
/// triangle's XY projection. Vertical triangles give `None`.
fn plane_height(triangle: &[[f64; 3]; 3], point: Vec3) -> Option<f64> {
    let [a, b, c] = *triangle;
    let d1 = (b[0] - a[0]) * (point[1] - a[1]) - (b[1] - a[1]) * (point[0] - a[0]);
    let d2 = (c[0] - b[0]) * (point[1] - b[1]) - (c[1] - b[1]) * (point[0] - b[0]);
    let d3 = (a[0] - c[0]) * (point[1] - c[1]) - (a[1] - c[1]) * (point[0] - c[0]);
    let epsilon = 1e-9;
    let inside = (d1 >= -epsilon && d2 >= -epsilon && d3 >= -epsilon)
        || (d1 <= epsilon && d2 <= epsilon && d3 <= epsilon);
    if !inside {
        return None;
    }
    let normal = cross(
        [b[0] - a[0], b[1] - a[1], b[2] - a[2]],
        [c[0] - a[0], c[1] - a[1], c[2] - a[2]],
    );
    if normal[2].abs() <= 1e-12 {
        return None;
    }
    Some(a[2] - (normal[0] * (point[0] - a[0]) + normal[1] * (point[1] - a[1])) / normal[2])
}

fn triangle_area(triangle: &[[f64; 3]; 3]) -> f64 {
    0.5 * length(cross(
        [
            triangle[1][0] - triangle[0][0],
            triangle[1][1] - triangle[0][1],
            triangle[1][2] - triangle[0][2],
        ],
        [
            triangle[2][0] - triangle[0][0],
            triangle[2][1] - triangle[0][1],
            triangle[2][2] - triangle[0][2],
        ],
    ))
}

fn normal(triangle: &[[f64; 3]; 3]) -> Vec3 {
    let normal = cross(
        [
            triangle[1][0] - triangle[0][0],
            triangle[1][1] - triangle[0][1],
            triangle[1][2] - triangle[0][2],
        ],
        [
            triangle[2][0] - triangle[0][0],
            triangle[2][1] - triangle[0][1],
            triangle[2][2] - triangle[0][2],
        ],
    );
    let magnitude = length(normal);
    if magnitude <= 1e-12 {
        [0.0, 0.0, 0.0]
    } else {
        [
            normal[0] / magnitude,
            normal[1] / magnitude,
            normal[2] / magnitude,
        ]
    }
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

fn length(vector: Vec3) -> f64 {
    dot(vector, vector).sqrt()
}

/// Every proper signed-permutation matrix. These are the 24 rotations that map an
/// axis-aligned model onto an axis-aligned model without reflecting it.
fn rotations() -> Vec<[[f64; 3]; 3]> {
    let permutations = [
        [0, 1, 2],
        [0, 2, 1],
        [1, 0, 2],
        [1, 2, 0],
        [2, 0, 1],
        [2, 1, 0],
    ];
    let mut matrices = Vec::with_capacity(24);
    for permutation in permutations {
        let parity = permutation_parity(permutation);
        for sign_bits in 0..8 {
            let signs = [
                if sign_bits & 1 == 0 { 1.0 } else { -1.0 },
                if sign_bits & 2 == 0 { 1.0 } else { -1.0 },
                if sign_bits & 4 == 0 { 1.0 } else { -1.0 },
            ];
            if parity * (signs[0] * signs[1] * signs[2]) < 0.0 {
                continue;
            }
            let mut matrix = [[0.0; 3]; 3];
            for row in 0..3 {
                matrix[row][permutation[row]] = signs[row];
            }
            matrices.push(matrix);
        }
    }
    // Row-major lexicographic order with `total_cmp`: every candidate has a fixed place,
    // so `orient` breaks ties the same way on every run and on every platform.
    matrices.sort_by(|a, b| {
        a.iter()
            .flatten()
            .zip(b.iter().flatten())
            .find_map(|(left, right)| {
                let order = left.total_cmp(right);
                order.is_ne().then_some(order)
            })
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    matrices
}

fn permutation_parity(permutation: [usize; 3]) -> f64 {
    let inversions = (0..3)
        .flat_map(|left| (left + 1..3).map(move |right| (left, right)))
        .filter(|(left, right)| permutation[*left] > permutation[*right])
        .count();
    if inversions % 2 == 0 {
        1.0
    } else {
        -1.0
    }
}

fn pack_box(parts: &mut [PackedPart], machine: &Machine, gap: f64) -> Result<Vec<PackedPart>> {
    let Envelope::Box(boxed) = &machine.envelope else {
        return Err(Error::config("box packing requires a box envelope"));
    };
    let mut order: Vec<usize> = (0..parts.len()).collect();
    order.sort_by(|left, right| {
        let a = &parts[*left];
        let b = &parts[*right];
        b.footprint_mm[1]
            .total_cmp(&a.footprint_mm[1])
            .then_with(|| {
                (b.footprint_mm[0] * b.footprint_mm[1])
                    .total_cmp(&(a.footprint_mm[0] * a.footprint_mm[1]))
            })
            .then_with(|| a.name.cmp(&b.name))
    });
    let mut positions = vec![[0.0; 2]; parts.len()];
    let mut x = 0.0;
    let mut y = 0.0;
    let mut row_depth = 0.0;
    for index in order {
        let [width, depth] = parts[index].footprint_mm;
        if width > boxed.bed_x_mm + BED_EPS || depth > boxed.bed_y_mm + BED_EPS {
            return Err(Error::bounds(format!(
                "{} ({:.1} x {:.1} mm) does not fit the {:.1} x {:.1} mm bed",
                parts[index].name, width, depth, boxed.bed_x_mm, boxed.bed_y_mm
            )));
        }
        if x > 0.0 && x + width > boxed.bed_x_mm + BED_EPS {
            y += row_depth + gap;
            x = 0.0;
            row_depth = 0.0;
        }
        if y + depth > boxed.bed_y_mm + BED_EPS {
            return Err(Error::bounds(format!(
                "the packed plate needs {:.1} x {:.1} mm; the {} bed is {:.1} x {:.1} mm",
                width,
                y + depth,
                machine.profile.machine.name,
                boxed.bed_x_mm,
                boxed.bed_y_mm
            )));
        }
        positions[index] = [x, y];
        x += width + gap;
        row_depth = row_depth.max(depth);
    }
    let group_width = positions
        .iter()
        .zip(parts.iter())
        .map(|(position, part)| position[0] + part.footprint_mm[0])
        .fold(0.0, f64::max);
    let group_depth = positions
        .iter()
        .zip(parts.iter())
        .map(|(position, part)| position[1] + part.footprint_mm[1])
        .fold(0.0, f64::max);
    let shift = [
        (boxed.bed_x_mm - group_width).max(0.0) * 0.5,
        (boxed.bed_y_mm - group_depth).max(0.0) * 0.5,
    ];
    for (index, position) in positions.iter().enumerate() {
        place_at_corner(
            &mut parts[index],
            position[0] + shift[0],
            position[1] + shift[1],
        )?;
    }
    check_parts(parts, machine)?;
    Ok(parts.to_vec())
}

fn pack_delta(parts: &mut [PackedPart], machine: &Machine, gap: f64) -> Result<Vec<PackedPart>> {
    let Envelope::Delta(delta) = &machine.envelope else {
        return Err(Error::config("delta packing requires a delta envelope"));
    };
    // A centre-out ring search put the biggest part at the centre and then could not fit
    // another big part around it, even when the group fits near one side. Shelf layouts
    // keep the parts close, then centre the whole group on the bed.
    // Parts stop at the rim margin, so the G-code that strays past the outline stays on
    // the bed.
    let limit = (delta.bed_radius_mm - DELTA_EDGE_MARGIN_MM).max(0.0);
    for part in parts.iter() {
        let radius = bounding_radius(part);
        if radius > limit + BED_EPS {
            return Err(Error::bounds(format!(
                "{} needs a {:.1} mm footprint radius; the {} bed has {:.1} mm inside its rim",
                part.name, radius, machine.profile.machine.name, limit
            )));
        }
    }
    let mut orders: Vec<Vec<usize>> = Vec::with_capacity(3);
    for key in 0..3 {
        let mut order: Vec<usize> = (0..parts.len()).collect();
        order.sort_by(|left, right| {
            let a = &parts[*left];
            let b = &parts[*right];
            let primary = match key {
                1 => b.footprint_mm[0].total_cmp(&a.footprint_mm[0]),
                2 => (b.footprint_mm[0] * b.footprint_mm[1])
                    .total_cmp(&(a.footprint_mm[0] * a.footprint_mm[1])),
                _ => b.footprint_mm[1].total_cmp(&a.footprint_mm[1]),
            };
            primary
                .then_with(|| b.footprint_mm[1].total_cmp(&a.footprint_mm[1]))
                .then_with(|| a.name.cmp(&b.name))
        });
        orders.push(order);
    }
    let widest = parts
        .iter()
        .map(|part| part.footprint_mm[0])
        .fold(0.0, f64::max);
    let radius = delta.bed_radius_mm;
    let mut caps = vec![
        radius * 2.0,
        radius * 1.8,
        radius * 1.6,
        radius * 1.4,
        radius * std::f64::consts::SQRT_2,
        radius * 1.2,
        radius,
    ];
    caps.retain(|cap| *cap + BED_EPS >= widest);
    caps.sort_by(|a, b| b.total_cmp(a));
    caps.dedup_by(|a, b| (*a - *b).abs() < 1e-6);

    let mut last_radius = 0.0;
    for order in &orders {
        for cap in &caps {
            let mut positions = vec![[0.0; 2]; parts.len()];
            let (mut x, mut y, mut row_depth) = (0.0, 0.0, 0.0);
            for &index in order {
                let [width, depth] = parts[index].footprint_mm;
                if x > 0.0 && x + width > cap + BED_EPS {
                    y += row_depth + gap;
                    x = 0.0;
                    row_depth = 0.0;
                }
                positions[index] = [x, y];
                x += width + gap;
                row_depth = row_depth.max(depth);
            }
            let (mut min_x, mut max_x) = (f64::INFINITY, f64::NEG_INFINITY);
            let (mut min_y, mut max_y) = (f64::INFINITY, f64::NEG_INFINITY);
            for (index, position) in positions.iter().enumerate() {
                min_x = min_x.min(position[0]);
                max_x = max_x.max(position[0] + parts[index].footprint_mm[0]);
                min_y = min_y.min(position[1]);
                max_y = max_y.max(position[1] + parts[index].footprint_mm[1]);
            }
            let group_radius = ((max_x - min_x) * 0.5).hypot((max_y - min_y) * 0.5);
            last_radius = group_radius;
            if group_radius > limit + BED_EPS {
                continue;
            }
            let shift = [-(min_x + max_x) * 0.5, -(min_y + max_y) * 0.5];
            for (index, position) in positions.iter().enumerate() {
                let [width, depth] = parts[index].footprint_mm;
                place_at_corner(
                    &mut parts[index],
                    position[0] + shift[0],
                    position[1] + shift[1],
                )?;
                parts[index].position_mm = [
                    position[0] + shift[0] + width * 0.5,
                    position[1] + shift[1] + depth * 0.5,
                ];
            }
            if check_parts(parts, machine).is_ok() {
                return Ok(parts.to_vec());
            }
        }
    }
    Err(Error::bounds(format!(
        "the models need more room than the {:.1} mm usable radius of the {} bed (the closest group needs a {:.1} mm radius)",
        limit, machine.profile.machine.name, last_radius
    )))
}

fn bounding_radius(part: &PackedPart) -> f64 {
    part.footprint_mm[0].hypot(part.footprint_mm[1]) * 0.5
}

fn place_at_corner(part: &mut PackedPart, x: f64, y: f64) -> Result<()> {
    let (min, _) = part.mesh.bounds();
    part.mesh.translate([x - min[0], y - min[1], -min[2]]);
    part.position_mm = [x, y];
    Ok(())
}

fn check_parts(parts: &[PackedPart], machine: &Machine) -> Result<()> {
    for part in parts {
        machine.check_model(&part.mesh).map_err(|error| {
            Error::bounds(format!(
                "{} does not fit the {} envelope: {error}",
                part.name, machine.profile.machine.name
            ))
        })?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::load_machine;

    fn cube(size: f64) -> Mesh {
        let s = size * 0.5;
        let vertices = [
            [-s, -s, 0.0],
            [s, -s, 0.0],
            [s, s, 0.0],
            [-s, s, 0.0],
            [-s, -s, size],
            [s, -s, size],
            [s, s, size],
            [-s, s, size],
        ];
        let faces = [
            [0, 2, 1],
            [0, 3, 2],
            [4, 5, 6],
            [4, 6, 7],
            [0, 1, 5],
            [0, 5, 4],
            [1, 2, 6],
            [1, 6, 5],
            [2, 3, 7],
            [2, 7, 6],
            [3, 0, 4],
            [3, 4, 7],
        ];
        Mesh::new(
            faces
                .iter()
                .map(|face| face.map(|index| vertices[index]))
                .collect(),
        )
        .unwrap()
    }

    fn cuboid(min: Vec3, max: Vec3) -> Mesh {
        let [x0, y0, z0] = min;
        let [x1, y1, z1] = max;
        let vertices = [
            [x0, y0, z0],
            [x1, y0, z0],
            [x1, y1, z0],
            [x0, y1, z0],
            [x0, y0, z1],
            [x1, y0, z1],
            [x1, y1, z1],
            [x0, y1, z1],
        ];
        let faces = [
            [0, 2, 1],
            [0, 3, 2],
            [4, 5, 6],
            [4, 6, 7],
            [0, 1, 5],
            [0, 5, 4],
            [1, 2, 6],
            [1, 6, 5],
            [2, 3, 7],
            [2, 7, 6],
            [3, 0, 4],
            [3, 4, 7],
        ];
        Mesh::new(
            faces
                .iter()
                .map(|face| face.map(|index| vertices[index]))
                .collect(),
        )
        .unwrap()
    }

    fn machine(name: &str) -> Machine {
        Machine::new(load_machine(&crate::paths::config_file(name)).unwrap()).unwrap()
    }

    #[test]
    fn rotations_are_proper_and_unique() {
        let rotations = rotations();
        assert_eq!(rotations.len(), 24);
        // The candidate order is part of the result: `orient` takes the last best score.
        assert_eq!(
            rotations[0],
            [[-1.0, 0.0, 0.0], [0.0, -1.0, 0.0], [0.0, 0.0, 1.0]],
            "the first candidate is fixed"
        );
        assert_eq!(
            rotations[23],
            [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
            "identity sorts last, so a tie keeps the unrotated part"
        );
        assert_eq!(rotations, super::rotations(), "the order repeats");
        for matrix in rotations {
            let determinant = matrix[0][0]
                * (matrix[1][1] * matrix[2][2] - matrix[1][2] * matrix[2][1])
                - matrix[0][1] * (matrix[1][0] * matrix[2][2] - matrix[1][2] * matrix[2][0])
                + matrix[0][2] * (matrix[1][0] * matrix[2][1] - matrix[1][1] * matrix[2][0]);
            assert!((determinant - 1.0).abs() < 1e-12);
        }
    }

    #[test]
    fn orientation_keeps_the_best_overhang_and_contact() {
        let part = orient(&cube(20.0), "cube", 45.0).unwrap();
        assert!(part.orientation.contact_mm2 > 399.0);
        assert!(part.orientation.overhang_mm2 < 1e-6);
        let (min, max) = part.mesh.bounds();
        assert!(min[2].abs() < 1e-9);
        assert!((max[2] - 20.0).abs() < 1e-6);
    }

    fn orientation(support_mm3: f64, overhang_mm2: f64) -> Orientation {
        Orientation {
            matrix: IDENTITY,
            overhang_mm2,
            support_mm3,
            contact_mm2: 100.0,
            center_of_mass_height_mm: 5.0,
            height_mm: 10.0,
        }
    }

    #[test]
    fn a_flat_part_needs_no_support() {
        let part = orient(&cube(20.0), "cube", 45.0).unwrap();
        assert!(part.orientation.support_mm3 < 1e-6);
        let identity = measure(&cube(20.0), IDENTITY, 45.0);
        assert!(identity.support_mm3 < 1e-6);
    }

    #[test]
    fn the_same_overhang_costs_more_when_it_sits_higher() {
        // Two mushrooms with the same cap: one on a tall stem, one on a short stem.
        let low = {
            let mut mesh = cuboid([-3.0, -3.0, 0.0], [3.0, 3.0, 2.0]);
            mesh.merge(&cuboid([-10.0, -10.0, 2.0], [10.0, 10.0, 5.0]));
            mesh
        };
        let high = {
            let mut mesh = cuboid([-3.0, -3.0, 0.0], [3.0, 3.0, 20.0]);
            mesh.merge(&cuboid([-10.0, -10.0, 20.0], [10.0, 10.0, 23.0]));
            mesh
        };
        // The 400 mm² cap underside sits at z = 2 and at z = 20, so the column is 2 and
        // 20 mm tall.
        let low_cost = measure(&low, IDENTITY, 45.0).support_mm3;
        let high_cost = measure(&high, IDENTITY, 45.0).support_mm3;
        assert!((low_cost - 800.0).abs() < 1.0, "{low_cost}");
        assert!((high_cost - 8000.0).abs() < 10.0, "{high_cost}");
    }

    #[test]
    fn a_taller_pedestal_under_an_overhang_shortens_the_column() {
        // A 20 x 20 slab at z = 12 over a pedestal. A 2 mm pedestal leaves a 10 mm
        // column, and an 8 mm pedestal leaves 4 mm, instead of the 12 mm to the bed.
        let slab = cuboid([-10.0, -10.0, 12.0], [10.0, 10.0, 14.0]);
        let mut low = cuboid([-15.0, -15.0, 0.0], [15.0, 15.0, 2.0]);
        low.merge(&slab);
        let mut tall = cuboid([-15.0, -15.0, 0.0], [15.0, 15.0, 8.0]);
        tall.merge(&slab);
        let low_column = measure(&low, IDENTITY, 45.0).support_mm3;
        let tall_column = measure(&tall, IDENTITY, 45.0).support_mm3;
        assert!((low_column - 4000.0).abs() < 10.0, "low {low_column}");
        assert!((tall_column - 1600.0).abs() < 10.0, "tall {tall_column}");
    }

    #[test]
    fn support_volume_decides_between_equal_overhang_areas() {
        let low = orientation(400.0, 400.0);
        let high = orientation(4000.0, 400.0);
        assert!(better(&low, &high));
        assert!(!better(&high, &low));
    }

    #[test]
    fn auto_orientation_puts_the_wide_part_of_a_mushroom_on_the_bed() {
        // Stem 6 x 6 x 10 with a 20 x 20 x 3 cap: standing up, the cap underside is a
        // 400 mm² overhang 10 mm above the bed. Upside down, nothing overhangs.
        let mut mesh = cuboid([-3.0, -3.0, 0.0], [3.0, 3.0, 10.0]);
        mesh.merge(&cuboid([-10.0, -10.0, 10.0], [10.0, 10.0, 13.0]));
        let identity = measure(&mesh, IDENTITY, 45.0);
        assert!((identity.support_mm3 - 4000.0).abs() < 10.0);
        let best = orient(&mesh, "mushroom", 45.0).unwrap();
        // Cap down. The down-facing face where the stem meets the cap rests on the cap,
        // so the column under it is zero.
        assert!(
            best.orientation.support_mm3 < 1.0,
            "support {}",
            best.orientation.support_mm3
        );
        assert!(best.orientation.contact_mm2 > 399.0);
    }

    #[test]
    fn auto_orientation_improves_a_cantilever() {
        let mut mesh = cuboid([-5.0, -5.0, 0.0], [5.0, 5.0, 20.0]);
        mesh.merge(&cuboid([5.0, -5.0, 15.0], [35.0, 5.0, 20.0]));
        let identity = measure(&mesh, IDENTITY, 45.0);
        assert!(identity.overhang_mm2 > 100.0);
        let best = orient(&mesh, "cantilever", 45.0).unwrap();
        assert!(
            best.orientation.overhang_mm2 < identity.overhang_mm2 - 1.0,
            "expected an orientation with less overhang; identity={:.1}, best={:.1}",
            identity.overhang_mm2,
            best.orientation.overhang_mm2
        );
    }

    #[test]
    fn box_packing_fits_multiple_parts_and_merges() {
        let machine = machine("3dls.toml");
        let models = vec![
            ("a".to_string(), cube(20.0)),
            ("b".to_string(), cube(20.0)),
            ("c".to_string(), cube(20.0)),
            ("d".to_string(), cube(20.0)),
        ];
        let parts = pack_parts(models, &machine, 2.0, true).unwrap();
        assert_eq!(parts.len(), 4);
        for part in &parts {
            let (min, max) = part.mesh.bounds();
            assert!(min[0] >= -1e-6 && max[0] <= 235.0 + 1e-6);
            assert!(min[1] >= -1e-6 && max[1] <= 235.0 + 1e-6);
        }
        let merged = merge_parts(&parts).unwrap();
        assert_eq!(merged.triangles.len(), 48);
    }

    #[test]
    fn delta_packing_keeps_parts_inside_the_bed() {
        let machine = machine("bearpole.toml");
        let models = vec![
            ("a".to_string(), cube(20.0)),
            ("b".to_string(), cube(20.0)),
            ("c".to_string(), cube(20.0)),
        ];
        let parts = pack_parts(models, &machine, 2.0, true).unwrap();
        for part in &parts {
            let radius = bounding_radius(part);
            assert!(part.position_mm[0].hypot(part.position_mm[1]) + radius <= 130.0 + 1e-6);
        }
    }

    #[test]
    fn delta_packing_keeps_a_margin_at_the_rim() {
        let machine = machine("bearpole.toml");
        let square = |corner: f64| {
            let half = corner / std::f64::consts::SQRT_2;
            cuboid([-half, -half, 0.0], [half, half, 2.0])
        };
        // A part whose footprint corners touch the rim leaves the output no room, so the
        // packer refuses it instead of letting the slice fail.
        let refused = pack_parts(
            vec![("rim".to_string(), square(130.0))],
            &machine,
            2.0,
            false,
        );
        assert!(refused.is_err(), "a part on the rim must not pack");
        // A part on the usable circle packs and sits the whole margin inside the rim.
        let parts = pack_parts(
            vec![("in".to_string(), square(130.0 - DELTA_EDGE_MARGIN_MM))],
            &machine,
            2.0,
            false,
        )
        .unwrap();
        let reach = parts[0]
            .mesh
            .triangles
            .iter()
            .flat_map(|triangle| triangle.iter())
            .map(|v| v[0].hypot(v[1]))
            .fold(0.0_f64, f64::max);
        assert!(
            reach <= 130.0 - DELTA_EDGE_MARGIN_MM + 1e-6,
            "the part must sit {DELTA_EDGE_MARGIN_MM} mm inside the rim, but it reaches {reach} mm"
        );
    }

    #[test]
    fn plates_split_only_when_one_plate_cannot_hold_the_set() {
        let machine = machine("3dls.toml");
        let models = vec![
            ("big-a".to_string(), cube(150.0)),
            ("small-a".to_string(), cube(50.0)),
            ("big-b".to_string(), cube(150.0)),
            ("small-b".to_string(), cube(50.0)),
        ];
        let plates = pack_plates(models, &machine, 2.0, false).unwrap();
        assert_eq!(plates.len(), 2);
        assert_eq!(plates[0].model_indices, vec![0, 1]);
        assert_eq!(plates[1].model_indices, vec![2, 3]);
        for plate in &plates {
            assert_eq!(plate.model_indices.len(), plate.parts.len());
            for part in &plate.parts {
                machine.check_model(&part.mesh).unwrap();
            }
        }
    }

    #[test]
    fn adding_parts_keeps_the_old_layout() {
        let machine = machine("3dls.toml");
        let existing =
            pack_parts(vec![("base".to_string(), cube(20.0))], &machine, 2.0, true).unwrap();
        let before = existing[0].mesh.bounds();
        let added = add_parts(
            &existing,
            vec![("new".to_string(), cube(20.0))],
            &machine,
            2.0,
            true,
        )
        .unwrap();
        assert_eq!(added.len(), 1);
        assert_eq!(
            existing[0].mesh.bounds(),
            before,
            "the old part must not move"
        );
        let (min, max) = added[0].mesh.bounds();
        let (base_min, base_max) = before;
        let separated = max[0] + 2.0 <= base_min[0] + 1e-6
            || min[0] - 2.0 >= base_max[0] - 1e-6
            || max[1] + 2.0 <= base_min[1] + 1e-6
            || min[1] - 2.0 >= base_max[1] - 1e-6;
        assert!(separated, "the new part must keep the gap");
        machine.check_model(&added[0].mesh).unwrap();
    }

    #[test]
    fn adding_parts_stays_inside_the_delta_bed() {
        let machine = machine("bearpole.toml");
        let existing =
            pack_parts(vec![("base".to_string(), cube(20.0))], &machine, 2.0, true).unwrap();
        let added = add_parts(
            &existing,
            vec![("new".to_string(), cube(20.0))],
            &machine,
            2.0,
            true,
        )
        .unwrap();
        let (min, max) = added[0].mesh.bounds();
        for corner in [
            [min[0], min[1]],
            [max[0], min[1]],
            [min[0], max[1]],
            [max[0], max[1]],
        ] {
            assert!(
                corner[0].hypot(corner[1]) <= 130.0 + 1e-6,
                "corner {corner:?} leaves the bed"
            );
        }
    }

    #[test]
    fn plates_stay_single_when_the_set_fits() {
        let machine = machine("3dls.toml");
        let models = vec![
            ("a".to_string(), cube(20.0)),
            ("b".to_string(), cube(20.0)),
            ("c".to_string(), cube(20.0)),
        ];
        let plates = pack_plates(models, &machine, 2.0, false).unwrap();
        assert_eq!(plates.len(), 1);
        assert_eq!(plates[0].model_indices, vec![0, 1, 2]);
        assert_eq!(plates[0].parts.len(), 3);
    }

    #[test]
    fn a_part_too_large_for_a_plate_is_an_error() {
        let machine = machine("3dls.toml");
        let error = pack_plates(
            vec![("huge".to_string(), cube(300.0))],
            &machine,
            2.0,
            false,
        )
        .unwrap_err();
        assert!(error.to_string().contains("cannot fit") || error.to_string().contains("bed"));
    }

    #[test]
    fn delta_shelf_packing_fits_five_medium_parts() {
        // The real part set from a Super Racer: three parts about 70-105 mm wide and two
        // small ones. The old centre-out ring search put the first big part at the centre
        // and then rejected the next one, even though the group fits near one side.
        let machine = machine("bearpole.toml");
        let models = vec![
            (
                "bottom".to_string(),
                cuboid([0.0, 0.0, 0.0], [75.9, 68.0, 36.5]),
            ),
            (
                "dome".to_string(),
                cuboid([0.0, 0.0, 0.0], [73.5, 65.0, 65.0]),
            ),
            (
                "adapter".to_string(),
                cuboid([0.0, 0.0, 0.0], [105.0, 41.5, 26.5]),
            ),
            (
                "turner".to_string(),
                cuboid([0.0, 0.0, 0.0], [33.0, 34.5, 8.6]),
            ),
            (
                "spool".to_string(),
                cuboid([0.0, 0.0, 0.0], [33.0, 33.0, 61.5]),
            ),
        ];
        let parts = pack_parts(models, &machine, 2.0, false).unwrap();
        assert_eq!(parts.len(), 5);
        for part in &parts {
            machine.check_model(&part.mesh).unwrap();
        }
    }

    #[test]
    fn packing_keeps_input_order_for_duplicate_names() {
        let machine = machine("3dls.toml");
        let models = vec![
            ("same.stl".to_string(), cube(10.0)),
            ("same.stl".to_string(), cube(40.0)),
        ];
        let parts = pack_parts(models, &machine, 2.0, true).unwrap();
        assert_eq!(parts.len(), 2);
        let (first_min, first_max) = parts[0].mesh.bounds();
        let (second_min, second_max) = parts[1].mesh.bounds();
        assert!((first_max[0] - first_min[0] - 10.0).abs() < 1e-6);
        assert!((second_max[0] - second_min[0] - 40.0).abs() < 1e-6);
    }

    #[test]
    fn an_oversized_part_is_rejected() {
        let machine = machine("3dls.toml");
        let error =
            pack_parts(vec![("huge".to_string(), cube(300.0))], &machine, 2.0, true).unwrap_err();
        assert!(error.to_string().contains("does not fit") || error.to_string().contains("bed"));
    }
}
