# Color grading

Pano360 grades still JPEGs non-destructively. The original pixels stay untouched until you save; the
grade is a settings snapshot that is part of the undo history.

## Controls and scales

Sliders run −100…100 (Enhance 0…100). "Calibrated" means fitted to reference exports (see
Calibration); the others use Pano360's own shapes.

| Group | Control | Model | Status |
| --- | --- | --- | --- |
| Enhance | Strength | Curve on the brightest channel (HSV value), colors scaled with it, saturation × (1 + 0.172·s) about it; s = strength / 43 | calibrated at 43, linear beyond |
| Adjust | Exposure | Linear-light gain, ±100 = ±2 stops | own |
| | Highlights | Luma-additive bump peaking at 2/3, ±0.14 × 6.75·L²(1−L) | own |
| | Shadows | Luma-additive bump peaking at 1/3, ±0.14 × 6.75·L(1−L)² | own |
| | Contrast | Luma-additive S-curve, slope 1 ± 0.6 at mid gray | own |
| | Brightness | Per channel: c + A·c^1.764·(1−c), A = 1.095 × slider (capped at 0.95) | calibrated |
| | Black point | Luma-additive: −0.1237 × slider × (1−L)²; − lifts, + deepens | calibrated (− side) |
| | Saturation | Chroma × (1 + slider) about luma; −100 = monochrome | own |
| | Vibrance | Chroma × (1 + 1.406·v·(1−s)^6.27), s = HSV saturation; grays unchanged | calibrated |
| | Temperature | Linear-light gains R × 2^(0.151·t), B × 2^(−0.219·t); − = cooler | calibrated |
| | Tint | Green gain 2^(−0.2·t); + = magenta | own |

Each group has a bypass switch. A grade whose active groups are all zero (or bypassed) is treated as
"no change": saves then keep the lossless metadata-only path, byte for byte.

## Processing order

0. Balanced (developed RAW panoramas only, see below): `mix(base, table(base), amount / 100)` on the
   developed, ungraded sRGB values. Reduce blue tint follows (developed X5 panoramas only, see below).
1. Enhance on the encoded values.
2. White balance and exposure in linear RGB.
3. Luma-additive tone (black point, shadows, highlights, contrast): every channel moves by the same
   amount, so colorfulness is kept. The tables are forced to be non-decreasing.
4. Brightness per channel.
5. Saturation and vibrance about the pixel's luma.
6. Gamut compression towards the pixel's own luma (keeps hue and luma).
7. Look (LUT), blended with the result by its Amount, then 8-bit rounding.

The transform is global (the same input color always gives the same output). It runs after sampling
in the 360° view, the flat view and flat exports, and on the original pixel grid for saves. With
Turn/Tilt/Roll the panorama is re-projected first and graded once before a single JPEG encode.
Missing areas and the black outside the sphere are not graded. A partial panorama can be graded even
though it can't be rotated.

## Calibration

Reference: five aligned full-resolution exports (11968 × 5984) of one backlit woodland panorama from
another editor, with its clarity effect off: neutral, enhance-type effect at 43, manual adjustments
(Highlights −1, Contrast +1, Brightness +19, Black point −41, Saturation +5, Vibrance +30,
Temperature −7), both combined, and Black point −41 alone. The original photo matches the neutral
export to within 0.5 levels on average.

Findings:

- Black point, brightness, temperature and vibrance are **global**: after the best possible global
  color lookup the residual (1.6–1.8 levels RMS) equals the JPEG baseline between two neutral
  exports.
- Black point −41 lifts black by 12.9 levels and fades as (1−L)² (fit residual 0.4 levels on the gray
  curve); colorfulness unchanged, so it is applied luma-additively.
- Brightness fits best per channel (it compresses color in bright tones and expands it in dark ones).
- Temperature −7 mainly raises blue (+2 levels on mid grays) and lowers red slightly.
- Vibrance weights muted colors strongly ((1−s)^6.3).
- The enhance-type effect is **mostly global but partly local**: after a global lookup 3.7 levels RMS
  remain, about +2 levels in dark surroundings and −0.8 in bright ones. Its global part behaves like
  a curve on the brightest channel with a saturation boost about it (blue sky gets darker at equal
  luma). An HSV-style model reaches 4.8 levels RMS against 10.7 for a luma-preserving one. The local
  part is not modelled.
- Enhance before Adjust fits the combined export better than the reverse (4.76 vs 4.85 levels RMS in
  the prototype).

Before/after, RMS error against each export in 8-bit levels (every 8th row and column, Pano360 grading
the original photo; `cargo run --release --example grade_eval -- <original> <reference-dir>`):

| Export | No grade | Before | After |
| --- | ---: | ---: | ---: |
| Black point −41 | 4.68 | 2.21 | 1.24 |
| Enhance 43 | 8.82 | 8.49 | 4.77 |
| Adjust values | 9.60 | 4.54 | 2.47 |
| Combined preset (check only, not fitted) | 12.08 | 11.15 | 5.18 |

Mean luma change by luma range for the combined preset — reference: +6.40 / +7.42 / +11.80 / +10.11 /
+2.69, Pano360 after: +6.13 / +6.94 / +11.75 / +9.85 / +0.97 (ranges 0–32, 32–64, 64–128, 128–192,
192–256). RGB spread (mean max − min): reference 57.42, Pano360 56.68.

Visual check (sky, branches against sky, stone, deep shadow): no halos; Pano360's sky is slightly
lighter than the reference. Black clipping stays at the reference level (0.00 %; Enhance alone 0.14 %
against 0.12 %). The original already has a
clipped blue channel in 37 % of the samples (bright sky); Pano360 keeps that, while the reference pulls
those values down by a few levels — clipped pixels have no texture to recover either way.

Not verified: other scenes (daylight, backlit faces, indoor mixed light, night), the positive Black
point side, Exposure, Highlights, Shadows, Contrast, Saturation and Tint shapes, and Enhance strengths
other than 43.

## Look (LUT)

**Load…** reads a `.cube` file: a 3D table (2…129 per side), a 1D table (up to
65 536 entries), or both (the 1D shaper runs first). `TITLE`, `DOMAIN_MIN`, `DOMAIN_MAX`,
`LUT_1D_INPUT_RANGE`, `LUT_3D_INPUT_RANGE` and `#` comments are understood; other keywords are
ignored. 3D tables use tetrahedral interpolation. Input and output are the photo's sRGB values 0…1,
so LUTs meant for log footage (S-Log, V-Log, …) will look wrong on JPEGs. Amount 0…100 blends the
look with the graded picture; Amount 0 or the bypass switch keep saves lossless.

**Save…** samples the whole grade (Enhance, Adjust and Look) on a 33³ grid. Loading that
file back reproduces the grade within 0.02 levels on average and 7 levels at most on the demo
panorama (self-test "color lut"). Imported tables stay in memory for the session and are not stored
in the photo.

The reader is Pano360's own (`src/lut.rs`); the `.cube` crates checked on crates.io (oximedia-lut
0.2, filmcraft_color 0.9) were very new when this was written.

## Balanced (RAW panoramas)

For a panorama developed from an Insta360 X5 or ONE X2 DNG with the Natural profile, the RAW
section of the Color panel offers **Balanced**. Balanced is a camera-specific 33³ sRGB table measured
for Natural (`x5-rt-1`) with RawTherapee 5.13, and offered with X5 Natural `x5-rt-2` and ONE X2
Natural `x5-rt-1`: `balanced-x5-v1` for the X5 (11904 × 5952) and
`balanced-x2-v1` for the ONE X2 (3040 × 6080), in `assets/raw/looks/`. The table is chosen from the
validated camera layout, the actual profile ID and revision and the engine version of the development, never
from file names; any other combination is unsupported and Balanced is bypassed (the choice is kept and
comes back on a matching base, also after undo/redo). It runs first, before Enhance, Adjust and the Look,
with the same tetrahedral sampler as imported looks. Grays are unchanged at every amount (all 256 levels
tested); at 100 % the study fixtures are reproduced within one level, for example X5
[121, 174, 183] → [128, 172, 186] and ONE X2 [121, 174, 183] → [123, 173, 185].

- Original or Amount 0 → the grade is identical to before (saves stay lossless when nothing else changed).
- First choice 50 %, then the last amount above zero in this document; 100 % is one click.
- The eye icon in the Color panel header shows the picture without any color changes while it is held.
- Saves, flat exports and **Save…** include Balanced once; EXIF Software records the table and
  amount (`… · balanced-x5-v1 50%`). A saved JPEG is a normal photo: nothing is applied again when it is
  opened.
- Loading a copy of the same table as a look (any title or file name) turns Balanced on at 100 % instead;
  a look with identical contents never runs together with Balanced.

## Reduce blue tint (X5 RAW panoramas)

Natural leaves a slight blue cast on white and gray surfaces of X5 photos. **Reduce blue tint** scales the CIE Lab
chroma of pale blue by `1 − amount × weight`; lightness stays, grays and all other colors stay exact. The weight is
1 for hues 240–300° up to chroma 14 and fades smoothly to 0 at hue 205° and 325° and at chroma 40, so a clear sky is
untouched.

- X5 DNGs open at 60 %; double-click returns there and 0 % is the unchanged development, byte for byte. Opening with
  60 % does not count as a change.
- Only for X5 Natural (`x5-rt-2`) with RawTherapee 5.13, like Balanced (`bluetint::available`). Other profiles and the
  quick preview bypass it and keep the amount; other cameras do not show it.
- It runs after Balanced, because the Balanced table was measured on the plain development.
- Saves, flat exports and **Save…** include it once; EXIF Software records it (`… · blue-tint-x5-v1 60%`).
- 60 % was chosen from 35, 60 and 85 %, then preferred over 0 % for 10 of 10 other photos in a comparison without
  labels (one person, one X5). At 85 % clouds turned cream.

## Not available yet

Definition, clarity, haze reduction and color noise reduction need local (spatial) processing and
are not implemented.

## Presets

A **Preset** sets Enhance and Adjust only; the Look, Balanced and Reduce blue tint stay.
**Discard changes** (arrow beside Save) returns the whole document to how it was opened: no adjustments, no look,
Balanced off (Original), Reduce blue tint at 60 % for an X5 DNG, and can be undone with Ctrl+Z.

- **Neutral** – no change to the adjustments.
- **Woodland backlight** – the reference settings: Enhance 43; Highlights −1, Contrast +1,
  Brightness +19, Black point −41, Saturation +5, Vibrance +30, Temperature −7.

## Tools

- `examples/grade_eval.rs` – the before/after numbers above, and `--crops out.png x,y …` for side-by-side
  crops (original | Pano360 | reference).
- `src/lut.rs` – `.cube` reader/writer and tetrahedral interpolation.
- `examples/grade_pairs.rs` – test chart and a generic comparison of two aligned exports (tone
  mapping, percentiles, clipping, chroma gain, same-input spread).

## Measured speed

- 8192 × 4096 RGB buffer graded with the Woodland backlight preset in 0.52–0.57 s (release build,
  all cores, `cargo test --release grade_8k -- --ignored --nocapture`); the uncalibrated first
  version took about 0.3 s. The full-resolution save holds one extra copy of the image (about 100 MB
  at 8K) while grading.
