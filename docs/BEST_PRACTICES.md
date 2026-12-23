# SliceBear Starting Best Practices (Printer × Material)

These baselines combine the print-reliability fixes proven during SliceBear print validation and are built directly into:

- **Printer Setup Wizard** (`slicebear-ui`: *Printers > New printer...*)
- **Setup & Tune Guide** (`slicebear-ui`: *Printers > Setup & tune...*)
- **Calibration & Quick Tune** (`slicebear-ui`: *Calibrate* tab & `slicebear calibrate`)
- **Example Templates** (`examples/cartesian.toml`, `examples/corexy.toml`, `examples/delta.toml`, `examples/materials.toml`)
- **Core Lookup Table** (`crates/slicebear-core/src/best_practices.rs`)

---

## 1. Universal First-Layer & Reliability Rules

| Setting | Proven Baseline | Why |
| :--- | :--- | :--- |
| `speeds.first_layer_mm_s` | `20–25 mm/s` (`15–20` for TPU) | Slow first-layer deposition gives hot polymer time to wet the bed without curling corners. |
| `motion.accel.first_layer_mm_s2` | `500 mm/s²` | Prevents inertial ringing and sharp corner lift on Layer 0. |
| `machine.first_layer_extrusion_width_mm` | `0.50 mm` (for `0.40 mm` nozzle; `1.25×` nozzle) | Rounded-bead squish without over-packing adjacent lines (`200%` widths caused plow ridges). |
| `materials.*.first_layer_flow_ratio` | `1.05` (`105%`) | Slightly extra first-layer volume fills microscopic bed texture without changing nominal Z height. |
| `materials.*.first_layer_z_offset_mm` | `0.00 mm` | Avoid pushing Layer 0 too high (`+0.04 mm` on PETG pushed a `0.25 mm` layer to `0.29 mm` and hurt adhesion). |
| `print.skirt_loops` / `skirt_distance_mm` | `1` loop at `3.0 mm` | Primes nozzle pressure before the first part wall when no brim is active. |
| `print.infill_overlap_pct` | `25.0%` | Anchors solid/sparse infill solidly into inner perimeters with no wall-fill gap. |
| `print.tree_trunk_diameter_mm` / `tree_max_tip_drift_mm` | `6.0 mm` trunk / `20.0 mm` drift | Prevents slender tree trunks from tipping and allows branches to reach bed-anchored trunks cleanly. |

---

## 2. Printer Archetype Baselines (`0.40 mm` Nozzle)

| Archetype | Kinematics & Z-Hop | Max XY / Print / Travel / Z Speed | Max Accel / L0 Accel | Default Flow Cap | Cooling Defaults |
| :--- | :--- | :--- | :--- | :--- | :--- |
| **Bed-Slinger** (Ender / Prusa style) | `cartesian`, `sloped` Z-hop `0.3 mm` (leadscrew quantized `0.04 mm`) | `250 / 120 / 180 / 10 mm/s` | `2000 / 500 mm/s²` | `12.0 mm³/s` | `axial` (`0%` floor, `100%` cap, `250 ms` lead) |
| **CoreXY** (Voron / Bambu-class) | `cartesian`, `sloped` Z-hop `0.3 mm`, arc fitting on (`klipper`) | `400 / 250 / 350 / 20 mm/s` | `5000 / 500 mm/s²` | `18.0 mm³/s` | `radial5015` (`10%` floor, `100%` cap, `350 ms` lead) |
| **Delta** (FLSUN / Kossel style) | `delta`, `spiral` Z-hop `0.3 mm` (`0.4 mm` radius), arc fitting on (`klipper`) | `350 / 180 / 250 / 200 mm/s` | `3500 / 500 mm/s²` | `14.0 mm³/s` | `radial5015` (or `cpap`: `12%` floor, `40%` cap, `650 ms` lead) |

### Extruder Drive Baseline

| Drive Type | `base_retract_mm` | `retract_speed_mm_s` | `retract_min_travel_mm` | Starting PA / LA Range |
| :--- | :--- | :--- | :--- | :--- |
| **Direct Drive** | `0.8 mm` | `35 mm/s` | `1.5 mm` | `0.00 – 0.08` (step `0.01`; `0.00 – 0.12` for TPU) |
| **Bowden** | `4.5 mm` | `45 mm/s` | `2.0 mm` | `0.20 – 0.80` (step `0.10`) |

---

## 3. Material Starting Profiles

| Material | Nozzle / L0 | Bed / L0 | Flow Cap | Fan (Min–Max / Bridge) | Fan Off / Full Layer | Retract Mult (Override) / Wipe | Support Gap / Interface | Key Reliability Note |
| :--- | :--- | :--- | :--- | :--- | :--- | :--- | :--- | :--- |
| **PLA** | `210 / 215 °C` | `60 / 60 °C` | `20.0 mm³/s` | `35–100%` / `100%` | `3` / `5` | `1.00×` / `0.0 mm` | `0.20 mm` / `3 @ 0.45 mm` | High cooling after Layer 3. |
| **PLA+** | `220 / 225 °C` | `60 / 60 °C` | `18.0 mm³/s` | `30–100%` / `100%` | `3` / `5` | `1.00×` / `0.0 mm` | `0.20 mm` / `3 @ 0.45 mm` | Slightly hotter for inter-layer strength. |
| **PETG** | `240 / 245 °C` | `75 / 75 °C` | `14.0 mm³/s` | `0–0%` / `0%` | `2` / `0` | `1.15×` / `2.0 mm` | `0.25 mm` / `3 @ 0.50 mm` | Keep fan off (`0%`) to avoid delamination; keep L0 Z offset `0.00 mm`; enable `avoid_crossing_perimeters`. |
| **ASA** | `260 / 265 °C` | `95 / 95 °C` | `15.0 mm³/s` | `0–20%` / `15%` | `4` / `6` | `1.00×` / `1.0 mm` | `0.22 mm` / `3 @ 0.50 mm` | Heat-soak bed at `95 °C`; `5.0 mm` auto-brim prevents corner warp. |
| **TPU** | `230 / 235 °C` | `45 / 45 °C` | `3.5 mm³/s` | `40–60%` / `80%` | `0` / `0` | `0.30×` (`0.2 mm` Direct / `1.5 mm` Bowden) / `0.0 mm` | `0.25 mm` / `3 @ 0.50 mm` | Cap flow ≤ `3.5 mm³/s` and keep retraction minimal to prevent buckling. |

---

## 4. Printer × Material Starting Speeds & Walls

Note: `PLA` and `PLA+` stay on the machine's base `[speeds]` so `Draft / Functional / Strong / Fine` presets continue to scale them. `PETG`, `ASA`, and `TPU` use `[print.materials.<id>]` overrides.

| Printer × Material | Walls / Top / Bot | Infill | Perim / Ext / Infill / Solid / L0 (`mm/s`) | Max Print / Travel (`mm/s`) | Crossing-Only Retract |
| :--- | :--- | :--- | :--- | :--- | :--- |
| **Bed-Slinger × PLA / PLA+** | `3 / 4 / 3` | `15%` `rectilinear` | `60 / 40 / 80 / 45 / 20` | `100 / 180` | `false` |
| **Bed-Slinger × PETG** | `3 / 5 / 4` | `15%` `grid` | `50 / 35 / 65 / 40 / 20` | `80 / 180` | `true` |
| **Bed-Slinger × ASA** | `3 / 4 / 4` | `20%` `rectilinear` | `50 / 35 / 65 / 40 / 20` | `80 / 180` | `false` |
| **Bed-Slinger × TPU** | `3 / 3 / 3` | `15%` `gyroid` | `30 / 25 / 35 / 25 / 15` | `40 / 150` | `true` |
| **CoreXY × PLA / PLA+** | `3 / 4 / 3` | `15%` `rectilinear` | `140 / 90 / 180 / 100 / 25` | `220 / 350` | `false` |
| **CoreXY × PETG** | `3 / 5 / 4` | `15%` `grid` | `90 / 55 / 110 / 65 / 25` | `130 / 250` | `true` |
| **CoreXY × ASA** | `3 / 4 / 4` | `20%` `rectilinear` | `100 / 60 / 130 / 75 / 25` | `150 / 280` | `false` |
| **CoreXY × TPU** | `3 / 3 / 3` | `15%` `gyroid` | `35 / 25 / 40 / 30 / 20` | `45 / 200` | `true` |
| **Delta × PLA / PLA+** | `3 / 4 / 3` | `15%` `rectilinear` | `120 / 65 / 150 / 70 / 25` | `180 / 250` | `false` |
| **Delta × PETG** | `3 / 5 / 4` | `15%` `grid` | `80 / 45 / 100 / 60 / 25` | `120 / 200` | `true` |
| **Delta × ASA** | `3 / 4 / 4` | `20%` `rectilinear` | `80 / 50 / 100 / 60 / 25` | `120 / 220` | `false` |
| **Delta × TPU** | `3 / 3 / 3` | `15%` `gyroid` | `35 / 25 / 40 / 25 / 20` | `45 / 180` | `true` |

---

## 5. Recommended Calibration & Quick-Tune Order

For the fastest end-to-end tuning on `v2.0.0`, start with the **1-Print Master Calibration Plate** (`<= 104×80 mm`, available in **Calibrate** and via `slicebear calibrate master`):
- **New Spool (locked temp):** Combines First-Layer Squish, Flow Ratio Tiles, Dimensional & Holes Coupon, scoped PA/LA L-chevron, and Retract & Wipe stringing posts, plus optional Max Flow or VFA Sweep fin.
- **Cold-Start (staged temp):** Prints flat coupons at nominal temp through `4.0 mm`, then a 5-zone Temp & Bridge tower above `4.0 mm`.

Or run standalone tests in this order:

1. **Hardware Fingerprint** *(once per printer or after hotend/extruder/blower mods)* — measures max volumetric flow, clean acceleration ceiling, and blower spin-up lead time.
2. **Quick Tune 1: Temp & Bridge** *(~10 min, ~4 g per new spool)* — 5 tactile zones (`nozzle - 10 °C` to `nozzle + 10 °C` in `5 °C` steps). Locks in `nozzle_temp_c`.
3. **Quick Tune 2: Retract & Wipe** *(~6 min, ~2 g per new polymer/spool)* — 5 tactile zones locked to the Pass 1 temperature:
   - **Direct Drive**: `0.40 – 1.60 mm` (step `0.30`) for PLA/ASA; `0.60 – 1.80 mm` (step `0.30`, wipe `0.5 – 2.5 mm`) for PETG; `0.00 – 0.80 mm` (step `0.20`) for TPU.
   - **Bowden**: `2.00 – 5.00 mm` (step `0.75`) for PLA/ASA; `2.60 – 5.00 mm` (step `0.60`, wipe `0.5 – 2.5 mm`) for PETG; `0.50 – 2.50 mm` (step `0.50`) for TPU.
4. **First-Layer Squish Patches & Flow Ratio Tiles** — fine-tunes `first_layer_flow_ratio` and `flow_ratio`.
5. **Dimensional & Holes Coupon** — measures caliper error to compute `shrinkage_xy_pct`, `xy_hole_compensation_mm`, and `elephant_foot_compensation_mm`.
6. **Pressure Advance** *(once per polymer family)* — `0.00 – 0.08` (step `0.01`) on Direct Drive; `0.20 – 0.80` (step `0.10`) on Bowden.
7. **VFA Speed Sweep** *(optional)* — records resonance bands into `[traits.motion].avoid_speed_bands` for automatic `SolverPipeline` dodging.
8. **Optional Max Flow Tower** — refines a filament's `max_volumetric_flow_mm3_s` without re-running the full Fingerprint.

Use the **Tuning Scorecard** (on **Calibration** and **Setup & Tune**) to track uncalibrated parameters per `(machine × material)` and launch tests in one click, and the **Effective Tuning Inspector** (on **Print Settings** and **Filaments**) to verify which layer supplies each active value.

> **Per-spool & per-printer write-back:** In the **Calibrate** tab (including Quick Tune and Master Plate), *"Also save calibrated value to active spool (<name>) for <machine>"* is checked by default whenever an active spool matches the selected material. Measured results write to `[spools.machines.<machine_id>]` in `filament.toml`, letting each spool keep distinct tuned values per printer and sync cleanly with BenchBear (`v1.9.0+`).
