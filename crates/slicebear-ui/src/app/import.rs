//! "Import from another slicer" panel.
//!
//! Runs the `slicebear-import` crate in this process — the same code the
//! `slicebear-import` binary runs — writes the profiles into the active config
//! directory, and lists every note the import made. In process rather than as a
//! child process, so the app does not have to find the binary beside itself and
//! the notes arrive as data instead of text to parse.

use std::path::{Path, PathBuf};

use eframe::egui::{self, RichText};
use slicebear_import::{import_paths, ImportError, ImportOptions, WarningLevel, WriteOptions};

use crate::theme::UiPalette;

#[derive(Default)]
pub struct ImportPanel {
    pub open: bool,
    config_path: String,
    klipper_path: String,
    overwrite: bool,
    summary: Option<String>,
    error: Option<String>,
    /// One line per distinct note, with how many presets made it.
    notes: Vec<(WarningLevel, String, usize)>,
}

impl ImportPanel {
    /// Draw the panel. Returns true when profiles were written, so the caller can
    /// reload the catalog and show the new machines.
    pub fn ui(&mut self, ui: &mut egui::Ui, config_dir: &Path) -> bool {
        let palette = UiPalette::from_visuals(ui.visuals());
        let mut written = false;

        ui.horizontal(|ui| {
            ui.label("Slicer config:");
            ui.add(
                egui::TextEdit::singleline(&mut self.config_path)
                    .desired_width(380.0)
                    .hint_text("PrusaSlicer .ini, Orca .json, Cura .curaprofile, Simplify3D .fff"),
            );
        });
        ui.horizontal(|ui| {
            ui.label("Klipper printer.cfg (optional):");
            ui.add(
                egui::TextEdit::singleline(&mut self.klipper_path)
                    .desired_width(300.0)
                    .hint_text("~/printer.cfg, for exact delta geometry"),
            );
        });
        ui.horizontal(|ui| {
            if ui.button("Import profiles").clicked() {
                written = self.run(config_dir);
            }
            if ui.button("Close").clicked() {
                self.open = false;
            }
            ui.checkbox(&mut self.overwrite, "Replace existing machine files");
        });
        ui.label(
            RichText::new(format!(
                "Writes into {}. A machine file that already exists is kept unless you tick the box.",
                config_dir.display()
            ))
            .small()
            .color(palette.muted_text),
        );

        if let Some(error) = &self.error {
            ui.add_space(4.0);
            ui.colored_label(palette.error_text, error);
        }
        if let Some(summary) = &self.summary {
            ui.add_space(4.0);
            ui.colored_label(palette.ok_text, summary);
        }
        if !self.notes.is_empty() {
            ui.add_space(4.0);
            ui.label(RichText::new("Notes").strong().color(palette.muted_text));
            egui::ScrollArea::vertical()
                .id_salt("import_notes")
                .max_height(160.0)
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    for (level, note, count) in &self.notes {
                        let color = match level {
                            WarningLevel::Caution => palette.warn_text,
                            WarningLevel::Info => palette.subtle_text,
                        };
                        let text = if *count > 1 {
                            format!("{note} (x{count})")
                        } else {
                            note.clone()
                        };
                        ui.label(RichText::new(text).small().color(color));
                    }
                });
        }

        written
    }

    /// The last success line, for the notice bar. The panel keeps showing it too.
    pub fn take_summary(&mut self) -> Option<String> {
        self.summary.clone()
    }

    fn run(&mut self, config_dir: &Path) -> bool {
        self.summary = None;
        self.error = None;
        self.notes.clear();

        let mut inputs: Vec<PathBuf> = self
            .config_path
            .split(';')
            .map(str::trim)
            .filter(|part| !part.is_empty())
            .map(expand_home)
            .collect();
        if inputs.is_empty() {
            self.error = Some("Enter the path to a slicer config first.".to_string());
            return false;
        }
        let klipper = {
            let path = self.klipper_path.trim();
            (!path.is_empty()).then(|| expand_home(path))
        };

        let options = ImportOptions {
            klipper_cfg: klipper,
            ..ImportOptions::default()
        };
        let write = WriteOptions {
            config_dir: config_dir.to_path_buf(),
            overwrite_machines: self.overwrite,
            overwrite_materials: false,
            include_machines: true,
            include_materials: true,
            dry_run: false,
        };

        // Keep the borrow of `inputs` short: the call consumes every path before the
        // panel touches `self` again.
        let result = import_paths(&std::mem::take(&mut inputs), &options, &write);
        match result {
            Ok((bundle, summary)) => {
                // A note about a vendor setting repeats once per preset it came from.
                // Group those, so the list stays readable.
                for warning in &bundle.warnings {
                    let text = format!("{}: {}", warning.scope, warning.message);
                    match self.notes.iter_mut().find(|(_, note, _)| *note == text) {
                        Some((_, _, count)) => *count += 1,
                        None => self.notes.push((warning.level, text, 1)),
                    }
                }
                let note_count = bundle.warnings.len();
                let machines = summary.written_machines.len();
                let materials = summary.added_materials.len() + summary.updated_materials.len();
                self.summary = Some(format!(
                    "Wrote {machines} machine profile{} and {materials} material{}; {} note{}.",
                    plural(machines),
                    plural(materials),
                    note_count,
                    plural(note_count),
                ));
                true
            }
            Err(ImportError::AlreadyExists { path }) => {
                // The importer points at its command-line flag; this panel has a
                // checkbox instead.
                self.error = Some(format!(
                    "{path} already exists. Tick \"Replace existing machine files\" to write it anyway."
                ));
                false
            }
            Err(error) => {
                self.error = Some(error.to_string());
                false
            }
        }
    }
}

fn plural(count: usize) -> &'static str {
    if count == 1 {
        ""
    } else {
        "s"
    }
}

/// Expand a leading `~/`, so a pasted path from a shell hint works.
fn expand_home(path: &str) -> PathBuf {
    if let Some(rest) = path.strip_prefix("~/") {
        if let Some(home) = std::env::var_os("HOME") {
            return PathBuf::from(home).join(rest);
        }
    }
    PathBuf::from(path)
}
