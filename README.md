# SliceBear

Fast, deterministic, zero-bloat 3D slicer written in Rust. Built for custom printer fleets with a "Drop, Pick, Print" workflow.

Part of the Bear-series desktop suite alongside ImageBear, CutBear, and Kodiak.

## Core Goals
- Native Linux desktop app (Rust / eframe / egui / Wayland) with a headless CLI core (`slicebear-core`)
- Hardware-tuned TOML profiles (Bearpole Klipper Delta, 3DLS Marlin Cartesian)
- Built-in material presets: PLA, PLA+, PETG, ASA, TPU
- Smart placement, auto-infill, variable layer height, and organic supports
- Direct Moonraker upload and local export

## Documentation
- [Goals and Features Specification](docs/SPEC.md)
- [Build Instructions](INSTRUCTIONS.md)

## Author
Morgan Lowe & Aureus K'Tharr
