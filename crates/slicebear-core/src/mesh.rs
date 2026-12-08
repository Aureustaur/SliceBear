//! STL import, bounding box and build plate placement.

use std::path::Path;

use crate::error::{Error, Result};

pub type Vec3 = [f64; 3];
pub type Tri = [Vec3; 3];

/// Triangle soup. STL has no shared topology, so the slicer works on the soup
/// directly and stitches contours in the plane intersector.
#[derive(Debug, Clone)]
pub struct Mesh {
    pub triangles: Vec<Tri>,
}

/// What the CLI reports about the imported model.
#[derive(Debug, Clone)]
pub struct ModelInfo {
    pub name: String,
    pub triangles: usize,
    pub size_mm: Vec3,
}

impl Mesh {
    pub fn new(triangles: Vec<Tri>) -> Result<Self> {
        if triangles.is_empty() {
            return Err(Error::mesh("the mesh contains no triangles"));
        }
        for tri in &triangles {
            for v in tri {
                if !v[0].is_finite() || !v[1].is_finite() || !v[2].is_finite() {
                    return Err(Error::mesh("the mesh contains a non-finite vertex"));
                }
            }
        }
        let mesh = Mesh { triangles };
        let (min, max) = mesh.bounds();
        if max[2] - min[2] <= 1e-6 {
            return Err(Error::mesh("the mesh has zero height"));
        }
        Ok(mesh)
    }

    /// Read a binary or ASCII STL. `stl_io` sniffs the format, which matters here
    /// because the bundled test cube is binary while its header starts with "solid".
    pub fn load(path: &Path) -> Result<Self> {
        let mut file = std::fs::File::open(path).map_err(|e| Error::io(path.display(), e))?;
        let stl = stl_io::read_stl(&mut file)
            .map_err(|e| Error::mesh(format!("{}: {e}", path.display())))?;
        if stl.faces.is_empty() {
            return Err(Error::mesh(format!(
                "{}: contains no triangles",
                path.display()
            )));
        }
        let mut triangles = Vec::with_capacity(stl.faces.len());
        for face in &stl.faces {
            let mut tri = [[0.0f64; 3]; 3];
            for (slot, index) in face.vertices.iter().enumerate() {
                let vertex = stl.vertices.get(*index).ok_or_else(|| {
                    Error::mesh(format!(
                        "{}: triangle references missing vertex {index}",
                        path.display()
                    ))
                })?;
                tri[slot] = [vertex.0[0] as f64, vertex.0[1] as f64, vertex.0[2] as f64];
            }
            triangles.push(tri);
        }
        Mesh::new(triangles)
    }

    pub fn bounds(&self) -> (Vec3, Vec3) {
        let mut min = [f64::INFINITY; 3];
        let mut max = [f64::NEG_INFINITY; 3];
        for tri in &self.triangles {
            for v in tri {
                for axis in 0..3 {
                    min[axis] = min[axis].min(v[axis]);
                    max[axis] = max[axis].max(v[axis]);
                }
            }
        }
        (min, max)
    }

    pub fn info(&self, name: impl Into<String>) -> ModelInfo {
        let (min, max) = self.bounds();
        ModelInfo {
            name: name.into(),
            triangles: self.triangles.len(),
            size_mm: [max[0] - min[0], max[1] - min[1], max[2] - min[2]],
        }
    }

    pub fn translate(&mut self, delta: Vec3) {
        for tri in &mut self.triangles {
            for v in tri {
                v[0] += delta[0];
                v[1] += delta[1];
                v[2] += delta[2];
            }
        }
    }

    /// Centre the model on the build plate and drop its lowest point to z = 0.
    pub fn place(&mut self, target_center: [f64; 2]) {
        let (min, max) = self.bounds();
        let center = [(min[0] + max[0]) * 0.5, (min[1] + max[1]) * 0.5];
        self.translate([
            target_center[0] - center[0],
            target_center[1] - center[1],
            -min[2],
        ]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn loads_the_bundled_cube() {
        let mesh = Mesh::load(&crate::paths::test_model()).unwrap();
        let (min, max) = mesh.bounds();
        assert_eq!(mesh.triangles.len(), 312);
        assert!((min[0] - 0.0).abs() < 1e-6);
        assert!((max[0] - 100.0).abs() < 1e-6);
        assert!((min[2] - 0.0).abs() < 1e-6);
        assert!((max[2] - 100.0).abs() < 1e-6);
    }

    #[test]
    fn placement_centres_and_drops() {
        let mut mesh = Mesh::load(&crate::paths::test_model()).unwrap();
        mesh.place([0.0, 0.0]);
        let (min, max) = mesh.bounds();
        assert!((min[0] + 50.0).abs() < 1e-6);
        assert!((max[0] - 50.0).abs() < 1e-6);
        assert!((min[2]).abs() < 1e-9);
        assert!((max[2] - 100.0).abs() < 1e-6);
    }
}
