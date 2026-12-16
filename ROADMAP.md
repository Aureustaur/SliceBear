# SliceBear Roadmap

Updated: **2026-12-16** (shipped through `v1.23.0`, with native 3D mesh diagnostics & auto-repair; items 1.2, 1.3 and 1.4 done on `main` after `v1.23.0`).
`state.md` tracks shipped release history and local build state; this file tracks upcoming goals, implementation plans, and acceptance criteria.

---

## Current Baseline (`v1.23.0`)

- **Shipped through `v1.22.0`:** Deterministic delta/Cartesian & Klipper/Marlin slicing, adaptive layers, organic tree supports & support painting, `auto` per-island infill, slicer profile importer, Printer Setup Wizard + Printer × Material starting baselines (`docs/BEST_PRACTICES.md`), GPU 3D viewport with overhang heatmap (`H`), circular 6-axis orientation gizmo, right-click part menu, streamlined **Slice → Save to Drive / Send to Printer** footer, and per-machine filament spool calibration (`[spools.machines.<machine_id>]`) synced two-way with BenchBear (`v1.9.0+`).
- **Shipped in `v1.23.0`:** Native Rust 3D mesh diagnostics and automatic repair ([`crates/slicebear-core/src/mesh_repair.rs`](crates/slicebear-core/src/mesh_repair.rs)), CLI `--no-repair`, UI health badges (`OK` / `Repaired` / `! Mesh` + `Repair mesh`), and **Auto-repair meshes** toggles.
- **On `main` after `v1.23.0`:** Roadmap item 1.2 (**Split to objects**) splits multi-shell meshes into independent plate parts with paint kept and one-step Undo and Redo (`7f6461c`, `86b92db`). Item 1.3 adds **Mirror X / Y / Z** and per-axis scale. Item 1.4 adds XY hole, XY contour and elephant-foot compensation.

---

## Milestone 1 (`v1.23.0`) — Mesh Health, Part Prep & Dimensional Accuracy

**Goal:** Eliminate everyday broken-STL failures and give Plater users complete geometric prep and hole/fit calibration without leaving SliceBear.

### 1.1 Native 3D Mesh Diagnostics & Auto-Repair *(Done in `v1.23.0`)*
- **Plan:** 5-pass deterministic pipeline (`weld_mesh` at `5e-5` mm → degenerate/duplicate removal → consistent winding BFS → boundary loop extraction & tri/quad/ear-clipping hole fill → signed-volume outward shell orientation), strict no-op fast path on clean manifolds, `--no-repair` CLI opt-out, UI **Auto-repair meshes** toggle, and per-model health badges + **Repair** actions.
- **Done when:** Clean manifolds stay bit-for-bit identical, broken cubes/L-prisms heal to `open_chains == 0`, and all workspace tests + clippy pass.

### 1.2 Split to Objects / Split to Parts *(Done after `v1.23.0`, commit `7f6461c`)*
- **Goal:** Separate multi-shell STLs/3MFs downloaded from print repositories into independent plate parts for individual orientation, packing, or removal.
- **Plan:**
  - Expose `split_components(mesh: &Mesh) -> Vec<Mesh>` in `slicebear-core` reusing connected-component topology from `mesh_repair`.
  - Add **Split to objects** to the **Models** list and 3D viewport right-click context menu (`slicebear-ui`) + undo/redo support.
- **Implemented:** `split_components` in `mesh_repair.rs` (re-exported from `slicebear-core`, plus `Mesh::split_components`) returns one mesh per connected shell in input order with the original triangle coordinates. `split_components_indexed` also returns each piece's source triangle indices so per-triangle data can follow. **Split to objects** is in both the Models list and viewport right-click menus, names pieces `name (1/N)`, keeps support paint on each piece, and supports one-step **Undo** and **Redo** (Ctrl+Z / Ctrl+Y), as do remove and clear.
- **Done when:** A multi-body STL splits deterministically into `N` individual `LoadedModel` items that pack cleanly and keep combined part count & geometry exact.

### 1.3 Mirror (`X` / `Y` / `Z`) & Non-Uniform Scale *(Done after `v1.23.0`)*
- **Goal:** Support left/right mirrored parts and independent `X / Y / Z` shrinkage or clearance scaling.
- **Plan:**
  - Extend `PartTransform` (`crates/slicebear-ui/src/transform.rs`) with `mirror: [bool; 3]` and per-axis `scale_xyz: [f64; 3]` (with lock-uniform toggle in transform inputs).
  - Flip triangle winding `(b <-> c)` automatically whenever an odd number of axes are mirrored so normals, overhang heatmaps, and signed volume stay outward.
  - Add **Mirror X / Y / Z** actions to the Plater transform panel and right-click context menu.
- **Implemented:** `PartTransform` stores `scale_xyz` and `mirror`. Mirror and scale act on local axes before rotation. `transformed_part` flips triangle winding for an odd number of mirrored axes. The Transform panel has X/Y/Z scale fields with **Lock uniform scale**, plus **Mirror X / Y / Z** toggles; the same mirror actions are in the viewport right-click menu. Tests verify axis dimensions with rotation and outward manifold winding for odd and even mirror counts.
- **Done when:** Mirrored parts keep outward normals (`inverted_components == 0`) and scaled XY dimensions match printed contours.

### 1.4 XY Hole, XY Contour & Elephant-Foot Compensation *(Done after `v1.23.0`)*
- **Goal:** Make bolt holes, bearing press-fits, and first-layer bases dimensionally accurate right off the bed.
- **Plan:**
  - Add `xy_hole_compensation_mm`, `xy_contour_compensation_mm`, and `elephant_foot_compensation_mm` (`[print]` schema in `config.rs`, CLI flags, and **Print Settings** UI).
  - Apply 2D polygon offsets cleanly per outer ring vs. inner hole in `planner.rs` (Layer 0 only for elephant-foot inset, clamped safely so thin features never collapse).
- **Implemented:** `PrintConfig` defines `xy_hole_compensation_mm` and `xy_contour_compensation_mm` in `-1 .. 1` mm and validates `elephant_foot_compensation_mm` in `0 .. 1` mm. `geom::offset_outer_and_holes` offsets outer contours and holes independently and keeps the original shape when an offset would erase it. The planner applies XY compensation to all layers and elephant-foot compensation to the first printed layer only. Values are wired through `Overrides`, the CLI flags `--xy-hole-compensation`, `--xy-contour-compensation` and `--elephant-foot-compensation`, the **Print Settings** sliders, and profile saving.
- **Done when:** Unit tests verify hole rings expand/shrink independently of outer contours and Layer 0 elephant-foot inset skips Layer 1+.

### 1.5 Export Repaired STL / 3MF *(Done after `v1.23.0`)*
- **Goal:** Let users save auto-repaired or split meshes permanently back to disk.
- **Plan:** Add deterministic binary STL writer (and optional 3MF export) in `mesh.rs` + **Export STL...** in the **Models** context menu and CLI `slicebear repair <in> -o <out>`.
- **Implemented:** `Mesh::binary_stl` and `Mesh::write_binary_stl` write a deterministic binary STL with a fixed header, preserved triangle order, winding-based normals and little-endian f32 values. **Export STL...** is in the Models list context menu and the part right-click menu and writes the repaired or split part through the shared export prompt. The CLI adds `slicebear repair <in> -o <out>`; it loads STL, OBJ or 3MF, runs repair, prints the summary, and writes binary STL. Optional 3MF export is left for later.
- **Done when:** Exporting and re-loading a repaired mesh passes `Mesh::diagnose().is_manifold() == true`.

---

## Milestone 2 (`v1.24.0`) — Layer Control, Modifiers & Print Inspection

**Goal:** Unlock mid-print hardware insertions/color swaps, surgical per-move inspection, and multi-regime slicing on one build plate.

### 2.1 Pause & Manual Filament Color Change at Layer (`PAUSE` / `M600`)
- **Goal:** Insert captive nuts, bearings, magnets, or two-tone color swaps cleanly on single-extruder Klipper and Marlin printers.
- **Plan:**
  - Store layer-indexed markers (`Pause`, `FilamentChange`) in Plater state and CLI `--pause-at <layer>` / `--color-change-at <layer>`.
  - Render markers on the **Layers** scrub bar and emit firmware-appropriate `PAUSE` (Klipper) or `M600` (Marlin) blocks in `gcode.rs`.
- **Done when:** Audited G-code places pause/swap commands at the exact requested `; LAYER:<n>` boundary with safe park/resume tracking.

### 2.2 Interactive Move Scrubber & Role Time/Mass Breakdown
- **Goal:** Let users inspect exact extrusion order, seams, and bridging inside any layer and spot what consumes print time.
- **Plan:**
  - Add an intra-layer move slider in **Layers** preview (`preview.rs`, `gl_view.rs`) stepping move-by-move with nozzle marker.
  - Track time & filament grams by toolpath role (`outer_wall`, `inner_wall`, `infill`, `solid`, `support`, `travel`) in `gcode::Stats` and display a breakdown card in Plater.
  - Add explicit bridge segments to the color legend and measure overhang/bridge sampling cost (`ROADMAP` carry-over).
- **Done when:** Scrubbing inside a layer highlights the active path in real time and role times sum to total estimated print duration.

### 2.3 Height-Range & Per-Object Modifiers
- **Goal:** Vary infill density, perimeter count, or layer height within a Z band (e.g., dense threads/bosses) or per model on a multi-part plate.
- **Plan:** Model `ZRangeModifier` and `ObjectOverride` cleanly in `Overrides`/`PlanSettings` (`slicebear-core`) and add a collapsible Modifiers drawer per selected part in `slicebear-ui`.
- **Done when:** A plate with two objects or a height-range band emits distinct wall/infill counts in the matching layers/objects deterministically.

### 2.4 Overlapping-Shell Union & Polymer/Temperature Guards
- **Goal:** Handle unmerged kitbash STLs cleanly and catch unsafe polymer-vs-temperature mismatches before printing.
- **Plan:**
  - Slice or boolean-union overlapping closed shells (`FillRule::NonZero` / per-component union in `geom.rs`) instead of XOR-hollowing intersections under `EvenOdd`.
  - Add profile/pre-slice warning when a material's `polymer` conflicts with `nozzle_temp_c` or `bed_temp_c` (e.g., ABS/ASA at 210 °C).
- **Done when:** Overlapping test cubes produce a single solid silhouette on intersection and mismatched polymer temperatures surface an explicit warning.

---

## Milestone 3 (`v1.25.0`) — Advanced Plater & Surface Features

**Goal:** Deliver pro-grade model splitting, seam art direction, portable project files, and textured surface finishes.

### 3.1 Planar Cut / Slice-in-Half Tool
- **Goal:** Split oversized models along a Z or arbitrary plane inside the Plater to fit build envelopes or print flat without supports.
- **Plan:** Clip triangle soups against plane `n · p = d`, generate closed cross-section boundary loops, cap both halves via `mesh_repair` ear-clipping, and optionally subtract/add cylindrical alignment dowel sockets.
- **Done when:** Cutting any manifold mesh produces two watertight manifold `LoadedModel` halves cleanly seated at `z = 0`.

### 3.2 Paintable Seam Enforcer / Blocker Brush
- **Goal:** Let users paint where Z-seams should align or avoid visible curved surfaces.
- **Plan:** Add `PaintKind::SeamPrefer` and `PaintKind::SeamBlock` in `paint.rs`, reuse the GPU/CPU triangle brush in `app.rs`, and weight candidate seam vertices in `planner.rs`.
- **Done when:** Painted seam zones visibly steer seam markers in Layers view away from blocked faces.

### 3.3 3MF Project Workspace Save / Load
- **Goal:** Save and reopen complete SliceBear plates with transforms, paint masks, active machine/material/spool IDs, and Print Settings overrides.
- **Plan:** Extend `mesh.rs` 3MF ZIP writer/reader with a namespaced `Metadata/slicebear_project.toml` payload while remaining valid standard 3MF geometry for external viewers.
- **Done when:** Saving a multi-part painted plate as `.3mf` and reopening restores exact positions, paint labels, and spool/machine selections.

### 3.4 Viewport Measurement Caliper
- **Goal:** Measure bore diameters, slot widths, and part clearances directly in the 3D viewport before slicing.
- **Plan:** Add a `Measure` tool (`T` or toolbar toggle) using `ray_hits_triangle` snapping to nearest vertex/edge/face pair with a live HUD readout in mm (`dx`, `dy`, `dz`, distance).
- **Done when:** Clicking two cube corners 20 mm apart displays `20.00 mm` accurately under orbit/zoom.

### 3.5 Fuzzy Skin, Gradual Infill & Overhang Speed Curves
- **Goal:** Hide layer lines on functional housings and improve steep overhang quality.
- **Plan:** Add sinusoidal/deterministic outer-wall point modulation (`fuzzy_skin_thickness_mm`, `fuzzy_skin_point_dist_mm`), angle-bucketed overhang feedrate scaling, support XY gap tuning, and bridge flow ratio.
- **Done when:** Fuzzy skin paths remain deterministic per seed/coordinates and pass G-code envelope checks.

---

## Milestone 4 — Ecosystem & BenchBear Deep Integration

**Goal:** Close the loop between slicing, printing, filament inventory, and BOM part tracking.

### 4.1 Automatic Print Job Logging on Send
- **Goal:** Record prints and deduct used filament automatically when sending to Klipper/OctoPrint.
- **Plan:** Add an opt-in **"Log print job to BenchBear"** toggle beside **Send to Printer** that calls `POST /api/printing/jobs` with filename, estimated grams/minutes, machine ID, and active spool ID.
- **Done when:** Sending a slice creates a linked job row in BenchBear without blocking offline printing when BenchBear is down.

### 4.2 Spool Stock Preflight & Completion Sync
- **Goal:** Catch under-spooled prints before starting and keep BenchBear spool balances accurate.
- **Plan:** Surface remaining-gram preflight warnings before dispatch and optionally mark logged BenchBear jobs `done` (triggering one-time filament deduction) when Moonraker/OctoPrint reports completion.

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
