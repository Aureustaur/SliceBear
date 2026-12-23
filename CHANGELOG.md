# Changelog

All notable changes to SliceBear are recorded here. Releases are tagged from
`main`; the GitHub release page carries the same entries with download links and
checksums.

## v2.0.0 — 2026-12-23

Turns SliceBear into a universal modded-printer platform: deep Klipper/Moonraker/Marlin hardware and `#*# SAVE_CONFIG` accelerometer/input-shaper discovery, shaper-type physics and VFA dodging, a built-in Mod Hardware Catalog with partial saves, firmware-first New Printer onboarding, four new hardened calibration generators with enclosure-aware headers, an Effective Tuning Inspector, and a per-`(machine × material)` Tuning Scorecard.

### Firmware Sync, Accelerometers & Hardware Discovery

- **Universal Klipper `#*# SAVE_CONFIG` & accelerometer sync (`6068ae7`).** `parse_printer_cfg` strips `#*#` prefixes and detects `lis2dw`, `adxl345`, and `mpu9250` accelerometers from Moonraker or pasted configs. Adds `shaper_type_x`/`shaper_type_y` and `moving_mass_g = 250.0` default on `MotionTrait`, one-click Firmware Sync import into `[traits.motion]`, separate X/Y shaper controls with **Save Motion & Shaper Only**, and populates Bearpole's measured EBB36 V2 `lis2dw` traits (`moving_mass_g = 340.0`, `2hump_ei` @ `39.6 / 39.2 Hz`).
- **Firmware-first New Printer onboarding (`11bf2bf`).** Discovers bed bounds / delta geometry / tower endstops, probe type, aux/exhaust fans, chamber heater, and `START_PRINT`/`PRINT_START` macro signatures from Moonraker, `printer.cfg`, or `M503`. Adds `StarterProfileSpec::from_firmware_snapshot`, **Import from Firmware** plus Enclosure & Probe controls in the New Printer Wizard, and clears stale imported/enclosure/probe state when switching archetypes (`6820a29`).

### Physics, Mod Catalog & VFA Dodging

- **Shaper-type physics & VFA dodging (`2cedb50`).** Weights curvature/cornering and motion-model acceleration ceilings by Klipper shaper type (`zv`, `mzv`, `ei`, `2hump_ei`, `3hump_ei`) via `shaper_accel_factor`, `solve_curvature_caps_typed`, and weighted `estimate_motion_limits`. Wires `avoid_speed_bands` VFA dodging into `SolverPipeline`.
- **Mod Hardware Catalog & partial saves (`2cedb50`, `6820a29`).** Adds `HOTEND_PRESETS` and `EXTRUDER_PRESETS` (`crates/slicebear-core/src/physics/catalog.rs`), editable `avoid_speed_bands`, and **Save Hotend & Extruder Only**. Fixes `ModWizardState` to track selected hotend/extruder presets, preserve `avoid_speed_bands`, and persist motion traits inside `apply_to_toml`.

### Calibrations, Enclosure Headers & Toolpath Hardening

- **Four new calibration tools & enclosure-aware headers (`c771134`, `6820a29`).** Adds **Flow Ratio Tiles** (with active spool `flow_ratio` sync and quick-pick buttons), **Dimensional & Holes Coupon** (live caliper preview → `shrinkage_xy_pct`, `xy_hole_compensation_mm`, `elephant_foot_compensation_mm`), **First-Layer Squish Patches** (with optional `first_layer_z_offset_mm` write-back), and **VFA Speed Sweep** (`avoid_speed_bands`). Reuses `emit_enclosure_start`/`emit_enclosure_end` across calibration and Quick Tune headers for chamber temp, heat-soak dwell, and aux/exhaust fans.
- **Hardened calibration G-code & UI (`6820a29`).** Adds per-layer accel caps / steady `M104` / cooling (`emit_cal_layer_state`), retract/unretract travel (`emit_cal_travel`), bordered alternating fills, circle-excluded scanlines with 2 outer shells, 2 bore shells, 3-layer solid floor/top, and connecting infill for the dimensional coupon, plus a 2-loop Layer 0 brim on the VFA speed sweep. Hides unused `Start`/`End`/`Step` controls per calibration mode.
- **1-Print Master Calibration Plate.** Adds a compact multi-zone plate (`<= 104×80 mm`, fits 120×120 mm small beds, deltas, and CoreXY) with **New Spool (Locked Temp)** mode (First-Layer Squish, Flow Ratio Tiles, Dimensional & Holes Coupon, scoped PA/LA L-chevron restored immediately after each chevron, Retract & Wipe stringing posts, plus optional Max Flow or VFA Sweep fin) and **Cold-Start (Staged Temp)** mode (flat coupons at nominal temp through `4.0 mm`, then a 5-zone Temp & Bridge tower above `4.0 mm`). Includes toggleable modules, one-click presets, unified multi-result write-back with active spool sync, a **Launch 1-Print Master Plate** button in the Tuning Scorecard, and CLI `slicebear calibrate master --master-mode new-spool|cold-start --master-fin none|max-flow|vfa`.

### Effective Tuning Inspector & Tuning Scorecard

- **Provenance inspector & scorecard (`98f9b64`, `6820a29`).** Adds `crates/slicebear-core/src/tuning.rs`, a collapsible **Effective Tuning Inspector (Why these values?)** in **Print Settings** and **Filaments** (with an amber warning when unsaved edits exist), and a per-`(machine × material)` **Tuning Scorecard** with one-click launch buttons on **Calibration** and **Setup & Tune**.

## v1.26.0 — 2026-12-23

Adds enclosed/ASA printing controls and Creality K1 multi-fan support, Klipper firmware preflight checks, material-scoped print profile saves, Z-interval slicing speedup, sharp-corner seam hiding, per-role extrusion widths, snug column supports with Plater quick toggles, hardened 3MF/ZIP import guards, and UI modularization.

### Profiles, Enclosure & Adhesion

- **Creality K1 multi-fan & chamber control.** Adds `[cooling]` fields `has_aux_fan`, `aux_fan_index`, `has_exhaust_fan`, `exhaust_fan_index`, and `has_chamber_heater` plus `materials.toml` fields `aux_fan_pct`, `exhaust_fan_pct`, `end_exhaust_fan_pct`, `chamber_temp_c`, `heat_soak_min`, and `shrinkage_xy_pct`. Emits `M141`/`M191` for active heaters (passive-enclosure comment otherwise), `G4` bed heat-soak dwell, `M106 P{aux|exhaust}` lifecycle commands, and enables K1 aux/exhaust/chamber defaults in `configs/k1.toml` and `configs/materials.toml`.
- **Mouse-ear brims & draft shield.** Adds `brim_type` (`"full"` | `"mouse_ears"`), `mouse_ear_radius_mm`, and `draft_shield` to `[print]`, CLI flags (`--brim-type`, `--mouse-ear-radius`, `--draft-shield`, `--heat-soak-min`, `--shrinkage-xy`), and Print Settings UI.
- **Material-scoped print saves.** Adds atomic, validated saving into `[print.materials.<id>]` without overwriting machine base `[print]` or `[speeds]`.

### Slicer Engine & Supports

- **Z-interval triangle bucketing.** Pre-buckets triangles per plane via `partition_point` on sorted `planes` in `slicer.rs` while preserving deterministic mesh triangle order.
- **Sharp-corner seam hiding.** Biases `aligned` and `nearest` outer-wall seam selection into concave inside corners (`-8.0`) and sharp convex corners (`-3.0`) while keeping painted seam preferences/blockers strictly higher priority and leaving `rear` pure `-y`.
- **Per-role extrusion widths.** Adds optional `outer_wall_width_mm`, `inner_wall_width_mm`, `infill_width_mm`, and `top_surface_width_mm` for Layer 1+ (keeping Layer 0 on `first_layer_width_mm`), validated within `0.5× ..= 2.5×` nozzle diameter.
- **Snug column supports.** Adds `support_style = "tree" | "snug"` (`--support-style`, `--support-build-plate-only`), projecting overhang footprints straight down with interface layers and `build_plate_only` filtering. Adds compact inline **`Tree` / `Snug`** and **`Plate only`** controls beside **Supports** in Plater Quick Settings.
- **Directional airflow & ZIP hardening.** Switches `gcode.rs` to `evaluate_path_with_points` for curved toolpath airflow evaluation and hardens `slicebear-import/src/zip_read.rs` with entry-count, total-byte, and overflow guards.

### Firmware Preflight & Desktop App

- **Klipper preflight warnings.** Extends `FirmwareSnapshot` with `extruder_max_temp_c`, `bed_max_temp_c`, and `start_print_meshes_bed` to flag tight `<10 °C` nozzle / `<5 °C` bed `max_temp` margin, double `BED_MESH_CALIBRATE`, and Critical/Warning drift in Firmware Sync.
- **UI modularization.** Splits `crates/slicebear-ui/src/app.rs` (11,791 → 8,665 lines) into `app/camera.rs`, `app/gizmo.rs`, `app/spools.rs`, and `app/printer_io.rs` with zero behavioral changes.
- **CLI & docs.** Boxes `SliceArgs` and `CalibrateArgs` enum variants in `slicebear-cli` to satisfy strict clippy and documents all new keys in `ROADMAP.md` and `docs/PRINTERS.md`.

## v1.25.0 — 2026-12-23

Adds a **Creality K1** profile with `load_cell` probe support, fleet-wide **ASA** profiles across Bearpole, 3DLS, and K1, reconciled Bearpole and 3DLS profiles, safer Mod Wizard cooling/duct saving, and core fan/solver bug fixes.

### Profiles & Materials

- **Creality K1 profile (`configs/k1.toml`).** Adds a standard 220×220×250 mm Creality K1 profile (rooted Klipper + Moonraker on port 7125, `load_cell` probe, 22.0 mm³/s ceramic hotend, 0.6 mm direct-drive retract, 12000 mm/s² max accel) with `draft`/`strong` presets and `petg`/`asa`/`tpu` overrides, registered in `shipped.rs`.
- **ASA profiles across all machines.** Adds `[print.materials.asa]` and per-machine `[materials.asa.overrides.*]` blocks for Bearpole, 3DLS, and Creality K1 (260/265 °C nozzle, 100 °C bed, 0.8 mm wipe, 1.05× first-layer flow, 5–6 mm auto-brim, and gentle cooling bands).
- **Bearpole & 3DLS reconciliation.** Restores Bearpole's calibrated hardware limits (`4000 mm/s²` accel, `14.1 mm³/s` flow, `0.5 mm` retract, base PLA `[speeds]` and `[print]`), fixes Bearpole's `[traits.cooling]` to `cpap_esc` while preserving the painted 340° duct arc (`[[280.0, 620.0]]`), raises Bearpole Draft `max_print_speed_mm_s` (`80` → `250 mm/s`), fixes Bearpole PETG CPAP cooling (`0–4%`, bridge `10%`), syncs Bearpole PLA+ calibration (`210 °C`, `0.70 mm` retract, `0.50 mm` wipe), and raises 3DLS `strong`/`petg` `max_print_speed_mm_s` (`80` → `100 mm/s`).

### Slicer & Solver Fixes

- **`load_cell` probe support.** Allows `probe.type = "load_cell"` in config validation, adaptive meshing, printer settings UI, and TOML saving.
- **Core fan & solver fixes.** Fixes three percentage-vs-PWM (`0..100` vs `0..255`) comparisons on `Emitter::fan` in `gcode.rs`, prevents `SolverPipeline` from installing `path_speed_cap` when it did not throttle below `req_speed`, avoids double-scaling `BlowerType::CpapEsc` percentages through `map_pwm_with_floor` in `layer_balance.rs`, and gates `evaluate_envelope_guard` on `traits.motion` and `weld_grid` on `traits.hotend` so cooling-only duct maps do not alter non-overhang speeds, accel, or fan output.

### Desktop App

- **Mod Wizard safety & seeding.** Resets wizard state when switching machines, seeds topology/blower/CFM/spin-up/min-PWM from `[extruder]` and `[cooling]` when `[traits]` is absent, and adds a **Save Duct & Cooling Only** button that updates `[traits.cooling]` (including `min_pwm_pct`) without touching calibrated flow, retraction, or acceleration limits.

## v1.24.0 — 2026-12-16

Adds part-prep and calibration tools, layer-level print control and modifiers, portable 3MF project files, planar cutting with dowel sockets, seam paint, surface finishes, editable printer profiles, and BenchBear print-job logging with spool preflight and completion sync.

### Slicer & CLI

- **Split to objects.** Multi-shell STLs and 3MFs split into independent plate parts with paint kept and one-step Undo and Redo.
- **Mirror and per-axis scale.** Adds **Mirror X / Y / Z** and locked or independent X/Y/Z scale. Odd mirror counts flip triangle winding so normals and overhang checks stay outward.
- **XY hole, XY contour and elephant-foot compensation.** Offsets outer contours and holes independently on every layer and insets the first layer for elephant-foot clearance. CLI flags, runtime overrides, profile saving and Print Settings sliders share the same validated ranges.
- **Binary STL export and repair command.** `Mesh::write_binary_stl`, **Export STL...** in the part menus, and `slicebear repair <in> -o <out>` write deterministic binary STL after repair or split.
- **Layer pause and color-change markers.** `--pause-at` / `--color-change-at` and Plater markers emit safe park/resume blocks with `PAUSE`, `M0` or `M600` at exact layer boundaries and draw ticks on the Layers scrub bar.
- **Height-range and per-object modifiers.** Plate-wide Z bands can change layer height, perimeters and infill density; selected parts can override perimeter count and sparse infill. Modifiers save with the plate and validate before slicing.
- **Overlapping-shell union and polymer warnings.** Non-zero fill turns overlapping closed shells into one solid while opposite-winding holes stay hollow. Polymer temperature mismatches with the nozzle or bed settings show in the filament editor, CLI and Plater notice.
- **Role time and mass breakdown.** `Stats` splits print seconds and filament grams by outer wall, inner wall, infill, solid, support and travel, shown in the **Last slice** card.
- **Planar cut with dowel sockets.** `CutPlane`, `cut_mesh` and `cut_mesh_with_options` split a watertight part along any plane into two capped manifold halves at `z = 0`, optionally with matching blind dowel sockets.
- **Seam enforcer and blocker paint.** New seam paint modes steer outer-wall seam placement; closed perimeters write `; SEAM: X Y` comments for preview markers.
- **3MF project save and load.** Writes a standard 3MF package plus `Metadata/slicebear_project.toml` with plates, transforms, paint, markers, modifiers, settings and selected machine/material/spool IDs. Opening the `.3mf` restores the workspace without repacking.
- **Fuzzy skin, gradual infill and bridge flow.** Adds deterministic fuzzy outer walls, banded gradual sparse infill, bridge extrusion flow scaling, and CLI flags and Print Settings controls for all six values. Graduated overhang slowdown and tree XY clearance are verified and documented.
- **Custom printer profile editing.** The Printers page edits build volume, filament diameter and custom Start, End, Pause and Filament change G-code while preserving comments and validating before writing.

### Desktop app & Plater

- **Part tools in the Plater.** Split to objects, mirror, scale, repair, binary STL export, planar cut and Undo/Redo are available from the model list, selected-part panel and 3D right-click menu.
- **Planar cut dialog.** Offers X/Y/Z midplanes, editable normal and distance, bounds hint, dowel socket count/diameter/depth, and clear errors for invalid cuts or sockets.
- **Project files.** **Save project...** writes all plates as `.3mf`; opening the file through the path box, drag-and-drop or CLI restores the exact workspace.
- **Layers and inspection.** The intra-layer move slider highlights the active move with a nozzle marker in 2D and 3D, and the role legend and breakdown card show bridge infill and per-role time, mass and cost.
- **Modifiers and paint.** Selected parts gain a **Modifiers** drawer and a plate-wide height-band editor; Paint adds seam enforcer and blocker brushes, and seam markers draw in Layers view.
- **Viewport caliper.** **Measure** (`T`) snaps to vertices, edges or faces and shows distance plus `dx`, `dy`, `dz` in mm under orbit, pan and zoom.
- **BenchBear controls.** The send footer gains **Log print job to BenchBear** and **Mark logged jobs done on completion**, and the same settings appear in **Settings → BenchBear Integration**, saved in `ui.toml`.
- **Spool stock preflight.** When the selected spool has less filament than the slice estimate, the footer shows a **Low spool** warning and the send tooltip gives the shortfall without blocking the send.

### BenchBear integration

- **Print-job logging on send.** After a successful printer upload, SliceBear resolves the machine and active spool through `GET /api/printing` (`slicebear_id` to numeric IDs) and posts a `gcode` job to `POST /api/printing/jobs` with the file name/path, estimated grams/minutes, status, links and SliceBear IDs in the notes. Unsynced rows still record with null links, and BenchBear errors never block or fail the printer send.
- **Optional completion sync.** While SliceBear stays open, it polls Moonraker or OctoPrint for up to 24 hours after logging a job with an ID. Once the named print is seen printing and then completes, it posts `{"status":"done"}` to `POST /api/printing/jobs/{id}/status`, so BenchBear deducts the linked spool once. Cancelled, errored, interrupted or timed-out prints stop without marking the job done.

## v1.23.0 — 2026-12-15

Adds native 3D mesh diagnostics and automatic repair in `slicebear-core`, a `--no-repair` CLI opt-out, and mesh health badges and repair actions in the desktop app.

### Slicer & CLI

- **Native 3D mesh diagnostics and auto-repair.** Adds `mesh_repair.rs` with a deterministic five-pass pipeline: weld micro-crack vertices at `5e-5` mm, remove degenerate and duplicate triangles, propagate consistent winding across manifold edges, extract boundary loops and fill holes (triangles, quads and ear-clipped polygons), and orient closed manifold shells to positive outward volume. Clean manifolds take a no-op fast path so their G-code stays byte-for-byte unchanged.
- **Repair before plate metadata.** `slice_mesh`, `slice_packed`, `slice_plate` and `slice_plate_painted` repair geometry before merging parts and building object bounds and painted faces, so object tags and paint stay aligned with the sliced mesh.
- **CLI controls and reporting.** Adds `--no-repair` to skip automatic repair, prints the repair summary in the post-slice report, and reports remaining unfixable mesh issues instead of hiding them.

### Desktop app & Model view

- **Mesh health badges and repair action.** The Models list shows **OK**, **Repaired**, or **! Mesh** with the remaining issue summary. The right-click part menu gains **Repair mesh**, which warns when support paint is cleared by a geometry repair.
- **Auto-repair toggle.** Adds **Auto-repair meshes** to Quick settings, the Settings tab, and saved UI preferences; it is on by default and applies on import and before slicing.

## v1.22.0 — 2026-12-15

Adds a pre-slice overhang heatmap, right-click part menu, smooth camera easing, a streamlined Slice → Save to Drive / Send to Printer flow, and per-machine filament spool calibration synced with BenchBear `v1.9.0`.

### Slicer & CLI

- **Per-spool runtime calibration overrides.** Extends `Overrides` and
  `slice_impl` with optional `nozzle_temp_c`, `bed_temp_c`, `flow_ratio`,
  `max_volumetric_flow_mm3_s`, `pressure_advance`, `retract_override_mm`, and
  `wipe_mm` so spool-calibrated tuning applies cleanly on slice without editing
  base material profiles.

### Desktop app & Model view

- **Pre-slice overhang heatmap.** Adds an **Overhangs** toggle (`H` key) and
  threshold HUD legend shading downward-facing overhangs above the critical
  angle across both the OpenGL GPU renderer (`ModelGlRenderer`) and CPU
  fallback while ignoring vertical walls and bed-contact faces.
- **Right-click part menu & smooth camera easing.** Adds a right-click part
  context menu (**Duplicate**, **Place on face...**, **Largest face down**,
  **Center on bed**, **Drop to bed**, **Rotate Z +90°**, **Fit selected**,
  **Reset transform**, **Remove part**) plus ~140 ms cubic-ease camera
  transitions on view snaps and fits.
- **Streamlined Slice → Save to Drive / Send to Printer.** Removes automatic
  save-to-path output on slice and the sidebar Output path box, staging slices
  in a managed temp directory until saved. Once sliced, the footer offers
  **Slice again**, a **Send and print immediately** toggle, **Save to Drive**,
  and **Send to Printer**.
- **Per-machine filament spool calibration.** Stores calibrated overrides per
  printer (`[spools.machines.<machine_id>]`) alongside optional spool-wide
  defaults in `filament.toml`, adds a **Printer scope** selector in the **Spools**
  editor, shows active printer tuning in the Plater sidebar, writes Quick Tune /
  Calibrate results back to the active printer scope, and matches BenchBear
  `v1.9.0` two-way sync.
- **Updated screenshot script.** Updates `scripts/capture-screenshots.fish` for
  the Model view, Setup & Tune matrix, Spools, and Calibrate screens.

## v1.21.0 — 2026-12-14

Overhauls first-layer reliability, organic tree supports, and solid skin backing, adds a Printer × Material best-practices matrix across wizards and tuning, and upgrades the 3D viewport with hardware-accelerated GPU rendering, interactive transform gizmos, and smarter plate packing.

### Slicer & CLI

- **First-layer reliability overhaul.** Sets a 0.50 mm first-layer extrusion
  width with rounded-bead spacing, 25 mm/s speed, 500 mm/s² acceleration,
  first-layer height percentage scaling in imported profiles, improved extrusion
  chaining, wall-fill bonding, calibrated flow, and reliable skirt priming.
- **Organic tree supports & solid skins.** Overhauls tree supports with top-down
  branch deduplication and merging, 2-wall trunks with 1-wall tips, support body
  moves at perimeter speed and interfaces at solid speed, hose-barb/lip
  exclusion, local top/bottom skins honoring solid layer counts, shallow sloped
  top solid backing, and updated Bearpole PETG defaults.
- **Wider tree support foot.** The flared foot at the bottom of each trunk is
  2.5 mm tall and much wider, so a tall tree holds its place on the bed. The
  planner tries the wide foot first and the plain trunk radius second, so a foot
  that would touch the model does not cost the trunk its place.
- **Finite bridge feedrate.** A bridge speed that is not a number now prints at
  the top of the 15–30 mm/s band, so a feedrate word can never read `NaN`.
  Every other value keeps the same feedrate.
- **Printer × Material best-practices matrix.** Introduces starter baseline
  presets across `Cartesian` / `CoreXY` / `Delta` × `PLA` / `PETG` / `ABS` /
  `ASA` / `TPU` / `PA` / `PC`, driving starter profiles, Quick Filament Tune
  sweeps, Calibration generators, example configs, and `docs/BEST_PRACTICES.md`.

### Desktop app & Model view

- **OpenGL 3D model renderer.** Adds a hardware-accelerated `ModelGlRenderer`
  with shaded solid geometry, ruler ticks and a `FRONT` bed marker, footprint
  outlines, and an interactive 6-axis 3D orientation gizmo.
- **Interactive 3D transform gizmos.** Adds 3D Move, Rotate (angle-from-center
  with 15° snap), and Scale gizmos with hover highlights, a live drag HUD pill,
  `Ctrl+D` duplicate, Center / Drop / +90° / Reset actions, `Esc` to exit paint
  mode, and a live overlap/bounds/size HUD.
- **Wizards, tuning & notices.** Updates the Add Printer Wizard, Setup & Tune
  reference table, and Calibration tabs from the Printer × Material
  best-practices matrix, adds Settings/pages polish, and shows **Quick Tune 2**
  save results (and write errors) in the notice line as well as the panel.

### Plater

- **Smart orientation & plate packing.** Unifies `position_mm` around the
  footprint center, adds tilted flat-face auto-orientation, MaxRects 0°/90°
  rectangular bed packing, per-vertex circle-aware Delta packing with radial
  fallback, fast exact-candidate `add_parts`, and `overlapping_pairs` detection.

## v1.20.1 — 2026-12-14

Fixes the Model view and the drag clamp, corrects the Quick Filament Tune retract order, and ships the Settings, Spools and BenchBear work. The v1.20.0 release run failed, so these notes cover every change since v1.19.0.

### Desktop app

- **Settings tab.** A new tab holds the interface, storage and update settings, and the BenchBear guide.
- **Spools tab.** The filament inventory and the spool stock are saved between runs. The app can send them to BenchBear and fetch them back, by hand or automatically.
- **Quick Filament Tune.** A two-pass tune builds the test towers, and **Send & Print Now** starts the print after the upload.
- **Send safety.** The window stays open while a print is sending.
- **Model view colours.** A part keeps its full opacity when you turn the plate, so the grid no longer shows through the body.

### Model view

- **Machine limits.** The view reads the envelope from the machine model that the slice audit uses, so the picture and the guard cannot disagree. A part that leaves the limits gets red faces and a line in the view.
- **Pans and orbits.** Alt-drag orbits and Shift-drag pans in every view. The hint line has its own row, so its words are no longer cut off at the window edge.

### Plater

- **Round bed clamp.** A turned or scaled part keeps the real outline of its footprint on the bed, not only its centre.
- **Drag margin.** A dragged part stops 2.5 mm before the rim of a round bed, the same margin the packer leaves, so the slice audit accepts it.
- **Plate split.** A large job is split across build plates, each plate keeps its own slice result, and adding a model no longer clears the layout.
- **Delta packing.** A round bed packs its parts in centred shelf layouts.

### Slicer & CLI

- **Quick tune retract order.** Pass 2 now retracts and unretracts in the right order and adds a wipe on the return. The M109 dwell is gone and the bridge fan runs higher.

### Profiles

- **PETG.** The profile follows the Lion print with no part fan.

## v1.19.0 — 2026-12-13

Adds the optional Setup & Tune guide, labels the shipped profiles as examples, and syncs the Bearpole calibration.

> **Warning:** The shipped **Bearpole** and **3DLS** profiles are examples from
> one machine each. They are not calibrated for your printer. A new owner must
> calibrate the profile before the first print.

### Desktop app

- **Setup & Tune guide.** An optional six-page guide opens on a fresh install
  and from **Printers > Setup & tune**. It walks through the machine and
  filament profiles, the four test towers, and writing the measured results
  back to the profiles.
- **Example labels.** The machine picker shows **Shipped example profile** while
  the active file is an exact copy of the build's file. The Printers tab shows
  the same hint, and a save makes the file the user's own copy.
- **Plater toggles.** The quick toggles no longer mark the printer profile as
  edited.

### Profiles

- **Bearpole calibration sync.** The example now carries the active calibration:
  `max_z_mm` 336.999 mm, `cone_start_z_mm` 298.024 mm, tower endstops
  338.423 / 338.110 / 336.999 mm, and a 14.1 mm3/s flow cap. The machine,
  calibration, pipeline and UI tests follow.
- **Example profile headers.** The Bearpole and 3DLS headers, README and docs
  call both machines examples only.

### Slicer & CLI

- **`--no-supports`.** The CLI can turn tree supports off, even when a profile
  or preset enables them. An explicit `no` in a profile does the same.
- **Bridge fan fixes.** A bridge strip that starts on the rim is now marked, so
  the bridge fan runs. Overhang boosts and bridge raises are counted apart.
- **Adaptive and cooling toggles.** The two checkboxes now stay in sync with
  their settings.

### Docs

- **Tree-support keys.** The six `tree_*` tuning keys are documented with their
  ranges and defaults.
- **Config folder.** The README lists the order the desktop app searches for
  machine profiles.

## v1.18.2 — 2026-12-13

Fixes a dispatch race on Moonraker and syncs the Bearpole profile with the latest printer calibration.

### Dispatch
- **Wait for klippy before auto-start.** A send with auto-start now polls Moonraker's `/printer/info` until the ready state before it calls `/printer/print/start`, so the start does not race a restart or a firmware retry.

### Profiles
- **Bearpole calibration sync.** Adopted the latest `SAVE_CONFIG`: tower endstops 338.298 / 337.985 / 336.874 mm, `max_z_mm` 336.874 and `cone_start_z_mm` 297.899. The PLA baseline now caps flow at 13.5 mm3/s and waits 650 ms for the VESC CPAP turbine, and the calibration flow tower and tests follow.

## v1.18.1 — 2026-12-12

Adds a Plater brim toggle and width slider with persisted preferences, plus desktop screenshots in the README.

### Desktop app
- **Plater brim control.** Added a **Brim** toggle and width slider (`1.0–20.0 mm`) to the Plater quick settings, persisted in `ui.toml` and passed through `slicebear_core::Overrides`.

### Docs
- **README screenshots.** Added a desktop screenshot gallery under `docs/screenshots/` and a `scripts/capture-screenshots.fish` helper.

## v1.18.0 — 2026-12-12

Adds an About page, top-bar version numbering, and an opt-in GitHub Releases updater with in-place binary installation.

### Core
- **GitHub Releases updater.** Added `slicebear_core::updater` with semver comparison, platform archive matching, and atomic in-place binary replacement beside the running executable.

### Desktop app
- **About tab & top-bar version badge.** Added a clickable `v1.18.0` badge in the top bar (switches to `Update vX.Y.Z` when a newer release is found) and an **About** tab showing version, authors, license, and repository link.
- **Opt-in update checks.** Added a **Check for updates on launch** toggle in `ui.toml` (off by default to preserve zero-network startup), plus **Check for updates**, **Install**, **Restart SliceBear**, and **Open Releases Page** controls.

## v1.17.0 — 2026-12-12

Adds an integrated calibration suite with tactile band grooves, a paintable 36-sector fan-duct airflow solver, tree support overhang/cantilever fixes, and a high-contrast desktop UI accessibility pass.

### Slicer & Calibration
- **Integrated calibration towers.** Added Hardware Fingerprint, Temperature, Pressure Advance, and Max Volumetric Flow tower generators with first-layer brims, 45° tactile V-grooves between bands, direct profile write-back, and non-blocking layer-1 `M104` temperature transitions so Klipper never parks mid-print waiting to cool.
- **Paintable 36-sector duct airflow solver.** Added `duct_arcs_deg` support so custom asymmetric cooling ducts can map exact airflow coverage around the nozzle.
- **Tree supports honor `critical_overhang_deg` and support cantilevers.** Overhang classification subtracts the printable overhang allowance (`dz * tan(critical_overhang_deg)`), bridge skipping requires both ends to anchor, unanchored cantilevers deeper than 1.5 mm and floating islands keep support, branch tips cap at 0.85 mm radius, and top body layers glide clear of vertical walls.
- **Config & cooling polish.** Allowed `layer_height_mm` and `perimeters` under `[print]`, held bridge fan speed across neighbouring spans, and warned on import when a fan band comes from a cooling-off profile.

### Desktop app
- **Dedicated Calibrate tab & guide.** Built an end-to-end calibration workflow with Moonraker dispatch, measured result write-back, and hover tooltips across all settings, wizards, and sidebar controls.
- **Accessibility & High Contrast mode.** Upgraded dark theme contrast, typography scale, framed toggle buttons, card width alignment, and output button wrapping; added a dedicated High Contrast theme mode and fixed Plater left sidebar expansion.
- **Interactive 36-sector fan-duct editor.** The Mod Wizard fan-duct diagram accepts click-and-drag painting for custom duct airflow coverage.

## v1.16.0 — 2026-12-12

An imported profile now keeps its part-cooling band, so PETG no longer prints with the fan off, and the desktop app can set the polymer that picks the melt model. The slicer finds bridge paths again, so a bridge fan reaches the G-code.

### Importer

- **PETG keeps its fan band.** The PrusaSlicer parser read `cooling = 0` as "no part cooling" and wrote `fan_min_pct = 0` and `fan_max_pct = 0`, so imported PETG printed with the fan off. `cooling = 0` only switches off PrusaSlicer's automatic fan modulation, so the parser now reads `min_fan_speed` and `max_fan_speed` either way. A `bridge_fan_speed = 0` also means "no separate bridge speed", not "no air at a bridge", so the fan maximum applies. The reference bundle's PETG now imports as 30-100 % with a 100 % bridge fan.

### Slicer

- **Bridge paths are found, so the bridge fan runs.** Bridge marking only looked at the points of a solid infill path, and a scanline that crosses a gap keeps its two ends on the supported area. No path was ever marked, so `bridge_fan_pct` never changed a fan command. The marking now also tests the middle of every segment, and the fan takes the bridge value on the run that crosses the air. A span needs at least 0.4 mm of open air, so a thin sliver from layer rounding does not count. The bridge fan appears in the G-code as its own `M106` speed.

### Desktop app

- **Polymer picker in the filament editor.** The Filaments page has a Polymer row (PLA, PETG, ABS / ASA, TPU) above the temperatures, because the melt model constants come from it. A save writes the value into the base table `[materials.<id>]`, never into a machine override, and a card reset restores the value from the file.

## v1.15.0 — 2026-12-12

The importer reaches every install: `slicebear-import` ships in the release
archives and in the local install, the desktop app runs an import from the
Printers tab and lists its notes, and the melt model takes the polymer from the
material instead of always using PLA.

### Importer

- **`crates/slicebear-import` is a workspace member.** The crate had its own workspace, so the root commands skipped it and it silently stopped compiling as the config schema grew. It is now built, linted and tested with the rest of the workspace.
- **Fixed against the current schema.** Ten initializers needed the fields added since the crate last built: gantry clearance, arcs, Z-hop and per-feature accel on `[motion]`; small-perimeter and overhang tiers on `[speeds]`; pressure advance on `[extruder]`; boost, fan lead time and minimum layer time on `[cooling]`; the SliceBear-only print passes; probe, seam and traits on the machine; filament density, cost and currency; network power device; and Marlin linear advance. Each keeps the value a profile gets when it omits the key, so an imported profile says nothing the vendor bundle did not.
- **Three clippy lints fixed**, which CI had never seen: two eager `or_else`/`unwrap_or_else` closures and one collapsible `if`.
- **Shipped in the release archives.** `slicebear-import` is now packaged with `slicebear` and `slicebear-ui`, and the release workflow starts it from the archive before the assets are uploaded.
- **An unknown vendor infill name now becomes `auto`**, not `grid`. A pattern SliceBear cannot express (`honeycomb`, `hilbertcurve`, `3dhoneycomb`) lets the per-island solver choose, and the import note says so. A pattern SliceBear can express, including `auto` itself, is kept as written.
### Materials and physics

- **The melt model follows the material.** `Material` gains an optional `polymer` key (`pla`, `petg`, `abs_asa` or `tpu`); a profile that leaves it out is PLA, so every existing file keeps its meaning. The Stage 11-12 thermal reservoir and the dynamic temperature pass now take their constants and their temperature window from that polymer, and the calibration fingerprint plan sizes its flow tower the same way, so a PETG print is no longer modelled as PLA. `slicebear-import` reads the polymer from the vendor filament type and writes `polymer` when it is not PLA; `configs/materials.toml` and `examples/materials.toml` name it for each material.
- **Decision: the reference profiles keep no `[traits]`.** Bearpole and 3DLS stay without the table, so the Stage 11-12 passes stay off for them. The values that drive the passes are not measured on either printer: the Bearpole Klipper config gives an extruder `max_temp` of 270 C and nothing about the melt zone, heater watts, thermal mass, blower spin-up or moving mass, and `reference/` has no measurement for the 3DLS. The table is also the master switch, so one guessed value would turn the whole pipeline on for every print. The Mod & Hardware Physics Wizard measures the values and writes the block; the decision is recorded in both profile headers.

### Desktop app

- **Printers tab: "Import from another slicer..."**. The panel runs the importer in this process, so the app needs no copy of the `slicebear-import` binary beside it. Enter the slicer config path and, if you have one, the Klipper `printer.cfg`. The import writes its machine and material profiles into the active config directory, reloads the catalog, and lists every note the import made, with a count for notes that repeat across presets. A machine file that already exists is kept unless you tick "Replace existing machine files", so a second import cannot silently replace a hand-edited machine.
- **Checked on the real PrusaSlicer bundle:** the panel wrote 3 machine files and `materials.toml` into the config directory and showed 11 notes, including the `honeycomb` to `auto` infill fallback; a second run without the tick stopped with the file it would have replaced.

- **Checked on the real bundle:** `slicebear-import inspect reference/PrusaSlicer_config_bundle_wake-v2.ini --klipper reference/printer_updated-v2.cfg` reads 3 machines and 6 materials, and reports 11 notes, including the omitted API keys and the `honeycomb` to `auto` infill fallback.

## v1.14.0 — 2026-12-12

Per-island `Auto` infill: the slicer now chooses and orients the fill of each region on
each layer from its own shape, with no external model and no change to the plain
fixed-pattern slices.

### Core

- **Per-island infill selection.** `InfillPattern::Auto` reaches `planner::plan` directly;
  the early static override is gone. For each sparse region the planner measures the
  island (area, effective width from area and perimeter, and a 2D principal-component fit
  for aspect ratio and principal angle) and picks one pattern:
  - thin ribs (effective width <= 4.5 bead widths): `Rectilinear`, turned to the principal
    angle;
  - elongated arms and brackets (aspect ratio >= 2.2, or effective width <= 8 bead
    widths): `CrossHatch` on the principal angle;
  - large bulk cores (>= 400 mm^2 with aspect ratio < 1.8): `AdaptiveCubic`, or
    `Lightning` while the `draft` preset is active;
  - everything else: `Gyroid`.
- **Deterministic.** The same mesh, profile and preset produce the same patterns in the
  same island order. An explicit pattern still wins over `auto`.
- **Readable output.** Every layer writes one `; AUTO_INFILL:` comment that lists the
  patterns chosen and the island count for each, so the file shows what the solver did.
  A plain slice with a fixed pattern is unchanged.

Verified on the bundled 100 mm cube with `--infill-pattern auto`: 493 layer summaries,
with `cubic`, `gyroid` and `crosshatch` each chosen on some layers of the same plate.

## v1.13.0 — 2026-12-12

Desktop usability and accessibility pass, honest profile saving, and core fixes.

### Desktop app

- **Readable light theme.** The logo wordmark, the status text and the disabled button
  labels now follow the theme palette, and the wordmark sits on a dark plate in both
  themes. The light theme no longer hides the product name.
- **Accessibility.** The window enables the platform screen-reader bridge, the app has a
  text scale, the paint row carries a written colour key beside the green and red tint,
  and the printer error is shown inline instead of only in a tooltip.
- **Honest save scope.** Each settings page names the file and the section it writes, so
  a save no longer looks like it changes only the selected preset.
- **Basic and advanced settings.** Every settings card shows the common rows first and
  folds the rest behind an **Advanced** toggle, each card has **Reset**, and the settings
  pages can be searched.
- **Shortcut sheet.** **F1** opens a sheet that lists every shortcut, built from the same
  table the key handler reads.
- **Slice again.** After a slice the primary action stays as **Slice again**; **Export**
  and **Send** are secondary and **Send** is disabled while the printer is offline.
- **One vocabulary and one unit set.** One save verb, `°C`, `mm³/s`, `°` and `mm²`
  everywhere, and save, error and revert messages now appear on all four tabs.
- **Profile write safety.** A new profile refuses an id that already exists, keeps a
  `.bak` copy of the file it replaces, and validates the profile before and after the
  write.
- **Clean start.** A restored session no longer shows an unsaved-changes marker before
  the user edits anything.

### Core

- **Weld-time flow.** The flow multiplier now widens the bead of the path it was solved
  for, so the value reaches the emitted extrusion and the melt ceiling still holds.
- **Validation.** A resolved preset or material block is validated even when the base
  profile is invalid.
- **Load errors.** A profile that fails to load is reported with its file and error
  instead of being dropped from the picker.
- **Determinism.** The 24 orientation candidates are ordered by a stable key.

### Docs

- README, SPEC, PRINTERS and this file describe the real shortcuts, the real schema
  (`[seam]`, `[probe]`, `[traits]`) and the real dispatch targets.

## v1.12.0 — 2026-12-11

### Firmware Introspection & Drift Guard (Stage 9)
- Added Moonraker/Klipper `printer.cfg` and Marlin `M503` parsers with a bidirectional profile drift diff engine.
- Added the **Firmware Sync & Drift Guard** panel to the `Printers` tab to detect and reconcile hardware drift.

### Hardware Physics Traits & Mod Wizard (Stage 10)
- Added the composable `[traits.*]` hardware schema (`hotend`, `extruder`, `motion`, `cooling`) plus melt-capacity, thermal reservoir, inertia, and CPAP airflow physics models.
- Added the **Mod & Hardware Physics Wizard** to the `Printers` tab.

### Advanced Physics Solvers & Live G-code Pipeline (Stages 11-12)
- Wired the unified `SolverPipeline` into G-code emission with travel thermal-reservoir recharge and lookahead `M104` dynamic print temperature scheduling.
- Added curvature-coupled acceleration, CPAP layer balancing, VFA/resonance-band speed dodging, directional duct cooling compensation, delta/leadscrew kinematics envelope guards, a local XY weld-time grid, one-shot Hardware Fingerprint calibration, and nozzle-cone 2.5D slope smoothing.
- Added **Curvature** and **Thermal Load** analytics color maps in the G-code preview.

### Toolpath Planning
- Grouped layer paths by island to reduce cross-pillar travel moves and retractions.

## v1.11.0 — 2026-12-11

Graduated overhang slowdown, Adaptive Pressure Advance, calibration towers, and the macOS
and Windows builds again.

### Toolpath & Support Optimizations
- Nearest-neighbor contour and infill sorting reduces unnecessary travel moves and retractions across complex models.
- Organic tree supports now slice with a single-wall, 12-gon profile and a 0.20 mm² sliver filter after model subtraction, cutting G-code move counts and file size by over 50% on real prints while keeping branches clean and removable.
- Pruned floating support interface islands lacking a trunk or body anchor below them.

### Printer Setup Wizard & Starter Profiles
- Added a re-launchable **Printer Setup Wizard** (`Printers` tab -> `Setup wizard...`) that auto-opens on fresh installs, lets you pick Bed-Slinger, CoreXY, or Delta archetypes, validates geometry against `slicebear-core`, and saves a ready-to-slice TOML profile.
- Added `examples/corexy.toml` (Generic Klipper CoreXY, 250x250x250 mm) alongside the existing Cartesian and Delta starter profiles, verified in `tests/examples.rs`.

### Supports

- Small ledges no longer get a dense support pad printed on the part. A tree with no
  room for a trunk is dropped unless it stands on the bed or a painted support mark asks
  for it. This removes the scattered support specks on cosmetic surfaces.
- Paint support enforcers and blockers directly on the model. The viewport has a Paint
  row with Support, Blocker and Erase brushes; painted faces are tinted green or red.
  A support mark forces a tree under that face even when the automatic overhang check
  treats it as a bridge. A blocker removes support from the column below the painted
  face. Painting support turns the support pass on automatically. Place on face and paint
  mode are mutually exclusive; Shift-drag and right-drag orbit while painting.

- The contact roof is printed only where a trunk or the support body below reaches the
  interface plane, so no roof floats above nothing.

### Thumbnails

- Every G-code file now carries 32x32, 48x48 and 300x300 PNG thumbnails in the
  PrusaSlicer `; thumbnail begin WxH <base64 length>` block. Mainsail, Fluidd and
  KlipperScreen read this block through Moonraker. The picture is an isometric render of
  the planned toolpaths with the desktop preview's feature colours. Calibration towers
  use the same block.

### Calibration

- Calibration towers now use the selected machine, material and preset: the bed centre,
  temperatures, fan curve, pressure advance, speed and flow limits, and the profile start
  and end macros. The desktop app loads this profile when the calibration window opens
  or the selection changes.
- A temperature tower writes `M104` and `M109` at every band, so the nozzle waits at each
  step. Pressure-advance and max-flow towers print layer 0 at the first-layer temperature
  and wait at layer 1 for the steady temperature.
- `slicebear calibrate ... --result` and **Write result to profile** in the app save the
  measured value in the profile: temperature to the material's `nozzle_temp_c`, max flow
  to `max_volumetric_flow_mm3_s`, and pressure advance to
  `[extruder.pressure_advance].outer_wall` on Klipper or the material's
  `linear_advance_k` on Marlin. The writer keeps comments and validates the file; a
  failed write restores the old file.
- The max-flow tower prints its first layer at the profile's first-layer speed, then
  widens the test bead (up to 2.5x the nozzle) so the sweep can reach the flow limit at
  the machine's maximum print speed. It ends 15% above the limit when the machine can
  reach it; the header prints the test width and warns when it cannot. A band that still
  exceeds the print ceiling is clipped and shows the actual flow.
- The app follows the profile firmware; its manual Marlin option is gone. The CLI
  `--firmware` remains a one-off override and does not change the profile write target.

- `slicebear calibrate temp|pa|flow` writes a temperature, pressure-advance or
  maximum-flow tower, and the desktop app has the same generator in a dialog. Each band
  is labelled in the G-code.

### Motion

- Sequential printing: `[print].sequential = true` or `--sequential` prints each packed
  part to full height before the next one. Parts are sorted shortest first. Every part
  except the tallest must fit under the machine's measured `motion.gantry_clearance_mm`;
  the slicer rejects the plate otherwise. The nozzle lifts to the gantry clearance and
  travels at that Z to the next part. The mode needs per-part objects and rejects tree
  supports.

- Graduated overhang slowdown: `[print.speeds].overhang_slowdown_enabled` caps an outer
  wall by its share of overhang. The four tiers (10, 25, 50 and 75 percent) print at
  `overhang_10_pct_mm_s`, `overhang_25_pct_mm_s`, `overhang_50_pct_mm_s` and
  `overhang_75_pct_mm_s` (60, 45, 30 and 20 mm/s by default).

- Per-feature Adaptive Pressure Advance: `[extruder.pressure_advance]` sets `outer_wall`,
  `inner_wall`, `infill`, `overhang` and `first_layer` values, with an optional
  `smooth_time_s`. The emitter writes the Klipper or Marlin command when the active value
  changes.

- Elephant-foot compensation: `[print].elephant_foot_compensation_mm` insets the first
  layer by that distance.

- Extra perimeters on overhang layers: `[print].extra_perimeters_on_overhangs` adds a
  backing inner ring on layers that overhang.

### Estimates

- The G-code header, the CLI summary and the desktop app now report an estimated print
  time, the filament mass in grams and a rough material cost. Every path gets its length
  at the path feed plus one acceleration ramp; travel, Z and retract moves are timed with
  the machine acceleration, while the segments of a sloped or spiral hop run at cruise.
  Start/end macros and heating are excluded. New material keys `density_g_cm3`,
  `cost_per_kg` and `currency` feed the mass and cost.

### Packaging

- CI now runs on every push and pull request: the release metadata check plus a
  workspace check on macOS and Windows. The release workflow keeps the tag checks.

- `scripts/check-release-metadata.sh` runs on every push and on every tag. A version bump
  without a changelog section now fails before the release starts.

### Desktop app

- The desktop app now keeps its settings between launches in
  `$XDG_CONFIG_HOME/slicebear/ui.toml`: the last machine, material and preset, the Quick
  settings, the preview options and any modified Print Settings. It restores them on
  start. A profile that no longer exists falls back to the default. If the catalog
  cannot load at all, the saved choices stay, so a broken profile does not overwrite
  them.

- The print and printer pages expose the new overhang slowdown, per-feature pressure
  advance, elephant-foot compensation and extra overhang perimeter fields.

### Fixes

- The desktop app no longer crashes after a slice when the Legend is open in Feature
  type mode. The per-feature path list had room for nine roles, but Ironing is a tenth
  role; drawing the Legend read past the end of the list. The list size and the indexes
  now both come from the role table, the Legend walks the two lists together, and a test
  repeats the exact Legend read on a parsed ironing path.

- The desktop app forced the X11 event loop on every platform, so the macOS and Windows
  builds failed. The hook is now Linux only; the other platforms keep the default event
  loop.

### Tests

- New tests cover the Arachne variable-width perimeter paths.

## v1.10.0 — 2026-12-10

Support strips, per-feature motion control, and more of the profile in the desktop app.

### Support

- The contact-roof code sat inline in `plan()`, beside the brim and the tree body, so a
  roof change had to be made inside a long function. It now lives in its own module,
  `roof.rs`, behind one entry point, `roof_paths`, with the strip-line helpers and their
  tests. The G-code is unchanged byte for byte and the 180 core tests still pass.
- A strip line's bead is wider than its strip, so the bead reached into the model wall
  under the overhang. Each strip line is now cut where its bead would come within 0.05 mm
  of the model at the roof plane, and a piece shorter than one bead is dropped. On
  `Lion Effector OG rods - 75mm.STL` the covered rim of the overhang (first 0.15 mm) falls
  from 72.7 % to 59.5 %, and the overhang with no bead within 0.75 mm rises from 8.6 % to
  16.0 %. The strips under 0.15 mm cannot hold a clear line at all, so they go from 16.0 %
  to 42.4 % bare; strips 0.15-0.25 mm go from 4.3 % to 7.8 % and strips 0.25 mm and wider
  keep their cover. The contact line falls from 107.7 m to 105.6 m.
- A strip too thin for a scanline got one straight chord down its middle, so a long or
  bent strip was covered at one point only. The strip is now cut across that chord and
  each piece gets a chord of its own, five cuts deep; a piece too narrow to hold a chord
  keeps its parent's chord, and every chord lies inside its own piece, so no line leaves
  the overhang. A bead is wider than these strips, so its edge reaches the model wall
  below the overhang; the entry above cuts each line where that would happen. On
  `Lion Effector OG rods - 75mm.STL` the overhang with no bead within
  0.75 mm falls from 11.1 % to 8.6 %, the strips under 0.15 mm from 24.9 % to 16.0 %, the
  covered rim of the overhang (first 0.15 mm) rises from 68.4 % to 72.7 %, and the contact
  line grows from 106.8 m to 107.7 m with the support body unchanged at 641.2 m. Slice
  time stays at 16 s and the G-code has no zero-length moves.
- The contact roof shrank every overhang island by 0.35 line widths before it drew its
  scanlines, so the outermost line could stand 0.38 mm inside the rim (the shrink plus half
  a line spacing) and a strip narrower than twice the shrink could lose its scanlines and
  fall back to one centre line. The shrink is now 0.1 line widths, so the first line can
  sit 0.045 mm inside the free edge, and the region keeps half a bead clear of the model
  that stands on the roof plane, so no bead is printed into a wall. On
  `Lion Effector OG rods - 75mm.STL` the covered rim of the overhang (the first 0.15 mm)
  rises from 47.1 % to 68.4 %, the overhang with no bead within 0.75 mm falls from 26.4 %
  to 11.1 %, and the contact line grows from 103.4 m to 106.8 m while the support body
  stays unchanged at 641.2 m.
- The overhang classifier no longer flags a probe point that already has model on the plane
  where its support would stand: a shallow slit, or the sliver an adaptive layer leaves on
  a nearly flat surface, carries itself. On the app's own slice of
  `Lion Effector OG rods - 75mm.STL` this drops 887 of 2996 probes (30 %), 914 of 2800 mm²
  of flagged overhang (33 %) and 71 of 271 trees (26 %) that produced no support material.

- Tree supports now seed from the overhang classifier's own probe points instead of a
  fixed lattice laid over the overhang's bounding box. Thin and small overhangs no longer
  fall between lattice points and print unsupported, and no tree is left standing in the
  inflated probe margin beside its ledge instead of under it. On
  `Lion Effector OG rods - 75mm.STL` (Bearpole, PLA, Functional, adaptive) the share of
  overhang probe points that have support below them rises from 10.7 % to 45.5 %, and the
  support path grows from 357.8 m to 549.6 m.
- Support now prints a dense contact roof on the plane under each overhang, carried by the
  trees. Branch tips stand a whole branch spacing apart, so most of a wide ledge used to
  print on air between them: on the app's own slice of
  `Lion Effector OG rods - 75mm.STL` only 20 % of the overhang points that have free air
  under them had support below, and now every one of them does.
- A step that repeats over several layers now counts as an overhang. A dome that closes its
  opening a little at every layer adds a thin band each time, and the band is short in both
  X and Y, so the bridge test skipped it and the top of a tube printed on air. A band that
  shows up again within half a bridge span on the layers just above or below is kept. A
  single step still counts as a bridge and gets no support.
- The support region under an overhang used to be the grid of probes, rounded out by their
  radius, so it reached past the overhang onto material the layer below already has. The
  roof then hit that material and was clipped, which left 53-57 % of the reported overhang
  bare. The region is now trimmed to the material that really appears on the layer. On
  `Lion Effector OG rods - 75mm.STL` the reported overhang drops from 6 010 to 2 653 mm2
  and all of it is covered, with no support on the part.
- A tree used to start with a tip four fifths as wide as its own trunk, so the whole
  branch printed as a straight column and nothing tapered. The tip is now two fifths of
  the trunk radius, and never thinner than one line width so it can print, and the trunk
  widens from that tip to the trunk radius in a straight line down to the bed. On
  `Lion Effector OG rods - 75mm.STL` the columns measure 1.2-1.3 mm in radius at every
  height before the change; the tips now start at 0.6 mm and grow to 1.9 mm at the bed,
  and the support path falls from 335.6 m to 322.3 m.
- A contact strip thinner than twice the interface inset holds no scanline, so it printed
  nothing under its overhang. Such a strip now gets one line down its middle. The test used
  to ask whether the inset left any area of the strip; it now asks whether a scanline lands
  on it, so a strip the inset narrows into a sliver is caught too. The line runs from side to
  side inside the strip, so the bead never leaves the overhang, and a strip shorter than one
  line is left alone. On `Lion Effector OG rods - 75mm.STL` the covered rim of the overhang
  rises from 46.6 % to 47.1 % for 0.05 m of new contact line.
- A trunk now steps around a wall with a ring of 16 headings at one and two layer-steps,
  instead of five fixed deflections that were too short and too sparse. The clearance band
  used to stop those trunks a few hundredths of a millimetre short. A trunk that still
  cannot reach the bed or rest on the part is dropped instead of being printed as a
  floating column: on the same part 18 floating trees become 9 trees that reach the bed
  and 9 that are gone, and the support path rises from 549.6 m to 576.8 m.
- Ironing: `[print].ironing = true` or `--ironing` adds a low-flow pass over each
  exposed top solid skin after its solid infill. The pass uses 0.1 mm lines at 10 % flow;
  `ironing_spacing_mm` and `ironing_flow_pct` change those values. It is off by default,
  so an existing slice does not change. Only the topmost layer of each local top is
  ironed, not every solid top shell layer. The desktop app has a matching checkbox.
- Contact strip lines now carry a bead width at every point. A line is narrowed where its
  bead would come within 0.05 mm of the model wall, and a piece too thin to print is
  dropped, so a strip narrower than one bead can still hold a clear line down its middle.
  The roof now imports only the path type from the planner, not its infill helpers. A
  re-measure of the Lion part gives 71.0 % covered free rim (first 0.15 mm) against
  59.9 % on the cut parent, and 7.5 % bare overhang (no bead within 0.75 mm) against
  15.3 %. Strips under 0.15 mm fall from 37.8 % to 17.5 % bare; the 0.15 to 0.3 mm band
  stays at 95.7 %.

### Motion and print control

- Per-feature acceleration: `[motion.accel]` can set `outer_wall_mm_s2`,
  `inner_wall_mm_s2`, `infill_mm_s2`, `first_layer_mm_s2` and `overhang_mm_s2`. The
  emitter writes `SET_VELOCITY_LIMIT ACCEL=` on Klipper and `M204 P` on Marlin only when
  the value for the current path changes.
- Minimum layer time: `[cooling].min_layer_time_s` slows the extrusion moves on a short
  layer toward that duration, down to `[cooling].min_print_speed_mm_s` as the floor. The
  fan lead-time estimates use the slowed durations, so the blower still starts early
  enough.
- Small-perimeter slowdown: a closed perimeter whose effective radius is at most
  `[print.speeds].small_perimeter_radius_mm` prints at `small_perimeter_mm_s` (25 mm/s by
  default). A radius of 0 disables the cap.

### Trees

- `[print].tree_build_plate_only` keeps only trees that reach the bed.
- `[print].tree_min_overhang_area_mm2` skips overhang islands smaller than the given area,
  so a tiny ledge gets no support wisp.

### Desktop app

- New fields expose the print speeds, retraction, overhang angle and CPAP cooling, the
  probe, adaptive mesh, leadscrew quantization and power device, and the first-layer
  offset, fan ramp, retract override and linear advance. Per-feature acceleration,
  minimum layer time, small-perimeter slowdown and the two tree options also have fields.

### Tests

- New unit tests cover tree support growth and the small-perimeter speed cap.

## v1.9.0 — 2026-12-10

PrusaSlicer-style desktop workflow, depth-buffered 3D layer preview, Place on face highlights, and a 35–40× faster multi-core slicing engine.

### Engine & Performance

- Replaced the hand-rolled Minkowski circle-union in `geom::inset` / `geom::outset` with `i_overlay`'s native `OutlineOffset` (`MathMode::Float`), cutting perimeter offsetting time by ~35×.
- Added a Y-slab `IndexedShapes` spatial index for 2D point-in-polygon, segment-crossing, and disc-overlap queries, and parallelized mesh slicing, overhang classification, tree support growth, support region merging, and per-layer toolpath planning across CPU cores with `std::thread::scope` while preserving byte-for-byte deterministic output.
- Switched top/bottom solid infill from whole-layer solid conversion to local per-region skins so sloped or chamfered layers keep sparse infill outside exposed top/bottom surfaces.
- Added chordal-tolerance decimation to uniform-width scarf-seam loops so raw STL micro-facets no longer bloat G-code outside the scarf ramp.
- Fixed a G2/G3 arc-fitting wrap-around edge case by enforcing a polyline-vs-arc length check in `arc_fitting::fit_arc` and a post-rounding sweep guard in `gcode::extrude_arc` that falls back cleanly to `G1`.

### Desktop UI

- Pinned a PrusaSlicer-style **Slice now / Slice & Send** action bar to the bottom of the left sidebar (`Ctrl+Enter` / `Ctrl+Shift+Enter`) so it is never clipped off-screen; after slicing, the viewport lands directly in the Layers preview and switches the footer to **Export G-code...** and **Send to printer**.
- Fixed `Send slice` remaining disabled after slicing by reading the finished output path from the slice report.
- Upgraded the 3D Layers view to a depth-buffered full-layer bead renderer showing every layer from `0..=current` in full Role / Flow / Cooling color (including green tree supports), starting at the top layer so the layer slider acts as a clean cutaway.
- Added a **Place on face** overlay that dims non-flat geometry, highlights all planar candidate faces in bright white/ice-blue, highlights the hovered coplanar face in orange, and lets left-drag orbit while choosing a face.

### Packaging

- `scripts/install-local.sh` now owns the launcher. It writes
  `slicebear.desktop` with `Icon=slicebear` and `StartupWMClass=slicebear`,
  copies the icon into the icon theme, and removes the older `slicebear-ui.desktop`
  entry. Before this, the local launcher pointed at a theme icon that candy-icons
  does not provide, so a reinstall could leave the entry without an icon.
- Fixed an unbound `temporary` variable error in `scripts/install-local.sh`'s exit trap.

## v1.8.0 — 2026-12-09

Support-volume scoring for auto-orientation, and organic tree supports.

### Supports

- Support paths are marked in the G-code with `; TYPE:support`, and the app's Layers
  preview draws them in their own green, so the tree shape is visible under **Role**
  before a print. The legend has a new **Support** entry.
- Tree supports are organic. The possible trunks sit on a coarse lattice, four branch
  spacings apart, and every branch curves toward the nearest trunk point as it descends,
  so a whole overhang converges into a few trunks instead of a rigid grid of columns.
  The tip stays under the overhang it carries and the lean stays within
  `max_tip_drift_mm`; a branch that would enter the model backs off, then loses the lean
  before the tree is cut short, and a zero budget keeps the trunks straight.
- The merging saves material: against the straight-trunk code, three test parts used
  10.9 % to 15.5 % less support filament (a 40 mm mushroom, a 100 mm mushroom and a
  frame with three separate overhangs). The part paths are byte-for-byte the same.

### Auto-orientation

- Auto-orientation now scores each of the 24 rotations by the support material
  it would need, not by overhang area alone. Each overhang triangle adds its
  area times its height above the bed, so a part that stands tall on a small
  footprint scores worse than the same part lying down. Overhang area, bed
  contact, centre of mass and height still break ties. A mushroom shape now
  prints cap down.
- The part info of the selected model shows this estimate under
  **Auto-orientation**, with the overhang area, contact area and height below it.
- An overhang no longer counts as a full column to the bed. Each overhang face is
  sampled at its three corners and its centroid, and every sample drops to the
  highest upward-facing surface under it. An overhang that rests on the part
  costs nothing, and one over a 2 mm ledge needs only a 2 mm column.

## v1.7.0 — 2026-12-09

Stage 8 firmware metadata, live dispatch and a non-crossing cross-hatch.

### Infill

- New `cross-hatch` infill pattern: two directions on one layer, but each line of
  the second direction is cut one bead width clear of every crossing with the
  first. No bead is laid twice and the crossing does not swell, which the grid
  pattern cannot avoid. The cut pieces print as their own short paths.

### Dispatch

- The desktop app now has a **Printer** block under the preset row. It names the
  destination, shows what the printer is doing (for example
  `printing: cube.gcode 42%`) and sends the last slice with one press, without
  opening the save window. The state is polled every ten seconds and the block
  is hidden for a machine that has no destination.
- New `dispatch::status` reads the live state from Moonraker
  (`print_stats` and `virtual_sdcard`) and from OctoPrint (`/api/job`). A local
  folder export has no live state and reports none.

### Object tagging

- A plate with more than one part now keeps the identity of each part. The
  planner tags every path with the part whose footprint holds it (support stays
  untagged), and the emitter writes Klipper `EXCLUDE_OBJECT_DEFINE`,
  `EXCLUDE_OBJECT_START` and `EXCLUDE_OBJECT_END`, so one object can be cancelled
  from the printer screen.
- New `[probe]` block: `type` (`none`, `bltouch` or `eddy`), `adaptive_mesh`,
  `mesh_in_gcode` and `adaptive_margin_mm`.
- With `mesh_in_gcode` the file runs the mesh itself after the start macro (which
  homes and heats): `BED_MESH_CALIBRATE ADAPTIVE=1 ADAPTIVE_MARGIN=<mm>` on
  Klipper when the plate defines objects, plain `BED_MESH_CALIBRATE` when it does
  not, and `G29` on Marlin. The header records the command and the probed area.
  Bearpole sets it, so its `START_PRINT` must drop its own mesh command.
- Marlin gets the same identity as `M486 A"part_N"` after the start macro,
  `M486 S<n>` when the printed object changes and `M486 S-1` before the end
  macro, so the printer can skip an object.
- New optional `linear_advance_k` material key. On Marlin it emits `M900 K<k>`
  after the start macro and records it in the header; Klipper machines ignore it
  because their start macro sets pressure advance. The key is documented in
  `materials.toml` and stays unset until a calibration print sets it.
- Every plate is tagged, including a single part, so the adaptive mesh covers
  it. A merged plate passed to `slice_packed` has no parts and stays untagged.

### Desktop app

- `slicebear-ui --version` (or `-V`) prints the crate version and exits without
  opening a window, so an installed build can be checked without inspecting the
  binary.

## v1.6.0 — 2026-12-09

Stage 7 thermal control.

### Cooling

- Overhang cooling now follows each segment: an open path is split where its
  per-vertex overhang flags change, so the fan covers only the runs above air
  instead of the whole path.
- New `[cooling].fan_lead_time_ms` starts the fan before the overhang. When the
  blower must speed up and the path before the overhang lasts at least the lead
  time, the command is issued at the start of that path. Bearpole sets 80 ms for
  its VESC CPAP turbine; 3DLS sets 350 ms for its dual 4010 radial fans.
- The overhang boost is no longer limited to CPAP machines, so 3DLS can use it.
  The header prints the boost and the lead time.

### Flow

- Hotend volumetric flow throttling lives in `thermal/volumetric.rs`: a path whose
  bead would need more melt than `min(machine, material)` allows is slowed to fit.
  The rounded-bead area model is shared with the extrusion volume.
- The summary reports how many paths the ceiling slowed and the slowest speed it
  forced. A TPU cube on 3DLS slows 114 paths to 28.8 mm/s and never asks for more
  than 3.5 mm³/s.

### Preview

- The layer preview has a colour selector next to the layer slider: `Role` (the
  previous arc, line, hop and travel colours), `Flow` and `Cooling`.
- `Flow` colours every move by its melt rate against the ceiling printed in the
  file header, from teal at low rate through amber to red at the ceiling. `Cooling`
  colours it by the fan percentage in force, from grey-blue at 0% to bright cyan at
  100%. The legend follows the selected mode and shows the ceiling.

## v1.5.0 — 2026-12-09

Stage 6 kinematics, motion and Z-axis protection.

### Motion

- Arc fitting replaces co-circular polyline runs with `G2`/`G3` moves when the
  machine enables it, within the profile chord tolerance. A 30 mm disc gives 280 arc
  moves on Bearpole.
- Polyline decimation drops points that stay inside the chord tolerance, so a Marlin
  machine keeps linear `G1` segments but emits fewer of them.
- Sloped and helical Z-hop are checked on real output: two towers 70 mm apart give
  9541 helix moves on Bearpole, and no hop rises above the configured 0.3 mm lift.
- Every Z value on the 3DLS leadscrew lands on its 0.04 mm step grid, including the
  hop height and each layer plane.
- The layer preview marks `G2`/`G3` arcs in blue and every Z-hop travel in pink, in the
  flat and the 3D view, with a colour key next to the layer slider.

## v1.4.0 — 2026-12-09

Stage 5 perimeter quality controls.

### Added

- Selectable perimeter ordering: inner/outer, outer/inner, or innermost-outermost-remaining.
- Experimental `arachne` perimeter engine with sampled variable-width centerlines for thin
  walls, annular walls and stable multi-interval features. Thin rings recover one closed
  loop per hole, so lattice and multi-slot walls no longer fall back to classic insets.
  A section that narrows below the minimum bead width drops a bead instead of squeezing
  the bead under width, which gives smooth bead-count transitions. Bead widths stay inside
  the printable band, zero-length moves are dropped, and the output is deterministic.
  Unstable features fall back to classic insets rather than emitting disconnected paths.
- Experimental scarf seams with nearest, aligned or rear placement, configurable length
  and Z-ramp steps, plus variable-width extrusion and flow-capped speed for thin walls.
- Desktop controls for all Stage 5 settings, with an atomic profile save that preserves
  comments and unrelated fields.
- The Save slice window shows a Send as control when the selected machine profile has a
  `[network]` destination, and states that the window is save-only when it does not.
- Local install scripts and a systemd user watcher that install completed release builds.
  A Git post-commit hook and a pause marker make unfinished work safe.
- CLI overrides: `--wall-ordering`, `--perimeter-engine`, `--reverse-on-odd-overhangs`,
  `--scarf-seams` / `--scarf`, `--scarf-length`, `--scarf-steps`, and `--seam-position`.

### Perimeters and skin

- `inner_outer_inner` prints the outer wall between two inner groups, and
  `reverse_on_odd_overhangs` flips the outer wall direction on odd layers where it
  bridges the previous layer, so overhangs pull instead of pushing.
- Scarf seams ramp Z and extrusion together at both ends of every outer loop. The G-code
  header records the perimeter engine, the wall ordering, the scarf ramp and the
  overhang reversal policy.
- Solid skin keeps the layer-monotonic serpentine raster, so the nozzle never backtracks
  across a finished top or bottom surface.

### Supports

- Material-tuned support interfaces: `support_interface_layers` and
  `support_interface_spacing_mm` create dense contact layers below the material
  `support_z_gap_mm`. Interface paths use the `support-interface` role and print at solid
  infill speed. The reference PLA, PETG, ASA and TPU profiles carry their own values.

### Plate and travel

- `auto_brim_mm` adds concentric first-layer brim loops at the first-layer width,
  clipped to the printable area of a box or round plate.
- `first_layer_z_offset_mm` moves the first layer's nozzle plane, so a negative value
  squishes the first layer and the second layer covers the larger gap.
- `avoid_crossing_perimeters` walks travels around the outside of the part instead of
  crossing printed walls.
- `bridge_fan_pct` sets the part-cooling fan while a bottom-skin path spans open air
  between two supported ends.

### Stage 6 motion

- G2/G3 circular arc fitting with chordal and radius limits, per-profile opt-in, and
  line fallback when a run is not safely circular. Bearpole enables it; 3DLS keeps G1
  segments.
- Sloped and spiral Z-hop modes with envelope checks, a travel-speed feed cap, and a
  safe vertical fallback when the helix would leave the machine envelope.
- Leadscrew Z quantization for 3DLS, including layer planes, hops, and the model top,
  with every layer kept between the machine minimum and maximum height.
- Arc sampling in the post-emit audit and arc/sloped-hop colours in the desktop preview.

### Desktop view

- Fixed the 3D projection so positive Z moves up and loaded parts sit on the bed.
- Added a view toolbar, automatic fit on load, pointer-centred wheel zoom, drag-to-pan on
the layer view, middle-drag panning, and double-click reset.
- A 10 mm bed grid with 50 mm major lines and XYZ origin axes, clipped to the round
  delta plate and drawn on the rectangular plate, plus PrusaSlicer camera controls: drag
  to orbit, Shift/Alt or right-drag to pan, wheel to zoom, and Iso/Top/Front/Side/Fit
  presets.
- Interactive plate editing: click a part to select it, drag it across the bed, rotate on
  three 15°-snapped rings, scale with handles, place a picked face on the bed, auto-arrange,
  undo and redo, and edit X/Y/Z, rotation and scale as numbers. Transforms bake into the
  mesh that is sliced, so the toolpath matches the plate.
- Added **Fit selected** to zoom and centre the model selected in the Models list. It
finds the packed part by the model's list position, so two models with the same filename
fit the correct part.
- Made wheel zoom gentler. **Iso** and double-click now return to the fitted camera
instead of an arbitrary 100% view.
- Fixed the layer view so emitted `; LAYER:` and `; Z:` comments with a leading space are
read. The view now reports the correct layer count and Z height, fits the toolpath when
a slice finishes, and keeps wheel zoom and drag pan inside the canvas.
- Draw a circular bed and circular grid for delta printers, and shade mesh faces from
their normals so small details stay visible.
- Pack the plate in a background worker after a short pause, so changing the part gap
or auto-prepare setting does not freeze the window.
- Added a slice timer and **Cancel slice**. A canceled or failed slice leaves the old
  output in place. A completed slice saves under the first part name without an overwrite
  question, then opens a **Save slice** window with **Save as**, **Open folder**, **Copy
  path** and **Keep this name**. Closing the window keeps the part-name file.
- Added a **Model** / **Layers** switch, a selected-part highlight with packed size and
  position, and a layer legend, travel switch, layer counter and arrow-key navigation.
- **Layers** opens an orbitable 3D stack of the sliced model by default. The current
  layer is orange, other layers are dim, and the **3D** button returns to one flat layer.
  **Fit**, **Iso**, **Top** and **Front** frame the whole stack; shift-drag pans in 3D.
- Fixed the swapped **Top** and **Front** camera buttons.
- Moved the output path and **Slice plate** into a fixed footer, with a file browser,
**Open folder** and **Copy path**. Import and slice messages use one status bar, and
last errors stay until dismissed.
- Added **Undo** after removing a model or clearing the plate.
- Added **F**, **Ctrl+O**, **Ctrl+Enter**, **Delete** and **Esc** shortcuts, plus tooltips on
the view controls.
- Accept mesh paths on the `slicebear-ui` command line.

### Compatibility

- Defaults remain `inner_outer`, `classic` perimeters, no odd-layer reversal and no scarf
  seams, so existing profiles keep their previous toolpaths.

## v1.3.0 — 2026-12-08

Phase 4 tree-support generation and a packaged desktop application.

### Added

- Optional tree supports with bridge-like region exclusion, tapered branches, material support Z-gap, model clearance, CLI `--supports`, and a desktop toggle.
- Release archives include the desktop app, Bearpole and 3DLS profiles, generic examples, and docs.

### Fixed

- Enabled native drag-and-drop explicitly.
- Desktop profile discovery now skips empty `configs/` folders and checks the installed user profile directory.

## v1.2.0 — 2026-12-08

Phase 3: native desktop UI and smart plate preparation. Headless slicing and its
fixed-layer offline defaults are unchanged.

### Added

- `slicebear-ui`, a native `eframe`/`egui` Wayland application with drag-and-drop
  STL, OBJ and 3MF ingestion, asynchronous background slicing, machine/material/preset
  selectors, an editable G-code path and a layer-by-layer toolpath preview.
- Wavefront OBJ import and a 3MF core-geometry reader: units, build items, transforms,
  nested components, entry-count/size guards and deterministic triangle output.
- `placement`: deterministic auto-orientation over 24 proper axis-aligned rotations,
  scoring unsupported overhang area, planar bed contact, centre-of-mass height and part
  height; Cartesian shelf packing and circular delta-bed ring packing with configurable
  part gaps.
- `slice_mesh` / `slice_packed` core entry points so a prepared or packed plate can use
  the existing slice, plan, emit and audit pipeline without re-centring the layout.
- `[print].critical_overhang_deg` (default `45` degrees) for machine-specific orientation
  scoring.
- UI and geometry tests for OBJ/3MF import, orientation improvement, both packing shapes,
  the packed-plate slice path and G-code preview parsing.

### Changed

- The workspace version is `1.2.0` and the desktop application is built alongside the
  CLI (`target/release/slicebear-ui`).
- CLI mesh input now accepts STL, OBJ and 3MF; the existing STL path and fixed-layer
  G-code behavior remain the default.

### Compatibility

- `slicebear-core` still has no GUI dependency. The new UI is optional; headless builds,
  CLI scripts and existing machine/material profiles continue to work.
- A configuration without `critical_overhang_deg` uses `45` degrees, so no profile edit is
  required.

## v1.1.0 — 2026-12-08

Phase 2: adaptive slicing and opt-in machine dispatch. Fixed-layer, offline
slices remain the default and keep their 1.0 output.

### Added

- Surface-slope adaptive layer heights (`--adaptive` or
  `[print].adaptive_layer_height`): fine layers on shallow/horizontal faces,
  coarse layers on vertical shells, bounded transitions, and a top plane at the
  model height. The fixed first-layer height is preserved.
- Infill patterns `gyroid` (marching-squares isocontour of the gyroid surface),
  `adaptive-cubic` (Z-phased 0/90 lattice), `lightning` (a sparse support
  skeleton with a denser top-supported band), and `auto` (material
  `preferred_infill`, preset, and part size).
- Opt-in CPAP overhang cooling (`--overhang-cooling` or
  `[cooling].overhang_boost_enabled = true`): paths over air on the previous layer
  raise the fan to `overhang_boost_pct`; the header and summary report overhang
  paths and boosts only when enabled.
- Opt-in dispatch (`--dispatch` / `--upload`): local-folder copy, Moonraker
  multipart upload with optional power-device wake and print start, and OctoPrint
  upload with optional `M80` wake and immediate start. API keys are read from
  `<MACHINE>_<PROTOCOL>_KEY`; they never enter TOML, G-code or diagnostics.
- `network.power_device` for Moonraker wake, and `network.output_dir` for local
  export.
- Tests for adaptive planes, all new infill patterns, overhang detection and fan
  boosts, local export, and Moonraker/OctoPrint HTTP requests against local mocks.

### Changed

- `[print].infill_pattern` and `preferred_infill` accept the new pattern names;
  `auto` is resolved before planning.
- The G-code header records the adaptive layer range and overhang cooling, and
  the CLI summary reports adaptive limits and dispatch results.
- Documentation now covers the Phase 2 schema, dispatch environment variables and
  the opt-in boundary; the Phase 3 GUI and Phase 4 supports remain out of scope.

### Compatibility

- Without `--adaptive`, `--overhang-cooling` or `--dispatch`, the slicer remains
  offline and uses the same fixed layer planes, toolpath order and G-code structure
  as 1.0.1. A profile's existing `overhang_boost_pct` is not enabled by this release.
- `configs/bearpole.toml` now names the Moonraker `Printer` power device for wake
  on upload. A profile with no `[network]` still slices normally.

## v1.0.1 — 2026-12-08

Metadata and packaging correction for 1.0.0. The slicer's behaviour is unchanged.

### Added

- `Cargo.lock` is committed, so a release build from a fresh clone resolves the
  exact dependency graph that was tested and `cargo build --release --locked`
  works.
- `CHANGELOG.md`.

### Changed

- The declared minimum Rust version is now `1.88` (the resolved `i_overlay 9.2.1`
  requires it). The manifest, README and release notes agree.

### Fixed

- 1.0.0's build instructions advertised Rust 1.82, which cannot compile the
  resolved dependency set.
- The README stack badge no longer lists `egui`, which is not a 1.0 dependency.

## v1.0.0 — 2026-12-08

The first stable release: the complete Phase 1 headless engine and CLI.

### Added

- The slicing engine: binary and ASCII STL loading, Z-plane contouring, perimeter
  ordering, top/bottom skin detection, rectilinear and grid infill, volumetric
  extrusion, travel and retraction, and deterministic G-code output.
- TOML machine profiles: `[machine]`, `[bounds]` (`box` and `delta_cone`),
  `[motion]`, `[extruder]`, `[cooling]`, `[print]` with `[print.presets.*]` and
  `[print.materials.*]`, optional `[network]`, and `[gcode]` start/end macros with
  validated placeholders.
- Delta envelope verification derived from Klipper's own delta geometry, and a
  Cartesian box envelope with bed centring, Z feedrate caps and a post-emit audit
  of every move.
- Firmware-neutral emission: either Marlin or Klipper drives either envelope
  shape, and the G-code header records the choice.
- Four print presets (`draft`, `functional`, `strong`, `fine`), per-machine preset
  blocks, per-material print overrides and explicit CLI overrides.
- `examples/`: generic Cartesian and delta profiles plus a starter material
  library.
- `docs/PRINTERS.md`: the complete schema reference, delta formulas, precedence
  order and common validation errors.
- `slicebear` CLI with optional `--machine` and `--material` selection.
- An MIT `LICENSE`.

### Changed

- Machine discovery parses TOML, ignores files without a `[machine]` table, and
  requires `[machine].id` to match the profile file stem.
- Material ids may contain dashes (`pa-cf`); `pla+` aliases resolve to `pla_plus`.
- The README, SPEC and build instructions are written around arbitrary TOML
  machines, with Bearpole and 3DLS as worked examples.

### Fixed

- End macros lift to an absolute `{safe_z}`, so near-ceiling parts finish.
- Unknown brace expressions in macros are configuration errors.
- Material validation errors carry a single configuration prefix.
- Material libraries without PLA default to their only material when unambiguous.
