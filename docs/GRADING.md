# Colour grading

Pano360 grades still JPEGs non-destructively. The original pixels stay untouched until you save; the
grade is a settings snapshot that is part of the undo history.

## Controls and scales

All scales are Pano360's own. They are **not calibrated** against any other editor.

| Group | Control | Range | What it does |
| --- | --- | --- | --- |
| Enhance | Strength | 0…100 | Fixed blend: shadows +0.35, highlights −0.30, contrast +0.10, vibrance +0.40, saturation +0.05 (each × strength/100), added to Adjust |
| Adjust | Exposure | −100…100 | Linear-light gain, ±100 = ±2 stops |
| | Highlights | −100…100 | Bump peaking at 2/3 luma, ±0.14 × 6.75·L²(1−L) |
| | Shadows | −100…100 | Bump peaking at 1/3 luma, ±0.14 × 6.75·L(1−L)² |
| | Contrast | −100…100 | S-curve, slope 1 ± 0.6 at mid grey |
| | Brightness | −100…100 | Midtone gamma L^(2^(−0.8·b)), ends fixed |
| | Black point | −100…100 | + raises the input black by up to 0.12 (crush); − raises the output black by up to 0.10 (lift) |
| | Saturation | −100…100 | Chroma × (1 + s); −100 = monochrome |
| | Vibrance | −100…100 | Chroma × (1 + v·(1 − sat)²) for v > 0; greys unchanged |
| | Temperature | −100…100 | Red/blue gains 2^(±0.25·t), luminance-normalised; − = cooler |
| | Tint | −100…100 | Green gain 2^(−0.2·t); + = magenta |

Each group has a bypass switch. A grade whose active groups are all zero (or bypassed) is treated as
"no change": saves then keep the lossless metadata-only path, byte for byte.

## Processing order

1. White balance and exposure in linear RGB (sRGB decode table).
2. Tone curve on luma (Rec. 709 weights on the encoded values): black point → shadows → highlights →
   contrast → brightness. The 1024-entry table is forced to be non-decreasing.
3. Chroma follows the tone change with √(L′/L), limited to 0.6…1.6.
4. Saturation and vibrance around the pixel's luma.
5. Gamut compression towards the pixel's own luma (keeps hue and luma), then 8-bit rounding.

The transform is global (the same input colour always gives the same output). It runs after sampling
in the 360° view, the flat view and flat exports, and on the original pixel grid for saves. With
Turn/Tilt/Roll the panorama is re-projected first and graded once before a single JPEG encode.
Missing areas and the black outside the sphere are not graded. A partial panorama can be graded even
though it can't be rotated.

## Not available yet

Definition, clarity, haze reduction and colour noise reduction need local (spatial) processing and
are not implemented.

## Presets

- **Neutral** – no change.
- **Woodland backlight (approx.)** – slider positions transcribed from one reference screenshot of
  another editor: Enhance 43; Highlights −1, Contrast +1, Brightness +19, Black point −41,
  Saturation +5, Vibrance +30, Temperature −7, the rest 0. The other editor's scales, curves and
  operation order are unknown, so the result is only an approximate look. The direction of its Black
  point slider is unverified; here −41 lifts the blacks.

## Calibrating against another editor

`examples/grade_pairs.rs` measures aligned exports (same image, projection, size and export quality;
avoid UI screenshots):

```
cargo run --release --example grade_pairs -- chart chart.jpg
cargo run --release --example grade_pairs -- compare neutral.jpg graded.jpg --preset 1
```

`compare` reports the tone mapping per luma bin, luma percentiles, clipped fractions, chroma gain by
starting saturation, the spread of outputs for identical inputs (a global transform keeps this at the
JPEG noise level; compare with two neutral exports) and, with `--preset`, the residual of a Pano360
preset against the graded export.

Suggested export set, all from the same source, with clarity-type effects off:

1. All effects off (neutral baseline), exported twice to measure JPEG noise.
2. Enhance-type effect alone at the reference strength, and at maximum; enabled at zero separately.
3. Manual adjustments alone with the reference values; then the combined reference.
4. Single-slider sweeps (for example Black point, Brightness, Vibrance at −100, −50, +50, +100).

Without such pairs, the presets ship as explicitly approximate looks.

## Measured

- 8192 × 4096 RGB buffer graded in about 0.31 s (release build, all cores, `cargo test --release
  grade_8k -- --ignored --nocapture`); the full-resolution save holds one extra copy of the image
  (about 100 MB at 8K) while grading.
- Self-test: the saved copy matches the preview transform with a mean difference of 0.3 levels after
  JPEG encoding.
