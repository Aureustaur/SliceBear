# Adding your own printer

SliceBear slices for any machine described by a TOML profile. The two profiles in
`configs/` are examples taken from the machines this project was built against;
they are not a requirement, and they do not describe your printer. `examples/`
ships generic Bed-Slinger, CoreXY, and Delta templates that already load and
slice, so the fastest path is to run the **New printer...** wizard in the UI or
copy one of those and replace its values. For proven Printer × Material starting
baselines, see [BEST_PRACTICES.md](BEST_PRACTICES.md).

## How a machine is chosen

A config directory holds:

* `<id>.toml` — one machine profile per printer (`bearpole.toml`, `myprinter.toml`, …)
* `materials.toml` — the shared material library

`slicebear slice model.stl --config-dir <dir> --machine <id> -o out.gcode` loads
`<dir>/<id>.toml`. If `--machine` is omitted and the directory holds exactly one
machine profile, that machine is used; with several, the CLI lists them and asks
for `--machine`. A `.toml` file without a `[machine]` table (notes, editor
settings) is not a profile and does not count.

`--material` also has a default: `pla` when `materials.toml` defines it, otherwise
the only material the library defines. A library with several materials and no
`pla` requires the flag.

`[machine].id` is the id that appears in reports, G-code headers and material
overrides, and it must equal the file stem: `load_machine` refuses a profile whose
id and file name disagree, because a mismatch would silently stop material
overrides from matching.

## Start from a template

```bash
cp -r examples my-printers
mv my-printers/cartesian.toml my-printers/myprinter.toml
$EDITOR my-printers/myprinter.toml   # set [machine].id = "myprinter", name, real limits

cargo run --release -- slice tests/100mm_test_cube.stl \
  --config-dir my-printers \
  --machine myprinter \
  --material pla \
  -o cube.gcode
```

The slice itself is the validation: the profile is parsed, range-checked, its
envelope is rebuilt and cross-checked, the model is tested against that envelope,
and every emitted move is audited before the file is written.

## Minimal machine file

```toml
[machine]
id = "myprinter"
name = "My Printer"
kinematics = "cartesian"          # or "delta"
firmware = "marlin"               # or "klipper"
nozzle_diameter_mm = 0.4
filament_diameter_mm = 1.75
extrusion_width_mm = 0.45
first_layer_extrusion_width_mm = 0.54
first_layer_height_mm = 0.2
min_layer_height_mm = 0.08
max_layer_height_mm = 0.28

[bounds]
shape = "box"                     # or "delta_cone"
bed_x_mm = 235.0
bed_y_mm = 235.0
max_z_mm = 250.0

[motion]
max_speed_xy_mm_s = 250.0
max_speed_z_mm_s = 10.0
max_print_speed_mm_s = 120.0
travel_speed_mm_s = 180.0
max_accel_mm_s2 = 2000.0
gantry_clearance_mm = 40.0       # measured space under the gantry
allow_z_hop = false
z_hop_mm = 0.0

[speeds]
perimeter_mm_s = 50.0
external_perimeter_mm_s = 35.0
infill_mm_s = 70.0
solid_infill_mm_s = 40.0
first_layer_mm_s = 20.0

[extruder]
drive_type = "direct"
model = "Generic direct drive"
max_volumetric_flow_mm3_s = 10.0
base_retract_mm = 0.6
retract_speed_mm_s = 30.0
retract_min_travel_mm = 1.0
retract_on_crossing_only = false

[cooling]
type = "axial"
min_spin_floor_pct = 0.0
max_power_cap_pct = 100.0
overhang_boost_pct = 100.0
fan_lead_time_ms = 0.0

[print]
top_solid_layers = 3
bottom_solid_layers = 3
infill_overlap_pct = 12.0

[gcode]
start = """
G28
M140 S{bed_temp}
M104 S{nozzle_temp}
M190 S{bed_temp}
M109 S{nozzle_temp}
G92 E0
G1 Z2 F600
"""
end = """
M104 S0
M140 S0
G28 X0 Y0
M84
"""
```

Every section is required except `[network]`, `[print.presets.*]` and
`[print.materials.*]`.

## `[machine]`

| Key | Rule |
| :--- | :--- |
| `id`, `name` | non-empty strings |
| `kinematics` | `"cartesian"` or `"delta"` |
| `firmware` | `"marlin"` or `"klipper"`; recorded in the G-code header, independent of the envelope |
| `nozzle_diameter_mm`, `filament_diameter_mm` | finite, positive |
| `extrusion_width_mm` | `0.5x .. 2.5x` the nozzle diameter |
| `first_layer_extrusion_width_mm` | `0.5x .. 3.0x` the nozzle diameter |
| `min_layer_height_mm`, `max_layer_height_mm` | positive, `min <= max` |
| `first_layer_height_mm` | within `min_layer_height_mm .. max_layer_height_mm` |

Two rules keep each envelope honest: a `box` envelope requires
`kinematics = "cartesian"`, and a `delta_cone` envelope requires
`kinematics = "delta"`. Firmware is independent of the shape — Marlin and Klipper
can drive either — and the header records which one you chose; the start and end
templates must of course suit the firmware you run.

`cartesian` covers every fixed-gantry box machine — bedslingers, CoreXY, CoreXZ,
cantilever — because the slicer only needs the box envelope and the Z ceiling, not
the belt layout. The delta cone uses Klipper's own geometry check, but the tower
geometry is the same on Marlin, so a Marlin delta uses the same numbers.

## `[bounds]`

### Box (Cartesian)

| Key | Rule |
| :--- | :--- |
| `shape` | `"box"` |
| `bed_x_mm`, `bed_y_mm`, `max_z_mm` | finite, positive |

The model is centred on `(bed_x/2, bed_y/2)` and every emitted move must stay
inside `0..bed_x`, `0..bed_y`, `0..max_z`.

### Delta cone

| Key | Rule |
| :--- | :--- |
| `shape` | `"delta_cone"` |
| `bed_radius_mm` | positive, at most `delta_radius_mm` |
| `max_z_mm` | positive, at most the lowest tower endstop |
| `delta_radius_mm`, `arm_length_mm` | positive, `arm_length_mm > delta_radius_mm` |
| `cone_start_z_mm` | must match the derived cone start within `0.01 mm` |
| `cone_top_radius_mm` | must match the derived cone radius at `max_z_mm` within `0.01 mm` |
| `[bounds.towers]` | required: `a/b/c_angle_deg` and `a/b/c_position_endstop_mm` |

The derivation is Klipper's own `delta` check; the tower geometry is identical on
Marlin, so either firmware audits against the same numbers:

```text
root           = sqrt(arm_length^2 - delta_radius^2)
abs_endstop_i  = position_endstop_i + root
max_z          = min(position_endstop_i)
limit_z        = min(abs_endstop_i - arm_length)
allowed_radius = delta_radius - sqrt(arm_length^2 - (arm_length - (z - limit_z))^2)
```

`limit_z` is `cone_start_z_mm`; below it the printable radius is the bed radius,
above it the cone tapers. On a real Klipper host these values come from
`[printer] delta_radius`, `stepper_a/b/c arm_length` and `position_endstop`, or
from `DELTA_CALIBRATE` + `SAVE_CONFIG`; on Marlin, `DELTA_DIAGONAL_ROD` and
`M665`/`M666`. Tower angles must differ by at least one degree.

## `[motion]`

| Key | Rule |
| :--- | :--- |
| `max_speed_xy_mm_s` | positive |
| `max_speed_z_mm_s` | positive; at most `max_speed_xy_mm_s` for a delta, at most `60` for a Cartesian |
| `max_print_speed_mm_s`, `travel_speed_mm_s` | positive, at most `max_speed_xy_mm_s` |
| `max_accel_mm_s2` | positive |
| `gantry_clearance_mm` | `0 .. 1000`; measured space under the gantry at bed height. Sequential printing needs a nonzero value and rejects a part taller than it |
| `allow_z_hop`, `z_hop_mm` | Legacy vertical hop: `z_hop_mm` must be `0` when `allow_z_hop = false`, at most `5 mm`, and at most `1 mm` on a Cartesian |

A `[motion.zhop]` block replaces the legacy scalar hop:

```toml
[motion.zhop]
type = "spiral"          # "vertical" | "sloped" | "spiral"
height_mm = 0.3
spiral_radius_mm = 0.4   # required for spiral
quantize_to_leadscrew = false
leadscrew_step_mm = 0.04
```

`sloped` ramps Z over the first and last 20% of the travel. `spiral` adds a small
inward helix at each end; if the helix would leave the envelope, the emitter falls
back to a vertical hop. `quantize_to_leadscrew` snaps layer planes and hop heights
to the step, keeps each layer inside the machine's minimum/maximum height, and adds
legal layers when a raw remainder would otherwise stop short of the model top.

Arc fitting is configured separately:

```toml
[motion.arc_fitting]
enabled = true
chordal_tolerance_mm = 0.008
min_radius_mm = 1.0
max_radius_mm = 1000.0
```

A run becomes `G2`/`G3` only when every point and every original segment midpoint
stays within the chordal tolerance. Otherwise it stays `G1`. The post-emit audit
samples each arc against the machine envelope and checks its feedrate.

The emitted Z feedrate ceiling is `min(max_speed_z_mm_s, travel_speed_mm_s)`; the
post-emit audit rejects any Z move above it, including moves inside the start and
end templates.

## `[speeds]`

`perimeter_mm_s`, `external_perimeter_mm_s`, `infill_mm_s`, `solid_infill_mm_s`
and `first_layer_mm_s` must be positive and no faster than `max_speed_xy_mm_s`,
and the external perimeter speed must not exceed the perimeter speed.

## `[extruder]`

| Key | Rule |
| :--- | :--- |
| `drive_type`, `model` | non-empty strings, documentation only |
| `max_volumetric_flow_mm3_s` | `0.1 .. 60` |
| `base_retract_mm` | `0 .. 10` |
| `retract_speed_mm_s` | `1 .. 200` |
| `retract_min_travel_mm` | `0 .. 20` |
| `retract_on_crossing_only` | bool, the machine's default retraction policy |

The effective flow ceiling is `min(machine, material)`; the material value comes
from `materials.toml`. The emitter turns the ceiling into a speed limit: a path
whose bead cross-section `A` would need more than the ceiling at its profile speed
is slowed to `ceiling / A` mm/s, so the hotend never runs past its melt rate. The
summary prints how many paths were slowed and the slowest speed the ceiling forced,
and the header prints the ceiling and the machine and material values behind it.

## `[cooling]`

| Key | Rule |
| :--- | :--- |
| `type` | non-empty string; `"cpap"` (case-insensitive) selects the ESC-band mapping, anything else is a plain `M106` percentage |
| `min_spin_floor_pct` | `0 .. 100`, below `max_power_cap_pct` |
| `max_power_cap_pct` | `0 .. 100` |
| `overhang_boost_pct` | `0 .. 100`; fan target on marked overhang paths |
| `overhang_boost_enabled` | bool, default `false`; opt in to the boost (or pass `--overhang-cooling`) |
| `fan_lead_time_ms` | `0 .. 2000`, default `0`; time the blower needs to reach a new speed |
| `has_aux_fan` | bool, default `false`; enables enclosed side/auxiliary fan control (`M106 P<aux_fan_index>`) |
| `aux_fan_index` | `u8`, default `2`; Klipper/Marlin fan index for the auxiliary fan |
| `has_exhaust_fan` | bool, default `false`; enables chamber exhaust fan control (`M106 P<exhaust_fan_index>`) |
| `exhaust_fan_index` | `u8`, default `3`; fan index for the chamber exhaust fan |
| `has_chamber_heater` | bool, default `false`; emits `M141`/`M191` when `chamber_temp_c > 0` (otherwise writes a passive-enclosure comment) |

For a CPAP blower, a slicer fan command of `p` % becomes
`floor + p/100 * (cap - floor)` ESC percent; zero still stops the blower. The
overhang boost is deliberately opt-in: a profile that already sets
`overhang_boost_pct` keeps its previous fixed-layer fan program until
`overhang_boost_enabled = true` or `--overhang-cooling` is used.

The boost follows the overhang per segment: an open path is split where its
per-vertex overhang flags change, so the fan covers only the runs above air.
`fan_lead_time_ms` lets the fan arrive in time: when the blower must speed up and
the path before the overhang lasts at least this long, the command is issued at
the start of that path instead. Bearpole sets `80` (VESC CPAP turbine) and 3DLS
sets `350` (dual 4010 radial fans). A drop in speed is never early.

## `[seam]` (optional)

Controls the seam on closed external perimeters. Every key has a default, so the
whole table can be left out.

| Key | Rule |
| :--- | :--- |
| `enabled` | bool, default `false`; turns on scarf seams (also `--scarf-seams` or `--scarf`) |
| `position` | `"nearest"`, `"aligned"` or `"rear"`; default `"nearest"` (also `--seam-position`) |
| `scarf_length_mm` | `1 .. 30`, default `12.0` (also `--scarf-length`) |
| `scarf_steps` | `4 .. 64`, default `14` (also `--scarf-steps`) |
| `z_ramp_start_ratio` | `0 .. 1`, default `0.5`; where along the scarf the Z ramp starts |

A scarf seam ramps the Z height over the last part of the loop, so the seam is a
slope instead of a bump. It is experimental and off by default.

## `[probe]` (optional)

The bed probe and the bed mesh. The defaults are all off, so a profile without a
probe keeps the mesh in its start macro.

| Key | Rule |
| :--- | :--- |
| `type` | `"none"`, `"bltouch"`, `"eddy"` or `"load_cell"`; default `"none"`. `eddy` is the BTT Eddy V2/Duo scanner; `load_cell` covers Creality K1-style nozzle load-cell probing |
| `adaptive_mesh` | bool, default `false`; probe only the area of the defined objects |
| `mesh_in_gcode` | bool, default `false`; needs `type` other than `none` |
| `adaptive_margin_mm` | `0 .. 50`, default `5.0`; margin around the objects |

`mesh_in_gcode = true` writes `BED_MESH_CALIBRATE ADAPTIVE=1` on Klipper or `G29`
on Marlin after the start macro. The start macro must then not mesh the bed, or
the bed is probed twice. Bearpole sets `type = "eddy"`, `adaptive_mesh = true`
and `mesh_in_gcode = true`; 3DLS sets `type = "bltouch"` and leaves the mesh to
its start macro.

## `[print]` and the preset/material blocks

`[print]` holds the machine-wide base: `top_solid_layers` and
`bottom_solid_layers` (`1 .. 50`), `infill_overlap_pct` (`0 .. 90`), optionally
`infill_density_pct` (`0 .. 100`), optionally `infill_pattern`, optionally
`adaptive_layer_height = true`, and optionally `tree_supports = true`. The
patterns are `"rectilinear"`, `"grid"`, `"gyroid"`, `"adaptive-cubic"`,
`"lightning"` and `"auto"`; `auto` resolves from
the material's `preferred_infill` and the selected preset before planning.
Adaptive layers are opt-in because they change the output of an existing
profile; `--adaptive` enables them for one run.

Tree supports are off by default in a profile. Set `tree_supports = true` in
`[print]`, pass `--supports` to force them on, or pass `--no-supports` to force
them off. In the app, tick **Tree supports**. The app's checkbox decides in both
directions: an unticked box turns the profile's supports off for that slice.

The tree shape is set by six more `[print]` keys:

| Key | Rule |
| :--- | :--- |
| `tree_branch_spacing_mm` | `1 .. 40`, default `6.0`; grid pitch at which branches are seeded under an overhang. Larger values give fewer, thicker trees |
| `tree_trunk_diameter_mm` | `0.8 .. 20`, default `3.0`; trunk diameter at the build plate. Each branch tapers from a thin tip to this width |
| `tree_max_tip_drift_mm` | `0 .. 100`, default `8.0`; most a branch may lean sideways from its tip to its base |
| `tree_clearance_mm` | `0 .. 4`, default `0.6`; gap kept between a support disc and the model |
| `tree_build_plate_only` | bool, default `false`; keep only trees that reach the build plate. A tree that would rest on the part is dropped |
| `tree_min_overhang_area_mm2` | `0 .. 500`, default `0.0`; skip overhang islands smaller than this area. `0` keeps every island |
| `support_style` | `"tree"` (default) or `"snug"`; selects organic tree branches or straight-down snug support columns |

Additional optional `[print]` keys for adhesion, enclosure windbreaks, and per-role widths (all default off/`None`):

| Key | Rule |
| :--- | :--- |
| `brim_type` | `"full"` (default) or `"mouse_ears"` (circular tabs at sharp convex outer corners) |
| `mouse_ear_radius_mm` | `2 .. 25`, default `8.0`; tab radius when `brim_type = "mouse_ears"` |
| `draft_shield` | bool, default `false`; prints a single-wall windbreak around the full height of the part |
| `outer_wall_width_mm` | optional, `0.5x .. 2.5x` nozzle; Layer 1+ outer perimeter line width (`0` in UI = auto) |
| `inner_wall_width_mm` | optional, `0.5x .. 2.5x` nozzle; Layer 1+ inner perimeter line width |
| `infill_width_mm` | optional, `0.5x .. 2.5x` nozzle; Layer 1+ sparse infill line width |
| `top_surface_width_mm` | optional, `0.5x .. 2.5x` nozzle; Layer 1+ exposed top solid-infill line width |

A value outside its range stops the profile load with an error. A painted support
mark ignores `tree_min_overhang_area_mm2` and keeps its tree.

Ironing is off by default. Set `ironing = true` in `[print]` or pass `--ironing` to
run a low-flow pass over each exposed top skin. The pass uses 0.1 mm lines at 10 %
flow; `ironing_spacing_mm` and `ironing_flow_pct` change those values. It prints only
the topmost layer of each local top, not every solid top shell layer.

Fuzzy skin is off by default and applies to outer perimeters only. `fuzzy_skin_thickness_mm`
(`0 .. 1.5`, default `0`, where `0` disables it), `fuzzy_skin_point_dist_mm` (`0.1 .. 5`,
default `0.8`) and `fuzzy_skin_seed` (unsigned integer, default `0`) control it. The emitter
resamples each outer perimeter at the point distance and offsets each point along the local
normal by a deterministic seeded hash plus sine of its `(x, y, z)` coordinates, scaled by the
thickness. If a machine-envelope check rejects an offset, that point stays at its original
position. Fuzzy paths skip arc fitting and decimation and the emitted G-code must pass the
normal envelope audit. Use `--fuzzy-skin-thickness`, `--fuzzy-skin-point-dist` and
`--fuzzy-skin-seed`, or the advanced **Print Settings** controls.

Gradual infill is off by default. `gradual_infill_steps` (`0 .. 8`, default `0`) and
`gradual_infill_step_height_mm` (`0.2 .. 20`, default `1.0`) halve sparse infill density at
each height band toward the middle of the model, starting from both the bottom and top skins.
Solid skins keep their normal dense fill, and explicit Z-range or per-object infill overrides
still apply before the halving. Use `--gradual-infill-steps` and
`--gradual-infill-step-height`, or the advanced **Print Settings** controls.

`bridge_flow_ratio` (`0.5 .. 1.5`, default `1.0`) multiplies extrusion on bridge solid-infill
paths; non-bridge solid infill and sparse infill keep their normal flow. Use
`--bridge-flow-ratio` or the advanced **Print Settings** control.

Graduated overhang slowdown is off by default under `[speeds]`. Set
`overhang_slowdown_enabled = true` to cap perimeter speed by overhang exposure:
`overhang_10_pct_mm_s` (10–25%, default `60`), `overhang_25_pct_mm_s` (25–50%, default `45`),
`overhang_50_pct_mm_s` (50–75%, default `30`) and `overhang_75_pct_mm_s` (75%+, default `20`).
Each value accepts `1 .. 200` mm/s; bridges and infill are not capped. The Speeds card in
**Print Settings** edits the toggle and all four tier speeds. Tree support XY clearance is
set by `tree_clearance_mm` in the table above (desktop **XY model clearance**, `0 .. 4` mm,
default `0.6`).

XY dimensional compensation is off by default. `xy_contour_compensation_mm`
(`-1 .. 1`, default `0`) moves outer contours before slicing: positive values enlarge
the outside and negative values shrink it. `xy_hole_compensation_mm` (`-1 .. 1`,
default `0`) moves holes independently: positive values enlarge holes and negative
values tighten them. `elephant_foot_compensation_mm` (`0 .. 1`, default `0`) applies
to the first printed layer only, insetting outer contours and expanding holes. The
same overrides are available as `--xy-contour-compensation`,
`--xy-hole-compensation` and `--elephant-foot-compensation`, and in the **Print
Settings** page. If an offset would erase a thin shape, that shape keeps its
original outline.

Sequential printing is off by default. Set `sequential = true` in `[print]`, pass
`--sequential`, or tick **Print one object at a time** in the app to print each packed
part to full height before the next one starts.
Parts are ordered from shortest to tallest. Every part except the tallest must fit
under the machine's `motion.gantry_clearance_mm` with one millimetre to spare; the
slicer rejects the plate when a part does not fit. The mode needs one object per part
(the `slice_plate`/packed-plate path) and does not support tree supports. Between parts
the nozzle lifts to the machine's gantry clearance, travels at that Z, then descends
at the next part.

Pause and manual filament color change markers are per-slice runtime options, not
profile keys. Use repeatable CLI flags `--pause-at <LAYER>` and
`--color-change-at <LAYER>`, or **Pause here** / **Color change here** in the
**Layers** view. Layers are zero-based and match the emitted `; LAYER:<n>`
comment. The emitter places the command immediately after that boundary comment
and parks first: it closes the active object, retracts if needed, lifts to safe Z,
moves to the plate center, waits with `M400`, then emits `PAUSE` for Klipper or
`M0` (pause) / `M600` (color change) for Marlin. It restores `G90` and `M83`,
resumes over the first path above the print, and lets the normal layer move lower
the nozzle. `; PARK:` and `; RESUME:` comments mark the transition. A marker past
the last layer is an error, and the app clears markers when a plate is repacked or
a model changes because the layer numbering changes.

Perimeter path order can be selected with `wall_ordering = "inner_outer"` (the
compatibility default), `"outer_inner"` or `"inner_outer_inner"`. The latter prints the
innermost path, the outermost path, then any remaining paths from inside outward. These
options change sequence without changing the number or geometry of generated paths.
`reverse_on_odd_overhangs = true` reverses closed outer-wall direction on odd layers
only where that wall crosses a newly unsupported overhang region; it defaults to `false`.

Scarf seams are off by default. To opt in on a machine profile:

```toml
[seam]
enabled = true
position = "nearest" # "nearest" | "aligned" | "rear"
scarf_length_mm = 12.0
scarf_steps = 14
z_ramp_start_ratio = 0.5
```

The emitter tapers extrusion and ramps Z over the start/end regions of closed outer
perimeters. Seam length is capped relative to each perimeter, and ramp moves are still
checked by the regular machine-envelope and feedrate audit. The ramp is split at the
configured step boundaries, including when those boundaries fall inside a long contour
edge. Position selects the nearest current nozzle position, aligns the seam point with
the previous layer, or starts at the rear (maximum Y) side of the perimeter.

Painted seam zones override the position choice. In `slicebear-ui`, the **Seam enforcer**
brush marks faces where outer-wall seams should go, and the **Seam blocker** brush marks
faces where seams should stay away. The planner prefers a painted enforcer, then a neutral
vertex, and avoids painted blockers; a blocker wins at a point that touches both. Seam
placement uses these marks even when scarf seams are off. The emitter writes `; SEAM: X Y`
comments for closed outer perimeters, and Layers view shows the points as yellow dots on
the selected layer.

`print.perimeter_engine = "arachne"` enables sampled variable-width paths for simple
elongated thin walls, using a fixed one-to-four bead count across each feature, plus
single-hole annular walls and features with multiple stable material intervals (such as
a plate with parallel slots). It remains experimental: branching polygons, topology
transitions, and bead-count changes along a feature still use classic insets. Sections
outside the configured minimum and maximum bead widths fall back to classic insets
instead of being clamped into paths that could overfill or leave the model.
Variable-width extrusion and the volumetric-flow speed cap use a rounded bead
cross-section model. Keep `"classic"` for production profiles until full medial-axis
handling is implemented and validated.
The desktop UI exposes wall order, perimeter engine, odd-layer overhang reversal, and
scarf enable, position, length and step controls. Use **Save Stage 5 settings to profile**
to persist them into the selected printer's `[print]` and `[seam]` sections for future
desktop and CLI runs. For a one-off run, the same controls are available as
`--wall-ordering`, `--perimeter-engine`, `--reverse-on-odd-overhangs`, `--scarf-seams`
(alias `--scarf`), `--scarf-length`, `--scarf-steps`, and `--seam-position`.

A preset block is keyed by one of the four intents — `draft`, `functional`,
`strong`, `fine` — and carries any subset of the print fields:

```toml
[print.presets.strong]
layer_height_mm = 0.2
first_layer_height_mm = 0.25
perimeters = 5
infill_density_pct = 20.0
infill_pattern = "grid"
top_solid_layers = 10
bottom_solid_layers = 10
perimeter_mm_s = 60.0
external_perimeter_mm_s = 60.0
infill_mm_s = 100.0
solid_infill_mm_s = 30.0
first_layer_mm_s = 30.0
travel_speed_mm_s = 100.0
max_print_speed_mm_s = 80.0
retract_on_crossing_only = true
```

`[print.materials.<id>]` carries the same fields and is applied after the preset.
Material ids are the lower-case keys from `materials.toml` (`pla`, `pla_plus`,
`petg`, `asa`, `tpu`, or any id your library defines, such as `pa-cf`); the
`pla+`, `plaplus` and `PLA-PLUS` spellings all resolve to `pla_plus`, and a block
whose key is not already canonical is rejected. Every `[print.materials.<id>]`
key must also exist in `materials.toml`, or its temperatures would silently fall
back to the machine defaults. Block layer heights must be inside the machine's
`min_layer_height_mm .. max_layer_height_mm`; perimeters are `1 .. 16`; speeds are
positive.

Resolution order, each stage overriding the previous one:

1. the machine's base `[print]`
2. the generic preset defaults (`preset.rs`)
3. `[print.presets.<selected preset>]`
4. `[print.materials.<selected material>]`
5. explicit CLI flags (`--layer-height`, `--perimeters`, `--infill`,
   `--infill-pattern`)

Temperatures and cooling come from `materials.toml`, where an
`[materials.<id>.overrides.<machine-id>]` table can tune a filament for one
printer.

## `materials.toml`

Each material needs `name`, `nozzle_temp_c` and `first_layer_nozzle_temp_c`
(`150 .. 300`), `bed_temp_c` and `first_layer_bed_temp_c` (`0 .. 130`),
`max_volumetric_flow_mm3_s` (`0.1 .. 60`), `fan_min_pct`/`fan_max_pct`
(`0 .. 100`, min at most max), `bridge_fan_pct`, `disable_fan_first_layers`,
`full_fan_speed_layer`, `retract_multiplier` (`0 .. 3`), optional
`retract_override_mm` (`0 .. 5`), `wipe_mm` (`0 .. 20`), `avoid_crossing_perimeters`,
`preferred_infill` (a known pattern name; used by `--infill-pattern auto`),
`support_z_gap_mm` (`0 .. 1`), `support_interface_layers` (`1 .. 20`),
`support_interface_spacing_mm` (`0.1 .. 5.0`), `auto_brim_mm` (`0 .. 20`) and
`first_layer_z_offset_mm` (`-0.2 .. 0.2`). Optional enclosure and shrinkage keys (all default `0.0`):
`aux_fan_pct` (`0 .. 100`), `exhaust_fan_pct` (`0 .. 100`),
`end_exhaust_fan_pct` (`0 .. 100`, end-of-print fume purge),
`chamber_temp_c` (`0 .. 100`), `heat_soak_min` (`0 .. 120`, pre-print `G4` bed soak),
and `shrinkage_xy_pct` (`0 .. 5`, linear XY cooling shrinkage compensation such as `0.6` for ASA). The support values apply when tree
supports are enabled. `auto_brim_mm` adds concentric brim loops on the first
layer, clipped to the plate; `first_layer_z_offset_mm` shifts the first layer's
Z, so a negative value squishes it into the bed and the next layer covers the
gap; `avoid_crossing_perimeters` routes travels around the part when the
straight line would cross a printed wall; and `bridge_fan_pct` sets the
part-cooling fan while a bridge prints. `wipe_mm` moves the nozzle back along
the last printed segment after each retraction, at the retract speed and before
the Z hop, so the tip carries less ooze to the next object; 0 turns it off. The three support values can also appear in a per-machine
override.

A bridge is a solid infill path that crosses at least 0.4 mm of open air, and it
must touch supported material. Sparse infill is never a bridge. A 1 mm roof over
a tunnel prints one span: only the strip over the gap is solid, and its lines
count because they start on the rim. A 0.6 mm roof on the same tunnel prints 18
spans. A vendor `bridge_fan_speed = 0` means "no separate bridge speed", so the
importer writes `fan_max_pct` as the bridge fan.

An imported PrusaSlicer filament follows its cooling switches. With `cooling = 0`
and `fan_always_on = 0`, the vendor print never runs the part fan, so the
importer writes no fan and no bridge fan, and adds no note. If
`fan_always_on = 1`, the fan runs at `min_fan_speed`, so the band is kept and the
import adds a caution to check it before printing.

`polymer` (`pla`, `petg`, `abs_asa` or `tpu`; default `pla`) tells the melt model
which thermal constants to use. The heater-limited flow estimate and the dynamic
temperature window both read it, so PETG is not modelled as PLA. An imported
material takes the polymer from the vendor filament type; leave the key out and
the material is PLA. A polymer that conflicts with `nozzle_temp_c` or `bed_temp_c`
does not stop the slice, but it adds a warning to the slice report, CLI output,
filament editor and desktop **Last slice** panel.

`density_g_cm3` (`0.5 .. 3.0`, default `1.24`) sets the filament density used
for the grams estimate. Optional `cost_per_kg` (`>= 0`) and `currency` (at most 8
characters, no control characters) enable the rough material cost; with no price
the cost line stays hidden. The G-code header, the CLI summary and the desktop app
report the estimated print time (moves only, acceleration aware), the filament mass
and the cost. Each separate move gets one acceleration ramp at each end. The
segments of a sloped or spiral hop run at cruise; the Z moves at the hop ends carry
the ramps.

## `[network]` (optional)

Slicing never opens a socket; dispatch runs only with `slicebear slice --dispatch` (alias `--upload`) after the G-code has passed its audit. `protocol`
is one of `moonraker`, `octoprint` or `local_export`. `moonraker` needs `host`
and `port`, `octoprint` needs `host`, and `local_export` needs `output_dir` (a
literal path; `~` is not expanded). `wake_on_upload` and `auto_start_print` are
optional booleans; for Moonraker, `power_device` names the device switched on
before the upload (for example `"Printer"`). OctoPrint wake uses `M80`.

API keys never belong in TOML. The dispatcher reads
`<MACHINE>_<PROTOCOL>_KEY` from the environment: the example machines use
`BEARPOLE_MOONRAKER_KEY` and `3DLS_OCTOPRINT_KEY`. A missing key simply sends no
`X-Api-Key` header, so a local Moonraker/OctoPrint without authentication still
works.

## `[gcode]`

`start` and `end` must be non-empty. `pause` and `filament_change` are optional
strings; when empty or omitted, layer markers emit the firmware default
(`PAUSE` on Klipper, or `M0` / `M600` on Marlin), and when set they replace that
command. Only `{bed_temp}`, `{nozzle_temp}`, `{machine}`, `{material}` and
`{safe_z}` may appear as placeholders in these four templates; any other brace
expression is a configuration error. The templates are audited like generated
code, so a `G1 Z…` in a start macro must respect the machine's Z ceiling (see
`[motion]`).

The desktop app's **Printers** page edits all four templates in **Custom G-code**
and the common build settings in **Build Volume** and **Extruder & Nozzle**. A
save writes multiline templates as TOML literal strings and keeps the comments
around the edited keys; an invalid profile is rejected before the file changes.

## `[traits]` (optional)

The optional hardware traits table. **It is the switch for the Stage 9-12 solver
passes.** `slicebear-core` builds the solver pipeline only when a profile sets
`[traits]`. With no `[traits]` table the slicer runs the fixed pipeline and the
G-code is the same as a 1.2.0 slice. No shipped profile sets it yet, so Bearpole
and 3DLS keep the plain pipeline until you add the table.

Every sub-table is optional, and every key inside it has a default unless the
table below says otherwise. Unknown keys are an error.

### `[traits.hotend]`

| Key | Rule |
| :--- | :--- |
| `melt_zone_mm` | required; heated melt-zone length (11.5 V6, 20.0 Volcano, 23.0 K1/UHF) |
| `heater_watts` | required; heater cartridge or ceramic ring power |
| `nozzle_material` | `brass`, `copper`, `hardened_steel`, `tungsten_carbide`, `cht_brass`, `cht_hardened`; default `brass` |
| `thermal_mass_j_per_k` | default `12.0`; heat-block thermal mass |
| `max_temp_c` | default `300` |

### `[traits.extruder]`

| Key | Rule |
| :--- | :--- |
| `topology` | `direct_drive`, `bowden` or `remote_direct`; default `direct_drive` |
| `gear_ratio` | default `3.5` (7.0 for a BIQU H2 V2S, 3.0 for BMG) |
| `filament_path_mm` | default `45`; drive gears to melt zone |
| `max_push_force_n` | default `45`; push force before the gear skips |

### `[traits.motion]`

| Key | Rule |
| :--- | :--- |
| `moving_mass_g` | default `250.0`; toolhead mass in grams |
| `leadscrew_pitch_mm` | optional; pitch for a leadscrew Z axis |
| `shaper_type_x`, `shaper_type_y` | optional; Klipper input-shaper types (e.g. `"mzv"`, `"ei"`, `"2hump_ei"`) |
| `shaper_freq_x_hz`, `shaper_freq_y_hz` | optional; measured input-shaper frequencies (detected from Moonraker or pasted `printer.cfg` `#*# SAVE_CONFIG` blocks for any `lis2dw`, `adxl345`, or `mpu9250` accelerometer) |
| `avoid_speed_bands` | optional list of `[low, high]` mm/s ranges, for example `[[65.0, 85.0]]` |

### `[traits.cooling]`

| Key | Rule |
| :--- | :--- |
| `blower_type` | `axial`, `radial_5015`, `dual_5015` or `cpap_esc`; default `radial_5015` |
| `spinup_ms`, `spindown_ms` | default `350` and `500`; time to reach speed and to coast down |
| `min_pwm_pct` | default `15`; lowest PWM that still turns the blower |
| `max_cfm` | default `4.5`; peak airflow |
| `duct_angles_deg` | list of angles the ducts blow from (0 = +X, 90 = +Y); empty means a full ring |
| `duct_spread_deg` | default `65`; half-angle of each duct cone |

```toml
[traits.hotend]
melt_zone_mm = 22.0
heater_watts = 60.0
nozzle_material = "cht_brass"

[traits.extruder]
topology = "direct_drive"
gear_ratio = 7.0

[traits.motion]
moving_mass_g = 240.0
avoid_speed_bands = [[65.0, 85.0]]

[traits.cooling]
blower_type = "cpap_esc"
spinup_ms = 650
min_pwm_pct = 12.0
```

The **Mod & Hardware Physics Wizard** in the Printers tab writes these blocks for
you. The **Firmware Sync & Drift Guard** panel compares them with a printer that
is running, and the **Hardware Fingerprint** run fills in a measured spin-up time.

## Thumbnails

The G-code header holds three PNG thumbnails: 32x32 for file lists, 48x48 for
Fluidd and 300x300 for the print preview. They use the PrusaSlicer block that
Mainsail, Fluidd and KlipperScreen read through Moonraker:

```text
; thumbnail begin 32x32 1234
; iVBORw0KGgo...
; thumbnail end
```

The number after `WxH` is the base64 length, not the PNG size. The picture is an
isometric render of the planned toolpaths with the feature colours of the
desktop preview. It includes the brim and any support. Calibration towers use
the same block. No setting is needed.

## Calibration towers

`slicebear calibrate` writes a standalone tower from the selected profile. It does
not slice a model. Choose the mode, machine, material and preset:

```bash
cargo run --release -- calibrate temp \
  --config-dir configs --machine bearpole --material pla --preset functional \
  -o tower.gcode
```

The modes are `temp`, `pa` and `flow` (maximum flow). The tower uses the profile's
bed centre from `[bounds]`, nozzle and bed temperatures, first-layer height and
width, layer height, fan curve, pressure advance, speed limits, flow limit and
start/end macros. The desktop app opens the same generator from its **Calibrate**
control for the selected profile.

The temperature tower emits `M104` and `M109` at every band, then waits before it
prints the band. The pressure-advance and max-flow towers print layer 0 at the
first-layer temperature and wait at layer 1 for the steady temperature. Each band
has a comment with its value. The fan follows `fan_min_pct`, `fan_max_pct`,
`disable_fan_first_layers` and `full_fan_speed_layer` from the resolved material.

The max-flow tower prints its first layer at the profile's first-layer speed.
The other layers use a wider test bead, up to 2.5x the nozzle, so the sweep can
reach the flow limit at the machine's maximum print speed; the header prints the
test width. The sweep ends 15% above the limit when the machine can reach it.
The header warns when the maximum print speed cannot reach the limit. A band
that still exceeds the print ceiling is clipped, and its comment shows the
actual flow.

The start macro receives `{bed_temp}` and `{nozzle_temp}` for the tower's initial
temperatures; `{machine}`, `{material}` and `{safe_z}` also resolve. The end macro
runs after the tower. The firmware chooses the pressure-advance command: Klipper
uses `SET_PRESSURE_ADVANCE ADVANCE=…`, Marlin uses `M900 K…`. The app and CLI use
the profile firmware by default. `--firmware marlin|klipper` overrides only the
generated commands.

### Write the result to the profile

Set the measured value and write it back:

```bash
cargo run --release -- calibrate temp --config-dir configs --machine bearpole \
  --material pla --preset functional --result 215 -o tower.gcode
```

`--result` accepts °C for `temp`, the K factor for `pa`, and mm³/s for `flow`. The
app has the same value slider and a **Write result to profile** button.

| Mode | Target |
| :--- | :--- |
| `temp` | `[materials.<id>.overrides.<machine>].nozzle_temp_c` |
| `flow` | `[materials.<id>.overrides.<machine>].max_volumetric_flow_mm3_s` |
| `pa`, Klipper machine | `[extruder.pressure_advance].outer_wall` in the machine profile |
| `pa`, Marlin machine | `[materials.<id>.overrides.<machine>].linear_advance_k` |

The writer changes only that key. It keeps comments and other keys, adds the
machine override when it is missing, and validates the new file. If validation
fails, it restores the old file and prints the error. The app reloads the profile
after a successful write. `--firmware` does not change the target: the selected
machine's firmware decides whether the Klipper or Marlin location is used.

A temperature result changes the steady `nozzle_temp_c`, not the first-layer
temperature. A max-flow result does not raise the machine's
`[extruder].max_volumetric_flow_mm3_s`; the effective ceiling stays
`min(machine, material)`.

In the desktop app's **Calibrate** tab (including Quick Tune passes), when an active filament spool matching the selected material is chosen, the *"Also save calibrated value to active spool (<name>) for <machine>"* checkbox is enabled by default. Leaving it checked also writes the measured result (such as `nozzle_temp_c`, `retract_mm`, or `wipe_mm`) into that spool's `[spools.machines.<machine_id>]` table in `filament.toml`, so per-spool tuning stays separate per printer without altering other spools or printers.

Four additional calibration tools are built into the **Calibrate** tab (and honor enclosure chamber target, `G4` heat-soak dwell, and aux/exhaust fan settings):

- **Flow Ratio Tiles:** 5 flat top-surface tiles stepping `flow_ratio` around the current value. Writes `flow_ratio` to the machine material override (and active spool if checked).
- **Dimensional & Holes Coupon:** `40×20×4 mm` block with `5 mm` and `10 mm` reference bores. Enter caliper measurements to compute and save `shrinkage_xy_pct` (material override), `xy_hole_compensation_mm` (`[print]`), and `elephant_foot_compensation_mm` (`[print]`).
- **First-Layer Squish Patches:** 5 single-layer patches stepping `first_layer_flow_ratio`.
- **VFA Speed Sweep:** Single-wall speed-banded tower (`40..=200 mm/s`). Records resonance bands directly into `[traits.motion].avoid_speed_bands`, which `SolverPipeline` automatically dodges.
- **1-Print Master Calibration Plate:** Compact multi-zone plate (`<= 104×80 mm`, fits small beds, deltas, and CoreXY) combining First-Layer Squish, Flow Ratio Tiles, Dimensional & Holes Coupon, Pressure/Linear Advance L-chevron (with scoped PA/LA restored immediately after each chevron), and Retract & Wipe stringing posts, plus optional Max Flow or VFA Sweep fin (`New Spool` locked-temp mode) or a 5-zone Temp & Bridge tower printed above `4.0 mm` (`Cold-Start` mode). Modules are toggleable with one-click presets and a single **Write Result to Profile** save card; also available via CLI as `slicebear calibrate master --master-mode new-spool|cold-start --master-fin none|max-flow|vfa -o plate.gcode`.

Use **Effective Tuning Inspector** (on **Print Settings** and **Filaments**) to see which override layer supplied each resolved value, and the **Tuning Scorecard** (on **Calibration** and **Setup & Tune**) to jump straight to any remaining default parameter. The **New Printer Wizard** can also bootstrap a full profile directly from a live Moonraker URL or pasted Klipper `printer.cfg` / Marlin `M503` dump, and the **Mod Wizard** includes preset dropdowns for common aftermarket hotends and extruders.

## Filament spools and per-printer calibration (`filament.toml`)

Filament inventory and spool-specific tuning live in `$XDG_CONFIG_HOME/slicebear/filament.toml` (default `~/.config/slicebear/filament.toml`), alongside `ui.toml`. Each spool can store optional spool-wide default overrides directly under `[[spools]]` as well as printer-specific overrides under `[spools.machines.<machine_id>]`.

```ini
# $XDG_CONFIG_HOME/slicebear/filament.toml (TOML)
selected = 1
next_id = 2

[[spools]]
id = 1
name = "Overture PETG Black"
material = "petg"
color_name = "Black"
color = "#1A1A1A"
full_g = 1000.0
remaining_g = 780.0
link = ""
notes = ""

# Optional spool-wide defaults (fallback for any printer without a machine entry)
nozzle_temp_c = 242.0
flow_ratio = 0.98

[spools.machines.bearpole]
nozzle_temp_c = 245.0
max_volumetric_flow_mm3_s = 14.0
pressure_advance = 0.04
retract_mm = 1.2
wipe_mm = 2.0

[spools.machines.3dls]
nozzle_temp_c = 238.0
retract_mm = 4.2
wipe_mm = 1.5
```

Supported calibration fields (normalized to safe bounds on load and save):

| Key | Clamped range | Notes |
| :--- | :--- | :--- |
| `nozzle_temp_c` | `150.0 – 300.0` °C | Steady nozzle temperature |
| `bed_temp_c` | `0.0 – 130.0` °C | Steady bed temperature |
| `flow_ratio` | `0.5 – 1.5` | Extrusion multiplier |
| `max_volumetric_flow_mm3_s` | `0.1 – 60.0` mm³/s | Effective cap still respects `min(machine, material/spool)` |
| `pressure_advance` | `0.0 – 2.0` | Klipper PA / Marlin LA K factor |
| `retract_mm` | `0.0 – 5.0` mm | Retraction length override |
| `wipe_mm` | `0.0 – 20.0` mm | Wipe travel distance on retract |

On slice, spool calibration resolves in precedence order:
1. `materials.toml` base material (`[materials.<id>]`)
2. Machine material override (`[materials.<id>.overrides.<machine_id>]`)
3. Spool-wide default on the active `[[spools]]` entry
4. Per-printer spool table (`[spools.machines.<machine_id>]`)

In `slicebear-ui`, open the **Spools** tab and use the **Printer scope** selector (`Default (all printers)` or a specific printer) to inspect or edit overrides; the Plater sidebar displays the resolved summary as `Spool tuning (<machine_id>)`. Use **Send to BenchBear** and **Get from BenchBear** in the **Spools** tab for manual two-way sync with BenchBear (`v1.9.0+`), which stores the same per-printer map in SQLite and preserves `[spools.machines.<machine_id>]` entries on round-trip push.

SliceBear can also log each sent print as a BenchBear job. Turn on **Log print job to BenchBear** beside **Send to Printer**, or in **Settings → BenchBear Integration**; the app saves this in `ui.toml` as `benchbear_log_jobs` (off by default). After a successful printer upload, SliceBear reads `GET /api/printing` to map the active machine profile id and active spool id to BenchBear's numeric row ids through each row's `slicebear_id`. It then posts to `POST /api/printing/jobs` with title (the G-code file name), `file_path`, `kind = "gcode"`, `grams_used` from the slice estimate, `minutes` rounded to the nearest minute (minimum 1), `status = "printing"` when the printer started the job or `"queued"` otherwise, the resolved `machine_id` and `spool_id`, and notes containing the SliceBear ids. If a machine or spool has not been synced to BenchBear yet, the job still records with a null link and a note that says which row is missing. Logging runs after the printer send returns, so BenchBear being offline never blocks or fails printing; the app adds a non-fatal notice with the log result.

To keep BenchBear stock accurate, turn on **Mark logged jobs done on completion** beside the logging checkbox or in **Settings → BenchBear Integration**; it is saved as `benchbear_sync_job_completion` in `ui.toml` (off by default, enabled only when job logging is on). After the job is logged with a BenchBear id, SliceBear polls the printer every 5 seconds while the app stays open for up to 24 hours. The watch waits until the named file is seen `printing` or `paused`, so a stale `complete` or `operational` state from an earlier print cannot mark the new job done. Moonraker then completes on `complete` and stops on `standby`, `error` or `cancelled`. OctoPrint completes when a print it saw `printing` returns to `operational` at 99% or more progress; `operational` with lower or missing progress stops as interrupted, and cancellation or error states stop without marking the job done. On completion SliceBear calls `POST /api/printing/jobs/{id}/status` with `{"status":"done"}`. BenchBear deducts the linked spool once the first time the job becomes `done`. A stopped print, timeout or BenchBear error adds a non-fatal notice and never changes the printer send. A print that finishes before the first status check sees it printing is not marked done automatically.

Before dispatch, SliceBear also checks the active spool's `remaining_g` against the slice estimate. If the spool is short, the footer shows **Low spool: X g left, Y g needed (spool name)** and the **Send to Printer** tooltip gives the shortfall. This is a warning only; replace or refill the spool, or correct the spool weight in **Spools**, before starting.

## Mesh health and repair

SliceBear checks each mesh before slicing and repairs common STL defects with a
deterministic five-pass pipeline in `slicebear-core` (`mesh_repair.rs`):

1. Weld micro-crack vertices within `5e-5` mm.
2. Remove degenerate (zero-area) and duplicate triangles.
3. Propagate consistent face winding across manifold edges.
4. Extract boundary loops and fill holes with triangles, quads, or ear-clipped polygons.
5. Orient each closed manifold shell to positive outward signed volume.

A clean watertight manifold takes a no-op fast path, so its G-code is byte-identical
to a `--no-repair` slice. Repair runs per packed part before object bounds and painted
faces are built, so object tags and paint stay aligned with the sliced geometry.

The CLI reports the applied repairs as `repaired   <summary>`. When a defect cannot be
fixed automatically (for example non-manifold edges, or an open loop with more than 512
vertices), the report states the remaining mesh issues and slicing continues with the
raw geometry. Use `--no-repair` to skip the pass entirely. In `slicebear-ui`, each model
shows an **OK**, **Repaired**, or **! Mesh** badge in the Models list, **Repair mesh** in
the part context menu runs the pass on demand, and **Auto-repair meshes** toggles the
automatic pass on import and before slicing.

The boundary fill pass groups coplanar loops and bridges inner hole loops into the outer
cap before ear clipping, so hollow cross-sections stay open instead of being sealed across
the bore. In the Plater, **Planar cut...** (Models list menu, part right-click menu, or
selected-part panel) opens a plane dialog with **X mid** / **Y mid** / **Z mid** shortcuts,
editable normal and distance, and a bounds hint. **Slice in half** cuts a manifold part
along `n · p = d` into two numbered watertight halves seated at Z = 0, then repacks the
plate; Undo and Redo restore and reapply the cut. Check **Dowel sockets** to add matching
blind cylindrical holes to both cut faces for separate alignment pins. Set **Sockets**
(1–4), **Diameter** and **Depth**. Sockets keep 1 mm of wall, spacing and bottom
clearance. The cut reports an error in the dialog when the cross-section is too small or
the depth breaks through a half.

To save the result, run `slicebear repair <in> -o <out>` or use **Export STL...** in the
Models list or part context menu. Both write a deterministic binary STL with a fixed
header and the repaired (or split or cut) mesh. A repaired mesh loaded back from the exported
file stays watertight. The desktop export uses the part's current plate position and
transform when the plate is packed; the CLI exports the repaired mesh coordinates as
loaded.

## Common errors

| Message | Cause |
| :--- | :--- |
| `a box envelope requires kinematics = "cartesian"` | `shape = "box"` paired with `kinematics = "delta"` |
| `a delta_cone envelope requires kinematics = "delta"` | `shape = "delta_cone"` paired with `kinematics = "cartesian"` |
| `[machine].id is … but the file is named …` | the profile file stem and `[machine].id` disagree |
| `print.materials.<id>: no such material in materials.toml` | a per-material block with no library entry |
| `cone_start_z_mm (…) does not match the hardware cone start` | hand-written cone values that disagree with the tower geometry |
| `max_z_mm (…) exceeds the lowest tower endstop` | ceiling above what the carriages can reach |
| `arm_length_mm (…) must exceed delta_radius_mm` | impossible delta geometry |
| `motion.max_speed_z_mm_s (…) exceeds the credible ceiling (60)` | a Cartesian Z speed above the leadscrew guard |
| `speeds.external_perimeter_mm_s should not exceed speeds.perimeter_mm_s` | external walls faster than inner walls |
| `print.presets.<id>: not a preset` | a preset block key other than the four intents |
| `print.materials.<id>: key must be the canonical id` | a material block key that would never be matched |
| `gcode template uses unknown placeholder` | a `{…}` name not in the allowed list |
| `the model does not fit the … envelope` | the part is outside the bed or the delta cone |

Run a slice on a small model after every edit; the profile is validated and the
model is tested against the derived envelope before G-code is written.
