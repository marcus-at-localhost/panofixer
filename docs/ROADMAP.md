# Roadmap

Candidate work in rough priority order. This is not a commitment; check [STATUS.md](STATUS.md) for
what is already shipped and which limits still apply. Process rules for any change are in
[AGENTS.md](../AGENTS.md).

## 1. Validate stitching on real photos

The highest-value open work because it needs real camera files and cannot be settled by unit tests:

- Compare `--alignment standard` and `--alignment flow` on the person's real ONE X2 and X5 DNG and
  INSP photos: coverage, run time, visible seam improvement, and the known local regression on one
  study scene. Tune the safeguard or default from evidence.
- Confirm INSP stitching quality and save output on more ONE X2 360° photos.
- Keep the experimental shared X5 geometry opt-in until real-photo evidence favors it.

## 1b. Stitching panel

Switching the stitching method is too hard to reach: it sits in Settings and only applies to the next
photo opened. Supports the comparisons in section 1.

- Move the stitching choices (X5 geometry, seam alignment) from Settings to an easily reached panel.
- Apply a changed method to the open DNG or INSP, without opening the file again. Edits and the view
  stay, as they do when the RAW profile changes.
- Avoid a second RAW development for this: the method only affects the steps after it. Keeping the
  developed lens image costs about 425 MB for an X5 photo and 110 MB for a ONE X2 photo.
- Candidates after that, each to be checked on real photos first: color matching of the two lenses
  near the seam, and an adjustable seam blend width.
- Lens calibration stored in each X5 photo (tested outside the app on six photos on 2026-12-23, without seam
  alignment): less error along the seam than Classic in all six and than Shared in four. Offsets across the seam grow
  for near objects, and the overall difference between the lenses was lowest in only one photo. Not worth adding
  alone; test it together with seam alignment next. Results: `research/factory-calibration-test` beside this repository.

## 2. Settle the starting-view heading convention

Check in the person's target 360° viewer or publishing site whether
`GPano:InitialViewHeadingDegrees` is read compass-absolute (current behavior when
`PoseHeadingDegrees` is present) or relative to the image center. Change the calculation and
`Use current view` only if evidence shows the other convention.

## 2b. Retouch

- Check Texture and LaMa AI fills on the person's own tripod, selfie-stick, and shadow shots; tune
  context size, patch size, and voting from what they show.
- Validate the LaMa AI option (208 MB, on-demand download) on more real photos at inspection zoom;
  large areas now use native-resolution tiles whose high-pass detail is added to the crop-wide fill
  (see STATUS.md). Check tile seams, the 9-tile budget, and run time on long shadow selections; keep
  Texture as the fast default and compare both results on the same selection.
- Reduce visible repeats on large Texture fills (penalize reusing the same source area).

## 3. Color tools

- Add Definition/Clarity controls once a defensible model and calibration data exist (deliberately
  left out instead of shipping uncalibrated sliders).
- Extend calibration beyond the single backlit woodland scene if more reference exports become
  available; keep calibrated vs own-scale labels honest.

## 4. RAW and camera coverage

- Soft, Vivid and Embedded profiles for ONE X2, and Balanced for other RawTherapee versions or
  profiles, only after re-measuring on the matching engine and camera combination.
- Any additional camera modes need the same strict identification, geometry and validation work;
  unsupported files must keep failing early with a clear reason.

## 5. Geometry and metadata edge cases

- After Tilt or Roll, the embedded EXIF thumbnail can still show the old framing: refresh or remove
  it during re-encoding.
- Tilt/Roll for partial panoramas (currently restricted to full 360 × 180° images).
- Main XMP packets larger than 65,533 bytes (rare): support growing them without losing unrelated
  metadata.

## 6. Verification depth

- `mechanics.json` values are not measured against runtime behavior by an automated check; keep
  them in sync manually when numbers change (see [MECHANICS.md](MECHANICS.md)).
- Keep `--self-test` and `--screenshot` green after every change; add a self-test step when a new
  user-visible workflow appears.
- Add focused unit tests beside the code for every fix; tests must not contact Google or download
  an engine.

## Out of scope

- Website, web preview, download page, or visual matching.
- Non-Windows builds.
- Cameras, photo modes and videos (`.insv`) outside the documented Insta360 ONE X2 / X5 support.
- Bundling RawTherapee in the executable.
- Making the experimental shared X5 stitch the default without real-photo evidence.
