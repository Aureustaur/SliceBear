# SliceBear project state

Date: 2026-12-16 (UTC)
Branch: `main` at `53316e0`; v1.23.0 is released; worktree adds roadmap items 1.3, 1.4 and 1.5
Version: 1.23.0 (tag `v1.23.0` pushed; the release workflow publishes from the tag)
Last batch commit: `ci: drop macOS build jobs` (`53316e0`)
Local install: `~/.local/bin/{slicebear,slicebear-ui,slicebear-import}` (rebuilt and installed from v1.23.0)
Since v1.22.0 (now in v1.23.0): adds native 3D mesh diagnostics and automatic repair in `slicebear-core`, `--no-repair` on the CLI, mesh health badges and **Repair mesh** in the desktop app, and **Auto-repair meshes** toggles; a code review fixed false repair reports, moved per-part repair before object/paint metadata, surfaced unfixable mesh issues, and hardened concave hole filling.

## Roadmap item 1.2: Split to objects

`7f6461c` is on `main` and pushed. It finishes roadmap item 1.2 and includes the manual-repair notice fix.

- **Core.** `split_components(mesh)` in `mesh_repair.rs` reuses the repair connected-component topology. It returns one `Mesh` per shell, ordered by the first triangle in the input, and keeps the original triangle coordinates. It is exported from `slicebear-core` and as `Mesh::split_components`. `split_components_indexed` also returns the source triangle indices for each piece.
- **Desktop app.** **Split to objects** is in the Models list context menu and the 3D viewport right-click menu. It replaces one model with numbered pieces (`name (1/N)`), keeps support paint on each piece, and supports one-step **Undo** and **Redo** (Ctrl+Z / Ctrl+Y), as do remove and clear.
- **Repair notice fix.** Manual mesh repair now replaces a stale load error notice with the repair summary.
- **Tests added.** Core: `split_components_separates_disjoint_shells_in_input_order`, `split_components_keeps_a_single_shell_whole`. Pipeline: `split_components_separates_multi_body_mesh_and_packs_cleanly`. UI: `split_loaded_model_keeps_geometry_and_paint`, `split_models_replaces_one_part_and_undo_restores_it`, `model_undo_and_redo_round_trip_remove_and_clear`, `split_models_ignores_a_single_shell`.
- **Checks.** A headless run on a virtual display checked the `OK` / `! Mesh` / `Repaired` badges, both repair paths, and the **Auto-repair meshes** toggle. CI run [49591685214](https://github.com/Aureustaur/SliceBear/actions/runs/49591685214) passed all jobs.

## Roadmap item 1.5: Export repaired or split STL

`Mesh::binary_stl` and `Mesh::write_binary_stl` in `mesh.rs` write deterministic binary STL. The export uses a fixed 80-byte header, preserved triangle order, winding-based normals, little-endian f32 values and zero attribute bytes. The same mesh always produces the same bytes.

- **Desktop app.** **Export STL...** is in the Models list context menu and the part right-click menu. It opens the shared export prompt, filters the file browser to `.stl`, adds the `.stl` extension when missing, and reports export errors in the prompt. When the part is packed, it exports the current placed and transformed mesh; otherwise it exports the repaired or split source mesh.
- **CLI.** `slicebear repair <in> -o <out>` loads STL, OBJ or 3MF, runs the same repair pass as slicing, prints the model, repair and output summary, and writes a binary STL. Optional 3MF export is not included.
- **Docs.** README, `docs/PRINTERS.md` and `docs/SPEC.md` describe the repair command, the export action and the deterministic binary format.
- **Tests added.** Core: `binary_stl_export_is_deterministic_and_round_trips`. CLI: `the_repair_command_parses_input_and_output`, `repair_command_writes_a_manifold_binary_stl`. UI: `stl_export_target_adds_stl_and_writes_a_manifold_mesh`, `stl_export_name_uses_a_clean_split_label`.
- **Checks.** fmt, clippy with `-D warnings`, and the workspace tests passed locally.

## Roadmap item 1.4: XY hole, XY contour and elephant-foot compensation

`[print]` in `config.rs` adds `xy_hole_compensation_mm` and `xy_contour_compensation_mm` in `-1 .. 1` mm and validates `elephant_foot_compensation_mm` in `0 .. 1` mm. Positive hole compensation enlarges holes; positive contour compensation enlarges outer contours. `geom::offset_outer_and_holes` offsets outer contours and holes independently and keeps a shape's original outline if an offset would erase it.

- **Planner.** XY compensation applies on every layer. Elephant-foot compensation applies to the first printed layer only, insetting outer walls and expanding holes. Overhang classification uses the XY-compensated contours without the first-layer inset so normal edges do not become false overhangs.
- **CLI and desktop app.** `Overrides` carries all three values. CLI flags are `--xy-hole-compensation`, `--xy-contour-compensation` and `--elephant-foot-compensation`. The Print Settings page has matching sliders with validation, reset and profile save support.
- **Tests added.** Core: `outer_and_hole_offsets_are_independent`, `hole_offset_grows_the_hole_without_moving_the_outer_contour`, `an_offset_that_would_erase_a_thin_part_keeps_it`, `xy_compensation_moves_outer_contours_and_holes_independently`, `elephant_foot_compensation_expands_first_layer_holes_only`, `compensation_settings_are_validated`. CLI: `the_compensation_flags_parse_positive_and_negative_values`. UI: the print-save test checks all three keys.
- **Checks.** fmt, clippy with `-D warnings`, and the workspace tests passed locally.

## Roadmap item 1.3: Mirror and non-uniform scale

`PartTransform` in `crates/slicebear-ui/src/transform.rs` now has `scale_xyz: [f64; 3]` and `mirror: [bool; 3]`. Mirror and scale act on the local axes before rotation, then rotation applies X, Y, Z. `transformed_part` flips triangle winding when an odd number of axes are mirrored, so normals, overhang sampling and signed volume stay outward.

- **Desktop app.** The Transform panel has Scale X/Y/Z fields with a **Lock uniform scale** toggle (on by default) and **Mirror X / Y / Z** toggles. The viewport right-click menu has **Mirror X / Y / Z** actions. The scale gizmo scales all three axes, and its drag readout shows separate percentages when the scales differ.
- **Tests added.** `non_uniform_scale_changes_each_axis_before_rotation`, `mirror_flips_winding_only_for_an_odd_number_of_axes`.
- **Checks.** fmt, clippy with `-D warnings`, and the workspace tests passed locally.

## Release v1.23.0

Tag `v1.23.0` adds:

- **Native 3D mesh diagnostics and auto-repair.** `slicebear-core/src/mesh_repair.rs` runs a deterministic five-pass pipeline: weld micro-crack vertices (`5e-5` mm), remove degenerate/duplicate triangles, propagate consistent winding, fill boundary holes (tri/quad/ear-clipped polygons), and orient closed shells outward. Clean manifolds take a no-op fast path and keep byte-identical G-code.
- **Repair before plate metadata.** `slice_mesh`, `slice_packed`, `slice_plate` and `slice_plate_painted` repair geometry before merging parts and building object bounds and painted faces. Unfixable defects are reported instead of hidden.
- **CLI.** `--no-repair` skips the pass; the post-slice report prints the repair summary (`repaired   ...`) or the remaining mesh issues.
- **Desktop app.** Models list health badges (`OK` / `Repaired` / `! Mesh`), **Repair mesh** in the right-click part menu (warns when support paint is cleared), and **Auto-repair meshes** in Quick settings, Settings and saved UI preferences.

### Code review fixes in this release

- `repair()` no longer reports applied changes when it returns the input untouched (all-degenerate mesh).
- Plate slices repair each part before `objects::from_parts` and painted-face capture, so object tags and paint match the sliced geometry.
- Non-manifold or otherwise unfixable meshes now surface diagnostics in the CLI report and slice `SliceReport.mesh_repair` instead of falling silent.
- Concave quad/polygon hole caps always ear-clip; the fan fallback is limited to convex loops so it cannot emit overlapping or outside caps.
- Manual UI repair warns when it clears support paint.
- Added pipeline tests: broken-cube heal, `--no-repair` opt-out, clean-mesh byte-identical output, and plate repair preserving object tags.

Since v1.21.0 (in v1.22.0): added runtime per-spool calibration overrides in `slicebear-core`, pre-slice overhang heatmap (`H`), right-click part context menu, ~140 ms cubic-ease camera transitions, streamlined Slice → Save to Drive / Send to Printer footer (removing automatic save-to-path output), and per-machine filament spool calibration (`[spools.machines.<machine_id>]`) synced with BenchBear `v1.9.0`.
Since v1.19.0 (in v1.21.0): overhauls first-layer reliability, organic tree supports, and solid skin backing; adds the Printer × Material best-practices matrix (`docs/BEST_PRACTICES.md`); upgrades the 3D viewport with GPU rendering, interactive transform gizmos, smart plate packing, and a circular 6-axis 3D orientation gizmo.

## Release v1.22.0

Tag `v1.22.0` is on `c57bd2c` and pushed ([v1.22.0](https://github.com/Aureustaur/SliceBear/releases/tag/v1.22.0)). Adds:

- **Per-machine filament spool calibration & BenchBear sync.** Stores spool defaults plus `[spools.machines.<machine_id>]` overrides in `filament.toml`, applies them at runtime in `slicebear-core` `Overrides`, adds a **Printer scope** selector in the **Spools** editor and `Spool tuning (<machine_id>)` indicator in the Plater sidebar, and writes Calibrate / Quick Tune results to the active spool + printer scope.
- **Streamlined Slice → Save to Drive / Send to Printer.** Stages slices in a managed temp directory and replaces auto-save-to-path with **Slice** → **Slice again**, **Send and print immediately**, **Save to Drive**, and **Send to Printer**.
- **Model viewport & overhang heatmap.** Adds the pre-slice **Overhangs** heatmap (`H`), right-click part menu, and smooth ~140 ms cubic-ease camera transitions.

## Release v1.21.0

Tag `v1.21.0` is on `95c810d` and pushed ([v1.21.0](https://github.com/Aureustaur/SliceBear/releases/tag/v1.21.0)). Delivers the first-layer reliability overhaul, organic tree supports & solid skin updates, Printer × Material starting best practices (`docs/BEST_PRACTICES.md`), GPU 3D viewport with interactive gizmos, and the circular 6-axis orientation gizmo.

## Release v1.19.0

Tag `v1.19.0` is on `a66d91d` and pushed. The release workflow run
[49072332694](https://github.com/Aureustaur/SliceBear/actions/runs/49072332694)
passed tests on Rust 1.88 and stable, built Linux x86_64, macOS aarch64 and
Windows x86_64, and published
[v1.19.0](https://github.com/Aureustaur/SliceBear/releases/tag/v1.19.0).
The page has the three archives and their SHA256 files. The release adds the
Setup & Tune guide, labels the shipped profiles as examples, and syncs the
Bearpole calibration.

## This batch: roadmap done, example profiles and the Bearpole sync

`7c886cc` is on `main` and pushed. The same 15-commit batch finishes roadmap
items 5 to 10.

- **Bearpole calibration sync.** The shipped profile takes the active
  calibration: `max_z_mm` 336.999 mm, `cone_start_z_mm` 298.024 mm, tower
  endstops 338.423 / 338.110 / 336.999 mm and a 14.1 mm3/s flow cap. The
  machine, calibration, pipeline and UI tests follow the new numbers, and the
  README flow cap follows too.
- **Example profiles.** The two shipped profiles, the README and the docs now
  call Bearpole and 3DLS examples only. The app shows "Shipped example profile"
  under the machine picker while the active file matches the build; a save
  removes the line. A headless run on a virtual display checked both states.
- **Config-folder docs.** The README lists the order the desktop app uses:
  `SLICEBEAR_CONFIG_DIR`, `./configs`, `configs` next to the binary,
  `$XDG_DATA_HOME/slicebear/configs` (or `~/.local/share/slicebear/configs`),
  then the build-tree fallback.
- **Roadmap finish.** Items 5 to 10: split fan counters, the release metadata
  check, `--no-supports`, the tree-key table, the `status.md` removal and the
  shared config test helper.

The push ran GitHub Actions. The installed UI build has the new profile and the
example marker.

## This batch: v1.18.2, Moonraker ready wait and the Bearpole sync

Two changes ship in v1.18.2, after the v1.16.0 follow-ups above.

- **Moonraker ready wait.** `de921dc` makes a send with auto-start poll
  `/printer/info` until klippy reports ready, and only then calls
  `/printer/print/start`. Before, the start could race a restart or a firmware
  retry.
- **Bearpole SAVE_CONFIG sync.** `1dd3b7c` takes the new tower endstops
  (338.298 / 337.985 / 336.874 mm), so `max_z_mm` is 336.874 and
  `cone_start_z_mm` is 297.899. The PLA baseline caps flow at 13.5 mm3/s and
  gives the VESC CPAP turbine 650 ms to spin up. The calibration flow tower now
  starts at 8.0 and ends at 16.0 for that limit. The machine, calibration,
  pipeline and UI tests follow the new values.

`main` and the tag `v1.18.2` are pushed (`de921dc..c3d877b`). The local install was
refreshed from `target/release` before the tag.

## This batch: v1.16.0, fan fixes and the polymer picker

The PrusaSlicer parser read `cooling = 0` as "no part cooling" and wrote a 0-0 fan
band, so imported PETG printed with the fan off; the band is now read either way,
and `bridge_fan_speed = 0` means "no separate bridge speed" instead of "no air at a
bridge". Bridge marking only tested the points of a solid infill path, and a
scanline keeps its points on the supported rim, so no path was ever marked and
`bridge_fan_pct` never reached the G-code; the marking now samples the middle of
every segment, needs 0.4 mm of open air, and the fan takes the bridge value on the
run that crosses the air. The Filaments page has a Polymer row (PLA, PETG, ABS /
ASA, TPU) that writes into the base `[materials.<id>]` table, never into a machine
override.

## After v1.16.0

Four follow-ups are done, each in its own commit.

- **Bridge fan test.** `a_bridge_prints_the_bridge_fan_value` lowers the PLA
  bridge fan to 60 % on a copy of the config and checks that every bridge
  section prints `M106 S153`. It fails when `path_fan` ignores the bridge flag:
  the run then shows the layer fan, S127 on that layer.
- **Bridge fan hold.** After a span the fan stays at the bridge value for up to
  1 s, so the blower does not drop and spin up again between neighbours. A cap
  on a stem went from 64 fan commands to 6. The tunnel's 18 spans print one
  after another, so its fan commands do not change.
- **Cooling warning.** The importer adds a caution when the vendor profile has
  `cooling = 0` and keeps a fan band, and names the band. The reference bundle
  notes Lion PETG at 30-100 % and Lion ABS at 0 %.
- **Bridge rule in the docs.** `docs/PRINTERS.md` states solid infill only, the
  0.4 mm minimum and the 1 mm roof result, and that a vendor
  `bridge_fan_speed = 0` means the maximum.

Bridge result: a 1 mm roof over a tunnel prints one span, because only the strip
over the gap is solid and its lines start on the rim. A 0.6 mm roof on the same
tunnel prints 18 spans. The bridge check still needs a solid path that touches
supported material.

## This batch: v1.15.0, the importer ships

`slicebear-import` now reaches every install: it is in the release archives and in
`scripts/install-local.sh`, and the desktop app's Printers tab runs an import in
process, writes into the active config directory and lists every note. A new test
holds imported machine TOML to the rule that no SliceBear-only key may be written,
and it fails when the emitter writes one. The melt model takes the polymer from the
material (`polymer` in `materials.toml`: `pla`, `petg`, `abs_asa`, `tpu`) for the
thermal reservoir, the dynamic temperature window and the calibration flow tower.
By decision the two reference profiles still carry no `[traits]`, so the Stage 11-12
passes stay off until the Mod Wizard measures the hardware.

## This batch: per-island Auto infill (v1.14.0)

`InfillPattern::Auto` now reaches `planner::plan` and is solved per island on each
layer: thin ribs (effective width <= 4.5 bead widths) get `Rectilinear` turned to the
principal angle; arms (aspect >= 2.2 or width <= 8 beads) get `CrossHatch` on that angle;
bulk cores (>= 400 mm2, aspect < 1.8) get `AdaptiveCubic`, or `Lightning` on the draft
preset; the rest get `Gyroid`. Every layer writes one `; AUTO_INFILL:` comment. The
100 mm cube at `functional --infill-pattern auto` produced 493 summaries with cubic,
gyroid and crosshatch all chosen. The desktop app offers `Auto` first in the Print Settings
pattern list, and the CLI accepts `--infill-pattern auto`.

## After v1.14.0: the importer is in the workspace

`crates/slicebear-import` is now the fourth workspace member, so the root fmt,
clippy and test commands cover it. It had stopped compiling because the config
schema grew: ten initializers in `reconcile.rs` were missing fields, and three
clippy lints were also there. Each new field takes the value a profile gets when
it omits the key, so an imported profile stays silent about what the vendor
bundle does not describe. Its 17 tests pass, and a real import of
`reference/PrusaSlicer_config_bundle_wake-v2.ini` with
`--klipper reference/printer_updated-v2.cfg` reports 3 machines and 6 materials.
`scripts/package-release.sh` now copies three binaries by name, and the release
workflow starts `slicebear-import` from the unpacked archive, so the next tag is
the first whose downloads carry the importer.

## What the project is

SliceBear is a deterministic slicer in Rust. It turns STL, OBJ and 3MF meshes into
G-code for any machine you describe in TOML: delta or Cartesian, Klipper or Marlin.
The core (`slicebear-core`) has no GUI code, so the command line (`slicebear`) and the
desktop app (`slicebear-ui`) use the same pipeline. All work is local; there is no
account, no network call and no telemetry.

Phases 1 to 3 are done: core and CLI, adaptive slicing and dispatch, and the native
desktop app with placement. Phase 4 supports are implemented: overhang
classification, collision-aware tree regions, contact pads, contact roofs, and paint
enforcers and blockers. Stages 9 to 12 are implemented and opt-in: firmware
introspection and drift, the `[traits.*]` hardware schema, and the physics solver
pipeline. Physical print validation remains.

## The v1.13.0 batch

A usability and accessibility pass over the desktop app, plus the core fixes found
in the review of v1.12.1.

- **Light theme.** The logo wordmark, muted text and disabled labels follow the
  theme palette, so the light theme is readable. The logo has a light variant.
- **Accessibility.** Screen-reader bridge, a text scale, a second cue on painted
  faces, and the printer error shown inline instead of only in a tooltip.
- **Save scope.** Each settings page names the file and section it writes, keeps a
  `.bak` copy and validates the profile. A new profile refuses an id that exists.
- **Settings.** Each card shows the common rows first, folds the rest behind
  **Advanced**, has **Reset**, and the pages can be searched.
- **Shortcut sheet.** **F1** lists every shortcut, from the same table the key
  handler reads.
- **Slice again.** The primary footer action stays after a slice. Export and Send
  are secondary, and Send is disabled while the printer is offline.
- **Wording and units.** One save verb, `°C`, `mm³/s`, `°` and `mm²`, and save or
  error messages on all four tabs.
- **Clean start.** A restored session no longer shows an unsaved marker before an
  edit.
- **Core.** Weld-time flow reaches the extrusion or is removed, preset blocks are
  validated even when the base profile is not, a broken profile is reported instead
  of dropped, and the orientation order is deterministic.
- **Docs.** README, SPEC, PRINTERS and CHANGELOG describe the real shortcuts, the
  real schema (`[seam]`, `[probe]`, `[traits]`) and the real dispatch targets.

## Checks

```bash
cargo fmt --all -- --check
cargo clippy --locked --workspace --all-targets -- -D warnings
cargo test --locked --workspace
bash scripts/check-release-metadata.sh
```

v1.23.0 tree: **539** tests in 12 suites (11, 324, 12, 4, 61, 2, 5, 0, 12, 6, 102, 0; no doc tests). fmt, clippy with `-D warnings`, the workspace tests, the release metadata check, and the local install all passed before the tag.

Current worktree after `53316e0` plus items 1.3, 1.4 and 1.5: **560** tests in 12 suites (14, 333, 12, 4, 62, 2, 5, 0, 12, 6, 110, 0; no doc tests). fmt, clippy with `-D warnings`, and the workspace tests passed locally. CI run 49604081138 passed for `53316e0`.

The metadata check also compares the README badge, the README intro line and the
four workspace entries in `Cargo.lock` with the version in `Cargo.toml`.

Last full run before this batch (v1.12.1 tree): fmt clean, clippy clean, 397 tests
pass in 7 suites (8, 258, 11, 4, 53, 2, 61; no doc tests). The release metadata
check failed on that tree because it had no `## v1.12.1` section.

Test count for the v1.13.0 tree: **408**. This file was written while other edits to
the same tree were still in progress, so no test run from that moment describes the
finished batch. The final run is recorded in the commit message and the release
notes.

v1.16.0 tree: **435** tests in 11 suites (8, 267, 11, 4, 53, 2, 5, 0, 10, 6, 69; no
doc tests). fmt, clippy with `-D warnings`, the release metadata check, a `--locked`
release build and the unpacked Linux archive all passed before the tag.

v1.18.2 tree: **447** tests in 13 suites; no doc tests. fmt, clippy with
`-D warnings`, the release metadata check (`GITHUB_REF_NAME=v1.18.2`), a `--locked`
release build and the install to `~/.local/bin` all passed before the tag. The tag
and the branch are pushed.

Post-roadmap tree (`7c886cc`): **457** tests in 13 suites; no doc tests. fmt,
clippy with `-D warnings`, the release metadata check and `git diff --check` all
passed. The branch is pushed; no tag was made.

## Install on this machine

- `~/.local/bin/slicebear` is the command line binary; the auto-installer keeps it
  current.
- `~/.local/bin/slicebear-ui` is the desktop app; the launcher entry
  `~/.local/share/applications/slicebear.desktop` starts it.
- `/usr/local/bin/slicebear` is a symbolic link to `~/.local/bin/slicebear`, so the
  system copy cannot go stale. It needs root only if the link itself changes.
- A user service (`slicebear-local-install.path`) watches
  `target/release/slicebear` and `target/release/slicebear-ui`. A finished build is
  copied within a few seconds.
- The global git hook (`~/.config/git/hooks/post-commit`) calls
  `scripts/install-local.sh`, so a commit also updates both copies. There is no
  hook in the repository's own `.git/hooks`; the global hook covers every repo.
- `scripts/auto-install.sh status` shows the state. `pause` and `resume` hold and
  restart automatic installs. The log is
  `~/.local/state/slicebear/auto-install.log`.

## Open issues

1. Physical validation. No support, paint or sequential print has been made. The
   contact-pad fix is checked on G-code from two parts only.
2. One support part. The rim and bare numbers come from the Lion part. A second
   model with a different overhang profile would show whether the gain holds.
3. Narrow strips. Per-point widths cut the under-0.15 mm bare share from 37.8 % to
   17.5 %. A bead thinner than 0.12 mm is not printable, so some strips cannot be
   covered.
4. (decided) `[traits]` stays out of the example profiles, so the Stage 11-12
   passes stay off for Bearpole and 3DLS. The values that drive them are not
   measured on either machine, and the table is the master switch, so one guessed
   value would turn the whole pipeline on for every print. The Mod & Hardware
   Physics Wizard measures them. The melt model now takes the polymer from the
   material (see `polymer` in `materials.toml`), so a profile that does add
   `[traits]` models PETG as PETG.
5. Model view artifact. A plain 100 mm cube shows dark jagged lines across its
   faces in the 3D preview, in both themes. It looks like damage on the part. The
   cause is not found yet; check the depth and edge drawing path.
6. (resolved) `slicebear-import` is now a workspace member and compiles against
   the current schema. See the section above.
7. Two test homes. Four roof tests drive `plan()` and stay in `planner.rs`; four
   call the roof functions and live in `roof.rs`. Decide which file owns roof
   behaviour before the next roof change.
8. (resolved) Old status file. `status.md` is removed, with its `.gitignore`
   line; this file is the only record.

Resolved: the `roof.rs` to `planner.rs` import cycle. `roof.rs` now takes
`chain_segments` from `infill.rs`.

## Next steps

`ROADMAP.md` holds the ranked list. All ten ranked items are done and committed.

The hardware validation work (painted support print, sequential print on the
3DLS, calibration write-back) stays in the "Later" part of `ROADMAP.md` and in
the open issues above.

## Standing rules

- Commit only when the owner asks. Never stage the untracked STLs in `tests/`
  or `reference/`.
- Run fmt, clippy with `-D warnings`, and the workspace tests before a commit.
- Keep a change only if it helps the measured result, or if it changes no output
  (a refactor).
- Write in short, simple English.
- The commit message footer is stripped by the owner's global git hook, so commits
  carry no AI attribution line.

## Commands

```bash
# slice the reference part
slicebear slice --machine bearpole --material pla --preset functional \
  --supports --adaptive -o /tmp/x.gcode "tests/Lion Effector OG rods - 75mm.STL"

# force tree supports off when the profile has them on
slicebear slice part.stl --no-supports -o /tmp/part.gcode

# sequential printing needs one object per part; pack the plate in the desktop app.
# A single CLI model can also run with --sequential.
slicebear slice part.stl --sequential -o /tmp/part.gcode

# write a measured temperature back to the profile
slicebear calibrate temp --machine bearpole --material pla --result 215 \
  -o /tmp/tower.gcode

# update the local install now, or hold it
scripts/install-local.sh
scripts/auto-install.sh pause
scripts/auto-install.sh resume
scripts/auto-install.sh status
```
