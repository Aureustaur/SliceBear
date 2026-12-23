//! Native eframe/egui application shell. All heavy work (mesh import, packing and
//! slicing) runs off the render thread; the UI only paints the latest state.

mod about;
mod calibration;
mod import;
mod settings;
mod setup;
mod wizard;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender};

use eframe::egui::{self, Align2, Color32, FontId, Id, LayerId, Order, RichText, Sense};
use slicebear_core::gcode::{format_cost, format_duration, RoleCategory};
use slicebear_core::machine::Envelope;
use slicebear_core::mesh::{
    self, Mesh, Project3mf, ProjectMarker3mf, ProjectMarker3mfKind, ProjectModel3mf,
    ProjectObjectOverride3mf, ProjectOrientation3mf, ProjectPackage3mf, ProjectPaint3mf,
    ProjectPaint3mfKind, ProjectPart3mf, ProjectPlate3mf, ProjectTransform3mf,
    ProjectZRangeModifier3mf, PROJECT_FORMAT_VERSION,
};
use slicebear_core::placement::{
    add_parts, merge_parts, overlapping_pairs, pack_parts, pack_plates, Orientation, PackedPart,
    PackedPlate, DEFAULT_PART_GAP_MM,
};
use slicebear_core::planar_cut::{cut_mesh_with_options, CutOptions, CutPlane, DowelSockets};
use slicebear_core::{
    benchbear, config, dispatch, slice_plate, slice_plate_painted, DispatchReport, LayerMarker,
    LayerMarkerKind, Machine, MeshDiagnostics, ObjectOverride, Overrides, PaintKind, Preset,
    PrintOutcome, RepairReport, SliceReport, SliceRequest, ZRangeModifier,
};

use crate::inventory::{Inventory, Spool, SpoolCalibration};
use crate::pages::{FilamentEdits, PrintEdits, PrinterEdits, WorkspaceTab};
use crate::prefs::{load_prefs, save_prefs, UiPrefs};
use crate::preview::{
    compute_outside_parts, draw_empty_bed_3d, draw_view_compass, view_compass_rect, BedShape,
    PreviewColor, ToolpathPreview,
};
use crate::product_link::{self, ProductInfo};
use crate::theme::{color_swatch, ThemeMode, UiPalette};
use crate::transform::{
    axis_drag_mm, bed_drag_delta, clamp_drag_offset, compose, face_normal, footprint_radius,
    largest_flat_face_normal, linear_matrix, matrix_to_euler, ortho_ray, part_center_3d,
    ray_hits_box, ray_hits_triangle, rotation_from_to, rotation_matrix, scale_drag_factor, snap_mm,
    transformed_part, PartTransform,
};
use calibration::CalibrationState;
use import::ImportPanel;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use setup::SetupState;
use wizard::WizardState;

/// What a left-drag on a part does.
#[derive(Clone, Copy, PartialEq, Eq)]
enum TransformMode {
    Move,
    Rotate,
    Scale,
}

/// Active or hovered 3D transform gizmo handle on the selected part.
#[derive(Clone, Copy, PartialEq, Eq)]
enum GizmoHandle {
    None,
    MoveX,
    MoveY,
    MoveZ,
    MovePlane,
    RotateAxis(usize),
    Scale,
}

/// What a click or drag on the model surface paints.
#[derive(Clone, Copy, PartialEq, Eq)]
enum PaintMode {
    Off,
    Support,
    Block,
    SeamPrefer,
    SeamBlock,
    Erase,
}

/// The paint label written by a brush mode. `None` means erase.
fn paint_target(mode: PaintMode) -> Option<Option<PaintKind>> {
    match mode {
        PaintMode::Off => None,
        PaintMode::Support => Some(Some(PaintKind::Support)),
        PaintMode::Block => Some(Some(PaintKind::Block)),
        PaintMode::SeamPrefer => Some(Some(PaintKind::SeamPrefer)),
        PaintMode::SeamBlock => Some(Some(PaintKind::SeamBlock)),
        PaintMode::Erase => Some(None),
    }
}

/// What the Measure tool snapped to on the model surface.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum MeasureSnap {
    Vertex,
    Edge,
    Face,
}

impl MeasureSnap {
    fn label(self) -> &'static str {
        match self {
            Self::Vertex => "vertex",
            Self::Edge => "edge",
            Self::Face => "face",
        }
    }
}

/// One caliper point in world space and the surface feature it snapped to.
#[derive(Clone, Copy, Debug, PartialEq)]
struct MeasurePoint {
    point: [f64; 3],
    snap: MeasureSnap,
}

const MEASURE_VERTEX_SNAP_PX: f32 = 10.0;
const MEASURE_EDGE_SNAP_PX: f32 = 8.0;

fn measure_delta(start: [f64; 3], end: [f64; 3]) -> [f64; 3] {
    [end[0] - start[0], end[1] - start[1], end[2] - start[2]]
}

fn measure_distance(start: [f64; 3], end: [f64; 3]) -> f64 {
    let delta = measure_delta(start, end);
    (delta[0] * delta[0] + delta[1] * delta[1] + delta[2] * delta[2]).sqrt()
}

fn measure_distance_text(start: [f64; 3], end: [f64; 3]) -> String {
    format!("{:.2} mm", measure_distance(start, end))
}

fn format_measure_axes(delta: [f64; 3]) -> String {
    let clean = |value: f64| if value.abs() < 5e-7 { 0.0 } else { value };
    format!(
        "dx {:.2}  dy {:.2}  dz {:.2} mm",
        clean(delta[0]),
        clean(delta[1]),
        clean(delta[2])
    )
}

/// Snap a ray hit on a triangle to its nearest corner, edge point or face point.
fn snap_measure_triangle(
    triangle: &[[f64; 3]; 3],
    hit: [f64; 3],
    pointer: egui::Pos2,
    project: impl Fn([f64; 3]) -> egui::Pos2,
) -> MeasurePoint {
    let screen = triangle.map(&project);
    let mut nearest_vertex: Option<(f32, [f64; 3])> = None;
    for index in 0..3 {
        let distance = screen[index].distance(pointer);
        if distance <= MEASURE_VERTEX_SNAP_PX
            && nearest_vertex.is_none_or(|(best, _)| distance < best)
        {
            nearest_vertex = Some((distance, triangle[index]));
        }
    }
    if let Some((_, point)) = nearest_vertex {
        return MeasurePoint {
            point,
            snap: MeasureSnap::Vertex,
        };
    }
    let mut nearest_edge: Option<(f32, usize, usize, f32)> = None;
    for (first, second) in [(0usize, 1usize), (1, 2), (2, 0)] {
        let a = screen[first];
        let b = screen[second];
        let segment = b - a;
        let length_sq = segment.length_sq();
        let t = if length_sq > 1e-6 {
            ((pointer - a).dot(segment) / length_sq).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let distance = pointer.distance(a + segment * t);
        if distance <= MEASURE_EDGE_SNAP_PX && nearest_edge.is_none_or(|(best, ..)| distance < best)
        {
            nearest_edge = Some((distance, first, second, t));
        }
    }
    if let Some((_, first, second, t)) = nearest_edge {
        let a = triangle[first];
        let b = triangle[second];
        return MeasurePoint {
            point: [
                a[0] + (b[0] - a[0]) * t as f64,
                a[1] + (b[1] - a[1]) * t as f64,
                a[2] + (b[2] - a[2]) * t as f64,
            ],
            snap: MeasureSnap::Edge,
        };
    }
    MeasurePoint {
        point: hit,
        snap: MeasureSnap::Face,
    }
}

fn measure_point_f32(point: [f64; 3]) -> [f32; 3] {
    [point[0] as f32, point[1] as f32, point[2] as f32]
}

fn measure_snap_color(snap: MeasureSnap) -> Color32 {
    match snap {
        MeasureSnap::Vertex => Color32::from_rgb(255, 214, 102),
        MeasureSnap::Edge => Color32::from_rgb(110, 220, 255),
        MeasureSnap::Face => Color32::from_rgb(235, 240, 245),
    }
}

/// Smooth ~140 ms camera interpolation state for preset snaps and view fits.
#[derive(Clone, Copy, Debug)]
struct CameraTween {
    start_time: f64,
    duration_s: f64,
    from_yaw: f32,
    from_pitch: f32,
    from_zoom: f32,
    from_pan: egui::Vec2,
    to_yaw: f32,
    to_pitch: f32,
    to_zoom: f32,
    to_pan: egui::Vec2,
}

impl CameraTween {
    fn sample(&self, now_s: f64) -> ((f32, f32, f32, egui::Vec2), bool) {
        let raw = if self.duration_s <= 1e-6 {
            1.0
        } else {
            ((now_s - self.start_time) / self.duration_s).clamp(0.0, 1.0)
        };
        let t = (1.0 - (1.0 - raw).powi(3)) as f32;
        let yaw_delta = ((self.to_yaw - self.from_yaw + std::f32::consts::PI)
            .rem_euclid(std::f32::consts::TAU))
            - std::f32::consts::PI;
        let yaw = self.from_yaw + yaw_delta * t;
        let pitch = self.from_pitch + (self.to_pitch - self.from_pitch) * t;
        let zoom = self.from_zoom + (self.to_zoom - self.from_zoom) * t;
        let pan = self.from_pan + (self.to_pan - self.from_pan) * t;
        ((yaw, pitch, zoom, pan), raw >= 1.0 - 1e-6)
    }
}

const TOP_PITCH: f32 = 0.02;
const FRONT_PITCH: f32 = 1.54;
/// Looking from the right side of the printer.
const SIDE_YAW: f32 = -std::f32::consts::FRAC_PI_2;
/// Looking up from under the plate. The clamps keep the pole just out of reach.
const BOTTOM_PITCH: f32 = std::f32::consts::PI - 0.02;
const PITCH_MIN: f32 = 0.02;
const PITCH_MAX: f32 = std::f32::consts::PI - 0.02;

struct MachineChoice {
    id: String,
    name: String,
    machine: Machine,
}

struct MaterialChoice {
    id: String,
    name: String,
    material: slicebear_core::Material,
}

struct Catalog {
    machines: Vec<MachineChoice>,
    materials: Vec<MaterialChoice>,
}

impl Catalog {
    fn load(config_dir: &Path) -> Result<Self, String> {
        let ids = config::machine_ids(config_dir).map_err(|error| error.to_string())?;
        if ids.is_empty() {
            return Err(format!(
                "no machine profiles in {}: add <id>.toml",
                config_dir.display()
            ));
        }
        let mut machines = Vec::with_capacity(ids.len());
        for id in ids {
            let path = config::machine_path(config_dir, &id).map_err(|error| error.to_string())?;
            let profile = config::load_machine(&path).map_err(|error| error.to_string())?;
            let name = profile.machine.name.clone();
            let machine = Machine::new(profile).map_err(|error| error.to_string())?;
            machines.push(MachineChoice { id, name, machine });
        }
        let library = config::load_materials(&config_dir.join("materials.toml"))
            .map_err(|error| error.to_string())?;
        let materials = library
            .materials
            .iter()
            .map(|(id, material)| MaterialChoice {
                id: id.clone(),
                name: material.name.clone(),
                material: material.clone(),
            })
            .collect();
        Ok(Catalog {
            machines,
            materials,
        })
    }

    fn machine(&self, id: &str) -> Option<&Machine> {
        self.machines
            .iter()
            .find(|choice| choice.id == id)
            .map(|choice| &choice.machine)
    }

    fn machine_name<'a>(&'a self, id: &'a str) -> &'a str {
        self.machines
            .iter()
            .find(|choice| choice.id == id)
            .map(|choice| choice.name.as_str())
            .unwrap_or(id)
    }

    fn material(&self, id: &str) -> Option<&slicebear_core::Material> {
        self.materials
            .iter()
            .find(|choice| choice.id == id)
            .map(|choice| &choice.material)
    }

    fn material_name<'a>(&'a self, id: &'a str) -> &'a str {
        self.materials
            .iter()
            .find(|choice| choice.id == id)
            .map(|choice| choice.name.as_str())
            .unwrap_or(id)
    }
}

/// The saved machine when the catalog holds it; otherwise Bearpole or the first
/// profile. When the catalog did not load, keep the saved id: a broken profile must
/// not overwrite the user's choice.
fn resolve_machine(catalog: Option<&Catalog>, saved: &str) -> String {
    let Some(catalog) = catalog else {
        return if saved.is_empty() {
            "bearpole".to_string()
        } else {
            saved.to_string()
        };
    };
    catalog
        .machines
        .iter()
        .find(|choice| choice.id == saved)
        .or_else(|| {
            catalog
                .machines
                .iter()
                .find(|choice| choice.id == "bearpole")
        })
        .or_else(|| catalog.machines.first())
        .map(|choice| choice.id.clone())
        .unwrap_or_else(|| "bearpole".to_string())
}

/// The saved material when the catalog holds it; otherwise PLA or the first one.
/// Keep the saved id when the catalog did not load, as for the machine.
fn resolve_material(catalog: Option<&Catalog>, saved: &str) -> String {
    let Some(catalog) = catalog else {
        return if saved.is_empty() {
            "pla".to_string()
        } else {
            saved.to_string()
        };
    };
    catalog
        .materials
        .iter()
        .find(|choice| choice.id == saved)
        .or_else(|| catalog.materials.iter().find(|choice| choice.id == "pla"))
        .or_else(|| catalog.materials.first())
        .map(|choice| choice.id.clone())
        .unwrap_or_else(|| "pla".to_string())
}

/// Print Settings belong to one machine, material and preset. Restoring them on a
/// different profile would apply speeds and supports the user did not choose there.
fn saved_print_settings(
    prefs: &UiPrefs,
    machine_id: &str,
    material_id: &str,
    preset: Preset,
) -> Option<PrintEdits> {
    prefs.print.clone().filter(|_| {
        prefs.machine == machine_id
            && prefs.material == material_id
            && Preset::parse(&prefs.preset).ok() == Some(preset)
    })
}

struct LoadedModel {
    path: PathBuf,
    /// A custom label for pieces made by Split to objects. Normal models use the path.
    label: Option<String>,
    mesh: Mesh,
    /// One support paint label per mesh triangle.
    paint: Vec<Option<PaintKind>>,
    diagnostics: MeshDiagnostics,
    repair_report: Option<RepairReport>,
}

impl LoadedModel {
    fn name(&self) -> String {
        if let Some(label) = &self.label {
            return label.clone();
        }
        self.path
            .file_name()
            .map(|name| name.to_string_lossy().to_string())
            .unwrap_or_else(|| self.path.display().to_string())
    }
}

/// How many hidden plates may keep a toolpath preview. One preview can hold many
/// megabytes, so a job with many plates must not keep one per plate. A dropped preview
/// is read back from its G-code file when the plate is shown again.
const MAX_STORED_PREVIEWS: usize = 2;

/// The slice result and view state for one plate. Moving it out while the plate is
/// active avoids cloning large toolpath previews on every switch.
#[derive(Default)]
struct PlateSlice {
    report: Option<SliceReport>,
    preview: Option<ToolpathPreview>,
    elapsed_secs: Option<f64>,
    layer: usize,
    show_layers: bool,
    settings_stale: bool,
    settings_version: u64,
    /// When this plate was last active. The oldest stored previews go first.
    used_at: u64,
}

/// One build plate after an automatic split. `models` holds indices into the app's
/// model list, and `base[i]` belongs to `models[i]`.
struct Plate {
    models: Vec<usize>,
    base: Vec<PackedPart>,
    /// User transforms for this plate, saved while another plate is active.
    transforms: Vec<PartTransform>,
    /// Layer markers for this plate, saved while another plate is active.
    markers: Vec<LayerMarker>,
    /// Per-part modifiers for this plate, keyed by local part index.
    object_overrides: BTreeMap<usize, ObjectOverride>,
    /// Per-Z-band modifiers for this plate.
    z_range_modifiers: Vec<ZRangeModifier>,
    /// The slice result, kept while another plate is active.
    slice: PlateSlice,
}

const PAUSE_MARKER_COLOR: Color32 = Color32::from_rgb(255, 174, 82);
const COLOR_CHANGE_MARKER_COLOR: Color32 = Color32::from_rgb(96, 200, 255);

fn marker_color(kind: LayerMarkerKind) -> Color32 {
    match kind {
        LayerMarkerKind::Pause => PAUSE_MARKER_COLOR,
        LayerMarkerKind::FilamentChange => COLOR_CHANGE_MARKER_COLOR,
    }
}

/// Add a marker once and keep the list sorted by layer.
fn add_layer_marker(markers: &mut Vec<LayerMarker>, layer: usize, kind: LayerMarkerKind) -> bool {
    let marker = LayerMarker { layer, kind };
    if markers.contains(&marker) {
        return false;
    }
    markers.push(marker);
    markers.sort_unstable();
    markers.dedup();
    true
}

fn remove_layer_marker(markers: &mut Vec<LayerMarker>, marker: LayerMarker) -> bool {
    let before = markers.len();
    markers.retain(|candidate| *candidate != marker);
    markers.len() != before
}

fn layer_marker_fraction(layer: usize, max_layer: usize) -> f32 {
    if max_layer == 0 {
        return 0.0;
    }
    (layer.min(max_layer) as f32 / max_layer as f32).clamp(0.0, 1.0)
}

/// Paint layer markers on the vertical or horizontal Layers scrub bar.
fn paint_layer_markers(
    painter: &egui::Painter,
    rect: egui::Rect,
    vertical: bool,
    max_layer: usize,
    markers: &[LayerMarker],
) {
    if max_layer == 0 || markers.is_empty() {
        return;
    }
    let inner = if vertical {
        rect.shrink2(egui::vec2(3.0, 8.0))
    } else {
        rect.shrink2(egui::vec2(8.0, 3.0))
    };
    for marker in markers.iter().filter(|marker| marker.layer <= max_layer) {
        let t = layer_marker_fraction(marker.layer, max_layer);
        let color = marker_color(marker.kind);
        if vertical {
            let y = inner.bottom() - t * inner.height();
            painter.line_segment(
                [
                    egui::pos2(rect.left() - 4.0, y),
                    egui::pos2(rect.right() + 4.0, y),
                ],
                egui::Stroke::new(2.5_f32, color),
            );
        } else {
            let x = inner.left() + t * inner.width();
            painter.line_segment(
                [
                    egui::pos2(x, rect.top() - 2.0),
                    egui::pos2(x, rect.bottom() + 2.0),
                ],
                egui::Stroke::new(2.5_f32, color),
            );
        }
    }
}

fn clamp_move_cursor(index: usize, move_count: usize) -> usize {
    if move_count == 0 {
        0
    } else {
        index.min(move_count - 1)
    }
}

fn step_move_cursor(current: usize, move_count: usize, delta: isize) -> usize {
    if move_count == 0 {
        return 0;
    }
    let max = move_count - 1;
    let next = (clamp_move_cursor(current, move_count) as isize + delta).clamp(0, max as isize);
    next as usize
}

fn sync_move_cursor(
    layer: usize,
    scrub_layer: &mut usize,
    move_index: &mut usize,
    move_count: usize,
) {
    if *scrub_layer != layer {
        *scrub_layer = layer;
        *move_index = 0;
    }
    *move_index = clamp_move_cursor(*move_index, move_count);
    *scrub_layer = layer;
}

fn normalize_object_override(object: usize, mut value: ObjectOverride) -> Option<ObjectOverride> {
    value.object = object;
    if value.perimeters.is_none() && value.infill_density.is_none() {
        None
    } else {
        Some(value)
    }
}

fn role_category_color(category: RoleCategory) -> Color32 {
    match category {
        RoleCategory::OuterWall => crate::preview::OUTER_WALL_COLOR,
        RoleCategory::InnerWall => crate::preview::INNER_WALL_COLOR,
        RoleCategory::Infill => crate::preview::SPARSE_INFILL_COLOR,
        RoleCategory::Solid => crate::preview::SOLID_INFILL_COLOR,
        RoleCategory::Support => crate::preview::SUPPORT_COLOR,
        RoleCategory::Travel => Color32::from_rgb(126, 176, 206),
    }
}

/// Drop the hidden previews that were seen longest ago, until only
/// `MAX_STORED_PREVIEWS` plates keep one. The active plate is never touched, so the
/// total stays at most `MAX_STORED_PREVIEWS + 1`.
fn trim_stored_previews(plates: &mut [Plate], active: usize) {
    let mut stored: Vec<(u64, usize)> = plates
        .iter()
        .enumerate()
        .filter(|(index, plate)| *index != active && plate.slice.preview.is_some())
        .map(|(index, plate)| (plate.slice.used_at, index))
        .collect();
    let excess = stored.len().saturating_sub(MAX_STORED_PREVIEWS);
    if excess == 0 {
        return;
    }
    stored.sort_unstable();
    for (_, index) in stored.into_iter().take(excess) {
        plates[index].slice.preview = None;
    }
}

/// A background re-read of a saved G-code file. It runs when a plate's preview was
/// dropped to save memory, so the plate does not need a new slice.
struct PreviewReload {
    path: PathBuf,
    rx: Receiver<Result<ToolpathPreview, String>>,
}

enum LoadResult {
    Model(LoadedModel),
    Project {
        path: PathBuf,
        package: ProjectPackage3mf,
    },
}

type LoadMessage = Result<LoadResult, String>;

/// Plater settings kept in a project next to the print overrides.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
struct ProjectWorkspace {
    adaptive: bool,
    supports: bool,
    brim: bool,
    brim_width_mm: f64,
    wall_ordering: String,
    perimeter_engine: String,
    reverse_on_odd_overhangs: bool,
    scarf_seams: bool,
    scarf_length_mm: f64,
    scarf_steps: u32,
    seam_position: String,
    auto_repair: bool,
    gap_mm: f64,
}

impl Default for ProjectWorkspace {
    fn default() -> Self {
        Self {
            adaptive: false,
            supports: false,
            brim: false,
            brim_width_mm: 5.0,
            wall_ordering: String::new(),
            perimeter_engine: String::new(),
            reverse_on_odd_overhangs: false,
            scarf_seams: false,
            scarf_length_mm: 0.0,
            scarf_steps: 0,
            seam_position: String::new(),
            auto_repair: true,
            gap_mm: DEFAULT_PART_GAP_MM,
        }
    }
}
type SliceMessage = Result<(SliceReport, ToolpathPreview), String>;
type PackMessage = (u64, Result<Vec<PackedPlate>, String>);
type DispatchMessage = Result<DispatchReport, String>;

enum UndoAction {
    Remove {
        index: usize,
        model: Box<LoadedModel>,
    },
    Clear {
        models: Vec<LoadedModel>,
    },
    Split {
        index: usize,
        original: Box<LoadedModel>,
        pieces: usize,
    },
    Cut {
        index: usize,
        original: Box<LoadedModel>,
        pieces: usize,
    },
}

impl UndoAction {
    /// Put the model list back the way it was before remove, clear, or split.
    /// Returns the notice text and the matching redo action.
    fn restore(self, models: &mut Vec<LoadedModel>) -> (&'static str, Option<RedoAction>) {
        match self {
            UndoAction::Remove { index, model } => {
                let index = index.min(models.len());
                models.insert(index, *model);
                (
                    "Restored the removed part",
                    Some(RedoAction::Remove { index }),
                )
            }
            UndoAction::Clear {
                models: cleared_models,
            } => {
                *models = cleared_models;
                ("Restored the cleared plate", Some(RedoAction::Clear))
            }
            UndoAction::Split {
                index,
                original,
                pieces,
            } => {
                let index = index.min(models.len());
                let end = index.saturating_add(pieces).min(models.len());
                let redo = if end > index {
                    let removed: Vec<LoadedModel> = models
                        .splice(index..end, std::iter::once(*original))
                        .collect();
                    Some(RedoAction::Split {
                        index,
                        pieces: removed,
                    })
                } else {
                    models.insert(index, *original);
                    None
                };
                ("Restored the unsplit part", redo)
            }
            UndoAction::Cut {
                index,
                original,
                pieces,
            } => {
                let index = index.min(models.len());
                let end = index.saturating_add(pieces).min(models.len());
                let redo = if end > index {
                    let removed: Vec<LoadedModel> = models
                        .splice(index..end, std::iter::once(*original))
                        .collect();
                    Some(RedoAction::Cut {
                        index,
                        pieces: removed,
                    })
                } else {
                    models.insert(index, *original);
                    None
                };
                ("Restored the uncut part", redo)
            }
        }
    }
}

enum RedoAction {
    Remove {
        index: usize,
    },
    Clear,
    Split {
        index: usize,
        pieces: Vec<LoadedModel>,
    },
    Cut {
        index: usize,
        pieces: Vec<LoadedModel>,
    },
}

impl RedoAction {
    /// Reapply a model-list action after undo. Returns the notice text and the
    /// matching undo action when the model list still fits the action.
    fn apply(self, models: &mut Vec<LoadedModel>) -> Option<(&'static str, UndoAction)> {
        match self {
            RedoAction::Remove { index } => {
                if index >= models.len() {
                    return None;
                }
                let model = Box::new(models.remove(index));
                Some((
                    "Removed the part again",
                    UndoAction::Remove { index, model },
                ))
            }
            RedoAction::Clear => {
                let cleared = std::mem::take(models);
                Some((
                    "Cleared the plate again",
                    UndoAction::Clear { models: cleared },
                ))
            }
            RedoAction::Split { index, pieces } => {
                if index >= models.len() || pieces.is_empty() {
                    return None;
                }
                let original = Box::new(models.remove(index));
                let count = pieces.len();
                models.splice(index..index, pieces);
                Some((
                    "Split the part again",
                    UndoAction::Split {
                        index,
                        original,
                        pieces: count,
                    },
                ))
            }
            RedoAction::Cut { index, pieces } => {
                if index >= models.len() || pieces.is_empty() {
                    return None;
                }
                let original = Box::new(models.remove(index));
                let count = pieces.len();
                models.splice(index..index, pieces);
                Some((
                    "Cut the part again",
                    UndoAction::Cut {
                        index,
                        original,
                        pieces: count,
                    },
                ))
            }
        }
    }
}

/// Replace one model with one model per connected shell. Each piece keeps the source
/// path, gets a numbered label, and keeps the support paint for its triangles.
fn split_loaded_model(model: &LoadedModel) -> Vec<LoadedModel> {
    let parts = slicebear_core::split_components_indexed(&model.mesh);
    let total = parts.len();
    let base_name = model.name();
    parts
        .into_iter()
        .enumerate()
        .map(|(index, (mesh, sources))| {
            let paint = sources
                .into_iter()
                .map(|source| model.paint.get(source).copied().flatten())
                .collect();
            LoadedModel {
                path: model.path.clone(),
                label: Some(format!("{base_name} ({}/{total})", index + 1)),
                paint,
                diagnostics: mesh.diagnose(),
                repair_report: None,
                mesh,
            }
        })
        .collect()
}

/// Apply Split to objects to a model list. Returns the piece count and the undo action
/// when the model has at least two connected shells.
fn split_models_at(models: &mut Vec<LoadedModel>, index: usize) -> Option<(usize, UndoAction)> {
    let model = models.get(index)?;
    let pieces = split_loaded_model(model);
    if pieces.len() <= 1 {
        return None;
    }
    let original = models.remove(index);
    let count = pieces.len();
    models.splice(index..index, pieces);
    Some((
        count,
        UndoAction::Split {
            index,
            original: Box::new(original),
            pieces: count,
        },
    ))
}

struct CutDialog {
    model_index: usize,
    normal: [f64; 3],
    distance: f64,
    dowel_sockets: bool,
    socket_count: usize,
    socket_diameter_mm: f64,
    socket_depth_mm: f64,
    error: Option<String>,
}

fn cut_options_from_dialog(dialog: &CutDialog) -> CutOptions {
    CutOptions {
        dowel_sockets: dialog.dowel_sockets.then_some(DowelSockets {
            count: dialog.socket_count,
            diameter_mm: dialog.socket_diameter_mm,
            depth_mm: dialog.socket_depth_mm,
        }),
    }
}

fn cut_plane_span(mesh: &Mesh, normal: [f64; 3]) -> Option<(f64, f64)> {
    if !normal.iter().all(|value| value.is_finite()) {
        return None;
    }
    let length = (normal[0] * normal[0] + normal[1] * normal[1] + normal[2] * normal[2]).sqrt();
    if length <= 1e-12 {
        return None;
    }
    let unit = [normal[0] / length, normal[1] / length, normal[2] / length];
    let mut min = f64::INFINITY;
    let mut max = f64::NEG_INFINITY;
    for triangle in &mesh.triangles {
        for &point in triangle {
            let value = unit[0] * point[0] + unit[1] * point[1] + unit[2] * point[2];
            min = min.min(value);
            max = max.max(value);
        }
    }
    Some((min, max))
}

fn cut_loaded_model_with_options(
    model: &LoadedModel,
    plane: &CutPlane,
    options: &CutOptions,
) -> Result<Vec<LoadedModel>, String> {
    let (negative, positive) =
        cut_mesh_with_options(&model.mesh, plane, options).map_err(|error| error.to_string())?;
    let base_name = model.name();
    let pieces = [negative, positive];
    let total = pieces.len();
    Ok(pieces
        .into_iter()
        .enumerate()
        .map(|(index, mesh)| {
            let diagnostics = mesh.diagnose();
            let paint = vec![None; mesh.triangles.len()];
            LoadedModel {
                path: model.path.clone(),
                label: Some(format!("{base_name} ({}/{total})", index + 1)),
                paint,
                diagnostics,
                repair_report: None,
                mesh,
            }
        })
        .collect())
}

fn cut_models_at_with_options(
    models: &mut Vec<LoadedModel>,
    index: usize,
    plane: &CutPlane,
    options: &CutOptions,
) -> Result<UndoAction, String> {
    let model = models
        .get(index)
        .ok_or_else(|| "Choose a part to cut".to_string())?;
    let pieces = cut_loaded_model_with_options(model, plane, options)?;
    let original = models.remove(index);
    let count = pieces.len();
    models.splice(index..index, pieces);
    Ok(UndoAction::Cut {
        index,
        original: Box::new(original),
        pieces: count,
    })
}

enum SaveSource {
    Gcode {
        saved: PathBuf,
    },
    Mesh {
        mesh: Mesh,
        folder: PathBuf,
    },
    Project {
        project: Box<Project3mf>,
        meshes: Vec<Mesh>,
        folder: PathBuf,
    },
}

struct SavePrompt {
    source: SaveSource,
    target: String,
    error: Option<String>,
}

impl SavePrompt {
    fn is_mesh(&self) -> bool {
        matches!(self.source, SaveSource::Mesh { .. })
    }

    fn is_project(&self) -> bool {
        matches!(self.source, SaveSource::Project { .. })
    }

    fn extension(&self) -> &'static str {
        match self.source {
            SaveSource::Gcode { .. } => "gcode",
            SaveSource::Mesh { .. } => "stl",
            SaveSource::Project { .. } => "3mf",
        }
    }
}

fn resolve_save_target(prompt: &SavePrompt) -> Result<PathBuf, String> {
    let text = prompt.target.trim();
    if text.is_empty() {
        return Err("Type a file name".to_string());
    }
    let mut target = PathBuf::from(text);
    if target.extension().is_none() {
        target.set_extension(prompt.extension());
    }
    if target.is_relative() {
        let folder = match &prompt.source {
            SaveSource::Gcode { saved } => saved.parent(),
            SaveSource::Mesh { folder, .. } | SaveSource::Project { folder, .. } => {
                Some(folder.as_path())
            }
        };
        if let Some(folder) = folder {
            target = folder.join(target);
        }
    }
    if target.file_name().is_none() {
        return Err("Choose a file name".to_string());
    }
    Ok(target)
}

fn save_mesh_target(mesh: &Mesh, target: &Path) -> Result<(), String> {
    mesh.write_binary_stl(target)
        .map_err(|error| error.to_string())
}

/// Rebuild the model list and plates from project metadata and the raw 3MF meshes.
fn restore_project_geometry(
    path: &Path,
    project: &Project3mf,
    raw_meshes: &[Mesh],
) -> Result<(Vec<LoadedModel>, Vec<Plate>), String> {
    let mut loaded_models = Vec::with_capacity(project.models.len());
    for (index, (model_meta, raw_mesh)) in project.models.iter().zip(raw_meshes.iter()).enumerate()
    {
        if model_meta.triangles != raw_mesh.triangles.len() {
            return Err(format!(
                "Model {index} has {} triangles but the geometry has {}",
                model_meta.triangles,
                raw_mesh.triangles.len()
            ));
        }
        let mut paint = vec![None; raw_mesh.triangles.len()];
        for entry in &model_meta.paint {
            let Some(slot) = paint.get_mut(entry.triangle) else {
                return Err(format!(
                    "Model {index} paint triangle {} is out of range",
                    entry.triangle
                ));
            };
            *slot = Some(match entry.kind {
                ProjectPaint3mfKind::Support => PaintKind::Support,
                ProjectPaint3mfKind::Block => PaintKind::Block,
                ProjectPaint3mfKind::SeamPrefer => PaintKind::SeamPrefer,
                ProjectPaint3mfKind::SeamBlock => PaintKind::SeamBlock,
            });
        }
        let model_path = if model_meta.path.trim().is_empty() {
            path.to_path_buf()
        } else {
            PathBuf::from(&model_meta.path)
        };
        loaded_models.push(LoadedModel {
            path: model_path,
            label: model_meta.label.clone(),
            mesh: raw_mesh.clone(),
            paint,
            diagnostics: raw_mesh.diagnose(),
            repair_report: None,
        });
    }

    let mut placed = vec![false; raw_meshes.len()];
    let mut restored_plates = Vec::with_capacity(project.plates.len());
    for (plate_index, plate_meta) in project.plates.iter().enumerate() {
        let mut model_indices = Vec::with_capacity(plate_meta.parts.len());
        let mut base = Vec::with_capacity(plate_meta.parts.len());
        let mut transforms = Vec::with_capacity(plate_meta.parts.len());
        for part in &plate_meta.parts {
            let Some(raw_mesh) = raw_meshes.get(part.model) else {
                return Err(format!(
                    "Plate {} references missing model {}",
                    plate_index + 1,
                    part.model
                ));
            };
            if placed[part.model] {
                return Err(format!("Model {} is placed more than once", part.model));
            }
            placed[part.model] = true;
            let transform = ui_transform(&part.transform);
            if transform
                .scale_xyz
                .iter()
                .any(|scale| !scale.is_finite() || *scale <= 0.0)
            {
                return Err(format!("Part '{}' has an invalid scale", part.name));
            }
            let mut part_mesh = raw_mesh
                .transformed(&part.orientation.matrix, [0.0, 0.0, 0.0])
                .map_err(|error| format!("Cannot rebuild part '{}': {error}", part.name))?;
            part_mesh.drop_to_bed();
            part_mesh.place(part.position_mm);
            model_indices.push(part.model);
            base.push(PackedPart {
                name: part.name.clone(),
                mesh: part_mesh,
                footprint_mm: part.footprint_mm,
                position_mm: part.position_mm,
                orientation: ui_orientation(&part.orientation),
            });
            transforms.push(transform);
        }
        let mut markers = Vec::with_capacity(plate_meta.markers.len());
        for marker in &plate_meta.markers {
            markers.push(LayerMarker {
                layer: marker.layer,
                kind: match marker.kind {
                    ProjectMarker3mfKind::Pause => LayerMarkerKind::Pause,
                    ProjectMarker3mfKind::FilamentChange => LayerMarkerKind::FilamentChange,
                },
            });
        }
        let mut object_overrides = BTreeMap::new();
        for entry in &plate_meta.object_overrides {
            if entry.object >= plate_meta.parts.len() {
                return Err(format!(
                    "Plate {} override references missing part {}",
                    plate_index + 1,
                    entry.object
                ));
            }
            object_overrides.insert(
                entry.object,
                ObjectOverride {
                    object: entry.object,
                    perimeters: entry.perimeters,
                    infill_density: entry.infill_density,
                },
            );
        }
        let z_range_modifiers = plate_meta
            .z_range_modifiers
            .iter()
            .map(|range| ZRangeModifier {
                z_min_mm: range.z_min_mm,
                z_max_mm: range.z_max_mm,
                layer_height_mm: range.layer_height_mm,
                perimeters: range.perimeters,
                infill_density: range.infill_density,
            })
            .collect();
        restored_plates.push(Plate {
            models: model_indices,
            base,
            transforms,
            markers,
            object_overrides,
            z_range_modifiers,
            slice: PlateSlice::default(),
        });
    }
    if let Some(unplaced) = placed.iter().position(|placed| !*placed) {
        return Err(format!("Model {unplaced} is not placed on any plate"));
    }

    Ok((loaded_models, restored_plates))
}

fn toml_project_value<T: Serialize>(value: &T) -> Result<toml::Value, String> {
    let text = toml::to_string(value)
        .map_err(|error| format!("Cannot encode project settings: {error}"))?;
    toml::from_str(&text).map_err(|error| format!("Cannot encode project settings: {error}"))
}

fn from_toml_project_value<T: DeserializeOwned>(value: &toml::Value) -> Result<T, String> {
    let text = toml::to_string(value)
        .map_err(|error| format!("Cannot decode project settings: {error}"))?;
    toml::from_str(&text).map_err(|error| format!("Cannot decode project settings: {error}"))
}

fn project_orientation(orientation: &Orientation) -> ProjectOrientation3mf {
    ProjectOrientation3mf {
        matrix: orientation.matrix,
        overhang_mm2: orientation.overhang_mm2,
        support_mm3: orientation.support_mm3,
        contact_mm2: orientation.contact_mm2,
        center_of_mass_height_mm: orientation.center_of_mass_height_mm,
        height_mm: orientation.height_mm,
    }
}

fn ui_orientation(orientation: &ProjectOrientation3mf) -> Orientation {
    Orientation {
        matrix: orientation.matrix,
        overhang_mm2: orientation.overhang_mm2,
        support_mm3: orientation.support_mm3,
        contact_mm2: orientation.contact_mm2,
        center_of_mass_height_mm: orientation.center_of_mass_height_mm,
        height_mm: orientation.height_mm,
    }
}

fn project_transform(transform: &PartTransform) -> ProjectTransform3mf {
    ProjectTransform3mf {
        offset_mm: transform.offset_mm,
        rotation_deg: transform.rotation_deg,
        scale_xyz: transform.scale_xyz,
        mirror: transform.mirror,
        lift_mm: transform.lift_mm,
    }
}

fn ui_transform(transform: &ProjectTransform3mf) -> PartTransform {
    PartTransform {
        offset_mm: transform.offset_mm,
        rotation_deg: transform.rotation_deg,
        scale_xyz: transform.scale_xyz,
        mirror: transform.mirror,
        lift_mm: transform.lift_mm,
    }
}

fn column_matrix_multiply(a: &[[f64; 3]; 3], b: &[[f64; 3]; 3]) -> [[f64; 3]; 3] {
    let mut out = [[0.0; 3]; 3];
    for (row, slot) in out.iter_mut().enumerate() {
        for (column, value) in slot.iter_mut().enumerate() {
            *value = (0..3).map(|k| a[row][k] * b[k][column]).sum();
        }
    }
    out
}

fn column_matrix_vector(matrix: &[[f64; 3]; 3], vector: [f64; 3]) -> [f64; 3] {
    [
        matrix[0][0] * vector[0] + matrix[0][1] * vector[1] + matrix[0][2] * vector[2],
        matrix[1][0] * vector[0] + matrix[1][1] * vector[1] + matrix[1][2] * vector[2],
        matrix[2][0] * vector[0] + matrix[2][1] * vector[1] + matrix[2][2] * vector[2],
    ]
}

/// 3MF row-vector transform from the raw model mesh to the placed part mesh.
fn build_transform_for(
    raw: &Mesh,
    base: &PackedPart,
    transform: &PartTransform,
) -> Result<[f64; 12], String> {
    let oriented = raw
        .transformed(&base.orientation.matrix, [0.0, 0.0, 0.0])
        .map_err(|error| error.to_string())?;
    let (oriented_min, oriented_max) = oriented.bounds();
    let oriented_center = [
        (oriented_min[0] + oriented_max[0]) * 0.5,
        (oriented_min[1] + oriented_max[1]) * 0.5,
    ];
    let base_translation = [
        base.position_mm[0] - oriented_center[0],
        base.position_mm[1] - oriented_center[1],
        -oriented_min[2],
    ];
    let linear = linear_matrix(transform);
    let placed = if transform.is_identity() {
        base.mesh.clone()
    } else {
        base.mesh
            .transformed(&linear, [0.0, 0.0, 0.0])
            .map_err(|error| error.to_string())?
    };
    let (placed_min, placed_max) = placed.bounds();
    let placed_center = [
        (placed_min[0] + placed_max[0]) * 0.5,
        (placed_min[1] + placed_max[1]) * 0.5,
    ];
    let target = [
        base.position_mm[0] + transform.offset_mm[0],
        base.position_mm[1] + transform.offset_mm[1],
    ];
    let shifted_base = column_matrix_vector(&linear, base_translation);
    let translation = [
        shifted_base[0] + target[0] - placed_center[0],
        shifted_base[1] + target[1] - placed_center[1],
        shifted_base[2] - placed_min[2] + transform.lift_mm,
    ];
    let matrix = column_matrix_multiply(&linear, &base.orientation.matrix);
    Ok([
        matrix[0][0],
        matrix[1][0],
        matrix[2][0],
        matrix[0][1],
        matrix[1][1],
        matrix[2][1],
        matrix[0][2],
        matrix[1][2],
        matrix[2][2],
        translation[0],
        translation[1],
        translation[2],
    ])
}

fn load_model_file(path: PathBuf, auto_repair: bool) -> Result<LoadedModel, String> {
    Mesh::load(&path)
        .map(|raw_mesh| {
            let (mesh, diagnostics, repair_report) = if auto_repair {
                let (repaired, report) = raw_mesh.repair();
                let after = report.after.clone();
                let kept = report.changed().then_some(report);
                (repaired, after, kept)
            } else {
                let diag = raw_mesh.diagnose();
                (raw_mesh, diag, None)
            };
            let paint = vec![None; mesh.triangles.len()];
            LoadedModel {
                path,
                label: None,
                mesh,
                paint,
                diagnostics,
                repair_report,
            }
        })
        .map_err(|error| error.to_string())
}

fn suggested_project_name(models: &[LoadedModel]) -> String {
    let raw = models
        .first()
        .map(|model| {
            model.label.clone().unwrap_or_else(|| {
                model
                    .path
                    .file_stem()
                    .map(|stem| stem.to_string_lossy().into_owned())
                    .unwrap_or_else(|| "slicebear-project".to_string())
            })
        })
        .unwrap_or_else(|| "slicebear-project".to_string());
    let mut clean = String::new();
    for character in raw.chars() {
        if character.is_ascii_alphanumeric() || matches!(character, '-' | '_') {
            clean.push(character);
        } else if !clean.is_empty() && !clean.ends_with('_') {
            clean.push('_');
        }
    }
    let clean = clean.trim_matches('_');
    let base = if clean.is_empty() {
        "slicebear-project"
    } else {
        clean
    };
    format!("{base}.3mf")
}

/// File name for an exported STL, derived from the model name or split label.
fn suggested_stl_name(model: &LoadedModel) -> String {
    let raw = model.label.clone().unwrap_or_else(|| {
        model
            .path
            .file_stem()
            .map(|stem| stem.to_string_lossy().into_owned())
            .unwrap_or_else(|| "model".to_string())
    });
    let mut clean = String::new();
    for character in raw.chars() {
        if character.is_ascii_alphanumeric() || matches!(character, '-' | '_') {
            clean.push(character);
        } else if !clean.is_empty() && !clean.ends_with('_') {
            clean.push('_');
        }
    }
    let clean = clean.trim_matches('_');
    let base = if clean.is_empty() { "model" } else { clean };
    format!("{base}.stl")
}

/// A short label for the profile's dispatch target. The label never contains an API key.
fn network_destination(network: &config::Network) -> Option<String> {
    match network.protocol.as_str() {
        "local_export" => network
            .output_dir
            .as_deref()
            .map(str::trim)
            .filter(|folder| !folder.is_empty())
            .map(|folder| format!("Local folder: {folder}")),
        "moonraker" => http_destination("Moonraker", network),
        "octoprint" => http_destination("OctoPrint", network),
        _ => None,
    }
}

fn http_destination(label: &str, network: &config::Network) -> Option<String> {
    let host = network
        .host
        .as_deref()
        .map(str::trim)
        .filter(|host| host.starts_with("http://") || host.starts_with("https://"))?;
    let port = network.port.map(|port| format!(", port {port}"));
    Some(format!("{label} at {host}{}", port.unwrap_or_default()))
}

/// Two short lines for the part info: the support estimate that decides
/// auto-orientation, then the numbers that break the tie.
fn orientation_lines(orientation: &Orientation) -> (String, String) {
    (
        format!("Support estimate {:.0} mm³", orientation.support_mm3),
        format!(
            "Overhang {:.0} mm², contact {:.0} mm², height {:.1} mm",
            orientation.overhang_mm2, orientation.contact_mm2, orientation.height_mm
        ),
    )
}

/// When the next printer status check is due.
fn now_plus_ten_seconds() -> std::time::Instant {
    std::time::Instant::now() + std::time::Duration::from_secs(10)
}

/// One line for the live printer state. The label never contains an API key.
fn status_text(status: &dispatch::PrinterStatus) -> String {
    let job = status.job.as_deref().unwrap_or("no file");
    match status.progress {
        Some(progress) => format!(
            "{}: {} {:.0}%",
            status.state,
            job,
            progress.clamp(0.0, 1.0) * 100.0
        ),
        None => format!("{}: {}", status.state, job),
    }
}

/// Copy a staged slice file to a user-chosen destination on drive without deleting
/// the staged copy, so the user can both Save to Drive and Send to Printer in any order.
fn copy_slice_to_target(saved: &Path, target: &Path) -> Result<(), String> {
    if saved == target {
        return Ok(());
    }
    if let Some(folder) = target
        .parent()
        .filter(|folder| !folder.as_os_str().is_empty())
    {
        std::fs::create_dir_all(folder)
            .map_err(|error| format!("Cannot create {}: {error}", folder.display()))?;
    }
    std::fs::copy(saved, target)
        .map_err(|error| format!("Cannot save {}: {error}", target.display()))?;
    Ok(())
}

#[derive(Clone)]
enum Notice {
    Info(String),
    Error(String),
}

/// The add/edit form for one spool. `id` is `None` for a new spool.
struct SpoolEdit {
    id: Option<u64>,
    name: String,
    material: String,
    color_name: String,
    color: String,
    full_g: f64,
    remaining_g: f64,
    link: String,
    defaults: SpoolCalibration,
    machines: BTreeMap<String, SpoolCalibration>,
    edit_scope: String,
}

impl SpoolEdit {
    fn new(material: &str, machine_id: &str) -> Self {
        let base = Spool::default();
        Self {
            id: None,
            name: String::new(),
            material: material.to_string(),
            color_name: String::new(),
            color: base.color,
            full_g: base.full_g,
            remaining_g: base.remaining_g,
            link: String::new(),
            defaults: SpoolCalibration::default(),
            machines: BTreeMap::new(),
            edit_scope: machine_id.to_string(),
        }
    }

    fn from_spool(spool: &Spool, machine_id: &str) -> Self {
        Self {
            id: Some(spool.id),
            name: spool.name.clone(),
            material: spool.material.clone(),
            color_name: spool.color_name.clone(),
            color: spool.color.clone(),
            full_g: spool.full_g,
            remaining_g: spool.remaining_g,
            link: spool.link.clone(),
            defaults: spool.default_calibration(),
            machines: spool.machines.clone(),
            edit_scope: machine_id.to_string(),
        }
    }

    fn into_spool(self) -> Spool {
        let mut spool = Spool {
            id: self.id.unwrap_or(0),
            name: self.name.trim().to_string(),
            material: self.material.trim().to_string(),
            color_name: self.color_name.trim().to_string(),
            color: self.color,
            full_g: self.full_g,
            remaining_g: self.remaining_g,
            link: self.link.trim().to_string(),
            machines: self.machines,
            ..Spool::default()
        };
        spool.set_default_calibration(self.defaults);
        if spool.name.is_empty() {
            spool.name = "Unnamed spool".to_string();
        }
        spool.normalize();
        spool
    }
}

pub struct SliceBearApp {
    config_dir: PathBuf,
    catalog: Option<Catalog>,
    catalog_error: Option<String>,
    /// Values that differ from the shipped profile, shown until dismissed.
    profile_drift: Option<String>,
    /// The machine-picker label while the active file is the shipped example.
    profile_example: Option<&'static str>,
    machine_id: String,
    material_id: String,
    preset: Preset,
    auto_prepare: bool,
    adaptive: bool,
    supports: bool,
    brim: bool,
    brim_width_mm: f64,
    wall_ordering: String,
    perimeter_engine: String,
    reverse_on_odd_overhangs: bool,
    scarf_seams: bool,
    scarf_length_mm: f64,
    scarf_steps: u32,
    seam_position: String,
    view_yaw: f32,
    view_pitch: f32,
    view_zoom: f32,
    view_pan: egui::Vec2,
    camera_tween: Option<CameraTween>,
    /// World point kept under the canvas centre while an orbit drag is active.
    orbit_focus: Option<[f32; 3]>,
    view_rect: egui::Rect,
    logo: Option<egui::TextureHandle>,
    gap_mm: f64,
    add_path: String,
    models: Vec<LoadedModel>,
    /// The automatic split. Empty while a new pack is running.
    plates: Vec<Plate>,
    /// Index into `plates` for the plate shown in the Plater.
    active_plate: usize,
    /// Order stamp for plate switches, used to evict the oldest stored previews.
    plate_use_clock: u64,
    selected: Option<usize>,
    packed: Vec<PackedPart>,
    /// The packer's output before the user's transforms are baked in.
    packed_base: Vec<PackedPart>,
    transforms: Vec<PartTransform>,
    transform_mode: TransformMode,
    /// When set, editing one scale axis changes all three together.
    scale_uniform: bool,
    transform_undo: Vec<Vec<PartTransform>>,
    transform_redo: Vec<Vec<PartTransform>>,
    drag_part: Option<usize>,
    gizmo_handle: GizmoHandle,
    hovered_gizmo: GizmoHandle,
    /// Ring axis chosen at the start of a rotate drag.
    rotate_axis: usize,
    rotate_snap: bool,
    rotate_start_angle: f64,
    rotate_base_deg: f64,
    drag_start_offset: [f64; 2],
    drag_start_lift: f64,
    /// The next click in the viewport places the picked face on the bed.
    pending_face: bool,
    show_overhangs: bool,
    part_context_menu: Option<(egui::Pos2, usize)>,
    cut_dialog: Option<CutDialog>,
    paint_mode: PaintMode,
    paint_brush_mm: f64,
    painting: bool,
    measure_mode: bool,
    measure_start: Option<MeasurePoint>,
    measure_end: Option<MeasurePoint>,
    measure_hover: Option<MeasurePoint>,
    pack_error: Option<String>,
    mesh_generation: u64,
    cached_outside: Vec<usize>,
    cached_overlaps: Vec<(usize, usize)>,
    preview: Option<ToolpathPreview>,
    preview_generation: u64,
    /// A preview being read back from a saved G-code file.
    preview_reload: Option<PreviewReload>,
    gl_renderer: Option<crate::gl_view::ToolpathGlRenderer>,
    model_renderer: Option<crate::gl_view::ModelGlRenderer>,
    report: Option<SliceReport>,
    layer: usize,
    /// Active move in the selected layer, for the intra-layer scrubber.
    move_index: usize,
    /// Layer the move cursor belongs to, so a layer change resets it.
    scrub_layer: usize,
    /// Pause and filament change markers for the active plate.
    markers: Vec<LayerMarker>,
    /// Per-part modifiers for the active plate, keyed by local part index.
    object_overrides: BTreeMap<usize, ObjectOverride>,
    /// Per-Z-band modifiers for the active plate.
    z_range_modifiers: Vec<ZRangeModifier>,
    load_tx: Sender<LoadMessage>,
    load_rx: Receiver<LoadMessage>,
    pending_loads: usize,
    pack_tx: Sender<PackMessage>,
    pack_rx: Receiver<PackMessage>,
    pack_generation: u64,
    pack_due: Option<std::time::Instant>,
    packing: bool,
    pack_fit: bool,
    repaint: egui::Context,
    slice_rx: Option<Receiver<SliceMessage>>,
    slicing: bool,
    slice_started: Option<std::time::Instant>,
    slice_elapsed_secs: Option<f64>,
    slice_canceled: bool,
    slice_temp: Option<PathBuf>,
    slice_output: Option<PathBuf>,
    send_after_slice: bool,
    slice_seq: u64,
    calibration: CalibrationState,
    wizard_open: bool,
    wizard: WizardState,
    /// True while the guided Setup & Tune window is open.
    setup_open: bool,
    /// Page and entered results for the guided setup.
    setup: SetupState,
    save_prompt: Option<SavePrompt>,
    dispatch_rx: Option<Receiver<DispatchMessage>>,
    dispatch_saved: Option<PathBuf>,
    auto_start_on_send: bool,
    auto_repair: bool,
    spools_tab_enabled: bool,
    benchbear_auto_sync: bool,
    benchbear_log_jobs: bool,
    benchbear_sync_job_completion: bool,
    benchbear_url: String,
    benchbear_detected: Option<bool>,
    benchbear_boot_checked: bool,
    benchbear_rx: Option<Receiver<Result<(bool, String), String>>>,
    benchbear_job_rxs: Vec<Receiver<Result<String, String>>>,
    benchbear_status: Option<String>,
    /// The spool and grams to subtract when a send starts a print.
    pending_stock: Option<(u64, f64)>,
    /// What the printer last said it was doing, and when to ask again.
    printer_status: Option<dispatch::PrinterStatus>,
    printer_error: Option<String>,
    status_rx: Option<Receiver<Result<Option<dispatch::PrinterStatus>, String>>>,
    status_poll_at: Option<std::time::Instant>,
    browse_open: bool,
    browse_dir: PathBuf,
    browse_name: String,
    settings_stale: bool,
    settings_version: u64,
    slice_settings_version: u64,
    show_layers: bool,
    layers_3d: bool,
    show_travel: bool,
    /// How the layer preview colours moves: role, layer height, melt rate, cooling or arcs.
    preview_color: PreviewColor,
    legend_open: bool,
    active_tab: WorkspaceTab,
    theme_mode: ThemeMode,
    check_updates_on_launch: bool,
    update_status: about::UpdateStatus,
    update_rx: Option<std::sync::mpsc::Receiver<about::UpdateEvent>>,
    print_edits: PrintEdits,
    filament_edits: FilamentEdits,
    printer_edits: PrinterEdits,
    inventory: Inventory,
    inventory_path: Option<PathBuf>,
    inventory_open: bool,
    spool_edit: Option<SpoolEdit>,
    spool_delete: Option<u64>,
    link_fetch: Option<Receiver<Result<ProductInfo, String>>>,
    link_error: Option<String>,
    /// State of the "Import from another slicer" panel on the Printers tab.
    import_panel: ImportPanel,
    firmware_sync: crate::views::firmware_sync::FirmwareSyncState,
    mod_wizard: crate::views::mod_wizard::ModWizardState,
    undo: Option<UndoAction>,
    redo: Option<RedoAction>,
    focus_add_path: bool,
    notice: Option<Notice>,
    /// True while the keyboard-shortcut sheet is open.
    shortcuts_open: bool,
    /// True while the Clear plate button waits for a second click.
    confirm_clear: bool,
    /// Interface text scale, kept in the session prefs.
    ui_scale: f32,
    /// The settings state written to disk, and when it last changed.
    seen_prefs: UiPrefs,
    prefs_changed_at: Option<std::time::Instant>,
}

/// Every key the app answers to. Keep this list in step with `process_shortcuts`,
/// `apply_part_keys` and the camera keys in `central_panel`.
const SHORTCUTS: &[(&str, &str)] = &[
    ("Ctrl+Enter", "Slice the plate"),
    (
        "Ctrl+Shift+Enter",
        "Slice the plate, then send it to the printer",
    ),
    ("Ctrl+O", "Focus the mesh path field"),
    ("Ctrl+D", "Duplicate the selected model"),
    (
        "Ctrl+Z / Ctrl+Y",
        "Undo or redo a transform, split, remove or clear",
    ),
    ("Delete", "Remove the selected model"),
    ("F", "Fit the whole view"),
    ("Z", "Fit the selected model"),
    ("M / R / S", "Move, rotate or scale the selected model"),
    ("Shift+F", "Place a face on the bed"),
    ("T", "Measure the distance between two points on the model"),
    ("H", "Highlight overhang faces in Model view"),
    ("A", "Arrange the plate"),
    ("Right-click part", "Open part transform menu"),
    (
        "0 / 1 / 3 / 4 / 5",
        "Isometric, top, front, right, bottom view",
    ),
    ("Left / Right", "Previous or next layer in the preview"),
    ("F1", "Show or hide this list"),
    ("Esc", "Close a window, or dismiss the message"),
    ("Tab / Shift+Tab", "Move the keyboard focus"),
];

/// Cut a long message so it fits one line. The full text stays in the tooltip.
/// A small crisp colour square for a spool. A glyph would show as a missing box
/// in some fonts, and a black glyph would vanish on the dark window.
fn spool_swatch(ui: &mut egui::Ui, color: Color32, size: f32) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(size, size), Sense::hover());
    ui.painter().rect_filled(rect, 2.0, color);
    ui.painter().rect_stroke(
        rect,
        2.0,
        egui::Stroke::new(1.0_f32, Color32::from_gray(120)),
        egui::StrokeKind::Inside,
    );
}

fn short_message(text: &str, max: usize) -> String {
    let one_line = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if one_line.chars().count() <= max {
        return one_line;
    }
    let mut cut: String = one_line.chars().take(max.saturating_sub(1)).collect();
    cut.push('…');
    cut
}

impl SliceBearApp {
    pub fn new(cc: &eframe::CreationContext<'_>, open_paths: Vec<PathBuf>) -> Self {
        let mut visuals = egui::Visuals::dark();
        visuals.panel_fill = Color32::from_rgb(23, 27, 34);
        visuals.window_fill = Color32::from_rgb(23, 27, 34);
        cc.egui_ctx.set_visuals(visuals);
        let logo = Some(crate::branding::load_logo(&cc.egui_ctx));

        let config_dir = std::env::var_os("SLICEBEAR_CONFIG_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                let cwd_configs = std::env::current_dir()
                    .unwrap_or_else(|_| PathBuf::from("."))
                    .join("configs");
                let installed_configs = std::env::current_exe()
                    .ok()
                    .and_then(|exe| exe.parent().map(|parent| parent.join("configs")));
                let user_configs = std::env::var_os("XDG_DATA_HOME")
                    .map(PathBuf::from)
                    .or_else(|| {
                        std::env::var_os("HOME")
                            .map(|home| PathBuf::from(home).join(".local/share"))
                    })
                    .map(|data| data.join("slicebear/configs"));
                let usable =
                    |path: &Path| config::machine_ids(path).is_ok_and(|ids| !ids.is_empty());
                if usable(&cwd_configs) {
                    cwd_configs
                } else if let Some(path) = installed_configs.filter(|path| usable(path)) {
                    path
                } else if let Some(path) = user_configs.filter(|path| usable(path)) {
                    path
                } else {
                    slicebear_core::paths::config_dir()
                }
            });
        let (catalog, catalog_error) = match Catalog::load(&config_dir) {
            Ok(catalog) => (Some(catalog), None),
            Err(error) => (None, Some(error)),
        };
        let prefs = load_prefs();
        cc.egui_ctx.set_zoom_factor(prefs.ui_scale);
        let machine_id = resolve_machine(catalog.as_ref(), &prefs.machine);
        let material_id = resolve_material(catalog.as_ref(), &prefs.material);
        let preset = Preset::parse(&prefs.preset).unwrap_or(Preset::Functional);
        let (
            wall_ordering,
            perimeter_engine,
            reverse_on_odd_overhangs,
            scarf_seams,
            scarf_length_mm,
            scarf_steps,
            seam_position,
        ) = catalog
            .as_ref()
            .and_then(|catalog| catalog.machine(&machine_id))
            .map(|machine| {
                (
                    machine.profile.print.wall_ordering.clone(),
                    machine.profile.print.perimeter_engine.clone(),
                    machine.profile.print.reverse_on_odd_overhangs,
                    machine.profile.seam.enabled,
                    machine.profile.seam.scarf_length_mm,
                    machine.profile.seam.scarf_steps,
                    machine.profile.seam.position.clone(),
                )
            })
            .unwrap_or_else(|| {
                (
                    "inner_outer".to_string(),
                    "classic".to_string(),
                    false,
                    false,
                    12.0,
                    14,
                    "nearest".to_string(),
                )
            });
        let (load_tx, load_rx) = mpsc::channel();
        let (pack_tx, pack_rx) = mpsc::channel();
        let theme_mode = prefs.theme;
        theme_mode.apply(&cc.egui_ctx);
        let print_edits = catalog
            .as_ref()
            .and_then(|cat| cat.machine(&machine_id))
            .map(|m| PrintEdits::from_profile(&m.profile, preset, &material_id))
            .unwrap_or_default();
        let print_edits =
            saved_print_settings(&prefs, &machine_id, &material_id, preset).unwrap_or(print_edits);
        let filament_edits = catalog
            .as_ref()
            .and_then(|cat| cat.material(&material_id))
            .map(|mat| FilamentEdits::from_material(mat, &machine_id))
            .unwrap_or_default();
        let printer_edits = catalog
            .as_ref()
            .and_then(|cat| cat.machine(&machine_id))
            .map(|m| PrinterEdits::from_profile(&m.profile))
            .unwrap_or_default();
        let inventory_path = crate::prefs::inventory_path();
        let inventory = inventory_path
            .as_deref()
            .map(Inventory::load)
            .unwrap_or_default();
        let mut app = Self {
            config_dir,
            catalog,
            catalog_error,
            profile_drift: None,
            profile_example: None,
            machine_id,
            material_id,
            preset,
            auto_prepare: prefs.auto_prepare,
            adaptive: prefs.adaptive,
            supports: prefs.supports,
            brim: prefs.brim,
            brim_width_mm: prefs.brim_width_mm.clamp(1.0, 20.0),
            wall_ordering,
            perimeter_engine,
            reverse_on_odd_overhangs,
            scarf_seams,
            scarf_length_mm,
            scarf_steps,
            seam_position,
            view_yaw: 0.65,
            view_pitch: 0.75,
            view_zoom: 1.0,
            view_pan: egui::Vec2::ZERO,
            camera_tween: None,
            orbit_focus: None,
            view_rect: egui::Rect::NOTHING,
            logo,
            gap_mm: DEFAULT_PART_GAP_MM,
            add_path: String::new(),
            models: Vec::new(),
            plates: Vec::new(),
            active_plate: 0,
            plate_use_clock: 0,
            selected: None,
            packed: Vec::new(),
            packed_base: Vec::new(),
            transforms: Vec::new(),
            transform_mode: TransformMode::Move,
            scale_uniform: true,
            transform_undo: Vec::new(),
            transform_redo: Vec::new(),
            drag_part: None,
            gizmo_handle: GizmoHandle::None,
            hovered_gizmo: GizmoHandle::None,
            rotate_axis: 2,
            rotate_snap: true,
            rotate_start_angle: 0.0,
            rotate_base_deg: 0.0,
            drag_start_offset: [0.0, 0.0],
            drag_start_lift: 0.0,
            pending_face: false,
            show_overhangs: false,
            part_context_menu: None,
            cut_dialog: None,
            paint_mode: PaintMode::Off,
            paint_brush_mm: 4.0,
            painting: false,
            measure_mode: false,
            measure_start: None,
            measure_end: None,
            measure_hover: None,
            pack_error: None,
            mesh_generation: 1,
            cached_outside: Vec::new(),
            cached_overlaps: Vec::new(),
            preview: None,
            preview_generation: 0,
            preview_reload: None,
            gl_renderer: cc
                .gl
                .as_deref()
                .and_then(crate::gl_view::ToolpathGlRenderer::new),
            model_renderer: cc
                .gl
                .as_deref()
                .and_then(crate::gl_view::ModelGlRenderer::new),
            report: None,
            layer: 0,
            move_index: 0,
            scrub_layer: 0,
            markers: Vec::new(),
            object_overrides: BTreeMap::new(),
            z_range_modifiers: Vec::new(),
            load_tx,
            load_rx,
            pending_loads: 0,
            pack_tx,
            pack_rx,
            pack_generation: 0,
            pack_due: None,
            packing: false,
            pack_fit: false,
            repaint: cc.egui_ctx.clone(),
            slice_rx: None,
            slicing: false,
            slice_started: None,
            slice_elapsed_secs: None,
            slice_canceled: false,
            slice_temp: None,
            slice_output: None,
            send_after_slice: false,
            slice_seq: 0,
            calibration: CalibrationState::default(),
            wizard_open: false,
            wizard: WizardState::default(),
            setup_open: prefs.machine.is_empty(),
            setup: SetupState::default(),
            save_prompt: None,
            dispatch_rx: None,
            dispatch_saved: None,
            auto_start_on_send: true,
            auto_repair: prefs.auto_repair,
            spools_tab_enabled: prefs.spools_tab_enabled,
            benchbear_auto_sync: prefs.benchbear_auto_sync,
            benchbear_log_jobs: prefs.benchbear_log_jobs,
            benchbear_sync_job_completion: prefs.benchbear_sync_job_completion,
            benchbear_url: if prefs.benchbear_url.trim().is_empty() {
                "http://127.0.0.1:8090".to_string()
            } else {
                prefs.benchbear_url.clone()
            },
            benchbear_detected: None,
            benchbear_boot_checked: false,
            benchbear_rx: None,
            benchbear_job_rxs: Vec::new(),
            benchbear_status: None,
            pending_stock: None,
            printer_status: None,
            printer_error: None,
            status_rx: None,
            status_poll_at: None,
            browse_open: false,
            shortcuts_open: false,
            confirm_clear: false,
            ui_scale: prefs.ui_scale,
            browse_dir: std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")),
            browse_name: "slicebear-output.gcode".to_string(),
            settings_stale: false,
            settings_version: 0,
            slice_settings_version: 0,
            show_layers: false,
            layers_3d: prefs.layers_3d,
            show_travel: prefs.show_travel,
            preview_color: PreviewColor::from_key(&prefs.preview_color),
            legend_open: prefs.legend_open,
            active_tab: WorkspaceTab::from_key(&prefs.active_tab),
            check_updates_on_launch: prefs.check_updates_on_launch,
            update_status: about::UpdateStatus::Idle,
            update_rx: None,
            theme_mode,
            print_edits,
            filament_edits,
            printer_edits,
            inventory,
            inventory_path,
            inventory_open: false,
            spool_edit: None,
            spool_delete: None,
            link_fetch: None,
            link_error: None,
            import_panel: ImportPanel::default(),
            firmware_sync: crate::views::firmware_sync::FirmwareSyncState::default(),
            mod_wizard: crate::views::mod_wizard::ModWizardState::default(),
            undo: None,
            redo: None,
            focus_add_path: false,
            notice: None,
            seen_prefs: UiPrefs::default(),
            prefs_changed_at: None,
        };
        if !open_paths.is_empty() {
            app.add_files(open_paths, &cc.egui_ctx);
        }
        app.refresh_profile_drift();
        if let Some(material) = app
            .inventory
            .selected()
            .map(|spool| spool.material.clone())
            .filter(|material| {
                !material.is_empty()
                    && app
                        .catalog
                        .as_ref()
                        .is_some_and(|catalog| catalog.material(material).is_some())
            })
        {
            if material != app.material_id {
                app.material_id = material;
                app.sync_edits_from_catalog();
            }
        }
        app.seen_prefs = app.snapshot_prefs();
        if app.check_updates_on_launch {
            app.trigger_update_check();
        }
        app
    }

    /// The machine the model view draws its limits from, so a limit the plate breaks is
    /// visible on the bed and not only in the error line. The view reads the same model
    /// the slice audit uses, so the picture and the guard cannot disagree.
    fn limits_view(&self) -> Option<&Machine> {
        self.catalog.as_ref()?.machine(&self.machine_id)
    }

    fn bed(&self) -> BedShape {
        let Some(catalog) = &self.catalog else {
            return BedShape::Box {
                width_mm: 235.0,
                height_mm: 235.0,
            };
        };
        match catalog.machine(&self.machine_id) {
            Some(machine) => bed_shape(machine),
            None => BedShape::Box {
                width_mm: 235.0,
                height_mm: 235.0,
            },
        }
    }

    /// The packed copy of the model that is selected in the Models list. Packing keeps
    /// the input order, so the list position identifies the part even when two models
    /// have the same filename.
    fn selected_packed_part(&self) -> Option<&PackedPart> {
        self.packed.get(self.selected?)
    }

    /// Model indices on the active plate. Empty when no plate is packed yet.
    fn active_models(&self) -> &[usize] {
        self.plates
            .get(self.active_plate)
            .map_or(&[], |plate| plate.models.as_slice())
    }

    /// Global model index for a part position on the active plate.
    fn active_model_index(&self, local: usize) -> Option<usize> {
        self.active_models().get(local).copied()
    }

    fn active_model(&self, local: usize) -> Option<&LoadedModel> {
        self.models.get(self.active_model_index(local)?)
    }

    fn reset_move_scrub(&mut self) {
        self.move_index = 0;
        self.scrub_layer = self.layer;
    }

    /// Clamp the layer and move cursor, and reset the move when the layer changes.
    fn sync_move_scrub(&mut self) {
        let Some(preview) = &self.preview else {
            self.move_index = 0;
            self.scrub_layer = 0;
            return;
        };
        let max_layer = preview.layers.len().saturating_sub(1);
        if self.layer > max_layer {
            self.layer = max_layer;
        }
        let move_count = preview
            .layers
            .get(self.layer)
            .map_or(0, |layer| layer.segments.len());
        sync_move_cursor(
            self.layer,
            &mut self.scrub_layer,
            &mut self.move_index,
            move_count,
        );
    }

    fn active_move_index(&self) -> Option<usize> {
        let preview = self.preview.as_ref()?;
        let layer = preview.layers.get(self.layer)?;
        (!layer.segments.is_empty())
            .then(|| clamp_move_cursor(self.move_index, layer.segments.len()))
    }

    /// Take the active slice and view state so it can be stored on its plate.
    fn take_plate_slice(&mut self) -> PlateSlice {
        PlateSlice {
            report: self.report.take(),
            preview: self.preview.take(),
            elapsed_secs: self.slice_elapsed_secs.take(),
            layer: std::mem::take(&mut self.layer),
            show_layers: std::mem::take(&mut self.show_layers),
            settings_stale: std::mem::take(&mut self.settings_stale),
            settings_version: self.slice_settings_version,
            used_at: self.next_plate_use(),
        }
    }

    /// The next order stamp for a plate that becomes hidden. The previews that were
    /// hidden longest go first when memory is trimmed.
    fn next_plate_use(&mut self) -> u64 {
        self.plate_use_clock = self.plate_use_clock.wrapping_add(1);
        self.plate_use_clock
    }

    /// Put a stored slice back into the active view. A settings change made while the
    /// plate was hidden makes the restored result stale.
    fn restore_plate_slice(&mut self, slice: PlateSlice) {
        self.report = slice.report;
        self.preview = slice.preview;
        self.slice_elapsed_secs = slice.elapsed_secs;
        self.layer = self.preview.as_ref().map_or(0, |preview| {
            slice.layer.min(preview.layers.len().saturating_sub(1))
        });
        self.reset_move_scrub();
        self.show_layers = slice.show_layers && self.preview.is_some();
        self.settings_stale = slice.settings_stale
            || (self.report.is_some() && slice.settings_version != self.settings_version);
        self.slice_settings_version = slice.settings_version;
        self.preview_generation = self.preview_generation.wrapping_add(1);
    }

    /// Move to another plate without changing the models. The transforms and slice
    /// result of the plate that was open are saved first, so they come back when the
    /// user returns.
    fn switch_plate(&mut self, target: usize) {
        if self.packing || self.slicing {
            self.set_notice(Notice::Info(
                "Wait for the current job to finish before switching plates".to_string(),
            ));
            return;
        }
        if target >= self.plates.len() || target == self.active_plate {
            return;
        }
        self.preview_reload = None;
        let slice = self.take_plate_slice();
        if let Some(plate) = self.plates.get_mut(self.active_plate) {
            plate.transforms = self.transforms.clone();
            plate.markers = std::mem::take(&mut self.markers);
            plate.object_overrides = std::mem::take(&mut self.object_overrides);
            plate.z_range_modifiers = std::mem::take(&mut self.z_range_modifiers);
            plate.slice = slice;
        }
        let base = self.plates[target].base.clone();
        let transforms = self.plates[target].transforms.clone();
        let target_markers = std::mem::take(&mut self.plates[target].markers);
        let target_object_overrides = std::mem::take(&mut self.plates[target].object_overrides);
        let target_z_range_modifiers = std::mem::take(&mut self.plates[target].z_range_modifiers);
        let target_slice = std::mem::take(&mut self.plates[target].slice);
        self.active_plate = target;
        self.packed_base = base;
        self.transforms = transforms;
        self.markers = target_markers;
        self.object_overrides = target_object_overrides;
        self.z_range_modifiers = target_z_range_modifiers;
        self.rebuild_packed();
        self.selected = if self.packed.is_empty() {
            None
        } else {
            Some(0)
        };
        self.restore_plate_slice(target_slice);
        trim_stored_previews(&mut self.plates, self.active_plate);
        if self.report.is_some() && self.preview.is_none() && !self.settings_stale {
            self.reload_plate_preview();
        }
        self.paint_mode = PaintMode::Off;
        self.painting = false;
        self.pending_face = false;
        self.drag_part = None;
        self.confirm_clear = false;
        self.save_prompt = None;
        self.transform_undo.clear();
        self.transform_redo.clear();
        if let Some(report) = &self.report {
            if let Some(name) = report.output.file_name() {
                self.browse_name = name.to_string_lossy().to_string();
            }
        } else {
            self.browse_name = self.suggested_file_name();
        }
        self.fit_view(self.bed());
        self.set_notice(Notice::Info(format!(
            "Plate {} of {} is active",
            target + 1,
            self.plates.len()
        )));
    }

    /// Remove the visible plate data after the model list changes. A new pack rebuilds it.
    fn drop_plate_view(&mut self) {
        self.plates.clear();
        self.markers.clear();
        self.object_overrides.clear();
        self.z_range_modifiers.clear();
        self.active_plate = 0;
        self.packed.clear();
        self.packed_base.clear();
        self.transforms.clear();
        self.transform_undo.clear();
        self.transform_redo.clear();
        self.selected = None;
        self.preview = None;
        self.preview_reload = None;
        self.show_layers = false;
        self.report = None;
        self.slice_elapsed_secs = None;
        self.settings_stale = false;
        self.layer = 0;
        self.reset_move_scrub();
        self.pack_error = None;
        self.drag_part = None;
        self.measure_start = None;
        self.measure_end = None;
        self.measure_hover = None;
    }

    fn bed_center_extent(bed: BedShape) -> ([f32; 2], f32) {
        match bed {
            BedShape::Box {
                width_mm,
                height_mm,
            } => (
                [width_mm as f32 * 0.5, height_mm as f32 * 0.5],
                width_mm.max(height_mm) as f32,
            ),
            BedShape::Delta { radius_mm } => ([0.0, 0.0], 2.0 * radius_mm as f32),
        }
    }

    /// Depth plane used to choose the orbit target. The target should sit near the
    /// middle of what the user sees, not always on the bed.
    fn orbit_reference_z(&self) -> f32 {
        if self.show_layers {
            if let Some(preview) = &self.preview {
                if let Some(layer) = preview.layers.last() {
                    return layer.z as f32 * 0.5;
                }
            }
        }
        let mut bounds: Option<([f64; 3], [f64; 3])> = None;
        for part in &self.packed {
            let (min, max) = part.mesh.bounds();
            bounds = Some(match bounds {
                None => (min, max),
                Some((low, high)) => (
                    [low[0].min(min[0]), low[1].min(min[1]), low[2].min(min[2])],
                    [
                        high[0].max(max[0]),
                        high[1].max(max[1]),
                        high[2].max(max[2]),
                    ],
                ),
            });
        }
        bounds
            .map(|(min, max)| ((min[2] + max[2]) * 0.5) as f32)
            .unwrap_or(0.0)
    }

    /// The world point on the screen-centre ray nearest the middle of the scene.
    /// Keeping this point fixed turns a screen pan into an orbit target.
    fn orbit_point(&self, bed: BedShape, rect: egui::Rect) -> Option<[f32; 3]> {
        let (center, extent) = Self::bed_center_extent(bed);
        let scale = (rect.width().min(rect.height()) * 0.68 / extent.max(1.0)) * self.view_zoom;
        orbit_focus_from_pan(
            self.view_pan,
            center,
            self.orbit_reference_z(),
            self.view_yaw,
            self.view_pitch,
            scale,
        )
    }

    /// Replace the screen pan with the offset that keeps `focus` at the canvas centre.
    fn pin_orbit_focus(&mut self, focus: [f32; 3], bed: BedShape, rect: egui::Rect) {
        let (center, extent) = Self::bed_center_extent(bed);
        let scale = (rect.width().min(rect.height()) * 0.68 / extent.max(1.0)) * self.view_zoom;
        if !scale.is_finite() || scale <= 0.0 {
            return;
        }
        self.view_pan = orbit_pan_for_focus(focus, center, self.view_yaw, self.view_pitch, scale);
    }

    fn scene_fit_bounds(&self) -> Option<([f64; 3], [f64; 3])> {
        let layers_visible = self.show_layers && self.preview.is_some();
        if let Some(preview) = self.preview.as_ref().filter(|_| layers_visible) {
            let max_z = preview.layers.last().map(|layer| layer.z).unwrap_or(0.0);
            preview.bounds.map(|b| {
                if self.layers_3d {
                    ([b[0], b[1], 0.0], [b[2], b[3], max_z])
                } else {
                    ([b[0], b[1], 0.0], [b[2], b[3], 0.0])
                }
            })
        } else {
            let mut bounds: Option<([f64; 3], [f64; 3])> = None;
            for part in &self.packed {
                let (min, max) = part.mesh.bounds();
                bounds = Some(match bounds {
                    None => (min, max),
                    Some((low, high)) => (
                        [low[0].min(min[0]), low[1].min(min[1]), low[2].min(min[2])],
                        [
                            high[0].max(max[0]),
                            high[1].max(max[1]),
                            high[2].max(max[2]),
                        ],
                    ),
                });
            }
            bounds
        }
    }

    fn fit_view_target_at(&self, bed: BedShape, yaw: f32, pitch: f32) -> Option<(f32, egui::Vec2)> {
        let bounds = self.scene_fit_bounds()?;
        let flat = self.show_layers && self.preview.is_some() && !self.layers_3d;
        Some(fit_transform(bounds, bed, flat, self.view_rect, yaw, pitch))
    }

    fn animate_view_to(
        &mut self,
        ctx: &egui::Context,
        yaw: f32,
        pitch: f32,
        zoom: f32,
        pan: egui::Vec2,
    ) {
        self.orbit_focus = None;
        self.camera_tween = Some(CameraTween {
            start_time: ctx.input(|input| input.time),
            duration_s: 0.14,
            from_yaw: self.view_yaw,
            from_pitch: self.view_pitch,
            from_zoom: self.view_zoom,
            from_pan: self.view_pan,
            to_yaw: yaw,
            to_pitch: pitch.clamp(PITCH_MIN, PITCH_MAX),
            to_zoom: zoom,
            to_pan: pan,
        });
        ctx.request_repaint();
    }

    fn step_camera_tween(&mut self, ctx: &egui::Context) {
        let Some(tween) = self.camera_tween else {
            return;
        };
        let now = ctx.input(|input| input.time);
        let ((yaw, pitch, zoom, pan), finished) = tween.sample(now);
        self.view_yaw = yaw;
        self.view_pitch = pitch;
        self.view_zoom = zoom;
        self.view_pan = pan;
        if finished {
            self.camera_tween = None;
        } else {
            ctx.request_repaint();
        }
    }

    /// Zoom so the loaded part, or the sliced toolpath, fills most of the canvas.
    fn fit_view(&mut self, bed: BedShape) {
        self.camera_tween = None;
        self.orbit_focus = None;
        if let Some((zoom, pan)) = self.fit_view_target_at(bed, self.view_yaw, self.view_pitch) {
            self.view_zoom = zoom;
            self.view_pan = pan;
        }
    }

    fn fit_view_smooth(&mut self, ctx: &egui::Context, bed: BedShape) {
        if let Some((zoom, pan)) = self.fit_view_target_at(bed, self.view_yaw, self.view_pitch) {
            self.animate_view_to(ctx, self.view_yaw, self.view_pitch, zoom, pan);
        }
    }

    fn fit_selected_smooth(&mut self, ctx: &egui::Context, bed: BedShape) {
        let Some((min, max)) = self.selected_packed_part().map(|part| part.mesh.bounds()) else {
            return;
        };
        let (zoom, pan) = fit_transform(
            (min, max),
            bed,
            false,
            self.view_rect,
            self.view_yaw,
            self.view_pitch,
        );
        self.animate_view_to(ctx, self.view_yaw, self.view_pitch, zoom, pan);
    }

    fn reset_view(&mut self, bed: BedShape) {
        self.camera_tween = None;
        self.view_yaw = 0.65;
        self.view_pitch = 0.75;
        self.view_zoom = 1.0;
        self.view_pan = egui::Vec2::ZERO;
        self.orbit_focus = None;
        self.fit_view(bed);
    }

    fn reset_view_smooth(&mut self, ctx: &egui::Context, bed: BedShape) {
        let (zoom, pan) = self
            .fit_view_target_at(bed, 0.65, 0.75)
            .unwrap_or((1.0, egui::Vec2::ZERO));
        self.animate_view_to(ctx, 0.65, 0.75, zoom, pan);
    }

    fn set_view_smooth(&mut self, ctx: &egui::Context, bed: BedShape, yaw: f32, pitch: f32) {
        let pitch = pitch.clamp(PITCH_MIN, PITCH_MAX);
        let (zoom, pan) = self
            .fit_view_target_at(bed, yaw, pitch)
            .unwrap_or((self.view_zoom, self.view_pan));
        self.animate_view_to(ctx, yaw, pitch, zoom, pan);
    }

    /// Remove the currently selected part (keeping single-step Undo).
    fn remove_selected_part(&mut self) {
        if self.slicing {
            return;
        }
        if let Some(index) = self
            .selected
            .take()
            .and_then(|local| self.active_model_index(local))
        {
            if index < self.models.len() {
                let model = Box::new(self.models.remove(index));
                self.undo = Some(UndoAction::Remove { index, model });
                self.redo = None;
                self.drop_plate_view();
                self.refresh_auto_output();
                self.queue_repack(true);
            }
        }
    }

    /// Camera shortcuts, as in PrusaSlicer: 0 Iso, 1 Top, 3 Front, 4 Right,
    /// 5 Bottom, F fit all, Z fit the selected part.
    fn apply_view_keys(&mut self, ui: &egui::Ui, bed: BedShape) {
        let pressed: Vec<ViewPreset> = ui.input(|input| {
            [
                egui::Key::Num0,
                egui::Key::Num1,
                egui::Key::Num3,
                egui::Key::Num4,
                egui::Key::Num5,
                egui::Key::F,
                egui::Key::Z,
            ]
            .into_iter()
            .filter(|key| input.key_pressed(*key))
            .filter_map(view_preset_for_key)
            .collect()
        });
        let ctx = ui.ctx();
        for preset in pressed {
            match preset {
                ViewPreset::Iso => self.reset_view_smooth(ctx, bed),
                ViewPreset::Top => self.set_view_smooth(ctx, bed, 0.0, TOP_PITCH),
                ViewPreset::Front => self.set_view_smooth(ctx, bed, 0.0, FRONT_PITCH),
                ViewPreset::Right => self.set_view_smooth(ctx, bed, SIDE_YAW, FRONT_PITCH),
                ViewPreset::Bottom => self.set_view_smooth(ctx, bed, 0.0, BOTTOM_PITCH),
                ViewPreset::Fit => self.fit_view_smooth(ctx, bed),
                ViewPreset::FitSelected => self.fit_selected_smooth(ctx, bed),
            }
        }
    }

    /// Recompute cached GPU-scene version, out-of-bounds parts, and overlapping pairs.
    fn refresh_mesh_cache(&mut self) {
        self.mesh_generation = self.mesh_generation.wrapping_add(1);
        self.cached_outside = compute_outside_parts(self.limits_view(), &self.packed);
        self.cached_overlaps = overlapping_pairs(&self.packed, 0.05);
    }

    /// Bake every part transform into the meshes the viewport and the slicer use.
    fn rebuild_packed(&mut self) {
        let mut problem = None;
        let mut packed = Vec::with_capacity(self.packed_base.len());
        for (base, transform) in self.packed_base.iter().zip(self.transforms.iter()) {
            match transformed_part(base, transform) {
                Ok(part) => packed.push(part),
                Err(error) => {
                    problem.get_or_insert(error);
                    packed.push(base.clone());
                }
            }
        }
        self.packed = packed;
        self.measure_start = None;
        self.measure_end = None;
        self.measure_hover = None;
        if let Some(problem) = problem {
            self.set_notice(Notice::Error(problem));
        }
        if self
            .selected
            .is_some_and(|index| index >= self.packed.len())
        {
            self.selected = self.packed.len().checked_sub(1);
        }
        self.refresh_mesh_cache();
    }

    /// Re-bake one part after a drag frame, so moving a part does not re-transform
    /// every other part on the plate.
    fn apply_transform(&mut self, index: usize) {
        let (Some(base), Some(transform)) = (
            self.packed_base.get(index).cloned(),
            self.transforms.get(index).copied(),
        ) else {
            return;
        };
        let part = match transformed_part(&base, &transform) {
            Ok(part) => part,
            Err(error) => {
                self.set_notice(Notice::Error(error));
                return;
            }
        };
        if let Some(slot) = self.packed.get_mut(index) {
            *slot = part;
        }
        self.refresh_mesh_cache();
    }

    /// Centre the selected part at the build plate's XY centre.
    fn center_selected(&mut self, bed: BedShape) {
        let Some(index) = self.selected else {
            return;
        };
        let (Some(base_pos), Some(current)) = (
            self.packed_base.get(index).map(|p| p.position_mm),
            self.transforms.get(index).copied(),
        ) else {
            return;
        };
        let (bed_cx, bed_cy) = match bed {
            BedShape::Box {
                width_mm,
                height_mm,
            } => (width_mm * 0.5, height_mm * 0.5),
            BedShape::Delta { .. } => (0.0, 0.0),
        };
        self.snapshot_transforms();
        let mut next = current;
        next.offset_mm = [bed_cx - base_pos[0], bed_cy - base_pos[1]];
        next.offset_mm = self.clamp_offset(bed, index, next.offset_mm);
        self.transforms[index] = next;
        self.apply_transform(index);
        self.invalidate_preview();
    }

    /// Drop the selected part back onto the bed (Z = 0).
    fn drop_selected(&mut self) {
        let Some(index) = self.selected else {
            return;
        };
        let Some(current) = self.transforms.get(index).copied() else {
            return;
        };
        if current.lift_mm.abs() < 1e-6 {
            return;
        }
        self.snapshot_transforms();
        self.transforms[index].lift_mm = 0.0;
        self.apply_transform(index);
        self.invalidate_preview();
    }

    /// Rotate the selected part by +90° around X (0), Y (1), or Z (2).
    fn rotate_selected_90(&mut self, axis: usize) {
        let Some(index) = self.selected else {
            return;
        };
        let Some(current) = self.transforms.get(index).copied() else {
            return;
        };
        self.snapshot_transforms();
        let rot = rotation_matrix(current.rotation_deg);
        let step = match axis {
            0 => rotation_matrix([90.0, 0.0, 0.0]),
            1 => rotation_matrix([0.0, 90.0, 0.0]),
            _ => rotation_matrix([0.0, 0.0, 90.0]),
        };
        let mut next = current;
        next.rotation_deg = matrix_to_euler(&compose(&rot, &step));
        self.transforms[index] = next;
        self.apply_transform(index);
        self.invalidate_preview();
    }

    /// Mirror the selected part on its local X (0), Y (1), or Z (2) axis.
    fn mirror_selected(&mut self, axis: usize) {
        let Some(index) = self.selected else {
            return;
        };
        if axis >= 3 {
            return;
        }
        let Some(current) = self.transforms.get(index).copied() else {
            return;
        };
        self.snapshot_transforms();
        let mut next = current;
        next.mirror[axis] = !next.mirror[axis];
        self.transforms[index] = next;
        self.apply_transform(index);
        self.invalidate_preview();
    }

    /// Reset all manual transforms on the selected part back to identity.
    fn reset_selected_transform(&mut self) {
        let Some(index) = self.selected else {
            return;
        };
        let Some(current) = self.transforms.get(index).copied() else {
            return;
        };
        if current.is_identity() {
            return;
        }
        self.snapshot_transforms();
        self.transforms[index] = PartTransform::default();
        self.apply_transform(index);
        self.invalidate_preview();
    }

    /// Clone the selected model onto the build plate (or a new plate when full).
    fn duplicate_selected(&mut self) {
        let Some(local) = self.selected else {
            self.set_notice(Notice::Info("Select a model to duplicate".to_string()));
            return;
        };
        let Some(model_idx) = self.active_model_index(local) else {
            return;
        };
        let Some(src) = self.models.get(model_idx) else {
            return;
        };
        let copy = LoadedModel {
            path: src.path.clone(),
            label: src.label.clone(),
            mesh: src.mesh.clone(),
            paint: src.paint.clone(),
            diagnostics: src.diagnostics.clone(),
            repair_report: src.repair_report.clone(),
        };
        self.redo = None;
        self.add_loaded_model(copy);
    }

    fn repair_model(&mut self, index: usize) {
        if self.slicing {
            self.set_notice(Notice::Error(
                "Cancel the slice before repairing a mesh".to_string(),
            ));
            return;
        }
        let Some(model) = self.models.get_mut(index) else {
            return;
        };
        let name = model.name();
        let had_paint = model.paint.iter().any(|paint| paint.is_some());
        let (repaired, report) = model.mesh.repair();
        if report.changed() {
            model.mesh = repaired;
            model.paint = vec![None; model.mesh.triangles.len()];
            model.diagnostics = report.after.clone();
            let summary = report.summary();
            model.repair_report = Some(report);
            self.drop_plate_view();
            self.refresh_auto_output();
            self.queue_repack(true);
            self.mark_settings_stale();
            let paint_note = if had_paint {
                "; support paint was cleared"
            } else {
                ""
            };
            // A repair replaces the old mesh issue, so drop a stale error notice.
            self.notice = Some(Notice::Info(format!(
                "Repaired {name}: {summary}{paint_note}"
            )));
        } else {
            model.diagnostics = report.after;
            let summary = model.diagnostics.summary();
            self.notice = Some(Notice::Info(format!("{name}: {summary}")));
        }
    }

    /// Split the chosen model into one part per connected shell (with one-step Undo).
    fn split_model(&mut self, index: usize) {
        if self.slicing {
            self.set_notice(Notice::Error(
                "Cancel the slice before splitting a mesh".to_string(),
            ));
            return;
        }
        let Some(model) = self.models.get(index) else {
            return;
        };
        let name = model.name();
        match split_models_at(&mut self.models, index) {
            Some((count, action)) => {
                self.undo = Some(action);
                self.redo = None;
                self.drop_plate_view();
                self.refresh_auto_output();
                self.queue_repack(true);
                self.set_notice(Notice::Info(format!("Split {name} into {count} objects")));
            }
            None => self.set_notice(Notice::Info(format!("{name} has one connected object"))),
        }
    }

    fn open_cut_dialog(&mut self, index: usize) {
        if self.slicing {
            self.set_notice(Notice::Error(
                "Cancel the slice before cutting a mesh".to_string(),
            ));
            return;
        }
        let Some(model) = self.models.get(index) else {
            return;
        };
        let (min, max) = model.mesh.bounds();
        let sockets = DowelSockets::default();
        self.cut_dialog = Some(CutDialog {
            model_index: index,
            normal: [0.0, 0.0, 1.0],
            distance: (min[2] + max[2]) * 0.5,
            dowel_sockets: false,
            socket_count: sockets.count,
            socket_diameter_mm: sockets.diameter_mm,
            socket_depth_mm: sockets.depth_mm,
            error: None,
        });
    }

    fn draw_cut_window(&mut self, ctx: &egui::Context) {
        let Some(mut dialog) = self.cut_dialog.take() else {
            return;
        };
        let Some(model) = self.models.get(dialog.model_index) else {
            self.set_notice(Notice::Info(
                "The part to cut is no longer on the plate".to_string(),
            ));
            return;
        };
        let name = model.name();
        let bounds = model.mesh.bounds();
        let slicing = self.slicing;
        let mut window_open = true;
        let mut cancel = false;
        let mut submit = false;
        egui::Window::new("Planar cut")
            .open(&mut window_open)
            .resizable(false)
            .collapsible(false)
            .default_width(340.0)
            .show(ctx, |ui| {
                ui.label(RichText::new(&name).strong());
                ui.label(format!(
                    "Bounds {:.1} × {:.1} × {:.1} mm",
                    bounds.1[0] - bounds.0[0],
                    bounds.1[1] - bounds.0[1],
                    bounds.1[2] - bounds.0[2]
                ));
                ui.label("The plane is in part coordinates before transforms.");
                ui.label("The part splits into two watertight halves, each seated at Z = 0.");
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    for (label, axis) in [("X mid", 0usize), ("Y mid", 1), ("Z mid", 2)] {
                        if ui.button(label).clicked() {
                            let mut normal = [0.0; 3];
                            normal[axis] = 1.0;
                            dialog.normal = normal;
                            dialog.distance = (bounds.0[axis] + bounds.1[axis]) * 0.5;
                            dialog.error = None;
                        }
                    }
                });
                ui.horizontal(|ui| {
                    ui.label("Normal");
                    for value in &mut dialog.normal {
                        ui.add(
                            egui::DragValue::new(value)
                                .speed(0.1)
                                .fixed_decimals(2),
                        );
                    }
                });
                ui.horizontal(|ui| {
                    ui.label("Distance");
                    ui.add(
                        egui::DragValue::new(&mut dialog.distance)
                            .speed(0.5)
                            .fixed_decimals(2)
                            .suffix(" mm"),
                    );
                });
                let length = (dialog.normal[0] * dialog.normal[0]
                    + dialog.normal[1] * dialog.normal[1]
                    + dialog.normal[2] * dialog.normal[2])
                    .sqrt();
                if let Some((min, max)) = cut_plane_span(&model.mesh, dialog.normal) {
                    let normalized = if length > 1e-12 {
                        dialog.distance / length
                    } else {
                        f64::NAN
                    };
                    if normalized >= min && normalized <= max {
                        ui.label(
                            RichText::new(format!(
                                "Part spans {min:.1} to {max:.1} along this normal"
                            ))
                            .small()
                            .color(Color32::from_gray(155)),
                        );
                    } else {
                        ui.label(
                            RichText::new(format!(
                                "Plane outside the part bounds ({min:.1} to {max:.1} along this normal)"
                            ))
                            .small()
                            .color(Color32::from_rgb(255, 175, 90)),
                        );
                    }
                } else {
                    ui.label(
                        RichText::new("Normal must not be zero")
                            .small()
                            .color(Color32::from_rgb(255, 125, 125)),
                    );
                }
                ui.add_space(4.0);
                ui.checkbox(&mut dialog.dowel_sockets, "Dowel sockets")
                    .on_hover_text("Add matching blind holes to both cut faces for separate alignment pins");
                if dialog.dowel_sockets {
                    ui.horizontal(|ui| {
                        ui.label("Sockets");
                        ui.add(
                            egui::DragValue::new(&mut dialog.socket_count)
                                .speed(1)
                                .range(1..=4),
                        );
                        ui.label("Diameter");
                        ui.add(
                            egui::DragValue::new(&mut dialog.socket_diameter_mm)
                                .speed(0.1)
                                .range(0.5..=50.0)
                                .fixed_decimals(1)
                                .suffix(" mm"),
                        );
                    });
                    ui.horizontal(|ui| {
                        ui.label("Depth");
                        ui.add(
                            egui::DragValue::new(&mut dialog.socket_depth_mm)
                                .speed(0.1)
                                .range(0.5..=200.0)
                                .fixed_decimals(1)
                                .suffix(" mm"),
                        );
                    });
                    ui.label(
                        RichText::new(
                            "Matching blind holes in both cut faces. Use separate dowel pins. Keeps 1 mm wall clearance.",
                        )
                        .small()
                        .color(Color32::from_gray(155)),
                    );
                }
                if let Some(error) = &dialog.error {
                    ui.colored_label(Color32::from_rgb(255, 125, 125), error);
                }
                ui.add_space(6.0);
                ui.add_enabled_ui(!slicing, |ui| {
                    ui.horizontal(|ui| {
                        if ui
                            .button("Slice in half")
                            .on_hover_text("Replace the part with two closed halves")
                            .clicked()
                        {
                            submit = true;
                        }
                        if ui.button("Cancel").clicked() {
                            cancel = true;
                        }
                    });
                });
            });
        if !window_open || cancel {
            self.cut_dialog = None;
            return;
        }
        if submit {
            let plane = match CutPlane::new(dialog.normal, dialog.distance) {
                Ok(plane) => plane,
                Err(error) => {
                    dialog.error = Some(error.to_string());
                    self.cut_dialog = Some(dialog);
                    return;
                }
            };
            let options = cut_options_from_dialog(&dialog);
            match cut_models_at_with_options(&mut self.models, dialog.model_index, &plane, &options)
            {
                Ok(action) => {
                    let socket_note = if options.dowel_sockets.is_some() {
                        " with dowel sockets"
                    } else {
                        ""
                    };
                    self.undo = Some(action);
                    self.redo = None;
                    self.drop_plate_view();
                    self.refresh_auto_output();
                    self.queue_repack(true);
                    self.set_notice(Notice::Info(format!(
                        "Cut {name} into 2 halves{socket_note}"
                    )));
                }
                Err(error) => {
                    dialog.error = Some(error);
                    self.cut_dialog = Some(dialog);
                }
            }
            return;
        }
        self.cut_dialog = Some(dialog);
    }

    /// Numeric X/Y/Z, rotation and scale fields for the selected part. Returns true
    /// when a value changed and the meshes were re-baked.
    fn transform_inputs(&mut self, ui: &mut egui::Ui, index: usize) -> bool {
        if index >= self.transforms.len() || index >= self.packed_base.len() {
            return false;
        }
        let base = self.packed_base[index].position_mm;
        if let Some(part) = self.packed.get(index) {
            let (pmin, pmax) = part.mesh.bounds();
            ui.label(
                RichText::new(format!(
                    "Size: {:.1} × {:.1} × {:.1} mm",
                    pmax[0] - pmin[0],
                    pmax[1] - pmin[1],
                    pmax[2] - pmin[2]
                ))
                .small()
                .color(Color32::from_gray(175)),
            );
        }
        // Why auto-orientation picked this pose. The numbers come from the base part, before
        // any manual turn of the part.
        let (support, detail) = orientation_lines(&self.packed_base[index].orientation);
        ui.add_space(4.0);
        ui.label(RichText::new("Auto-orientation").strong());
        ui.label(support).on_hover_text(
            "Each overhang face adds its area times the mean drop to the highest surface under it, and the bed is the lowest surface. The lowest estimate wins; overhang area, bed contact, centre of mass and height break ties.",
        );
        ui.label(RichText::new(detail).small().color(Color32::from_gray(150)));
        let current = self.transforms[index];
        let mut next = current;
        let mut changed = false;
        let mut snapshot = false;
        ui.add_space(4.0);
        ui.label(RichText::new("Transform").strong());
        let mut position = [
            base[0] + current.offset_mm[0],
            base[1] + current.offset_mm[1],
        ];
        for (axis, label) in ["X (mm)", "Y (mm)"].into_iter().enumerate() {
            let resp = ui
                .horizontal(|ui| {
                    ui.label(label);
                    ui.add(
                        egui::DragValue::new(&mut position[axis])
                            .speed(0.5)
                            .fixed_decimals(1),
                    )
                })
                .inner;
            snapshot |= resp.drag_started() || (resp.changed() && !resp.dragged());
            if resp.changed() {
                next.offset_mm[axis] = position[axis] - base[axis];
                changed = true;
            }
        }
        let lift_resp = ui
            .horizontal(|ui| {
                ui.label("Z (mm)");
                ui.add(
                    egui::DragValue::new(&mut next.lift_mm)
                        .speed(0.5)
                        .fixed_decimals(1)
                        .range(0.0..=300.0),
                )
            })
            .inner;
        snapshot |= lift_resp.drag_started() || (lift_resp.changed() && !lift_resp.dragged());
        changed |= lift_resp.changed();
        let labels = ["Rotate X (°)", "Rotate Y (°)", "Rotate Z (°)"];
        for (value, label) in next.rotation_deg.iter_mut().zip(labels) {
            let resp = ui
                .horizontal(|ui| {
                    ui.label(label);
                    ui.add(egui::DragValue::new(value).speed(1.0).range(-360.0..=360.0))
                })
                .inner;
            snapshot |= resp.drag_started() || (resp.changed() && !resp.dragged());
            changed |= resp.changed();
        }
        ui.checkbox(&mut self.scale_uniform, "Lock uniform scale")
            .on_hover_text("Edit X, Y and Z scale together");
        for (axis, label) in ["Scale X (%)", "Scale Y (%)", "Scale Z (%)"]
            .into_iter()
            .enumerate()
        {
            let mut percent = next.scale_xyz[axis] * 100.0;
            let scale_resp = ui
                .horizontal(|ui| {
                    ui.label(label);
                    ui.add(
                        egui::DragValue::new(&mut percent)
                            .speed(1.0)
                            .range(10.0..=1000.0),
                    )
                })
                .inner;
            snapshot |=
                scale_resp.drag_started() || (scale_resp.changed() && !scale_resp.dragged());
            if scale_resp.changed() {
                let value = percent / 100.0;
                if self.scale_uniform {
                    next.scale_xyz = [value; 3];
                } else {
                    next.scale_xyz[axis] = value;
                }
                changed = true;
            }
        }
        if snapshot {
            self.snapshot_transforms();
        }
        if changed {
            self.transforms[index] = next;
            self.apply_transform(index);
        }
        ui.add_space(4.0);
        ui.horizontal_wrapped(|ui| {
            if ui.small_button("Center").clicked() {
                self.center_selected(self.bed());
            }
            if ui
                .add_enabled(current.lift_mm > 1e-4, egui::Button::new("Drop").small())
                .clicked()
            {
                self.drop_selected();
            }
            if ui.small_button("+90° X").clicked() {
                self.rotate_selected_90(0);
            }
            if ui.small_button("+90° Y").clicked() {
                self.rotate_selected_90(1);
            }
            if ui.small_button("+90° Z").clicked() {
                self.rotate_selected_90(2);
            }
            for (axis, label) in ["Mirror X", "Mirror Y", "Mirror Z"].into_iter().enumerate() {
                if ui
                    .selectable_label(current.mirror[axis], label)
                    .on_hover_text("Flip the part on this local axis")
                    .clicked()
                {
                    self.mirror_selected(axis);
                }
            }
            if ui
                .add_enabled(!current.is_identity(), egui::Button::new("Reset").small())
                .clicked()
            {
                self.reset_selected_transform();
            }
            if ui
                .add_enabled(!self.slicing, egui::Button::new("Planar cut...").small())
                .on_hover_text("Slice this part in half along a plane")
                .clicked()
            {
                if let Some(global) = self.active_model_index(index) {
                    self.open_cut_dialog(global);
                }
            }
        });
        ui.add_space(4.0);
        let mut object_override =
            self.object_overrides
                .get(&index)
                .copied()
                .unwrap_or(ObjectOverride {
                    object: index,
                    ..ObjectOverride::default()
                });
        object_override.object = index;
        let mut object_changed = false;
        let mut z_changed = false;
        let mut z_modifiers = self.z_range_modifiers.clone();
        let job_perimeters = self.print_edits.perimeters;
        let job_infill_pct = self.print_edits.infill_density_pct;
        let job_layer_height = self.print_edits.layer_height_mm;
        egui::CollapsingHeader::new("Modifiers")
            .id_salt("part-modifiers")
            .default_open(false)
            .show(ui, |ui| {
                ui.label(RichText::new("Object override").strong());
                let mut use_perimeters = object_override.perimeters.is_some();
                let mut perimeters = object_override.perimeters.unwrap_or(job_perimeters);
                if ui.checkbox(&mut use_perimeters, "Perimeters").changed() {
                    object_changed = true;
                }
                if use_perimeters {
                    if ui
                        .add(egui::Slider::new(&mut perimeters, 1..=16).text("Walls"))
                        .changed()
                    {
                        object_changed = true;
                    }
                    object_override.perimeters = Some(perimeters);
                } else {
                    object_override.perimeters = None;
                }
                let mut use_infill = object_override.infill_density.is_some();
                let mut infill_pct = object_override
                    .infill_density
                    .map(|density| density * 100.0)
                    .unwrap_or(job_infill_pct);
                if ui.checkbox(&mut use_infill, "Infill density").changed() {
                    object_changed = true;
                }
                if use_infill {
                    if ui
                        .add(
                            egui::Slider::new(&mut infill_pct, 0.0..=100.0)
                                .fixed_decimals(0)
                                .suffix("%")
                                .text("Infill"),
                        )
                        .changed()
                    {
                        object_changed = true;
                    }
                    object_override.infill_density = Some((infill_pct / 100.0).clamp(0.0, 1.0));
                } else {
                    object_override.infill_density = None;
                }

                ui.add_space(6.0);
                ui.separator();
                ui.label(RichText::new("Height range bands").strong());
                let mut remove_band = None;
                for (band_index, modifier) in z_modifiers.iter_mut().enumerate() {
                    ui.group(|ui| {
                        ui.horizontal(|ui| {
                            ui.label(format!("Band {}", band_index + 1));
                            if ui.small_button("Remove").clicked() {
                                remove_band = Some(band_index);
                            }
                        });
                        ui.horizontal(|ui| {
                            ui.label("Z");
                            if ui
                                .add(
                                    egui::DragValue::new(&mut modifier.z_min_mm)
                                        .speed(0.1)
                                        .range(0.0..=1000.0)
                                        .fixed_decimals(1),
                                )
                                .changed()
                            {
                                z_changed = true;
                            }
                            ui.label("to");
                            if ui
                                .add(
                                    egui::DragValue::new(&mut modifier.z_max_mm)
                                        .speed(0.1)
                                        .range(0.0..=1000.0)
                                        .fixed_decimals(1),
                                )
                                .changed()
                            {
                                z_changed = true;
                            }
                            ui.label("mm");
                        });
                        let mut use_layer = modifier.layer_height_mm.is_some();
                        let mut layer_height = modifier.layer_height_mm.unwrap_or(job_layer_height);
                        if ui.checkbox(&mut use_layer, "Layer height").changed() {
                            z_changed = true;
                        }
                        if use_layer {
                            if ui
                                .add(
                                    egui::DragValue::new(&mut layer_height)
                                        .speed(0.01)
                                        .range(0.05..=0.6)
                                        .fixed_decimals(2)
                                        .suffix(" mm"),
                                )
                                .changed()
                            {
                                z_changed = true;
                            }
                            modifier.layer_height_mm = Some(layer_height);
                        } else {
                            modifier.layer_height_mm = None;
                        }
                        let mut use_perimeters = modifier.perimeters.is_some();
                        let mut perimeters = modifier.perimeters.unwrap_or(job_perimeters);
                        if ui.checkbox(&mut use_perimeters, "Perimeters").changed() {
                            z_changed = true;
                        }
                        if use_perimeters {
                            if ui
                                .add(egui::Slider::new(&mut perimeters, 1..=16).text("Walls"))
                                .changed()
                            {
                                z_changed = true;
                            }
                            modifier.perimeters = Some(perimeters);
                        } else {
                            modifier.perimeters = None;
                        }
                        let mut use_infill = modifier.infill_density.is_some();
                        let mut infill_pct = modifier
                            .infill_density
                            .map(|density| density * 100.0)
                            .unwrap_or(job_infill_pct);
                        if ui.checkbox(&mut use_infill, "Infill density").changed() {
                            z_changed = true;
                        }
                        if use_infill {
                            if ui
                                .add(
                                    egui::Slider::new(&mut infill_pct, 0.0..=100.0)
                                        .fixed_decimals(0)
                                        .suffix("%")
                                        .text("Infill"),
                                )
                                .changed()
                            {
                                z_changed = true;
                            }
                            modifier.infill_density = Some((infill_pct / 100.0).clamp(0.0, 1.0));
                        } else {
                            modifier.infill_density = None;
                        }
                    });
                }
                if let Some(index) = remove_band {
                    z_modifiers.remove(index);
                    z_changed = true;
                }
                if ui.small_button("Add height band").clicked() {
                    z_modifiers.push(ZRangeModifier {
                        z_min_mm: 0.0,
                        z_max_mm: 10.0,
                        ..ZRangeModifier::default()
                    });
                    z_changed = true;
                }
                ui.label(
                    RichText::new(
                        "Z bands apply to the whole plate. Object overrides win inside a band.",
                    )
                    .small()
                    .color(UiPalette::from_visuals(ui.visuals()).muted_text),
                );
            });
        if object_changed {
            match normalize_object_override(index, object_override) {
                Some(value) => {
                    self.object_overrides.insert(index, value);
                }
                None => {
                    self.object_overrides.remove(&index);
                }
            }
        }
        if z_changed {
            self.z_range_modifiers = z_modifiers;
        }
        if object_changed || z_changed {
            self.mark_settings_stale();
        }
        changed
    }

    fn snapshot_transforms(&mut self) {
        self.transform_undo.push(self.transforms.clone());
        if self.transform_undo.len() > 100 {
            self.transform_undo.remove(0);
        }
        self.transform_redo.clear();
    }

    fn undo_transform(&mut self) -> bool {
        let Some(previous) = self.transform_undo.pop() else {
            return false;
        };
        self.transform_redo.push(self.transforms.clone());
        self.transforms = previous;
        self.rebuild_packed();
        self.invalidate_preview();
        true
    }

    fn redo_transform(&mut self) -> bool {
        let Some(next) = self.transform_redo.pop() else {
            return false;
        };
        self.transform_undo.push(self.transforms.clone());
        self.transforms = next;
        self.rebuild_packed();
        self.invalidate_preview();
        true
    }

    /// The old toolpath no longer matches the plate after a transform.
    fn invalidate_preview(&mut self) {
        if self.preview.is_some() || self.report.is_some() {
            self.preview = None;
            self.preview_reload = None;
            self.show_layers = false;
            self.settings_stale = true;
        }
    }

    fn pick_ray(
        &self,
        pointer: egui::Pos2,
        rect: egui::Rect,
        bed: BedShape,
    ) -> Option<([f64; 3], [f64; 3])> {
        let (centre, extent) = Self::bed_center_extent(bed);
        ortho_ray(
            centre,
            extent,
            rect,
            self.view_pan,
            pointer,
            self.view_yaw,
            self.view_pitch,
            self.view_zoom,
        )
    }

    /// Nearest part along the view ray, if any. A pointer up to 14 px outside a part
    /// still picks it, so small parts are easy to grab.
    fn pick_part_at(&self, pointer: egui::Pos2, rect: egui::Rect, bed: BedShape) -> Option<usize> {
        let (origin, direction) = self.pick_ray(pointer, rect, bed)?;
        let mut best: Option<(usize, f64)> = None;
        for (index, part) in self.packed.iter().enumerate() {
            let (min, max) = part.mesh.bounds();
            if let Some(t) = ray_hits_box(origin, direction, min, max) {
                if best.is_none_or(|(_, nearest)| t > nearest) {
                    best = Some((index, t));
                }
            }
        }
        if let Some((index, _)) = best {
            return Some(index);
        }
        let mut nearest: Option<(f32, usize)> = None;
        for (index, part) in self.packed.iter().enumerate() {
            let (min, max) = part.mesh.bounds();
            let mut screen_min = [f32::INFINITY; 2];
            let mut screen_max = [f32::NEG_INFINITY; 2];
            for x in [min[0], max[0]] {
                for y in [min[1], max[1]] {
                    for z in [min[2], max[2]] {
                        let point = self.view_point(bed, rect, [x as f32, y as f32, z as f32]);
                        screen_min[0] = screen_min[0].min(point.x);
                        screen_min[1] = screen_min[1].min(point.y);
                        screen_max[0] = screen_max[0].max(point.x);
                        screen_max[1] = screen_max[1].max(point.y);
                    }
                }
            }
            let dx = (screen_min[0] - pointer.x)
                .max(pointer.x - screen_max[0])
                .max(0.0);
            let dy = (screen_min[1] - pointer.y)
                .max(pointer.y - screen_max[1])
                .max(0.0);
            let distance = dx.hypot(dy);
            if distance <= 14.0 && nearest.is_none_or(|(best, _)| distance < best) {
                nearest = Some((distance, index));
            }
        }
        nearest.map(|(_, index)| index)
    }

    /// Nearest triangle under the pointer across every part. Paint needs the actual
    /// triangle, not only its plane, so a stroke stays inside the surface it started on.
    /// Place on face uses the same pick, so it turns the face under the cursor.
    fn pick_paint_hit(
        &self,
        pointer: egui::Pos2,
        rect: egui::Rect,
        bed: BedShape,
    ) -> Option<(usize, usize, [f64; 3], [f64; 3])> {
        type PaintHit = (f64, usize, usize, [f64; 3], [f64; 3]);
        let (origin, direction) = self.pick_ray(pointer, rect, bed)?;
        let mut best: Option<PaintHit> = None;
        for (part_index, part) in self.packed.iter().enumerate() {
            for (triangle_index, triangle) in part.mesh.triangles.iter().enumerate() {
                let Some(t) = ray_hits_triangle(origin, direction, triangle) else {
                    continue;
                };
                if best.is_none_or(|(nearest, _, _, _, _)| t > nearest) {
                    if let Some(normal) = face_normal(triangle) {
                        let hit = [
                            origin[0] + direction[0] * t,
                            origin[1] + direction[1] * t,
                            origin[2] + direction[2] * t,
                        ];
                        best = Some((t, part_index, triangle_index, normal, hit));
                    }
                }
            }
        }
        best.map(|(_, part, triangle, normal, hit)| (part, triangle, normal, hit))
    }

    /// Keep a drag inside the printable area, with the same rim margin the packer
    /// leaves. `clamp_drag_offset` holds the rule and its tests.
    fn clear_measurement(&mut self) {
        self.measure_start = None;
        self.measure_end = None;
        self.measure_hover = None;
    }

    fn toggle_measure_mode(&mut self) {
        if self.measure_mode {
            self.measure_mode = false;
            self.clear_measurement();
            return;
        }
        if self.show_layers || self.packed.is_empty() {
            self.set_notice(Notice::Info(
                "Switch to Model view with a model to measure".to_string(),
            ));
            return;
        }
        self.measure_mode = true;
        self.clear_measurement();
        self.paint_mode = PaintMode::Off;
        self.painting = false;
        self.pending_face = false;
        self.part_context_menu = None;
        self.drag_part = None;
        self.gizmo_handle = GizmoHandle::None;
        self.set_notice(Notice::Info(
            "Measure: click two points on the model. T or Esc ends.".to_string(),
        ));
    }

    fn pick_measure_point(
        &self,
        pointer: egui::Pos2,
        rect: egui::Rect,
        bed: BedShape,
    ) -> Option<MeasurePoint> {
        let (part_index, triangle_index, _, hit) = self.pick_paint_hit(pointer, rect, bed)?;
        let triangle = self
            .packed
            .get(part_index)?
            .mesh
            .triangles
            .get(triangle_index)?;
        Some(snap_measure_triangle(triangle, hit, pointer, |point| {
            self.view_point(bed, rect, measure_point_f32(point))
        }))
    }

    fn measure_click(&mut self, pointer: egui::Pos2, rect: egui::Rect, bed: BedShape) {
        let Some(point) = self.pick_measure_point(pointer, rect, bed) else {
            return;
        };
        if self.measure_start.is_none() || self.measure_end.is_some() {
            self.measure_start = Some(point);
            self.measure_end = None;
        } else {
            self.measure_end = Some(point);
        }
        self.measure_hover = Some(point);
    }

    fn draw_measure_overlay(&self, painter: &egui::Painter, rect: egui::Rect, bed: BedShape) {
        if !self.measure_mode {
            return;
        }
        let accent = Color32::from_rgb(110, 220, 255);
        let end = self.measure_end.or(self.measure_hover);
        if let (Some(start), Some(end)) = (self.measure_start, end) {
            let start_pos = self.view_point(bed, rect, measure_point_f32(start.point));
            let end_pos = self.view_point(bed, rect, measure_point_f32(end.point));
            let preview = self.measure_end.is_none();
            let line_color = if preview {
                Color32::from_rgba_unmultiplied(150, 220, 240, 190)
            } else {
                accent
            };
            painter.line_segment(
                [start_pos, end_pos],
                egui::Stroke::new(if preview { 1.5_f32 } else { 2.4_f32 }, line_color),
            );
            for (pos, label, color) in [
                (start_pos, "A", Color32::from_rgb(255, 214, 102)),
                (end_pos, "B", line_color),
            ] {
                painter.circle_filled(pos, 6.0, Color32::from_rgba_unmultiplied(15, 20, 28, 220));
                painter.circle_stroke(pos, 6.0, egui::Stroke::new(2.0_f32, color));
                painter.circle_filled(pos, 2.2, color);
                painter.text(
                    pos + egui::vec2(9.0, -16.0),
                    egui::Align2::LEFT_TOP,
                    label,
                    egui::FontId::proportional(13.0),
                    color,
                );
            }
        } else if let Some(start) = self.measure_start {
            let pos = self.view_point(bed, rect, measure_point_f32(start.point));
            let color = Color32::from_rgb(255, 214, 102);
            painter.circle_filled(pos, 6.0, Color32::from_rgba_unmultiplied(15, 20, 28, 220));
            painter.circle_stroke(pos, 6.0, egui::Stroke::new(2.0_f32, color));
            painter.circle_filled(pos, 2.2, color);
        }
        if let Some(hover) = self.measure_hover {
            let pos = self.view_point(bed, rect, measure_point_f32(hover.point));
            let color = measure_snap_color(hover.snap);
            let radius = match hover.snap {
                MeasureSnap::Vertex => 8.0,
                MeasureSnap::Edge => 6.0,
                MeasureSnap::Face => 4.0,
            };
            painter.circle_stroke(pos, radius, egui::Stroke::new(2.0_f32, color));
            painter.circle_filled(pos, 2.2, color);
        }

        let has_result = self.measure_start.is_some() && end.is_some();
        let heading = if self.measure_end.is_some() {
            "Measure · Click a new point to start again"
        } else if self.measure_start.is_some() {
            "Measure · Click the second point"
        } else {
            "Measure · Click the first point"
        };
        let panel_size = egui::vec2(
            (rect.width() - 24.0).clamp(220.0, 430.0),
            if has_result { 74.0 } else { 46.0 },
        );
        let panel = egui::Rect::from_min_size(rect.left_top() + egui::vec2(12.0, 12.0), panel_size);
        painter.rect_filled(panel, 6.0, Color32::from_rgba_unmultiplied(15, 20, 28, 215));
        painter.rect_stroke(
            panel,
            6.0,
            egui::Stroke::new(1.0_f32, Color32::from_rgb(90, 120, 155)),
            egui::StrokeKind::Inside,
        );
        let x = panel.left() + 10.0;
        painter.text(
            egui::pos2(x, panel.top() + 7.0),
            egui::Align2::LEFT_TOP,
            heading,
            egui::FontId::proportional(12.0),
            Color32::from_gray(205),
        );
        if let (Some(start), Some(end)) = (self.measure_start, end) {
            let delta = measure_delta(start.point, end.point);
            painter.text(
                egui::pos2(x, panel.top() + 25.0),
                egui::Align2::LEFT_TOP,
                format!("Distance {}", measure_distance_text(start.point, end.point)),
                egui::FontId::proportional(17.0),
                Color32::WHITE,
            );
            painter.text(
                egui::pos2(x, panel.top() + 50.0),
                egui::Align2::LEFT_TOP,
                format!(
                    "{}  ·  {} → {}",
                    format_measure_axes(delta),
                    start.snap.label(),
                    end.snap.label()
                ),
                egui::FontId::proportional(11.5),
                Color32::from_gray(205),
            );
        }
    }

    fn clamp_offset(&self, bed: BedShape, index: usize, offset: [f64; 2]) -> [f64; 2] {
        let (Some(base), Some(part)) = (self.packed_base.get(index), self.packed.get(index)) else {
            return offset;
        };
        let radius = footprint_radius(&part.mesh, part.position_mm);
        clamp_drag_offset(
            base.position_mm,
            part.footprint_mm,
            Some(radius),
            offset,
            bed,
        )
    }

    /// Clear every transform and let the packer lay the plate out again.
    fn auto_arrange(&mut self) {
        self.snapshot_transforms();
        for transform in &mut self.transforms {
            *transform = PartTransform::default();
        }
        self.rebuild_packed();
        self.queue_repack(true);
        self.set_notice(Notice::Info("Auto-arranged the plate".to_string()));
    }

    fn place_selected_on_face(&mut self, pointer: egui::Pos2, rect: egui::Rect, bed: BedShape) {
        // Use the same exact surface pick as painting. The old part-box pick plus the
        // ring of shifted rays could choose a face away from the pointer.
        let Some((index, _, normal, _)) = self.pick_paint_hit(pointer, rect, bed) else {
            self.set_notice(Notice::Error(
                "Click a face of a part to place it on the bed".to_string(),
            ));
            return;
        };
        self.selected = Some(index);
        self.turn_face_down(index, normal);
    }

    /// Turn one part so `normal` points at the bed.
    fn turn_face_down(&mut self, index: usize, normal: [f64; 3]) {
        let Some(transform) = self.transforms.get(index).copied() else {
            return;
        };
        self.snapshot_transforms();
        let current = rotation_matrix(transform.rotation_deg);
        let align = rotation_from_to(normal, [0.0, 0.0, -1.0]);
        let mut next = transform;
        next.rotation_deg = matrix_to_euler(&compose(&current, &align));
        next.lift_mm = 0.0;
        if let Some(slot) = self.transforms.get_mut(index) {
            *slot = next;
        }
        self.apply_transform(index);
        self.invalidate_preview();
    }

    /// Turn the selected part so its largest flat surface rests on the bed.
    fn place_largest_face_down(&mut self) {
        let Some(index) = self.selected else {
            self.set_notice(Notice::Info("Select a part first".to_string()));
            return;
        };
        let Some(normal) = self
            .packed
            .get(index)
            .and_then(|part| largest_flat_face_normal(&part.mesh))
        else {
            self.set_notice(Notice::Info(
                "No flat face was found on this part".to_string(),
            ));
            return;
        };
        self.turn_face_down(index, normal);
    }

    /// Paint one brush stamp on the nearest face. The hit triangle is always included;
    /// nearby triangles on the same side of the surface join it inside the brush radius.
    fn paint_at(&mut self, pointer: egui::Pos2, rect: egui::Rect, bed: BedShape) {
        if self.paint_mode == PaintMode::Off || self.slicing || self.packing {
            return;
        }
        if self.packed.len() != self.active_models().len() {
            return;
        }
        let Some((part, hit_triangle, hit_normal, hit)) = self.pick_paint_hit(pointer, rect, bed)
        else {
            return;
        };
        let Some(mesh) = self.packed.get(part).map(|part| &part.mesh) else {
            return;
        };
        let brush = self.paint_brush_mm.max(0.0);
        let mut triangles = Vec::new();
        for (index, triangle) in mesh.triangles.iter().enumerate() {
            if index != hit_triangle {
                let Some(normal) = face_normal(triangle) else {
                    continue;
                };
                let facing = normal[0] * hit_normal[0]
                    + normal[1] * hit_normal[1]
                    + normal[2] * hit_normal[2];
                if facing < 0.35 {
                    continue;
                }
                let centroid = [
                    (triangle[0][0] + triangle[1][0] + triangle[2][0]) / 3.0,
                    (triangle[0][1] + triangle[1][1] + triangle[2][1]) / 3.0,
                    (triangle[0][2] + triangle[1][2] + triangle[2][2]) / 3.0,
                ];
                let distance = ((centroid[0] - hit[0]).powi(2)
                    + (centroid[1] - hit[1]).powi(2)
                    + (centroid[2] - hit[2]).powi(2))
                .sqrt();
                if distance > brush {
                    continue;
                }
            }
            triangles.push(index);
        }
        let Some(target) = paint_target(self.paint_mode) else {
            return;
        };
        let Some(global) = self.active_model_index(part) else {
            return;
        };
        let Some(model) = self.models.get_mut(global) else {
            return;
        };
        if model.paint.len() != model.mesh.triangles.len() {
            model.paint.resize(model.mesh.triangles.len(), None);
        }
        let mut changed = false;
        for index in triangles {
            if model.paint.get(index).copied().flatten() != target {
                model.paint[index] = target;
                changed = true;
            }
        }
        if changed {
            self.selected = Some(part);
            self.refresh_mesh_cache();
            self.mark_settings_stale();
            self.invalidate_preview();
        }
    }

    fn selected_paint_count(&self) -> usize {
        self.selected
            .and_then(|local| self.active_model(local))
            .map_or(0, |model| model.paint.iter().flatten().count())
    }

    fn clear_selected_paint(&mut self) {
        let Some(index) = self
            .selected
            .and_then(|local| self.active_model_index(local))
        else {
            return;
        };
        let Some(model) = self.models.get_mut(index) else {
            return;
        };
        if model.paint.iter().all(Option::is_none) {
            return;
        }
        model.paint.fill(None);
        self.refresh_mesh_cache();
        self.mark_settings_stale();
        self.invalidate_preview();
    }

    fn has_paint(&self) -> bool {
        self.models
            .iter()
            .any(|model| model.paint.iter().any(Option::is_some))
    }

    fn painted_labels(&self) -> Vec<Vec<Option<PaintKind>>> {
        self.active_models()
            .iter()
            .filter_map(|index| self.models.get(*index))
            .map(|model| model.paint.clone())
            .collect()
    }

    fn gizmo_center_radius(&self, index: usize) -> ([f32; 3], f32) {
        match self.packed.get(index) {
            Some(part) => {
                let centre = part_center_3d(part);
                let (min, max) = part.mesh.bounds();
                let dx = (max[0] - min[0]) as f32;
                let dy = (max[1] - min[1]) as f32;
                let dz = (max[2] - min[2]) as f32;
                let radius = (dx.max(dy).max(dz) * 0.55).max(12.0);
                (centre, radius)
            }
            None => ([0.0, 0.0, 0.0], 12.0),
        }
    }

    fn pick_gizmo_handle(
        &self,
        index: usize,
        pointer: egui::Pos2,
        rect: egui::Rect,
        bed: BedShape,
    ) -> GizmoHandle {
        let (centre, radius) = self.gizmo_center_radius(index);
        let origin = self.view_point(bed, rect, centre);
        match self.transform_mode {
            TransformMode::Move => {
                let handles = [
                    (GizmoHandle::MoveX, [radius * 1.4, 0.0, 0.0]),
                    (GizmoHandle::MoveY, [0.0, radius * 1.4, 0.0]),
                    (GizmoHandle::MoveZ, [0.0, 0.0, radius * 0.9]),
                ];
                let mut best = (12.0_f32, GizmoHandle::None);
                for (handle, offset) in handles {
                    let tip = self.view_point(
                        bed,
                        rect,
                        [
                            centre[0] + offset[0],
                            centre[1] + offset[1],
                            centre[2] + offset[2],
                        ],
                    );
                    if (tip - origin).length() < 8.0 {
                        continue;
                    }
                    let d = distance_to_segment(pointer, origin, tip);
                    if d < best.0 {
                        best = (d, handle);
                    }
                }
                best.1
            }
            TransformMode::Rotate => {
                let mut best = (14.0_f32, GizmoHandle::None);
                for axis in 0..3 {
                    let d = self.ring_distance(index, axis, pointer, rect, bed);
                    if d < best.0 {
                        best = (d, GizmoHandle::RotateAxis(axis));
                    }
                }
                best.1
            }
            TransformMode::Scale => {
                let handles = [
                    [radius * 1.4, 0.0, 0.0],
                    [0.0, radius * 1.4, 0.0],
                    [0.0, 0.0, radius * 0.9],
                ];
                for offset in handles {
                    let tip = self.view_point(
                        bed,
                        rect,
                        [
                            centre[0] + offset[0],
                            centre[1] + offset[1],
                            centre[2] + offset[2],
                        ],
                    );
                    if (tip - origin).length() >= 8.0
                        && distance_to_segment(pointer, origin, tip) < 12.0
                    {
                        return GizmoHandle::Scale;
                    }
                }
                GizmoHandle::None
            }
        }
    }

    fn begin_part_drag(
        &mut self,
        index: usize,
        handle: GizmoHandle,
        pointer: Option<egui::Pos2>,
        rect: egui::Rect,
        bed: BedShape,
    ) {
        self.snapshot_transforms();
        self.drag_part = Some(index);
        if let Some(t) = self.transforms.get(index).copied() {
            self.drag_start_offset = t.offset_mm;
            self.drag_start_lift = t.lift_mm;
        }
        match self.transform_mode {
            TransformMode::Move => {
                self.gizmo_handle = match handle {
                    GizmoHandle::MoveX | GizmoHandle::MoveY | GizmoHandle::MoveZ => handle,
                    _ => GizmoHandle::MovePlane,
                };
            }
            TransformMode::Rotate => {
                let axis = match handle {
                    GizmoHandle::RotateAxis(a) => a.min(2),
                    _ => self.nearest_ring_axis(index, pointer, rect, bed),
                };
                self.rotate_axis = axis;
                self.gizmo_handle = GizmoHandle::RotateAxis(axis);
                self.rotate_snap =
                    pointer.is_some_and(|p| self.ring_distance(index, axis, p, rect, bed) < 30.0);
                let (centre, _) = self.gizmo_center_radius(index);
                let origin = self.view_point(bed, rect, centre);
                self.rotate_start_angle = pointer
                    .map(|p| ((p.y - origin.y) as f64).atan2((p.x - origin.x) as f64))
                    .unwrap_or(0.0);
                self.rotate_base_deg = self
                    .transforms
                    .get(index)
                    .map_or(0.0, |t| t.rotation_deg[axis]);
            }
            TransformMode::Scale => {
                self.gizmo_handle = GizmoHandle::Scale;
            }
        }
    }

    /// Project a bed-space point with the current camera.
    fn view_point(&self, bed: BedShape, rect: egui::Rect, point: [f32; 3]) -> egui::Pos2 {
        let (centre, extent) = Self::bed_center_extent(bed);
        let scale = (rect.width().min(rect.height()) * 0.68 / extent.max(1.0)) * self.view_zoom;
        rect.center()
            + camera_screen_offset(point, centre, self.view_yaw, self.view_pitch, scale)
            + self.view_pan
    }

    fn ring_point(&self, index: usize, axis: usize, angle: f32) -> [f32; 3] {
        let (centre, radius) = self.gizmo_center_radius(index);
        let (s, c) = angle.sin_cos();
        match axis {
            0 => [centre[0], centre[1] + radius * c, centre[2] + radius * s],
            1 => [centre[0] + radius * c, centre[1], centre[2] + radius * s],
            _ => [centre[0] + radius * c, centre[1] + radius * s, centre[2]],
        }
    }

    /// Distance in pixels from the pointer to a projected rotation ring.
    fn ring_distance(
        &self,
        index: usize,
        axis: usize,
        pointer: egui::Pos2,
        rect: egui::Rect,
        bed: BedShape,
    ) -> f32 {
        let mut nearest = f32::INFINITY;
        let mut previous = self.view_point(bed, rect, self.ring_point(index, axis, 0.0));
        for step in 1..=48 {
            let angle = std::f32::consts::TAU * step as f32 / 48.0;
            let point = self.view_point(bed, rect, self.ring_point(index, axis, angle));
            nearest = nearest.min(distance_to_segment(pointer, previous, point));
            previous = point;
        }
        nearest
    }

    fn nearest_ring_axis(
        &self,
        index: usize,
        pointer: Option<egui::Pos2>,
        rect: egui::Rect,
        bed: BedShape,
    ) -> usize {
        let Some(pointer) = pointer else {
            return 2;
        };
        let mut best = (f32::INFINITY, 2usize);
        for axis in 0..3 {
            let distance = self.ring_distance(index, axis, pointer, rect, bed);
            if distance < best.0 {
                best = (distance, axis);
            }
        }
        best.1
    }

    fn drag_transform(
        &mut self,
        index: usize,
        delta: egui::Vec2,
        pointer: Option<egui::Pos2>,
        modifiers: egui::Modifiers,
        rect: egui::Rect,
        bed: BedShape,
    ) {
        let Some(transform) = self.transforms.get(index).copied() else {
            return;
        };
        let mut next = transform;
        let (_, extent) = Self::bed_center_extent(bed);
        let scale = (rect.width().min(rect.height()) * 0.68 / extent.max(1.0)) * self.view_zoom;
        let (centre_3d, _) = self.gizmo_center_radius(index);
        let origin_2d = self.view_point(bed, rect, centre_3d);
        match self.transform_mode {
            TransformMode::Move => match self.gizmo_handle {
                GizmoHandle::MoveX => {
                    let axis_px = self.view_point(
                        bed,
                        rect,
                        [centre_3d[0] + 1.0, centre_3d[1], centre_3d[2]],
                    ) - origin_2d;
                    if let Some(dx) = axis_drag_mm(delta, axis_px) {
                        let mut off_x = transform.offset_mm[0] + dx;
                        if modifiers.shift {
                            if let Some(base) = self.packed_base.get(index) {
                                off_x =
                                    snap_mm(base.position_mm[0] + off_x, 5.0) - base.position_mm[0];
                            }
                        }
                        next.offset_mm =
                            self.clamp_offset(bed, index, [off_x, transform.offset_mm[1]]);
                    }
                }
                GizmoHandle::MoveY => {
                    let axis_px = self.view_point(
                        bed,
                        rect,
                        [centre_3d[0], centre_3d[1] + 1.0, centre_3d[2]],
                    ) - origin_2d;
                    if let Some(dy) = axis_drag_mm(delta, axis_px) {
                        let mut off_y = transform.offset_mm[1] + dy;
                        if modifiers.shift {
                            if let Some(base) = self.packed_base.get(index) {
                                off_y =
                                    snap_mm(base.position_mm[1] + off_y, 5.0) - base.position_mm[1];
                            }
                        }
                        next.offset_mm =
                            self.clamp_offset(bed, index, [transform.offset_mm[0], off_y]);
                    }
                }
                GizmoHandle::MoveZ => {
                    let axis_px = self.view_point(
                        bed,
                        rect,
                        [centre_3d[0], centre_3d[1], centre_3d[2] + 1.0],
                    ) - origin_2d;
                    if let Some(dz) = axis_drag_mm(delta, axis_px) {
                        let max_z = self
                            .limits_view()
                            .map_or(300.0, |m| m.profile.bounds.max_z_mm);
                        let mut lift = (transform.lift_mm + dz).clamp(0.0, max_z);
                        if modifiers.shift {
                            lift = snap_mm(lift, 1.0).clamp(0.0, max_z);
                        } else if lift < 0.5 {
                            lift = 0.0;
                        }
                        next.lift_mm = lift;
                    }
                }
                _ => {
                    if let Some(world) =
                        bed_drag_delta(delta, self.view_yaw, self.view_pitch, scale)
                    {
                        let mut offset = [
                            transform.offset_mm[0] + world[0],
                            transform.offset_mm[1] + world[1],
                        ];
                        if modifiers.shift {
                            if let Some(base) = self.packed_base.get(index) {
                                offset[0] = snap_mm(base.position_mm[0] + offset[0], 5.0)
                                    - base.position_mm[0];
                                offset[1] = snap_mm(base.position_mm[1] + offset[1], 5.0)
                                    - base.position_mm[1];
                            }
                        }
                        next.offset_mm = self.clamp_offset(bed, index, offset);
                    }
                }
            },
            TransformMode::Rotate => {
                let axis = self.rotate_axis.min(2);
                let raw = if let Some(p) = pointer {
                    let cur_angle = ((p.y - origin_2d.y) as f64).atan2((p.x - origin_2d.x) as f64);
                    let mut diff = (cur_angle - self.rotate_start_angle).to_degrees();
                    while diff > 180.0 {
                        diff -= 360.0;
                    }
                    while diff < -180.0 {
                        diff += 360.0;
                    }
                    self.rotate_base_deg - diff
                } else {
                    transform.rotation_deg[axis] + delta.x as f64 * 0.6
                };
                let snap_active = self.rotate_snap && !modifiers.shift;
                next.rotation_deg[axis] = if snap_active {
                    (raw / 15.0).round() * 15.0
                } else {
                    raw
                };
            }
            TransformMode::Scale => {
                let factor = scale_drag_factor(delta);
                next.scale_xyz = transform.scale_xyz.map(|scale| {
                    let scaled = (scale * factor).clamp(0.1, 10.0);
                    if modifiers.shift {
                        (scaled * 20.0).round() / 20.0
                    } else {
                        scaled
                    }
                });
            }
        }
        if let Some(slot) = self.transforms.get_mut(index) {
            *slot = next;
        }
        self.apply_transform(index);
    }

    /// Draw the interactive move/rotate/scale handles and live drag readout of the selected part.
    fn draw_transform_gizmo(&self, painter: &egui::Painter, rect: egui::Rect, bed: BedShape) {
        let Some(index) = self.selected else {
            return;
        };
        let Some(part) = self.packed.get(index) else {
            return;
        };
        let (centre, radius) = self.gizmo_center_radius(index);
        let origin = self.view_point(bed, rect, centre);
        let active_handle = if self.drag_part == Some(index) {
            self.gizmo_handle
        } else {
            self.hovered_gizmo
        };
        painter.circle_filled(origin, 3.5, Color32::WHITE);
        match self.transform_mode {
            TransformMode::Move | TransformMode::Scale => {
                let axes = [
                    (
                        GizmoHandle::MoveX,
                        [radius * 1.4, 0.0, 0.0],
                        Color32::from_rgb(232, 96, 96),
                        "X",
                    ),
                    (
                        GizmoHandle::MoveY,
                        [0.0, radius * 1.4, 0.0],
                        Color32::from_rgb(104, 200, 120),
                        "Y",
                    ),
                    (
                        GizmoHandle::MoveZ,
                        [0.0, 0.0, radius * 0.9],
                        Color32::from_rgb(104, 152, 240),
                        "Z",
                    ),
                ];
                for (handle, offset, colour, lbl) in axes {
                    let highlighted = if self.transform_mode == TransformMode::Scale {
                        active_handle == GizmoHandle::Scale
                    } else {
                        active_handle == handle
                    };
                    let tip = self.view_point(
                        bed,
                        rect,
                        [
                            centre[0] + offset[0],
                            centre[1] + offset[1],
                            centre[2] + offset[2],
                        ],
                    );
                    let width = if highlighted { 3.5_f32 } else { 2.2_f32 };
                    let draw_col = if highlighted { Color32::WHITE } else { colour };
                    painter.line_segment([origin, tip], egui::Stroke::new(width, draw_col));
                    if self.transform_mode == TransformMode::Scale {
                        let sz = if highlighted { 9.0 } else { 7.0 };
                        painter.rect_filled(
                            egui::Rect::from_center_size(tip, egui::vec2(sz, sz)),
                            1.0,
                            draw_col,
                        );
                    } else {
                        let dir = (tip - origin).normalized();
                        let perp = egui::vec2(-dir.y, dir.x);
                        let head = [
                            tip,
                            tip - dir * 9.0 + perp * 4.5,
                            tip - dir * 9.0 - perp * 4.5,
                        ];
                        if (tip - origin).length() > 10.0 {
                            painter.add(egui::Shape::convex_polygon(
                                head.to_vec(),
                                draw_col,
                                egui::Stroke::NONE,
                            ));
                        } else {
                            painter.circle_filled(tip, 3.5, draw_col);
                        }
                    }
                    painter.text(
                        tip + egui::vec2(5.0, -5.0),
                        Align2::LEFT_BOTTOM,
                        lbl,
                        FontId::monospace(10.5),
                        colour,
                    );
                }
            }
            TransformMode::Rotate => {
                for (axis, colour) in [
                    (0usize, Color32::from_rgb(232, 96, 96)),
                    (1, Color32::from_rgb(104, 200, 120)),
                    (2, Color32::from_rgb(104, 152, 240)),
                ] {
                    let points: Vec<egui::Pos2> = (0..=64)
                        .map(|step| {
                            let angle = std::f32::consts::TAU * step as f32 / 64.0;
                            self.view_point(bed, rect, self.ring_point(index, axis, angle))
                        })
                        .collect();
                    let active = active_handle == GizmoHandle::RotateAxis(axis)
                        || (self.drag_part == Some(index) && axis == self.rotate_axis);
                    let width: f32 = if active { 3.0 } else { 1.3 };
                    let stroke_col = if active { Color32::WHITE } else { colour };
                    painter.add(egui::Shape::closed_line(
                        points,
                        egui::Stroke::new(width, stroke_col),
                    ));
                }
            }
        }

        if self.drag_part == Some(index) {
            if let Some(t) = self.transforms.get(index) {
                let text = match self.transform_mode {
                    TransformMode::Move => {
                        if self.gizmo_handle == GizmoHandle::MoveZ {
                            format!("Z lift: {:.1} mm", t.lift_mm)
                        } else {
                            let dx = t.offset_mm[0] - self.drag_start_offset[0];
                            let dy = t.offset_mm[1] - self.drag_start_offset[1];
                            format!(
                                "X {:.1}  Y {:.1} mm  (Δ {:+.1}, {:+.1})",
                                part.position_mm[0], part.position_mm[1], dx, dy
                            )
                        }
                    }
                    TransformMode::Rotate => {
                        let axis_name = ["X", "Y", "Z"][self.rotate_axis.min(2)];
                        format!(
                            "Rotate {axis_name}: {:.0}°{}",
                            t.rotation_deg[self.rotate_axis.min(2)],
                            if self.rotate_snap { " (snap 15°)" } else { "" }
                        )
                    }
                    TransformMode::Scale => {
                        let (min, max) = part.mesh.bounds();
                        let [sx, sy, sz] = t.scale_xyz.map(|scale| scale * 100.0);
                        let scale_text = if (sx - sy).abs() < 0.05 && (sx - sz).abs() < 0.05 {
                            format!("{sx:.0}%")
                        } else {
                            format!("{sx:.0}/{sy:.0}/{sz:.0}%")
                        };
                        format!(
                            "Scale: {scale_text}  ({:.1} × {:.1} × {:.1} mm)",
                            max[0] - min[0],
                            max[1] - min[1],
                            max[2] - min[2]
                        )
                    }
                };
                let pill_pos = origin + egui::vec2(16.0, -28.0);
                let galley = painter.layout_no_wrap(
                    text,
                    FontId::monospace(11.5),
                    Color32::from_rgb(245, 248, 252),
                );
                let pill_rect =
                    egui::Rect::from_min_size(pill_pos, galley.size() + egui::vec2(12.0, 6.0));
                painter.rect_filled(
                    pill_rect,
                    5.0,
                    Color32::from_rgba_unmultiplied(15, 20, 28, 225),
                );
                painter.rect_stroke(
                    pill_rect,
                    5.0,
                    egui::Stroke::new(1.0_f32, Color32::from_rgb(90, 120, 155)),
                    egui::StrokeKind::Inside,
                );
                painter.galley(pill_pos + egui::vec2(6.0, 3.0), galley, Color32::WHITE);
            }
        }
    }

    /// Keyboard editing: M move, R rotate, S scale, H overhangs, A auto-arrange, Shift+F
    /// place on face, Ctrl+D duplicate, and Ctrl+Z / Ctrl+Y for the transform history.
    fn apply_part_keys(&mut self, ui: &egui::Ui) {
        let (mode, arrange, face, overhangs, duplicate, undo, redo) = ui.input(|input| {
            let command = input.modifiers.command;
            (
                if input.key_pressed(egui::Key::M) {
                    Some(TransformMode::Move)
                } else if input.key_pressed(egui::Key::R) {
                    Some(TransformMode::Rotate)
                } else if input.key_pressed(egui::Key::S) {
                    Some(TransformMode::Scale)
                } else {
                    None
                },
                input.key_pressed(egui::Key::A),
                input.modifiers.shift && input.key_pressed(egui::Key::F),
                !input.modifiers.command && !input.modifiers.alt && input.key_pressed(egui::Key::H),
                command && input.key_pressed(egui::Key::D),
                command && input.key_pressed(egui::Key::Z),
                command && input.key_pressed(egui::Key::Y),
            )
        });
        if let Some(mode) = mode {
            self.transform_mode = mode;
        }
        if arrange {
            self.auto_arrange();
        }
        if face {
            self.pending_face = true;
            self.measure_mode = false;
            self.clear_measurement();
            self.set_notice(Notice::Info(
                "Click a face to place it on the bed".to_string(),
            ));
        }
        if overhangs && !self.show_layers && !self.packed.is_empty() {
            self.show_overhangs = !self.show_overhangs;
        }
        if duplicate {
            self.duplicate_selected();
        }
        if undo && !self.undo_transform() && !self.apply_undo() {
            self.set_notice(Notice::Info("Nothing to undo".to_string()));
        }
        if redo && !self.redo_transform() && !self.apply_redo() {
            self.set_notice(Notice::Info("Nothing to redo".to_string()));
        }
    }

    /// Scale the view around the cursor when one is available, so wheel zoom keeps the
    /// point under the pointer in place instead of drifting to the middle.
    fn zoom_view(&mut self, factor: f32, anchor: Option<(egui::Pos2, egui::Rect)>) {
        if !factor.is_finite() || factor <= 0.0 {
            return;
        }
        let previous = self.view_zoom;
        let next = (previous * factor).clamp(0.1, 20.0);
        if next == previous {
            return;
        }
        self.camera_tween = None;
        if let Some((pointer, rect)) = anchor {
            let from_center = pointer - rect.center();
            self.view_pan = from_center + (self.view_pan - from_center) * (next / previous);
        }
        self.view_zoom = next;
        self.orbit_focus = None;
    }

    fn mark_settings_stale(&mut self) {
        self.settings_version = self.settings_version.wrapping_add(1);
        self.settings_stale = true;
        self.preview_reload = None;
    }

    fn set_notice(&mut self, notice: Notice) {
        // Keep an error on screen until the user dismisses it. A later info message must
        // not hide the reason an import or slice failed.
        if matches!(self.notice, Some(Notice::Error(_))) && matches!(notice, Notice::Info(_)) {
            return;
        }
        self.notice = Some(notice);
    }

    /// Queue a pack after a short pause. Packing clones every mesh, so a slider drag must
    /// not start one job per frame. A new request replaces any older job.
    fn queue_repack(&mut self, fit: bool) {
        self.pack_generation = self.pack_generation.wrapping_add(1);
        self.pack_due = Some(std::time::Instant::now() + std::time::Duration::from_millis(120));
        self.packing = true;
        self.pack_fit |= fit;
        self.pack_error = None;
        self.report = None;
        self.slice_elapsed_secs = None;
        self.preview = None;
        self.preview_reload = None;
        self.show_layers = false;
        self.settings_stale = false;
        self.layer = 0;
        self.reset_move_scrub();
        self.markers.clear();
        self.object_overrides.clear();
        self.z_range_modifiers.clear();
        self.measure_start = None;
        self.measure_end = None;
        self.measure_hover = None;
    }

    fn start_due_pack(&mut self) {
        let Some(due) = self.pack_due else {
            return;
        };
        if std::time::Instant::now() < due {
            return;
        }
        self.pack_due = None;
        if self.models.is_empty() {
            self.packing = false;
            self.plates.clear();
            self.active_plate = 0;
            self.selected = None;
            self.packed.clear();
            self.packed_base.clear();
            self.transforms.clear();
            return;
        }
        let Some(catalog) = &self.catalog else {
            self.packing = false;
            self.pack_error = self.catalog_error.clone();
            return;
        };
        let Some(machine) = catalog.machine(&self.machine_id) else {
            self.packing = false;
            self.pack_error = Some(format!("unknown machine '{}'", self.machine_id));
            return;
        };
        let machine = machine.clone();
        let models = self
            .models
            .iter()
            .map(|model| (model.name(), model.mesh.clone()))
            .collect();
        let generation = self.pack_generation;
        let gap = self.gap_mm;
        let auto_prepare = self.auto_prepare;
        let tx = self.pack_tx.clone();
        let ctx = self.repaint.clone();
        std::thread::spawn(move || {
            let result =
                pack_plates(models, &machine, gap, auto_prepare).map_err(|error| error.to_string());
            let _ = tx.send((generation, result));
            ctx.request_repaint();
        });
    }

    fn drain_packs(&mut self) {
        loop {
            match self.pack_rx.try_recv() {
                Ok((generation, result)) if generation == self.pack_generation => {
                    self.packing = false;
                    match result {
                        Ok(plates) => {
                            let active = self.active_plate;
                            self.plates = plates
                                .into_iter()
                                .map(|plate| {
                                    let count = plate.parts.len();
                                    Plate {
                                        models: plate.model_indices,
                                        base: plate.parts,
                                        transforms: vec![PartTransform::default(); count],
                                        markers: Vec::new(),
                                        object_overrides: BTreeMap::new(),
                                        z_range_modifiers: Vec::new(),
                                        slice: PlateSlice::default(),
                                    }
                                })
                                .collect();
                            self.active_plate = active.min(self.plates.len().saturating_sub(1));
                            let plate = &self.plates[self.active_plate];
                            self.packed_base = plate.base.clone();
                            self.transforms = plate.transforms.clone();
                            self.rebuild_packed();
                            if self
                                .selected
                                .is_some_and(|index| index >= self.packed.len())
                            {
                                self.selected = self.packed.len().checked_sub(1);
                            }
                            if self.selected.is_none() && !self.packed.is_empty() {
                                self.selected = Some(0);
                            }
                            self.pack_error = None;
                            self.refresh_auto_output();
                            let fit = self.pack_fit;
                            self.pack_fit = false;
                            if fit {
                                self.fit_view(self.bed());
                            }
                            if self.plates.len() > 1 {
                                self.set_notice(Notice::Info(format!(
                                    "The job needs {} plates. Slice the active plate, then switch to the next.",
                                    self.plates.len()
                                )));
                            }
                        }
                        Err(error) => {
                            self.plates.clear();
                            self.active_plate = 0;
                            self.packed.clear();
                            self.packed_base.clear();
                            self.transforms.clear();
                            self.selected = None;
                            self.pack_error = Some(error);
                            self.pack_fit = false;
                        }
                    }
                }
                Ok(_) => {}
                Err(mpsc::TryRecvError::Empty) => break,
                Err(mpsc::TryRecvError::Disconnected) => break,
            }
        }
    }

    fn apply_undo(&mut self) -> bool {
        let Some(action) = self.undo.take() else {
            return false;
        };
        let (message, redo) = action.restore(&mut self.models);
        self.redo = redo;
        self.drop_plate_view();
        self.refresh_auto_output();
        self.set_notice(Notice::Info(message.to_string()));
        self.queue_repack(true);
        true
    }

    fn apply_redo(&mut self) -> bool {
        let Some(action) = self.redo.take() else {
            return false;
        };
        let Some((message, undo)) = action.apply(&mut self.models) else {
            return false;
        };
        self.undo = Some(undo);
        self.drop_plate_view();
        self.refresh_auto_output();
        self.set_notice(Notice::Info(message.to_string()));
        self.queue_repack(true);
        true
    }

    /// Name the Z limits, flow cap and endstops that differ from the profile this build
    /// ships, so a stale copy in the config directory cannot slice without a warning.
    /// The file is never changed: it may hold calibration.
    fn refresh_profile_drift(&mut self) {
        self.profile_drift = self
            .catalog
            .as_ref()
            .and_then(|catalog| catalog.machine(&self.machine_id))
            .and_then(|machine| crate::shipped::drift_note(&machine.profile));
        let path = self.config_dir.join(format!("{}.toml", self.machine_id));
        self.profile_example = crate::shipped::example_label(&path, &self.machine_id);
    }

    fn reload_catalog(&mut self) {
        match Catalog::load(&self.config_dir) {
            Ok(catalog) => {
                let machine_id = resolve_machine(Some(&catalog), &self.machine_id);
                let material_id = resolve_material(Some(&catalog), &self.material_id);
                let choices_changed =
                    machine_id != self.machine_id || material_id != self.material_id;
                self.machine_id = machine_id;
                self.material_id = material_id;
                self.catalog = Some(catalog);
                self.catalog_error = None;
                self.refresh_profile_drift();
                if choices_changed {
                    // The old edits belong to the removed profile; never carry them over.
                    self.sync_edits_from_catalog();
                }
                self.set_notice(Notice::Info(format!(
                    "Reloaded profiles from {}",
                    self.config_dir.display()
                )));
                self.queue_repack(false);
            }
            Err(error) => {
                self.catalog = None;
                self.catalog_error = Some(error.clone());
                self.set_notice(Notice::Error(error));
            }
        }
    }

    fn add_files(&mut self, paths: Vec<PathBuf>, ctx: &egui::Context) {
        let mut accepted = 0;
        let mut rejected = Vec::new();
        for path in paths {
            let extension = path
                .extension()
                .and_then(|extension| extension.to_str())
                .unwrap_or_default()
                .to_ascii_lowercase();
            if !matches!(extension.as_str(), "stl" | "obj" | "3mf") {
                rejected.push(path.display().to_string());
                continue;
            }
            accepted += 1;
            self.pending_loads += 1;
            let tx = self.load_tx.clone();
            let ctx = ctx.clone();
            let auto_repair = self.auto_repair;
            std::thread::spawn(move || {
                let result = if extension == "3mf" {
                    match mesh::load_3mf_project(&path) {
                        Ok(Some(package)) => Ok(LoadResult::Project { path, package }),
                        Ok(None) => load_model_file(path, auto_repair).map(LoadResult::Model),
                        Err(error) => Err(error.to_string()),
                    }
                } else {
                    load_model_file(path, auto_repair).map(LoadResult::Model)
                };
                let _ = tx.send(result);
                ctx.request_repaint();
            });
        }
        if accepted > 0 {
            self.set_notice(Notice::Info(format!(
                "Loading {accepted} file{}...",
                if accepted == 1 { "" } else { "s" }
            )));
        }
        if !rejected.is_empty() {
            self.set_notice(Notice::Error(format!(
                "Unsupported file{}: {}",
                if rejected.len() == 1 { "" } else { "s" },
                rejected.join(", ")
            )));
        }
    }

    fn drain_loads(&mut self) {
        let mut loaded = Vec::new();
        loop {
            match self.load_rx.try_recv() {
                Ok(Ok(LoadResult::Model(model))) => {
                    self.pending_loads = self.pending_loads.saturating_sub(1);
                    let notice = if model.diagnostics.needs_repair() {
                        Notice::Error(format!(
                            "Loaded {} — mesh issues: {}",
                            model.name(),
                            model.diagnostics.summary()
                        ))
                    } else if let Some(report) = &model.repair_report {
                        Notice::Info(format!(
                            "Loaded {} (repaired: {})",
                            model.name(),
                            report.summary()
                        ))
                    } else {
                        Notice::Info(format!("Loaded {}", model.name()))
                    };
                    self.set_notice(notice);
                    loaded.push(model);
                }
                Ok(Ok(LoadResult::Project { path, package })) => {
                    self.pending_loads = self.pending_loads.saturating_sub(1);
                    match self.apply_project_package(&path, package) {
                        Ok(message) => self.set_notice(Notice::Info(message)),
                        Err(error) => self.set_notice(Notice::Error(format!(
                            "Cannot open {}: {error}",
                            path.display()
                        ))),
                    }
                }
                Ok(Err(error)) => {
                    self.pending_loads = self.pending_loads.saturating_sub(1);
                    self.set_notice(Notice::Error(error));
                }
                Err(mpsc::TryRecvError::Empty) => break,
                Err(mpsc::TryRecvError::Disconnected) => break,
            }
        }
        if loaded.is_empty() {
            return;
        }
        self.undo = None;
        self.redo = None;
        if self.plates.is_empty() || self.packing || self.pack_due.is_some() {
            self.models.extend(loaded);
            self.drop_plate_view();
            self.refresh_auto_output();
            self.queue_repack(true);
        } else {
            for model in loaded {
                self.add_loaded_model(model);
            }
            self.refresh_auto_output();
        }
    }

    /// Put one new model on a plate without moving the parts that are already there.
    /// The active plate is tried first. A plate that has no room gets a new plate.
    fn add_loaded_model(&mut self, model: LoadedModel) {
        let name = model.name();
        let mesh = model.mesh.clone();
        let Some(machine) = self
            .catalog
            .as_ref()
            .and_then(|catalog| catalog.machine(&self.machine_id))
            .cloned()
        else {
            self.set_notice(Notice::Error(
                "The selected machine profile is not loaded".to_string(),
            ));
            return;
        };
        let order: Vec<usize> = std::iter::once(self.active_plate)
            .chain((0..self.plates.len()).filter(|index| *index != self.active_plate))
            .collect();
        for plate_index in order {
            let existing = if plate_index == self.active_plate {
                self.packed.clone()
            } else {
                self.plates[plate_index]
                    .base
                    .iter()
                    .zip(&self.plates[plate_index].transforms)
                    .map(|(base, transform)| {
                        transformed_part(base, transform).unwrap_or_else(|_| base.clone())
                    })
                    .collect()
            };
            let Ok(mut parts) = add_parts(
                &existing,
                vec![(name.clone(), mesh.clone())],
                &machine,
                self.gap_mm,
                self.auto_prepare,
            ) else {
                continue;
            };
            let Some(part) = parts.pop() else {
                continue;
            };
            self.models.push(model);
            let model_index = self.models.len() - 1;
            {
                let plate = &mut self.plates[plate_index];
                plate.models.push(model_index);
                plate.base.push(part.clone());
                plate.transforms.push(PartTransform::default());
                // The plate changed, so an old slice no longer matches it.
                plate.slice = PlateSlice::default();
            }
            if plate_index == self.active_plate {
                self.packed_base.push(part);
                self.transforms.push(PartTransform::default());
                self.rebuild_packed();
                self.selected = self.packed.len().checked_sub(1);
                self.invalidate_preview();
                self.fit_view(self.bed());
            }
            self.set_notice(Notice::Info(format!(
                "Added {name} to plate {}",
                plate_index + 1
            )));
            return;
        }
        // Every existing plate is full, so keep this part on a plate of its own.
        match pack_parts(
            vec![(name.clone(), mesh)],
            &machine,
            self.gap_mm,
            self.auto_prepare,
        ) {
            Ok(parts) => {
                self.models.push(model);
                let model_index = self.models.len() - 1;
                self.plates.push(Plate {
                    models: vec![model_index],
                    base: parts,
                    transforms: vec![PartTransform::default()],
                    markers: Vec::new(),
                    object_overrides: BTreeMap::new(),
                    z_range_modifiers: Vec::new(),
                    slice: PlateSlice::default(),
                });
                self.set_notice(Notice::Info(format!(
                    "Added {name} on new plate {}",
                    self.plates.len()
                )));
            }
            Err(error) => self.set_notice(Notice::Error(error.to_string())),
        }
    }

    fn suggested_file_name(&self) -> String {
        let stem = self
            .active_models()
            .first()
            .and_then(|index| self.models.get(*index))
            .or_else(|| self.models.first())
            .and_then(|model| model.path.file_stem())
            .map(|s| s.to_string_lossy().into_owned());
        let mut clean = String::new();
        if let Some(stem) = stem {
            clean.reserve(stem.len());
            for character in stem.chars() {
                if matches!(
                    character,
                    '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|'
                ) {
                    clean.push('_');
                } else {
                    clean.push(character);
                }
            }
        }
        let clean = clean.trim().trim_matches('.');
        let clean = if clean.is_empty() { "slicebear" } else { clean };
        let suffix = if self.plates.len() > 1 {
            format!("_plate{}", self.active_plate + 1)
        } else {
            String::new()
        };
        format!("{clean}{suffix}.gcode")
    }

    fn staged_dir() -> PathBuf {
        std::env::temp_dir().join(format!("slicebear-staged-{}", std::process::id()))
    }

    fn staged_slice_path(&self) -> PathBuf {
        Self::staged_dir().join(self.suggested_file_name())
    }

    fn refresh_auto_output(&mut self) {
        self.browse_name = self.suggested_file_name();
    }

    fn last_sliced_path(&self) -> Option<PathBuf> {
        self.report.as_ref().map(|report| report.output.clone())
    }

    /// True when the active plate has a slice that matches the current settings. The
    /// preview does not count: it may be absent while its file is read back after a trim.
    fn has_fresh_slice(&self) -> bool {
        self.report.is_some() && !self.settings_stale && !self.slicing
    }

    fn printer_destination(&self) -> Option<String> {
        self.catalog
            .as_ref()
            .and_then(|catalog| catalog.machine(&self.machine_id))
            .and_then(|machine| machine.profile.network.as_ref())
            .and_then(network_destination)
    }

    fn open_export_prompt(&mut self) {
        let Some(saved) = self.last_sliced_path() else {
            self.set_notice(Notice::Error("Slice a plate before saving".to_string()));
            return;
        };
        let target = self
            .browse_dir
            .join(self.suggested_file_name())
            .display()
            .to_string();
        self.browse_name = self.suggested_file_name();
        self.save_prompt = Some(SavePrompt {
            source: SaveSource::Gcode { saved },
            target,
            error: None,
        });
    }

    fn open_export_stl_prompt(&mut self, local: usize, global: usize) {
        if self.slicing {
            self.set_notice(Notice::Error(
                "Cancel the slice before exporting a mesh".to_string(),
            ));
            return;
        }
        let Some(model) = self.models.get(global) else {
            return;
        };
        let name = suggested_stl_name(model);
        let packed_matches = self.active_model_index(local) == Some(global);
        let mesh = if packed_matches {
            self.packed
                .get(local)
                .map_or_else(|| model.mesh.clone(), |part| part.mesh.clone())
        } else {
            model.mesh.clone()
        };
        let target = self.browse_dir.join(&name).display().to_string();
        self.browse_name = name;
        self.save_prompt = Some(SavePrompt {
            source: SaveSource::Mesh {
                mesh,
                folder: self.browse_dir.clone(),
            },
            target,
            error: None,
        });
    }

    /// Build the 3MF project payload from the current workspace and all plates.
    fn capture_project(&self) -> Result<(Project3mf, Vec<Mesh>), String> {
        if self.models.is_empty() {
            return Err("Add a model before saving a project".to_string());
        }
        if self.plates.is_empty()
            || self.packing
            || self.pack_due.is_some()
            || self.pending_loads > 0
        {
            return Err("Wait for plate packing to finish before saving a project".to_string());
        }
        if self.active_plate >= self.plates.len() {
            return Err("The active plate is not ready".to_string());
        }
        let mut models = Vec::with_capacity(self.models.len());
        let mut meshes = Vec::with_capacity(self.models.len());
        for model in &self.models {
            if model.paint.len() != model.mesh.triangles.len() {
                return Err(format!(
                    "Model '{}' has a paint mask that does not match its mesh",
                    model.name()
                ));
            }
            let paint = model
                .paint
                .iter()
                .enumerate()
                .filter_map(|(triangle, kind)| {
                    kind.map(|kind| ProjectPaint3mf {
                        triangle,
                        kind: match kind {
                            PaintKind::Support => ProjectPaint3mfKind::Support,
                            PaintKind::Block => ProjectPaint3mfKind::Block,
                            PaintKind::SeamPrefer => ProjectPaint3mfKind::SeamPrefer,
                            PaintKind::SeamBlock => ProjectPaint3mfKind::SeamBlock,
                        },
                    })
                })
                .collect();
            models.push(ProjectModel3mf {
                label: model.label.clone(),
                path: model.path.display().to_string(),
                triangles: model.mesh.triangles.len(),
                paint,
            });
            meshes.push(model.mesh.clone());
        }
        let mut plates = Vec::with_capacity(self.plates.len());
        for (plate_index, plate) in self.plates.iter().enumerate() {
            let active = plate_index == self.active_plate;
            let base = if active {
                &self.packed_base
            } else {
                &plate.base
            };
            let transforms = if active {
                &self.transforms
            } else {
                &plate.transforms
            };
            if base.len() != plate.models.len() || transforms.len() != base.len() {
                return Err(format!("Plate {} is not ready to save", plate_index + 1));
            }
            let markers = if active {
                &self.markers
            } else {
                &plate.markers
            };
            let overrides = if active {
                &self.object_overrides
            } else {
                &plate.object_overrides
            };
            let ranges = if active {
                &self.z_range_modifiers
            } else {
                &plate.z_range_modifiers
            };
            let mut parts = Vec::with_capacity(base.len());
            for (local, part) in base.iter().enumerate() {
                let model_index = plate.models[local];
                let model = self.models.get(model_index).ok_or_else(|| {
                    format!("Plate {} references a missing model", plate_index + 1)
                })?;
                parts.push(ProjectPart3mf {
                    model: model_index,
                    name: part.name.clone(),
                    footprint_mm: part.footprint_mm,
                    position_mm: part.position_mm,
                    orientation: project_orientation(&part.orientation),
                    transform: project_transform(&transforms[local]),
                    build_transform: build_transform_for(&model.mesh, part, &transforms[local])?,
                });
            }
            plates.push(ProjectPlate3mf {
                parts,
                markers: markers
                    .iter()
                    .map(|marker| ProjectMarker3mf {
                        layer: marker.layer,
                        kind: match marker.kind {
                            LayerMarkerKind::Pause => ProjectMarker3mfKind::Pause,
                            LayerMarkerKind::FilamentChange => ProjectMarker3mfKind::FilamentChange,
                        },
                    })
                    .collect(),
                object_overrides: overrides
                    .iter()
                    .map(|(object, value)| ProjectObjectOverride3mf {
                        object: *object,
                        perimeters: value.perimeters,
                        infill_density: value.infill_density,
                    })
                    .collect(),
                z_range_modifiers: ranges
                    .iter()
                    .map(|range| ProjectZRangeModifier3mf {
                        z_min_mm: range.z_min_mm,
                        z_max_mm: range.z_max_mm,
                        layer_height_mm: range.layer_height_mm,
                        perimeters: range.perimeters,
                        infill_density: range.infill_density,
                    })
                    .collect(),
            });
        }
        let mut print_edits = self.print_edits.clone();
        let has_print_overrides = print_edits.differs || print_edits.dirty;
        if has_print_overrides {
            print_edits.differs = true;
            print_edits.dirty = false;
        }
        let print_settings = if has_print_overrides {
            Some(toml_project_value(&print_edits)?)
        } else {
            None
        };
        let workspace = ProjectWorkspace {
            adaptive: self.adaptive,
            supports: self.supports,
            brim: self.brim,
            brim_width_mm: self.brim_width_mm,
            wall_ordering: self.wall_ordering.clone(),
            perimeter_engine: self.perimeter_engine.clone(),
            reverse_on_odd_overhangs: self.reverse_on_odd_overhangs,
            scarf_seams: self.scarf_seams,
            scarf_length_mm: self.scarf_length_mm,
            scarf_steps: self.scarf_steps,
            seam_position: self.seam_position.clone(),
            auto_repair: self.auto_repair,
            gap_mm: self.gap_mm,
        };
        let project = Project3mf {
            version: PROJECT_FORMAT_VERSION,
            machine_id: self.machine_id.clone(),
            material_id: self.material_id.clone(),
            preset: self.preset.label().to_string(),
            spool_id: self.inventory.selected,
            active_plate: self.active_plate,
            models,
            plates,
            print_settings,
            workspace: Some(toml_project_value(&workspace)?),
        };
        Ok((project, meshes))
    }

    fn open_save_project_prompt(&mut self) {
        let (project, meshes) = match self.capture_project() {
            Ok(value) => value,
            Err(error) => {
                self.set_notice(Notice::Error(error));
                return;
            }
        };
        let name = suggested_project_name(&self.models);
        let target = self.browse_dir.join(&name).display().to_string();
        self.browse_name = name;
        self.save_prompt = Some(SavePrompt {
            source: SaveSource::Project {
                project: Box::new(project),
                meshes,
                folder: self.browse_dir.clone(),
            },
            target,
            error: None,
        });
    }

    fn apply_project_package(
        &mut self,
        path: &Path,
        package: ProjectPackage3mf,
    ) -> Result<String, String> {
        if self.slicing {
            return Err("Cancel the slice before opening a project".to_string());
        }
        let ProjectPackage3mf {
            project,
            meshes: raw_meshes,
        } = package;
        if project.version != PROJECT_FORMAT_VERSION {
            return Err(format!(
                "Unsupported SliceBear project version {} (expected {PROJECT_FORMAT_VERSION})",
                project.version
            ));
        }
        if project.models.len() != raw_meshes.len() {
            return Err("Project model count does not match the 3MF geometry".to_string());
        }
        if project.plates.is_empty() {
            return Err("Project contains no plates".to_string());
        }
        if project.active_plate >= project.plates.len() {
            return Err("Project active plate is out of range".to_string());
        }
        let preset = Preset::parse(&project.preset).map_err(|error| error.to_string())?;
        let print_settings = project
            .print_settings
            .as_ref()
            .map(from_toml_project_value::<PrintEdits>)
            .transpose()?;
        let workspace = project
            .workspace
            .as_ref()
            .map(from_toml_project_value::<ProjectWorkspace>)
            .transpose()?;

        let (loaded_models, restored_plates) =
            restore_project_geometry(path, &project, &raw_meshes)?;

        let mut warnings = Vec::new();
        let machine_available = self
            .catalog
            .as_ref()
            .is_some_and(|catalog| catalog.machine(&project.machine_id).is_some());
        if machine_available {
            self.machine_id = project.machine_id.clone();
        } else {
            warnings.push(format!(
                "machine '{}' is not loaded; kept '{}'",
                project.machine_id, self.machine_id
            ));
        }
        let material_available = self
            .catalog
            .as_ref()
            .is_some_and(|catalog| catalog.material(&project.material_id).is_some());
        if material_available {
            self.material_id = project.material_id.clone();
        } else {
            warnings.push(format!(
                "material '{}' is not loaded; kept '{}'",
                project.material_id, self.material_id
            ));
        }
        self.preset = preset;
        self.refresh_profile_drift();
        self.sync_edits_from_catalog();
        if let Some(workspace) = workspace {
            self.adaptive = workspace.adaptive;
            self.supports = workspace.supports;
            self.brim = workspace.brim;
            self.brim_width_mm = workspace.brim_width_mm;
            self.wall_ordering = workspace.wall_ordering;
            self.perimeter_engine = workspace.perimeter_engine;
            self.reverse_on_odd_overhangs = workspace.reverse_on_odd_overhangs;
            self.scarf_seams = workspace.scarf_seams;
            self.scarf_length_mm = workspace.scarf_length_mm;
            self.scarf_steps = workspace.scarf_steps;
            self.seam_position = workspace.seam_position;
            self.auto_repair = workspace.auto_repair;
            self.gap_mm = workspace.gap_mm;
        }
        if let Some(mut edits) = print_settings {
            edits.differs = edits.differs || edits.dirty;
            edits.dirty = false;
            self.print_edits = edits;
        }
        self.inventory.selected = None;
        if let Some(spool_id) = project.spool_id {
            if self.inventory.get(spool_id).is_some() {
                self.inventory.selected = Some(spool_id);
            } else {
                warnings.push(format!("spool {spool_id} is not in the inventory"));
            }
        }
        if let Some(inventory_path) = &self.inventory_path {
            if let Err(error) = self.inventory.save(inventory_path) {
                warnings.push(format!("cannot save the filament inventory: {error}"));
            }
        }

        // Stop any pack queued for the previous workspace; its result would overwrite
        // the restored plate transforms.
        self.pack_generation = self.pack_generation.wrapping_add(1);
        self.pack_due = None;
        self.packing = false;
        self.pack_fit = false;
        self.drop_plate_view();
        self.undo = None;
        self.redo = None;
        let model_count = loaded_models.len();
        let plate_count = restored_plates.len();
        self.models = loaded_models;
        self.plates = restored_plates;
        self.active_plate = project.active_plate;
        let plate = &self.plates[self.active_plate];
        self.packed_base = plate.base.clone();
        self.transforms = plate.transforms.clone();
        self.markers = plate.markers.clone();
        self.object_overrides = plate.object_overrides.clone();
        self.z_range_modifiers = plate.z_range_modifiers.clone();
        self.rebuild_packed();
        self.selected = if self.packed.is_empty() {
            None
        } else {
            Some(0)
        };
        self.paint_mode = PaintMode::Off;
        self.painting = false;
        self.pending_face = false;
        self.drag_part = None;
        self.active_tab = WorkspaceTab::Plater;
        self.confirm_clear = false;
        self.save_prompt = None;
        self.transform_undo.clear();
        self.transform_redo.clear();
        self.refresh_auto_output();
        self.fit_view(self.bed());
        let mut message = format!(
            "Opened {} ({plate_count} plate{}, {model_count} model{})",
            path.display(),
            if plate_count == 1 { "" } else { "s" },
            if model_count == 1 { "" } else { "s" }
        );
        if !warnings.is_empty() {
            message.push_str(". ");
            message.push_str(&warnings.join("; "));
        }
        Ok(message)
    }

    fn request_slice(&mut self, ctx: &egui::Context, send_after: bool) {
        if self.slicing {
            return;
        }
        if send_after && self.printer_destination().is_none() {
            self.set_notice(Notice::Error(
                "This machine has no [network] block to send to".to_string(),
            ));
            return;
        }
        self.refresh_auto_output();
        let output = self.staged_slice_path();
        self.start_slice(ctx, output, send_after);
    }

    fn start_slice(&mut self, ctx: &egui::Context, output: PathBuf, send_after: bool) {
        if self.slicing {
            return;
        }
        if self.packing {
            self.set_notice(Notice::Info(
                "Wait for the plate packing to finish".to_string(),
            ));
            return;
        }
        self.save_prompt = None;
        self.preview_reload = None;
        if self.models.is_empty() {
            self.set_notice(Notice::Error("Add a model before slicing".to_string()));
            return;
        }
        let Some(model_index) = self.active_models().first().copied() else {
            self.set_notice(Notice::Error("The active plate is empty".to_string()));
            return;
        };
        if self.packed.is_empty() {
            self.set_notice(Notice::Error(
                self.pack_error
                    .clone()
                    .unwrap_or_else(|| "The build plate is empty".to_string()),
            ));
            return;
        }
        if let Err(error) = merge_parts(&self.packed) {
            self.set_notice(Notice::Error(error.to_string()));
            return;
        }
        let parts = self.packed.clone();
        let painted = self.painted_labels();
        let has_paint = self.has_paint();
        if has_paint && painted.len() != parts.len() {
            self.set_notice(Notice::Error(
                "Wait for the plate to finish repacking before slicing".to_string(),
            ));
            return;
        }
        if let Some(parent) = output
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
        {
            if let Err(error) = std::fs::create_dir_all(parent) {
                self.set_notice(Notice::Error(format!(
                    "Cannot create {}: {error}",
                    parent.display()
                )));
                return;
            }
        }
        self.slice_seq = self.slice_seq.wrapping_add(1);
        let file_name = output
            .file_name()
            .map(|name| name.to_string_lossy().to_string())
            .unwrap_or_else(|| "slicebear.gcode".to_string());
        let temporary = output.with_file_name(format!(
            ".{file_name}.{}.{}.tmp",
            std::process::id(),
            self.slice_seq
        ));
        let spool_cal = self
            .inventory
            .selected()
            .map(|spool| spool.resolved_calibration(&self.machine_id))
            .unwrap_or_default();
        let request = SliceRequest {
            model: self.models[model_index].path.clone(),
            config_dir: self.config_dir.clone(),
            machine_id: self.machine_id.clone(),
            material_id: self.material_id.clone(),
            preset: self.preset,
            output: temporary.clone(),
            overrides: Overrides {
                layer_height_mm: self
                    .print_edits
                    .differs
                    .then_some(self.print_edits.layer_height_mm),
                perimeters: self
                    .print_edits
                    .differs
                    .then_some(self.print_edits.perimeters),
                infill_density: self
                    .print_edits
                    .differs
                    .then_some((self.print_edits.infill_density_pct / 100.0).clamp(0.0, 1.0)),
                infill_pattern: self
                    .print_edits
                    .differs
                    .then_some(self.print_edits.infill_pattern),
                adaptive: Some(self.adaptive),
                overhang_cooling: Some(self.print_edits.overhang_cooling),
                supports: Some(self.supports),
                support_style: self
                    .print_edits
                    .differs
                    .then(|| self.print_edits.support_style.clone()),
                support_build_plate_only: self
                    .print_edits
                    .differs
                    .then_some(self.print_edits.support_build_plate_only),
                outer_wall_width_mm: (self.print_edits.differs
                    && self.print_edits.outer_wall_width_mm > 0.0)
                    .then_some(self.print_edits.outer_wall_width_mm),
                inner_wall_width_mm: (self.print_edits.differs
                    && self.print_edits.inner_wall_width_mm > 0.0)
                    .then_some(self.print_edits.inner_wall_width_mm),
                infill_width_mm: (self.print_edits.differs
                    && self.print_edits.infill_width_mm > 0.0)
                    .then_some(self.print_edits.infill_width_mm),
                top_surface_width_mm: (self.print_edits.differs
                    && self.print_edits.top_surface_width_mm > 0.0)
                    .then_some(self.print_edits.top_surface_width_mm),
                brim_width_mm: Some(if self.brim { self.brim_width_mm } else { 0.0 }),
                brim_type: self
                    .print_edits
                    .differs
                    .then(|| self.print_edits.brim_type.clone()),
                mouse_ear_radius_mm: self
                    .print_edits
                    .differs
                    .then_some(self.print_edits.mouse_ear_radius_mm),
                draft_shield: self
                    .print_edits
                    .differs
                    .then_some(self.print_edits.draft_shield),
                heat_soak_min: None,
                shrinkage_xy_pct: None,
                skirt_loops: self
                    .print_edits
                    .differs
                    .then_some(self.print_edits.skirt_loops),
                xy_hole_compensation_mm: self
                    .print_edits
                    .differs
                    .then_some(self.print_edits.xy_hole_compensation_mm),
                xy_contour_compensation_mm: self
                    .print_edits
                    .differs
                    .then_some(self.print_edits.xy_contour_compensation_mm),
                elephant_foot_compensation_mm: self
                    .print_edits
                    .differs
                    .then_some(self.print_edits.elephant_foot_compensation_mm),
                ironing: Some(self.print_edits.ironing),
                fuzzy_skin_thickness_mm: self
                    .print_edits
                    .differs
                    .then_some(self.print_edits.fuzzy_skin_thickness_mm),
                fuzzy_skin_point_dist_mm: self
                    .print_edits
                    .differs
                    .then_some(self.print_edits.fuzzy_skin_point_dist_mm),
                fuzzy_skin_seed: self
                    .print_edits
                    .differs
                    .then_some(self.print_edits.fuzzy_skin_seed),
                gradual_infill_steps: self
                    .print_edits
                    .differs
                    .then_some(self.print_edits.gradual_infill_steps),
                gradual_infill_step_height_mm: self
                    .print_edits
                    .differs
                    .then_some(self.print_edits.gradual_infill_step_height_mm),
                bridge_flow_ratio: self
                    .print_edits
                    .differs
                    .then_some(self.print_edits.bridge_flow_ratio),
                sequential: Some(self.print_edits.sequential),
                wall_ordering: Some(self.wall_ordering.clone()),
                perimeter_engine: Some(self.perimeter_engine.clone()),
                reverse_on_odd_overhangs: Some(self.reverse_on_odd_overhangs),
                scarf_seams: Some(self.scarf_seams),
                scarf_length_mm: Some(self.scarf_length_mm),
                scarf_steps: Some(self.scarf_steps),
                seam_position: Some(self.seam_position.clone()),
                auto_repair: Some(self.auto_repair),
                nozzle_temp_c: spool_cal.nozzle_temp_c,
                bed_temp_c: spool_cal.bed_temp_c,
                flow_ratio: spool_cal.flow_ratio,
                max_volumetric_flow_mm3_s: spool_cal.max_volumetric_flow_mm3_s,
                pressure_advance: spool_cal.pressure_advance,
                retract_override_mm: spool_cal.retract_mm,
                wipe_mm: spool_cal.wipe_mm,
                layer_markers: self.markers.clone(),
                z_range_modifiers: self.z_range_modifiers.clone(),
                object_overrides: self
                    .object_overrides
                    .values()
                    .copied()
                    .filter(|value| value.perimeters.is_some() || value.infill_density.is_some())
                    .collect(),
            },
            dispatch: false,
        };
        let plate = if self.plates.len() > 1 {
            format!(" (plate {})", self.active_plate + 1)
        } else {
            String::new()
        };
        let name = if self.packed.len() == 1 {
            format!("{}{plate}", self.models[model_index].name())
        } else {
            format!("{} parts{plate}", self.packed.len())
        };
        let (tx, rx) = mpsc::channel();
        self.slice_rx = Some(rx);
        self.slicing = true;
        self.slice_started = Some(std::time::Instant::now());
        self.slice_canceled = false;
        self.slice_settings_version = self.settings_version;
        self.slice_temp = Some(temporary);
        self.slice_output = Some(output.clone());
        self.send_after_slice = send_after;
        self.set_notice(Notice::Info(format!(
            "Slicing {} for {}...",
            name,
            self.catalog
                .as_ref()
                .map(|catalog| catalog.machine_name(&self.machine_id))
                .unwrap_or("the selected machine")
        )));
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let result = if has_paint {
                slice_plate_painted(&request, &parts, &painted, name)
            } else {
                slice_plate(&request, &parts, name)
            }
            .map(|report| {
                let gcode = std::fs::read_to_string(&report.output).unwrap_or_default();
                let preview = ToolpathPreview::parse(&gcode);
                (report, preview)
            })
            .map_err(|error| error.to_string());
            let _ = tx.send(result);
            ctx.request_repaint();
        });
    }

    fn cancel_slice(&mut self) {
        if !self.slicing {
            return;
        }
        // The core pipeline has no stop flag. Stop waiting for it, discard its temporary
        // result when it ends, and let the user keep working. The old output is untouched.
        if let Some(receiver) = self.slice_rx.take() {
            let temporary = self.slice_temp.take();
            std::thread::spawn(move || {
                let _ = receiver.recv();
                if let Some(path) = temporary {
                    let _ = std::fs::remove_file(path);
                }
            });
        }
        self.slice_output = None;
        self.send_after_slice = false;
        self.slice_started = None;
        self.slice_canceled = false;
        self.slicing = false;
        self.set_notice(Notice::Info(
            "Slice canceled. The output file was not changed.".to_string(),
        ));
    }

    fn finish_slice(&mut self) {
        self.slice_rx = None;
        self.slicing = false;
        self.slice_started = None;
        self.slice_canceled = false;
        self.slice_output = None;
        self.send_after_slice = false;
    }

    fn drain_dispatch(&mut self) {
        let result = self.dispatch_rx.as_ref().map(Receiver::try_recv);
        let Some(result) = result else {
            return;
        };
        if matches!(result, Err(mpsc::TryRecvError::Empty)) {
            return;
        }
        let saved = self.dispatch_saved.take();
        let prompt_open = saved.as_ref().is_some_and(|saved| {
            self.save_prompt.as_ref().is_some_and(|prompt| {
                matches!(&prompt.source, SaveSource::Gcode { saved: target } if target == saved)
            })
        });
        match result {
            Ok(Ok(report)) => {
                self.dispatch_rx = None;
                if prompt_open {
                    self.save_prompt = None;
                }
                let mut message = format!("Sent {} to {}", report.filename, report.target);
                if report.woke {
                    message.push_str("; printer woken");
                }
                if report.started {
                    message.push_str("; print started");
                }
                if let Some((id, grams)) = self.pending_stock.take() {
                    if report.started {
                        if let Some(stock) = self.inventory.take_grams(id, grams) {
                            message.push_str(&format!(
                                "; used {:.1} g of {}, {:.0} g left",
                                stock.used_g, stock.name, stock.left_g
                            ));
                            if stock.short {
                                message.push_str(" (the spool is empty)");
                            }
                            if let Some(path) = self.inventory_path.clone() {
                                if let Err(error) = self.inventory.save(&path) {
                                    message.push_str(&format!(
                                        "; cannot save the spool list: {error}"
                                    ));
                                }
                            }
                        }
                    } else {
                        message.push_str("; stock not changed because the print did not start");
                    }
                }
                // Ask for the printer state at once so the panel shows the new job.
                self.printer_status = None;
                self.printer_error = None;
                self.status_poll_at = Some(std::time::Instant::now());
                // Replace an earlier send error so a successful retry is visible.
                self.notice = Some(Notice::Info(message));
            }
            Ok(Err(error)) => {
                self.dispatch_rx = None;
                self.pending_stock = None;
                let message = format!("Cannot send: {error}");
                if prompt_open {
                    if let Some(prompt) = self.save_prompt.as_mut() {
                        prompt.error = Some(message.clone());
                    }
                }
                self.set_notice(Notice::Error(message));
            }
            Err(mpsc::TryRecvError::Empty) => {}
            Err(mpsc::TryRecvError::Disconnected) => {
                self.dispatch_rx = None;
                self.pending_stock = None;
                let message = "The send stopped without a result".to_string();
                if prompt_open {
                    if let Some(prompt) = self.save_prompt.as_mut() {
                        prompt.error = Some(message.clone());
                    }
                }
                self.set_notice(Notice::Error(message));
            }
        }
    }

    /// Save the spool list after a change. A failure keeps the list in memory and
    /// tells the user, so the current session still works.
    fn persist_inventory(&mut self) {
        let Some(path) = self.inventory_path.clone() else {
            return;
        };
        if let Err(error) = self.inventory.save(&path) {
            self.set_notice(Notice::Error(format!(
                "Cannot save the filament inventory: {error}"
            )));
        }
    }

    /// The selected spool and the grams the last slice needs. Only a started print
    /// subtracts this from the stock.
    fn spool_usage(&self) -> Option<(u64, f64)> {
        let id = self.inventory.selected?;
        let grams = self.report.as_ref()?.stats.filament_g;
        (grams > 0.0 && self.inventory.get(id).is_some()).then_some((id, grams))
    }

    fn sync_logged_job_completion(
        profile: &config::MachineProfile,
        filename: &str,
        base_url: &str,
        job_id: i64,
    ) -> Result<String, String> {
        let timeout = std::time::Duration::from_secs(24 * 60 * 60);
        match dispatch::wait_for_completion(profile, filename, timeout) {
            PrintOutcome::Completed => benchbear::mark_print_job_done(base_url, job_id)
                .map(|_| format!("Marked BenchBear print job #{job_id} done"))
                .map_err(|error| format!("BenchBear completion sync failed: {error}")),
            PrintOutcome::Stopped(state) => Err(format!(
                "BenchBear print job #{job_id} not marked done: printer reported {state}"
            )),
            PrintOutcome::TimedOut => Err(format!(
                "BenchBear job #{job_id} was not marked done: no completion in 24 hours"
            )),
        }
    }

    fn benchbear_base_url(&self) -> String {
        let base = std::env::var("BENCHBEAR_URL")
            .ok()
            .filter(|v| !v.trim().is_empty())
            .unwrap_or_else(|| {
                let u = self.benchbear_url.trim();
                if u.is_empty() {
                    "http://127.0.0.1:8090".to_string()
                } else {
                    u.to_string()
                }
            });
        base.trim_end_matches('/').to_string()
    }

    /// Append a late status to the visible info message, or show it when no notice is
    /// visible. A visible error stays in place.
    fn append_notice(&mut self, detail: &str) {
        match &mut self.notice {
            Some(Notice::Info(text)) => {
                if !text.is_empty() {
                    text.push_str("; ");
                }
                text.push_str(detail);
            }
            Some(Notice::Error(_)) => {}
            None => self.notice = Some(Notice::Info(detail.to_string())),
        }
    }

    fn poll_benchbear_job(&mut self) {
        let mut results = Vec::new();
        self.benchbear_job_rxs.retain(|rx| loop {
            match rx.try_recv() {
                Ok(result) => results.push(result),
                Err(mpsc::TryRecvError::Empty) => return true,
                Err(mpsc::TryRecvError::Disconnected) => return false,
            }
        });
        for result in results {
            match result {
                Ok(message) => {
                    self.benchbear_detected = Some(true);
                    self.benchbear_status = Some(message.clone());
                    self.append_notice(&message);
                }
                Err(error) => {
                    self.benchbear_status = Some(error.clone());
                    self.append_notice(&error);
                }
            }
        }
    }

    fn start_benchbear_sync(&mut self, ctx: &egui::Context, push_from_benchbear: bool) {
        if self.benchbear_rx.is_some() {
            return;
        }
        if !push_from_benchbear {
            if let Some(path) = crate::prefs::inventory_path() {
                let _ = self.inventory.save(&path);
            }
        }
        let base = self.benchbear_base_url();
        let endpoint = if push_from_benchbear {
            format!("{base}/api/printing/slicebear/push")
        } else {
            format!("{base}/api/printing/slicebear/sync")
        };
        let (tx, rx) = mpsc::channel();
        self.benchbear_rx = Some(rx);
        self.benchbear_status = Some(if push_from_benchbear {
            "Getting spools from BenchBear...".to_string()
        } else {
            "Sending spools and printers to BenchBear...".to_string()
        });
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let agent = ureq::AgentBuilder::new()
                .timeout(std::time::Duration::from_secs(4))
                .build();
            let result = match agent.post(&endpoint).call() {
                Ok(_) => {
                    let msg = if push_from_benchbear {
                        "Merged spools from BenchBear and reloaded filament.toml.".to_string()
                    } else {
                        "Sent spools and printer profiles to BenchBear.".to_string()
                    };
                    Ok((push_from_benchbear, msg))
                }
                Err(ureq::Error::Status(code, resp)) => {
                    let detail = resp.into_string().unwrap_or_default();
                    let detail = detail.trim();
                    if detail.is_empty() {
                        Err(format!(
                            "BenchBear returned HTTP {code}. Local filament.toml was kept."
                        ))
                    } else {
                        Err(format!("BenchBear HTTP {code}: {detail}"))
                    }
                }
                Err(ureq::Error::Transport(_)) => Err(format!(
                    "BenchBear is offline at {base}. Local filament.toml was kept."
                )),
            };
            let _ = tx.send(result);
            ctx.request_repaint();
        });
    }

    fn poll_benchbear(&mut self) {
        let Some(rx) = &self.benchbear_rx else {
            return;
        };
        match rx.try_recv() {
            Ok(Ok((reload, msg))) => {
                self.benchbear_rx = None;
                self.benchbear_detected = Some(true);
                if reload {
                    if let Some(path) = crate::prefs::inventory_path() {
                        self.inventory = Inventory::load(&path);
                    }
                }
                self.benchbear_status = Some(msg.clone());
                self.set_notice(Notice::Info(msg));
            }
            Ok(Err(err)) => {
                self.benchbear_rx = None;
                if err.contains("offline") {
                    self.benchbear_detected = Some(false);
                } else {
                    self.benchbear_detected = Some(true);
                }
                self.benchbear_status = Some(err.clone());
                self.set_notice(Notice::Error(err));
            }
            Err(mpsc::TryRecvError::Empty) => {}
            Err(mpsc::TryRecvError::Disconnected) => {
                self.benchbear_rx = None;
            }
        }
    }

    fn poll_link_fetch(&mut self) {
        let result = self.link_fetch.as_ref().map(Receiver::try_recv);
        match result {
            Some(Ok(Ok(info))) => {
                self.link_fetch = None;
                self.apply_product_info(info);
            }
            Some(Ok(Err(error))) => {
                self.link_fetch = None;
                self.link_error = Some(error);
            }
            Some(Err(mpsc::TryRecvError::Disconnected)) => {
                self.link_fetch = None;
                self.link_error = Some("The link reader stopped".to_string());
            }
            Some(Err(mpsc::TryRecvError::Empty)) | None => {}
        }
    }

    fn apply_product_info(&mut self, info: ProductInfo) {
        let material = self.catalog.as_ref().and_then(|catalog| {
            if info.material.is_empty() {
                return None;
            }
            catalog
                .materials
                .iter()
                .find(|material| {
                    material.id == info.material
                        || material.name.to_ascii_lowercase().contains(&info.material)
                })
                .map(|material| material.id.clone())
        });
        let Some(draft) = self.spool_edit.as_mut() else {
            return;
        };
        if !info.title.is_empty() {
            draft.name = info.title;
        }
        if !info.color_name.is_empty() {
            draft.color_name = info.color_name;
        }
        if !info.color_hex.is_empty() {
            draft.color = info.color_hex;
        }
        if let Some(id) = material {
            draft.material = id;
        }
        if let Some(weight) = info.weight_g {
            let was_full = draft.id.is_none() || (draft.remaining_g - draft.full_g).abs() < 0.01;
            draft.full_g = weight;
            if was_full {
                draft.remaining_g = weight;
            }
            draft.remaining_g = draft.remaining_g.min(weight);
        }
        self.link_error = None;
    }

    fn draw_inventory(&mut self, ctx: &egui::Context) {
        if !self.inventory_open {
            return;
        }
        let mut open = true;
        egui::Window::new("Filament inventory")
            .id(Id::new("filament-inventory"))
            .open(&mut open)
            .default_width(500.0)
            .resizable(false)
            .collapsible(false)
            .show(ctx, |ui| {
                egui::ScrollArea::vertical()
                    .max_height(560.0)
                    .show(ui, |ui| self.inventory_body(ui, ctx));
            });
        self.inventory_open = open;
    }

    fn spools_page(&mut self, ctx: &egui::Context) {
        egui::CentralPanel::default().show(ctx, |ui| {
            egui::ScrollArea::vertical().show(ui, |ui| {
                ui.set_max_width(760.0);
                ui.add_space(6.0);
                self.inventory_body(ui, ctx);
            });
        });
    }

    fn inventory_body(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let palette = UiPalette::from_visuals(ui.visuals());
        ui.label(RichText::new("Spools").strong());
        ui.label(
            RichText::new("A print subtracts its estimated filament when the printer starts it.")
                .small()
                .color(palette.muted_text),
        );
        ui.add_space(4.0);
        let bb_busy = self.benchbear_rx.is_some();
        ui.horizontal(|ui| {
            if ui
                .add_enabled(!bb_busy, egui::Button::new("Send to BenchBear"))
                .on_hover_text("Import SliceBear spools and printer profiles into BenchBear (POST /api/printing/slicebear/sync)")
                .clicked()
            {
                self.start_benchbear_sync(ctx, false);
            }
            if ui
                .add_enabled(!bb_busy, egui::Button::new("Get from BenchBear"))
                .on_hover_text("Merge BenchBear spools into filament.toml and reload (POST /api/printing/slicebear/push)")
                .clicked()
            {
                self.start_benchbear_sync(ctx, true);
            }
        });
        if let Some(status) = &self.benchbear_status {
            ui.label(RichText::new(status).small().color(palette.muted_text));
        }
        ui.add_space(4.0);
        let spools = self.inventory.spools.clone();
        if spools.is_empty() {
            ui.label("No spools yet. Add one below.");
        }
        let mut edit: Option<Spool> = None;
        let mut delete: Option<u64> = None;
        let mut use_spool: Option<u64> = None;
        let mut confirm: Option<u64> = None;
        let mut cancel_delete = false;
        for spool in &spools {
            let material_name = self
                .catalog
                .as_ref()
                .map(|catalog| catalog.material_name(&spool.material).to_string())
                .unwrap_or_else(|| spool.material.clone());
            ui.horizontal(|ui| {
                spool_swatch(ui, spool.color32(), 12.0);
                ui.vertical(|ui| {
                    ui.label(RichText::new(short_message(&spool.name, 40)).strong())
                        .on_hover_text(&spool.name);
                    ui.label(
                        RichText::new(format!(
                            "{} · {:.0} / {:.0} g",
                            material_name, spool.remaining_g, spool.full_g
                        ))
                        .small()
                        .color(palette.muted_text),
                    );
                    if let Some(summary) = spool.calibration_summary() {
                        ui.label(
                            RichText::new(format!("Default: {summary}"))
                                .small()
                                .color(palette.ok_text),
                        );
                    }
                    for (machine_id, summary) in spool.machine_summaries() {
                        ui.label(
                            RichText::new(format!("{machine_id}: {summary}"))
                                .small()
                                .color(palette.ok_text),
                        );
                    }
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.small_button("Delete").clicked() {
                        delete = Some(spool.id);
                    }
                    if ui.small_button("Edit").clicked() {
                        edit = Some(spool.clone());
                    }
                    if ui.small_button("Use").clicked() {
                        use_spool = Some(spool.id);
                    }
                });
            });
            ui.add(
                egui::ProgressBar::new(spool.percent_left())
                    .text(format!("{:.0}% left", spool.percent_left() * 100.0)),
            );
            if !spool.link.is_empty() {
                ui.hyperlink_to("Product page", &spool.link);
            }
            if self.spool_delete == Some(spool.id) {
                ui.horizontal(|ui| {
                    ui.colored_label(palette.error_text, "Delete this spool?");
                    if ui.button("Yes, delete").clicked() {
                        confirm = Some(spool.id);
                    }
                    if ui.button("Cancel").clicked() {
                        cancel_delete = true;
                    }
                });
            }
            ui.separator();
        }
        if let Some(spool) = edit {
            self.spool_edit = Some(SpoolEdit::from_spool(&spool, &self.machine_id));
            self.link_error = None;
        }
        if let Some(id) = delete {
            self.spool_delete = Some(id);
        }
        if let Some(id) = use_spool {
            self.inventory.selected = Some(id);
            if let Some(material) = self.inventory.get(id).map(|spool| spool.material.clone()) {
                if !material.is_empty() && material != self.material_id {
                    self.material_id = material;
                    self.mark_settings_stale();
                }
            }
            self.persist_inventory();
        }
        if let Some(id) = confirm {
            self.inventory.remove(id);
            self.spool_delete = None;
            self.persist_inventory();
        }
        if cancel_delete {
            self.spool_delete = None;
        }
        ui.add_space(4.0);
        if self.spool_edit.is_none() && ui.button("+ Add spool").clicked() {
            self.spool_edit = Some(SpoolEdit::new(&self.material_id, &self.machine_id));
            self.link_error = None;
        }
        if let Some(draft) = self.spool_edit.take() {
            self.spool_form(ui, ctx, draft);
        }
        ui.add_space(12.0);
    }

    fn spool_form(&mut self, ui: &mut egui::Ui, ctx: &egui::Context, mut draft: SpoolEdit) {
        let palette = UiPalette::from_visuals(ui.visuals());
        ui.separator();
        ui.label(
            RichText::new(if draft.id.is_some() {
                "Edit spool"
            } else {
                "New spool"
            })
            .strong(),
        );
        ui.horizontal(|ui| {
            ui.label("Name");
            ui.add(
                egui::TextEdit::singleline(&mut draft.name)
                    .desired_width((ui.available_width() - 8.0).max(140.0))
                    .hint_text("e.g. Prusament PLA Galaxy Black"),
            );
        });
        let materials = self
            .catalog
            .as_ref()
            .map(|catalog| {
                catalog
                    .materials
                    .iter()
                    .map(|material| (material.id.clone(), material.name.clone()))
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        let material_label = materials
            .iter()
            .find(|(id, _)| *id == draft.material)
            .map(|(_, name)| name.clone())
            .unwrap_or_else(|| draft.material.clone());
        ui.horizontal(|ui| {
            ui.label("Material");
            egui::ComboBox::from_id_salt("spool-material")
                .selected_text(material_label)
                .show_ui(ui, |ui| {
                    for (id, name) in &materials {
                        ui.selectable_value(&mut draft.material, id.clone(), name);
                    }
                });
        });
        ui.horizontal(|ui| {
            ui.label("Color");
            ui.add(
                egui::TextEdit::singleline(&mut draft.color_name)
                    .desired_width(110.0)
                    .hint_text("Black"),
            );
            let [r, g, b] = crate::inventory::hex_to_rgb(&draft.color).unwrap_or([201, 205, 212]);
            spool_swatch(ui, Color32::from_rgb(r, g, b), 12.0);
            ui.add(
                egui::TextEdit::singleline(&mut draft.color)
                    .desired_width(84.0)
                    .hint_text("#RRGGBB"),
            );
        });
        ui.horizontal(|ui| {
            ui.label("Full");
            ui.add(
                egui::DragValue::new(&mut draft.full_g)
                    .range(1.0..=100_000.0)
                    .suffix(" g")
                    .speed(10.0),
            );
            ui.label("Remaining");
            ui.add(
                egui::DragValue::new(&mut draft.remaining_g)
                    .range(0.0..=draft.full_g)
                    .suffix(" g")
                    .speed(10.0),
            );
        });
        ui.horizontal(|ui| {
            ui.label("Link");
            ui.add(
                egui::TextEdit::singleline(&mut draft.link)
                    .desired_width((ui.available_width() - 8.0).max(120.0))
                    .hint_text("https://..."),
            );
        });
        ui.horizontal(|ui| {
            let fetching = self.link_fetch.is_some();
            if ui
                .add_enabled(
                    !fetching && !draft.link.trim().is_empty(),
                    egui::Button::new(if fetching {
                        "Fetching..."
                    } else {
                        "Fetch details"
                    }),
                )
                .clicked()
            {
                let url = draft.link.trim().to_string();
                let (tx, rx) = mpsc::channel();
                self.link_fetch = Some(rx);
                self.link_error = None;
                let ctx = ctx.clone();
                std::thread::spawn(move || {
                    let result = product_link::fetch(&url);
                    let _ = tx.send(result);
                    ctx.request_repaint();
                });
            }
            if fetching {
                ui.spinner();
            }
            ui.label(
                RichText::new("Reads the page title. Some shops block it; check the result.")
                    .small()
                    .color(palette.muted_text),
            );
        });
        if let Some(error) = &self.link_error {
            ui.colored_label(palette.error_text, error);
        }
        egui::CollapsingHeader::new("Calibrated overrides (optional)")
            .id_salt(("spool-cal", draft.id.unwrap_or(0)))
            .show(ui, |ui| {
                ui.label(
                    RichText::new(
                        "Tune settings per printer (recommended) or as a spool-wide fallback.",
                    )
                    .small()
                    .color(palette.muted_text),
                );
                let mut scopes: Vec<(String, String)> =
                    vec![(String::new(), "All printers (spool default)".to_string())];
                if let Some(catalog) = &self.catalog {
                    for machine in &catalog.machines {
                        scopes.push((
                            machine.id.clone(),
                            format!("{} ({})", machine.name, machine.id),
                        ));
                    }
                }
                for key in draft.machines.keys() {
                    if !scopes.iter().any(|(id, _)| id == key) {
                        scopes.push((key.clone(), key.clone()));
                    }
                }
                let scope_label = scopes
                    .iter()
                    .find(|(id, _)| *id == draft.edit_scope)
                    .map(|(_, lbl)| lbl.clone())
                    .unwrap_or_else(|| draft.edit_scope.clone());
                ui.horizontal(|ui| {
                    ui.label("Printer scope");
                    egui::ComboBox::from_id_salt(("spool-cal-scope", draft.id.unwrap_or(0)))
                        .selected_text(scope_label)
                        .show_ui(ui, |ui| {
                            for (id, lbl) in &scopes {
                                ui.selectable_value(&mut draft.edit_scope, id.clone(), lbl);
                            }
                        });
                });
                let scope = draft.edit_scope.clone();
                let mut current = if scope.is_empty() {
                    draft.defaults.clone()
                } else {
                    draft.machines.get(&scope).cloned().unwrap_or_default()
                };
                let mut edit_opt = |label: &str,
                                    slot: &mut Option<f64>,
                                    default_val: f64,
                                    range: std::ops::RangeInclusive<f64>,
                                    speed: f64,
                                    suffix: &str,
                                    decimals: usize| {
                    ui.horizontal(|ui| {
                        let mut enabled = slot.is_some();
                        if ui.checkbox(&mut enabled, label).changed() {
                            *slot = enabled.then_some(default_val);
                        }
                        if let Some(val) = slot {
                            ui.add(
                                egui::DragValue::new(val)
                                    .range(range)
                                    .speed(speed)
                                    .fixed_decimals(decimals)
                                    .suffix(suffix),
                            );
                        }
                    });
                };
                edit_opt(
                    "Nozzle temp",
                    &mut current.nozzle_temp_c,
                    210.0,
                    150.0..=300.0,
                    1.0,
                    " °C",
                    0,
                );
                edit_opt(
                    "Bed temp",
                    &mut current.bed_temp_c,
                    60.0,
                    0.0..=130.0,
                    1.0,
                    " °C",
                    0,
                );
                edit_opt(
                    "Flow ratio",
                    &mut current.flow_ratio,
                    1.0,
                    0.5..=1.5,
                    0.01,
                    "",
                    2,
                );
                edit_opt(
                    "Max volumetric flow",
                    &mut current.max_volumetric_flow_mm3_s,
                    14.0,
                    0.1..=60.0,
                    0.2,
                    " mm³/s",
                    1,
                );
                edit_opt(
                    "Pressure advance",
                    &mut current.pressure_advance,
                    0.04,
                    0.0..=2.0,
                    0.002,
                    "",
                    3,
                );
                edit_opt(
                    "Retract",
                    &mut current.retract_mm,
                    1.0,
                    0.0..=5.0,
                    0.1,
                    " mm",
                    2,
                );
                edit_opt("Wipe", &mut current.wipe_mm, 1.0, 0.0..=20.0, 0.1, " mm", 1);
                if ui.small_button("Clear scope overrides").clicked() {
                    current = SpoolCalibration::default();
                }
                if scope.is_empty() {
                    draft.defaults = current;
                } else if current.is_empty() {
                    draft.machines.remove(&scope);
                } else {
                    draft.machines.insert(scope, current);
                }
            });
        let mut save = false;
        let mut cancel = false;
        ui.horizontal(|ui| {
            if ui
                .add(egui::Button::new(RichText::new("Save spool").strong()))
                .clicked()
            {
                save = true;
            }
            if ui.button("Cancel").clicked() {
                cancel = true;
            }
        });
        // Keep the buttons away from the window edge, so a frame or pause does not
        // take the click before the button sees it.
        ui.add_space(12.0);
        if cancel {
            self.spool_edit = None;
            self.link_error = None;
            return;
        }
        if save {
            let existing = draft.id;
            let material = draft.material.clone();
            let spool = draft.into_spool();
            let id = existing.unwrap_or(0);
            if existing.is_some() {
                let mut updated = spool;
                updated.id = id;
                self.inventory.update(updated);
                self.inventory.selected = Some(id);
            } else {
                let id = self.inventory.add(spool);
                self.inventory.selected = Some(id);
            }
            self.persist_inventory();
            if !material.is_empty() && material != self.material_id {
                self.material_id = material;
                self.mark_settings_stale();
            }
            self.spool_edit = None;
            self.link_error = None;
        } else {
            self.spool_edit = Some(draft);
        }
    }

    fn drain_slice(&mut self, ctx: &egui::Context) {
        let Some(receiver) = &self.slice_rx else {
            return;
        };
        match receiver.try_recv() {
            Ok(Ok((mut report, preview))) => {
                let temporary = self.slice_temp.take();
                if self.slice_canceled {
                    if let Some(path) = temporary {
                        let _ = std::fs::remove_file(path);
                    }
                    self.set_notice(Notice::Info(
                        "Slice canceled. The output file was not changed.".to_string(),
                    ));
                    self.finish_slice();
                    return;
                }
                let Some(target) = self.slice_output.clone() else {
                    if let Some(path) = temporary {
                        let _ = std::fs::remove_file(path);
                    }
                    self.set_notice(Notice::Error(
                        "The slice finished without an output path".to_string(),
                    ));
                    self.finish_slice();
                    return;
                };
                let copied = temporary
                    .as_ref()
                    .ok_or_else(|| "The slice left no temporary file".to_string())
                    .and_then(|temporary| {
                        std::fs::copy(temporary, &target)
                            .map(|_| ())
                            .map_err(|error| format!("Cannot write {}: {error}", target.display()))
                    });
                if let Some(path) = temporary {
                    let _ = std::fs::remove_file(path);
                }
                match copied {
                    Ok(()) => {
                        report.output = target.clone();
                        self.slice_elapsed_secs = self
                            .slice_started
                            .map(|started| started.elapsed().as_secs_f64());
                        let elapsed = self
                            .slice_elapsed_secs
                            .map(format_slice_time)
                            .unwrap_or_else(|| "unknown time".to_string());
                        // Start at the top non-empty layer (PrusaSlicer style) so the whole
                        // sliced print and any tree supports are visible immediately, and
                        // dragging the layer slider down slices away upper layers.
                        self.layer = preview
                            .layers
                            .iter()
                            .rposition(|layer| !layer.segments.is_empty())
                            .unwrap_or(0);
                        self.reset_move_scrub();
                        let file_name = target
                            .file_name()
                            .map(|name| name.to_string_lossy().to_string())
                            .unwrap_or_else(|| "slice".to_string());
                        if let Some(prev) = self.report.as_ref().map(|r| r.output.clone()) {
                            if prev != target && prev.starts_with(Self::staged_dir()) {
                                let _ = std::fs::remove_file(prev);
                            }
                        }
                        let warning_note = if report.warnings.is_empty() {
                            String::new()
                        } else {
                            format!(" Warning: {}", report.warnings.join(" "))
                        };
                        self.set_notice(Notice::Info(format!(
                            "Sliced {file_name} ({} layers, {} in {}).{warning_note}",
                            report.layers,
                            format_bytes(report.output_bytes),
                            elapsed
                        )));
                        self.browse_name = file_name;
                        self.report = Some(report);
                        self.preview = Some(preview);
                        self.preview_generation = self.preview_generation.wrapping_add(1);
                        self.show_layers = true;
                        self.settings_stale = self.settings_version != self.slice_settings_version;
                        self.fit_view(self.bed());
                        let auto_send = self.send_after_slice;
                        self.finish_slice();
                        if auto_send {
                            self.send_current_slice(ctx);
                        }
                        return;
                    }
                    Err(error) => self.set_notice(Notice::Error(error)),
                }
                self.finish_slice();
            }
            Ok(Err(error)) => {
                if let Some(path) = self.slice_temp.take() {
                    let _ = std::fs::remove_file(path);
                }
                if self.slice_canceled {
                    self.set_notice(Notice::Info(
                        "Slice canceled. The output file was not changed.".to_string(),
                    ));
                } else {
                    self.set_notice(Notice::Error(error));
                }
                self.finish_slice();
            }
            Err(mpsc::TryRecvError::Empty) => {}
            Err(mpsc::TryRecvError::Disconnected) => {
                if let Some(path) = self.slice_temp.take() {
                    let _ = std::fs::remove_file(path);
                }
                self.set_notice(Notice::Error("The slicing worker stopped".to_string()));
                self.finish_slice();
            }
        }
    }

    /// Read a stored slice back from its G-code file when its preview was dropped to
    /// save memory. Only the view is rebuilt; the slice itself is not made again.
    fn reload_plate_preview(&mut self) {
        let Some(report) = &self.report else {
            return;
        };
        let path = report.output.clone();
        let (tx, rx) = mpsc::channel();
        self.preview_reload = Some(PreviewReload {
            path: path.clone(),
            rx,
        });
        let ctx = self.repaint.clone();
        std::thread::spawn(move || {
            let result = std::fs::read_to_string(&path)
                .map(|gcode| ToolpathPreview::parse(&gcode))
                .map_err(|error| format!("Cannot load the preview of {}: {error}", path.display()));
            let _ = tx.send(result);
            ctx.request_repaint();
        });
    }

    fn drain_preview_reload(&mut self) {
        let Some(reload) = self.preview_reload.as_ref() else {
            return;
        };
        let result = reload.rx.try_recv();
        if matches!(result, Err(mpsc::TryRecvError::Empty)) {
            return;
        }
        let path = reload.path.clone();
        self.preview_reload = None;
        match result {
            Ok(Ok(preview)) => {
                let same_file = self
                    .report
                    .as_ref()
                    .is_some_and(|report| report.output == path);
                // A newer slice, a settings change or a plate switch wins over this read.
                if !same_file || self.preview.is_some() || self.settings_stale {
                    return;
                }
                self.layer = preview
                    .layers
                    .iter()
                    .rposition(|layer| !layer.segments.is_empty())
                    .unwrap_or(0);
                self.reset_move_scrub();
                self.preview = Some(preview);
                self.preview_generation = self.preview_generation.wrapping_add(1);
                self.show_layers = true;
                self.fit_view(self.bed());
            }
            Ok(Err(error)) => self.set_notice(Notice::Info(error)),
            Err(mpsc::TryRecvError::Empty) => {}
            Err(mpsc::TryRecvError::Disconnected) => {
                self.set_notice(Notice::Info("The preview load stopped".to_string()));
            }
        }
    }

    fn handle_drop(&mut self, ctx: &egui::Context) {
        let dropped = ctx.input(|input| input.raw.dropped_files.clone());
        if dropped.is_empty() {
            return;
        }
        let paths: Vec<PathBuf> = dropped.into_iter().filter_map(|file| file.path).collect();
        if paths.is_empty() {
            self.set_notice(Notice::Error(
                "Drop files from a file manager so the path is available".to_string(),
            ));
        } else {
            self.add_files(paths, ctx);
        }
    }

    fn side_panel(&mut self, ctx: &egui::Context) -> (bool, bool, bool, bool) {
        let mut repack = false;
        let mut slice = false;
        let mut export_gcode = false;
        let mut clear = false;
        let mut reload = false;
        let mut save_project = false;
        let mut reset_view = false;
        let mut remove_part = None;
        let mut repair_part = None;
        let mut split_part = None;
        let mut cut_part = None;
        let mut export_part = None;
        let mut transform_inputs = false;
        let mut send_slice = false;
        let mut refresh_status = false;
        let destination = self.printer_destination();
        egui::SidePanel::left("controls")
            .resizable(true)
            .default_width(340.0)
            .max_width(460.0)
            .show(ctx, |ui| {
                ui.spacing_mut().item_spacing.y = 5.0;
                // Pin the primary Slice / Export / Send action bar to the bottom of the sidebar
                // (PrusaSlicer style) so it is always visible regardless of window height.
                egui::TopBottomPanel::bottom("slice-actions")
                    .frame(egui::Frame::NONE.inner_margin(egui::Margin {
                        left: 0,
                        right: 0,
                        top: 6,
                        bottom: 4,
                    }))
                    .show_inside(ui, |ui| {
                        let footer_palette = UiPalette::from_visuals(ui.visuals());
                        ui.separator();
                        ui.add_space(6.0);
                        if self.slicing {
                            if self.send_after_slice {
                                ui.label(
                                    RichText::new("Will send to printer when finished")
                                        .small()
                                        .color(footer_palette.warn_text),
                                );
                            }
                            ui.horizontal(|ui| {
                                if ui
                                    .add_enabled(
                                        !self.slice_canceled,
                                        egui::Button::new(if self.slice_canceled {
                                            "Cancelling..."
                                        } else {
                                            "Cancel slice"
                                        })
                                        .min_size(egui::vec2(ui.available_width() * 0.65, 36.0)),
                                    )
                                    .clicked()
                                {
                                    self.cancel_slice();
                                }
                                if let Some(started) = self.slice_started {
                                    ui.label(
                                        RichText::new(format!(
                                            "{:.0}s",
                                            started.elapsed().as_secs_f32()
                                        ))
                                        .small()
                                        .color(footer_palette.muted_text),
                                    );
                                }
                            });
                        } else if self.has_fresh_slice() {
                            if let Some(report) = &self.report {
                                let filament = format!(
                                    "{} · {:.0} g",
                                    format_filament(report.stats.filament_mm),
                                    report.stats.filament_g
                                );
                                ui.label(
                                    RichText::new(format!(
                                        "{} layers  |  {} print  |  {}  |  {}",
                                        report.layers,
                                        format_duration(report.stats.print_seconds),
                                        filament,
                                        format_bytes(report.output_bytes),
                                    ))
                                    .small()
                                    .color(footer_palette.muted_text),
                                );
                                if let Some(warning) =
                                    self.inventory.stock_warning(report.stats.filament_g)
                                {
                                    ui.colored_label(
                                        footer_palette.warn_text,
                                        format!(
                                            "Low spool: {:.0} g left, {:.0} g needed ({})",
                                            warning.remaining_g,
                                            warning.needed_g,
                                            warning.spool_name
                                        ),
                                    )
                                    .on_hover_text(format!(
                                        "This print needs about {:.1} g but {} has {:.1} g left ({:.1} g short). Replace or refill the spool before starting.",
                                        warning.needed_g,
                                        warning.spool_name,
                                        warning.remaining_g,
                                        warning.short_g
                                    ));
                                }
                            }
                            // The slice action stays first: after a settings change it is
                            // still what the user wants, not the export.
                            if ui
                                .add(
                                    egui::Button::new(RichText::new("Slice again").strong())
                                        .min_size(egui::vec2(ui.available_width(), 30.0)),
                                )
                                .on_hover_text(
                                    "Slice the plate again with the current settings (Ctrl+Enter)",
                                )
                                .clicked()
                            {
                                slice = true;
                            }
                            let sending = self.dispatch_rx.is_some();
                            let export_fill = Color32::from_rgb(38, 128, 224);
                            let send_fill = Color32::from_rgb(218, 108, 32);
                            if let Some(dest) = &destination {
                                let spacing = ui.spacing().item_spacing.x;
                                let half = ((ui.available_width() - spacing) * 0.5).max(80.0);
                                let stock_warning = self.report.as_ref().and_then(|report| {
                                    self.inventory.stock_warning(report.stats.filament_g)
                                });
                                ui.horizontal_wrapped(|ui| {
                                    ui.checkbox(
                                        &mut self.auto_start_on_send,
                                        "Send and print immediately",
                                    );
                                    if ui
                                        .checkbox(
                                            &mut self.benchbear_log_jobs,
                                            "Log print job to BenchBear",
                                        )
                                        .on_hover_text(
                                            "Create a BenchBear print job with the file name, estimated grams/minutes, machine and active spool. A BenchBear outage does not block the printer send.",
                                        )
                                        .changed()
                                    {
                                        self.prefs_changed_at =
                                            Some(std::time::Instant::now());
                                    }
                                    if self.benchbear_log_jobs
                                        && ui
                                            .checkbox(
                                                &mut self.benchbear_sync_job_completion,
                                                "Mark logged jobs done on completion",
                                            )
                                            .on_hover_text(
                                                "Mark the logged BenchBear job done when Moonraker or OctoPrint reports the print finished, so BenchBear deducts the spool once. SliceBear must stay open while the print runs.",
                                            )
                                            .changed()
                                    {
                                        self.prefs_changed_at =
                                            Some(std::time::Instant::now());
                                    }
                                });
                                ui.horizontal(|ui| {
                                    if ui
                                        .add(
                                            egui::Button::new(
                                                RichText::new("Save to Drive")
                                                    .strong()
                                                    .color(Color32::WHITE),
                                            )
                                            .fill(export_fill)
                                            .min_size(egui::vec2(half, 36.0)),
                                        )
                                        .on_hover_text("Choose a folder on disk to save this sliced G-code file")
                                        .clicked()
                                    {
                                        export_gcode = true;
                                    }
                                    let send_label = if sending {
                                        "Sending..."
                                    } else if self.auto_start_on_send {
                                        "Send & Print Now"
                                    } else {
                                        "Send to Printer"
                                    };
                                    let offline =
                                        self.printer_status.is_none() && self.printer_error.is_some();
                                    let send_tip = if offline {
                                        format!(
                                            "Printer offline: {}. Choose Refresh to try again.",
                                            short_message(
                                                self.printer_error.as_deref().unwrap_or(""),
                                                90
                                            )
                                        )
                                    } else if let Some(warning) = &stock_warning {
                                        format!(
                                            "Send sliced G-code to {dest}. Warning: {} has {:.1} g left and this print needs about {:.1} g ({:.1} g short).",
                                            warning.spool_name,
                                            warning.remaining_g,
                                            warning.needed_g,
                                            warning.short_g
                                        )
                                    } else {
                                        format!("Send sliced G-code to {dest} (Ctrl+Shift+Enter)")
                                    };
                                    let send_ready = !sending && !offline;
                                    if ui
                                        .add_enabled(
                                            send_ready,
                                            egui::Button::new(RichText::new(send_label).strong().color(
                                                if send_ready {
                                                    Color32::WHITE
                                                } else {
                                                    footer_palette.subtle_text
                                                },
                                            ))
                                            .fill(if send_ready {
                                                send_fill
                                            } else {
                                                Color32::from_gray(70)
                                            })
                                            .min_size(egui::vec2(half, 36.0)),
                                        )
                                        .on_hover_text(send_tip)
                                        .clicked()
                                    {
                                        send_slice = true;
                                    }
                                });
                            } else if ui
                                .add(
                                    egui::Button::new(
                                        RichText::new("Save to Drive")
                                            .strong()
                                            .color(Color32::WHITE),
                                    )
                                    .fill(export_fill)
                                    .min_size(egui::vec2(ui.available_width(), 36.0)),
                                )
                                .on_hover_text("Choose a folder on disk to save this sliced G-code file")
                                .clicked()
                            {
                                export_gcode = true;
                            }
                        } else {
                            let can_slice = !self.packing
                                && !self.models.is_empty()
                                && self.pack_error.is_none();
                            let slice_label = if self.settings_stale && self.report.is_some() {
                                "Re-slice"
                            } else if self.plates.len() > 1 {
                                "Slice plate"
                            } else {
                                "Slice"
                            };
                            let slice_fill = if can_slice {
                                Color32::from_rgb(38, 128, 224)
                            } else {
                                Color32::from_gray(52)
                            };
                            if ui
                                .add_enabled(
                                    can_slice,
                                    egui::Button::new(
                                        RichText::new(slice_label)
                                            .strong()
                                            .color(if can_slice {
                                                Color32::WHITE
                                            } else {
                                                Color32::from_gray(145)
                                            }),
                                    )
                                    .fill(slice_fill)
                                    .min_size(egui::vec2(ui.available_width(), 36.0)),
                                )
                                .on_hover_text("Slice the plate and preview layers (Ctrl+Enter)")
                                .clicked()
                            {
                                slice = true;
                            }
                        }
                    });
                ui.add_space(6.0);
                // The wordmark art is white on transparent, so it needs a dark plate under
                // it in the light theme as well as in the dark one.
                if let Some(logo) = &self.logo {
                    let width = ui.available_width().min(300.0);
                    let size = egui::vec2(width, width / crate::branding::LOGO_ASPECT);
                    egui::Frame::NONE
                        .fill(Color32::from_rgb(23, 27, 34))
                        .corner_radius(10)
                        .inner_margin(egui::Margin::symmetric(10, 8))
                        .show(ui, |ui| {
                            ui.add(
                                egui::Image::new(egui::load::SizedTexture::new(logo.id(), size))
                                    .fit_to_exact_size(size),
                            );
                        });
                } else {
                    ui.heading(RichText::new("SliceBear").size(28.0).strong());
                }
                let brand_palette = UiPalette::from_visuals(ui.visuals());
                ui.label(
                    RichText::new("Native desktop slicer  |  deterministic G-code")
                        .small()
                        .color(brand_palette.muted_text),
                );
                ui.add_space(10.0);
                ui.separator();
                ui.add_space(8.0);
                egui::ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                let mut machine_changed = false;
                let mut material_changed = false;
                if let Some(note) = self.profile_drift.clone() {
                    let palette = UiPalette::from_visuals(ui.visuals());
                    ui.label(RichText::new(note).small().color(palette.warn_text));
                    if ui.small_button("Dismiss").clicked() {
                        self.profile_drift = None;
                    }
                    ui.add_space(6.0);
                }
                if let Some(catalog) = &self.catalog {
                    ui.label(RichText::new("Machine").strong());
                    egui::ComboBox::from_id_salt("machine-select")
                        .width((ui.available_width() - ui.spacing().button_padding.x * 2.0 - 8.0).max(140.0))
                        .selected_text(catalog.machine_name(&self.machine_id))
                        .show_ui(ui, |ui| {
                            for choice in &catalog.machines {
                                if ui
                                    .selectable_value(&mut self.machine_id, choice.id.clone(), &choice.name)
                                    .changed()
                                {
                                    repack = true;
                                    machine_changed = true;
                                    self.pack_fit = true;
                                }
                            }
                        }).response.on_hover_text("Choose the active printer profile (bed size, kinematics, firmware, and Moonraker target).");
                    if let Some(label) = self.profile_example {
                        let muted = UiPalette::from_visuals(ui.visuals()).muted_text;
                        ui.label(RichText::new(label).small().color(muted));
                    }
                    ui.add_space(6.0);
                    ui.label(RichText::new("Material").strong());
                    let previous_material = self.material_id.clone();
                    egui::ComboBox::from_id_salt("material-select")
                        .width((ui.available_width() - ui.spacing().button_padding.x * 2.0 - 8.0).max(140.0))
                        .selected_text(catalog.material_name(&self.material_id))
                        .show_ui(ui, |ui| {
                            for choice in &catalog.materials {
                                ui.selectable_value(&mut self.material_id, choice.id.clone(), &choice.name);
                            }
                        }).response.on_hover_text("Choose the loaded filament profile (temps, fan curve, retraction, and max melt flow).");
                    material_changed = self.material_id != previous_material;
                    ui.add_space(4.0);
                    ui.label(RichText::new("Filament spool").small().strong());
                    let selected_label = match self.inventory.selected() {
                        Some(spool) => RichText::new(format!(
                            "{} · {:.0} g",
                            short_message(&spool.name, 24),
                            spool.remaining_g
                        )),
                        None => RichText::new("No spool (stock not tracked)"),
                    };
                    let selected_hover = self
                        .inventory
                        .selected()
                        .map(|spool| format!("{} · {:.0} g", spool.name, spool.remaining_g))
                        .unwrap_or_else(|| "No spool (stock not tracked)".to_string());
                    let selected_color = self.inventory.selected().map(Spool::color32);
                    let spools = self.inventory.spools.clone();
                    let mut choice = self.inventory.selected;
                    ui.horizontal(|ui| {
                        if let Some(color) = selected_color {
                            spool_swatch(ui, color, 12.0);
                        }
                        egui::ComboBox::from_id_salt("spool-select")
                            .width((ui.available_width() - 100.0).max(110.0))
                            .selected_text(selected_label)
                            .show_ui(ui, |ui| {
                                if ui
                                    .selectable_label(choice.is_none(), "No spool (stock not tracked)")
                                    .clicked()
                                {
                                    choice = None;
                                }
                                for spool in &spools {
                                    ui.horizontal(|ui| {
                                        spool_swatch(ui, spool.color32(), 10.0);
                                        let label = RichText::new(format!(
                                            "{}  ({:.0} g)",
                                            short_message(&spool.name, 32),
                                            spool.remaining_g
                                        ));
                                        let full = format!(
                                            "{}  ({:.0} g)",
                                            spool.name, spool.remaining_g
                                        );
                                        if ui
                                            .selectable_label(choice == Some(spool.id), label)
                                            .on_hover_text(full)
                                            .clicked()
                                        {
                                            choice = Some(spool.id);
                                        }
                                    });
                                }
                            })
                            .response
                            .on_hover_text(format!(
                                "{selected_hover}\nPick the spool in stock. Its material profile becomes active, and a started print subtracts the estimated filament use."
                            ));
                        if ui.small_button("Manage").clicked() {
                            self.inventory_open = true;
                        }
                    });
                    if let Some(summary) = self
                        .inventory
                        .selected()
                        .and_then(|spool| spool.calibration_summary_for(&self.machine_id))
                    {
                        let palette = UiPalette::from_visuals(ui.visuals());
                        ui.label(
                            RichText::new(format!(
                                "Spool tuning ({}): {summary}",
                                self.machine_id
                            ))
                            .small()
                            .color(palette.ok_text),
                        );
                    }
                    if choice != self.inventory.selected {
                        self.inventory.selected = choice;
                        self.mark_settings_stale();
                        if let Some(material) = choice
                            .and_then(|id| self.inventory.get(id))
                            .map(|spool| spool.material.clone())
                            .filter(|material| !material.is_empty() && *material != self.material_id)
                        {
                            self.material_id = material;
                            material_changed = true;
                        }
                        if let Some(path) = &self.inventory_path {
                            if let Err(error) = self.inventory.save(path) {
                                self.notice = Some(Notice::Error(format!(
                                    "Cannot save the filament inventory: {error}"
                                )));
                            }
                        }
                    }
                } else if let Some(error) = &self.catalog_error {
                    let palette = UiPalette::from_visuals(ui.visuals());
                    ui.colored_label(palette.error_text, error);
                }
                if machine_changed {
                    reset_view = true;
                    self.sync_edits_from_catalog();
                    self.refresh_profile_drift();
                }
                if material_changed {
                    self.sync_edits_from_catalog();
                    self.mark_settings_stale();
                    if self
                        .inventory
                        .selected()
                        .is_some_and(|spool| spool.material != self.material_id)
                    {
                        self.inventory.selected = None;
                        if let Some(path) = &self.inventory_path {
                            let _ = self.inventory.save(path);
                        }
                    }
                }

                ui.add_space(6.0);
                ui.label(RichText::new("Preset").strong());
                let previous_preset = self.preset;
                ui.horizontal(|ui| {
                    let combo = egui::ComboBox::from_id_salt("preset-select")
                        .width(
                            (ui.available_width() - ui.spacing().button_padding.x * 2.0 - 28.0)
                                .max(120.0),
                        )
                        .selected_text(preset_label(self.preset))
                        .show_ui(ui, |ui| {
                            for preset in Preset::ALL {
                                ui.selectable_value(&mut self.preset, preset, preset_label(preset));
                            }
                        });
                    if let Some(help) = settings::setting_help("Preset") {
                        combo
                            .response
                            .on_hover_ui(|ui| settings::render_help_tooltip(ui, "Preset", &help));
                        settings::help_badge(ui, "Preset", "Preset");
                    }
                });
                if self.preset != previous_preset {
                    self.sync_edits_from_catalog();
                    self.mark_settings_stale();
                }
                let (send, refresh) = self.printer_panel(ui);
                send_slice |= send;
                refresh_status |= refresh;
                ui.add_space(6.0);
                ui.separator();
                ui.add_space(4.0);
                ui.label(RichText::new("Quick settings").strong());
                let quick_check = |ui: &mut egui::Ui, value: &mut bool, label: &str| -> bool {
                    ui.horizontal(|ui| {
                        let mut resp = ui.checkbox(value, label);
                        if let Some(help) = settings::setting_help(label) {
                            resp = resp
                                .on_hover_ui(|ui| settings::render_help_tooltip(ui, label, &help));
                            settings::help_badge(ui, label, label);
                        }
                        resp.changed()
                    })
                    .inner
                };
                if quick_check(ui, &mut self.auto_prepare, "Smart Auto-Prepare") {
                    repack = true;
                    self.pack_fit = true;
                }
                if quick_check(ui, &mut self.auto_repair, "Auto-repair meshes") {
                    self.prefs_changed_at = Some(std::time::Instant::now());
                }
                if quick_check(ui, &mut self.adaptive, "Adaptive layer height") {
                    // A session override: it lives in `ui.toml`. Only the Print Settings
                    // page marks the profile editor as modified.
                    self.mark_settings_stale();
                }
                ui.horizontal(|ui| {
                    let mut resp = ui.checkbox(&mut self.supports, "Supports");
                    if let Some(help) = settings::setting_help("Tree supports") {
                        resp = resp.on_hover_ui(|ui| {
                            settings::render_help_tooltip(ui, "Supports", &help)
                        });
                        settings::help_badge(ui, "Tree supports", "Supports");
                    }
                    if resp.changed() {
                        // A session override, like adaptive layers: never a profile edit here.
                        self.mark_settings_stale();
                    }
                    if self.supports {
                        ui.add_space(4.0);
                        let is_snug = self.print_edits.support_style == "snug";
                        if ui.selectable_label(!is_snug, "Tree").clicked() && is_snug {
                            self.print_edits.support_style = "tree".to_string();
                            self.print_edits.differs = true;
                            self.mark_settings_stale();
                        }
                        if ui.selectable_label(is_snug, "Snug").clicked() && !is_snug {
                            self.print_edits.support_style = "snug".to_string();
                            self.print_edits.differs = true;
                            self.mark_settings_stale();
                        }
                        if ui
                            .checkbox(&mut self.print_edits.support_build_plate_only, "Plate only")
                            .changed()
                        {
                            self.print_edits.differs = true;
                            self.mark_settings_stale();
                        }
                    }
                });
                if quick_check(ui, &mut self.brim, "Brim") {
                    self.prefs_changed_at = Some(std::time::Instant::now());
                    self.mark_settings_stale();
                }
                if self.brim
                    && ui
                        .horizontal(|ui| {
                            let mut resp = ui.add(
                                egui::Slider::new(&mut self.brim_width_mm, 1.0..=20.0)
                                    .fixed_decimals(1)
                                    .suffix(" mm")
                                    .text("Brim width"),
                            );
                            if let Some(help) = settings::setting_help("Brim width") {
                                resp = resp.on_hover_ui(|ui| {
                                    settings::render_help_tooltip(ui, "Brim width", &help)
                                });
                                settings::help_badge(ui, "Brim width", "Brim width");
                            }
                            resp.changed()
                        })
                        .inner
                {
                    self.prefs_changed_at = Some(std::time::Instant::now());
                    self.mark_settings_stale();
                }
                if ui
                    .horizontal(|ui| {
                        let mut resp = ui.add(
                            egui::Slider::new(&mut self.print_edits.infill_density_pct, 0.0..=100.0)
                                .fixed_decimals(0)
                                .suffix("%")
                                .text("Infill"),
                        );
                        if let Some(help) = settings::setting_help("Infill") {
                            resp = resp.on_hover_ui(|ui| {
                                settings::render_help_tooltip(ui, "Infill", &help)
                            });
                            settings::help_badge(ui, "Infill", "Infill");
                        }
                        resp.changed()
                    })
                    .inner
                {
                    self.print_edits.dirty = true;
                    self.print_edits.differs = true;
                    self.mark_settings_stale();
                }
                ui.horizontal(|ui| {
                    if ui
                        .button("All print settings...")
                        .on_hover_text("Open the Print Settings tab")
                        .clicked()
                    {
                        self.active_tab = WorkspaceTab::PrintSettings;
                    }
                    if self.print_edits.dirty {
                        let palette = UiPalette::from_visuals(ui.visuals());
                        ui.label(RichText::new("* modified").small().color(palette.warn_text));
                    }
                });
                ui.add_space(6.0);
                ui.separator();
                ui.add_space(6.0);
                let heading = if self.plates.len() > 1 {
                    format!("Models on plate {} of {}", self.active_plate + 1, self.plates.len())
                } else {
                    "Models".to_string()
                };
                ui.label(RichText::new(heading).strong());
                if self.models.is_empty() {
                    ui.label(
                        RichText::new("Drop STL / 3MF / OBJ files into the window, or add a path below.")
                            .color(Color32::from_gray(155)),
                    );
                } else if self.active_models().is_empty() && !self.plates.is_empty() {
                    ui.label(
                        RichText::new("No models on this plate.")
                            .color(Color32::from_gray(155)),
                    );
                } else {
                    let active: Vec<usize> = if self.plates.is_empty() {
                        (0..self.models.len()).collect()
                    } else {
                        self.active_models().to_vec()
                    };
                    for (local, global) in active.iter().copied().enumerate() {
                        let Some(model) = self.models.get(global) else {
                            continue;
                        };
                        let palette = UiPalette::from_visuals(ui.visuals());
                        let (min, max) = model.mesh.bounds();
                        let label = format!(
                            "{}   {:.1} x {:.1} x {:.1} mm",
                            model.name(),
                            max[0] - min[0],
                            max[1] - min[1],
                            max[2] - min[2]
                        );
                        let response = ui
                            .horizontal(|ui| {
                                let resp =
                                    ui.selectable_label(self.selected == Some(local), label);
                                if model.diagnostics.needs_repair() {
                                    ui.label(
                                        RichText::new("! Mesh")
                                            .small()
                                            .strong()
                                            .color(palette.warn_text),
                                    )
                                    .on_hover_text(model.diagnostics.summary());
                                    if ui
                                        .add_enabled(!self.slicing, egui::Button::new("Repair").small())
                                        .on_hover_text("Run automatic 3D mesh repair")
                                        .clicked()
                                    {
                                        repair_part = Some(global);
                                    }
                                } else if let Some(report) = &model.repair_report {
                                    ui.label(
                                        RichText::new("Repaired")
                                            .small()
                                            .color(palette.ok_text),
                                    )
                                    .on_hover_text(report.summary());
                                } else {
                                    ui.label(
                                        RichText::new("OK")
                                            .small()
                                            .color(palette.subtle_text),
                                    )
                                    .on_hover_text("Watertight manifold mesh");
                                }
                                resp
                            })
                            .inner;
                        if response.clicked() {
                            self.selected = Some(local);
                        }
                        response.context_menu(|ui| {
                            if ui.button("Select part").clicked() {
                                self.selected = Some(local);
                                ui.close_menu();
                            }
                            if ui
                                .add_enabled(!self.slicing, egui::Button::new("Repair mesh"))
                                .clicked()
                            {
                                repair_part = Some(global);
                                ui.close_menu();
                            }
                            if ui
                                .add_enabled(!self.slicing, egui::Button::new("Split to objects"))
                                .clicked()
                            {
                                split_part = Some(global);
                                ui.close_menu();
                            }
                            if ui
                                .add_enabled(!self.slicing, egui::Button::new("Planar cut..."))
                                .on_hover_text("Slice this part in half along a plane")
                                .clicked()
                            {
                                cut_part = Some(global);
                                ui.close_menu();
                            }
                            if ui
                                .add_enabled(!self.slicing, egui::Button::new("Export STL..."))
                                .clicked()
                            {
                                export_part = Some((local, global));
                                ui.close_menu();
                            }
                            if ui.button("Remove part").clicked() {
                                remove_part = Some(global);
                                ui.close_menu();
                            }
                        });
                    }
                    if let Some(part) = self.selected_packed_part() {
                        ui.label(
                            RichText::new(format!(
                                "Packed {:.1} x {:.1} mm at {:.1}, {:.1}",
                                part.footprint_mm[0],
                                part.footprint_mm[1],
                                part.position_mm[0],
                                part.position_mm[1]
                            ))
                            .small()
                            .color(Color32::from_gray(140)),
                        );
                    }
                    ui.horizontal(|ui| {
                        if ui
                            .add_enabled(!self.slicing, egui::Button::new("Remove selected"))
                            .clicked()
                        {
                            remove_part = self
                                .selected
                                .and_then(|local| active.get(local).copied());
                        }
                                                    // Clearing the plate throws away imported parts, so ask first.
                            if self.confirm_clear {
                                if ui
                                    .add_enabled(
                                        !self.slicing,
                                        egui::Button::new("Yes, clear the plate"),
                                    )
                                    .clicked()
                                {
                                    clear = true;
                                    self.confirm_clear = false;
                                }
                                if ui.button("Cancel").clicked() {
                                    self.confirm_clear = false;
                                }
                            } else if ui
                                .add_enabled(!self.slicing, egui::Button::new("Clear plate"))
                                .clicked()
                            {
                                self.confirm_clear = true;
                            }
                        });
                }
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    let response = ui.add(
                        egui::TextEdit::singleline(&mut self.add_path)
                            .hint_text("Path to a mesh or SliceBear project .3mf")
                            .desired_width((ui.available_width() - 74.0).max(120.0)),
                    );
                    if self.focus_add_path {
                        response.request_focus();
                        self.focus_add_path = false;
                    }
                    let add = ui.button("Add").clicked();
                    if add || (response.lost_focus() && ui.input(|input| input.key_pressed(egui::Key::Enter))) {
                        let path = PathBuf::from(self.add_path.trim());
                        if !self.add_path.trim().is_empty() {
                            self.add_path.clear();
                            self.add_files(vec![path], ctx);
                        }
                    }
                });
                ui.horizontal(|ui| {
                    if ui
                        .add_enabled(
                            !self.models.is_empty()
                                && !self.packing
                                && !self.slicing
                                && self.pending_loads == 0,
                            egui::Button::new("Save project..."),
                        )
                        .on_hover_text(
                            "Save all plates, models, paint masks and settings as a 3MF project",
                        )
                        .clicked()
                    {
                        save_project = true;
                    }
                    if ui.button("Reload profiles").clicked() {
                        reload = true;
                    }
                });
                if let Some(error) = &self.pack_error {
                    ui.add_space(6.0);
                    ui.colored_label(Color32::from_rgb(255, 125, 125), error);
                }
                if let Some(report) = &self.report {
                    ui.add_space(10.0);
                    ui.separator();
                    ui.add_space(6.0);
                    ui.label(RichText::new("Last slice").strong());
                    for warning in &report.warnings {
                        ui.label(
                            RichText::new(warning).color(UiPalette::from_visuals(ui.visuals()).warn_text),
                        );
                    }
                    if let Some(seconds) = self.slice_elapsed_secs {
                        ui.label(format!("Sliced in {}", format_slice_time(seconds)));
                    }
                    ui.label(format!(
                        "{} layers, {:.3}-{:.3} mm high{}",
                        report.layers,
                        report.layer_height_min_mm,
                        report.layer_height_max_mm,
                        if report.adaptive { " (adaptive)" } else { "" }
                    ));
                    ui.label(format!(
                        "{} print, {} travel",
                        format_duration(report.stats.print_seconds),
                        format_travel(report.stats.travel_mm)
                    ));
                    ui.label(format!(
                        "Filament {} · {} · {:.1} g",
                        format_filament(report.stats.filament_mm),
                        format_volume(report.stats.volume_mm3),
                        report.stats.filament_g
                    ));
                    let role_palette = UiPalette::from_visuals(ui.visuals());
                    let total_seconds = report.stats.print_seconds;
                    ui.add_space(4.0);
                    egui::Frame::NONE
                        .fill(role_palette.card_fill)
                        .stroke(egui::Stroke::new(1.0_f32, role_palette.card_stroke))
                        .corner_radius(6.0)
                        .inner_margin(egui::Margin::symmetric(7, 6))
                        .show(ui, |ui| {
                            ui.set_min_width(ui.available_width());
                            ui.label(RichText::new("Time & filament by role").small().strong());
                            egui::Grid::new("slice-role-breakdown")
                                .num_columns(4)
                                .spacing([8.0, 3.0])
                                .show(ui, |ui| {
                                    for heading in ["Role", "%", "Time", "Mass"] {
                                        ui.label(
                                            RichText::new(heading)
                                                .small()
                                                .color(role_palette.muted_text),
                                        );
                                    }
                                    ui.end_row();
                                    for category in RoleCategory::ALL {
                                        let entry = report.stats.role_stats[category.index()];
                                        ui.horizontal(|ui| {
                                            color_swatch(ui, role_category_color(category), 8.0);
                                            ui.label(RichText::new(category.label()).small());
                                        });
                                        let pct = if total_seconds > 0.0 {
                                            entry.seconds / total_seconds * 100.0
                                        } else {
                                            0.0
                                        };
                                        ui.label(
                                            RichText::new(format!("{pct:4.1}%"))
                                                .small()
                                                .color(role_palette.muted_text),
                                        );
                                        ui.label(RichText::new(format_duration(entry.seconds)).small());
                                        ui.label(RichText::new(format!("{:.2} g", entry.filament_g)).small());
                                        ui.end_row();
                                    }
                                });
                        });
                    if let Some(spool) = self.inventory.selected() {
                        ui.label(format!(
                            "Spool {}: {:.0} g left; this print needs {:.1} g",
                            spool.name, spool.remaining_g, report.stats.filament_g
                        ));
                        if spool.remaining_g + 0.01 < report.stats.filament_g {
                            ui.colored_label(
                                UiPalette::from_visuals(ui.visuals()).warn_text,
                                "Not enough filament on this spool for this print.",
                            );
                        }
                    }
                    if report.stats.cost > 0.0 {
                        ui.label(format!(
                            "Material cost about {}",
                            format_cost(report.stats.cost, &report.material_currency)
                        ));
                    } else {
                        ui.label(
                            RichText::new("Set cost_per_kg in the material to show a price")
                                .color(UiPalette::from_visuals(ui.visuals()).subtle_text),
                        );
                    }
                    ui.label(format!(
                        "{} moves, {} retractions",
                        report.stats.moves, report.stats.retractions
                    ));
                    ui.label(format!("Output {}", format_bytes(report.output_bytes)));
                    if report.output_bytes > 20_000_000 || report.stats.travel_mm > 1_000_000.0 {
                        ui.label(
                            RichText::new(
                                "Large toolpath. Check infill, travel and retraction settings.",
                            )
                            .small()
                            .color(Color32::from_rgb(255, 198, 110)),
                        )
                        .on_hover_text(
                            "The slicer writes a line for each move. Dense infill and many short paths make a large file.",
                        );
                    }
                }
                ui.add_space(10.0);
                ui.label(
                    RichText::new(format!("Profiles: {}", self.config_dir.display()))
                        .small()
                        .color(Color32::from_gray(120)),
                );
                if self.pending_loads > 0 {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label(format!("Importing {} file(s)", self.pending_loads));
                    });
                }
                if let Some(index) = self.selected {
                    ui.add_space(6.0);
                    ui.separator();
                    transform_inputs = self.transform_inputs(ui, index);
                }
                ui.add_space(4.0);
                    });
            });
        if clear {
            self.pack_generation = self.pack_generation.wrapping_add(1);
            self.pack_due = None;
            self.packing = false;
            let models = std::mem::take(&mut self.models);
            if !models.is_empty() {
                self.undo = Some(UndoAction::Clear { models });
            }
            self.redo = None;
            self.selected = None;
            self.plates.clear();
            self.active_plate = 0;
            self.packed.clear();
            self.packed_base.clear();
            self.transforms.clear();
            self.transform_undo.clear();
            self.transform_redo.clear();
            self.refresh_auto_output();
            self.report = None;
            self.slice_elapsed_secs = None;
            self.preview = None;
            self.preview_reload = None;
            self.show_layers = false;
            self.settings_stale = false;
            self.pack_error = None;
            self.set_notice(Notice::Info("Plate cleared".to_string()));
        }
        if transform_inputs {
            self.invalidate_preview();
        }
        if let Some(index) = repair_part {
            self.repair_model(index);
        }
        if let Some(index) = split_part {
            self.split_model(index);
        }
        if let Some(index) = cut_part {
            self.open_cut_dialog(index);
        }
        if let Some((local, global)) = export_part {
            self.open_export_stl_prompt(local, global);
        }
        if let Some(index) = remove_part {
            if self.slicing {
                self.set_notice(Notice::Error(
                    "Cancel the slice before changing the plate".to_string(),
                ));
            } else if index < self.models.len() {
                let model = Box::new(self.models.remove(index));
                self.undo = Some(UndoAction::Remove { index, model });
                self.redo = None;
                self.drop_plate_view();
                repack = true;
            }
        }
        if save_project {
            self.open_save_project_prompt();
        }
        if reload {
            self.reload_catalog();
        }
        if reset_view {
            self.reset_view(self.bed());
        }
        if export_gcode {
            self.open_export_prompt();
        }
        if send_slice {
            self.send_current_slice(ctx);
        }
        if refresh_status {
            self.request_status(ctx);
        }
        (repack, slice, clear, reload)
    }

    fn central_panel(&mut self, ctx: &egui::Context) {
        egui::CentralPanel::default().show(ctx, |ui| {
            let mut switch_plate = None;
            ui.horizontal(|ui| {
                ui.heading("Build plate");
                if let Some(catalog) = &self.catalog {
                    ui.label(
                        RichText::new(format!(
                            "{}  |  {}",
                            catalog.machine_name(&self.machine_id),
                            catalog.material_name(&self.material_id)
                        ))
                        .color(Color32::from_gray(155)),
                    );
                }
                if self.plates.len() > 1 {
                    ui.separator();
                    let busy = self.packing || self.slicing;
                    if ui
                        .add_enabled(
                            !busy && self.active_plate > 0,
                            egui::Button::new("Previous"),
                        )
                        .on_hover_text("Show the previous plate")
                        .clicked()
                    {
                        switch_plate = Some(self.active_plate - 1);
                    }
                    ui.label(
                        RichText::new(format!(
                            "Plate {} of {}",
                            self.active_plate + 1,
                            self.plates.len()
                        ))
                        .strong(),
                    );
                    if ui
                        .add_enabled(
                            !busy && self.active_plate + 1 < self.plates.len(),
                            egui::Button::new("Next"),
                        )
                        .on_hover_text("Show the next plate")
                        .clicked()
                    {
                        switch_plate = Some(self.active_plate + 1);
                    }
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if self.packing {
                        ui.spinner();
                        ui.label("Packing...");
                    } else if self.slicing {
                        ui.spinner();
                        ui.label("Slicing...");
                    } else if self.preview_reload.is_some() {
                        ui.spinner();
                        ui.label("Loading preview...");
                    } else if let Some(preview) = &self.preview {
                        ui.label(format!(
                            "{} layer{}",
                            preview.layers.len(),
                            if preview.layers.len() == 1 { "" } else { "s" }
                        ));
                    } else if self.models.is_empty() {
                        ui.label(
                            RichText::new("Drop files anywhere to begin")
                                .color(Color32::from_gray(135)),
                        );
                    } else {
                        let ready = if self.plates.is_empty() {
                            self.models.len()
                        } else {
                            self.active_models().len()
                        };
                        ui.label(
                            RichText::new(format!(
                                "{} model{} ready",
                                ready,
                                if ready == 1 { "" } else { "s" }
                            ))
                            .color(Color32::from_gray(145)),
                        );
                    }
                });
            });
            if let Some(target) = switch_plate {
                self.switch_plate(target);
            }
            if self.plates.len() > 1 {
                let hint = if self.has_fresh_slice() {
                    format!(
                        "Plate {} of {} is sliced. Send it, or switch to another plate.",
                        self.active_plate + 1,
                        self.plates.len()
                    )
                } else if self.report.is_some() && !self.slicing {
                    "The slice on this plate is out of date. Slice it again before you send."
                        .to_string()
                } else {
                    format!(
                        "This job needs {} plates. Slice the active plate, then switch to the next one.",
                        self.plates.len()
                    )
                };
                ui.label(
                    RichText::new(hint)
                        .small()
                        .color(Color32::from_gray(150)),
                );
            }
            ui.add_space(4.0);
            let bed = self.bed();
            let layers_available = self.preview.is_some();
            let layers_visible = self.show_layers && layers_available;
            let mut show_model = false;
            let mut show_layers = false;
            ui.horizontal(|ui| {
                ui.label(RichText::new("View").strong());
                if ui
                    .add(crate::theme::toggle_button(!layers_visible, "Model", UiPalette::from_visuals(ui.visuals())))
                    .on_hover_text("Show the packed models on the bed")
                    .clicked()
                {
                    show_model = true;
                }
                ui.add_enabled_ui(layers_available, |ui| {
                    if ui
                        .add(crate::theme::toggle_button(layers_visible, "Layers", UiPalette::from_visuals(ui.visuals())))
                        .on_hover_text("Show the toolpath from the last slice")
                        .clicked()
                    {
                        show_layers = true;
                        self.measure_mode = false;
                        self.clear_measurement();
                    }
                    if layers_visible
                        && ui
                            .add(crate::theme::toggle_button(self.layers_3d, "3D", UiPalette::from_visuals(ui.visuals())))
                            .on_hover_text(
                                "Orbit the sliced model. Turn this off for one flat layer.",
                            )
                            .clicked()
                    {
                        self.layers_3d = !self.layers_3d;
                        self.fit_view(bed);
                    }
                });
                ui.separator();
                if ui
                    .button("Fit")
                    .on_hover_text("Fit the current view in the canvas (F)")
                    .clicked()
                {
                    self.fit_view_smooth(ui.ctx(), bed);
                }
                let can_fit_selected = !layers_visible && self.selected_packed_part().is_some();
                if ui
                    .add_enabled(can_fit_selected, egui::Button::new("Fit selected"))
                    .on_hover_text("Zoom and centre the model selected in the Models list (Z)")
                    .clicked()
                {
                    self.fit_selected_smooth(ui.ctx(), bed);
                }
                if !layers_visible
                    && !self.packed.is_empty()
                    && ui
                        .add(crate::theme::toggle_button(
                            self.show_overhangs,
                            "Overhangs",
                            UiPalette::from_visuals(ui.visuals()),
                        ))
                        .on_hover_text(format!(
                            "Highlight faces steeper than {:.0}° from vertical before slicing (H)",
                            self.print_edits.critical_overhang_deg
                        ))
                        .clicked()
                {
                    self.show_overhangs = !self.show_overhangs;
                }
                if !layers_visible
                    && !self.packed.is_empty()
                    && ui
                        .add(crate::theme::toggle_button(
                            self.measure_mode,
                            "Measure",
                            UiPalette::from_visuals(ui.visuals()),
                        ))
                        .on_hover_text("Measure the distance between two snapped points (T)")
                        .clicked()
                {
                    self.toggle_measure_mode();
                }
                let can_snap = !layers_visible || self.layers_3d;
                if can_snap {
                    if ui
                        .button("Iso")
                        .on_hover_text("Isometric camera and fit (0)")
                        .clicked()
                    {
                        self.reset_view_smooth(ui.ctx(), bed);
                    }
                    if ui
                        .button("Top")
                        .on_hover_text("Look straight down and fit (1)")
                        .clicked()
                    {
                        self.set_view_smooth(ui.ctx(), bed, 0.0, TOP_PITCH);
                    }
                    if ui
                        .button("Front")
                        .on_hover_text("Look from the front and fit (3)")
                        .clicked()
                    {
                        self.set_view_smooth(ui.ctx(), bed, 0.0, FRONT_PITCH);
                    }
                    if ui
                        .button("Side")
                        .on_hover_text("Look from the right side and fit (4)")
                        .clicked()
                    {
                        self.set_view_smooth(ui.ctx(), bed, SIDE_YAW, FRONT_PITCH);
                    }
                }
                if ui
                    .small_button("−")
                    .on_hover_text("Zoom out (mouse wheel)")
                    .clicked()
                {
                    self.zoom_view(1.0 / 1.3, None);
                }
                if ui
                    .small_button("+")
                    .on_hover_text("Zoom in (mouse wheel)")
                    .clicked()
                {
                    self.zoom_view(1.3, None);
                }
                ui.label(
                    RichText::new(format!("{:.0}%", self.view_zoom * 100.0))
                        .small()
                        .color(Color32::from_gray(145)),
                );
            });
            // The drag hint has its own line. Inside the button row it ran past the edge
            // of the default window, so the pan and orbit words were never visible.
            let hint = if layers_visible && self.layers_3d {
                "Drag orbit  ·  Shift/right-drag pan  ·  Wheel zoom  ·  Keys 0/1/3/4/5"
            } else if layers_visible {
                "Drag or right-drag to pan  ·  Wheel to zoom  ·  Arrow keys change layer"
            } else if self.packed.is_empty() {
                "Drag orbit  ·  Shift/right-drag pan  ·  Wheel zoom  ·  Keys 0/1/3/4/5"
            } else if self.paint_mode != PaintMode::Off {
                "Drag on the model to paint  ·  Alt/Shift/right-drag orbits  ·  Wheel zoom"
            } else if self.measure_mode {
                "Click two points to measure  ·  Drag orbits  ·  Shift-drag pans  ·  Wheel zoom"
            } else {
                "Click a part to select  ·  Drag to move  ·  M/R/S keys  ·  Shift-drag pans  ·  Alt-drag orbits"
            };
            ui.label(RichText::new(hint).small().color(Color32::from_gray(125)));
            if !self.packed.is_empty() && !self.show_layers {
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Edit").strong());
                    for (mode, label, hint) in [
                        (TransformMode::Move, "Move", "Drag a part on the bed (M)"),
                        (
                            TransformMode::Rotate,
                            "Rotate",
                            "Drag a ring to rotate, 15° steps near the ring (R)",
                        ),
                        (TransformMode::Scale, "Scale", "Drag a part up or down to scale (S)"),
                    ] {
                        if ui
                            .add(crate::theme::toggle_button(self.transform_mode == mode, label, UiPalette::from_visuals(ui.visuals())))
                            .on_hover_text(hint)
                            .clicked()
                        {
                            self.transform_mode = mode;
                        }
                    }
                    ui.separator();
                    if ui
                        .add(crate::theme::toggle_button(self.pending_face, "Place on face", UiPalette::from_visuals(ui.visuals())))
                        .on_hover_text("Highlight candidate faces and click one to put it on the bed (Shift+F)")
                        .clicked()
                    {
                        self.pending_face = !self.pending_face;
                        if self.pending_face {
                            self.paint_mode = PaintMode::Off;
                            self.painting = false;
                            self.measure_mode = false;
                            self.clear_measurement();
                            if self.selected.is_none() && !self.packed.is_empty() {
                                self.selected = Some(0);
                            }
                            self.set_notice(Notice::Info(
                                "Click a highlighted face to place it on the bed (drag to orbit, Esc to cancel)"
                                    .to_string(),
                            ));
                        } else {
                            self.notice = None;
                        }
                    }
                    if ui
                        .add_enabled(
                            self.selected.is_some() && !self.packed.is_empty(),
                            egui::Button::new("Largest face down"),
                        )
                        .on_hover_text(
                            "Turn the selected part so its largest flat face rests on the bed",
                        )
                        .clicked()
                    {
                        self.place_largest_face_down();
                    }
                    if ui
                        .add_enabled(
                            self.selected.is_some() && !self.packed.is_empty(),
                            egui::Button::new("Duplicate"),
                        )
                        .on_hover_text("Duplicate the selected part onto the plate (Ctrl+D)")
                        .clicked()
                    {
                        self.duplicate_selected();
                    }
                    if ui
                        .button("Auto-arrange")
                        .on_hover_text("Clear transforms and pack again (A)")
                        .clicked()
                    {
                        self.auto_arrange();
                    }
                    if ui
                        .add_enabled(!self.transform_undo.is_empty(), egui::Button::new("Undo"))
                        .on_hover_text("Undo the last transform (Ctrl+Z)")
                        .clicked()
                    {
                        self.undo_transform();
                    }
                    if ui
                        .add_enabled(!self.transform_redo.is_empty(), egui::Button::new("Redo"))
                        .on_hover_text("Redo the last transform (Ctrl+Y)")
                        .clicked()
                    {
                        self.redo_transform();
                    }
                });
                ui.horizontal_wrapped(|ui| {
                    ui.label(RichText::new("Paint").strong());
                    for (mode, label, hint) in [
                        (
                            PaintMode::Support,
                            "Support",
                            "Paint a face to force support below it",
                        ),
                        (
                            PaintMode::Block,
                            "Blocker",
                            "Paint a face to keep support out below it",
                        ),
                        (
                            PaintMode::SeamPrefer,
                            "Seam enforcer",
                            "Paint a face where outer-wall seams should go",
                        ),
                        (
                            PaintMode::SeamBlock,
                            "Seam blocker",
                            "Paint a face where outer-wall seams should stay away",
                        ),
                        (
                            PaintMode::Erase,
                            "Erase",
                            "Paint over any mark to erase it",
                        ),
                    ] {
                        if ui
                            .selectable_label(self.paint_mode == mode, label)
                            .on_hover_text(hint)
                            .clicked()
                        {
                            self.paint_mode = if self.paint_mode == mode {
                                PaintMode::Off
                            } else {
                                mode
                            };
                            self.pending_face = false;
                            self.painting = false;
                            if self.paint_mode != PaintMode::Off {
                                self.measure_mode = false;
                                self.clear_measurement();
                                let support_paint = matches!(
                                    self.paint_mode,
                                    PaintMode::Support | PaintMode::Block
                                );
                                if support_paint && !self.supports {
                                    self.supports = true;
                                    self.mark_settings_stale();
                                }
                                self.set_notice(Notice::Info(
                                    "Drag on the model to paint. Alt-drag, Shift-drag or right-drag orbits."
                                        .to_string(),
                                ));
                            }
                        }
                    }
                    if self.paint_mode != PaintMode::Off {
                        ui.add(
                            egui::Slider::new(&mut self.paint_brush_mm, 0.0..=20.0)
                                .fixed_decimals(1)
                                .suffix(" mm")
                                .text("Brush"),
                        );
                    }
                    let painted = self.selected_paint_count();
                    if ui
                        .add_enabled(painted > 0, egui::Button::new("Clear paint"))
                        .on_hover_text(format!(
                            "Remove {} painted triangle{} from the selected part",
                            painted,
                            if painted == 1 { "" } else { "s" }
                        ))
                        .clicked()
                    {
                        self.clear_selected_paint();
                    }
                });
                let paint_palette = UiPalette::from_visuals(ui.visuals());
                ui.label(
                    RichText::new(
                        "Marked faces: green = support, red = blocker, blue = seam enforcer, purple = seam blocker. Yellow dots = seams.",
                    )
                    .small()
                    .color(paint_palette.subtle_text),
                );
            }
            if show_model && self.show_layers {
                self.show_layers = false;
                self.fit_view(bed);
                self.measure_mode = false;
                self.clear_measurement();
            }
            if show_layers && !layers_visible {
                self.show_layers = true;
                self.fit_view(bed);
            }
            ui.add_space(4.0);
            let show_layers = self.show_layers && self.preview.is_some();
            let has_layers = show_layers
                && self
                    .preview
                    .as_ref()
                    .is_some_and(|preview| !preview.layers.is_empty());
            if has_layers && !ui.ctx().wants_keyboard_input() {
                let max = self
                    .preview
                    .as_ref()
                    .map(|preview| preview.layers.len())
                    .unwrap_or(0)
                    .saturating_sub(1);
                let mut next = self.layer.min(max);
                ui.input(|input| {
                    if input.key_pressed(egui::Key::ArrowLeft)
                        || input.key_pressed(egui::Key::ArrowDown)
                    {
                        next = next.saturating_sub(1);
                    }
                    if input.key_pressed(egui::Key::ArrowRight)
                        || input.key_pressed(egui::Key::ArrowUp)
                    {
                        next = (next + 1).min(max);
                    }
                });
                self.layer = next;
            }
            if has_layers {
                self.sync_move_scrub();
            }
            let active_move = self.active_move_index();
            let available = ui.available_size();
            let canvas_size = egui::vec2(
                available.x,
                if has_layers {
                    (available.y - 72.0).max(120.0)
                } else {
                    available.y
                },
            );
            let (response, painter) = ui.allocate_painter(canvas_size, Sense::click_and_drag());
            let rect = response.rect;
            self.view_rect = rect;
            let has_view = true;
            let is_3d = !show_layers || self.layers_3d;
            let over_compass = is_3d
                && view_compass_rect(rect)
                    .is_some_and(|r| response.hover_pos().is_some_and(|p| r.contains(p)));
            if has_view && is_3d && !ui.ctx().wants_keyboard_input() {
                self.apply_view_keys(ui, bed);
            }
            if has_view {
                if response.hovered() {
                    let scroll = ui.input(|input| {
                        if input.raw_scroll_delta.y.abs() > 0.0 {
                            input.raw_scroll_delta.y
                        } else {
                            input.smooth_scroll_delta.y
                        }
                    });
                    let pinch = ui.input(|input| input.zoom_delta());
                    let factor = (scroll * 0.0012).exp() * pinch;
                    self.zoom_view(factor, response.hover_pos().map(|pointer| (pointer, rect)));
                }
                let editable = !show_layers && self.packed.len() == self.transforms.len();
                let paint_active = self.paint_mode != PaintMode::Off && !show_layers;
                let measure_active = self.measure_mode && !show_layers;
                if editable && !measure_active && !ui.ctx().wants_keyboard_input() {
                    self.apply_part_keys(ui);
                }
                let modifiers = ui.input(|input| input.modifiers);
                if measure_active {
                    self.measure_hover = if over_compass {
                        None
                    } else {
                        response
                            .hover_pos()
                            .and_then(|pointer| self.pick_measure_point(pointer, rect, bed))
                    };
                    if response.hovered() && !over_compass {
                        ui.ctx().set_cursor_icon(egui::CursorIcon::Crosshair);
                    }
                } else if self.measure_hover.is_some() {
                    self.measure_hover = None;
                }
                // Update hovered gizmo handle when idle over the 3D viewport.
                if editable && is_3d && !paint_active && !measure_active && !self.pending_face && self.drag_part.is_none() && !over_compass {
                    self.hovered_gizmo = match (self.selected, response.hover_pos()) {
                        (Some(idx), Some(pointer)) => {
                            let h = self.pick_gizmo_handle(idx, pointer, rect, bed);
                            if h != GizmoHandle::None {
                                ui.ctx().set_cursor_icon(egui::CursorIcon::Grab);
                            }
                            h
                        }
                        _ => GizmoHandle::None,
                    };
                } else if self.drag_part.is_none() {
                    self.hovered_gizmo = GizmoHandle::None;
                } else {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
                }
                // Alt orbits and Shift pans in every view. A held modifier also keeps the
                // primary button off a part, so the drag turns the camera instead.
                let orbit_drag = modifiers.alt;
                let pan_drag = modifiers.shift;
                let camera_drag = orbit_drag || pan_drag;
                if response.clicked() && !over_compass {
                    self.part_context_menu = None;
                    if let Some(pointer) = response.interact_pointer_pos() {
                        if measure_active {
                            self.measure_click(pointer, rect, bed);
                        } else if paint_active {
                            self.paint_at(pointer, rect, bed);
                        } else if self.pending_face {
                            self.pending_face = false;
                            self.place_selected_on_face(pointer, rect, bed);
                        } else if editable {
                            let gizmo_hit = self
                                .selected
                                .filter(|&idx| {
                                    self.pick_gizmo_handle(idx, pointer, rect, bed)
                                        != GizmoHandle::None
                                });
                            if gizmo_hit.is_none() {
                                self.selected = self.pick_part_at(pointer, rect, bed);
                            }
                        }
                    }
                }
                if response.secondary_clicked() && editable && is_3d && !paint_active && !measure_active && !over_compass {
                    let pointer_opt = response.interact_pointer_pos();
                    let moved = ui.input(|input| {
                        input
                            .pointer
                            .press_origin()
                            .zip(pointer_opt)
                            .map_or(0.0, |(a, b)| a.distance(b))
                    });
                    if moved < 6.0 {
                        if let Some(pointer) = pointer_opt {
                            if let Some(idx) = self.pick_part_at(pointer, rect, bed) {
                                self.selected = Some(idx);
                                self.part_context_menu = Some((pointer, idx));
                            } else {
                                self.part_context_menu = None;
                            }
                        }
                    }
                }
                if response.drag_started_by(egui::PointerButton::Primary) && !over_compass {
                    self.camera_tween = None;
                    self.part_context_menu = None;
                    if paint_active && !camera_drag {
                        self.painting = true;
                        if let Some(pointer) = response.interact_pointer_pos() {
                            self.paint_at(pointer, rect, bed);
                        }
                    } else if measure_active && !camera_drag {
                        self.gizmo_handle = GizmoHandle::None;
                        self.orbit_focus = self.orbit_point(bed, rect);
                    } else {
                        let orbit = self.pending_face || camera_drag;
                        let pointer_opt = response.interact_pointer_pos();
                        let gizmo_hit = if editable && is_3d && !orbit {
                            self.selected.and_then(|idx| {
                                pointer_opt.and_then(|p| {
                                    let h = self.pick_gizmo_handle(idx, p, rect, bed);
                                    (h != GizmoHandle::None).then_some((idx, h))
                                })
                            })
                        } else {
                            None
                        };
                        if let Some((index, handle)) = gizmo_hit {
                            self.begin_part_drag(index, handle, pointer_opt, rect, bed);
                        } else {
                            let hit = if editable && is_3d && !orbit {
                                pointer_opt.and_then(|pointer| self.pick_part_at(pointer, rect, bed))
                            } else {
                                None
                            };
                            match hit {
                                Some(index) => {
                                    self.selected = Some(index);
                                    self.begin_part_drag(
                                        index,
                                        GizmoHandle::None,
                                        pointer_opt,
                                        rect,
                                        bed,
                                    );
                                }
                                None => self.orbit_focus = self.orbit_point(bed, rect),
                            }
                        }
                    }
                }
                if response.dragged_by(egui::PointerButton::Primary) {
                    let delta = ui.input(|input| input.pointer.delta());
                    if self.painting && paint_active {
                        if let Some(pointer) = response.interact_pointer_pos() {
                            self.paint_at(pointer, rect, bed);
                        }
                    } else if let Some(index) = self.drag_part {
                        let pointer = ui.input(|input| input.pointer.hover_pos());
                        self.drag_transform(index, delta, pointer, modifiers, rect, bed);
                    } else if is_3d && (paint_active || !pan_drag) {
                        if self.orbit_focus.is_none() {
                            self.orbit_focus = self.orbit_point(bed, rect);
                        }
                        self.view_yaw += delta.x * 0.008;
                        self.view_pitch =
                            (self.view_pitch + delta.y * 0.008).clamp(PITCH_MIN, PITCH_MAX);
                        if let Some(focus) = self.orbit_focus {
                            self.pin_orbit_focus(focus, bed, rect);
                        }
                    } else {
                        self.orbit_focus = None;
                        self.view_pan += delta;
                    }
                }
                if response.dragged_by(egui::PointerButton::Middle)
                    || response.dragged_by(egui::PointerButton::Secondary)
                {
                    self.camera_tween = None;
                    if (paint_active || measure_active) && is_3d {
                        let delta = ui.input(|input| input.pointer.delta());
                        if self.orbit_focus.is_none() {
                            self.orbit_focus = self.orbit_point(bed, rect);
                        }
                        self.view_yaw += delta.x * 0.008;
                        self.view_pitch =
                            (self.view_pitch + delta.y * 0.008).clamp(PITCH_MIN, PITCH_MAX);
                        if let Some(focus) = self.orbit_focus {
                            self.pin_orbit_focus(focus, bed, rect);
                        }
                    } else {
                        self.orbit_focus = None;
                        self.view_pan += ui.input(|input| input.pointer.delta());
                    }
                }
                if response.drag_stopped() {
                    self.painting = false;
                    self.gizmo_handle = GizmoHandle::None;
                    if self.drag_part.take().is_some() {
                        self.invalidate_preview();
                    }
                    self.orbit_focus = None;
                }
                if response.double_clicked() && !paint_active && !measure_active && !over_compass {
                    self.reset_view_smooth(ui.ctx(), bed);
                }
            }
            if show_layers {
                if let Some(preview) = &self.preview {
                    if self.layers_3d {
                        if let Some(renderer) = &self.gl_renderer {
                            crate::gl_view::draw_toolpath_3d_gpu(
                                renderer,
                                self.preview_generation,
                                &painter,
                                rect,
                                bed,
                                preview,
                                self.layer,
                                self.view_yaw,
                                self.view_pitch,
                                self.view_zoom,
                                self.view_pan,
                                self.show_travel,
                                self.preview_color,
                                active_move,
                            );
                        } else {
                            crate::preview::draw_toolpath_3d(
                                ui.ctx(),
                                &painter,
                                rect,
                                bed,
                                preview,
                                self.layer,
                                self.view_yaw,
                                self.view_pitch,
                                self.view_zoom,
                                self.view_pan,
                                self.show_travel,
                                self.preview_color,
                                active_move,
                            );
                        }
                        crate::preview::draw_toolpath_seam_markers_3d(
                            &painter,
                            rect,
                            bed,
                            preview,
                            self.layer,
                            self.view_yaw,
                            self.view_pitch,
                            self.view_zoom,
                            self.view_pan,
                        );
                    } else {
                        preview.draw(
                            &painter,
                            rect,
                            bed,
                            self.layer,
                            self.view_zoom,
                            self.view_pan,
                            self.show_travel,
                            self.preview_color,
                            active_move,
                        );
                    }
                }
            } else if !self.packed.is_empty() {
                let face_overlay = if self.paint_mode != PaintMode::Off {
                    response.hover_pos().and_then(|pointer| {
                        self.pick_paint_hit(pointer, rect, bed).map(
                            |(part_index, triangle, _normal, _hit)| crate::preview::FaceOverlay {
                                part_index,
                                hovered_plane: None,
                                hovered_triangle: Some(triangle),
                            },
                        )
                    })
                } else if self.pending_face {
                    response
                        .hover_pos()
                        .and_then(|pointer| self.pick_paint_hit(pointer, rect, bed))
                        .map(|(part_index, _, normal, hit)| {
                            let dist = normal[0] * hit[0]
                                + normal[1] * hit[1]
                                + normal[2] * hit[2];
                            crate::preview::FaceOverlay {
                                part_index,
                                hovered_plane: Some((
                                    [normal[0] as f32, normal[1] as f32, normal[2] as f32],
                                    dist as f32,
                                )),
                                hovered_triangle: None,
                            }
                        })
                } else {
                    None
                };
                let painted: Vec<&[Option<PaintKind>]> = self
                    .active_models()
                    .iter()
                    .filter_map(|index| self.models.get(*index))
                    .map(|model| model.paint.as_slice())
                    .collect();
                let limits = self.limits_view();
                let overhang_threshold = self
                    .show_overhangs
                    .then_some(self.print_edits.critical_overhang_deg as f32);
                let show_delta_margin = self.drag_part.is_some();
                if let Some(renderer) = &self.model_renderer {
                    crate::gl_view::draw_models_3d_gpu(
                        renderer,
                        self.mesh_generation,
                        &painter,
                        rect,
                        bed,
                        limits,
                        &self.packed,
                        &painted,
                        self.selected,
                        face_overlay,
                        overhang_threshold,
                        &self.cached_outside,
                        &self.cached_overlaps,
                        show_delta_margin,
                        self.view_yaw,
                        self.view_pitch,
                        self.view_zoom,
                        self.view_pan,
                    );
                } else {
                    let _ = crate::preview::draw_meshes_3d(
                        ui.ctx(),
                        &painter,
                        rect,
                        bed,
                        limits,
                        &self.packed,
                        &painted,
                        self.selected,
                        face_overlay,
                        overhang_threshold,
                        self.view_yaw,
                        self.view_pitch,
                        self.view_zoom,
                        self.view_pan,
                    );
                }
                if !self.pending_face && self.paint_mode == PaintMode::Off && !self.measure_mode {
                    self.draw_transform_gizmo(&painter, rect, bed);
                }
                self.draw_measure_overlay(&painter, rect, bed);
                let mut lines = Vec::new();
                if !self.cached_outside.is_empty() {
                    let names: Vec<&str> = self
                        .cached_outside
                        .iter()
                        .filter_map(|index| self.packed.get(*index))
                        .map(|part| part.name.as_str())
                        .collect();
                    lines.push((
                        format!("Outside the machine limits: {}", names.join(", ")),
                        Color32::from_rgb(255, 138, 124),
                    ));
                }
                if !self.cached_overlaps.is_empty() {
                    lines.push((
                        format!(
                            "Overlapping parts detected ({} pair{})",
                            self.cached_overlaps.len(),
                            if self.cached_overlaps.len() == 1 { "" } else { "s" }
                        ),
                        Color32::from_rgb(255, 186, 102),
                    ));
                }
                if let Some(part) = self.selected_packed_part() {
                    let (min, max) = part.mesh.bounds();
                    lines.push((
                        format!(
                            "{}: {:.1} × {:.1} × {:.1} mm  @  X{:.1} Y{:.1} Z{:.1}",
                            part.name,
                            max[0] - min[0],
                            max[1] - min[1],
                            max[2] - min[2],
                            part.position_mm[0],
                            part.position_mm[1],
                            min[2],
                        ),
                        Color32::from_gray(205),
                    ));
                }
                if self.show_overhangs {
                    let thresh = self.print_edits.critical_overhang_deg;
                    let warn = (thresh - 10.0).max(5.0);
                    lines.push((
                        format!("Overhangs: amber >= {warn:.0}° · red >= {thresh:.0}°"),
                        Color32::from_rgb(245, 178, 86),
                    ));
                }
                if let Some(limits) = limits {
                    lines.push((
                        format!("Limits: {}", limits.envelope_summary()),
                        Color32::from_gray(150),
                    ));
                }
                let mut line_y = rect.bottom() - 10.0;
                for (text, colour) in lines.into_iter().rev() {
                    painter.text(
                        egui::pos2(rect.left() + 12.0, line_y),
                        Align2::LEFT_BOTTOM,
                        text,
                        FontId::proportional(12.0),
                        colour,
                    );
                    line_y -= 16.0;
                }
            } else {
                draw_empty_bed_3d(
                    &painter,
                    rect,
                    bed,
                    self.limits_view(),
                    self.view_yaw,
                    self.view_pitch,
                    self.view_zoom,
                    self.view_pan,
                );
            }
            if is_3d {
                if let Some((yaw, pitch)) =
                    draw_view_compass(ui, &painter, rect, self.view_yaw, self.view_pitch)
                {
                    self.set_view_smooth(ui.ctx(), bed, yaw, pitch);
                }
            }
            self.draw_part_context_menu(ui.ctx(), bed, rect);
            if self.slicing {
                painter.rect_filled(rect, 6.0, Color32::from_black_alpha(130));
                let elapsed = self
                    .slice_started
                    .map(|started| started.elapsed().as_secs_f32())
                    .unwrap_or(0.0);
                painter.text(
                    rect.center(),
                    Align2::CENTER_CENTER,
                    if self.slice_canceled {
                        "Cancelling...".to_string()
                    } else {
                        format!("Slicing plate... {:.0}s", elapsed)
                    },
                    FontId::proportional(22.0),
                    Color32::WHITE,
                );
            } else if self.settings_stale && show_layers {
                painter.rect_filled(rect, 6.0, Color32::from_black_alpha(75));
                painter.text(
                    rect.center_top() + egui::vec2(0.0, 22.0),
                    Align2::CENTER_TOP,
                    "Settings changed. Slice again.",
                    FontId::proportional(16.0),
                    Color32::from_rgb(255, 210, 130),
                );
            }
            if self.packed.is_empty() && self.pending_loads == 0 && !self.packing {
                if self.pack_error.is_some() {
                    painter.text(
                        rect.center(),
                        Align2::CENTER_CENTER,
                        "The models do not fit on the build plate",
                        FontId::proportional(22.0),
                        Color32::from_rgb(255, 150, 120),
                    );
                    painter.text(
                        rect.center() + egui::vec2(0.0, 30.0),
                        Align2::CENTER_CENTER,
                        "Remove or resize a model, or use a larger machine",
                        FontId::proportional(14.0),
                        Color32::from_gray(155),
                    );
                } else {
                    painter.text(
                        rect.center_top() + egui::vec2(0.0, 26.0),
                        Align2::CENTER_TOP,
                        "Drop STL / 3MF / OBJ files here",
                        FontId::proportional(16.0),
                        Color32::from_gray(145),
                    );
                }
            }
            if has_layers {
                if let Some(preview) = &self.preview {
                    let max = preview.layers.len().saturating_sub(1);
                    let layer = self.layer.min(max);
                    // PrusaSlicer-style floating Legend card in the top-left of the 3D viewport.
                    if rect.width() > 260.0 && rect.height() > 160.0 {
                        let palette = UiPalette::from_visuals(ui.visuals());
                        let legend_pos = rect.left_top() + egui::vec2(12.0, 12.0);
                        egui::Area::new(Id::new("slice-legend-card"))
                            .fixed_pos(legend_pos)
                            .order(Order::Middle)
                            .show(ctx, |ui| {
                                egui::Frame::NONE
                                    .fill(palette.card_fill)
                                    .stroke(egui::Stroke::new(1.0_f32, palette.card_stroke))
                                    .corner_radius(6.0)
                                    .inner_margin(egui::Margin::symmetric(10, 8))
                                    .show(ui, |ui| {
                                        ui.set_min_width(215.0);
                                        ui.horizontal(|ui| {
                                            let toggle = if self.legend_open {
                                                "v Legend"
                                            } else {
                                                "> Legend"
                                            };
                                            if ui
                                                .add(
                                                    egui::Button::new(
                                                        RichText::new(toggle).strong(),
                                                    )
                                                    .frame(false),
                                                )
                                                .clicked()
                                            {
                                                self.legend_open = !self.legend_open;
                                            }
                                            ui.with_layout(
                                                egui::Layout::right_to_left(egui::Align::Center),
                                                |ui| {
                                                    egui::ComboBox::from_id_salt("legend-color-mode")
                                                        .width(108.0)
                                                        .selected_text(self.preview_color.label())
                                                        .show_ui(ui, |ui| {
                                                            for mode in PreviewColor::ALL {
                                                                ui.selectable_value(
                                                                    &mut self.preview_color,
                                                                    mode,
                                                                    mode.label(),
                                                                );
                                                            }
                                                        });
                                                },
                                            );
                                        });
                                        if self.legend_open {
                                            ui.add_space(4.0);
                                            ui.separator();
                                            ui.add_space(4.0);
                                            match self.preview_color {
                                                PreviewColor::Role => {
                                                    let total_mm: f64 =
                                                        preview.role_path_mm.iter().sum();
                                                    egui::Grid::new("legend-role-grid")
                                                        .num_columns(2)
                                                        .spacing([12.0, 3.0])
                                                        .show(ui, |ui| {
                                                            // Walk both lists together, so
                                                            // there is no index to get wrong.
                                                            for (role, len) in
                                                                crate::preview::FeatureRole::ALL
                                                                    .into_iter()
                                                                    .zip(preview.role_path_mm)
                                                            {
                                                                if len <= 0.01
                                                                    && total_mm > 0.0
                                                                    && role
                                                                        != crate::preview::FeatureRole::Bridge
                                                                {
                                                                    continue;
                                                                }
                                                                ui.horizontal(|ui| {
                                                                    color_swatch(
                                                                        ui,
                                                                        role.color(),
                                                                        10.0,
                                                                    );
                                                                    ui.label(
                                                                        RichText::new(role.label())
                                                                            .small(),
                                                                    );
                                                                });
                                                                let pct = if total_mm > 0.0 {
                                                                    (len / total_mm) * 100.0
                                                                } else {
                                                                    0.0
                                                                };
                                                                ui.with_layout(
                                                                    egui::Layout::right_to_left(
                                                                        egui::Align::Center,
                                                                    ),
                                                                    |ui| {
                                                                        ui.label(
                                                                            RichText::new(format!(
                                                                                "{pct:4.1}%"
                                                                            ))
                                                                            .small()
                                                                            .color(
                                                                                palette.muted_text,
                                                                            ),
                                                                        );
                                                                    },
                                                                );
                                                                ui.end_row();
                                                            }
                                                        });
                                                }
                                                PreviewColor::LayerHeight => {
                                                    let (min_h, max_h) =
                                                        preview.layer_height_range_mm;
                                                    let mid_h = (min_h + max_h) * 0.5;
                                                    let cur_h = if layer == 0 {
                                                        preview.layers[0].z as f32
                                                    } else {
                                                        (preview.layers[layer].z
                                                            - preview.layers[layer - 1].z)
                                                            as f32
                                                    };
                                                    ui.horizontal(|ui| {
                                                        color_swatch(
                                                            ui,
                                                            crate::preview::layer_height_colour(
                                                                min_h, min_h, max_h,
                                                            ),
                                                            10.0,
                                                        );
                                                        ui.label(
                                                            RichText::new(format!("{min_h:.2} mm"))
                                                                .small(),
                                                        );
                                                        color_swatch(
                                                            ui,
                                                            crate::preview::layer_height_colour(
                                                                mid_h, min_h, max_h,
                                                            ),
                                                            10.0,
                                                        );
                                                        ui.label(
                                                            RichText::new(format!("{mid_h:.2}"))
                                                                .small(),
                                                        );
                                                        color_swatch(
                                                            ui,
                                                            crate::preview::layer_height_colour(
                                                                max_h, min_h, max_h,
                                                            ),
                                                            10.0,
                                                        );
                                                        ui.label(
                                                            RichText::new(format!("{max_h:.2} mm"))
                                                                .small(),
                                                        );
                                                    });
                                                    ui.label(
                                                        RichText::new(format!(
                                                            "Current layer: {cur_h:.3} mm"
                                                        ))
                                                        .small()
                                                        .color(palette.muted_text),
                                                    );
                                                }
                                                PreviewColor::Flow => {
                                                    let ceiling =
                                                        preview.flow_limit_mm3_s as f32;
                                                    ui.horizontal(|ui| {
                                                        color_swatch(
                                                            ui,
                                                            crate::preview::flow_colour(
                                                                0.0, ceiling,
                                                            ),
                                                            10.0,
                                                        );
                                                        ui.label(RichText::new("Low").small());
                                                        color_swatch(
                                                            ui,
                                                            crate::preview::flow_colour(
                                                                ceiling * 0.5,
                                                                ceiling,
                                                            ),
                                                            10.0,
                                                        );
                                                        ui.label(RichText::new("Mid").small());
                                                        color_swatch(
                                                            ui,
                                                            crate::preview::flow_colour(
                                                                ceiling, ceiling,
                                                            ),
                                                            10.0,
                                                        );
                                                        ui.label(
                                                            RichText::new(format!(
                                                                "{ceiling:.1} mm³/s"
                                                            ))
                                                            .small(),
                                                        );
                                                    });
                                                }
                                                PreviewColor::Cooling => {
                                                    ui.horizontal(|ui| {
                                                        color_swatch(
                                                            ui,
                                                            crate::preview::cooling_colour(0.0),
                                                            10.0,
                                                        );
                                                        ui.label(RichText::new("0% fan").small());
                                                        color_swatch(
                                                            ui,
                                                            crate::preview::cooling_colour(100.0),
                                                            10.0,
                                                        );
                                                        ui.label(RichText::new("100% fan").small());
                                                    });
                                                }
                                                PreviewColor::Arcs => {
                                                    ui.horizontal(|ui| {
                                                        color_swatch(
                                                            ui,
                                                            crate::preview::ARC_COLOR,
                                                            10.0,
                                                        );
                                                        ui.label(
                                                            RichText::new("G2/G3 arc").small(),
                                                        );
                                                        color_swatch(
                                                            ui,
                                                            Color32::from_rgb(122, 134, 150),
                                                            10.0,
                                                        );
                                                        ui.label(RichText::new("G1 line").small());
                                                    });
                                                }
                                                PreviewColor::Curvature => {
                                                    ui.label("Teal: straight | Amber: curve/arc | Red: tight corner");
                                                }
                                                PreviewColor::ThermalLoad => {
                                                    ui.label("Green: steady | Amber: >70% | Red: burst/droop zone");
                                                }
                                            }
                                            ui.add_space(4.0);
                                            ui.horizontal_wrapped(|ui| {
                                                ui.checkbox(&mut self.show_travel, "Show travel");
                                                color_swatch(ui, crate::preview::HOP_COLOR, 8.0);
                                                ui.label(RichText::new("Hop").small());
                                                color_swatch(ui, crate::preview::BRIDGE_COLOR, 8.0);
                                                ui.label(RichText::new("Bridge infill").small());
                                            });
                                        }
                                    });
                            });
                    }
                    // PrusaSlicer-style vertical Z-layer scrubber docked along the right edge
                    // of the 3D canvas for fast scrubbing through tall adaptive prints.
                    if rect.height() > 180.0 && max > 0 {
                        let scrub_h = (rect.height() - 60.0).clamp(120.0, 560.0);
                        let scrub_pos = egui::pos2(
                            rect.right() - 48.0,
                            rect.center().y - scrub_h * 0.5 - 16.0,
                        );
                        let z_mm = preview.layers[layer].z;
                        egui::Area::new(Id::new("vertical-z-scrubber"))
                            .fixed_pos(scrub_pos)
                            .order(Order::Middle)
                            .show(ctx, |ui| {
                                egui::Frame::NONE
                                    .fill(Color32::from_rgba_unmultiplied(18, 23, 30, 210))
                                    .corner_radius(6.0)
                                    .inner_margin(egui::Margin::symmetric(5, 6))
                                    .show(ui, |ui| {
                                        ui.vertical_centered(|ui| {
                                            ui.label(
                                                RichText::new(format!("{}", layer + 1))
                                                    .small()
                                                    .strong()
                                                    .color(Color32::from_rgb(255, 174, 82)),
                                            );
                                            ui.spacing_mut().slider_width = scrub_h;
                                            let response = ui.add(
                                                egui::Slider::new(&mut self.layer, 0..=max)
                                                    .vertical()
                                                    .show_value(false),
                                            );
                                            paint_layer_markers(
                                                ui.painter(),
                                                response.rect,
                                                true,
                                                max,
                                                &self.markers,
                                            );
                                            ui.label(
                                                RichText::new(format!("{z_mm:.1}"))
                                                    .small()
                                                    .color(Color32::from_gray(165)),
                                            );
                                        });
                                    });
                            });
                    }
                    ui.add_space(5.0);
                    ui.horizontal(|ui| {
                        if ui.small_button("First").clicked() {
                            self.layer = 0;
                        }
                        if ui.small_button("Prev").clicked() {
                            self.layer = layer.saturating_sub(1);
                        }
                        let layer_slider = ui.add(
                            egui::Slider::new(&mut self.layer, 0..=max)
                                .show_value(false)
                                .text("Layer"),
                        );
                        paint_layer_markers(
                            ui.painter(),
                            layer_slider.rect,
                            false,
                            max,
                            &self.markers,
                        );
                        if ui.small_button("Next").clicked() {
                            self.layer = (layer + 1).min(max);
                        }
                        if ui.small_button("Last").clicked() {
                            self.layer = max;
                        }
                        ui.label(format!("{} / {}", layer + 1, max + 1));
                        ui.label(format!(
                            "z {:.3} mm  |  {} segments",
                            preview.layers[layer].z,
                            preview.layers[layer].segments.len()
                        ));
                    });
                    {
                        let layer_segments = &preview.layers[layer].segments;
                        let move_count = layer_segments.len();
                        let max_move = move_count.saturating_sub(1);
                        let mut move_index = clamp_move_cursor(self.move_index, move_count);
                        ui.horizontal(|ui| {
                            ui.label(RichText::new("Move").small());
                            if ui.small_button("Prev").clicked() {
                                move_index = step_move_cursor(move_index, move_count, -1);
                            }
                            ui.add_enabled(
                                move_count > 0,
                                egui::Slider::new(&mut move_index, 0..=max_move).show_value(false),
                            );
                            if ui.small_button("Next").clicked() {
                                move_index = step_move_cursor(move_index, move_count, 1);
                            }
                            if move_count == 0 {
                                ui.label(
                                    RichText::new("No moves in this layer")
                                        .small()
                                        .color(UiPalette::from_visuals(ui.visuals()).muted_text),
                                );
                            } else {
                                let segment = &layer_segments[move_index];
                                ui.label(format!("{} / {}", move_index + 1, move_count));
                                ui.label(RichText::new(segment.move_label()).small());
                                ui.label(format!("{:.2} mm", segment.length_mm()));
                            }
                        });
                        self.move_index = move_index;
                        self.scrub_layer = layer;
                    }
                    let mut add_marker: Option<LayerMarkerKind> = None;
                    let mut remove_marker: Option<LayerMarker> = None;
                    let mut jump_marker: Option<usize> = None;
                    ui.horizontal_wrapped(|ui| {
                        ui.label(RichText::new("Layer markers").small());
                        if ui
                            .small_button("Pause here")
                            .on_hover_text(format!(
                                "Insert PAUSE at layer {} (; LAYER:{layer})",
                                layer + 1
                            ))
                            .clicked()
                        {
                            add_marker = Some(LayerMarkerKind::Pause);
                        }
                        if ui
                            .small_button("Color change here")
                            .on_hover_text(format!(
                                "Insert a manual filament change at layer {} (; LAYER:{layer})",
                                layer + 1
                            ))
                            .clicked()
                        {
                            add_marker = Some(LayerMarkerKind::FilamentChange);
                        }
                        color_swatch(ui, PAUSE_MARKER_COLOR, 8.0);
                        ui.label(RichText::new("Pause").small());
                        color_swatch(ui, COLOR_CHANGE_MARKER_COLOR, 8.0);
                        ui.label(RichText::new("Color change").small());
                        for marker in &self.markers {
                            let label = format!(
                                "{} L{}",
                                if marker.kind == LayerMarkerKind::Pause {
                                    "Pause"
                                } else {
                                    "Swap"
                                },
                                marker.layer + 1
                            );
                            if ui
                                .add(egui::Button::new(RichText::new(label).small()).frame(false))
                                .on_hover_text(format!(
                                    "Jump to layer {} (; LAYER:{})",
                                    marker.layer + 1,
                                    marker.layer
                                ))
                                .clicked()
                            {
                                jump_marker = Some(marker.layer);
                            }
                            if ui
                                .small_button("x")
                                .on_hover_text(format!(
                                    "Remove {} at layer {}",
                                    marker.kind.label(),
                                    marker.layer
                                ))
                                .clicked()
                            {
                                remove_marker = Some(*marker);
                            }
                        }
                    });
                    if let Some(target_layer) = jump_marker {
                        self.layer = target_layer.min(max);
                    }
                    if let Some(marker) = remove_marker {
                        if remove_layer_marker(&mut self.markers, marker) {
                            self.mark_settings_stale();
                        }
                    }
                    if let Some(kind) = add_marker {
                        if add_layer_marker(&mut self.markers, layer, kind) {
                            self.mark_settings_stale();
                        }
                    }
                    // The colour modes get their own row: in one row they were clipped
                    // off the right edge of a 1280 px window.
                    ui.horizontal_wrapped(|ui| {
                        ui.label(RichText::new("View").small());
                        for mode in PreviewColor::ALL {
                            let mode_selected = self.preview_color == mode;
                            let mode_palette = UiPalette::from_visuals(ui.visuals());
                            let mode_btn = if mode_selected {
                                egui::Button::new(RichText::new(mode.label()).strong().color(Color32::WHITE))
                                    .fill(mode_palette.primary_fill)
                            } else {
                                egui::Button::new(mode.label())
                            };
                            if ui.add(mode_btn).clicked()
                            {
                                self.preview_color = mode;
                            }
                        }
                    });
                }
            }
        });
    }

    /// Draw the shortcut sheet. It lists every key the app handles, so the user never has
    /// to read the source or the README to find one.
    fn shortcuts_window(&mut self, ctx: &egui::Context) {
        if !self.shortcuts_open {
            return;
        }
        let mut open = self.shortcuts_open;
        let visuals = ctx.style().visuals.clone();
        let sheet_fill = if visuals.dark_mode {
            Color32::from_rgb(23, 27, 34)
        } else {
            Color32::from_rgb(250, 250, 252)
        };
        egui::Window::new("Keyboard shortcuts")
            .open(&mut open)
            .resizable(false)
            .collapsible(false)
            .frame(egui::Frame::window(&ctx.style()).fill(sheet_fill))
            .default_pos(egui::pos2(240.0, 140.0))
            .show(ctx, |ui| {
                egui::Grid::new("shortcut-grid")
                    .num_columns(2)
                    .spacing([18.0, 6.0])
                    .show(ui, |ui| {
                        for (keys, action) in SHORTCUTS {
                            ui.label(RichText::new(*keys).strong().monospace());
                            ui.label(*action);
                            ui.end_row();
                        }
                    });
                ui.add_space(6.0);
                let palette = UiPalette::from_visuals(ui.visuals());
                ui.label(
                    RichText::new("Drag to orbit, wheel to zoom, right-drag to pan.")
                        .small()
                        .color(palette.muted_text),
                );
            });
        self.shortcuts_open = open;
    }

    fn process_shortcuts(&mut self, ctx: &egui::Context) {
        if ctx.input(|input| input.key_pressed(egui::Key::Escape)) && self.browse_open {
            self.browse_open = false;
            return;
        }
        if self.save_prompt.is_some() {
            if ctx.input(|input| input.key_pressed(egui::Key::Escape)) {
                self.save_prompt = None;
            }
            return;
        }
        if self.cut_dialog.is_some() {
            if ctx.input(|input| input.key_pressed(egui::Key::Escape)) {
                self.cut_dialog = None;
            }
            return;
        }
        if self.shortcuts_open {
            if ctx.input(|input| input.key_pressed(egui::Key::Escape)) {
                self.shortcuts_open = false;
            }
            return;
        }
        if ctx.input(|input| input.key_pressed(egui::Key::F1)) {
            self.shortcuts_open = true;
            return;
        }
        if ctx.wants_keyboard_input() {
            return;
        }
        let (fit, add, slice, slice_and_send, remove, escape, measure) = ctx.input(|input| {
            let cmd = input.modifiers.ctrl || input.modifiers.command;
            let enter = input.key_pressed(egui::Key::Enter);
            (
                !input.modifiers.ctrl
                    && !input.modifiers.command
                    && !input.modifiers.shift
                    && input.key_pressed(egui::Key::F),
                cmd && input.key_pressed(egui::Key::O),
                cmd && !input.modifiers.shift && enter,
                cmd && input.modifiers.shift && enter,
                input.key_pressed(egui::Key::Delete) || input.key_pressed(egui::Key::Backspace),
                input.key_pressed(egui::Key::Escape),
                !input.modifiers.ctrl
                    && !input.modifiers.command
                    && !input.modifiers.alt
                    && !input.modifiers.shift
                    && input.key_pressed(egui::Key::T),
            )
        });
        if escape {
            self.part_context_menu = None;
            self.pending_face = false;
            self.paint_mode = PaintMode::Off;
            self.painting = false;
            if self.measure_mode {
                self.measure_mode = false;
            }
            self.clear_measurement();
            self.notice = None;
        }
        if measure && self.active_tab == WorkspaceTab::Plater {
            self.toggle_measure_mode();
        }
        if fit {
            self.fit_view_smooth(ctx, self.bed());
        }
        if add {
            self.focus_add_path = true;
        }
        if slice {
            self.request_slice(ctx, false);
        }
        if slice_and_send {
            if self.has_fresh_slice() {
                self.send_current_slice(ctx);
            } else {
                self.request_slice(ctx, true);
            }
        }
        if remove {
            self.remove_selected_part();
        }
    }

    fn draw_part_context_menu(&mut self, ctx: &egui::Context, bed: BedShape, viewport: egui::Rect) {
        let Some((anchor, part_index)) = self.part_context_menu else {
            return;
        };
        if self.show_layers || part_index >= self.packed.len() {
            self.part_context_menu = None;
            return;
        }
        let part_name = self.packed[part_index].name.clone();
        let palette = UiPalette::from_visuals(&ctx.style().visuals);
        let menu_w = 178.0_f32;
        let menu_h = 372.0_f32;
        let pos = egui::pos2(
            anchor.x.clamp(
                viewport.left() + 6.0,
                (viewport.right() - menu_w - 6.0).max(viewport.left() + 6.0),
            ),
            anchor.y.clamp(
                viewport.top() + 6.0,
                (viewport.bottom() - menu_h - 6.0).max(viewport.top() + 6.0),
            ),
        );
        let mut close = false;
        let area_resp = egui::Area::new(Id::new("part-context-menu"))
            .order(Order::Foreground)
            .fixed_pos(pos)
            .show(ctx, |ui| {
                egui::Frame::popup(ui.style()).show(ui, |ui| {
                    ui.set_min_width(164.0);
                    ui.label(RichText::new(short_message(&part_name, 22)).strong());
                    ui.separator();
                    let btn = |ui: &mut egui::Ui, label: &str| {
                        ui.add(
                            egui::Button::new(label)
                                .frame(false)
                                .min_size(egui::vec2(160.0, 20.0)),
                        )
                        .clicked()
                    };
                    self.selected = Some(part_index);
                    if btn(ui, "Duplicate (Ctrl+D)") {
                        self.duplicate_selected();
                        close = true;
                    }
                    if btn(ui, "Place on face...") {
                        self.pending_face = true;
                        self.paint_mode = PaintMode::Off;
                        self.painting = false;
                        self.measure_mode = false;
                        self.clear_measurement();
                        self.set_notice(Notice::Info(
                            "Click a highlighted face to place it on the bed (Esc to cancel)"
                                .to_string(),
                        ));
                        close = true;
                    }
                    if btn(ui, "Largest face down") {
                        self.place_largest_face_down();
                        close = true;
                    }
                    if btn(ui, "Center on bed") {
                        self.center_selected(bed);
                        close = true;
                    }
                    if btn(ui, "Drop to bed") {
                        self.drop_selected();
                        close = true;
                    }
                    if btn(ui, "Rotate Z +90°") {
                        self.rotate_selected_90(2);
                        close = true;
                    }
                    for (axis, label) in
                        ["Mirror X", "Mirror Y", "Mirror Z"].into_iter().enumerate()
                    {
                        if btn(ui, label) {
                            self.mirror_selected(axis);
                            close = true;
                        }
                    }
                    if btn(ui, "Fit selected (Z)") {
                        self.fit_selected_smooth(ctx, bed);
                        close = true;
                    }
                    if btn(ui, "Reset transform") {
                        self.reset_selected_transform();
                        close = true;
                    }
                    if btn(ui, "Repair mesh") {
                        if let Some(global) = self.active_model_index(part_index) {
                            self.repair_model(global);
                        }
                        close = true;
                    }
                    if btn(ui, "Split to objects") {
                        if let Some(global) = self.active_model_index(part_index) {
                            self.split_model(global);
                        }
                        close = true;
                    }
                    if btn(ui, "Planar cut...") {
                        if let Some(global) = self.active_model_index(part_index) {
                            self.open_cut_dialog(global);
                        }
                        close = true;
                    }
                    if btn(ui, "Export STL...") {
                        if let Some(global) = self.active_model_index(part_index) {
                            self.open_export_stl_prompt(part_index, global);
                        }
                        close = true;
                    }
                    ui.separator();
                    if ui
                        .add(
                            egui::Button::new(
                                RichText::new("Remove part (Del)").color(palette.error_text),
                            )
                            .frame(false)
                            .min_size(egui::vec2(160.0, 20.0)),
                        )
                        .clicked()
                    {
                        self.remove_selected_part();
                        close = true;
                    }
                });
            });
        let clicked_outside = ctx.input(|input| {
            input.pointer.primary_clicked()
                && input
                    .pointer
                    .interact_pos()
                    .is_some_and(|p| !area_resp.response.rect.contains(p))
        });
        if close || clicked_outside {
            self.part_context_menu = None;
        }
    }

    fn draw_output_browser(&mut self, ctx: &egui::Context) {
        if !self.browse_open {
            return;
        }
        let directory = self.browse_dir.clone();
        let wanted_extension = self
            .save_prompt
            .as_ref()
            .map_or("gcode", SavePrompt::extension);
        let mut entries = Vec::new();
        let mut read_error = None;
        match std::fs::read_dir(&directory) {
            Ok(read) => {
                for entry in read.flatten() {
                    let path = entry.path();
                    let is_dir = path.is_dir();
                    let name = entry.file_name().to_string_lossy().to_string();
                    if is_dir
                        || path
                            .extension()
                            .and_then(|extension| extension.to_str())
                            .is_some_and(|extension| {
                                extension.eq_ignore_ascii_case(wanted_extension)
                            })
                    {
                        entries.push((path, is_dir, name));
                    }
                }
                entries.sort_by(|left, right| {
                    right
                        .1
                        .cmp(&left.1)
                        .then_with(|| left.2.to_lowercase().cmp(&right.2.to_lowercase()))
                });
            }
            Err(error) => read_error = Some(error.to_string()),
        }
        let mut close = false;
        let mut enter = None;
        let mut choose = None;
        egui::Window::new("Choose output file")
            .id(Id::new("output-browser"))
            .collapsible(false)
            .resizable(true)
            .default_width(520.0)
            .anchor(Align2::CENTER_CENTER, egui::vec2(0.0, 0.0))
            .show(ctx, |ui| {
                ui.label(RichText::new(directory.display().to_string()).small());
                ui.horizontal(|ui| {
                    if ui.button("Up").clicked() {
                        if let Some(parent) = directory.parent() {
                            enter = Some(parent.to_path_buf());
                        }
                    }
                    if ui.button("Close").clicked() {
                        close = true;
                    }
                });
                if let Some(error) = &read_error {
                    ui.colored_label(Color32::from_rgb(255, 125, 125), error);
                }
                egui::ScrollArea::vertical()
                    .max_height(240.0)
                    .show(ui, |ui| {
                        for (path, is_dir, name) in &entries {
                            let label = if *is_dir {
                                format!("[dir]  {name}")
                            } else {
                                name.clone()
                            };
                            if ui.selectable_label(false, label).clicked() {
                                if *is_dir {
                                    enter = Some(path.clone());
                                } else {
                                    choose = Some(path.clone());
                                }
                            }
                        }
                    });
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    ui.add(
                        egui::TextEdit::singleline(&mut self.browse_name)
                            .hint_text(format!("File name.{wanted_extension}"))
                            .desired_width(300.0),
                    );
                    if ui.button("Use this name").clicked() {
                        let name = self.browse_name.trim();
                        if !name.is_empty() {
                            choose = Some(directory.join(name));
                        }
                    }
                });
            });
        if let Some(directory) = enter {
            self.browse_dir = directory;
        }
        if let Some(path) = choose {
            if let Some(parent) = path
                .parent()
                .filter(|parent| !parent.as_os_str().is_empty())
            {
                self.browse_dir = parent.to_path_buf();
            }
            if let Some(name) = path.file_name() {
                self.browse_name = name.to_string_lossy().to_string();
            }
            if let Some(prompt) = self.save_prompt.as_mut() {
                prompt.target = path.display().to_string();
            }
            self.browse_open = false;
        } else if close {
            self.browse_open = false;
        }
    }

    /// The printer block: where the file goes, what the printer is doing, and the send
    /// button. Returns (send clicked, refresh clicked). Empty when the machine has no
    /// destination, so an offline profile shows nothing.
    fn printer_panel(&mut self, ui: &mut egui::Ui) -> (bool, bool) {
        let send = false;
        let mut refresh = false;
        let Some(destination) = self.printer_destination() else {
            return (false, false);
        };
        let palette = UiPalette::from_visuals(ui.visuals());
        ui.add_space(6.0);
        ui.separator();
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            ui.label(RichText::new("Printer").strong());
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui
                    .add_enabled(
                        self.status_rx.is_none(),
                        egui::Button::new("Refresh").small(),
                    )
                    .on_hover_text("Ask the printer for its state now")
                    .clicked()
                {
                    refresh = true;
                }
                if self.dispatch_rx.is_some() {
                    ui.spinner();
                }
            });
        });
        ui.label(
            RichText::new(&destination)
                .small()
                .color(palette.muted_text),
        );
        match (&self.printer_status, &self.printer_error) {
            (Some(status), _) => {
                ui.colored_label(palette.ok_text, status_text(status));
            }
            (None, Some(error)) => {
                // Show the reason inline, not only on hover: a tooltip cannot be reached
                // from the keyboard and it is the one line the user needs.
                ui.colored_label(palette.warn_text, "Offline");
                ui.label(
                    RichText::new(short_message(error, 120))
                        .small()
                        .color(palette.subtle_text),
                )
                .on_hover_text(error);
            }
            (None, None) => {
                ui.label(
                    RichText::new("Checking...")
                        .small()
                        .color(palette.subtle_text),
                );
            }
        }
        (send, refresh)
    }

    /// Send the last slice without opening the save window. The upload uses the file
    /// written for the active plate, so a plate switch cannot send another plate's name.
    fn send_current_slice(&mut self, ctx: &egui::Context) {
        if self.dispatch_rx.is_some() {
            self.set_notice(Notice::Info(
                "Wait for the current send to finish".to_string(),
            ));
            return;
        }
        let Some(target) = self.last_sliced_path() else {
            self.set_notice(Notice::Error("Slice a plate before sending".to_string()));
            return;
        };
        let Some(profile) = self
            .catalog
            .as_ref()
            .and_then(|catalog| catalog.machine(&self.machine_id))
            .map(|machine| machine.profile.clone())
        else {
            self.set_notice(Notice::Error(
                "The selected machine profile is not loaded".to_string(),
            ));
            return;
        };
        if profile.network.is_none() {
            self.set_notice(Notice::Error(
                "This machine has no [network] block to send to".to_string(),
            ));
            return;
        }
        let gcode = match std::fs::read_to_string(&target) {
            Ok(gcode) => gcode,
            Err(error) => {
                return self.set_notice(Notice::Error(format!(
                    "Cannot read {}: {error}",
                    target.display()
                )))
            }
        };
        let file_name = target
            .file_name()
            .map(|name| name.to_string_lossy().to_string())
            .unwrap_or_else(|| target.display().to_string());
        let auto_start = self.auto_start_on_send;
        let completion_sync = self.benchbear_sync_job_completion
            && matches!(
                profile
                    .network
                    .as_ref()
                    .map(|network| network.protocol.as_str()),
                Some("moonraker" | "octoprint")
            );
        self.pending_stock = self.spool_usage();
        let log_request = if self.benchbear_log_jobs {
            self.report.as_ref().map(|report| {
                let minutes = ((report.stats.print_seconds / 60.0).round() as i64).max(1);
                (
                    self.benchbear_base_url(),
                    benchbear::PrintJobLog {
                        title: file_name.clone(),
                        file_path: target.display().to_string(),
                        machine_id: self.machine_id.clone(),
                        spool_id: self.inventory.selected,
                        grams_used: report.stats.filament_g,
                        minutes,
                        started: auto_start,
                    },
                )
            })
        } else {
            None
        };
        let (log_tx, log_rx) = mpsc::channel();
        if log_request.is_some() {
            self.benchbear_job_rxs.push(log_rx);
        }
        let (tx, rx) = mpsc::channel();
        self.dispatch_rx = Some(rx);
        self.dispatch_saved = Some(target.clone());
        self.notice = Some(Notice::Info(format!("Sending {file_name}...")));
        let ctx = ctx.clone();
        let mut profile = profile;
        if let Some(net) = profile.network.as_mut() {
            net.auto_start_print = auto_start;
        }
        let log_request = log_request.map(|(base, job)| (base, job, log_tx));
        std::thread::spawn(move || {
            let outcome =
                dispatch::send(&profile, &gcode, &target).map_err(|error| error.to_string());
            let sent = outcome.is_ok();
            let started = outcome
                .as_ref()
                .map(|report| report.started)
                .unwrap_or(false);
            let _ = tx.send(outcome);
            ctx.request_repaint();
            if !sent {
                return;
            }
            if let Some((base, mut job, log_tx)) = log_request {
                job.started = started;
                match benchbear::log_print_job(&base, &job) {
                    Ok(logged) => {
                        let message = match logged.id {
                            Some(id) => format!("Logged print job to BenchBear (#{id})"),
                            None => "Logged print job to BenchBear".to_string(),
                        };
                        let _ = log_tx.send(Ok(message));
                        ctx.request_repaint();
                        if completion_sync {
                            if let Some(job_id) = logged.id {
                                let message = Self::sync_logged_job_completion(
                                    &profile, &job.title, &base, job_id,
                                );
                                let _ = log_tx.send(message);
                                ctx.request_repaint();
                            }
                        }
                    }
                    Err(error) => {
                        let _ = log_tx.send(Err(format!("BenchBear job log failed: {error}")));
                        ctx.request_repaint();
                    }
                }
            }
        });
    }

    /// Ask the selected printer what it is doing, at most once every ten seconds. A local
    /// folder export has no live state, so nothing is asked.
    fn poll_status(&mut self, ctx: &egui::Context) {
        let has_network = self
            .catalog
            .as_ref()
            .and_then(|catalog| catalog.machine(&self.machine_id))
            .and_then(|machine| machine.profile.network.as_ref())
            .is_some();
        if !has_network {
            self.printer_status = None;
            self.printer_error = None;
            self.status_poll_at = None;
            return;
        }
        let now = std::time::Instant::now();
        if self.status_rx.is_none() && now >= self.status_poll_at.unwrap_or(now) {
            self.request_status(ctx);
        }
        ctx.request_repaint_after(std::time::Duration::from_secs(10));
    }

    fn request_status(&mut self, ctx: &egui::Context) {
        if self.status_rx.is_some() {
            return;
        }
        let Some(profile) = self
            .catalog
            .as_ref()
            .and_then(|catalog| catalog.machine(&self.machine_id))
            .map(|machine| machine.profile.clone())
        else {
            return;
        };
        let (tx, rx) = mpsc::channel();
        self.status_rx = Some(rx);
        self.status_poll_at = Some(now_plus_ten_seconds());
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let result = dispatch::status(&profile).map_err(|error| error.to_string());
            let _ = tx.send(result);
            ctx.request_repaint();
        });
    }

    fn drain_status(&mut self) {
        let result = self.status_rx.as_ref().map(Receiver::try_recv);
        let Some(result) = result else {
            return;
        };
        match result {
            Ok(Ok(status)) => {
                self.status_rx = None;
                self.printer_error = None;
                self.printer_status = status;
            }
            Ok(Err(error)) => {
                self.status_rx = None;
                self.printer_status = None;
                self.printer_error = Some(error);
            }
            Err(mpsc::TryRecvError::Empty) => {}
            Err(mpsc::TryRecvError::Disconnected) => {
                self.status_rx = None;
                self.printer_status = None;
                self.printer_error = Some("The printer status check stopped".to_string());
            }
        }
    }

    fn fail_save(&mut self, mut prompt: SavePrompt, error: impl Into<String>) {
        prompt.error = Some(error.into());
        self.save_prompt = Some(prompt);
    }

    fn save_as(&mut self, prompt: SavePrompt, ctx: &egui::Context) {
        let target = match resolve_save_target(&prompt) {
            Ok(target) => target,
            Err(error) => return self.fail_save(prompt, error),
        };
        let result = match &prompt.source {
            SaveSource::Gcode { saved } => copy_slice_to_target(saved, &target),
            SaveSource::Mesh { mesh, .. } => save_mesh_target(mesh, &target),
            SaveSource::Project {
                project, meshes, ..
            } => {
                mesh::write_3mf_project(&target, project, meshes).map_err(|error| error.to_string())
            }
        };
        if let Err(error) = result {
            return self.fail_save(prompt, error);
        }
        if let Some(parent) = target
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
        {
            self.browse_dir = parent.to_path_buf();
        }
        if let Some(name) = target.file_name() {
            self.browse_name = name.to_string_lossy().to_string();
        }
        let exported_mesh = prompt.is_mesh();
        self.save_prompt = None;
        self.set_notice(Notice::Info(format!(
            "{} {}",
            if exported_mesh { "Exported" } else { "Saved" },
            target.display()
        )));
        ctx.request_repaint();
    }

    fn draw_save_window(&mut self, ctx: &egui::Context) {
        let Some(mut prompt) = self.save_prompt.take() else {
            return;
        };
        let is_mesh = prompt.is_mesh();
        let is_project = prompt.is_project();
        let extension = prompt.extension();
        let mut save = false;
        let mut browse = false;
        let mut close = false;
        let mut open_folder = false;
        egui::Window::new(if is_mesh {
            "Export STL"
        } else if is_project {
            "Save SliceBear project"
        } else {
            "Save G-code to Drive"
        })
        .id(Id::new("save-slice"))
        .collapsible(false)
        .resizable(false)
        .default_width(500.0)
        .order(Order::Foreground)
        .anchor(Align2::CENTER_CENTER, egui::vec2(0.0, 0.0))
        .show(ctx, |ui| {
            ui.label(if is_mesh {
                "Choose where to save the binary STL of this part."
            } else if is_project {
                "Choose where to save all plates, models, paint and settings as a 3MF project."
            } else {
                "Choose where to save the sliced G-code file on your computer."
            });
            ui.add_space(5.0);
            ui.label(RichText::new("Save path").strong());
            ui.horizontal(|ui| {
                ui.add(
                    egui::TextEdit::singleline(&mut prompt.target)
                        .hint_text(format!("part name.{extension}"))
                        .desired_width(400.0),
                );
                if ui.button("Browse...").clicked() {
                    browse = true;
                }
            });
            if let Some(error) = &prompt.error {
                ui.colored_label(Color32::from_rgb(255, 125, 125), error);
            }
            ui.add_space(5.0);
            ui.horizontal(|ui| {
                if ui.button(if is_mesh { "Export" } else { "Save" }).clicked() {
                    save = true;
                }
                if ui.button("Open folder").clicked() {
                    open_folder = true;
                }
                if ui.button("Cancel").clicked() {
                    close = true;
                }
            });
        });
        if save {
            self.save_as(prompt, ctx);
            return;
        }
        if browse {
            let current = PathBuf::from(prompt.target.trim());
            if let Some(parent) = current
                .parent()
                .filter(|parent| !parent.as_os_str().is_empty() && parent.is_dir())
            {
                self.browse_dir = parent.to_path_buf();
            }
            if let Some(name) = current.file_name() {
                self.browse_name = name.to_string_lossy().to_string();
            }
            self.browse_open = true;
        }
        if open_folder {
            if let Some(folder) = Path::new(&prompt.target).parent() {
                if let Err(error) = std::process::Command::new("xdg-open").arg(folder).spawn() {
                    self.set_notice(Notice::Error(format!(
                        "Cannot open {}: {error}",
                        folder.display()
                    )));
                }
            }
        }
        if close {
            self.save_prompt = None;
        } else {
            self.save_prompt = Some(prompt);
        }
    }

    /// The settings that should come back on the next launch.
    fn snapshot_prefs(&self) -> UiPrefs {
        UiPrefs {
            theme: self.theme_mode,
            machine: self.machine_id.clone(),
            material: self.material_id.clone(),
            preset: self.preset.label().to_string(),
            auto_prepare: self.auto_prepare,
            auto_repair: self.auto_repair,
            adaptive: self.adaptive,
            supports: self.supports,
            show_travel: self.show_travel,
            layers_3d: self.layers_3d,
            legend_open: self.legend_open,
            preview_color: self.preview_color.as_key().to_string(),
            active_tab: self.active_tab.as_key().to_string(),
            ui_scale: self.ui_scale,
            brim: self.brim,
            brim_width_mm: self.brim_width_mm,
            check_updates_on_launch: self.check_updates_on_launch,
            spools_tab_enabled: self.spools_tab_enabled,
            benchbear_auto_sync: self.benchbear_auto_sync,
            benchbear_log_jobs: self.benchbear_log_jobs,
            benchbear_sync_job_completion: self.benchbear_sync_job_completion,
            benchbear_url: self.benchbear_url.clone(),
            // Unmodified settings come from the profile again, so an external profile
            // edit stays visible. Only overrides need to survive the restart.
            // `differs` keeps sending them to the slicer; `dirty` would bring back the
            // unsaved marker on every launch, so it is cleared in the saved copy.
            print: self.print_edits.differs.then(|| PrintEdits {
                dirty: false,
                differs: true,
                ..self.print_edits.clone()
            }),
        }
    }

    /// Write the settings after a short pause, so a slider drag causes one write, and
    /// one at exit. A failed write keeps the old file and is retried on the next change.
    fn save_prefs_if_due(&mut self, now: std::time::Instant) {
        let current = self.snapshot_prefs();
        if current != self.seen_prefs {
            self.seen_prefs = current;
            self.prefs_changed_at = Some(now);
            return;
        }
        let Some(since) = self.prefs_changed_at else {
            return;
        };
        if now.duration_since(since) < std::time::Duration::from_millis(600) {
            return;
        }
        save_prefs(&self.seen_prefs);
        self.prefs_changed_at = None;
    }

    fn sync_edits_from_catalog(&mut self) {
        if let Some(catalog) = &self.catalog {
            if let Some(machine) = catalog.machine(&self.machine_id) {
                self.wall_ordering = machine.profile.print.wall_ordering.clone();
                self.perimeter_engine = machine.profile.print.perimeter_engine.clone();
                self.reverse_on_odd_overhangs = machine.profile.print.reverse_on_odd_overhangs;
                self.scarf_seams = machine.profile.seam.enabled;
                self.scarf_length_mm = machine.profile.seam.scarf_length_mm;
                self.scarf_steps = machine.profile.seam.scarf_steps;
                self.seam_position = machine.profile.seam.position.clone();
                self.print_edits =
                    PrintEdits::from_profile(&machine.profile, self.preset, &self.material_id);
                self.printer_edits = PrinterEdits::from_profile(&machine.profile);
            }
            if let Some(material) = catalog.material(&self.material_id) {
                self.filament_edits = FilamentEdits::from_material(material, &self.machine_id);
            }
        }
        if self.active_tab == WorkspaceTab::Calibrate {
            self.load_calibration_profile();
        }
    }

    fn top_tab_bar(&mut self, ctx: &egui::Context) {
        egui::TopBottomPanel::top("workspace-tabs")
            .frame(
                egui::Frame::side_top_panel(&ctx.style())
                    .inner_margin(egui::Margin::symmetric(10, 6)),
            )
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    for tab in WorkspaceTab::ALL {
                        if tab == WorkspaceTab::Spools && !self.spools_tab_enabled {
                            continue;
                        }
                        let dirty = match tab {
                            WorkspaceTab::PrintSettings => self.print_edits.dirty,
                            WorkspaceTab::Filaments => self.filament_edits.dirty,
                            WorkspaceTab::Printers => self.printer_edits.dirty,
                            WorkspaceTab::Plater | WorkspaceTab::Spools | WorkspaceTab::Calibrate | WorkspaceTab::Settings | WorkspaceTab::About => false,
                        };
                        let label = if dirty {
                            format!("{} *", tab.label())
                        } else {
                            tab.label().to_string()
                        };
                        let selected = self.active_tab == tab;
                        let tab_tip = match tab {
                            WorkspaceTab::Plater => "Arrange models on the build plate, slice, preview toolpaths, and send to printer.",
                            WorkspaceTab::PrintSettings => "Edit layer heights, walls, infill, supports, speeds, and overhangs.",
                            WorkspaceTab::Filaments => "Edit temperatures, cooling curves, retraction, and volumetric flow limits.",
                            WorkspaceTab::Spools => "Manage filament spools in stock and sync with BenchBear.",
                            WorkspaceTab::Printers => "Edit machine bounds, firmware, CPAP/duct airflow, and network upload settings.",
                            WorkspaceTab::Calibrate => "Generate calibration towers (Fingerprint, Temp, PA, Flow) and write results to profiles.",
                            WorkspaceTab::Settings => "Configure the Spools tab, BenchBear integration, and local app preferences.",
                            WorkspaceTab::About => "Version information, license, and optional GitHub update checker.",
                        };
                        let tab_palette = UiPalette::from_visuals(ui.visuals());
                        let tab_button = if selected {
                            egui::Button::new(RichText::new(label).strong().color(Color32::WHITE))
                                .fill(tab_palette.primary_fill)
                                .stroke(egui::Stroke::new(1.5_f32, Color32::from_rgb(185, 225, 255)))
                        } else {
                            egui::Button::new(RichText::new(label).strong())
                        };
                        if ui
                            .add(tab_button)
                            .on_hover_text(tab_tip)
                            .clicked()
                        {
                            self.active_tab = tab;
                            if tab == WorkspaceTab::Calibrate {
                                self.load_calibration_profile();
                            }
                        }
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.separator();
                        let version_label = match &self.update_status {
                            about::UpdateStatus::Available(rel) => format!("Update v{}", rel.version),
                            _ => format!("v{}", env!("CARGO_PKG_VERSION")),
                        };
                        let version_btn = egui::Button::new(RichText::new(version_label).small());
                        if ui
                            .add(version_btn)
                            .on_hover_text("Open About & Updates")
                            .clicked()
                        {
                            self.active_tab = WorkspaceTab::About;
                        }
                    });
                });
                self.notice_row(ui);
            });
    }

    /// The one message row, drawn under the tab bar so every tab shows it: the last
    /// notice, a packing error, the undo offer, and imports in flight.
    fn notice_row(&mut self, ui: &mut egui::Ui) {
        let palette = UiPalette::from_visuals(ui.visuals());
        let notice = self.notice.as_ref().map(|notice| match notice {
            Notice::Info(text) => (text.clone(), false),
            Notice::Error(text) => (text.clone(), true),
        });
        let mut dismiss_notice = false;
        let mut undo_clicked = false;
        let mut redo_clicked = false;
        if notice.is_some()
            || self.undo.is_some()
            || self.redo.is_some()
            || self.pending_loads > 0
            || self.pack_error.is_some()
        {
            ui.horizontal_wrapped(|ui| {
                if let Some((text, is_error)) = &notice {
                    let color = if *is_error {
                        palette.error_text
                    } else {
                        palette.ok_text
                    };
                    ui.colored_label(color, text);
                    if ui.small_button("Dismiss").clicked() {
                        dismiss_notice = true;
                    }
                } else if let Some(error) = &self.pack_error {
                    ui.colored_label(palette.error_text, error);
                }
                if self.undo.is_some() && ui.small_button("Undo").clicked() {
                    undo_clicked = true;
                }
                if self.redo.is_some() && ui.small_button("Redo").clicked() {
                    redo_clicked = true;
                }
                if self.pending_loads > 0 {
                    ui.spinner();
                    ui.label(format!("Importing {} file(s)", self.pending_loads));
                }
            });
            ui.separator();
        }
        if dismiss_notice {
            self.notice = None;
        }
        if undo_clicked {
            self.apply_undo();
        }
        if redo_clicked {
            self.apply_redo();
        }
    }

    fn draw_drop_overlay(&self, ctx: &egui::Context) {
        if ctx.input(|input| input.raw.hovered_files.is_empty()) {
            return;
        }
        let painter = ctx.layer_painter(LayerId::new(Order::Foreground, Id::new("drop-overlay")));
        let rect = ctx.screen_rect();
        painter.rect_filled(rect, 0.0, Color32::from_black_alpha(185));
        painter.text(
            rect.center(),
            Align2::CENTER_CENTER,
            "Drop mesh files to import",
            FontId::proportional(30.0),
            Color32::WHITE,
        );
        painter.text(
            rect.center() + egui::vec2(0.0, 34.0),
            Align2::CENTER_CENTER,
            "STL  /  3MF  /  OBJ",
            FontId::proportional(16.0),
            Color32::from_gray(185),
        );
    }
}

impl eframe::App for SliceBearApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.drain_loads();
        self.drain_packs();
        self.drain_slice(ctx);
        self.drain_preview_reload();
        self.drain_dispatch();
        // A send is a background thread. Keep the window open so a close cannot cut
        // the upload in half. The user can close again when the send is done.
        if self.dispatch_rx.is_some() && ctx.input(|input| input.viewport().close_requested()) {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.notice = Some(Notice::Info(
                "Sending to the printer. Wait for the send to finish, then close the app."
                    .to_string(),
            ));
            ctx.request_repaint();
        }
        self.drain_status();
        self.poll_status(ctx);
        self.handle_drop(ctx);
        self.process_shortcuts(ctx);
        self.poll_update_events();
        self.poll_link_fetch();
        if !self.benchbear_boot_checked {
            self.benchbear_boot_checked = true;
            if self.benchbear_auto_sync {
                self.start_benchbear_sync(ctx, true);
            }
        }
        if !self.spools_tab_enabled && self.active_tab == WorkspaceTab::Spools {
            self.active_tab = WorkspaceTab::Plater;
        }
        self.poll_benchbear();
        self.poll_benchbear_job();
        self.step_camera_tween(ctx);
        self.top_tab_bar(ctx);
        self.shortcuts_window(ctx);
        match self.active_tab {
            WorkspaceTab::Plater => {
                let (repack, slice, _, _) = self.side_panel(ctx);
                if repack {
                    self.queue_repack(false);
                }
                if slice {
                    self.request_slice(ctx, false);
                }
                self.start_due_pack();
                self.central_panel(ctx);
            }
            WorkspaceTab::PrintSettings => {
                self.start_due_pack();
                self.print_settings_page(ctx);
            }
            WorkspaceTab::Filaments => {
                self.start_due_pack();
                self.filaments_page(ctx);
            }
            WorkspaceTab::Spools => {
                self.start_due_pack();
                self.spools_page(ctx);
            }
            WorkspaceTab::Printers => {
                self.start_due_pack();
                self.printers_page(ctx);
            }
            WorkspaceTab::Calibrate => {
                self.start_due_pack();
                self.calibrate_page(ctx);
            }
            WorkspaceTab::Settings => {
                self.start_due_pack();
                self.settings_page(ctx);
            }
            WorkspaceTab::About => {
                self.start_due_pack();
                self.about_page(ctx);
            }
        }
        self.draw_output_browser(ctx);
        self.draw_save_window(ctx);
        self.draw_cut_window(ctx);
        self.draw_inventory(ctx);
        self.draw_setup_window(ctx);
        self.draw_wizard_window(ctx);
        self.draw_drop_overlay(ctx);
        if self.pending_loads > 0 || self.packing || self.slicing || self.update_rx.is_some() {
            ctx.request_repaint_after(std::time::Duration::from_millis(50));
        }
        if let Some(due) = self.pack_due {
            ctx.request_repaint_after(due.saturating_duration_since(std::time::Instant::now()));
        }
        self.save_prefs_if_due(std::time::Instant::now());
        if self.prefs_changed_at.is_some() {
            ctx.request_repaint_after(std::time::Duration::from_millis(200));
        }
    }

    fn on_exit(&mut self, gl: Option<&eframe::glow::Context>) {
        save_prefs(&self.snapshot_prefs());
        if let Some(path) = &self.inventory_path {
            let _ = self.inventory.save(path);
        }
        if let (Some(renderer), Some(gl)) = (&self.gl_renderer, gl) {
            renderer.destroy(gl);
        }
        if let (Some(renderer), Some(gl)) = (&self.model_renderer, gl) {
            renderer.destroy(gl);
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ViewPreset {
    Iso,
    Top,
    Front,
    Right,
    Bottom,
    Fit,
    FitSelected,
}

/// Map a camera shortcut to its preset, following PrusaSlicer's number keys.
fn view_preset_for_key(key: egui::Key) -> Option<ViewPreset> {
    match key {
        egui::Key::Num0 => Some(ViewPreset::Iso),
        egui::Key::Num1 => Some(ViewPreset::Top),
        egui::Key::Num3 => Some(ViewPreset::Front),
        egui::Key::Num4 => Some(ViewPreset::Right),
        egui::Key::Num5 => Some(ViewPreset::Bottom),
        egui::Key::F => Some(ViewPreset::Fit),
        egui::Key::Z => Some(ViewPreset::FitSelected),
        _ => None,
    }
}

/// Shortest distance from `point` to the segment from `a` to `b`.
fn distance_to_segment(point: egui::Pos2, a: egui::Pos2, b: egui::Pos2) -> f32 {
    let ab = b - a;
    let length_sq = ab.length_sq();
    if length_sq <= f32::EPSILON {
        return (point - a).length();
    }
    let t = ((point - a).dot(ab) / length_sq).clamp(0.0, 1.0);
    (point - (a + ab * t)).length()
}

fn camera_screen_offset(
    point: [f32; 3],
    center: [f32; 2],
    yaw: f32,
    pitch: f32,
    scale: f32,
) -> egui::Vec2 {
    let d = [point[0] - center[0], point[1] - center[1], point[2]];
    let (sy, cy) = yaw.sin_cos();
    let (sp, cp) = pitch.sin_cos();
    let rx = d[0] * cy - d[1] * sy;
    let ry = d[0] * sy + d[1] * cy;
    let py = ry * cp + d[2] * sp;
    egui::vec2(rx * scale, -py * scale)
}

/// Find the point on the centre ray nearest the scene's middle depth. The screen pan
/// moves the ray; keeping this point fixed makes orbit use that panned target.
fn orbit_focus_from_pan(
    pan: egui::Vec2,
    center: [f32; 2],
    reference_z: f32,
    yaw: f32,
    pitch: f32,
    scale: f32,
) -> Option<[f32; 3]> {
    if !scale.is_finite() || scale <= 0.0 {
        return None;
    }
    let (sy, cy) = yaw.sin_cos();
    let (sp, cp) = pitch.sin_cos();
    let u = [cy, -sy, 0.0];
    let v = [sy * cp, cy * cp, sp];
    let w = [-sy * sp, -cy * sp, cp];
    let p0 = [
        center[0] - pan.x / scale * u[0] + pan.y / scale * v[0],
        center[1] - pan.x / scale * u[1] + pan.y / scale * v[1],
        -pan.x / scale * u[2] + pan.y / scale * v[2],
    ];
    let reference = [center[0], center[1], reference_z];
    let t = (reference[0] - p0[0]) * w[0]
        + (reference[1] - p0[1]) * w[1]
        + (reference[2] - p0[2]) * w[2];
    Some([p0[0] + t * w[0], p0[1] + t * w[1], p0[2] + t * w[2]])
}

fn orbit_pan_for_focus(
    focus: [f32; 3],
    center: [f32; 2],
    yaw: f32,
    pitch: f32,
    scale: f32,
) -> egui::Vec2 {
    -camera_screen_offset(focus, center, yaw, pitch, scale)
}

/// Camera zoom and screen pan that make a bounding box fill the canvas and sit in its
/// centre. A flat view uses the 2D bed transform; the 3D view uses the orbit projection.
fn fit_transform(
    bounds: ([f64; 3], [f64; 3]),
    bed: BedShape,
    flat: bool,
    rect: egui::Rect,
    yaw: f32,
    pitch: f32,
) -> (f32, egui::Vec2) {
    let (bed_x, bed_y, bed_cx, bed_cy) = match bed {
        BedShape::Box {
            width_mm,
            height_mm,
        } => (width_mm, height_mm, width_mm * 0.5, height_mm * 0.5),
        BedShape::Delta { radius_mm } => (radius_mm * 2.0, radius_mm * 2.0, 0.0, 0.0),
    };
    let (min, max) = bounds;
    let span_x = (max[0] - min[0]).max(1.0);
    let span_y = (max[1] - min[1]).max(1.0);
    let span_z = (max[2] - min[2]).max(0.0);
    let span = if flat {
        span_x.max(span_y)
    } else {
        span_x.max(span_y).max(span_z).max(1.0)
    };
    let zoom = ((bed_x.min(bed_y) / span * 0.82) as f32).clamp(0.1, 20.0);

    if rect.width() <= 1.0 || rect.height() <= 1.0 {
        return (zoom, egui::Vec2::ZERO);
    }
    let center_x = (min[0] + max[0]) * 0.5 - bed_cx;
    let center_y = (min[1] + max[1]) * 0.5 - bed_cy;
    if flat {
        let available = rect.shrink(24.0).size();
        let base = ((available.x / bed_x as f32).min(available.y / bed_y as f32)).max(0.01);
        let scale = base * zoom;
        (
            zoom,
            egui::vec2(-(center_x as f32) * scale, center_y as f32 * scale),
        )
    } else {
        // Fit the projected corners, not just the longest axis. A tall or turned
        // part can reach past the canvas even when its axis length looks small.
        let available = rect.shrink(40.0).size();
        let extent = bed_x.max(bed_y) as f32;
        let base = rect.width().min(rect.height()) * 0.68 / extent.max(1.0);
        let (sy, cy) = yaw.sin_cos();
        let (sp, cp) = pitch.sin_cos();
        let mut min_proj = egui::vec2(f32::INFINITY, f32::INFINITY);
        let mut max_proj = egui::vec2(f32::NEG_INFINITY, f32::NEG_INFINITY);
        for x in [min[0], max[0]] {
            for y in [min[1], max[1]] {
                for z in [min[2], max[2]] {
                    let wx = (x - bed_cx) as f32;
                    let wy = (y - bed_cy) as f32;
                    let rx = wx * cy - wy * sy;
                    let ry = wx * sy + wy * cy;
                    let py = ry * cp + z as f32 * sp;
                    min_proj.x = min_proj.x.min(rx);
                    max_proj.x = max_proj.x.max(rx);
                    min_proj.y = min_proj.y.min(py);
                    max_proj.y = max_proj.y.max(py);
                }
            }
        }
        let proj_w = (max_proj.x - min_proj.x).max(1.0);
        let proj_h = (max_proj.y - min_proj.y).max(1.0);
        let fit_scale = (available.x / proj_w).min(available.y / proj_h).max(0.01);
        let zoom = (fit_scale / base).clamp(0.1, 20.0);
        let scale = base * zoom;
        let center_proj = (min_proj + max_proj) * 0.5;
        (
            zoom,
            egui::vec2(-center_proj.x * scale, center_proj.y * scale),
        )
    }
}

fn format_slice_time(seconds: f64) -> String {
    let total = seconds.max(0.0).round() as u64;
    if total >= 60 {
        format!("{} min {} s", total / 60, total % 60)
    } else if total == 0 {
        "less than 1 s".to_string()
    } else {
        format!("{total} s")
    }
}

fn format_bytes(bytes: u64) -> String {
    if bytes >= 1_000_000_000 {
        format!("{:.2} GB", bytes as f64 / 1_000_000_000.0)
    } else if bytes >= 1_000_000 {
        format!("{:.1} MB", bytes as f64 / 1_000_000.0)
    } else if bytes >= 1_000 {
        format!("{:.1} KB", bytes as f64 / 1_000.0)
    } else {
        format!("{bytes} bytes")
    }
}

fn format_filament(millimetres: f64) -> String {
    if millimetres >= 1_000.0 {
        format!("{:.1} m", millimetres / 1_000.0)
    } else {
        format!("{millimetres:.0} mm")
    }
}

fn format_volume(cubic_millimetres: f64) -> String {
    if cubic_millimetres >= 1_000.0 {
        format!("{:.1} cm³", cubic_millimetres / 1_000.0)
    } else {
        format!("{cubic_millimetres:.0} mm³")
    }
}

fn format_travel(millimetres: f64) -> String {
    if millimetres >= 1_000_000.0 {
        format!("{:.2} km", millimetres / 1_000_000.0)
    } else if millimetres >= 1_000.0 {
        format!("{:.2} m", millimetres / 1_000.0)
    } else {
        format!("{millimetres:.0} mm")
    }
}

fn bed_shape(machine: &Machine) -> BedShape {
    match &machine.envelope {
        Envelope::Box(boxed) => BedShape::Box {
            width_mm: boxed.bed_x_mm,
            height_mm: boxed.bed_y_mm,
        },
        Envelope::Delta(delta) => BedShape::Delta {
            radius_mm: delta.bed_radius_mm,
        },
    }
}

fn preset_label(preset: Preset) -> &'static str {
    match preset {
        Preset::Draft => "Fast Draft",
        Preset::Functional => "Functional",
        Preset::Strong => "Strong",
        Preset::Fine => "Fine Detail",
    }
}

#[cfg(test)]
mod tests {
    use super::{
        build_transform_for, camera_screen_offset, copy_slice_to_target,
        cut_loaded_model_with_options, cut_models_at_with_options, cut_options_from_dialog,
        cut_plane_span, fit_transform, format_bytes, format_filament, format_slice_time,
        format_travel, format_volume, from_toml_project_value, network_destination,
        orbit_focus_from_pan, orbit_pan_for_focus, orientation_lines, resolve_machine,
        resolve_material, resolve_save_target, restore_project_geometry, save_mesh_target,
        saved_print_settings, split_loaded_model, split_models_at, status_text, suggested_stl_name,
        toml_project_value, trim_stored_previews, view_preset_for_key, Catalog, LoadedModel, Plate,
        PlateSlice, Preset, PrintEdits, ProjectWorkspace, SavePrompt, SaveSource, UiPrefs,
        UndoAction, ViewPreset, BOTTOM_PITCH, FRONT_PITCH, MAX_STORED_PREVIEWS, PITCH_MAX,
        PITCH_MIN, SIDE_YAW, TOP_PITCH,
    };
    use eframe::egui;
    use slicebear_core::dispatch::PrinterStatus;
    use slicebear_core::placement::Orientation;

    #[test]
    fn a_missing_catalog_keeps_the_saved_choices() {
        assert_eq!(resolve_machine(None, "3dls"), "3dls");
        assert_eq!(resolve_material(None, "petg"), "petg");
        assert_eq!(resolve_machine(None, ""), "bearpole");
        assert_eq!(resolve_material(None, ""), "pla");
    }

    #[test]
    fn a_removed_profile_falls_back_to_the_default() {
        let configs = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../configs");
        let catalog = Catalog::load(&configs).expect("load the reference profiles");
        assert_eq!(resolve_machine(Some(&catalog), "3dls"), "3dls");
        assert_eq!(resolve_material(Some(&catalog), "petg"), "petg");
        assert_eq!(resolve_machine(Some(&catalog), "gone"), "bearpole");
        assert_eq!(resolve_material(Some(&catalog), "gone"), "pla");
    }

    #[test]
    fn saved_print_settings_only_apply_to_their_own_profile() {
        let prefs = UiPrefs {
            machine: "3dls".to_string(),
            material: "petg".to_string(),
            preset: "draft".to_string(),
            print: Some(PrintEdits::default()),
            ..UiPrefs::default()
        };
        assert!(saved_print_settings(&prefs, "3dls", "petg", Preset::Draft).is_some());
        assert!(saved_print_settings(&prefs, "bearpole", "petg", Preset::Draft).is_none());
        assert!(saved_print_settings(&prefs, "3dls", "pla", Preset::Draft).is_none());
        assert!(saved_print_settings(&prefs, "3dls", "petg", Preset::Functional).is_none());
    }

    #[test]
    fn orientation_lines_name_the_support_estimate() {
        let orientation = Orientation {
            matrix: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
            overhang_mm2: 36.0,
            support_mm3: 108.4,
            contact_mm2: 400.0,
            center_of_mass_height_mm: 6.0,
            height_mm: 13.0,
        };
        let (support, detail) = orientation_lines(&orientation);
        assert_eq!(support, "Support estimate 108 mm³");
        assert_eq!(detail, "Overhang 36 mm², contact 400 mm², height 13.0 mm");
    }

    #[test]
    fn status_text_names_the_job_and_progress() {
        let printing = PrinterStatus {
            state: "printing".to_string(),
            job: Some("cube.gcode".to_string()),
            progress: Some(0.42),
        };
        assert_eq!(status_text(&printing), "printing: cube.gcode 42%");
        let ready = PrinterStatus {
            state: "ready".to_string(),
            job: None,
            progress: None,
        };
        assert_eq!(status_text(&ready), "ready: no file");
    }

    #[test]
    fn fitting_a_small_selected_part_is_tighter_than_fitting_the_plate() {
        let bed = crate::preview::BedShape::Box {
            width_mm: 200.0,
            height_mm: 200.0,
        };
        let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0));
        let (plate_zoom, _) = fit_transform(
            ([0.0, 0.0, 0.0], [200.0, 200.0, 20.0]),
            bed,
            false,
            rect,
            0.65,
            0.75,
        );
        let (part_zoom, part_pan) = fit_transform(
            ([90.0, 80.0, 0.0], [110.0, 100.0, 10.0]),
            bed,
            false,
            rect,
            0.65,
            0.75,
        );
        assert!(part_zoom > plate_zoom * 2.0);
        assert!(
            part_pan.length() > 0.0,
            "an off-centre part must be panned into view"
        );
    }

    #[test]
    fn orbit_keeps_a_panned_target_at_the_view_centre() {
        let center = [0.0, 0.0];
        let scale = 4.0;
        let pan = egui::vec2(80.0, -40.0);
        let focus = orbit_focus_from_pan(pan, center, 12.5, 0.65, 0.75, scale)
            .expect("a valid camera has a focus point");
        let before = camera_screen_offset(focus, center, 0.65, 0.75, scale) + pan;
        assert!(
            before.length() < 1e-4,
            "the focus starts at the centre: {before:?}"
        );
        let new_pan = orbit_pan_for_focus(focus, center, 1.1, 0.45, scale);
        let after = camera_screen_offset(focus, center, 1.1, 0.45, scale) + new_pan;
        assert!(
            after.length() < 1e-4,
            "the focus stays at the centre after orbit: {after:?}"
        );
    }

    #[test]
    fn top_and_front_pitch_are_not_reversed() {
        let center = [0.0, 0.0];
        let top = camera_screen_offset([0.0, 0.0, 10.0], center, 0.0, TOP_PITCH, 4.0);
        let front = camera_screen_offset([0.0, 0.0, 10.0], center, 0.0, FRONT_PITCH, 4.0);
        assert!(
            top.y.abs() < 1.0,
            "the top view must not show height as screen height"
        );
        assert!(front.y.abs() > 35.0, "the front view must show height");
    }

    #[test]
    fn camera_keys_map_to_the_expected_presets() {
        assert_eq!(view_preset_for_key(egui::Key::Num0), Some(ViewPreset::Iso));
        assert_eq!(view_preset_for_key(egui::Key::Num1), Some(ViewPreset::Top));
        assert_eq!(
            view_preset_for_key(egui::Key::Num3),
            Some(ViewPreset::Front)
        );
        assert_eq!(
            view_preset_for_key(egui::Key::Num4),
            Some(ViewPreset::Right)
        );
        assert_eq!(
            view_preset_for_key(egui::Key::Num5),
            Some(ViewPreset::Bottom)
        );
        assert_eq!(view_preset_for_key(egui::Key::F), Some(ViewPreset::Fit));
        assert_eq!(
            view_preset_for_key(egui::Key::Z),
            Some(ViewPreset::FitSelected)
        );
        assert_eq!(view_preset_for_key(egui::Key::Num2), None);
    }

    #[test]
    fn camera_presets_stay_inside_the_orbit_clamp() {
        let presets = [TOP_PITCH, FRONT_PITCH, BOTTOM_PITCH];
        assert!(
            presets
                .iter()
                .all(|pitch| (PITCH_MIN..=PITCH_MAX).contains(pitch)),
            "every preset pitch must be reachable by a drag"
        );
        assert!(
            presets[2] > std::f32::consts::FRAC_PI_2,
            "the bottom view looks up from under the plate"
        );
    }

    #[test]
    fn the_side_view_puts_the_y_axis_to_the_right() {
        let centre = [0.0, 0.0];
        let side = camera_screen_offset([0.0, 25.0, 0.0], centre, SIDE_YAW, FRONT_PITCH, 4.0);
        assert!(side.x > 50.0, "+Y must sit right of centre: {side:?}");
        let depth = camera_screen_offset([20.0, 0.0, 0.0], centre, SIDE_YAW, FRONT_PITCH, 4.0);
        assert!(
            depth.x.abs() < 1.0,
            "depth must not move a point sideways: {depth:?}"
        );
    }

    fn test_network(
        protocol: &str,
        host: Option<&str>,
        port: Option<u16>,
        output_dir: Option<&str>,
    ) -> slicebear_core::config::Network {
        slicebear_core::config::Network {
            protocol: protocol.to_string(),
            host: host.map(str::to_string),
            port,
            output_dir: output_dir.map(str::to_string),
            wake_on_upload: false,
            auto_start_print: false,
            power_device: None,
        }
    }

    #[test]
    fn send_destinations_name_the_real_transport_only() {
        assert_eq!(
            network_destination(&test_network(
                "local_export",
                None,
                None,
                Some("/media/usb")
            )),
            Some("Local folder: /media/usb".to_string())
        );
        assert_eq!(
            network_destination(&test_network(
                "moonraker",
                Some("http://bearpole.local"),
                Some(7125),
                None
            )),
            Some("Moonraker at http://bearpole.local, port 7125".to_string())
        );
        assert_eq!(
            network_destination(&test_network(
                "octoprint",
                Some("http://printer.local"),
                None,
                None
            )),
            Some("OctoPrint at http://printer.local".to_string())
        );
        assert_eq!(
            network_destination(&test_network("local_export", None, None, Some("  "))),
            None
        );
        assert_eq!(
            network_destination(&test_network(
                "moonraker",
                Some("bearpole.local"),
                Some(7125),
                None
            )),
            None,
            "an HTTP destination needs an http:// or https:// host"
        );
    }

    #[test]
    fn saving_to_a_new_name_copies_then_removes_the_old_file() {
        let dir =
            std::env::temp_dir().join(format!("slicebear-save-target-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let old = dir.join("old.gcode");
        let target = dir.join("nested/new.gcode");
        std::fs::write(&old, "G28\n").unwrap();

        copy_slice_to_target(&old, &old).unwrap();
        assert!(old.exists(), "keeping the same path must not move the file");
        copy_slice_to_target(&old, &target).unwrap();
        assert!(
            old.exists(),
            "staged file must remain available for sending after Save to Drive"
        );
        assert_eq!(std::fs::read_to_string(&target).unwrap(), "G28\n");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn failed_save_keeps_the_old_file() {
        let dir = std::env::temp_dir().join(format!("slicebear-save-error-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let old = dir.join("old.gcode");
        let blocker = dir.join("not-a-folder");
        std::fs::write(&old, "G28\n").unwrap();
        std::fs::write(&blocker, "blocker").unwrap();

        let error = copy_slice_to_target(&old, &blocker.join("new.gcode")).unwrap_err();
        assert!(!error.is_empty());
        assert!(old.exists(), "a failed save must keep the source file");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn save_target_adds_an_extension_and_uses_the_saved_folder() {
        let prompt = SavePrompt {
            source: SaveSource::Gcode {
                saved: std::path::PathBuf::from("/tmp/slicebear/old.gcode"),
            },
            target: "new part".to_string(),
            error: None,
        };
        assert_eq!(
            resolve_save_target(&prompt).unwrap(),
            std::path::PathBuf::from("/tmp/slicebear/new part.gcode")
        );
        let empty = SavePrompt {
            target: "  ".to_string(),
            ..prompt
        };
        assert!(resolve_save_target(&empty).is_err());
    }

    #[test]
    fn stl_export_target_adds_stl_and_writes_a_manifold_mesh() {
        let mesh = slicebear_core::mesh::Mesh::load(&slicebear_core::paths::test_model()).unwrap();
        let prompt = SavePrompt {
            source: SaveSource::Mesh {
                mesh: mesh.clone(),
                folder: std::path::PathBuf::from("/tmp/slicebear"),
            },
            target: "split part".to_string(),
            error: None,
        };
        let target = resolve_save_target(&prompt).unwrap();
        assert_eq!(
            target,
            std::path::PathBuf::from("/tmp/slicebear/split part.stl")
        );
        let path =
            std::env::temp_dir().join(format!("slicebear-ui-export-{}.stl", std::process::id()));
        save_mesh_target(&mesh, &path).unwrap();
        let reloaded = slicebear_core::mesh::Mesh::load(&path).unwrap();
        std::fs::remove_file(&path).unwrap();
        assert!(reloaded.diagnose().is_manifold());
    }

    #[test]
    fn project_save_prompt_resolves_to_a_3mf_file() {
        let project = slicebear_core::mesh::Project3mf {
            version: slicebear_core::mesh::PROJECT_FORMAT_VERSION,
            machine_id: "3dls".to_string(),
            material_id: "petg".to_string(),
            preset: "strong".to_string(),
            spool_id: None,
            active_plate: 0,
            models: Vec::new(),
            plates: Vec::new(),
            print_settings: None,
            workspace: None,
        };
        let prompt = SavePrompt {
            source: SaveSource::Project {
                project: Box::new(project),
                meshes: Vec::new(),
                folder: std::path::PathBuf::from("/tmp/slicebear"),
            },
            target: "painted plate".to_string(),
            error: None,
        };
        assert!(prompt.is_project());
        assert_eq!(prompt.extension(), "3mf");
        assert_eq!(
            resolve_save_target(&prompt).unwrap(),
            std::path::PathBuf::from("/tmp/slicebear/painted plate.3mf")
        );
    }

    #[test]
    fn project_build_transform_matches_the_ui_part_transform() {
        let raw = slicebear_core::mesh::Mesh::new(cube_tris(10.0, 0.0)).unwrap();
        let mut base_mesh = raw.clone();
        base_mesh.place([40.0, 50.0]);
        let base = slicebear_core::placement::PackedPart {
            name: "part".to_string(),
            mesh: base_mesh,
            footprint_mm: [10.0, 10.0],
            position_mm: [40.0, 50.0],
            orientation: Orientation {
                matrix: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
                overhang_mm2: 0.0,
                support_mm3: 0.0,
                contact_mm2: 10.0,
                center_of_mass_height_mm: 5.0,
                height_mm: 10.0,
            },
        };
        let transform = super::PartTransform {
            offset_mm: [3.0, -2.0],
            rotation_deg: [0.0, 0.0, 90.0],
            scale_xyz: [1.5, 1.0, 1.0],
            mirror: [false, false, false],
            lift_mm: 1.25,
        };
        let matrix = build_transform_for(&raw, &base, &transform).unwrap();
        let expected = super::transformed_part(&base, &transform).unwrap();
        assert_eq!(expected.mesh.triangles.len(), raw.triangles.len());
        for (triangle_index, (raw_triangle, expected_triangle)) in raw
            .triangles
            .iter()
            .zip(&expected.mesh.triangles)
            .enumerate()
        {
            for (vertex, expected_vertex) in raw_triangle.iter().zip(expected_triangle) {
                let world = [
                    vertex[0] * matrix[0]
                        + vertex[1] * matrix[3]
                        + vertex[2] * matrix[6]
                        + matrix[9],
                    vertex[0] * matrix[1]
                        + vertex[1] * matrix[4]
                        + vertex[2] * matrix[7]
                        + matrix[10],
                    vertex[0] * matrix[2]
                        + vertex[1] * matrix[5]
                        + vertex[2] * matrix[8]
                        + matrix[11],
                ];
                for axis in 0..3 {
                    assert!(
                        (world[axis] - expected_vertex[axis]).abs() < 1e-6,
                        "triangle {triangle_index} axis {axis}: {world:?} != {expected_vertex:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn project_workspace_toml_round_trips() {
        let workspace = ProjectWorkspace {
            adaptive: true,
            supports: true,
            brim: true,
            brim_width_mm: 7.5,
            wall_ordering: "inner-outer".to_string(),
            perimeter_engine: "arachne".to_string(),
            reverse_on_odd_overhangs: true,
            scarf_seams: true,
            scarf_length_mm: 12.0,
            scarf_steps: 8,
            seam_position: "back".to_string(),
            auto_repair: false,
            gap_mm: 3.5,
        };
        let value = toml_project_value(&workspace).unwrap();
        let restored: ProjectWorkspace = from_toml_project_value(&value).unwrap();
        assert!(restored.adaptive);
        assert!(restored.supports);
        assert!(restored.brim);
        assert!((restored.brim_width_mm - 7.5).abs() < 1e-9);
        assert_eq!(restored.wall_ordering, "inner-outer");
        assert_eq!(restored.perimeter_engine, "arachne");
        assert!(restored.reverse_on_odd_overhangs);
        assert!(restored.scarf_seams);
        assert!((restored.scarf_length_mm - 12.0).abs() < 1e-9);
        assert_eq!(restored.scarf_steps, 8);
        assert_eq!(restored.seam_position, "back");
        assert!(!restored.auto_repair);
        assert!((restored.gap_mm - 3.5).abs() < 1e-9);
    }

    #[test]
    fn restoring_a_project_rebuilds_plates_paint_and_local_edits() {
        use slicebear_core::mesh::{
            Project3mf, ProjectMarker3mf, ProjectMarker3mfKind, ProjectModel3mf,
            ProjectObjectOverride3mf, ProjectOrientation3mf, ProjectPaint3mf, ProjectPaint3mfKind,
            ProjectPart3mf, ProjectPlate3mf, ProjectTransform3mf, ProjectZRangeModifier3mf,
            PROJECT_FORMAT_VERSION,
        };
        let raw = slicebear_core::mesh::Mesh::new(cube_tris(10.0, 0.0)).unwrap();
        let orientation = ProjectOrientation3mf {
            matrix: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
            overhang_mm2: 0.0,
            support_mm3: 0.0,
            contact_mm2: 10.0,
            center_of_mass_height_mm: 5.0,
            height_mm: 10.0,
        };
        let project = Project3mf {
            version: PROJECT_FORMAT_VERSION,
            machine_id: "3dls".to_string(),
            material_id: "petg".to_string(),
            preset: "strong".to_string(),
            spool_id: Some(42),
            active_plate: 1,
            models: vec![
                ProjectModel3mf {
                    label: Some("painted".to_string()),
                    path: "painted.stl".to_string(),
                    triangles: raw.triangles.len(),
                    paint: vec![ProjectPaint3mf {
                        triangle: 3,
                        kind: ProjectPaint3mfKind::Support,
                    }],
                },
                ProjectModel3mf {
                    label: None,
                    path: "plain.stl".to_string(),
                    triangles: raw.triangles.len(),
                    paint: vec![ProjectPaint3mf {
                        triangle: 4,
                        kind: ProjectPaint3mfKind::SeamBlock,
                    }],
                },
            ],
            plates: vec![
                ProjectPlate3mf {
                    parts: vec![ProjectPart3mf {
                        model: 0,
                        name: "painted part".to_string(),
                        footprint_mm: [15.0, 10.0],
                        position_mm: [40.0, 50.0],
                        orientation: orientation.clone(),
                        transform: ProjectTransform3mf {
                            offset_mm: [3.0, -2.0],
                            rotation_deg: [0.0, 0.0, 90.0],
                            scale_xyz: [1.5, 1.0, 1.0],
                            mirror: [false, false, false],
                            lift_mm: 1.0,
                        },
                        build_transform: super::build_transform_for(
                            &raw,
                            &slicebear_core::placement::PackedPart {
                                name: "painted part".to_string(),
                                mesh: {
                                    let mut mesh = raw.clone();
                                    mesh.place([40.0, 50.0]);
                                    mesh
                                },
                                footprint_mm: [10.0, 10.0],
                                position_mm: [40.0, 50.0],
                                orientation: Orientation {
                                    matrix: orientation.matrix,
                                    overhang_mm2: 0.0,
                                    support_mm3: 0.0,
                                    contact_mm2: 10.0,
                                    center_of_mass_height_mm: 5.0,
                                    height_mm: 10.0,
                                },
                            },
                            &super::PartTransform {
                                offset_mm: [3.0, -2.0],
                                rotation_deg: [0.0, 0.0, 90.0],
                                scale_xyz: [1.5, 1.0, 1.0],
                                mirror: [false, false, false],
                                lift_mm: 1.0,
                            },
                        )
                        .unwrap(),
                    }],
                    markers: vec![ProjectMarker3mf {
                        layer: 2,
                        kind: ProjectMarker3mfKind::Pause,
                    }],
                    object_overrides: vec![ProjectObjectOverride3mf {
                        object: 0,
                        perimeters: Some(4),
                        infill_density: Some(0.3),
                    }],
                    z_range_modifiers: vec![ProjectZRangeModifier3mf {
                        z_min_mm: 0.0,
                        z_max_mm: 0.24,
                        layer_height_mm: Some(0.12),
                        perimeters: None,
                        infill_density: None,
                    }],
                },
                ProjectPlate3mf {
                    parts: vec![ProjectPart3mf {
                        model: 1,
                        name: "plain part".to_string(),
                        footprint_mm: [10.0, 10.0],
                        position_mm: [120.0, 60.0],
                        orientation: orientation.clone(),
                        transform: ProjectTransform3mf {
                            offset_mm: [0.0, 0.0],
                            rotation_deg: [0.0, 0.0, 0.0],
                            scale_xyz: [1.0, 1.0, 1.0],
                            mirror: [false, false, false],
                            lift_mm: 0.0,
                        },
                        build_transform: [
                            1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0,
                        ],
                    }],
                    markers: Vec::new(),
                    object_overrides: Vec::new(),
                    z_range_modifiers: Vec::new(),
                },
            ],
            print_settings: None,
            workspace: None,
        };
        let (models, plates) = restore_project_geometry(
            std::path::Path::new("workspace.3mf"),
            &project,
            &[raw.clone(), raw.clone()],
        )
        .unwrap();
        assert_eq!(models.len(), 2);
        assert_eq!(models[0].name(), "painted");
        assert_eq!(models[0].paint[3], Some(super::PaintKind::Support));
        assert!(models[0].paint.iter().enumerate().all(|(index, kind)| {
            if index == 3 {
                *kind == Some(super::PaintKind::Support)
            } else {
                kind.is_none()
            }
        }));
        assert_eq!(models[1].paint[4], Some(super::PaintKind::SeamBlock));
        assert_eq!(plates.len(), 2);
        assert_eq!(plates[0].models, vec![0]);
        assert_eq!(plates[1].models, vec![1]);
        assert_eq!(plates[0].base[0].name, "painted part");
        assert_eq!(plates[0].base[0].position_mm, [40.0, 50.0]);
        let (min, max) = plates[0].base[0].mesh.bounds();
        assert!((min[0] - 35.0).abs() < 1e-9);
        assert!((max[0] - 45.0).abs() < 1e-9);
        assert!((min[1] - 45.0).abs() < 1e-9);
        assert!((max[1] - 55.0).abs() < 1e-9);
        assert!((min[2]).abs() < 1e-9);
        assert!((max[2] - 10.0).abs() < 1e-9);
        assert_eq!(plates[0].transforms[0].offset_mm, [3.0, -2.0]);
        assert_eq!(plates[0].transforms[0].rotation_deg, [0.0, 0.0, 90.0]);
        assert_eq!(plates[0].transforms[0].lift_mm, 1.0);
        assert_eq!(plates[0].markers.len(), 1);
        assert_eq!(plates[0].markers[0].layer, 2);
        assert_eq!(plates[0].object_overrides[&0].perimeters, Some(4));
        assert_eq!(plates[0].z_range_modifiers.len(), 1);
        assert_eq!(plates[0].z_range_modifiers[0].layer_height_mm, Some(0.12));
    }

    #[test]
    fn stl_export_name_uses_a_clean_split_label() {
        let mesh = slicebear_core::mesh::Mesh::new(cube_tris(10.0, 0.0)).unwrap();
        let mut model = test_loaded_model(mesh);
        model.label = Some("multi.stl (1/2)".to_string());
        assert_eq!(suggested_stl_name(&model), "multi_stl_1_2.stl");
        model.label = None;
        assert_eq!(suggested_stl_name(&model), "multi.stl");
    }

    #[test]
    fn object_override_normalizes_and_drops_empty_values() {
        let empty = super::ObjectOverride {
            object: 3,
            ..super::ObjectOverride::default()
        };
        assert!(super::normalize_object_override(2, empty).is_none());
        let filled = super::ObjectOverride {
            object: 9,
            perimeters: Some(2),
            infill_density: None,
        };
        let normalized = super::normalize_object_override(4, filled).unwrap();
        assert_eq!(normalized.object, 4);
        assert_eq!(normalized.perimeters, Some(2));
        assert_eq!(normalized.infill_density, None);
        let density_only = super::ObjectOverride {
            object: 0,
            perimeters: None,
            infill_density: Some(0.35),
        };
        assert_eq!(
            super::normalize_object_override(5, density_only)
                .unwrap()
                .infill_density,
            Some(0.35)
        );
    }

    #[test]
    fn move_cursor_steps_clamps_and_resets_when_the_layer_changes() {
        assert_eq!(super::clamp_move_cursor(7, 0), 0);
        assert_eq!(super::clamp_move_cursor(7, 4), 3);
        assert_eq!(super::step_move_cursor(0, 4, -1), 0);
        assert_eq!(super::step_move_cursor(0, 4, 1), 1);
        assert_eq!(super::step_move_cursor(3, 4, 1), 3);
        assert_eq!(super::step_move_cursor(2, 0, 1), 0);

        let mut scrub_layer = 0;
        let mut move_index = 2;
        super::sync_move_cursor(0, &mut scrub_layer, &mut move_index, 5);
        assert_eq!(move_index, 2, "same layer keeps the selected move");
        super::sync_move_cursor(1, &mut scrub_layer, &mut move_index, 4);
        assert_eq!(scrub_layer, 1);
        assert_eq!(move_index, 0, "a new layer starts at move zero");
        move_index = 9;
        super::sync_move_cursor(1, &mut scrub_layer, &mut move_index, 4);
        assert_eq!(move_index, 3, "the cursor stays in range");
        super::sync_move_cursor(1, &mut scrub_layer, &mut move_index, 0);
        assert_eq!(move_index, 0);
    }

    #[test]
    fn stored_previews_drop_the_plates_seen_longest_ago() {
        fn plate_with_preview(used_at: u64) -> Plate {
            Plate {
                models: Vec::new(),
                base: Vec::new(),
                transforms: Vec::new(),
                markers: Vec::new(),
                object_overrides: super::BTreeMap::new(),
                z_range_modifiers: Vec::new(),
                slice: PlateSlice {
                    preview: Some(crate::preview::ToolpathPreview::default()),
                    used_at,
                    ..PlateSlice::default()
                },
            }
        }
        let mut plates = vec![
            plate_with_preview(1),
            plate_with_preview(2),
            plate_with_preview(3),
            plate_with_preview(4),
            plate_with_preview(5),
        ];
        trim_stored_previews(&mut plates, 4);
        assert!(
            plates[4].slice.preview.is_some(),
            "the active plate keeps its preview"
        );
        let kept: Vec<usize> = (0..plates.len())
            .filter(|index| *index != 4 && plates[*index].slice.preview.is_some())
            .collect();
        assert_eq!(kept, vec![2, 3], "only the newest hidden previews stay");
        assert_eq!(MAX_STORED_PREVIEWS, 2);
    }

    #[test]
    fn layer_marker_helpers_sort_deduplicate_and_remove() {
        let mut markers = Vec::new();
        assert!(super::add_layer_marker(
            &mut markers,
            4,
            super::LayerMarkerKind::FilamentChange
        ));
        assert!(super::add_layer_marker(
            &mut markers,
            1,
            super::LayerMarkerKind::Pause
        ));
        assert!(!super::add_layer_marker(
            &mut markers,
            1,
            super::LayerMarkerKind::Pause
        ));
        assert_eq!(
            markers,
            vec![
                super::LayerMarker {
                    layer: 1,
                    kind: super::LayerMarkerKind::Pause,
                },
                super::LayerMarker {
                    layer: 4,
                    kind: super::LayerMarkerKind::FilamentChange,
                },
            ]
        );
        assert!((super::layer_marker_fraction(1, 4) - 0.25).abs() < 1e-6);
        assert_eq!(super::layer_marker_fraction(9, 4), 1.0);
        assert_eq!(super::layer_marker_fraction(1, 0), 0.0);
        assert!(super::remove_layer_marker(
            &mut markers,
            super::LayerMarker {
                layer: 1,
                kind: super::LayerMarkerKind::Pause,
            }
        ));
        assert_eq!(markers.len(), 1);
    }

    #[test]
    fn formats_a_slice_summary_in_readable_units() {
        assert_eq!(format_slice_time(75.2), "1 min 15 s");
        assert_eq!(format_slice_time(9.0), "9 s");
        assert_eq!(format_bytes(28_838_915), "28.8 MB");
        assert_eq!(format_filament(269_608.8), "269.6 m");
        assert_eq!(format_volume(68_300.0), "68.3 cm³");
        assert_eq!(format_volume(500.0), "500 mm³");
        assert_eq!(format_travel(5_466_974.4), "5.47 km");
        assert_eq!(format_travel(1_500.0), "1.50 m");
    }

    #[test]
    fn fitting_a_long_part_keeps_every_projected_corner_on_screen() {
        let bed = crate::preview::BedShape::Delta { radius_mm: 130.0 };
        let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(900.0, 620.0));
        let bounds = ([-26.6, -81.35, 0.0], [26.6, 81.35, 58.0]);
        let (zoom, pan) = fit_transform(bounds, bed, false, rect, 0.65, 0.75);
        let base = rect.width().min(rect.height()) * 0.68 / 260.0;
        let scale = base * zoom;
        for x in [bounds.0[0], bounds.1[0]] {
            for y in [bounds.0[1], bounds.1[1]] {
                for z in [bounds.0[2], bounds.1[2]] {
                    // Use the live camera so the fit and the paint can never disagree.
                    let screen = rect.center()
                        + camera_screen_offset(
                            [x as f32, y as f32, z as f32],
                            [0.0, 0.0],
                            0.65,
                            0.75,
                            scale,
                        )
                        + pan;
                    assert!(
                        rect.shrink(1.0).contains(screen),
                        "corner {screen:?} leaves the canvas {rect:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn camera_tween_uses_shortest_yaw_path_and_finishes() {
        let tween = super::CameraTween {
            start_time: 10.0,
            duration_s: 0.14,
            from_yaw: std::f32::consts::PI - 0.1,
            from_pitch: 0.75,
            from_zoom: 1.0,
            from_pan: egui::Vec2::ZERO,
            to_yaw: -std::f32::consts::PI + 0.1,
            to_pitch: 0.02,
            to_zoom: 1.5,
            to_pan: egui::vec2(20.0, -10.0),
        };
        let ((mid_yaw, mid_pitch, mid_zoom, _), done_mid) = tween.sample(10.07);
        assert!(!done_mid);
        // Wraps across +-PI (+0.2 rad total delta) with cubic ease-out (0.875 at t=0.5).
        let expected_mid_yaw = (std::f32::consts::PI - 0.1) + 0.2 * 0.875;
        assert!((mid_yaw - expected_mid_yaw).abs() < 1e-4);
        assert!(mid_pitch < 0.75 && mid_pitch > 0.02);
        assert!(mid_zoom > 1.0 && mid_zoom < 1.5);

        let ((end_yaw, end_pitch, end_zoom, end_pan), done_end) = tween.sample(10.20);
        assert!(done_end);
        assert!((end_yaw - (std::f32::consts::PI + 0.1)).abs() < 1e-4);
        assert!((end_pitch - 0.02).abs() < 1e-5);
        assert!((end_zoom - 1.5).abs() < 1e-5);
        assert_eq!(end_pan, egui::vec2(20.0, -10.0));
    }

    #[test]
    fn paint_target_maps_support_and_seam_modes() {
        assert_eq!(super::paint_target(super::PaintMode::Off), None);
        assert_eq!(
            super::paint_target(super::PaintMode::Support),
            Some(Some(slicebear_core::PaintKind::Support))
        );
        assert_eq!(
            super::paint_target(super::PaintMode::Block),
            Some(Some(slicebear_core::PaintKind::Block))
        );
        assert_eq!(
            super::paint_target(super::PaintMode::SeamPrefer),
            Some(Some(slicebear_core::PaintKind::SeamPrefer))
        );
        assert_eq!(
            super::paint_target(super::PaintMode::SeamBlock),
            Some(Some(slicebear_core::PaintKind::SeamBlock))
        );
        assert_eq!(super::paint_target(super::PaintMode::Erase), Some(None));
    }

    fn cube_tris(size: f64, x_offset: f64) -> Vec<[[f64; 3]; 3]> {
        let p = [
            [x_offset, 0.0, 0.0],
            [x_offset + size, 0.0, 0.0],
            [x_offset + size, size, 0.0],
            [x_offset, size, 0.0],
            [x_offset, 0.0, size],
            [x_offset + size, 0.0, size],
            [x_offset + size, size, size],
            [x_offset, size, size],
        ];
        let quads = [
            [0usize, 3, 2, 1],
            [4, 5, 6, 7],
            [0, 1, 5, 4],
            [1, 2, 6, 5],
            [2, 3, 7, 6],
            [3, 0, 4, 7],
        ];
        let mut tris = Vec::new();
        for quad in quads {
            tris.push([p[quad[0]], p[quad[1]], p[quad[2]]]);
            tris.push([p[quad[0]], p[quad[2]], p[quad[3]]]);
        }
        tris
    }

    fn two_shell_tris() -> Vec<[[f64; 3]; 3]> {
        let mut tris = cube_tris(10.0, 0.0);
        tris.extend(cube_tris(15.0, 40.0));
        tris
    }

    fn test_loaded_model(mesh: slicebear_core::mesh::Mesh) -> LoadedModel {
        let diagnostics = mesh.diagnose();
        let paint = vec![None; mesh.triangles.len()];
        LoadedModel {
            path: std::path::PathBuf::from("/tmp/multi.stl"),
            label: None,
            mesh,
            paint,
            diagnostics,
            repair_report: None,
        }
    }

    #[test]
    fn cut_plane_span_is_normalized_and_rejects_zero_normal() {
        let mesh = slicebear_core::mesh::Mesh::new(cube_tris(20.0, 0.0)).unwrap();
        let (min, max) = cut_plane_span(&mesh, [0.0, 0.0, 2.0]).unwrap();
        assert!((min - 0.0).abs() < 1e-6);
        assert!((max - 20.0).abs() < 1e-6);
        assert!(cut_plane_span(&mesh, [0.0, 0.0, 0.0]).is_none());
    }

    #[test]
    fn cut_loaded_model_makes_two_manifold_halves_seated_at_zero() {
        let mesh = slicebear_core::mesh::Mesh::new(cube_tris(20.0, 0.0)).unwrap();
        let model = test_loaded_model(mesh);
        let pieces = cut_loaded_model_with_options(
            &model,
            &super::CutPlane::z(10.0).unwrap(),
            &super::CutOptions::default(),
        )
        .unwrap();
        assert_eq!(pieces.len(), 2);
        assert_eq!(pieces[0].name(), "multi.stl (1/2)");
        assert_eq!(pieces[1].name(), "multi.stl (2/2)");
        for piece in &pieces {
            assert!(piece.diagnostics.is_manifold(), "{:?}", piece.diagnostics);
            assert_eq!(piece.diagnostics.components, 1);
            let (min, max) = piece.mesh.bounds();
            assert!(min[2].abs() < 1e-6, "half must sit at z=0: {}", min[2]);
            assert!((max[2] - 10.0).abs() < 1e-6, "half height {}", max[2]);
            assert_eq!(piece.paint.len(), piece.mesh.triangles.len());
            assert!(piece.paint.iter().all(Option::is_none));
            assert!(piece.repair_report.is_none());
        }
    }

    #[test]
    fn cut_models_at_replaces_one_part_and_undo_restores_it() {
        let mesh = slicebear_core::mesh::Mesh::new(cube_tris(20.0, 0.0)).unwrap();
        let original = test_loaded_model(mesh);
        let tris = original.mesh.triangles.clone();
        let mut models = vec![original];
        let action = cut_models_at_with_options(
            &mut models,
            0,
            &super::CutPlane::z(10.0).unwrap(),
            &super::CutOptions::default(),
        )
        .expect("a cube cuts into two halves");
        assert_eq!(models.len(), 2);
        assert!(matches!(
            action,
            UndoAction::Cut {
                index: 0,
                pieces: 2,
                ..
            }
        ));
        let (message, redo) = action.restore(&mut models);
        assert_eq!(message, "Restored the uncut part");
        assert_eq!(models.len(), 1);
        assert_eq!(models[0].mesh.triangles, tris);
        assert_eq!(models[0].name(), "multi.stl");

        let (message, undo) = redo
            .expect("the cut undo can redo")
            .apply(&mut models)
            .expect("the cut redo applies");
        assert_eq!(message, "Cut the part again");
        assert_eq!(models.len(), 2);
        assert_eq!(models[0].name(), "multi.stl (1/2)");
        assert_eq!(models[1].name(), "multi.stl (2/2)");

        let (message, _) = undo.restore(&mut models);
        assert_eq!(message, "Restored the uncut part");
        assert_eq!(models.len(), 1);
        assert_eq!(models[0].mesh.triangles, tris);
    }

    #[test]
    fn cut_models_at_rejects_a_plane_outside_the_part_without_changes() {
        let mesh = slicebear_core::mesh::Mesh::new(cube_tris(20.0, 0.0)).unwrap();
        let original = test_loaded_model(mesh);
        let tris = original.mesh.triangles.clone();
        let mut models = vec![original];
        let error = cut_models_at_with_options(
            &mut models,
            0,
            &super::CutPlane::z(30.0).unwrap(),
            &super::CutOptions::default(),
        )
        .err()
        .expect("a plane above the cube must fail");
        assert!(error.contains("does not pass through"), "{error}");
        assert_eq!(models.len(), 1);
        assert_eq!(models[0].mesh.triangles, tris);
        assert_eq!(models[0].name(), "multi.stl");
    }

    #[test]
    fn cut_loaded_model_with_dowel_sockets_adds_blind_pockets() {
        let mesh = slicebear_core::mesh::Mesh::new(cube_tris(20.0, 0.0)).unwrap();
        let model = test_loaded_model(mesh);
        let plane = super::CutPlane::z(10.0).unwrap();
        let plain =
            cut_loaded_model_with_options(&model, &plane, &super::CutOptions::default()).unwrap();
        let options = super::CutOptions {
            dowel_sockets: Some(super::DowelSockets {
                count: 2,
                diameter_mm: 4.0,
                depth_mm: 6.0,
            }),
        };
        let socketed = cut_loaded_model_with_options(&model, &plane, &options).unwrap();
        assert_eq!(socketed.len(), 2);
        for (plain_piece, socket_piece) in plain.iter().zip(&socketed) {
            assert!(
                socket_piece.diagnostics.is_manifold(),
                "{:?}",
                socket_piece.diagnostics
            );
            assert_eq!(socket_piece.diagnostics.components, 1);
            let (min, max) = socket_piece.mesh.bounds();
            assert!(min[2].abs() < 1e-6);
            assert!((max[2] - 10.0).abs() < 1e-6);
            assert!(socket_piece.mesh.triangles.len() > plain_piece.mesh.triangles.len());
        }
    }

    #[test]
    fn cut_options_from_dialog_maps_socket_controls() {
        let mut dialog = super::CutDialog {
            model_index: 0,
            normal: [0.0, 0.0, 1.0],
            distance: 10.0,
            dowel_sockets: false,
            socket_count: 2,
            socket_diameter_mm: 4.0,
            socket_depth_mm: 6.0,
            error: None,
        };
        assert!(cut_options_from_dialog(&dialog).dowel_sockets.is_none());
        dialog.dowel_sockets = true;
        dialog.socket_count = 3;
        dialog.socket_diameter_mm = 3.5;
        dialog.socket_depth_mm = 5.0;
        let sockets = cut_options_from_dialog(&dialog)
            .dowel_sockets
            .expect("checked sockets produce options");
        assert_eq!(sockets.count, 3);
        assert!((sockets.diameter_mm - 3.5).abs() < 1e-9);
        assert!((sockets.depth_mm - 5.0).abs() < 1e-9);
    }

    #[test]
    fn cut_loaded_model_reports_no_room_for_dowel_sockets() {
        let mesh = slicebear_core::mesh::Mesh::new(cube_tris(6.0, 0.0)).unwrap();
        let model = test_loaded_model(mesh);
        let options = super::CutOptions {
            dowel_sockets: Some(super::DowelSockets::default()),
        };
        let error =
            cut_loaded_model_with_options(&model, &super::CutPlane::z(3.0).unwrap(), &options)
                .err()
                .expect("a 6 mm cube has no room for 4 mm sockets");
        assert!(error.contains("no room for 2 dowel sockets"), "{error}");
    }

    #[test]
    fn split_loaded_model_keeps_geometry_and_paint() {
        let tris = two_shell_tris();
        let mesh = slicebear_core::mesh::Mesh::new(tris.clone()).unwrap();
        let mut model = test_loaded_model(mesh);
        model.paint[0] = Some(slicebear_core::PaintKind::Support);
        model.paint[7] = Some(slicebear_core::PaintKind::Block);
        model.paint[15] = Some(slicebear_core::PaintKind::Support);
        let pieces = split_loaded_model(&model);
        assert_eq!(pieces.len(), 2);
        assert_eq!(pieces[0].name(), "multi.stl (1/2)");
        assert_eq!(pieces[1].name(), "multi.stl (2/2)");
        let combined: Vec<_> = pieces
            .iter()
            .flat_map(|piece| piece.mesh.triangles.clone())
            .collect();
        assert_eq!(combined, tris);
        let combined_paint: Vec<_> = pieces
            .iter()
            .flat_map(|piece| piece.paint.clone())
            .collect();
        assert_eq!(combined_paint, model.paint);
        assert_eq!(pieces[0].paint[0], Some(slicebear_core::PaintKind::Support));
        assert_eq!(pieces[0].paint[7], Some(slicebear_core::PaintKind::Block));
        assert_eq!(pieces[1].paint[3], Some(slicebear_core::PaintKind::Support));
        assert!(pieces
            .iter()
            .all(|piece| piece.paint.len() == piece.mesh.triangles.len()));
        assert!(pieces
            .iter()
            .all(|piece| piece.diagnostics.components == 1 && piece.diagnostics.is_manifold()));
        assert!(pieces.iter().all(|piece| piece.repair_report.is_none()));
    }

    #[test]
    fn split_models_replaces_one_part_and_undo_restores_it() {
        let tris = two_shell_tris();
        let mesh = slicebear_core::mesh::Mesh::new(tris.clone()).unwrap();
        let original = test_loaded_model(mesh);
        let mut models = vec![original];
        let (count, action) = split_models_at(&mut models, 0).expect("two shells split");
        assert_eq!(count, 2);
        assert_eq!(models.len(), 2);
        assert!(matches!(
            action,
            UndoAction::Split {
                index: 0,
                pieces: 2,
                ..
            }
        ));
        let (message, redo) = action.restore(&mut models);
        assert_eq!(message, "Restored the unsplit part");
        let redo = redo.expect("the split undo can redo");
        assert_eq!(models.len(), 1);
        assert_eq!(models[0].mesh.triangles, tris);
        assert_eq!(models[0].name(), "multi.stl");

        let (message, undo) = redo.apply(&mut models).expect("the split redo applies");
        assert_eq!(message, "Split the part again");
        assert_eq!(models.len(), 2);
        assert_eq!(models[0].name(), "multi.stl (1/2)");
        assert_eq!(models[1].name(), "multi.stl (2/2)");

        let (message, _) = undo.restore(&mut models);
        assert_eq!(message, "Restored the unsplit part");
        assert_eq!(models.len(), 1);
        assert_eq!(models[0].mesh.triangles, tris);
    }

    #[test]
    fn model_undo_and_redo_round_trip_remove_and_clear() {
        let mesh = slicebear_core::mesh::Mesh::new(cube_tris(10.0, 0.0)).unwrap();
        let original = test_loaded_model(mesh);
        let tris = original.mesh.triangles.clone();
        let mut models = vec![original];

        let removed = models.remove(0);
        let undo = UndoAction::Remove {
            index: 0,
            model: Box::new(removed),
        };
        let (message, redo) = undo.restore(&mut models);
        assert_eq!(message, "Restored the removed part");
        assert_eq!(models.len(), 1);
        assert_eq!(models[0].mesh.triangles, tris);
        let (message, undo) = redo
            .expect("remove redo")
            .apply(&mut models)
            .expect("remove redo applies");
        assert_eq!(message, "Removed the part again");
        assert!(models.is_empty());
        assert!(matches!(undo, UndoAction::Remove { index: 0, .. }));

        let (message, _) = undo.restore(&mut models);
        assert_eq!(message, "Restored the removed part");
        assert_eq!(models.len(), 1);

        let cleared = std::mem::take(&mut models);
        let undo = UndoAction::Clear { models: cleared };
        let (message, redo) = undo.restore(&mut models);
        assert_eq!(message, "Restored the cleared plate");
        assert_eq!(models.len(), 1);
        let (message, undo) = redo
            .expect("clear redo")
            .apply(&mut models)
            .expect("clear redo applies");
        assert_eq!(message, "Cleared the plate again");
        assert!(models.is_empty());
        assert!(matches!(undo, UndoAction::Clear { .. }));

        let (message, _) = undo.restore(&mut models);
        assert_eq!(message, "Restored the cleared plate");
        assert_eq!(models.len(), 1);
        assert_eq!(models[0].mesh.triangles, tris);
    }

    #[test]
    fn measure_snap_prefers_vertex_then_edge_then_face() {
        let triangle = [[0.0, 0.0, 0.0], [20.0, 0.0, 0.0], [0.0, 20.0, 0.0]];
        let origin = egui::pos2(100.0, 100.0);
        let project = |point: [f64; 3]| {
            egui::pos2(
                origin.x + point[0] as f32 * 10.0,
                origin.y - point[1] as f32 * 10.0,
            )
        };
        let vertex = super::snap_measure_triangle(
            &triangle,
            [5.0, 5.0, 0.0],
            project([0.0, 0.0, 0.0]) + egui::vec2(3.0, 4.0),
            project,
        );
        assert_eq!(vertex.snap, super::MeasureSnap::Vertex);
        assert_eq!(vertex.point, [0.0, 0.0, 0.0]);

        let edge = super::snap_measure_triangle(
            &triangle,
            [5.0, 5.0, 0.0],
            project([10.0, 0.0, 0.0]) + egui::vec2(0.0, -1.0),
            project,
        );
        assert_eq!(edge.snap, super::MeasureSnap::Edge);
        assert!((edge.point[0] - 10.0).abs() < 1e-9);
        assert!(edge.point[1].abs() < 1e-9);
        assert!(edge.point[2].abs() < 1e-9);

        let face = super::snap_measure_triangle(
            &triangle,
            [5.0, 3.0, 0.0],
            egui::pos2(origin.x + 50.0, origin.y - 30.0),
            project,
        );
        assert_eq!(face.snap, super::MeasureSnap::Face);
        assert_eq!(face.point, [5.0, 3.0, 0.0]);
    }

    #[test]
    fn measure_cube_corners_under_orbit_and_zoom_show_20_mm() {
        let tris = cube_tris(20.0, 0.0);
        let triangle = &tris[1];
        let rect = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(800.0, 600.0));
        let centre = [10.0_f32, 10.0_f32];
        let yaw = 0.65_f32;
        let pitch = 0.75_f32;
        let zoom = 1.35_f32;
        let scale = rect.width().min(rect.height()) / 200.0 * zoom;
        let project = |point: [f64; 3]| {
            rect.center()
                + camera_screen_offset(
                    [point[0] as f32, point[1] as f32, point[2] as f32],
                    centre,
                    yaw,
                    pitch,
                    scale,
                )
        };
        let start = super::snap_measure_triangle(
            triangle,
            [5.0, 4.0, 0.0],
            project([0.0, 0.0, 0.0]) + egui::vec2(2.0, -2.0),
            project,
        );
        let end = super::snap_measure_triangle(
            triangle,
            [12.0, 6.0, 0.0],
            project([20.0, 0.0, 0.0]) + egui::vec2(-2.0, 2.0),
            project,
        );
        assert_eq!(start.snap, super::MeasureSnap::Vertex);
        assert_eq!(end.snap, super::MeasureSnap::Vertex);
        assert_eq!(start.point, [0.0, 0.0, 0.0]);
        assert_eq!(end.point, [20.0, 0.0, 0.0]);
        assert_eq!(
            super::measure_distance_text(start.point, end.point),
            "20.00 mm"
        );
        let delta = super::measure_delta(start.point, end.point);
        assert_eq!(
            super::format_measure_axes(delta),
            "dx 20.00  dy 0.00  dz 0.00 mm"
        );
    }

    #[test]
    fn split_models_ignores_a_single_shell() {
        let mesh = slicebear_core::mesh::Mesh::new(cube_tris(10.0, 0.0)).unwrap();
        let mut models = vec![test_loaded_model(mesh)];
        assert!(split_models_at(&mut models, 0).is_none());
        assert_eq!(models.len(), 1);
        assert_eq!(models[0].name(), "multi.stl");
    }
}
