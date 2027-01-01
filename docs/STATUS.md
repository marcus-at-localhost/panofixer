# Status

_Last updated: 2027-01-01, after larger seam shifts for very near objects. Update this file after every completed task._

**Lens seam (0.12.2):** `seam-shift-3` jumps to another match only for a clear gain (D32) and reaches very near objects away
from the camera's housing (D33). 196 unit tests and the self-test (20 of 20) passed; the changed places in INSPs were compared
by eye. X5 DNGs: 27 checked through their lens strips, one exported in full. Known limits are in [RESEARCH.md](RESEARCH.md):
striped things right in front of the camera still bend or tear, a wooden post in photo 154 bends more than before, and the end
of a hand-held stick (181) got slightly worse.

**Aspect ratio in the footer (0.12.1):** the redesign (0.8.0) had left it only in the View panel and Export, labeled
*Frame*; it is now also in the footer and called *Aspect ratio* everywhere. The list shows a check mark and the shape of each choice. In a narrow window the footer drops the field of view
while there are unsaved changes. Checked at 1920 × 1009 and 960 × 600; 193 unit tests and the self-test (20 of 20) passed.

**X5 360° photos (0.12.0):** X5 INSPs (11904 × 5952) open, stitch and level ([INSP.md](INSP.md), D31); X5 DNGs with a long
motion record are level too. Verification on 2026-12-27 (Windows x64 GNU): 192 unit tests passed, 4 ignored; the self-test passed
with a real X5 DNG that used to be tilted (24 of 24). All 11 X5 INSPs at hand were stitched. Two compared at full size with
their DNGs match to about 0.1 px. Two ONE X2 INSPs are pixel-identical to 0.11.0. Stitching takes about 7 to 8 s.
- Not tested: a second X5 body, INSPs from other firmware than 1.14.21. X5 5888 × 2944 photos stay refused.
- Color check of ten pairs: [RESEARCH.md](RESEARCH.md). Open: gray overcast skies and blue window light in dim rooms.

**Open in another app (0.11.0):** hands the saved JPEG to a registered program, reloads it after that program saves, and
reports and restores lost metadata (D30, [ARCHITECTURE.md](ARCHITECTURE.md)). Verification on 2026-12-26 (Windows x64 GNU): 190
unit tests passed, 4 ignored; the self-test passed without a DNG (20 of 20 steps) and with a real X5 DNG (24 of 24). The new
steps change the file like another app would, but do not start one; a unit test starts a real process. A round trip by hand
with a photo editor worked on 2026-12-26.
- Known limits: single XMP values that another app drops from a packet it keeps (such as a rating) are not reported. After
  Cancel in "Reload photo?" and discarding the changes, the old picture stays until the photo is opened or handed over again.
  "Save as copy…" there does not include painted marks that were not removed yet.

**X5 noise reduction and sharpening (0.10.1):** Natural `x5-rt-2` for X5 DNGs (D29, [RAW.md](RAW.md)). Verification on
2026-12-25 (Windows x64 GNU): 165 unit tests passed, 4 ignored; the self-test passed with a real X5 DNG (22 of 22 steps).
Five X5 photos stitched before and after: color and tone match (mean difference at most 1 level on reduced panoramas), seam
alignment behaves the same and both seams show no new artifacts at 100 %. Development went from about 14–16 s to 23–33 s.
- Not tested: ISO above 230, a second X5 body, stronger settings. Balanced was not measured again on `x5-rt-2`.

**Reduce blue tint (0.10.0):** X5 DNGs open with less blue on pale surfaces (D28, [GRADING.md](GRADING.md)).
Verification on 2026-12-25 (Windows x64 GNU): 164 unit tests passed, 4 ignored; the self-test passed with a real X5 DNG
(22 of 22 steps), including that the saved file matches the view. At 0 % two X5 photos are byte-identical to 0.9.1; at 60 % four
photos match the tested prototype (mean difference under 0.6 levels after JPEG) and skies show no new color steps.
It costs as much as a color preset: about 30 ms for a 1920 × 1080 view of only pale blue, measured on a busy PC.
- Not tested: a second X5 body. The glow around the sun turns slightly grayer.

**Build output cleanup:** `target/` had grown to 17 GB, mostly debug executables of about 750 MB each, one set per version number.
Debug builds now carry line tables only (about 100 MB), and `publish.ps1` removes the debug set after a release.
Verification on 2026-12-25 (Windows x64 GNU): 158 unit tests passed, 4 ignored.
Research data moved from `target/x5-sharpness` to `../research/x5-sharpness`; manual retouch tests write to `shots/`.
- Not tested: the new cleanup step of `publish.ps1` in a real release (syntax and a dry run of the command only).

**Camera-matched stitching and Stitching panel (0.9.0):** the X5 default is `x5-factory-1` with `seam-shift-1` (D26,
[RAW.md](RAW.md)); the panel stitches the open photo again from the lens image kept in its job folder. Verification on 2026-12-23
(Windows x64 GNU): 156 unit tests passed, 4 ignored; the self-test passed with a real X5 DNG (22 of 22 steps) and without
(18 of 18); both kinds of photo switched by keyboard; six X5 photos compared with the camera's JPEGs (RAW.md). Stitching
again takes about 7 s for an X5 DNG and 2 s for a ONE X2 INSP on the test PC.
- Not tested: a second X5 body, an X5 photo from another firmware than 1.13.21, near objects closer than the 2.4° limit.

**Camera-matched ONE X2 and retouch across stitchings (0.9.0):** `x2-factory-1` is the ONE X2 default (D27, RAW.md);
retouch fixes are made again after a new stitching or RAW profile. Verification on 2026-12-24 (Windows x64 GNU): 158 unit
tests passed, 4 ignored; the self-test passed with a real X5 DNG (22 of 22 steps), including a fix that comes along and returns
to identical pixels; two photos compared with the maker's exports, 23 more INSP photos measured, one DNG compared with its INSP.
- Not tested: a second ONE X2 body, AI fixes across a new stitching with a real model, fixes across a new RAW profile in
  the window (same code).

**Lens seams (0.9.0):** `S` or the footer icon marks where the two lenses meet with dashes 4° beside the seam, and
an edge arrow when no seam is in view. `Provenance::seam` holds the seam position of a stitched photo;
`App::saved_seams` keeps it for JPEGs saved in the same session only. Verification on 2026-12-23: 150 unit tests passed,
4 ignored; all 17 default self-test steps passed; looked at on a ONE X2 INSP photo (flat, 360°, fisheye, planet) and an
X5 DNG with Classic (flat). Not looked at: X5 Shared, and a changed Turn/Tilt/Roll (both covered by unit tests).
- `--screenshot` sometimes waits forever, most often with two windows at once. A debugger showed an idle event loop, no
  deadlock: no redraw arrives, and asking for one every 200 ms did not help. The window library skips drawing while the
  window is not shown, so a covered window is the likely cause (not proven). Keep the window visible and use a timeout.

**Interface redesign (0.8.0):** The app follows [DESIGN.md](DESIGN.md): an icon
strip, one panel at a time, saving in the top bar, state in the footer, shared controls in `src/widgets.rs`.
Verification on 2026-12-22 (Windows x64 GNU): 147 unit tests passed, 4 ignored; all 17 default self-test steps passed.
The release build passed all 20 steps with a real DNG and an INSP photo
(`PANO360_SELFTEST_DNG`).

- Keyboard pass with scripted keys (`PANO360_SCREENSHOT_SCENE="keys …"`): opened panels from the strip, changed Enhance
  with the arrow keys, added 360° metadata, opened the save menu, discarded changes, opened the Save as copy dialog,
  exported a flat photo. The focus ring was visible at each stop looked at. Painting needs a mouse.
- The self-test opens each of the six windows and closes it with Esc.
- Open after the review: a long repair shows no progress while another panel is open; Esc can close an error and a window
  at once; a load error on the start screen also appears as a message; some RAW reasons are longer than 60 characters;
  a double-click reset can leave one extra undo step.
- Not tried in the window: a real Street View sign-in and upload, the engine and AI model downloads, and a screen
  reader. Their code moved but their logic did not change.

**Window title (0.7.1):** Shows the version from `Cargo.toml` (`WINDOW_TITLE` in `src/main.rs`).

**Small AI and Clear marks (0.7.0):** Retouch offers Texture, LaMa AI (208 MB) and Small AI
(MI-GAN, 30 MB) as removal methods; both models download on request and can be installed together.
Small AI tiles invented sharp ladder/grid lines in large holes, so its tile detail is faded with the
distance to real context and clamped to the photo's own local detail strength (`AI_SMALL_DETAIL_*`).
Measured on this PC on two 12K panoramas: Small AI 2.4 s (small area) and 7–10 s (32–44° area),
LaMa AI 47–59 s on the same large areas. On a smooth water/leaves nadir Small AI looked natural; on
a busy stone wall it smeared more than LaMa. Clear marks is the trash icon in the panel header, plus Delete/Backspace. The default
self-test (17 steps) checks that an AI method without its model keeps the marks; with
`PANO360_SELFTEST_AI=1` an 18th step switches the real result between LaMa AI, Small AI and Texture
on the same marks (passed with both models installed). Unverified in the GUI: the in-app download and
cancel of the small model (the file was fetched manually to the same path with the same checksum).

**Retouch (unreleased):** The Retouch panel shows Move, Brush, Eraser, and Clone as visible tools. The
view can always be dragged while painting: Move, Space+drag, or right-drag; after a repair or Mark
tripod, the tool returns to Move. Brush and Eraser stage an editable selection. Remove applies Texture
or the optional LaMa AI model (208 MB, downloaded on request). Before shows the pre-repair pixels.
Once both result patches are ready, switching between them uses the same source and mask and retains
the other edit history. Mark tripod with its radius, Clear and the method choice are in the panel; the
models are managed in Settings. Applying a patch rebuilds the panorama pyramid. RAW profile
selection comes before Retouch because repairs depend on the development they were sampled from.

Verification: 113 unit tests passed (4 ignored manual/benchmark checks), `cargo build --release`
succeeds, and all 17 desktop self-test checks passed. The desktop check stages a brush selection,
verifies that Space+drag and right-drag turn the view while Brush is active without adding marks,
verifies the erase stroke and its undo, applies Texture, checks Clone and undo, and verifies the saved
JPEG.

**Model evaluation:** Texture remains the initial default. The earlier 30 MB MI-GAN AI option was
replaced by Big LaMa (208 MB fixed-size fp32 ONNX export, Apache-2.0, SHA-256 pinned): on the
reference tripod photo (IMG_0932) with the same mask, LaMa removed the person cleanly and continued
the stone wall and leaves, while MI-GAN left a blurry patch with blue artifacts. In the pure-Rust
engine on this PC, LaMa took about 7 s to load and optimize on first use and about 12–15 s per 512 px
crop. Earlier exploratory runs measured 2.4 s in ONNX Runtime CPU and 8.5 s in the Rust harness.
High-zoom grass detail can still be better with Texture, and fixed-size AI fills visibly soften long
pavement repairs, so Texture stays the default and AI stays optional. Moebius (1.27 GB, multi-step)
was not adopted: the 440 MB INT8 export took 48–49 s per crop after 113 s setup and showed severe
color artifacts on GPU. ONNX Runtime CPU took 439–499 s for the three reference masks. The CPU
result still left a soft band over the repaired pavement.

**AI sharpness fix:** The reported blur on a large selection (person plus cast shadow) came from the
fixed 512 × 512 model input. A crop around the whole marked area was scaled down to 512 and its
result enlarged back over up to several megapixels, losing all fine detail. Large AI crops now keep
the crop-wide 512 pass as a smooth, consistent base and add native-resolution 512 px tiles that
contribute their high-frequency detail (tile result minus a Gaussian blur with σ = 3 px) into the
hole, blended with a 64 px edge fade across at least 128 px overlaps. Tiles are placed with 48 px
margin context, at most 9 positions, and the crop-wide pass plus tiles run together in a pool of 5
inferences on the already-installed model (no new download). On the attached before/after example
with the same selection, grass and concrete kept native texture instead of a smooth band; the
result was close to a higher-resolution dynamic LaMa export tested offline. A dynamic-capable LaMa
ONNX export (206 MB, SHA-256 checked) gave clean 1024 px results in 8 s under ONNX Runtime, but tract
0.23 cannot analyse its dynamic Range nodes; pre-specialized static 1024 graphs ran in 46 s in tract
(768 px: 27 s), slower than the concurrent tile hybrid without a clear quality gain. Measured on
this PC: one small-area fill about 11–15 s; four native tiles plus the crop-wide pass about 26 s
including first load; a larger reference-photo selection about 43 s including load. Texture remains
the default; AI stays optional.

**Full-zoom follow-up:** With the same 074 person-and-shadow mask, tiled LaMa restored the pavement
grain and carried the joint through part of the former shadow. Untiled LaMa left a smooth band,
Texture copied grass into the area under the person, and the 30 MB Small AI worktree result kept
less grain in the center. With the 101 pole-and-tripod mask, tiled LaMa reduced the blurred strip,
while Texture produced more natural grass blades. Tiled LaMa took 33 s for 101 and 143 s for 074 in
these runs, which overlapped a release compilation. The enhanced packaged executable passed all
17 desktop checks.

### Retouch release handoff

Benchmarking is paused. The last same-mask comparison on the 074 person-and-shadow photo used the
same 2,296 px crop for tiled LaMa and a single 1,024 px LaMa pass. At full zoom, the tiled repair
preserved more pavement grain. Patch generation and reprojection took about 38 s tiled and 84 s at
1,024 px in the bundled Rust runtime, excluding model load. The 1,024 px model ran in about 16 s
with an alternate runtime outside the app, plus about 1.5 s for patch generation and reprojection
outside inference. Keep tiled LaMa as the optional AI path and Texture as the initial default for
this release. The smaller model is a download-size option if its release checks pass. Earlier
comparisons found it could smear detail or introduce artifacts on busy backgrounds.

- [ ] After the concurrent build finishes, review the final Retouch diff or new commits on `main`.
  The pending changes at the pause added a 30 MB AI option, per-model download handling, same-mask
  results, and detail handling for the smaller model in `src/aimodel.rs`, `src/app.rs`,
  `src/app/retouch_ui.rs`, and `src/retouch.rs`.
- [ ] Check the normal workflow. Paint a multi-part selection, erase overshoot, and click Remove.
  Compare Texture and each AI method offered by the app on that same mask and source. Verify
  Before, Undo, and save. Check that selecting an AI method with no model installed leaves the
  marks intact, and that canceling the download still allows a Texture repair. Use a short
  functional check with installed models where available and record any paths left unverified.
- [ ] Confirm the chosen UI stays concise and the Remove action is visible. Update `README.md`
  and Unreleased in `CHANGELOG.md` to match what ships. If tuning values changed, update
  `docs/MECHANICS.md` and `mechanics.json` together.
- [ ] Run `cargo test --locked` and `cargo build --release --locked` from `app/` on `main`.
  Copy the release executable to `dist/pano360.exe`, run its desktop `--self-test` and confirm
  every step passes. Capture and inspect the standard and Retouch screenshots. Refresh
  `docs/pano360.png` and the Retouch screenshot if the UI changed.
- [ ] Record results and any remaining issues here, then commit the verified release candidate.
  Tagging and publication require separate authorization.

The architecture review found two distinct image-quality gaps. Flow can improve overlap agreement
while bending visible edges. RAW tone and color are applied to the dual-fisheye frame before the
stitcher produces an 8-bit panorama, so the editor can adjust the rendered tones but cannot recover
discarded highlight detail. Compare matched high-contrast captures with the camera JPEG and a
reference desktop export before changing defaults. A comparable memory benchmark that includes
the RAW engine and desktop profile switching is still missing.

The [X5 RAW sharpness study](superpowers/specs/2026-12-21-x5-raw-sharpness-results.md) recorded
full-resolution Soft/Natural baselines and edge measurements for frames 074, 083 and 140. The
opt-in 20 % and 40 % output-sharpening candidates did not visibly improve repeatable detail and
were rejected; the prototype (`--sharpen`) was removed and the default CLI and desktop rendering
are unchanged. The gap to the camera JPEG remains open for a future decision.

## Snapshot

- **Version:** 0.12.2 is the latest release (2027-01-01). It fixes bent boards and broken near objects at the lens seam.
  0.12.1 put the aspect ratio back in the footer. 0.12.0 added X5 INSP
  photos and levels X5 DNGs with a long motion
  record. 0.11.0 added opening the panorama in another app. 0.10.1 added noise
  reduction and sharpening for X5 RAW photos; 0.10.0 added Reduce blue tint. 0.9.0 brought camera-matched stitching for the X5 and ONE X2, the
  Stitching panel and the lens seam marker. The published 0.12.2 file passed its checksum and the self-test
  without a DNG (20 of 20).
- **Code state:** The redesign changes the interface only. Saving, RAW development, stitching and retouch processing
  work as in 0.7.1.
- **Verification (2026-12-22, Windows x64 GNU toolchain):**
  - `cargo test`: 147 passed, 0 failed, 4 ignored (`grade_8k_benchmark`, `real_nadir_fill`, `real_marks_fill`,
    `flat_fill_compare` manual checks).
  - `cargo build --release` succeeds without warnings; its `--self-test` passes all 20 steps, including a real X5 DNG
    with profile changes and a generated INSP photo.
  - `mechanics.json`: 153 values; runtime behavior is not measured against them automatically.

## Working functionality

The items below are implemented and covered by tests and/or the self-test.

- **JPEG panorama viewer:** 360° view with drag/arrow look, wheel/`+`/`-` zoom, inertia, image
  pyramid, flat view, four lens presets (Dewarp, Wide, Fisheye, Tiny planet) plus free field of view
  and distortion, rotation, aspect ratio (View panel and footer), horizon guides, full screen, icon strip with one panel at a time.
- **360° metadata:** GPano repair and editing, touching only GPano tags; EXIF, other XMP, ICC and
  image data stay untouched; status/problems list; optional `.bak` backup; atomic save.
- **Starting view (lossless):** "Use current view" writes the GPano initial-view tags without
  touching pixels; the panel offers preview and clear and shows the stored values. Individual tags
  (including `PoseHeadingDegrees`) are edited under "All tags" in the 360° metadata panel.
- **Recenter & level (pixels change):** Turn (column shift, wrap-around), Tilt/Roll (sphere
  re-projection), "Center on current view", compass heading updated after a turn. Two save modes
  stay distinct: lossless metadata-only vs re-encode with "Same as original" or custom JPEG quality.
- **Export:** flat photo of the framed view (up to 8000 px, quality 50–100, EXIF + ICC, no 360°
  tags) or 360° copy; "Sharpest" = one panorama pixel per photo pixel.
- **Retouch (unreleased):** visible Move/Brush/Eraser/Clone tools, Space+drag and right-drag
  navigation while painting, editable sphere selection, nadir circle, content-aware Texture fill,
  optional LaMa AI fill (208 MB on demand; crop-wide pass plus native-resolution detail tiles for
  large areas), clone brush, one undo step per fix, re-encoding save.
- **Color:** presets, Enhance, Adjust sliders with bypass/reset, hold-to-compare, Look (`.cube` LUT)
  and grade export as 33³ `.cube`. Identity grade keeps the lossless save path.
- **Undo/redo:** 100 steps, one per drag or typed value, includes tags, starting view, geometry edits,
  grade, look and Balanced. Clipboard menus with the Windows clipboard in all inputs.
- **RAW (DNG):** Insta360 ONE X2 and X5 photos developed via optional RawTherapee 5.13 (pinned,
  checksum-verified download or existing install), stitched by Pano360, quick preview, progress and
  Cancel, Natural/Embedded/Soft/Vivid profiles, Balanced color rendering, Reduce blue tint (X5), profile switching with
  previous development kept for instant compare, save as new JPEG.
- **INSP (ONE X2 and X5 360° photos):** parsed, decoded and stitched without a RAW engine; save as new
  JPEG; source never changed.
- **Optical-flow seam alignment (Classic):** off by default, local safeguard.
- **Google Street View publishing:** checks, confirmation, OAuth via the person's own Google Cloud
  desktop client, upload, and a lossless XMP marker in the photo; history fallback file.
- **Windows integration:** files as arguments ("Open With", drag many files), Page Up/Down browsing
  within the same file type, window icon embedded in the exe, native file dialogs.
- **CLI and automation:** `--develop`, `--stitch` (single file or `--check` scan), `--raw-engine`,
  `--screenshot`, `--self-test`; exclusive output creation; JSON reports.
- **Release tooling:** `publish.ps1` / `publish.cmd`, GitHub Actions release workflow, changelog
  notes script, `build-release.cmd`.

Feature detail is in [README.md](../README.md), [MECHANICS.md](MECHANICS.md),
[GRADING.md](GRADING.md), [RAW.md](RAW.md), [INSP.md](INSP.md).

## Known limitations

- **Retouch:** Texture fill can repeat detail on large areas with distinct structure (stones, walls,
  lines) or broken lines. LaMa AI needs a one-time 208 MB download, takes about 12–15 s for a small
  area and about 25–45 s for a large one after a first load, and fills large areas with native
  512-pixel tiles (at most nine positions, so extremely large selections still rely on the crop-wide
  fill where no tile fits). One fix covers at most 65° from its center. Fixes are baked pixels: a RAW
  profile change requires undoing them first.
- **Inputs:** JPEG panoramas, INSP photos of the ONE X2 (6080 × 3040) and X5 (11904 × 5952), ONE X2 DNGs (3040 × 6080) and X5 DNGs
  (11904 × 5952) when RawTherapee is set up. Other RAW cameras and modes, square ONE X2 photos, X5
  5888 × 2944 photos and videos (`.insv`) are refused.
- **RawTherapee is not bundled:** DNG support needs the one-time engine download or an existing
  installation. JPEG and INSP users never need it.
- **Leveling:** X5 DNGs and INSPs are leveled from gravity data; ONE X2 DNG and INSP panoramas stay as shot.
- **Balanced:** offered only for Natural (`x5-rt-1`) developed with RawTherapee 5.13 on the matching
  camera. It was measured on study photos of one X5 and one ONE X2, can push bright blues too far
  and clip a few saturated colors at 100 %. Soft, Vivid and Embedded are X5-only.
- **Grading:** Definition and Clarity (local contrast, haze) are not available. Most sliders except
  Enhance, Black point, Brightness, Vibrance and Temperature use Pano360's own scales, not reference
  calibration; calibration used one backlit woodland scene.
- **Geometry edits:** after Tilt or Roll the embedded EXIF thumbnail can still show the old framing.
  Tilt/Roll need a full 360 × 180° image; partial panoramas can be viewed, tagged and turned only
  when they cover 360° horizontally.
- **XMP size:** a main XMP packet larger than 65,533 bytes (rare) cannot be rewritten; Extended XMP
  segments are kept unchanged.
- **Optical-flow seam alignment (Classic):** experimental; the quick preview keeps the base geometry; can bend
  straight edges despite improved average lens agreement (see open questions).
- **Publishing:** requires the person's own Google Cloud project; Google reviews new photos before
  they appear on the map. The executable is unsigned.

## Open questions and unverified behavior

1. **Initial-view heading convention (unresolved).** Do target 360° viewers read
   `GPano:InitialViewHeadingDegrees` as an absolute compass heading relative to `PoseHeadingDegrees`
   or relative to the image center? Current behavior: compass-absolute when `PoseHeadingDegrees`
   exists (heading = pose + looked-at longitude); without a pose this equals the image-center
   relative reading. What would settle it: saving a test panorama with a pose and a starting view and
   opening it in the person's viewer/sites, or asking which sites they publish to.
2. **Optical-flow alignment on straight edges.** With Natural and seam-flow-2, 20 real DNGs
   produced 30 full-resolution Standard/Flow pairs. Median sampled lens disagreement fell 13.2%
   for ONE X2, 13.7% for X5 Classic and 15.1% for X5 Shared (10 pairs each). The scene 102
   Classic seam strip at 260-265 degrees matched Standard. Scene 417 still shows a bent post
   and scene 140 Shared shows distortion in branches. Keep flow optional and test geometric
   continuity on these examples before changing the default. No general visual guarantee.
3. **Mechanics values are not runtime-measured.** `mechanics.json` lists sources from code, but no
   automated check compares runtime behavior with the sheet.

## Unresolved bugs

None known. No bug tracker lives in the repository; add reports with reproduction steps and the
observed file behavior to this section when they appear.
