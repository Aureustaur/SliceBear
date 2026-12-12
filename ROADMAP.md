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

## Next, ranked by value

1. **Mark bridges that are not top skin.** Marking only looks at solid infill.
   A 1 mm roof over a tunnel prints no bridge spans at all: its lowest solid
   layer turns sparse, so no solid path crosses the air. A 0.6 mm roof on the
   same tunnel prints 18 spans, and a cap on a stem prints 60. Size: medium.

2. **Split the fan statistics.** `fan_boosts` now counts both overhang boosts
   and bridge raises, but the CLI prints it as an overhang figure. The number no
   longer means one thing, and the pipeline test already had to switch to
   `overhang_paths`. Size: small.

3. **Write the bridge rule into the docs.** `bridge_fan_pct` in
   `docs/PRINTERS.md` does not say that only solid infill counts, that 0.4 mm of
   air is the minimum, that a roof thicker than the solid skin gets no spans, or
   that a vendor `bridge_fan_speed = 0` means "use the maximum". Users will ask
   why a bridge got no extra air. Size: small.

4. **Check the README version in the release script.** Each release updates the
   badge and the "(`v1.16.0`)" line by hand. `scripts/check-release-metadata.sh`
   does not look at the README, so a stale badge ships without a failure.
   Size: small.

5. **Deal with the stale `status.md`.** It still says v1.8.0 while `state.md`
   says v1.16.0. Two status files that disagree will mislead the next person or
   agent who reads them. Update it or remove it. Size: small.

6. **Warn when polymer and temperatures disagree.** The polymer picks the melt
   model, and the editor accepts "ABS / ASA" at 210 °C without a word. A soft
   note would catch a wrong pick before it changes flow and temperature
   planning. Size: medium.

7. **Measure the new bridge sampling cost.** The marking now tests up to nine
   points per solid segment. Slice time on the 100 mm cube was not measured. A
   short timing check would show a regression before users feel it.
   Size: small.

8. **Show bridges in the preview legend.** The preview already has a bridge
   colour. Check that the legend names it, so a user can see which spans get
   the bridge fan. Size: small.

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
