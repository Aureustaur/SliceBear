//! Native eframe/egui application shell. All heavy work (mesh import, packing and
//! slicing) runs off the render thread; the UI only paints the latest state.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender};

use eframe::egui::{self, Align2, Color32, FontId, Id, LayerId, Order, RichText, Sense};
use slicebear_core::machine::Envelope;
use slicebear_core::mesh::Mesh;
use slicebear_core::placement::{merge_parts, pack_parts, PackedPart, DEFAULT_PART_GAP_MM};
use slicebear_core::{
    config, dispatch, slice_packed, DispatchReport, Machine, Overrides, Preset, SliceReport,
    SliceRequest,
};

use crate::preview::{draw_bed, BedShape, ToolpathPreview};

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

struct Stage5Settings<'a> {
    wall_ordering: &'a str,
    perimeter_engine: &'a str,
    reverse_on_odd_overhangs: bool,
    scarf_enabled: bool,
    seam_position: &'a str,
    scarf_length_mm: f64,
    scarf_steps: u32,
}

fn updated_stage5_profile(text: &str, settings: &Stage5Settings<'_>) -> Result<String, String> {
    let _: toml::Value =
        toml::from_str(text).map_err(|error| format!("Cannot parse printer profile: {error}"))?;
    let mut lines: Vec<String> = text.lines().map(str::to_string).collect();
    upsert_profile_key(
        &mut lines,
        "print",
        "wall_ordering",
        &format!("\"{}\"", settings.wall_ordering),
    )?;
    upsert_profile_key(
        &mut lines,
        "print",
        "perimeter_engine",
        &format!("\"{}\"", settings.perimeter_engine),
    )?;
    upsert_profile_key(
        &mut lines,
        "print",
        "reverse_on_odd_overhangs",
        &settings.reverse_on_odd_overhangs.to_string(),
    )?;
    upsert_profile_key(
        &mut lines,
        "seam",
        "enabled",
        &settings.scarf_enabled.to_string(),
    )?;
    upsert_profile_key(
        &mut lines,
        "seam",
        "position",
        &format!("\"{}\"", settings.seam_position),
    )?;
    upsert_profile_key(
        &mut lines,
        "seam",
        "scarf_length_mm",
        &settings.scarf_length_mm.to_string(),
    )?;
    upsert_profile_key(
        &mut lines,
        "seam",
        "scarf_steps",
        &settings.scarf_steps.to_string(),
    )?;
    let updated = format!("{}\n", lines.join("\n"));
    let _: toml::Value = toml::from_str(&updated)
        .map_err(|error| format!("Updated printer profile is invalid: {error}"))?;
    Ok(updated)
}

fn upsert_profile_key(
    lines: &mut Vec<String>,
    section: &str,
    key: &str,
    value: &str,
) -> Result<(), String> {
    let header = format!("[{section}]");
    let Some(start) = lines.iter().position(|line| line.trim() == header) else {
        if section == "print" {
            return Err("Printer profile is missing its [print] table".to_string());
        }
        if lines.last().is_some_and(|line| !line.trim().is_empty()) {
            lines.push(String::new());
        }
        lines.push(header);
        lines.push(format!("{key} = {value}"));
        return Ok(());
    };
    let end = lines
        .iter()
        .enumerate()
        .skip(start + 1)
        .find(|(_, line)| {
            let trimmed = line.trim();
            trimmed.starts_with('[') && trimmed.ends_with(']')
        })
        .map(|(index, _)| index)
        .unwrap_or(lines.len());
    if let Some(index) = (start + 1..end).find(|index| {
        lines[*index]
            .split_once('=')
            .is_some_and(|(left, _)| left.trim() == key)
    }) {
        let line = &lines[index];
        let indent = &line[..line.len() - line.trim_start().len()];
        let comment = line
            .find('#')
            .map(|at| format!(" {}", &line[at..]))
            .unwrap_or_default();
        lines[index] = format!("{indent}{key} = {value}{comment}");
    } else {
        lines.insert(end, format!("{key} = {value}"));
    }
    Ok(())
}

#[derive(Clone)]
enum Notice {
    Info(String),
    Error(String),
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
    pack_error: Option<String>,
    preview: Option<ToolpathPreview>,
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
    slice_seq: u64,
    save_prompt: Option<SavePrompt>,
    dispatch_rx: Option<Receiver<DispatchMessage>>,
    dispatch_saved: Option<PathBuf>,
    browse_open: bool,
    browse_dir: PathBuf,
    browse_name: String,
    settings_stale: bool,
    settings_version: u64,
    slice_settings_version: u64,
    show_layers: bool,
    layers_3d: bool,
    show_travel: bool,
    undo: Option<UndoAction>,
    focus_add_path: bool,
    notice: Option<Notice>,
}

impl SliceBearApp {
    fn save_stage5_profile(&self) -> Result<(), String> {
        let path = config::machine_path(&self.config_dir, &self.machine_id)
            .map_err(|error| error.to_string())?;
        let text = std::fs::read_to_string(&path)
            .map_err(|error| format!("Cannot read {}: {error}", path.display()))?;
        let permissions = std::fs::metadata(&path)
            .map_err(|error| format!("Cannot inspect {}: {error}", path.display()))?
            .permissions();
        let serialized = updated_stage5_profile(
            &text,
            &Stage5Settings {
                wall_ordering: &self.wall_ordering,
                perimeter_engine: &self.perimeter_engine,
                reverse_on_odd_overhangs: self.reverse_on_odd_overhangs,
                scarf_enabled: self.scarf_seams,
                seam_position: &self.seam_position,
                scarf_length_mm: self.scarf_length_mm,
                scarf_steps: self.scarf_steps,
            },
        )
        .map_err(|error| format!("{}: {error}", path.display()))?;
        let temporary = path.with_extension("toml.tmp");
        std::fs::write(&temporary, serialized)
            .map_err(|error| format!("Cannot write {}: {error}", temporary.display()))?;
        if let Err(error) = std::fs::set_permissions(&temporary, permissions) {
            let _ = std::fs::remove_file(&temporary);
            return Err(format!(
                "Cannot preserve permissions on {}: {error}",
                path.display()
            ));
        }
        if let Err(error) = std::fs::rename(&temporary, &path) {
            let _ = std::fs::remove_file(&temporary);
            return Err(format!("Cannot replace {}: {error}", path.display()));
        }
        Ok(())
    }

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
            pack_error: None,
            preview: None,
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
            slice_seq: 0,
            save_prompt: None,
            dispatch_rx: None,
            dispatch_saved: None,
            browse_open: false,
            browse_dir: std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")),
            browse_name: "slicebear-output.gcode".to_string(),
            settings_stale: false,
            settings_version: 0,
            slice_settings_version: 0,
            show_layers: false,
            layers_3d: true,
            show_travel: true,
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
                            self.packed = parts;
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

    fn slice_target(&self) -> Option<PathBuf> {
        let text = self.output.trim();
        if text.is_empty() {
            return None;
        }
        let path = PathBuf::from(text);
        path.file_name().is_some().then_some(path)
    }

    fn request_slice(&mut self, ctx: &egui::Context) {
        if self.slicing {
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
        self.start_slice(ctx, output);
    }

    fn start_slice(&mut self, ctx: &egui::Context, output: PathBuf) {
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
        let mesh = match merge_parts(&self.packed) {
            Ok(mesh) => mesh,
            Err(error) => {
                self.set_notice(Notice::Error(error.to_string()));
                return;
            }
        };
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
                adaptive: self.adaptive,
                supports: self.supports,
                wall_ordering: Some(self.wall_ordering.clone()),
                perimeter_engine: Some(self.perimeter_engine.clone()),
                reverse_on_odd_overhangs: Some(self.reverse_on_odd_overhangs),
                scarf_seams: Some(self.scarf_seams),
                scarf_length_mm: Some(self.scarf_length_mm),
                scarf_steps: Some(self.scarf_steps),
                seam_position: Some(self.seam_position.clone()),
                ..Overrides::default()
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
            let result = slice_packed(&request, mesh, name)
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

    fn drain_slice(&mut self) {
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
                        // The top layer is often a small feature. Start at the first
                        // layer with a path so the whole footprint is visible after a slice.
                        self.layer = preview
                            .layers
                            .iter()
                            .position(|layer| !layer.segments.is_empty())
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
                        self.save_prompt = Some(SavePrompt {
                            saved: target.clone(),
                            target: target.display().to_string(),
                            error: None,
                        });
                        self.report = Some(report);
                        self.preview = Some(preview);
                        self.show_layers = true;
                        self.settings_stale = self.settings_version != self.slice_settings_version;
                        self.fit_view(self.bed());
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
        let mut clear = false;
        let mut reload = false;
        let mut reset_view = false;
        let mut remove_part = None;
        egui::SidePanel::left("controls")
            .resizable(true)
            .default_width(340.0)
            .show(ctx, |ui| {
                ui.spacing_mut().item_spacing.y = 5.0;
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
                    .max_height((ui.available_height() - 154.0).max(180.0))
                    .show(ui, |ui| {
                if let Some(catalog) = &self.catalog {
                    let mut machine_changed = false;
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
                    if machine_changed {
                        reset_view = true;
                        if let Some(machine) = catalog.machine(&self.machine_id) {
                            self.wall_ordering = machine.profile.print.wall_ordering.clone();
                            self.perimeter_engine = machine.profile.print.perimeter_engine.clone();
                            self.reverse_on_odd_overhangs =
                                machine.profile.print.reverse_on_odd_overhangs;
                            self.scarf_seams = machine.profile.seam.enabled;
                            self.scarf_length_mm = machine.profile.seam.scarf_length_mm;
                            self.scarf_steps = machine.profile.seam.scarf_steps;
                            self.seam_position = machine.profile.seam.position.clone();
                        }
                    }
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
                    if self.material_id != previous_material {
                        self.mark_settings_stale();
                    }
                } else if let Some(error) = &self.catalog_error {
                    ui.colored_label(Color32::from_rgb(255, 120, 120), error);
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
                    self.mark_settings_stale();
                }
                ui.add_space(8.0);
                if ui
                    .checkbox(&mut self.auto_prepare, "Smart Auto-Prepare")
                    .on_hover_text("Auto-orient each part, then pack the plate")
                    .changed()
                {
                    repack = true;
                    self.pack_fit = true;
                }
                if self.auto_prepare {
                    ui.label(
                        RichText::new("Overhang minimization + bed-contact scoring")
                            .small()
                            .color(Color32::from_gray(145)),
                    );
                }
                if ui
                    .checkbox(&mut self.adaptive, "Adaptive layer height")
                    .changed()
                {
                    self.mark_settings_stale();
                }
                if ui.checkbox(&mut self.supports, "Tree supports").changed() {
                    self.mark_settings_stale();
                }
                ui.label(RichText::new("Wall order").small());
                let previous_wall = self.wall_ordering.clone();
                egui::ComboBox::from_id_salt("wall-ordering")
                    .width(ui.available_width() - 8.0)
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
                            "Innermost, outermost, remaining",
                        );
                    });
                if self.wall_ordering != previous_wall {
                    self.mark_settings_stale();
                }
                ui.label(RichText::new("Perimeter engine").small());
                let previous_engine = self.perimeter_engine.clone();
                egui::ComboBox::from_id_salt("perimeter-engine")
                    .width(ui.available_width() - 8.0)
                    .selected_text(if self.perimeter_engine == "arachne" {
                        "Experimental thin walls"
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
                            "Experimental thin walls",
                        );
                    });
                if self.perimeter_engine != previous_engine {
                    self.mark_settings_stale();
                }
                if ui
                    .checkbox(
                        &mut self.reverse_on_odd_overhangs,
                        "Reverse odd-layer overhang walls",
                    )
                    .changed()
                {
                    self.mark_settings_stale();
                }
                if ui
                    .checkbox(&mut self.scarf_seams, "Scarf seams (experimental)")
                    .changed()
                {
                    self.mark_settings_stale();
                }
                if self.scarf_seams {
                    ui.label(RichText::new("Seam position").small());
                    let previous_seam = self.seam_position.clone();
                    egui::ComboBox::from_id_salt("seam-position")
                        .width(ui.available_width() - 8.0)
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
                    if self.seam_position != previous_seam {
                        self.mark_settings_stale();
                    }
                    if ui
                        .add(
                            egui::Slider::new(&mut self.scarf_length_mm, 1.0..=30.0)
                                .text("Scarf length (mm)"),
                        )
                        .changed()
                    {
                        self.mark_settings_stale();
                    }
                    if ui
                        .add(egui::Slider::new(&mut self.scarf_steps, 4..=64).text("Scarf steps"))
                        .changed()
                    {
                        self.mark_settings_stale();
                    }
                }
                if ui.button("Save settings to profile").clicked() {
                    match self.save_stage5_profile() {
                        Ok(()) => {
                            self.reload_catalog();
                            self.set_notice(Notice::Info(format!(
                                "Saved settings to {}",
                                self.machine_id
                            )));
                        }
                        Err(error) => self.set_notice(Notice::Error(error)),
                    }
                }
                ui.add_space(2.0);
                let gap = ui.add(egui::Slider::new(&mut self.gap_mm, 0.0..=20.0).text("Part gap (mm)"));
                if gap.changed() {
                    repack = true;
                }
                ui.add_space(8.0);
                ui.separator();
                ui.add_space(8.0);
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
                    });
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
                if self.slicing {
                    ui.horizontal(|ui| {
                        if ui
                            .add_enabled(
                                !self.slice_canceled,
                                egui::Button::new(if self.slice_canceled {
                                    "Cancelling..."
                                } else {
                                    "Cancel slice"
                                })
                                .min_size(egui::vec2(ui.available_width() * 0.55, 34.0)),
                            )
                            .clicked()
                        {
                            self.cancel_slice();
                        }
                        if let Some(started) = self.slice_started {
                            ui.label(
                                RichText::new(format!("{:.0}s", started.elapsed().as_secs_f32()))
                                    .small()
                                    .color(Color32::from_gray(155)),
                            );
                        }
                    });
                } else if ui
                    .add_enabled(
                        !self.packing
                            && !self.models.is_empty()
                            && self.pack_error.is_none(),
                        egui::Button::new("Slice plate")
                            .min_size(egui::vec2(ui.available_width(), 34.0)),
                    )
                    .on_hover_text("Slice the packed plate (Ctrl+Enter)")
                    .clicked()
                {
                    slice = true;
                }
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
            self.refresh_auto_output();
            self.report = None;
            self.slice_elapsed_secs = None;
            self.preview = None;
            self.show_layers = false;
            self.settings_stale = false;
            self.pack_error = None;
            self.set_notice(Notice::Info("Plate cleared".to_string()));
        }
        if let Some(index) = remove_part {
            if self.slicing {
                self.set_notice(Notice::Error(
                    "Cancel the slice before changing the plate".to_string(),
                ));
            } else if index < self.models.len() {
                let model = self.models.remove(index);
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
                } else {
                    "Drag orbit  ·  Shift/right-drag pan  ·  Wheel zoom  ·  Keys 0/1/3/4/5"
                };
                ui.label(RichText::new(hint).small().color(Color32::from_gray(125)));
            });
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
                if response.dragged_by(egui::PointerButton::Primary) {
                    let delta = ui.input(|input| input.pointer.delta());
                    let shift = ui.input(|input| input.modifiers.shift);
                    if is_3d && !shift {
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
                    self.orbit_focus = None;
                }
                if response.double_clicked() {
                    self.reset_view(bed);
                }
            }
            if show_layers {
                if let Some(preview) = &self.preview {
                    if self.layers_3d {
                        crate::preview::draw_toolpath_3d(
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
                        );
                    }
                }
            } else if !self.packed.is_empty() {
                crate::preview::draw_meshes_3d(
                    ui.ctx(),
                    &painter,
                    rect,
                    bed,
                    &self.packed,
                    self.selected,
                    self.view_yaw,
                    self.view_pitch,
                    self.view_zoom,
                    self.view_pan,
                );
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
                    });
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new("● Arc")
                                .small()
                                .color(Color32::from_rgb(108, 210, 255)),
                        );
                        ui.label(
                            RichText::new("● Line")
                                .small()
                                .color(Color32::from_rgb(255, 174, 82)),
                        );
                        ui.label(
                            RichText::new("● Hop")
                                .small()
                                .color(Color32::from_rgb(176, 132, 220)),
                        );
                        ui.label(
                            RichText::new("● Travel")
                                .small()
                                .color(Color32::from_rgb(115, 150, 180)),
                        );
                        ui.checkbox(&mut self.show_travel, "Show travel");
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
        let (fit, add, slice, remove, escape) = ctx.input(|input| {
            (
                !input.modifiers.ctrl
                    && !input.modifiers.command
                    && input.key_pressed(egui::Key::F),
                (input.modifiers.ctrl || input.modifiers.command)
                    && input.key_pressed(egui::Key::O),
                (input.modifiers.ctrl || input.modifiers.command)
                    && input.key_pressed(egui::Key::Enter),
                input.key_pressed(egui::Key::Delete) || input.key_pressed(egui::Key::Backspace),
                input.key_pressed(egui::Key::Escape),
            )
        });
        if escape {
            self.notice = None;
        }
        if fit {
            self.fit_view(self.bed());
        }
        if add {
            self.focus_add_path = true;
        }
        if slice {
            self.request_slice(ctx);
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
        self.drain_slice();
        self.drain_dispatch();
        self.handle_drop(ctx);
        self.process_shortcuts(ctx);
        let (repack, slice, _, _) = self.side_panel(ctx);
        if repack {
            self.queue_repack(false);
        }
        if slice {
            self.request_slice(ctx);
        }
        self.start_due_pack();
        self.central_panel(ctx);
        self.draw_output_browser(ctx);
        self.draw_save_window(ctx);
        self.draw_drop_overlay(ctx);
        if self.pending_loads > 0 || self.packing || self.slicing {
            ctx.request_repaint_after(std::time::Duration::from_millis(50));
        }
        if let Some(due) = self.pack_due {
            ctx.request_repaint_after(due.saturating_duration_since(std::time::Instant::now()));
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
        prepare_saved_target, resolve_save_target, updated_stage5_profile, view_preset_for_key,
        SavePrompt, Stage5Settings, ViewPreset, BOTTOM_PITCH, FRONT_PITCH, PITCH_MAX, PITCH_MIN,
        SIDE_YAW, TOP_PITCH,
    };
    use eframe::egui;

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

    #[test]
    fn stage5_profile_save_round_trips_order_and_scarf_settings() {
        let source =
            std::fs::read_to_string(slicebear_core::paths::config_file("bearpole.toml")).unwrap();
        let saved = updated_stage5_profile(
            &source,
            &Stage5Settings {
                wall_ordering: "inner_outer_inner",
                perimeter_engine: "arachne",
                reverse_on_odd_overhangs: true,
                scarf_enabled: true,
                seam_position: "rear",
                scarf_length_mm: 16.0,
                scarf_steps: 20,
            },
        )
        .unwrap();
        let profile: toml::Value = toml::from_str(&saved).unwrap();
        assert_eq!(
            profile["print"]["wall_ordering"].as_str(),
            Some("inner_outer_inner")
        );
        assert_eq!(
            profile["print"]["perimeter_engine"].as_str(),
            Some("arachne")
        );
        assert_eq!(
            profile["print"]["reverse_on_odd_overhangs"].as_bool(),
            Some(true)
        );
        assert_eq!(profile["seam"]["enabled"].as_bool(), Some(true));
        assert_eq!(profile["seam"]["position"].as_str(), Some("rear"));
        assert_eq!(
            profile["seam"]["scarf_length_mm"]
                .as_float()
                .or_else(|| profile["seam"]["scarf_length_mm"]
                    .as_integer()
                    .map(|n| n as f64)),
            Some(16.0)
        );
        assert_eq!(profile["seam"]["scarf_steps"].as_integer(), Some(20));
        assert!(profile["machine"]["id"].as_str().is_some());
    }

    #[test]
    fn stage5_profile_save_preserves_unrelated_comments_and_fields() {
        let source = "[print]\nwall_ordering = \"inner_outer\" # keep this note\nperimeters = 4\n";
        let saved = updated_stage5_profile(
            source,
            &Stage5Settings {
                wall_ordering: "outer_inner",
                perimeter_engine: "classic",
                reverse_on_odd_overhangs: false,
                scarf_enabled: false,
                seam_position: "aligned",
                scarf_length_mm: 10.0,
                scarf_steps: 12,
            },
        )
        .unwrap();
        assert!(saved.contains("wall_ordering = \"outer_inner\" # keep this note"));
        assert!(saved.contains("perimeters = 4"));
        let profile: toml::Value = toml::from_str(&saved).unwrap();
        assert_eq!(profile["seam"]["position"].as_str(), Some("aligned"));
    }
}
