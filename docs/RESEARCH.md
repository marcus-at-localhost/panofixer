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

## X5 DNG look against the camera's INSP colors (2026-12-27)

Ten X5 pairs of the same shot (firmware 1.14.21), stitched the same way: the DNG as it opens (Natural, Reduce blue tint 60 %)
against the INSP. CIE Lab, one camera, no color chart. Nothing was changed because of it.

- **Works:** neutral surfaces are closer to neutral than the camera's on six photos (b* -0.1 to -0.7, camera -0.7 to -2.9).
  Orange wood agrees within 2 degrees of hue on three photos.
- **Darker:** by 8 to 12 L* on the four daylight photos, 2 to 6 in rooms, equal in an exhibition with spotlights.
- **Yellow** is 8 to 14 degrees greener than the camera's, green mostly 7 to 10. For the apple-green wall that is the right
  direction.
- **Weak spot, overcast sky:** Reduce blue tint takes a pale blue sky from b* -13.8 to -5.7 (camera -12.5); it looks gray.
- **Weak spot, dim rooms with window light:** a white window recess stays blue (Natural -23, reduced -13, camera -9) and a
  white ceiling turns cool (Natural -4, reduced -3, camera +8). One amount for the whole photo cannot fix this without taking
  more color from the sky.

## RAW profiles

- The X5 DNG carries a small hue/saturation map (the same in all 64 files); ONE X2 files have none. Using the
  embedded input (Embedded profile) removed most zero-red blue pixels (35 % to 0.1 % on one photo).
- Fixed 5500 K and 6500 K white balance with reduced vibrance produced a strong green cast. Do not ship them.
- No camera-specific still-photo color profile was found outside the DNG itself.
- Another RAW developer was compared in a separate worker program. It needed its complete default processing
  history preserved when exposure was set from outside. RawTherapee was chosen (D9).

## Bright profile (tested, not shipped)

Goal: an X5 DNG that looks good on opening, about as bright as the camera's JPEG. Natural is darker than that JPEG
by about 35 levels on the ground and 39 in the sky. **Result: failed its final check, so it is not in the program.**
Its code and study files were deleted; this summary and the recipe are what remains.

- **Small midtone lifts** (curve point 0.52 to 0.55 or 0.58) were far too small.
- **Dark scenes:** no simple brightness measure predicted how much the camera lifts a scene (best correlation about
  0.5). Lifting the deepest tones less in every photo worked better than a limit for dark scenes.
- **Version 1** won an unlabeled outdoor test at preview size (11 of 11, bar 8). At full size it failed: clouds were
  hazier, fine contrast in bright areas 14-26 % lower, the sky leaned to violet.
- **Version 2** kept the ground (+13.5 L*) and recovered cloud contrast (0.92 of Natural, before 0.78) with local
  contrast. A softer curve alone made clouds flatter; local contrast at darkness 0.85 made the ground harsh.
- **Final check** on ten new photos, mostly interiors: clouds, ground and shadows passed. Two rules failed. A soft
  glow of +4 L* appeared next to dark edges (Natural: about 0), probably from the local contrast radius of 100. And
  Bright was picked on only 6 of 10 (needed 8).
- **Lessons:** an outdoor preference does not carry over to interiors. Look for glows at dark edges against windows.
  Review crops are not blind when one version is clearly brighter.

**What it led to:** the picks followed less blue in pale areas more than brightness. Weakening pale blue on Natural
(Lab, strength 0.60) was then picked on 10 of 10 photos and shipped as Reduce blue tint (D28).

**Known color error, also in Natural:** an apple-green wall comes out too yellow (hue about 102-106 degrees) in every
profile, and worse in the camera JPEG (90). White balance on a white card does not explain it, so the camera JPEG is
not a safe reference for yellow-greens.

Recipe `x5-rt-bright-2`, needs a usable embedded profile (X5 only):

```
[Exposure]
Auto=true
Clip=0.02
HistogramMatching=false
CurveMode=FilmLike
Curve=1;0;0;0.10;0.110;0.20;0.262;0.32;0.445;0.45;0.585;0.60;0.705;0.75;0.815;0.88;0.908;1;1;
[HLRecovery]
Enabled=true
Method=Coloropp
[White Balance]
Setting=Camera
[RAW Bayer]
Border=0

[Vibrance]
Enabled=true
Pastels=19
Saturated=3
ProtectSkins=true
AvoidColorShift=true
PastSatTog=false

[Local Contrast]
Enabled=true
Radius=100
Amount=0.5
Darkness=0.5
Lightness=1

[Color Management]
InputProfile=(embedded)
ApplyHueSatMap=true

[HSV Equalizer]
Enabled=true
HCurve=1;0.0;0.5;0.35;0.35;0.44;0.5;0.35;0.35;0.55;0.497;0.35;0.35;0.66;0.497;0.35;0.35;0.77;0.5;0.35;0.35;
SCurve=1;0.0;0.58;0.35;0.35;0.44;0.58;0.35;0.35;0.55;0.72;0.35;0.35;0.66;0.72;0.35;0.35;0.77;0.58;0.35;0.35;
VCurve=0;
```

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
- **Jumps of the shift (2027-01-01):** the shift curve can be read back from a finished reference picture to about 0.1 px. On 27
  X5 photos with a reference, the mean error fell from 0.83 to 0.71 px and positions off by more than 8 px from 1.6 % to 0.8 %
  with `seam-shift-2` (D32). Of 120 INSPs (X5 and ONE X2), 20 had a round trip of more than 0.5° before, 2 after. Seen in
  crops: grills in rooms became straight; a car door trim (152) and the end of a hand-held stick (181) got slightly
  worse, and one grill (155) still bends a little. Scripts: `research/seam-jump-test`.
- **Very near objects (2027-01-01):** `seam-shift-3` (D33) changes 6 of 120 INSPs and none of 27 X5 DNGs with a camera JPEG. Similarity to
  the maker's export within 3° of the seam: photo 152 0.353 to 0.480, photo 159 0.947 before and after. The agreement of the two lenses
  is a misleading measure here: it called matches between the two halves of the housing an improvement. Above 4° more false
  matches appear. The maker's export tears the grill about as much in photos 154 and 155 (seen in flat exports, not measured).
- The maker's software uses dense optical flow from coarse to fine on the unrolled seam, judging by its module names.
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
- Never keep study data in a build folder (`target/`): cleaning deletes it. The Bright study did.
