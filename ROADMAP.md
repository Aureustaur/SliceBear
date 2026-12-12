# SliceBear roadmap

Updated: 2026-12-12, after the v1.16.0 release. `state.md` keeps the working
record; this file keeps the plan.

## Shipped in v1.16.0

- The importer keeps the fan band of a profile whose `cooling` is off, and a
  vendor `bridge_fan_speed = 0` means "no separate bridge speed".
- Bridge marking finds solid paths that cross open air, needs 0.4 mm of air, and
  the bridge fan reaches the G-code.
- The Filaments page has a Polymer row that saves into `[materials.<id>]`.

## Next, ranked by value

1. **Add a G-code test for the bridge fan.** No test checks that a bridge prints
   its fan value today. Only the planner marking and the run split are covered,
   so a change can break the output with all tests green. Size: small.

2. **Mark bridges that are not top skin.** Marking only looks at solid infill.
   The 4 mm slab tunnel from the v1.16.0 check got no bridge fan; only thin
   layers near the top did, so real bridges lower in a part still miss out.
   Size: medium.

3. **Stop the bridge fan from switching on and off for every span.** One layer
   of the tunnel part has 18 bridge runs, so the fan goes `S179`, `S255`,
   `S179`, `S255`. Many blowers cannot follow that, and it adds wear. Hold the
   bridge fan across neighbouring bridge runs, or use the existing lead time.
   Size: small to medium.

4. **Split the fan statistics.** `fan_boosts` now counts both overhang boosts
   and bridge raises, but the CLI prints it as an overhang figure. The number no
   longer means one thing, and the pipeline test already had to switch to
   `overhang_paths`. Size: small.

5. **Warn when the vendor turned auto cooling off.** The imported PETG band
   (30-100) comes from a section with `cooling = 0`, while the shipped PETG
   profile says 10-30 for layer adhesion. The import should say where the band
   came from, so the user can decide. Size: small.

6. **Check the PETG band in the reference-bundle test.** Real vendor data is
   only covered by the hand-made fixture now. One assertion on the imported
   bundle would catch a parser change on the data that is actually used.
   Size: small.

7. **Write the bridge rule into the docs.** `bridge_fan_pct` in
   `docs/PRINTERS.md` does not say that only solid infill counts, that 0.4 mm of
   air is the minimum, or that a vendor `bridge_fan_speed = 0` means "use the
   maximum". Users will ask why a bridge got no extra air. Size: small.

8. **Check the README version in the release script.** Each release updates the
   badge and the "(`v1.16.0`)" line by hand. `scripts/check-release-metadata.sh`
   does not look at the README, so a stale badge ships without a failure.
   Size: small.

9. **Deal with the stale `status.md`.** It still says v1.8.0 while `state.md`
   says v1.16.0. Two status files that disagree will mislead the next person or
   agent who reads them. Update it or remove it. Size: small.

10. **Warn when polymer and temperatures disagree.** The polymer picks the melt
    model, and the editor accepts "ABS / ASA" at 210 °C without a word. A soft
    note would catch a wrong pick before it changes flow and temperature
    planning. Size: medium.

11. **Measure the new bridge sampling cost.** The marking now tests up to nine
    points per solid segment. Slice time on the 100 mm cube was not measured. A
    short timing check would show a regression before users feel it.
    Size: small.

12. **Show bridges in the preview legend.** The preview already has a bridge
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

## Pointers

- Working record, open issues and commands: `state.md`.
- Machine and material keys: `docs/PRINTERS.md`.
- Architecture and phases: `docs/SPEC.md`.
