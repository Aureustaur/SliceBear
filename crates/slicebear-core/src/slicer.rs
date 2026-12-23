//! Fixed-height slicing: intersect the triangle soup with horizontal planes and
//! stitch the resulting segments into closed contours.

use std::collections::HashMap;

use crate::geom::{clean_contour, distance, normalize_nonzero, Contour, Point, Shape, SNAP};
use crate::mesh::{Mesh, Tri};

/// One sliced layer, already normalized into outer rings plus holes.
#[derive(Debug, Clone)]
pub struct RawLayer {
    pub z: f64,
    pub shapes: Vec<Shape>,
    /// Contours that could not be closed because the mesh is not watertight at this plane.
    pub open_chains: usize,
}

/// Slice the mesh at every requested plane (in parallel across CPU cores, preserving
/// exact plane order for deterministic output). When `planes` is sorted ascending,
/// triangles are pre-bucketed by their Z interval so each plane only tests triangles
/// that actually cross it.
pub fn slice_mesh(mesh: &Mesh, planes: &[f64]) -> Vec<RawLayer> {
    if planes.len() > 1 && planes.windows(2).all(|w| w[0] <= w[1]) {
        let mut buckets: Vec<Vec<usize>> = vec![Vec::new(); planes.len()];
        for (tri_idx, tri) in mesh.triangles.iter().enumerate() {
            let z_min = tri[0][2].min(tri[1][2]).min(tri[2][2]);
            let z_max = tri[0][2].max(tri[1][2]).max(tri[2][2]);
            if !z_min.is_finite() || !z_max.is_finite() || z_min == z_max {
                continue;
            }
            // Match `plane_segments`: `tri_z >= z` is "above", so a triangle crosses
            // plane `z` iff `z_min < z <= z_max`.
            let lo = planes.partition_point(|&z| z <= z_min);
            let hi = planes.partition_point(|&z| z <= z_max);
            for bucket in &mut buckets[lo..hi] {
                bucket.push(tri_idx);
            }
        }
        return crate::geom::par_map(planes, |p, &z| {
            let segments = plane_segments_indexed(&mesh.triangles, &buckets[p], z);
            let (contours, open_chains) = chain_segments(&segments);
            RawLayer {
                z,
                shapes: normalize_nonzero(&contours),
                open_chains,
            }
        });
    }
    crate::geom::par_map(planes, |_, &z| {
        let (contours, open_chains) = layer_contours(&mesh.triangles, z);
        RawLayer {
            z,
            shapes: normalize_nonzero(&contours),
            open_chains,
        }
    })
}

/// Raw segments and stitching for a single plane.
pub fn layer_contours(triangles: &[Tri], z: f64) -> (Vec<Contour>, usize) {
    let segments = plane_segments(triangles, z);
    chain_segments(&segments)
}

/// Intersect one triangle with horizontal plane `z`. A vertex exactly on the plane is
/// classified as "above" so that every edge is crossed at most once.
fn intersect_triangle_with_plane(tri: &Tri, z: f64) -> Option<(Point, Point)> {
    let d = [tri[0][2] - z, tri[1][2] - z, tri[2][2] - z];
    let above = [d[0] >= 0.0, d[1] >= 0.0, d[2] >= 0.0];
    if above[0] == above[1] && above[1] == above[2] {
        return None;
    }
    let mut points: Vec<Point> = Vec::with_capacity(2);
    for (i, j) in [(0usize, 1usize), (1, 2), (2, 0)] {
        if above[i] == above[j] {
            continue;
        }
        let denominator = d[i] - d[j];
        if denominator.abs() < 1e-15 {
            continue;
        }
        let t = d[i] / denominator;
        points.push([
            tri[i][0] + (tri[j][0] - tri[i][0]) * t,
            tri[i][1] + (tri[j][1] - tri[i][1]) * t,
        ]);
    }
    if points.len() == 2 {
        let length =
            ((points[1][0] - points[0][0]).powi(2) + (points[1][1] - points[0][1]).powi(2)).sqrt();
        if length > SNAP {
            return Some((points[0], points[1]));
        }
    }
    None
}

fn plane_segments_indexed(triangles: &[Tri], indices: &[usize], z: f64) -> Vec<(Point, Point)> {
    let mut segments = Vec::with_capacity(indices.len());
    for &idx in indices {
        if let Some(seg) = intersect_triangle_with_plane(&triangles[idx], z) {
            segments.push(seg);
        }
    }
    segments
}

/// Intersect every triangle with the plane.
fn plane_segments(triangles: &[Tri], z: f64) -> Vec<(Point, Point)> {
    let mut segments = Vec::new();
    for tri in triangles {
        if let Some(seg) = intersect_triangle_with_plane(tri, z) {
            segments.push(seg);
        }
    }
    segments
}

fn key(p: Point) -> (i64, i64) {
    ((p[0] / SNAP).round() as i64, (p[1] / SNAP).round() as i64)
}

/// Walk the segment soup into closed rings. Starts are taken in mesh order so the
/// result is byte-for-byte reproducible.
fn chain_segments(segments: &[(Point, Point)]) -> (Vec<Contour>, usize) {
    if segments.is_empty() {
        return (Vec::new(), 0);
    }
    let mut adjacency: HashMap<(i64, i64), Vec<usize>> = HashMap::new();
    for (index, (a, b)) in segments.iter().enumerate() {
        adjacency.entry(key(*a)).or_default().push(index);
        adjacency.entry(key(*b)).or_default().push(index);
    }
    let mut used = vec![false; segments.len()];
    let mut contours = Vec::new();
    let mut open_chains: Vec<Contour> = Vec::new();

    for start in 0..segments.len() {
        if used[start] {
            continue;
        }
        used[start] = true;
        let mut contour: Contour = vec![segments[start].0, segments[start].1];
        let mut current = segments[start].1;
        let mut closed = false;

        loop {
            if key(current) == key(contour[0]) && contour.len() > 2 {
                closed = true;
                break;
            }
            let Some(candidates) = adjacency.get(&key(current)) else {
                break;
            };
            let mut next = None;
            for candidate in candidates {
                if !used[*candidate] {
                    next = Some(*candidate);
                    break;
                }
            }
            let Some(index) = next else { break };
            used[index] = true;
            let (a, b) = segments[index];
            if key(a) == key(current) {
                contour.push(b);
                current = b;
            } else {
                contour.push(a);
                current = a;
            }
        }

        if closed {
            let cleaned = clean_contour(&contour);
            if cleaned.len() >= 3 {
                contours.push(cleaned);
            }
        } else {
            open_chains.push(contour);
        }
    }

    let remaining_open = heal_open_chains(open_chains, &mut contours);
    (contours, remaining_open)
}

/// Stitch and close open contour chains caused by non-manifold STL seams, T-junctions,
/// or microscopic vertex gaps so hollow bores and walls are not dropped on affected layers.
fn heal_open_chains(mut chains: Vec<Contour>, contours: &mut Vec<Contour>) -> usize {
    if chains.is_empty() {
        return 0;
    }
    const TOLERANCES: [f64; 3] = [0.02, 0.15, 0.75];
    for &tol in &TOLERANCES {
        loop {
            // First close any single chain whose own endpoints already meet within `tol`.
            let mut i = 0;
            while i < chains.len() {
                if chains[i].len() >= 3 && distance(chains[i][0], *chains[i].last().unwrap()) <= tol
                {
                    let chain = chains.remove(i);
                    let cleaned = clean_contour(&chain);
                    if cleaned.len() >= 3 {
                        contours.push(cleaned);
                    }
                } else {
                    i += 1;
                }
            }
            if chains.len() < 2 {
                break;
            }
            // Find the closest pair of open chain endpoints within `tol`.
            let mut best: Option<(f64, usize, usize, u8)> = None;
            for a in 0..chains.len() {
                let a_start = chains[a][0];
                let a_end = *chains[a].last().unwrap();
                for (b, chain_b) in chains.iter().enumerate().skip(a + 1) {
                    let b_start = chain_b[0];
                    let b_end = *chain_b.last().unwrap();
                    // 0: a_end -> b_start, 1: a_end -> b_end, 2: a_start -> b_end, 3: a_start -> b_start
                    let modes = [
                        (0u8, distance(a_end, b_start)),
                        (1u8, distance(a_end, b_end)),
                        (2u8, distance(a_start, b_end)),
                        (3u8, distance(a_start, b_start)),
                    ];
                    for (mode, d) in modes {
                        if d <= tol && best.is_none_or(|(bd, _, _, _)| d < bd - 1e-12) {
                            best = Some((d, a, b, mode));
                        }
                    }
                }
            }
            let Some((_, a, b, mode)) = best else {
                break;
            };
            let mut other = chains.remove(b);
            let target = &mut chains[a];
            match mode {
                0 => target.extend(other),
                1 => {
                    other.reverse();
                    target.extend(other);
                }
                2 => {
                    other.extend(target.iter().copied());
                    *target = other;
                }
                _ => {
                    other.reverse();
                    other.extend(target.iter().copied());
                    *target = other;
                }
            }
        }
    }
    // Any remaining chain that has >= 3 vertices and spans a real loop can still be
    // closed if its gap is small relative to its perimeter, preventing dropped holes.
    let mut unhealed = 0usize;
    for chain in chains {
        let gap = if chain.len() >= 3 {
            distance(chain[0], *chain.last().unwrap())
        } else {
            f64::INFINITY
        };
        if gap <= 1.5 {
            let cleaned = clean_contour(&chain);
            if cleaned.len() >= 3 {
                contours.push(cleaned);
                continue;
            }
        }
        unhealed += 1;
    }
    unhealed
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geom::normalize;

    fn cube_at(size: f64, offset: [f64; 3]) -> Mesh {
        let s = size;
        let base = [
            [0.0, 0.0, 0.0],
            [s, 0.0, 0.0],
            [s, s, 0.0],
            [0.0, s, 0.0],
            [0.0, 0.0, s],
            [s, 0.0, s],
            [s, s, s],
            [0.0, s, s],
        ];
        let p = base.map(|point| {
            [
                point[0] + offset[0],
                point[1] + offset[1],
                point[2] + offset[2],
            ]
        });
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

    fn cube(size: f64) -> Mesh {
        cube_at(size, [0.0, 0.0, 0.0])
    }

    #[test]
    fn cube_mid_plane_is_one_square() {
        let mesh = cube(20.0);
        let (contours, open) = layer_contours(&mesh.triangles, 10.0);
        assert_eq!(open, 0);
        let shapes = normalize(&contours);
        assert_eq!(shapes.len(), 1);
        assert_eq!(shapes[0][0].len(), 4);
        let area: f64 = crate::geom::area(&shapes);
        assert!((area - 400.0).abs() < 1e-6);
    }

    #[test]
    fn cube_slices_into_expected_layer_count() {
        let mesh = cube(20.0);
        let planes: Vec<f64> = (1..100).map(|i| i as f64 * 0.2).collect();
        let layers = slice_mesh(&mesh, &planes);
        assert_eq!(layers.len(), 99);
        for layer in &layers {
            assert_eq!(layer.shapes.len(), 1);
            assert_eq!(layer.open_chains, 0);
            assert!((crate::geom::area(&layer.shapes) - 400.0).abs() < 1e-6);
        }
    }

    #[test]
    fn heals_a_gapped_inner_bore_contour() {
        // A square ring with a 0.05 mm crack (wider than SNAP) must stitch and close
        // rather than being dropped and plugging a hollow pipe.
        let segments = vec![
            ([0.0, 0.0], [10.0, 0.0]),
            ([10.0, 0.0], [10.0, 10.0]),
            ([10.0, 10.0], [0.0, 10.0]),
            ([0.0, 10.0], [0.0, 0.05]),
        ];
        let (contours, open) = chain_segments(&segments);
        assert_eq!(open, 0);
        assert_eq!(contours.len(), 1);
        assert!(contours[0].len() >= 4);
    }

    #[test]
    fn overlapping_cubes_slice_as_one_solid_silhouette() {
        let mut triangles = cube_at(10.0, [0.0, 0.0, 0.0]).triangles.clone();
        triangles.extend(cube_at(10.0, [5.0, 0.0, 0.0]).triangles);
        let mesh = Mesh::new(triangles).unwrap();
        let layers = slice_mesh(&mesh, &[5.0]);
        assert_eq!(layers.len(), 1);
        assert_eq!(layers[0].shapes.len(), 1);
        let area = crate::geom::area(&layers[0].shapes);
        assert!(
            (area - 150.0).abs() < 1e-6,
            "overlapping cubes must fill as a 15x10 union (got {area})"
        );
    }

    #[test]
    fn plane_above_model_is_empty() {
        let mesh = cube(20.0);
        let (contours, open) = layer_contours(&mesh.triangles, 25.0);
        assert!(contours.is_empty());
        assert_eq!(open, 0);
    }

    #[test]
    fn slice_mesh_bucketing_matches_brute_force() {
        let mut tris = cube_at(20.0, [0.0, 0.0, 0.0]).triangles.clone();
        tris.extend(cube_at(10.0, [5.0, 5.0, 20.0]).triangles);
        let mesh = Mesh::new(tris).unwrap();
        // Include exact z_min (0.0), shared seam (20.0), z_max (30.0), above (35.0), and interiors.
        let planes = [0.0, 0.2, 5.0, 19.99, 20.0, 20.01, 25.0, 30.0, 35.0];
        let bucketed = slice_mesh(&mesh, &planes);
        for (layer, &z) in bucketed.iter().zip(planes.iter()) {
            let (contours, open_chains) = layer_contours(&mesh.triangles, z);
            let brute = normalize_nonzero(&contours);
            assert_eq!(
                layer.open_chains, open_chains,
                "open_chains mismatch at z={z}"
            );
            assert_eq!(
                layer.shapes.len(),
                brute.len(),
                "shape count mismatch at z={z}"
            );
            assert!(
                (crate::geom::area(&layer.shapes) - crate::geom::area(&brute)).abs() < 1e-6,
                "area mismatch at z={z}"
            );
        }
    }
}
