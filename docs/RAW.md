# Insta360 ONE X2 and X5 RAW (DNG) support

Pano360 opens the unstitched DNG files of two dual-fisheye cameras and turns them into stitched 360° panoramas.
Development (demosaicing, white balance, color and tone) is done by [RawTherapee](https://rawtherapee.com), a free
open-source RAW developer that runs as a separate program. It is **not bundled** with Pano360 and is only needed for
DNG files; JPEG users never need it. Stitching, leveling and the JPEG output are Pano360's own code. Everything runs
on this PC; no photos are uploaded.

The cameras' own 360° photos (INSP) need no RAW engine: they are described in [INSP.md](INSP.md) and use the same
layout registry, calibration record, alignment stage and stitcher as the DNG files.

## Supported files

The camera is identified from the TIFF `Model` tag and the actual sensor size, never from file names, folders or
aspect ratio. The same check runs for drag and drop, the file dialog, "Open with", the command line and the
self-test, before any engine is offered or downloaded.

| TIFF model | Sensor (w × h) | Lens layout | Panorama | Horizon | Geometry |
| --- | --- | --- | --- | --- | --- |
| Insta360 ONE X2 | 3040 × 6080 | top / bottom | 6080 × 3040 | as shot (manual leveling) | `x2-factory-1` (default) or `dual-x2-1` |
| Insta360 X5 | 11904 × 5952 | left / right | 11904 × 5952 | gravity leveling, applied once | `x5-factory-1` (default) or `x5-72mp-1` |

Everything else is refused with the detected model and size, for example ONE X2 3040 × 3040 and X5 5888 × 2944
(not validated), other cameras, compressed or non-16-bit data, an orientation other than 1, damaged headers,
truncated pixel data, implausible black/white levels or missing lens calibration.

Header facts used (read from tags, not assumed): CFA pattern (ONE X2 GRBG `[1,0,2,1]`, X5 GBRG `[1,2,0,1]`),
BlackLevel per 2 × 2 position (ONE X2 1026/1025/1025/1026, X5 4096), WhiteLevel (ONE X2 16383, X5 65472),
AsShotNeutral, ColorMatrix1, the capture time (EXIF, or the main directory's DateTime on the ONE X2) and GPS.

## What the person sees

1. Drop or open a `.dng`. Unsupported files show the reason right away. On the first supported DNG without an engine
   a dialog offers **Download (… MB)**, the installations found on this PC, **Locate…** for `rawtherapee-cli.exe`, and
   **Cancel**.
2. A quick preview (2048 × 1024) appears within about a second while a box over the picture shows the stage, a
   progress bar and **Cancel**.
3. When development finishes the full panorama replaces the preview and all editor features work as with a JPEG.
   File info names the camera, the engine, the profile and the stitch geometry.
4. The **RAW** section at the top of the Color panel offers **Profile**, **Reduce blue tint** (X5) and **Balanced** (see below).
5. The footer says `Unsaved: writes a new JPEG`; **Save** (Ctrl+S) suggests `<name>-<Profile>.jpg`
   (`<name>-Natural-Balanced.jpg` with Balanced) next to the DNG. After saving, the saved JPEG is opened as a normal
   photo and File info names the DNG it came from. Open the DNG again to change the profile or Balanced. The DNG is never modified.

Every DNG opens with Natural and Original (Balanced off), an X5 DNG with Reduce blue tint at 60 %; the choice is per document and not remembered. Color tools
in the Color panel work on the developed image like on any JPEG.

## Balanced and RAW profiles

### Balanced (color rendering)

A camera-specific hue correction for Natural developments, applied as the first, non-destructive step of the color
grade (docs/GRADING.md). Tables: `balanced-x5-v1` (X5 11904 × 5952) and `balanced-x2-v1` (ONE X2 3040 × 6080), both
33³ sRGB, measured for Natural `x5-rt-1` with RawTherapee 5.13 and embedded in the program. The X5 table is offered
with Natural `x5-rt-2`, which has the same color and tone, and the ONE X2 table with `x5-rt-1`. The table comes from the
validated layout plus the actual profile ID, revision and engine version of the development (`balanced::select`);
a shared revision string or a file name is never enough, and one camera's table is never used for the other. Any
other combination (another engine version, profile or revision, a quick preview) shows the reason and bypasses
Balanced. Development, white balance, stitching and geometry are not touched; Balanced is not run on sensor data or
on the quick preview.

### Reduce blue tint (X5)

Weakens pale blue on Natural X5 developments, non-destructively, right after Balanced (docs/GRADING.md). It follows
the same rule as Balanced: validated X5 layout, Natural `x5-rt-2`, RawTherapee 5.13.

### Profiles

| Profile | ID, revision | Offered for | What it is |
| --- | --- | --- | --- |
| Natural, ONE X2 | `natural`, `x5-rt-1` | ONE X2 (default) | `assets/raw/x5-natural.pp3`, unchanged |
| Natural, X5 | `natural`, `x5-rt-2` | X5 (default) | `assets/raw/x5-natural-detail.pp3`: the same plus noise reduction (luminance 28, detail 65, chrominance 15), capture sharpening and an unsharp mask (radius 0.6, amount 150) |
| Embedded | `embedded`, `x5-rt-embedded-1` | X5 DNGs whose embedded profile checks out | Natural plus `InputProfile=(embedded)` and `ApplyHueSatMap=true` |
| Soft | `soft`, `x5-rt-soft-1` | X5 | camera white balance and highlight recovery, no added curve, vibrance or local contrast |
| Vivid | `vivid`, `x5-rt-vivid-1` | X5 | Natural with a steeper curve, Pastels 36, Saturated 7, local contrast 0.24; bright colors can look overdone |

Only Natural reduces noise and sharpens. Embedded, Soft and Vivid do neither; Embedded is the ONE X2's Natural settings
plus the color management lines.

Soft and Vivid are not offered for the ONE X2 until they are validated there. There is no Adaptive profile (it needs
a separate analysis pass) and no fixed color temperature.

Embedded needs, in the DNG's main directory: a finite, invertible ColorMatrix1 that keeps a D65 white positive,
CalibrationIlluminant1, ProfileHueSatMapDims with hue 1–360, saturation 2–64 and value 1–64 divisions and at most
4 KB of data, and ProfileHueSatMapData1 of exactly that length with finite values (hue shift within ±180°,
saturation and value scales 0–4). The X5 files carry dims (1, 2, 1) and six values ≈ (1.0, 0.93, 1.0, 1.0, 0.93, 1.0)
with illuminant 21 (D65). ONE X2 files have no map, so Embedded is not offered there; the tooltip says why.

### Changing the profile of the open photo

1. Unfold **Change RAW profile**, pick a profile (its one-line description shows), click **Develop with …**. Nothing
   runs before that click.
2. The original DNG is checked against the identity it had when it was developed (size, modification time, hash of
   the first and last 64 KB). A changed or missing file stops here and the current panorama stays.
3. The DNG is developed again with the same engine, the same stitch geometry (that of the open
   photo) and the same output size, without the quick preview (it does not depend on the
   profile). The current panorama stays visible and editable; a box over the picture shows the stage, progress
   and **Cancel**. Saving and exporting wait until it finishes or is canceled.
4. On success one swap replaces the base pixels, the JPEG bytes, the view texture and the provenance together. View,
   lens, frame, Turn/Tilt/Roll, 360° tags, the grade, the look, Balanced and the undo history stay. Results for an
   older request or another document are dropped. On failure, cancel, a changed file or opening another photo, the
   current panorama and its edits stay; RawTherapee is stopped and its work folder removed.
5. The previous development is kept (one slot): its pixels losslessly compressed (left-difference filter + deflate,
   at most 192 MB; X5 about 80–120 MB) with its JPEG bytes, plus a comparison preview at most 6144 px wide.
   **Switch back** restores it without a new run if the DNG, engine version, size and geometry still match;
   otherwise it is developed again. **Compare** flips between the current and the previous development at the same
   framing with the same edits; Balanced is off on both sides while comparing, and Reduce blue tint applies to the Natural side only. Esc or **Done** ends it. The slot is
   cleared when another photo opens. Undo entries never hold pixels.


## Pipeline

| Stage | What happens | Source |
| --- | --- | --- |
| Check | header, main directory and trailer only: model, sensor size, pixel format, calibration | `x5::quick_check` |
| Preview | 2 × 2 color quads (ONE X2 unbinned, X5 binned 2 × 2: about 1500 px per lens), black per CFA position, scaled by the white level, color matrix ÷ as-shot white balance (X5: the study's daylight matrix with blue × 0.92; ONE X2: from ColorMatrix1), scale to the 98th percentile, tone `1.12·L/(0.73+L)`, stitched to 2048 wide with the final geometry | `x5::preview_source` |
| Develop | `rawtherapee-cli -o out.tif -t -b16 -Y -p <profile>.pp3 -c photo.dng` into a private work folder | `rawjob::develop` |
| Read | 16-bit RGB TIFF; size, strip bounds and dimensions checked against the sensor before use | `rawjob::read_tiff16` |
| Align (optional) | only when **Align seams** is on (camera-matched X5 geometry: see `seam-shift-3` below): the two lenses' pictures are compared along the whole seam on the fresh 16-bit data (or the decoded INSP) and a displacement field is estimated; canceled or not supported leaves the base geometry | `seam::estimate`, `rawjob::align` |
| Stitch | full resolution from the 16-bit data, both lenses, all cores, the alignment field moving both lenses' sampling directions when one was accepted; one rounding to 8 bits at the end | `x5::stitch` |
| Output | JPEG quality 95, 4:4:4, GPano full-sphere XMP, EXIF (camera, date with offset, GPS, `Software` = Pano360 + engine + profile + stitch geometry, plus Balanced and Reduce blue tint with their amounts when saved with them) | `rawjob::output_jpeg`, `exif::build_exif_for` |

`assets/raw/x5-natural.pp3` is a byte-identical copy of the study's `rtnatural.pp3` (profile set `x5-rt-1`) and is
used for the ONE X2; the X5 uses `x5-natural-detail.pp3` (`Profile::for_layout`). Profiles live in `rawjob::PROFILES`, separate from the geometry.

## Stitching

The preview and the full render use the same geometry object; only the source scale differs (independent x and y
scale from sensor to source pixels). A common sampler computes, per output direction, the weight and sensor point of
each lens; a lens whose point falls outside its own half of the sensor is dropped and the other lens takes over.
Output convention: the left edge looks along lens 0, the center along lens 1, y grows downwards.

### Inputs, layouts and camera optics

Every supported input is a `x5::Layout` in the built-in registry (`x5::LAYOUTS`), keyed by container format (DNG,
INSP), exact Model, stored frame size and the calibration record it must carry. A file is never recognized by its
name or aspect ratio. Each layout states, separately:

| Field | ONE X2 DNG | X5 DNG | ONE X2 INSP | X5 INSP |
| --- | --- | --- | --- | --- |
| key, revision | `one-x2-dng` 1 | `x5-dng-72mp` 1 | `one-x2-insp` 1 | `x5-insp-72mp` 1 |
| stored frame, arrangement | 3040 × 6080, stacked | 11904 × 5952, side by side | 6080 × 3040, side by side | 11904 × 5952, side by side |
| record canvas | 3040 × 6080 | 10752 × 5376 | 6080 × 3040 | 10752 × 5376 |
| storage offset of lens 1 (stored − canonical) | 0, 0 | 0, 0 | +3040, −3040 | 0, 0 |
| cut from each side of a lens image, then enlarged | 0 | 0 | 0 | 288 px, × 1.107 ([INSP.md](INSP.md)) |
| horizon | as shot | gravity (once, when readable) | as shot | gravity (once, when readable) |
| geometries (default first) | `x2-factory-1`, `dual-x2-1` | `x5-factory-1`, `x5-72mp-1`, `dual-x5-1` | `x2-factory-1`, `dual-x2-1` | `x5-factory-1`, `x5-72mp-1` |
| output | 6080 × 3040 | 11904 × 5952 | 6080 × 3040 | 11904 × 5952 |

The arrangement only decides the lens rectangles. Calibration, horizon, projection, preview color and profile
eligibility come from their own fields; a missing or unknown layout never falls back to X5 behavior. The camera's
`Optics` (canonical frame, calibration canvas, expected rolls and the shared profile) are shared by reference between
the formats of one body, so the ONE X2 DNG and INSP use the very same `dual-x2-1` projection: the INSP record is read in
its own canvas, lens 1's center is moved into the canonical frame by the storage offset, projected, and the sensor
point moved back before the bounds check. Rolls and scales come from the file and are never rewritten. Decoded
pixels from either source (`x5::Decoded`: developed RGB16 or decoded RGB8) go through the same `x5::stitch`.

**Adding another input** (an existing camera in a new format, or a new body with the same kind of optics):

1. Add a `Layout` with a new key: format, exact Model, stored size, arrangement, record canvas, storage offsets,
   horizon policy, geometries and capabilities. Reuse the camera's `Optics`; a new body needs its own `Optics` and a
   fitted, versioned profile in `assets/raw/geometry/` whose model, frame and canvas the loader checks.
2. Add a reader that validates the container and returns the stored RGB (`x5::Decoded`) and the calibration trailer.
3. Tests: identification and rejection of neighbor modes, record parsing with corrupt and conflicting copies, fixture
   rays, and a render that matches an equivalent existing layout within one level (see the synthetic third layout
   and the X2 DNG/INSP pair in `x5.rs`).
4. Verify on real photos against a paired file of a known layout before adding the layout to `LAYOUTS`.

New optics or a different calibration format still need their own parser or projection. Nothing is loaded at run
time from outside the executable.

### Shared model (`dual-x2-1`, `dual-x5-1`)

Port of `project` and `render_dual` from the study's `dual_render.py`:

- The compact calibration record at the end of the file (last 1 MB), `2_<12 numbers>_<canvas w>_<canvas h>_`, gives per lens radial
  scale, center x, center y, two angles of unknown meaning and roll. The first three are scaled by sensor width /
  canvas width (ONE X2 canvas 3040 × 6080, X5 10752 × 5376). The record must start at a field boundary and is
  validated: 12 finite numbers, the right canvas, radius 0.40–0.60 of a lens square, each center within 10 % of its
  own lens half's middle, angles under 10° and roll within 10° of the expected value (ONE X2 180°/0°, X5 90°/90°).
  Extended X5 records (more fields) never match. Every valid copy in the trailer must agree; conflicting copies count
  as no record.
- Projection: azimuth `u = atan2(y, x)`, polar angle `t`, `q = t / 90°` (lens 1: `(180° − t) / 90°`),
  angle `u + 90° − roll` (lens 1: `180° − u − dy·0.25° + 90° − roll`),
  radius `r·(q·(0.65 + 0.0005·P00) + 0.0005·(dr − P00)·min(q, 1)³)`, where `dr` and `dy` are first harmonics of the
  azimuth from the pooled profile.
- Blend weight of lens 0: `clip(0.5 + 18·z)`.
- Pooled per-model profiles are versioned camera data in `assets/raw/geometry/dual-x2-1.json` and `dual-x5-1.json`.
  Automatic per-photo fitting is not used (it made ONE X2 scene 417 worse in the study).
- X5 files are leveled with the same gravity rotation as the classic geometry; ONE X2 files are not (their gravity
  axes are not verified), so the horizon is as shot.

### Classic X5 geometry (`x5-72mp-1`)

Ported from the study's `x5.py`:

- Fisheye model `θ = r·(k1 + r²·(k2 + r²·k3))` per lens, r normalized to 2976 px; k = (2.11, −0.45, 0.29) and
  (2.104, −0.42, 0.25), inverted with a 4096-entry lookup table.
- Lens centers from the extended calibration record (fields 2/3 and 18/19, scaled 11904 / 10752, each checked to lie
  in its own lens half) plus fixed offsets. Lens 1 is lens 0 rotated by `diag(−1, 1, −1)` and a small rotation
  vector (−0.0024, 0.0027, 0.0078).
- Leveling from the gravity records (type 3) in the trailer: median of the samples within 0.05 s of the capture. Its time is
  field 24 of the metadata record (type 1), in microseconds on the same clock. Usually the record covers just that span; some
  photos (often the first after switching on) hold 7 to 10 s, in which the camera is still being moved.
- Seam blend weight `clip(0.5 + 12·z)`.

### Camera-matched X5 geometry (`x5-factory-1`, the default)

The trailer holds the camera's own lens calibration: `2_<27 values>_<27 values>_<version>`, where the version's upper
16 bits are 6. Per lens: ξ, focal lengths, center, three angles, three unused, 13 distortion terms (5 radial, 4
tangential, 4 thin prism), canvas 10752 × 5376 and the lens type. The projection is the standard unified lens model:
rotate into the lens, add ξ to z, divide, distort, scale by the focal length, add the center. A RAW lens image shows
288 px more than the calibration's on each side, at the same scale. Leveling is the same as in Classic; the seam blend
weight is `clip(0.5 + 12·z)`. The last valid record counts; implausible values are refused (`x5::factory_record`).

### Camera-matched ONE X2 geometry (`x2-factory-1`, the default)

The same projection, seam blend and alignment with the ONE X2's own record: version 3, 19 values per lens (ξ, focal
lengths, center, three angles, three unused, 3 radial and 2 tangential terms, canvas 6080 × 3040, lens type), no border.
Each lens has its own square in the stored frame, so ONE X2 DNG and INSP use the same values.

- INSP photos carry this record. DNGs carry only the compact one. For them (`x5::one_x2_from_compact`) one camera's full
  record is moved by the difference between the photo's compact record and that camera's. On the measured camera this gives
  exactly its full record; a DNG and the INSP of the same shot matched to 0.012° in the median. For another ONE X2 body the
  distortion terms are that camera's, not its own.
- The two lenses of the measured camera have moved against each other since calibration: over 27 photos from April 2025 to
  September 2026 they differ across the seam by a wave of about ±1.2° around the ring. The maker's export has the
  calibrated angles (within 0.1°) and hides the difference at the seam, half per lens. `seam-shift-3` does the same, so it searches
  half shifts from −1.2° here (`Optics::shift_min`). Without **Align seams** the difference stays visible.

Measured on photos 498 and 499 against two exports of the maker's software (`research/x2-factory-test`): similarity within 3° of
the seam 0.777 and 0.764 (`dual-x2-1`: 0.452 and 0.517); direction error 0.13° and 0.11° in the median (0.57° and
0.51°). On 20 varied INSP photos the mean color difference of the lenses at the seam fell from 21.6 to 15.3 levels
(`dual-x2-1` with `seam-flow-2`: 19.4; two of the 20 were slightly worse than Classic).

### Choosing the geometry

The **Stitching** panel or `--stitch camera|classic` (`--method` for INSP) chooses. Classic means `x5-72mp-1` for the X5 and
`dual-x2-1` for the ONE X2. An X5 photo without the full record uses Classic, and one with
only the compact record uses the shared model. The geometry ID is part of the provenance (`Software` EXIF tag, File
info, `--develop` report).

A change in the panel runs `rawjob::restitch`: the kept lens image is read, aligned and stitched again. INSP photos are
decoded again. The stitching before is kept losslessly in memory like a previous RAW profile (one of them at a time), so
going back is quick and gives identical pixels.

Retouch fixes are patches of the old picture. Each keeps what was marked and how it was made (`Patch::job`), so
`retouch::renew` makes them again in order as part of the change; a new RAW profile does the same. Undo and redo steps
follow. The version for each picture is kept while the photo is open, so going back gives the same fix. If an AI model
is gone, the built-in fill is used and a message says so.

### Seam alignment of the camera-matched geometry (`seam-shift-3`)

1. Both lenses are unrolled along the seam at full resolution (11904 positions around it) and reduced to fine detail
   (Gaussian σ 1.5 minus σ 12).
2. For the half shifts from −0.3° (ONE X2 −1.2°) to 4°, within 45° of the camera's bottom to 2.4° (D33), each window
   (2° across, 2.9° along the seam) gets a dissimilarity:
   1 − normalized correlation, with a constant that keeps sky noise from counting.
3. The best smooth path around the ring picks one shift every 0.5°; a change costs 0.14 per pixel, at most 3
   (D32). The path is smoothed over 13 positions. Plain areas follow their neighbors.
4. Each lens moves by half the distance, across the seam only: nothing up to 75° from its axis, then linearly more, all of
   it at the seam and beyond. Near objects that both lenses see therefore meet, and nothing changes elsewhere.
5. With detail on less than 2 % of the seam, or if the lenses do not agree better afterwards, nothing is moved.

Measured with `seam-shift-1` on six X5 photos (083, 087, 102, 103, 135, 140) against the camera's own JPEG: similarity within 3° of the seam
0.900, 0.903, 0.915, 0.900, 0.944, 0.877 (Classic with `seam-flow-2`: 0.567, 0.475, 0.610, 0.468, 0.618, 0.655); direction
error of matched points over the whole picture 0.015–0.019° in the median, 0.034–0.044° at the 90th percentile.
Estimation takes about 1 s.

### Seam alignment with optical flow (Classic, optional, `seam.rs`)

Off by default; **Align seams** in the Stitching panel turns it on for the open photo and the next ones.

1. The circular overlap is unrolled into a narrow strip in the geometry's seam frame (row = angle around the seam,
   column = angle across it; about 6080 ring positions, 352 columns) and each lens is projected into its own
   brightness strip straight from the decoded source, with a validity mask.
2. Coarse-to-fine patch matching on high-passed brightness with ambiguity rejection and a forward/backward check,
   robust neighborhood consensus around the ring, periodic smoothing, a bounded step between neighbors and a
   displacement limit of 1.5°.
3. Safeguard: each interpolated displacement is checked at the midpoint between knots, over the rows around its
   position and on samples beside the matching patches against the unmodified geometry. It must
   raise the correlation of the two lenses by at least 0.05 (independent of an exposure difference
   between them), leave a correlation of at least 0.05 and must not lower the energy of the blended
   edges by more than 10 %. The first pass halves neighboring displacements around rejected knots.
   Every changed interval is checked again until stable. If nothing reliable remains or the
   mean lens disagreement across the sampled blend fails to decrease, the base geometry is used
   and the reason is reported. The report retains the rejected candidate's scores when available. The thresholds were calibrated on 5,246 proposed knots of 13 real ONE X2
   photos: the lenses' agreement rises from 0.07 to 0.24 with the proposed warps and stays at 0.015
   with the same warps in the opposite direction, 36 % of the proposals show no gain and are
   dropped, and the absolute agreement after a correct warp is far below what test patterns reach,
   so the floor only rules out noise.
4. The accepted field moves the two lenses' sampling directions half each, tapered to nothing 6° from the seam; the
   blend weights keep the original direction. Each lens is still sampled once and the result rounded once.

The field is always estimated from the freshly developed or decoded base, never from Balanced, a grade or a cached
JPEG. The requested alignment and the algorithm revision are part of the identity of a kept development, so a cached
profile is only reused for the same alignment. The quick preview keeps the base geometry (the seam
updates in the full render). File info shows the actual result: optical flow with the share of the seam it covers,
or standard with the reason it was skipped. EXIF Software names the algorithm (`seam-flow-2`) only when flow was
used. `--develop` and `--stitch` report the requested and actual alignment, the share of the seam proposed and
covered, why knots were rejected and how much the two lenses' disagreement in the blended zone changed.

Earlier seam-flow-1 measurements on 13 real ONE X2 photos (test PC): estimation 0.1–0.2 s; the matcher proposes a correction on 10–87 % of
the seam and the safeguard keeps 6–60 % of it; the mean difference of the two lenses in the blended zone drops by
0–16 % (for example 16.5 → 13.9 levels, 12.2 → 10.4, 18.6 → 17.2) and never rose on these photos. Two photos with
little detail along the seam fall back. Without the safeguard the same proposals drop the difference by up to 27 %,
but nothing then stops a wrong correction where the two lenses see different things, so it is not offered.

Tests: known shifts with their sign, zero motion, exposure differences, flat, repetitive and missing regions,
wraparound at 0°/360°, the displacement limit, the safeguard (a correct warp is kept; wrong, doubled and unneeded
warps are rejected), determinism and cancellation. The stitching tests render a world-space scene through the lens
projection for both storages (16-bit stacked DNG, 8-bit side-by-side INSP), turn lens 1 by ±0.3° and check that the
estimate finds about 5 pixels and that the stitched seam agrees clearly better, that an aligned source is not
harmed, that a layout without the capability never runs the estimator and that uniform lenses fall back.

## Engine management

| Item | Value | Source |
| --- | --- | --- |
| Pinned engine | RawTherapee 5.13 Windows x64 zip from the official GitHub release | `assets/raw/engines.json` |
| Download check | size 121 500 459 bytes and SHA-256 `ba29d23f…87ee` must match before extraction | `rawengine::install` |
| Extraction | rejects absolute paths, `..`, symlinks and archives larger than expected | `rawengine::install` |
| Validation | version probe (`RawTherapee, version 5.13`) and a real render test before activation | `rawengine::probe`, `render_test` |
| Location | `<data>/engines/RawTherapee/<version>/x64`, settings and cache isolated next to it | `rawengine::engines_dir` |
| State | `<data>/engines/state.json`: active and previous engine (rollback) | `rawengine::State` |
| Existing installs | Program Files and `%LOCALAPPDATA%\Programs` are searched; Pano360 only runs them and never changes them or their settings | `rawengine::find_existing` |
| Updates | only through a new pinned manifest in a Pano360 release; installed side by side, validated, previous kept for rollback; never automatic | `rawengine::update_available` |

`<data>` is `PANO360_DATA` if set, else `Pano360-data` next to `pano360.exe` when that folder exists (portable
use), else `%LOCALAPPDATA%\Pano360`. No admin rights are needed.

**Settings** (gear icon in the top bar) → *RAW processing* shows whether the engine is ready, its version, whether
it is the tested version, the location and the profile, with Download / Update, Use existing installation…, Switch
back, Stop using it, Open engine folder and Remove unused downloads.

## Temporary files

Each development gets `<data>/jobs/<pid>-<time>/` with an exclusive lock file. RawTherapee's TIFF (X5 about 425 MB,
ONE X2 about 110 MB) and log go there. After success the folder stays while the photo is open, so that it can be stitched again without RawTherapee
(a kept previous profile has its own); it is deleted when the photo closes, and after cancel and failure. RawTherapee runs
inside a Windows job object, so it also ends if Pano360 crashes or is killed; leftover unlocked job folders are
removed at the next start. Cancel stops RawTherapee immediately.

## Command line (for maintainers and tests)

```
pano360.exe --develop photo.dng out.jpg [--engine rawtherapee-cli.exe] [--profile natural|embedded|soft|vivid]
            [--balanced 0..100] [--reduce-blue 0..100] [--stitch camera|classic] [--alignment standard|flow]
            [--width N] [--cancel-after S]
pano360.exe --raw-engine status | install | use <rawtherapee-cli.exe> | rollback | off | clean
```

`--develop` checks the DNG like the window does, then writes `out.jpg.json` with camera, engine, profile, stitch
geometry, leveling, the embedded-profile check, the Balanced table, revision and amount, EXIF Software and stage
timings. `--alignment` (default: on for `camera`, off otherwise, whatever the window's setting) adds the requested alignment, the actual
result (`standard`, `shift`, `flow` or `fallback`), the algorithm revision, the reason, the share of the seam covered and the
separate estimation time; any other value exits with code 2. An unknown profile or a `--balanced` value outside 0–100 exits with code 2 and the valid choices; a profile
that is not offered for the file (for example Embedded or Soft on a ONE X2) or a nonzero `--balanced` without a
validated table (another profile or engine version) is refused before anything runs. `--balanced` bakes Balanced
into the output (default 0). `--reduce-blue` does the same for Reduce blue tint; it also defaults to 0, unlike the window,
so that command-line output stays the plain development. The self-test runs an extra RAW step when `PANO360_SELFTEST_DNG` points to a
supported DNG and an engine is set up (use `PANO360_DATA` to keep tests away from your own setup); it checks the
camera's full panorama size, 360° tags, the camera model in EXIF, the unchanged DNG and the removed work folder. It
also checks Balanced (starts at 50 %, hold to compare, undo/redo, Neutral keeps it, a renamed copy of the table is
not stacked, Discard changes returns to Original), the starting value of Reduce blue tint, and, on an X5, a canceled change to Vivid, a dropped change to Embedded
(no work folder left), a change to Soft with the framing and edits kept and Balanced bypassed, the instant lossless
return to Natural, and a save with Balanced 80 % applied exactly once and recorded in EXIF.

Tests: `cargo test` covers both layouts, unsupported layouts, corrupt calibration and headers, the preview's CFA
handling for both patterns, output sizes, preview/full-scale parity and the study's fixture rays (both lenses inside
the blend band, only the contributing lens elsewhere, within 0.1 source pixel), and the optional seam alignment (see
above).

## Measured results (test PC, RawTherapee 5.13)

All runs through `--develop` at full size, then reduced to 2400 × 1200 and compared with the study's renders
(blurred by 2 px; levels of 255):

| Frame | Geometry | Output | Develop + stitch + encode | Mean difference | Blurred MAE | P99 |
| --- | --- | --- | --- | --- | --- | --- |
| ONE X2 243 | `dual-x2-1` | 6080 × 3040 | 3.4 + 0.7 + 0.7 s | +0.00 | 0.51 | 2.5 |
| ONE X2 417 | `dual-x2-1` | 6080 × 3040 | 3.9 + 0.6 + 0.6 s | +0.07 | 0.44 | 2.5 |
| ONE X2 520 | `dual-x2-1` | 6080 × 3040 | 3.7 + 0.6 + 0.8 s | +0.04 | 0.56 | 3.1 |
| ONE X2 551 | `dual-x2-1` | 6080 × 3040 | 3.8 + 0.7 + 0.7 s | +0.02 | 0.39 | 1.5 |
| ONE X2 580 | `dual-x2-1` | 6080 × 3040 | 3.8 + 0.7 + 0.7 s | +0.05 | 0.42 | 2.0 |
| X5 083 | `x5-72mp-1` | 11904 × 5952 | 15.9 + 2.1 + 2.4 s | −0.01 | 0.56 | 3.6 |
| X5 140 | `x5-72mp-1` | 11904 × 5952 | 13.4 + 1.3 + 1.3 s | +0.01 | 0.54 | 2.6 |
| X5 083 | `dual-x5-1` | 11904 × 5952 | 15.5 + 2.7 + 2.3 s | −0.00 | 0.55 | 3.7 |
| X5 140 | `dual-x5-1` | 11904 × 5952 | 11.7 + 2.3 + 1.4 s | +0.00 | 0.51 | 2.5 |
| X5 135 | `dual-x5-1` | 11904 × 5952 | 14.1 + 2.0 + 1.7 s | +0.01 | 0.63 | 3.1 |

Classic X5 output is unchanged against the earlier Natural renders; the shared model reproduces the study's
dual renders. X5 087 and 135 also rendered with both geometries; at half size their lateral joins look clean with
both, with no clear winner, so Classic stays the default. The ONE X2 frames are upright with consistent handedness;
the nadir edge of 243 shows the same smear as in the study.

- In-app self-test (open → quick preview → full panorama → Save as JPEG → checks): ONE X2 243 saved 6080 × 3040,
  X5 083 saved 11904 × 5952, both with 360° tags and the camera model in EXIF, DNG unchanged, work folder removed.
- ONE X2 3040 × 3040 and X5 5888 × 2944 files are refused with model and size before any engine is looked at.
- Cancel after 5 s (X5 087): no output, no work folder, no RawTherapee process, DNG SHA-256 unchanged.
- Download and install: 17 s, checksum and render test passed. Killing Pano360 during development also ended
  RawTherapee; the leftover work folder was removed at the next start.

### Balanced and profiles (RawTherapee 5.13, full size)

Percentages are shares of all pixels; "clipped" means a channel at 0 or 255; "new blue clip" counts pixels whose blue
channel reaches 255 only with Balanced. Measured on the JPEGs written by `--develop`.

| Frame | Change | Mean change | Clipped | Red channel 0 | New blue clip | Develop |
| --- | --- | --- | --- | --- | --- | --- |
| X5 102 | Balanced 100 % | 5.1 | 15.4 → 1.4 % | 14.4 → 0.01 % | 0.62 % | 15.5 s |
| X5 102 | Embedded | 9.1 | 15.4 → 1.2 % | 14.4 → 0.04 % | 0.42 % | 19.9 s |
| X5 102 | Soft / Vivid | 5.5 / 5.1 | 10.4 / 20.2 % | 10.3 / 18.4 % | 0.03 / 1.35 % | 14.6 / 16.0 s |
| X5 103 | Balanced 100 % / Embedded | 4.5 / 8.9 | 14.1 → 4.1 / 4.0 % | 10.6 → 0.01 / 0.02 % | 1.3 / 1.3 % | 22.1 / 14.4 s |
| X5 140 | Balanced 100 % | 2.2 | 0.44 → 0.47 % | 0.08 → 0.01 % | 0.17 % | 18.5 s |
| X5 136 | Balanced 100 % | 2.1 | 0.44 → 0.35 % | 0.14 → 0.00 % | 0.11 % | 15.6 s |
| X5 087 / 094 | Balanced 100 % | 5.6 / 5.8 | 25.9 → 3.8 / 25.7 → 4.4 % | 22.7 → 0.01 / 21.8 → 0.09 % | 1.4 / 1.4 % | 12.7 / 12.3 s |
| ONE X2 243 / 522 | Balanced 100 % | 0.8 / 1.3 | 1.3 → 1.3 / 3.6 → 3.9 % | 0.04 / 0.00 % | 0.03 / 1.2 % | 3.1 / 3.1 s |

Also rendered and reviewed: X5 083, 097 and 144 and ONE X2 420 and 580 at 50 %. Natural without Balanced is
pixel-identical to 0.5.0 (X5 140, maximum difference 0). Balancing adds no time to the development itself: in the app
it is part of the grade.

Visual review at full resolution: Natural's cyan skies (whose red channel is 0 on 10–23 % of the frame) become a
purer blue. The sky gradients stay smooth, with no visible banding even where the blue channel clips (087, 094, 103).
At 100 % the bright sky on 087 leans towards violet-blue (094 and 103 show the same amount of new blue clipping), which is why 50 % is the starting point and the
help text suggests lowering the amount. Cyan jeans on 102 become denim blue while the teal shirt stays teal, and grass
turns slightly warmer. Embedded gives lighter, softer skies with similar hue changes. RawTherapee printed no warnings
for Embedded on 102, and its output differs clearly from Natural (mean 9 levels), so the DNG's profile is really
used. Grays: all 256 levels are unchanged by both tables (unit test); JPEG noise in the renders is ±10 levels.

In-app self-test with Balanced and profile changes: X5 102 and 140 and ONE X2 243 pass (17 of 17 steps). The kept
Natural development of 102 took 104 MB compressed. A profile change takes as long as opening the DNG (X5 12–20 s,
ONE X2 3–4 s). Returning to the kept development needs no RawTherapee run.

Not verified: a second camera body of either model, straight-line targets away from the seams, ONE X2 gravity
leveling, matched exports from the camera maker's software for the ONE X2 frames, and use with the network
disconnected (development itself never uses the network).

## License and attribution

RawTherapee is © the RawTherapee developers and licensed under the GNU GPL v3 or later
(<https://github.com/RawTherapee/RawTherapee>). Pano360 does not include or link RawTherapee; it downloads the
official, unmodified release on request and runs `rawtherapee-cli.exe` as a separate program. The source code is
available from the RawTherapee project ("RawTherapee source code" link in the engine dialog and in Settings).
