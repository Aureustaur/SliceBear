<div align="center">
  <a id="readme-top"></a>
  <h1>
    <img src="assets/slicebear-logo.svg" alt="SliceBear" width="440" />
  </h1>

  **Fast, deterministic, zero-bloat 3D slicing in Rust. Drop, Pick, Print — no account, no AI, no nonsense.**

  [![Version: v2.0.0](https://img.shields.io/badge/Version-v2.0.0-success.svg)](https://github.com/Aureustaur/SliceBear/releases)
  [![License: MIT](https://img.shields.io/badge/License-MIT-blue.svg)](#license--acknowledgements)
  [![Platform: Linux | Windows](https://img.shields.io/badge/Platform-Linux_%7C_Windows-orange.svg)](#build-from-source)
  [![Stack: Rust | i_overlay](https://img.shields.io/badge/Stack-Rust_%7C_i__overlay-red.svg)](#architecture)
  [![Local: No AI | No Telemetry](https://img.shields.io/badge/Local-No_AI_%7C_No_Telemetry-success.svg)](#why-slicebear)

  [**Releases**](https://github.com/Aureustaur/SliceBear/releases) · [**Report Bug**](https://github.com/Aureustaur/SliceBear/issues) · [**Request Feature**](https://github.com/Aureustaur/SliceBear/issues) · [**Security**](SECURITY.md)

  ---

  [Highlights](#highlights) · [Why SliceBear](#why-slicebear) · [Ecosystem](#bear-built-ecosystem) · [Architecture](#architecture) · [Profiles & Materials](#example-profiles--materials) · [Your Printer](#bring-your-own-printer) · [Desktop UI](#native-desktop-ui) · [Build](#build-from-source) · [CLI](#command-line) · [Roadmap](#roadmap) · [FAQ](#faq) · [License](#license--acknowledgements)
</div>

---

SliceBear (`v2.0.0`) is a fast, deterministic 3D slicer written in Rust for **any printer you can describe in TOML** — delta, Cartesian, or CoreXY; Klipper or Marlin. Every kinematic limit, thermal curve, retraction setting, and start/end G-code macro lives in a machine profile rather than a buried UI dialog, so adding a printer is a new file, not a new build. Three fleet profiles ship as worked examples (**Bearpole**, **3DLS**, and **Creality K1**), alongside generic starter templates in [`examples/`](examples/).

Everything runs locally with no account, no cloud slicer, no shipped AI/ML runtime, and no telemetry. The pure-Rust `slicebear-core` engine powers both the headless `slicebear` CLI and the native `slicebear-ui` desktop app from one shared slicing and safety-audit pipeline. See [`CHANGELOG.md`](CHANGELOG.md) for full release history, [`docs/PRINTERS.md`](docs/PRINTERS.md) for the profile schema, [`docs/BEST_PRACTICES.md`](docs/BEST_PRACTICES.md) for Printer × Material baselines, and [`docs/SPEC.md`](docs/SPEC.md) for the underlying design.

---

## Highlights

### Slicing Engine & Geometry
* **Fast, deterministic slicing:** Z-interval triangle bucketing with fixed or surface-slope adaptive layer heights; identical inputs always produce byte-for-byte reproducible G-code.
* **Smart infill & perimeter planning:** Per-island `auto` infill solver (`rectilinear`, `grid`, `cross-hatch`, `gyroid`, `adaptive-cubic`, `lightning`), sharp-corner seam hiding, experimental scarf seams, per-role extrusion widths, ironing, and sequential printing.
* **Dimensional & surface control:** XY hole/contour, elephant-foot, and linear XY shrinkage compensation, plus deterministic fuzzy skin, gradual infill, and bridge flow ratio.
* **Mesh health built in:** Native 5-pass 3D mesh auto-repair (vertex welding, degenerate/duplicate removal, consistent winding, hole filling, outward shell orientation) and non-zero union for overlapping closed shells.

### Supports, Adhesion & Enclosure
* **Tree & snug supports:** Organic tree supports (flared bed feet, 1-wall tips) and snug column supports with `build_plate_only` filtering and material-tuned contact interfaces.
* **Direct painting:** Paintable support enforcers/blockers and seam enforcers/blockers in model space.
* **Adhesion & enclosure control:** Full and mouse-ear brims, full-height draft shields, auxiliary and exhaust fans (`M106 P{index}`), active/passive chamber temperature (`M141`/`M191`), and `G4` bed heat-soak dwell.

### Universal Modded-Printer Platform & Physics
* **Firmware-first discovery:** Import bounds, delta tower endstops, probe type, enclosure fans/heater, and `START_PRINT`/`PRINT_START` macros from Moonraker, Klipper `printer.cfg` (including `#*# SAVE_CONFIG` and `lis2dw`/`adxl345`/`mpu9250` accelerometers), or Marlin `M503`.
* **Safety & drift checks:** Klipper preflight warnings (`max_temp` margins, double `BED_MESH_CALIBRATE`) and live profile drift checking against the printer.
* **Optional `[traits.*]` physics solvers:** Built-in **Mod Hardware Catalog** (hotend & extruder presets) with partial saves, shaper-type acceleration weighting (`zv`, `mzv`, `ei`, `2hump_ei`, `3hump_ei`), VFA `avoid_speed_bands` dodging, and 36-sector directional duct cooling.

### Calibration & Tuning Suite
* **1-Print Master Calibration Plate:** Compact multi-zone plate (`<= 104×80 mm`) supporting **New Spool** (locked temp) and **Cold-Start** (staged 5-zone Temp & Bridge tower) modes with unified multi-result write-back and spool sync.
* **Standalone calibration generators:** Temp, Pressure/Linear Advance, Max Flow, Flow Ratio Tiles, Dimensional & Holes Coupon, First-Layer Squish, VFA Speed Sweep, and Hardware Fingerprint — all with enclosure-aware headers.
* **Tuning visibility:** Collapsible **Effective Tuning Inspector** (*Why these values?*) and per-`(machine × material)` **Tuning Scorecard** with one-click test launches.

### Native Desktop UI (`slicebear-ui`)
* **GPU-accelerated 3D viewport:** OpenGL rendering with pre-slice overhang heatmap (`H`), circular 6-axis orientation gizmo, measurement caliper (`T`), and interactive Move/Rotate/Scale gizmos.
* **Complete part preparation:** Split-to-objects, mirror X/Y/Z and non-uniform scale, planar cut with optional blind dowel sockets, binary STL export, and full `.3mf` project workspace save/load.
* **Deep toolpath inspection:** 3D stack and flat 2D layer views, intra-layer move scrubber with live nozzle marker, role time/mass/cost breakdown, layer pause/color-change markers, and Curvature / Thermal Load preview maps.

### Local Dispatch & Ecosystem
* **Opt-in printer dispatch:** Local-folder export, Moonraker, and OctoPrint upload/wake/start; API keys are read from environment variables only.
* **Spools & BenchBear sync:** Per-machine spool calibration in `filament.toml`, two-way **BenchBear** (`v1.9.0+`) sync, low-spool preflight warnings, print-job logging, and optional completion sync.

<div align="right"><a href="#readme-top">↑ Back to top</a></div>

---

## Screenshots

| Plater & 3D Toolpath Preview | Print Settings |
| :---: | :---: |
| ![Plater sliced preview](docs/screenshots/plater-sliced.png) | ![Print settings](docs/screenshots/print-settings.png) |

| Printers & 36-Sector Duct Map | Calibrate Tab |
| :---: | :---: |
| ![Printers and duct map](docs/screenshots/printers-duct.png) | ![Calibrate tab](docs/screenshots/calibrate.png) |

| Setup & Tune Guide | About & Opt-In GitHub Updater |
| :---: | :---: |
| ![Setup and Tune guide](docs/screenshots/setup-tune.png) | ![About tab](docs/screenshots/about.png) |

---

## Bear Built Ecosystem

SliceBear sits alongside the Bear Built suite of local-first creative and hardware desktop tools, each maintained as an independent repository:

| Application | Focus | Repository |
| :--- | :--- | :--- |
| **SliceBear** | Deterministic Rust 3D slicer: TOML machine profiles, Klipper/Marlin G-code, delta, Cartesian, and CoreXY envelopes | **This repository** |
| **[ImageBear](https://github.com/Aureustaur/ImageBear)** | Raster and vector image editing, text, layer styles, and animation (`editor-core`) | `Aureustaur/ImageBear` |
| **[InkBear](https://github.com/Aureustaur/InkBear)** | Layer-based painting and illustration studio built on `editor-core` | `Aureustaur/InkBear` |
| **[CutBear](https://github.com/Aureustaur/CutBear)** | Sign-vinyl cutting, nesting, preflight, and HP-GL / GP-GL / DMPL plotter output | `Aureustaur/CutBear` |
| **[BenchBear](https://github.com/Aureustaur/BenchBear)** | Hardware project wiki, parts inventory, BOMs, driverless thermal barcode labels, and the **3D Printing Bench** with two-way filament spool sync | `Aureustaur/BenchBear` |
| **[Kodiak](https://github.com/Aureustaur/Kodiak)** | Local-first desktop coding orchestrator with grant matrix and hard deny-list | `Aureustaur/Kodiak` |
| **[SyncBear](https://github.com/Aureustaur/SyncBear)** | Strictly RAM-capped multi-provider and local/NAS file sync engine | `Aureustaur/SyncBear` |

---

## Why SliceBear?

General-purpose 3D slicers accumulate hundreds of overlapping checkboxes to loosely accommodate every printer ever made. SliceBear takes the opposite approach:

> **Core Philosophy:** "Drop, Pick, Print" — hardware-reconciled TOML profiles + pure-Rust 2D polygon planning + fail-closed envelope & feedrate auditing.

* **Local and deterministic:** Identical inputs, configs, and presets produce byte-for-byte reproducible G-code with zero accounts and zero telemetry. Slicing itself never touches the network; dispatch and BenchBear sync are opt-in.
* **Hardware-reconciled TOML truth:** [`configs/bearpole.toml`](configs/bearpole.toml), [`configs/3dls.toml`](configs/3dls.toml), [`configs/k1.toml`](configs/k1.toml), and [`configs/materials.toml`](configs/materials.toml) serve as worked fleet profiles, while [`examples/`](examples/) provides clean templates (`cartesian.toml`, `corexy.toml`, `delta.toml`, `materials.toml`) for any other machine.
* **Fail-closed kinematic & enclosure safety:** Bearpole audits every move and chord midpoint against its Klipper-derived delta cone and maps CPAP output to the ESC spin floor. 3DLS enforces its `12 mm/s` leadscrew Z ceiling, sloped Z-hop, and `0.04 mm` step quantization. Creality K1 adds CoreXY acceleration caps, `load_cell` probing, and multi-fan aux/exhaust enclosure control.
* **Decoupled core/UI architecture:** `slicebear-core` has zero GUI dependencies so headless CLI runs, integration tests, and the native `slicebear-ui` share the exact same slicing and auditing pipeline.

<div align="right"><a href="#readme-top">↑ Back to top</a></div>

---

## Architecture

`slicebear-core` runs a deterministic headless pipeline from TOML validation and mesh repair through optional physics passes and post-emission G-code auditing:

```mermaid
flowchart TD
    Cfg["TOML Configs<br/>(machine .toml + materials.toml;<br/>configs/ examples, examples/ templates)"] --> Core["slicebear-core<br/>(Zero GUI Deps)"]
    Mesh["STL / OBJ / 3MF Mesh<br/>or .3mf Project"] --> Core

    subgraph Pipeline["Headless Slicing & Audit Pipeline"]
        direction TB
        M["1. Import, Auto-Repair & Placement<br/>(5-pass manifold repair, non-zero union, min_z -> 0)"] --> S["2. Z-Bucketed Slicer<br/>(fixed or adaptive layers; sorted plane bucketing)"]
        S --> P["3. Support, Perimeter & Infill Planner<br/>(tree/snug supports, i_overlay insets, auto infill)"]
        P --> Ph["4. Optional [traits.*] Physics Solvers<br/>(shaper accel, VFA dodge, directional cooling)"]
        Ph --> E["5. Machine-Aware G-code Emitter<br/>(flow caps, enclosure/fans, arcs, macros)"]
        E --> A["6. Post-Emit Audit<br/>(delta cone / box bounds & Z/XY feedrates)"]
    end

    Core --> Pipeline
    CLI["slicebear-cli<br/>(slice / calibrate / repair)"] --> Core
    UI["slicebear-ui<br/>(eframe / egui + OpenGL)"] -.-> Core
    Imp["slicebear-import<br/>(Prusa / Orca / Cura / Klipper)"] -.-> Cfg
    A --> D["7. Optional Dispatch & BenchBear<br/>(local folder, Moonraker, OctoPrint)"]
    D --> Out["Audited Klipper / Marlin G-code"]
```

### Workspace Layout

| Path | Purpose |
| :--- | :--- |
| `crates/slicebear-core` | Pure-Rust slicing engine, mesh repair, planar cut, config loader, polygon planner, kinematics guards, calibration suite, physics solvers, and G-code emitter |
| `crates/slicebear-cli` | Thin CLI binary (`slicebear`) exposing `slice`, `calibrate`, and `repair` subcommands |
| `crates/slicebear-ui` | Native desktop application (`slicebear-ui`) modularized across `app/{camera,gizmo,spools,printer_io,calibration,import,settings,setup,wizard}.rs` and `views/{firmware_sync,mod_wizard}.rs` |
| `crates/slicebear-import` | Hardened config importer (`slicebear-import`) for PrusaSlicer, SuperSlicer, OrcaSlicer, Bambu Studio, Cura, Simplify3D, Klipper, and Moonraker sources |
| `configs/` | Worked fleet profiles: `bearpole.toml`, `3dls.toml`, `k1.toml`, and `materials.toml` |
| `examples/` | Generic starter templates: `cartesian.toml`, `corexy.toml`, `delta.toml`, and `materials.toml` |
| `reference/` | **Local only, git-ignored** — ground-truth hardware configs and vendor exports; credentials never belong in TOML or the repository |
| `docs/PRINTERS.md` | Schema reference for machine profiles, bounds, `[seam]`, `[probe]`, `[cooling]`, `[traits]`, presets, materials, and `filament.toml` |
| `docs/BEST_PRACTICES.md` | Printer × Material starting baseline matrix |
| `docs/SPEC.md` | Long-term architecture and design specification |
| `ROADMAP.md` | Shipped milestones and physical hardware validation backlog |
| `tests/` | Bundled `100mm_test_cube.stl` fixture and workspace integration tests |

<details>
<summary><strong>View slicebear-core Module Map (Click to expand)</strong></summary>
<br />

* `config.rs` — Strict `serde`/`toml` deserialization, validation, machine/material overrides, `FlowLimit` clamping, polymer/temp warnings, and macro placeholder checks.
* `mesh.rs` — Binary/ASCII `.stl`, `.obj`, and `.3mf` loading, build-plate centering, deterministic binary STL export, and `.3mf` project workspace save/load.
* `mesh_repair.rs` — Deterministic 5-pass 3D mesh diagnostics and repair with a no-op fast path on clean manifolds.
* `planar_cut.rs` — Watertight plane clipping into two capped halves seated at `z = 0`, with optional matching blind dowel sockets.
* `placement.rs` — 24-candidate auto-orientation scoring, MaxRects Cartesian packing, circle-aware delta ring packing, and merged-mesh handoff.
* `slicer.rs` — Z-interval triangle bucketing (`partition_point` on sorted planes) and deterministic contour assembly.
* `geom.rs` — 2D polygon normalization (including `FillRule::NonZero`), outer/hole compensation offsets, and `i_overlay` perimeter insets.
* `infill.rs` — Horizontal, diagonal, phased scanlines, and marching-squares Gyroid isocontours.
* `planner.rs` — Perimeter ordering, solid skin detection, per-island `auto` infill, sharp-corner seam hiding, per-role widths, overhang/bridge flags, and travel checks.
* `preset.rs` — User-facing intent presets (`draft`, `functional`, `strong`, `fine`) and alias parsing.
* `best_practices.rs` — Printer × Material baseline matrix across `Cartesian`/`CoreXY`/`Delta` × `PLA`/`PETG`/`ABS`/`ASA`/`TPU`/`PA`/`PC`.
* `machine.rs` — Klipper delta cone verification, Cartesian box bounds, chord sampling, Z feedrate caps, and CPAP ESC mapping.
* `arc_fitting.rs` — Polyline-to-G2/G3 fitting with chordal tolerance, radius limits, and line fallback.
* `gcode.rs` — Volumetric `E` math, retraction, arcs, Z-hop, leadscrew quantization, enclosure/multi-fan lifecycle, pause/color-change markers, fuzzy skin, role stats, and post-emit auditing.
* `support.rs`, `roof.rs`, `paint.rs` — Organic tree and snug column supports, `build_plate_only` filtering, contact roofs, and model-space support/seam paint masks.
* `calibration.rs`, `master_cal.rs`, `quick_tune.rs` — Temp, PA/LA, Max Flow, Flow Ratio Tiles, Dimensional Coupon, First-Layer Squish, VFA Speed Sweep, Hardware Fingerprint, Quick Tune, and the **1-Print Master Calibration Plate** with enclosure-aware headers.
* `tuning.rs` — Effective Tuning Inspector provenance resolution and per-`(machine × material)` Tuning Scorecard logic.
* `thumbnail.rs`, `objects.rs` — PNG G-code header thumbnails (`32×32`, `48×48`, `300×300`) and Klipper `EXCLUDE_OBJECT` / Marlin `M486` tags.
* `thermal/volumetric.rs` — Shared bead-area math used by both extrusion volume and flow caps.
* `physics/` — `traits.rs`, `catalog.rs` (built-in hotend/extruder Mod Hardware Catalog), `hotend_model.rs`, `cooling_model.rs`, and `motion_model.rs`.
* `introspect/` — `klipper.rs` (`#*# SAVE_CONFIG`, `lis2dw`/`adxl345`/`mpu9250`, enclosure & macro discovery), `marlin.rs` (`M503`), and `diff.rs` (drift & preflight safety checks).
* `solver/` — `pipeline.rs` orchestrating `dynamic_temp.rs`, `weld_time.rs`, `thermal_reservoir.rs`, `vfa_dodge.rs`, `directional_cooling.rs`, `layer_balance.rs`, `curvature_accel.rs` (shaper-type weighting), `kinematics_guard.rs`, `fingerprint.rs`, and `slope_smooth.rs`.
* `dispatch.rs`, `benchbear.rs`, `updater.rs` — Opt-in local/Moonraker/OctoPrint dispatch & completion polling, BenchBear print-job logging & completion sync, and opt-in GitHub release checker.
* `error.rs` — Typed `Error` variants via `thiserror`.

</details>

<div align="right"><a href="#readme-top">↑ Back to top</a></div>

---

## Example Profiles & Materials

### Example Printer Profiles

The three profiles below are worked fleet examples of the TOML machine format — not requirements. Any other printer joins as its own `.toml` file (see [Bring Your Own Printer](#bring-your-own-printer)). The desktop app shows **Shipped example profile** only while the active file matches the shipped bytes exactly.

| Machine | Profile | Kinematics & Firmware | Extruder, Probe & Cooling | Envelope & Active Features |
| :--- | :--- | :--- | :--- | :--- |
| **Bearpole** (`bearpole`) | [`configs/bearpole.toml`](configs/bearpole.toml) | FLSUN Super Racer Delta · Klipper + Moonraker | BIQU H2 V2S direct-drive (`0.4 mm`, `0.5 mm` retract @ `35 mm/s`) + EBB36 V2 (`lis2dw`) + BTT Eddy + CPAP blower (`12%–40%` ESC, 340° duct arc) | `r = 130.0 mm` (`delta_radius = 151.773 mm`, `arm_length = 315.0 mm`), taper `Z = 298.024..336.999 mm`, `14.1 mm³/s`, `4000 mm/s²`, `0.008 mm` arcs, spiral Z-hop, `[traits.cooling]` + `[traits.motion]` (`2hump_ei` @ `39.6 / 39.2 Hz`) |
| **3DLS** (`3dls`) | [`configs/3dls.toml`](configs/3dls.toml) | Leadscrew Cartesian · Marlin + OctoPrint | Bondtech dual-drive + K1 ceramic hotend (`0.4 mm`, `0.8 mm` retract @ `40 mm/s`) + BLTouch + `70 mm` axial fan (`0%–100%`) | `235.0 × 235.0 × 210.0 mm` box, hard `12.0 mm/s` Z feed cap, `0.04 mm` Z quantization, `22.0 mm³/s`, `1500 mm/s²`, sloped Z-hop |
| **Creality K1** (`k1`) | [`configs/k1.toml`](configs/k1.toml) | Enclosed CoreXY · Rooted Klipper + Moonraker (`:7125`) | K1 Sprite + Ceramic hotend (`0.4 mm`, `0.6 mm` retract @ `40 mm/s`) + `load_cell` probe + radial 5015 + aux (`P2`) & exhaust (`P3`) fans | `220.0 × 220.0 × 250.0 mm` box, `22.0 mm³/s`, `12000 mm/s²` accel, `0.01 mm` arcs, `0.04 mm` Z quantization, sloped Z-hop |

### Example Material Profiles

Defined in [`configs/materials.toml`](configs/materials.toml) with per-machine overrides and machine-specific `[print.materials.*]` tuning:

| Material ID | Nozzle (L1 / Print) | Bed (Base) | Flow Cap | Fan Band (Base) | Key Overrides & Notes |
| :--- | :--- | :--- | :--- | :--- | :--- |
| `pla` | `215 °C` / `210 °C` | `60 °C` (`65 °C` Bearpole) | `22.0 mm³/s` | `35%–100%` | Bearpole: `4%–8%` CPAP (`225 °C` L1); 3DLS: `205 °C`; K1: `220/215 °C`, `50%–100%` part, `70%` aux, `30%` exhaust |
| `pla_plus` | `225 °C` / `220 °C` | `60 °C` | `20.0 mm³/s` | `35%–100%` | Bearpole: `210 °C`, `4%–8%` CPAP, `0.70 mm` retract, `0.50 mm` wipe, `5` fan-off layers |
| `petg` | `245 °C` / `240 °C` | `80 °C` (`85 °C` L1) | `15.0 mm³/s` | `15%–30%` | `0.5 mm` wipe, `1.08×` L1 flow, open `0.80 mm` support interface; Bearpole `0%–4%` CPAP; K1 `250/245 °C`, `16.0 mm³/s` |
| `asa` | `265 °C` / `260 °C` | `95 °C` (`100 °C` fleet) | `16.0 mm³/s` | `0%–20%` | `0.6%` XY shrinkage, `5–6 mm` auto-brim, `0.8 mm` wipe; Bearpole `0%–3%` CPAP; K1 `18.0 mm³/s`, `50 °C` chamber, `80%` end exhaust purge |
| `tpu` | `235 °C` / `230 °C` | `45 °C` | `3.5 mm³/s` | `40%–60%` | `0.2 mm` retract override, `0.05 mm` L1 Z-offset; Bearpole `0%` infill & `0.90 mm` wide beads |

Every material declares its `polymer` (`pla`, `petg`, `abs_asa`, or `tpu`) so the melt model uses the right thermal constants and temperature window. **Bearpole** ships with `[traits.cooling]` and `[traits.motion]` populated from its CPAP duct and EBB36 V2 `lis2dw` measurements; **3DLS** and **Creality K1** leave `[traits]` unset until configured via **Firmware Sync** or the **Mod & Hardware Physics Wizard**.

<details>
<summary><strong>Print Presets &amp; Parameter Resolution Precedence (Click to expand)</strong></summary>
<br />

*The table below shows the generic starting defaults in `preset.rs`. Each machine overrides any subset in `[print.presets.*]` — for example, Bearpole `draft` runs `0.20 mm` with `3` walls and `2.5%` grid, 3DLS `strong` runs `5` walls and `10/10` skin, and K1 `draft` runs `0.24 mm` at up to `300 mm/s`.*

| Preset | Layer Height | Perimeters | Default Infill | Default Pattern |
| :--- | :--- | :--- | :--- | :--- |
| `draft` (`fast`, `fast-draft`) | `0.28 mm` | `2` | `10%` | `rectilinear` |
| `functional` (`standard`) | `0.20 mm` | `3` | `20%` | `rectilinear` |
| `strong` | `0.20 mm` | `4` | `40%` | `grid` |
| `fine` (`fine-detail`, `detail`) | `0.12 mm` | `4` | `20%` | `rectilinear` |

* **Effective volumetric flow:** `min(machine.max_volumetric_flow_mm3_s, material.max_volumetric_flow_mm3_s)` (clamped strictly at slice time).
* **Parameter precedence (highest → lowest):** Explicit CLI / UI overrides → `materials.toml` (temperatures & cooling) → machine `[print.materials.*]` → machine `[print.presets.*]` → generic preset defaults → machine base `[print]`.

</details>

<div align="right"><a href="#readme-top">↑ Back to top</a></div>

---

## Bring Your Own Printer

Adding a printer never requires recompiling. Pick the path that matches what you already have:

1. **Firmware-First Onboarding (Desktop UI):** Open **Printers → New Printer Wizard → Import from Firmware** to discover bed bounds, delta geometry/tower endstops, probe type, enclosure aux/exhaust fans and chamber heater, and `START_PRINT`/`PRINT_START` macro signatures from Moonraker, a pasted `printer.cfg`, or Marlin `M503`.
2. **Import from Another Slicer:** Use `slicebear-import` (CLI or **Printers → Import from another slicer...**) to convert PrusaSlicer, SuperSlicer, OrcaSlicer, Bambu Studio, Cura, Simplify3D, Klipper, or Moonraker configs into validated SliceBear TOML.
3. **Start from a Template:** Copy [`examples/`](examples/) (`cartesian.toml`, `corexy.toml`, `delta.toml`, and `materials.toml`), fill in your measurements, and slice immediately:

```bash
cp -r examples my-printers
mv my-printers/cartesian.toml my-printers/myprinter.toml
$EDITOR my-printers/myprinter.toml   # set [machine].id = "myprinter" and real values

cargo run --release -- slice tests/100mm_test_cube.stl \
  --config-dir my-printers \
  --machine myprinter \
  --material pla \
  -o cube.gcode
```

When `--config-dir` holds one machine profile, `--machine` is optional; `--material` defaults to `pla` when present (or the only material in `materials.toml`). See [`docs/PRINTERS.md`](docs/PRINTERS.md) for the complete schema and delta cone math.

<div align="right"><a href="#readme-top">↑ Back to top</a></div>

---

## Native Desktop UI

```bash
cargo run --release -p slicebear-ui
# or open meshes / saved .3mf projects immediately
cargo run --release -p slicebear-ui -- part.stl other.obj
```

<details>
<summary><strong>Where the app finds profiles (Click to expand)</strong></summary>
<br />

The app checks config directories in this order (skipping folders without a `<id>.toml` containing `[machine]` for steps 2–4):

1. `SLICEBEAR_CONFIG_DIR`, if set (used verbatim).
2. `./configs` in the current working directory.
3. `configs` next to the `slicebear-ui` binary.
4. `$XDG_DATA_HOME/slicebear/configs` (or `~/.local/share/slicebear/configs`).
5. The `configs/` folder of the source tree the binary was built from.

If two folders hold the same profile ID, only the first one is opened. The Plater sidebar displays the active folder next to **Profiles:**.

</details>

### Plater, 3D Viewport & Part Prep
* **OpenGL 3D viewport:** Drag-and-drop STL, OBJ, or 3MF files; orbit/pan/zoom with smooth camera easing; snap views with the circular 6-axis orientation gizmo; toggle the pre-slice overhang heatmap (`H`) or snapping measurement caliper (`T`).
* **Interactive editing:** Move/Rotate/Scale gizmos, per-axis scale with uniform lock, **Mirror X/Y/Z**, **Split to objects**, **Planar cut...** (X/Y/Z midplanes, custom normal, optional 1–4 blind dowel sockets), **Export STL...**, and one-step Undo/Redo.
* **Health & painting:** Per-model mesh health badges (**OK**, **Repaired**, or **! Mesh**) with **Repair mesh** and **Auto-repair meshes** toggles; **Support**, **Blocker**, **Seam enforcer**, **Seam blocker**, and **Erase** paint brushes; compact inline **`Tree` / `Snug`** and **`Plate only`** controls beside **Supports**.
* **Modifiers & projects:** Per-object perimeter/infill overrides and plate-wide height-range bands; **Save project...** writes a valid standard `.3mf` containing all plates, transforms, paint, markers, modifiers, and overrides so reopening restores the workspace without repacking.
* **Streamlined footer:** **Slice** stages output in a temporary directory and shows time, mass, and cost; once sliced, the footer offers **Slice again**, **Send and print immediately**, **Save to Drive**, and **Send to Printer**.

### Layers & Toolpath Inspection
* **3D stack & flat 2D views:** Switch between an orbited 3D stack and a flat single-layer view with a role legend (including **Bridge infill**), travel toggle, seam dots, and **Curvature** / **Thermal Load** physics maps.
* **Move scrubber & role breakdown:** Step move-by-move with a highlighted path and nozzle marker; inspect exact percentage, duration, and grams per role (**outer wall**, **inner wall**, **infill**, **solid**, **support**, **travel**) in **Last slice**.
* **Mid-print markers:** Add **Pause here** and **Color change here** ticks directly on both layer scrub bars, emitting safe park/resume `PAUSE`, `M0`, or `M600` blocks.

### Settings, Tuning & Hardware Physics
* **Searchable profile editing:** **Print Settings**, **Filaments**, **Spools**, and **Printers** show common rows first with **Advanced** disclosure, search filtering, **Reset**, `.bak` backups, and material-scoped `[print.materials.<id>]` saves.
* **Custom G-code & enclosure:** Edit build volume, filament diameter, Start/End/Pause/Filament-change G-code templates, fuzzy skin, gradual infill, bridge flow, mouse-ear brims, draft shield, and aux/exhaust/chamber controls.
* **Effective Tuning Inspector & Scorecard:** Inspect every resolved parameter and its source layer (*Why these values?*, with unsaved-edit alerts) and launch missing tests from the per-`(machine × material)` **Tuning Scorecard**.
* **Calibration & Setup & Tune:** Guided **Printers → Setup & tune...** workflow, the **1-Print Master Calibration Plate**, and standalone generators with profile and active-spool write-back.
* **Firmware Sync & Mod Wizard:** Sync `#*# SAVE_CONFIG` input shapers and accelerometers, review Klipper preflight safety checks, pick presets from the **Mod Hardware Catalog**, edit VFA `avoid_speed_bands` and the 36-sector duct map, and save cleanly with **Save Duct & Cooling Only**, **Save Motion & Shaper Only**, or **Save Hotend & Extruder Only**.

### Spools & BenchBear Integration
* **Per-machine spool tuning:** Store spool stock and `[spools.machines.<machine_id>]` calibration overrides in `filament.toml`, surfaced in the Plater sidebar and updated by Quick Tune / Calibrate write-back.
* **Two-way BenchBear sync:** Manual and automatic sync with **BenchBear** (`v1.9.0+`), plus low-spool preflight warnings before sending (non-blocking).
* **Job logging & completion sync:** Opt-in **Log print job to BenchBear** (`POST /api/printing/jobs`) and **Mark logged jobs done on completion** (polls Moonraker/OctoPrint up to 24 h while SliceBear is open to trigger BenchBear's one-time spool deduction).

<details>
<summary><strong>Keyboard Shortcuts (Click to expand)</strong></summary>
<br />

| Shortcut | Action |
| :--- | :--- |
| `F1` | Open in-app shortcut sheet |
| `Ctrl+O` | Focus mesh path field |
| `Ctrl+Enter` | Slice the plate |
| `Ctrl+Shift+Enter` | Slice and send to printer |
| `Ctrl+Z` / `Ctrl+Y` | Undo / Redo transform or part action |
| `F` / `Z` | Fit whole plate / Fit selected part |
| `0`, `1`, `3`, `4`, `5` | Camera views: Iso, Top, Front, Right, Bottom |
| `H` | Toggle overhang heatmap |
| `T` | Toggle measurement caliper |
| `M` / `R` / `S` | Move / Rotate / Scale gizmo |
| `A` / `Shift+F` | Auto-arrange / Place face on bed |
| `Delete` / `Backspace` | Remove selected model |
| `Left` / `Right` | Previous / Next layer (in Layers view) |
| `Esc` | Dismiss status message or exit active tool |

</details>

> The UI is a presentation layer only. Slicing and all envelope/feedrate auditing live in `slicebear-core`, so the CLI and desktop app produce identical G-code for identical inputs and settings.

<div align="right"><a href="#readme-top">↑ Back to top</a></div>

---

## Build from Source

The core, CLI, and geometry pipeline use pure Rust crates. Optional HTTPS dispatch uses `rustls`. The desktop UI uses `eframe`/`egui` (`glow` + Wayland/X11/OpenGL) and is not required for headless slicing.

### Prerequisites
* **Rust `1.88+`** and Cargo (2021 edition; see [`Cargo.toml`](Cargo.toml)).

### Build & Test

```bash
git clone https://github.com/Aureustaur/SliceBear.git
cd SliceBear
cargo test --locked
cargo build --release --locked
```

Release binaries are written to `target/release/slicebear`, `target/release/slicebear-ui`, and `target/release/slicebear-import`.

### Local Install & Auto-Install

```bash
# Install binaries, desktop entry, and icon to ~/.local/bin (override with SLICEBEAR_INSTALL_DIR)
scripts/install-local.sh

# Optional: watch release builds and keep the local install current automatically
scripts/auto-install.sh enable
scripts/auto-install.sh pause     # pause before unfinished work
scripts/auto-install.sh resume    # rebuild and re-enable
scripts/auto-install.sh status    # inspect state and recent logs
```

### Releases

Pushing a `v*.*.*` tag triggers [`.github/workflows/release.yml`](.github/workflows/release.yml): it tests with `--locked` on stable and Rust `1.88` MSRV, builds Linux `x86_64` and Windows `x86_64` archives, writes `SHA256SUMS.txt`, and publishes a GitHub release using notes from [`CHANGELOG.md`](CHANGELOG.md). On every push, [`scripts/check-release-metadata.sh`](scripts/check-release-metadata.sh) verifies that `Cargo.toml`, `Cargo.lock`, `README.md`, and `CHANGELOG.md` agree on the version.

<div align="right"><a href="#readme-top">↑ Back to top</a></div>

---

## Command Line

Slice an STL, OBJ, or 3MF model directly from the workspace root (or pass `--config-dir`):

```bash
# Slice the bundled 100 mm test cube for Bearpole (Klipper Delta)
cargo run --release -- slice tests/100mm_test_cube.stl \
  --machine bearpole \
  --material pla \
  --preset functional \
  -o out_bearpole.gcode

# Slice for Creality K1 (CoreXY) with snug build-plate-only supports
cargo run --release -- slice tests/100mm_test_cube.stl \
  --machine k1 \
  --material asa \
  --supports --support-style snug --support-build-plate-only \
  --brim-type mouse_ears --draft-shield \
  -o out_k1.gcode

# Slice for a custom machine using the generic templates
cargo run --release -- slice tests/100mm_test_cube.stl \
  --config-dir examples \
  --machine delta \
  -o out_delta.gcode
```

<details>
<summary><strong>Full CLI Options Reference (<code>slicebear slice --help</code>) (Click to expand)</strong></summary>
<br />

| Argument / Flag | Default | Description |
| :--- | :--- | :--- |
| `<MODEL>` | *(required)* | Input mesh: STL (binary or ASCII), OBJ, or 3MF |
| `-o, --output <OUTPUT>` | *(required)* | Output G-code file path |
| `--machine <MACHINE>` | only profile in `--config-dir` | Machine profile ID (`<id>.toml` stem); required when several exist |
| `--material <MATERIAL>` | `pla` (or sole material) | Material ID from `materials.toml` (`pla`, `pla_plus`, `petg`, `asa`, `tpu`, etc.) |
| `--preset <PRESET>` | `functional` | Print preset: `draft`, `functional`, `strong`, or `fine` |
| `--config-dir <CONFIG_DIR>` | `configs` | Directory containing `<machine>.toml` profiles and `materials.toml` |
| `--layer-height <MM>` | *(from preset)* | Override preset layer height in mm |
| `--perimeters <COUNT>` | *(from preset)* | Override perimeter count (`1..=16`) |
| `--infill <PCT>` | *(from preset)* | Override fill density (`0..=100`; `0` = walls and skin only) |
| `--infill-pattern <PATTERN>` | *(from preset)* | `rectilinear`, `grid`, `cross-hatch`, `gyroid`, `adaptive-cubic`, `lightning`, or `auto` |
| `--adaptive` | `false` | Enable surface-slope adaptive layer heights |
| `--overhang-cooling` | `false` | Enable CPAP fan boosts on overhang paths |
| `--supports` | `false` | Generate supports for overhangs |
| `--no-supports` | `false` | Turn supports off even when the profile enables them |
| `--support-style <STYLE>` | *(from profile)* | Support style: `tree` or `snug` |
| `--support-build-plate-only` | `false` | Restrict supports to regions reaching the build plate directly |
| `--xy-hole-compensation <MM>` | *(from profile)* | Shift hole boundaries (`-1..=1` mm); positive enlarges holes |
| `--xy-contour-compensation <MM>` | *(from profile)* | Shift outer contours (`-1..=1` mm); positive enlarges outside |
| `--elephant-foot-compensation <MM>` | *(from profile)* | Inset first-layer outer walls and expand holes (`0..=1` mm) |
| `--skirt-loops <COUNT>` | *(from profile)* | Number of priming skirt loops on Layer 0 (`0` disables) |
| `--brim-type <TYPE>` | *(from profile)* | Brim style: `full` or `mouse_ears` |
| `--mouse-ear-radius <MM>` | *(from profile)* | Mouse-ear tab radius in mm when `--brim-type mouse_ears` is set |
| `--draft-shield` | `false` | Print a single-wall draft shield around the full part height |
| `--heat-soak-min <MIN>` | *(from material)* | Bed heat-soak dwell before printing, in minutes |
| `--shrinkage-xy <PCT>` | *(from material)* | Linear XY cooling shrinkage compensation percentage (e.g. `0.6` for ASA) |
| `--ironing` | `false` | Run a low-flow ironing pass over exposed top solid surfaces |
| `--fuzzy-skin-thickness <MM>` | *(from profile)* | Outer-wall fuzzy skin amplitude (`0..=1.5` mm; `0` disables) |
| `--fuzzy-skin-point-dist <MM>` | *(from profile)* | Distance between fuzzy skin points (`0.1..=5` mm) |
| `--fuzzy-skin-seed <SEED>` | *(from profile)* | Seed for the deterministic fuzzy skin pattern |
| `--gradual-infill-steps <COUNT>` | *(from profile)* | Halving bands for sparse infill toward the middle (`0..=8`; `0` disables) |
| `--gradual-infill-step-height <MM>` | *(from profile)* | Height of each gradual infill band (`0.2..=20` mm) |
| `--bridge-flow-ratio <RATIO>` | *(from profile)* | Extrusion multiplier for bridge paths (`0.5..=1.5`) |
| `--sequential` | `false` | Print one object at a time to full height |
| `--wall-ordering <ORDER>` | *(from profile)* | Perimeter sequence: `inner-outer`, `outer-inner`, or `inner-outer-inner` |
| `--perimeter-engine <ENGINE>` | *(from profile)* | `classic` insets or experimental `arachne` variable-width walls |
| `--reverse-on-odd-overhangs` | `false` | Reverse closed outer walls on odd layers across new overhangs |
| `--scarf-seams`, `--scarf` | `false` | Enable experimental scarf seams on closed outer perimeters |
| `--scarf-length <MM>` | *(from profile)* | Scarf ramp length in mm (`1..=30`) |
| `--scarf-steps <COUNT>` | *(from profile)* | Number of Z-ramp steps in a scarf seam (`4..=64`) |
| `--seam-position <POSITION>` | *(from profile)* | Seam placement: `nearest`, `aligned`, or `rear` |
| `--no-repair` | `false` | Skip automatic 3D mesh repair before slicing |
| `--pause-at <LAYER>` | *(none)* | Pause at zero-based `; LAYER:<n>` boundary (repeatable) |
| `--color-change-at <LAYER>` | *(none)* | Manual color change at zero-based `; LAYER:<n>` boundary (repeatable) |
| `--dispatch`, `--upload` | `false` | Send finished G-code through the profile's `[network]` transport |
| `--quiet` | `false` | Suppress post-slice summary output |

</details>

* **Mid-print markers:** `--pause-at` and `--color-change-at` match zero-based `; LAYER:<n>` indices (repeatable, deduplicated, bounds-checked) and emit safe park/resume `PAUSE` (Klipper) or `M0`/`M600` (Marlin) blocks.
* **Automatic mesh repair:** Enabled by default; clean manifolds take a no-op fast path and keep byte-identical G-code. Pass `--no-repair` to slice raw geometry.

### Import a profile from another slicer

```bash
# Preview what would be imported without writing files
slicebear-import inspect ~/Downloads/PrusaSlicer_config_bundle.ini --klipper ~/printer.cfg

# Write validated TOML profiles into a config directory
slicebear-import import ~/Downloads/PrusaSlicer_config_bundle.ini \
  --klipper ~/printer.cfg \
  --config-dir ~/.config/slicebear
```

Vendor infill patterns without a direct match (e.g. `honeycomb`, `hilbertcurve`) map to `auto` so the solver selects per island. The importer never writes API keys — pass them through `<MACHINE>_<PROTOCOL>_KEY` environment variables instead.

### Calibration & Master Plate

`slicebear calibrate <MODE>` supports five modes: `temp`, `pa`, `flow`, `fingerprint`, and `master`. Pass `--result <VALUE>` on single-metric towers to write measured values back to the active profile:

```bash
# Temperature tower with profile write-back
cargo run --release -- calibrate temp \
  --machine bearpole --material pla --preset functional --result 215 \
  -o tower.gcode

# 1-Print Master Calibration Plate (new-spool | cold-start; fin: none | max-flow | vfa)
cargo run --release -- calibrate master \
  --machine k1 --material asa \
  --master-mode new-spool --master-fin vfa \
  -o master_plate.gcode
```

### Repair or export a mesh

```bash
cargo run --release -- repair broken.stl -o repaired.stl
```

`slicebear repair` runs the same deterministic 5-pass repair pipeline as slicing and writes a canonical binary STL. Every slice also embeds `32×32`, `48×48`, and `300×300` PNG thumbnails in the G-code header and reports estimated time, filament mass, and material cost.

<div align="right"><a href="#readme-top">↑ Back to top</a></div>

---

## Roadmap

All core software milestones through **`v2.0.0`** are shipped and test-verified:

| Milestone | Scope | Status |
| :--- | :--- | :--- |
| **Core Slicing & CLI** | TOML configs, Z-bucket slicing, adaptive layers, per-island `auto` infill, delta/leadscrew guards, Klipper/Marlin G-code emitter, `slicebear-import`, opt-in dispatch | **Shipped** |
| **Desktop UI & 3D Viewport** | Native `eframe`/`egui` app, OpenGL renderer, overhang heatmap (`H`), caliper (`T`), 6-axis gizmo, transform gizmos, auto-orientation & plate packing | **Shipped** |
| **Supports & Part Prep** | Organic tree & snug column supports, support/seam painting, 5-pass mesh auto-repair, split-to-objects, planar cut with dowel sockets, `.3mf` projects, move scrubber, layer markers | **Shipped** |
| **Enclosure & Engine Polish** | Multi-fan K1 aux/exhaust & chamber control, mouse-ear brims, draft shield, sharp-corner seam hiding, per-role widths, material-scoped saves, ZIP hardening | **Shipped** |
| **Universal Modded-Printer Platform (`v2.0.0`)** | `#*# SAVE_CONFIG` & accelerometer sync, firmware-first onboarding, shaper-type physics & VFA dodge, Mod Hardware Catalog, 1-Print Master Calibration Plate, Tuning Inspector & Scorecard | **Shipped** |

Ongoing work focuses on physical **Hardware Validation Backlog** prints (support breakaway, sequential clearance, PA/LA write-back, roof bridges, and additional `[traits.*]` measurements). See [`ROADMAP.md`](ROADMAP.md) for the backlog and [`CHANGELOG.md`](CHANGELOG.md) for full release notes.

---

## FAQ

<details>
<summary><strong>Does SliceBear make any network requests or store printer API keys?</strong></summary>
<br />

A plain slice is completely offline: it reads local mesh and TOML files and writes one local G-code file. Dispatch (`--dispatch` / `--upload`), firmware sync, and BenchBear sync run only when you explicitly invoke them. API keys are never stored in TOML — set `BEARPOLE_MOONRAKER_KEY`, `K1_MOONRAKER_KEY`, `3DLS_OCTOPRINT_KEY`, or `<MACHINE>_<PROTOCOL>_KEY` in your environment. An offline BenchBear never blocks a printer send.

</details>

<details>
<summary><strong>Why does Bearpole fail loudly on oversized or tall wide models?</strong></summary>
<br />

Klipper aborts prints mid-job with `"Move out of range"` whenever a delta arm exceeds its endstop geometry — especially above `cone_start_z_mm` (`298.024 mm`), where printable radius tapers toward zero at `max_z_mm` (`336.999 mm`). SliceBear recomputes this cone from `[bounds]` and `[bounds.towers]`, rejects mismatched profiles at load time, and audits every move and chord midpoint before writing G-code.

</details>

<details>
<summary><strong>Can I add a printer without recompiling?</strong></summary>
<br />

Yes. Every printer is a `<id>.toml` file beside `materials.toml` in `--config-dir`. Use **New Printer Wizard → Import from Firmware**, convert an existing slicer profile with `slicebear-import`, or copy a template from [`examples/`](examples/) and follow [`docs/PRINTERS.md`](docs/PRINTERS.md).

</details>

<details>
<summary><strong>How does SliceBear relate to the rest of the Bear Built ecosystem?</strong></summary>
<br />

All seven tools (SliceBear, ImageBear, InkBear, CutBear, BenchBear, Kodiak, and SyncBear) are part of the Bear Built local-first desktop ecosystem authored by Morgan Lowe and Aureus K'Tharr — sharing zero-bloat, offline-first Rust engineering standards as independent repositories.

</details>

---

## Contributing

Bug reports, hardware profile notes, and pull requests are welcome at [github.com/Aureustaur/SliceBear](https://github.com/Aureustaur/SliceBear).

1. Fork the repository and create a feature branch.
2. Keep `crates/slicebear-core` strictly free of GUI dependencies (`eframe`, `egui`) and preserve hardware bounds checks.
3. Run `cargo test --locked`, `cargo clippy --locked --all-targets -- -D warnings`, and `cargo fmt --all --check` before opening a Pull Request against `main`.

## Security and Privacy

SliceBear has no account system, telemetry, cloud backend, or shipped AI/ML runtime. All mesh parsing, polygon planning, and G-code emission happen locally; network access occurs only when dispatch, firmware sync, updater checks, or BenchBear integration are explicitly used.

Report a suspected vulnerability privately through [GitHub Security Advisories](https://github.com/Aureustaur/SliceBear/security/advisories/new). See [`SECURITY.md`](SECURITY.md) for supported versions and triage details.

---

## License & Acknowledgements

Copyright © 2026 **Morgan Lowe** (Aureus K'Tharr). Licensed under the **MIT License** (see [`LICENSE`](LICENSE)).

<details>
<summary><strong>View Full Acknowledgements, AI Collaborators &amp; Open-Source Stack (Click to expand)</strong></summary>
<br />

### Primary Author & Systems Architecture
* **Morgan Lowe** — Creator, systems architecture, hardware profile reconciliation, and engineering direction.
* **Aureus K'Tharr** — Testing, packaging, branding, and systems engineering.

### AI Model Collaborators
*Note: SliceBear itself ships with zero AI, ML inference, or cloud calls. The models below assisted during development and verification only.*

* **Google Gemini Models** — Google Antigravity agentic orchestration, Gemini Pro and Gemini Flash for architectural reasoning, geometry pipeline design, and verification workflows.
* **OpenAI ChatGPT & Codex CLI** — Systems engineering, config reconciliation, refactoring, and core implementation.
* **Anthropic Claude Models** — Deep analytical reasoning, architectural synthesis, and test scaffolding.
* **Proton Lumo** — Privacy-first collaborative peer and debugging partner.
* **Local Ollama Models** — `llama3.2:3b`, `qwen2.5-coder:7b`, and `qwen2.5-coder:14b` running offline on local hardware for code review, test scaffolding, and syntax verification.

### Core Technologies, Languages & Runtimes
* **Rust Ecosystem:** [Rust](https://www.rust-lang.org/) (2021 edition, MSRV `1.88`), [`i_overlay`](https://crates.io/crates/i_overlay), [`stl_io`](https://crates.io/crates/stl_io), `serde`, `toml`, `thiserror`, `clap`, `anyhow`, `ureq`, `zip`, and `quick-xml`; the optional desktop UI uses `eframe` / `egui`.
* **Printer Firmware & Tooling:** Klipper + Moonraker (Bearpole), Rooted Klipper + Moonraker (Creality K1), Marlin + OctoPrint (3DLS).

### Reference Dev Machine ("Frank")
| Component | Specification |
| :--- | :--- |
| **System** | ASUS ProArt PX13 (13-inch laptop) |
| **CPU** | AMD Ryzen AI 9 HX 370 (12 cores / 24 threads, Radeon 890M iGPU) |
| **GPU** | NVIDIA GeForce RTX 4050 Laptop GPU (6 GB VRAM) |
| **Memory** | 32 GB System RAM |
| **Storage** | 2 TB NVMe SSD |
| **Operating System** | CachyOS Linux (Arch-based, KDE Plasma) |

</details>

<div align="center">
  <br />
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="assets/bear-built-logo-dark.png" />
    <source media="(prefers-color-scheme: light)" srcset="assets/bear-built-logo-light.png" />
    <img src="assets/bear-built-logo-dark.png" alt="Bear Built" width="180" />
  </picture>
  <p><strong>Created and Engineered by Aureus K'Tharr</strong></p>
  <p><a href="#readme-top">↑ Back to top</a></p>
</div>
