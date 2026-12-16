//! Mesh import (STL, OBJ and 3MF), transforms, bounding boxes and build-plate placement.

use std::collections::{HashMap, HashSet};
use std::io::{Read, Write};
use std::path::Path;

use quick_xml::events::{BytesStart, Event};
use quick_xml::Reader;
use serde::{Deserialize, Serialize};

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

/// Path of the SliceBear workspace metadata inside a project `.3mf` package.
pub const PROJECT_METADATA_PATH: &str = "Metadata/slicebear_project.toml";
/// Version of the SliceBear project metadata schema.
pub const PROJECT_FORMAT_VERSION: u32 = 1;

/// Complete SliceBear workspace saved in a `.3mf` project package.
///
/// The package is a valid 3MF file: `3D/3dmodel.model` holds the raw model objects and
/// placed build items, while this metadata keeps the SliceBear-only state (plates,
/// paint masks, transforms and profile choices).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Project3mf {
    pub version: u32,
    pub machine_id: String,
    pub material_id: String,
    pub preset: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spool_id: Option<u64>,
    pub active_plate: usize,
    pub models: Vec<ProjectModel3mf>,
    pub plates: Vec<ProjectPlate3mf>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub print_settings: Option<toml::Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace: Option<toml::Value>,
}

/// One source model object in a project.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProjectModel3mf {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    pub path: String,
    pub triangles: usize,
    #[serde(default)]
    pub paint: Vec<ProjectPaint3mf>,
}

/// Sparse paint entry: one painted model triangle.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectPaint3mf {
    pub triangle: usize,
    pub kind: ProjectPaint3mfKind,
}

/// Paint kinds stored in project metadata.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProjectPaint3mfKind {
    Support,
    Block,
    SeamPrefer,
    SeamBlock,
}

/// One build plate with its packed parts and local print edits.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProjectPlate3mf {
    pub parts: Vec<ProjectPart3mf>,
    #[serde(default)]
    pub markers: Vec<ProjectMarker3mf>,
    #[serde(default)]
    pub object_overrides: Vec<ProjectObjectOverride3mf>,
    #[serde(default)]
    pub z_range_modifiers: Vec<ProjectZRangeModifier3mf>,
}

/// A placed part on a plate.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProjectPart3mf {
    pub model: usize,
    pub name: String,
    pub footprint_mm: [f64; 2],
    pub position_mm: [f64; 2],
    pub orientation: ProjectOrientation3mf,
    pub transform: ProjectTransform3mf,
    /// 3MF row-vector transform from the raw model mesh to its placed world mesh.
    pub build_transform: [f64; 12],
}

/// Orientation data measured by the packer.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProjectOrientation3mf {
    pub matrix: [[f64; 3]; 3],
    pub overhang_mm2: f64,
    pub support_mm3: f64,
    pub contact_mm2: f64,
    pub center_of_mass_height_mm: f64,
    pub height_mm: f64,
}

/// User transform of a part relative to its packed position.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProjectTransform3mf {
    pub offset_mm: [f64; 2],
    pub rotation_deg: [f64; 3],
    pub scale_xyz: [f64; 3],
    pub mirror: [bool; 3],
    pub lift_mm: f64,
}

/// A layer pause or filament change marker.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectMarker3mf {
    pub layer: usize,
    pub kind: ProjectMarker3mfKind,
}

/// Marker kinds stored in project metadata.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProjectMarker3mfKind {
    Pause,
    FilamentChange,
}

/// Per-part override stored in project metadata.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct ProjectObjectOverride3mf {
    pub object: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub perimeters: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub infill_density: Option<f64>,
}

/// Z-range modifier stored in project metadata.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct ProjectZRangeModifier3mf {
    pub z_min_mm: f64,
    pub z_max_mm: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub layer_height_mm: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub perimeters: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub infill_density: Option<f64>,
}

/// A loaded project package: metadata plus the raw model meshes in model order.
#[derive(Debug, Clone)]
pub struct ProjectPackage3mf {
    pub project: Project3mf,
    pub meshes: Vec<Mesh>,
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

    /// Read a mesh by extension: `.obj`, `.3mf`, or STL (binary and ASCII). The STL
    /// reader sniffs the format, which matters because the bundled test cube is binary
    /// while its header starts with "solid".
    pub fn load(path: &Path) -> Result<Self> {
        let extension = path
            .extension()
            .and_then(|extension| extension.to_str())
            .unwrap_or_default()
            .to_ascii_lowercase();
        match extension.as_str() {
            "obj" => Self::load_obj(path),
            "3mf" => Self::load_3mf(path),
            _ => Self::load_stl(path),
        }
    }

    /// Read a binary or ASCII STL.
    pub fn load_stl(path: &Path) -> Result<Self> {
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

    /// Encode the mesh as a deterministic binary STL. The 80-byte header is fixed, the
    /// triangle order is preserved, normals come from the vertex winding, and every
    /// float is little-endian f32. The same mesh always produces the same bytes.
    pub fn binary_stl(&self) -> Result<Vec<u8>> {
        let count = u32::try_from(self.triangles.len())
            .map_err(|_| Error::mesh("too many triangles for a binary STL"))?;
        let mut bytes = Vec::with_capacity(84 + self.triangles.len() * 50);
        let mut header = [0u8; 80];
        let marker = b"SliceBear binary STL";
        header[..marker.len()].copy_from_slice(marker);
        bytes.extend_from_slice(&header);
        bytes.extend_from_slice(&count.to_le_bytes());
        for triangle in &self.triangles {
            let normal = triangle_normal(triangle);
            for value in normal {
                bytes.extend_from_slice(&(value as f32).to_le_bytes());
            }
            for vertex in triangle {
                for value in vertex {
                    bytes.extend_from_slice(&(*value as f32).to_le_bytes());
                }
            }
            bytes.extend_from_slice(&0u16.to_le_bytes());
        }
        Ok(bytes)
    }

    /// Write a binary STL file that `Mesh::load_stl` can read back.
    pub fn write_binary_stl(&self, path: &Path) -> Result<()> {
        let bytes = self.binary_stl()?;
        std::fs::write(path, bytes).map_err(|error| Error::io(path.display(), error))
    }

    /// Read a Wavefront OBJ. Geometry is all this slicer needs: vertex positions and
    /// polygonal faces, triangulated as a fan. Texture coordinates, normals, groups and
    /// materials are deliberately ignored.
    pub fn load_obj(path: &Path) -> Result<Self> {
        let text = std::fs::read_to_string(path).map_err(|e| Error::io(path.display(), e))?;
        let mut vertices = Vec::new();
        let mut faces: Vec<[isize; 3]> = Vec::new();
        for (line_index, line) in text.lines().enumerate() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let mut words = line.split_whitespace();
            match words.next() {
                Some("v") => {
                    let coordinates: Vec<f64> = words
                        .take(3)
                        .map(|value| {
                            value.parse::<f64>().map_err(|_| {
                                Error::mesh(format!(
                                    "{}:{}: invalid vertex coordinate '{value}'",
                                    path.display(),
                                    line_index + 1
                                ))
                            })
                        })
                        .collect::<Result<_>>()?;
                    if coordinates.len() != 3 {
                        return Err(Error::mesh(format!(
                            "{}:{}: a vertex needs three coordinates",
                            path.display(),
                            line_index + 1
                        )));
                    }
                    vertices.push([coordinates[0], coordinates[1], coordinates[2]]);
                }
                Some("f") => {
                    let indices: Vec<isize> = words
                        .map(|word| {
                            let index = word.split('/').next().unwrap_or_default();
                            index.parse::<isize>().map_err(|_| {
                                Error::mesh(format!(
                                    "{}:{}: invalid face index '{word}'",
                                    path.display(),
                                    line_index + 1
                                ))
                            })
                        })
                        .collect::<Result<_>>()?;
                    if indices.len() < 3 {
                        return Err(Error::mesh(format!(
                            "{}:{}: a face needs at least three vertices",
                            path.display(),
                            line_index + 1
                        )));
                    }
                    // Fan triangulation is exact for convex faces and is the convention
                    // every OBJ exporter uses for its quads.
                    for pair in indices[1..].windows(2) {
                        faces.push([indices[0], pair[0], pair[1]]);
                    }
                }
                _ => {}
            }
        }
        if faces.is_empty() {
            return Err(Error::mesh(format!(
                "{}: contains no faces",
                path.display()
            )));
        }
        let vertex_count = vertices.len() as isize;
        let mut triangles = Vec::with_capacity(faces.len());
        for face in faces {
            let mut triangle = [[0.0; 3]; 3];
            for (slot, raw) in face.into_iter().enumerate() {
                // OBJ indices are one-based; negative indices are relative to the end.
                let index = if raw > 0 { raw - 1 } else { vertex_count + raw };
                if index < 0 || index >= vertex_count {
                    return Err(Error::mesh(format!(
                        "{}: face references missing vertex {raw}",
                        path.display()
                    )));
                }
                triangle[slot] = vertices[index as usize];
            }
            triangles.push(triangle);
        }
        Mesh::new(triangles)
    }

    /// Read the mesh objects and build items from a 3MF package. The core 3MF geometry
    /// is supported (units, build items, transforms and nested components); materials,
    /// textures and extension objects are ignored. A package with no build section is
    /// imported as the union of its mesh objects.
    pub fn load_3mf(path: &Path) -> Result<Self> {
        const MAX_ENTRIES: usize = 10_000;
        const MAX_MODEL_BYTES: u64 = 256 * 1024 * 1024;
        let file = std::fs::File::open(path).map_err(|e| Error::io(path.display(), e))?;
        let mut archive = zip::ZipArchive::new(file)
            .map_err(|e| Error::mesh(format!("{}: not a 3MF ZIP package: {e}", path.display())))?;
        let names: Vec<String> = archive.file_names().map(str::to_string).collect();
        if names.len() > MAX_ENTRIES {
            return Err(Error::mesh(format!(
                "{}: the 3MF package has {} entries (limit {MAX_ENTRIES})",
                path.display(),
                names.len()
            )));
        }
        let model_name = names
            .iter()
            .find(|name| name.as_str() == "3D/3dmodel.model")
            .or_else(|| names.iter().find(|name| name.ends_with(".model")))
            .cloned()
            .ok_or_else(|| {
                Error::mesh(format!(
                    "{}: the package has no .model part",
                    path.display()
                ))
            })?;
        let mut xml = String::new();
        let mut model_part = archive
            .by_name(&model_name)
            .map_err(|e| Error::mesh(format!("{}: {model_name}: {e}", path.display())))?;
        if model_part.size() > MAX_MODEL_BYTES {
            return Err(Error::mesh(format!(
                "{}: {model_name} is {} bytes (limit {MAX_MODEL_BYTES})",
                path.display(),
                model_part.size()
            )));
        }
        model_part
            .read_to_string(&mut xml)
            .map_err(|e| Error::mesh(format!("{}: {model_name}: {e}", path.display())))?;

        let document = parse_3mf_model(&xml, path)?;
        let mut triangles = Vec::new();
        if document.items.is_empty() {
            let mut ids: Vec<u32> = document.objects.keys().copied().collect();
            ids.sort_unstable();
            for id in ids {
                if document
                    .objects
                    .get(&id)
                    .is_some_and(|object| !object.triangles.is_empty())
                {
                    append_3mf_object(
                        id,
                        IDENTITY_3MF,
                        &document,
                        &mut triangles,
                        &mut HashSet::new(),
                    )?;
                }
            }
        } else {
            for (id, transform) in &document.items {
                append_3mf_object(
                    *id,
                    *transform,
                    &document,
                    &mut triangles,
                    &mut HashSet::new(),
                )?;
            }
        }
        if triangles.is_empty() {
            return Err(Error::mesh(format!(
                "{}: the 3MF package contains no mesh triangles",
                path.display()
            )));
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

    /// Apply a linear transform followed by a translation. Kept in core so the UI can
    /// orient and pack without duplicating geometry rules or depending on a matrix crate.
    pub fn transformed(&self, matrix: &[[f64; 3]; 3], translation: Vec3) -> Result<Self> {
        let mut triangles = Vec::with_capacity(self.triangles.len());
        for triangle in &self.triangles {
            let mut transformed = [[0.0; 3]; 3];
            for (slot, vertex) in triangle.iter().enumerate() {
                for row in 0..3 {
                    transformed[slot][row] = matrix[row][0] * vertex[0]
                        + matrix[row][1] * vertex[1]
                        + matrix[row][2] * vertex[2]
                        + translation[row];
                }
            }
            triangles.push(transformed);
        }
        Mesh::new(triangles)
    }

    /// Append another mesh as additional triangle soup. This is the operation that turns
    /// a packed plate into the single mesh the existing slice pipeline consumes.
    pub fn merge(&mut self, other: &Mesh) {
        self.triangles.extend_from_slice(&other.triangles);
    }

    /// Lower the mesh so its lowest vertex rests on z = 0 without changing x or y.
    pub fn drop_to_bed(&mut self) {
        let (min, _) = self.bounds();
        self.translate([0.0, 0.0, -min[2]]);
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

    /// Inspect mesh topology, duplicates, degenerate triangles, boundary loops, and orientation.
    pub fn diagnose(&self) -> crate::mesh_repair::MeshDiagnostics {
        crate::mesh_repair::diagnose(self)
    }

    /// Deterministically weld micro-cracks, strip degenerate/duplicate triangles, unify
    /// face winding, fill boundary holes, and orient closed shells outward.
    pub fn repair(&self) -> (Self, crate::mesh_repair::RepairReport) {
        crate::mesh_repair::repair(self)
    }

    /// Split the mesh into one mesh per connected shell.
    pub fn split_components(&self) -> Vec<Self> {
        crate::mesh_repair::split_components(self)
    }
}

/// Serialize a complete project as a standard 3MF package with SliceBear metadata.
///
/// `meshes` must match `project.models` by index. Each model object stores the raw
/// mesh; the build items use each part's saved world transform so other 3MF viewers
/// show the placed models.
pub fn write_3mf_project(path: &Path, project: &Project3mf, meshes: &[Mesh]) -> Result<()> {
    validate_project(project, meshes)?;
    let mut xml = String::new();
    xml.push_str("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n");
    xml.push_str("<model unit=\"millimeter\" xml:lang=\"en-US\" xmlns=\"http://schemas.microsoft.com/3dmanufacturing/core/2015/02\">\n");
    xml.push_str(" <metadata name=\"Application\">SliceBear</metadata>\n");
    xml.push_str(" <resources>\n");
    for (index, (model, mesh)) in project.models.iter().zip(meshes).enumerate() {
        let id = index + 1;
        let name = model
            .label
            .as_deref()
            .or_else(|| {
                Path::new(&model.path)
                    .file_name()
                    .and_then(|name| name.to_str())
            })
            .unwrap_or("model");
        xml.push_str(&format!(
            "  <object id=\"{id}\" type=\"model\" name=\"{}\">\n",
            escape_xml_attr(name)
        ));
        xml.push_str("   <mesh>\n    <vertices>\n");
        for tri in &mesh.triangles {
            for vertex in tri {
                xml.push_str(&format!(
                    "     <vertex x=\"{}\" y=\"{}\" z=\"{}\"/>\n",
                    fmt_3mf_float(vertex[0]),
                    fmt_3mf_float(vertex[1]),
                    fmt_3mf_float(vertex[2])
                ));
            }
        }
        xml.push_str("    </vertices>\n    <triangles>\n");
        for triangle in 0..mesh.triangles.len() {
            let base = triangle * 3;
            xml.push_str(&format!(
                "     <triangle v1=\"{base}\" v2=\"{}\" v3=\"{}\"/>\n",
                base + 1,
                base + 2
            ));
        }
        xml.push_str("    </triangles>\n   </mesh>\n  </object>\n");
    }
    xml.push_str(" </resources>\n <build>\n");
    for (index, _model) in project.models.iter().enumerate() {
        let transform = project
            .plates
            .iter()
            .flat_map(|plate| &plate.parts)
            .find(|part| part.model == index)
            .map_or(IDENTITY_3MF, |part| part.build_transform);
        let values = transform
            .iter()
            .map(|value| fmt_3mf_float(*value))
            .collect::<Vec<_>>()
            .join(" ");
        xml.push_str(&format!(
            "  <item objectid=\"{}\" transform=\"{values}\"/>\n",
            index + 1
        ));
    }
    xml.push_str(" </build>\n</model>\n");

    let metadata = toml::to_string(project).map_err(|error| {
        Error::mesh(format!("cannot encode SliceBear project metadata: {error}"))
    })?;
    let content_types = "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\">\n <Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/>\n <Default Extension=\"model\" ContentType=\"application/vnd.ms-package.3dmanufacturing-3dmodel+xml\"/>\n <Override PartName=\"/Metadata/slicebear_project.toml\" ContentType=\"application/octet-stream\"/>\n</Types>\n";
    let rels = "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">\n <Relationship Target=\"/3D/3dmodel.model\" Id=\"rel0\" Type=\"http://schemas.microsoft.com/3dmanufacturing/2013/01/3dmodel\"/>\n</Relationships>\n";

    let file = std::fs::File::create(path).map_err(|e| Error::io(path.display(), e))?;
    let mut zip = zip::ZipWriter::new(file);
    for (name, data) in [
        ("[Content_Types].xml", content_types),
        ("_rels/.rels", rels),
        ("3D/3dmodel.model", xml.as_str()),
        (PROJECT_METADATA_PATH, metadata.as_str()),
    ] {
        zip.start_file(name, zip::write::SimpleFileOptions::default())
            .map_err(|e| Error::mesh(format!("{}: {name}: {e}", path.display())))?;
        zip.write_all(data.as_bytes())
            .map_err(|e| Error::io(path.display(), e))?;
    }
    zip.finish().map_err(|e| {
        Error::mesh(format!(
            "{}: cannot finish 3MF package: {e}",
            path.display()
        ))
    })?;
    Ok(())
}

/// Read a SliceBear project `.3mf`. Returns `Ok(None)` for an ordinary mesh 3MF
/// without SliceBear metadata, so importers can fall back to normal mesh loading.
pub fn load_3mf_project(path: &Path) -> Result<Option<ProjectPackage3mf>> {
    const MAX_METADATA_BYTES: u64 = 16 * 1024 * 1024;
    const MAX_MODEL_BYTES: u64 = 256 * 1024 * 1024;
    let file = std::fs::File::open(path).map_err(|e| Error::io(path.display(), e))?;
    let mut archive = zip::ZipArchive::new(file)
        .map_err(|e| Error::mesh(format!("{}: not a 3MF ZIP package: {e}", path.display())))?;
    let names: Vec<String> = archive.file_names().map(str::to_string).collect();
    if !names.iter().any(|name| name == PROJECT_METADATA_PATH) {
        return Ok(None);
    }
    let mut metadata_text = String::new();
    {
        let mut metadata_part = archive.by_name(PROJECT_METADATA_PATH).map_err(|e| {
            Error::mesh(format!("{}: {PROJECT_METADATA_PATH}: {e}", path.display()))
        })?;
        if metadata_part.size() > MAX_METADATA_BYTES {
            return Err(Error::mesh(format!(
                "{}: {PROJECT_METADATA_PATH} is {} bytes (limit {MAX_METADATA_BYTES})",
                path.display(),
                metadata_part.size()
            )));
        }
        metadata_part
            .read_to_string(&mut metadata_text)
            .map_err(|e| {
                Error::mesh(format!("{}: {PROJECT_METADATA_PATH}: {e}", path.display()))
            })?;
    }
    let project: Project3mf = toml::from_str(&metadata_text).map_err(|e| {
        Error::mesh(format!(
            "{}: invalid SliceBear project metadata: {e}",
            path.display()
        ))
    })?;

    let model_name = names
        .iter()
        .find(|name| name.as_str() == "3D/3dmodel.model")
        .or_else(|| names.iter().find(|name| name.ends_with(".model")))
        .cloned()
        .ok_or_else(|| {
            Error::mesh(format!(
                "{}: the package has no .model part",
                path.display()
            ))
        })?;
    let mut xml = String::new();
    let mut model_part = archive
        .by_name(&model_name)
        .map_err(|e| Error::mesh(format!("{}: {model_name}: {e}", path.display())))?;
    if model_part.size() > MAX_MODEL_BYTES {
        return Err(Error::mesh(format!(
            "{}: {model_name} is {} bytes (limit {MAX_MODEL_BYTES})",
            path.display(),
            model_part.size()
        )));
    }
    model_part
        .read_to_string(&mut xml)
        .map_err(|e| Error::mesh(format!("{}: {model_name}: {e}", path.display())))?;
    let document = parse_3mf_model(&xml, path)?;

    let mut meshes = Vec::with_capacity(project.models.len());
    for (index, model) in project.models.iter().enumerate() {
        let id = u32::try_from(index + 1)
            .map_err(|_| Error::mesh("project has too many model objects".to_string()))?;
        if !document.objects.contains_key(&id) {
            return Err(Error::mesh(format!(
                "{}: 3MF package is missing object {id}",
                path.display()
            )));
        }
        let mut triangles = Vec::with_capacity(model.triangles);
        append_3mf_object(
            id,
            IDENTITY_3MF,
            &document,
            &mut triangles,
            &mut HashSet::new(),
        )?;
        if triangles.len() != model.triangles {
            return Err(Error::mesh(format!(
                "{}: model {index} has {} triangles in the 3MF geometry, expected {}",
                path.display(),
                triangles.len(),
                model.triangles
            )));
        }
        let mesh = Mesh::new(triangles)?;
        meshes.push(mesh);
    }
    validate_project(&project, &meshes)?;
    Ok(Some(ProjectPackage3mf { project, meshes }))
}

fn validate_project(project: &Project3mf, meshes: &[Mesh]) -> Result<()> {
    if project.version != PROJECT_FORMAT_VERSION {
        return Err(Error::mesh(format!(
            "unsupported SliceBear project version {} (expected {PROJECT_FORMAT_VERSION})",
            project.version
        )));
    }
    if project.models.is_empty() {
        return Err(Error::mesh("project contains no models".to_string()));
    }
    if project.models.len() != meshes.len() {
        return Err(Error::mesh(format!(
            "project lists {} models but has {} meshes",
            project.models.len(),
            meshes.len()
        )));
    }
    for (index, (model, mesh)) in project.models.iter().zip(meshes).enumerate() {
        if model.triangles != mesh.triangles.len() {
            return Err(Error::mesh(format!(
                "model {index} lists {} triangles but the mesh has {}",
                model.triangles,
                mesh.triangles.len()
            )));
        }
        let mut seen = HashSet::new();
        for entry in &model.paint {
            if entry.triangle >= model.triangles {
                return Err(Error::mesh(format!(
                    "model {index} paint triangle {} is out of range",
                    entry.triangle
                )));
            }
            if !seen.insert(entry.triangle) {
                return Err(Error::mesh(format!(
                    "model {index} has duplicate paint for triangle {}",
                    entry.triangle
                )));
            }
        }
    }
    if project.plates.is_empty() {
        return Err(Error::mesh("project contains no plates".to_string()));
    }
    if project.active_plate >= project.plates.len() {
        return Err(Error::mesh(format!(
            "active plate {} is out of range for {} plates",
            project.active_plate,
            project.plates.len()
        )));
    }
    let mut placed = vec![false; project.models.len()];
    for (plate_index, plate) in project.plates.iter().enumerate() {
        for (part_index, part) in plate.parts.iter().enumerate() {
            if part.model >= project.models.len() {
                return Err(Error::mesh(format!(
                    "plate {plate_index} part {part_index} references missing model {}",
                    part.model
                )));
            }
            if placed[part.model] {
                return Err(Error::mesh(format!(
                    "model {} is placed more than once",
                    part.model
                )));
            }
            placed[part.model] = true;
            for value in part
                .footprint_mm
                .iter()
                .chain(part.position_mm.iter())
                .chain(part.orientation.matrix.iter().flatten())
            {
                if !value.is_finite() {
                    return Err(Error::mesh(format!(
                        "plate {plate_index} part {part_index} has a non-finite value"
                    )));
                }
            }
            for value in [
                part.orientation.overhang_mm2,
                part.orientation.support_mm3,
                part.orientation.contact_mm2,
                part.orientation.center_of_mass_height_mm,
                part.orientation.height_mm,
            ] {
                if !value.is_finite() {
                    return Err(Error::mesh(format!(
                        "plate {plate_index} part {part_index} has a non-finite orientation value"
                    )));
                }
            }
            for value in part
                .transform
                .offset_mm
                .iter()
                .chain(part.transform.rotation_deg.iter())
                .chain(part.transform.scale_xyz.iter())
                .chain(std::iter::once(&part.transform.lift_mm))
                .chain(part.build_transform.iter())
            {
                if !value.is_finite() {
                    return Err(Error::mesh(format!(
                        "plate {plate_index} part {part_index} has a non-finite transform"
                    )));
                }
            }
            if part.transform.scale_xyz.iter().any(|scale| *scale <= 0.0) {
                return Err(Error::mesh(format!(
                    "plate {plate_index} part {part_index} has non-positive scale"
                )));
            }
        }
        for modifier in &plate.z_range_modifiers {
            if !modifier.z_min_mm.is_finite()
                || !modifier.z_max_mm.is_finite()
                || modifier.z_min_mm >= modifier.z_max_mm
            {
                return Err(Error::mesh(format!(
                    "plate {plate_index} has an invalid Z-range modifier"
                )));
            }
        }
        for object in &plate.object_overrides {
            if object.object >= plate.parts.len() {
                return Err(Error::mesh(format!(
                    "plate {plate_index} override references missing part {}",
                    object.object
                )));
            }
        }
    }
    if let Some(unplaced) = placed.iter().position(|placed| !*placed) {
        return Err(Error::mesh(format!(
            "model {unplaced} is not placed on any plate"
        )));
    }
    Ok(())
}

fn fmt_3mf_float(value: f64) -> String {
    if value == 0.0 {
        "0".to_string()
    } else {
        value.to_string()
    }
}

fn escape_xml_attr(value: &str) -> String {
    let mut escaped = String::with_capacity(value.len());
    for ch in value.chars() {
        match ch {
            '&' => escaped.push_str("&amp;"),
            '<' => escaped.push_str("&lt;"),
            '>' => escaped.push_str("&gt;"),
            '"' => escaped.push_str("&quot;"),
            '\'' => escaped.push_str("&apos;"),
            _ => escaped.push(ch),
        }
    }
    escaped
}

/// Unit normal for a triangle, or zero when the triangle is degenerate.
fn triangle_normal(triangle: &Tri) -> Vec3 {
    let [a, b, c] = *triangle;
    let first = [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
    let second = [c[0] - a[0], c[1] - a[1], c[2] - a[2]];
    let cross = [
        first[1] * second[2] - first[2] * second[1],
        first[2] * second[0] - first[0] * second[2],
        first[0] * second[1] - first[1] * second[0],
    ];
    let length = (cross[0] * cross[0] + cross[1] * cross[1] + cross[2] * cross[2]).sqrt();
    if length > 0.0 {
        [cross[0] / length, cross[1] / length, cross[2] / length]
    } else {
        [0.0, 0.0, 0.0]
    }
}

type Transform3mf = [f64; 12];

const IDENTITY_3MF: Transform3mf = [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0];

#[derive(Debug, Clone, Default)]
struct Object3mf {
    vertices: Vec<Vec3>,
    triangles: Vec<[usize; 3]>,
    components: Vec<(u32, Transform3mf)>,
}

#[derive(Debug, Default)]
struct Model3mf {
    objects: HashMap<u32, Object3mf>,
    items: Vec<(u32, Transform3mf)>,
    unit_scale: f64,
}

fn parse_3mf_model(xml: &str, path: &Path) -> Result<Model3mf> {
    let mut document = Model3mf {
        unit_scale: 1.0,
        ..Model3mf::default()
    };
    let mut reader = Reader::from_str(xml);
    reader.config_mut().trim_text(true);
    let mut current_object = None;
    let mut in_mesh = false;
    loop {
        let event = reader
            .read_event()
            .map_err(|e| Error::mesh(format!("{}: 3MF XML: {e}", path.display())))?;
        let (element, empty) = match event {
            Event::Start(element) => (element, false),
            Event::Empty(element) => (element, true),
            Event::End(element) => {
                if local_name(element.name().as_ref()) == b"object" {
                    current_object = None;
                    in_mesh = false;
                } else if local_name(element.name().as_ref()) == b"mesh" {
                    in_mesh = false;
                }
                continue;
            }
            Event::Eof => break,
            _ => continue,
        };
        match local_name(element.name().as_ref()) {
            b"model" => {
                let unit = attr_value(&element, b"unit").unwrap_or_else(|| "millimeter".into());
                document.unit_scale = match unit.to_ascii_lowercase().as_str() {
                    "micron" => 0.001,
                    "millimeter" => 1.0,
                    "centimeter" => 10.0,
                    "inch" => 25.4,
                    "foot" => 304.8,
                    "meter" => 1000.0,
                    other => {
                        return Err(Error::mesh(format!(
                            "{}: unsupported 3MF unit '{other}'",
                            path.display()
                        )))
                    }
                };
            }
            b"object" if !empty => {
                let id = required_u32(&element, b"id", path, "object")?;
                document.objects.entry(id).or_default();
                current_object = Some(id);
            }
            b"mesh" if !empty => in_mesh = true,
            b"vertex" if in_mesh => {
                let Some(id) = current_object else {
                    continue;
                };
                let vertex = [
                    required_f64(&element, b"x", path, "vertex")?,
                    required_f64(&element, b"y", path, "vertex")?,
                    required_f64(&element, b"z", path, "vertex")?,
                ];
                document
                    .objects
                    .entry(id)
                    .or_default()
                    .vertices
                    .push(vertex);
            }
            b"triangle" if in_mesh => {
                let Some(id) = current_object else {
                    continue;
                };
                let triangle = [
                    required_usize(&element, b"v1", path, "triangle")?,
                    required_usize(&element, b"v2", path, "triangle")?,
                    required_usize(&element, b"v3", path, "triangle")?,
                ];
                document
                    .objects
                    .entry(id)
                    .or_default()
                    .triangles
                    .push(triangle);
            }
            b"component" => {
                let Some(id) = current_object else {
                    continue;
                };
                let object_id = required_u32(&element, b"objectid", path, "component")?;
                let transform = parse_transform(&element, path)?;
                document
                    .objects
                    .entry(id)
                    .or_default()
                    .components
                    .push((object_id, transform));
            }
            b"item" => {
                let object_id = required_u32(&element, b"objectid", path, "build item")?;
                document
                    .items
                    .push((object_id, parse_transform(&element, path)?));
            }
            _ => {}
        }
    }
    Ok(document)
}

fn append_3mf_object(
    id: u32,
    transform: Transform3mf,
    document: &Model3mf,
    triangles: &mut Vec<Tri>,
    stack: &mut HashSet<u32>,
) -> Result<()> {
    if !stack.insert(id) {
        return Err(Error::mesh(format!(
            "3MF object {id} is a recursive component"
        )));
    }
    let object = document
        .objects
        .get(&id)
        .ok_or_else(|| Error::mesh(format!("3MF build references missing object {id}")))?;
    for triangle in &object.triangles {
        let mut transformed = [[0.0; 3]; 3];
        for (slot, index) in triangle.iter().enumerate() {
            let vertex = object.vertices.get(*index).ok_or_else(|| {
                Error::mesh(format!(
                    "3MF object {id} triangle references missing vertex {index}"
                ))
            })?;
            transformed[slot] = apply_transform(transform, *vertex, document.unit_scale);
        }
        triangles.push(transformed);
    }
    for (child, child_transform) in &object.components {
        append_3mf_object(
            *child,
            compose_transform(transform, *child_transform),
            document,
            triangles,
            stack,
        )?;
    }
    stack.remove(&id);
    Ok(())
}

fn apply_transform(transform: Transform3mf, vertex: Vec3, scale: f64) -> Vec3 {
    [
        (vertex[0] * transform[0]
            + vertex[1] * transform[3]
            + vertex[2] * transform[6]
            + transform[9])
            * scale,
        (vertex[0] * transform[1]
            + vertex[1] * transform[4]
            + vertex[2] * transform[7]
            + transform[10])
            * scale,
        (vertex[0] * transform[2]
            + vertex[1] * transform[5]
            + vertex[2] * transform[8]
            + transform[11])
            * scale,
    ]
}

/// Compose a child transform with its parent. 3MF uses row vectors, so the child is
/// applied first: `p * child * parent`.
fn compose_transform(parent: Transform3mf, child: Transform3mf) -> Transform3mf {
    let mut result = [0.0; 12];
    for row in 0..3 {
        for column in 0..3 {
            result[row * 3 + column] = (0..3)
                .map(|inner| child[row * 3 + inner] * parent[inner * 3 + column])
                .sum();
        }
    }
    let child_translation = [child[9], child[10], child[11]];
    for column in 0..3 {
        result[9 + column] = child_translation[0] * parent[column]
            + child_translation[1] * parent[3 + column]
            + child_translation[2] * parent[6 + column]
            + parent[9 + column];
    }
    result
}

fn local_name(name: &[u8]) -> &[u8] {
    name.rsplit(|byte| *byte == b':').next().unwrap_or(name)
}

fn attr_value(element: &BytesStart<'_>, key: &[u8]) -> Option<String> {
    element
        .attributes()
        .with_checks(false)
        .flatten()
        .find(|attribute| local_name(attribute.key.as_ref()) == key)
        .and_then(|attribute| {
            attribute
                .unescape_value()
                .ok()
                .map(|value| value.into_owned())
        })
}

fn required_u32(element: &BytesStart<'_>, key: &[u8], path: &Path, what: &str) -> Result<u32> {
    let value = attr_value(element, key).ok_or_else(|| {
        Error::mesh(format!(
            "{}: 3MF {what} is missing its {key:?} attribute",
            path.display()
        ))
    })?;
    value.parse::<u32>().map_err(|_| {
        Error::mesh(format!(
            "{}: 3MF {what} has invalid id '{value}'",
            path.display()
        ))
    })
}

fn required_usize(element: &BytesStart<'_>, key: &[u8], path: &Path, what: &str) -> Result<usize> {
    let value = attr_value(element, key).ok_or_else(|| {
        Error::mesh(format!(
            "{}: 3MF {what} is missing its {key:?} attribute",
            path.display()
        ))
    })?;
    value.parse::<usize>().map_err(|_| {
        Error::mesh(format!(
            "{}: 3MF {what} has invalid vertex index '{value}'",
            path.display()
        ))
    })
}

fn required_f64(element: &BytesStart<'_>, key: &[u8], path: &Path, what: &str) -> Result<f64> {
    let value = attr_value(element, key).ok_or_else(|| {
        Error::mesh(format!(
            "{}: 3MF {what} is missing its {key:?} attribute",
            path.display()
        ))
    })?;
    value.parse::<f64>().map_err(|_| {
        Error::mesh(format!(
            "{}: 3MF {what} has invalid coordinate '{value}'",
            path.display()
        ))
    })
}

fn parse_transform(element: &BytesStart<'_>, path: &Path) -> Result<Transform3mf> {
    let Some(value) = attr_value(element, b"transform") else {
        return Ok(IDENTITY_3MF);
    };
    let values: Vec<f64> = value
        .split_whitespace()
        .map(|value| {
            value.parse::<f64>().map_err(|_| {
                Error::mesh(format!(
                    "{}: invalid 3MF transform value '{value}'",
                    path.display()
                ))
            })
        })
        .collect::<Result<_>>()?;
    if values.len() != 12 {
        return Err(Error::mesh(format!(
            "{}: a 3MF transform needs twelve numbers (got {})",
            path.display(),
            values.len()
        )));
    }
    let mut transform = [0.0; 12];
    transform.copy_from_slice(&values);
    Ok(transform)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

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

    #[test]
    fn loads_an_obj_quad_as_two_triangles() {
        let path = std::env::temp_dir().join(format!(
            "slicebear-obj-{}-{}.obj",
            std::process::id(),
            "quad"
        ));
        std::fs::write(
            &path,
            "# a quad\nv 0 0 0\nv 20 0 0\nv 20 10 0\nv 0 10 5\nf 1 2 3 4\n",
        )
        .unwrap();
        let mesh = Mesh::load(&path).unwrap();
        std::fs::remove_file(&path).unwrap();
        assert_eq!(mesh.triangles.len(), 2);
        let (min, max) = mesh.bounds();
        assert!((min[0]).abs() < 1e-9);
        assert!((max[0] - 20.0).abs() < 1e-9);
        assert!((max[2] - 5.0).abs() < 1e-9);
    }

    #[test]
    fn parses_3mf_units_build_items_and_transforms() {
        let xml = r#"
            <model unit="centimeter" xmlns="http://schemas.microsoft.com/3dmanufacturing/core/2015/02">
              <resources>
                <object id="1" type="model">
                  <mesh>
                    <vertices>
                      <vertex x="0" y="0" z="0"/>
                      <vertex x="10" y="0" z="0"/>
                      <vertex x="0" y="10" z="0"/>
                      <vertex x="0" y="0" z="10"/>
                    </vertices>
                    <triangles>
                      <triangle v1="0" v2="2" v3="1"/>
                      <triangle v1="0" v2="1" v3="3"/>
                      <triangle v1="1" v2="2" v3="3"/>
                      <triangle v1="2" v2="0" v3="3"/>
                    </triangles>
                  </mesh>
                </object>
              </resources>
              <build>
                <item objectid="1" transform="1 0 0 0 1 0 0 0 1 10 0 0"/>
              </build>
            </model>
        "#;
        let document = parse_3mf_model(xml, Path::new("unit-test.3mf")).unwrap();
        assert!((document.unit_scale - 10.0).abs() < 1e-12);
        assert_eq!(document.items.len(), 1);
        let mut triangles = Vec::new();
        append_3mf_object(
            document.items[0].0,
            document.items[0].1,
            &document,
            &mut triangles,
            &mut HashSet::new(),
        )
        .unwrap();
        assert_eq!(triangles.len(), 4);
        let mesh = Mesh::new(triangles).unwrap();
        let (min, max) = mesh.bounds();
        // The build translation is expressed in centimetres, like the vertices.
        assert!((min[0] - 100.0).abs() < 1e-9);
        assert!((max[0] - 200.0).abs() < 1e-9);
        assert!((max[2] - 100.0).abs() < 1e-9);
    }

    #[test]
    fn loads_a_3mf_package_end_to_end() {
        let path = std::env::temp_dir().join(format!(
            "slicebear-3mf-{}-{}.3mf",
            std::process::id(),
            "package"
        ));
        let xml = r#"<model unit="millimeter"><resources><object id="1"><mesh><vertices><vertex x="0" y="0" z="0"/><vertex x="10" y="0" z="0"/><vertex x="0" y="10" z="0"/><vertex x="0" y="0" z="10"/></vertices><triangles><triangle v1="0" v2="2" v3="1"/><triangle v1="0" v2="1" v3="3"/><triangle v1="1" v2="2" v3="3"/><triangle v1="2" v2="0" v3="3"/></triangles></mesh></object></resources><build><item objectid="1"/></build></model>"#;
        {
            let file = std::fs::File::create(&path).unwrap();
            let mut zip = zip::ZipWriter::new(file);
            zip.start_file("3D/3dmodel.model", zip::write::SimpleFileOptions::default())
                .unwrap();
            zip.write_all(xml.as_bytes()).unwrap();
            zip.finish().unwrap();
        }
        let mesh = Mesh::load(&path).unwrap();
        std::fs::remove_file(&path).unwrap();
        assert_eq!(mesh.triangles.len(), 4);
        let (min, max) = mesh.bounds();
        assert!((min[0]).abs() < 1e-9);
        assert!((max[0] - 10.0).abs() < 1e-9);
        assert!((max[2] - 10.0).abs() < 1e-9);
    }

    fn sample_project(mesh: &Mesh) -> Project3mf {
        let orientation = ProjectOrientation3mf {
            matrix: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
            overhang_mm2: 12.5,
            support_mm3: 3.5,
            contact_mm2: 100.0,
            center_of_mass_height_mm: 5.0,
            height_mm: 10.0,
        };
        let transform = ProjectTransform3mf {
            offset_mm: [3.0, -2.0],
            rotation_deg: [0.0, 0.0, 90.0],
            scale_xyz: [1.0, 1.0, 1.0],
            mirror: [false, false, false],
            lift_mm: 0.0,
        };
        Project3mf {
            version: PROJECT_FORMAT_VERSION,
            machine_id: "3dls".to_string(),
            material_id: "petg".to_string(),
            preset: "strong".to_string(),
            spool_id: Some(42),
            active_plate: 1,
            models: vec![
                ProjectModel3mf {
                    label: Some("painted".to_string()),
                    path: "models/painted.stl".to_string(),
                    triangles: mesh.triangles.len(),
                    paint: vec![
                        ProjectPaint3mf {
                            triangle: 0,
                            kind: ProjectPaint3mfKind::Support,
                        },
                        ProjectPaint3mf {
                            triangle: 1,
                            kind: ProjectPaint3mfKind::Block,
                        },
                        ProjectPaint3mf {
                            triangle: mesh.triangles.len() - 1,
                            kind: ProjectPaint3mfKind::SeamBlock,
                        },
                    ],
                },
                ProjectModel3mf {
                    label: None,
                    path: "models/plain.stl".to_string(),
                    triangles: mesh.triangles.len(),
                    paint: vec![ProjectPaint3mf {
                        triangle: 2,
                        kind: ProjectPaint3mfKind::SeamPrefer,
                    }],
                },
            ],
            plates: vec![
                ProjectPlate3mf {
                    parts: vec![ProjectPart3mf {
                        model: 0,
                        name: "painted part".to_string(),
                        footprint_mm: [10.0, 10.0],
                        position_mm: [40.0, 50.0],
                        orientation: orientation.clone(),
                        transform: transform.clone(),
                        build_transform: [
                            0.0, 1.0, 0.0, -1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 43.0, 48.0, 0.0,
                        ],
                    }],
                    markers: vec![
                        ProjectMarker3mf {
                            layer: 3,
                            kind: ProjectMarker3mfKind::Pause,
                        },
                        ProjectMarker3mf {
                            layer: 7,
                            kind: ProjectMarker3mfKind::FilamentChange,
                        },
                    ],
                    object_overrides: vec![ProjectObjectOverride3mf {
                        object: 0,
                        perimeters: Some(5),
                        infill_density: Some(0.4),
                    }],
                    z_range_modifiers: vec![ProjectZRangeModifier3mf {
                        z_min_mm: 2.0,
                        z_max_mm: 6.0,
                        layer_height_mm: Some(0.16),
                        perimeters: None,
                        infill_density: Some(0.35),
                    }],
                },
                ProjectPlate3mf {
                    parts: vec![ProjectPart3mf {
                        model: 1,
                        name: "plain part".to_string(),
                        footprint_mm: [10.0, 10.0],
                        position_mm: [120.0, 60.0],
                        orientation,
                        transform: ProjectTransform3mf {
                            offset_mm: [0.0, 0.0],
                            rotation_deg: [0.0, 0.0, 0.0],
                            scale_xyz: [1.0, 1.0, 1.0],
                            mirror: [false, false, false],
                            lift_mm: 0.0,
                        },
                        build_transform: IDENTITY_3MF,
                    }],
                    markers: Vec::new(),
                    object_overrides: Vec::new(),
                    z_range_modifiers: Vec::new(),
                },
            ],
            print_settings: Some(toml::from_str("layer_height_mm = 0.16\nperimeters = 4").unwrap()),
            workspace: Some(toml::from_str("adaptive = true\nsupports = true").unwrap()),
        }
    }

    #[test]
    fn project_package_round_trips_workspace_and_remains_a_valid_3mf() {
        let mesh = Mesh::load(&crate::paths::test_model()).unwrap();
        let original = sample_project(&mesh);
        let path =
            std::env::temp_dir().join(format!("slicebear-project-{}.3mf", std::process::id()));
        write_3mf_project(&path, &original, &[mesh.clone(), mesh.clone()]).unwrap();

        {
            let file = std::fs::File::open(&path).unwrap();
            let mut archive = zip::ZipArchive::new(file).unwrap();
            let names: Vec<String> = archive.file_names().map(str::to_string).collect();
            for expected in [
                "[Content_Types].xml",
                "_rels/.rels",
                "3D/3dmodel.model",
                PROJECT_METADATA_PATH,
            ] {
                assert!(
                    names.iter().any(|name| name == expected),
                    "missing {expected}"
                );
            }
            let mut metadata = String::new();
            archive
                .by_name(PROJECT_METADATA_PATH)
                .unwrap()
                .read_to_string(&mut metadata)
                .unwrap();
            assert!(metadata.contains("version = 1"));
            assert!(metadata.contains("machine_id = \"3dls\""));
        }

        let package = load_3mf_project(&path)
            .unwrap()
            .expect("project metadata exists");
        assert_eq!(package.project, original);
        assert_eq!(package.meshes.len(), 2);
        for (index, loaded) in package.meshes.iter().enumerate() {
            assert_eq!(loaded.triangles.len(), mesh.triangles.len());
            for (left, right) in loaded.triangles.iter().zip(&mesh.triangles) {
                for (a, b) in left.iter().zip(right) {
                    for axis in 0..3 {
                        assert!(
                            (a[axis] - b[axis]).abs() < 1e-9,
                            "model {index} geometry changed"
                        );
                    }
                }
            }
        }

        // External 3MF tools still see one placed mesh per build item.
        let external = Mesh::load(&path).unwrap();
        assert_eq!(external.triangles.len(), mesh.triangles.len() * 2);
        assert!(external.diagnose().is_manifold());

        std::fs::remove_file(&path).unwrap();
    }

    #[test]
    fn normal_3mf_has_no_project_metadata_and_bad_project_data_is_rejected() {
        let path = std::env::temp_dir().join(format!(
            "slicebear-normal-{}-{}.3mf",
            std::process::id(),
            "noproject"
        ));
        let xml = r#"<model unit="millimeter"><resources><object id="1"><mesh><vertices><vertex x="0" y="0" z="0"/><vertex x="10" y="0" z="0"/><vertex x="0" y="10" z="0"/><vertex x="0" y="0" z="10"/></vertices><triangles><triangle v1="0" v2="2" v3="1"/><triangle v1="0" v2="1" v3="3"/><triangle v1="1" v2="2" v3="3"/><triangle v1="2" v2="0" v3="3"/></triangles></mesh></object></resources><build><item objectid="1"/></build></model>"#;
        {
            let file = std::fs::File::create(&path).unwrap();
            let mut zip = zip::ZipWriter::new(file);
            zip.start_file("3D/3dmodel.model", zip::write::SimpleFileOptions::default())
                .unwrap();
            zip.write_all(xml.as_bytes()).unwrap();
            zip.finish().unwrap();
        }
        assert!(load_3mf_project(&path).unwrap().is_none());
        std::fs::remove_file(&path).unwrap();

        let mesh = Mesh::load(&crate::paths::test_model()).unwrap();
        let mut invalid = sample_project(&mesh);
        invalid.models[0].paint[0].triangle = mesh.triangles.len();
        let bad_path = std::env::temp_dir().join(format!(
            "slicebear-invalid-project-{}.3mf",
            std::process::id()
        ));
        let error = write_3mf_project(&bad_path, &invalid, &[mesh.clone(), mesh]).unwrap_err();
        assert!(error.to_string().contains("paint triangle"));
        assert!(!bad_path.exists());
    }

    #[test]
    fn binary_stl_export_is_deterministic_and_round_trips() {
        let cube = Mesh::load(&crate::paths::test_model()).unwrap();
        let mut damaged = cube.triangles.clone();
        damaged.push(cube.triangles[0]);
        let damaged = Mesh::new(damaged).unwrap();
        assert!(!damaged.diagnose().is_manifold());

        let (repaired, report) = damaged.repair();
        assert!(report.changed());
        assert!(repaired.diagnose().is_manifold());
        let first = repaired.binary_stl().unwrap();
        let second = repaired.binary_stl().unwrap();
        assert_eq!(first, second, "the same mesh must produce the same bytes");
        assert_eq!(first.len(), 84 + repaired.triangles.len() * 50);
        assert_eq!(&first[..9], b"SliceBear");
        let count = u32::from_le_bytes(first[80..84].try_into().unwrap()) as usize;
        assert_eq!(count, repaired.triangles.len());

        let path = std::env::temp_dir().join(format!(
            "slicebear-repaired-{}-repair.stl",
            std::process::id()
        ));
        repaired.write_binary_stl(&path).unwrap();
        let reloaded = Mesh::load(&path).unwrap();
        std::fs::remove_file(&path).unwrap();
        assert_eq!(reloaded.triangles.len(), cube.triangles.len());
        assert!(reloaded.diagnose().is_manifold());
        let (min, max) = reloaded.bounds();
        let (cube_min, cube_max) = cube.bounds();
        for axis in 0..3 {
            assert!((min[axis] - cube_min[axis]).abs() < 1e-4);
            assert!((max[axis] - cube_max[axis]).abs() < 1e-4);
        }
    }
}
