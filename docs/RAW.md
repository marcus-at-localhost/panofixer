# Insta360 X5 RAW (DNG) support

Pano360 opens the X5's unstitched 72 MP DNG files (both fisheye images side by side, 11904 × 5952) and turns them
into a stitched 360° panorama. Development (demosaicing, white balance, color and tone) is done by
[RawTherapee](https://rawtherapee.com), a free open-source RAW developer that runs as a separate program. It is
**not bundled** with Pano360 and is only needed for DNG files; JPEG users never need it.
Stitching, leveling and the JPEG output are Pano360's own code. Everything runs on this PC; no photos are uploaded.

## What the person sees

1. Drop or open a `.dng`. On the first DNG without an engine a dialog offers **Download & enable** (recommended),
   **Use existing installation** (found installs are listed, or **Locate rawtherapee-cli.exe…**) and **Cancel**.
2. A quick preview (2048 × 1024) appears within about a second while a bottom card shows the stage, a progress bar,
   the elapsed time and **Cancel**.
3. When development finishes (about 20–30 s on the test PC) the full 11904 × 5952 panorama replaces the preview and
   all editor features work as with a JPEG.
4. The save bar says "Developed from RAW"; **Save as JPEG…** (also Ctrl+S) suggests `<name>-Natural.jpg` next to the
   DNG. After saving, the saved JPEG is opened. The DNG is never modified.

There are no RAW sliders in v1: the look is always **Natural**. Color tools in the side panel work on the developed
image like on any JPEG.

## Pipeline

| Stage | What happens | Source |
| --- | --- | --- |
| Check | header, IFD and trailer only: X5, 11904 × 5952, 16-bit uncompressed, CFA `[1,2,0,1]` | `x5::quick_check` |
| Preview | 2 × 2 superpixels (2976 × 1488 per sensor), daylight matrix ÷ as-shot white balance, blue row × 0.92, scale to the 98th percentile, tone `1.12·L/(0.73+L)`, stitched to 2048 wide | `x5::preview_source` |
| Develop | `rawtherapee-cli -o out.tif -t -b16 -Y -p x5-natural.pp3 -c photo.dng` into a private work folder | `rawjob::develop` |
| Read | 16-bit RGB TIFF from RawTherapee | `rawjob::read_tiff16` |
| Stitch | full resolution, both lenses, all cores | `x5::stitch` |
| Output | JPEG quality 95, 4:4:4, GPano full-sphere XMP, EXIF (Insta360 X5, date with offset, GPS, `Software` = Pano360 + engine + profile + stitch model) | `rawjob::output_jpeg`, `exif::build_exif_for` |

The profile `assets/raw/x5-natural.pp3` is a byte-identical copy of the study's `rtnatural.pp3` (profile set
`x5-rt-1`). Profiles live in `rawjob::PROFILES`, so Vivid or Adaptive can be added later without touching the engine.

## Stitching (model `x5-72mp-1`)

Ported from the study's `x5.py` without Python:

- Fisheye model `θ = r·(k1 + r²·(k2 + r²·k3))` per lens, r normalized to 2976 px; k = (2.11, −0.45, 0.29) and
  (2.104, −0.42, 0.25), inverted with a 4096-entry lookup table.
- Lens centers come from the calibration string in the DNG trailer (fields 2/3 and 18/19, scaled 11904 / 10752),
  plus fixed offsets. Lens 1 is lens 0 rotated by `diag(−1, 1, −1)` and a small rotation vector
  (−0.0024, 0.0027, 0.0078).
- Leveling uses the gravity records (type 3) in the trailer: median of the samples, so horizons are level when the
  camera was tilted. If no gravity is found the image is not leveled (`leveled = false` in the provenance).
- Seam blend weight `clip(0.5 + 12·z)` across the lens boundary.
- The panorama center looks along the rear lens (lens 1), as in the study output.

This is **not** Insta360's own stitcher and is not claimed to match it. The calibration string also holds radius,
angles, a lens translation and polynomial terms per lens; they are not used yet and may improve seams on close
subjects.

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

Each development gets `<data>/jobs/<pid>-<time>/` with an exclusive lock file. RawTherapee's TIFF (about 425 MB)
and log go there. The folder is deleted after success, cancel and failure. RawTherapee runs inside a Windows job
object, so it also ends if Pano360 crashes or is killed; leftover unlocked job folders are removed at the next
start. Cancel stops RawTherapee immediately.

## Command line (for maintainers and tests)

```
pano360.exe --develop photo.dng out.jpg [--engine rawtherapee-cli.exe] [--width N] [--cancel-after S]
pano360.exe --raw-engine status | install | use <rawtherapee-cli.exe> | rollback | off | clean
```

`--develop` writes `out.jpg.json` with engine, profile, stitch model, leveling and stage timings.
The self-test runs an extra RAW step when `PANO360_SELFTEST_DNG` points to an X5 DNG and an engine is set up
(use `PANO360_DATA` to keep tests away from your own setup).

## Measured results (test PC, RawTherapee 5.13)

- Ten study frames at 2400 px wide against the study's RawTherapee Natural renders: mean RGB difference ≤ 0.13
  levels, blurred mean absolute difference 0.46–0.82 levels, 99th percentile 3–6 levels; all leveled.
- Full resolution (frame 083): develop 22 s, stitch 1.4 s, JPEG encode 3.2 s, 28 s in total; 11904 × 5952.
- Download and install: 17 s, checksum and render test passed. Cancel after 6 s: no output, no work files, no
  RawTherapee process left. Killing Pano360 during development also ended RawTherapee; the leftover work folder was
  removed at the next start. The DNG's SHA-256 was unchanged in every test.

Not verified yet: scenes other than the study frames, close subjects across the seam, and offline use after
install (development itself never uses the network).

## License and attribution

RawTherapee is © the RawTherapee developers and licensed under the GNU GPL v3 or later
(<https://github.com/RawTherapee/RawTherapee>). Pano360 does not include or link RawTherapee; it downloads the
official, unmodified release on request and runs `rawtherapee-cli.exe` as a separate program. The source code is
available from the RawTherapee project ("Source" link in the engine dialog and in Settings).
