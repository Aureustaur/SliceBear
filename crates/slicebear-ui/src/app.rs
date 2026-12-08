//! Native eframe/egui application shell. All heavy work (mesh import, packing and
//! slicing) runs off the render thread; the UI only paints the latest state.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender};

use eframe::egui::{
    self, Align2, Color32, FontId, Id, LayerId, Order, RichText, Sense, Stroke, StrokeKind,
};
use slicebear_core::machine::Envelope;
use slicebear_core::mesh::Mesh;
use slicebear_core::placement::{merge_parts, pack_parts, PackedPart, DEFAULT_PART_GAP_MM};
use slicebear_core::{config, slice_packed, Machine, Overrides, Preset, SliceReport, SliceRequest};

use crate::preview::{draw_bed, BedShape, BedTransform, ToolpathPreview};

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
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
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
        let output = std::env::current_dir()
            .unwrap_or_else(|_| PathBuf::from("."))
            .join("slicebear-output.gcode")
            .display()
            .to_string();
        let (load_tx, load_rx) = mpsc::channel();
        Self {
            config_dir,
            catalog,
            catalog_error,
            machine_id,
            material_id,
            preset: Preset::Functional,
            auto_prepare: true,
            adaptive: false,
            supports: false,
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
        }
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
        egui::SidePanel::left("controls")
            .resizable(true)
            .default_width(340.0)
            .show(ctx, |ui| {
                ui.add_space(8.0);
                ui.heading(RichText::new("SliceBear").size(28.0).strong());
                ui.label(
                    RichText::new("Native Wayland slicer  |  deterministic G-code")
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
                                }
                            }
                        });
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
                let gap = ui.add(egui::Slider::new(&mut self.gap_mm, 0.0..=20.0).text("Part gap (mm)"));
                if gap.changed() {
                    repack = true;
                }
                ui.add_space(8.0);
                ui.separator();
                ui.add_space(8.0);
                ui.label(RichText::new("Models").strong());
                if ui.button("Browse mesh files…").clicked() {
                    if let Some(paths) = rfd::FileDialog::new()
                        .add_filter("3D mesh", &["stl", "obj", "3mf"])
                        .pick_files()
                    {
                        self.add_files(paths, ctx);
                    }
                }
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
                        if ui
                            .selectable_label(self.selected == Some(index), label)
                            .clicked()
                        {
                            self.selected = Some(index);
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
                        ui.label(format!("{} layers", preview.layers.len()));
                    } else {
                        ui.label(
                            RichText::new("Drop files anywhere to begin")
                                .color(Color32::from_gray(135)),
                        );
                    }
                });
            });
            ui.add_space(4.0);
            let bed = self.bed();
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
            let (response, painter) = ui.allocate_painter(canvas_size, Sense::hover());
            let rect = response.rect;
            if let Some(preview) = &self.preview {
                preview.draw(&painter, rect, bed, self.layer);
            } else {
                draw_bed(&painter, rect, bed);
                draw_parts(&painter, rect, bed, &self.packed);
            }
            if self.packed.is_empty() && self.pending_loads == 0 {
                painter.text(
                    rect.center(),
                    Align2::CENTER_CENTER,
                    "Drop STL / 3MF / OBJ files here",
                    FontId::proportional(22.0),
                    Color32::from_gray(120),
                );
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

fn draw_parts(painter: &egui::Painter, rect: egui::Rect, bed: BedShape, parts: &[PackedPart]) {
    let transform = BedTransform::new(rect, bed);
    let colors = [
        Color32::from_rgb(255, 174, 82),
        Color32::from_rgb(117, 200, 164),
        Color32::from_rgb(126, 170, 255),
        Color32::from_rgb(226, 136, 196),
    ];
    for (index, part) in parts.iter().enumerate() {
        let (min, max) = part.mesh.bounds();
        let min_screen = transform.point([min[0], max[1]]);
        let max_screen = transform.point([max[0], min[1]]);
        let part_rect = egui::Rect::from_min_max(min_screen, max_screen);
        let color = colors[index % colors.len()];
        painter.rect_filled(part_rect, 3.0, color.gamma_multiply(0.18));
        painter.rect_stroke(
            part_rect,
            3.0,
            Stroke::new(1.2_f32, color),
            StrokeKind::Inside,
        );
        painter.text(
            part_rect.center(),
            Align2::CENTER_CENTER,
            &part.name,
            FontId::proportional(12.0),
            color,
        );
    }
}
