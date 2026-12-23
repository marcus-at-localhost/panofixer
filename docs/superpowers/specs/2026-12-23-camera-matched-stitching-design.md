# Camera-matched stitching and the Stitching panel

**Goal:** the best stitch for the X5, close to the picture the camera makes itself, and a panel to
change the stitching of the open photo without opening it again. Approved on 2026-12-23.

## Approaches

| Approach | Trade-off |
| --- | --- |
| **Lens calibration from the photo + one shift per angle (chosen)** | Matches the camera's picture to 0.1–0.8 px away from the seam and scored .87–.94 at the seam on six photos (Classic with alignment: .47–.66) |
| Calibration alone | Doubles near objects (.25–.71 at the seam) |
| Tune Classic further | Its lens model is off by 0.5–4 px in the picture itself; no alignment can hide that |

## Design

- **Camera-matched** (`x5-factory-1`), the new default for the X5: the lens values the camera stores
  in each photo, with the standard unified lens formula. Falls back to Classic when a photo lacks them.
- **Its alignment** (`seam-shift-1`), on by default: for each angle around the seam, one shift across
  it, half per lens, fading out over 15°. The shift comes from the best smooth path through a table
  of similarities. Without a clear match it stays near its neighbors.
- **Classic** stays selectable. **Shared** is no longer offered for the X5; it only opens X5 photos that
  have neither other record. The ONE X2 keeps Shared with `seam-flow-2`, off by default (D12).
- Saved settings use new names, so everybody starts with the new default once.
- **Stitching panel** in the icon strip: method (X5), Align seams, and hold to compare with the
  stitching before. (Lens seams stay in the footer and the facts in File info: nothing is shown twice.) A change applies to the open photo at once;
  edits and view stay. The Stitching section leaves Settings.
- **No second RAW development:** the developed lens image (about 425 MB for the X5) stays in the
  photo's work folder on disk while the photo is open, not in memory. INSP photos are decoded again.
- Command line: `--stitch camera|classic`, `--alignment standard|flow` (default: the method's own).

**Not in this change:** the ONE X2 lens model, exposure matching between the lenses, video.

## Checks

Similarity at the seam to the camera's own JPEG on the six photos; unit tests for the record, the
projection and the shift; a self-test step for changing the stitching of an open photo.
