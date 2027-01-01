# Decisions

Significant architectural decisions and why they were made. Add an entry when a decision changes
how the app is structured or how a core promise (lossless saves, metadata safety, output quality) is
kept. Numbers behind these decisions are in [MECHANICS.md](MECHANICS.md).

## D1 – Native single-executable desktop app (eframe/egui)

**Decision:** One Rust binary with a native eframe/egui window (`glow`), Phosphor icons, a
code-rendered header globe, and files passed as command-line arguments for Windows "Open With".
**Why:** The app is a local photo tool that must work offline without installers, servers or a
browser. A single native UI keeps drag-and-drop, the system clipboard, multi-file opening and file
dialogs simple, and matches the desktop-only scope (no website, preview or download page).

## D2 – Two save modes with an explicit pixel-edit boundary

**Decision:** Saving is either metadata-only (lossless) or a re-encode, decided by
`App::has_pixel_edit`:
- Lossless: GPano tags, starting view, or a zero/bypassed color grade leave image data untouched;
  the image data is copied byte for byte. UI: the footer says `Unsaved: metadata only, lossless`.
- Re-encode: Turn, Tilt, Roll or an active grade changes pixels. UI: the footer says
  `Unsaved: re-encodes JPEG`, with JPEG quality controls beside Save ("Same as original" default, or custom).
**Why:** Most fixes (repairing panorama tags, choosing the opening direction) should never cost
image quality. Pixel edits inevitably require JPEG encoding, and hiding that would mislead the
person. The boundary is one function so the warning, button label and actual save path cannot drift
apart.

## D3 – Segment-level JPEG rewriting

**Decision:** `jpeg.rs` parses only header segments up to the first SOS; entropy-coded data is an
opaque blob. XMP replacement rewrites only the main XMP APP1 packet, trimming trailing padding if
needed; all other APP/COM segments, ICC, EXIF and image data are carried over untouched.
`with_new_image_data` swaps the coded image and scan headers while keeping metadata segments.
**Why:** Byte-exact lossless saves and preservation of unrelated metadata are core promises. A full
JPEG re-encoder would break both. Limit: a main XMP packet over 65,533 bytes cannot be grown and is
refused cleanly; Extended XMP is left as is.

## D4 – GPano-only XMP edits

**Decision:** `gpano.rs` reads and rewrites only the Google Photo Sphere (`GPano:*`) properties
used by the app; unrelated XMP properties (ratings, captions, tags, GPS, Pano360's own Street View
marker) are preserved. Missing tags can be suggested from image size; only real equirectangular
images are treated as panoramas.
**Why:** Tags may be missing or partial while the rest of the XMP is valuable. Rewriting the whole
packet would risk losing other tools' metadata. Pano360's Street View marker lives in its own XMP
namespace because EXIF has no field for an external photo ID.

## D5 – Starting view is lossless; recentering is explicit and separate

**Decision:** "Use current view" writes `InitialViewHeadingDegrees`, `InitialViewPitchDegrees` and
`InitialHorizontalFOVDegrees` (clamped, no distortion) without touching pixels. Changing the actual
center or horizon is a separate, explicit action under "Recenter & level": Turn, Tilt, Roll, or
"Center on current view".
- Turn (yaw) shifts pixel columns with wrap-around and no resampling (angle snapped to a column).
- Tilt (pitch) and Roll re-project the full sphere; they need a complete 360 × 180° image.
- `PoseHeadingDegrees` is updated after a turn so compass heading stays correct.
**Why:** People often only need the viewer to open in a better direction, which should stay
lossless. Pixel changes are framed as a deliberate quality-affecting choice. Column shifting keeps
Turn sharp; sphere re-projection avoids pole stretching for tilt/roll.

## D6 – "Same as original" re-encoding by default

**Decision:** When pixels are re-encoded, the default reuses the file's own quantization tables,
chroma sampling and baseline/progressive layout; the estimated original quality (1–100 scale) is shown. A
custom mode offers quality 50–100 (default 92), optional full color detail (4:4:4, on by default),
and warns when quality is below the original's estimate. Huffman tables are optimized.
**Why:** Re-encoding at a guessed quality could silently change size and quality. Reusing the
original's tables keeps the result as close as possible without asking the person to understand
JPEG internals; the custom path exists for deliberate control.

## D7 – Non-destructive color grade as a settings snapshot

**Decision:** Color edits are a small serializable `Grade` snapshot compiled into lookup tables
(`Prepared`) and applied identically in the viewer, flat exports and saves. Presets are presets of
adjustments; Enhance and Adjust sliders can be reset; the eye icon, held down, shows the
original. An identity grade stays on the lossless path. Processing order: Balanced → Reduce blue tint → Enhance →
exposure/white balance → luma-additive tone → brightness → saturation/vibrance → gamut compression
→ LUT.
**Why:** The original pixels must remain untouched until save, undo/redo must treat a whole slider
drag as one step, and every output path must agree. Calibrated controls (Enhance, Black point,
Brightness, Vibrance, Temperature) are fitted to reference exports of one scene and labeled as such;
the others use the app's own scales. Definition/Clarity are intentionally not offered yet rather
than shipping uncalibrated controls.

## D8 – LUT support and `.cube` export

**Decision:** Load `.cube` LUTs (1D, 3D, or shaper + cube, up to 129³, input ranges respected) as an
optional "Look" applied last with an Amount slider; export the complete grade as a 33³ `.cube`.
**Why:** LUTs are the standard interchange for looks. Applying the look last and exporting the whole
grade means what you see is what other tools get back.

## D9 – Optional external RawTherapee for RAW development

**Decision:** RawTherapee is not bundled. On the first supported DNG the app offers a pinned version
download from the official release with SHA-256 verification into an app-managed folder, or the
person's own installation. Managed engine processes are tied to a Windows Job Object so they cannot
outlive the app. Stitching, leveling and JPEG output are Pano360's own code.
**Why:** Licensing (GPL) and binary size make bundling unattractive; a pinned, verified download
keeps the tested behavior reproducible without admin rights. Only JPEG in, JPEG out touches the
common path, so JPEG users never need the engine.

## D10 – Strict camera and mode identification

**Decision:** DNG and INSP files are identified from TIFF model + sensor size + layout + calibration
records, never from file names or aspect ratio. Only Insta360 ONE X2 (3040 × 6080, top/bottom) and
X5 (11904 × 5952, side-by-side) DNGs and their INSP photos (ONE X2 6080 × 3040, X5 11904 × 5952) are accepted; everything
else is refused before any download with the detected model and size.
**Why:** Guessing on unsupported modes produces broken panoramas. Failing early with a specific
reason is cheaper for the person than a long failed development. X5 files are leveled once from
gravity records; ONE X2 files stay as shot and are leveled manually.

## D11 – Separation of input format, layout, geometry and stitching

**Decision:** The stitcher is split into a format/layout layer (DNG vs INSP, camera, optics, seam
capability), a geometry layer (shared-model calibrations stored as JSON in `assets/raw/geometry/`:
`dual-x2-1` and `dual-x5-1`; the classic X5 geometry `x5-72mp-1` is built in), and a stitching
stage (since D26 and D27 both cameras default to their own calibration). ONE X2 always used the shared model; X5 defaults to classic and offers the experimental
shared model in Settings → Stitching.
**Why:** INSP photos, ONE X2 DNGs and X5 DNGs share the same seam and output code without
duplicating the math. The classic X5 path is the tested default; the shared model (which won on four
of five study scenes and lost on one) stays opt-in until it is more reliable.

## D12 – Optical-flow seam alignment is opt-in and locally guarded

_Changed by D26 for the camera-matched X5 geometry; the switch is now **Align seams** in the Stitching panel._

**Decision:** "Improve seams with optical flow" (Settings → Stitching, off by default) estimates
how the two lenses' images are offset along the seam and moves both halfway within a band around
the seam, leaving blend weights unchanged. A local safeguard keeps a correction only where
correlation clearly rises and edge energy does not collapse; failing knots are removed and neighbors
halved; if overall sampled agreement does not improve, the app falls back to the base geometry and
records the reason. It applies to the next supported DNG or INSP opened (not the quick preview).
**Why:** Seam doubling on branches, hands and fine lines is a real artifact, but automatic warping
can make some scenes worse. An explicit toggle, conservative checks and a clear fallback make the
experiment safe to try. Real-photo validation is still open (see [STATUS.md](STATUS.md)).

## D13 – Balanced color rendering tied to validated camera + profile + engine version

**Decision:** Balanced is a measured hue-correction 3D table per camera (`balanced-x5-v1`,
`balanced-x2-v1`), applied first in the grade at an amount from 0–100 % (starting at 50 %), only
when the development is Natural (X5 `x5-rt-2`, ONE X2 `x5-rt-1`; see D29) with RawTherapee 5.13 and the matching camera. Grays stay
exact. Loading a copy of a Balanced table as a look is recognized and turns Balanced on instead of
double-applying.
**Why:** The correction was measured for one engine/profile combination; applying it elsewhere
would distort colors. Keeping it in the grade means undo, compare, flat export, saves and `.cube`
export all handle it once and consistently.

## D14 – Explicit profile switching with one previous development kept

**Decision:** Natural, Embedded (X5, only when the embedded profile validates), Soft and Vivid (X5)
are developed again only on an explicit click. The open panorama stays visible and editable during
development, with progress and Cancel. On completion the previous development is kept lossless
(compressed, bounded) for instant "Switch back" and "Compare" at the same framing with Balanced off
on both sides. The DNG is never modified; saving writes `<name>-<Profile>[-Balanced].jpg`.
**Why:** Re-developing can take 20 seconds and people need to compare results without losing their
framing, edits or history. Explicit action and bounded memory keep it predictable.

## D15 – Undo/redo via whole-state snapshots

**Decision:** Each edit snapshot covers edits only (tags, starting view, Turn/Tilt/Roll, grade,
look, Balanced); view changes and lens changes are excluded. A slider drag or typed value is one
step, up to 100 steps. Opening another photo or saving starts fresh history.
**Why:** Snapshots are simple, exact and small; excluding view state matches what people expect
"Undo" to mean in an editor.

## D16 – Atomic saves, backups and never overwriting new outputs

**Decision:** File saves write a temporary sibling file and replace the target on success; optional
`.bak` (on by default, created only before the first overwrite, never replaced) protects the
original. CLI outputs (`--develop`, `--stitch`) and reports use exclusive creation and refuse
existing paths. RAW and INSP sources are never written.
**Why:** A failed write must not corrupt the only copy of a photo. New outputs should never silently
replace an existing file the person did not choose to overwrite.

## D17 – Street View publishing with the person's own Google Cloud project

**Decision:** OAuth 2.0 for desktop apps with PKCE and a loopback redirect listener; the person
supplies their own OAuth client JSON or ID/secret, stored with the refresh token only on their PC
in `%APPDATA%\Pano360\google-account.json`. After upload, the photo ID, share link and UTC time are
written into the photo's XMP (`Pano360SV:*`) as a metadata-only change, with a history file as
fallback. Red checks block publishing; amber checks warn; publishing asks for confirmation.
**Why:** Shipping a shared client secret in a free desktop tool is not acceptable. The marker in the
photo travels with the file across renames and PCs, so a second upload can be flagged.

## D18 – Automation modes are part of the contract

**Decision:** `--screenshot` and `--self-test` open the window without focus and, on Windows, behind
other windows; they drive the same `App` code as a person would (synthesized key/mouse events) and
write PNG or JSON results to the given paths. With no file they use a generated demo panorama in
`%TEMP%`; `--self-test` writes its output copies to `%TEMP%\pano360-auto-out`. Window persistence is
off in these runs.
**Why:** Checks must be able to verify drawing, the core viewer/editor loop and the HUD without
stealing focus or changing settings. Driving real app state catches regressions that unit tests on
isolated modules miss.

## D19 – Icon generated from code and embedded without resource compilers

**Decision:** `examples/make_icon.rs` renders the header globe glyph into `assets/icon-256.png` and
`assets/pano360.ico`; `build.rs` embeds the ICO into the executable as a COFF `.rsrc` object on the
GNU toolchain.
**Why:** Window, taskbar and "Open With" icon stay identical to the in-app header, and no extra
resource compiler is needed on the build machine. With MSVC builds the window icon still works but
explorer-level embedding is skipped.

## D20 – Documentation split and single source per topic

**Decision:** `README.md` is user-facing (features, keys, limits, build); `docs/MECHANICS.md` and
`mechanics.json` hold the numbers; `docs/GRADING.md`, `docs/RAW.md`, `docs/INSP.md` hold feature
detail; `docs/ARCHITECTURE.md`, `docs/DECISIONS.md`, `docs/STATUS.md` and `docs/ROADMAP.md` serve
contributors; `AGENTS.md` holds the working rules and conventions, and `CLAUDE.md` points to it.
`CHANGELOG.md` holds release notes.
**Why:** Short task-oriented sessions with fresh agents need stable entry points. One topic per file
avoids contradictions and stale duplicates; `AGENTS.md` is the only place for process rules.

## D21 – Scope boundaries

**Decision:** Desktop app only (Windows x64, GNU toolchain). No website, web preview, download page
or visual matching. Supported inputs are limited to JPEG panoramas, ONE X2 and X5 INSP photos and the two
documented Insta360 DNG modes; videos (`.insv`) and other cameras are out of scope.
**Why:** A focused tool is easier to keep correct; the lossless metadata and quality guarantees only
hold for formats the app understands completely.

## D22 – Retouch with a built-in content-aware fill, fixes baked into the source pixels

**Decision:** Tripod/object removal works on a rectilinear work picture centered on the marks (the
nadir then looks like a flat photo of the ground), fills it with Pano360's own multi-scale patch
matching and voting (onion-peel start, scanline-order matching, sharp voting), and blends the result
back on the sphere with a soft edge. Clone copies the sphere through a rotation. Fixes are stored as
patches in the edit history and applied to the decoded pixels before Turn/Tilt/Roll and the grade.
The optional local AI model (LaMa, 208 MB fixed-size 512 px ONNX export, Apache-2.0, SHA-256 pinned,
downloaded on demand) uses the same patch interface and replaces the earlier 30 MB model after
re-evaluation: on the reference tripod photo it removed the person cleanly and continued the stone
wall, while the 30 MB model left blur and color artifacts; it takes about 12–15 s per crop in the
pure-Rust engine. Texture remains the fresh-install default because it is instant and keeps more
high-zoom detail on grass and sand.
**Why:** Works offline in the single executable without a mandatory model download, is deterministic
and testable, and keeps pixels outside the feathered repair untouched. The larger optional AI model
is clearly better on structured scenes while Texture stays fastest on fine texture.

**Selection and comparison:** Ordered sphere strokes paint and erase a shared selection. Remove
captures its source pixels and mask. The latest repair can replace its top patch using another
method. Matching history snapshots are amended in place to preserve subsequent color and geometry
steps. Cached variants can be applied without rerunning inference.

**High-resolution AI detail:** A single 512 × 512 pass is sharp only while the hole fits that scale;
enlarging the 512 px result over a large crop caused visible blur on person-plus-shadow selections.
For crop sides over 512 px, AI fill keeps the crop-wide pass as the smooth, consistent base and runs
native-resolution 512 px tiles over the hole (48 px margin context, at least 128 px overlap, at most
nine tile positions), adding each tile's high-frequency detail (tile result minus a Gaussian blur,
σ = 3 px, 64 px edge fade) onto that base. The base and tiles run together in a pool of up to five
inferences on the shared loaded model. A dynamic-shape LaMa export was tested offline: it gave clean
1024 px results in 8 s under ONNX Runtime, but tract 0.23 cannot analyse its dynamic Range nodes, and
a pre-specialized static 1024 graph took 46 s in tract (768 px: 27 s). The native-tile hybrid stays
pure-Rust with the existing pinned 208 MB model and reached comparable sharpness on the test image.
**Why:** It fixes the blur without a new model download or a much slower high-resolution graph, and
blending only high-frequency detail avoids visible tile color seams.

## D23 – Retouch navigation is never locked by a paint tool

**Decision:** The Retouch panel exposes Move, Brush, Eraser, and Clone directly. While a paint tool is
selected, holding Space and dragging with the left button, or dragging with the right or middle
button, moves the view without painting; a running repair or RAW switch also returns the left button
to navigation. After a repair or Mark tripod, the tool switches back to Move.
**Why:** People who picked Brush could not tell how to drag the picture and accidentally painted
marks when trying. A visible Move tool plus two familiar drag gestures keeps the view reachable at
all times.

## D24 – One tool panel at a time, and explanations off the screen

**Decision:** The interface follows [DESIGN.md](DESIGN.md). The layout replaced stacked
cards with an icon strip and one open panel, on neutral gray surfaces with blue only for the primary
action, selection and changes. On-screen notes are limited to problems, consequences and empty
states; other explanations go into tooltips or the README. `src/widgets.rs` holds every
control, and a test keeps hand-made styling out of the panels.
**Why:** Each new feature had added its own hints, badges and text sizes, until the Retouch card
explained the same action in several places. Restyling the existing cards was considered, but it
would keep every tool competing for the same column.
**Font:** Inter 4.1 Regular and SemiBold (SIL Open Font License 1.1) from the official release
<https://github.com/rsms/inter/releases/tag/v4.1>, static TTF files. Inter's own symbols in the private
use area (U+E000 to U+F8FF) are removed with fontTools, because they hide the Phosphor icons on the
same code points; a test in `src/theme.rs` checks this.

## D25 – Two optional AI models, the small one with guarded tile detail

**Decision:** Retouch offers LaMa AI (208 MB) and Small AI (MI-GAN, 30 MB) as separate removal
methods (`Method::Ai`, `Method::AiSmall`) on the same patch, comparison and undo path as Texture.
Both share the crop-wide pass plus native-tile detail. Small AI tile detail fades out from 64 px to
160 px away from the tile's real context and is clamped to 2 × the photo's own local detail
strength; LaMa tiles stay unguarded.
**Why:** The person asked to switch between both models once tiles fixed the blur. The small model is
5–7× faster on large areas but its tiles invented sharp ladder and grid lines in large holes; the
guard removed them on real photos while keeping texture next to real detail. Keeping both as methods
reuses the existing same-mask comparison instead of a separate model setting.

## D26 – The X5 is stitched with the camera's own lens calibration

**Decision:** `x5-factory-1` ("Camera-matched") is the X5 default: the lens values stored in each photo, with the
standard unified lens formula, and `seam-shift-1`, one shift across the seam per angle, half per lens, fading out over
15°. It is aligned by default; D12 still holds for all other geometries. Classic stays selectable. The shared model
only opens X5 photos that have neither other record. Saved settings got new names, so everybody starts with the new
default once.
**Why:** The camera writes its own panorama beside each DNG, which gives a reference. Against it, on six photos, the
new method scored 0.88–0.94 at the seam (Classic with alignment 0.47–0.66; 1 is identical) and was 0.02° off
over the whole picture. On the one photo measured with all three, Classic was 0.05° off and shared 1°. With exact lenses, near objects can only move across the seam, so one number per angle
is enough and nothing can bend along it.
**Stitching again:** The developed lens image stays on disk in the job folder while the photo is open. In memory it
would cost about 425 MB on top of the panorama; developing again takes 15 s or more.
**Provenance:** The meaning of the record's fields was found with the help of the open-source project
<https://github.com/rgryta/insta360-stitch>; the 288-pixel border of the RAW image and the alignment come from our own
measurements (`research/camera-reference-test`). The code is our own. The camera maker holds patents on template
matching with region expansion for this purpose; `seam-shift-1` searches a cost table for the smoothest path instead.

## D27 – The ONE X2 uses its own lens calibration too, and retouch fixes follow the picture

**Decision:** `x2-factory-1` with `seam-shift-1` is the ONE X2 default for INSP and DNG. `dual-x2-1` stays as Classic.
DNGs lack the full record, so it is derived from their compact one and a built-in record of one camera. The lens tilt that
the measured camera has gained since calibration is not corrected; the seam alignment absorbs it.
**Why:** Refitting the shared model was the plan, but the camera's own values were already in every INSP. Against two exports
of the maker's software they cut the direction error from about 0.5° to 0.1°. The exports keep the calibrated angles as well,
and the tilt belongs to one body, so correcting it would move away from the reference and could be wrong for others.
**Retouch:** A new stitching or RAW profile makes the fixes again instead of asking the person to undo them first: nobody
can know that rule, and the marks are directions that fit every stitching. Old patches are kept per picture because the
built-in fill is not repeatable to the pixel and an AI fill takes seconds.

## D28 – X5 photos open with less blue tint

**Decision:** Every X5 DNG opens with **Reduce blue tint** at 60 %, a step of the color grade on top of Natural. Natural itself
does not change. The starting value is part of the photo as opened: no "changed" dot, and Reset and Discard return to it.
**Why:** RAW photos should look right without adjusting. The cast sits on pale surfaces only, so white balance would
have shifted everything else. A brighter RAW profile was tried first; it won outdoors, but only 6 of 10 on the final photos (8 were
needed). Less blue on Natural won 10 of 10. As a grade step it can be turned off at once, without developing again.
**Command line:** `--develop` keeps 0 as default because its output is used for measurements.

## D29 – Natural reduces noise and sharpens X5 photos

**Decision:** X5 DNGs develop with Natural `x5-rt-2`: the previous settings plus RawTherapee noise reduction, capture
sharpening and an unsharp mask. The ONE X2 and the other profiles are unchanged. Balanced and Reduce blue tint accept it.
**Why:** Without them the pictures were noisy and soft. In a comparison without labels (19 details from five photos) the
strongest of three settings won 9, the others 9 together and the old Natural 1. Color and tone do not change (mean
difference of reduced panoramas at most 1 level), so the color corrections stay valid. A gentle sharpening of our own had
been rejected before as barely visible.
**Cost:** Development takes about 10 to 20 seconds longer. Stronger settings were not tried.

## D30 – Other apps get the saved file, not a temporary copy

**Decision:** "Open in another app" hands over the real JPEG after a normal save. Pano360 watches it, reloads it, compares the
metadata with what it had before, and restores on request without touching the image data. An outside change is recognized
by content: the file differs from the open `Doc::jpeg`. Pano360's own writes change both, so they never count.
**Why:** The person sees and names the one file that is edited. A copy for every handover would leave an extra file each
time. A hidden temporary file merged back into the open photo would keep the edits adjustable, but the other app would show
the wrong colors, and a new RAW profile would discard its edit. A 16-bit TIFF (about 400 MB for the X5) would add nothing,
because the stitched panorama has 8 bits per color.
**Cost:** Edits made before the handover are baked in, and the other app encodes the JPEG once more. Changed EXIF is not
merged: Restore replaces the whole EXIF block. The end of the other program says nothing, because many programs pass the file
to a window that is already open; so the file is checked once per second.

## D31 – X5 photos (INSP) keep the camera's colors and use the DNG's calibration

**Decision:** X5 INSPs (11904 × 5952) use the lens calibration of the DNG with a crop of 288 px and an enlargement of 1.107
(`Layout::lens_crop`). RAW profiles, Balanced and Reduce blue tint stay DNG-only. Leveling uses only motion samples around the
capture time, for DNGs too.
**Why:** The first version assumed the DNG's lens frame because size and records are the same; it ghosted at the seam. Comparing
pairs showed the crop, and then a match to about 0.1 px. The color corrections were measured on Natural developments only. Long
motion records left 4 of 64 DNGs unleveled (outside the window read) and tilted 2 of 11 INSPs in the first version.

## D32 – A seam shift may only jump for a clear gain

**Decision:** `seam-shift-2` charges 0.14 per position for a change of the shift between neighbors, at most 3, instead of
0.02 and at most 1. Everything else stays as in `seam-shift-1` (D26).
**Why:** Evenly spaced lines along the seam match almost as well one line further. On photo 159 that wrong match was a
little better over 5° of the seam, so the path went one floor board over and back, and the boards bulged. Where beams cross the
seam, every shift fits, and the path drifted by up to 0.6°. The camera maker's picture of the same photo has one smooth curve.
**Alternatives measured:** no limit leaves near objects narrower than about 5° doubled; 0.2 and more ignores some too;
treating nearly equal matches as equal helped photo 159 only. Numbers: [RESEARCH.md](RESEARCH.md).

## D33 – Larger seam shifts where the housing is out of view, no local corrections

**Decision:** `seam-shift-3` searches half shifts up to 4° instead of 2.4°. Within 45° of the camera's bottom the limit stays 2.4°.
One shift per angle remains; local corrections (one shift per small cell across the seam) were measured and left out.
**Why:** In a car (photo 152) the window post and the mirror need about 3°, so the right match was not in the table and both
broke at the seam. Around the bottom, one lens sees the camera's housing from 2° to 3° beyond the seam in every photo of both
cameras. With 4° everywhere the two housings matched: dark strips in hands and bent grill bars.
**Local corrections:** free ones added holes and broken patterns. Small, smooth ones looked the same as one shift per angle
and moved the similarity to the maker's picture by −0.002 (152) and +0.007 (159).
**Cost:** photo 154 has a false match at 3.5° that bends a wooden post more than before. No extra cost for large shifts
removed it without breaking the mirror in 152 again. Numbers: [RESEARCH.md](RESEARCH.md).
