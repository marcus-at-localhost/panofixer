# Pano360

Pano360 is a Windows desktop app for finishing 360° panoramas that are already stitched (equirectangular JPEGs).
Its main jobs are:

- **Recenter and level:** choose what is in the middle of the panorama and straighten the horizon.
- **Retouch the ground:** remove the tripod under the camera, or other small things.
- **Fix colors:** light, contrast, white balance and looks.
- **Add missing 360° tags (GPano XMP):** if a photo opens as a stretched rectangle in a 360° viewer, these tags may be
  missing. Adding them and choosing the opening view does not recompress the image.
- **Publish to Google Street View:** for panoramas with a GPS position.

It also exports flat views and tiny planets.

> **Experimental:** Pano360 can also develop RAW photos (DNG) and stitch 360° photos (INSP) from the Insta360 ONE X2 and X5.
> This is an extra, not the main purpose. Things close to the camera can bend, tear or look doubled where the two lenses
> meet, and results can change between versions. For important photos, stitch them with the camera maker's software and
> open the finished JPEG in Pano360.

**[Download Pano360 for Windows x64](https://github.com/marcus-at-localhost/panofixer/releases/latest/download/pano360.exe)** · [Release notes and checksums](https://github.com/marcus-at-localhost/panofixer/releases) · [Changelog](CHANGELOG.md)

![Pano360 showing a meadow panorama in the 360° view, with the icon strip and the View panel on the right](docs/pano360.png)

## Fix your first panorama

1. Save the unsigned `pano360.exe` in a permanent folder and run it. No installer is needed.
2. Drag an equirectangular JPEG into the window. A full panorama covers 360° horizontally and 180° vertically, usually in a 2:1 image. Adding tags to an ordinary photo cannot turn it into a panorama.
3. A red dot on the tag icon at the right means that 360° tags are missing. Click the icon to open **360° metadata**, then click **Add 360° metadata**.
4. Drag to look around and scroll to zoom. Under **Starting view**, click **Use current view** to set the opening direction for compatible viewers.
5. Read the save state in the footer. Open the arrow beside **Save** and choose **Save as copy…**. Open the copy in your 360° viewer to check the result.

## Find your way around

- **Icon strip** (far right): View, Stitching (RAW and INSP photos), Color, Recenter & level, Retouch, 360° metadata,
  Street View and File info. One
  panel is open at a time; click its icon again to close it. A blue dot marks a tool that changed something, a red
  dot something that is missing.
- **Top bar**: open and browse, 360° or flat view, undo and redo, export, shortcuts, settings and **Save**. The arrow
  beside Save holds the JPEG quality, the `.bak` backup, **Save as copy…** and **Discard changes**.
- **Footer**: where you look, what saving will do, aspect ratio, horizon guides, lens seams (stitched photos only),
  reset view and full screen.
- Double-click a slider to reset it, or click its value to type a number. Every icon has a tooltip.
- Everything except painting works from the keyboard: Tab moves between controls, Enter or Space presses them, the
  arrow keys move a slider, and Esc closes menus and windows. With no control selected, the arrow keys turn the view.

## Which edits affect image quality?

| Goal | Controls | Result |
| --- | --- | --- |
| Repair tags or change the opening view | 360° metadata, Starting view | Lossless. The compressed image data stays byte-for-byte identical. |
| Move the seam or level the horizon | Turn, Tilt, Roll | Re-encodes the panorama. Even **Same as original** involves JPEG compression. |
| Change colors and light | Color: Preset, Enhance, Adjust, Look | Re-encodes the panorama on save, like Turn. With every slider at zero, saving stays lossless. |
| Remove the tripod or other objects | Retouch: Brush and Remove, Mark tripod, or Clone | Re-encodes the panorama on save. Pixels outside the fixed areas keep their values before encoding. |
| Make a regular picture from the scene | Choose a lens and aspect ratio, then press Ctrl+E | Exports a separate flat JPEG without 360° tags. |

<details>
<summary>Lens presets, metadata and JPEG settings</summary>

- **Lens and framing** (the *View* panel):
  - Lens presets *Dewarp* (straight lines), *Wide*, *Fisheye* and *Planet* (keys `1`–`4`; Planet uses
    150° / 0.95 – a small planet with sky around it, scroll to resize). The lens model is checked against reference
    proportions of common 360° editors. For a tiny planet choose the aspect ratio *1:1*; tilt all the way up for a rabbit
    hole. *Field of view* (10–170°) and *Distortion* (0 = straight lines, 1 = stereographic / tiny planet, up to
    1.5 = crystal ball) are free. Zooming out past 120° keeps going by adding distortion; zooming in straightens the
    lens first.
  - *Pan*, *Tilt* and *Rotate* (turns the picture around the viewing axis, view only) as exact values.
  - *Aspect ratio* (also in the footer): Free, 1:1, 9:16, 16:9, 4:3, 3:4, 2.35:1 – the viewer shows exactly that shape.
- **Export** (`Ctrl+E`): a *flat photo* of the current view in the chosen aspect ratio, at any size up to 8000 px
  (HD, 4K and "Sharpest" = one panorama pixel per photo pixel), JPEG quality 50–100, keeping EXIF and the color
  profile but no 360° tags; or a *360° panorama* copy with the current edits (same as Save as copy).
- **Add or repair 360° metadata**: writes the Google Photo Sphere XMP tags (`GPano:*`, see
  <https://developers.google.com/streetview/spherical-metadata>).
  Only the GPano tags are touched. EXIF, other XMP (tags, ratings, captions, GPS), the ICC profile and the
  image data stay byte-for-byte the same.
- **Starting view (lossless)**: "Use current view" writes `InitialViewHeadingDegrees`, `InitialViewPitchDegrees` and
  `InitialHorizontalFOVDegrees`. `PoseHeadingDegrees` (compass heading, which some sites use as the start direction)
  can be edited under "All tags".
- **Recenter & level (changes pixels)**:
  - *Turn* (yaw) shifts pixel columns with wrap-around (an offset filter). There is no resampling, but the
    JPEG is encoded again.
  - *Tilt* (pitch) and *Roll* re-project the sphere, which straightens a crooked horizon without stretching the poles.
  - "Center on current view" turns the image so what you are looking at becomes the center.
  - If the file has `PoseHeadingDegrees` it is updated so the compass stays right.
- **Two save modes.** While there are unsaved changes, the footer says which one applies:
  - **Unsaved: metadata only, lossless**: only tags or the starting view changed. The image data is copied byte for
    byte.
  - **Unsaved: re-encodes JPEG**: Turn, Tilt, Roll, Color or Retouch changed the picture. The JPEG quality under the
    arrow beside Save applies:
    - *Same as original* (default): reuses the file's own quantization tables, color sampling (4:2:0, 4:4:4 …)
      and baseline/progressive layout, so quality and size stay as close as possible. The estimated original
      quality (libjpeg 1–100 scale) is shown next to it.
    - *Custom*: quality 50–100 (default 92) and an option to preserve full color detail (4:4:4), with a warning when
      you go below the original's quality.
  - A photo developed from RAW or stitched from INSP says **Unsaved: writes a new JPEG**.
- **Undo / Redo**: Ctrl+Z and Ctrl+Y (or the arrows in the top bar) step through the unsaved edits. A slider
  drag or a typed value counts as one step. Looking around and lens changes are not part of the history. Opening
  another photo or saving starts a new history.
- **Copy & paste** works in every input with the Windows clipboard: text fields have Cut / Copy / Paste / Select all
  on right-click, number fields have Copy value / Paste value (accepts "12,5°" or "4000 px").
- Browse the same file type in the folder (JPEG, DNG or INSP) with Page Up / Page Down, drag & drop, unsaved-changes prompt, optional `.bak`
  backup before the first overwrite. Saving writes a temporary file and then replaces the original.

</details>

## Retouch: remove objects

Use **Retouch** in the 360° view to remove a tripod, camera rig, person, or small distraction.

![The Retouch panel with a pending selection in the 360° view](docs/retouch.png)

1. Pick a tool in the Retouch panel: **Move** drags the picture, **Brush** paints over what should go,
   **Eraser** takes marks back, and **Clone** copies a clean area. While Brush, Eraser, or Clone is
   selected, hold **Space** and drag, or drag with the right mouse button, to move the view; the wheel
   zooms. Ctrl+Z takes back the last brush stroke; the trash icon in the panel header or Delete
   removes every mark at once.
2. Under **Remove with**, choose a method, then click **Remove**:
   - **Texture**: built in, instant, best for grass, sand, water, and fine texture.
   - **LaMa AI**: optional 208 MB model, downloaded once. Best at continuing lines, edges, and
     structures; about 15 s for small areas, about 25–60 s for large ones.
   - **Small AI**: optional 30 MB model, downloaded once. Much faster (about 2 s for small areas,
     7–10 s for large ones) but rougher on busy scenes such as stone walls; check the result.

   If an AI method still needs its model, the main button offers **Download (208 MB)** or
   **Download (30 MB)** first; the marks stay until you remove them after the download. Both models
   can be installed side by side and removed one by one in Settings.
3. After a repair, **Compare** shows the picture before it, or the same area removed with another
   method. All methods use the same marks and starting pixels; results already computed switch instantly. Your
   other edits stay, and the switch is one undo step.
4. **Mark tripod** looks straight down and marks a circle of the chosen radius around the ground
   under the camera. With Clone, Alt+click where to copy from, then paint. After a repair or
   Mark tripod, the tool returns to Move so the result can be dragged right away.

Each repair is one undo step. Saving encodes the image again with the JPEG quality controls. Repairs
can cover areas up to 130° across. Texture fill can repeat detail on large structured areas. Both AI
models keep large repairs sharp: they combine a crop-wide pass for consistent color and structure
with native-resolution tiles that bring back fine texture, so a large repair takes longer (LaMa AI
roughly 25–60 s on the development PC, depending on the area). Small AI only adds tile detail as
strong as the photo's own texture nearby, so it cannot draw invented lines onto smooth surfaces.
The first AI repair in a session also loads the model (LaMa about 20 s). For demanding backgrounds, inspect the result at high
zoom. A RAW profile change requires undoing the repairs first.

## Color grading

The **Color** panel grades the photo without touching the original until you save: a **Preset** (Neutral resets only
the sliders), a one-slider **Enhance**, and **Adjust** sliders (Exposure, Highlights, Shadows, Contrast, Brightness,
Black point, Saturation, Vibrance, Temperature, Tint). Press and hold the eye icon in the panel header to see the
original; the arrow next to it resets the colors. The grade shows in both views, in flat exports and in saves
(on the original pixel grid, so partial panoramas keep their size) and is part of undo/redo. Black point, Brightness,
Vibrance, Temperature and Enhance are calibrated against reference exports of one backlit scene; the other
sliders use Pano360's own scales. **Look** loads a `.cube` 3D LUT with an
Amount slider, and **Save…** exports the whole grade as a `.cube` file for other apps. Definition/Clarity are not
available yet. Details, processing order and a calibration tool:
[docs/GRADING.md](docs/GRADING.md).

## Publish to Google Street View

Photos with GPS can be published to Google Maps from the **Street View** panel. It lists what is
missing for the upload: 360° tags, a GPS position (from EXIF or XMP), the compass heading (`PoseHeadingDegrees`, else the
EXIF camera direction), the capture date, at least 7.5 megapixels and no unsaved changes. Red items block the
upload, amber items are warnings, and items that are fine are not listed. Publishing asks for confirmation first, because the photo becomes public.

Pano360 uploads through **your own** free Google Cloud project. One-time setup (the app shows these steps with links
under **Connect Google account…**):

1. Create a project in the [Google Cloud console](https://console.cloud.google.com/projectcreate).
2. Turn on the [Street View Publish API](https://console.cloud.google.com/apis/library/streetviewpublish.googleapis.com).
3. Set up the [OAuth consent screen](https://console.cloud.google.com/apis/credentials/consent): External, an app
   name, your email, and add your own Google account under **Test users**.
4. [Create an OAuth client ID](https://console.cloud.google.com/apis/credentials/oauthclient) of type **Desktop app**
   and download its JSON.
5. In Pano360 choose **Load the JSON file…** (or paste the Client ID and secret) and **Sign in**. Your browser
   opens Google's sign-in; allow access and return to Pano360.

The client and the sign-in are stored only on your PC in `%APPDATA%\Pano360\google-account.json`; **Sign out**
deletes the sign-in there and revokes it at Google.

After a successful upload Pano360 writes the Street View photo ID into the photo itself, as a metadata-only
change (image data byte for byte, `.bak` backup per the save setting). The values live in the XMP packet next to the
360° tags, namespace `http://ns.pano360.app/streetview/1.0/` (`Pano360SV:PhotoId`, `Pano360SV:ShareLink`,
`Pano360SV:PublishedAt` in UTC); EXIF has no field for an external photo ID. Any XMP metadata viewer shows them.
When such a photo is opened, the Street View panel shows that it is published, with the
Google Maps link and warns before a second upload. Uploads are also listed in
`%APPDATA%\Pano360\streetview-history.json` as a fallback. Google
reviews new photos, so they can take a while to appear on the map; remove them in Google Maps under
Contribute → Photos.

## Experimental: Insta360 ONE X2 and X5 RAW photos (DNG)

Drop an original ONE X2 or X5 `.dng` into the window and Pano360 develops and stitches it into a full panorama
(ONE X2 6080 × 3040, X5 11904 × 5952). A quick preview appears within a second, the full image a few seconds
(ONE X2) or about half a minute (X5) later, then every editor feature works as with a JPEG. **Save** writes
`<name>-Natural.jpg` (or `-Natural-Balanced`, `-Embedded`, …) with 360° tags and the camera's date and GPS; the DNG is
never changed.

The **Color** panel then starts with a **RAW** section:

- **Reduce blue tint** (X5). Takes the slight blue cast off white walls, paper and shade and keeps a clear blue sky.
  It is on for every X5 photo at 60 %; 0 % is the plain Natural development. Thin clouds and pale skies also lose a
  little blue; lower it if you miss that. It belongs to Natural and comes back when you return to it.
- **Balanced.** If a Natural panorama looks too cyan or its greens look odd, turn on **Balanced**: a hue correction
  measured for your camera (X5 and ONE X2 each have their own table) is applied at once, at the same framing. It
  starts at 50 %; drag **Amount** up to 100 % or down if blues look too strong. Grays never change, off is the
  untouched development, and undo/redo, saves, flat exports and saved `.cube` files include it exactly once.
- **Profile** develops the same DNG again: **Natural** (default; on the X5 it also reduces noise and sharpens), **Embedded** (the color profile stored in
  X5 DNGs, offered only when it checks out), **Soft** (camera white balance, less contrast and color) and **Vivid**
  (stronger color and contrast; bright colors can look overdone). Soft, Vivid and Embedded are X5-only for now. Pick
  one and click **Develop again**: the current panorama stays visible and editable, with progress and Cancel. Your
  framing, edits, look and history are kept. The previous development is kept, so **Switch back** is instant and
  **Compare** flips between both at the same framing (Balanced is off on both sides while comparing). Balanced belongs
  to Natural and comes back when you return to it.

Every DNG opens with Natural and Original. After saving, the saved JPEG opens as a normal photo; open the DNG again
to change its profile or Balanced.

| Camera | RAW frame | Panorama | Horizon |
| --- | --- | --- | --- |
| Insta360 ONE X2 | 3040 × 6080, lenses top / bottom | 6080 × 3040 | as shot – level it with Recenter & level if needed |
| Insta360 X5 | 11904 × 5952, lenses side by side | 11904 × 5952 | leveled automatically from the camera's gravity data |

Other modes (ONE X2 3040 × 3040, X5 5888 × 2944) and other cameras are refused right away with the detected model
and size, before anything is downloaded.

Developing uses [RawTherapee](https://rawtherapee.com) (free, open source, GPL-3.0), which is not included. The first
DNG asks once: **Download** fetches the tested version from the official release and checks its SHA-256
checksum (no admin rights), or point Pano360 to an existing installation. Everything runs on your PC; JPEG users never
need it. Settings (gear icon) shows the engine and lets you switch back or remove it. Details: [docs/RAW.md](docs/RAW.md).

Stitching is Pano360's own. The **Stitching** panel changes it for the open photo. Your edits and the view stay, a DNG
is not developed again, and the next photos open the same way:

- **Camera-matched** (default) uses the lens calibration the camera stores in each photo. On six X5 test photos the
  result matched the camera's own picture to about 0.02° away from the seam and closely at the seam. Two ONE X2 photos
  matched the maker's export to about 0.1° (Classic: 0.5°).
- **Classic** is the earlier method of each camera, for comparing.
- **Align seams** shifts the two lenses' pictures so that near things such as branches or hands meet at the seam. It is
  on for Camera-matched, and off by default for Classic, where it can bend straight edges.
- The eye icon shows the stitching before your last change while you hold it. Going back to that one is quick.

Camera-matched stitching was inspired by [insta360-stitch](https://github.com/rgryta/insta360-stitch) by Radosław Gryta, which
helped us understand the lens calibration stored in the photos. Pano360's code is its own.

Retouch fixes are made again on the new picture by themselves. File info shows what was used. The quick preview of a DNG is not
aligned yet; the seam settles when the full picture appears.

**Lens seams** (footer icon or `S`) shows where to look: the seam runs in the middle between two dashed lines, 4° away
on each side, and stays uncovered. When no seam is in view, an arrow at the edge points to the nearest one. It follows
Turn, Tilt and Roll and works for DNG and INSP photos and for the JPEG saved from them until you close Pano360. Other
JPEGs do not say where their seams are, so the icon is hidden for them. The lines are never saved or exported.

## Experimental: ONE X2 and X5 360° photos (INSP)

Drop an original ONE X2 or X5 360° photo (`.insp`) into the window and Pano360 stitches it into an editable
panorama (ONE X2 6080 × 3040, X5 11904 × 5952) within a few seconds. No RAW engine or setup is needed and the photo is never
changed: **Save** writes a new file (suggested as `<name>-stitched.jpg`) with 360° tags and
the photo's capture time, GPS and color profile. Looking around, lenses, flat exports, color grading,
Recenter & level, the starting view and metadata repair work as with any panorama. X5 photos
are leveled automatically; ONE X2 photos stay as shot, level them with Recenter & level. The colors are the
camera's own: RAW profiles, Balanced and Reduce blue tint need the DNG. Square ONE X2 photos, X5 5888 × 2944
photos and other modes are refused with the reason. Details: [docs/INSP.md](docs/INSP.md).

## Experimental: command-line exports

Command-line exports with `--develop` and `--stitch` require new filenames for both the JPEG and its
`.jpg.json` report. Use a fresh report path with `--stitch ... --check` as well. A folder check
returns a failure status when no INSP files are found, a file is refused or the scan fails.

## Open photos from Windows

In File Explorer, right-click a JPEG, select **Open with → Choose another app**, and browse to
`pano360.exe`. You can also drag several JPEGs onto the executable and use Page Up and Page Down
to move through the selection. ONE X2 and X5 360° photos (`.insp`), RAW files and JPEG panoramas can be
opened the same way.

## Edit in another app

1. Click **Open in another app** in the top bar, then **Add app…**, and choose the program (`.exe`) once. **Settings → Other
   apps** renames or removes entries.
2. Choose the program from the same menu, or press Ctrl+Shift+E for the one used last. It gets the whole flat 2:1 panorama.
   A JPEG without changes opens directly. Unsaved changes are saved first, and a DNG or INSP photo is saved as a new JPEG.
3. Edit the photo there and save it **to the same JPEG file**. Pano360 reloads it by itself and keeps the view. If you also
   have unsaved changes in Pano360, it asks first.

If the other app dropped the 360° tags, location, date, camera or other XMP data, the 360° metadata panel lists it. **Restore**
puts it back without touching the picture; **Dismiss** keeps the file as it is. A lost color profile is only reported. Restoring
location, date or camera brings back the original EXIF block, so EXIF values added by the other app are replaced.

- With **Keep .bak backup** on, the original JPEG is copied to `name.jpg.bak` before the other app gets it.
- Every save in the other app encodes the JPEG again, so use its highest quality.
- Edits made in Pano360 before that can no longer be changed one by one. A DNG can always be opened again.
- Files saved under another name or in another format are not picked up.

## Keys

| Key | Action |
| --- | --- |
| Drag / arrow keys | Look around |
| Scroll / `+` `-` | Zoom |
| `1` `2` `3` `4` | Lens: Dewarp, Wide, Fisheye, Tiny planet |
| `F` | Switch between 360° and flat view |
| `G` | Horizon guides |
| `S` | Lens seams (photos stitched by Pano360) |
| `R` | Reset the view |
| Page Up / Page Down | Previous / next image in the folder |
| Ctrl+O / Ctrl+S | Open / Save |
| Ctrl+Z / Ctrl+Y (or Ctrl+Shift+Z) | Undo / Redo edits (tags, starting view, Turn/Tilt/Roll – up to 100 steps per photo) |
| Ctrl+C / Ctrl+X / Ctrl+V / Ctrl+A | Copy, cut, paste, select all in any input field (also on right-click) |
| Ctrl+E | Export (flat photo of the view, or 360° copy) |
| Ctrl+Shift+E | Open in the other app used last |
| Retouch: left mouse / Move / Space+drag or right-drag / Alt+click | Paint marks or clone / look around / look around while painting / pick clone source |
| Retouch: Ctrl+Z | Take back the last brush stroke (with marks pending), else undo the last fix |
| Retouch: Delete / Backspace | Clear all pending marks |
| Tab / Enter / Space | Next control / press it |
| Esc | Close the menu, window or message, or end the retouch brush |
| F11 | Full screen |

## Build

Requires Rust (stable, `x86_64-pc-windows-gnu`).

```
cargo build --release
```

or double-click `build-release.cmd`. It also copies the program to `dist\pano360.exe`.

For GNU builds, install MinGW-w64 binutils with both dlltool.exe and as.exe.
If Rust selects its bundled dlltool, create a local (ignored) `.cargo/config.toml`
with the actual path to your copy.

```toml
[target.x86_64-pc-windows-gnu]
rustflags = ["-C", "dlltool=C:/mingw64/bin/dlltool.exe"]
```
Tests: `cargo test` (GPano read/write, JPEG segment round-trip, XMP padding trim, quality estimate, re-encoding with
the original's tables, recentering calculations, a full open → tag → turn → save cycle, EXIF/XMP GPS reading, PKCE, the
sign-in redirect and the Street View request body). Tests and automated checks never contact Google.

Automated checks (they open the window without focus, behind other windows, and change no settings):

- `pano360.exe --screenshot out.png` draws about 120 frames, saves the window as PNG and exits.
- `pano360.exe --self-test out.json` drives the app with scripted keys and mouse drags, then saves three copies
  (lossless tags + starting view, 90° turn with "Same as original", 4° roll at custom quality 85) plus a 640 × 640
  tiny planet export into
  `%TEMP%\pano360-auto-out` and verifies each one: image data untouched / compression reused / columns shifted /
  rating and comment kept. It also checks the Street View list for the demo photo (GPS, heading and date read;
  missing tags and unsaved changes block publishing) and writes a sample Street View ID into a copy of the demo
  (read back, image data and other tags unchanged, photo recognized as published). Finally it presses Ctrl+Z / Ctrl+Y
  after two edits and checks each step. Retouch: it looks straight down, stages a brush stroke, checks
  that Space+drag and right-drag turn the view while Brush is selected without adding marks, erases and
  undoes the erase, then presses Remove to fix the demo's dark tripod spot, clones with Alt+click, undoes
  the clone and saves a copy, checking that the spot is gone and the rest is unchanged. It then opens a
  generated ONE X2 360° photo, checks that it is
  stitched without a RAW engine, turns on the lens seams, stitches it another way and back, saves it and checks the saved file and that the photo is
  unchanged.
  Results go to the JSON file.

Without a file both use a generated demo panorama in `%TEMP%\pano360-auto`. All numbers behind the viewer and
editor are listed in the [mechanics reference](docs/MECHANICS.md).

`cargo run --release --example make_test_pano -- test.jpg 4096` writes a synthetic test panorama without metadata.

The app icon is the same globe as in the header. `cargo run --example make_icon --features icon-tool` renders it
into `assets/`; `build.rs` embeds `assets/pano360.ico` into the exe, so File Explorer and the Open with menu
show it too (GNU toolchain only; with MSVC the window icon still works).

## Limits

- RAW development and stitching are experimental. Striped or very near things at the lens seam can still bend or tear.
- JPEG panoramas, 360° photos (`.insp`) of the ONE X2 (6080 × 3040) and X5 (11904 × 5952), plus Insta360 ONE X2
  (3040 × 6080) and X5 (11904 × 5952) DNG files when RawTherapee is set up. Other cameras and modes, such as
  square ONE X2 and X5 5888 × 2944 photos, are not supported. ONE X2 panoramas are not leveled automatically.
- Balanced was measured for Natural with RawTherapee 5.13 on study photos of one X5 and one ONE X2. With another
  engine version or profile it is not offered. It can push some bright blues too far and clip a few saturated
  colors at 100 %; lower the amount if so. Soft, Vivid and Embedded are not offered for the ONE X2 yet.
- Reduce blue tint was tested on Natural photos of one X5. It cannot tell a blue cast from an object that really is
  pale blue, and strong blue light next to a window stays.
- After Tilt or Roll, or after Restore, the embedded EXIF thumbnail can still show the old picture.
- Tilt/Roll need a full 360 × 180° image. Partial panoramas can be viewed and tagged, and turned when they cover
  the full 360° horizontally.
- Main XMP packets larger than 64 KB (rare) can't be rewritten. Extended XMP segments are kept as they are.

## Publishing a Windows release

From a Windows checkout with Git push access and the Rust build tools above, you can publish
without AI or a local GitHub CLI login.

1. Add user-facing notes under **Unreleased** in [CHANGELOG.md](CHANGELOG.md). Commit your work on `main`.
2. Double-click **publish.cmd**. The script suggests the next version from the changelog.
3. Review the destination, notes and outgoing commits. Type the exact tag (for example `v0.3.0`) to confirm. Any other input cancels.
4. Follow [Windows release in GitHub Actions](https://github.com/marcus-at-localhost/panofixer/actions/workflows/release.yml).
   Once the push succeeds, you can close the local window.

For a local preview using the last fetched Git state, run the first command in PowerShell.
The second command starts the same interactive release as the launcher.

```powershell
.\publish.ps1
.\publish.ps1 -Publish
```

Under Unreleased, **### Breaking changes** increments the major version, **### Added**
increments the minor version, and other changes increment the patch version. The largest
change wins. Pass `-Version 0.3.0` to override the suggestion. For authorized automation,
`.\publish.ps1 -Publish -NonInteractive` skips the confirmation and pushes immediately after tests.

The script updates Cargo.toml, Cargo.lock and the dated changelog, checks the release notes,
runs the Rust tests and commits those three files. It pushes main and the annotated tag together.
GitHub builds the unsigned Windows x64 executable and publishes it with the checksum and changelog.
A manual Actions run only builds a test artifact.

If tests fail, review the uncommitted release edits. If the push fails after tagging, check
`git status` and the remote tags before retrying `git push --atomic origin main v0.3.0`
with your actual tag. If GitHub fails after the push, inspect the failed job before rerunning it.
