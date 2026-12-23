# SliceBear Roadmap

Updated: **2026-12-23** (current release `v2.0.0` completes the universal modded-printer platform: Klipper `#*# SAVE_CONFIG` & accelerometer sync, shaper-type physics & VFA dodge, Mod Hardware Catalog, firmware-first onboarding, 4 hardened calibrations with enclosure-aware headers, Effective Tuning Inspector, and Tuning Scorecard).
`state.md` tracks shipped release history and local build state; this file tracks upcoming goals, implementation plans, and acceptance criteria.

---

## Current Baseline (`v1.24.0`)

- **Shipped through `v1.22.0`:** Deterministic delta/Cartesian & Klipper/Marlin slicing, adaptive layers, organic tree supports & support painting, `auto` per-island infill, slicer profile importer, Printer Setup Wizard + Printer × Material starting baselines (`docs/BEST_PRACTICES.md`), GPU 3D viewport with overhang heatmap (`H`), circular 6-axis orientation gizmo, right-click part menu, streamlined **Slice → Save to Drive / Send to Printer** footer, and per-machine filament spool calibration (`[spools.machines.<machine_id>]`) synced two-way with BenchBear (`v1.9.0+`).
- **Shipped in `v1.23.0`:** Native Rust 3D mesh diagnostics and automatic repair ([`crates/slicebear-core/src/mesh_repair.rs`](crates/slicebear-core/src/mesh_repair.rs)), CLI `--no-repair`, UI health badges (`OK` / `Repaired` / `! Mesh` + `Repair mesh`), and **Auto-repair meshes** toggles.
- **In `v1.24.0`:** Roadmap item 1.2 (**Split to objects**) splits multi-shell meshes into independent plate parts with paint kept and one-step Undo and Redo (`7f6461c`, `86b92db`). Item 1.3 adds **Mirror X / Y / Z** and per-axis scale. Item 1.4 adds XY hole, XY contour and elephant-foot compensation. Item 1.5 exports repaired and split meshes as binary STL. Items 2.1–2.4 add layer pause and filament-change markers, the interactive move scrubber with role time and mass breakdown, height-range and per-object modifiers, and overlapping-shell union with polymer and temperature guards. Item 3.1 (**Planar cut**) splits manifold parts along a Z or arbitrary plane into two watertight halves seated at `z = 0`, with optional dowel sockets, Undo and Redo. Item 3.2 adds **Seam enforcer** / **Seam blocker** paint brushes and seam markers in Layers view. Item 3.3 adds 3MF project workspace save and load. Item 3.4 adds the viewport measurement caliper (`T`). Item 3.5 adds fuzzy skin, gradual infill, bridge flow ratio and verified overhang controls. The Printers page now edits build volume, filament diameter and custom start/end/pause/filament-change G-code. Items 4.1–4.2 add opt-in BenchBear print-job logging on send, spool stock preflight warnings, and optional completion sync that marks logged BenchBear jobs done when Moonraker or OctoPrint reports completion.
- **Shipped in `v1.25.0`:** Added Creality K1 machine profile (`configs/k1.toml`), ASA material profiles across Bearpole/3DLS/K1, `load_cell` probe type support, Mod Wizard cooling-only save & safe seeding, and CPAP/solver/fan-PWM bug fixes.

---

## Milestone 1 — Mesh Health, Part Prep & Dimensional Accuracy

**Goal:** Eliminate everyday broken-STL failures and give Plater users complete geometric prep and hole/fit calibration without leaving SliceBear.

### 1.1 Native 3D Mesh Diagnostics & Auto-Repair *(Done in `v1.23.0`)*
- **Plan:** 5-pass deterministic pipeline (`weld_mesh` at `5e-5` mm → degenerate/duplicate removal → consistent winding BFS → boundary loop extraction & tri/quad/ear-clipping hole fill → signed-volume outward shell orientation), strict no-op fast path on clean manifolds, `--no-repair` CLI opt-out, UI **Auto-repair meshes** toggle, and per-model health badges + **Repair** actions.
- **Done when:** Clean manifolds stay bit-for-bit identical, broken cubes/L-prisms heal to `open_chains == 0`, and all workspace tests + clippy pass.

### 1.2 Split to Objects / Split to Parts *(Done in `v1.24.0`, commit `7f6461c`)*
- **Goal:** Separate multi-shell STLs/3MFs downloaded from print repositories into independent plate parts for individual orientation, packing, or removal.
- **Plan:**
  - Expose `split_components(mesh: &Mesh) -> Vec<Mesh>` in `slicebear-core` reusing connected-component topology from `mesh_repair`.
  - Add **Split to objects** to the **Models** list and 3D viewport right-click context menu (`slicebear-ui`) + undo/redo support.
- **Implemented:** `split_components` in `mesh_repair.rs` (re-exported from `slicebear-core`, plus `Mesh::split_components`) returns one mesh per connected shell in input order with the original triangle coordinates. `split_components_indexed` also returns each piece's source triangle indices so per-triangle data can follow. **Split to objects** is in both the Models list and viewport right-click menus, names pieces `name (1/N)`, keeps support paint on each piece, and supports one-step **Undo** and **Redo** (Ctrl+Z / Ctrl+Y), as do remove and clear.
- **Done when:** A multi-body STL splits deterministically into `N` individual `LoadedModel` items that pack cleanly and keep combined part count & geometry exact.

### 1.3 Mirror (`X` / `Y` / `Z`) & Non-Uniform Scale *(Done in `v1.24.0`)*
- **Goal:** Support left/right mirrored parts and independent `X / Y / Z` shrinkage or clearance scaling.
- **Plan:**
  - Extend `PartTransform` (`crates/slicebear-ui/src/transform.rs`) with `mirror: [bool; 3]` and per-axis `scale_xyz: [f64; 3]` (with lock-uniform toggle in transform inputs).
  - Flip triangle winding `(b <-> c)` automatically whenever an odd number of axes are mirrored so normals, overhang heatmaps, and signed volume stay outward.
  - Add **Mirror X / Y / Z** actions to the Plater transform panel and right-click context menu.
- **Implemented:** `PartTransform` stores `scale_xyz` and `mirror`. Mirror and scale act on local axes before rotation. `transformed_part` flips triangle winding for an odd number of mirrored axes. The Transform panel has X/Y/Z scale fields with **Lock uniform scale**, plus **Mirror X / Y / Z** toggles; the same mirror actions are in the viewport right-click menu. Tests verify axis dimensions with rotation and outward manifold winding for odd and even mirror counts.
- **Done when:** Mirrored parts keep outward normals (`inverted_components == 0`) and scaled XY dimensions match printed contours.

### 1.4 XY Hole, XY Contour & Elephant-Foot Compensation *(Done in `v1.24.0`)*
- **Goal:** Make bolt holes, bearing press-fits, and first-layer bases dimensionally accurate right off the bed.
- **Plan:**
  - Add `xy_hole_compensation_mm`, `xy_contour_compensation_mm`, and `elephant_foot_compensation_mm` (`[print]` schema in `config.rs`, CLI flags, and **Print Settings** UI).
  - Apply 2D polygon offsets cleanly per outer ring vs. inner hole in `planner.rs` (Layer 0 only for elephant-foot inset, clamped safely so thin features never collapse).
- **Implemented:** `PrintConfig` defines `xy_hole_compensation_mm` and `xy_contour_compensation_mm` in `-1 .. 1` mm and validates `elephant_foot_compensation_mm` in `0 .. 1` mm. `geom::offset_outer_and_holes` offsets outer contours and holes independently and keeps the original shape when an offset would erase it. The planner applies XY compensation to all layers and elephant-foot compensation to the first printed layer only. Values are wired through `Overrides`, the CLI flags `--xy-hole-compensation`, `--xy-contour-compensation` and `--elephant-foot-compensation`, the **Print Settings** sliders, and profile saving.
- **Done when:** Unit tests verify hole rings expand/shrink independently of outer contours and Layer 0 elephant-foot inset skips Layer 1+.

### 1.5 Export Repaired STL / 3MF *(Done in `v1.24.0`)*
- **Goal:** Let users save auto-repaired or split meshes permanently back to disk.
- **Plan:** Add deterministic binary STL writer (and optional 3MF export) in `mesh.rs` + **Export STL...** in the **Models** context menu and CLI `slicebear repair <in> -o <out>`.
- **Implemented:** `Mesh::binary_stl` and `Mesh::write_binary_stl` write a deterministic binary STL with a fixed header, preserved triangle order, winding-based normals and little-endian f32 values. **Export STL...** is in the Models list context menu and the part right-click menu and writes the repaired or split part through the shared export prompt. The CLI adds `slicebear repair <in> -o <out>`; it loads STL, OBJ or 3MF, runs repair, prints the summary, and writes binary STL. Optional 3MF export is left for later.
- **Done when:** Exporting and re-loading a repaired mesh passes `Mesh::diagnose().is_manifold() == true`.

---

## Milestone 2 (`v1.24.0`) — Layer Control, Modifiers & Print Inspection

**Goal:** Unlock mid-print hardware insertions/color swaps, surgical per-move inspection, and multi-regime slicing on one build plate.

### 2.1 Pause & Manual Filament Color Change at Layer (`PAUSE` / `M600`) *(Done in `v1.24.0`)*
- **Goal:** Insert captive nuts, bearings, magnets, or two-tone color swaps cleanly on single-extruder Klipper and Marlin printers.
- **Plan:**
  - Store layer-indexed markers (`Pause`, `FilamentChange`) in Plater state and CLI `--pause-at <layer>` / `--color-change-at <layer>`.
  - Render markers on the **Layers** scrub bar and emit firmware-appropriate `PAUSE` (Klipper) or `M600` (Marlin) blocks in `gcode.rs`.
- **Implemented:** `LayerMarker` and `LayerMarkerKind` live in `slicebear-core` and `Overrides.layer_markers`, wired to the CLI flags and per-plate Plater state (saved on plate switch, cleared on repack/model changes, marked stale on edits). The **Layers** view has **Pause here** / **Color change here** actions, jump/remove chips, and orange/cyan ticks on the vertical and horizontal scrub bars. The emitter normalizes markers, validates the layer range, parks at safe Z over `target_center()` after retract, emits `PAUSE` for Klipper or `M0`/`M600` for Marlin immediately after `; LAYER:<n>`, restores `G90`/`M83`, resumes over the first path point, and lowers with `set_layer`. Audited G-code includes `; PARK:`/`; RESUME:` comments and a header `; layer markers:` line.
- **Done when:** Audited G-code places pause/swap commands at the exact requested `; LAYER:<n>` boundary with safe park/resume tracking.

### 2.2 Interactive Move Scrubber & Role Time/Mass Breakdown *(Done in `v1.24.0`)*
- **Goal:** Let users inspect exact extrusion order, seams, and bridging inside any layer and spot what consumes print time.
- **Plan:**
  - Add an intra-layer move slider in **Layers** preview (`preview.rs`, `gl_view.rs`) stepping move-by-move with nozzle marker.
  - Track time & filament grams by toolpath role (`outer_wall`, `inner_wall`, `infill`, `solid`, `support`, `travel`) in `gcode::Stats` and display a breakdown card in Plater.
  - Add explicit bridge segments to the color legend and measure overhang/bridge sampling cost (`ROADMAP` carry-over).
- **Implemented:** `RoleCategory` and `RoleStats` in `gcode.rs` split `Stats.print_seconds`, `filament_mm` and `filament_g` into `outer_wall`, `inner_wall`, `infill`, `solid`, `support` and `travel`; every emitter time and filament addition goes through `add_role_time` / `add_role_filament`, and `finish_estimate` fills role grams. The Plater **Last slice** sidebar has a **Time & filament by role** card with swatch, percent, duration and grams. The **Layers** view has a **Move** row with Prev/Next buttons, a move slider, `Move x / N`, the move label and length; the active segment is drawn with a bright highlight and a nozzle marker in flat 2D, CPU 3D and GPU 3D, and the cursor resets on layer, preview and plate changes. The role legend always lists **Bridge infill** and the footer shows its swatch. A planner test measures synthetic bridge-marking cost and the bundled 100 mm cube test records slice time. Tests cover role sums, role mapping, segment labels, bridge legend naming and move-cursor clamping/reset.
- **Done when:** Scrubbing inside a layer highlights the active path in real time and role times sum to total estimated print duration.

### 2.3 Height-Range & Per-Object Modifiers *(Done in `v1.24.0`)*
- **Goal:** Vary infill density, perimeter count, or layer height within a Z band (e.g., dense threads/bosses) or per model on a multi-part plate.
- **Plan:** Model `ZRangeModifier` and `ObjectOverride` cleanly in `Overrides`/`PlanSettings` (`slicebear-core`) and add a collapsible Modifiers drawer per selected part in `slicebear-ui`.
- **Implemented:** `ZRangeModifier` (`z_min_mm`, `z_max_mm`, optional `layer_height_mm`, `perimeters`, `infill_density`) and `ObjectOverride` (`object`, optional `perimeters`, `infill_density`) live in `slicebear-core` and travel through `Overrides` and `PlanSettings`. Layer-plane generation uses Z-band layer heights; the planner resolves Z bands per layer and applies per-part overrides on top by clipping the raw layers to each part hull and replacing that part's paths. Validation rejects bad bands, out-of-range heights/counts, bad part indexes and duplicate overrides. The Plater selected-part panel has a collapsible **Modifiers** drawer with per-object perimeter/infill toggles and a plate-wide height-band list (**Add height band**, Z range, layer height, perimeters, infill). Modifiers are saved per plate, mark the slice stale on edits, and go to the slice request. Tests cover plane heights, validation, Z-band walls/infill, per-object walls/infill with precedence, an end-to-end two-part slice, and UI normalization.
- **Done when:** A plate with two objects or a height-range band emits distinct wall/infill counts in the matching layers/objects deterministically.

### 2.4 Overlapping-Shell Union & Polymer/Temperature Guards *(Done in `v1.24.0`)*
- **Goal:** Handle unmerged kitbash STLs cleanly and catch unsafe polymer-vs-temperature mismatches before printing.
- **Plan:**
  - Slice or boolean-union overlapping closed shells (`FillRule::NonZero` / per-component union in `geom.rs`) instead of XOR-hollowing intersections under `EvenOdd`.
  - Add profile/pre-slice warning when a material's `polymer` conflicts with `nozzle_temp_c` or `bed_temp_c` (e.g., ABS/ASA at 210 °C).
- **Implemented:** `geom::normalize_nonzero` normalizes mesh slice contours with `FillRule::NonZero`; the slicer uses it instead of the even-odd normalization, so overlapping closed shells fill as one solid union while opposite-winding holes stay hollow. `Polymer::bed_temperature_window_c` and `Polymer::label` sit next to the nozzle temperature window. `config::polymer_temperature_warnings` checks the polymer against `nozzle_temp_c` and `bed_temp_c`, and `SliceReport.warnings` carries mismatches after runtime overrides. The CLI prints each warning, the Filament editor shows the warning before slicing, and the Plater notice and **Last slice** panel show it after slicing.
- **Done when:** Overlapping test cubes produce a single solid silhouette on intersection and mismatched polymer temperatures surface an explicit warning.

---

## Milestone 3 (`v1.24.0`) — Advanced Plater & Surface Features

**Goal:** Deliver pro-grade model splitting, seam art direction, portable project files, and textured surface finishes.

### 3.1 Planar Cut / Slice-in-Half Tool *(Done in `v1.24.0`)*
- **Goal:** Split oversized models along a Z or arbitrary plane inside the Plater to fit build envelopes or print flat without supports.
- **Plan:** Clip triangle soups against plane `n · p = d`, generate closed cross-section boundary loops, cap both halves via `mesh_repair` ear-clipping, and optionally subtract/add cylindrical alignment dowel sockets.
- **Implemented:** `CutPlane` and `cut_mesh` in `slicebear-core/src/planar_cut.rs` (exported from `slicebear-core`) normalize the plane, clip every triangle against both half-spaces, and cap each half through `mesh_repair` ear clipping. The repair hole-fill pass groups coplanar boundary loops, bridges inner hole loops into the outer cap, and ear-clips the merged polygon, so hollow cross-sections stay open and manifold. Each half is validated as watertight and translated so its minimum Z is 0. In the Plater, **Planar cut...** in the Models list context menu, 3D viewport right-click menu and selected-part panel opens a dialog with **X mid** / **Y mid** / **Z mid** buttons, editable normal and distance fields, and a bounds hint. Cutting replaces the part with labelled watertight halves (`name (1/2)`, `name (2/2)`), repacks the plate, marks the preview stale, and supports one-step Undo and Redo. The dialog also has a **Dowel sockets** option with socket count (1–4), diameter and depth. `CutOptions` and `DowelSockets` drive `cut_mesh_with_options`; socket centers are placed inside the cut cross-section with 1 mm wall, spacing and bottom clearance, checked against both half thicknesses, and built as matching blind holes capped through the same hole-aware fill. Bad parameters, a cross-section with no room or a depth that breaks through return an error in the dialog.
- **Done when:** Cutting any manifold mesh produces two watertight manifold `LoadedModel` halves cleanly seated at `z = 0`.

### 3.2 Paintable Seam Enforcer / Blocker Brush *(Done in `v1.24.0`)*
- **Goal:** Let users paint where Z-seams should align or avoid visible curved surfaces.
- **Plan:** Add `PaintKind::SeamPrefer` and `PaintKind::SeamBlock` in `paint.rs`, reuse the GPU/CPU triangle brush in `app.rs`, and weight candidate seam vertices in `planner.rs`.
- **Implemented:** `PaintKind::SeamPrefer` and `PaintKind::SeamBlock` join the paint labels. The Plater Paint row adds **Seam enforcer** and **Seam blocker** brushes that reuse the existing triangle brush and paint radius. Painted faces show in blue and purple. `planner::plan_with_paint` ranks outer-wall seam candidates by paint first (prefer, neutral, blocked; a blocker wins at an overlapping point), then by the selected seam position (`nearest`, `aligned` or `rear`). Seam placement also runs without scarf seams when seam paint exists. Closed outer-perimeter paths write a `; SEAM: X Y` comment, and Layers view draws yellow seam dots in both 2D and 3D views.
- **Done when:** Painted seam zones visibly steer seam markers in Layers view away from blocked faces.
- **Tests added.** Core: `painted_seam_prefer_and_block_move_the_outer_seam`; pipeline: `painted_seam_prefer_steers_gcode_seam_markers`; UI: `paint_target_maps_support_and_seam_modes`, `parses_seam_markers_from_comments`.

### Common Printer Settings & Custom G-code *(Done in `v1.24.0`)*
- **Goal:** Let users edit everyday printer profile values without hand-editing TOML, including custom G-code hooks.
- **Plan:** Extend `PrinterEdits`, the Printers page and the save path for build volume, filament diameter and `[gcode]` start/end/pause/filament-change templates, keeping comments and validating before writing.
- **Implemented:** The **Printers** page adds **Filament diameter** to **Extruder & Nozzle**, a **Build Volume** card (bed width/depth for box beds, bed radius for delta beds, build height) and a **Custom G-code** card with multiline monospace editors for Start, End, Pause and Filament change G-code. `[gcode]` accepts optional `pause` and `filament_change` strings; an empty value keeps the firmware default (`PAUSE`/`M0` and `PAUSE`/`M600`). All four templates use the existing placeholder check. Saving writes multiline strings as TOML literal blocks, updates `[bounds]` and `machine.filament_diameter_mm`, validates the profile before replacing the file, and preserves surrounding comments. `upsert_toml_key` now replaces an existing multiline TOML value as a unit.
- **Done when:** A profile saved from the Printers page reloads with the edited build volume, filament diameter and custom G-code, and an invalid placeholder leaves the file unchanged.
- **Tests added.** Core: `custom_layer_marker_gcode_replaces_firmware_defaults`; UI: `saving_printer_edits_roundtrips_volume_gcode_and_filament`.

### 3.3 3MF Project Workspace Save / Load *(Done in `v1.24.0`)*
- **Goal:** Save and reopen complete SliceBear plates with transforms, paint masks, active machine/material/spool IDs, and Print Settings overrides.
- **Plan:** Extend `mesh.rs` 3MF ZIP writer/reader with a namespaced `Metadata/slicebear_project.toml` payload while remaining valid standard 3MF geometry for external viewers.
- **Implemented:** `write_3mf_project` and `load_3mf_project` in `slicebear-core/src/mesh.rs` write `[Content_Types].xml`, `_rels/.rels`, `3D/3dmodel.model` and `Metadata/slicebear_project.toml`. Model objects keep the raw meshes; build items carry each part's saved world transform, so external 3MF viewers show the placed geometry. The TOML payload stores the format version, machine/material IDs, preset, selected spool ID, active plate, all plates, packed positions and orientations, user transforms, sparse paint masks, layer markers, object overrides, Z-range modifiers, Print Settings overrides and workspace settings. Ordinary mesh 3MF files still load through `Mesh::load`; `load_3mf_project` returns `None` when the metadata part is absent. The Plater adds **Save project...** for all plates, and opening a saved `.3mf` by the mesh path box, drag-and-drop or CLI restores the exact plate state without repacking. Missing machine/material/spool IDs produce a warning and keep the current choice.
- **Done when:** Saving a multi-part painted plate as `.3mf` and reopening restores exact positions, paint labels, and spool/machine selections.
- **Tests added.** Core: `project_package_round_trips_workspace_and_remains_a_valid_3mf`, `normal_3mf_has_no_project_metadata_and_bad_project_data_is_rejected`; UI: `project_save_prompt_resolves_to_a_3mf_file`, `project_build_transform_matches_the_ui_part_transform`, `project_workspace_toml_round_trips`, `restoring_a_project_rebuilds_plates_paint_and_local_edits`.
- **Docs.** README, `docs/SPEC.md` and this roadmap entry.
- **Checks.** fmt, clippy with `-D warnings`, and workspace tests passed locally. The `Save project...` button and reopening flow were not visually checked.

### 3.4 Viewport Measurement Caliper *(Done in `v1.24.0`)*
- **Goal:** Measure bore diameters, slot widths, and part clearances directly in the 3D viewport before slicing.
- **Plan:** Add a `Measure` tool (`T` or toolbar toggle) using `ray_hits_triangle` snapping to nearest vertex/edge/face pair with a live HUD readout in mm (`dx`, `dy`, `dz`, distance).
- **Implemented:** The Plater toolbar adds a **Measure** toggle and `T` opens the caliper in Model view. Clicking uses the existing triangle pick ray and snaps first to a projected triangle vertex (10 px), then to an edge point (8 px, interpolated in 3D with the screen-space parameter), then to the face hit point. A hover marker shows the snap type, the first point stays fixed in world space, a preview line and live HUD track the second point, and a second click sets the end point. The HUD shows `Distance` as `xx.xx mm`, `dx`, `dy`, `dz` in mm, and both snap kinds; a third click starts a new measurement. Drag orbits, Shift-drag pans, right/middle drag orbits, and the wheel zooms without losing the points. `T` or `Esc` ends the tool, switching to Layers, entering paint/face placement, or rebuilding the plate geometry clears the measurement.
- **Done when:** Clicking two cube corners 20 mm apart displays `20.00 mm` accurately under orbit/zoom.
- **Tests added.** UI: `measure_snap_prefers_vertex_then_edge_then_face`, `measure_cube_corners_under_orbit_and_zoom_show_20_mm`.
- **Docs.** README, `docs/SPEC.md` and this roadmap entry.
- **Checks.** fmt, clippy with `-D warnings`, and workspace tests passed locally. The Measure overlay and toolbar button were not visually checked.

### 3.5 Fuzzy Skin, Gradual Infill & Overhang Speed Curves *(Done in `v1.24.0`)*
- **Goal:** Hide layer lines on functional housings and improve steep overhang quality.
- **Plan:** Add sinusoidal/deterministic outer-wall point modulation (`fuzzy_skin_thickness_mm`, `fuzzy_skin_point_dist_mm`), angle-bucketed overhang feedrate scaling, support XY gap tuning, and bridge flow ratio.
- **Implemented:** `[print]` adds `fuzzy_skin_thickness_mm` (`0..=1.5`, default `0.0`), `fuzzy_skin_point_dist_mm` (`0.1..=5.0`, default `0.8`) and `fuzzy_skin_seed` (default `0`). The emitter resamples outer perimeters at the point distance, offsets each point along the local normal by a seeded hash plus sine of its coordinates and Z, and falls back to the original point when a machine-envelope check rejects the offset. Fuzzy paths stay deterministic per seed and coordinates, skip arc fitting and decimation, and pass the G-code audit. Gradual infill adds `gradual_infill_steps` (`0..=8`, default `0`) and `gradual_infill_step_height_mm` (`0.2..=20.0`, default `1.0`): sparse infill density halves per band from the bottom and top skins toward the middle, leaving solid skins unchanged. `bridge_flow_ratio` (`0.5..=1.5`, default `1.0`) scales bridge solid-infill extrusion. The existing graduated overhang slowdown (`speeds.overhang_slowdown_enabled`, 10/25/50/75% buckets and `overhang_*_pct_mm_s` speeds) and tree support XY gap (`tree_clearance_mm`) are verified and documented with these controls. All six new fields are available through CLI flags, runtime `Overrides`, the desktop **Print Settings** advanced Infill card, and profile save.
- **Done when:** Fuzzy skin paths remain deterministic per seed/coordinates and pass G-code envelope checks.
- **Tests added.** Core: `fuzzy_gradual_and_bridge_print_settings_are_validated`, `gradual_infill_density_halves_toward_the_middle`, `gradual_infill_reduces_sparse_infill_away_from_the_skins`, `fuzzy_skin_points_are_deterministic_bounded_and_fallback_safely`, `fuzzy_skin_emission_is_deterministic_per_seed_and_audits_clean`, `bridge_flow_ratio_scales_bridge_extrusion_and_audits_clean`; UI: `the_ui_fuzzy_gradual_and_bridge_defaults_match_the_core` and the expanded `saving_print_edits_writes_the_stage5_settings_and_keeps_comments`. Existing `overhang_speed_cap_steps_down_by_tier` covers the overhang buckets.
- **Docs.** README, `docs/SPEC.md`, `docs/PRINTERS.md` and this roadmap entry.
- **Checks.** fmt, clippy with `-D warnings`, and workspace tests passed locally. The new desktop controls were not visually checked.

---

## Milestone 4 (`v1.24.0`) — Ecosystem & BenchBear Deep Integration

**Goal:** Close the loop between slicing, printing, filament inventory, and BOM part tracking.

### 4.1 Automatic Print Job Logging on Send *(Done in `v1.24.0`)*
- **Goal:** Record prints and deduct used filament automatically when sending to Klipper/OctoPrint.
- **Plan:** Add an opt-in **"Log print job to BenchBear"** toggle beside **Send to Printer** that calls `POST /api/printing/jobs` with filename, estimated grams/minutes, machine ID, and active spool ID.
- **Implemented:** `slicebear-core::benchbear` adds `PrintJobLog` and `log_print_job(base_url, job)`. After a successful printer send, it reads `GET /api/printing` to map the SliceBear machine id and active spool id to BenchBear's numeric row ids, then posts a `gcode` job to `POST /api/printing/jobs` with the file name/path, estimated grams, rounded minutes, machine id, spool id, and notes with the SliceBear ids. A job is still created with `null` links when the rows are not synced yet. Status is `printing` when the printer started the print and `queued` otherwise. The desktop app adds the opt-in **Log print job to BenchBear** checkbox beside **Send to Printer** (and in **Settings → BenchBear Integration**) persisted as `benchbear_log_jobs` in `ui.toml`. Logging runs after the dispatch result is returned to the UI; a BenchBear failure only appends a note and never fails or blocks offline printing.
- **Done when:** Sending a slice creates a linked job row in BenchBear without blocking offline printing when BenchBear is down.
- **Tests added.** Core: `print_job_log_resolves_slicebear_ids_and_posts_a_linked_job`, `print_job_log_still_creates_a_queued_job_when_rows_are_not_synced`, `print_job_log_reports_a_down_benchbear_without_panicking`, `print_job_log_reports_http_errors_with_detail`; UI: `a_theme_only_file_keeps_the_other_defaults` (opt-in default) and `session_prefs_round_trip_through_toml` (persisted toggle).
- **Docs.** README, `docs/SPEC.md`, `docs/PRINTERS.md` and this roadmap entry.
- **Checks.** fmt, clippy with `-D warnings`, and workspace tests passed locally. The new desktop toggle and notice were not visually checked.

### 4.2 Spool Stock Preflight & Completion Sync *(Done in `v1.24.0`)*
- **Goal:** Catch under-spooled prints before starting and keep BenchBear spool balances accurate.
- **Plan:** Surface remaining-gram preflight warnings before dispatch and optionally mark logged BenchBear jobs `done` (triggering one-time filament deduction) when Moonraker/OctoPrint reports completion.
- **Implemented:** `Inventory::stock_warning` compares the active spool's `remaining_g` with the slice report's estimated `filament_g` and returns the spool name, remaining grams, needed grams and shortfall. When stock is short, the footer shows a **Low spool: X g left, Y g needed (name)** warning before dispatch, and the send button tooltip includes the shortfall. The warning does not block sending.
  `dispatch::wait_for_completion` polls Moonraker or OctoPrint and returns `PrintOutcome::{Completed, Stopped, TimedOut}`. The watch waits until the named job is seen printing or paused, so a stale `complete` or `operational` state from an earlier print cannot finish a new job. Moonraker then completes on `complete` and stops on `standby`, `error` or `cancelled`. OctoPrint completes when a seen `printing` job returns to `operational` at 99% or more progress; `operational` with lower or missing progress stops as interrupted, and cancellation or error states stop without completing.
  `benchbear::mark_print_job_done` calls `POST /api/printing/jobs/{id}/status` with `{"status":"done"}`. The desktop app adds an opt-in **Mark logged jobs done on completion** checkbox beside the logging toggle and in **Settings → BenchBear Integration** (enabled only when job logging is on), persisted as `benchbear_sync_job_completion` in `ui.toml`. After a successful send and job log with an id, the background worker watches for up to 24 hours while SliceBear stays open; on completion it marks the BenchBear job done, which triggers BenchBear's one-time spool deduction. Printer or BenchBear failures add a non-fatal notice and never affect the printer send.
- **Tests added.** UI: `stock_warning_reports_a_short_selected_spool`; core dispatch: `waiting_for_a_moonraker_print_finishes_on_complete`, `waiting_for_a_queued_moonraker_print_needs_a_start_first`, `a_stale_complete_state_does_not_finish_a_job`, `waiting_for_an_octoprint_print_finishes_at_full_progress`, `an_octoprint_cancelled_print_stops_when_progress_resets`, `an_octoprint_error_stops_the_watch`, `a_completed_print_with_another_name_is_ignored`, `a_cancelled_print_stops_the_watch_without_completing`; core BenchBear: `completion_sync_posts_done_and_reads_the_updated_job`, `completion_sync_reports_http_errors_with_detail`; prefs: `a_theme_only_file_keeps_the_other_defaults` and `session_prefs_round_trip_through_toml` (opt-in default and persisted toggle).
- **Docs.** README, `docs/SPEC.md`, `docs/PRINTERS.md` and this roadmap entry.
- **Checks.** fmt, clippy with `-D warnings`, and workspace tests passed locally. The new desktop warning and completion-sync controls were not visually checked.

---

## Milestone 5 (`v1.26.0`) — Enclosure Control, Slicing Speed & Support Polish

- **Safety, Preflight & Profile Hygiene *(Done in `v1.26.0`, `065c8c2`)*:**
  - Material-scoped print profile saves (`[print.materials.<id>]`) with atomic write and validation without clobbering machine base `[print]`/`[speeds]`.
  - Klipper firmware preflight warnings comparing `extruder`/`bed` `max_temp` margin, double `BED_MESH_CALIBRATE`, and Critical/Warning drift.
  - Directional airflow path evaluation (`evaluate_path_with_points`) in `gcode.rs`.
  - Hardened `slicebear-import` ZIP reader entry-count, total-byte, and overflow guards.
- **Enclosed / ASA Printing & Creality K1 Multi-Fan *(Done in `v1.26.0`, `2906cf5`)*:**
  - `[cooling]` supports `has_aux_fan`, `aux_fan_index`, `has_exhaust_fan`, `exhaust_fan_index`, and `has_chamber_heater`.
  - `materials.toml` supports `aux_fan_pct`, `exhaust_fan_pct`, `end_exhaust_fan_pct`, `chamber_temp_c`, `heat_soak_min`, and `shrinkage_xy_pct` (`M141`/`M191` for active heaters, passive comment otherwise, `G4` heat-soak dwell, `M106 P{aux|exhaust}` lifecycle).
  - `[print]` adds `brim_type` (`"full"` | `"mouse_ears"`), `mouse_ear_radius_mm`, and `draft_shield` (full-height single-wall windbreak), wired through CLI, core, and UI.
- **Engine Speed & Toolpath Polish *(Done in `v1.26.0`, `ace0c23`)*:**
  - Z-interval triangle bucketing in `slicer.rs` (`partition_point` on sorted `planes`, deterministic triangle order).
  - Sharp-corner seam hiding in `planner.rs` for `aligned` and `nearest` seams (strong concave-corner bonus, mild convex-corner bonus; paint rank stays strictly higher priority; `rear` stays pure `-y`).
  - Per-role extrusion widths on Layer 1+: `outer_wall_width_mm`, `inner_wall_width_mm`, `infill_width_mm`, and `top_surface_width_mm` (0 / `None` = machine default).
  - Snug column support style (`support_style = "snug"`) projecting overhangs straight down with interface layers and `build_plate_only` filtering, plus Plater quick inline **`Tree` / `Snug`** toggle and **`Plate only`** checkbox beside **Supports**.
- **UI Modularization *(Done in `v1.26.0`, `39e0427`)*:**
  - Split `crates/slicebear-ui/src/app.rs` (11,791 → 8,665 lines) into cohesive submodules `app/{camera,gizmo,spools,printer_io}.rs` with zero behavioral changes.

---

## Milestone 6 (`v2.0.0`) — Universal Modded Printer Platform

- **Universal Klipper Accelerometer & Input-Shaper Sync *(Done in `v2.0.0`, `6068ae7`)*:**
  - `parse_printer_cfg` strips `#*#` `SAVE_CONFIG` prefixes; detects `lis2dw`, `adxl345`, and `mpu9250` accelerometers from Moonraker or pasted configs.
  - One-click **Firmware Sync** imports `shaper_type_x/y` and `shaper_freq_x/y_hz` into `[traits.motion]`.
  - Bearpole populated with its EBB36 V2 `lis2dw` calibration (`2hump_ei` @ `39.6 / 39.2 Hz`).
- **Shaper-Type Physics, VFA Dodge & Mod Hardware Catalog *(Done in `v2.0.0`, `2cedb50`, `6820a29`)*:**
  - Weights curvature/cornering and motion-model acceleration ceilings by Klipper shaper type (`zv`, `mzv`, `ei`, `2hump_ei`, `3hump_ei`).
  - Wires `avoid_speed_bands` VFA dodging into `SolverPipeline`.
  - Adds built-in hotend/extruder preset catalog (`crates/slicebear-core/src/physics/catalog.rs`), editable VFA bands, and **Save Hotend & Extruder Only**.
- **Firmware-First Printer Onboarding *(Done in `v2.0.0`, `11bf2bf`, `6820a29`)*:**
  - Deep hardware discovery from Moonraker / `printer.cfg` / `M503` (box/delta bounds & tower endstops, probe type, enclosure aux/exhaust/chamber heater, `START_PRINT`/`PRINT_START` macro signature) wired into **New Printer Wizard**.
- **Missing Calibrations & Enclosure-Aware Headers *(Done in `v2.0.0`, `c771134`, `6820a29`)*:**
  - Adds **Flow Ratio Tiles**, **Dimensional & Holes Coupon** (caliper → `shrinkage_xy_pct`, `xy_hole_compensation_mm`, `elephant_foot_compensation_mm`), **First-Layer Squish Patches**, and **VFA Speed Sweep** (`avoid_speed_bands`), hardened with proper shells, solid floor/top, connecting infill, retracts, layer cooling, and live caliper preview.
  - Calibration and Quick Tune prints emit chamber temp, heat-soak dwell, and aux/exhaust fan lifecycle commands.
- **Effective Tuning Inspector & Tuning Scorecard *(Done in `v2.0.0`, `98f9b64`, `6820a29`)*:**
  - Collapsible provenance inspector on **Print Settings** and **Filaments** showing every resolved value, source layer, and an unsaved-edits amber notice.
  - Per-`(machine × material)` **Tuning Scorecard** on **Calibration** and **Setup & Tune** with one-click launch buttons.
- **1-Print Master Calibration Plate *(Done in `v2.0.0`)*:**
  - Compact `<= 104×80 mm` multi-zone procedural calibration plate with **New Spool** (locked temp: First-Layer, Flow Ratio, Dimensional, scoped PA/LA, Retract/Wipe + optional Max Flow/VFA fin) and **Cold-Start** (staged 5-zone Temp & Bridge tower above `4.0 mm`) modes, toggleable modules, one-click presets, unified multi-result write-back with spool sync, and `slicebear calibrate master`.

---

## Hardware Validation Backlog

Physical test prints and hardware measurements to run and record in machine/material docs:
- Print a part with painted support enforcers and blockers; record breakaway cleanliness and pad surface finish.
- Print two small parts in `--sequential` mode on 3DLS; verify gantry clearance and inter-part Z lift on hardware.
- Validate calibration write-back on both firmware targets: Klipper PA on Bearpole and Marlin LA on 3DLS.
- Slice and print a second reference support part alongside the Lion benchmark numbers.
- Print the `0.6 mm` roof tunnel test and inspect bridge surface quality.
- Capture real `[traits.*]` measurements on Bearpole and 3DLS via the Mod & Hardware Physics Wizard.

---

## Pointers

- Shipped release history & local build state: [`state.md`](state.md)
- Printer, material & `filament.toml` reference: [`docs/PRINTERS.md`](docs/PRINTERS.md)
- Printer × Material starting baselines: [`docs/BEST_PRACTICES.md`](docs/BEST_PRACTICES.md)
- Architecture and design specification: [`docs/SPEC.md`](docs/SPEC.md)
