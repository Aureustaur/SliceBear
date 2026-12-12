# SliceBear project state

Date: 2026-12-12 (UTC)
Branch: `main`, 2 commits ahead of `origin/main` (not pushed)
Version: 1.11.0
Last release commit: `770602f fix(support): drop contact pads that print on the part`

## What the project is

SliceBear is a deterministic slicer in Rust. It turns STL, OBJ and 3MF meshes into
G-code for any machine you describe in TOML: delta or Cartesian, Klipper or Marlin.
The core (`slicebear-core`) has no GUI code, so the command line (`slicebear`) and the
desktop app (`slicebear-ui`) use the same pipeline. All work is local; there is no
account, no network call and no telemetry.

Phases 1 to 3 are done: core and CLI, adaptive slicing and dispatch, and the native
desktop app with placement. Phase 4 supports are implemented: overhang
classification, collision-aware tree regions, contact pads, contact roofs, and paint
enforcers and blockers. Physical print validation remains.

## The feature batch in this commit

- **Contact pads** (`770602f`). A tree with no room for a trunk is dropped unless it
  stands on the bed or a painted mark forces it. This removes the dense pads that
  printed on the part under a small ledge. The fix was checked on the Lion part
  (0 pad points, down from 7 009) and the CPAP motor mount (0, down from 338).
- **Paint support.** The 3D view has a Paint row with Support, Blocker and Erase
  brushes. Painted faces are tinted green or red. A support mark forces a tree under
  the face, even over a bridge, and turns the support pass on. A blocker removes
  support from the column below the face. Paint and place-on-face modes are mutually
  exclusive.
- **G-code thumbnails.** Every slice and calibration tower writes 32x32, 48x48 and
  300x300 PNG thumbnails in the PrusaSlicer `; thumbnail begin WxH <length>` block.
  The picture is an isometric render of the planned toolpaths.
- **Calibration towers.** `slicebear calibrate temp|pa|flow` uses the selected
  machine, material and preset: bed centre, temperatures, fan curve, pressure
  advance, speed and flow limits, and start/end macros. Temperature bands wait with
  `M104` and `M109`. The max-flow tower widens the test bead so the sweep can reach
  the flow limit at the machine's maximum print speed. `--result` and **Write result
  to profile** save the measured value: temperature to the material, max flow to the
  material override, Klipper PA to `[extruder.pressure_advance].outer_wall`, Marlin
  linear advance to `linear_advance_k`. The writer keeps comments and restores the
  old file if validation fails.
- **Sequential printing.** `[print].sequential = true` or `--sequential` prints each
  packed part to full height before the next one. Parts are sorted shortest first.
  Every part except the tallest must fit under `motion.gantry_clearance_mm`; the
  slicer rejects the plate otherwise. Tree supports are rejected in this mode.
- **Estimates.** The G-code header, CLI summary and desktop app report estimated
  time, filament mass and rough cost. Every move gets one acceleration ramp at each
  end; sloped and spiral hop segments run at cruise. Start/end macros and heating are
  excluded. Material keys: `density_g_cm3`, `cost_per_kg`, `currency`.
- **Ironing.** `[print].ironing = true` or `--ironing` adds a 0.1 mm, 10 % flow pass
  over exposed top skins.
- **Kept settings.** The app writes the machine, material, preset, Quick settings,
  preview options and modified Print Settings to `$XDG_CONFIG_HOME/slicebear/ui.toml`,
  and restores them on the next start. A removed profile falls back to the default; a
  failed catalog load keeps the saved choice.
- **App and infrastructure.** The desktop app is split into `app/settings.rs` and
  `app/calibration.rs`. CI checks release metadata and the workspace on macOS and
  Windows. The release workflow keeps the tag checks.
- **Docs.** README, SPEC, PRINTERS and CHANGELOG describe the new features and
  profile keys.

## Checks

```bash
cargo fmt --all -- --check
cargo clippy --locked --workspace --all-targets -- -D warnings
cargo test --locked --workspace
bash scripts/check-release-metadata.sh
```

Last run on this tree: fmt clean, clippy clean, 365 tests pass in 7 suites
(226 core library, 53 pipeline, 61 UI, 8 CLI, 11 config reconciliation, 4 examples,
2 repository; no doc tests). The release metadata check agrees on v1.11.0.

Earlier support work measured the Lion part at 71.0 % rim cover in the first
0.15 mm, 7.5 % bare area and 105.6 m of contact line. Those numbers predate the
contact-pad fix; measure again before comparing.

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
4. Import cycle. `roof.rs` imports `chain_segments` and `infill_path` from
   `planner.rs`, and `planner.rs` calls `roof_paths`. Move `chain_segments` to
   `infill.rs` and put `infill_path` beside `PlannedPath`.
5. Two test homes. Four roof tests drive `plan()` and stay in `planner.rs`; four
   call the roof functions and live in `roof.rs`. Decide which file owns roof
   behaviour before the next roof change.
6. Old status file. `status.md` describes v1.8.0 and stays untracked and ignored;
   this file is the current record.

## Next steps, in order

1. Print a part with a painted support enforcer and a blocker. Check breakaway and
   the surface finish at the pad.
2. Print two small parts in sequential mode on the 3DLS and confirm the gantry
   clearance and the lift between parts.
3. Validate calibration write-back on both firmware targets: Klipper pressure
   advance on Bearpole and Marlin linear advance on the 3DLS.
4. Slice a second support model and record the rim and bare numbers next to the
   Lion part.

## Standing rules

- Commit only when the owner asks. Never stage the untracked STLs in `tests/`,
  `status.md` or `reference/`.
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
