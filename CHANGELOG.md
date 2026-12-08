# Changelog

All notable changes to SliceBear are recorded here. Releases are tagged from
`main`; the GitHub release page carries the same entries with download links and
checksums.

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
