# Changelog

## Unreleased

## [0.12.2] - 2027-01-01

### Fixed

- **Bent boards at the lens seam:** Floor boards, grills and other evenly spaced lines no longer bulge where the two lenses
  meet in camera-matched X5 and ONE X2 photos. Open the original photo again to use it; saved files do not change.
- **Broken or doubled objects close to the camera:** Window posts, mirrors and other very near things that cross the lens seam,
  for example in a car, are now joined where the camera's own housing does not block the view.

## [0.12.1] - 2026-12-27

### Changed

- **Aspect ratio is back beside the picture:** Choose Free, 1:1, 9:16, 16:9, 4:3, 3:4 or 2.35:1 in the footer, with any
  panel open. Since 0.8.0 it was only in the View panel and in Export, where it was called *Frame*. It is now called *Aspect ratio* everywhere,
  and the list shows every choice with its shape.

## [0.12.0] - 2026-12-27

### Added

- **X5 360° photos (INSP)**: drop an original X5 `.insp` (11904 × 5952) into the window and Pano360 stitches it with the lens
  calibration in the photo, aligns the seams and levels the horizon. It takes a few seconds, needs no RAW engine and keeps
  the camera's own colors. X5 5888 × 2944 photos are still refused.

### Fixed

- **Tilted X5 RAW photos:** Some X5 DNGs, often the first photo after switching the camera on, opened with a tilted horizon.
  They are level now. Open the DNG again to use it; saved files do not change.

## [0.11.0] - 2026-12-26

### Added

- **Edit in another app:** Add your other programs once and open the current panorama in them from the top bar or with
  Ctrl+Shift+E. Unsaved changes, DNG and INSP photos are saved as a JPEG first. When the other program saves, Pano360 reloads
  the photo by itself. It lists 360° tags, location, date and other metadata that got lost, and **Restore** puts them back
  without touching the picture.

## [0.10.1] - 2026-12-25

### Changed

- **Cleaner, sharper X5 RAW photos:** The Natural profile now reduces noise and sharpens X5 DNGs. Colors and tone stay the
  same. Developing takes about 10 to 20 seconds longer. Open a DNG again to use it; saved files do not change.

## [0.10.0] - 2026-12-25

### Added

- **Reduce blue tint for X5 RAW photos:** White walls, paper and shade no longer look slightly blue, while a clear sky keeps
  its color. It is on at 60 % for every X5 DNG you open; the slider is in the RAW section of the Color panel, and 0 % gives
  the same picture as before. Files you saved earlier do not change.

## [0.9.1] - 2026-12-24

### Changed

- **Credits** in Settings and the README now name insta360-stitch by Radosław Gryta, the inspiration for camera-matched
  stitching.

## [0.9.0] - 2026-12-24

### Added

- **Camera-matched stitching for the X5 and the ONE X2, now the default:** It uses the lens calibration the camera stores in each photo
  and aligns the seam for every direction. The result is much closer to the maker's own stitching, at the seam and away
  from it. This applies to DNG and ONE X2 INSP photos.
- **Stitching panel:** Switch between Camera-matched and Classic and turn **Align seams** on or off for the open DNG or
  INSP photo, without opening it again. Edits and view stay, and retouch fixes are made again to fit. Hold the eye icon to see the stitching before.
- **Lens seams (S):** Shows where the two lenses meet in a photo stitched by Pano360, in the 360° and flat views. Two
  dashed lines run beside each seam, so the seam itself stays uncovered. When no seam is in view, an arrow at the
  edge of the picture points to the nearest one. The switch is in the footer next to the horizon guides.

### Changed

- Another RAW profile no longer asks you to undo retouch fixes first: they are made again on the new picture.
- The stitching options moved from Settings to the new panel. Every photo starts with Camera-matched once, whatever
  was chosen before.
- The experimental **Shared** geometry is no longer offered for the X5: in a test photo it bent the picture by about 1°
  away from the seam. The command line takes `--develop … --stitch camera|classic` and `--stitch … --method camera|classic`, and aligns camera-matched seams by default.
- While a DNG is open, its developed lens image (X5 about 425 MB) stays in the temporary work folder.

## [0.8.0] - 2026-12-22

### Changed

- **New layout:** The stacked cards are gone. An icon strip at the right opens one panel at a time (View, Color,
  Recenter & level, Retouch, 360° metadata, Street View, File info), so the picture gets more room. A blue dot marks a
  tool that changed something, a red dot something that is missing.
- **Saving in one place:** Save, undo, redo and Export are in the top bar. The arrow beside Save holds the JPEG
  quality, the backup, **Save as copy…** and **Discard changes**. The footer always says whether saving copies the
  image data unchanged or encodes it again.
- **Less text:** Explanations moved from the screen into tooltips and the README. Panels only mention problems,
  consequences, or a first step that is not obvious.
- **Same controls everywhere:** All sliders look and work alike: drag, click the value to type, double-click to reset.
  Color has one compare button and one reset button.
- **Windows and messages:** All windows share one style and close with Esc. Error messages stay until you click them
  away.
- **Credits** for RawTherapee, the AI models, the font and the icons are in Settings.

### Fixed

- **Keyboard:** Tab reaches every control with a visible focus ring, and the arrow keys no longer turn the picture while
  a slider has the focus.
- **Export** recognizes the open file even when its name is typed in different upper and lower case, so it can no longer
  replace the original by accident.
- **File info** no longer offers an unrelated DNG after an INSP photo was saved.

## [0.7.1] - 2026-12-22

### Changed

- **Window title:** Shows the version number after the app name.

## [0.7.0] - 2026-12-21

### Added

- **Retouch:** Brush and Eraser refine the selection before Remove applies a repair. Before previews the
  original area, and AI and Texture use the same mask and source. Switching results keeps later color
  and leveling edits and uses one undo step. The optional AI fill now uses the LaMa model (208 MB,
  downloaded once on request, runs on this PC) and continues lines, edges, and structures more cleanly
  than the earlier 30 MB model.
- **Retouch Small AI:** A third removal method uses a small 30 MB AI model next to Texture and LaMa
  AI. It is much faster (a few seconds even for large areas) but rougher on busy scenes. Both AI
  models can be installed side by side, and the Result row switches between Texture, LaMa AI, and
  Small AI on the same marks.

### Changed

- **Retouch card:** Move, Brush, Eraser, and Clone are visible tool buttons. The method (Texture or
  LaMa AI), its model status and download, Look down, Mark the nadir, the nadir radius, Clear, and the
  result comparison are no longer hidden in a menu. After a repair or Mark the nadir, the tool returns
  to Move. The card is shorter: explanations moved into tooltips and the README.

### Fixed

- **Retouch:** Pending marks are easy to clear: a **Clear marks** button appears under the tools as
  soon as something is marked, and Delete (or Backspace) clears them too.
- **Retouch navigation:** The view is no longer locked while a paint tool is selected. Pick Move, hold
  Space and drag, or drag with the right mouse button to look around without painting marks. A running
  repair no longer locks the left button either.
- **Retouch AI sharpness:** Large LaMa AI repairs no longer turn into a blurry band. The model still
  fills a crop-wide pass for consistent color and structure, and now also runs native-resolution
  tiles over the marked area: their fine detail (the tile result minus a blurred copy, blended across
  overlaps) restores grass, concrete, and other texture at the panorama's own resolution. Small areas
  work as before; large repairs take longer (about 25–45 s on the development PC) and use the model
  already downloaded.

## [0.6.1] - 2026-12-21

### Documentation

- Documented the X5 RAW sharpness comparison against full-resolution camera JPEGs. Neither
  experimental sharpening setting met the visual acceptance criteria. RAW rendering is unchanged.
- Updated the contributor guide, architecture notes, and stitching validation results.

## [0.6.0] - 2026-12-21

### Added

- **ONE X2 360° photos (INSP)**: drop an original `.insp` into the window (or open it with Open,
  **Open with** or the command line) and Pano360 checks it, stitches it into an editable 6080 × 3040
  panorama within a few seconds and opens it as a new panorama. No RAW engine or setup is needed and
  the photo is never changed: **Save as JPEG…** writes a new file (suggested as `<name>-stitched.jpg`)
  with 360° tags and the photo's capture time, GPS and color profile; the saved JPEG then opens as a
  normal photo. Square ONE X2 photos, X5 photos, other modes and files without the camera's lens
  calibration are refused with the reason. Command line: `--stitch` for testing and unattended use.
- **Improve seams with optical flow** (Settings → Stitching, off by default, experimental): when fine lines, branches
  or hands look doubled or broken where the two lenses meet, Pano360 measures how the two lenses' pictures are offset
  along the whole seam and moves both halfway before stitching. It works for ONE X2 and X5 photos with either
  geometry, needs no RAW engine, and applies to the next photo you open. A local check applies a correction only
  where it clearly improves the seam; the File card shows the result and the share of the seam it covers. The quick
  preview keeps the base geometry. Command line: `--alignment standard|flow` with the result, reason, coverage and
  time in the report.
- Settings has a **Stitching** section that is available without a RAW engine: the X5 geometry and the seam
  alignment.
- **Balanced color rendering for developed DNGs**: a new **RAW development** card (visible even with Color folded)
  offers *Color rendering: Original / Balanced* for Natural developments. Balanced applies a measured hue correction for
  the camera (separate tables for the X5 and the ONE X2, `balanced-x5-v1` and `balanced-x2-v1`) instantly at the
  current framing. It starts at 50 %, keeps your last amount, has a one-click 100 %, **Hold to compare** (bypasses only
  Balanced) and full undo/redo. Grays never change. Original is pixel-identical to before. Saves, flat exports and
  **Save as .cube…** include it exactly once, and EXIF Software records the table and amount.
- **Change RAW profile** in the same card: **Natural** (default), **Embedded** (the DNG's own color profile, X5 files
  whose embedded profile checks out), **Soft** and **Vivid** (X5). The open photo is developed again with an explicit
  click. The current panorama stays visible and editable while it runs, with progress and Cancel. Framing, edits,
  look and history are kept. The previous development is kept losslessly, so **Switch back** is instant and
  **Compare** shows both at the same framing with Balanced off on both sides. The suggested file name follows the
  profile (`<name>-Embedded.jpg`, `<name>-Natural-Balanced.jpg`).
- Loading a copy of the camera's Balanced table as a look (even renamed) turns Balanced on at 100 % instead of
  applying it twice.
- After saving a developed panorama, the File card says which DNG to open again to change its profile or Balanced.
- Command line: `--develop … --profile natural|embedded|soft|vivid --balanced 0..100`, with clear errors for
  unsupported combinations and the table, amount and profile in the report.

### Changed

- The color preset row is now labeled **Adjustments** (Neutral, Woodland backlight). Neutral resets only the
  adjustments and keeps Balanced and the look. **Discard all** returns to the photo as opened (Original, no
  adjustments).

### Fixed

- Command-line development, stitching and inspection refuse to overwrite existing photos or reports.
  Empty folders, scan failures and report write failures now return an error.
- Page Up and Page Down now browse other INSP or DNG files when you open one.
  JPEG browsing stays within JPEGs. Opening several files together keeps that selection.
- Optical flow rechecks neighboring corrections after a rejection and falls back to standard stitching
  if the overall sampled agreement between the lenses fails to improve.

- The last British spellings in the interface, messages and documentation (for example "leveled", "grayscale",
  "canceled") now use American English.

## [0.5.0] - 2026-12-21

### Added

- **Insta360 ONE X2 and X5 RAW (DNG) photos**: drop an original `.dng` and Pano360 develops it with RawTherapee's Natural look, stitches both lenses into a full panorama (ONE X2 6080 × 3040, X5 11904 × 5952, X5 leveled automatically) and opens it in the editor. A quick preview shows within a second, the full image after about 5 seconds (ONE X2) or 15–25 seconds (X5), with progress and Cancel. **Save as JPEG…** writes `<name>-Natural.jpg` (quality 95, 360° tags, date and GPS); the DNG is never changed.
- Unsupported DNGs (other cameras, ONE X2 3040 × 3040, X5 5888 × 2944) are refused immediately with the detected model and size, before any download is offered.
- **Settings → X5 stitching**: the tested *Classic* geometry stays the default; the experimental *Shared model* uses the lens calibration stored in each photo (tighter seams in four of five test scenes, worse in one). ONE X2 photos always use the shared model.
- RawTherapee is optional and not included: the first DNG offers a one-click download of the tested version (official release, SHA-256 checked, no admin rights) or uses an existing installation. **Settings** (gear icon) shows the engine and offers update, switch back, stop using and clean-up. Nothing is uploaded; work files are removed even after a crash.

### Fixed

- British spellings ("colour", "recognise") in the interface are now American English.

## [0.4.0] - 2026-12-19

### Added

- **Look (LUT)** in the Color section: load a `.cube` 3D LUT (from video and photo editors) as a look with an Amount slider and a bypass switch, and save the whole grade as a 33³ `.cube` for other apps. 1D shapers, `DOMAIN_MIN`/`DOMAIN_MAX` and input ranges are read; values are treated as sRGB.
- The View section names the current look (Dewarp, Wide, Fisheye, Tiny planet, Rabbit hole, Crystal ball) and says what it is good for. Lens buttons show their exact values on hover.
- Tiny planet tips right where you need them: turn the planet so the subject is on top, use distortion to size it, level the horizon first. One click switches to a square 1:1 frame or flips between tiny planet and rabbit hole (looking up).
- **Color** section: non-destructive colour grading with presets, a one-slider **Enhance** (shadow lift, highlight roll-off, vibrance) and **Adjust** sliders (Exposure, Highlights, Shadows, Contrast, Brightness, Black point, Saturation, Vibrance, Temperature, Tint). Each group can be bypassed or reset; "Hold to compare" shows the original. The grade appears in the 360° and flat views, flat exports and saves, is part of undo/redo, and also works on partial panoramas. A "Woodland backlight" preset is included. Enhance, Black point, Brightness, Vibrance and Temperature are calibrated against reference exports of one backlit woodland scene (combined-preset error 5.2 levels RMS instead of 11.2); other scenes are untested.

### Fixed

- Outside the sphere (crystal ball, distortion above 1) and outside partial panoramas is now black instead of dark grey in the view and in exports.

## [0.3.1] - 2026-12-19

### Fixed

- **Tiny planet** now has the classic look: field of view 150° and distortion 0.95 give a small planet with the sky wrapped around it, instead of a planet that filled the whole frame. Zooming in grows the planet without flattening it, zooming out shrinks it.
- Wide lenses are sharp everywhere: each pixel picks its own detail level, so the stretched sky at the edges is no longer blurry and the squeezed ground in the middle no longer flickers.

## [0.3.0] - 2026-12-19

### Added

- Maintainers can double-click publish.cmd to review and publish a Windows release with Git and Rust. No local GitHub CLI login is required.
- **Undo and redo** with Ctrl+Z and Ctrl+Y (also Ctrl+Shift+Z and two arrow buttons in the save section). Each slider drag or typed value is one step; up to 100 steps per photo. "Undo all" is now "Discard all" and can itself be undone.
- Right-click menus on input fields: **Cut / Copy / Paste / Select all** for text, **Copy value / Paste value** for numbers.

### Fixed

- Copy and paste in input fields now use the Windows clipboard. Before, Ctrl+C / Ctrl+V only worked inside Pano360, so a Client ID or file name copied from the browser could not be pasted.

## [0.2.0] - 2026-12-19

Publish geotagged panoramas to Google Street View. Download **pano360.exe** and run it directly; the executable is unsigned.
Publishing needs a one-time setup with your own free Google Cloud project, which the app walks you through.

### Added

- **Publish to Google Street View** from the new Street View section: it reads the photo's GPS position, compass heading and capture date, shows what is missing, and uploads after a confirmation. Sign-in happens in your browser with your own Google Cloud project; the one-time setup is explained step by step in the app.
- After publishing, the **Street View photo ID** and Google Maps link are saved into the photo's own metadata (XMP, image data untouched). Pano360 then shows "On Street View" with the link for that photo – even after renaming or moving it – and warns before publishing it a second time.

### Changed

- Updated the opening tips to explain drag and drop and the Windows **Open with** menu.

## [0.1.0] - 2026-12-19

First public release of Pano360 for Windows x64. Download **pano360.exe** and run it directly.
The executable is unsigned. Use **Save as copy** to keep your original JPEG.

### Added

- Explore 360° JPEGs in an interactive viewer or inspect the flat image with a horizon grid.
- Repair missing GPano tags and set the opening view without recompressing the photo.
- Recenter a panorama or straighten its horizon with Turn, Tilt and Roll. These edits re-encode the JPEG using the original compression settings or a custom quality.
- Export a flat JPEG with Dewarp, Wide, Fisheye or Tiny planet framing.
- Open multiple JPEGs together and step through it with Page Up and Page Down.

### Known limitations

- Tilt and Roll require a full 360° × 180° panorama. The embedded EXIF thumbnail can still show the previous framing after these edits.
