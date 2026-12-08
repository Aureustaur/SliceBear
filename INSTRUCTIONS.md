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

## 3. Step 2: Phase 1 Scope Only (Headless Core MVP)
**Do NOT implement the GUI (`eframe`/`egui`), organic tree supports, variable layer height, or smart auto-orientation yet.**

Focus strictly on building a rock-solid, testable **Phase 1 headless CLI** inside a Cargo workspace:
* `crates/slicebear-core` — Pure Rust library (no GUI dependencies).
* `crates/slicebear-cli` — Thin CLI wrapper around `slicebear-core`.

### Phase 1 Required Features
1. **Config Loader:** `serde` + `toml` structs loading `bearpole.toml`, `3dls.toml`, and `materials.toml` with strict validation (effective volumetric flow = `min(machine.max_flow, material.max_flow)`).
2. **Mesh Import:** Load binary and ASCII `.stl` files (using `stl_io`), center the mesh on the build plate (origin `(0, 0)` for Bearpole delta, `(bed_x/2, bed_y/2)` for 3DLS), and drop `min_z` to `0.0`.
3. **Fixed-Layer Slicing:** Intersect mesh triangles with horizontal Z-planes to produce closed 2D contours per layer.
4. **2D Offsetting & Infill:** Use `i_overlay` (preferred, pure Rust) to generate:
   * Outer and inner perimeters (fixed extrusion width).
   * Top/bottom solid skin layers.
   * Standard rectilinear or grid infill.
5. **Hardware Safety Guards:**
   * **Bearpole:** Enforce cylindrical/conical delta bounds checking on every move; fail loudly with a clear error if any coordinate exceeds the printable envelope. Apply the CPAP fan curve (respecting the minimum spin floor).
   * **3DLS:** Hard-cap Z feedrates to the leadscrew limit and respect `allow_z_hop = false`.
6. **G-code Emitter:** Emit clean, valid Klipper (Bearpole) or Marlin (3DLS) G-code with accurate volumetric `E` extrusion math, retraction, and the reconciled start/end macros.

### Target CLI Interface
```bash
slicebear slice model.stl --machine bearpole --material pla --preset functional -o out.gcode
```

---

## 4. Coding & Verification Rules
* **Keep dependencies lean:** Prefer pure Rust crates (`stl_io`, `i_overlay`, `serde`, `toml`, `clap`, `anyhow`, `thiserror`).
* **Write unit tests** for:
  * TOML config parsing and flow-cap clamping.
  * Delta cylindrical/conical bounds checking (both passing and out-of-bounds cases).
  * 20mm calibration cube slicing (verifying layer count, non-empty perimeters/infill, and positive extrusion math).
* **Definition of Done for Phase 1:** `cargo test` passes, and slicing a 20mm cube for both `bearpole` and `3dls` produces clean, inspectable `.gcode` files with zero out-of-bounds moves. Stop and ask for review before moving to Phase 2.