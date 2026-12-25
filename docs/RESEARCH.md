# Research findings

What the studies behind Pano360 showed, including dead ends, so that nobody has to repeat them. The studies used
private photos from one Insta360 X5 and one ONE X2. Their photos, renders and scripts stay outside this repository
(a local `research/` folder next to it). Numbers are exploratory: one camera of each model, small samples.

Shipped behavior is described in the feature documents and [DECISIONS.md](DECISIONS.md), not here.

## Noise reduction and sharpening (2026-12-25)

- **Cause of soft, noisy DNG output:** the profiles set neither. With only `-p`, RawTherapee applies neither.
- **Pitfall:** an unsharp mask `Contrast` (masking) value of 15–20 removed almost the whole effect on X5 files.
  Use 0–5. Check that two settings really differ before comparing them.
- **Noise reduction** costs little detail on structured subjects but also smooths some fine texture in shaded rock.
- A gentle luminance unsharp mask of our own, applied after stitching, was barely visible and rejected
  ([results](superpowers/specs/2026-12-21-x5-raw-sharpness-results.md)).

Settings compared. All also enabled capture sharpening (automatic contrast and radius). Unsharp mask radius 0.6,
threshold `20;80;2000;1200`; noise reduction in Lab with chrominance 15.

| Setting | Luminance / detail | Unsharp amount / contrast | Wins of 19 |
| --- | --- | --- | --- |
| Previous Natural | off | off | 1 |
| Mild | 15 / 75 | 60 / 0 | 4 |
| Medium | 22 / 70 | 110 / 5 | 5 |
| Strong (shipped, D29) | 28 / 65 | 150 / 0 | 9 |

Method: full-resolution crops of five X5 DNGs (ISO 100–230), shuffled per photo and unlabeled. Indoors the choices
were split; outdoors medium and strong led. Stronger settings were never tried. Not tested above ISO 230.

## Color against the camera's own JPEG (Balanced)

The JPEG is a preference reference, not a measured color target.

- Natural moved cyan-blue toward cyan on all 31 held-out X5 photos (typically 4.9°), and yellow the other way. A
  single global hue change would worsen one of them.
- The camera JPEG is much brighter (about 33 levels on X5). Copying that brought back the washed-out look.
- Tables were fitted on some capture dates and scored on others. Median hue gap: X5 3.72° to 2.32° at 100 %
  (28 of 31 photos closer), ONE X2 4.94° to 3.61° (30 of 37). At 50 %: 2.68° and 4.09°.
- Weak spots: deep blue and bright blue get worse on X5 (2.84° to 3.91°). No color chart, no second body.

## RAW profiles

- The X5 DNG carries a small hue/saturation map (the same in all 64 files); ONE X2 files have none. Using the
  embedded input (Embedded profile) removed most zero-red blue pixels (35 % to 0.1 % on one photo).
- Fixed 5500 K and 6500 K white balance with reduced vibrance produced a strong green cast. Do not ship them.
- No camera-specific still-photo color profile was found outside the DNG itself.
- Another RAW developer was compared in a separate worker program. It needed its complete default processing
  history preserved when exposure was set from outside. RawTherapee was chosen (D9).

## Bright profile (not shipped)

On branch `research/x5-sky-color`. It won outdoors at preview size (11 of 11) but failed its rules at full size
(glow next to dark edges, sky guard) and won only 6 of 10 on the final photos. The follow-up, less pale blue on
Natural, won 10 of 10 and shipped as Reduce blue tint (D28). The full plan and record are on that branch.

## Stitching and lens calibration

- **Stored calibration (X5):** it describes 5376 px per lens, the RAW lens image has 5952 px. It is a crop with a
  288 px border per side; stretching it gives no usable match.
- Against the camera's JPEG the stored calibration was 0.1–0.8 px off from 15° to 75° from the lens center, the
  older Classic model 0.5–4 px, the pooled Shared model 22–83 px.
- Calibration alone still doubles near objects. The camera adds one shift per ring angle, only across the seam,
  half per lens, starting at about 75°. Rebuilding that gave similarity 0.87–0.94 at the seam (Classic with
  alignment 0.47–0.66). Blend widths from 0.5° to 8° changed it by at most 0.02 (D26).
- **ONE X2:** INSP files carry the full record, DNGs only the compact one. Median direction error against the maker's
  software fell from about 0.5° to 0.1°. A wave of about 1.2° between the lenses appeared in 27 photos over 17 months (D27).
- **Before that:** one projection with pooled per-model corrections worked on both cameras. Fitting each photo on its
  own was unreliable near close walls.
- **Optical flow:** reduced lens disagreement by about 40 % in the diagnostic strips but only 13–15 % in finished
  renders. It can bend posts and branches, so it stays opt-in (D12).
- **Metrics mislead:** lens difference rewards smoothing and is what the matching optimizes. Always look at the
  seam. Detailed (sharpened) images raise the absolute difference without a worse stitch.
- The neural seam network of insta360-stitch was not tested.

## Test hygiene

- Build output, full-size renders and crops can be regenerated. DNG originals, fitted tables, scripts, result
  tables and the person's picks cannot.
- Comparisons that the person judges are unlabeled and shuffled, with the pass rule fixed before new photos exist.
- Never keep study data in a build folder (`target/`): cleaning deletes it. The Bright study did; a copy of its
  scripts and tables is now in `research/x5-sky-study/`.
