# Pano360 – values that shape how it feels

Pano360 is a panorama viewer/fixer, not a game, so "mechanics" here means the numbers behind looking around,
editing and saving. There is no external original to measure: every value comes from this app's own code
(the existing implementation this version continues). `../mechanics.json` (app root, read by Craft Anything) holds the same values.

## Looking around (360° view)

| Value | Number | Source |
| --- | --- | --- |
| Starting / reset field of view | 90° horizontal | `App::reset_view` in src/app.rs |
| Zoom range | 10°–120°, then up to distortion 1.5 (slider up to 170°) | `App::zoom` |
| Mouse wheel zoom | fov × e^(−0.0015 × scroll points) | `App::viewer` |
| Double-click zoom | toggles 50° ↔ 90°; with distortion it returns to Dewarp | `App::viewer` |
| Drag sensitivity | fov ÷ view width (degrees per point) – the image sticks to the cursor | `App::viewer` |
| Drag inertia | velocity × e^(−6·t), stops below 2°/s | `App::viewer` |
| Arrow key turn speed | 0.9 × fov per second | `App::handle_global_input` |
| `+` / `-` zoom speed | 1.2 × fov per second | `App::handle_global_input` |
| Tilt limit | ±89.9° | `App::viewer` |
| Quick preview while moving | half resolution, nearest pixel, for 0.18 s after the last movement | `App::viewer` |
| Image pyramid | halves until ≤ 1024 px wide; next level when one screen pixel covers > 1.6 image pixels | `Pano::new`, `Pano::level_for` in src/render.rs |
| Flat view | click/drag aims the 360° view, double-click opens it there | `App::viewer` |

## Lens, frame and export

| Value | Number | Source |
| --- | --- | --- |
| Lens model | camera `distance` behind the sphere center: image radius = sin θ / (distance + cos θ) | `render::camera_ray`, `render::project_dir` |
| Field of view range | 10°–170° (camera's own horizontal angle) | `FOV_MIN`, `FOV_MAX` in src/app.rs |
| Distortion range | 0–1.5 | `DIST_MAX` |
| Dewarp preset (key 1) | 90°, distortion 0 | `LENSES` |
| Wide preset (key 2) | 110°, distortion 0.4 | `LENSES` (estimated look) |
| Fisheye preset (key 3) | 130°, distortion 0.8 | `LENSES` (estimated look) |
| Tiny planet preset (key 4) | 150°, distortion 0.95, tilt −89.9° (planet radius ≈ 0.28 of the half width) | `LENSES` (values from a reference screenshot) |
| Zoom out | field of view up to 120°, then distortion +1.2 per e-fold of zoom | `App::zoom` |
| Zoom in | distortion above 1 back to 1, then a field of view above 120° back to 120° (planet grows), then distortion, then field of view | `App::zoom` |
| Reference comparison | 150°/0.95 → planet horizon at 0.282 of the half width (screenshot ≈0.29); 150°/1.04 → ball outline at 0.937 (screenshot 0.938) | `render::planet_horizon_ratio`, `render::ball_outline_ratio`, test `lens_model_matches_reference_proportions` |
| Outside the sphere | black | `render::BACKGROUND` |
| Detail level | per pixel from the angle between neighboring rays, two pyramid levels blended | `Pano::render_perspective` |
| Drag speed with distortion | fov ÷ frame width × (1 + distortion) | `App::viewer` |
| Aspect ratios | Free, 1:1, 9:16, 16:9, 4:3, 3:4, 2.35:1 | `Aspect` |
| Export resolution | 16–8000 px per side; HD = short side 1080, 4K = short side 2160 | `App::export_dialog` |
| Export "Sharpest" | width = panorama width × 2·tan(fov/2) × (1 + distortion) / 2π | `App::open_export_dialog` |
| Export JPEG quality | default 92, 50–100, 4:4:4 | `Settings::default` |
| Exported metadata | EXIF + ICC profile copied, no XMP / 360° tags | `Jpeg::copy_exif_and_icc_from` |
| Starting view field of view written | clamped to 10°–150°, lens distortion not stored | `App::use_current_view` |

## Editing

| Value | Number | Source |
| --- | --- | --- |
| Turn (yaw) range | ±180°, step 0.1° | `App::level_panel` |
| Tilt (pitch) / Roll range | ±45°, step 0.1° | `App::level_panel` |
| Turn-only saves | whole pixel columns, wrap-around, no resampling; angle snapped to a whole column | `render::reproject_full`, `App::effective_turn` |
| Tilt / roll saves | full sphere re-projection, bilinear | `render::reproject_full` |
| "Center on current view" | sets Turn to the looked-at longitude, rounded to 0.1° | `App::level_panel` |
| Compass heading after a turn | PoseHeadingDegrees + turn (or InitialViewHeading − turn if there is no pose) | `App::start_save` |
| Starting view written | heading and tilt as whole degrees, zoom rounded to 0.1° | `GPano::attributes` in src/gpano.rs |

## Color grade

| Value | Number | Source |
| --- | --- | --- |
| Slider ranges | Adjust −100…100, Enhance 0…100, step 1 | `grade::ADJUST_FIELDS`, `App::color_panel` |
| Exposure scale | ±100 = ±2 stops (linear light) | `grade::Prepared::new` |
| Enhance | curve on the brightest channel + saturation × 1.172 about it at strength 43, linear in strength | `grade::ENH_CURVE`, `ENH_SAT` (fitted to one reference scene) |
| Black point | luma-additive −0.1237 × slider × (1−L)²; −41 lifts black by 12.9 levels | `grade::BP_LIFT` (fitted, − side) |
| Brightness | per channel c + 1.095·b·c^1.764·(1−c) | `grade::BR_GAIN`, `BR_POW` (fitted) |
| Temperature | linear-light R × 2^(0.151·t), B × 2^(−0.219·t) | `grade::TEMP_R`, `TEMP_B` (fitted) |
| Vibrance | chroma × (1 + 1.406·v·(1−s)^6.27) | `grade::VIB_GAIN`, `VIB_POW` (fitted) |
| Reference match (RMS, 8-bit) | Black point 1.24, Enhance 4.77, Adjust 2.47, combined preset 5.18 (was 2.21 / 8.49 / 4.54 / 11.15) | `examples/grade_eval.rs` |
| Balanced (RAW only) | camera table blended by Amount before Enhance; grays exact | `grade::Prepared::apply_rgb`, docs/GRADING.md |
| Reduce blue tint (X5 RAW only) | after Balanced: Lab chroma × (1 − amount·w), w = smoothstep hue 205→240° and 300→325°, chroma 14→40; lightness kept | `bluetint::reduce`, docs/GRADING.md |
| Look (LUT) | `.cube` 3D up to 129³, 1D up to 65 536, tetrahedral, applied last, Amount 0…100 | `lut::Lut`, `grade::Prepared::apply_rgb` |
| LUT export | 33³ `.cube` of the whole grade; round trip mean 0.02, max 7 levels | `lut::EXPORT_SIZE`, self-test "color lut" |
| Identity | all active groups zero or bypassed → lossless save path | `Grade::is_identity` |
| 8K speed | 8192 × 4096 graded in 0.52–0.57 s with the Woodland preset (measured, release, all cores) | test `grade_8k_benchmark` |

Full description: docs/GRADING.md.

## RAW photos (Insta360 ONE X2 / X5 DNG)

| Value | Number | Source |
| --- | --- | --- |
| Accepted RAW | TIFF Model + sensor size: ONE X2 3040 × 6080 (lenses top / bottom), X5 11904 × 5952 (left / right); 16-bit uncompressed, orientation 1 | `x5::identify`, `x5::quick_check` |
| Refused | everything else, e.g. ONE X2 3040 × 3040, X5 5888 × 2944 (message names model and size) | `x5::identify` |
| CFA, black, white | read from tags (ONE X2 GRBG, 1026/1025/1025/1026, 16383; X5 GBRG, 4096, 65472) | `Dng::parse` |
| Engine | RawTherapee 5.13 (pinned, SHA-256 checked), optional | `assets/raw/engines.json` |
| Profiles | Natural, default (ONE X2: `x5-natural.pp3`, `x5-rt-1`; X5: `x5-natural-detail.pp3`, `x5-rt-2`); Embedded (`x5-rt-embedded-1`, X5 with a valid embedded profile); Soft (`x5-rt-soft-1`, X5); Vivid (`x5-rt-vivid-1`, X5) | `rawjob::PROFILES`, `Profile::eligible` |
| X5 noise reduction and sharpening | luminance 28, detail 65, chrominance 15; capture sharpening (automatic); unsharp mask radius 0.6, amount 150, contrast mask 0 | `assets/raw/x5-natural-detail.pp3` |
| Embedded profile check | ColorMatrix1 invertible and finite, CalibrationIlluminant1, ProfileHueSatMapDims hue 1–360 / sat 2–64 / val 1–64, matching data length, hue shift ≤ 180°, scales 0–4 | `x5::Header::embedded_profile` |
| Balanced | `balanced-x5-v1` / `balanced-x2-v1`, 33³ sRGB, tetrahedral, first in the grade; X5 Natural `x5-rt-2` or ONE X2 Natural `x5-rt-1` + RawTherapee 5.13 only | `balanced::select`, `grade::Prepared::apply_rgb` |
| Balanced amount | 0–100 %, first choice 50 %, last amount above zero kept per document | `balanced::DEFAULT_AMOUNT`, `App::set_balanced` |
| Reduce blue tint amount | 0–100 %, X5 DNGs open at 60 %; Natural `x5-rt-2` + RawTherapee 5.13 only | `bluetint::DEFAULT_AMOUNT`, `App::opened_grade` |
| Profile change | explicit click, same framing and edits; one previous development kept (lossless, ≤ 192 MB, plus a ≤ 6144 px comparison preview) | `App::start_profile_switch`, `raw_ui::PREV_MAX_BYTES` |
| Quick preview | 2048 px wide; ONE X2 unbinned, X5 2 × 2 binned sensor quads; same geometry as the final render | `rawjob::PREVIEW_W`, `x5::preview_source`, `Layout::preview_bin` |
| Full output | ONE X2 6080 × 3040, X5 11904 × 5952, JPEG quality 95, 4:4:4, GPano full sphere | `Layout::out_w`, `rawjob::OUTPUT_QUALITY`, `rawjob::output_jpeg` |
| Stitch geometry | ONE X2 `x2-factory-1` (default) or `dual-x2-1`; X5 `x5-factory-1` (default) or `x5-72mp-1` (Stitching panel); `dual-x5-1` only without both records | `x5::Geometry::for_capture` |
| Seam blend | camera-matched and classic `clip(0.5 + 12·z)`, shared `clip(0.5 + 18·z)` | `x5::FACTORY_SLOPE`, `x5::CLASSIC_SLOPE`, `assets/raw/geometry/*.json` |
| Seam alignment | Stitching panel; on by default for the camera-matched X5 geometry, off for the others | `Settings::align_camera`, `Settings::seam_flow`, `seam::Wish` |
| Seam alignment, camera-matched | `seam-shift-3`: half shifts −0.3° (ONE X2 −1.2°) to 4° (2.4° within 45° of the camera's bottom) in steps of 1/11904 turn, window 66 × 97 positions, one shift every 16; a change between neighbors costs 0.14 per position, at most 3; fades out over 15° per lens | `seam::SHIFT_*`, `seam::BODY_DEG`, `x5::Optics::shift_min`, `seam::RAMP_DEG` |
| Stitching again | from the lens image kept in the job folder (INSP: decoded again); one previous stitching or profile kept | `rawjob::restitch`, `App::start_restitch` |
| Seam alignment method, others | `seam-flow-2`: strip of 352 columns across the seam (about 6080 ring positions, matching rows every 8), patch matching with forward/backward check, consensus and periodic smoothing; displacement at most 1.5° | `seam::ALGORITHM`, `seam::STRIP_W`, `seam::STEP`, `seam::MAX_DEG` |
| Seam alignment safeguard | at each interval midpoint, including after changes: the two lenses' correlation must rise by 0.05 and stay at 0.05 or more (1 = identical), and the blended edge energy may drop by at most 10 %; remove failed knots, halve neighbors on the first pass, and require lower overall sampled disagreement | `seam::NEED_GAIN`, `seam::NEED_MIN`, `seam::guard` |
| Seam alignment band | both lenses moved half each within 6° of the seam, fading over 4.3°; blend weights unchanged | `seam::BAND_DEG`, `seam::TAPER_DEG`, `seam::Field::adjust` |
| Seam alignment fallback | fewer than 8 accepted probes, nothing reliable left after the safeguard, or a layout without the capability: base geometry, reason in File info | `seam::estimate` |
| 360° photos (INSP) | `Insta360 ONE X2` 6080 × 3040 or `Insta360 X5` 11904 × 5952, orientation 1, 3 JPEG components, valid lens calibration after the image data; other modes refused with model and size | `x5::Insp::parse`, `x5::identify` |
| X5 photo lens images | sensor image without 288 px on each side, enlarged from 5376 to 5952 (× 1.107) | `Layout::lens_crop`, `Layout::lens_zoom` |
| Photo output | stitched like a developed panorama: 6080 × 3040 or 11904 × 5952, JPEG quality 95, 4:4:4, GPano full sphere, EXIF of the photo, orientation 1, color profile kept; suggested name `<name>-stitched.jpg`; the photo is never written | `rawjob::run_insp`, `App::save_as` |
| Leveling | X5: gravity samples within 0.05 s of the capture in the DNG or INSP (median); ONE X2: none, as shot | `x5::Geometry::for_capture` |
| Time (test PC) | ONE X2: develop 3–4 s, stitch 0.6–0.7 s, encode 0.6–0.8 s; X5: develop 12–16 s, stitch 1.3–2.7 s, encode 1.3–2.4 s | measured, `--develop` |
| Default file name | `<name>-<Profile>.jpg` (`-Natural-Balanced` with Balanced) next to the DNG | `App::save_as` |

Full description: docs/RAW.md.

## Retouch

| Value | Number | Source |
| --- | --- | --- |
| Brush radius | default 40, range 4–250 screen points (logarithmic slider) | `retouch_ui::BRUSH_*` |
| Brush stamps | every 0.3 × brush radius along a stroke; stored as sphere directions | `retouch_ui::STAMP_SPACING` |
| "Mark tripod" circle | default 20°, range 3–50° from straight down (of the turned/leveled image) | `retouch_ui::NADIR_*` |
| View after Mark tripod | Dewarp lens, 110° field of view, tilt −89.9° | `retouch_ui::LOOK_DOWN_FOV`, `App::look_down` |
| Largest area per fix | 65° angular radius (130° across) | `retouch::MAX_AREA_DEG` |
| Work picture | rectilinear, centered on the marks; Texture and AI half angle = radius + clamp(radius × 0.5, 4°, 15°) (max 72°), Clone = radius + 1° | `retouch::CONTEXT_*`, `retouch::make_patch` |
| Work picture size | one panorama pixel per pixel in the middle; Texture, AI, and Clone max 3072 px | `retouch::FILL_MAX_PX`, `CLONE_MAX_PX` |
| Fill area growth / soft edge | 1/300 / 1/250 of the work picture, at least 2 px each. An erased selection keeps its refined boundary and only gets the soft edge | `retouch::GROW_SHARE`, `FEATHER_SHARE` |
| Fill patch size | 7 × 7 px | `retouch::PATCH_RADIUS` |
| Fill pyramid | halves while the short side stays ≥ 40 px and ≥ 300 source patches remain | `retouch::inpaint` |
| Fill start (coarsest level) | onion peel: each ring pixel copies the best-matching source patch center | `retouch::inpaint` |
| Fill iterations | coarsest 8, middle levels 5, full size 4 (first pass of a finer level only votes through the carried matches) | `retouch::inpaint` |
| Matching | scanline-order patch matching with random search, 16-row strips in parallel, alternating direction | `retouch::inpaint` |
| Vote weighting | e^(−d / 2σ²), σ² = 25 % quantile of match distances (10 % on the last full-size pass) | `retouch::VOTE_SHARP*` |
| Clone | copies the sphere rotated by the smallest rotation from the first stroke point to the Alt+click source | `retouch::rotation_between` |
| Retouch view while painting | Move tool, Space+drag, or right/middle-drag; the tool returns to Move after a repair or Mark tripod | `App::retouch_panel`, `App::viewer` |
| Remove methods | Texture (built in), LaMa AI, Small AI; the last method used is remembered | `retouch::Method::REMOVE`, `Settings::retouch_ai*` |
| LaMa AI model | 208 044 816 bytes, 512 × 512 input, pinned SHA-256; about 5–7 s first load; small areas use one fill, about 12–15 s (measured on this PC, pure-Rust engine) | `aimodel::Model::Lama`, `aimodel::SIZE` |
| Small AI model | MI-GAN, 29 546 882 bytes, 512 × 512 u8 input, pinned SHA-256; about 2.4 s for a small area and 7–10 s for a 32–44° area including first load (LaMa AI: 47–59 s on the same areas; measured on this PC) | `aimodel::Model::Small` |
| Small AI detail guard | tile detail at full trust up to 64 px from the tile's nearest kept pixel, none from 160 px; each detail pixel limited to 2 × the mean detail strength of the real photo within 48 px (reference pixels at least 10 px from the hole; tile mean where too few). LaMa AI tiles are not guarded | `retouch::AI_SMALL_DETAIL_*`, `retouch::detail_limits` |
| Clear marks | trash icon in the Retouch header, or Delete / Backspace | `App::retouch_panel`, `App::keys` |
| AI crop-wide pass | crop side = hole bounding box × 2, clamped to 64 px..work picture, resampled to 512 × 512; for crop sides over 512 px it is the smooth base of the result | `retouch::AI_CONTEXT`, `retouch::ai_crop`, `retouch::ai_fill_with` |
| AI native detail pass | for crop sides over 512 px: 512 px tiles at native work-picture resolution cover the hole bounding box plus 48 px margin, overlap neighbors by at least 128 px, use at most 9 tile positions and 5 concurrent inferences. Each tile adds its high-frequency detail (tile result minus Gaussian blur, σ = 3 px, edge-weighted with a 64 px linear fade) onto the crop-wide fill. Hole pixels beyond the tile budget keep the crop-wide fill | `retouch::AI_TILE_*`, `retouch::AI_MAX_*`, `retouch::AI_DETAIL_SIGMA`, `retouch::ai_fill_with` |
| AI fill time, large areas | crop-wide pass plus native tiles run together: about 25–45 s including first load for a 4–6 tile selection (measured on this PC) | `docs/STATUS.md` |
| History | each repair is one undo step, including its alternate result. A pending mask has its own stroke undo | `Snapshot::retouch` |

## Saving – two modes

| Value | Number | Source |
| --- | --- | --- |
| Metadata only (tags, starting view) | lossless: image data copied byte for byte | `save` in src/app.rs, `Jpeg::set_xmp` |
| Pixel edits (turn, tilt, roll, color, retouch) | image encoded again, all metadata segments kept | `save`, `Jpeg::with_new_image_data` |
| Default quality mode | "Same as original": reuse its quantization tables, color sampling and baseline/progressive | `Settings::default`, `quality::encode` |
| Custom quality | default 92, range 50–100 | `Settings::default`, `App::save_menu` |
| Custom color detail | 4:4:4 on by default, off = 4:2:0 | `Settings::default` |
| Huffman tables | optimized (smaller file, no quality cost) | `quality::encode` |
| Quality estimate shown | closest libjpeg 1–100 scale for the file's tables | `quality::estimate_quality` |
| Backup | `name.jpg.bak` before the first overwrite, on by default, never replaced | `save` |
| Outside change check | once per second while another app has the open photo; counts after two equal checks and a complete JPEG | `otherapps::POLL`, `otherapps::Settle` |
| Largest XMP packet | 65 533 bytes; padding is trimmed first if needed | `Jpeg::set_xmp` in src/jpeg.rs |

## Street View publishing

| Value | Number | Source |
| --- | --- | --- |
| Minimum size warning | 7.5 megapixels | `streetview::MIN_MEGAPIXELS` (estimated from Google's guidance) |
| Sign-in timeout | 5 minutes | `streetview::sign_in` |
| Heading sent | PoseHeadingDegrees, else EXIF GPSImgDirection | `App::sv_heading` |
| Capture time without UTC offset | treated as UTC | `PhotoInfo::taken_rfc3339` |
| Blocks publishing | missing/incomplete 360° tags, no GPS, unsaved changes, not signed in | `App::sv_checks` |
| After upload | photo ID, share link, UTC time written to XMP (`Pano360SV:*`), lossless, `.bak` per setting | `svmark::write_file` |
| Already-published warning | XMP marker in the file, else history entry with same path and size | `App::sv_checks` |

## Keys

| Key | Action |
| --- | --- |
| Drag / arrow keys | look around |
| Scroll / `+` `-` | zoom |
| `1`–`4` | lens presets |
| `F` | 360° ↔ flat |
| Ctrl+E | export |
| Ctrl+Shift+E | open in the other app used last |
| Retouch: left mouse / Move / Space+drag or right-drag / Alt+click / Esc | paint or clone / look around / look around while painting / clone source / end brush |
| F11 | full screen |
| `G` | horizon guides |
| `S` | lens seams: dashes 4° beside the seam, 72 per line; edge arrow when none is in view |
| `R` | reset the view |
| Page Up / Page Down | previous / next image |
| Ctrl+O / Ctrl+S | open / save |
| Ctrl+Z / Ctrl+Y, Ctrl+Shift+Z | undo / redo (edits only, 100 steps, one step per drag or typed value) |
