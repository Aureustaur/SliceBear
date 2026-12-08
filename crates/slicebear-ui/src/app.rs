//! Native eframe/egui application shell. All heavy work (mesh import, packing and
//! slicing) runs off the render thread; the UI only paints the latest state.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender};

use eframe::egui::{self, Align2, Color32, FontId, Id, LayerId, Order, RichText, Sense};
use slicebear_core::machine::Envelope;
use slicebear_core::mesh::Mesh;
use slicebear_core::placement::{merge_parts, pack_parts, PackedPart, DEFAULT_PART_GAP_MM};
use slicebear_core::{config, slice_packed, Machine, Overrides, Preset, SliceReport, SliceRequest};

use crate::preview::{draw_bed, BedShape, ToolpathPreview};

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
    view_rect: egui::Rect,
    gap_mm: f64,
    output: String,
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
    slice_rx: Option<Receiver<SliceMessage>>,
    slicing: bool,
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
            view_rect: egui::Rect::NOTHING,
            gap_mm: DEFAULT_PART_GAP_MM,
            output,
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
            slice_rx: None,
            slicing: false,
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

    /// The packed copy of the model that is selected in the Models list. Packing can
    /// reorder parts, so match by name and then by occurrence for duplicate names.
    fn selected_packed_part(&self) -> Option<&PackedPart> {
        let index = self.selected?;
        let name = self.models.get(index)?.name();
        let occurrence = self.models[..index]
            .iter()
            .filter(|model| model.name() == name)
            .count();
        self.packed
            .iter()
            .filter(|part| part.name == name)
            .nth(occurrence)
    }

    /// Zoom so the loaded part, or the sliced toolpath, fills most of the canvas.
    fn fit_view(&mut self, bed: BedShape) {
        let bounds = if let Some(preview) = &self.preview {
            preview
                .bounds
                .map(|b| ([b[0], b[1], 0.0], [b[2], b[3], 0.0]))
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
        let (zoom, pan) = fit_transform(
            bounds,
            bed,
            self.preview.is_some(),
            self.view_rect,
            self.view_yaw,
            self.view_pitch,
        );
        self.view_zoom = zoom;
        self.view_pan = pan;
    }

    /// Zoom and centre the model selected in the Models list.
    fn fit_selected(&mut self, bed: BedShape) {
        let Some((min, max)) = self.selected_packed_part().map(|part| part.mesh.bounds()) else {
            return;
        };
        let (zoom, pan) = fit_transform(
            (min, max),
            bed,
            self.preview.is_some(),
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
        self.fit_view(bed);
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
    }

    fn repack(&mut self) {
        self.packed.clear();
        self.pack_error = None;
        self.report = None;
        self.preview = None;
        self.layer = 0;
        if self.models.is_empty() {
            return;
        }
        let Some(catalog) = &self.catalog else {
            self.pack_error = self.catalog_error.clone();
            return;
        };
        let Some(machine) = catalog.machine(&self.machine_id) else {
            self.pack_error = Some(format!("unknown machine '{}'", self.machine_id));
            return;
        };
        let models = self
            .models
            .iter()
            .map(|model| (model.name(), model.mesh.clone()))
            .collect();
        match pack_parts(models, machine, self.gap_mm, self.auto_prepare) {
            Ok(parts) => self.packed = parts,
            Err(error) => self.pack_error = Some(error.to_string()),
        }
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
                self.notice = Some(Notice::Info(format!(
                    "Reloaded profiles from {}",
                    self.config_dir.display()
                )));
                self.repack();
            }
            Err(error) => {
                self.catalog = None;
                self.catalog_error = Some(error.clone());
                self.notice = Some(Notice::Error(error));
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
            self.notice = Some(Notice::Info(format!(
                "Loading {accepted} mesh{}...",
                if accepted == 1 { "" } else { "es" }
            )));
        }
        if !rejected.is_empty() {
            self.notice = Some(Notice::Error(format!(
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
                    self.notice = Some(Notice::Info(format!("Loaded {}", model.name())));
                    self.models.push(model);
                    self.selected = Some(self.models.len() - 1);
                    changed = true;
                }
                Ok(Err(error)) => {
                    self.pending_loads = self.pending_loads.saturating_sub(1);
                    self.notice = Some(Notice::Error(error));
                }
                Err(mpsc::TryRecvError::Empty) => break,
                Err(mpsc::TryRecvError::Disconnected) => break,
            }
        }
        if changed {
            self.repack();
            self.fit_view(self.bed());
        }
    }

    fn start_slice(&mut self, ctx: &egui::Context) {
        if self.slicing {
            return;
        }
        if self.models.is_empty() {
            self.notice = Some(Notice::Error("Add a model before slicing".to_string()));
            return;
        }
        if !self.packed.is_empty() && self.pack_error.is_none() {
            // The pack is current.
        } else if self.packed.is_empty() {
            self.repack();
        }
        if self.packed.is_empty() {
            self.notice = Some(Notice::Error(
                self.pack_error
                    .clone()
                    .unwrap_or_else(|| "The build plate is empty".to_string()),
            ));
            return;
        }
        let mesh = match merge_parts(&self.packed) {
            Ok(mesh) => mesh,
            Err(error) => {
                self.notice = Some(Notice::Error(error.to_string()));
                return;
            }
        };
        let output = PathBuf::from(&self.output);
        if let Some(parent) = output
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
        {
            if let Err(error) = std::fs::create_dir_all(parent) {
                self.notice = Some(Notice::Error(format!(
                    "Cannot create {}: {error}",
                    parent.display()
                )));
                return;
            }
        }
        let request = SliceRequest {
            model: self.models[0].path.clone(),
            config_dir: self.config_dir.clone(),
            machine_id: self.machine_id.clone(),
            material_id: self.material_id.clone(),
            preset: self.preset,
            output: output.clone(),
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
        self.report = None;
        self.preview = None;
        self.notice = Some(Notice::Info(format!(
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

    fn drain_slice(&mut self) {
        let Some(receiver) = &self.slice_rx else {
            return;
        };
        match receiver.try_recv() {
            Ok(Ok((report, preview))) => {
                self.layer = preview.layers.len().saturating_sub(1);
                self.notice = Some(Notice::Info(format!(
                    "Wrote {} ({} layers)",
                    report.output.display(),
                    report.layers
                )));
                self.report = Some(report);
                self.preview = Some(preview);
                // Start the layer view on the whole toolpath instead of inheriting a
                // close 3D camera that could clip most of the layer.
                self.fit_view(self.bed());
                self.slice_rx = None;
                self.slicing = false;
            }
            Ok(Err(error)) => {
                self.notice = Some(Notice::Error(error));
                self.slice_rx = None;
                self.slicing = false;
            }
            Err(mpsc::TryRecvError::Empty) => {}
            Err(mpsc::TryRecvError::Disconnected) => {
                self.notice = Some(Notice::Error("The slicing worker stopped".to_string()));
                self.slice_rx = None;
                self.slicing = false;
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
            self.notice = Some(Notice::Error(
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
                ui.add_space(8.0);
                ui.heading(RichText::new("SliceBear").size(28.0).strong());
                ui.label(
                    RichText::new("Native desktop slicer  |  deterministic G-code")
                        .small()
                        .color(Color32::from_gray(150)),
                );
                ui.add_space(10.0);
                ui.separator();
                ui.add_space(8.0);
                egui::ScrollArea::vertical()
                    .auto_shrink([false, false])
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
                    egui::ComboBox::from_id_salt("material-select")
                        .width(ui.available_width() - 8.0)
                        .selected_text(catalog.material_name(&self.material_id))
                        .show_ui(ui, |ui| {
                            for choice in &catalog.materials {
                                ui.selectable_value(&mut self.material_id, choice.id.clone(), &choice.name);
                            }
                        });
                } else if let Some(error) = &self.catalog_error {
                    ui.colored_label(Color32::from_rgb(255, 120, 120), error);
                }

                ui.add_space(6.0);
                ui.label(RichText::new("Preset").strong());
                egui::ComboBox::from_id_salt("preset-select")
                    .width(ui.available_width() - 8.0)
                    .selected_text(preset_label(self.preset))
                    .show_ui(ui, |ui| {
                        for preset in Preset::ALL {
                            ui.selectable_value(&mut self.preset, preset, preset_label(preset));
                        }
                    });
                ui.add_space(8.0);
                if ui
                    .checkbox(&mut self.auto_prepare, "Smart Auto-Prepare")
                    .on_hover_text("Auto-orient each part, then pack the plate")
                    .changed()
                {
                    repack = true;
                }
                if self.auto_prepare {
                    ui.label(
                        RichText::new("Overhang minimization + bed-contact scoring")
                            .small()
                            .color(Color32::from_gray(145)),
                    );
                }
                if ui.checkbox(&mut self.adaptive, "Adaptive layer height").changed() {
                    self.report = None;
                    self.preview = None;
                }
                ui.checkbox(&mut self.supports, "Tree supports");
                ui.label(RichText::new("Wall order").small());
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
                ui.label(RichText::new("Perimeter engine").small());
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
                ui.checkbox(
                    &mut self.reverse_on_odd_overhangs,
                    "Reverse odd-layer overhang walls",
                );
                ui.checkbox(&mut self.scarf_seams, "Scarf seams (experimental)");
                if self.scarf_seams {
                    ui.label(RichText::new("Seam position").small());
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
                    ui.add(
                        egui::Slider::new(&mut self.scarf_length_mm, 1.0..=30.0)
                            .text("Scarf length (mm)"),
                    );
                    ui.add(
                        egui::Slider::new(&mut self.scarf_steps, 4..=64)
                            .text("Scarf steps"),
                    );
                }
                if ui.button("Save settings to profile").clicked() {
                    match self.save_stage5_profile() {
                        Ok(()) => {
                            self.reload_catalog();
                            self.notice = Some(Notice::Info(format!(
                                "Saved settings to {}",
                                self.machine_id
                            )));
                        }
                        Err(error) => self.notice = Some(Notice::Error(error)),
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
                    if let Some(index) = remove_part.take() {
                        if index < self.models.len() {
                            self.models.remove(index);
                            self.selected = self.models.len().checked_sub(1);
                            repack = true;
                        }
                    }
                    ui.horizontal(|ui| {
                        if ui.button("Remove selected").clicked() {
                            if let Some(index) = self.selected.take() {
                                if index < self.models.len() {
                                    self.models.remove(index);
                                    self.selected = self.models.len().checked_sub(1);
                                    repack = true;
                                }
                            }
                        }
                        if ui.button("Clear plate").clicked() {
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
                    let add = ui.button("Add").clicked();
                    if add || (response.lost_focus() && ui.input(|input| input.key_pressed(egui::Key::Enter))) {
                        let path = PathBuf::from(self.add_path.trim());
                        if !self.add_path.trim().is_empty() {
                            self.add_path.clear();
                            self.add_files(vec![path], ctx);
                        }
                    }
                });
                ui.add_space(8.0);
                ui.separator();
                ui.add_space(8.0);
                ui.label(RichText::new("Output").strong());
                ui.text_edit_singleline(&mut self.output);
                ui.add_space(8.0);
                if ui
                    .add_enabled(
                        !self.slicing && !self.models.is_empty() && self.pack_error.is_none(),
                        egui::Button::new(if self.slicing { "Slicing..." } else { "Slice plate" }).min_size(egui::vec2(ui.available_width(), 34.0)),
                    )
                    .clicked()
                {
                    slice = true;
                }
                if ui.button("Reload profiles").clicked() {
                    reload = true;
                }
                if let Some(error) = &self.pack_error {
                    ui.add_space(6.0);
                    ui.colored_label(Color32::from_rgb(255, 125, 125), error);
                }
                if let Some(notice) = &self.notice {
                    ui.add_space(6.0);
                    let (color, text) = match notice {
                        Notice::Info(text) => (Color32::from_rgb(139, 196, 148), text),
                        Notice::Error(text) => (Color32::from_rgb(255, 125, 125), text),
                    };
                    ui.colored_label(color, text);
                }
                if let Some(report) = &self.report {
                    ui.add_space(10.0);
                    ui.separator();
                    ui.add_space(6.0);
                    ui.label(RichText::new("Last slice").strong());
                    ui.label(format!("{} layers", report.layers));
                    ui.label(format!(
                        "Layer height {:.3}-{:.3} mm{}",
                        report.layer_height_min_mm,
                        report.layer_height_max_mm,
                        if report.adaptive { " (adaptive)" } else { "" }
                    ));
                    ui.label(format!(
                        "{:.1} mm filament  |  {:.1} mm travel",
                        report.stats.filament_mm, report.stats.travel_mm
                    ));
                    ui.label(format!("{} bytes", report.output_bytes));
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
            });
        if clear {
            self.models.clear();
            self.selected = None;
            self.packed.clear();
            self.report = None;
            self.preview = None;
            self.pack_error = None;
            self.notice = Some(Notice::Info("Plate cleared".to_string()));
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
                    if let Some(preview) = &self.preview {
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
            ui.add_space(4.0);
            let bed = self.bed();
            ui.horizontal(|ui| {
                ui.label(RichText::new("View").strong());
                if ui.button("Fit").clicked() {
                    self.fit_view(bed);
                }
                let can_fit_selected = self.selected_packed_part().is_some();
                if ui
                    .add_enabled(can_fit_selected, egui::Button::new("Fit selected"))
                    .on_hover_text("Zoom and centre the model selected in the Models list")
                    .clicked()
                {
                    self.fit_selected(bed);
                }
                if ui.button("Reset").clicked() {
                    self.reset_view(bed);
                }
                if self.preview.is_none() {
                    if ui.button("Iso").clicked() {
                        self.reset_view(bed);
                    }
                    if ui.button("Top").clicked() {
                        self.view_yaw = 0.0;
                        self.view_pitch = 0.02;
                        self.view_pan = egui::Vec2::ZERO;
                    }
                    if ui.button("Front").clicked() {
                        self.view_yaw = 0.0;
                        self.view_pitch = 1.54;
                        self.view_pan = egui::Vec2::ZERO;
                    }
                }
                if ui.small_button("−").clicked() {
                    self.zoom_view(1.0 / 1.3, None);
                }
                if ui.small_button("+").clicked() {
                    self.zoom_view(1.3, None);
                }
                ui.label(
                    RichText::new(format!("{:.0}%", self.view_zoom * 100.0))
                        .small()
                        .color(Color32::from_gray(145)),
                );
                let hint = if self.preview.is_some() {
                    "Drag to pan  ·  Wheel to zoom"
                } else {
                    "Drag to orbit  ·  Wheel to zoom  ·  Middle-drag to pan"
                };
                ui.label(RichText::new(hint).small().color(Color32::from_gray(125)));
            });
            ui.add_space(4.0);
            let available = ui.available_size();
            let has_layers = self
                .preview
                .as_ref()
                .is_some_and(|preview| !preview.layers.is_empty());
            let canvas_size = egui::vec2(
                available.x,
                if has_layers {
                    (available.y - 46.0).max(120.0)
                } else {
                    available.y
                },
            );
            let (response, painter) = ui.allocate_painter(canvas_size, Sense::click_and_drag());
            let rect = response.rect;
            self.view_rect = rect;
            let has_view = self.preview.is_some() || !self.packed.is_empty();
            let is_3d = self.preview.is_none() && !self.packed.is_empty();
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
                    if is_3d {
                        self.view_yaw += delta.x * 0.008;
                        self.view_pitch = (self.view_pitch + delta.y * 0.008).clamp(0.02, 1.55);
                    } else {
                        self.view_pan += delta;
                    }
                }
                if response.dragged_by(egui::PointerButton::Middle) {
                    self.view_pan += ui.input(|input| input.pointer.delta());
                }
                if response.double_clicked() {
                    self.reset_view(bed);
                }
            }
            if let Some(preview) = &self.preview {
                preview.draw(
                    &painter,
                    rect,
                    bed,
                    self.layer,
                    self.view_zoom,
                    self.view_pan,
                );
            } else if !self.packed.is_empty() {
                crate::preview::draw_meshes_3d(
                    ui.ctx(),
                    &painter,
                    rect,
                    bed,
                    &self.packed,
                    self.view_yaw,
                    self.view_pitch,
                    self.view_zoom,
                    self.view_pan,
                );
            } else {
                draw_bed(&painter, rect, bed, self.view_zoom, self.view_pan);
            }
            if self.packed.is_empty() && self.pending_loads == 0 {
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
            if let Some(preview) = &self.preview {
                if !preview.layers.is_empty() {
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        if ui.button("First").clicked() {
                            self.layer = 0;
                        }
                        if ui.button("Prev").clicked() {
                            self.layer = self.layer.saturating_sub(1);
                        }
                        let max = preview.layers.len().saturating_sub(1);
                        ui.add(egui::Slider::new(&mut self.layer, 0..=max).text("Layer"));
                        if ui.button("Next").clicked() {
                            self.layer = (self.layer + 1).min(max);
                        }
                        if ui.button("Last").clicked() {
                            self.layer = max;
                        }
                        ui.label(format!(
                            "z {:.3} mm  |  {} segments",
                            preview.layers[self.layer.min(max)].z,
                            preview.layers[self.layer.min(max)].segments.len()
                        ));
                    });
                }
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
        self.drain_slice();
        self.handle_drop(ctx);
        let (repack, slice, _, _) = self.side_panel(ctx);
        if repack {
            self.repack();
        }
        if slice {
            self.start_slice(ctx);
        }
        self.central_panel(ctx);
        self.draw_drop_overlay(ctx);
        if self.pending_loads > 0 || self.slicing {
            ctx.request_repaint_after(std::time::Duration::from_millis(50));
        }
    }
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
        span_x.max(span_y).max(span_z * 1.4)
    };
    let zoom = ((bed_x.min(bed_y) / span * 0.82) as f32).clamp(0.1, 20.0);

    if rect.width() <= 1.0 || rect.height() <= 1.0 {
        return (zoom, egui::Vec2::ZERO);
    }
    let center_x = (min[0] + max[0]) * 0.5 - bed_cx;
    let center_y = (min[1] + max[1]) * 0.5 - bed_cy;
    let center_z = (min[2] + max[2]) * 0.5;
    if flat {
        let available = rect.shrink(24.0).size();
        let base = ((available.x / bed_x as f32).min(available.y / bed_y as f32)).max(0.01);
        let scale = base * zoom;
        (
            zoom,
            egui::vec2(-(center_x as f32) * scale, center_y as f32 * scale),
        )
    } else {
        let extent = bed_x.max(bed_y) as f32;
        let base = rect.width().min(rect.height()) * 0.68 / extent.max(1.0);
        let scale = base * zoom;
        let (sy, cy) = yaw.sin_cos();
        let (sp, cp) = pitch.sin_cos();
        let rx = center_x as f32 * cy - center_y as f32 * sy;
        let ry = center_x as f32 * sy + center_y as f32 * cy;
        let py = ry * cp + center_z as f32 * sp;
        (zoom, egui::vec2(-rx * scale, py * scale))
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
    use super::{fit_transform, updated_stage5_profile, Stage5Settings};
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
