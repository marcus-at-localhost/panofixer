# ONE X2 and X5 360° photos (INSP) support

Pano360 opens the 360° photo files of the Insta360 ONE X2 and X5 (`.insp`) directly: it checks the file,
decodes the two fisheye images it contains and stitches them into an editable panorama. No RAW
engine, conversion, companion file or setup is needed, and the photo is never changed.

## Supported files

| Accepted | Refused (with the reason) |
| --- | --- |
| Model `Insta360 ONE X2` with a 6080 × 3040 stored frame or `Insta360 X5` with 11904 × 5952, EXIF orientation 1, three JPEG color components, a valid lens calibration after the image data | another camera or photo mode (the message names the model and size), ONE X2 3040 × 3040 and X5 5888 × 2944 photos, photos stored with another orientation, a 2:1 JPEG without the camera's calibration (it opens as an ordinary panorama JPEG only with a `.jpg` name), missing or conflicting calibration, truncated image data |

The extension is not case-sensitive (`.INSP` works). Recognition never relies on the name or the
2:1 ratio alone: a JPEG with the camera's model and size but without its calibration record is not
a photo to stitch. Videos (`.insv`) are not photos.

## What the person sees

Drop the photo, use Open, **Open with** or pass it on the command line. A progress bar shows
*Reading*, *Decoding*, *Stitching the two lenses* and *Preparing the panorama*; **Cancel** stops
and leaves nothing behind. The result opens as a new panorama, as a developed RAW file does:

- File info says it is one of the camera's 360° photos and names the stitch geometry and the seam
  alignment actually used. The photo is never changed.
- Everything for a JPEG panorama works: looking around, lenses and frames, flat exports, color
  grading and looks, Recenter & level, the starting view, 360° metadata and Street View checks.
- **Save** (Ctrl+S) writes a new file, suggested as `<name>-stitched.jpg`, next to the
  photo. Writing into the photo itself is refused. The saved JPEG has 360° tags for its size,
  EXIF with the camera, the capture time and GPS of the photo, orientation 1 and the photo's own
  color profile when it carries one; the fisheye preview, the calibration records and the
  proprietary trailer are not copied. EXIF Software records `Pano360 <version> · photo stitched ·
  stitch <geometry>`, plus the seam alignment algorithm when one was used.
- After saving, the saved JPEG opens as an ordinary photo. Metadata-only saves from then on keep
  the image data byte for byte, like for any panorama JPEG.

X5 photos are leveled from the camera's gravity record at the time of the capture; ONE X2 photos stay as shot.

RAW-only controls are not shown for these panoramas: the RAW section in Color (profiles, Reduce blue tint and
Balanced), the engine setup and the link back to the DNG. **Align seams**
(Stitching panel) applies to photos as well; it runs on the decoded image before stitching.

## How it works

`x5::Insp::parse` reads the whole file without decoding the image: JPEG segments (EXIF APP1,
frame size and component count, color profile segments), the end of the image data (the first
EOI marker after the start of scan; it cannot occur inside the coded data) and the records that
follow it (all of them: the X5 writes a preview of about 4.9 MB behind its calibration). The layout comes from `x5::identify` with the format
`Insp`; for the ONE X2 the calibration is the same compact record the DNG carries, read in the photo's own canvas
(6080 × 3040, the second lens center in the right half) through the shared `dual-x2-1` projection (Classic). The default,
`x2-factory-1`, reads the camera's full record, which only the INSP carries (see docs/RAW.md, "Inputs, layouts and camera optics"). The X5 uses the same records as
its DNG, `x5-factory-1` (default) or `x5-72mp-1` (Classic). `x5::Insp::decode` then decodes the image
data to RGB and checks the decoded size against the layout.

**X5 lens images:** the frame has the size of the DNG's, but the lens images do not. The camera cuts 288 pixels from each
side of a lens's 5952-pixel sensor image, which leaves the calibration's 5376-pixel square, and enlarges it to 5952
(× 1.107). `Layout::lens_crop` holds the cut; both geometries convert their points with it. Read like the DNG, the photo
still opens and looks plausible when small, but parts of the scene are missing at the seam. With it, two photos matched the
panoramas from their DNGs to about 0.1 px (0.003°) in the median over both lenses. The shared model is not offered because it was fitted on
the DNG's frame.

`rawjob::run_insp` runs on the same background worker as a RAW development with the same messages:
read and check, decode, optional seam alignment, stitch with the shared sampler, output with
`output_jpeg`. The document is a stitched source like a developed panorama; only DNG sources can
be developed again.

## Limits

- Only the ONE X2 6080 × 3040 and the X5 11904 × 5952 360° photo. Square ONE X2 photos, X5 5888 × 2944 photos and other modes are
  refused until they are validated on real files (a layout needs the record format, canvas, lens
  arrangement and horizon policy of that mode).
- The horizon of ONE X2 photos is as shot (they have no leveling data Pano360 reads); level it with
  Recenter & level.
- Colors are the camera's own JPEG colors; there is no RAW development.
- Opening several photos at once is not batch processing: each opens in the window in turn.

## Command line (for maintainers and tests)

```
pano360.exe --stitch photo.insp out.jpg [--alignment standard|flow] [--width N]
pano360.exe --stitch photo.insp report.json --check
pano360.exe --stitch folder report.json --check
```

`--stitch` runs the same check and job as the window without opening it and writes `out.jpg.json`
with the timings, the alignment result, the EXIF kept and the EXIF Software text, or the error.
`--check` only checks one photo, or every `.insp` file in a folder, and writes a list with the
accepted count and the refusal reasons.

## Tests

`cargo test` covers the check (camera, size, orientation, missing and conflicting calibration,
truncated data, the DNG's record never validating for the photo's layout, the X5 calibration in front of the large preview and
its lens images against the DNG's), a complete stitch of an
encoded test photo (6080 × 3040 output, lens placement, 360° tags, EXIF with camera, time and GPS,
no calibration record in the output, the photo unchanged) and, with a reduced width, the timings.
The window's self-test opens a generated test photo, saves it and checks the saved file and that
the saved JPEG reopens as a normal photo.

## Adding an input format to an existing camera

1. Describe the stored frame in a new `x5::Layout` (key, format, Model, size, arrangement, record
   canvas, storage offsets, horizon policy, geometries, capabilities) and reuse the camera's
   `Optics`.
2. Write a reader that validates the container and returns the calibration records and a
   `x5::Decoded` (see `Insp::parse` and `Insp::decode`).
3. Route the file extension through `is_supported`, `start_load`, the Open dialog and the save
   guard; give the document its provenance and a save name.
4. Verify identification and refusals, record parsing with conflicting copies, a render that
   matches an equivalent layout of the same camera, and real files against a paired file of a
   known layout before adding the layout to `x5::LAYOUTS`.
