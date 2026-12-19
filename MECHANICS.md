# Pano360 – values that shape how it feels

Pano360 is a panorama viewer/fixer, not a game, so "mechanics" here means the numbers behind looking around,
editing and saving. There is no external original to measure: every value comes from this app's own code
(the existing implementation this version continues). `mechanics.json` holds the same values.

## Looking around (360° view)

| Value | Number | Source |
| --- | --- | --- |
| Starting / reset field of view | 90° horizontal | `App::reset_view` in src/app.rs |
| Zoom range | 20°–120° | `App::viewer`, `App::handle_global_input` |
| Mouse wheel zoom | fov × e^(−0.0015 × scroll points) | `App::viewer` |
| Double-click zoom | toggles 50° ↔ 90° | `App::viewer` |
| Drag sensitivity | fov ÷ view width (degrees per point) – the image sticks to the cursor | `App::viewer` |
| Drag inertia | velocity × e^(−6·t), stops below 2°/s | `App::viewer` |
| Arrow key turn speed | 0.9 × fov per second | `App::handle_global_input` |
| `+` / `-` zoom speed | 1.2 × fov per second | `App::handle_global_input` |
| Tilt limit | ±89.9° | `App::viewer` |
| Quick preview while moving | half resolution, nearest pixel, for 0.18 s after the last movement | `App::viewer` |
| Image pyramid | halves until ≤ 1024 px wide; next level when one screen pixel covers > 1.6 image pixels | `Pano::new`, `Pano::level_for` in src/render.rs |
| Flat view | click/drag aims the 360° view, double-click opens it there | `App::viewer` |

## Editing

| Value | Number | Source |
| --- | --- | --- |
| Turn (yaw) range | ±180°, step 0.1° | `App::recenter_card` |
| Tilt (pitch) / Roll range | ±45°, step 0.1° | `App::recenter_card` |
| Turn-only saves | whole pixel columns, wrap-around, no resampling; angle snapped to a whole column | `render::reproject_full`, `App::effective_turn` |
| Tilt / roll saves | full sphere re-projection, bilinear | `render::reproject_full` |
| "Center on current view" | sets Turn to the looked-at longitude, rounded to 0.1° | `App::recenter_card` |
| Compass heading after a turn | PoseHeadingDegrees + turn (or InitialViewHeading − turn if there is no pose) | `App::start_save` |
| Starting view written | heading and tilt as whole degrees, zoom rounded to 0.1° | `GPano::attributes` in src/gpano.rs |

## Saving – two modes

| Value | Number | Source |
| --- | --- | --- |
| Metadata only (tags, starting view) | lossless: image data copied byte for byte | `save` in src/app.rs, `Jpeg::set_xmp` |
| Pixel edits (turn, tilt, roll) | image encoded again, all metadata segments kept | `save`, `Jpeg::with_new_image_data` |
| Default quality mode | "Same as original": reuse its quantization tables, colour sampling and baseline/progressive | `Settings::default`, `quality::encode` |
| Custom quality | default 92, range 50–100 | `Settings::default`, `App::quality_controls` |
| Custom colour detail | 4:4:4 on by default, off = 4:2:0 | `Settings::default` |
| Huffman tables | optimised (smaller file, no quality cost) | `quality::encode` |
| Quality estimate shown | closest libjpeg 1–100 scale for the file's tables | `quality::estimate_quality` |
| Backup | `name.jpg.bak` before the first overwrite, on by default, never replaced | `save` |
| Largest XMP packet | 65 533 bytes; padding is trimmed first if needed | `Jpeg::set_xmp` in src/jpeg.rs |

## Keys

| Key | Action |
| --- | --- |
| Drag / arrow keys | look around |
| Scroll / `+` `-` | zoom |
| `F` | 360° ↔ flat |
| `G` | horizon guides |
| `R` | reset the view |
| Page Up / Page Down | previous / next image |
| Ctrl+O / Ctrl+S / Ctrl+Z | open / save / undo all changes |
