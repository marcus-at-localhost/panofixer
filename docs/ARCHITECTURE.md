# Architecture

Pano360 is one Rust crate (`pano360`, `Cargo.toml` at the app root) that builds a single Windows
desktop executable. There is no workspace and no web stack: the UI is eframe/egui (`glow` renderer,
`persistence`, `clipboard`), icons are egui-phosphor glyphs, and the header globe is drawn in code.

This file maps the source. Numbers behind behavior live in [MECHANICS.md](MECHANICS.md) and
`../mechanics.json`; rationale lives in [DECISIONS.md](DECISIONS.md).

## Entry points and process modes

`src/main.rs` decides what the process does from its command line before opening a window:

| Arguments | Mode |
| --- | --- |
| Files (JPEG, DNG, INSP) | Normal window; files load in order. This is also how Windows "Open With" and drag-many-files arrive. |
| none | Normal window, empty state. |
| `--screenshot <file.png>` | Automated run: load the given file (or a generated demo panorama), draw about 120 frames, save the window as PNG, exit. Window opens inactive and, on Windows, `AlwaysOnBottom`. |
| `--self-test <file.json>` | Automated run: same hidden window behavior, scripted keys and mouse drags drive the real app state, saves verification reports and output files to `%TEMP%\pano360-auto-out`, exits. Scripts live in `src/app.rs` (`auto_*`), the event plumbing in `src/auto.rs`. |
| `--develop <photo.dng> <out.jpg> [options]` | Headless RAW development + stitching; refuses to overwrite (`create_new`) and writes `<out.jpg>.json` report. |
| `--stitch <photo.insp> <out.jpg> [options]` / `--stitch <file-or-folder> <report.json> --check` | Headless INSP stitching, or a folder/file check that never writes photos. |
| `--raw-engine status \| install \| use <rawtherapee-cli.exe> \| rollback \| off \| clean` | Manage the optional RawTherapee engine from the command line; prints a JSON report. |

Normal startup builds an `egui::ViewportBuilder` (1280 × 760, minimum 960 × 600, app id `pano360`,
embedded icon) and runs `app::App::new`. Window persistence is disabled in automated runs so checks
never change the person's settings.

## Runtime structure

`src/app.rs` and its child modules in `src/app/` hold everything the window needs:

- **`App`**: open document (`Doc`), view state (yaw, pitch, zoom, lens, distortion, rotation, flat
  view, frame aspect), edits (Turn, Tilt, Roll, `Grade`, Balanced amount, LUT), settings, the open
  panel, toasts, Street View state, undo/redo history and the current background job.
- **`Doc`**: original JPEG bytes and parsed segments, decoded RGB pixels and size, original `GPano`
  findings, optional RAW/INSP origin (`RawDoc` with profile, geometry, seam alignment result, previous
  development).
- **`Job`**: loads, saves and flat exports run on worker threads and report through `mpsc` channels;
  RAW development, INSP stitching and Street View work have their own background tasks and polling in
  `App::update`. The UI thread only polls, renders and applies results.
- **`Settings` + `Sections`**: persisted through eframe storage under the `pano360` app id (window size,
  backup toggle, quality mode/quality/color detail, guides, last folder, open panel and sections,
  frame, export quality/folder, X5 stitch method, seam alignment per kind of geometry).
- **Rendering**: `render.rs` projects the equirectangular source into the current lens/frame; the
  view re-renders into an egui texture when the `RenderKey` (mode, size, view, edits, grade, document)
  changes, using a lower-resolution quick preview while moving or dragging.

## Source map

| File | Responsibility |
| --- | --- |
| `src/main.rs` | Argument parsing, CLI modes (`--develop`, `--stitch`, `--raw-engine`), window setup, exclusive output creation (`create_new`). |
| `src/app.rs` | `App` state, `ui`, input and shortcuts, the viewer with guides and overlays, save/export orchestration, undo/redo history, self-test scripts. |
| `src/app/shell.rs` | The frame around the picture: icon strip and its dots, panel host, top bar, save menu, footer, shortcuts list. `PanelId` lists the panels. |
| `src/app/view_ui.rs`, `stitch_ui.rs`, `level_ui.rs`, `color_ui.rs`, `meta_ui.rs`, `info_ui.rs` | One panel each: View, Stitching (with its self-test phases), Recenter & level, Color (with the RAW section and the look files), 360° metadata with the starting view, File info. |
| `src/app/street_ui.rs` | Street View panel, its checks, the account and publish windows, background polling. |
| `src/app/open_in_ui.rs` | Open in another app: menu, dialogs, Settings list, reload, the section with lost metadata, self-test phases 70 to 75. |
| `src/app/export_ui.rs` | Export window. |
| `src/widgets.rs` | Every control, window, message and status line of the interface, with names for screen readers. A test keeps hand-made styling out of the panels. |
| `src/app/retouch_ui.rs` | Retouch panel, brush input and marks overlay in the 360° view, background fixes and rebuilds, retouch self-test phases. |
| `src/retouch.rs` | Retouch engine: brush stamps on the sphere, rectilinear work picture, content-aware fill (multi-scale patch matching + voting), AI fill (crop-wide pass plus native-resolution detail tiles for large holes), clone, blending fixes into the equirectangular pixels, marks map. |
| `src/aimodel.rs` | Optional Retouch AI fill: `Model::Lama` (208 MB) and `Model::Small` (MI-GAN, 30 MB) ONNX models with fixed 512 × 512 input, pinned download URLs, SHA-256 checks, pure-Rust tract inference (one prepared plan per model shared by concurrent fills). |
| `src/app/raw_ui.rs` | Opening RAW and INSP photos with progress, engine setup and settings windows, profile switching and comparison. |
| `src/auto.rs` | Event queue, frame counting, screenshot capture and report writing for `--screenshot` and `--self-test`. |
| `src/render.rs` | Direction/camera math, equirectangular sampling with image pyramid, perspective lens rendering, full-sphere re-projection (Turn column shift; Tilt/Roll sphere re-projection). |
| `src/jpeg.rs` | JPEG header segment parser/writer up to SOS; entropy data stays opaque. XMP get/set with padding trim, `with_new_image_data`, `copy_exif_and_icc_from`. |
| `src/gpano.rs` | GPano XMP read (`Found`), repair/suggestion, validation problems, XMP serialization (`write`) touching only GPano properties. |
| `src/quality.rs` | Reads the original's quantization tables, sampling and progressive layout, estimates original quality on the 1–100 scale, re-encodes with those tables ("Same as original") or custom quality (50–100, 4:2:0/4:4:4, optimized Huffman). |
| `src/exif.rs` | Read-only EXIF/XMP facts for Street View checks: GPS, altitude, compass direction, capture time. |
| `src/grade.rs` | Non-destructive color grade model (`Grade`), presets, `Prepared` lookup tables, pixel application order, calibration constants. |
| `src/lut.rs` | `.cube` LUT reader (1D, 3D, shaper+cube), tetrahedral application, 33³ `.cube` export of the whole grade. |
| `src/balanced.rs` | Camera-specific Balanced tables for developed RAW panoramas and eligibility rules (camera, profile, engine version). |
| `src/bluetint.rs` | Reduce blue tint for developed X5 panoramas: color range, starting amount and eligibility rules. |
| `src/x5.rs` | Insta360 ONE X2 / X5 support: identify files, parse DNG and INSP containers, lens calibration, geometry registry (`assets/raw/geometry/*.json`), preview/full stitching, output JPEG assembly, `--develop` / `--stitch` checks. |
| `src/seam.rs` | Seam alignment: one shift per angle for the camera-matched geometries (`seam-shift-2`), sparse optical flow for the others (`seam-flow-2`) with patch matching, consensus, smoothing and local safeguard. |
| `src/rawjob.rs` | Off-UI RAW jobs: DNG read, stitching an open photo again from its kept lens image (`restitch`), quick preview, RawTherapee run, stitch, 16-bit output, INSP decode/stitch, profile definitions (`PROFILES`). |
| `src/rawengine.rs` | Optional RawTherapee engine: approved version list (`assets/raw/engines.json`), download, SHA-256 check, extraction, portable/installed discovery, state file, Job Object cleanup. |
| `src/streetview.rs` | Street View Publish API: OAuth 2.0 for desktop apps with PKCE and a loopback redirect listener, token storage in `%APPDATA%\Pano360`, upload request and response parsing. |
| `src/otherapps.rs` | Other programs: their list (`OtherApp`), starting one with the photo, and `Watch`, which reports when a file has a new, complete state. |
| `src/metaloss.rs` | Metadata before and after another app (`Before`): what is lost, and restoring it with the image data untouched. |
| `src/svmark.rs` | Writes/reads Pano360's Street View marker (`Pano360SV:*` XMP namespace) into the photo losslessly; history fallback file. |
| `src/clip.rs` | Right-click clipboard menus for text and number fields (Cut/Copy/Paste/Select all, Copy/Paste value). |
| `src/theme.rs` | Colors, fonts and sizes as named constants, egui style. |
| `src/demo.rs` | Synthetic demo panorama used when automated runs get no file. |
| `src/meadow.rs` | Draws the demo picture (meadow, hills, tripod); also used by the `make_test_pano` example. |
| `build.rs` | Embeds `assets/pano360.ico` into the executable as a COFF `.rsrc` object (GNU toolchain). |
| `examples/` | `make_test_pano` (synthetic panorama), `make_icon` (feature `icon-tool`), `grade_pairs` / `grade_eval` (calibration evaluation). |
| `assets/` | App icon, RAW profiles (`x5-*.pp3`), approved engines list, stitch geometry JSON, Balanced `.cube` tables. |

## Data flows

**Open.** JPEG files go through `app::load` → `Jpeg::parse` (segments + decode) → `GPano::read` and
`doc_from_...`/`make_doc`. DNG files go to `rawjob` (identify → quick preview → engine check →
RawTherapee → stitch) and INSP files to `rawjob::run_insp` (parse → decode → optional seam alignment
→ stitch). Developed and stitched results open as JPEG-like documents whose save path writes a new
file and never touches the DNG/INSP.

**Save.** `App::start_save` snapshots a `SaveTask` and hands it to `save` on a worker thread. The
decision is binary:

- No pixel edit (`has_pixel_edit` false; includes Turn/Tilt/Roll = 0 and an inactive/zero grade):
  compute the repaired GPano XMP, `Jpeg::set_xmp`, keep every other segment and the entropy data byte
  for byte. The footer calls this `Unsaved: metadata only, lossless`.
- Pixel edit present (Turn/Tilt/Roll, active grade or retouch fixes): `render::reproject_full` for geometric edits,
  grade applied on the original pixel grid, then `quality::encode` with either the original's
  compression parameters or the custom quality. `Jpeg::with_new_image_data` swaps in the new image
  while keeping metadata segments. The footer says `Unsaved: re-encodes JPEG`; the
  menu beside Save holds the quality controls.

Both paths write `<name>.pano360-tmp` next to the target and replace it on success; with "keep
backup" (default) the first overwrite creates `name.jpg.bak`, never replacing an existing backup.
After saving, the saved file is reopened and history restarts.

**Turn / Tilt / Roll.** `effective_turn` snaps Turn to a whole pixel column for wrap-around shifts;
`edit_matrix` builds the rotation used by the sphere re-projection. If `PoseHeadingDegrees` exists it
is updated after a turn so compass heading stays consistent. Partial panoramas can be turned when
they cover 360° horizontally; Tilt/Roll require a full 360 × 180° sphere.

**Retouch.** `App::retouch` (a `retouch::Stack` of `Patch`es) is part of the edit snapshot and undo
history. `Doc::base` keeps the decoded pixels; `Doc::pano` is `base` with the fixes in `Doc::applied`.
A new fix runs `retouch::make_patch` on the current `Doc::pano` in the background and blends it in;
after undo/redo `App::retouch_sync` rebuilds from `base`. Fixes made on another development or stitching are made again there and in
`switch_worker` (`retouch::renew`). Saving, exporting and fixes wait until
`applied` matches the history. Saves then use `Doc::pano` as the source pixels (before Turn/Tilt/Roll
and the grade). The Retouch panel exposes Move, Brush, Eraser, and Clone; while a paint tool is active,
Space+drag or right/middle-drag moves the view, and the tool returns to Move after a repair or Mark
tripod. Remove runs Texture (built in), LaMa AI or Small AI (`aimodel`: optional 208 MB / 30 MB ONNX models
downloaded from pinned URLs, SHA-256 verified, run through tract); all produce `Patch`es on the same
selection, so Compare switches between them.
For crop sides over 512 px, AI fill runs a crop-wide pass as a smooth base and native-resolution
512 px tiles in a bounded pool, adding each tile's high-pass detail (result minus Gaussian blur)
into the hole across overlapping tiles. Small AI tile detail is guarded (distance fade and a clamp to
the photo's own local detail strength) because that model invents sharp lines in large holes.

**Color.** `Grade` is part of the edit snapshot and undo history. `effective_grade` inserts the
Balanced table and Reduce blue tint first (RAW only) and the view/export/save paths all use the same prepared tables.
`opened_grade` is what a document starts with and what Reset and Discard return to. `Grade::is_identity` keeps all-zero or bypassed grades on the lossless path.

**Street View.** The Street View panel evaluates `sv_checks` (tags, GPS, heading, date, size, unsaved
changes, sign-in, existing marker). Publishing asks for confirmation, uploads in the background, then
`svmark::write_file` writes the returned photo ID/link/time as a metadata-only XMP change with the
normal backup rule.

**Another app.** `App::open_in` saves first when needed (`Action::OpenIn` runs after the save) and `hand_over` starts the
program once the saved JPEG is open. `App::handed` remembers the metadata of these files for the session. `poll_outside` watches
the open one: a file that differs from `Doc::jpeg` is reloaded, or `reload_dialog` asks when there is unsaved work, and
`save_now` then saves to a new file. `check_handed` fills `App::lost`; `restore_lost` writes the metadata back.

**RAW profile switching.** `App::start_profile_switch` keeps the current panorama visible and
editable, runs a new development of the same DNG, and on completion keeps the previous development
(lossless-compressed via `flate2`, bounded by `raw_ui::PREV_MAX_BYTES`, plus a comparison preview)
so "Switch back" and "Compare" are instant.

## Persistence and file locations

| What | Where |
| --- | --- |
| Window and app settings (eframe storage) | eframe's per-user storage under app id `pano360` |
| RawTherapee engine and state | `PANO360_DATA` if set; else `Pano360-data` next to the exe if that folder exists (portable mode); else `%LOCALAPPDATA%\Pano360` (`rawengine::data_dir`) |
| Optional LaMa Retouch AI model | `<data dir>\models\retouch-lama-512.onnx` (downloaded on request, SHA-256 checked) |
| Optional Small Retouch AI model | `<data dir>\models\retouch-migan-512.onnx` (downloaded on request, SHA-256 checked) |
| Street View OAuth client + token | `%APPDATA%\Pano360\google-account.json` |
| Street View upload history fallback | `%APPDATA%\Pano360\streetview-history.json` |
| Demo panorama for automated runs | `%TEMP%\pano360-auto` |
| Self-test output copies | `%TEMP%\pano360-auto-out` |
| Screenshot of one panel, window or key sequence | `PANO360_SCREENSHOT_SCENE` with `--screenshot`: `Color`, `settings`, `export`, `error`, `keys Tab Tab Enter` … (see `auto_tick`) |
| Automation screenshots/reports | Any path passed on the command line (keep them under `shots/`, which is ignored) |

## Tests

Unit tests live in `#[cfg(test)] mod tests` blocks next to the code they cover (`gpano`, `jpeg`,
`quality`, `render`, `exif`, `grade`, `lut`, `balanced`, `bluetint`, `x5`, `seam`, `rawjob`, `rawengine`,
`streetview`, `svmark`, `theme`, `widgets`, `app` and its panels). They cover GPano repair, JPEG segment round trips, XMP padding,
quality estimation and table reuse, re-projection math, a full open → tag → turn → save cycle, GPS
reading, PKCE, the sign-in redirect and Street View request bodies, camera identification, stitching
and seam safeguards, and CLI overwrite protection. Tests never contact Google or download an engine.
`grade_8k_benchmark` is `#[ignore]`d (run with `cargo test --release grade_8k -- --ignored --nocapture`).

End-to-end verification is the `--self-test` run (move, act, hud plus save/export/grade/Street
View/RAW/INSP/undo steps) and the `--screenshot` run; both drive the real UI code path.
