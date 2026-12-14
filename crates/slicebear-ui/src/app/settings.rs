//! Print, filament and printer settings pages for the desktop app.
//!
//! Every page shows a small basic set and keeps the rest behind an `Advanced` fold, has a
//! row search box, and lets the user reset one card at a time. The pages only edit state;
//! `pages.rs` owns the save path.

use super::*;
use crate::pages::{
    infill_pattern_label, sanitize_profile_id, save_filament_edits, save_print_edits_to_machine,
    save_printer_edits, section_card, settings_card, SettingsSearch, Stage5Settings,
};

/// Draw one settings row only when the search filter matches its label and the row belongs
/// to this pass. `row_hit` keeps a basic row out of the `Advanced` fold, so a row is drawn
/// exactly once: in the basic view, or in the fold.
macro_rules! row {
    ($search:expr, $label:expr, $body:expr) => {
        if $search.row_hit($label) {
            $body
        } else {
            false
        }
    };
}

/// Plain-English hover help for settings rows and combo boxes.
fn setting_tooltip(key: &str) -> Option<&'static str> {
    let tip = match key {
        "Adaptive Pressure Advance" => "Varies Klipper Pressure Advance per feature role (outer walls, inner walls, overhangs, infill) for sharper corners without over-thinning fast infill.",
        "Adaptive bed mesh" => "Probes only the print footprint bounding box instead of the full build plate before starting.",
        "Adaptive layer height" => "Automatically uses thinner layers on shallow slopes/curves and thicker layers on vertical walls to balance quality and speed.",
        "Adaptive mesh margin" => "Extra padding in mm added around the part footprint when running an adaptive bed mesh.",
        "Arc chordal tolerance" => "Maximum geometric deviation in mm allowed when replacing segmented curves with true G2/G3 arcs.",
        "Auto model brim" => "Automatically generates a first-layer anchor brim around narrow or tall footprints that risk detaching.",
        "Auto-arrange part gap" => "Minimum XY spacing in mm kept between parts when auto-packing the build plate.",
        "Auto-start print after upload" => "Automatically starts printing immediately after Moonraker or OctoPrint finishes receiving the G-code.",
        "Avoid crossing perimeters" => "Routes travel moves inside the part interior where possible to reduce exterior stringing and zits.",
        "Base retraction" => "Baseline filament pull-back distance in mm before travel moves to prevent oozing.",
        "Bed temperature" => "Steady heated bed temperature in C for layers above layer 0.",
        "Bottom solid layers" => "Number of fully solid bottom shell layers printed before sparse infill begins.",
        "Branch spacing" => "Target horizontal spacing in mm between organic tree support tips touching the overhang.",
        "Bridge fan speed" => "Part-cooling fan percentage used specifically while spanning unsupported horizontal bridges.",
        "Build plate only" => "Restricts tree supports to start on the build plate rather than growing on top of model surfaces.",
        "CPAP overhang fan boost" => "Temporarily spikes blower speed when printing steep overhangs to freeze molten plastic before it curls.",
        "Disable fan for first N layers" => "Keeps the part-cooling fan off for the first N layers so the base fuses tightly to the bed.",
        "Elephant-foot compensation" => "Insets the first layer perimeter slightly in mm to counter bottom-layer squish.",
        "Emit Marlin Linear Advance" => "Writes Marlin M900 K commands into G-code using the filament Linear Advance K factor.",
        "Emit mesh command in G-code" => "Inserts the firmware bed-mesh calibration command directly into the generated start G-code.",
        "Enable G2/G3 arc fitting" => "Converts dense collinear curve segments into smooth G2/G3 arc moves for cleaner walls and smaller G-code.",
        "External perimeters" => "Print speed in mm/s for the outermost visible wall. Lower values improve gloss and dimensional accuracy.",
        "Extra perimeters on overhangs" => "Adds extra wall passes under steep overhangs so each layer has more overlap to grab onto.",
        "Extrusion width" => "Nominal line width in mm for extruded tracks (typically 105% to 120% of nozzle diameter).",
        "Fan lead time" => "How many milliseconds ahead of an overhang or bridge to spin up the fan so airflow arrives on time (key for CPAP blowers).",
        "Fill density" => "Percentage of internal volume filled by sparse infill. Higher values add strength and weight.",
        "First layer" => "Print speed in mm/s for layer 0. Keeping this slow (20 to 35 mm/s) dramatically improves bed adhesion.",
        "First layer Z offset" => "Software Z-height tweak in mm applied to the print (positive raises nozzle, negative squishes closer to bed).",
        "First layer bed" => "Heated bed temperature in C on layer 0. Often set 5 C hotter than upper layers to lock the base down.",
        "First layer extrusion width" => "Line width in mm on layer 0. Slightly wider lines press down harder for stronger bed grip.",
        "First layer height" => "Thickness in mm of layer 0. Usually 0.20 to 0.28 mm to absorb minor bed unevenness.",
        "First layer nozzle" => "Nozzle temperature in C on layer 0. Slightly hotter than steady temp improves initial bed bonding.",
        "Full fan speed at layer" => "Layer index where the fan finishes ramping from minimum to full operating speed.",
        "Generate organic tree supports" => "Creates branching tree-style supports under overhangs that exceed the threshold angle.",
        "Graduated overhang slowdown" => "Progressively slows down perimeter speed as overhang steepness increases so filament cools cleanly.",
        "Hotend max flow" => "Hardware melt-rate ceiling of the hotend in mm3/s. Caps print speeds to prevent under-extrusion.",
        "Infill / perimeter overlap" => "Percentage that infill lines penetrate into the inner perimeter to bond the core to the walls.",
        "Iron top surfaces" => "Runs a slow, low-flow pass over flat top surfaces with the hot nozzle to smooth out layer lines.",
        "Layer height" => "Standard vertical thickness of each slice in mm. Thinner gives finer detail; thicker prints faster.",
        "Leadscrew step" => "Full-step Z increment in mm of the Z leadscrew (e.g., 0.04 mm) used for Z quantization.",
        "Linear Advance K" => "Marlin M900 K factor compensating for nozzle pressure lag at corners and speed changes.",
        "Max XY velocity" => "Hard hardware velocity limit in mm/s for XY moves.",
        "Max Z velocity" => "Hard hardware velocity limit in mm/s for Z lifts and hops.",
        "Max acceleration" => "Maximum XY acceleration in mm/s2 emitted when slicing for this machine.",
        "Max adaptive layer height" => "Thickest layer in mm that adaptive slicing is allowed to use on vertical sections.",
        "Max branch lean drift" => "Maximum horizontal angle/drift tree support branches can lean while reaching around the part.",
        "Max fan speed" => "Upper part-cooling fan percentage used on short layers and steep overhangs.",
        "Max power cap" => "Hardware ceiling percentage applied to CPAP/blower fan commands so high-output blowers do not over-cool or detach parts.",
        "Max print speed" => "Overall speed ceiling in mm/s across all extruding features.",
        "Max volumetric flow" => "Maximum melt rate in mm3/s for this filament. Automatically slows fast moves before the hotend falls behind.",
        "Min adaptive layer height" => "Thinnest layer in mm that adaptive slicing is allowed to use on shallow curves.",
        "Min fan speed" => "Baseline part-cooling fan percentage used during normal printing layers.",
        "Min layer time" => "Target minimum seconds per layer. Layers faster than this slow down so plastic cools before the next pass.",
        "Min overhang area" => "Smallest overhang patch in mm2 that triggers support generation, ignoring tiny harmless lips.",
        "Min slowdown speed" => "Lowest speed in mm/s that minimum-layer-time cooling is allowed to throttle a layer down to.",
        "Min spin floor" => "Minimum fan percentage needed to keep the blower/ESC spinning reliably without stalling.",
        "Minimum travel for retract" => "Shortest non-print travel distance in mm that triggers a filament retraction.",
        "Nozzle diameter" => "Physical orifice diameter of the installed nozzle in mm (e.g., 0.40 mm).",
        "Nozzle temperature" => "Steady hotend temperature in C used from layer 1 onward.",
        "Only retract when crossing perimeters" => "Skips retractions during travels that stay completely inside infill to save time and reduce grinding.",
        "Overhang angle threshold" => "Degrees measured from horizontal below which overhangs receive support (or overhang slowdown).",
        "Overhang boost" => "Extra fan percentage added on overhang segments to prevent edge curling.",
        "Override retraction distance" => "Replaces the printer base retraction distance with a filament-specific distance.",
        "PA smooth time" => "Klipper pressure_advance_smooth_time in seconds. Smaller values react crisper; larger values smooth extruder jerks.",
        "Per-feature acceleration" => "Emits distinct acceleration limits for outer walls, inner walls, infill, and travels.",
        "Perimeters" => "Print speed in mm/s for inner perimeter walls.",
        "Perimeters (walls)" => "Number of outer contour loops per layer. More walls increase part strength more than extra infill.",
        "Polymer" | "polymer" | "filament-polymer" => "Base resin chemistry (PLA, PETG, ASA, TPU). Drives thermal melt models and default calibration ranges.",
        "Print one object at a time" => "Sequential printing: completes each part fully before moving to the next (requires gantry clearance).",
        "Quantize Z to leadscrew step" => "Snaps layer Z heights to exact full-step multiples of the Z leadscrew to prevent Z-banding.",
        "Retract speed" => "Filament retraction speed in mm/s.",
        "Retraction multiplier" => "Scales the machine base retraction distance for this specific material (e.g., lower for TPU).",
        "Retraction override" => "Custom retraction distance in mm used when Override retraction distance is enabled.",
        "Reverse odd-layer overhang walls" => "Alternates perimeter direction on odd layers over overhangs to stop curled edges from compounding.",
        "Scarf length" => "Horizontal ramp distance in mm over which a scarf seam blends layer start and end heights.",
        "Scarf seams" => "Replaces a vertical Z-seam bump with a tapered overlapping ramp for nearly invisible outer seams.",
        "Scarf steps" => "Number of short sub-segments used to subdivide the tapered scarf seam ramp.",
        "Small perimeter radius" => "Radius threshold in mm below which holes and bosses are printed at the slower small-perimeter speed.",
        "Small perimeter speed" => "Reduced print speed in mm/s for tiny holes and pins so they stay round and stick cleanly.",
        "Solid infill" => "Print speed in mm/s for top and bottom solid skins.",
        "Sparse infill" => "Print speed in mm/s for internal infill structures.",
        "Spiral hop radius" => "Radius in mm of the corkscrew lift path used during Z-hop to shear off filament strings.",
        "Support Z contact gap" => "Vertical air gap in mm between the top of support interface and the bottom of the part. Larger peels easier; smaller looks cleaner.",
        "Support interface layers" => "Number of dense roof layers printed right below the part to give overhangs a smooth landing surface.",
        "Support interface spacing" => "Line spacing in mm on the support roof interface. Tighter supports better; wider detaches easier.",
        "Top solid layers" => "Number of fully solid roof layers printed over sparse infill to prevent pillowing.",
        "Travel speed" => "Non-extruding rapid move speed in mm/s between print segments.",
        "Trunk diameter" => "Base thickness in mm of organic tree support trunks on the build plate.",
        "Wake printer on upload" => "Sends a Moonraker/firmware wake or pre-upload check before transferring G-code.",
        "XY model clearance" => "Horizontal safety gap in mm kept between tree support walls and vertical faces of the model.",
        "Z-hop height" => "Vertical lift in mm during travel moves to avoid knocking over tall parts or curled overhangs.",
        "ps-wall-ordering" => "Order perimeter loops are printed. Inner-to-outer handles overhangs better; outer-to-inner maximizes external dimensional accuracy.",
        "ps-perimeter-engine" => "Classic uses fixed extrusion widths; Arachne dynamically varies line width to fill thin walls cleanly without gaps.",
        "ps-seam-pos" => "Where each layer starts and stops. Aligned puts seams in one vertical line; Rear hides them on the back; Nearest minimizes travel.",
        "fl-polymer" => "Base resin chemistry (PLA, PETG, ABS/ASA, TPU). Drives thermal melt models and default calibration ranges.",
        "pr-zhop-type" => "Shape of travel lift: Normal lifts straight up; Slope ramps diagonally; Spiral lifts in a corkscrew to shear filament strings.",
        "pr-probe-type" => "Bed leveling sensor hardware (e.g., Eddy, BLTouch, inductive). Controls mesh probing speed and clearance behavior.",
        _ => return None,
    };
    Some(tip)
}

/// A float slider row.
fn num(
    ui: &mut egui::Ui,
    label: &str,
    value: &mut f64,
    range: std::ops::RangeInclusive<f64>,
    decimals: usize,
    suffix: &str,
) -> bool {
    let mut resp = ui.add(
        egui::Slider::new(value, range)
            .fixed_decimals(decimals)
            .suffix(suffix)
            .text(label),
    );
    if let Some(tip) = setting_tooltip(label) {
        resp = resp.on_hover_text(tip);
    }
    resp.changed()
}

/// A whole-number slider row.
fn count(
    ui: &mut egui::Ui,
    label: &str,
    value: &mut u32,
    range: std::ops::RangeInclusive<u32>,
) -> bool {
    let mut resp = ui.add(egui::Slider::new(value, range).text(label));
    if let Some(tip) = setting_tooltip(label) {
        resp = resp.on_hover_text(tip);
    }
    resp.changed()
}

/// A checkbox row.
fn check(ui: &mut egui::Ui, label: &str, value: &mut bool) -> bool {
    let mut resp = ui.checkbox(value, label);
    if let Some(tip) = setting_tooltip(label) {
        resp = resp.on_hover_text(tip);
    }
    resp.changed()
}

/// A combo box row over `(stored value, shown label)` pairs.
fn choice(ui: &mut egui::Ui, id: &str, value: &mut String, options: &[(&str, &str)]) -> bool {
    let selected = options
        .iter()
        .find(|(key, _)| key == value)
        .map(|(_, label)| label.to_string())
        .unwrap_or_else(|| value.clone());
    let previous = value.clone();
    let inner = egui::ComboBox::from_id_salt(id)
        .selected_text(selected)
        .show_ui(ui, |ui| {
            for (key, label) in options {
                ui.selectable_value(value, key.to_string(), *label);
            }
        });
    if let Some(tip) = setting_tooltip(id) {
        let _ = inner.response.on_hover_text(tip);
    }
    *value != previous
}

impl SliceBearApp {
    pub(super) fn print_settings_page(&mut self, ctx: &egui::Context) {
        let base_profile = self
            .catalog
            .as_ref()
            .and_then(|catalog| catalog.machine(&self.machine_id))
            .map(|machine| machine.profile.clone());
        let base_print = base_profile
            .as_ref()
            .map(|profile| PrintEdits::from_profile(profile, self.preset, &self.material_id));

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
            ui.label(
                RichText::new(format!(
                    "Saves to [print] and [speeds] in {}.toml. Preset blocks are not changed.",
                    self.machine_id
                ))
                .small()
                .color(palette.muted_text),
            );
            ui.separator();
            let mut search = SettingsSearch::load(ui.ctx(), "print-settings");
            search.ui(ui, "print-settings");
            ui.add_space(6.0);

            let mut changed = false;
            egui::ScrollArea::vertical()
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    let mut reset = false;
                    settings_card(
                        ui,
                        palette,
                        "Layers & Perimeters",
                        &[
                            "Layer height",
                            "Adaptive layer height",
                            "Perimeters (walls)",
                            "Top solid layers",
                            "Bottom solid layers",
                            "Wall order",
                            "Perimeter engine",
                            "Reverse odd-layer overhang walls",
                            "CPAP overhang fan boost",
                        ],
                        &search,
                        &mut reset,
                        |ui, advanced| {
                            changed |= row!(
                                search,
                                "Layer height",
                                num(
                                    ui,
                                    "Layer height",
                                    &mut self.print_edits.layer_height_mm,
                                    0.08..=0.32,
                                    3,
                                    " mm"
                                )
                            );
                            changed |= row!(
                                search,
                                "Adaptive layer height",
                                check(ui, "Adaptive layer height", &mut self.adaptive)
                            );
                            changed |= row!(
                                search,
                                "Perimeters (walls)",
                                count(
                                    ui,
                                    "Perimeters (walls)",
                                    &mut self.print_edits.perimeters,
                                    1..=8
                                )
                            );
                            if advanced {
                                changed |= row!(
                                    search,
                                    "Top solid layers",
                                    count(
                                        ui,
                                        "Top solid layers",
                                        &mut self.print_edits.top_solid_layers,
                                        0..=24
                                    )
                                );
                                changed |= row!(
                                    search,
                                    "Bottom solid layers",
                                    count(
                                        ui,
                                        "Bottom solid layers",
                                        &mut self.print_edits.bottom_solid_layers,
                                        0..=24
                                    )
                                );
                                if search.hit("Wall order") {
                                    ui.horizontal(|ui| {
                                        ui.label("Wall order");
                                        changed |= choice(
                                            ui,
                                            "ps-wall-ordering",
                                            &mut self.wall_ordering,
                                            &[
                                                ("inner_outer", "Inner to outer"),
                                                ("outer_inner", "Outer to inner"),
                                                ("inner_outer_inner", "Inner, outer, middle walls"),
                                            ],
                                        );
                                    });
                                }
                                if search.hit("Perimeter engine") {
                                    ui.horizontal(|ui| {
                                        ui.label("Perimeter engine");
                                        changed |= choice(
                                            ui,
                                            "ps-perimeter-engine",
                                            &mut self.perimeter_engine,
                                            &[
                                                ("classic", "Classic"),
                                                ("arachne", "Arachne (variable thin walls)"),
                                            ],
                                        );
                                    });
                                }
                                changed |= row!(
                                    search,
                                    "Reverse odd-layer overhang walls",
                                    check(
                                        ui,
                                        "Reverse odd-layer overhang walls",
                                        &mut self.reverse_on_odd_overhangs
                                    )
                                );
                                changed |= row!(
                                    search,
                                    "CPAP overhang fan boost",
                                    check(
                                        ui,
                                        "CPAP overhang fan boost",
                                        &mut self.print_edits.overhang_cooling
                                    )
                                );
                            }
                        },
                    );

                    if reset {
                        if let Some(base) = &base_print {
                            self.print_edits.layer_height_mm = base.layer_height_mm;
                            self.print_edits.perimeters = base.perimeters;
                            self.print_edits.top_solid_layers = base.top_solid_layers;
                            self.print_edits.bottom_solid_layers = base.bottom_solid_layers;
                            self.print_edits.overhang_cooling = base.overhang_cooling;
                        }
                        if let Some(profile) = &base_profile {
                            self.adaptive = profile.print.adaptive_layer_height;
                            self.wall_ordering = profile.print.wall_ordering.clone();
                            self.perimeter_engine = profile.print.perimeter_engine.clone();
                            self.reverse_on_odd_overhangs = profile.print.reverse_on_odd_overhangs;
                        }
                        changed = true;
                    }

                    let mut reset = false;
                    settings_card(
                        ui,
                        palette,
                        "Infill",
                        &[
                            "Fill density",
                            "Infill pattern",
                            "Infill / perimeter overlap",
                            "Skirt loops",
                            "Skirt distance",
                            "Iron top surfaces",
                            "Print one object at a time",
                        ],
                        &search,
                        &mut reset,
                        |ui, advanced| {
                            changed |= row!(
                                search,
                                "Fill density",
                                num(
                                    ui,
                                    "Fill density",
                                    &mut self.print_edits.infill_density_pct,
                                    0.0..=100.0,
                                    0,
                                    "%"
                                )
                            );
                            if search.hit("Infill pattern") {
                                let previous = self.print_edits.infill_pattern;
                                egui::ComboBox::from_id_salt("ps-infill-pattern")
                                    .selected_text(infill_pattern_label(previous))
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
                                if self.print_edits.infill_pattern != previous {
                                    changed = true;
                                }
                            }
                            if advanced {
                                changed |= row!(
                                    search,
                                    "Infill / perimeter overlap",
                                    num(
                                        ui,
                                        "Infill / perimeter overlap",
                                        &mut self.print_edits.infill_overlap_pct,
                                        0.0..=50.0,
                                        0,
                                        "%"
                                    )
                                );
                                changed |= row!(
                                    search,
                                    "Skirt loops",
                                    count(
                                        ui,
                                        "Skirt loops",
                                        &mut self.print_edits.skirt_loops,
                                        0..=10
                                    )
                                );
                                changed |= row!(
                                    search,
                                    "Skirt distance",
                                    num(
                                        ui,
                                        "Skirt distance",
                                        &mut self.print_edits.skirt_distance_mm,
                                        0.5..=25.0,
                                        1,
                                        " mm"
                                    )
                                );
                                changed |= row!(
                                    search,
                                    "Iron top surfaces",
                                    check(
                                        ui,
                                        "Iron top surfaces (low flow)",
                                        &mut self.print_edits.ironing
                                    )
                                );
                                changed |= row!(
                                    search,
                                    "Print one object at a time",
                                    check(
                                        ui,
                                        "Print one object at a time",
                                        &mut self.print_edits.sequential
                                    )
                                );
                            }
                        },
                    );

                    if reset {
                        if let Some(base) = &base_print {
                            self.print_edits.infill_density_pct = base.infill_density_pct;
                            self.print_edits.infill_pattern = base.infill_pattern;
                            self.print_edits.infill_overlap_pct = base.infill_overlap_pct;
                            self.print_edits.skirt_loops = base.skirt_loops;
                            self.print_edits.skirt_distance_mm = base.skirt_distance_mm;
                            self.print_edits.ironing = base.ironing;
                            self.print_edits.sequential = base.sequential;
                        }
                        changed = true;
                    }

                    let mut reset = false;
                    settings_card(
                        ui,
                        palette,
                        "Tree Supports",
                        &[
                            "Generate organic tree supports",
                            "Overhang angle threshold",
                            "Branch spacing",
                            "Trunk diameter",
                            "Max branch lean drift",
                            "XY model clearance",
                            "Build plate only",
                            "Min overhang area",
                        ],
                        &search,
                        &mut reset,
                        |ui, advanced| {
                            changed |= row!(
                                search,
                                "Generate organic tree supports",
                                check(ui, "Generate organic tree supports", &mut self.supports)
                            );
                            changed |= row!(
                                search,
                                "Overhang angle threshold",
                                num(
                                    ui,
                                    "Overhang angle threshold",
                                    &mut self.print_edits.critical_overhang_deg,
                                    10.0..=80.0,
                                    0,
                                    " °"
                                )
                            );
                            if advanced {
                                changed |= row!(
                                    search,
                                    "Branch spacing",
                                    num(
                                        ui,
                                        "Branch spacing",
                                        &mut self.print_edits.support_branch_spacing_mm,
                                        2.0..=15.0,
                                        2,
                                        " mm"
                                    )
                                );
                                changed |= row!(
                                    search,
                                    "Trunk diameter",
                                    num(
                                        ui,
                                        "Trunk diameter",
                                        &mut self.print_edits.support_trunk_diameter_mm,
                                        2.0..=12.0,
                                        2,
                                        " mm"
                                    )
                                );
                                changed |= row!(
                                    search,
                                    "Max branch lean drift",
                                    num(
                                        ui,
                                        "Max branch lean drift",
                                        &mut self.print_edits.support_max_tip_drift_mm,
                                        0.0..=40.0,
                                        2,
                                        " mm"
                                    )
                                );
                                changed |= row!(
                                    search,
                                    "XY model clearance",
                                    num(
                                        ui,
                                        "XY model clearance",
                                        &mut self.print_edits.support_clearance_mm,
                                        0.1..=2.0,
                                        2,
                                        " mm"
                                    )
                                );
                                changed |= row!(
                                    search,
                                    "Build plate only",
                                    check(
                                        ui,
                                        "Build plate only",
                                        &mut self.print_edits.support_build_plate_only
                                    )
                                );
                                changed |= row!(
                                    search,
                                    "Min overhang area",
                                    num(
                                        ui,
                                        "Min overhang area (0 = all)",
                                        &mut self.print_edits.support_min_overhang_area_mm2,
                                        0.0..=50.0,
                                        1,
                                        " mm²"
                                    )
                                );
                            }
                        },
                    );

                    if reset {
                        if let Some(base) = &base_print {
                            self.print_edits.critical_overhang_deg = base.critical_overhang_deg;
                            self.print_edits.support_branch_spacing_mm =
                                base.support_branch_spacing_mm;
                            self.print_edits.support_trunk_diameter_mm =
                                base.support_trunk_diameter_mm;
                            self.print_edits.support_max_tip_drift_mm =
                                base.support_max_tip_drift_mm;
                            self.print_edits.support_clearance_mm = base.support_clearance_mm;
                            self.print_edits.support_build_plate_only =
                                base.support_build_plate_only;
                            self.print_edits.support_min_overhang_area_mm2 =
                                base.support_min_overhang_area_mm2;
                        }
                        if let Some(profile) = &base_profile {
                            self.supports = profile.print.tree_supports;
                        }
                        changed = true;
                    }

                    let mut reset = false;
                    settings_card(
                        ui,
                        palette,
                        "Speeds",
                        &[
                            "Perimeters",
                            "External perimeters",
                            "Sparse infill",
                            "Solid infill",
                            "First layer",
                            "Small perimeter radius",
                            "Small perimeter speed",
                            "Graduated overhang slowdown",
                            "Overhang 10-25% speed",
                            "Overhang 25-50% speed",
                            "Overhang 50-75% speed",
                            "Overhang 75%+ speed",
                            "Elephant-foot compensation",
                            "Extra perimeters on overhangs",
                        ],
                        &search,
                        &mut reset,
                        |ui, advanced| {
                            let perimeter = row!(
                                search,
                                "Perimeters",
                                num(
                                    ui,
                                    "Perimeters",
                                    &mut self.print_edits.perimeter_mm_s,
                                    10.0..=400.0,
                                    0,
                                    " mm/s"
                                )
                            );
                            if perimeter {
                                if self.print_edits.external_perimeter_mm_s
                                    > self.print_edits.perimeter_mm_s
                                {
                                    self.print_edits.external_perimeter_mm_s =
                                        self.print_edits.perimeter_mm_s;
                                }
                                changed = true;
                            }
                            let max_external = self.print_edits.perimeter_mm_s.max(10.0);
                            changed |= row!(
                                search,
                                "External perimeters",
                                num(
                                    ui,
                                    "External perimeters",
                                    &mut self.print_edits.external_perimeter_mm_s,
                                    10.0..=max_external,
                                    0,
                                    " mm/s"
                                )
                            );
                            if advanced {
                                changed |= row!(
                                    search,
                                    "Sparse infill",
                                    num(
                                        ui,
                                        "Sparse infill",
                                        &mut self.print_edits.infill_mm_s,
                                        10.0..=500.0,
                                        0,
                                        " mm/s"
                                    )
                                );
                                changed |= row!(
                                    search,
                                    "Solid infill",
                                    num(
                                        ui,
                                        "Solid infill",
                                        &mut self.print_edits.solid_infill_mm_s,
                                        10.0..=400.0,
                                        0,
                                        " mm/s"
                                    )
                                );
                                changed |= row!(
                                    search,
                                    "First layer",
                                    num(
                                        ui,
                                        "First layer",
                                        &mut self.print_edits.first_layer_mm_s,
                                        5.0..=150.0,
                                        0,
                                        " mm/s"
                                    )
                                );
                                changed |= row!(
                                    search,
                                    "Small perimeter radius",
                                    num(
                                        ui,
                                        "Small perimeter radius (0 = off)",
                                        &mut self.print_edits.small_perimeter_radius_mm,
                                        0.0..=20.0,
                                        1,
                                        " mm"
                                    )
                                );
                                if self.print_edits.small_perimeter_radius_mm > 0.0 {
                                    changed |= row!(
                                        search,
                                        "Small perimeter speed",
                                        num(
                                            ui,
                                            "Small perimeter speed",
                                            &mut self.print_edits.small_perimeter_mm_s,
                                            5.0..=120.0,
                                            0,
                                            " mm/s"
                                        )
                                    );
                                }
                                changed |= row!(
                                    search,
                                    "Graduated overhang slowdown",
                                    check(
                                        ui,
                                        "Graduated overhang slowdown",
                                        &mut self.print_edits.overhang_slowdown_enabled
                                    )
                                );
                                if self.print_edits.overhang_slowdown_enabled {
                                    for (label, value) in [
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
                                        changed |= row!(
                                            search,
                                            label,
                                            num(ui, label, value, 5.0..=150.0, 0, " mm/s")
                                        );
                                    }
                                }
                                changed |= row!(
                                    search,
                                    "Elephant-foot compensation",
                                    num(
                                        ui,
                                        "Elephant-foot compensation",
                                        &mut self.print_edits.elephant_foot_compensation_mm,
                                        0.0..=1.0,
                                        2,
                                        " mm"
                                    )
                                );
                                changed |= row!(
                                    search,
                                    "Extra perimeters on overhangs",
                                    check(
                                        ui,
                                        "Extra perimeters on overhangs",
                                        &mut self.print_edits.extra_perimeters_on_overhangs
                                    )
                                );
                            }
                        },
                    );

                    if reset {
                        if let Some(base) = &base_print {
                            self.print_edits.perimeter_mm_s = base.perimeter_mm_s;
                            self.print_edits.external_perimeter_mm_s = base.external_perimeter_mm_s;
                            self.print_edits.infill_mm_s = base.infill_mm_s;
                            self.print_edits.solid_infill_mm_s = base.solid_infill_mm_s;
                            self.print_edits.first_layer_mm_s = base.first_layer_mm_s;
                            self.print_edits.small_perimeter_radius_mm =
                                base.small_perimeter_radius_mm;
                            self.print_edits.small_perimeter_mm_s = base.small_perimeter_mm_s;
                            self.print_edits.overhang_slowdown_enabled =
                                base.overhang_slowdown_enabled;
                            self.print_edits.overhang_10_pct_mm_s = base.overhang_10_pct_mm_s;
                            self.print_edits.overhang_25_pct_mm_s = base.overhang_25_pct_mm_s;
                            self.print_edits.overhang_50_pct_mm_s = base.overhang_50_pct_mm_s;
                            self.print_edits.overhang_75_pct_mm_s = base.overhang_75_pct_mm_s;
                            self.print_edits.elephant_foot_compensation_mm =
                                base.elephant_foot_compensation_mm;
                            self.print_edits.extra_perimeters_on_overhangs =
                                base.extra_perimeters_on_overhangs;
                        }
                        changed = true;
                    }

                    let mut reset = false;
                    settings_card(
                        ui,
                        palette,
                        "Retraction",
                        &[
                            "Retract speed",
                            "Minimum travel for retract",
                            "Only retract when crossing perimeters",
                        ],
                        &search,
                        &mut reset,
                        |ui, advanced| {
                            changed |= row!(
                                search,
                                "Retract speed",
                                num(
                                    ui,
                                    "Retract speed",
                                    &mut self.print_edits.retract_speed_mm_s,
                                    5.0..=150.0,
                                    0,
                                    " mm/s"
                                )
                            );
                            changed |= row!(
                                search,
                                "Minimum travel for retract",
                                num(
                                    ui,
                                    "Minimum travel for retract",
                                    &mut self.print_edits.retract_min_travel_mm,
                                    0.0..=10.0,
                                    1,
                                    " mm"
                                )
                            );
                            if advanced {
                                changed |= row!(
                                    search,
                                    "Only retract when crossing perimeters",
                                    check(
                                        ui,
                                        "Only retract when crossing perimeters",
                                        &mut self.print_edits.retract_on_crossing_only
                                    )
                                );
                            }
                        },
                    );

                    if reset {
                        if let Some(base) = &base_print {
                            self.print_edits.retract_speed_mm_s = base.retract_speed_mm_s;
                            self.print_edits.retract_min_travel_mm = base.retract_min_travel_mm;
                            self.print_edits.retract_on_crossing_only =
                                base.retract_on_crossing_only;
                        }
                        changed = true;
                    }

                    let mut reset = false;
                    settings_card(
                        ui,
                        palette,
                        "Seams & Plate",
                        &[
                            "Scarf seams",
                            "Seam position",
                            "Scarf length",
                            "Scarf steps",
                            "Auto-arrange part gap",
                        ],
                        &search,
                        &mut reset,
                        |ui, advanced| {
                            changed |= row!(
                                search,
                                "Scarf seams",
                                check(ui, "Scarf seams (experimental)", &mut self.scarf_seams)
                            );
                            if advanced {
                                if search.hit("Seam position") {
                                    ui.horizontal(|ui| {
                                        ui.label("Seam position");
                                        changed |= choice(
                                            ui,
                                            "ps-seam-pos",
                                            &mut self.seam_position,
                                            &[
                                                ("nearest", "Nearest nozzle position"),
                                                ("aligned", "Aligned between layers"),
                                                ("rear", "Rear"),
                                            ],
                                        );
                                    });
                                }
                                if self.scarf_seams {
                                    changed |= row!(
                                        search,
                                        "Scarf length",
                                        num(
                                            ui,
                                            "Scarf length",
                                            &mut self.scarf_length_mm,
                                            1.0..=30.0,
                                            1,
                                            " mm"
                                        )
                                    );
                                    changed |= row!(
                                        search,
                                        "Scarf steps",
                                        count(ui, "Scarf steps", &mut self.scarf_steps, 4..=64)
                                    );
                                }
                            }
                            if row!(
                                search,
                                "Auto-arrange part gap",
                                num(
                                    ui,
                                    "Auto-arrange part gap",
                                    &mut self.gap_mm,
                                    0.0..=20.0,
                                    1,
                                    " mm"
                                )
                            ) {
                                self.queue_repack(false);
                                changed = true;
                            }
                        },
                    );
                    if reset {
                        if let Some(profile) = &base_profile {
                            self.scarf_seams = profile.seam.enabled;
                            self.seam_position = profile.seam.position.clone();
                            self.scarf_length_mm = profile.seam.scarf_length_mm;
                            self.scarf_steps = profile.seam.scarf_steps;
                        }
                        changed = true;
                    }
                });
            if changed {
                self.print_edits.dirty = true;
                self.print_edits.differs = true;
                self.mark_settings_stale();
            }
        });
    }

    pub(super) fn filaments_page(&mut self, ctx: &egui::Context) {
        let base_material = self
            .catalog
            .as_ref()
            .and_then(|catalog| catalog.material(&self.material_id))
            .map(|material| FilamentEdits::from_material(material, &self.machine_id));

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
            ui.label(
                RichText::new(format!(
                    "Saves to materials.toml for {} on {}.",
                    self.material_id, self.machine_id
                ))
                .small()
                .color(palette.muted_text),
            );
            ui.separator();
            let mut search = SettingsSearch::load(ui.ctx(), "filaments");
            search.ui(ui, "filaments");
            ui.add_space(6.0);

            let mut changed = false;
            egui::ScrollArea::vertical()
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    let mut reset = false;
                    settings_card(
                        ui,
                        palette,
                        "Temperatures & Flow",
                        &[
                            "Polymer",
                            "Nozzle temperature",
                            "Bed temperature",
                            "First layer nozzle",
                            "First layer bed",
                            "Max volumetric flow",
                        ],
                        &search,
                        &mut reset,
                        |ui, advanced| {
                            // The polymer picks the melt model's thermal constants, so it is a
                            // basic row: a wrong value changes the flow and temperature model.
                            changed |= row!(search, "Polymer", {
                                ui.horizontal(|ui| {
                                    ui.label("Polymer");
                                    choice(
                                        ui,
                                        "fl-polymer",
                                        &mut self.filament_edits.polymer,
                                        &[
                                            ("pla", "PLA"),
                                            ("petg", "PETG"),
                                            ("abs_asa", "ABS / ASA"),
                                            ("tpu", "TPU"),
                                        ],
                                    )
                                })
                                .inner
                            });
                            changed |= row!(
                                search,
                                "Nozzle temperature",
                                count(
                                    ui,
                                    "Nozzle temperature (°C)",
                                    &mut self.filament_edits.nozzle_temp_c,
                                    160..=320
                                )
                            );
                            changed |= row!(
                                search,
                                "Bed temperature",
                                count(
                                    ui,
                                    "Bed temperature (°C)",
                                    &mut self.filament_edits.bed_temp_c,
                                    0..=130
                                )
                            );
                            if advanced {
                                changed |= row!(
                                    search,
                                    "First layer nozzle",
                                    count(
                                        ui,
                                        "First layer nozzle (°C)",
                                        &mut self.filament_edits.first_layer_nozzle_temp_c,
                                        160..=320
                                    )
                                );
                                changed |= row!(
                                    search,
                                    "First layer bed",
                                    count(
                                        ui,
                                        "First layer bed (°C)",
                                        &mut self.filament_edits.first_layer_bed_temp_c,
                                        0..=130
                                    )
                                );
                                changed |= row!(
                                    search,
                                    "Max volumetric flow",
                                    num(
                                        ui,
                                        "Max volumetric flow",
                                        &mut self.filament_edits.max_volumetric_flow_mm3_s,
                                        2.0..=45.0,
                                        1,
                                        " mm³/s"
                                    )
                                );
                            }
                        },
                    );
                    if reset {
                        if let Some(base) = &base_material {
                            self.filament_edits.polymer = base.polymer.as_str().to_string();
                            self.filament_edits.nozzle_temp_c = base.nozzle_temp_c;
                            self.filament_edits.first_layer_nozzle_temp_c =
                                base.first_layer_nozzle_temp_c;
                            self.filament_edits.bed_temp_c = base.bed_temp_c;
                            self.filament_edits.first_layer_bed_temp_c =
                                base.first_layer_bed_temp_c;
                            self.filament_edits.max_volumetric_flow_mm3_s =
                                base.max_volumetric_flow_mm3_s;
                        }
                        changed = true;
                    }

                    let mut reset = false;
                    settings_card(
                        ui,
                        palette,
                        "Cooling",
                        &[
                            "Min fan speed",
                            "Max fan speed",
                            "Bridge fan speed",
                            "Disable fan for first N layers",
                            "Full fan speed at layer",
                        ],
                        &search,
                        &mut reset,
                        |ui, advanced| {
                            changed |= row!(
                                search,
                                "Min fan speed",
                                count(
                                    ui,
                                    "Min fan speed",
                                    &mut self.filament_edits.fan_min_pct,
                                    0..=100
                                )
                            );
                            changed |= row!(
                                search,
                                "Max fan speed",
                                count(
                                    ui,
                                    "Max fan speed",
                                    &mut self.filament_edits.fan_max_pct,
                                    0..=100
                                )
                            );
                            if advanced {
                                changed |= row!(
                                    search,
                                    "Bridge fan speed",
                                    count(
                                        ui,
                                        "Bridge fan speed",
                                        &mut self.filament_edits.bridge_fan_pct,
                                        0..=100
                                    )
                                );
                                changed |= row!(
                                    search,
                                    "Disable fan for first N layers",
                                    count(
                                        ui,
                                        "Disable fan for first N layers",
                                        &mut self.filament_edits.disable_fan_first_layers,
                                        0..=10
                                    )
                                );
                                changed |= row!(
                                    search,
                                    "Full fan speed at layer",
                                    count(
                                        ui,
                                        "Full fan speed at layer",
                                        &mut self.filament_edits.full_fan_speed_layer,
                                        0..=20
                                    )
                                );
                            }
                        },
                    );
                    if reset {
                        if let Some(base) = &base_material {
                            self.filament_edits.fan_min_pct = base.fan_min_pct;
                            self.filament_edits.fan_max_pct = base.fan_max_pct;
                            self.filament_edits.bridge_fan_pct = base.bridge_fan_pct;
                            self.filament_edits.disable_fan_first_layers =
                                base.disable_fan_first_layers;
                            self.filament_edits.full_fan_speed_layer = base.full_fan_speed_layer;
                        }
                        changed = true;
                    }

                    let mut reset = false;
                    settings_card(
                        ui,
                        palette,
                        "Adhesion, Retraction & Support Interface",
                        &[
                            "Auto model brim",
                            "Flow ratio",
                            "First layer flow ratio",
                            "Retraction multiplier",
                            "Avoid crossing perimeters",
                            "First layer Z offset",
                            "Override retraction distance",
                            "Emit Marlin Linear Advance",
                            "Support Z contact gap",
                            "Support interface layers",
                            "Support interface spacing",
                        ],
                        &search,
                        &mut reset,
                        |ui, advanced| {
                            changed |= row!(
                                search,
                                "Auto model brim",
                                num(
                                    ui,
                                    "Auto model brim",
                                    &mut self.filament_edits.auto_brim_mm,
                                    0.0..=15.0,
                                    1,
                                    " mm"
                                )
                            );
                            changed |= row!(
                                search,
                                "Flow ratio",
                                num(
                                    ui,
                                    "Flow ratio",
                                    &mut self.filament_edits.flow_ratio,
                                    0.80..=1.20,
                                    3,
                                    ""
                                )
                            );
                            changed |= row!(
                                search,
                                "First layer flow ratio",
                                num(
                                    ui,
                                    "First layer flow ratio",
                                    &mut self.filament_edits.first_layer_flow_ratio,
                                    0.80..=1.20,
                                    3,
                                    ""
                                )
                            );
                            changed |= row!(
                                search,
                                "Retraction multiplier",
                                num(
                                    ui,
                                    "Retraction multiplier",
                                    &mut self.filament_edits.retract_multiplier,
                                    0.2..=3.0,
                                    2,
                                    ""
                                )
                            );
                            if advanced {
                                changed |= row!(
                                    search,
                                    "Avoid crossing perimeters",
                                    check(
                                        ui,
                                        "Avoid crossing perimeters",
                                        &mut self.filament_edits.avoid_crossing_perimeters
                                    )
                                );
                                changed |= row!(
                                    search,
                                    "First layer Z offset",
                                    num(
                                        ui,
                                        "First layer Z offset",
                                        &mut self.filament_edits.first_layer_z_offset_mm,
                                        -0.2..=0.2,
                                        3,
                                        " mm"
                                    )
                                );
                                changed |= row!(
                                    search,
                                    "Override retraction distance",
                                    check(
                                        ui,
                                        "Override retraction distance",
                                        &mut self.filament_edits.use_retract_override
                                    )
                                );
                                if self.filament_edits.use_retract_override {
                                    changed |= row!(
                                        search,
                                        "Retraction override",
                                        num(
                                            ui,
                                            "Retraction override",
                                            &mut self.filament_edits.retract_override_mm,
                                            0.0..=5.0,
                                            2,
                                            " mm"
                                        )
                                    );
                                }
                                changed |= row!(
                                    search,
                                    "Emit Marlin Linear Advance",
                                    check(
                                        ui,
                                        "Emit Marlin Linear Advance (M900)",
                                        &mut self.filament_edits.use_linear_advance
                                    )
                                );
                                if self.filament_edits.use_linear_advance {
                                    changed |= row!(
                                        search,
                                        "Linear Advance K",
                                        num(
                                            ui,
                                            "Linear Advance K",
                                            &mut self.filament_edits.linear_advance_k,
                                            0.0..=2.0,
                                            3,
                                            ""
                                        )
                                    );
                                }
                                changed |= row!(
                                    search,
                                    "Support Z contact gap",
                                    num(
                                        ui,
                                        "Support Z contact gap",
                                        &mut self.filament_edits.support_z_gap_mm,
                                        0.05..=0.60,
                                        2,
                                        " mm"
                                    )
                                );
                                changed |= row!(
                                    search,
                                    "Support interface layers",
                                    count(
                                        ui,
                                        "Support interface layers",
                                        &mut self.filament_edits.support_interface_layers,
                                        0..=6
                                    )
                                );
                                changed |= row!(
                                    search,
                                    "Support interface spacing",
                                    num(
                                        ui,
                                        "Support interface spacing",
                                        &mut self.filament_edits.support_interface_spacing_mm,
                                        0.2..=2.0,
                                        2,
                                        " mm"
                                    )
                                );
                            }
                        },
                    );
                    if reset {
                        if let Some(base) = &base_material {
                            self.filament_edits.retract_multiplier = base.retract_multiplier;
                            self.filament_edits.avoid_crossing_perimeters =
                                base.avoid_crossing_perimeters;
                            self.filament_edits.auto_brim_mm = base.auto_brim_mm;
                            self.filament_edits.flow_ratio = base.flow_ratio;
                            self.filament_edits.first_layer_flow_ratio =
                                base.first_layer_flow_ratio;
                            self.filament_edits.first_layer_z_offset_mm =
                                base.first_layer_z_offset_mm;
                            self.filament_edits.use_retract_override = base.use_retract_override;
                            self.filament_edits.retract_override_mm = base.retract_override_mm;
                            self.filament_edits.use_linear_advance = base.use_linear_advance;
                            self.filament_edits.linear_advance_k = base.linear_advance_k;
                            self.filament_edits.support_z_gap_mm = base.support_z_gap_mm;
                            self.filament_edits.support_interface_layers =
                                base.support_interface_layers;
                            self.filament_edits.support_interface_spacing_mm =
                                base.support_interface_spacing_mm;
                        }
                        changed = true;
                    }
                });
            if changed {
                self.filament_edits.dirty = true;
            }
        });
    }

    pub(super) fn printers_page(&mut self, ctx: &egui::Context) {
        let base_printer = self
            .catalog
            .as_ref()
            .and_then(|catalog| catalog.machine(&self.machine_id))
            .map(|machine| PrinterEdits::from_profile(&machine.profile));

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
                    if ui
                        .button("Setup & tune...")
                        .on_hover_text(
                            "Walk through the machine, filament, test prints, and measured results.",
                        )
                        .clicked()
                    {
                        self.open_setup();
                    }
                    if ui
                        .button("New printer...")
                        .on_hover_text("Create a new printer profile from a starter template.")
                        .clicked()
                    {
                        self.wizard_open = true;
                    }
                    if ui.button("Import from another slicer...").clicked() {
                        self.import_panel.open = !self.import_panel.open;
                    }
                    if ui.button("Save as new...").clicked() {
                        self.printer_edits.save_as_open = !self.printer_edits.save_as_open;
                    }
                    if ui
                        .add(
                            egui::Button::new(
                                RichText::new("Save printer")
                                    .strong()
                                    .color(Color32::WHITE),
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
            ui.label(
                RichText::new(format!(
                    "Saves to {}.toml. The firmware it drives is not changed.",
                    self.machine_id
                ))
                .small()
                .color(palette.muted_text),
            );
            if let Some(label) = self.profile_example {
                ui.label(RichText::new(label).small().color(palette.muted_text));
            }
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
            if self.import_panel.open {
                ui.add_space(6.0);
                let config_dir = self.config_dir.clone();
                let written = egui::Frame::group(ui.style())
                    .show(ui, |ui| {
                        ui.label(RichText::new("Import from another slicer").strong());
                        self.import_panel.ui(ui, &config_dir)
                    })
                    .inner;
                if written {
                    self.reload_catalog();
                    self.mark_settings_stale();
                    let summary = self
                        .import_panel
                        .take_summary()
                        .unwrap_or_else(|| "Imported profiles".to_string());
                    self.set_notice(Notice::Info(summary));
                }
            }
            ui.separator();
            let mut search = SettingsSearch::load(ui.ctx(), "printers");
            search.ui(ui, "printers");
            ui.add_space(6.0);

            let mut changed = false;
            egui::ScrollArea::vertical()
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    let mut reset = false;
                    settings_card(
                        ui,
                        palette,
                        "Extruder & Nozzle",
                        &[
                            "Display name",
                            "Nozzle diameter",
                            "Extrusion width",
                            "First layer extrusion width",
                            "First layer height",
                            "Min adaptive layer height",
                            "Max adaptive layer height",
                            "Hotend max flow",
                            "Base retraction",
                        ],
                        &search,
                        &mut reset,
                        |ui, advanced| {
                            if search.hit("Display name") {
                                ui.horizontal(|ui| {
                                    ui.label("Display name");
                                    changed |= ui
                                        .text_edit_singleline(&mut self.printer_edits.name)
                                        .changed();
                                });
                            }
                            changed |= row!(
                                search,
                                "Nozzle diameter",
                                num(
                                    ui,
                                    "Nozzle diameter",
                                    &mut self.printer_edits.nozzle_diameter_mm,
                                    0.2..=1.2,
                                    2,
                                    " mm"
                                )
                            );
                            if advanced {
                                changed |= row!(
                                    search,
                                    "Extrusion width",
                                    num(
                                        ui,
                                        "Extrusion width",
                                        &mut self.printer_edits.extrusion_width_mm,
                                        0.2..=1.5,
                                        2,
                                        " mm"
                                    )
                                );
                                changed |= row!(
                                    search,
                                    "First layer extrusion width",
                                    num(
                                        ui,
                                        "First layer extrusion width",
                                        &mut self.printer_edits.first_layer_extrusion_width_mm,
                                        0.2..=1.5,
                                        3,
                                        " mm"
                                    )
                                );
                                changed |= row!(
                                    search,
                                    "First layer height",
                                    num(
                                        ui,
                                        "First layer height",
                                        &mut self.printer_edits.first_layer_height_mm,
                                        0.10..=0.40,
                                        2,
                                        " mm"
                                    )
                                );
                                changed |= row!(
                                    search,
                                    "Min adaptive layer height",
                                    num(
                                        ui,
                                        "Min adaptive layer height",
                                        &mut self.printer_edits.min_layer_height_mm,
                                        0.04..=0.20,
                                        2,
                                        " mm"
                                    )
                                );
                                changed |= row!(
                                    search,
                                    "Max adaptive layer height",
                                    num(
                                        ui,
                                        "Max adaptive layer height",
                                        &mut self.printer_edits.max_layer_height_mm,
                                        0.16..=0.60,
                                        2,
                                        " mm"
                                    )
                                );
                                changed |= row!(
                                    search,
                                    "Hotend max flow",
                                    num(
                                        ui,
                                        "Hotend max flow",
                                        &mut self.printer_edits.max_volumetric_flow_mm3_s,
                                        4.0..=50.0,
                                        1,
                                        " mm³/s"
                                    )
                                );
                                changed |= row!(
                                    search,
                                    "Base retraction",
                                    num(
                                        ui,
                                        "Base retraction",
                                        &mut self.printer_edits.base_retract_mm,
                                        0.0..=8.0,
                                        2,
                                        " mm"
                                    )
                                );
                            }
                        },
                    );
                    if reset {
                        if let Some(base) = &base_printer {
                            self.printer_edits.name = base.name.clone();
                            self.printer_edits.nozzle_diameter_mm = base.nozzle_diameter_mm;
                            self.printer_edits.extrusion_width_mm = base.extrusion_width_mm;
                            self.printer_edits.first_layer_extrusion_width_mm =
                                base.first_layer_extrusion_width_mm;
                            self.printer_edits.first_layer_height_mm = base.first_layer_height_mm;
                            self.printer_edits.min_layer_height_mm = base.min_layer_height_mm;
                            self.printer_edits.max_layer_height_mm = base.max_layer_height_mm;
                            self.printer_edits.max_volumetric_flow_mm3_s =
                                base.max_volumetric_flow_mm3_s;
                            self.printer_edits.base_retract_mm = base.base_retract_mm;
                        }
                        changed = true;
                    }

                    let mut reset = false;
                    settings_card(
                        ui,
                        palette,
                        "Motion, Arc Fitting & Z-Hop",
                        &[
                            "Max print speed",
                            "Travel speed",
                            "Max XY velocity",
                            "Max Z velocity",
                            "Max acceleration",
                            "Gantry clearance",
                            "Adaptive Pressure Advance",
                            "Per-feature acceleration",
                            "Enable G2/G3 arc fitting",
                            "Z-hop type",
                            "Z-hop height",
                            "Spiral hop radius",
                            "Quantize Z to leadscrew step",
                        ],
                        &search,
                        &mut reset,
                        |ui, advanced| {
                            changed |= row!(
                                search,
                                "Max print speed",
                                num(
                                    ui,
                                    "Max print speed",
                                    &mut self.printer_edits.max_print_speed_mm_s,
                                    20.0..=400.0,
                                    0,
                                    " mm/s"
                                )
                            );
                            changed |= row!(
                                search,
                                "Travel speed",
                                num(
                                    ui,
                                    "Travel speed",
                                    &mut self.printer_edits.travel_speed_mm_s,
                                    40.0..=500.0,
                                    0,
                                    " mm/s"
                                )
                            );
                            if advanced {
                                changed |= row!(
                                    search,
                                    "Max XY velocity",
                                    num(
                                        ui,
                                        "Max XY velocity",
                                        &mut self.printer_edits.max_speed_xy_mm_s,
                                        40.0..=600.0,
                                        0,
                                        " mm/s"
                                    )
                                );
                                changed |= row!(
                                    search,
                                    "Max Z velocity",
                                    num(
                                        ui,
                                        "Max Z velocity",
                                        &mut self.printer_edits.max_speed_z_mm_s,
                                        2.0..=300.0,
                                        0,
                                        " mm/s"
                                    )
                                );
                                changed |= row!(
                                    search,
                                    "Max acceleration",
                                    num(
                                        ui,
                                        "Max acceleration",
                                        &mut self.printer_edits.max_accel_mm_s2,
                                        200.0..=15000.0,
                                        0,
                                        " mm/s²"
                                    )
                                );
                                if search.hit("Gantry clearance") {
                                    changed |= ui
                                        .add(
                                            egui::Slider::new(
                                                &mut self.printer_edits.gantry_clearance_mm,
                                                0.0..=200.0,
                                            )
                                            .fixed_decimals(1)
                                            .suffix(" mm")
                                            .text("Gantry clearance (0 = not set)"),
                                        )
                                        .on_hover_text(
                                            "Space under the gantry at bed height. Sequential printing rejects parts that do not fit under it.",
                                        )
                                        .changed();
                                }
                                changed |= row!(
                                    search,
                                    "Adaptive Pressure Advance",
                                    check(
                                        ui,
                                        "Adaptive Pressure Advance (SET_PRESSURE_ADVANCE / M900)",
                                        &mut self.printer_edits.use_adaptive_pa
                                    )
                                );
                                if self.printer_edits.use_adaptive_pa {
                                    for (label, value) in [
                                        ("Outer wall PA", &mut self.printer_edits.pa_outer_wall),
                                        ("Inner wall PA", &mut self.printer_edits.pa_inner_wall),
                                        ("Infill PA", &mut self.printer_edits.pa_infill),
                                        ("Overhang PA", &mut self.printer_edits.pa_overhang),
                                        (
                                            "First layer PA",
                                            &mut self.printer_edits.pa_first_layer,
                                        ),
                                    ] {
                                        changed |= row!(
                                            search,
                                            label,
                                            num(ui, label, value, 0.0..=0.20, 3, "")
                                        );
                                    }
                                    changed |= row!(
                                        search,
                                        "PA smooth time",
                                        num(
                                            ui,
                                            "PA smooth time (Klipper)",
                                            &mut self.printer_edits.pa_smooth_time_s,
                                            0.010..=0.100,
                                            3,
                                            " s"
                                        )
                                    );
                                }
                                changed |= row!(
                                    search,
                                    "Per-feature acceleration",
                                    check(
                                        ui,
                                        "Per-feature acceleration (SET_VELOCITY_LIMIT / M204)",
                                        &mut self.printer_edits.use_per_feature_accel
                                    )
                                );
                                if self.printer_edits.use_per_feature_accel {
                                    let cap = self.printer_edits.max_accel_mm_s2.max(50.0);
                                    for (label, value) in [
                                        (
                                            "Outer wall accel",
                                            &mut self.printer_edits.accel_outer_wall_mm_s2,
                                        ),
                                        (
                                            "Inner wall accel",
                                            &mut self.printer_edits.accel_inner_wall_mm_s2,
                                        ),
                                        (
                                            "Infill accel",
                                            &mut self.printer_edits.accel_infill_mm_s2,
                                        ),
                                        (
                                            "First layer accel",
                                            &mut self.printer_edits.accel_first_layer_mm_s2,
                                        ),
                                        (
                                            "Overhang accel",
                                            &mut self.printer_edits.accel_overhang_mm_s2,
                                        ),
                                    ] {
                                        changed |= row!(
                                            search,
                                            label,
                                            num(ui, label, value, 50.0..=cap, 0, " mm/s²")
                                        );
                                    }
                                }
                                changed |= row!(
                                    search,
                                    "Enable G2/G3 arc fitting",
                                    check(
                                        ui,
                                        "Enable G2/G3 arc fitting",
                                        &mut self.printer_edits.arc_fitting_enabled
                                    )
                                );
                                if self.printer_edits.arc_fitting_enabled {
                                    changed |= row!(
                                        search,
                                        "Arc chordal tolerance",
                                        num(
                                            ui,
                                            "Arc chordal tolerance",
                                            &mut self.printer_edits.arc_chordal_tolerance_mm,
                                            0.002..=0.05,
                                            4,
                                            " mm"
                                        )
                                    );
                                }
                                if search.hit("Z-hop type") {
                                    ui.horizontal(|ui| {
                                        ui.label("Z-hop type");
                                        changed |= choice(
                                            ui,
                                            "pr-zhop-type",
                                            &mut self.printer_edits.zhop_type,
                                            &[
                                                ("normal", "normal"),
                                                ("slope", "slope"),
                                                ("spiral", "spiral"),
                                            ],
                                        );
                                    });
                                }
                                changed |= row!(
                                    search,
                                    "Z-hop height",
                                    num(
                                        ui,
                                        "Z-hop height",
                                        &mut self.printer_edits.zhop_height_mm,
                                        0.0..=2.0,
                                        2,
                                        " mm"
                                    )
                                );
                                if self.printer_edits.zhop_type == "spiral" {
                                    changed |= row!(
                                        search,
                                        "Spiral hop radius",
                                        num(
                                            ui,
                                            "Spiral hop radius",
                                            &mut self.printer_edits.zhop_spiral_radius_mm,
                                            0.1..=5.0,
                                            2,
                                            " mm"
                                        )
                                    );
                                }
                                changed |= row!(
                                    search,
                                    "Quantize Z to leadscrew step",
                                    check(
                                        ui,
                                        "Quantize Z to leadscrew step",
                                        &mut self.printer_edits.quantize_to_leadscrew
                                    )
                                );
                                if self.printer_edits.quantize_to_leadscrew {
                                    changed |= row!(
                                        search,
                                        "Leadscrew step",
                                        num(
                                            ui,
                                            "Leadscrew step",
                                            &mut self.printer_edits.leadscrew_step_mm,
                                            0.005..=0.5,
                                            3,
                                            " mm"
                                        )
                                    );
                                }
                            }
                        },
                    );
                    if reset {
                        if let Some(base) = &base_printer {
                            self.printer_edits.max_print_speed_mm_s = base.max_print_speed_mm_s;
                            self.printer_edits.travel_speed_mm_s = base.travel_speed_mm_s;
                            self.printer_edits.max_speed_xy_mm_s = base.max_speed_xy_mm_s;
                            self.printer_edits.max_speed_z_mm_s = base.max_speed_z_mm_s;
                            self.printer_edits.max_accel_mm_s2 = base.max_accel_mm_s2;
                            self.printer_edits.gantry_clearance_mm = base.gantry_clearance_mm;
                            self.printer_edits.use_adaptive_pa = base.use_adaptive_pa;
                            self.printer_edits.pa_outer_wall = base.pa_outer_wall;
                            self.printer_edits.pa_inner_wall = base.pa_inner_wall;
                            self.printer_edits.pa_infill = base.pa_infill;
                            self.printer_edits.pa_overhang = base.pa_overhang;
                            self.printer_edits.pa_first_layer = base.pa_first_layer;
                            self.printer_edits.pa_smooth_time_s = base.pa_smooth_time_s;
                            self.printer_edits.use_per_feature_accel = base.use_per_feature_accel;
                            self.printer_edits.accel_outer_wall_mm_s2 = base.accel_outer_wall_mm_s2;
                            self.printer_edits.accel_inner_wall_mm_s2 = base.accel_inner_wall_mm_s2;
                            self.printer_edits.accel_infill_mm_s2 = base.accel_infill_mm_s2;
                            self.printer_edits.accel_first_layer_mm_s2 =
                                base.accel_first_layer_mm_s2;
                            self.printer_edits.accel_overhang_mm_s2 = base.accel_overhang_mm_s2;
                            self.printer_edits.arc_fitting_enabled = base.arc_fitting_enabled;
                            self.printer_edits.arc_chordal_tolerance_mm =
                                base.arc_chordal_tolerance_mm;
                            self.printer_edits.zhop_type = base.zhop_type.clone();
                            self.printer_edits.zhop_height_mm = base.zhop_height_mm;
                            self.printer_edits.zhop_spiral_radius_mm = base.zhop_spiral_radius_mm;
                            self.printer_edits.quantize_to_leadscrew = base.quantize_to_leadscrew;
                            self.printer_edits.leadscrew_step_mm = base.leadscrew_step_mm;
                        }
                        changed = true;
                    }

                    let mut reset = false;
                    settings_card(
                        ui,
                        palette,
                        "Part Cooling & CPAP",
                        &[
                            "Max power cap",
                            "Min spin floor",
                            "Blower type",
                            "Overhang boost",
                            "Fan lead time",
                            "Min layer time",
                            "Min slowdown speed",
                        ],
                        &search,
                        &mut reset,
                        |ui, advanced| {
                            let cap_changed = row!(
                                search,
                                "Max power cap",
                                num(
                                    ui,
                                    "Max power cap",
                                    &mut self.printer_edits.max_power_cap_pct,
                                    1.0..=100.0,
                                    0,
                                    "%"
                                )
                            );
                            if cap_changed {
                                if self.printer_edits.min_spin_floor_pct
                                    >= self.printer_edits.max_power_cap_pct
                                {
                                    self.printer_edits.min_spin_floor_pct =
                                        (self.printer_edits.max_power_cap_pct - 1.0).max(0.0);
                                }
                                changed = true;
                            }
                            let max_floor = (self.printer_edits.max_power_cap_pct - 1.0).max(0.0);
                            changed |= row!(
                                search,
                                "Min spin floor",
                                num(
                                    ui,
                                    "Min spin floor",
                                    &mut self.printer_edits.min_spin_floor_pct,
                                    0.0..=max_floor,
                                    0,
                                    "%"
                                )
                            );
                            if advanced {
                                if search.hit("Blower type") {
                                    ui.horizontal(|ui| {
                                        ui.label("Blower type");
                                        changed |= ui
                                            .text_edit_singleline(
                                                &mut self.printer_edits.cooling_type,
                                            )
                                            .changed();
                                    });
                                }
                                changed |= row!(
                                    search,
                                    "Overhang boost",
                                    num(
                                        ui,
                                        "Overhang boost",
                                        &mut self.printer_edits.overhang_boost_pct,
                                        0.0..=100.0,
                                        0,
                                        "%"
                                    )
                                );
                                changed |= row!(
                                    search,
                                    "Fan lead time",
                                    num(
                                        ui,
                                        "Fan lead time",
                                        &mut self.printer_edits.fan_lead_time_ms,
                                        0.0..=2000.0,
                                        0,
                                        " ms"
                                    )
                                );
                                changed |= row!(
                                    search,
                                    "Min layer time",
                                    num(
                                        ui,
                                        "Min layer time (0 = off)",
                                        &mut self.printer_edits.min_layer_time_s,
                                        0.0..=60.0,
                                        1,
                                        " s"
                                    )
                                );
                                if self.printer_edits.min_layer_time_s > 0.0 {
                                    changed |= row!(
                                        search,
                                        "Min slowdown speed",
                                        num(
                                            ui,
                                            "Min slowdown speed",
                                            &mut self.printer_edits.min_print_speed_mm_s,
                                            1.0..=100.0,
                                            1,
                                            " mm/s"
                                        )
                                    );
                                }
                            }
                        },
                    );
                    if reset {
                        if let Some(base) = &base_printer {
                            self.printer_edits.cooling_type = base.cooling_type.clone();
                            self.printer_edits.max_power_cap_pct = base.max_power_cap_pct;
                            self.printer_edits.min_spin_floor_pct = base.min_spin_floor_pct;
                            self.printer_edits.overhang_boost_pct = base.overhang_boost_pct;
                            self.printer_edits.fan_lead_time_ms = base.fan_lead_time_ms;
                            self.printer_edits.min_layer_time_s = base.min_layer_time_s;
                            self.printer_edits.min_print_speed_mm_s = base.min_print_speed_mm_s;
                        }
                        changed = true;
                    }

                    let mut reset = false;
                    settings_card(
                        ui,
                        palette,
                        "Bed Probe & Mesh",
                        &[
                            "Probe type",
                            "Adaptive bed mesh",
                            "Emit mesh command in G-code",
                            "Adaptive mesh margin",
                        ],
                        &search,
                        &mut reset,
                        |ui, advanced| {
                            if search.hit("Probe type") {
                                let previous = self.printer_edits.probe_type.clone();
                                ui.horizontal(|ui| {
                                    ui.label("Probe type");
                                    changed |= choice(
                                        ui,
                                        "pr-probe-type",
                                        &mut self.printer_edits.probe_type,
                                        &[
                                            ("none", "none"),
                                            ("bltouch", "bltouch"),
                                            ("eddy", "eddy"),
                                        ],
                                    );
                                });
                                if self.printer_edits.probe_type != previous
                                    && self.printer_edits.probe_type == "none"
                                {
                                    self.printer_edits.mesh_in_gcode = false;
                                }
                            }
                            if advanced && self.printer_edits.probe_type != "none" {
                                changed |= row!(
                                    search,
                                    "Adaptive bed mesh",
                                    check(
                                        ui,
                                        "Adaptive bed mesh",
                                        &mut self.printer_edits.adaptive_mesh
                                    )
                                );
                                changed |= row!(
                                    search,
                                    "Emit mesh command in G-code",
                                    check(
                                        ui,
                                        "Emit mesh command in G-code",
                                        &mut self.printer_edits.mesh_in_gcode
                                    )
                                );
                                changed |= row!(
                                    search,
                                    "Adaptive mesh margin",
                                    num(
                                        ui,
                                        "Adaptive mesh margin",
                                        &mut self.printer_edits.adaptive_margin_mm,
                                        0.0..=50.0,
                                        1,
                                        " mm"
                                    )
                                );
                            }
                        },
                    );
                    if reset {
                        if let Some(base) = &base_printer {
                            self.printer_edits.probe_type = base.probe_type.clone();
                            self.printer_edits.adaptive_mesh = base.adaptive_mesh;
                            self.printer_edits.mesh_in_gcode = base.mesh_in_gcode;
                            self.printer_edits.adaptive_margin_mm = base.adaptive_margin_mm;
                        }
                        changed = true;
                    }

                    if self.printer_edits.has_network {
                        let mut reset = false;
                        settings_card(
                            ui,
                            palette,
                            "Network & Dispatch",
                            &[
                                "Host",
                                "Port",
                                "Wake printer on upload",
                                "Power device",
                                "Auto-start print after upload",
                            ],
                            &search,
                            &mut reset,
                            |ui, advanced| {
                                ui.label(
                                    RichText::new(format!(
                                        "Protocol: {}",
                                        self.printer_edits.network_protocol
                                    ))
                                    .small()
                                    .color(palette.muted_text),
                                );
                                if search.hit("Host") {
                                    ui.horizontal(|ui| {
                                        ui.label("Host");
                                        changed |= ui
                                            .text_edit_singleline(
                                                &mut self.printer_edits.network_host,
                                            )
                                            .changed();
                                    });
                                }
                                if search.hit("Port") {
                                    ui.horizontal(|ui| {
                                        ui.label("Port");
                                        changed |= ui
                                            .add(
                                                egui::DragValue::new(
                                                    &mut self.printer_edits.network_port,
                                                )
                                                .range(1..=65535),
                                            )
                                            .changed();
                                    });
                                }
                                if advanced {
                                    changed |= row!(
                                        search,
                                        "Wake printer on upload",
                                        check(
                                            ui,
                                            "Wake printer on upload",
                                            &mut self.printer_edits.wake_on_upload
                                        )
                                    );
                                    if self.printer_edits.wake_on_upload
                                        && search.hit("Power device")
                                    {
                                        ui.horizontal(|ui| {
                                            ui.label("Power device");
                                            changed |= ui
                                                .text_edit_singleline(
                                                    &mut self.printer_edits.power_device,
                                                )
                                                .changed();
                                        });
                                    }
                                    changed |= row!(
                                        search,
                                        "Auto-start print after upload",
                                        check(
                                            ui,
                                            "Auto-start print after upload",
                                            &mut self.printer_edits.auto_start_print
                                        )
                                    );
                                }
                            },
                        );
                        if reset {
                            if let Some(base) = &base_printer {
                                self.printer_edits.network_host = base.network_host.clone();
                                self.printer_edits.network_port = base.network_port;
                                self.printer_edits.wake_on_upload = base.wake_on_upload;
                                self.printer_edits.power_device = base.power_device.clone();
                                self.printer_edits.auto_start_print = base.auto_start_print;
                            }
                            changed = true;
                        }
                    }

                    // These two cards own their own state and are not part of the row search.
                    if !search.active() {
                        let mut fw_updated = false;
                        if let Some(machine) = self
                            .catalog
                            .as_ref()
                            .and_then(|c| c.machine(&self.machine_id))
                        {
                            let toml_path =
                                self.config_dir.join(format!("{}.toml", self.machine_id));
                            let profile = machine.profile.clone();
                            section_card(ui, palette, "Firmware Sync & Drift Guard", |ui| {
                                fw_updated = self.firmware_sync.show(ui, &profile, &toml_path);
                            });
                            section_card(ui, palette, "Mod & Hardware Physics Wizard", |ui| {
                                fw_updated |= self.mod_wizard.show(ui, &profile, &toml_path);
                            });
                        }
                        if fw_updated {
                            self.reload_catalog();
                            self.sync_edits_from_catalog();
                            self.mark_settings_stale();
                            self.set_notice(Notice::Info(format!(
                                "Synced firmware values into {}.toml",
                                self.machine_id
                            )));
                        }
                    }
                });
            if changed {
                self.printer_edits.dirty = true;
            }
        });
    }
}
