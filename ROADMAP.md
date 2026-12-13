# SliceBear roadmap

Updated: 2026-12-12, after the v1.16.0 release and the first follow-ups.
`state.md` keeps the working record; this file keeps the plan.

## Shipped in v1.16.0

- The importer keeps the fan band of a profile whose `cooling` is off, and a
  vendor `bridge_fan_speed = 0` means "no separate bridge speed".
- Bridge marking finds solid paths that cross open air, needs 0.4 mm of air, and
  the bridge fan reaches the G-code.
- The Filaments page has a Polymer row that saves into `[materials.<id>]`.

## Done after v1.16.0

- **G-code test for the bridge fan.** `a_bridge_prints_the_bridge_fan_value`
  lowers the PLA bridge fan to 60 % on a copy of the config and checks that every
  bridge section prints `M106 S153`. It fails when `path_fan` ignores the bridge
  flag (the run then shows the layer fan, S127 on that layer).
- **The bridge fan holds across neighbouring spans.** The fan stays at the
  bridge value for up to 1 s after a span, so the blower does not drop and spin
  up again. A cap on a narrow stem went from 64 fan commands to 6.
- **The importer warns when cooling is off but a band is kept.** The caution
  names the band, so the user can compare it with the shipped material. The
  reference bundle notes Lion PETG at 30-100 % and Lion ABS at 0 %.
- **The bridge rule is in `docs/PRINTERS.md`.** It states solid infill only, the
  0.4 mm minimum and the 1 mm roof result, and that a vendor
  `bridge_fan_speed = 0` means the maximum.

## Next, ranked by value

Updated 2026-12-13. Ranked by risk to a real print, then release safety, then
clarity. Items 1 to 7 are done in the working tree. Item 8 is partly done:
`tree_supports` is documented, the six related keys are not.

1. **Make adaptive layers and overhang cooling two-way too.** Done. `Overrides`
   takes `Option<bool>` for both, so an unticked box wins, with a test.

2. **Warn when the active profile is older than the shipped one.** Done. The
   Plater names the Z limits, flow and endstops that differ, and never writes
   the file. The check covers Bearpole and 3DLS.

3. **Mark bridges that are not top skin.** Done. The anchor test now probes
   around every point, so a solid strip that only fills the gap counts. The 1 mm
   roof prints its span, and the 0.6 mm roof still prints 18.

4. **Fix the Plater toggle bookkeeping.** Done. The adaptive and supports
   checkboxes no longer mark Print Settings as modified, so a quick toggle no
   longer pins the whole print block in `ui.toml`. The profile editor still
   marks itself when its own controls change.

5. **Split the fan statistics.** Done. `Stats` has `overhang_boosts` and
   `bridge_boosts`; a lead-time command counts for the path it prepares for. The
   CLI prints the overhang boost with the path count and the bridge raises on
   their own line.

6. **Cover README and `Cargo.lock` in the release check.** Done. The badge,
   the intro line and the four lock entries must carry the workspace version.
   A stale spot stops the check and the message names it.

7. **Add `--no-supports` to the CLI.** Done. It sets the supports override to
   `Some(false)`, so a script can turn off a stale profile value. The two
   support flags conflict, and neither keeps the profile value.

8. **Document the tree-support keys.** `tree_branch_spacing_mm`,
   `tree_trunk_diameter_mm`, `tree_max_tip_drift_mm`, `tree_clearance_mm`,
   `tree_build_plate_only` and `tree_min_overhang_area_mm2` have no entry in
   `docs/PRINTERS.md`. Size: small.

9. **Deal with the stale `status.md`.** It says v1.8.0; two records that
   disagree waste time. Update it or remove it. Size: small.

10. **Add a test helper that copies and patches a config dir.** Three tests now
    copy `configs/` by hand to change one key. One helper keeps them from
    drifting as the schema grows. Size: small.

11. **Warn when polymer and temperatures disagree.** "ABS / ASA" at 210 °C
    passes without a word, and the polymer drives the melt model. Size: medium.

12. **Measure the bridge sampling cost, and name bridges in the preview
    legend.** The marking tests up to nine points per solid segment, and a
    legend that names the colour lets a user verify the bridge fan. Size: small.

Outside the code: open the v1.18.2 release page or the Actions run and confirm
that the archives and checksums exist.

## Later

- Print a part with a painted support enforcer and a blocker, and check
  breakaway and the surface finish at the pad.
- Print two small parts in sequential mode on the 3DLS and confirm the gantry
  clearance and the lift between parts.
- Validate calibration write-back on both firmware targets: Klipper pressure
  advance on Bearpole and Marlin linear advance on the 3DLS.
- Slice a second support model and record the rim and bare numbers next to the
  Lion part.
- Decide the `[traits]` question: the reference profiles stay without it until
  the Mod & Hardware Physics Wizard measures both machines.
- Find the dark jagged lines on a plain 100 mm cube in the 3D preview.
- Decide which file owns roof behaviour; the roof tests now live in two places.
- Print the 0.6 mm roof tunnel and look at the bridge surface.

## Pointers

- Working record, open issues and commands: `state.md`.
- Machine and material keys: `docs/PRINTERS.md`.
- Architecture and phases: `docs/SPEC.md`.
