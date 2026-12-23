<div align="center">
  <a id="readme-top"></a>
  <h1>
    <img src="assets/slicebear-logo.svg" alt="SliceBear" width="440" />
  </h1>

  **Fast, deterministic, zero-bloat 3D slicing in Rust. Drop, Pick, Print — no account, no AI, no nonsense.**

  [![Version: v1.25.0](https://img.shields.io/badge/Version-v1.25.0-success.svg)](https://github.com/Aureustaur/SliceBear/releases)
  [![License: MIT](https://img.shields.io/badge/License-MIT-blue.svg)](#license--acknowledgements)
  [![Platform: Linux | Windows](https://img.shields.io/badge/Platform-Linux_%7C_Windows-orange.svg)](#build-from-source)
  [![Stack: Rust | i_overlay](https://img.shields.io/badge/Stack-Rust_%7C_i__overlay-red.svg)](#architecture)
  [![Local: No AI | No Telemetry](https://img.shields.io/badge/Local-No_AI_%7C_No_Telemetry-success.svg)](#why-slicebear)

  [**Releases**](https://github.com/Aureustaur/SliceBear/releases) · [**Report Bug**](https://github.com/Aureustaur/SliceBear/issues) · [**Request Feature**](https://github.com/Aureustaur/SliceBear/issues) · [**Security**](SECURITY.md)

  ---

  [Why SliceBear](#why-slicebear) · [Bear Built Ecosystem](#bear-built-ecosystem) · [Architecture](#architecture) · [Profiles & Materials](#reference-profiles--materials) · [Your Printer](#bring-your-own-printer) · [Build](#build-from-source) · [CLI](#command-line) · [Roadmap](#roadmap) · [FAQ](#faq) · [Security](#security-and-privacy) · [License](#license--acknowledgements)
</div>

---

SliceBear (`v1.25.0`) is a fast, deterministic 3D slicer written in Rust for **any printer you can describe in TOML**: delta or Cartesian, Klipper or Marlin. Every kinematic limit, thermal curve, retraction setting, and start/end G-code macro lives in a machine profile rather than a buried UI dialogue, so adding a printer is a new file, not a new build. Three fleet profiles ship as worked examples: **Bearpole** (a modified FLSUN Super Racer delta running Klipper), **3DLS** (a leadscrew Cartesian machine running Marlin), and **Creality K1** (a 220×220×250 mm CoreXY running rooted Klipper + Moonraker).

SliceBear is completely local by default: no account, no cloud slicer, no AI/ML inference in the shipped software, and no telemetry. **Phase 1 (Headless Core MVP & CLI)**, **Phase 2 (Adaptive Slicing & Dispatch)** and **Phase 3 (Native Desktop UI & Smart Placement)** are implemented and test-verified. Phase 3 adds `slicebear-ui`, a native `eframe`/`egui` desktop application with drag-and-drop STL/OBJ/3MF import, asynchronous slicing, a layer-by-layer audited toolpath preview, auto-orientation scoring and circular/rectangular plate packing. Phase 4 adds organic tree supports, paint support enforcers and blockers, material-tuned contact gaps and dense support interfaces; its core is implemented, with physical print validation still in progress. Recent work adds G-code thumbnails, calibration towers with profile write-back, a re-launchable Printer Setup Wizard with Bed-Slinger / CoreXY / Delta starter profiles, nearest-neighbor toolpath optimization, 1-wall organic tree supports, estimated time, mass and cost, and sequential printing. The Stage 9-12 work adds firmware drift checking, the optional `[traits.*]` hardware schema, the physics solvers and the analytics preview maps. v1.13.0 adds a desktop usability and accessibility pass: a readable light theme, basic and advanced settings with search, an in-app shortcut sheet, and profile writes that cannot overwrite a file silently. v1.14.0 adds the per-island `auto` infill solver: each sparse island is measured on every layer, and its fill is chosen and oriented from its own shape (tilted rectilinear for ribs, tilted cross-hatch for arms, gyroid for hubs, adaptive cubic for bulk cores, or lightning on the draft preset). The run is deterministic and each layer records its choice in an `; AUTO_INFILL:` comment. v1.15.0 ships the importer in every archive and in the local install, adds **Printers → Import from another slicer...** to the desktop app with the importer's notes on screen, and makes the melt model take the polymer from the material (`polymer` in `materials.toml`) instead of always assuming PLA. v1.16.0 keeps the fan band of an imported profile, adds a polymer picker to the filament editor, and finds bridge paths so the bridge fan reaches the G-code. v1.21.0–v1.22.0 add Printer × Material starting best practices ([docs/BEST_PRACTICES.md](docs/BEST_PRACTICES.md)), a hardware-accelerated OpenGL 3D viewport with an overhang heatmap (`H`), circular 6-axis 3D orientation gizmo, and right-click part menu, a streamlined **Slice → Save to Drive / Send to Printer** footer, and per-machine filament spool calibration (`filament.toml`) with two-way BenchBear sync. v1.23.0 adds native 3D mesh diagnostics and automatic repair: vertex welding, degenerate and duplicate triangle removal, consistent winding, boundary hole filling, and outward shell orientation, with `--no-repair` on the CLI, mesh health badges and a **Repair mesh** action in the desktop app, and **Auto-repair meshes** toggles. v1.24.0 adds split-to-objects, mirror and per-axis scale, XY hole/contour and elephant-foot compensation, binary STL export and `slicebear repair`, layer pause and color-change markers, the move scrubber with role time/mass breakdown, height-range and per-object modifiers, overlapping-shell union with polymer/temperature warnings, planar cut with dowel sockets, seam enforcer/blocker paint, 3MF project save/load, the viewport caliper (`T`), fuzzy skin, gradual infill, bridge flow ratio, editable build volume/filament diameter/custom G-code, BenchBear print-job logging, spool stock preflight warnings, and optional completion sync to BenchBear. v1.25.0 adds a **Creality K1** profile (`load_cell` probe support), fleet-wide **ASA** print and material profiles across Bearpole, 3DLS, and K1, reconciled Bearpole CPAP/motion/extruder profiles, a **Save Duct & Cooling Only** option in the Mod Wizard with safe seeding, and fixes for CPAP fan double-scaling, fan PWM-vs-percentage comparisons, and cooling-only solver trait gating. See the [Goals and Features Specification](docs/SPEC.md) and [Agent Build Instructions](INSTRUCTIONS.md) for the full design.

## Screenshots

| Plater & 3D Toolpath Preview | Print Settings |
| :---: | :---: |
| ![Plater sliced preview](docs/screenshots/plater-sliced.png) | ![Print settings](docs/screenshots/print-settings.png) |

| Printers & 36-Sector Duct Map | Calibrate Tab |
| :---: | :---: |
| ![Printers and duct map](docs/screenshots/printers-duct.png) | ![Calibrate tab](docs/screenshots/calibrate.png) |

| Setup & Tune Guide |
| :---: |
| ![Setup and Tune guide](docs/screenshots/setup-tune.png) |

| About & Opt-In GitHub Updater |
| :---: |
| ![About tab](docs/screenshots/about.png) |

## Bear Built Ecosystem

SliceBear sits alongside the Bear Built suite of local-first creative and hardware desktop tools, each maintained as an independent repository:

| Application | Focus | Repository |
| :--- | :--- | :--- |
| **SliceBear** | Deterministic Rust 3D slicer: TOML machine profiles, Klipper/Marlin G-code, delta and Cartesian envelopes | **This repository** |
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

* **Local and deterministic:** Identical inputs, configs, and presets produce byte-for-byte reproducible G-code with zero accounts and zero telemetry. Slicing itself never touches the network; dispatch to a printer or watched folder is opt-in.
* **Hardware-reconciled TOML truth:** `configs/bearpole.toml`, `configs/3dls.toml`, and `configs/materials.toml` are cross-checked directly against the real Klipper, Moonraker, and PrusaSlicer reference configurations in `reference/`, and `examples/` ships generic profiles that any other printer can start from.
* **Fail-closed kinematic safety guards:** Bearpole checks every move — including sampled arc and chord midpoints — against the Klipper-derived cylindrical/conical delta envelope and maps CPAP cooling to the ESC spin floor. 3DLS hard-caps Z feedrates to the `12 mm/s` leadscrew ceiling, uses a sloped hop, and snaps every Z position to the `0.04 mm` leadscrew step.
* **Decoupled core/UI architecture:** `slicebear-core` has zero GUI dependencies so headless CLI runs, integration tests, and the native `slicebear-ui` share the exact same slicing and auditing pipeline.

---

## Architecture

`slicebear-core` runs a deterministic headless pipeline from TOML validation and mesh placement through post-emission G-code auditing:

```mermaid
flowchart TD
    Cfg["TOML Configs<br/>(one .toml per machine + materials.toml;<br/>examples in configs/, templates in examples/)"] --> Core["slicebear-core<br/>(Zero GUI Deps)"]
    Stl["STL / OBJ / 3MF Mesh"] --> Core

    subgraph Pipeline["Headless Slicing & Audit Pipeline"]
        direction TB
        M["1. Mesh Import & Placement<br/>(stl_io, center on plate, min_z -> 0.0)"] --> S["2. Z Slicer<br/>(fixed or surface-slope adaptive; triangle-plane intersection -> closed contours)"]
        S --> P["3. Perimeter & Infill Planner<br/>(i_overlay insets, solid skin, rectilinear / grid / Gyroid / cubic / Lightning fill)"]
        P --> E["4. Machine-Aware G-code Emitter<br/>(Flow cap min(machine, material), CPAP curve, macros)"]
        E --> A["5. Post-Emit Audit<br/>(Verify delta cone / box bounds & Z/XY feedrates)"]
    end

    Core --> Pipeline
    CLI["slicebear-cli (Implemented)<br/>(slicebear slice ...)"] --> Core
    UI["slicebear-ui (Implemented)<br/>(eframe / egui desktop)"] -.-> Core
    A --> D["6. Optional Dispatch<br/>(local folder, Moonraker, or OctoPrint)"]
    D --> Out["Audited Klipper / Marlin G-code"]
```

### Workspace Layout

| Path | Purpose |
| :--- | :--- |
| `crates/slicebear-core` | Pure-Rust slicing engine, config loader, polygon planner, kinematics guards, G-code emitter, and test suite |
| `crates/slicebear-cli` | Thin CLI binary (`slicebear`) exposing `slicebear slice` with preset and override flags |
| `crates/slicebear-ui` | Native desktop application (`slicebear-ui`) with drag-and-drop import, auto-orientation, plate packing and toolpath preview |
| `crates/slicebear-import` | Config importer (`slicebear-import`) for PrusaSlicer, Orca, Cura, Simplify3D, Klipper and Moonraker sources; writes validated SliceBear TOML. A workspace member, built and tested by CI, and shipped in the release archives |
| `configs/` | Hardware-tuned example profiles (`bearpole.toml`, `3dls.toml`, `materials.toml`) taken from the two machines this project was built on |
| `examples/` | Generic Cartesian and delta profiles (either Marlin or Klipper) plus a starter material library — copy and adapt for your own printer |
| `reference/` | **Local only, git-ignored** — ground-truth hardware configs and vendor exports (`printer_updated-v2.cfg`, `moonraker_updated-v2.conf`, `PrusaSlicer_config_bundle_wake-v2.ini`). Credentials never belong in TOML or in the repository; `configs/` is the distilled, shareable copy. |
| `docs/PRINTERS.md` | Schema reference for writing your own machine profile: bounds, delta cone math, `[seam]`, `[probe]`, `[traits]`, presets, materials |
| `docs/SPEC.md` | Long-term architecture, smart automation design, and 4-phase roadmap |
| `tests/` | Bundled `100mm_test_cube.stl` fixture and workspace integration tests |

<details>
<summary><strong>View slicebear-core Module Map (Click to expand)</strong></summary>
<br />

* `config.rs` — Strict `serde`/`toml` deserialization, validation, machine-specific material overrides, `FlowLimit` clamping, and start/end template key checks.
* `mesh.rs` — Binary and ASCII `.stl` loading via `stl_io`, Wavefront `.obj` parsing, 3MF build-item/transform extraction, build-plate centering (`(0, 0)` for delta, `(bed_x/2, bed_y/2)` for Cartesian), and `min_z = 0.0` placement.
* `mesh_repair.rs` — Deterministic 3D mesh diagnostics and topological repair: micro-crack vertex welding, degenerate/duplicate triangle removal, consistent winding, boundary loop hole filling, and outward shell orientation. Clean manifolds take a no-op fast path.
* `planar_cut.rs` — Plane clipping of watertight meshes into two capped manifold halves, with optional matching blind dowel sockets.
* `placement.rs` — 24-candidate auto-orientation scoring (overhang, bed contact, centre of mass, height), Cartesian shelf packing and circular delta ring packing, plus the merged-mesh handoff to the slicer.
* `slicer.rs` — Horizontal Z-plane triangle intersection and contour chain assembly.
* `geom.rs` — 2D polygon normalization, boolean differences, and perimeter insets powered by `i_overlay`.
* `infill.rs` — Horizontal, diagonal and phased scanlines plus a marching-squares Gyroid isocontour.
* `planner.rs` — Outer/inner perimeter ordering, top/bottom solid skin detection, infill-pattern selection, overhang flags, infill chaining, and travel checks.
* `preset.rs` — User-facing intent presets (`draft`, `functional`, `strong`, `fine`) and alias parsing.
* `machine.rs` — Klipper delta cone verification (`limit_z` and tower geometry cross-check), Cartesian box bounds, chord sampling, Z feedrate caps, and CPAP ESC mapping.
* `arc_fitting.rs` — Polyline-to-G2/G3 fitting with chordal tolerance, radius limits, and a line fallback; also provides arc sampling for the audit and preview.
* `gcode.rs` — Volumetric `E` math, firmware/linear retraction, start/end macro rendering, G2/G3 arcs, sloped/spiral Z-hop, leadscrew Z quantization, overhang fan boosts, statistics, and post-emit G-code auditing.
* `support.rs` — Overhang classification, collision-aware tree regions, contact pads and roofs, and painted enforcers/blockers.
* `paint.rs` — Painted support faces in model space, including the force and blocker tags.
* `calibration.rs` — Temperature, pressure-advance and maximum-flow towers, plus validated profile write-back.
* `thumbnail.rs` — PNG thumbnails for the G-code header.
* `objects.rs` — Per-part identity, convex hulls and the Klipper `EXCLUDE_OBJECT` / Marlin `M486` object tags.
* `thermal/volumetric.rs` — One bead-area function shared by the extrusion volume and the flow cap, so the two can never disagree.
* `physics/traits.rs` — The optional `[traits.*]` hardware schema: hotend melt zone, extruder topology, moving mass and VFA bands, blower spin-up and duct angles.
* `physics/hotend_model.rs`, `cooling_model.rs`, `motion_model.rs` — Melt capacity, airflow and inertia models used by the solver passes; `physics/traits.rs` also holds the shared bounds.
* `introspect/` — `klipper.rs` (Moonraker `printer.cfg`), `marlin.rs` (`M503`), `diff.rs` (profile drift comparison) and `mod.rs`.
* `solver/` — The Stage 11-12 passes: `dynamic_temp.rs`, `weld_time.rs`, `thermal_reservoir.rs`, `vfa_dodge.rs`, `directional_cooling.rs`, `layer_balance.rs`, `curvature_accel.rs`, `kinematics_guard.rs`, `fingerprint.rs`, `slope_smooth.rs`, ordered by `pipeline.rs`. The pipeline runs only when a profile sets `[traits]`.
* `roof.rs` — Contact-roof paths for the support interface.
* `dispatch.rs` — Opt-in local-folder copy, Moonraker upload/wake/start, OctoPrint upload, live status, and print-completion polling; API keys come from the environment only.
* `benchbear.rs` — Opt-in BenchBear print-job logging and completion status updates, with SliceBear machine and spool ID resolution.
* `error.rs` — Typed `Error` variants (`Config`, `Bounds`, `Io`, etc.) via `thiserror`.

</details>

<div align="right"><a href="#readme-top">↑ Back to top</a></div>

---

## Example Profiles & Materials

### Example Printer Profiles

The two profiles below are examples taken from the real machines this project was
developed and reconciled against. They are complete, fully tuned examples of the
machine description format — not a requirement, and not a description of your
printer: any other printer joins as another TOML profile (see
[Bring Your Own Printer](#bring-your-own-printer)).

The desktop app shows **Shipped example profile** under the machine picker only
while the active `.toml` is an exact copy of the file in the build. A comment, a
space or a different line ending hides the label, so the note is a hint, not a
lock on the values.

| Machine | Profile | Kinematics & Firmware | Extruder & Cooling | Envelope & Safety Limits |
| :--- | :--- | :--- | :--- | :--- |
| **Bearpole** (example, `bearpole`) | [configs/bearpole.toml](configs/bearpole.toml) | FLSUN Super Racer Delta · Klipper + Moonraker | BIQU H2 V2S direct-drive (`0.4 mm` nozzle, `1.2 mm` retract @ `35 mm/s`) + EBB36 Gen2 + BTT Eddy + CPAP blower (`12%..40%` ESC band) | `r = 130.0 mm` bed (`delta_radius = 151.773 mm`, `arm_length = 315.0 mm`), conical taper `Z = 298.024..336.999 mm`, `14.1 mm3/s` flow cap, `0.008 mm` arc fitting, spiral Z-hop |
| **3DLS** (example, `3dls`) | [configs/3dls.toml](configs/3dls.toml) | Leadscrew Cartesian · Marlin + OctoPrint | Bondtech dual-drive + Creality K1 ceramic hotend (`0.4 mm` nozzle, `0.8 mm` retract @ `40 mm/s`) + `70 mm` axial fan (`0%..100%`) | `235.0 x 235.0 x 210.0 mm` box, hard `12.0 mm/s` Z-leadscrew feed cap, `0.04 mm` Z quantization, `22.0 mm3/s` flow cap, sloped Z-hop |

### Example Material Profiles

Defined in [configs/materials.toml](configs/materials.toml) as examples, with per-machine overrides and machine-specific `[print.materials.*]` tuning:

| Material ID | Nozzle (L1 / Print) | Bed (Base) | Flow Cap | Fan Band (Base) | Notes |
| :--- | :--- | :--- | :--- | :--- | :--- |
| `pla` | `215 C` / `210 C` | `60 C` (`65 C` Bearpole) | `22.0 mm3/s` | `35%–100%` | Machine overrides tune Bearpole (`25%–75%` fan, `225 C` L1) and 3DLS (`205 C` print) |
| `pla_plus` | `225 C` / `220 C` | `60 C` | `20.0 mm3/s` | `35%–100%` | Bearpole override uses `20%–100%` fan and `disable_fan_first_layers = 5` |
| `petg` | `245 C` / `240 C` | `75 C` | `15.0 mm3/s` | `10%–30%` | `1.15x` retraction multiplier; Bearpole & 3DLS both carry dedicated PETG speed/skin profiles |
| `asa` | `265 C` / `260 C` | `95 C` | `16.0 mm3/s` | `0%–20%` | `disable_fan_first_layers = 4`, `auto_brim_mm = 5.0` |
| `tpu` | `235 C` / `230 C` | `45 C` | `3.5 mm3/s` | `40%–60%` | `0.2 mm` `retract_override_mm`; Bearpole TPU profile sets `0.0%` infill and `0.90 mm` wide beads |

Every material names its `polymer` (`pla`, `petg`, `abs_asa` or `tpu`). The melt model
uses that polymer's thermal constants and temperature window, so a PETG flow limit is
not worked out as PLA. An imported profile takes the polymer from the vendor filament
type. The two example machines ship without `[traits]`, so the Stage 11-12 physics
passes stay off until the Mod & Hardware Physics Wizard measures the hardware.

<details>
<summary><strong>Print Presets &amp; Parameter Resolution Precedence (Click to expand)</strong></summary>
<br />

*The table below is the generic starting point in `preset.rs`. Each machine overrides any
subset of it in `[print.presets.*]` — Bearpole's `draft` comes from `[print:FLSun Super Racer
FAST]` and its `strong` from `STRONK`, 3DLS's `strong` from `[print:3DLS Strong]` — so
`--preset draft` on Bearpole prints 0.2 mm at 3 walls and 2.5% grid, not the values below.*

| Preset | Layer Height | Perimeters | Default Infill | Default Pattern |
| :--- | :--- | :--- | :--- | :--- |
| `draft` (`fast`, `fast-draft`) | `0.28 mm` | `2` | `10%` | `rectilinear` |
| `functional` (`standard`) | `0.20 mm` | `3` | `20%` | `rectilinear` |
| `strong` | `0.20 mm` | `4` | `40%` | `grid` |
| `fine` (`fine-detail`, `detail`) | `0.12 mm` | `4` | `20%` | `rectilinear` |

* **Effective volumetric flow:** `min(machine.max_volumetric_flow_mm3_s, material.max_volumetric_flow_mm3_s)` (clamped strictly at slice time).
* **Parameter precedence:** Explicit CLI overrides (`--layer-height`, `--perimeters`, `--infill`, `--infill-pattern`) > `materials.toml` (temperatures & cooling) > machine `[print.materials.*]` (speeds, skin, fill, retraction policy) > machine `[print.presets.*]` (the same fields for the selected preset, e.g. `draft` from `[print:FLSun Super Racer FAST]`) > generic preset defaults > machine base `[print]`.

</details>

<div align="right"><a href="#readme-top">↑ Back to top</a></div>

---

## Bring Your Own Printer

A printer in SliceBear is a TOML file, so nothing here is tied to the two reference
machines. `examples/` ships a generic Cartesian and a generic delta that already
load, build their envelope, and slice the bundled test cube; either Marlin or
Klipper drives either shape:

```bash
# Copy a template and rename it to the id you want
cp -r examples my-printers
mv my-printers/cartesian.toml my-printers/myprinter.toml
$EDITOR my-printers/myprinter.toml   # [machine].id = "myprinter", name, real values

cargo run --release -- slice tests/100mm_test_cube.stl \
  --config-dir my-printers \
  --machine myprinter \
  --material pla \
  -o cube.gcode
```

When a config directory holds exactly one machine profile, `--machine` can be
omitted; when it holds several, the CLI lists them and asks. `--material`
defaults to `pla` when the library defines it, otherwise to the library's only
material. Every value is validated on load, delta geometry is recomputed against
Klipper's own cone math, and every emitted move is audited before G-code is
written.
[`docs/PRINTERS.md`](docs/PRINTERS.md) documents the complete schema, the delta
envelope derivation, the preset/material precedence chain, and the errors you are
likely to hit while filling in a new profile.

## Build from Source

The core, CLI and geometry pipeline use pure Rust crates. The optional HTTPS dispatch client uses Rustls. The native UI uses `eframe`/`egui` with the `glow` renderer and the platform's Wayland/X11/OpenGL stack; it is not required for headless slicing.

### Prerequisites

* **Rust `1.88+`** and Cargo (2021 edition; see [Cargo.toml](Cargo.toml))

### Build & Test

```bash
git clone https://github.com/Aureustaur/SliceBear.git
cd SliceBear
cargo test --locked
cargo build --release --locked
```

The compiled CLI binary is written to `target/release/slicebear`, the native desktop application to `target/release/slicebear-ui`, and the config importer to `target/release/slicebear-import`.

To rebuild and replace the desktop copy used by the local launcher, run:

```bash
scripts/install-local.sh
```

This installs `slicebear-ui` (the desktop app), `slicebear` (the command line binary) and `slicebear-import` (the config importer) in `~/.local/bin` by default. Set `SLICEBEAR_INSTALL_DIR` to use another directory. The script also writes the launcher entry `~/.local/share/applications/slicebear.desktop` with `Icon=slicebear`, installs `~/.local/share/icons/hicolor/256x256/apps/slicebear.png`, and removes the older `slicebear-ui.desktop` entry, so a reinstall keeps the icon. Restart SliceBear after the script finishes.

To keep the local copy current after each release build or commit:

```bash
scripts/auto-install.sh enable
```

This adds a user service that watches `target/release/slicebear-ui`, `target/release/slicebear` and `target/release/slicebear-import`, and a post-commit hook. Debug builds are not installed. The installed file changes atomically, and concurrent builds wait for each other.

Before unfinished work, pause automatic installs:

```bash
scripts/auto-install.sh pause
```

Use `scripts/auto-install.sh resume` to build the newest source and turn automatic installs back on. `scripts/auto-install.sh status` shows the state and the last log lines.

### Releases

Pushing a `v*.*.*` tag runs [`.github/workflows/release.yml`](.github/workflows/release.yml).
It runs the tests with `--locked` on stable and on the Rust 1.88 MSRV, builds
Linux x86_64 and Windows x86_64 archives, writes
`SHA256SUMS.txt`, and publishes a GitHub release whose notes are taken from
`CHANGELOG.md`. The tag must match the version in `Cargo.toml` and have a
matching changelog section; otherwise the workflow stops before building. The same check runs on every push through `scripts/check-release-metadata.sh`. It also compares the README badge, the README intro line and the four workspace entries in `Cargo.lock` with that version, so one missed hand edit fails the push. A separate CI workflow also checks the workspace on Windows.

---

## Native Desktop UI

```bash
cargo run --release -p slicebear-ui
# or open meshes immediately
cargo run --release -p slicebear-ui -- part.stl other.obj
```

### Where the app finds profiles

The app picks its config folder in this order:

1. `SLICEBEAR_CONFIG_DIR`, if set. The app uses it as given.
2. `./configs` in the folder the app starts from.
3. `configs` next to the `slicebear-ui` binary.
4. `$XDG_DATA_HOME/slicebear/configs`, or `~/.local/share/slicebear/configs`
   when `XDG_DATA_HOME` is not set.
5. The `configs/` folder of the tree the app was built from.

For steps 2 to 4, the app skips a folder that holds no machine profile. Step 5
is the last fallback and may point to the build machine. A machine profile is a
`<id>.toml` file with a `[machine]` table.

If two folders hold a profile with the same id, the app opens only the first
one. Start the app from the same folder each time, or set
`SLICEBEAR_CONFIG_DIR`, so it does not open a different copy of the same
profile. The Plater panel shows the active folder next to **Profiles:**.

The application accepts STL, OBJ and 3MF files by drag-and-drop or command-line
path, and packs and slices in background workers. **Save project...** in the
Models area saves all plates as a `.3mf` project: models, packed positions,
transforms, paint masks, layer markers, object and Z-range modifiers, Print
Settings overrides, active machine/material/preset, selected spool and plater
settings. Open a saved project `.3mf` from the mesh path box, by drag-and-drop or
from the command line to restore the workspace without repacking. The package is
still a valid standard 3MF; external viewers show the placed geometry. The primary action stays in a fixed footer: **Slice** before a slice stages output in a managed temporary directory without writing to an unprompted disk path; once sliced, the footer shows **Slice again**, a **Send and print immediately** checkbox, **Save to Drive**, and **Send to Printer** (disabled while the printer is offline). A slice shows its elapsed time and can be canceled; the old output stays in place.

The settings tabs (**Print Settings**, **Filaments**, **Spools**, **Printers**) show the common rows first. **Advanced** unfolds the rest, each card has **Reset**, and the search box filters the visible rows. The **Printers** page also edits **Filament diameter**, **Build Volume** (bed width/depth or delta bed radius, and build height) and **Custom G-code** (**Start G-code**, **End G-code**, **Pause G-code** and **Filament change G-code**, with `{bed_temp}`, `{nozzle_temp}`, `{machine}`, `{material}` and `{safe_z}` placeholders). Advanced **Print Settings** also expose fuzzy skin (thickness, point distance, seed), gradual infill (steps and step height), bridge flow ratio, and the graduated overhang slowdown tiers. Each page names the file and section it writes, and a save keeps a `.bak` copy of the profile it replaces. **Spools** manages filament stock and per-spool / per-printer calibration in `filament.toml` (optional spool-wide defaults plus `[spools.machines.<machine_id>]` overrides via the **Printer scope** selector), displays active `Spool tuning (<machine_id>)` overrides in the Plater sidebar, and provides manual **Send to BenchBear** and **Get from BenchBear** buttons for two-way sync with BenchBear (`v1.9.0+`). Beside **Send to Printer**, an opt-in **Log print job to BenchBear** checkbox (also in **Settings → BenchBear Integration**) records each successful send as a BenchBear job (`POST /api/printing/jobs`) with the file name, estimated grams and minutes, machine and active spool. Logging runs after the printer upload, so an offline BenchBear never blocks or fails the send. If the active spool has less filament than the sliced estimate, the footer shows a **Low spool** warning before sending without blocking the send. The optional **Mark logged jobs done on completion** checkbox (enabled when logging is on) polls Moonraker or OctoPrint while SliceBear stays open and marks the logged BenchBear job `done` when the printer reports completion, which triggers BenchBear's one-time spool deduction.

**Printers > Setup & tune...** opens a guided path from the machine and filament to the four test towers and the measured results. It opens on a fresh install and can run again at any time.

A **Measure** tool (`T` key or the **Measure** toolbar toggle in **Model** view) snaps clicks to the nearest model vertex, edge or face. It draws a measured line and a live HUD with distance and `dx`, `dy`, `dz` in mm; drag orbits, Shift-drag pans, the wheel zooms, and a third click starts a new measurement. A **Paint** row adds **Support**, **Blocker**, **Seam enforcer**, **Seam blocker** and **Erase** brushes. Painted faces are tinted green for support, red for a support blocker, blue for a seam enforcer and purple for a seam blocker. A support mark forces a tree under the face and a support blocker removes support below it. A seam enforcer pulls outer-wall seams toward the painted faces and a seam blocker keeps seams away from them. Painting support turns the support pass on; seam marks do not. **Calibrate** (and Quick Tune) opens the tower generator for the selected profile, and **Write Result to Profile** saves the measured value—with *"Also save calibrated value to active spool (<name>) for <machine>"* enabled by default when the active spool matches the selected material so calibrated values also save into `[spools.machines.<machine_id>]` in `filament.toml`. The footer reports the estimated print time, filament mass and cost; a price appears when the material sets `cost_per_kg`. The print settings also include **Print one object at a time** for sequential printing.

Use **Model** and **Layers** to switch between the packed plate and the last toolpath. In **Model** view, the **Overhangs** toggle (`H` key) renders a pre-slice overhang heatmap above the critical angle, a circular 6-axis 3D orientation gizmo lets you snap views, and right-clicking a part opens the part context menu (**Duplicate**, **Place on face...**, **Largest face down**, **Center on bed**, **Drop to bed**, **Rotate Z +90°**, **Mirror X**, **Mirror Y**, **Mirror Z**, **Fit selected**, **Reset transform**, **Repair mesh**, **Split to objects**, **Planar cut...**, **Export STL...**, **Remove part**). The Transform panel has separate X, Y and Z scale fields, a **Lock uniform scale** toggle, and **Mirror X / Y / Z** buttons. **Planar cut...** in the Models list context menu, part context menu or selected-part panel opens a dialog with **X mid** / **Y mid** / **Z mid** buttons, editable plane normal and distance, and a bounds hint. **Slice in half** replaces the part with two numbered watertight halves (`name (1/2)` and `name (2/2)`), each seated at Z = 0, with Undo and Redo; the plane is in part coordinates before transforms. Check **Dowel sockets** to add matching blind cylindrical holes to both cut faces for separate alignment pins, with **Sockets** (1–4), **Diameter** and **Depth** controls and 1 mm wall and bottom clearance. **Fit** shows the whole plate or toolpath, while **Fit selected** zooms and centres the model selected in the Models list. **Iso**, **Top**, **Front** and **Side** set the camera with smooth easing. Drag to orbit, use the wheel to zoom around the pointer, shift-drag, right-drag or middle-drag to pan, or double-click to reset the camera and fit the view. **Iso**, **Top**, **Front** and **Side** also work in the 3D layer view. **Layers** opens a 3D stack of the sliced model by default; the current layer is orange while the other layers are dim. Drag to orbit the stack, or click **3D** to switch to one flat layer that pans with a drag. The layer view has a colour legend (with a Bridge infill row and swatch), a travel switch, a layer counter, and Left/Right arrow keys. Yellow dots mark the outer-wall seams on the selected layer. A **Move** row under the layer slider steps move-by-move with Prev/Next buttons or the slider, shows the active move role and length, and highlights the active path with a nozzle marker in 2D and 3D. The selected-part panel has a collapsible **Modifiers** drawer: per-object perimeter and infill overrides, plus plate-wide **Height range bands** that set layer height, perimeters and infill in a Z range. The **Last slice** sidebar includes a **Time & filament by role** card showing percent, duration and grams for outer wall, inner wall, infill, solid, support and travel. **Layer markers** adds **Pause here** and **Color change here** at the current layer, lists jump/remove chips for each marker, and paints orange (pause) and cyan (color change) ticks on both layer scrub bars. Markers are kept per plate and mark the slice stale until sliced again. A warning shows when slice settings have changed. Errors stay in the status bar until dismissed, and removing a model or clearing the plate can be undone. Each model in the Models list shows a mesh health badge (**OK**, **Repaired** with its summary, or **! Mesh** with the remaining issues). **Repair mesh** in the right-click part menu runs the repair pass on one part, and **Auto-repair meshes** in Quick settings and Settings controls the automatic pass on import and before slicing. **Export STL...** in the Models list or part context menu saves the repaired, split or cut part as a binary STL. **Save project...** writes a full workspace `.3mf` and opening that `.3mf` restores all plates, paint, transforms and settings. Overlapping closed shells in one mesh slice as a single solid union. The Filament editor warns when the selected polymer conflicts with the nozzle or bed temperature; the warning also shows in the slice notice and **Last slice** panel.

Keyboard shortcuts: **F1** opens the shortcut sheet. **F** fits the view, **H** toggles the overhang heatmap, **T** toggles the Measure caliper, **Ctrl+O** focuses the mesh path field, **Ctrl+Enter** slices the plate, **Ctrl+Shift+Enter** slices and sends it, **Delete** or **Backspace** removes the selected model, and **Esc** dismisses the status message or closes the file browser. Camera keys **0**, **1**, **3**, **4** and **5** set Iso, Top, Front, Right and Bottom; **Z** fits the selected part. Editing keys **M**, **R** and **S** set Move, Rotate and Scale, **A** auto-arranges, **Shift+F** places a face on the bed, and **Ctrl+Z** / **Ctrl+Y** undo and redo a transform.

> The UI is a presentation layer only. The slicer and all envelope/feedrate auditing remain in `slicebear-core`, so the CLI and desktop application produce the same G-code for the same model and settings.

---

## Command Line

Slice an STL, OBJ or 3MF model directly from the workspace root (or pass `--config-dir` when invoking from elsewhere):

```bash
# Slice the bundled 100 mm test cube for Bearpole (Klipper Delta)
cargo run --release -- slice tests/100mm_test_cube.stl \
  --machine bearpole \
  --material pla \
  --preset functional \
  -o out_bearpole.gcode

# Slice for 3DLS (Marlin Leadscrew Cartesian) with explicit overrides
cargo run --release -- slice tests/100mm_test_cube.stl \
  --machine 3dls \
  --material petg \
  --preset strong \
  --layer-height 0.20 \
  --perimeters 3 \
  --infill 25 \
  --infill-pattern grid \
  -o out_3dls.gcode

# Slice for a machine of your own: the generic templates already work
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
| `--machine <MACHINE>` | the only profile in `--config-dir` | Machine profile id: the file stem of `<id>.toml` in `--config-dir`. Required when the directory holds several machines. |
| `--material <MATERIAL>` | `pla` when the library defines it, else the only material | Material id from `materials.toml` (`pla`, `pla_plus`, `petg`, `asa`, `tpu`, or any id your library defines) |
| `--preset <PRESET>` | `functional` | Print preset: `draft`, `functional`, `strong`, or `fine` |
| `--config-dir <CONFIG_DIR>` | `configs` | Directory containing `<machine>.toml` profiles and `materials.toml` |
| `--layer-height <MM>` | *(from preset)* | Override preset layer height in millimetres |
| `--perimeters <COUNT>` | *(from preset)* | Override perimeter count (`1..=16`) |
| `--infill <PCT>` | *(from preset)* | Override fill density as a percentage (`0..=100`; `0` = walls and skin only) |
| `--infill-pattern <PATTERN>` | *(from preset)* | Override infill pattern: `rectilinear`, `grid`, `cross-hatch`, `gyroid`, `adaptive-cubic`, `lightning`, or `auto` |
| `--supports` | `false` | Generate organic tree supports for overhangs |
| `--no-supports` | `false` | Turn tree supports off even when the profile enables them |
| `--xy-hole-compensation <MM>` | *(from profile)* | Shift hole boundaries (`-1..=1` mm); positive enlarges holes |
| `--xy-contour-compensation <MM>` | *(from profile)* | Shift outer contours (`-1..=1` mm); positive enlarges the outside |
| `--elephant-foot-compensation <MM>` | *(from profile)* | Inset first-layer outer walls and expand holes (`0..=1` mm) |
| `--ironing` | `false` | Run a low-flow ironing pass over exposed top surfaces |
| `--fuzzy-skin-thickness <MM>` | *(from profile)* | Outer-wall fuzzy skin amplitude (`0..=1.5` mm; `0` disables) |
| `--fuzzy-skin-point-dist <MM>` | *(from profile)* | Distance between fuzzy skin points (`0.1..=5` mm) |
| `--fuzzy-skin-seed <SEED>` | *(from profile)* | Seed for the deterministic fuzzy skin pattern |
| `--gradual-infill-steps <COUNT>` | *(from profile)* | Halving bands for sparse infill toward the model middle (`0..=8`; `0` disables) |
| `--gradual-infill-step-height <MM>` | *(from profile)* | Height of each gradual infill band (`0.2..=20` mm) |
| `--bridge-flow-ratio <RATIO>` | *(from profile)* | Extrusion multiplier for bridge paths (`0.5..=1.5`) |
| `--sequential` | `false` | Print each packed part to full height before the next one |
| `--no-repair` | `false` | Skip automatic 3D mesh repair before slicing (repair is on by default) |
| `--pause-at <LAYER>` | *(none)* | Insert a pause at a zero-based layer boundary matching `; LAYER:<n>` (repeatable) |
| `--color-change-at <LAYER>` | *(none)* | Insert a manual filament color change at a zero-based `; LAYER:<n>` boundary (repeatable) |
| `--adaptive` | `false` | Enable surface-slope adaptive layer heights (also `[print].adaptive_layer_height`) |
| `--overhang-cooling` | `false` | Enable CPAP fan boosts on overhang paths (also `[cooling].overhang_boost_enabled`) |
| `--wall-ordering <ORDER>` | *(from profile)* | Perimeter sequence: `inner-outer`, `outer-inner`, or `inner-outer-inner` |
| `--perimeter-engine <ENGINE>` | *(from profile)* | `classic` insets or the experimental `arachne` variable-width thin-wall engine |
| `--reverse-on-odd-overhangs` | `false` | Reverse closed outer walls on odd layers where they cross a new overhang |
| `--scarf-seams`, `--scarf` | `false` | Enable experimental scarf seams on closed outer perimeters (also `[seam].enabled`) |
| `--scarf-length <MM>` | *(from profile)* | Scarf ramp length in millimetres (`1..=30`) |
| `--scarf-steps <COUNT>` | *(from profile)* | Number of Z-ramp steps in a scarf seam (`4..=64`) |
| `--seam-position <POSITION>` | *(from profile)* | Seam placement: `nearest`, `aligned`, or `rear` |
| `--dispatch`, `--upload` | `false` | After slicing, send through the profile's `[network]` transport |
| `--quiet` | `false` | Suppress the post-slice summary report |

</details>

`--pause-at` and `--color-change-at` accept the same zero-based layer index that appears in the G-code `; LAYER:<n>` comment, so `--pause-at 5` pauses at the start of layer 6 in the app's one-based layer counter. Both flags are repeatable and duplicate layers are removed. At each requested boundary the emitter retracts, parks at safe Z over the plate center, emits `PAUSE` on Klipper or `M0`/`M600` on Marlin, restores `G90`/`M83`, and resumes above the first path of that layer before lowering. Markers past the last layer are rejected.

By default every mesh is diagnosed and repaired before slicing: micro-cracks are welded, degenerate and duplicate faces are removed, face winding is made consistent, small boundary holes are filled, and closed shells are flipped outward. A clean watertight manifold is left untouched and gives byte-identical G-code. Overlapping closed shells are filled with the non-zero rule, so their intersection prints solid instead of hollow. Pass `--no-repair` to slice the raw geometry. The post-slice report prints the repair summary, or the remaining mesh issues when a defect cannot be fixed automatically (for example non-manifold edges or holes above the loop limit).

### Import a profile from another slicer

`slicebear-import` converts a config from PrusaSlicer, SuperSlicer, OrcaSlicer, Bambu Studio, Cura, Simplify3D, Klipper or Moonraker into a validated SliceBear machine profile and material library:

```bash
# Show what would be imported, and write nothing
slicebear-import inspect ~/Downloads/PrusaSlicer_config_bundle.ini \
  --klipper ~/printer.cfg

# Write the profiles into a config directory
slicebear-import import ~/Downloads/PrusaSlicer_config_bundle.ini \
  --klipper ~/printer.cfg \
  --config-dir ~/.config/slicebear
```

Infill patterns carry over as written, including `auto`. A vendor pattern SliceBear cannot express (`honeycomb`, `hilbertcurve`) becomes `auto` rather than a guessed fixed fill, so the solver chooses per island.

The importer writes only the keys the source describes. Every SliceBear-only pass (tree supports, adaptive layers, overhang boost, hardware traits) stays out of the file, so the profile loads with the same defaults as one you write by hand. It refuses to overwrite a preset block it cannot reproduce, and it never writes an API key: set `BEARPOLE_MOONRAKER_KEY` or `3DLS_OCTOPRINT_KEY` in your environment instead.

### Calibration towers

`slicebear calibrate temp|pa|flow` writes a standalone tower for the selected
machine, material and preset. `--result <value>` writes the measured value back
to the profile: a temperature to the material, a Klipper pressure advance to
`[extruder.pressure_advance].outer_wall`, a Marlin linear advance to
`[materials.<id>.overrides.<machine>].linear_advance_k`, and a maximum flow to
the material's `max_volumetric_flow_mm3_s`.

```bash
cargo run --release -- calibrate temp \
  --machine bearpole --material pla --preset functional --result 215 \
  -o tower.gcode
```

### Repair or export a mesh

`slicebear repair <in> -o <out>` loads an STL, OBJ or 3MF, runs the same deterministic
repair pass as slicing, and writes a binary STL. The output has a fixed 80-byte header,
little-endian f32 values, winding-based normals and the preserved triangle order, so the
same mesh always produces the same bytes.

```bash
cargo run --release -- repair broken.stl -o repaired.stl
```

In the desktop app, **Export STL...** in the Models list context menu or the part
right-click menu writes the repaired or split part as a binary STL. When a packed plate
is ready, the export uses the part's current orientation, scale, mirror and plate
position.

Every slice also writes 32x32, 48x48 and 300x300 PNG thumbnails in the G-code
header, and the CLI summary and desktop app report the estimated print time,
filament mass and material cost.

<div align="right"><a href="#readme-top">↑ Back to top</a></div>

---

## Roadmap

| Phase | Scope | Status |
| :--- | :--- | :--- |
| **Phase 1: Headless Core MVP** | TOML config reconciliation, STL import/placement, fixed-layer slicing, `i_overlay` perimeters & infill, delta cone & leadscrew guards, Klipper/Marlin G-code emitter, `slicebear` CLI | **Implemented** |
| **Phase 2: Adaptive Slicing & Dispatch** | Surface-slope adaptive layer height, per-island `auto` infill (tilted rectilinear, tilted cross-hatch, Gyroid, Adaptive Cubic, Lightning), opt-in CPAP overhang boost, opt-in local / Moonraker / OctoPrint dispatch | **Implemented** |
| **Phase 3: Native Desktop UI** | Native `eframe`/`egui` app (`slicebear-ui`), drag-and-drop STL/3MF/OBJ import, depth-buffered 3D mesh view, auto-orientation & radial/box plate packing | **Implemented** |
| **Phase 4: Organic Supports** | Overhang & bridge analysis, collision-aware organic tree supports, paint enforcers and blockers, material Z-gap and dense interface controls | **Implemented** (print validation pending) |

Calibration towers, G-code thumbnails, print estimates and sequential printing are also implemented; they sit outside the four phases. See [docs/SPEC.md](docs/SPEC.md) for detailed architecture notes across all four phases.

| Stage 9-12 (implemented, opt-in) | Scope |
| :--- | :--- |
| **Stage 9: Firmware drift guard** | Moonraker `printer.cfg` and Marlin `M503` parsers, plus a **Firmware Sync & Drift Guard** panel in the Printers tab |
| **Stage 10: Hardware traits** | The optional `[traits.*]` schema and the **Mod & Hardware Physics Wizard** |
| **Stage 11-12: Physics solvers** | Dynamic temperature, weld-time flow, thermal reservoir, VFA dodging, curvature acceleration, layer balancing, envelope guards, slope smoothing, the hardware fingerprint, and the Curvature and Thermal Load preview maps |

No shipped profile sets `[traits]`, so the solver passes stay off for Bearpole and 3DLS until a profile asks for them.

---

## FAQ

<details>
<summary><strong>Does SliceBear make any network requests or store printer API keys?</strong></summary>
<br />

A slice is offline unless you pass `--dispatch` (or `--upload`). Plain slicing reads local STL and TOML files and writes one local G-code file. Dispatch is an explicit post-slice step: `local_export` copies to `output_dir`, `moonraker` uploads (and optionally wakes/starts), and `octoprint` uploads (and optionally wakes/starts). API keys are never stored in TOML — they are read from `BEARPOLE_MOONRAKER_KEY` and `3DLS_OCTOPRINT_KEY` in the environment for the example profiles, or `<MACHINE>_<PROTOCOL>_KEY` for your own profiles. Optional BenchBear sync and print-job logging make local HTTP requests only when you use them; an offline BenchBear never blocks a printer send.

</details>

<details>
<summary><strong>Why does Bearpole fail loudly on oversized or tall wide models?</strong></summary>
<br />

Klipper aborts prints mid-job with a `"Move out of range"` panic whenever a delta arm exceeds its endstop geometry — especially above `cone_start_z_mm` (`298.024 mm`) where the printable radius tapers toward zero at `max_z_mm` (`336.999 mm`). SliceBear derives this cone directly from the `[bounds]` and `[bounds.towers]` values, rejects hand-edited mismatches at startup, and audits every emitted move and chord midpoint before writing G-code.

</details>

<details>
<summary><strong>Can I add a printer without recompiling?</strong></summary>
<br />

Yes. A machine is a TOML file: `<id>.toml` next to `materials.toml` in `--config-dir`, selected with `--machine <id>` (or automatically when it is the only profile there). Kinematics, bed bounds, speed limits, cooling curve, presets, per-material print values and start/end G-code all live in that file. Start from [`examples/`](examples/) and follow [`docs/PRINTERS.md`](docs/PRINTERS.md).

</details>

<details>
<summary><strong>How does SliceBear relate to ImageBear, CutBear, InkBear, BenchBear, and Kodiak?</strong></summary>
<br />

All six tools are part of the Bear Built local-first desktop ecosystem authored by Morgan Lowe and Aureus K'Tharr — sharing the same zero-bloat, offline-first Rust engineering standards while remaining independent repositories.

</details>

---

## Contributing

Bug reports, hardware profile notes, and pull requests are welcome at [github.com/Aureustaur/SliceBear](https://github.com/Aureustaur/SliceBear).

1. Fork the repository and create a feature branch.
2. Keep `crates/slicebear-core` strictly free of GUI dependencies (`eframe`, `egui`) and preserve hardware bounds checks.
3. Run `cargo test --locked` and `cargo fmt --all --check` before opening a Pull Request against `main`.

## Security and Privacy

SliceBear has no account system, telemetry, cloud backend, or shipped AI/ML runtime. All STL parsing, polygon planning, and G-code emission happen locally on disk; network access happens only when dispatch is explicitly requested. File parsers (`stl_io`), TOML config/macro template handling, and the optional HTTP dispatch path are the primary input surfaces.

Report a suspected vulnerability privately through [GitHub Security Advisories](https://github.com/Aureustaur/SliceBear/security/advisories/new).

---

## License & Acknowledgements

Copyright © 2026 **Morgan Lowe** (Aureus K'Tharr). Licensed under the **MIT License** (see [LICENSE](LICENSE)).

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
* **Rust Ecosystem:** [Rust](https://www.rust-lang.org/) (2021 edition, MSRV `1.88`), [`i_overlay`](https://crates.io/crates/i_overlay), [`stl_io`](https://crates.io/crates/stl_io), `serde`, `toml`, `thiserror`, `clap`, `anyhow`, `ureq`, `zip` and `quick-xml`; the optional desktop UI uses `eframe` / `egui`.
* **Printer Firmware & Tooling:** Klipper + Moonraker (Bearpole), Marlin + OctoPrint (3DLS).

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
