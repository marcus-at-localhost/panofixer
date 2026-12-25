# X5 RAW sharpness study — results

Date: 2026-12-21. Study plan: [2026-12-21-x5-raw-sharpness.md](../plans/2026-12-21-x5-raw-sharpness.md).
Spec: [2026-12-21-x5-raw-sharpness.md](2026-12-21-x5-raw-sharpness.md).

All generated images, crops, sidecars and measurement files stayed outside Git under
`research/x5-sharpness/` (next to `app/`). No photo source was modified. The optional
sharpening prototype was tested in Task 2 and removed again after neither candidate passed
acceptance; the retained tree contains no sharpening option or prototype source file.

## Task 1 — Full-resolution baseline

### Sources and reference identities

| Item | Path | Size / timestamp |
| --- | --- | --- |
| X5 DNG 074 | `D:/Photos/@360/_X5/IMG_20261030_210537_00_074.dng` | 141 884 151 bytes |
| Camera JPEG 074 | `D:/Photos/@360/_X5/IMG_20261030_210537_00_074.jpg` | 11904 × 5952, EXIF 2026-10-30 21:05:47 |
| X5 DNG 083 | `D:/Photos/@360/_X5/IMG_20261114_153352_00_083.dng` | 141 869 661 bytes |
| Camera JPEG 083 | `D:/Photos/@360/_X5/IMG_20261114_153352_00_083.jpg` | 11904 × 5952, EXIF 2026-11-14 15:34:00 |
| X5 DNG 140 | `D:/Photos/@360/_X5/IMG_20261128_145340_00_140.dng` | 141 869 664 bytes |
| Camera JPEG 140 | `D:/Photos/@360/_X5/IMG_20261128_145340_00_140.jpg` | 11904 × 5952, EXIF 2026-11-28 14:53:48 |
| Retouched JPEG 074 (excluded) | `D:/Photos/2026/2026-10-30/IMG_20261101_074711_053.jpg` | 11968 × 5984, EXIF 2026-10-31 03:05:37 |

The retouched JPEG was checked for the exclusion rule: it is a different size (11968 × 5984
instead of 11904 × 5952), a later timestamp and a retouched export. It was used only for context
and contributes no measurement. The existing `IMG_20261030_210537_00_074-Soft.jpg` in the same
folder is a prior Soft export of frame 074 and was not used as the reference; the camera JPEG from
`_X5` is the reference.

### Commands and baseline timings

Built with `cargo build --release` in `app/`. Engine:
`../research/.rt513/RawTherapee_5.13_win64_x86_64_release/rawtherapee-cli.exe`
(RawTherapee 5.13; resolved to `E:/WEB/panofixer/research/.rt513/RawTherapee_5.13_win64_x86_64_release/rawtherapee-cli.exe`).
Every run used a fresh output pathname under `../research/x5-sharpness/`:

```powershell
target/release/pano360.exe --develop <dng> <out> --engine <rt513> --profile <soft|natural> --stitch classic --alignment standard --balanced 0
```

Example with the literal paths used:

```powershell
target/release/pano360.exe --develop "D:\Photos\@360\_X5\IMG_20261030_210537_00_074.dng" ..\research\x5-sharpness\074-soft.jpg --engine "E:\WEB\panofixer\research\.rt513\RawTherapee_5.13_win64_x86_64_release\rawtherapee-cli.exe" --profile soft --stitch classic --alignment standard --balanced 0
```

All six runs exited 0, had `ok: true`, produced 11904 × 5952 JPEGs, reported camera
`Insta360 X5`, stitch `x5-72mp-1`, alignment result `standard`, `leveled: true`, `balanced: null`,
and engine `RawTherapee 5.13`. Sidecar timings in seconds:

| Run | Output | Develop | Stitch | Encode | Read | Sum reported |
| --- | --- | --- | --- | --- | --- | --- |
| 074 Soft | `074-soft.jpg` | 11.59 | 1.59 | 1.94 | 0.07 | 15.19 |
| 074 Natural | `074-natural.jpg` | 12.14 | 1.45 | 1.94 | 0.07 | 15.60 |
| 083 Soft | `083-soft.jpg` | 12.31 | 1.65 | 2.18 | 0.05 | 16.19 |
| 083 Natural | `083-natural.jpg` | 15.32 | 1.65 | 2.00 | 0.12 | 19.09 |
| 140 Soft | `140-soft.jpg` | 12.84 | 1.57 | 1.96 | 0.05 | 16.42 |
| 140 Natural | `140-natural.jpg` | 14.91 | 1.63 | 2.09 | 0.05 | 18.68 |

Full sidecars with the Software strings and all fields are in `../research/x5-sharpness/*.jpg.json`.
Example Software: `Pano360 0.6.0 · RawTherapee 5.13 · Soft (x5-rt-soft-1) · stitch x5-72mp-1`.

### Measurement protocol

- Each crop was checked visually at native resolution before measuring. The camera JPEG was
  aligned to the Pano360 canvas by an integer translation found locally on a 160 × 160 px
  gradient-correlation patch around each edge (shifts and correlations are recorded below).
  Soft and Natural share the same image coordinates.
- Luminance is `0.2126 R + 0.7152 G + 0.0722 B` on the 8-bit sRGB values.
- Each edge is sampled along one pixel-wide scan line: `h` scans x at fixed y, `v` scans y at
  fixed x. The window in the table is the inclusive scan-line interval. Dark and bright plateaus
  are the medians of the first and last 5–6 samples of that tight window, chosen on the flat
  levels adjacent to the edge. The 10 % and 90 % levels between those own plateaus are crossed
  with linear interpolation; edge width is `|x90 − x10|` in output pixels. Widths are therefore
  already contrast-normalized by each edge's own luminance plateaus.
- Region classification used `Geometry::weight0(pixel_ray(x, y, out_w))` from the capture's
  Classic `x5-72mp-1` geometry in `app/src/x5.rs` at the edge center coordinates. Weight 1.0 is
  lens 0 interior, 0.0 is lens 1 interior, and a weight strictly between 0 and 1 is in the blend
  band. The temporary read-only probe used for this classification was removed before commit.
- Coordinates are pixels in the 11904 × 5952 panorama; `(0,0)` is top-left.

### Retained edges (all; including those without softness)

Widths and contrast ranges are Soft / Natural / Camera JPEG. Contrast is the bright-minus-dark
plateau range in 8-bit levels. Full numeric results are in
`../research/x5-sharpness/baseline_measurements.json`.

#### Frame 074

| Edge | Region | weight0 | Width px (Soft / Nat / Cam) | Contrast (Soft / Nat / Cam) |
| --- | --- | --- | --- | --- |
| statue raised-arm silhouette | lens1 interior | 0.0000 | 3.11 / 2.97 / 3.32 | 69.7 / 77.2 / 94.8 |
| statue beard/face silhouette | lens1 interior | 0.0000 | 2.80 / 3.05 / 3.76 | 60.0 / 62.1 / 103.5 |
| statue hand silhouette | lens1 interior | 0.0000 | 2.93 / 2.90 / 3.86 | 71.0 / 77.3 / 109.4 |
| statue finger top edge | lens1 interior | 0.0000 | 4.33 / 4.63 / 4.58 | 70.2 / 77.1 / 108.9 |
| statue beard/collar internal edge | lens1 interior | 0.0000 | 5.41 / 5.51 / 5.27 | 114.4 / 127.2 / 179.7 |
| statue jacket left silhouette | lens1 interior | 0.0000 | 3.44 / 3.39 / 3.51 | 72.8 / 77.4 / 109.6 |
| utility pole left edge | lens0 interior | 1.0000 | 3.68 / 3.64 / 3.50 | 126.8 / 141.2 / 125.9 |
| right pavilion roof edge | lens0 interior | 1.0000 | 2.48 / 2.36 / 2.18 | 69.6 / 77.6 / 94.1 |
| building wall edge | blend | 0.7353 | 5.97 / 5.27 / 6.07 | 85.9 / 97.2 / 85.3 |

Scan-line definitions `(axis, fixed, window, camera shift, correlation)`:

- raised-arm silhouette: `h, y=2020, x=5276..5300, shift (-6,-12), corr 0.838`
- beard/face silhouette: `h, y=2090, x=5430..5462, shift (-7,-11), corr 0.852`
- hand silhouette: `h, y=2350, x=5568..5602, shift (-9,-9), corr 0.885`
- finger top edge: `v, x=5542, y=2350..2372, shift (-9,-9), corr 0.887`
- beard/collar internal edge: `h, y=2110, x=5350..5390, shift (-7,-11), corr 0.862`
- jacket left silhouette: `h, y=2207, x=5175..5218, shift (-8,-13), corr 0.924`
- utility pole left edge: `h, y=2400, x=1250..1275, shift (-22,-5), corr 0.857`
- right pavilion roof edge: `v, x=11250, y=2630..2666, shift (-28,20), corr 0.853`
- building wall edge: `v, x=8960, y=2868..2888, shift (-15,16), corr 0.709`

#### Frame 083

| Edge | Region | weight0 | Width px (Soft / Nat / Cam) | Contrast (Soft / Nat / Cam) |
| --- | --- | --- | --- | --- |
| left person jacket silhouette | lens0 interior | 1.0000 | 8.47 / 8.45 / 5.50 | 127.6 / 137.2 / 176.0 |
| right person hair/skin edge | lens0 interior | 1.0000 | 4.95 / 4.74 / 4.16 | 164.1 / 177.6 / 162.6 |
| distant tree top silhouette 1 | lens1 interior | 0.0000 | 12.33 / 12.23 / 12.59 | 145.0 / 156.9 / 188.3 |
| distant tree top silhouette 2 | lens1 interior | 0.0000 | 14.40 / 13.94 / 14.54 | 110.4 / 120.6 / 127.7 |

Scan-line definitions:

- left person jacket silhouette: `h, y=3800, x=330..375, shift (-197,5), corr 0.770`
- right person hair/skin edge: `h, y=3350, x=11725..11765, shift (-199,9), corr 0.853`
- distant tree top silhouette 1: `v, x=4825, y=2904..2934, shift (-201,-12), corr 0.810`
- distant tree top silhouette 2: `v, x=6855, y=2858..2895, shift (-199,-9), corr 0.834`

The camera JPEG of frame 083 is shifted roughly −200 px horizontally relative to the Classic
stitch over the checked regions, so local alignment used that translation.

No blend edge of frame 083 was retained: the left blend band shows a doubled distant tree-line
ghost in Soft/Natural under a single camera edge (alignment defect, no width), and the right
blend band contains a small person whose pose moved between the 8 s-separated DNG and camera
JPEG, plus a ground shadow with poor local alignment. Both were inspected visually at native
resolution and recorded as unusable, not measured.

#### Frame 140

| Edge | Region | weight0 | Width px (Soft / Nat / Cam) | Contrast (Soft / Nat / Cam) |
| --- | --- | --- | --- | --- |
| person jaw/chin edge | lens0 interior | 1.0000 | 4.19 / 4.03 / 3.77 | 115.4 / 124.4 / 161.6 |
| person sleeve/hand edge | lens0 interior | 1.0000 | 7.32 / 6.97 / 5.65 | 114.2 / 124.2 / 133.4 |
| stone pillar cap top edge | lens1 interior | 0.0000 | 5.33 / 5.15 / 6.18 | 138.6 / 151.1 / 186.7 |
| stone pillar cap left edge | lens1 interior | 0.0000 | 5.35 / 5.37 / 5.12 | 153.2 / 166.8 / 203.7 |

Scan-line definitions:

- person jaw/chin edge: `h, y=4758, x=11648..11680, shift (9,7), corr 0.782`
- person sleeve/hand edge: `v, x=11312, y=5074..5115, shift (21,2), corr 0.599`
- stone pillar cap top edge: `v, x=5020, y=3192..3212, shift (-11,-14), corr 0.807`
- stone pillar cap left edge: `h, y=3332, x=4898..4927, shift (-11,-15), corr 0.815`

No blend edge of frame 140 was retained: the left blend band crosses dense overlapping bare
branches against sky and the right band crosses leaf litter and a flat stone slab; native-resolution
inspection found no isolated single straight/curved boundary with clean plateaus on both sides.
The inspected crops are recorded below; no double-edge defect was measurable there without a
clean single edge.

### Frozen review crops (native 100 % coordinates)

All crops are `[x0, y0, x1, y1]` in the Pano360 canvas; camera shifts are integer translations
from the soft coordinates. The two end points of each crop bound 100 % review panels saved outside
Git under `../research/x5-sharpness/`.

| Frame | Region | Box | Camera shift | Note |
| --- | --- | --- | --- | --- |
| 074 | lens1 interior (statue) | [4906, 1902, 5806, 2502] | (-8,-11) | beard, fingers, jacket, statue silhouette |
| 074 | lens0 interior (pole/building) | [1100, 2050, 1900, 2700] | (-22,-7) | pole and building roof |
| 074 | blend usable edge | [8860, 2800, 9060, 2960] | (-15,16) | single wall edge |
| 074 | blend doubled seam edge (excluded) | [2960, 2680, 3110, 2780] | (-21,-19) | ghost tree silhouette; no width |
| 074 | sky patch | [8500, 500, 8628, 628] | — | smooth blue sky |
| 083 | lens0 interior (right person) | [11350, 3000, 11904, 3800] | (-199,9) | face/glasses/jacket |
| 083 | lens0 interior (left person) | [200, 3550, 520, 4050] | (-197,6) | jacket edge |
| 083 | lens1 interior (lake trees) | [4600, 2550, 5500, 3150] | (-201,-12) | tree line, shoreline, water |
| 083 | blend left (excluded) | [3270, 2870, 3390, 3000] | (-21,-16) | doubled hazy tree line |
| 083 | blend right (excluded) | [9100, 2950, 9280, 3080] | (-68,-9) | moved person; alignment mismatch |
| 083 | sky patch | [2400, 500, 2528, 628] | — | smooth blue sky |
| 140 | lens0 interior (person) | [11000, 4500, 11904, 5300] | (7,8) | face, glasses, hand/sleeve |
| 140 | lens1 interior (stone pillar) | [4750, 2950, 5650, 3550] | (-11,-14) | cap edges and stacked stone |
| 140 | blend left (excluded) | [2970, 2630, 3150, 2790] | (-9,-14) | dense bare branches |
| 140 | blend right (excluded) | [9000, 3700, 9800, 4300] | (-16,16) | leaf litter and stone slab |
| 140 | sky patch | [3000, 400, 3128, 528] | — | smooth cloudy sky |

### Sky patches

128 × 128 px patches; values are luminance mean / standard deviation / high-pass RMS (mean of
the four-neighbor difference after 3 × 3 box smoothing) in 8-bit levels.

| Frame | Box | Soft mean / std / high-pass | Natural mean / std / high-pass |
| --- | --- | --- | --- |
| 074 | [8500, 500, 8628, 628] | 60.53 / 0.91 / 0.29 | 58.58 / 0.53 / 0.15 |
| 083 | [2400, 500, 2528, 628] | 84.95 / 0.60 / 0.19 | 84.96 / 0.38 / 0.15 |
| 140 | [3000, 400, 3128, 528] | 192.27 / 1.99 / 0.21 | 193.88 / 2.11 / 0.21 |

### Visual findings

- **Frame 074, statue (lens1 interior):** the camera JPEG shows visibly crisper beard strands,
  finger edges and jacket highlights than both Pano360 profiles. Soft and Natural are close in
  sharpness and edge width; the camera JPEG has higher local contrast and a brighter blue sky.
  The statue silhouette edges in Soft/Natural are not wider than the camera JPEG (they are often
  0.2–0.9 px narrower); contrast range is lower in Soft and closer in Natural. The beard/collar
  internal edge is essentially equal in width (5.4 / 5.5 / 5.3 px). Texture detail is nevertheless
  visually weaker in both Pano360 profiles around the beard, fingers and jacket.
- **Frame 083, people and lake (lens0 and lens1 interiors):** the left person's jacket silhouette
  is 8.47 px wide in Soft/Natural versus 5.50 px in the camera JPEG (54 % wider), and the right
  person's hair/skin edge is 4.95/4.74 px versus 4.16 px. Grass, clothing folds and face texture
  are visibly sharper and higher-contrast in the camera JPEG. The distant lake tree-line edges
  are 12–14 px wide in all three versions (hazy distance edges, no sharpness separation).
- **Frame 140, person and stone pillar (lens0 and lens1 interiors):** the person's sleeve/hand
  boundary is 7.32/6.97 px in Soft/Natural versus 5.65 px in the camera JPEG, and the jaw/chin
  edge is 4.19/4.03 px versus 3.77 px. Stone pillar cap edges are about 5.1–5.3 px in all
  versions, with the camera top edge even wider (6.18 px), so the wider-edge effect is not
  uniform across objects. Camera grass, leaf and stone texture is higher contrast and crisper
  than both Pano360 profiles.
- **Halos, noise, color fringes, double edges:** Soft and Natural baseline renders show no
  visible sharpening halos, no added sky noise (high-pass RMS 0.15–0.29 levels), and only the
  usual subtle color fringing at high-contrast boundaries. The camera JPEG shows stronger edge
  contrast/overshoot and a more cyan/blue sky. In the overlap, frame 074 left-band tree silhouette
  shows a ghosted doubled edge in Soft/Natural, frame 083 left-band distant tree line shows a
  doubled hazy edge, and frame 074 right-band building wall is a clean single edge. These doubled
  seam edges are recorded as alignment defects and excluded from width measurements; they were
  not counted as sharpness loss.

### Decision for Task 2

**Proceed with the opt-in sharpening test.** The sharpness difference is not confined to the
stitch overlap: wider edges recur in lens interiors on frame 083 (two lens-0 person edges, up to
54 % wider) and frame 140 (person sleeve/hand edge, 30 % wider), and visibly weaker beard,
finger, jacket and person texture recurs in lens interiors on frame 074 and frames 083/140.
Contrast normalization (10–90 % of each edge's own plateaus) removes the width difference on the
statue silhouette edges and on the hazy distant tree lines, but not on the lens-0 human edges,
and the texture gap remains visible. Therefore proceed to Task 2 to test conservative output
sharpening at 20 % and 40 % on the frozen baseline crops; the study has not yet concluded that a
candidate passes acceptance.

Caveat: global JPEG comparisons cannot assign the remaining differences to optics,
demosaicing, stitching or camera sharpening; the diagnosis stays provisional.

## Task 2 — Opt-in output sharpening test

### Prototype implementation and checks

An experimental maintenance-only `--sharpen 0..100` option was implemented per plan:
`src/raw_sharpen.rs` applied a luminance pass on interleaved RGB after Balanced and before JPEG
encoding, with a separable `[1, 2, 1] / 4` blur, horizontal wraparound, row clamping, residual
suppression below 2, delta bounded to ±8 and to channel range, and per-row cancellation. The
CLI parser rejected duplicate, missing, malformed and out-of-range values; positive values were
refused for non-X5 layouts before engine startup or output reservation. EXIF Software appended
` · output sharpening <n>%` only for an applied positive amount; quick preview and default
Software stayed unchanged.

Before candidate renders: `cargo test` reported 106 passed, 0 failed, 1 ignored (the four
`raw_sharpen` unit tests and `sharpen_option_is_strict` added to the previous 101 passing tests).
`cargo build --release` succeeded. With frame 074 Soft and identical inputs, omitted `--sharpen`
and `--sharpen 0` produced byte-identical JPEGs (SHA-256
`8937469A248DA2EE18E476537B1120CB91F5149F089DCD36BE07B05294D8936D`) and identical EXIF
Software. `--sharpen 101` exited 2 with no JPEG and no sidecar; supported ONE X2 DNG 243 with
`--sharpen 20` exited 1 with `--sharpen is available only for Insta360 X5 DNG photos` and no
JPEG or sidecar. The existing `--self-test` passed all 15 steps.

### Candidate renders

Each of the six baseline views was rendered again with fresh output paths under
`../research/x5-sharpness/s20/` and `../research/x5-sharpness/s40/` using the same engine, profiles,
Classic stitch, standard alignment, Balanced 0 and native 11904 × 5952 output, adding
`--sharpen 20` or `--sharpen 40`. All 12 runs exited 0 with `ok: true`; sidecars recorded
`sharpen_amount` 20 or 40 and the matching EXIF Software suffix. Stage timings from the sidecars
(seconds; total is the sum of reported stages):

| Run | 20 % develop / stitch / sharpen / encode / total | 40 % develop / stitch / sharpen / encode / total |
| --- | --- | --- |
| 074 Soft | 10.11 / 1.14 / 0.69 / 1.78 / 13.77 | 9.50 / 1.18 / 0.55 / 1.29 / 12.56 |
| 074 Natural | 11.69 / 1.15 / 0.76 / 1.87 / 15.52 | 11.01 / 1.51 / 0.90 / 2.10 / 15.57 |
| 083 Soft | 11.21 / 1.26 / 0.83 / 1.80 / 15.15 | 12.32 / 1.40 / 0.80 / 1.96 / 16.56 |
| 083 Natural | 12.50 / 1.26 / 0.74 / 1.78 / 16.36 | 13.33 / 1.50 / 0.69 / 1.57 / 17.15 |
| 140 Soft | 10.59 / 1.20 / 0.77 / 1.87 / 14.48 | 12.05 / 1.33 / 0.95 / 1.97 / 16.35 |
| 140 Natural | 11.81 / 1.24 / 0.79 / 1.83 / 15.72 | 11.99 / 1.36 / 0.83 / 1.88 / 16.11 |

The sharpening pass itself took 0.55–0.95 s. Peak working set measured by polling the process on
frame 074 Soft was 822.6 MB baseline, 823.0 MB at 20 %, and 822.8 MB at 40 %; all six 40 % runs
stayed between 822.6 and 822.9 MB. The O(width) scratch rows add no measurable peak memory.

### Edge width comparison (output pixels)

Values are Soft baseline / 20 % / 40 %, then Natural baseline / 20 % / 40 %, then the camera
JPEG reference. Same frozen scan lines, plateaus and interpolation as Task 1; full numbers
including contrast and overshoot are in `../research/x5-sharpness/candidate_measurements.json`.

| Frame / edge | Soft base / 20 / 40 | Natural base / 20 / 40 | Camera |
| --- | --- | --- | --- |
| 074 statue raised-arm silhouette | 3.11 / 3.11 / 2.93 | 2.97 / 2.85 / 2.84 | 3.32 |
| 074 statue beard/face silhouette | 2.80 / 2.73 / 2.58 | 3.05 / 2.92 / 2.89 | 3.76 |
| 074 statue hand silhouette | 2.93 / 2.90 / 2.94 | 2.90 / 2.95 / 2.85 | 3.86 |
| 074 statue finger top edge | 4.33 / 4.40 / 4.43 | 4.63 / 4.32 / 4.51 | 4.58 |
| 074 statue beard/collar internal edge | 5.41 / 5.38 / 5.14 | 5.51 / 5.43 / 5.31 | 5.27 |
| 074 statue jacket left silhouette | 3.44 / 3.36 / 3.26 | 3.39 / 3.39 / 3.32 | 3.51 |
| 074 utility pole left edge | 3.68 / 3.74 / 3.46 | 3.64 / 3.56 / 3.32 | 3.50 |
| 074 right pavilion roof edge | 2.48 / 2.24 / 1.96 | 2.36 / 2.05 / 2.08 | 2.18 |
| 074 building wall edge (blend) | 5.97 / 5.52 / 5.30 | 5.27 / 5.47 / 5.07 | 6.07 |
| 083 left person jacket silhouette | 8.47 / 8.45 / 8.44 | 8.45 / 8.36 / 8.40 | 5.50 |
| 083 right person hair/skin edge | 4.95 / 4.88 / 4.86 | 4.74 / 4.68 / 4.58 | 4.16 |
| 083 distant tree top silhouette 1 | 12.33 / 12.23 / 12.23 | 12.23 / 12.20 / 12.11 | 12.59 |
| 083 distant tree top silhouette 2 | 14.40 / 14.38 / 14.15 | 13.94 / 14.05 / 13.90 | 14.54 |
| 140 person jaw/chin edge | 4.19 / 4.01 / 3.89 | 4.03 / 3.90 / 3.83 | 3.77 |
| 140 person sleeve/hand edge | 7.32 / 7.32 / 7.16 | 6.97 / 7.01 / 6.95 | 5.65 |
| 140 stone pillar cap top edge | 5.33 / 5.26 / 5.20 | 5.15 / 5.03 / 4.98 | 6.18 |
| 140 stone pillar cap left edge | 5.35 / 5.42 / 5.41 | 5.37 / 5.27 / 5.15 | 5.12 |

The pass narrows some edges by 0.1–0.4 px (074 pavilion roof, 074 blend wall, 140 jaw/chin) and
leaves the wide lens-0 person edges essentially unchanged: 083 left jacket remains 8.44 px versus
5.50 px in the camera JPEG, and 140 sleeve/hand remains 7.16 px versus 5.65 px. It does not close
the reference gap.

### Visual review and local texture

Aligned 100 % panels and 2–4 × nearest zooms were reviewed for frame 074 statue beard/hand/jacket,
pole, pavilion roof and blend wall; frame 083 right person face, left jacket edge, grass and lake
tree line; and frame 140 person face, sleeve/hand and stone cap. Panels are in
`../research/x5-sharpness/review/`.

- **No visible artifacts:** neither 20 % nor 40 % introduced visible halos, added noise, color
  fringes or seam artifacts in the reviewed crops. Sky patch noise statistics were unchanged at
  both settings (high-pass RMS: 074 0.289 Soft / 0.148 Natural; 083 0.185 / 0.149; 140 0.212 /
  0.212; mean and standard deviation identical to baseline). The residual suppression below 2
  and the ±8 bound keep the pass conservative.
- **No visible repeatable detail gain:** the changes are barely perceptible even in 2–4 × nearest
  zooms. 40 % shows slightly more micro-contrast than 20 % in the 083 grass/face and 074 beard,
  but the overall gain is not a visible improvement in repeatable detail across both lens
  interiors of frame 074 and frames 083/140. Measured high-pass RMS changes on Soft / Natural
  were: 074 beard 0.978 → 1.028 → 1.066 / 1.082 → 1.135 → 1.181; 074 hand 1.038 → 1.077 →
  1.115 / 1.107 → 1.155 → 1.208; 074 jacket 0.582 → 0.601 → 0.614 / 0.628 → 0.651 → 0.669; 083
  face 2.137 → 2.289 → 2.440 / 2.398 → 2.579 → 2.749; 083 grass 2.577 → 2.774 → 2.958 / 2.878 →
  3.108 → 3.325; 140 face 0.910 → 0.934 → 0.956 / 0.976 → 1.011 → 1.043; 140 hand 0.533 →
  0.534 → 0.536 / 0.558 → 0.559 → 0.562; 140 stone 1.336 → 1.401 → 1.457 / 1.460 → 1.535 →
  1.603. Mean absolute pixel change over these regions was 0.004–0.48 levels at 20 % and
  0.011–0.71 levels at 40 % (largest single-channel change 13 levels at one 083 face edge).
- **Gap remains:** the camera JPEG still has clearly stronger beard/finger/jacket texture on 074,
  grass/face detail on 083 and stone/person detail on 140 than either Pano360 profile at 20 % or
  40 %. The camera JPEG also keeps its brighter/cyan sky and higher edge contrast.

### Decision for Task 2

Neither 20 % nor 40 % satisfies the acceptance requirement of visibly improving repeatable detail
in both lens interiors on frame 074 and at least one of frames 083/140. Both settings are
rejected: the prototype code (`src/raw_sharpen.rs`, the `--sharpen` parser and CLI wiring, the
`rawjob::Options` field and Software suffix, and the explicit X5/desktop `Options` adjustments)
was removed, leaving the default CLI and desktop rendering unchanged. No README, MECHANICS,
mechanics.json or CHANGELOG entry was kept because no option or default remains. The study report
and results remain local outside Git in `../research/x5-sharpness/`. A future desktop control or
sharpen default would require a separate decision and a different approach than this conservative
luminance unsharp mask.
