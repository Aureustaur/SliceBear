# SliceBear — Agent Build Instructions

## 1. Project Context
You are building **SliceBear**, a fast, deterministic, zero-bloat 3D slicer written in Rust. It slices for any machine described by a TOML profile; **Bearpole** (Klipper delta) and **3DLS** (Marlin leadscrew Cartesian) are the two reference machines the profiles were reconciled against, and the repository also ships generic templates in `examples/`.

Read [docs/SPEC.md](docs/SPEC.md) first for the full architecture and long-term roadmap.

### Reference Files in This Folder (Source of Truth)

The three vendor files are git-ignored and exist only in a checkout on the machine that owns the printers; they are never committed, and credentials stay out of the repository.

* `printer_updated-v2.cfg` — Ground truth for Bearpole's exact Klipper kinematics, delta radius, Z-limits, CPAP fan configuration, and macros.
* `moonraker_updated-v2.conf` — Ground truth for Bearpole's Moonraker API host, ports, and power/wake behavior.
* `PrusaSlicer_config_bundle_wake-v2.ini` — Ground truth for proven print speeds, retractions, temperatures, start/end G-code, and 3DLS/Bearpole settings.
* `bearpole.toml`, `3dls.toml`, `materials.toml` — Initial SliceBear configuration drafts.

---

## 2. Step 1: Reconcile Configs First (Do Not Skip)
Before writing any Rust code:
1. Cross-reference `bearpole.toml`, `3dls.toml`, and `materials.toml` against `printer_updated-v2.cfg`, `moonraker_updated-v2.conf`, and `PrusaSlicer_config_bundle_wake-v2.ini`.
2. Update the `.toml` files so every dimension, delta radius/Z ceiling, CPAP min/max power, retraction length, temperature, and start/end G-code macro matches the real hardware configs.
3. Briefly report any discrepancies you fixed or any missing values (such as 3DLS bed dimensions) that need confirmation.

---

## 3. Step 2: Phase 2 Scope (Complete in 1.1.0)
Phase 1 (headless core MVP and CLI) is complete and stays the default. Phase 2 adds the following without changing the output of a plain fixed-layer, offline slice:

* **Surface-slope adaptive layer height.** Compute layer heights from local surface horizontalness: fine layers (down to the machine minimum, normally `0.08 mm`) on shallow/horizontal surfaces, coarse layers up to the machine maximum (normally `0.28–0.32 mm`) on vertical shells, with bounded transitions. It is opt-in through `[print].adaptive_layer_height = true` or `--adaptive`.
* **Dynamic auto-infill.** `InfillPattern` supports `rectilinear`, `grid`, `gyroid`, `adaptive-cubic`, `lightning`, and `auto`. Gyroid is a real isocontour of the gyroid implicit surface; Adaptive Cubic is a Z-phased 0/90 lattice; Lightning keeps a sparse support skeleton beneath a denser top-supported band; this is a Phase 2 skeleton approximation, not a full PrusaSlicer Lightning port. `auto` is resolved per island inside `planner::plan`: each sparse island is measured (area, effective width, 2D principal-component aspect ratio and angle) and gets tilted rectilinear, tilted cross-hatch, gyroid, adaptive cubic, or lightning on the draft preset. Each layer writes an `; AUTO_INFILL:` summary. An explicit pattern always wins.
* **CPAP overhang boost (opt-in).** Mark paths whose points lie in the current layer but not the previous one, and raise the part-cooling fan to `overhang_boost_pct` while printing them. It is enabled by `[cooling].overhang_boost_enabled = true` or `--overhang-cooling`; leaving it off preserves the fixed-layer fan program. The boost is per segment: an open path splits where the overhang flag changes, so only the runs above air get extra air. `[cooling].fan_lead_time_ms` (80 on Bearpole, 350 on 3DLS) raises the fan on the path before the overhang when that path is at least that long, so the air arrives with the nozzle. Do not disable normal fan scheduling or the existing CPAP floor/cap mapping.
* **Opt-in dispatch.** `slicebear slice --dispatch` (alias `--upload`) sends the audited G-code through `[network]`: `local_export` copies to `output_dir`, `moonraker` uploads via `/server/files/upload`, and `octoprint` uploads via `/api/files/local`. Read API keys only from `<MACHINE>_<PROTOCOL>_KEY` in the environment. Never store a key in TOML, G-code, diagnostics, or the repository. `wake_on_upload` and `auto_start_print` are opt-in; Moonraker wake uses `power_device`, OctoPrint wake uses `M80`.
* **Preserve Phase 1 contracts.** A plain slice without `--adaptive`, `--overhang-cooling` or `--dispatch` must keep the fixed-layer output, exact layer counts, determinism, and offline behavior of 1.0.1. Do not rewrite the audit, envelope guards, or config precedence to make Phase 2 easier.
* **Phase 3 is now in scope:** the native `eframe`/`egui` GUI, drag-and-drop import, smart auto-orientation and plate packing. Organic tree supports remain Phase 4.

### Phase 1 Baseline (still required)

1. **Config Loader:** `serde` + `toml` structs loading `bearpole.toml`, `3dls.toml`, and `materials.toml` with strict validation (effective volumetric flow = `min(machine.max_flow, material.max_flow)`).
2. **Mesh Import:** Load binary and ASCII `.stl` files (using `stl_io`), center the mesh on the build plate (origin `(0, 0)` for Bearpole delta, `(bed_x/2, bed_y/2)` for 3DLS), and drop `min_z` to `0.0`.
3. **Slicing:** Intersect mesh triangles with horizontal Z-planes to produce closed 2D contours per layer. Fixed spacing remains the default; adaptive spacing is the Phase 2 extension.
4. **2D Offsetting & Infill:** Use `i_overlay` (preferred, pure Rust) to generate outer and inner perimeters, top/bottom solid skin layers, and the selected infill pattern.
5. **Hardware Safety Guards:** Enforce the delta conical/cylindrical envelope on every move, apply the CPAP fan curve with its minimum spin floor, cap 3DLS Z feedrates to the leadscrew limit, and honour the per-profile `[motion.zhop]` hop mode and leadscrew quantization.
6. **G-code Emitter:** Emit clean, valid Klipper or Marlin G-code with accurate volumetric `E` extrusion math, retraction, fan commands, and the reconciled start/end macros. Audit the finished program before writing it.

### Target CLI Interface
```bash
# Fixed-layer, offline (Phase 1 behavior)
slicebear slice model.stl --machine bearpole --material pla --preset functional -o out.gcode

# Phase 2 adaptive layers with auto-selected infill
slicebear slice model.stl --machine bearpole --material pla --preset draft --adaptive --infill-pattern auto -o out.gcode

# Opt-in dispatch through the profile's [network] transport
slicebear slice model.stl --machine 3dls --material petg --preset strong --dispatch -o out.gcode
```

---

## 4. Step 3: Phase 3 Scope (Native UI & Smart Placement)

Phase 2 is complete and keeps its behavior. Phase 3 adds a presentation layer and plate preparation without moving slicing logic into the UI:

* **`slicebear-ui`:** a native `eframe`/`egui` application using the `glow` renderer and Wayland/X11 backends. It may own window state, file selection, background-job orchestration, and painting; it must call `slicebear-core` for import, placement, slicing and auditing.
* **Mesh import:** accept STL (binary/ASCII), OBJ and 3MF (units, build items, transforms, nested components). Verify finite geometry and reject malformed packages with a clear error. Never trust a 3MF package's entry count or model size without a bound.
* **Live feedback:** drag-and-drop files, import and slice off the render thread, show progress/errors, and render the resulting audited G-code as a layer-selectable toolpath preview over the correct circular or rectangular bed.
* **Smart preparation:** evaluate the 24 proper axis-aligned orientations (overhang minimization, bed contact, centre-of-mass height), then pack parts with a boundary-aware shelf algorithm for Cartesian beds or a centre-out ring algorithm for delta beds. Keep candidate and tie-break order deterministic.
* **Slicing contract:** `slice_mesh` may centre a single unprepared mesh; `slice_packed` must not re-centre a prepared plate. Both use the existing `slice` pipeline, `machine.check_model` envelope validation, and audit.
* **Core modularity:** keep `slicebear-core` GUI-free. Configuration remains strict TOML; a missing `[print].critical_overhang_deg` defaults to `45` degrees.
* **Out of scope for this step:** organic tree supports (Phase 4), automatic non-manifold repair beyond import validation, and a fully streaming pre-slice toolpath generator. The preview is built from the audited G-code that will be written.

### Target UI Interface

```bash
# Run the native UI from the workspace root
cargo run --release -p slicebear-ui

# Headless/CLI behavior is unchanged
cargo run --release -- slice model.stl --machine 3dls --preset functional -o out.gcode
```

The default config directory is `configs/`; `SLICEBEAR_CONFIG_DIR` overrides it. The UI writes to its editable output path only when the user presses **Slice plate**.

---

## 5. Coding & Verification Rules
* **Keep dependencies lean:** Prefer pure Rust crates (`stl_io`, `i_overlay`, `serde`, `toml`, `clap`, `anyhow`, `thiserror`, `ureq`). Phase 3 adds `zip`/`quick-xml` for 3MF on the core side and `eframe`/`egui` only to `slicebear-ui`; do not make the core depend on the GUI stack.
* **Preserve determinism:** No hash-map iteration in toolpath order, no timestamps or random names in G-code, and stable tie-breaking in nearest-neighbour ordering.
* **Write unit tests** for 3MF units/build-item transforms and OBJ import, orientation scoring on a cantilever, circular and rectangular packing, the packed-plate slice path, and toolpath preview layer parsing. Also keep the Phase 1/2 tests listed below green.
* **Write unit tests** for:
  * TOML config parsing, flow-cap clamping, infill-pattern parsing and auto resolution.
  * Delta cylindrical/conical bounds checking (both passing and out-of-bounds cases).
  * 20mm calibration cube slicing (verifying layer count, non-empty perimeters/infill, and positive extrusion math).
  * Adaptive planes inside the machine range, reaching the top, and refining a horizontal face.
  * Each new infill pattern producing non-empty, in-part paths.
  * Overhang detection and CPAP fan boosts on a stepped model.
  * Local-export copy, plus Moonraker and OctoPrint requests against a local TCP mock (never a real printer).
* **Definition of Done (through Phase 3):** `cargo test --locked --workspace` passes, `cargo fmt --all --check` is clean, `cargo clippy --locked --all-targets -- -D warnings` is clean, fixed-layer layer counts are unchanged, a 20mm cube slices cleanly on both reference machines with and without Phase 2 flags, and a packed two-part plate slices through the UI-facing core path. Launch the native application in a bounded harness (not the user's live desktop) or report that runtime launch could not be verified. Report the checks actually run and any limitations.
