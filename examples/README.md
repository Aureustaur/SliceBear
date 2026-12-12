# Example machine profiles

Three generic, working starting points for printers that are not the reference
fleet in `configs/`:

| File | Kinematics | Firmware | Envelope |
| :--- | :--- | :--- | :--- |
| `cartesian.toml` | Cartesian | Marlin | `235 x 235 x 250 mm` box |
| `corexy.toml` | CoreXY (Cartesian box) | Klipper | `250 x 250 x 250 mm` box |
| `delta.toml` | Delta | Klipper | `r = 130 mm` bed, `300 mm` ceiling, cone from z `262.67 mm` |
| `materials.toml` | — | — | PLA and PETG base profiles, no per-machine overrides |

Either firmware can drive either envelope: a Klipper Cartesian (Voron, Klipper
Ender) and a Marlin delta use the same files with `firmware` changed. All three
profiles load, build their envelope, and slice the bundled
`tests/100mm_test_cube.stl` in the test suite
(`crates/slicebear-core/tests/examples.rs`), which is what makes them useful as
templates rather than documentation-only samples.

## Use them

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

When the config directory holds exactly one machine profile, `--machine` can be
omitted; with several it is required and the CLI lists them. `--material`
defaults to `pla` when the library defines it, otherwise to the library's only
material.

## Adapt them

Everything in a machine file is validated on load, and delta geometry is
recomputed and cross-checked against Klipper's own cone math before any G-code is
written. The complete schema, the derivation of the delta envelope, the
preset/material precedence chain, and the validation errors you are likely to
hit while filling in your own values are documented in
[docs/PRINTERS.md](../docs/PRINTERS.md).
