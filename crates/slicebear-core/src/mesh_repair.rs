//! Deterministic 3D mesh diagnostics and topological repair.
//!
//! Runs purely on triangle soups without external geometry dependencies:
//! 1. Micro-crack vertex welding (`5e-5` mm) with exact-coordinate fast cache.
//! 2. Degenerate (zero-area / collapsed) and duplicate triangle removal.
//! 3. Connected-component consistent winding propagation across manifold edges.
//! 4. Boundary loop extraction and hole filling (tri / shortest-diagonal quad / 2D ear-clipping).
//! 5. Outward signed-volume orientation for closed manifold components.

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use crate::mesh::{Mesh, Tri, Vec3};

/// Snap tolerance for micro-crack vertex welding (0.05 µm).
const WELD_EPS: f64 = 5e-5;
const WELD_EPS_SQ: f64 = WELD_EPS * WELD_EPS;
/// Minimum squared cross-product length (`(2 * area)^2`) for non-degenerate triangles.
const MIN_CROSS_SQ: f64 = 1e-20;
const MAX_HOLE_LOOP_VERTS: usize = 512;

type EdgeKey = (usize, usize);
type EdgeIncidence = (usize, bool, usize, usize);
type EdgeMap = BTreeMap<EdgeKey, Vec<EdgeIncidence>>;

/// Summary of topological and geometric issues found in a [`Mesh`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MeshDiagnostics {
    pub triangles: usize,
    pub degenerate_triangles: usize,
    pub duplicate_triangles: usize,
    pub boundary_edges: usize,
    pub non_manifold_edges: usize,
    pub inconsistent_edges: usize,
    pub open_loops: usize,
    pub components: usize,
    pub inverted_components: usize,
}

impl MeshDiagnostics {
    /// Returns `true` when every edge is shared by exactly two oppositely oriented faces
    /// and no degenerate, duplicate, or inverted closed components exist.
    pub fn is_manifold(&self) -> bool {
        self.triangles > 0
            && self.degenerate_triangles == 0
            && self.duplicate_triangles == 0
            && self.boundary_edges == 0
            && self.non_manifold_edges == 0
            && self.inconsistent_edges == 0
            && self.inverted_components == 0
    }

    /// Returns `true` when automatic repair has work to perform.
    pub fn needs_repair(&self) -> bool {
        !self.is_manifold()
    }

    /// Concise human-readable health summary for UI badges and CLI output.
    pub fn summary(&self) -> String {
        if self.is_manifold() {
            return "Watertight manifold".to_string();
        }
        let mut issues = Vec::new();
        if self.degenerate_triangles > 0 {
            issues.push(format!("{} degenerate", self.degenerate_triangles));
        }
        if self.duplicate_triangles > 0 {
            issues.push(format!("{} duplicate", self.duplicate_triangles));
        }
        if self.boundary_edges > 0 {
            if self.open_loops > 0 {
                issues.push(format!(
                    "{} boundary edges ({} open loop{})",
                    self.boundary_edges,
                    self.open_loops,
                    if self.open_loops == 1 { "" } else { "s" }
                ));
            } else {
                issues.push(format!("{} boundary edges", self.boundary_edges));
            }
        }
        if self.non_manifold_edges > 0 {
            issues.push(format!("{} non-manifold edges", self.non_manifold_edges));
        }
        if self.inconsistent_edges > 0 {
            issues.push(format!("{} flipped seams", self.inconsistent_edges));
        }
        if self.inverted_components > 0 {
            issues.push(format!("{} inverted shell", self.inverted_components));
        }
        if issues.is_empty() {
            "Empty mesh".to_string()
        } else {
            issues.join(", ")
        }
    }
}

/// Before/after diagnostics and change counters produced by [`repair`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RepairReport {
    pub before: MeshDiagnostics,
    pub after: MeshDiagnostics,
    pub welded_vertices: usize,
    pub removed_degenerate: usize,
    pub removed_duplicates: usize,
    pub flipped_triangles: usize,
    pub holes_filled: usize,
    pub added_triangles: usize,
}

impl RepairReport {
    /// Returns `true` when repair modified any vertices, triangles, or face normals.
    pub fn changed(&self) -> bool {
        self.welded_vertices > 0
            || self.removed_degenerate > 0
            || self.removed_duplicates > 0
            || self.flipped_triangles > 0
            || self.holes_filled > 0
            || self.added_triangles > 0
    }

    /// Concise summary of applied repairs.
    pub fn summary(&self) -> String {
        if !self.changed() {
            return "No repairs needed".to_string();
        }
        let mut parts = Vec::new();
        if self.welded_vertices > 0 {
            parts.push(format!(
                "welded {} {}",
                self.welded_vertices,
                if self.welded_vertices == 1 {
                    "vertex"
                } else {
                    "vertices"
                }
            ));
        }
        if self.removed_degenerate > 0 {
            parts.push(format!("removed {} degenerate", self.removed_degenerate));
        }
        if self.removed_duplicates > 0 {
            parts.push(format!("removed {} duplicate", self.removed_duplicates));
        }
        if self.flipped_triangles > 0 {
            parts.push(format!(
                "flipped {} {}",
                self.flipped_triangles,
                if self.flipped_triangles == 1 {
                    "face"
                } else {
                    "faces"
                }
            ));
        }
        if self.holes_filled > 0 {
            parts.push(format!(
                "filled {} {} (+{} tris)",
                self.holes_filled,
                if self.holes_filled == 1 {
                    "hole"
                } else {
                    "holes"
                },
                self.added_triangles
            ));
        }
        parts.join(", ")
    }
}

/// Analyze mesh topology and geometric cleanliness without modifying `mesh`.
pub fn diagnose(mesh: &Mesh) -> MeshDiagnostics {
    let welded = weld_mesh(mesh);
    diagnose_welded(&welded.vertices, &welded.faces)
}

/// Split a mesh into one [`Mesh`] per connected shell. Components are ordered by
/// their first triangle in the input, and keep the original triangle coordinates.
pub fn split_components(mesh: &Mesh) -> Vec<Mesh> {
    split_components_indexed(mesh)
        .into_iter()
        .map(|(mesh, _)| mesh)
        .collect()
}

/// Like [`split_components`], but also returns the source triangle index for each
/// triangle in each piece, so per-triangle data such as support paint can follow.
pub fn split_components_indexed(mesh: &Mesh) -> Vec<(Mesh, Vec<usize>)> {
    let welded = weld_mesh(mesh);
    let mut faces = Vec::with_capacity(welded.faces.len());
    let mut sources = Vec::with_capacity(welded.faces.len());
    for (index, &face) in welded.faces.iter().enumerate() {
        let [a, b, c] = face;
        if a == b || b == c || c == a {
            continue;
        }
        let cross = tri_cross(welded.vertices[a], welded.vertices[b], welded.vertices[c]);
        if dot(cross, cross) <= MIN_CROSS_SQ {
            continue;
        }
        faces.push(face);
        sources.push(index);
    }
    face_components(&faces)
        .into_iter()
        .map(|mut component| {
            component.sort_unstable();
            let originals: Vec<usize> = component.iter().map(|&face| sources[face]).collect();
            let triangles = originals
                .iter()
                .map(|&source| mesh.triangles[source])
                .collect();
            (Mesh { triangles }, originals)
        })
        .collect()
}

/// Deterministically repair vertex cracks, degenerate/duplicate faces, inconsistent
/// face winding, boundary holes, and inside-out closed shells.
pub fn repair(mesh: &Mesh) -> (Mesh, RepairReport) {
    let welded = weld_mesh(mesh);
    let before = diagnose_welded(&welded.vertices, &welded.faces);

    if welded.welded_vertices == 0 && before.is_manifold() {
        let report = RepairReport {
            before: before.clone(),
            after: before,
            ..RepairReport::default()
        };
        return (mesh.clone(), report);
    }

    let vertices = welded.vertices;
    let mut clean_faces: Vec<[usize; 3]> = Vec::with_capacity(welded.faces.len());
    let mut seen_tri_keys: BTreeSet<[usize; 3]> = BTreeSet::new();
    let mut removed_degenerate = 0usize;
    let mut removed_duplicates = 0usize;

    // Pass 1 & 2: strip degenerate and duplicate faces deterministically in input order.
    for face in welded.faces {
        if face[0] == face[1] || face[1] == face[2] || face[2] == face[0] {
            removed_degenerate += 1;
            continue;
        }
        let c = tri_cross(vertices[face[0]], vertices[face[1]], vertices[face[2]]);
        if dot(c, c) <= MIN_CROSS_SQ {
            removed_degenerate += 1;
            continue;
        }
        let key = canonical_tri_key(face);
        if !seen_tri_keys.insert(key) {
            removed_duplicates += 1;
            continue;
        }
        clean_faces.push(face);
    }

    if clean_faces.is_empty() {
        // The input is returned untouched, so report no applied repairs.
        let report = RepairReport {
            before: before.clone(),
            after: before,
            ..RepairReport::default()
        };
        return (mesh.clone(), report);
    }

    // Pass 3: orient connected manifold edge neighborhoods consistently.
    let original_count = clean_faces.len();
    let mut flipped_original = vec![false; original_count];
    orient_components_consistently(&mut clean_faces, &mut flipped_original);

    // Pass 4: extract boundary cycles and fill holes.
    let (hole_tris, holes_filled) =
        fill_boundary_holes(&vertices, &clean_faces, &mut seen_tri_keys);
    let added_triangles = hole_tris.len();
    clean_faces.extend(hole_tris);

    // Pass 5: orient each closed manifold component to positive outward signed volume.
    orient_closed_shells_outward(
        &vertices,
        &mut clean_faces,
        original_count,
        &mut flipped_original,
    );

    let flipped_triangles = flipped_original.into_iter().filter(|f| *f).count();

    let out_triangles: Vec<Tri> = clean_faces
        .iter()
        .map(|&[a, b, c]| [vertices[a], vertices[b], vertices[c]])
        .collect();

    let Ok(repaired) = Mesh::new(out_triangles) else {
        let report = RepairReport {
            before: before.clone(),
            after: before,
            ..RepairReport::default()
        };
        return (mesh.clone(), report);
    };

    let after = diagnose(&repaired);
    let report = RepairReport {
        before,
        after,
        welded_vertices: welded.welded_vertices,
        removed_degenerate,
        removed_duplicates,
        flipped_triangles,
        holes_filled,
        added_triangles,
    };
    (repaired, report)
}

struct WeldedData {
    vertices: Vec<Vec3>,
    faces: Vec<[usize; 3]>,
    welded_vertices: usize,
}

fn quantize(v: Vec3) -> (i64, i64, i64) {
    (
        (v[0] / WELD_EPS).round() as i64,
        (v[1] / WELD_EPS).round() as i64,
        (v[2] / WELD_EPS).round() as i64,
    )
}

fn weld_mesh(mesh: &Mesh) -> WeldedData {
    let mut vertices: Vec<Vec3> = Vec::new();
    let mut exact_map: BTreeMap<[u64; 3], usize> = BTreeMap::new();
    let mut grid: BTreeMap<(i64, i64, i64), Vec<usize>> = BTreeMap::new();
    let mut welded_vertices = 0usize;
    let mut faces = Vec::with_capacity(mesh.triangles.len());

    let mut intern = |v: Vec3| -> usize {
        let bits = [v[0].to_bits(), v[1].to_bits(), v[2].to_bits()];
        if let Some(&id) = exact_map.get(&bits) {
            return id;
        }
        let cell = quantize(v);
        let mut match_id: Option<usize> = None;
        for dx in -1..=1 {
            for dy in -1..=1 {
                for dz in -1..=1 {
                    if let Some(bucket) = grid.get(&(cell.0 + dx, cell.1 + dy, cell.2 + dz)) {
                        for &cand in bucket {
                            let cv = vertices[cand];
                            let d2 = (v[0] - cv[0]).powi(2)
                                + (v[1] - cv[1]).powi(2)
                                + (v[2] - cv[2]).powi(2);
                            if d2 <= WELD_EPS_SQ {
                                match_id = Some(match_id.map_or(cand, |prev| prev.min(cand)));
                            }
                        }
                    }
                }
            }
        }
        if let Some(id) = match_id {
            exact_map.insert(bits, id);
            welded_vertices += 1;
            return id;
        }
        let id = vertices.len();
        vertices.push(v);
        exact_map.insert(bits, id);
        grid.entry(cell).or_default().push(id);
        id
    };

    for tri in &mesh.triangles {
        let a = intern(tri[0]);
        let b = intern(tri[1]);
        let c = intern(tri[2]);
        faces.push([a, b, c]);
    }

    WeldedData {
        vertices,
        faces,
        welded_vertices,
    }
}

fn canonical_tri_key(face: [usize; 3]) -> [usize; 3] {
    let mut key = face;
    key.sort_unstable();
    key
}

fn ordered_edge(a: usize, b: usize) -> ((usize, usize), bool) {
    if a < b {
        ((a, b), true)
    } else {
        ((b, a), false)
    }
}

fn build_edge_map(faces: &[[usize; 3]]) -> EdgeMap {
    let mut edges: EdgeMap = BTreeMap::new();
    for (face_idx, &[a, b, c]) in faces.iter().enumerate() {
        for (u, v) in [(a, b), (b, c), (c, a)] {
            if u == v {
                continue;
            }
            let (edge, forward) = ordered_edge(u, v);
            edges
                .entry(edge)
                .or_default()
                .push((face_idx, forward, u, v));
        }
    }
    edges
}

/// Group faces into connected components through shared edges. Face order and
/// component order both follow the input, so the result is deterministic.
fn face_components(faces: &[[usize; 3]]) -> Vec<Vec<usize>> {
    let edge_map = build_edge_map(faces);
    let mut face_adj: Vec<Vec<usize>> = vec![Vec::new(); faces.len()];
    for inc in edge_map.values() {
        for i in 0..inc.len() {
            for j in (i + 1)..inc.len() {
                let f0 = inc[i].0;
                let f1 = inc[j].0;
                if f0 != f1 {
                    face_adj[f0].push(f1);
                    face_adj[f1].push(f0);
                }
            }
        }
    }
    let mut visited_faces = vec![false; faces.len()];
    let mut components = Vec::new();
    for start in 0..faces.len() {
        if visited_faces[start] {
            continue;
        }
        visited_faces[start] = true;
        let mut comp_faces = Vec::new();
        let mut queue = VecDeque::from([start]);
        while let Some(f) = queue.pop_front() {
            comp_faces.push(f);
            for &nbr in &face_adj[f] {
                if !visited_faces[nbr] {
                    visited_faces[nbr] = true;
                    queue.push_back(nbr);
                }
            }
        }
        components.push(comp_faces);
    }
    components
}

fn diagnose_welded(vertices: &[Vec3], faces: &[[usize; 3]]) -> MeshDiagnostics {
    let mut degenerate_triangles = 0usize;
    let mut duplicate_triangles = 0usize;
    let mut seen: BTreeSet<[usize; 3]> = BTreeSet::new();
    let mut valid_faces: Vec<[usize; 3]> = Vec::with_capacity(faces.len());

    for &face in faces {
        if face[0] == face[1] || face[1] == face[2] || face[2] == face[0] {
            degenerate_triangles += 1;
            continue;
        }
        let c = tri_cross(vertices[face[0]], vertices[face[1]], vertices[face[2]]);
        if dot(c, c) <= MIN_CROSS_SQ {
            degenerate_triangles += 1;
            continue;
        }
        if !seen.insert(canonical_tri_key(face)) {
            duplicate_triangles += 1;
            continue;
        }
        valid_faces.push(face);
    }

    let edge_map = build_edge_map(&valid_faces);
    let mut boundary_edges = 0usize;
    let mut non_manifold_edges = 0usize;
    let mut inconsistent_edges = 0usize;
    let mut boundary_adj: BTreeMap<usize, Vec<usize>> = BTreeMap::new();

    for (&(u, v), inc) in &edge_map {
        match inc.len() {
            1 => {
                boundary_edges += 1;
                boundary_adj.entry(u).or_default().push(v);
                boundary_adj.entry(v).or_default().push(u);
            }
            2 => {
                if inc[0].1 == inc[1].1 {
                    inconsistent_edges += 1;
                }
            }
            _ => {
                non_manifold_edges += 1;
            }
        }
    }

    // Count connected components in the boundary edge graph.
    let mut open_loops = 0usize;
    let mut visited_bv: BTreeSet<usize> = BTreeSet::new();
    let boundary_verts: Vec<usize> = boundary_adj.keys().copied().collect();
    for start in boundary_verts {
        if !visited_bv.insert(start) {
            continue;
        }
        open_loops += 1;
        let mut queue = VecDeque::from([start]);
        while let Some(v) = queue.pop_front() {
            if let Some(neighbors) = boundary_adj.get(&v) {
                for &n in neighbors {
                    if visited_bv.insert(n) {
                        queue.push_back(n);
                    }
                }
            }
        }
    }

    // Count face components and closed inverted shells.
    let component_faces = face_components(&valid_faces);
    let components = component_faces.len();
    let mut inverted_components = 0usize;
    for comp_faces in &component_faces {
        if is_closed_manifold_component(comp_faces, &valid_faces, &edge_map) {
            let vol = component_signed_volume(vertices, comp_faces, &valid_faces);
            if vol < -1e-9 {
                inverted_components += 1;
            }
        }
    }

    MeshDiagnostics {
        triangles: faces.len(),
        degenerate_triangles,
        duplicate_triangles,
        boundary_edges,
        non_manifold_edges,
        inconsistent_edges,
        open_loops,
        components,
        inverted_components,
    }
}

fn is_closed_manifold_component(
    comp_faces: &[usize],
    faces: &[[usize; 3]],
    edge_map: &EdgeMap,
) -> bool {
    for &f in comp_faces {
        let [a, b, c] = faces[f];
        for (u, v) in [(a, b), (b, c), (c, a)] {
            let (edge, _) = ordered_edge(u, v);
            let Some(inc) = edge_map.get(&edge) else {
                return false;
            };
            if inc.len() != 2 || inc[0].1 == inc[1].1 {
                return false;
            }
        }
    }
    true
}

fn orient_components_consistently(faces: &mut [[usize; 3]], flipped_flags: &mut [bool]) {
    let edge_map = build_edge_map(faces);
    let mut manifold_adj: Vec<Vec<(usize, bool)>> = vec![Vec::new(); faces.len()];

    for inc in edge_map.values() {
        if inc.len() == 2 && inc[0].0 != inc[1].0 {
            let (f0, dir0, _, _) = inc[0];
            let (f1, dir1, _, _) = inc[1];
            let must_flip_relative = dir0 == dir1;
            manifold_adj[f0].push((f1, must_flip_relative));
            manifold_adj[f1].push((f0, must_flip_relative));
        }
    }
    for neighbors in &mut manifold_adj {
        neighbors.sort_unstable();
    }

    let mut visited = vec![false; faces.len()];
    for start in 0..faces.len() {
        if visited[start] {
            continue;
        }
        visited[start] = true;
        let mut queue = VecDeque::from([start]);
        while let Some(cur) = queue.pop_front() {
            for &(nbr, rel_same_dir) in &manifold_adj[cur] {
                if visited[nbr] {
                    continue;
                }
                visited[nbr] = true;
                // Opposite orientation holds iff flipped[cur] ^ flipped[nbr] == rel_same_dir.
                flipped_flags[nbr] = flipped_flags[cur] ^ rel_same_dir;
                queue.push_back(nbr);
            }
        }
    }

    for (face, &flip) in faces.iter_mut().zip(flipped_flags.iter()) {
        if flip {
            face.swap(1, 2);
        }
    }
}

fn fill_boundary_holes(
    vertices: &[Vec3],
    faces: &[[usize; 3]],
    seen_tri_keys: &mut BTreeSet<[usize; 3]>,
) -> (Vec<[usize; 3]>, usize) {
    let edge_map = build_edge_map(faces);
    // For a boundary half-edge `u -> v` on an existing face, the hole cap requires `v -> u`.
    let mut cap_adj: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for inc in edge_map.values() {
        if inc.len() == 1 {
            let (_, _, u, v) = inc[0];
            cap_adj.entry(v).or_default().push(u);
        }
    }
    for nexts in cap_adj.values_mut() {
        nexts.sort_unstable();
    }

    let mut loops: Vec<Vec<usize>> = Vec::new();
    while let Some((&start, _)) = cap_adj.iter().find(|(_, nexts)| !nexts.is_empty()) {
        let mut path = vec![start];
        let mut pos_in_path: BTreeMap<usize, usize> = BTreeMap::from([(start, 0)]);

        loop {
            let cur = *path.last().unwrap();
            let next_opt = cap_adj
                .get_mut(&cur)
                .and_then(|nexts| (!nexts.is_empty()).then(|| nexts.remove(0)));
            let Some(next) = next_opt else {
                // Dead-end open spur: step back cleanly if possible.
                if path.len() <= 1 {
                    break;
                }
                let removed = path.pop().unwrap();
                pos_in_path.remove(&removed);
                continue;
            };

            if let Some(&cycle_start_idx) = pos_in_path.get(&next) {
                let cycle = path[cycle_start_idx..].to_vec();
                for &v in &path[(cycle_start_idx + 1)..] {
                    pos_in_path.remove(&v);
                }
                path.truncate(cycle_start_idx + 1);
                if cycle.len() >= 3 {
                    loops.push(cycle);
                }
                // Continue from `next` if this vertex still has unused outgoing boundary edges.
                if cap_adj.get(&next).is_none_or(Vec::is_empty) && path.len() <= 1 {
                    break;
                }
            } else {
                pos_in_path.insert(next, path.len());
                path.push(next);
            }
        }
    }

    // Group coplanar loops so an outer loop and its inner hole loops become one
    // annular cap instead of overlapping disks. Any group that cannot be bridged
    // safely falls back to capping each loop on its own.
    let valid: Vec<&Vec<usize>> = loops
        .iter()
        .filter(|cycle| cycle.len() >= 3 && cycle.len() <= MAX_HOLE_LOOP_VERTS)
        .collect();
    let mut groups: Vec<Vec<Vec<usize>>> = Vec::new();
    let mut used = vec![false; valid.len()];
    for i in 0..valid.len() {
        if used[i] {
            continue;
        }
        used[i] = true;
        let info_i = loop_plane(vertices, valid[i]);
        let mut group = vec![valid[i].clone()];
        if let Some(info_i) = info_i {
            for j in (i + 1)..valid.len() {
                if used[j] {
                    continue;
                }
                let Some(info_j) = loop_plane(vertices, valid[j]) else {
                    continue;
                };
                let parallel = dot(info_i.normal, info_j.normal).abs() >= 0.9999;
                let coplanar = valid[j].iter().all(|&index| {
                    dot(sub(vertices[index], info_i.origin), info_i.normal).abs() <= 1e-3
                });
                if parallel && coplanar {
                    used[j] = true;
                    group.push(valid[j].clone());
                }
            }
        }
        groups.push(group);
    }

    let mut added_tris = Vec::new();
    let mut holes_filled = 0usize;
    for group in groups {
        let candidates = if group.len() > 1 {
            match triangulate_planar_hole_group(vertices, &group) {
                Some(tris) => tris,
                None => group
                    .iter()
                    .flat_map(|cycle| triangulate_hole_loop(vertices, cycle))
                    .collect(),
            }
        } else {
            triangulate_hole_loop(vertices, &group[0])
        };
        let mut loop_added = 0usize;
        for tri in candidates {
            if tri[0] == tri[1] || tri[1] == tri[2] || tri[2] == tri[0] {
                continue;
            }
            let c = tri_cross(vertices[tri[0]], vertices[tri[1]], vertices[tri[2]]);
            if dot(c, c) <= MIN_CROSS_SQ {
                continue;
            }
            let key = canonical_tri_key(tri);
            if seen_tri_keys.insert(key) {
                added_tris.push(tri);
                loop_added += 1;
            }
        }
        if loop_added > 0 {
            holes_filled += group.len();
        }
    }

    (added_tris, holes_filled)
}

struct LoopPlane {
    normal: Vec3,
    origin: Vec3,
}

fn sub(a: Vec3, b: Vec3) -> Vec3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn loop_plane(vertices: &[Vec3], cycle: &[usize]) -> Option<LoopPlane> {
    let mut newell = [0.0f64; 3];
    for i in 0..cycle.len() {
        let p = vertices[cycle[i]];
        let q = vertices[cycle[(i + 1) % cycle.len()]];
        newell[0] += (p[1] - q[1]) * (p[2] + q[2]);
        newell[1] += (p[2] - q[2]) * (p[0] + q[0]);
        newell[2] += (p[0] - q[0]) * (p[1] + q[1]);
    }
    let length = dot(newell, newell).sqrt();
    if length <= 1e-12 {
        return None;
    }
    Some(LoopPlane {
        normal: [newell[0] / length, newell[1] / length, newell[2] / length],
        origin: vertices[cycle[0]],
    })
}

fn triangulate_planar_hole_group(
    vertices: &[Vec3],
    cycles: &[Vec<usize>],
) -> Option<Vec<[usize; 3]>> {
    // Use the largest loop normal as the plane frame. Its projected signed area is
    // positive; outer loops are positive and hole loops are negative.
    let mut best: Option<(f64, LoopPlane)> = None;
    for cycle in cycles {
        let plane = loop_plane(vertices, cycle)?;
        let mut newell = [0.0f64; 3];
        for i in 0..cycle.len() {
            let p = vertices[cycle[i]];
            let q = vertices[cycle[(i + 1) % cycle.len()]];
            newell[0] += (p[1] - q[1]) * (p[2] + q[2]);
            newell[1] += (p[2] - q[2]) * (p[0] + q[0]);
            newell[2] += (p[0] - q[0]) * (p[1] + q[1]);
        }
        let area = dot(newell, newell).sqrt();
        if best.as_ref().is_none_or(|(top, _)| area > *top) {
            best = Some((area, plane));
        }
    }
    let (_, plane) = best?;
    let n = plane.normal;
    let ref_axis = if n[0].abs() < 0.8 {
        [1.0, 0.0, 0.0]
    } else {
        [0.0, 1.0, 0.0]
    };
    let u_raw = cross(ref_axis, n);
    let u_len = dot(u_raw, u_raw).sqrt();
    if u_len <= 1e-12 {
        return None;
    }
    let u_axis = [u_raw[0] / u_len, u_raw[1] / u_len, u_raw[2] / u_len];
    let v_axis = cross(n, u_axis);

    let mut projected: Vec<Vec<(usize, [f64; 2])>> = Vec::new();
    let mut areas: Vec<f64> = Vec::new();
    for cycle in cycles {
        let entries: Vec<(usize, [f64; 2])> = cycle
            .iter()
            .map(|&index| {
                let p = vertices[index];
                (index, [dot(p, u_axis), dot(p, v_axis)])
            })
            .collect();
        let area = signed_area_2d(&entries);
        if area.abs() <= 1e-10 {
            return None;
        }
        projected.push(entries);
        areas.push(area);
    }

    let outers: Vec<usize> = (0..projected.len()).filter(|&i| areas[i] > 0.0).collect();
    if outers.is_empty() {
        return None;
    }
    let hole_indices: Vec<usize> = (0..projected.len()).filter(|&i| areas[i] < 0.0).collect();
    let mut assigned: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for &hole in &hole_indices {
        let point = projected[hole][0].1;
        let mut owner: Option<(f64, usize)> = None;
        for &outer in &outers {
            if point_in_polygon_2d(point, &projected[outer]) {
                let area = areas[outer];
                if owner.is_none_or(|(best_area, _)| area < best_area) {
                    owner = Some((area, outer));
                }
            }
        }
        let (_, outer) = owner?;
        assigned.entry(outer).or_default().push(hole);
    }

    let mut result = Vec::new();
    for &outer in &outers {
        let holes = assigned.remove(&outer).unwrap_or_default();
        if holes.is_empty() {
            let cycle: Vec<usize> = projected[outer].iter().map(|e| e.0).collect();
            let pts: Vec<[f64; 2]> = projected[outer].iter().map(|e| e.1).collect();
            let tris = ear_clip_polygon(&cycle, &pts, vertices)?;
            result.extend(tris);
            continue;
        }
        let outer_entries = projected[outer].clone();
        let mut polygon = outer_entries.clone();
        for &hole in &holes {
            let hole_entries = &projected[hole];
            let bridge = find_bridge(
                &polygon,
                hole_entries,
                hole,
                &outer_entries,
                &projected,
                &holes,
            )?;
            let (poly_pos, hole_pos) = bridge;
            let anchor = polygon[poly_pos];
            let start = hole_entries[hole_pos];
            let mut merged = Vec::with_capacity(polygon.len() + hole_entries.len() + 2);
            merged.extend_from_slice(&polygon[..=poly_pos]);
            for offset in 0..hole_entries.len() {
                merged.push(hole_entries[(hole_pos + offset) % hole_entries.len()]);
            }
            merged.push(start);
            merged.push(anchor);
            merged.extend_from_slice(&polygon[poly_pos + 1..]);
            polygon = merged;
        }
        let cycle: Vec<usize> = polygon.iter().map(|e| e.0).collect();
        let pts: Vec<[f64; 2]> = polygon.iter().map(|e| e.1).collect();
        let tris = ear_clip_polygon(&cycle, &pts, vertices)?;
        result.extend(tris);
    }
    Some(result)
}

fn signed_area_2d(entries: &[(usize, [f64; 2])]) -> f64 {
    let mut area = 0.0;
    for i in 0..entries.len() {
        let a = entries[i].1;
        let b = entries[(i + 1) % entries.len()].1;
        area += a[0] * b[1] - b[0] * a[1];
    }
    area * 0.5
}

fn point_in_polygon_2d(point: [f64; 2], entries: &[(usize, [f64; 2])]) -> bool {
    let mut inside = false;
    let n = entries.len();
    for i in 0..n {
        let a = entries[i].1;
        let b = entries[(i + 1) % n].1;
        if (a[1] > point[1]) != (b[1] > point[1]) {
            let x = a[0] + (point[1] - a[1]) * (b[0] - a[0]) / (b[1] - a[1]);
            if point[0] < x {
                inside = !inside;
            }
        }
    }
    inside
}

fn find_bridge(
    polygon: &[(usize, [f64; 2])],
    hole: &[(usize, [f64; 2])],
    hole_id: usize,
    outer: &[(usize, [f64; 2])],
    all_loops: &[Vec<(usize, [f64; 2])>],
    hole_ids: &[usize],
) -> Option<(usize, usize)> {
    let mut candidates: Vec<(f64, usize, usize)> = Vec::with_capacity(polygon.len() * hole.len());
    for (p, p_entry) in polygon.iter().enumerate() {
        for (h, h_entry) in hole.iter().enumerate() {
            let pv = p_entry.1;
            let hv = h_entry.1;
            let dx = pv[0] - hv[0];
            let dy = pv[1] - hv[1];
            candidates.push((dx * dx + dy * dy, p, h));
        }
    }
    candidates.sort_by(|a, b| a.0.total_cmp(&b.0));
    for (_, p, h) in candidates {
        let p_entry = polygon[p];
        let h_entry = hole[h];
        if !bridge_is_clear(
            p_entry, h_entry, hole_id, polygon, outer, all_loops, hole_ids,
        ) {
            continue;
        }
        return Some((p, h));
    }
    None
}

fn bridge_is_clear(
    p_entry: (usize, [f64; 2]),
    h_entry: (usize, [f64; 2]),
    hole_id: usize,
    polygon: &[(usize, [f64; 2])],
    outer: &[(usize, [f64; 2])],
    all_loops: &[Vec<(usize, [f64; 2])>],
    hole_ids: &[usize],
) -> bool {
    let a = p_entry.1;
    let b = h_entry.1;
    let midpoint = [(a[0] + b[0]) * 0.5, (a[1] + b[1]) * 0.5];
    if !point_in_polygon_2d(midpoint, outer) {
        return false;
    }
    for &other_hole in hole_ids {
        if other_hole != hole_id && point_in_polygon_2d(midpoint, &all_loops[other_hole]) {
            return false;
        }
    }
    let mut clear = true;
    for i in 0..polygon.len() {
        let c_entry = polygon[i];
        let d_entry = polygon[(i + 1) % polygon.len()];
        if c_entry.0 == h_entry.0
            || d_entry.0 == h_entry.0
            || c_entry.0 == p_entry.0
            || d_entry.0 == p_entry.0
        {
            continue;
        }
        if segments_intersect(a, b, c_entry.1, d_entry.1) {
            clear = false;
            break;
        }
    }
    if !clear {
        return false;
    }
    for &other_hole in hole_ids {
        let entries = &all_loops[other_hole];
        for i in 0..entries.len() {
            let c_entry = entries[i];
            let d_entry = entries[(i + 1) % entries.len()];
            if c_entry.0 == h_entry.0
                || d_entry.0 == h_entry.0
                || c_entry.0 == p_entry.0
                || d_entry.0 == p_entry.0
            {
                continue;
            }
            if segments_intersect(a, b, c_entry.1, d_entry.1) {
                return false;
            }
        }
    }
    true
}

fn orient_2d(a: [f64; 2], b: [f64; 2], c: [f64; 2]) -> f64 {
    (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0])
}

fn point_on_segment_2d(p: [f64; 2], a: [f64; 2], b: [f64; 2]) -> bool {
    let eps = 1e-9;
    p[0] >= a[0].min(b[0]) - eps
        && p[0] <= a[0].max(b[0]) + eps
        && p[1] >= a[1].min(b[1]) - eps
        && p[1] <= a[1].max(b[1]) + eps
}

fn segments_intersect(a: [f64; 2], b: [f64; 2], c: [f64; 2], d: [f64; 2]) -> bool {
    let eps = 1e-9;
    let o1 = orient_2d(a, b, c);
    let o2 = orient_2d(a, b, d);
    let o3 = orient_2d(c, d, a);
    let o4 = orient_2d(c, d, b);
    if ((o1 > eps && o2 < -eps) || (o1 < -eps && o2 > eps))
        && ((o3 > eps && o4 < -eps) || (o3 < -eps && o4 > eps))
    {
        return true;
    }
    if o1.abs() <= eps && point_on_segment_2d(c, a, b) {
        return true;
    }
    if o2.abs() <= eps && point_on_segment_2d(d, a, b) {
        return true;
    }
    if o3.abs() <= eps && point_on_segment_2d(a, c, d) {
        return true;
    }
    if o4.abs() <= eps && point_on_segment_2d(b, c, d) {
        return true;
    }
    false
}

fn triangulate_hole_loop(vertices: &[Vec3], cycle: &[usize]) -> Vec<[usize; 3]> {
    let k = cycle.len();
    if k < 3 {
        return Vec::new();
    }
    if k == 3 {
        return vec![[cycle[0], cycle[1], cycle[2]]];
    }

    // Newell average normal for the loop. Ear clipping also covers quads and picks the
    // shortest valid diagonal, including on concave loops.
    let mut newell = [0.0f64; 3];
    for i in 0..k {
        let p = vertices[cycle[i]];
        let q = vertices[cycle[(i + 1) % k]];
        newell[0] += (p[1] - q[1]) * (p[2] + q[2]);
        newell[1] += (p[2] - q[2]) * (p[0] + q[0]);
        newell[2] += (p[0] - q[0]) * (p[1] + q[1]);
    }
    let norm_len = dot(newell, newell).sqrt();
    if norm_len <= 1e-12 {
        return Vec::new();
    }
    let n = [
        newell[0] / norm_len,
        newell[1] / norm_len,
        newell[2] / norm_len,
    ];
    let ref_axis = if n[0].abs() < 0.8 {
        [1.0, 0.0, 0.0]
    } else {
        [0.0, 1.0, 0.0]
    };
    let u_raw = cross(ref_axis, n);
    let u_len = dot(u_raw, u_raw).sqrt();
    if u_len <= 1e-12 {
        return Vec::new();
    }
    let u_axis = [u_raw[0] / u_len, u_raw[1] / u_len, u_raw[2] / u_len];
    let v_axis = cross(n, u_axis);
    let pts: Vec<[f64; 2]> = cycle
        .iter()
        .map(|&idx| {
            let p = vertices[idx];
            [dot(p, u_axis), dot(p, v_axis)]
        })
        .collect();
    if let Some(tris) = ear_clip_polygon(cycle, &pts, vertices) {
        return tris;
    }
    // Ear clipping declined this loop. Only fan a convex loop, where a fan cannot add
    // overlapping or outside-facing caps; otherwise leave the hole open so diagnostics
    // report it instead of emitting bad geometry.
    if !is_convex_2d(&pts) {
        return Vec::new();
    }
    let mut out = Vec::with_capacity(k - 2);
    for i in 1..(k - 1) {
        out.push([cycle[0], cycle[i], cycle[i + 1]]);
    }
    out
}

fn is_convex_2d(pts: &[[f64; 2]]) -> bool {
    let k = pts.len();
    if k < 3 {
        return false;
    }
    let mut sign = 0.0f64;
    for i in 0..k {
        let a = pts[i];
        let b = pts[(i + 1) % k];
        let c = pts[(i + 2) % k];
        let cross = (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0]);
        if cross.abs() <= 1e-12 {
            continue;
        }
        if sign == 0.0 {
            sign = cross;
        } else if sign * cross < 0.0 {
            return false;
        }
    }
    sign != 0.0
}

fn ear_clip_polygon(
    cycle: &[usize],
    pts: &[[f64; 2]],
    vertices: &[Vec3],
) -> Option<Vec<[usize; 3]>> {
    let k = cycle.len();
    let mut area2 = 0.0;
    for i in 0..k {
        let a = pts[i];
        let b = pts[(i + 1) % k];
        area2 += a[0] * b[1] - b[0] * a[1];
    }
    if area2.abs() <= 1e-12 {
        return None;
    }
    let orient_sign = if area2 > 0.0 { 1.0 } else { -1.0 };

    let mut active: Vec<usize> = (0..k).collect();
    let mut result = Vec::with_capacity(k - 2);

    while active.len() > 3 {
        let m = active.len();
        let mut best: Option<(f64, usize)> = None;
        for pos in 0..m {
            let prev = active[(pos + m - 1) % m];
            let curr = active[pos];
            let next = active[(pos + 1) % m];

            let a = pts[prev];
            let b = pts[curr];
            let c = pts[next];
            let cross2 =
                ((b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0])) * orient_sign;
            if cross2 <= 1e-12 {
                continue;
            }

            let same_point = |p: [f64; 2], q: [f64; 2]| {
                (p[0] - q[0]).abs() <= 1e-9 && (p[1] - q[1]).abs() <= 1e-9
            };
            let mut contains_other = false;
            for &other in &active {
                if other == prev || other == curr || other == next {
                    continue;
                }
                let p = pts[other];
                if same_point(p, a) || same_point(p, b) || same_point(p, c) {
                    continue;
                }
                if point_in_tri_2d(p, a, b, c, orient_sign) {
                    contains_other = true;
                    break;
                }
            }
            if contains_other {
                continue;
            }

            let diag_sq = dist_sq(vertices[cycle[prev]], vertices[cycle[next]]);
            if best.is_none_or(|(best_d, _)| diag_sq < best_d - 1e-12) {
                best = Some((diag_sq, pos));
            }
        }

        let (_, pos) = best?;
        let prev = active[(pos + m - 1) % m];
        let curr = active[pos];
        let next = active[(pos + 1) % m];
        result.push([cycle[prev], cycle[curr], cycle[next]]);
        active.remove(pos);
    }

    if active.len() == 3 {
        result.push([cycle[active[0]], cycle[active[1]], cycle[active[2]]]);
    }
    Some(result)
}

fn point_in_tri_2d(p: [f64; 2], a: [f64; 2], b: [f64; 2], c: [f64; 2], orient_sign: f64) -> bool {
    let e0 = ((b[0] - a[0]) * (p[1] - a[1]) - (b[1] - a[1]) * (p[0] - a[0])) * orient_sign;
    let e1 = ((c[0] - b[0]) * (p[1] - b[1]) - (c[1] - b[1]) * (p[0] - b[0])) * orient_sign;
    let e2 = ((a[0] - c[0]) * (p[1] - c[1]) - (a[1] - c[1]) * (p[0] - c[0])) * orient_sign;
    e0 >= -1e-10 && e1 >= -1e-10 && e2 >= -1e-10
}

fn orient_closed_shells_outward(
    vertices: &[Vec3],
    faces: &mut [[usize; 3]],
    original_count: usize,
    flipped_original: &mut [bool],
) {
    let edge_map = build_edge_map(faces);
    let mut adj: Vec<Vec<usize>> = vec![Vec::new(); faces.len()];
    for inc in edge_map.values() {
        for i in 0..inc.len() {
            for j in (i + 1)..inc.len() {
                let f0 = inc[i].0;
                let f1 = inc[j].0;
                if f0 != f1 {
                    adj[f0].push(f1);
                    adj[f1].push(f0);
                }
            }
        }
    }

    let mut visited = vec![false; faces.len()];
    for start in 0..faces.len() {
        if visited[start] {
            continue;
        }
        visited[start] = true;
        let mut comp = Vec::new();
        let mut queue = VecDeque::from([start]);
        while let Some(f) = queue.pop_front() {
            comp.push(f);
            for &nbr in &adj[f] {
                if !visited[nbr] {
                    visited[nbr] = true;
                    queue.push_back(nbr);
                }
            }
        }

        if is_closed_manifold_component(&comp, faces, &edge_map) {
            let vol = component_signed_volume(vertices, &comp, faces);
            if vol < -1e-9 {
                for &f in &comp {
                    faces[f].swap(1, 2);
                    if f < original_count {
                        flipped_original[f] = !flipped_original[f];
                    }
                }
            }
        }
    }
}

fn component_signed_volume(vertices: &[Vec3], comp_faces: &[usize], faces: &[[usize; 3]]) -> f64 {
    let mut sum = 0.0;
    for &f in comp_faces {
        let [ia, ib, ic] = faces[f];
        sum += dot(vertices[ia], cross(vertices[ib], vertices[ic]));
    }
    sum / 6.0
}

fn cross(a: Vec3, b: Vec3) -> Vec3 {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn tri_cross(a: Vec3, b: Vec3, c: Vec3) -> Vec3 {
    cross(
        [b[0] - a[0], b[1] - a[1], b[2] - a[2]],
        [c[0] - a[0], c[1] - a[1], c[2] - a[2]],
    )
}

fn dot(a: Vec3, b: Vec3) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn dist_sq(a: Vec3, b: Vec3) -> f64 {
    (a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::slicer;

    fn unit_cube_tris(size: f64) -> Vec<Tri> {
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
        // Outward-facing CCW quads
        let quads = [
            [0, 3, 2, 1], // bottom (-Z)
            [4, 5, 6, 7], // top (+Z)
            [0, 1, 5, 4], // front (-Y)
            [1, 2, 6, 5], // right (+X)
            [2, 3, 7, 6], // back (+Y)
            [3, 0, 4, 7], // left (-X)
        ];
        let mut tris = Vec::new();
        for q in quads {
            tris.push([p[q[0]], p[q[1]], p[q[2]]]);
            tris.push([p[q[0]], p[q[2]], p[q[3]]]);
        }
        tris
    }

    #[test]
    fn clean_cube_is_manifold_and_noop() {
        let mesh = Mesh::new(unit_cube_tris(20.0)).unwrap();
        let diag = diagnose(&mesh);
        assert!(diag.is_manifold());
        assert!(!diag.needs_repair());
        assert_eq!(diag.summary(), "Watertight manifold");

        let (repaired, report) = repair(&mesh);
        assert!(!report.changed());
        assert_eq!(repaired.triangles, mesh.triangles);
    }

    #[test]
    fn removes_degenerate_and_duplicate_triangles() {
        let mut tris = unit_cube_tris(20.0);
        // Duplicate face and zero-area collinear triangle
        tris.push(tris[0]);
        tris.push([[0.0, 0.0, 0.0], [10.0, 0.0, 0.0], [5.0, 0.0, 0.0]]);
        let mesh = Mesh::new(tris).unwrap();
        let diag = diagnose(&mesh);
        assert_eq!(diag.degenerate_triangles, 1);
        assert_eq!(diag.duplicate_triangles, 1);
        assert!(diag.needs_repair());

        let (repaired, report) = repair(&mesh);
        assert_eq!(report.removed_degenerate, 1);
        assert_eq!(report.removed_duplicates, 1);
        assert!(report.after.is_manifold());
        assert_eq!(repaired.triangles.len(), 12);
    }

    #[test]
    fn fixes_flipped_face_and_inside_out_shell() {
        let mut tris = unit_cube_tris(20.0);
        // Flip every triangle inside-out, plus extra mismatch on face 0
        for t in &mut tris {
            t.swap(1, 2);
        }
        tris[0].swap(1, 2);
        let mesh = Mesh::new(tris).unwrap();
        let diag = diagnose(&mesh);
        assert!(diag.inconsistent_edges > 0);

        let (repaired, report) = repair(&mesh);
        assert!(report.changed());
        assert!(report.flipped_triangles > 0);
        assert!(report.after.is_manifold());
        assert_eq!(report.after.inverted_components, 0);

        // Signed volume must now be positive (20^3 = 8000)
        let vol: f64 = repaired
            .triangles
            .iter()
            .map(|t| dot(t[0], cross(t[1], t[2])))
            .sum::<f64>()
            / 6.0;
        assert!((vol - 8000.0).abs() < 1e-6, "volume={vol}");
    }

    #[test]
    fn fills_missing_quad_and_polygon_hole() {
        // Remove the 2 triangles forming the top (+Z) face of the cube (4-vertex quad hole)
        let mut tris = unit_cube_tris(20.0);
        tris.remove(2);
        tris.remove(2);
        let mesh = Mesh::new(tris).unwrap();
        let before = diagnose(&mesh);
        assert_eq!(before.boundary_edges, 4);
        assert_eq!(before.open_loops, 1);

        let (repaired, report) = repair(&mesh);
        assert_eq!(report.holes_filled, 1);
        assert_eq!(report.added_triangles, 2);
        assert_eq!(report.after.boundary_edges, 0);
        assert!(report.after.is_manifold());

        let layers = slicer::slice_mesh(&repaired, &[5.0, 10.0, 19.5]);
        assert!(layers.iter().all(|l| l.open_chains == 0));

        // Now build a 6-sided prism missing its top hexagonal cap (6-gon hole)
        let n = 6;
        let r = 12.0;
        let h = 15.0;
        let mut hex_tris = Vec::new();
        let mut bot = Vec::new();
        let mut top = Vec::new();
        for i in 0..n {
            let ang = 2.0 * std::f64::consts::PI * (i as f64) / (n as f64);
            bot.push([r * ang.cos(), r * ang.sin(), 0.0]);
            top.push([r * ang.cos(), r * ang.sin(), h]);
        }
        let center_bot = [0.0, 0.0, 0.0];
        for i in 0..n {
            let j = (i + 1) % n;
            // Bottom cap (outward -Z)
            hex_tris.push([center_bot, bot[j], bot[i]]);
            // Side quads
            hex_tris.push([bot[i], bot[j], top[j]]);
            hex_tris.push([bot[i], top[j], top[i]]);
        }
        let hex_mesh = Mesh::new(hex_tris).unwrap();
        assert_eq!(diagnose(&hex_mesh).boundary_edges, 6);

        let (hex_repaired, hex_report) = repair(&hex_mesh);
        assert_eq!(hex_report.holes_filled, 1);
        assert_eq!(hex_report.added_triangles, 4);
        assert!(hex_repaired.diagnose().is_manifold());
    }

    #[test]
    fn welds_micro_cracks() {
        let mut tris = unit_cube_tris(20.0);
        // Perturb one corner vertex by 1e-5 mm (< WELD_EPS) on just one triangle
        tris[0][0][0] += 1e-5;
        tris[0][0][1] -= 1e-5;
        let mesh = Mesh::new(tris).unwrap();
        let (repaired, report) = repair(&mesh);
        assert_eq!(report.welded_vertices, 1);
        assert!(repaired.diagnose().is_manifold());
    }

    #[test]
    fn fills_concave_polygon_hole_via_ear_clipping() {
        // L-shaped prism (6 perimeter vertices, one reflex angle) missing its top cap.
        let pts = [
            [0.0, 0.0],
            [20.0, 0.0],
            [20.0, 8.0],
            [8.0, 8.0],
            [8.0, 20.0],
            [0.0, 20.0],
        ];
        let h = 10.0;
        let mut tris = Vec::new();
        // Known-good bottom triangles (outward -Z)
        let bot: Vec<Vec3> = pts.iter().map(|&[x, y]| [x, y, 0.0]).collect();
        let top: Vec<Vec3> = pts.iter().map(|&[x, y]| [x, y, h]).collect();
        for &[i, j, k] in &[[0usize, 2, 1], [0, 3, 2], [0, 4, 3], [0, 5, 4]] {
            tris.push([bot[i], bot[j], bot[k]]);
        }
        // Side walls
        for i in 0..pts.len() {
            let j = (i + 1) % pts.len();
            tris.push([bot[i], bot[j], top[j]]);
            tris.push([bot[i], top[j], top[i]]);
        }
        let mesh = Mesh::new(tris).unwrap();
        let (repaired, report) = repair(&mesh);
        assert_eq!(report.holes_filled, 1);
        assert_eq!(report.added_triangles, 4);
        assert!(report.after.is_manifold());
        let vol: f64 = repaired
            .triangles
            .iter()
            .map(|t| dot(t[0], cross(t[1], t[2])))
            .sum::<f64>()
            / 6.0;
        // Expected area = 20*8 + 8*12 = 256 mm^2 -> volume = 2560 mm^3
        assert!((vol - 2560.0).abs() < 1e-6, "volume={vol}");
    }

    #[test]
    fn all_degenerate_mesh_reports_no_applied_repair() {
        let mesh = Mesh::new(vec![
            [[0.0, 0.0, 0.0], [10.0, 10.0, 10.0], [5.0, 5.0, 5.0]],
            [[0.0, 0.0, 0.0], [10.0, 0.0, 10.0], [5.0, 0.0, 5.0]],
        ])
        .unwrap();
        let (repaired, report) = repair(&mesh);
        assert!(!report.changed());
        assert_eq!(repaired.triangles, mesh.triangles);
        assert_eq!(report.after.degenerate_triangles, 2);
    }

    #[test]
    fn fills_concave_quad_hole_with_an_inside_diagonal() {
        // Arrow-head prism: one reflex corner on the missing top cap.
        let pts = [[0.0, 0.0], [20.0, 0.0], [8.0, 8.0], [0.0, 20.0]];
        let h = 10.0;
        let bot: Vec<Vec3> = pts.iter().map(|&[x, y]| [x, y, 0.0]).collect();
        let top: Vec<Vec3> = pts.iter().map(|&[x, y]| [x, y, h]).collect();
        let mut tris = Vec::new();
        for &[i, j, k] in &[[0usize, 2, 1], [0, 3, 2]] {
            tris.push([bot[i], bot[j], bot[k]]);
        }
        for i in 0..pts.len() {
            let j = (i + 1) % pts.len();
            tris.push([bot[i], bot[j], top[j]]);
            tris.push([bot[i], top[j], top[i]]);
        }
        let mesh = Mesh::new(tris).unwrap();
        let (repaired, report) = repair(&mesh);
        assert_eq!(report.holes_filled, 1);
        assert!(report.after.is_manifold());
        let vol: f64 = repaired
            .triangles
            .iter()
            .map(|t| dot(t[0], cross(t[1], t[2])))
            .sum::<f64>()
            / 6.0;
        // Area = 20*20/2 - (12*12/2 at the notch? no: triangle (0,0)-(20,0)-(8,8)
        // plus (0,0)-(8,8)-(0,20)) = 80 + 80 = 160 mm^2, so volume = 1600 mm^3.
        assert!((vol - 1600.0).abs() < 1e-6, "volume={vol}");
    }

    #[test]
    fn repair_is_deterministic() {
        let mut tris = unit_cube_tris(20.0);
        tris.remove(2);
        tris.remove(2);
        tris[0].swap(1, 2);
        let mesh = Mesh::new(tris).unwrap();
        let (a, ra) = repair(&mesh);
        let (b, rb) = repair(&mesh);
        assert_eq!(a.triangles, b.triangles);
        assert_eq!(ra, rb);
    }

    #[test]
    fn split_components_separates_disjoint_shells_in_input_order() {
        let mut tris = unit_cube_tris(10.0);
        let second_start = tris.len();
        let mut offset = unit_cube_tris(15.0);
        for tri in &mut offset {
            for vertex in tri {
                vertex[0] += 40.0;
            }
        }
        tris.extend(offset.clone());
        let mesh = Mesh::new(tris).unwrap();
        assert_eq!(diagnose(&mesh).components, 2);

        let indexed = split_components_indexed(&mesh);
        assert_eq!(indexed.len(), 2);
        assert_eq!(
            indexed[0].1,
            (0..second_start).collect::<Vec<_>>(),
            "first piece maps to the first shell's triangles"
        );
        assert_eq!(
            indexed[1].1,
            (second_start..mesh.triangles.len()).collect::<Vec<_>>(),
            "second piece maps to the second shell's triangles"
        );
        for (part, sources) in &indexed {
            let expected: Vec<_> = sources.iter().map(|&index| mesh.triangles[index]).collect();
            assert_eq!(part.triangles, expected);
        }

        let parts = split_components(&mesh);
        assert_eq!(parts.len(), 2);
        assert_eq!(parts[0].triangles.len(), 12);
        assert_eq!(parts[1].triangles.len(), 12);
        assert_eq!(parts[0].triangles, mesh.triangles[..second_start]);
        assert_eq!(parts[1].triangles, offset);
        let (min0, max0) = parts[0].bounds();
        let (min1, _) = parts[1].bounds();
        assert!(min0[0].abs() < 1e-9);
        assert!((max0[0] - 10.0).abs() < 1e-9);
        assert!((min1[0] - 40.0).abs() < 1e-9);
        assert!(parts.iter().all(|part| part.diagnose().is_manifold()));
        assert!(parts.iter().all(|part| part.diagnose().components == 1));

        let again = split_components(&mesh);
        assert_eq!(parts.len(), again.len());
        for (a, b) in parts.iter().zip(&again) {
            assert_eq!(a.triangles, b.triangles);
        }
    }

    #[test]
    fn split_components_keeps_a_single_shell_whole() {
        let mesh = Mesh::new(unit_cube_tris(20.0)).unwrap();
        let parts = split_components(&mesh);
        assert_eq!(parts.len(), 1);
        assert_eq!(parts[0].triangles, mesh.triangles);
    }
}
