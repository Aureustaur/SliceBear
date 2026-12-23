# SliceBear — Architecture & Feature Specification

High-performance, deterministic, profile-driven 3D slicing engine and native desktop application (`v2.0.0`).

---

## 1. Project Overview & Core Philosophy

### Purpose

SliceBear is a fast, deterministic, zero-bloat 3D slicer written in Rust. Rather than loosely accommodating hundreds of hardcoded printers behind sprawling menus, every printer is defined by a strict TOML profile that is validated and cross-checked against its declared geometry before G-code is emitted.

Three fleet machines ship as worked examples (**Bearpole**, **3DLS**, and **Creality K1**), and generic templates live in [`../examples/`](../examples/). Any other printer joins as a new TOML file — not a new build (see [PRINTERS.md](PRINTERS.md)).

### Design Philosophy: "Drop, Pick, Print"

* **Minimal friction:** Keep everyday controls front and center; tuck specialized parameters behind searchable **Advanced** sections and opt-in wizards.
* **TOML-driven truth:** Store kinematic bounds, thermal limits, cooling curves, retraction baselines, presets, and firmware hooks in clean, version-controlled TOML files.
* **Local and deterministic:** Zero accounts, zero cloud slicer, zero shipped AI/ML runtime, and zero telemetry. Identical inputs always produce byte-for-byte identical G-code.
* **Fail-closed safety:** Audit every emitted move against the machine's envelope, feedrate caps, and thermal/probe limits before writing G-code.

### Platform Target

* **Platforms:** Native Linux (Wayland/X11/OpenGL) and Windows (`x86_64`).
* **GUI Stack:** `eframe` / `egui` with hardware-accelerated OpenGL (`glow`) for instant startup and responsive toolpath inspection.
* **Decoupled Core:** `slicebear-core` has zero GUI dependencies, powering headless CLI runs, integration tests, and the desktop UI from one pipeline.

---

## 2. Example Hardware Profiles

The three profiles below are worked fleet examples reconciled against real machines. They demonstrate the machine schema — they are not a whitelist.

### Bearpole (Modified FLSUN Super Racer Delta — Klipper)

* **Motion & firmware:** High-speed delta kinematics running Klipper + Moonraker (`r = 130.0 mm`, `delta_radius = 151.773 mm`, `arm_length = 315.0 mm`, conical taper `Z = 298.024..336.999 mm`, `4000 mm/s²` max accel, `0.008 mm` arc fitting, spiral Z-hop).
* **Toolhead & sensors:** BIQU H2 V2S direct-drive (`0.4 mm` nozzle, `14.1 mm³/s` flow cap, `0.5 mm` retract @ `35 mm/s`), BTT EBB36 V2 CAN board with onboard `lis2dw` accelerometer, and BTT Eddy V2/Duo scanner.
* **Cooling & traits:** CPAP turbine blower (`12%–40%` ESC spin band, `650 ms` spin-up lead, `340°` duct arc in `[traits.cooling]`) and measured `[traits.motion]` input-shaper traits (`2hump_ei` @ `39.6 / 39.2 Hz`).
* **Safety & dispatch:** Audits every move and chord midpoint against the Klipper-derived delta cone; opt-in Moonraker upload, wake, and auto-start.

### 3DLS (Leadscrew Cartesian — Marlin)

* **Motion & firmware:** Rigid leadscrew Cartesian frame running Marlin + OctoPrint (`235.0 × 235.0 × 210.0 mm` box, `1500 mm/s²` max accel, sloped Z-hop).
* **Toolhead & cooling:** Bondtech dual-drive with Creality K1 ceramic hotend (`0.4 mm` nozzle, `22.0 mm³/s` flow cap, `0.8 mm` retract @ `40 mm/s`), BLTouch probe, and `70 mm` axial fan (`0%–100%`).
* **Safety guards:** Hard `12.0 mm/s` Z-leadscrew feedrate cap and `0.04 mm` Z step quantization to prevent binding and skipped steps.
* **Dispatch:** Opt-in `local_export`, OctoPrint, or Moonraker HTTP upload (no serial transport).

### Creality K1 (Enclosed CoreXY — Rooted Klipper)

* **Motion & firmware:** Enclosed CoreXY running rooted Klipper + Moonraker on port `7125` (`220.0 × 220.0 × 250.0 mm` box, `12000 mm/s²` max accel, `0.01 mm` arc fitting, `0.04 mm` Z quantization, sloped Z-hop).
* **Toolhead & probe:** Creality K1 Sprite + Ceramic hotend (`0.4 mm` nozzle, `22.0 mm³/s` flow cap, `0.6 mm` retract @ `40 mm/s`) and `load_cell` probe.
* **Enclosure & cooling:** Radial 5015 part fan plus dedicated auxiliary (`P2`) and exhaust (`P3`) fans for PLA cooling and ASA end-of-print chamber purging.

### Fleet Extensibility

Every machine lives in its own `<id>.toml` file. New printers can be onboarded from Moonraker, a pasted `printer.cfg` / Marlin `M503` dump, another slicer's profile via `slicebear-import`, or a template in [`../examples/`](../examples/).

---

## 3. Material Profiles

All base profiles and per-machine overrides live in [`../configs/materials.toml`](../configs/materials.toml). Each material declares its `polymer` (`pla`, `petg`, `abs_asa`, or `tpu`) so the melt model uses the correct thermal constants and flags nozzle/bed temperature mismatches.

| Material | Nozzle (L1 / Print) | Bed (Base) | Flow Cap | Fan Band (Base) | Key Strategy & Fleet Overrides |
| :--- | :--- | :--- | :--- | :--- | :--- |
| **`pla`** | `215 / 210 °C` | `60 °C` (`65 °C` Bearpole) | `22.0 mm³/s` | `35%–100%` | High cooling after layer 3; Bearpole `4%–8%` CPAP (`225 °C` L1); 3DLS `205 °C`; K1 `220/215 °C`, `70%` aux, `30%` exhaust |
| **`pla_plus`** | `225 / 220 °C` | `60 °C` | `20.0 mm³/s` | `35%–100%` | Elevated inter-layer shear strength; Bearpole `210 °C`, `4%–8%` CPAP, `0.70 mm` retract, `0.50 mm` wipe, `5` fan-off layers |
| **`petg`** | `245 / 240 °C` | `80 °C` (`85 °C` L1) | `15.0 mm³/s` | `15%–30%` | `1.0×` retract with `0.5 mm` wipe, `1.08×` L1 flow, open `0.80 mm` support interface, `avoid_crossing_perimeters = true`; Bearpole `0%–4%` CPAP; K1 `250/245 °C`, `16.0 mm³/s` |
| **`asa`** | `265 / 260 °C` | `95 °C` (`100 °C` fleet) | `16.0 mm³/s` | `0%–20%` | `0.6%` XY shrinkage, `5–6 mm` auto-brim, `0.8 mm` wipe; supports `draft_shield`, `mouse_ears` brims, `M141`/`M191` chamber temp, and `G4` heat-soak; K1 `18.0 mm³/s`, `50 °C` chamber, `80%` end exhaust purge |
| **`tpu`** | `235 / 230 °C` | `45 °C` | `3.5 mm³/s` | `40%–60%` | `0.2 mm` retract override, `0.05 mm` L1 Z-offset, `avoid_crossing_perimeters = true`; Bearpole `0%` infill and `0.90 mm` wide beads |

Effective volumetric flow is always clamped at slice time to `min(machine.max_volumetric_flow_mm3_s, material.max_volumetric_flow_mm3_s)`.

---

## 4. User Interface & Desktop Workflow

### Mesh Import, Health & Project Files

* **Async drag-and-drop:** Accepts binary/ASCII STL, OBJ, and 3MF meshes off the render thread with strict finiteness and ZIP entry/byte bounds checks.
* **Native mesh repair:** Runs a deterministic 5-pass auto-repair pass on import and before slicing (with `--no-repair` CLI opt-out and UI toggle). Clean manifolds take a no-op fast path; models display **OK**, **Repaired**, or **! Mesh** badges.
* **Overlapping-shell union:** Normalizes slice contours with `FillRule::NonZero` so overlapping closed shells print as one solid union while opposite-winding holes stay hollow.
* **3MF workspace projects:** **Save project...** writes a valid standard `.3mf` containing `Metadata/slicebear_project.toml` with all plates, transforms, paint masks, layer markers, modifiers, settings, and active machine/material/spool IDs.

### Plater, 3D Viewport & Part Prep

* **Hardware-accelerated viewport:** OpenGL `ModelGlRenderer` with smooth camera easing, a circular 6-axis orientation gizmo, pre-slice overhang heatmap (`H`), and vertex/edge/face-snapping measurement caliper (`T`).
* **Transform & geometry tools:** Interactive Move/Rotate/Scale gizmos, per-axis scale with uniform lock, **Mirror X/Y/Z** (automatic winding flip on odd mirror counts), **Split to objects**, **Planar cut...** (custom plane + 1–4 blind dowel sockets, both halves seated at `z = 0`), deterministic binary **Export STL...**, and Undo/Redo.
* **Painting & quick support controls:** Support, support blocker, seam enforcer, seam blocker, and erase brushes, plus inline **`Tree` / `Snug`** and **`Plate only`** controls beside **Supports**.
* **Modifiers & mid-print markers:** Per-object perimeter/infill overrides, plate-wide Z-range bands, and repeatable **Pause here** / **Color change here** markers rendered on both layer scrub bars.
* **Streamlined footer:** **Slice** stages output in a managed temp folder with elapsed time, filament mass, cost, and low-spool preflight warnings; once sliced, the footer exposes **Slice again**, **Send and print immediately**, **Save to Drive**, and **Send to Printer**.

### Layers & Toolpath Inspection

* **3D stack & flat 2D views:** Color by role (including **Bridge infill**), melt flow rate, cooling fan, **Curvature**, or **Thermal Load**; toggle travels and outer-wall seam dots.
* **Move scrubber & role breakdown:** Step move-by-move with an active path highlight and nozzle marker; inspect exact percentage, time, and grams by role (`outer_wall`, `inner_wall`, `infill`, `solid`, `support`, `travel`) in **Last slice**.

### Settings, Onboarding, Calibration & Ecosystem

* **Searchable profile editing:** **Print Settings**, **Filaments**, **Spools**, and **Printers** show common fields first with **Advanced** disclosure, **Reset**, `.bak` backups, material-scoped `[print.materials.<id>]` saves, and custom Start/End/Pause/Filament-change G-code editors.
* **Firmware-first onboarding & drift guard:** **New Printer Wizard → Import from Firmware** discovers hardware from Moonraker, `printer.cfg` (`#*# SAVE_CONFIG` + `lis2dw`/`adxl345`/`mpu9250` accelerometers), or Marlin `M503`. **Firmware Sync** flags Klipper `max_temp` margins and double `BED_MESH_CALIBRATE`.
* **Mod Hardware Catalog & partial saves:** Built-in hotend and extruder presets, editable VFA `avoid_speed_bands`, 36-sector duct editor, and safe partial writes (**Save Duct & Cooling Only**, **Save Motion & Shaper Only**, **Save Hotend & Extruder Only**).
* **Tuning visibility:** Collapsible **Effective Tuning Inspector** (*Why these values?*) with unsaved-edit alerts and a per-`(machine × material)` **Tuning Scorecard**.
* **Calibration suite:** **1-Print Master Calibration Plate** (`New Spool` and `Cold-Start` modes) plus Temp, PA/LA, Max Flow, Flow Ratio Tiles, Dimensional & Holes Coupon, First-Layer Squish, VFA Speed Sweep, and Hardware Fingerprint — all with enclosure-aware headers and spool write-back.
* **Spools & BenchBear integration:** Per-machine spool tuning (`[spools.machines.<machine_id>]` in `filament.toml`), two-way **BenchBear** (`v1.9.0+`) sync, opt-in print-job logging (`POST /api/printing/jobs`), and optional Moonraker/OctoPrint completion sync.

---

## 5. Smart Automation, Geometry & Physics Engine

### Smart Placement & Plate Packing

* **Auto-orientation:** Evaluates all 24 proper axis-aligned rotations using unsupported drop volume, unsupported area, bed contact, center-of-mass height, and total height.
* **Plate packing:** MaxRects `0°`/`90°` packing for rectangular Cartesian/CoreXY beds and circle-aware radial packing for Delta beds, with deterministic tie-breaking and live overlap detection.

### Per-Island `auto` Infill

`auto` measures every sparse island on every layer (area, effective width `4A/P`, and 2D PCA aspect ratio + angle) deterministically with no ML or randomness:

* **Thin ribs** (`width <= 4.5` bead widths): tilted `Rectilinear` aligned to the rib's principal axis.
* **Elongated arms** (`aspect >= 2.2` or `width <= 8` bead widths): tilted `CrossHatch` (clearance-cut crossings so beads never double up).
* **Large bulk cores** (`area >= 400 mm²` and `aspect < 1.8`): `AdaptiveCubic`, or `Lightning` skeleton on the `draft` preset.
* **Isotropic hubs & everything else:** marching-squares `Gyroid`.

Explicit patterns always win over `auto`. Each layer records its decision in an `; AUTO_INFILL:` comment.

### Adaptive Layer Heights

Evaluates local surface slope (`dZ / dXY`) across mesh triangles: shallow domes drop down to the machine minimum (e.g. `0.08 mm`), vertical walls expand toward the maximum (`0.28–0.32 mm`), and bounded transitions prevent abrupt volumetric spikes. Opt in via `--adaptive` or `[print].adaptive_layer_height = true`.

### Supports & Painting

* **Organic tree supports:** Top-down collision-aware branches with flared `2.5 mm` bed feet, 2-wall trunks, 1-wall tips, bridge exclusion, and material-tuned dense contact interfaces (`support_z_gap_mm`, `support_interface_layers`, `support_interface_spacing_mm`).
* **Snug column supports:** `support_style = "snug"` projects overhang footprints straight down with `build_plate_only` filtering.
* **Painted marks:** Green support enforcers force a tree and enable supports; red blockers remove support below; blue seam enforcers and purple seam blockers steer outer-wall seams (`; SEAM: X Y`).

### Dimensional, Seam & Surface Controls

* **Compensation:** `xy_hole_compensation_mm`, `xy_contour_compensation_mm`, `elephant_foot_compensation_mm` (Layer 0 only), and `shrinkage_xy_pct`.
* **Per-role widths:** Optional `outer_wall_width_mm`, `inner_wall_width_mm`, `infill_width_mm`, and `top_surface_width_mm` for Layer 1+.
* **Seam placement:** Sharp-corner hiding (concave bonus `-8.0`, convex bonus `-3.0`) on `aligned`/`nearest` seams while keeping painted ranks highest and `rear` pure `-y`; experimental scarf seams.
* **Finishes & overhangs:** Deterministic fuzzy skin, gradual infill, ironing, bridge flow ratio, graduated overhang slowdown buckets (`10/25/50/75%`), full/mouse-ear brims, and full-height draft shield.

### Optional `[traits.*]` Physics Solvers

When a machine profile supplies `[traits.*]`, `SolverPipeline` runs deterministic physics passes including dynamic temperature, weld-time flow, thermal reservoir, VFA `avoid_speed_bands` dodging, 36-sector directional duct cooling, layer balancing, shaper-weighted curvature acceleration (`zv`, `mzv`, `ei`, `2hump_ei`, `3hump_ei`), envelope guards, and slope smoothing.

---

## 6. System Architecture & Shipped Status

### Workspace Crates

| Crate | Role |
| :--- | :--- |
| `slicebear-core` | Pure-Rust slicing engine, mesh repair, planar cut, config loader, polygon planner, kinematics guards, calibration suite, physics solvers, introspection, and G-code emitter |
| `slicebear-cli` | Thin `slicebear` binary exposing `slice`, `calibrate`, and `repair` |
| `slicebear-ui` | Native `eframe`/`egui` + OpenGL desktop app communicating with `slicebear-core` via background workers |
| `slicebear-import` | Hardened ZIP/INI/CFG importer for PrusaSlicer, SuperSlicer, OrcaSlicer, Bambu Studio, Cura, Simplify3D, Klipper, and Moonraker |

### Core Processing Pipeline

1. **Import & Auto-Repair:** Load STL/OBJ/3MF (or `.3mf` project), run 5-pass manifold repair, apply transforms, and place on the bed.
2. **Orientation & Packing:** Optional 24-candidate orientation scoring and Cartesian MaxRects or Delta radial packing.
3. **Z-Bucketed Slicing:** Pre-bucket triangles across sorted fixed or adaptive Z planes and normalize contours with `FillRule::NonZero`.
4. **Supports, Perimeters & Infill:** Generate tree/snug supports, `i_overlay` perimeter offsets, sharp-corner/painted seams, solid skins, and infill.
5. **Optional `[traits.*]` Physics Solvers:** Apply melt, cooling, shaper-weighted curvature, and VFA speed-band passes when configured.
6. **Machine-Aware Emission:** Emit Klipper or Marlin G-code with volumetric `E` math, arcs, Z-hop, leadscrew quantization, multi-fan/enclosure lifecycle, layer markers, fuzzy skin, and embedded PNG thumbnails.
7. **Post-Emit Audit:** Verify every move and arc midpoint against delta cone / box bounds and Z/XY feedrate limits before writing output.
8. **Optional Dispatch & BenchBear Sync:** Opt-in local copy, Moonraker, or OctoPrint upload/wake/start, print-job logging, and completion polling.

### Shipped Status (`v2.0.0`)

| Area | Status | Notes |
| :--- | :--- | :--- |
| **Core Slicing, CLI & Importer** | **Shipped** | Fixed & adaptive layers, `auto` infill, Z-bucket slicing, `slicebear-import`, opt-in dispatch |
| **Desktop UI & 3D Viewport** | **Shipped** | OpenGL viewport, overhang heatmap (`H`), caliper (`T`), gizmos, move scrubber, role breakdown |
| **Supports, Prep & Projects** | **Shipped** | Organic tree & snug supports, paint brushes, 5-pass repair, split, planar cut + dowels, `.3mf` projects |
| **Enclosure & Safety** | **Shipped** | K1 aux/exhaust fans, chamber temp & heat-soak, mouse-ear brims, draft shield, material-scoped saves |
| **Modded-Printer Platform (`v2.0.0`)** | **Shipped** | `#*# SAVE_CONFIG` & accel sync, firmware-first wizard, shaper physics, VFA dodge, Mod Catalog, Master Cal Plate, Inspector & Scorecard |
| **Physical Hardware Validation** | **In progress** | Tracked in [../ROADMAP.md](../ROADMAP.md) (support breakaway, sequential clearance, PA/LA write-back, `[traits.*]` measurements) |

See [../CHANGELOG.md](../CHANGELOG.md) for release-by-release history and [../ROADMAP.md](../ROADMAP.md) for the milestone breakdown and hardware validation backlog.
