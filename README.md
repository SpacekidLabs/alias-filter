# ALIAS FILTER

**A digital ceiling you move. Highs above it are not cut: they fold back down below it.**

A VST3 / CLAP / AU effect by SpaceKidLabs, written in Rust with nih-plug. It does to any sound what
the [ALIAS](https://spacekidlabs.com/tools/alias) synth does to its harmonics.

![ALIAS FILTER](docs/editor.png)

## How it works

The sound is sampled again at a virtual rate of twice the ceiling, with no anti-alias filter, then
rebuilt cleanly at that same moving rate. Whatever is above the ceiling lands where a real converter
at that rate would put it: with the ceiling at 2 kHz, a 3 kHz tone becomes 1 kHz. A bitcrusher folds
too, but leaves a layer of copies above the ceiling. This does not.

- **Ceiling**: 100 Hz to 20 kHz. Turn the knob or drag the line on the screen.
- **Reso**: what touches the ceiling rings.
- **Wide**: left and right get different ceilings. Starts at 0.
- **Floor**: a second wall under the ceiling; lows bounce up off it. It keeps its distance (1 to 6
  octaves) while the ceiling moves. Drag the red line, or the number under the button.
- **Mix**: dry and folded, in time with each other.
- **Output**: −24 to +12 dB on the processed sound. Not saved in presets, so your level stays when you
  change preset.
- **BYPASS**: the dry sound, with a short fade. The window dims while it is on.

On the screen, red stayed where it was, blue bounced, and pale shows where the bounced part came
from. Drag up or right to turn a knob, Shift for fine, double-click to reset. Click the preset's name
for the menu, which also saves your own. Drag the corner to resize.

The delay is fixed at 10.7 ms (512 samples at 48 kHz) and reported to the host. Below a ceiling of
about 200 Hz the edge gets softer, because fewer samples of the slow virtual rate fit in it.
A safety limit keeps the folded sound under 0 dBFS; Output comes after it. Silence in, silence out.

## Build

```sh
cargo xtask bundle alias-filter --release && /usr/bin/python3 scripts/bundle-au.py
cargo test --release
cargo run --release --example render -- in.wav out_dir   # every preset, with levels and speed
```

`cargo run --release --features demo --bin alias-filter-demo -- --backend dummy` opens the window as an
app that plays itself (`ALIAS_FILTER_PRESET=3` starts on the fourth preset).

## License

GPL-3.0-or-later. Third-party parts: see [THIRD_PARTY.md](THIRD_PARTY.md).
