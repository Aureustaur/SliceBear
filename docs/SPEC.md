# **SliceBear: Custom Rust Slicer — Goals and Features**

High-performance, profile-driven 3D slicing engine and native desktop interface.

# **1\. Project Overview & Core Philosophy**

## **Purpose**

SliceBear is a fast, deterministic, zero-bloat desktop 3D slicer written entirely in Rust. Unlike general-purpose slicers designed to loosely accommodate hundreds of third-party machines, every SliceBear printer is a strict TOML profile that is validated and cross-checked against its declared geometry, so an unseen machine still slices through the same fail-closed pipeline. The example machines the engine was developed against are the custom Bearpole delta and the 3DLS leadscrew Cartesian; they are examples only, and any other printer joins as another profile ([PRINTERS.md](PRINTERS.md)).

## **Design Philosophy: "Drop, Pick, Print"**

Mainstream slicing suites suffer from feature sprawl, exposing hundreds of overlapping parameters across nested modal dialogues. SliceBear eliminates this friction:

* Zero Deep Menus: The visual interface exposes only essential parameters, high-level intents, and automated controls.  
* TOML-Driven Configuration: All granular machine kinematics, PID bounds, acceleration profiles, and firmware hooks reside in clean, version-controlled TOML files.  
* Intelligent Automation: Toolpath generation adapts dynamically to geometry, material characteristics, and kinematic limits rather than requiring manual parameter overrides for every print.

## **Platform Target**

* Desktop Environment: Native Linux application targeting CachyOS, KDE Plasma 6, and Wayland environments.  
* GUI Stack: Built with Rust using `eframe` and `egui` for instant startup times, high-density telemetry displays, and minimal resource utilization.  
* Core Modularity: Headless CLI core decoupled from the UI layer to allow fully automated scripting, batch processing, regression benchmarking, and remote slicing.

# **2\. Target Hardware Profiles**

The two machines below are example profiles taken from the machines the engine and its guards were reconciled against. They demonstrate the full machine schema; they are examples only, not a whitelist. A new printer is a new TOML profile (see [PRINTERS.md](PRINTERS.md)).

## **Bearpole (Modified FLSUN Super Racer Delta — Klipper)**

* Hardware Specification:  
  * Motion System: High-speed delta kinematics controlled by Klipper via Raspberry Pi host.  
  * Toolhead & Board: BIQU H2 V2S direct-drive extruder mounted with a BigTreeTech EBB36 Gen2 CAN bus toolhead board.  
  * Probing & Leveling: BTT Eddy V2/Duo eddy-current surface scanner.  
  * Cooling: High-static-pressure CPAP blower routed through an ultra-lightweight carbon effector duct.  
* Machine-Specific Intelligence:  
  * Delta Boundary Protection: Real-time cylindrical and conical envelope verification during toolpath planning to completely eliminate Klipper "Move out of range" panics at extreme Z-heights or plate radii.  
  * CPAP Fan Curve Calibration: Tailored non-linear blower control accounting for minimum motor spin floors, aggressive overhang scaling, and automated micro-pauses during rapid cooling transitions.  
  * Moonraker Integration: Native HTTP socket integration enabling direct background uploads, automated print starting, and pre-execution heater/chamber wake-up macros.

## **3DLS (Leadscrew Cartesian — Marlin)**

* Hardware Specification:  
  * Motion System: Rigid leadscrew-driven Cartesian frame running custom Marlin firmware.  
  * Hotend & Drive: High-flow Creality K1 ceramic hotend coupled with a Bondtech dual-drive extruder assembly.  
  * Cooling: High-volume 70mm axial part-cooling fan assembly.  
* Machine-Specific Intelligence:  
  * Leadscrew Motion Guard: Hard-capped Z-traverse velocities and conservative non-planar Z-hop transitions to prevent mechanical binding, skipped steps, and leadscrew whipping.  
  * Volumetric Flow Throttling: Strict hotend melt-zone model limiting maximum extrusion rates based on the thermal replenishment capacity of the K1 ceramic block. The emitter slows any path whose bead would exceed `min(machine, material)` and reports the slowed path count.  
  * Precision Retraction: Direct-drive retraction set from each machine's firmware baseline, scaled per material and paired with pressure-advance awareness.  
  * Perimeter Travel Avoidance: Deterministic internal travel routing to eliminate stringing without over-relying on aggressive retractions.

## **Fleet Extensibility**

Machine profiles are entirely isolated into modular TOML definitions. Adding future hardware variations requires no interface modifications, schema re-engineering, or source recompilation.

# **3\. Material Profiles (Built-In & Pre-Tuned)**

All filament calibrations are deeply integrated into the slicing engine, mapping physical rheology directly to printer kinematics.

| Filament | Flow & Speed Profile | Thermal & Bed Strategy | Cooling Strategy | Travel & Perimeter Rules |
| :---- | :---- | :---- | :---- | :---- |
| PLA | High speed; maximum volumetric baseline up to hotend limits | Standard bed adhesion; 60C bed, 205-215C nozzle | 100% active cooling; CPAP dynamic overhang boost | Standard retraction; rapid non-print traversals |
| PLA+ | Tuned high-flow; optimized for inter-layer shear strength | Elevated thermal targets; 60C bed, 215-225C nozzle | High cooling; dynamically throttled on narrow cross-sections | Standard retraction; prioritized outer-wall surface finish |
| PETG | Moderate flow; speed capped to prevent shear thinning | Moderate bed temperature; 75C bed; compensated Z-squish | No part fan (0%); the proven Lion PETG print commanded no fan | Retraction 1.15× the firmware baseline (2.75mm test override); 2mm tip wipe; avoid crossing perimeters strictly enforced |
| ASA | High flow; continuous thermal delivery | High bed temperature; 95C bed; chamber heat soak | Low fan baseline; 0-20% fan band on overhangs \>60 deg | Auto-brim from the material (`auto_brim_mm = 5.0`); there is no draft shield |
| TPU | Low volumetric cap (\<4 mm3/s); uniform linear speed | Standard cold/warm bed; 35-50C bed; zero first-layer squish | Moderate, continuous cooling to maintain sharp corners | Zero or 0.2mm micro-retraction; zero perimeter crossings |

# **4\. User Interface & Ease-of-Use Features**

## **Drag-and-Drop Mesh Import**

Users can drag single or multiple mesh files (STL, 3MF, OBJ) directly into the native Wayland viewport. The engine ingests files asynchronously, performs instant geometry validation (finite coordinates, a bounded package, a non-empty model), and aligns the part to the plate. It does not repair a non-manifold mesh; a damaged mesh is reported.

## **Streamlined Controls**

The primary control panel avoids deep menus. It keeps four mission-critical selectors and one global automation switch visible, and adds a Paint row and a Calibrate dialog for targeted work:

* Machine Selector: any machine profile in the config directory (the examples ship Bearpole, Klipper delta, and 3DLS, Marlin Cartesian).
* Material Selector: PLA, PLA+, PETG, ASA, or TPU.  
* Preset Selector: Fast Draft, Functional, Strong, or Fine Detail.  
* Smart Auto-Prepare: Toggle switch that scores the 24 proper orientations and packs the plate. It does not choose infill or make supports; infill follows the material and the preset, and supports follow the **Tree supports** switch.

## **Direct Upload to Machine**

* Moonraker Integration: Fully integrated network pipeline for Bearpole. Provides a one-click "Slice & Send" action with selectable triggers for immediate print execution, pre-flight bed meshing, or upload-only operations.  
* 3DLS Dispatch: streamlined export with three targets only: a local folder (`local_export`), Moonraker, or OctoPrint. There is no serial transport.

## **Live Preview Pipeline**

A multi-threaded, GPU-accelerated layer preview provides immediate feedback prior to dispatch. Color-coded visualizations differentiate inner perimeters, external surfaces, dynamic infill distributions, variable layer interfaces, and organic support anchors.

# **5\. Smart Automation & Geometry Engine**

## **Smart Placement & Auto-Orientation**

Upon model ingestion, the geometry engine evaluates candidate print orientations across three distinct objective functions:

* Support Minimization: Every rotation is scored by the support material it would need. Each overhang triangle adds its area times the mean drop from its three corners and its centroid to the highest upward-facing surface below, with the bed as the lowest surface, so an overhang that rests on the part costs nothing, a 2 mm ledge costs a 2 mm column, and only an overhang over air pays the full height. A part standing tall on a small footprint therefore scores worse than the same part lying down. The unsupported area, then the bed contact, the centre of mass and the height break ties.  
* Bed Adhesion Optimization: Maximizing planar contact area at the base while evaluating the center-of-mass height to prevent mechanical detachment.  
* Support Volume Reduction: Orienting features to allow self-supporting internal bridges over external support structures.

Once oriented, parts are packed onto the target build area using boundary-aware algorithms:

* Bearpole: Radial packing algorithms optimized for circular build plates.  
* 3DLS: 2D bin-packing optimized for rectangular bounding limits.

## **Auto-Selected Best Infill**

`auto` is a per-island solver, not one pattern for the whole model. For each sparse region on each layer the planner measures the island and picks one pattern. It is entirely local: no external model, no library call, no random choice.

Measured per island: area, effective width (four times area over perimeter), and a 2D principal-component fit of the outline that gives the aspect ratio and the principal angle.

* Thin ribs (effective width at or below 4.5 bead widths): `Rectilinear`, turned to the principal angle so the lines run along the rib.  
* Elongated arms and brackets (aspect ratio at or above 2.2, or effective width at or below 8 bead widths): `CrossHatch` on the principal angle. Cross-Hatch cuts every line of the second direction one bead width clear of each crossing, so no bead is laid twice.  
* Large bulk cores (at least 400 mm^2 with aspect ratio below 1.8): `AdaptiveCubic`, or `Lightning` while the `draft` preset is active. Lightning pairs a sparse support skeleton with a denser top band, reducing material and print time without leaving the skin floating. This is a skeleton approximation, not a full PrusaSlicer Lightning port.  
* Everything else, including medium isotropic hubs: `Gyroid`, which gives uniform strength in every direction with no internal wall collisions.

An explicit pattern always wins over `auto`. The result is deterministic: the same mesh, profile and preset give the same patterns in the same island order. Every layer writes one `; AUTO_INFILL:` comment that lists the patterns chosen and the island count for each.

## **Variable Layer Height (Adaptive Slicing)**

SliceBear evaluates the local surface slope (delta Z / delta XY) across the entire boundary representation of the mesh:

* Shallow Curvature & Domes: Automatically scales down to minimal layer heights (down to 0.08mm) to eliminate stair-stepping artifacts.  
* Vertical Planar Shells: Automatically expands layer heights up to 0.28mm to drastically reduce print times.  
* Transition Smoothing: Employs mathematical transition constraints to prevent sudden volumetric flow spikes across adjacent layers.

## **Organic (Tree) Supports & Smart Support Selection**

* Overhang Evaluation: Geometric scan detecting unsupportable downward-facing polygons, cross-referenced with material bridging capabilities. Self-supporting arches and linear bridges are excluded from support generation.  
* Collision-Free Tree Branching: Generates organic tree structures that route cleanly around model perimeters, anchoring exclusively to the build plate wherever mathematically feasible.  
* Contact Interface Optimization: Uses material-dependent interface separation gaps (e.g., larger air gaps for PETG, dense flat interfaces for PLA) to provide effortless breakaway performance and immaculate surface finishes.
* Contact Pad Rule: A tree with no room for a trunk is dropped unless it stands on the bed or a painted mark forces it, so a small ledge cannot print a dense pad on the part.
* Painted Enforcers and Blockers: The viewport paints support faces green or red. A support mark forces a tree under the face and turns the support pass on; a blocker removes support from the column below the face.

# **6\. Technical Architecture & Development Roadmap**

## **System Architecture**

The application is strictly divided into two discrete components:

* `slicebear-core`: Pure Rust headless slicing engine exposing an API and CLI interface. Free of GUI dependencies; manages linear algebra, polygon operations, kinematic mapping, and G-code generation.  
* `slicebear-ui`: High-performance Linux GUI built with `eframe` and `egui`, interfacing with `slicebear-core` via message-passing channels to ensure the render thread never blocks during slicing.

## **Core Processing Pipeline**

1. Mesh Loader: Parsing via `stl_io`, a custom OBJ triangulator, and a custom 3MF ZIP/XML extractor with unit, build-item and component-transform handling.  
2. Geometry Automation: Auto-orientation analysis and circular/rectangular build plate nesting.  
3. Adaptive Z-Slicer: Triangle-plane intersection producing raw polygonal layer slices with adaptive Z-spacing.  
4. 2D Boolean & Offset Engine: Perimeter generation, gap filling, and inset operations using `i_overlay` only.  
5. Support Routing: Collision-aware 2D tree regions generating organic trunks, contact pads and interface nodes.
6. Infill & Path Synthesis: Domain-specific infill generation, travel path optimization, and seam placement.  
7. Machine-Aware Emitter: Dynamic velocity, acceleration, CPAP cooling, extrusion formatting, and a Klipper/Marlin-labelled header for any profile.  
8. Network Sender: Opt-in payload dispatch via Moonraker/OctoPrint HTTP APIs or a local-folder export. Slicing itself stays offline.

## **Phased Milestones**

### **Phase 1: Headless Core MVP**

* Implement STL and 3MF import pipelines.  
* Deliver fixed layer slicing, perimeter offsetting, and standard infill patterns.  
* Structure baseline TOML engine profiles for the five core materials.  
* Build G-code emission for Cartesian and delta machines on either Klipper or Marlin (the examples are Bearpole and 3DLS), including the delta cone envelope check.

### **Phase 2: Adaptive Slicing & Machine Integration (Implemented)**

* Surface-slope variable layer height: fine layers on shallow/horizontal faces, coarse layers on vertical shells, bounded transitions, and a fixed top plane. Opt in with `--adaptive` or `[print].adaptive_layer_height`.
* Dynamic auto-infill: `auto` selects and orients the pattern of each island from its own geometry on every layer (tilted rectilinear, tilted cross-hatch, gyroid, adaptive cubic, or lightning on the draft preset). The rule is in the section above; an explicit pattern still wins.
* CPAP overhang cooling: paths over the previous layer's absent material receive the configured `overhang_boost_pct`; the existing floor/cap ESC mapping remains. The boost is per segment, and `[cooling].fan_lead_time_ms` starts the blower on the path before the overhang when that path is long enough.
* Opt-in dispatch: audited G-code can be copied to a local folder, uploaded to Moonraker, or uploaded to OctoPrint, with optional wake and start. API keys come only from the environment. Plain slices remain offline and fixed-layer by default. The desktop app adds a **Printer** block: it names the destination, polls the printer state every ten seconds through `dispatch::status`, and sends the last slice with one press.

### **Phase 3: GUI & Smart Placement (Implemented in v1.2.0)**

* Construct the native `eframe`/`egui` desktop application under Wayland.  
* Implement viewport drag-and-drop file ingestion and real-time toolpath rendering.  
* The layer preview colours moves by role, by melt rate against the file's flow ceiling, or by the cooling fan in force, with a legend that follows the selected mode.  
* Deploy auto-orientation scoring and circular/rectangular multi-part plate packing.

Status: `slicebear-ui` provides asynchronous STL/OBJ/3MF import, placement scoring over the 24 proper axis-aligned rotations, Cartesian/delta packing, and a layer-selectable preview of the audited G-code. The preview is generated after slicing (the emitter writes one audited program), not by a second geometry pipeline. Support-volume scoring and organic tree synthesis remain Phase 4.

### **Phase 4: Organic Supports (Implemented; Print Validation in Progress)**

* Implement overhang angle classification and bridge detection routines.  
* Develop collision-free organic tree support generation.  
* Implement material-specific support interface layering and clean breakaway calibration.

Current implementation status: the core pipeline can classify layer overhang deltas,
exclude narrow bridge-like regions, generate tapered tree support regions, subtract model
geometry, and emit support toolpaths. Support generation can be enabled in a machine profile,
with `slicebear slice --supports` (or `--no-supports` to force them off), or from
the desktop controls. The material
`support_z_gap_mm` sets the contact clearance. `support_interface_layers` and
`support_interface_spacing_mm` produce dense, material-tuned contact layers with their own
`support-interface` toolpath role. A tree with no room for a trunk is dropped unless it
stands on the bed or a painted mark forces it. The desktop viewport adds Support, Blocker
and Erase brushes: a support mark forces a tree under the face and turns supports on, and a
blocker removes support from the column below. Remaining work is physical print validation on the example machines.

### **Additional Implemented Features**

* **G-code thumbnails:** every slice and calibration tower writes 32x32, 48x48 and 300x300
  PNG thumbnails in the PrusaSlicer header block that Mainsail, Fluidd and KlipperScreen read.
* **Calibration towers:** `slicebear calibrate temp|pa|flow` writes a standalone tower from
  the selected profile. `--result` writes the measured value back to the material,
  `[extruder.pressure_advance].outer_wall` (Klipper) or `linear_advance_k` (Marlin).
* **Print estimates:** the G-code header, CLI summary and desktop app report the estimated
  time, filament mass and rough material cost. Start and end macros and heating are excluded.
* **Sequential printing:** `[print].sequential = true` or `--sequential` prints each packed
  part to full height before the next one. Every part except the tallest must fit under
  `motion.gantry_clearance_mm`; tree supports are rejected in this mode.
* **Ironing:** `[print].ironing = true` or `--ironing` adds a low-flow pass over exposed top
  skins.
* **Mesh diagnostics and auto-repair:** `mesh_repair.rs` detects and repairs broken meshes
  before slicing (vertex weld, degenerate/duplicate removal, consistent winding, boundary
  hole fill, outward shell orientation). Clean manifolds stay untouched. `--no-repair`
  skips the pass; the desktop app shows **OK** / **Repaired** / **! Mesh** badges and a
  **Repair mesh** action. `Mesh::write_binary_stl` writes a deterministic binary STL;
  `slicebear repair <in> -o <out>` and **Export STL...** expose it in the CLI and UI.

