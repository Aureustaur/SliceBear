//! Native eframe/egui application shell. All heavy work (mesh import, packing and
//! slicing) runs off the render thread; the UI only paints the latest state.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender};

use eframe::egui::{self, Align2, Color32, FontId, Id, LayerId, Order, RichText, Sense};
use slicebear_core::calibration::{self, CalibrationKind, CalibrationParams};
use slicebear_core::config::Firmware;
use slicebear_core::machine::Envelope;
use slicebear_core::mesh::Mesh;
use slicebear_core::placement::{
    merge_parts, pack_parts, Orientation, PackedPart, DEFAULT_PART_GAP_MM,
};
use slicebear_core::{
    config, dispatch, slice_plate, DispatchReport, Machine, Overrides, Preset, SliceReport,
    SliceRequest,
};

use crate::pages::{
    infill_pattern_label, sanitize_profile_id, save_filament_edits, save_print_edits_to_machine,
    save_printer_edits, section_card, FilamentEdits, PrintEdits, PrinterEdits, Stage5Settings,
    WorkspaceTab,
};
use crate::preview::{draw_bed, BedShape, PreviewColor, ToolpathPreview};
use crate::theme::{color_swatch, load_theme_mode, save_theme_mode, ThemeMode, UiPalette};
use crate::transform::{
    bed_drag_delta, clamp_footprint_center, compose, face_normal, matrix_to_euler, ortho_ray,
    ray_hits_box, ray_hits_triangle, rotation_from_to, rotation_matrix, transformed_part,
    PartTransform,
};

/// What a left-drag on a part does.
#[derive(Clone, Copy, PartialEq, Eq)]
enum TransformMode {
    Move,
    Rotate,
    Scale,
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

struct LoadedModel {
    path: PathBuf,
    mesh: Mesh,
}

impl LoadedModel {
    fn name(&self) -> String {
        self.path
            .file_name()
            .map(|name| name.to_string_lossy().to_string())
            .unwrap_or_else(|| self.path.display().to_string())
    }
}

type LoadMessage = Result<LoadedModel, String>;
type SliceMessage = Result<(SliceReport, ToolpathPreview), String>;
type PackMessage = (u64, Result<Vec<PackedPart>, String>);
type DispatchMessage = Result<DispatchReport, String>;

enum UndoAction {
    Remove {
        index: usize,
        model: LoadedModel,
    },
    Clear {
        models: Vec<LoadedModel>,
        selected: Option<usize>,
    },
}

struct SavePrompt {
    saved: PathBuf,
    target: String,
    error: Option<String>,
}

fn resolve_save_target(prompt: &SavePrompt) -> Result<PathBuf, String> {
    let text = prompt.target.trim();
    if text.is_empty() {
        return Err("Type a file name".to_string());
    }
    let mut target = PathBuf::from(text);
    if target.extension().is_none() {
        target.set_extension("gcode");
    }
    if target.is_relative() {
        if let Some(folder) = prompt.saved.parent() {
            target = folder.join(target);
        }
    }
    if target.file_name().is_none() {
        return Err("Choose a file name".to_string());
    }
    Ok(target)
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

/// Copy the saved slice to a new path and remove the old path. The old file stays in
/// place when the copy fails, so a failed rename cannot lose the slice.
fn prepare_saved_target(saved: &Path, target: &Path) -> Result<(), String> {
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
    let _ = std::fs::remove_file(saved);
    Ok(())
}

#[derive(Clone)]
enum Notice {
    Info(String),
    Error(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CalibrationUiKind {
    Temp,
    Pa,
    Flow,
}

#[derive(Debug, Clone)]
struct CalibrationState {
    kind: CalibrationUiKind,
    marlin: bool,
    start: f64,
    end: f64,
    step: f64,
    step_height_mm: f64,
    nozzle_temp_c: f64,
    bed_temp_c: f64,
    layer_height_mm: f64,
    line_width_mm: f64,
    output_path: String,
    status: Option<String>,
}

impl Default for CalibrationState {
    fn default() -> Self {
        let home = std::env::var("HOME").unwrap_or_else(|_| ".".to_string());
        Self {
            kind: CalibrationUiKind::Temp,
            marlin: false,
            start: 220.0,
            end: 190.0,
            step: 5.0,
            step_height_mm: 5.0,
            nozzle_temp_c: 210.0,
            bed_temp_c: 60.0,
            layer_height_mm: 0.2,
            line_width_mm: 0.45,
            output_path: format!("{home}/slicebear-calibration.gcode"),
            status: None,
        }
    }
}

pub struct SliceBearApp {
    config_dir: PathBuf,
    catalog: Option<Catalog>,
    catalog_error: Option<String>,
    machine_id: String,
    material_id: String,
    preset: Preset,
    auto_prepare: bool,
    adaptive: bool,
    supports: bool,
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
    /// World point kept under the canvas centre while an orbit drag is active.
    orbit_focus: Option<[f32; 3]>,
    view_rect: egui::Rect,
    logo: Option<egui::TextureHandle>,
    gap_mm: f64,
    output: String,
    output_auto: bool,
    add_path: String,
    models: Vec<LoadedModel>,
    selected: Option<usize>,
    packed: Vec<PackedPart>,
    /// The packer's output before the user's transforms are baked in.
    packed_base: Vec<PackedPart>,
    transforms: Vec<PartTransform>,
    transform_mode: TransformMode,
    transform_undo: Vec<Vec<PartTransform>>,
    transform_redo: Vec<Vec<PartTransform>>,
    drag_part: Option<usize>,
    /// Ring axis chosen at the start of a rotate drag.
    rotate_axis: usize,
    rotate_snap: bool,
    /// The next click in the viewport places the picked face on the bed.
    pending_face: bool,
    pack_error: Option<String>,
    preview: Option<ToolpathPreview>,
    preview_generation: u64,
    gl_renderer: Option<crate::gl_view::ToolpathGlRenderer>,
    report: Option<SliceReport>,
    layer: usize,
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
    calibration_open: bool,
    calibration: CalibrationState,
    save_prompt: Option<SavePrompt>,
    dispatch_rx: Option<Receiver<DispatchMessage>>,
    dispatch_saved: Option<PathBuf>,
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
    print_edits: PrintEdits,
    filament_edits: FilamentEdits,
    printer_edits: PrinterEdits,
    undo: Option<UndoAction>,
    focus_add_path: bool,
    notice: Option<Notice>,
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
        let machine_id = catalog
            .as_ref()
            .and_then(|catalog| {
                catalog
                    .machines
                    .iter()
                    .find(|choice| choice.id == "bearpole")
                    .or_else(|| catalog.machines.first())
            })
            .map(|choice| choice.id.clone())
            .unwrap_or_else(|| "bearpole".to_string());
        let material_id = catalog
            .as_ref()
            .and_then(|catalog| {
                catalog
                    .materials
                    .iter()
                    .find(|choice| choice.id == "pla")
                    .or_else(|| catalog.materials.first())
            })
            .map(|choice| choice.id.clone())
            .unwrap_or_else(|| "pla".to_string());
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
        let output = std::env::current_dir()
            .unwrap_or_else(|_| PathBuf::from("."))
            .join("slicebear-output.gcode")
            .display()
            .to_string();
        let (load_tx, load_rx) = mpsc::channel();
        let (pack_tx, pack_rx) = mpsc::channel();
        let theme_mode = load_theme_mode();
        theme_mode.apply(&cc.egui_ctx);
        let print_edits = catalog
            .as_ref()
            .and_then(|cat| cat.machine(&machine_id))
            .map(|m| PrintEdits::from_profile(&m.profile, Preset::Functional, &material_id))
            .unwrap_or_default();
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
        let mut app = Self {
            config_dir,
            catalog,
            catalog_error,
            machine_id,
            material_id,
            preset: Preset::Functional,
            auto_prepare: true,
            adaptive: false,
            supports: false,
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
            orbit_focus: None,
            view_rect: egui::Rect::NOTHING,
            logo,
            gap_mm: DEFAULT_PART_GAP_MM,
            output,
            output_auto: true,
            add_path: String::new(),
            models: Vec::new(),
            selected: None,
            packed: Vec::new(),
            packed_base: Vec::new(),
            transforms: Vec::new(),
            transform_mode: TransformMode::Move,
            transform_undo: Vec::new(),
            transform_redo: Vec::new(),
            drag_part: None,
            rotate_axis: 2,
            rotate_snap: true,
            pending_face: false,
            pack_error: None,
            preview: None,
            preview_generation: 0,
            gl_renderer: cc
                .gl
                .as_deref()
                .and_then(crate::gl_view::ToolpathGlRenderer::new),
            report: None,
            layer: 0,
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
            calibration_open: false,
            calibration: CalibrationState::default(),
            save_prompt: None,
            dispatch_rx: None,
            dispatch_saved: None,
            printer_status: None,
            printer_error: None,
            status_rx: None,
            status_poll_at: None,
            browse_open: false,
            browse_dir: std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")),
            browse_name: "slicebear-output.gcode".to_string(),
            settings_stale: false,
            settings_version: 0,
            slice_settings_version: 0,
            show_layers: false,
            layers_3d: true,
            show_travel: true,
            preview_color: PreviewColor::Role,
            legend_open: true,
            active_tab: WorkspaceTab::Plater,
            theme_mode,
            print_edits,
            filament_edits,
            printer_edits,
            undo: None,
            focus_add_path: false,
            notice: None,
        };
        if !open_paths.is_empty() {
            app.add_files(open_paths, &cc.egui_ctx);
        }
        app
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

    /// Zoom so the loaded part, or the sliced toolpath, fills most of the canvas.
    fn fit_view(&mut self, bed: BedShape) {
        self.orbit_focus = None;
        let layers_visible = self.show_layers && self.preview.is_some();
        let bounds = if let Some(preview) = self.preview.as_ref().filter(|_| layers_visible) {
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
        };
        let Some(bounds) = bounds else {
            return;
        };
        let flat = layers_visible && !self.layers_3d;
        let (zoom, pan) = fit_transform(
            bounds,
            bed,
            flat,
            self.view_rect,
            self.view_yaw,
            self.view_pitch,
        );
        self.view_zoom = zoom;
        self.view_pan = pan;
        self.orbit_focus = None;
    }

    /// Zoom and centre the model selected in the Models list.
    fn fit_selected(&mut self, bed: BedShape) {
        self.orbit_focus = None;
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
        self.view_zoom = zoom;
        self.view_pan = pan;
    }

    fn reset_view(&mut self, bed: BedShape) {
        self.view_yaw = 0.65;
        self.view_pitch = 0.75;
        self.view_zoom = 1.0;
        self.view_pan = egui::Vec2::ZERO;
        self.orbit_focus = None;
        self.fit_view(bed);
    }

    /// Jump to a named camera direction and fit the scene.
    fn set_view(&mut self, bed: BedShape, yaw: f32, pitch: f32) {
        self.view_yaw = yaw;
        self.view_pitch = pitch.clamp(PITCH_MIN, PITCH_MAX);
        self.orbit_focus = None;
        self.fit_view(bed);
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
        for preset in pressed {
            match preset {
                ViewPreset::Iso => self.reset_view(bed),
                ViewPreset::Top => self.set_view(bed, 0.0, TOP_PITCH),
                ViewPreset::Front => self.set_view(bed, 0.0, FRONT_PITCH),
                ViewPreset::Right => self.set_view(bed, SIDE_YAW, FRONT_PITCH),
                ViewPreset::Bottom => self.set_view(bed, 0.0, BOTTOM_PITCH),
                ViewPreset::Fit => self.fit_view(bed),
                ViewPreset::FitSelected => self.fit_selected(bed),
            }
        }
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
        if let Some(problem) = problem {
            self.set_notice(Notice::Error(problem));
        }
        if self
            .selected
            .is_some_and(|index| index >= self.packed.len())
        {
            self.selected = self.packed.len().checked_sub(1);
        }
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
        match transformed_part(&base, &transform) {
            Ok(part) => {
                if let Some(slot) = self.packed.get_mut(index) {
                    *slot = part;
                }
            }
            Err(error) => self.set_notice(Notice::Error(error)),
        }
    }

    /// Numeric X/Y/Z, rotation and scale fields for the selected part. Returns true
    /// when a value changed and the meshes were re-baked.
    fn transform_inputs(&mut self, ui: &mut egui::Ui, index: usize) -> bool {
        if index >= self.transforms.len() || index >= self.packed_base.len() {
            return false;
        }
        let base = self.packed_base[index].position_mm;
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
        ui.add_space(4.0);
        ui.label(RichText::new("Transform").strong());
        let mut position = [
            base[0] + current.offset_mm[0],
            base[1] + current.offset_mm[1],
        ];
        for (axis, label) in ["X (mm)", "Y (mm)"].into_iter().enumerate() {
            let response = ui.horizontal(|ui| {
                ui.label(label);
                ui.add(
                    egui::DragValue::new(&mut position[axis])
                        .speed(0.5)
                        .fixed_decimals(1),
                )
            });
            if response.inner.changed() {
                next.offset_mm[axis] = position[axis] - base[axis];
                changed = true;
            }
        }
        let lift = ui.horizontal(|ui| {
            ui.label("Z (mm)");
            ui.add(
                egui::DragValue::new(&mut next.lift_mm)
                    .speed(0.5)
                    .fixed_decimals(1)
                    .range(0.0..=300.0),
            )
        });
        changed |= lift.inner.changed();
        let labels = ["Rotate X (°)", "Rotate Y (°)", "Rotate Z (°)"];
        for (value, label) in next.rotation_deg.iter_mut().zip(labels) {
            let response = ui.horizontal(|ui| {
                ui.label(label);
                ui.add(egui::DragValue::new(value).speed(1.0).range(-360.0..=360.0))
            });
            changed |= response.inner.changed();
        }
        let mut percent = next.scale * 100.0;
        let scale = ui.horizontal(|ui| {
            ui.label("Scale (%)");
            ui.add(
                egui::DragValue::new(&mut percent)
                    .speed(1.0)
                    .range(10.0..=1000.0),
            )
        });
        if scale.inner.changed() {
            next.scale = percent / 100.0;
            changed = true;
        }
        if changed {
            self.snapshot_transforms();
            self.transforms[index] = next;
            self.apply_transform(index);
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
        if self.preview.is_some() {
            self.preview = None;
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

    /// Nearest part along the view ray, if any.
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
        best.map(|(index, _)| index)
    }

    /// Normal and plane offset of the nearest face under the pointer, used by Place on face.
    fn pick_face_plane_at(
        &self,
        index: usize,
        pointer: egui::Pos2,
        rect: egui::Rect,
        bed: BedShape,
    ) -> Option<([f64; 3], f64)> {
        let part = self.packed.get(index)?;
        let (origin, direction) = self.pick_ray(pointer, rect, bed)?;
        let mut best: Option<(f64, [f64; 3], f64)> = None;
        for triangle in &part.mesh.triangles {
            let Some(t) = ray_hits_triangle(origin, direction, triangle) else {
                continue;
            };
            if best.is_none_or(|(nearest, _, _)| t > nearest) {
                if let Some(normal) = face_normal(triangle) {
                    let dist = normal[0] * triangle[0][0]
                        + normal[1] * triangle[0][1]
                        + normal[2] * triangle[0][2];
                    best = Some((t, normal, dist));
                }
            }
        }
        best.map(|(_, normal, dist)| (normal, dist))
    }

    /// Normal of the nearest face under the pointer, used by Place on face.
    fn pick_face_at(
        &self,
        index: usize,
        pointer: egui::Pos2,
        rect: egui::Rect,
        bed: BedShape,
    ) -> Option<[f64; 3]> {
        self.pick_face_plane_at(index, pointer, rect, bed)
            .map(|(normal, _)| normal)
    }

    /// Keep a drag inside the printable area.
    fn clamp_offset(&self, bed: BedShape, index: usize, offset: [f64; 2]) -> [f64; 2] {
        let Some(base) = self.packed_base.get(index) else {
            return offset;
        };
        let footprint = self
            .packed
            .get(index)
            .map_or([0.0, 0.0], |part| part.footprint_mm);
        let half = [footprint[0] * 0.5, footprint[1] * 0.5];
        let target = [
            base.position_mm[0] + offset[0],
            base.position_mm[1] + offset[1],
        ];
        let clamped = clamp_footprint_center(target, half, bed);
        [
            clamped[0] - base.position_mm[0],
            clamped[1] - base.position_mm[1],
        ]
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
        let Some(selected) = self.selected else {
            self.set_notice(Notice::Info("Select a part first".to_string()));
            return;
        };
        let index = self
            .pick_part_at(pointer, rect, bed)
            .unwrap_or(selected)
            .min(self.packed.len().saturating_sub(1));
        self.selected = Some(index);
        let Some(normal) = self.pick_face_at(index, pointer, rect, bed) else {
            self.set_notice(Notice::Error(
                "Click a face of a part to place it on the bed".to_string(),
            ));
            return;
        };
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

    fn begin_part_drag(
        &mut self,
        index: usize,
        pointer: Option<egui::Pos2>,
        rect: egui::Rect,
        bed: BedShape,
    ) {
        self.snapshot_transforms();
        self.drag_part = Some(index);
        if self.transform_mode == TransformMode::Rotate {
            self.rotate_axis = self.nearest_ring_axis(index, pointer, rect, bed);
            self.rotate_snap = pointer.is_some_and(|pointer| {
                self.ring_distance(index, self.rotate_axis, pointer, rect, bed) < 30.0
            });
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
        let (radius, centre) = match self.packed.get(index) {
            Some(part) => (
                (part.footprint_mm[0].max(part.footprint_mm[1]) as f32 * 0.55).max(8.0),
                [
                    part.position_mm[0] as f32,
                    part.position_mm[1] as f32,
                    part.footprint_mm[0].min(part.footprint_mm[1]) as f32 * 0.25,
                ],
            ),
            None => (10.0, [0.0, 0.0, 0.0]),
        };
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

    fn drag_transform(&mut self, index: usize, delta: egui::Vec2, rect: egui::Rect, bed: BedShape) {
        let Some(transform) = self.transforms.get(index).copied() else {
            return;
        };
        let mut next = transform;
        let (_, extent) = Self::bed_center_extent(bed);
        let scale = (rect.width().min(rect.height()) * 0.68 / extent.max(1.0)) * self.view_zoom;
        match self.transform_mode {
            TransformMode::Move => {
                if let Some(world) = bed_drag_delta(delta, self.view_yaw, self.view_pitch, scale) {
                    let offset = [
                        transform.offset_mm[0] + world[0],
                        transform.offset_mm[1] + world[1],
                    ];
                    next.offset_mm = self.clamp_offset(bed, index, offset);
                }
            }
            TransformMode::Rotate => {
                let axis = self.rotate_axis.min(2);
                let raw = transform.rotation_deg[axis] + delta.x as f64 * 0.6;
                next.rotation_deg[axis] = if self.rotate_snap {
                    (raw / 15.0).round() * 15.0
                } else {
                    raw
                };
            }
            TransformMode::Scale => {
                let factor = (1.0 + delta.y as f64 * 0.01).clamp(0.9, 1.1);
                next.scale = (transform.scale * factor).clamp(0.1, 10.0);
            }
        }
        if let Some(slot) = self.transforms.get_mut(index) {
            *slot = next;
        }
        self.apply_transform(index);
    }

    /// Draw the move/rotate/scale handles of the selected part.
    fn draw_transform_gizmo(&self, painter: &egui::Painter, rect: egui::Rect, bed: BedShape) {
        let Some(index) = self.selected else {
            return;
        };
        let Some(part) = self.packed.get(index) else {
            return;
        };
        let centre = [
            part.position_mm[0] as f32,
            part.position_mm[1] as f32,
            (part.footprint_mm[0].min(part.footprint_mm[1]) as f32 * 0.25).max(0.5),
        ];
        let radius = (part.footprint_mm[0].max(part.footprint_mm[1]) as f32 * 0.55).max(8.0);
        let origin = self.view_point(bed, rect, centre);
        painter.circle_filled(origin, 3.0, Color32::WHITE);
        match self.transform_mode {
            TransformMode::Move | TransformMode::Scale => {
                let axes = [
                    ([radius * 1.4, 0.0, 0.0], Color32::from_rgb(232, 96, 96)),
                    ([0.0, radius * 1.4, 0.0], Color32::from_rgb(104, 200, 120)),
                    ([0.0, 0.0, radius * 0.8], Color32::from_rgb(104, 152, 240)),
                ];
                for (offset, colour) in axes {
                    let tip = self.view_point(
                        bed,
                        rect,
                        [
                            centre[0] + offset[0],
                            centre[1] + offset[1],
                            centre[2] + offset[2],
                        ],
                    );
                    painter.line_segment([origin, tip], egui::Stroke::new(2.0_f32, colour));
                    if self.transform_mode == TransformMode::Scale {
                        painter.rect_filled(
                            egui::Rect::from_center_size(tip, egui::vec2(7.0, 7.0)),
                            0.0,
                            colour,
                        );
                    } else {
                        painter.circle_filled(tip, 3.0, colour);
                    }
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
                    let width: f32 = if axis == self.rotate_axis { 2.5 } else { 1.2 };
                    painter.add(egui::Shape::closed_line(
                        points,
                        egui::Stroke::new(width, colour),
                    ));
                }
            }
        }
    }

    /// Keyboard editing: M move, R rotate, S scale, A auto-arrange, Shift+F place
    /// on face, and Ctrl+Z / Ctrl+Y for the transform history.
    fn apply_part_keys(&mut self, ui: &egui::Ui) {
        let (mode, arrange, face, undo, redo) = ui.input(|input| {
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
            self.set_notice(Notice::Info(
                "Click a face to place it on the bed".to_string(),
            ));
        }
        if undo && !self.undo_transform() {
            self.set_notice(Notice::Info("Nothing to undo".to_string()));
        }
        if redo && !self.redo_transform() {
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
        self.show_layers = false;
        self.settings_stale = false;
        self.layer = 0;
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
                pack_parts(models, &machine, gap, auto_prepare).map_err(|error| error.to_string());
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
                        Ok(parts) => {
                            self.packed_base = parts;
                            self.transforms
                                .resize(self.packed_base.len(), PartTransform::default());
                            self.rebuild_packed();
                            self.pack_error = None;
                            let fit = self.pack_fit;
                            self.pack_fit = false;
                            if fit {
                                self.fit_view(self.bed());
                            }
                        }
                        Err(error) => {
                            self.packed.clear();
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

    fn apply_undo(&mut self) {
        let Some(action) = self.undo.take() else {
            return;
        };
        match action {
            UndoAction::Remove { index, model } => {
                let index = index.min(self.models.len());
                self.selected = Some(index);
                self.models.insert(index, model);
                self.set_notice(Notice::Info("Restored the removed part".to_string()));
            }
            UndoAction::Clear { models, selected } => {
                self.models = models;
                self.selected = selected.filter(|index| *index < self.models.len());
                self.set_notice(Notice::Info("Restored the cleared plate".to_string()));
            }
        }
        self.refresh_auto_output();
        self.queue_repack(true);
    }

    fn reload_catalog(&mut self) {
        match Catalog::load(&self.config_dir) {
            Ok(catalog) => {
                if !catalog
                    .machines
                    .iter()
                    .any(|choice| choice.id == self.machine_id)
                {
                    self.machine_id = catalog
                        .machines
                        .first()
                        .map(|choice| choice.id.clone())
                        .unwrap_or_default();
                }
                if !catalog
                    .materials
                    .iter()
                    .any(|choice| choice.id == self.material_id)
                {
                    self.material_id = catalog
                        .materials
                        .first()
                        .map(|choice| choice.id.clone())
                        .unwrap_or_default();
                }
                self.catalog = Some(catalog);
                self.catalog_error = None;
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
            std::thread::spawn(move || {
                let result = Mesh::load(&path)
                    .map(|mesh| LoadedModel { path, mesh })
                    .map_err(|error| error.to_string());
                let _ = tx.send(result);
                ctx.request_repaint();
            });
        }
        if accepted > 0 {
            self.set_notice(Notice::Info(format!(
                "Loading {accepted} mesh{}...",
                if accepted == 1 { "" } else { "es" }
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
        let mut changed = false;
        loop {
            match self.load_rx.try_recv() {
                Ok(Ok(model)) => {
                    self.pending_loads = self.pending_loads.saturating_sub(1);
                    self.set_notice(Notice::Info(format!("Loaded {}", model.name())));
                    self.models.push(model);
                    self.selected = Some(self.models.len() - 1);
                    changed = true;
                }
                Ok(Err(error)) => {
                    self.pending_loads = self.pending_loads.saturating_sub(1);
                    self.set_notice(Notice::Error(error));
                }
                Err(mpsc::TryRecvError::Empty) => break,
                Err(mpsc::TryRecvError::Disconnected) => break,
            }
        }
        if changed {
            self.undo = None;
            self.refresh_auto_output();
            self.queue_repack(true);
        }
    }

    fn auto_output_path(&self) -> Option<PathBuf> {
        let model = self.models.first()?;
        let stem = model.path.file_stem()?.to_string_lossy();
        let mut clean = String::with_capacity(stem.len());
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
        let clean = clean.trim().trim_matches('.');
        let clean = if clean.is_empty() { "slicebear" } else { clean };
        let folder = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
        Some(folder.join(format!("{clean}.gcode")))
    }

    fn refresh_auto_output(&mut self) {
        if !self.output_auto {
            return;
        }
        if let Some(path) = self.auto_output_path() {
            self.output = path.display().to_string();
            if let Some(name) = path.file_name() {
                self.browse_name = name.to_string_lossy().to_string();
            }
        }
    }

    fn last_sliced_path(&self) -> Option<PathBuf> {
        self.report.as_ref().map(|report| report.output.clone())
    }

    fn has_fresh_slice(&self) -> bool {
        self.report.is_some() && self.preview.is_some() && !self.settings_stale && !self.slicing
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
            self.set_notice(Notice::Error("Slice a plate before exporting".to_string()));
            return;
        };
        let target = self
            .slice_target()
            .unwrap_or_else(|| saved.clone())
            .display()
            .to_string();
        self.save_prompt = Some(SavePrompt {
            saved,
            target,
            error: None,
        });
    }

    fn slice_target(&self) -> Option<PathBuf> {
        let text = self.output.trim();
        if text.is_empty() {
            return None;
        }
        let path = PathBuf::from(text);
        path.file_name().is_some().then_some(path)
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
        if self.output_auto {
            self.refresh_auto_output();
        }
        let Some(output) = self.slice_target() else {
            self.set_notice(Notice::Error(
                "Choose a save name before slicing".to_string(),
            ));
            return;
        };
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
        if self.models.is_empty() {
            self.set_notice(Notice::Error("Add a model before slicing".to_string()));
            return;
        }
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
        let request = SliceRequest {
            model: self.models[0].path.clone(),
            config_dir: self.config_dir.clone(),
            machine_id: self.machine_id.clone(),
            material_id: self.material_id.clone(),
            preset: self.preset,
            output: temporary.clone(),
            overrides: Overrides {
                layer_height_mm: self
                    .print_edits
                    .dirty
                    .then_some(self.print_edits.layer_height_mm),
                perimeters: self
                    .print_edits
                    .dirty
                    .then_some(self.print_edits.perimeters),
                infill_density: self
                    .print_edits
                    .dirty
                    .then_some((self.print_edits.infill_density_pct / 100.0).clamp(0.0, 1.0)),
                infill_pattern: self
                    .print_edits
                    .dirty
                    .then_some(self.print_edits.infill_pattern),
                adaptive: self.adaptive,
                overhang_cooling: self.print_edits.overhang_cooling,
                supports: self.supports,
                wall_ordering: Some(self.wall_ordering.clone()),
                perimeter_engine: Some(self.perimeter_engine.clone()),
                reverse_on_odd_overhangs: Some(self.reverse_on_odd_overhangs),
                scarf_seams: Some(self.scarf_seams),
                scarf_length_mm: Some(self.scarf_length_mm),
                scarf_steps: Some(self.scarf_steps),
                seam_position: Some(self.seam_position.clone()),
            },
            dispatch: false,
        };
        let name = if self.packed.len() == 1 {
            self.models[0].name()
        } else {
            format!("{} parts", self.packed.len())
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
            let result = slice_plate(&request, &parts, name)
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
            self.save_prompt
                .as_ref()
                .is_some_and(|prompt| prompt.saved == *saved)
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
                // Ask for the printer state at once so the panel shows the new job.
                self.printer_status = None;
                self.printer_error = None;
                self.status_poll_at = Some(std::time::Instant::now());
                // Replace an earlier send error so a successful retry is visible.
                self.notice = Some(Notice::Info(message));
            }
            Ok(Err(error)) => {
                self.dispatch_rx = None;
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
                        self.set_notice(Notice::Info(format!(
                            "Wrote {} ({} layers, {} in {})",
                            target.display(),
                            report.layers,
                            format_bytes(report.output_bytes),
                            elapsed
                        )));
                        self.output = target.display().to_string();
                        if let Some(name) = target.file_name() {
                            self.browse_name = name.to_string_lossy().to_string();
                        }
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
        let mut slice_and_send = false;
        let mut export_gcode = false;
        let mut clear = false;
        let mut reload = false;
        let mut reset_view = false;
        let mut remove_part = None;
        let mut transform_inputs = false;
        let mut send_slice = false;
        let mut refresh_status = false;
        let destination = self.printer_destination();
        egui::SidePanel::left("controls")
            .resizable(true)
            .default_width(340.0)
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
                        ui.separator();
                        ui.add_space(6.0);
                        if self.slicing {
                            if self.send_after_slice {
                                ui.label(
                                    RichText::new("Will send to printer when finished")
                                        .small()
                                        .color(Color32::from_rgb(245, 175, 95)),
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
                                        .color(Color32::from_gray(155)),
                                    );
                                }
                            });
                        } else if self.has_fresh_slice() {
                            if let Some(report) = &self.report {
                                ui.label(
                                    RichText::new(format!(
                                        "{} layers  |  {}  |  {}",
                                        report.layers,
                                        format_filament(report.stats.filament_mm),
                                        format_bytes(report.output_bytes),
                                    ))
                                    .small()
                                    .color(Color32::from_gray(165)),
                                );
                            }
                            let sending = self.dispatch_rx.is_some();
                            let export_fill = Color32::from_rgb(38, 128, 224);
                            let send_fill = Color32::from_rgb(218, 108, 32);
                            if let Some(dest) = &destination {
                                let spacing = ui.spacing().item_spacing.x;
                                let half = ((ui.available_width() - spacing) * 0.5).max(80.0);
                                ui.horizontal(|ui| {
                                    if ui
                                        .add(
                                            egui::Button::new(
                                                RichText::new("Export G-code...")
                                                    .strong()
                                                    .color(Color32::WHITE),
                                            )
                                            .fill(export_fill)
                                            .min_size(egui::vec2(half, 36.0)),
                                        )
                                        .on_hover_text("Save or rename the sliced G-code file")
                                        .clicked()
                                    {
                                        export_gcode = true;
                                    }
                                    let send_label = if sending {
                                        "Sending..."
                                    } else {
                                        "Send to printer"
                                    };
                                    if ui
                                        .add_enabled(
                                            !sending,
                                            egui::Button::new(
                                                RichText::new(send_label)
                                                    .strong()
                                                    .color(Color32::WHITE),
                                            )
                                            .fill(send_fill)
                                            .min_size(egui::vec2(half, 36.0)),
                                        )
                                        .on_hover_text(format!(
                                            "Send sliced G-code to {dest} (Ctrl+Shift+Enter)"
                                        ))
                                        .clicked()
                                    {
                                        send_slice = true;
                                    }
                                });
                            } else if ui
                                .add(
                                    egui::Button::new(
                                        RichText::new("Export G-code...")
                                            .strong()
                                            .color(Color32::WHITE),
                                    )
                                    .fill(export_fill)
                                    .min_size(egui::vec2(ui.available_width(), 36.0)),
                                )
                                .on_hover_text("Save or rename the sliced G-code file")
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
                            } else {
                                "Slice now"
                            };
                            let slice_fill = if can_slice {
                                Color32::from_rgb(38, 128, 224)
                            } else {
                                Color32::from_gray(52)
                            };
                            let send_enabled = can_slice && self.dispatch_rx.is_none();
                            let send_fill = if send_enabled {
                                Color32::from_rgb(218, 108, 32)
                            } else {
                                Color32::from_gray(52)
                            };
                            if let Some(dest) = &destination {
                                let spacing = ui.spacing().item_spacing.x;
                                let half = ((ui.available_width() - spacing) * 0.5).max(80.0);
                                ui.horizontal(|ui| {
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
                                            .min_size(egui::vec2(half, 36.0)),
                                        )
                                        .on_hover_text("Slice the plate and preview layers (Ctrl+Enter)")
                                        .clicked()
                                    {
                                        slice = true;
                                    }
                                    if ui
                                        .add_enabled(
                                            send_enabled,
                                            egui::Button::new(
                                                RichText::new("Slice & Send")
                                                    .strong()
                                                    .color(if send_enabled {
                                                        Color32::WHITE
                                                    } else {
                                                        Color32::from_gray(145)
                                                    }),
                                            )
                                            .fill(send_fill)
                                            .min_size(egui::vec2(half, 36.0)),
                                        )
                                        .on_hover_text(format!(
                                            "Slice the plate and send to {dest} (Ctrl+Shift+Enter)"
                                        ))
                                        .clicked()
                                    {
                                        slice_and_send = true;
                                    }
                                });
                            } else if ui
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
                if let Some(logo) = &self.logo {
                    let width = ui.available_width().min(300.0);
                    let size = egui::vec2(width, width / crate::branding::LOGO_ASPECT);
                    ui.add(
                        egui::Image::new(egui::load::SizedTexture::new(logo.id(), size))
                            .fit_to_exact_size(size),
                    );
                } else {
                    ui.heading(RichText::new("SliceBear").size(28.0).strong());
                }
                ui.label(
                    RichText::new("Native desktop slicer  |  deterministic G-code").small().color(Color32::from_gray(150)),
                );
                ui.add_space(10.0);
                ui.separator();
                ui.add_space(8.0);
                egui::ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                let mut machine_changed = false;
                let mut material_changed = false;
                if let Some(catalog) = &self.catalog {
                    ui.label(RichText::new("Machine").strong());
                    egui::ComboBox::from_id_salt("machine-select")
                        .width(ui.available_width() - 8.0)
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
                        });
                    ui.add_space(6.0);
                    ui.label(RichText::new("Material").strong());
                    let previous_material = self.material_id.clone();
                    egui::ComboBox::from_id_salt("material-select")
                        .width(ui.available_width() - 8.0)
                        .selected_text(catalog.material_name(&self.material_id))
                        .show_ui(ui, |ui| {
                            for choice in &catalog.materials {
                                ui.selectable_value(&mut self.material_id, choice.id.clone(), &choice.name);
                            }
                        });
                    material_changed = self.material_id != previous_material;
                } else if let Some(error) = &self.catalog_error {
                    let palette = UiPalette::from_visuals(ui.visuals());
                    ui.colored_label(palette.error_text, error);
                }
                if machine_changed {
                    reset_view = true;
                    self.sync_edits_from_catalog();
                }
                if material_changed {
                    self.sync_edits_from_catalog();
                    self.mark_settings_stale();
                }

                ui.add_space(6.0);
                ui.label(RichText::new("Preset").strong());
                let previous_preset = self.preset;
                egui::ComboBox::from_id_salt("preset-select")
                    .width(ui.available_width() - 8.0)
                    .selected_text(preset_label(self.preset))
                    .show_ui(ui, |ui| {
                        for preset in Preset::ALL {
                            ui.selectable_value(&mut self.preset, preset, preset_label(preset));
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
                if ui
                    .checkbox(&mut self.auto_prepare, "Smart Auto-Prepare")
                    .on_hover_text("Auto-orient each part, then pack the plate")
                    .changed()
                {
                    repack = true;
                    self.pack_fit = true;
                }
                if ui
                    .checkbox(&mut self.adaptive, "Adaptive layer height")
                    .changed()
                {
                    self.print_edits.dirty = true;
                    self.mark_settings_stale();
                }
                if ui.checkbox(&mut self.supports, "Tree supports").changed() {
                    self.print_edits.dirty = true;
                    self.mark_settings_stale();
                }
                if ui
                    .add(
                        egui::Slider::new(&mut self.print_edits.infill_density_pct, 0.0..=100.0)
                            .fixed_decimals(0)
                            .suffix("%")
                            .text("Infill"),
                    )
                    .changed()
                {
                    self.print_edits.dirty = true;
                    self.mark_settings_stale();
                }
                ui.horizontal(|ui| {
                    if ui
                        .small_button("All print settings...")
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
                ui.label(RichText::new("Models").strong());
                if self.models.is_empty() {
                    ui.label(
                        RichText::new("Drop STL / 3MF / OBJ files into the window, or add a path below.")
                            .color(Color32::from_gray(155)),
                    );
                } else {
                    for (index, model) in self.models.iter().enumerate() {
                        let (min, max) = model.mesh.bounds();
                        let label = format!(
                            "{}   {:.1} x {:.1} x {:.1} mm",
                            model.name(),
                            max[0] - min[0],
                            max[1] - min[1],
                            max[2] - min[2]
                        );
                        let response = ui.selectable_label(self.selected == Some(index), label);
                        if response.clicked() {
                            self.selected = Some(index);
                        }
                        response.context_menu(|ui| {
                            if ui.button("Select part").clicked() {
                                self.selected = Some(index);
                                ui.close_menu();
                            }
                            if ui.button("Remove part").clicked() {
                                remove_part = Some(index);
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
                            remove_part = self.selected;
                        }
                        if ui
                            .add_enabled(!self.slicing, egui::Button::new("Clear plate"))
                            .clicked()
                        {
                            clear = true;
                        }
                    });
                }
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    let response = ui.add(
                        egui::TextEdit::singleline(&mut self.add_path)
                            .hint_text("Path to a mesh")
                            .desired_width(ui.available_width() - 58.0),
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
                if ui.button("Reload profiles").clicked() {
                    reload = true;
                }
                if let Some(error) = &self.pack_error {
                    ui.add_space(6.0);
                    ui.colored_label(Color32::from_rgb(255, 125, 125), error);
                }
                if let Some(report) = &self.report {
                    ui.add_space(10.0);
                    ui.separator();
                    ui.add_space(6.0);
                    ui.label(RichText::new("Last slice").strong());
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
                        "{} filament, {} travel",
                        format_filament(report.stats.filament_mm),
                        format_travel(report.stats.travel_mm)
                    ));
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
                    ui.label(
                        RichText::new(report.output.display().to_string())
                            .small()
                            .color(Color32::from_gray(145)),
                    );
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
                ui.separator();
                ui.label(RichText::new("Output").strong());
                if ui.text_edit_singleline(&mut self.output).changed() {
                    self.output_auto = false;
                }
                ui.horizontal_wrapped(|ui| {
                    if ui
                        .button("Part name")
                        .on_hover_text("Use the first model name as the save name")
                        .clicked()
                    {
                        self.output_auto = true;
                        self.refresh_auto_output();
                    }
                    if ui.button("Browse...").clicked() {
                        if let Some(path) = self.slice_target() {
                            if let Some(parent) = path
                                .parent()
                                .filter(|parent| !parent.as_os_str().is_empty())
                            {
                                self.browse_dir = parent.to_path_buf();
                            }
                            if let Some(name) = path.file_name() {
                                self.browse_name = name.to_string_lossy().to_string();
                            }
                        }
                        self.browse_open = true;
                    }
                    let has_output = self.slice_target().is_some();
                    if ui
                        .add_enabled(has_output, egui::Button::new("Open folder"))
                        .clicked()
                    {
                        if let Some(folder) = self
                            .slice_target()
                            .and_then(|path| path.parent().map(Path::to_path_buf))
                        {
                            match std::process::Command::new("xdg-open")
                                .arg(&folder)
                                .spawn()
                            {
                                Ok(_) => {}
                                Err(error) => self.set_notice(Notice::Error(format!(
                                    "Cannot open {}: {error}",
                                    folder.display()
                                ))),
                            }
                        }
                    }
                    if ui
                        .add_enabled(has_output, egui::Button::new("Copy path"))
                        .clicked()
                    {
                        ctx.copy_text(self.output.clone());
                        self.set_notice(Notice::Info("Output path copied".to_string()));
                    }
                });
                ui.add_space(4.0);
                    });
            });
        if clear {
            self.pack_generation = self.pack_generation.wrapping_add(1);
            self.pack_due = None;
            self.packing = false;
            let models = std::mem::take(&mut self.models);
            if !models.is_empty() {
                self.undo = Some(UndoAction::Clear {
                    models,
                    selected: self.selected,
                });
            }
            self.selected = None;
            self.packed.clear();
            self.packed_base.clear();
            self.transforms.clear();
            self.transform_undo.clear();
            self.transform_redo.clear();
            self.refresh_auto_output();
            self.report = None;
            self.slice_elapsed_secs = None;
            self.preview = None;
            self.show_layers = false;
            self.settings_stale = false;
            self.pack_error = None;
            self.set_notice(Notice::Info("Plate cleared".to_string()));
        }
        if transform_inputs {
            self.invalidate_preview();
        }
        if let Some(index) = remove_part {
            if self.slicing {
                self.set_notice(Notice::Error(
                    "Cancel the slice before changing the plate".to_string(),
                ));
            } else if index < self.models.len() {
                let model = self.models.remove(index);
                if index < self.transforms.len() {
                    self.transforms.remove(index);
                }
                self.undo = Some(UndoAction::Remove { index, model });
                self.selected = Some(index.min(self.models.len().saturating_sub(1)));
                if self.models.is_empty() {
                    self.selected = None;
                }
                repack = true;
            }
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
        if slice_and_send {
            self.request_slice(ctx, true);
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
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if self.packing {
                        ui.spinner();
                        ui.label("Packing...");
                    } else if self.slicing {
                        ui.spinner();
                        ui.label("Slicing...");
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
                        ui.label(
                            RichText::new(format!(
                                "{} model{} ready",
                                self.models.len(),
                                if self.models.len() == 1 { "" } else { "s" }
                            ))
                            .color(Color32::from_gray(145)),
                        );
                    }
                });
            });
            let notice = self.notice.as_ref().map(|notice| match notice {
                Notice::Info(text) => (text.clone(), false),
                Notice::Error(text) => (text.clone(), true),
            });
            let mut dismiss_notice = false;
            let mut undo_clicked = false;
            if notice.is_some()
                || self.undo.is_some()
                || self.pending_loads > 0
                || self.pack_error.is_some()
            {
                ui.horizontal_wrapped(|ui| {
                    if let Some((text, is_error)) = &notice {
                        let color = if *is_error {
                            Color32::from_rgb(255, 125, 125)
                        } else {
                            Color32::from_rgb(139, 196, 148)
                        };
                        ui.colored_label(color, text);
                        if ui.small_button("Dismiss").clicked() {
                            dismiss_notice = true;
                        }
                    } else if let Some(error) = &self.pack_error {
                        ui.colored_label(Color32::from_rgb(255, 125, 125), error);
                    }
                    if self.undo.is_some() && ui.small_button("Undo").clicked() {
                        undo_clicked = true;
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
            ui.add_space(4.0);
            let bed = self.bed();
            let layers_available = self.preview.is_some();
            let layers_visible = self.show_layers && layers_available;
            let mut show_model = false;
            let mut show_layers = false;
            ui.horizontal(|ui| {
                ui.label(RichText::new("View").strong());
                if ui
                    .selectable_label(!layers_visible, "Model")
                    .on_hover_text("Show the packed models on the bed")
                    .clicked()
                {
                    show_model = true;
                }
                ui.add_enabled_ui(layers_available, |ui| {
                    if ui
                        .selectable_label(layers_visible, "Layers")
                        .on_hover_text("Show the toolpath from the last slice")
                        .clicked()
                    {
                        show_layers = true;
                    }
                    if layers_visible
                        && ui
                            .selectable_label(self.layers_3d, "3D")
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
                    self.fit_view(bed);
                }
                let can_fit_selected = !layers_visible && self.selected_packed_part().is_some();
                if ui
                    .add_enabled(can_fit_selected, egui::Button::new("Fit selected"))
                    .on_hover_text("Zoom and centre the model selected in the Models list")
                    .clicked()
                {
                    self.fit_selected(bed);
                }
                let can_snap = !layers_visible || self.layers_3d;
                if can_snap {
                    if ui
                        .button("Iso")
                        .on_hover_text("Isometric camera and fit (0)")
                        .clicked()
                    {
                        self.reset_view(bed);
                    }
                    if ui
                        .button("Top")
                        .on_hover_text("Look straight down and fit (1)")
                        .clicked()
                    {
                        self.set_view(bed, 0.0, TOP_PITCH);
                    }
                    if ui
                        .button("Front")
                        .on_hover_text("Look from the front and fit (3)")
                        .clicked()
                    {
                        self.set_view(bed, 0.0, FRONT_PITCH);
                    }
                    if ui
                        .button("Side")
                        .on_hover_text("Look from the right side and fit (4)")
                        .clicked()
                    {
                        self.set_view(bed, SIDE_YAW, FRONT_PITCH);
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
                let hint = if layers_visible && self.layers_3d {
                    "Drag orbit  ·  Shift/right-drag pan  ·  Wheel zoom  ·  Keys 0/1/3/4/5"
                } else if layers_visible {
                    "Drag or right-drag to pan  ·  Wheel to zoom  ·  Arrow keys change layer"
                } else if self.packed.is_empty() {
                    "Drag orbit  ·  Shift/right-drag pan  ·  Wheel zoom  ·  Keys 0/1/3/4/5"
                } else {
                    "Click a part to select  ·  Drag it to move  ·  M/R/S handles  ·  Alt/Shift-drag orbits"
                };
                ui.label(RichText::new(hint).small().color(Color32::from_gray(125)));
            });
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
                            .selectable_label(self.transform_mode == mode, label)
                            .on_hover_text(hint)
                            .clicked()
                        {
                            self.transform_mode = mode;
                        }
                    }
                    ui.separator();
                    if ui
                        .selectable_label(self.pending_face, "Place on face")
                        .on_hover_text("Highlight candidate faces and click one to put it on the bed (Shift+F)")
                        .clicked()
                    {
                        self.pending_face = !self.pending_face;
                        if self.pending_face {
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
            }
            if show_model && self.show_layers {
                self.show_layers = false;
                self.fit_view(bed);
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
            let has_view = show_layers || !self.packed.is_empty();
            let is_3d =
                (!show_layers && !self.packed.is_empty()) || (show_layers && self.layers_3d);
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
                if editable && !ui.ctx().wants_keyboard_input() {
                    self.apply_part_keys(ui);
                }
                if response.clicked() {
                    if let Some(pointer) = response.interact_pointer_pos() {
                        if self.pending_face {
                            self.pending_face = false;
                            self.place_selected_on_face(pointer, rect, bed);
                        } else if editable {
                            self.selected = self.pick_part_at(pointer, rect, bed);
                        }
                    }
                }
                if response.drag_started_by(egui::PointerButton::Primary) {
                    let orbit =
                        self.pending_face || ui.input(|input| input.modifiers.shift || input.modifiers.alt);
                    let hit = if editable && is_3d && !orbit {
                        response
                            .interact_pointer_pos()
                            .and_then(|pointer| self.pick_part_at(pointer, rect, bed))
                    } else {
                        None
                    };
                    match hit {
                        Some(index) => {
                            self.selected = Some(index);
                            self.begin_part_drag(
                                index,
                                response.interact_pointer_pos(),
                                rect,
                                bed,
                            );
                        }
                        None => self.orbit_focus = self.orbit_point(bed, rect),
                    }
                }
                if response.dragged_by(egui::PointerButton::Primary) {
                    let delta = ui.input(|input| input.pointer.delta());
                    let shift = ui.input(|input| input.modifiers.shift || input.modifiers.alt);
                    if let Some(index) = self.drag_part {
                        self.drag_transform(index, delta, rect, bed);
                    } else if is_3d && !shift {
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
                    self.orbit_focus = None;
                    self.view_pan += ui.input(|input| input.pointer.delta());
                }
                if response.drag_stopped() {
                    if self.drag_part.take().is_some() {
                        self.invalidate_preview();
                    }
                    self.orbit_focus = None;
                }
                if response.double_clicked() {
                    self.reset_view(bed);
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
                            );
                        }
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
                        );
                    }
                }
            } else if !self.packed.is_empty() {
                let face_overlay = if self.pending_face {
                    let target = self
                        .selected
                        .filter(|&index| index < self.packed.len())
                        .or(Some(0));
                    target.map(|part_index| {
                        let hovered_plane = response
                            .hover_pos()
                            .and_then(|pointer| self.pick_face_plane_at(part_index, pointer, rect, bed))
                            .map(|(n, d)| ([n[0] as f32, n[1] as f32, n[2] as f32], d as f32));
                        crate::preview::FaceOverlay {
                            part_index,
                            hovered_plane,
                        }
                    })
                } else {
                    None
                };
                crate::preview::draw_meshes_3d(
                    ui.ctx(),
                    &painter,
                    rect,
                    bed,
                    &self.packed,
                    self.selected,
                    face_overlay,
                    self.view_yaw,
                    self.view_pitch,
                    self.view_zoom,
                    self.view_pan,
                );
                if !self.pending_face {
                    self.draw_transform_gizmo(&painter, rect, bed);
                }
            } else {
                draw_bed(&painter, rect, bed, self.view_zoom, self.view_pan);
            }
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
                let (title, color) = if self.pack_error.is_some() {
                    (
                        "The models do not fit on the build plate",
                        Color32::from_rgb(255, 150, 120),
                    )
                } else {
                    ("Drop STL / 3MF / OBJ files here", Color32::from_gray(120))
                };
                painter.text(
                    rect.center(),
                    Align2::CENTER_CENTER,
                    title,
                    FontId::proportional(22.0),
                    color,
                );
                if self.pack_error.is_some() {
                    painter.text(
                        rect.center() + egui::vec2(0.0, 30.0),
                        Align2::CENTER_CENTER,
                        "Remove or resize a model, or use a larger machine",
                        FontId::proportional(14.0),
                        Color32::from_gray(155),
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
                                                            for role in
                                                                crate::preview::FeatureRole::ALL
                                                            {
                                                                let len = preview.role_path_mm
                                                                    [role.index()];
                                                                if len <= 0.01 && total_mm > 0.0 {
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
                                            }
                                            ui.add_space(4.0);
                                            ui.horizontal(|ui| {
                                                ui.checkbox(&mut self.show_travel, "Show travel");
                                                color_swatch(ui, crate::preview::HOP_COLOR, 8.0);
                                                ui.label(RichText::new("Hop").small());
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
                                            ui.add(
                                                egui::Slider::new(&mut self.layer, 0..=max)
                                                    .vertical()
                                                    .show_value(false),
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
                        ui.add(
                            egui::Slider::new(&mut self.layer, 0..=max)
                                .show_value(false)
                                .text("Layer"),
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
                        ui.separator();
                        ui.label(RichText::new("View").small());
                        for mode in PreviewColor::ALL {
                            if ui
                                .selectable_label(self.preview_color == mode, mode.label())
                                .clicked()
                            {
                                self.preview_color = mode;
                            }
                        }
                    });
                }
            }
        });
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
        if ctx.wants_keyboard_input() {
            return;
        }
        let (fit, add, slice, slice_and_send, remove, escape) = ctx.input(|input| {
            let cmd = input.modifiers.ctrl || input.modifiers.command;
            let enter = input.key_pressed(egui::Key::Enter);
            (
                !input.modifiers.ctrl
                    && !input.modifiers.command
                    && input.key_pressed(egui::Key::F),
                cmd && input.key_pressed(egui::Key::O),
                cmd && !input.modifiers.shift && enter,
                cmd && input.modifiers.shift && enter,
                input.key_pressed(egui::Key::Delete) || input.key_pressed(egui::Key::Backspace),
                input.key_pressed(egui::Key::Escape),
            )
        });
        if escape {
            self.pending_face = false;
            self.notice = None;
        }
        if fit {
            self.fit_view(self.bed());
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
        if remove && !self.slicing {
            if let Some(index) = self.selected.take() {
                if index < self.models.len() {
                    let model = self.models.remove(index);
                    self.undo = Some(UndoAction::Remove { index, model });
                    self.selected = Some(index.min(self.models.len().saturating_sub(1)));
                    if self.models.is_empty() {
                        self.selected = None;
                    }
                    self.refresh_auto_output();
                    self.queue_repack(true);
                }
            }
        }
    }

    fn draw_output_browser(&mut self, ctx: &egui::Context) {
        if !self.browse_open {
            return;
        }
        let directory = self.browse_dir.clone();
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
                            .is_some_and(|extension| extension.eq_ignore_ascii_case("gcode"))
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
                            .hint_text("File name.gcode")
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
            self.output = path.display().to_string();
            self.output_auto = false;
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
                ui.colored_label(palette.warn_text, "Offline (hover for details)")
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

    /// Send the last slice without opening the save window. The upload carries the name in
    /// the output field, so the printer lists it under a name the user chose.
    fn send_current_slice(&mut self, ctx: &egui::Context) {
        if self.dispatch_rx.is_some() {
            self.set_notice(Notice::Info(
                "Wait for the current send to finish".to_string(),
            ));
            return;
        }
        let Some(temp) = self.last_sliced_path() else {
            self.set_notice(Notice::Error("Slice a plate before sending".to_string()));
            return;
        };
        let Some(target) = self.slice_target() else {
            self.set_notice(Notice::Error(
                "Choose an output file name first".to_string(),
            ));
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
        let gcode = match std::fs::read_to_string(&temp) {
            Ok(gcode) => gcode,
            Err(error) => {
                return self.set_notice(Notice::Error(format!(
                    "Cannot read {}: {error}",
                    temp.display()
                )))
            }
        };
        let file_name = target
            .file_name()
            .map(|name| name.to_string_lossy().to_string())
            .unwrap_or_else(|| target.display().to_string());
        let (tx, rx) = mpsc::channel();
        self.dispatch_rx = Some(rx);
        self.dispatch_saved = Some(target.clone());
        self.notice = Some(Notice::Info(format!("Sending {file_name}...")));
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let result =
                dispatch::send(&profile, &gcode, &target).map_err(|error| error.to_string());
            let _ = tx.send(result);
            ctx.request_repaint();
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

    fn remember_saved_target(&mut self, target: &Path) {
        if let Some(report) = &mut self.report {
            report.output = target.to_path_buf();
        }
        self.output = target.display().to_string();
        self.output_auto = false;
        if let Some(name) = target.file_name() {
            self.browse_name = name.to_string_lossy().to_string();
        }
    }

    fn save_as(&mut self, prompt: SavePrompt, ctx: &egui::Context) {
        let target = match resolve_save_target(&prompt) {
            Ok(target) => target,
            Err(error) => return self.fail_save(prompt, error),
        };
        if let Err(error) = prepare_saved_target(&prompt.saved, &target) {
            return self.fail_save(prompt, error);
        }
        self.remember_saved_target(&target);
        self.save_prompt = None;
        self.set_notice(Notice::Info(format!("Saved {}", target.display())));
        ctx.request_repaint();
    }

    fn send_as(&mut self, mut prompt: SavePrompt, ctx: &egui::Context) {
        let Some(profile) = self
            .catalog
            .as_ref()
            .and_then(|catalog| catalog.machine(&self.machine_id))
            .map(|machine| machine.profile.clone())
        else {
            return self.fail_save(prompt, "The selected machine profile is not loaded");
        };
        if self.dispatch_rx.is_some() {
            return self.fail_save(prompt, "Wait for the current send to finish");
        }
        let target = match resolve_save_target(&prompt) {
            Ok(target) => target,
            Err(error) => return self.fail_save(prompt, error),
        };
        if let Err(error) = prepare_saved_target(&prompt.saved, &target) {
            return self.fail_save(prompt, error);
        }
        self.remember_saved_target(&target);
        prompt.saved = target.clone();
        let gcode = match std::fs::read_to_string(&target) {
            Ok(gcode) => gcode,
            Err(error) => {
                return self.fail_save(prompt, format!("Cannot read {}: {error}", target.display()))
            }
        };
        let file_name = target
            .file_name()
            .map(|name| name.to_string_lossy().to_string())
            .unwrap_or_else(|| target.display().to_string());
        let (tx, rx) = mpsc::channel();
        prompt.error = None;
        self.dispatch_rx = Some(rx);
        self.dispatch_saved = Some(target.clone());
        self.save_prompt = Some(prompt);
        self.notice = Some(Notice::Info(format!("Sending {file_name}...")));
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let result =
                dispatch::send(&profile, &gcode, &target).map_err(|error| error.to_string());
            let _ = tx.send(result);
            ctx.request_repaint();
        });
    }

    fn draw_calibration_window(&mut self, ctx: &egui::Context) {
        if !self.calibration_open {
            return;
        }
        let mut open = self.calibration_open;
        egui::Window::new("Calibration Tower Generator")
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .default_width(360.0)
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    if ui
                        .selectable_label(self.calibration.kind == CalibrationUiKind::Temp, "Temp")
                        .clicked()
                    {
                        self.calibration.kind = CalibrationUiKind::Temp;
                        self.calibration.start = 220.0;
                        self.calibration.end = 190.0;
                        self.calibration.step = 5.0;
                    }
                    if ui
                        .selectable_label(
                            self.calibration.kind == CalibrationUiKind::Pa,
                            "Pressure Advance",
                        )
                        .clicked()
                    {
                        self.calibration.kind = CalibrationUiKind::Pa;
                        self.calibration.start = 0.0;
                        self.calibration.end = 0.08;
                        self.calibration.step = 0.01;
                    }
                    if ui
                        .selectable_label(
                            self.calibration.kind == CalibrationUiKind::Flow,
                            "Max Flow",
                        )
                        .clicked()
                    {
                        self.calibration.kind = CalibrationUiKind::Flow;
                        self.calibration.start = 10.0;
                        self.calibration.end = 25.0;
                        self.calibration.step = 2.5;
                    }
                });
                ui.separator();
                ui.checkbox(
                    &mut self.calibration.marlin,
                    "Marlin firmware (M900 instead of Klipper)",
                );

                let (unit, range, step_range, decimals) = match self.calibration.kind {
                    CalibrationUiKind::Temp => (" C", 160.0..=300.0, 1.0..=20.0, 0),
                    CalibrationUiKind::Pa => ("", 0.0..=0.25, 0.002..=0.05, 3),
                    CalibrationUiKind::Flow => (" mm3/s", 5.0..=50.0, 0.5..=10.0, 1),
                };
                ui.add(
                    egui::Slider::new(&mut self.calibration.start, range.clone())
                        .fixed_decimals(decimals)
                        .suffix(unit)
                        .text("Start"),
                );
                ui.add(
                    egui::Slider::new(&mut self.calibration.end, range)
                        .fixed_decimals(decimals)
                        .suffix(unit)
                        .text("End"),
                );
                ui.add(
                    egui::Slider::new(&mut self.calibration.step, step_range)
                        .fixed_decimals(decimals)
                        .suffix(unit)
                        .text("Step"),
                );
                ui.add(
                    egui::Slider::new(&mut self.calibration.step_height_mm, 2.0..=15.0)
                        .fixed_decimals(1)
                        .suffix(" mm")
                        .text("Band height"),
                );
                if self.calibration.kind != CalibrationUiKind::Temp {
                    ui.add(
                        egui::Slider::new(&mut self.calibration.nozzle_temp_c, 160.0..=300.0)
                            .fixed_decimals(0)
                            .suffix(" C")
                            .text("Nozzle temp"),
                    );
                }
                ui.add(
                    egui::Slider::new(&mut self.calibration.bed_temp_c, 0.0..=120.0)
                        .fixed_decimals(0)
                        .suffix(" C")
                        .text("Bed temp"),
                );
                ui.add(
                    egui::Slider::new(&mut self.calibration.layer_height_mm, 0.08..=0.40)
                        .fixed_decimals(2)
                        .suffix(" mm")
                        .text("Layer height"),
                );
                ui.add(
                    egui::Slider::new(&mut self.calibration.line_width_mm, 0.25..=0.90)
                        .fixed_decimals(2)
                        .suffix(" mm")
                        .text("Line width"),
                );
                ui.horizontal(|ui| {
                    ui.label("Output:");
                    ui.text_edit_singleline(&mut self.calibration.output_path);
                });
                ui.add_space(6.0);
                if ui.button("Generate G-code").clicked() {
                    let kind = match self.calibration.kind {
                        CalibrationUiKind::Temp => CalibrationKind::TempTower {
                            start_c: self.calibration.start,
                            end_c: self.calibration.end,
                            step_c: self.calibration.step,
                            step_height_mm: self.calibration.step_height_mm,
                        },
                        CalibrationUiKind::Pa => CalibrationKind::PressureAdvanceTower {
                            start_pa: self.calibration.start,
                            end_pa: self.calibration.end,
                            step_pa: self.calibration.step,
                            step_height_mm: self.calibration.step_height_mm,
                            smooth_time_s: None,
                        },
                        CalibrationUiKind::Flow => CalibrationKind::MaxFlowTower {
                            start_mm3_s: self.calibration.start,
                            end_mm3_s: self.calibration.end,
                            step_mm3_s: self.calibration.step,
                            step_height_mm: self.calibration.step_height_mm,
                        },
                    };
                    let params = CalibrationParams {
                        firmware: if self.calibration.marlin {
                            Firmware::Marlin
                        } else {
                            Firmware::Klipper
                        },
                        layer_height_mm: self.calibration.layer_height_mm,
                        line_width_mm: self.calibration.line_width_mm,
                        bed_temp_c: self.calibration.bed_temp_c,
                        nozzle_temp_c: self.calibration.nozzle_temp_c,
                        ..CalibrationParams::default()
                    };
                    let out = calibration::generate(&kind, &params);
                    match std::fs::write(&self.calibration.output_path, &out.gcode) {
                        Ok(()) => {
                            self.calibration.status = Some(format!(
                                "Saved {} bands ({} layers, {:.1} mm)",
                                out.steps, out.layers, out.total_height_mm
                            ));
                        }
                        Err(err) => {
                            self.calibration.status = Some(format!("Write failed: {err}"));
                        }
                    }
                }
                if let Some(msg) = &self.calibration.status {
                    ui.label(msg);
                }
            });
        self.calibration_open = open;
    }

    fn draw_save_window(&mut self, ctx: &egui::Context) {
        let Some(mut prompt) = self.save_prompt.take() else {
            return;
        };
        let destination = self
            .catalog
            .as_ref()
            .and_then(|catalog| catalog.machine(&self.machine_id))
            .and_then(|machine| machine.profile.network.as_ref())
            .and_then(network_destination);
        let sending = self.dispatch_rx.is_some();
        let mut save = false;
        let mut send = false;
        let mut close = false;
        let mut open_folder = false;
        let mut copy_path = false;
        let title = if destination.is_some() {
            "Save or send slice"
        } else {
            "Save slice (save only)"
        };
        egui::Window::new(title)
            .id(Id::new("save-slice"))
            .collapsible(false)
            .resizable(false)
            .default_width(500.0)
            .order(Order::Foreground)
            .anchor(Align2::CENTER_CENTER, egui::vec2(0.0, 0.0))
            .show(ctx, |ui| {
                let intro = if destination.is_some() {
                    "The slice is saved. Change the name or folder and click Save as. Click Send as to save and send it. Click Keep this name to keep the current file."
                } else {
                    "The slice is saved. Change the name or folder and click Save as. Click Keep this name to keep the current file."
                };
                ui.label(intro);
                if let Some(destination) = &destination {
                    ui.label(
                        RichText::new(format!("Send destination: {destination}"))
                            .small()
                            .color(Color32::from_gray(185)),
                    );
                } else {
                    ui.label(
                        RichText::new(
                            "Save only: this machine profile has no send destination.",
                        )
                        .small()
                        .color(Color32::from_gray(185)),
                    );
                }
                ui.label(
                    RichText::new(prompt.saved.display().to_string())
                        .small()
                        .color(Color32::from_gray(145)),
                );
                ui.add_space(5.0);
                ui.label(RichText::new("Save as").strong());
                ui.add(
                    egui::TextEdit::singleline(&mut prompt.target)
                        .hint_text("part name.gcode")
                        .desired_width(460.0),
                );
                if let Some(error) = &prompt.error {
                    ui.colored_label(Color32::from_rgb(255, 125, 125), error);
                }
                if sending {
                    ui.label(RichText::new("Sending...").small());
                }
                ui.add_space(5.0);
                ui.horizontal(|ui| {
                    if ui
                        .add_enabled(!sending, egui::Button::new("Save as"))
                        .clicked()
                    {
                        save = true;
                    }
                    if let Some(destination) = &destination {
                        if ui
                            .add_enabled(!sending, egui::Button::new("Send as"))
                            .on_hover_text(format!("Save and send to {destination}"))
                            .clicked()
                        {
                            send = true;
                        }
                    }
                    if ui.button("Open folder").clicked() {
                        open_folder = true;
                    }
                    if ui.button("Copy path").clicked() {
                        copy_path = true;
                    }
                    if ui.button("Keep this name").clicked() {
                        close = true;
                    }
                });
            });
        if save {
            self.save_as(prompt, ctx);
            return;
        }
        if send {
            self.send_as(prompt, ctx);
            return;
        }
        if copy_path {
            ctx.copy_text(prompt.target.clone());
            self.set_notice(Notice::Info("Save path copied".to_string()));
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
                        let dirty = match tab {
                            WorkspaceTab::PrintSettings => self.print_edits.dirty,
                            WorkspaceTab::Filaments => self.filament_edits.dirty,
                            WorkspaceTab::Printers => self.printer_edits.dirty,
                            WorkspaceTab::Plater => false,
                        };
                        let label = if dirty {
                            format!("{} *", tab.label())
                        } else {
                            tab.label().to_string()
                        };
                        let selected = self.active_tab == tab;
                        if ui
                            .selectable_label(selected, RichText::new(label).strong())
                            .clicked()
                        {
                            self.active_tab = tab;
                        }
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.button("Calibrate").clicked() {
                            self.calibration_open = !self.calibration_open;
                        }
                        let previous = self.theme_mode;
                        egui::ComboBox::from_id_salt("theme-select")
                            .width(82.0)
                            .selected_text(self.theme_mode.label())
                            .show_ui(ui, |ui| {
                                for mode in ThemeMode::ALL {
                                    ui.selectable_value(&mut self.theme_mode, mode, mode.label());
                                }
                            });
                        if self.theme_mode != previous {
                            self.theme_mode.apply(ctx);
                            save_theme_mode(self.theme_mode);
                        }
                        ui.label(RichText::new("Theme").small());
                    });
                });
            });
    }

    fn print_settings_page(&mut self, ctx: &egui::Context) {
        egui::CentralPanel::default().show(ctx, |ui| {
            let palette = UiPalette::from_visuals(ui.visuals());
            ui.horizontal(|ui| {
                ui.heading("Print Settings");
                let machine_name = self
                    .catalog
                    .as_ref()
                    .map(|c| c.machine_name(&self.machine_id).to_string())
                    .unwrap_or_else(|| self.machine_id.clone());
                ui.label(
                    RichText::new(format!("{machine_name}  |  {}", preset_label(self.preset)))
                        .color(palette.muted_text),
                );
                if self.print_edits.dirty {
                    ui.label(RichText::new("* unsaved changes").color(palette.warn_text));
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.button("Revert").clicked() {
                        self.sync_edits_from_catalog();
                        self.mark_settings_stale();
                        self.set_notice(Notice::Info("Reverted print settings".to_string()));
                    }
                    if ui
                        .add(
                            egui::Button::new(
                                RichText::new("Save to profile")
                                    .strong()
                                    .color(Color32::WHITE),
                            )
                            .fill(palette.primary_fill),
                        )
                        .clicked()
                    {
                        match save_print_edits_to_machine(
                            &self.config_dir,
                            &self.machine_id,
                            &self.print_edits,
                            self.adaptive,
                            self.supports,
                            &Stage5Settings {
                                wall_ordering: &self.wall_ordering,
                                perimeter_engine: &self.perimeter_engine,
                                reverse_on_odd_overhangs: self.reverse_on_odd_overhangs,
                                scarf_seams: self.scarf_seams,
                                seam_position: &self.seam_position,
                                scarf_length_mm: self.scarf_length_mm,
                                scarf_steps: self.scarf_steps,
                            },
                        ) {
                            Ok(()) => {
                                self.reload_catalog();
                                self.sync_edits_from_catalog();
                                self.set_notice(Notice::Info(format!(
                                    "Saved print settings to {}.toml",
                                    self.machine_id
                                )));
                            }
                            Err(error) => self.set_notice(Notice::Error(error)),
                        }
                    }
                });
            });
            ui.separator();
            ui.add_space(6.0);
            let mut changed = false;
            egui::ScrollArea::vertical()
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    section_card(ui, palette, "Layers & Perimeters", |ui| {
                        changed |= ui
                            .add(
                                egui::Slider::new(
                                    &mut self.print_edits.layer_height_mm,
                                    0.08..=0.32,
                                )
                                .step_by(0.01)
                                .suffix(" mm")
                                .text("Layer height"),
                            )
                            .changed();
                        changed |= ui
                            .checkbox(&mut self.adaptive, "Adaptive layer height")
                            .changed();
                        changed |= ui
                            .add(
                                egui::Slider::new(&mut self.print_edits.perimeters, 1..=8)
                                    .text("Perimeters (walls)"),
                            )
                            .changed();
                        changed |= ui
                            .add(
                                egui::Slider::new(&mut self.print_edits.top_solid_layers, 0..=12)
                                    .text("Top solid layers"),
                            )
                            .changed();
                        changed |= ui
                            .add(
                                egui::Slider::new(
                                    &mut self.print_edits.bottom_solid_layers,
                                    0..=12,
                                )
                                .text("Bottom solid layers"),
                            )
                            .changed();
                        let prev_wall = self.wall_ordering.clone();
                        egui::ComboBox::from_id_salt("ps-wall-ordering")
                            .selected_text(match self.wall_ordering.as_str() {
                                "outer_inner" => "Outer to inner",
                                "inner_outer_inner" => "Inner, outer, middle walls",
                                _ => "Inner to outer",
                            })
                            .show_ui(ui, |ui| {
                                ui.selectable_value(
                                    &mut self.wall_ordering,
                                    "inner_outer".to_string(),
                                    "Inner to outer",
                                );
                                ui.selectable_value(
                                    &mut self.wall_ordering,
                                    "outer_inner".to_string(),
                                    "Outer to inner",
                                );
                                ui.selectable_value(
                                    &mut self.wall_ordering,
                                    "inner_outer_inner".to_string(),
                                    "Inner, outer, middle walls",
                                );
                            });
                        if self.wall_ordering != prev_wall {
                            changed = true;
                        }
                        let prev_eng = self.perimeter_engine.clone();
                        egui::ComboBox::from_id_salt("ps-perimeter-engine")
                            .selected_text(if self.perimeter_engine == "arachne" {
                                "Arachne (variable thin walls)"
                            } else {
                                "Classic"
                            })
                            .show_ui(ui, |ui| {
                                ui.selectable_value(
                                    &mut self.perimeter_engine,
                                    "classic".to_string(),
                                    "Classic",
                                );
                                ui.selectable_value(
                                    &mut self.perimeter_engine,
                                    "arachne".to_string(),
                                    "Arachne (variable thin walls)",
                                );
                            });
                        if self.perimeter_engine != prev_eng {
                            changed = true;
                        }
                        changed |= ui
                            .checkbox(
                                &mut self.reverse_on_odd_overhangs,
                                "Reverse odd-layer overhang walls",
                            )
                            .changed();
                        changed |= ui
                            .checkbox(
                                &mut self.print_edits.overhang_cooling,
                                "CPAP overhang fan boost",
                            )
                            .changed();
                    });

                    section_card(ui, palette, "Infill", |ui| {
                        changed |= ui
                            .add(
                                egui::Slider::new(
                                    &mut self.print_edits.infill_density_pct,
                                    0.0..=100.0,
                                )
                                .fixed_decimals(0)
                                .suffix("%")
                                .text("Fill density"),
                            )
                            .changed();
                        let prev_pat = self.print_edits.infill_pattern;
                        egui::ComboBox::from_id_salt("ps-infill-pattern")
                            .selected_text(infill_pattern_label(self.print_edits.infill_pattern))
                            .show_ui(ui, |ui| {
                                for pat in [
                                    slicebear_core::InfillPattern::Auto,
                                    slicebear_core::InfillPattern::Rectilinear,
                                    slicebear_core::InfillPattern::Grid,
                                    slicebear_core::InfillPattern::CrossHatch,
                                    slicebear_core::InfillPattern::Gyroid,
                                    slicebear_core::InfillPattern::AdaptiveCubic,
                                    slicebear_core::InfillPattern::Lightning,
                                ] {
                                    ui.selectable_value(
                                        &mut self.print_edits.infill_pattern,
                                        pat,
                                        infill_pattern_label(pat),
                                    );
                                }
                            });
                        if self.print_edits.infill_pattern != prev_pat {
                            changed = true;
                        }
                        changed |= ui
                            .add(
                                egui::Slider::new(
                                    &mut self.print_edits.infill_overlap_pct,
                                    0.0..=50.0,
                                )
                                .fixed_decimals(0)
                                .suffix("%")
                                .text("Infill / perimeter overlap"),
                            )
                            .changed();
                    });

                    section_card(ui, palette, "Tree Supports", |ui| {
                        changed |= ui
                            .checkbox(&mut self.supports, "Generate organic tree supports")
                            .changed();
                        changed |= ui
                            .add(
                                egui::Slider::new(
                                    &mut self.print_edits.support_branch_spacing_mm,
                                    2.0..=15.0,
                                )
                                .suffix(" mm")
                                .text("Branch spacing"),
                            )
                            .changed();
                        changed |= ui
                            .add(
                                egui::Slider::new(
                                    &mut self.print_edits.support_trunk_diameter_mm,
                                    2.0..=12.0,
                                )
                                .suffix(" mm")
                                .text("Trunk diameter"),
                            )
                            .changed();
                        changed |= ui
                            .add(
                                egui::Slider::new(
                                    &mut self.print_edits.support_max_tip_drift_mm,
                                    0.0..=40.0,
                                )
                                .suffix(" mm")
                                .text("Max branch lean drift"),
                            )
                            .changed();
                        changed |= ui
                            .add(
                                egui::Slider::new(
                                    &mut self.print_edits.support_clearance_mm,
                                    0.1..=2.0,
                                )
                                .suffix(" mm")
                                .text("XY model clearance"),
                            )
                            .changed();
                        changed |= ui
                            .checkbox(
                                &mut self.print_edits.support_build_plate_only,
                                "Build plate only",
                            )
                            .changed();
                        changed |= ui
                            .add(
                                egui::Slider::new(
                                    &mut self.print_edits.support_min_overhang_area_mm2,
                                    0.0..=50.0,
                                )
                                .fixed_decimals(1)
                                .suffix(" mm2")
                                .text("Min overhang area (0 = all)"),
                            )
                            .changed();
                        changed |= ui
                            .add(
                                egui::Slider::new(
                                    &mut self.print_edits.critical_overhang_deg,
                                    10.0..=80.0,
                                )
                                .fixed_decimals(0)
                                .suffix(" deg")
                                .text("Overhang angle threshold"),
                            )
                            .changed();
                    });
                    section_card(ui, palette, "Speeds", |ui| {
                        if ui
                            .add(
                                egui::Slider::new(
                                    &mut self.print_edits.perimeter_mm_s,
                                    10.0..=400.0,
                                )
                                .fixed_decimals(0)
                                .suffix(" mm/s")
                                .text("Perimeters"),
                            )
                            .changed()
                        {
                            if self.print_edits.external_perimeter_mm_s
                                > self.print_edits.perimeter_mm_s
                            {
                                self.print_edits.external_perimeter_mm_s =
                                    self.print_edits.perimeter_mm_s;
                            }
                            changed = true;
                        }
                        let max_ext = self.print_edits.perimeter_mm_s.max(10.0);
                        changed |= ui
                            .add(
                                egui::Slider::new(
                                    &mut self.print_edits.external_perimeter_mm_s,
                                    10.0..=max_ext,
                                )
                                .fixed_decimals(0)
                                .suffix(" mm/s")
                                .text("External perimeters"),
                            )
                            .changed();
                        changed |= ui
                            .add(
                                egui::Slider::new(&mut self.print_edits.infill_mm_s, 10.0..=500.0)
                                    .fixed_decimals(0)
                                    .suffix(" mm/s")
                                    .text("Sparse infill"),
                            )
                            .changed();
                        changed |= ui
                            .add(
                                egui::Slider::new(
                                    &mut self.print_edits.solid_infill_mm_s,
                                    10.0..=400.0,
                                )
                                .fixed_decimals(0)
                                .suffix(" mm/s")
                                .text("Solid infill"),
                            )
                            .changed();
                        changed |= ui
                            .add(
                                egui::Slider::new(
                                    &mut self.print_edits.first_layer_mm_s,
                                    5.0..=150.0,
                                )
                                .fixed_decimals(0)
                                .suffix(" mm/s")
                                .text("First layer"),
                            )
                            .changed();
                        changed |= ui
                            .add(
                                egui::Slider::new(
                                    &mut self.print_edits.small_perimeter_radius_mm,
                                    0.0..=20.0,
                                )
                                .fixed_decimals(1)
                                .suffix(" mm")
                                .text("Small perimeter radius (0 = off)"),
                            )
                            .changed();
                        if self.print_edits.small_perimeter_radius_mm > 0.0 {
                            changed |= ui
                                .add(
                                    egui::Slider::new(
                                        &mut self.print_edits.small_perimeter_mm_s,
                                        5.0..=120.0,
                                    )
                                    .fixed_decimals(0)
                                    .suffix(" mm/s")
                                    .text("Small perimeter speed"),
                                )
                                .changed();
                        }
                        changed |= ui
                            .checkbox(
                                &mut self.print_edits.overhang_slowdown_enabled,
                                "Graduated overhang slowdown",
                            )
                            .changed();
                        if self.print_edits.overhang_slowdown_enabled {
                            for (label, val) in [
                                (
                                    "Overhang 10-25% speed",
                                    &mut self.print_edits.overhang_10_pct_mm_s,
                                ),
                                (
                                    "Overhang 25-50% speed",
                                    &mut self.print_edits.overhang_25_pct_mm_s,
                                ),
                                (
                                    "Overhang 50-75% speed",
                                    &mut self.print_edits.overhang_50_pct_mm_s,
                                ),
                                (
                                    "Overhang 75%+ speed",
                                    &mut self.print_edits.overhang_75_pct_mm_s,
                                ),
                            ] {
                                changed |= ui
                                    .add(
                                        egui::Slider::new(val, 5.0..=150.0)
                                            .fixed_decimals(0)
                                            .suffix(" mm/s")
                                            .text(label),
                                    )
                                    .changed();
                            }
                        }
                        changed |= ui
                            .add(
                                egui::Slider::new(
                                    &mut self.print_edits.elephant_foot_compensation_mm,
                                    0.0..=1.0,
                                )
                                .fixed_decimals(2)
                                .suffix(" mm")
                                .text("Elephant-foot compensation"),
                            )
                            .changed();
                        changed |= ui
                            .checkbox(
                                &mut self.print_edits.extra_perimeters_on_overhangs,
                                "Extra perimeters on overhangs",
                            )
                            .changed();
                    });
                    section_card(ui, palette, "Retraction", |ui| {
                        changed |= ui
                            .add(
                                egui::Slider::new(
                                    &mut self.print_edits.retract_speed_mm_s,
                                    5.0..=150.0,
                                )
                                .fixed_decimals(0)
                                .suffix(" mm/s")
                                .text("Retract speed"),
                            )
                            .changed();
                        changed |= ui
                            .add(
                                egui::Slider::new(
                                    &mut self.print_edits.retract_min_travel_mm,
                                    0.0..=10.0,
                                )
                                .fixed_decimals(1)
                                .suffix(" mm")
                                .text("Minimum travel for retract"),
                            )
                            .changed();
                        changed |= ui
                            .checkbox(
                                &mut self.print_edits.retract_on_crossing_only,
                                "Only retract when crossing perimeters",
                            )
                            .changed();
                    });

                    section_card(ui, palette, "Seams & Plate", |ui| {
                        changed |= ui
                            .checkbox(&mut self.scarf_seams, "Scarf seams (experimental)")
                            .changed();
                        let prev_seam = self.seam_position.clone();
                        egui::ComboBox::from_id_salt("ps-seam-pos")
                            .selected_text(match self.seam_position.as_str() {
                                "aligned" => "Aligned between layers",
                                "rear" => "Rear",
                                _ => "Nearest nozzle position",
                            })
                            .show_ui(ui, |ui| {
                                ui.selectable_value(
                                    &mut self.seam_position,
                                    "nearest".to_string(),
                                    "Nearest nozzle position",
                                );
                                ui.selectable_value(
                                    &mut self.seam_position,
                                    "aligned".to_string(),
                                    "Aligned between layers",
                                );
                                ui.selectable_value(
                                    &mut self.seam_position,
                                    "rear".to_string(),
                                    "Rear",
                                );
                            });
                        if self.seam_position != prev_seam {
                            changed = true;
                        }
                        if self.scarf_seams {
                            changed |= ui
                                .add(
                                    egui::Slider::new(&mut self.scarf_length_mm, 1.0..=30.0)
                                        .suffix(" mm")
                                        .text("Scarf length"),
                                )
                                .changed();
                            changed |= ui
                                .add(
                                    egui::Slider::new(&mut self.scarf_steps, 4..=64)
                                        .text("Scarf steps"),
                                )
                                .changed();
                        }
                        if ui
                            .add(
                                egui::Slider::new(&mut self.gap_mm, 0.0..=20.0)
                                    .suffix(" mm")
                                    .text("Auto-arrange part gap"),
                            )
                            .changed()
                        {
                            self.queue_repack(false);
                        }
                    });
                });
            if changed {
                self.print_edits.dirty = true;
                self.mark_settings_stale();
            }
        });
    }

    fn filaments_page(&mut self, ctx: &egui::Context) {
        egui::CentralPanel::default().show(ctx, |ui| {
            let palette = UiPalette::from_visuals(ui.visuals());
            ui.horizontal(|ui| {
                ui.heading("Filaments");
                let mat_name = self
                    .catalog
                    .as_ref()
                    .map(|c| c.material_name(&self.material_id).to_string())
                    .unwrap_or_else(|| self.material_id.clone());
                ui.label(
                    RichText::new(format!("{mat_name} (on {})", self.machine_id))
                        .color(palette.muted_text),
                );
                if self.filament_edits.dirty {
                    ui.label(RichText::new("* unsaved changes").color(palette.warn_text));
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.button("Revert").clicked() {
                        self.sync_edits_from_catalog();
                        self.set_notice(Notice::Info("Reverted filament settings".to_string()));
                    }
                    if ui
                        .add(
                            egui::Button::new(
                                RichText::new("Save filament")
                                    .strong()
                                    .color(Color32::WHITE),
                            )
                            .fill(palette.primary_fill),
                        )
                        .clicked()
                    {
                        match save_filament_edits(
                            &self.config_dir,
                            &self.material_id,
                            &self.machine_id,
                            &self.filament_edits,
                        ) {
                            Ok(()) => {
                                self.reload_catalog();
                                self.sync_edits_from_catalog();
                                self.mark_settings_stale();
                                self.set_notice(Notice::Info(format!(
                                    "Saved {} to materials.toml",
                                    self.material_id
                                )));
                            }
                            Err(error) => self.set_notice(Notice::Error(error)),
                        }
                    }
                });
            });
            ui.separator();
            ui.add_space(6.0);
            let mut changed = false;
            egui::ScrollArea::vertical()
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    section_card(ui, palette, "Temperatures & Flow", |ui| {
                        changed |= ui
                            .add(
                                egui::Slider::new(
                                    &mut self.filament_edits.nozzle_temp_c,
                                    160..=320,
                                )
                                .suffix(" C")
                                .text("Nozzle temperature"),
                            )
                            .changed();
                        changed |= ui
                            .add(
                                egui::Slider::new(
                                    &mut self.filament_edits.first_layer_nozzle_temp_c,
                                    160..=320,
                                )
                                .suffix(" C")
                                .text("First layer nozzle"),
                            )
                            .changed();
                        changed |= ui
                            .add(
                                egui::Slider::new(&mut self.filament_edits.bed_temp_c, 0..=130)
                                    .suffix(" C")
                                    .text("Bed temperature"),
                            )
                            .changed();
                        changed |= ui
                            .add(
                                egui::Slider::new(
                                    &mut self.filament_edits.first_layer_bed_temp_c,
                                    0..=130,
                                )
                                .suffix(" C")
                                .text("First layer bed"),
                            )
                            .changed();
                        changed |= ui
                            .add(
                                egui::Slider::new(
                                    &mut self.filament_edits.max_volumetric_flow_mm3_s,
                                    2.0..=45.0,
                                )
                                .suffix(" mm3/s")
                                .text("Max volumetric flow"),
                            )
                            .changed();
                    });

                    section_card(ui, palette, "Cooling", |ui| {
                        changed |= ui
                            .add(
                                egui::Slider::new(&mut self.filament_edits.fan_min_pct, 0..=100)
                                    .suffix("%")
                                    .text("Min fan speed"),
                            )
                            .changed();
                        changed |= ui
                            .add(
                                egui::Slider::new(&mut self.filament_edits.fan_max_pct, 0..=100)
                                    .suffix("%")
                                    .text("Max fan speed"),
                            )
                            .changed();
                        changed |= ui
                            .add(
                                egui::Slider::new(&mut self.filament_edits.bridge_fan_pct, 0..=100)
                                    .suffix("%")
                                    .text("Bridge fan speed"),
                            )
                            .changed();
                        changed |= ui
                            .add(
                                egui::Slider::new(
                                    &mut self.filament_edits.disable_fan_first_layers,
                                    0..=10,
                                )
                                .text("Disable fan for first N layers"),
                            )
                            .changed();
                        changed |= ui
                            .add(
                                egui::Slider::new(
                                    &mut self.filament_edits.full_fan_speed_layer,
                                    0..=20,
                                )
                                .text("Full fan speed at layer"),
                            )
                            .changed();
                    });

                    section_card(
                        ui,
                        palette,
                        "Adhesion, Retraction & Support Interface",
                        |ui| {
                            changed |= ui
                                .add(
                                    egui::Slider::new(
                                        &mut self.filament_edits.retract_multiplier,
                                        0.2..=3.0,
                                    )
                                    .text("Retraction multiplier"),
                                )
                                .changed();
                            changed |= ui
                                .checkbox(
                                    &mut self.filament_edits.avoid_crossing_perimeters,
                                    "Avoid crossing perimeters",
                                )
                                .changed();
                            changed |= ui
                                .add(
                                    egui::Slider::new(
                                        &mut self.filament_edits.auto_brim_mm,
                                        0.0..=15.0,
                                    )
                                    .suffix(" mm")
                                    .text("Auto model brim"),
                                )
                                .changed();
                            changed |= ui
                                .add(
                                    egui::Slider::new(
                                        &mut self.filament_edits.first_layer_z_offset_mm,
                                        -0.2..=0.2,
                                    )
                                    .fixed_decimals(3)
                                    .suffix(" mm")
                                    .text("First layer Z offset"),
                                )
                                .changed();
                            changed |= ui
                                .checkbox(
                                    &mut self.filament_edits.use_retract_override,
                                    "Override retraction distance",
                                )
                                .changed();
                            if self.filament_edits.use_retract_override {
                                changed |= ui
                                    .add(
                                        egui::Slider::new(
                                            &mut self.filament_edits.retract_override_mm,
                                            0.0..=5.0,
                                        )
                                        .fixed_decimals(2)
                                        .suffix(" mm")
                                        .text("Retraction override"),
                                    )
                                    .changed();
                            }
                            changed |= ui
                                .checkbox(
                                    &mut self.filament_edits.use_linear_advance,
                                    "Emit Marlin Linear Advance (M900)",
                                )
                                .changed();
                            if self.filament_edits.use_linear_advance {
                                changed |= ui
                                    .add(
                                        egui::Slider::new(
                                            &mut self.filament_edits.linear_advance_k,
                                            0.0..=2.0,
                                        )
                                        .fixed_decimals(3)
                                        .text("Linear Advance K"),
                                    )
                                    .changed();
                            }
                            changed |= ui
                                .add(
                                    egui::Slider::new(
                                        &mut self.filament_edits.support_z_gap_mm,
                                        0.05..=0.60,
                                    )
                                    .suffix(" mm")
                                    .text("Support Z contact gap"),
                                )
                                .changed();
                            changed |= ui
                                .add(
                                    egui::Slider::new(
                                        &mut self.filament_edits.support_interface_layers,
                                        0..=6,
                                    )
                                    .text("Support interface layers"),
                                )
                                .changed();
                            changed |= ui
                                .add(
                                    egui::Slider::new(
                                        &mut self.filament_edits.support_interface_spacing_mm,
                                        0.2..=2.0,
                                    )
                                    .suffix(" mm")
                                    .text("Support interface spacing"),
                                )
                                .changed();
                        },
                    );
                });
            if changed {
                self.filament_edits.dirty = true;
            }
        });
    }

    fn printers_page(&mut self, ctx: &egui::Context) {
        egui::CentralPanel::default().show(ctx, |ui| {
            let palette = UiPalette::from_visuals(ui.visuals());
            ui.horizontal(|ui| {
                ui.heading("Printers");
                ui.label(
                    RichText::new(format!(
                        "{} ({} / {})",
                        self.machine_id, self.printer_edits.kinematics, self.printer_edits.firmware
                    ))
                    .color(palette.muted_text),
                );
                if self.printer_edits.dirty {
                    ui.label(RichText::new("* unsaved changes").color(palette.warn_text));
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.button("Revert").clicked() {
                        self.sync_edits_from_catalog();
                        self.set_notice(Notice::Info("Reverted printer profile".to_string()));
                    }
                    if ui.button("Save as new...").clicked() {
                        self.printer_edits.save_as_open = !self.printer_edits.save_as_open;
                    }
                    if ui
                        .add(
                            egui::Button::new(
                                RichText::new("Save printer").strong().color(Color32::WHITE),
                            )
                            .fill(palette.primary_fill),
                        )
                        .clicked()
                    {
                        match save_printer_edits(
                            &self.config_dir,
                            &self.machine_id,
                            &self.machine_id,
                            &self.printer_edits,
                        ) {
                            Ok(()) => {
                                self.reload_catalog();
                                self.sync_edits_from_catalog();
                                self.mark_settings_stale();
                                self.set_notice(Notice::Info(format!(
                                    "Saved {}.toml",
                                    self.machine_id
                                )));
                            }
                            Err(error) => self.set_notice(Notice::Error(error)),
                        }
                    }
                });
            });
            if self.printer_edits.save_as_open {
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    ui.label("New printer name:");
                    ui.text_edit_singleline(&mut self.printer_edits.save_as_name);
                    if ui.button("Create profile").clicked() {
                        let new_id = sanitize_profile_id(&self.printer_edits.save_as_name);
                        if new_id.is_empty() {
                            self.set_notice(Notice::Error(
                                "Enter a valid name for the new printer profile".to_string(),
                            ));
                        } else {
                            let mut copy = self.printer_edits.clone();
                            copy.name = self.printer_edits.save_as_name.trim().to_string();
                            match save_printer_edits(
                                &self.config_dir,
                                &self.machine_id,
                                &new_id,
                                &copy,
                            ) {
                                Ok(()) => {
                                    self.machine_id = new_id.clone();
                                    self.reload_catalog();
                                    self.sync_edits_from_catalog();
                                    self.printer_edits.save_as_open = false;
                                    self.set_notice(Notice::Info(format!(
                                        "Created new printer profile {new_id}.toml"
                                    )));
                                }
                                Err(error) => self.set_notice(Notice::Error(error)),
                            }
                        }
                    }
                });
            }
            ui.separator();
            ui.add_space(6.0);
            let mut changed = false;
            egui::ScrollArea::vertical()
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    section_card(ui, palette, "Extruder & Nozzle", |ui| {
                        ui.horizontal(|ui| {
                            ui.label("Display name");
                            changed |= ui
                                .text_edit_singleline(&mut self.printer_edits.name)
                                .changed();
                        });
                        changed |= ui
                            .add(
                                egui::Slider::new(
                                    &mut self.printer_edits.nozzle_diameter_mm,
                                    0.2..=1.2,
                                )
                                .suffix(" mm")
                                .text("Nozzle diameter"),
                            )
                            .changed();
                        changed |= ui
                            .add(
                                egui::Slider::new(
                                    &mut self.printer_edits.extrusion_width_mm,
                                    0.2..=1.5,
                                )
                                .suffix(" mm")
                                .text("Extrusion width"),
                            )
                            .changed();
                        changed |= ui
                            .add(
                                egui::Slider::new(
                                    &mut self.printer_edits.first_layer_extrusion_width_mm,
                                    0.2..=1.5,
                                )
                                .suffix(" mm")
                                .text("First layer extrusion width"),
                            )
                            .changed();
                        changed |= ui
                            .add(
                                egui::Slider::new(
                                    &mut self.printer_edits.first_layer_height_mm,
                                    0.10..=0.40,
                                )
                                .suffix(" mm")
                                .text("First layer height"),
                            )
                            .changed();
                        changed |= ui
                            .add(
                                egui::Slider::new(
                                    &mut self.printer_edits.min_layer_height_mm,
                                    0.04..=0.20,
                                )
                                .suffix(" mm")
                                .text("Min adaptive layer height"),
                            )
                            .changed();
                        changed |= ui
                            .add(
                                egui::Slider::new(
                                    &mut self.printer_edits.max_layer_height_mm,
                                    0.16..=0.60,
                                )
                                .suffix(" mm")
                                .text("Max adaptive layer height"),
                            )
                            .changed();
                        changed |= ui
                            .add(
                                egui::Slider::new(
                                    &mut self.printer_edits.max_volumetric_flow_mm3_s,
                                    4.0..=50.0,
                                )
                                .suffix(" mm3/s")
                                .text("Hotend max flow"),
                            )
                            .changed();
                        changed |= ui
                            .add(
                                egui::Slider::new(
                                    &mut self.printer_edits.base_retract_mm,
                                    0.0..=8.0,
                                )
                                .suffix(" mm")
                                .text("Base retraction"),
                            )
                            .changed();
                    });

                    section_card(ui, palette, "Motion, Arc Fitting & Z-Hop", |ui| {
                        changed |= ui
                            .add(
                                egui::Slider::new(
                                    &mut self.printer_edits.max_print_speed_mm_s,
                                    20.0..=400.0,
                                )
                                .suffix(" mm/s")
                                .text("Max print speed"),
                            )
                            .changed();
                        changed |= ui
                            .add(
                                egui::Slider::new(
                                    &mut self.printer_edits.travel_speed_mm_s,
                                    40.0..=500.0,
                                )
                                .suffix(" mm/s")
                                .text("Travel speed"),
                            )
                            .changed();
                        changed |= ui
                            .add(
                                egui::Slider::new(
                                    &mut self.printer_edits.max_speed_xy_mm_s,
                                    40.0..=600.0,
                                )
                                .suffix(" mm/s")
                                .text("Max XY velocity"),
                            )
                            .changed();
                        changed |= ui
                            .add(
                                egui::Slider::new(
                                    &mut self.printer_edits.max_speed_z_mm_s,
                                    2.0..=300.0,
                                )
                                .suffix(" mm/s")
                                .text("Max Z velocity"),
                            )
                            .changed();
                        changed |= ui
                            .add(
                                egui::Slider::new(
                                    &mut self.printer_edits.max_accel_mm_s2,
                                    200.0..=15000.0,
                                )
                                .suffix(" mm/s2")
                                .text("Max acceleration"),
                            )
                            .changed();
                        changed |= ui
                            .checkbox(
                                &mut self.printer_edits.use_adaptive_pa,
                                "Adaptive Pressure Advance (SET_PRESSURE_ADVANCE / M900)",
                            )
                            .changed();
                        if self.printer_edits.use_adaptive_pa {
                            for (label, val) in [
                                ("Outer wall PA", &mut self.printer_edits.pa_outer_wall),
                                ("Inner wall PA", &mut self.printer_edits.pa_inner_wall),
                                ("Infill PA", &mut self.printer_edits.pa_infill),
                                ("Overhang PA", &mut self.printer_edits.pa_overhang),
                                ("First layer PA", &mut self.printer_edits.pa_first_layer),
                            ] {
                                changed |= ui
                                    .add(
                                        egui::Slider::new(val, 0.0..=0.20)
                                            .fixed_decimals(3)
                                            .text(label),
                                    )
                                    .changed();
                            }
                            changed |= ui
                                .add(
                                    egui::Slider::new(
                                        &mut self.printer_edits.pa_smooth_time_s,
                                        0.010..=0.100,
                                    )
                                    .fixed_decimals(3)
                                    .suffix(" s")
                                    .text("PA smooth time (Klipper)"),
                                )
                                .changed();
                        }
                        changed |= ui
                            .checkbox(
                                &mut self.printer_edits.use_per_feature_accel,
                                "Per-feature acceleration (SET_VELOCITY_LIMIT / M204)",
                            )
                            .changed();
                        if self.printer_edits.use_per_feature_accel {
                            let cap = self.printer_edits.max_accel_mm_s2.max(50.0);
                            changed |= ui
                                .add(
                                    egui::Slider::new(
                                        &mut self.printer_edits.accel_outer_wall_mm_s2,
                                        50.0..=cap,
                                    )
                                    .fixed_decimals(0)
                                    .suffix(" mm/s2")
                                    .text("Outer wall accel"),
                                )
                                .changed();
                            changed |= ui
                                .add(
                                    egui::Slider::new(
                                        &mut self.printer_edits.accel_inner_wall_mm_s2,
                                        50.0..=cap,
                                    )
                                    .fixed_decimals(0)
                                    .suffix(" mm/s2")
                                    .text("Inner wall accel"),
                                )
                                .changed();
                            changed |= ui
                                .add(
                                    egui::Slider::new(
                                        &mut self.printer_edits.accel_infill_mm_s2,
                                        50.0..=cap,
                                    )
                                    .fixed_decimals(0)
                                    .suffix(" mm/s2")
                                    .text("Infill accel"),
                                )
                                .changed();
                            changed |= ui
                                .add(
                                    egui::Slider::new(
                                        &mut self.printer_edits.accel_first_layer_mm_s2,
                                        50.0..=cap,
                                    )
                                    .fixed_decimals(0)
                                    .suffix(" mm/s2")
                                    .text("First layer accel"),
                                )
                                .changed();
                            changed |= ui
                                .add(
                                    egui::Slider::new(
                                        &mut self.printer_edits.accel_overhang_mm_s2,
                                        50.0..=cap,
                                    )
                                    .fixed_decimals(0)
                                    .suffix(" mm/s2")
                                    .text("Overhang accel"),
                                )
                                .changed();
                        }
                        changed |= ui
                            .checkbox(
                                &mut self.printer_edits.arc_fitting_enabled,
                                "Enable G2/G3 arc fitting",
                            )
                            .changed();
                        if self.printer_edits.arc_fitting_enabled {
                            changed |= ui
                                .add(
                                    egui::Slider::new(
                                        &mut self.printer_edits.arc_chordal_tolerance_mm,
                                        0.002..=0.05,
                                    )
                                    .suffix(" mm")
                                    .text("Arc chordal tolerance"),
                                )
                                .changed();
                        }
                        let prev_zhop = self.printer_edits.zhop_type.clone();
                        egui::ComboBox::from_id_salt("pr-zhop-type")
                            .selected_text(&self.printer_edits.zhop_type)
                            .show_ui(ui, |ui| {
                                ui.selectable_value(
                                    &mut self.printer_edits.zhop_type,
                                    "normal".to_string(),
                                    "normal",
                                );
                                ui.selectable_value(
                                    &mut self.printer_edits.zhop_type,
                                    "slope".to_string(),
                                    "slope",
                                );
                                ui.selectable_value(
                                    &mut self.printer_edits.zhop_type,
                                    "spiral".to_string(),
                                    "spiral",
                                );
                            });
                        if self.printer_edits.zhop_type != prev_zhop {
                            changed = true;
                        }
                        changed |= ui
                            .add(
                                egui::Slider::new(
                                    &mut self.printer_edits.zhop_height_mm,
                                    0.0..=2.0,
                                )
                                .suffix(" mm")
                                .text("Z-hop height"),
                            )
                            .changed();
                        if self.printer_edits.zhop_type == "spiral" {
                            changed |= ui
                                .add(
                                    egui::Slider::new(
                                        &mut self.printer_edits.zhop_spiral_radius_mm,
                                        0.1..=5.0,
                                    )
                                    .fixed_decimals(2)
                                    .suffix(" mm")
                                    .text("Spiral hop radius"),
                                )
                                .changed();
                        }
                        changed |= ui
                            .checkbox(
                                &mut self.printer_edits.quantize_to_leadscrew,
                                "Quantize Z to leadscrew step",
                            )
                            .changed();
                        if self.printer_edits.quantize_to_leadscrew {
                            changed |= ui
                                .add(
                                    egui::Slider::new(
                                        &mut self.printer_edits.leadscrew_step_mm,
                                        0.005..=0.5,
                                    )
                                    .fixed_decimals(3)
                                    .suffix(" mm")
                                    .text("Leadscrew step"),
                                )
                                .changed();
                        }
                    });
                    section_card(ui, palette, "Part Cooling & CPAP", |ui| {
                        ui.horizontal(|ui| {
                            ui.label("Blower type");
                            changed |= ui
                                .text_edit_singleline(&mut self.printer_edits.cooling_type)
                                .changed();
                        });
                        if ui
                            .add(
                                egui::Slider::new(
                                    &mut self.printer_edits.max_power_cap_pct,
                                    1.0..=100.0,
                                )
                                .fixed_decimals(0)
                                .suffix("%")
                                .text("Max power cap"),
                            )
                            .changed()
                        {
                            if self.printer_edits.min_spin_floor_pct
                                >= self.printer_edits.max_power_cap_pct
                            {
                                self.printer_edits.min_spin_floor_pct =
                                    (self.printer_edits.max_power_cap_pct - 1.0).max(0.0);
                            }
                            changed = true;
                        }
                        let max_floor = (self.printer_edits.max_power_cap_pct - 1.0).max(0.0);
                        changed |= ui
                            .add(
                                egui::Slider::new(
                                    &mut self.printer_edits.min_spin_floor_pct,
                                    0.0..=max_floor,
                                )
                                .fixed_decimals(0)
                                .suffix("%")
                                .text("Min spin floor"),
                            )
                            .changed();
                        changed |= ui
                            .add(
                                egui::Slider::new(
                                    &mut self.printer_edits.overhang_boost_pct,
                                    0.0..=100.0,
                                )
                                .fixed_decimals(0)
                                .suffix("%")
                                .text("Overhang boost"),
                            )
                            .changed();
                        changed |= ui
                            .add(
                                egui::Slider::new(
                                    &mut self.printer_edits.fan_lead_time_ms,
                                    0.0..=2000.0,
                                )
                                .fixed_decimals(0)
                                .suffix(" ms")
                                .text("Fan lead time"),
                            )
                            .changed();
                        changed |= ui
                            .add(
                                egui::Slider::new(
                                    &mut self.printer_edits.min_layer_time_s,
                                    0.0..=60.0,
                                )
                                .fixed_decimals(1)
                                .suffix(" s")
                                .text("Min layer time (0 = off)"),
                            )
                            .changed();
                        if self.printer_edits.min_layer_time_s > 0.0 {
                            changed |= ui
                                .add(
                                    egui::Slider::new(
                                        &mut self.printer_edits.min_print_speed_mm_s,
                                        1.0..=100.0,
                                    )
                                    .fixed_decimals(1)
                                    .suffix(" mm/s")
                                    .text("Min slowdown speed"),
                                )
                                .changed();
                        }
                    });
                    section_card(ui, palette, "Bed Probe & Mesh", |ui| {
                        let prev_probe = self.printer_edits.probe_type.clone();
                        egui::ComboBox::from_id_salt("pr-probe-type")
                            .selected_text(&self.printer_edits.probe_type)
                            .show_ui(ui, |ui| {
                                ui.selectable_value(
                                    &mut self.printer_edits.probe_type,
                                    "none".to_string(),
                                    "none",
                                );
                                ui.selectable_value(
                                    &mut self.printer_edits.probe_type,
                                    "bltouch".to_string(),
                                    "bltouch",
                                );
                                ui.selectable_value(
                                    &mut self.printer_edits.probe_type,
                                    "eddy".to_string(),
                                    "eddy",
                                );
                            });
                        if self.printer_edits.probe_type != prev_probe {
                            if self.printer_edits.probe_type == "none" {
                                self.printer_edits.mesh_in_gcode = false;
                            }
                            changed = true;
                        }
                        if self.printer_edits.probe_type != "none" {
                            changed |= ui
                                .checkbox(
                                    &mut self.printer_edits.adaptive_mesh,
                                    "Adaptive bed mesh",
                                )
                                .changed();
                            changed |= ui
                                .checkbox(
                                    &mut self.printer_edits.mesh_in_gcode,
                                    "Emit mesh command in G-code",
                                )
                                .changed();
                            changed |= ui
                                .add(
                                    egui::Slider::new(
                                        &mut self.printer_edits.adaptive_margin_mm,
                                        0.0..=50.0,
                                    )
                                    .fixed_decimals(1)
                                    .suffix(" mm")
                                    .text("Adaptive mesh margin"),
                                )
                                .changed();
                        }
                    });

                    if self.printer_edits.has_network {
                        section_card(ui, palette, "Network & Dispatch", |ui| {
                            ui.label(
                                RichText::new(format!(
                                    "Protocol: {}",
                                    self.printer_edits.network_protocol
                                ))
                                .small()
                                .color(palette.muted_text),
                            );
                            ui.horizontal(|ui| {
                                ui.label("Host");
                                changed |= ui
                                    .text_edit_singleline(&mut self.printer_edits.network_host)
                                    .changed();
                            });
                            ui.horizontal(|ui| {
                                ui.label("Port");
                                changed |= ui
                                    .add(
                                        egui::DragValue::new(&mut self.printer_edits.network_port)
                                            .range(1..=65535),
                                    )
                                    .changed();
                            });
                            changed |= ui
                                .checkbox(
                                    &mut self.printer_edits.wake_on_upload,
                                    "Wake printer on upload",
                                )
                                .changed();
                            if self.printer_edits.wake_on_upload {
                                ui.horizontal(|ui| {
                                    ui.label("Power device");
                                    changed |= ui
                                        .text_edit_singleline(&mut self.printer_edits.power_device)
                                        .changed();
                                });
                            }
                            changed |= ui
                                .checkbox(
                                    &mut self.printer_edits.auto_start_print,
                                    "Auto-start print after upload",
                                )
                                .changed();
                        });
                    }
                });
            if changed {
                self.printer_edits.dirty = true;
            }
        });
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
        self.drain_dispatch();
        self.drain_status();
        self.poll_status(ctx);
        self.handle_drop(ctx);
        self.process_shortcuts(ctx);
        self.top_tab_bar(ctx);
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
            WorkspaceTab::Printers => {
                self.start_due_pack();
                self.printers_page(ctx);
            }
        }
        self.draw_output_browser(ctx);
        self.draw_save_window(ctx);
        self.draw_calibration_window(ctx);
        self.draw_drop_overlay(ctx);
        if self.pending_loads > 0 || self.packing || self.slicing {
            ctx.request_repaint_after(std::time::Duration::from_millis(50));
        }
        if let Some(due) = self.pack_due {
            ctx.request_repaint_after(due.saturating_duration_since(std::time::Instant::now()));
        }
    }

    fn on_exit(&mut self, gl: Option<&eframe::glow::Context>) {
        if let (Some(renderer), Some(gl)) = (&self.gl_renderer, gl) {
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
        camera_screen_offset, fit_transform, format_bytes, format_filament, format_slice_time,
        format_travel, network_destination, orbit_focus_from_pan, orbit_pan_for_focus,
        orientation_lines, prepare_saved_target, resolve_save_target, status_text,
        view_preset_for_key, SavePrompt, ViewPreset, BOTTOM_PITCH, FRONT_PITCH, PITCH_MAX,
        PITCH_MIN, SIDE_YAW, TOP_PITCH,
    };
    use eframe::egui;
    use slicebear_core::dispatch::PrinterStatus;
    use slicebear_core::placement::Orientation;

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

        prepare_saved_target(&old, &old).unwrap();
        assert!(old.exists(), "keeping the same path must not move the file");
        prepare_saved_target(&old, &target).unwrap();
        assert!(!old.exists(), "the old file must be removed after the copy");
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

        let error = prepare_saved_target(&old, &blocker.join("new.gcode")).unwrap_err();
        assert!(!error.is_empty());
        assert!(old.exists(), "a failed save must keep the source file");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn save_target_adds_an_extension_and_uses_the_saved_folder() {
        let prompt = SavePrompt {
            saved: std::path::PathBuf::from("/tmp/slicebear/old.gcode"),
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
    fn formats_a_slice_summary_in_readable_units() {
        assert_eq!(format_slice_time(75.2), "1 min 15 s");
        assert_eq!(format_slice_time(9.0), "9 s");
        assert_eq!(format_bytes(28_838_915), "28.8 MB");
        assert_eq!(format_filament(269_608.8), "269.6 m");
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
}
