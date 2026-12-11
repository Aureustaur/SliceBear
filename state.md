# SliceBear project state

Date: 2026-12-11 (UTC)
Branch: `main`, 4 commits ahead of `origin/main` (not pushed)
Version: 1.9.0
Last code commit: `f22ae3d chore(scripts): install the command line binary too and share the install rule`

## What the project is

SliceBear is a deterministic slicer in Rust. It turns STL, OBJ and 3MF meshes into
G-code for any machine you describe in TOML: delta or Cartesian, Klipper or Marlin.
The core (`slicebear-core`) has no GUI code, so the command line (`slicebear`) and the
desktop app (`slicebear-ui`) use the same pipeline. All work is local; there is no
account, no network call and no telemetry.

Phases 1 to 3 are done and released: core and CLI, adaptive slicing and dispatch, and
the native desktop app with placement. Phase 4 (supports) is in progress. The tree
body, the taper, the contact interface and the contact roof work. Support-volume
scoring and organic branch shaping are still open.

## The commits of this run

1. `d7caf7c` reach the overhang rim and run the spine along a thin strip.
   The roof inset fell from 0.35 to 0.1 line widths, and the roof keeps half a bead
   clear of the model. A strip too thin for a scanline now gets a chord per piece,
   five cuts deep, not one chord.
2. `e83d2b5` cut strip lines clear of the wall and give the roof one owner.
   A strip line is cut where its bead would come within 0.05 mm of the model wall.
   The contact-roof code moved out of `plan()` into `roof_paths`, then into
   `crates/slicebear-core/src/roof.rs` with its helpers and tests.
3. `f22ae3d` install the command line binary too and share the install rule.
   One helper, `scripts/install-lib.sh`, replaces a local binary only when the bytes
   differ. The user service watches both release binaries.

## Measured result

Part: `tests/Lion Effector OG rods - 75mm.STL`, sliced with
`--machine bearpole --material pla --preset functional --supports --adaptive`.
No print was made; the numbers come from the G-code.

| Measure | Before | Spine only | Now |
| :--- | ---: | ---: | ---: |
| Rim covered, first 0.15 mm | 47.1 % | 72.7 % | 59.5 % |
| Band 0.15 to 0.3 mm | 87.3 % | 98.9 % | 98.9 % |
| Bare, no bead within 0.75 mm | 26.4 % | 8.6 % | 16.0 % |
| Bare, strips under 0.15 mm | 29.4 % | 16.0 % | 42.4 % |
| Bare, strips 0.15 to 0.25 mm | 44.6 % | 4.3 % | 7.8 % |
| Bare, strips 0.25 to 0.45 mm | 40.6 % | 0.3 % | 0.3 % |
| Contact line | 103.4 m | 107.7 m | 105.6 m |

Support body stays at 641.2 m. The interface is 105.6 m in 15 694 segments. Slice
time is 15 to 16 s and the G-code has no zero-length moves. A fresh slice of the
committed tree is byte-identical to the measured file.

The cut does not trim the strips: it ends support on the narrowest ones. A line
down the middle of a strip keeps its bead clear of the wall only when the strip is
at least 0.55 mm wide where it touches the wall (twice half a bead plus the
clearance). Strips under 0.15 mm are the worst case: they are 13 points worse than
before any of this work. Strips 0.25 mm and wider keep their cover.

## Checks

```bash
cargo fmt --all -- --check
cargo clippy --locked --workspace --all-targets -- -D warnings
cargo test --locked --workspace
```

Last run: fmt clean, clippy clean at `e83d2b5`, and 298 tests pass in 8 suites
(180 in the core library, 47 in `tests/pipeline.rs`, 46 in the UI crate, 25 across the
CLI and the other core test files, and no doc tests).
The core code did not change after `e83d2b5`; the last commit touches scripts only.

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

### Code structure

1. Narrow strips. Strips under 0.15 mm are 42.4 % bare. They can be covered only by a
   bead no wider than the strip. The support paths carry one width for the whole
   line, so this needs a per-point width, as the arachne perimeters already use.
2. Import cycle. `roof.rs` imports `chain_segments` and `infill_path` from
   `planner.rs`, and `planner.rs` calls `roof_paths`. The fix is to move
   `chain_segments` into `infill.rs` and put `infill_path` beside `PlannedPath`.
3. Two test homes. Four roof tests drive `plan()` and stay in `planner.rs`; four
   call the roof functions and live in `roof.rs`. Say which file owns roof
   behaviour before the next roof change.
4. Size. `spine_paths` is 128 lines with a hand-built split rectangle and a
   repeated perimeter loop. The crate already has `geom::contour_perimeter`.
   `clip_chord` samples every 0.05 mm. Both can get smaller with no output change.

### Data and records

5. One part. All numbers come from the Lion part. A second model with a different
   overhang profile would show if the gain holds.
6. Untracked files. The STL fixtures in `tests/` and `status.md` are not committed
   and must stay out of commits unless the owner says otherwise.
7. Old status file. `status.md` describes v1.8.0 and is out of date; this file is the
   current record.

## Next steps, in order

1. Per-point bead width for strip lines, so a narrow strip gets a bead that fits and
   keeps the wall clearance. Re-measure rim and bare with the same scripts.
2. Move `chain_segments` to `infill.rs`; make `roof.rs` import types only. Re-slice
   and confirm the G-code did not change.
3. Slice a second model and record the rim and bare numbers next to the Lion part.
4. Trim `spine_paths` and `clip_chord` with no output change.

## Standing rules

- Commit only when the owner asks. Never stage the untracked STLs in `tests/` or
  `status.md`.
- Run fmt, clippy with `-D warnings`, and the core tests before a commit.
- Keep a change only if it helps the rim cover and the bare area, or if it changes
  no output (a refactor).
- Write in short, simple English.
- The commit message footer is stripped by the owner's global git hook, so commits
  carry no AI attribution line.

## Commands

```bash
# slice the reference part
slicebear slice --machine bearpole --material pla --preset functional \
  --supports --adaptive -o /tmp/x.gcode "tests/Lion Effector OG rods - 75mm.STL"

# update the local install now, or hold it
scripts/install-local.sh
scripts/auto-install.sh pause
scripts/auto-install.sh resume
scripts/auto-install.sh status
```
