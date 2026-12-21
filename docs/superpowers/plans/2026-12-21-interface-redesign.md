# Interface Redesign Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Replace the stacked cards with an icon strip and one quiet tool panel at a time, and remove explanatory text from the screen.

**Architecture:** New theme constants and a small widget module come first. Next, a shell (strip, panel host, top bar, footer) hosts the old card bodies unchanged. Then each panel is rewritten on the shared widgets in its own file. The app works after every task. A source test keeps converted files free of hand-written styling.

**Tech Stack:** Rust 2021, eframe/egui 0.38, egui-phosphor 0.15, Inter 4.1.

**Spec:** [docs/DESIGN.md](../../DESIGN.md) (decision D24). Visual reference: the clickable mockup in `../mockups/layout-c/index.html`, outside this repository. Where they differ, DESIGN.md wins.

## Global Constraints

- **Prerequisite:** the uncommitted Retouch work in `src/aimodel.rs`, `src/app.rs`, `src/app/retouch_ui.rs` and `src/retouch.rs` is finished and committed. If `git status --short` shows any of them, stop and ask.
- Find code by function name; line numbers move. All GUI text is American English and names no other software except those `AGENTS.md` allows.
- Panel note: one at a time, one sentence, at most 60 characters, only for a problem, a consequence or an empty state. Tooltip: at most 60 characters, shortcut last in parentheses. Toast: at most 40 characters plus a file name.
- At most one primary button per panel or dialog. Text buttons have no icon.
- Keep both save modes distinct, the D23 navigation rules, `--screenshot`, and the `--self-test` report shape. Step names in the report do not change.
- No behavior of saving, grading, stitching, retouching or publishing changes.
- **Finish every task with:** `cargo test`, `cargo build --release`, then `target\release\pano360.exe --self-test shots\selftest.json` (all steps `"passed": true`). Then take `--screenshot shots\now.png`, look at it, go through the DESIGN.md checklist, and commit with the given message.

## Review Focus

1. The panel closes or changes while "Hold to compare" is pressed: the picture must return to the edited version. (Task 3)
2. Settings saved by 0.6.1, with `folds` and without `panel`: they load, and every other setting is kept. (Task 3)
3. A slider has keyboard focus and the person presses an arrow key: only the slider moves, not the picture too. (Task 4)
4. Marks are pending and the person opens another panel: the marks stay, and the Retouch icon shows a blue dot. (Tasks 3 and 5)
5. A very long file name at the smallest window, 960 × 600: the name is shortened and Save stays visible. (Task 4)

## File Structure

| File | Responsibility |
| --- | --- |
| `src/theme.rs` | Constants, fonts, egui style. Old names stay until Task 10 |
| `src/widgets.rs` (new) | Every shared control. The only place besides the theme that styles anything |
| `src/app/shell.rs` (new) | `PanelId`, strip, panel host, top bar, save menu, footer, shortcuts list |
| `src/app/view_ui.rs`, `level_ui.rs`, `color_ui.rs`, `meta_ui.rs`, `street_ui.rs`, `info_ui.rs` (new) | One panel each, moved out of `src/app.rs`. `color_ui.rs` also takes `raw_card` from `raw_ui.rs` |
| `src/app/retouch_ui.rs`, `src/app/raw_ui.rs` | Keep their logic; their GUI moves to shared widgets |
| `assets/fonts/` (new) | `Inter-Regular.ttf`, `Inter-SemiBold.ttf`, `LICENSE-Inter.txt` |

---

### Task 1: Theme constants and fonts

**Files:** Modify `src/theme.rs`; create `assets/fonts/*`; test in `src/theme.rs`.

**Interfaces — Produces:**
- Colors, all `Color32`, with the values from DESIGN.md section 4: `CANVAS CHROME FIELD BUTTON HOVER LINE EDGE TRACK TEXT LABEL DIM OFF ACCENT ACCENT_HOVER FOCUS OK WARN BAD`.
- `pub fn title() -> FontId` (15 SemiBold), `heading()` (13 SemiBold), `body()` (13 Regular), `small()` (12 Regular), and `icon(size: f32) -> FontId`.
- `pub const SEMIBOLD: &str = "semibold"`, a `FontFamily::Name` registered in `apply`.
- `TOP_H 44.0`, `FOOT_H 36.0`, `PANEL_W 280.0`, `STRIP_W 48.0`, `MARGIN 20.0`, `R_CONTROL 6`, `R_POPUP 8`.

- [ ] **Step 1: Get the fonts.** Ask the person before downloading. Source: the official Inter 4.1 release ZIP on GitHub (`rsms/inter`, SIL OFL 1.1). Copy only the two static TTF files and the license. Record the source and version in `docs/DECISIONS.md` under D24.
- [ ] **Step 2: Write the failing tests** in `src/theme.rs`:

```rust
fn contrast(a: Color32, b: Color32) -> f32 // WCAG 2 relative luminance ratio, test helper

#[test]
fn text_and_controls_have_enough_contrast() {
    for (fg, bg) in [
        (TEXT, CHROME), (TEXT, BUTTON), (TEXT, HOVER), (LABEL, CHROME), (LABEL, FIELD), (LABEL, HOVER),
        (DIM, CHROME), (Color32::WHITE, ACCENT), (Color32::WHITE, ACCENT_HOVER),
    ] {
        assert!(contrast(fg, bg) >= 4.5, "{fg:?} on {bg:?}");
    }
    for fg in [TRACK, FOCUS, OK, WARN, BAD] {
        assert!(contrast(fg, CHROME) >= 3.0, "{fg:?}");
    }
}

#[test]
fn semibold_and_icons_are_installed() {
    // Run one frame with `apply` on a fresh egui::Context, then lay text out.
    // "Retouch" is wider in heading() than in body(), and the TAG icon has a glyph in both families.
}
```

- [ ] **Step 3: Run** `cargo test theme` and see both fail to compile.
- [ ] **Step 4: Implement.** Embed the fonts with `include_bytes!`. Put Inter first in `Proportional`, then the current default fonts, then Phosphor; `SEMIBOLD` uses the same fallbacks. Point the old names at the new colors so existing cards change color now: `BG = CANVAS`, `PANEL = CHROME`, `CARD = CHROME`, `BORDER = LINE`, `WEAK = DIM`, `ACCENT_DIM = HOVER`. Set the widget visuals in `apply` from the constants. Use radius 6, `FOCUS` for the focus stroke, and 2 for `slider_rail_height`.
- [ ] **Step 5: Finish the task** (see Global Constraints). Commit: `Add neutral theme constants and the Inter font`.

### Task 2: Shared widgets

**Files:** Create `src/widgets.rs`; modify `src/main.rs` (`mod widgets;`); test in `src/widgets.rs`.

**Interfaces — Produces:**

```rust
pub fn format_value(v: f64, decimals: usize, unit: &str, signed: bool) -> String;
pub fn parse_value(text: &str) -> Option<f64>;

pub struct SliderRow<'a> { /* private */ }
impl<'a> SliderRow<'a> {
    pub fn new(label: &'a str, range: RangeInclusive<f32>) -> Self; // step 1, 0 decimals, default 0
    pub fn unit(self, unit: &'a str) -> Self;
    pub fn decimals(self, n: usize) -> Self;            // also sets the step to 10^-n
    pub fn default(self, v: f32) -> Self;
    pub fn logarithmic(self) -> Self;
    pub fn track(self, colors: [Color32; 3]) -> Self;
    pub fn tip(self, tip: &'a str) -> Self;
    pub fn blocked(self, why: Option<&'a str>) -> Self; // Some = disabled, with this tooltip
    pub fn show(self, ui: &mut Ui, v: &mut f32) -> bool; // true when changed
}

pub struct Choice<'a, T> { pub value: T, pub label: &'a str, pub icon: &'a str, pub tip: &'a str, pub blocked: Option<&'a str> }
pub fn segmented<T: Copy + PartialEq>(ui: &mut Ui, value: T, items: &[Choice<T>]) -> Option<T>; // the clicked one
pub fn tiles<T: Copy + PartialEq>(ui: &mut Ui, value: Option<T>, items: &[Choice<T>]) -> Option<T>;
pub fn dropdown<T: Copy + PartialEq>(ui: &mut Ui, label: &str, value: T, items: &[Choice<T>]) -> Option<T>;

pub enum Kind { Primary, Secondary, Quiet }
pub fn button(ui: &mut Ui, kind: Kind, text: &str, width: f32, tip: &str, blocked: Option<&str>) -> Response; // width 0 = fit
pub fn icon_button(ui: &mut Ui, icon: &str, tip: &str, on: bool, blocked: Option<&str>) -> Response;
pub fn checkbox(ui: &mut Ui, on: &mut bool, label: &str, tip: &str) -> Response;

pub enum State { Ok, Warn, Bad }
pub fn header(ui: &mut Ui, title: &str, right: impl FnOnce(&mut Ui)); // `right` is laid out right to left
pub fn section(ui: &mut Ui, title: Option<&str>, add: impl FnOnce(&mut Ui)); // draws the line above, except first in a panel
pub fn fold_section(ui: &mut Ui, open: &mut bool, title: &str, add: impl FnOnce(&mut Ui));
pub fn value_row(ui: &mut Ui, label: &str, value: &str);
pub fn status(ui: &mut Ui, state: State, text: &str, detail: Option<&str>);
pub fn note(ui: &mut Ui, text: &str); // debug_assert: at most 60 characters
pub fn progress(ui: &mut Ui, text: &str, fraction: Option<f32>, can_cancel: bool) -> bool; // true = Cancel clicked
```

- [ ] **Step 1: Write the failing tests.** Drive real frames with `egui::Context::default().run_ui(RawInput { .. }, ..)` and `theme::apply`. Send pointer events at the `Rect` a widget reports. Below, empty braces mean: write the body so that it asserts what the name and the comment say.

```rust
#[test]
fn values_show_sign_and_unit() {
    assert_eq!(format_value(3.0, 0, "°", true), "+3°");
    assert_eq!(format_value(-28.0, 0, "°", true), "−28°");
    assert_eq!(format_value(0.0, 0, "°", true), "0°");
    assert_eq!(format_value(-0.04, 1, "°", true), "0.0°"); // no "−0.0"
    assert_eq!(format_value(44.0, 0, " px", false), "44 px");
}

#[test]
fn typed_values_are_understood() {
    assert_eq!(parse_value("−28°"), Some(-28.0));
    assert_eq!(parse_value("+1,5"), Some(1.5));
    assert_eq!(parse_value("44 px"), Some(44.0));
    assert_eq!(parse_value("abc"), None);
}

#[test] fn double_click_on_a_slider_restores_its_default() {}      // value 60, default 14 → 14
#[test] fn double_click_on_the_label_restores_the_default() {}     // value 60, default 14 → 14
#[test] fn typed_value_is_clamped_to_the_range() {}                // "999" in 0..=100 → 100
#[test] fn blocked_button_ignores_clicks() {}                      // blocked: Some("Why") → clicked() is false
#[test] fn blocked_choice_is_not_returned() {}                     // click on it → None
#[test] fn four_tiles_fit_the_panel_width() {}                     // labels Move/Brush/Eraser/Clone in 240 points, no overlap
#[test] fn icon_button_name_drops_the_shortcut() {}                // AccessKit label of "Undo (Ctrl+Z)" is "Undo"
```

- [ ] **Step 2: Add the style guard**, also in `src/widgets.rs`. Later tasks add their files to `CONVERTED`.

```rust
/// Files whose interface uses only shared widgets and theme constants (docs/DESIGN.md, section 4).
const CONVERTED: &[(&str, &str)] = &[];

#[test]
fn converted_files_do_not_style_by_hand() {
    for (name, src) in CONVERTED {
        let code = src.split("#[cfg(test)]").next().unwrap();
        for banned in ["RichText", "Color32::from_rgb(", "FontId::", "egui::Slider", "egui::Button", "corner_radius(", "theme::hint", "theme::badge", ".small_button("] {
            assert!(!code.contains(banned), "{name} uses {banned}; add a widget to src/widgets.rs instead");
        }
    }
}
```

- [ ] **Step 3: Run** `cargo test widgets` and see the tests fail.
- [ ] **Step 4: Implement.** `SliderRow` is an `egui::Slider` with `show_value(false)`, `HandleShape::Circle` and no trailing fill, under a label and a frameless `DragValue`. Keep `clip::number_menu` on the value. Paint a colored track as a gradient mesh behind a transparent rail. Every `blocked` reason uses `on_disabled_hover_text`. Name controls for AccessKit through `Response::widget_info`.
- [ ] **Step 5: Finish the task.** Commit: `Add shared interface widgets and a style guard`.

### Task 3: Icon strip and one panel at a time

**Files:** Create `src/app/shell.rs`; modify `src/app.rs` (`Settings`, `Folds`, `HudSeen`, `ui`, `side_panel`, `auto_tick`, `self_test_step`), `src/app/raw_ui.rs`, `src/app/retouch_ui.rs`, `src/theme.rs` (`fold_card`).

**Interfaces — Produces:**

```rust
#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug, Default)]
pub(super) enum PanelId { #[default] View, Color, Level, Retouch, Metadata, StreetView, Info }
impl PanelId { pub const ALL: [PanelId; 7]; pub fn title(self) -> &'static str; pub fn icon(self) -> &'static str; }

#[derive(PartialEq, Debug)] pub(super) enum Dot { None, Missing, Changed }
pub(super) struct Marks { pub meta: Status, pub meta_edited: bool, pub color: bool, pub level: bool, pub retouch: bool, pub pending_marks: bool }
pub(super) fn dot(panel: PanelId, m: &Marks) -> Dot;
pub(super) fn after_click(open: bool, current: PanelId, clicked: PanelId) -> (bool, PanelId);

impl App {
    pub(super) fn open_panel(&mut self, p: PanelId); // opens it and runs leave_panel when the panel changes
    fn leave_panel(&mut self);  // compare = false, compare_balanced = false, profile_compare = None, retouch tool = Look, before = off
    fn strip(&mut self, ui: &mut Ui);
    fn panel_host(&mut self, ui: &mut Ui);
}
```

`Settings` gets `panel: PanelId` and `sections: Sections`, and keeps `show_panel` as "a panel is open". `Sections { adjust, look, all_tags: bool }` defaults to `adjust: true` and the others `false`. `Folds` is removed. `HudSeen` keeps `file_name`, `view_readout`, `save_section` and gets `panel: Option<PanelId>`.

Titles and icons: View `CAMERA`, Color `PALETTE`, Recenter & level `ARROWS_CLOCKWISE`, Retouch `BANDAIDS`, line, 360° metadata `TAG`, Street View `MAP_TRIFOLD`, and at the bottom File info `INFO`.

- [ ] **Step 1: Write the failing tests** in `src/app/shell.rs`:

```rust
#[test]
fn clicking_the_open_tool_closes_it() {
    assert_eq!(after_click(true, PanelId::Color, PanelId::Color), (false, PanelId::Color));
    assert_eq!(after_click(true, PanelId::Color, PanelId::View), (true, PanelId::View));
    assert_eq!(after_click(false, PanelId::Color, PanelId::Color), (true, PanelId::Color));
}

#[test]
fn dots_show_missing_and_changed() {
    let m = Marks { meta: Status::Missing, meta_edited: false, color: true, level: false, retouch: false, pending_marks: true };
    assert_eq!(dot(PanelId::Metadata, &m), Dot::Missing);
    assert_eq!(dot(PanelId::Color, &m), Dot::Changed);
    assert_eq!(dot(PanelId::Level, &m), Dot::None);
    assert_eq!(dot(PanelId::Retouch, &m), Dot::Changed); // pending marks count
    assert_eq!(dot(PanelId::Metadata, &Marks { meta_edited: true, ..m }), Dot::Changed);
}

#[test]
fn settings_from_0_6_1_still_load() {
    let old = r#"{"keep_backup":false,"quality":88,"show_panel":true,"folds":{"file":true,"color":false}}"#;
    let s: Settings = serde_json::from_str(old).unwrap();
    assert!(!s.keep_backup && s.quality == 88 && s.show_panel && s.panel == PanelId::View);
}
```

- [ ] **Step 2: Run** `cargo test shell` and see it fail.
- [ ] **Step 3: Implement the shell.** In `ui`, add the strip as the outermost right panel (`STRIP_W`), then the tool panel (`PANEL_W`) when `show_panel`. `panel_host` draws the save bar as today, then `header`, then the matching old card body in a scroll area with one scroll position per panel. Until it is rewritten, Color hosts `raw_card` and `color_card`, and Metadata hosts `metadata_card` and `start_view_card`. Turn `fold_card` into `card_body`, which draws only the body. The accessible name of a strip button adds `, missing` or `, changed`.
- [ ] **Step 4: Replace every `folds` use.** `retouch_painting` checks `show_panel && panel == PanelId::Retouch`. Screenshot scenes and self-test phase 40 call `open_panel(PanelId::Retouch)`. Remove the top bar's side-panel button. Pending marks and their overlay stay when the panel changes.
- [ ] **Step 5: Update the self-test `hud` step.** Open each `PanelId::ALL` entry for 3 frames and require `hud.panel == Some(id)`. Add to the same step: set `compare = true` on Color, open View, and require `compare == false`. The detail lists missing panels by title.
- [ ] **Step 6: Finish the task.** Commit: `Show one tool panel at a time with an icon strip`.

### Task 4: Top bar, save menu and footer

**Files:** Modify `src/app/shell.rs`, `src/app.rs` (move `top_bar`, `status_bar`, `quality_controls`; remove the save bar and `view_toolbar`), `src/app/raw_ui.rs` (`compare_banner`).

**Interfaces — Produces:**

```rust
#[derive(Clone, Copy, PartialEq, Debug)] pub(super) enum SaveKind { Nothing, NewFile, Metadata, Pixels }
pub(super) fn save_text(k: SaveKind) -> &'static str;
pub(super) fn short_name(name: &str, max_chars: usize) -> String; // keeps the extension
impl App { pub(super) fn save_kind(&self) -> SaveKind; }
```

- [ ] **Step 1: Write the failing tests:**

```rust
#[test]
fn footer_names_the_save_mode() {
    assert_eq!(save_text(SaveKind::Nothing), "");
    assert_eq!(save_text(SaveKind::NewFile), "Unsaved: writes a new JPEG");
    assert_eq!(save_text(SaveKind::Metadata), "Unsaved: metadata only, lossless");
    assert_eq!(save_text(SaveKind::Pixels), "Unsaved: re-encodes JPEG");
}

#[test]
fn long_names_keep_their_extension() {
    assert_eq!(short_name("short.jpg", 20), "short.jpg");
    let s = short_name("a_very_long_panorama_file_name.jpg", 20);
    assert!(s.chars().count() <= 20 && s.ends_with(".jpg") && s.contains('…'));
}
```

- [ ] **Step 2: Run** `cargo test shell` and see them fail.
- [ ] **Step 3: Build the top bar**, left to right: Open, Previous, Next, name, `3 / 12`; centered `360°` / `Flat`; Undo, Redo, line, Export, Keyboard shortcuts, Settings; then `Save` with a joined arrow button. All but Save and the view switch are icon buttons. RAW and INSP documents show `Save as…`. Save's reasons when blocked: `Nothing to save`, `Wait until the current job ends`.
- [ ] **Step 4: Build the save menu:** heading `JPEG quality`, `Same as original` with the value at the right, `Custom` with a slider row and `Full color detail (4:4:4)`; line; `Keep .bak backup`; line; `Save as copy…`; `Discard changes`. The note `Only used when the picture changes.` shows unless the save kind is `Pixels` or `NewFile`. Keep the "lower than the original" warning as a `Warn` status.
- [ ] **Step 5: Build the footer:** heading, tilt, field of view at the left (`Heading 332°  Tilt −3°  View 95°`); the save text; then Horizon guides, Reset view, Full screen. Remove all hints. Put the shortcuts from the README into the shortcuts popup as value rows.
- [ ] **Step 6: Remove** the save bar, `view_toolbar`, `toolbar_rect` and `compare_banner`. The frame choice stays in the View panel.
- [ ] **Step 7: Fix arrow keys.** In `handle_global_input`, skip arrow and plus/minus navigation while `ctx.memory(|m| m.focused())` is `Some`. A press on the picture gives up focus. Self-test phase 2: focus the field-of-view slider, hold Right, and fail the step `move: arrow keys` if the yaw changed. Then clear the focus and run the existing check.
- [ ] **Step 8: Check the smallest window.** Store the Save button's rectangle in `HudSeen`. In the `hud` step, resize to 960 × 600 with a 60-character file name in `top_bar`, require the rectangle to lie inside `content_rect`, then restore 1280 × 760. The guard in `ui` that restores the size below 900 points still applies.
- [ ] **Step 9: Finish the task**, and also save, save a copy, discard and undo by hand on the demo file. Commit: `Move saving to the top bar and view state to the footer`.

### Task 5: Retouch panel

**Files:** Modify `src/app/retouch_ui.rs` (`retouch_card`, `retouch_method_ui`, `retouch_comparison_ui`, `compact_selectable`), `src/app.rs` (Delete key); `src/widgets.rs` (`CONVERTED`).

**Interfaces — Produces:** `fn retouch_panel(&mut self, ui: &mut Ui)`, `fn cancel_fix(&mut self)`, and:

```rust
pub(super) enum RemoveStep { MarkFirst, Download(Model), Downloading(Model), Remove, Running }
pub(super) fn remove_step(method: Method, has_marks: bool, model_ready: bool, downloading: bool, running: bool) -> RemoveStep;
```

- [ ] **Step 1: Write failing tests** for `remove_step`: `Running` wins over all; a missing model gives `Download` even without marks; a running download gives `Downloading`; Texture never asks for a download; no marks gives `MarkFirst`; otherwise `Remove`.
- [ ] **Step 2: Run** `cargo test retouch` and see them fail.
- [ ] **Step 3: Build the panel** with exactly this content:

| Section | Control | Text and tooltip |
| --- | --- | --- |
| Header | Trash icon | `Clear marks (Delete)`; blocked: `No marks yet` |
| (none) | Tiles | Move `Look around (hold Space)` · Brush `Mark what to remove` · Eraser `Take marks back` · Clone `Alt+click picks what to copy` |
| (none) | Slider | `Size`, ` px`, default `BRUSH_DEFAULT`, logarithmic; hidden for Move |
| Tripod | Slider | `Radius`, `°`, default `NADIR_DEFAULT_DEG` |
| Tripod | Secondary button | `Mark tripod`, `Look down and mark the ground below`: runs `look_down`, then `mark_nadir`, then selects Move |
| Remove with | Segmented | Texture `Instant. Best for grass, sand and water` · LaMa AI `Slower. Best for lines and edges` · Small AI `A few seconds. Softer on lines` |
| Remove with | Primary button | `Remove`, or `Download (208 MB)` / `Download (30 MB)` from `Model::mb`; blocked: `Mark an area first` |
| Compare | Segmented, only after a removal | `Before`, then the three methods. A method without its model is blocked: `Download its model first` |

- [ ] **Step 4: Notes**, first match only: no marks and Move, `Pick Brush, then paint over what to remove.`; no marks and Brush, `Paint over what you want to remove.`; Clone without a source, `Alt+click the area to copy from.` None of them shows once a removal exists.
- [ ] **Step 5: Progress.** While a repair or download runs, `progress` replaces the primary button. `cancel_fix` drops the receiver and keeps the marks. The worker ends by itself and its result is ignored, so a `FixAction::Rebuild` job offers no Cancel, because `retouch_sync` would start it again. Self-test: after the existing Texture check, start a repair, cancel it, and require unchanged fixes and marks that are still there.
- [ ] **Step 6: Move out:** removing a downloaded model and the model credits go to Settings now, as plain rows (`Model::credit()`). Task 9 styles them.
- [ ] **Step 7: Keep marks safe.** Delete clears marks only while the Retouch panel is open. With another panel open, marks, overlay and blue dot stay.
- [ ] **Step 8:** Add `retouch_ui.rs` to `CONVERTED`, moving `MARK_COLOR` to the theme. **Finish the task**, including the scenes `PANO360_SCREENSHOT_SCENE=retouch` and `retouch_ai`. Commit: `Retouch: simplify the panel and move explanations to tooltips`.

### Task 6: View and Recenter & level panels

**Files:** Create `src/app/view_ui.rs`, `src/app/level_ui.rs`; modify `src/app.rs` (remove `view_card`, `lens_guide`, `lens_look`, `aspect_menu`, `recenter_card`, `angle_row`), `src/widgets.rs`.

**Interfaces — Produces:** `fn view_panel(&mut self, ui: &mut Ui)`, `fn level_panel(&mut self, ui: &mut Ui)`.

- [ ] **Step 1: View.** Header: Reset view (R). Tiles: the four `LENSES` with `Dewarp`, `Wide`, `Fisheye`, `Planet`; tooltips `Straight lines (1)`, `Gentle curve (2)`, `Strong curve (3)`, `Little planet, looking down (4)`. Sliders: Field of view (default 90°) and Distortion (2 decimals). Section `Direction`: Pan, Tilt, Rotate. Last section: drop-down `Frame` with `Aspect::ALL`. Remove the planet card with its square-frame and flip tips; the Frame drop-down and the Tilt slider cover both.
- [ ] **Step 2: Level.** Header: Reset. Sliders Turn ±180°, Tilt ±45°, Roll ±45°, 1 decimal. Secondary button `Center on current view`, tooltip `Make this direction the image center`. Blocked reasons: Turn `Needs a full 360° panorama`, Tilt and Roll `Needs a full 360 × 180° panorama`. Remove the resampling and snapping hints; make sure `docs/MECHANICS.md` or the README describes both.
- [ ] **Step 3: Check** that changing Tilt or Roll still turns on the horizon guides, and that one slider drag is one undo step. Extend the self-test step `level + custom quality` with one tap of Ctrl+Z after a slider drag, requiring Roll back at 0.
- [ ] **Step 4:** Add both files to `CONVERTED`. **Finish the task.** Commit: `View and level: use shared sliders and tiles`.

### Task 7: Color panel

**Files:** Create `src/app/color_ui.rs`; modify `src/app.rs` (remove `color_card`, `grade_row`; move the LUT functions), `src/app/raw_ui.rs` (move `raw_card`), `src/widgets.rs`.

**Interfaces — Produces:** `fn color_panel(&mut self, ui: &mut Ui)`. It keeps setting `self.compare` and `self.compare_balanced` every frame it is drawn.

- [ ] **Step 1: Header:** eye icon `Hold to compare` (pointer or Space), blocked `No color changes yet`; Reset color.
- [ ] **Step 2: RAW section** (developed DNG only, first): drop-down `Profile` with the eligible profiles, each profile's help as its tooltip and the `eligible` error as its blocked reason. Choosing another one shows the secondary button `Develop again` with the note `Takes as long as opening the photo.`, or `Switch back` without a note when the kept development is usable. Checkbox `Balanced`, tooltip `Adjusts hues for this camera`, with slider `Amount` (`%`, default 50). After a switch: segmented `Compare` with the two profile names; clicking the active one ends it.
- [ ] **Step 3: Base section:** drop-down `Preset` (`grade::presets()`; `Custom` when none matches), slider `Enhance` 0 to 100.
- [ ] **Step 4: Fold section `Adjust`:** the ten `ADJUST_FIELDS` in their order. Colored tracks: Temperature blue to yellow, Tint green to magenta, Saturation gray to red. Shorten the tooltips in `src/grade.rs` to 60 characters. Move removed facts, such as ±100 = ±2 stops, to `docs/GRADING.md` if they are not there yet.
- [ ] **Step 5: Fold section `Look`:** the look's name as a value row and slider `Amount` when loaded; secondary buttons `Load…` (`Use a .cube file as the look`) and `Save…` (`Save these colors as a .cube file`); quiet `Remove` when loaded.
- [ ] **Step 6: Bypass switches.** The on/off boxes for Enhance, Adjust and Look go; Hold to compare and Reset replace them. The fields `enhance_on`, `adjust_on` and `look_on` stay in `Grade`, because the self-test and Balanced use them. Moving a slider of a group turns that group on, and so does loading a look.
- [ ] **Step 7:** Add a unit test for Step 6 (`enhance_on = false`, move Enhance, expect it on). Add `color_ui.rs` to `CONVERTED`. **Finish the task**, and run the self-test with a DNG as well if a RAW engine and a test file are available; if not, say so. Commit: `Color: one panel for RAW profile, adjustments and look`.

### Task 8: Metadata, Street View and File info panels

**Files:** Create `src/app/meta_ui.rs`, `src/app/street_ui.rs`, `src/app/info_ui.rs`; modify `src/app.rs`, `src/app/raw_ui.rs` (`raw_info`), `src/widgets.rs`.

**Interfaces — Produces:** `meta_panel`, `street_panel`, `info_panel`, each `fn(&mut self, ui: &mut Ui)`.

- [ ] **Step 1: Metadata.** One status: `Ready`; `Missing` with detail `Viewers show this as a flat photo.`; `Incomplete` with one detail line per problem; `Added on save`; `Removed on save`. Primary `Add 360° metadata` or `Repair 360° metadata`, only when needed; secondary `Revert` while a change is pending. Section `Starting view`: value rows Heading (`Image center` when unset) and Tilt; secondary `Use current view`; icons `Show starting view` and `Clear starting view`. Fold section `All tags`: `gpano_editor` with body-size rows, then quiet `Remove 360° tags`.
- [ ] **Step 2: Street View.** `sv_checks` keeps its logic. Show only `Warn` and `Block` entries as statuses, or `Ready to publish` when there are none. Value rows Location (with the map icon), Heading, Taken. Section with value row `Google account`: `Connected` with quiet `Sign out`, or `Not connected` with quiet `Setup` when a client exists. One primary: `Connect Google account…`, or `Publish…` blocked with `Solve the problems above`. After publishing: status `Published`, quiet `Open in Google Maps`, value row `Photo ID` with a copy icon.
- [ ] **Step 3: Shorten check texts** to 60 characters, title and detail each. Keep the instruction in the detail, such as `Add a location, then reopen the photo.`
- [ ] **Step 4: File info.** Value rows Name, Dimensions, Size, Shape (`2:1, full sphere`, or a `Warn` status `Partial panorama`), Quality, Camera, Taken. For RAW and INSP add Developed with, Profile, Balanced, Stitched with (including `experimental`), Seam alignment. The horizon warning becomes a `Warn` status: `Horizon may tilt`, detail `Fix it under Recenter & level.`
- [ ] **Step 5:** Add the three files to `CONVERTED`. **Finish the task**, checking that `street view checks` still passes. Commit: `Metadata, Street View and file info: show state, not explanations`.

### Task 9: Dialogs, start screen, progress and messages

**Files:** Modify `src/app.rs` (`export_dialog`, `sv_setup_dialog`, `sv_confirm_dialog`, `confirm_dialog`, `empty_state`, `toast`, `viewer`), `src/app/raw_ui.rs` (`settings_dialog`, `engine_dialog`, `develop_card`, `switch_card`), `src/widgets.rs`.

**Interfaces — Produces:** `widgets::dialog(ctx: &Context, id: &str, title: &str, width: f32, add: impl FnOnce(&mut Ui)) -> bool` (true = Esc pressed); `Toast { sticky: bool, .. }`.

- [ ] **Step 1: Dialogs.** Move all six to `dialog`: title, choices, then Cancel and one primary named after the action (`Export`, `Publish`, `Save`, `Download (… MB)`). Settings has only a secondary `Close`. The publish dialog keeps `The photo becomes public under your Google account.` The engine dialog keeps the download size and that RawTherapee is separate GPL-3.0 software.
- [ ] **Step 2: Settings sections:** RAW processing, Stitching, AI models (state, size, `Remove`), Credits. Credits list RawTherapee with its source link, both `Model::credit()` lines, Inter (SIL OFL 1.1) and Phosphor Icons (MIT). Other explanations move to the README unless it already has them.
- [ ] **Step 3: Progress over the picture:** the develop, switch and busy overlays use `widgets::progress`, with Cancel where canceling exists today. Leave out the comments on what the person can do meanwhile.
- [ ] **Step 4: Toasts.** Radius 8, no icon in the text, `CHROME` fill. Errors stay until clicked, until Esc, or until another toast replaces them. Go through every `self.toast(` call and shorten it to 40 characters plus a file name or system error.
- [ ] **Step 5: Start screen:** title `Open a 360° panorama`, one line `Drop a JPEG, INSP or DNG here`, primary `Open…`. No panel and no "How it works" card; the strip is disabled without a document, except that Settings stays reachable in the top bar.
- [ ] **Step 6: Finish the task**, opening every dialog by hand and closing each with Esc. Commit: `Use one dialog style and shorter messages`.

### Task 10: Remove the old style and update the documents

**Files:** Modify `src/theme.rs`, `src/widgets.rs`, `src/app.rs`, `README.md`, `CHANGELOG.md`, `docs/DESIGN.md`, `docs/ARCHITECTURE.md`, `docs/STATUS.md`, `docs/ROADMAP.md`, `docs/MECHANICS.md`, `mechanics.json`, `docs/pano360.png`.

- [ ] **Step 1: Delete** `card`, `card_body`, `badge`, `hint`, `primary`, `secondary`, `tool_text`, `bar_button`, `tool_toggle`, `icon_button`, `tool_divider` and the old color names from `src/theme.rs`. The compiler finds leftovers.
- [ ] **Step 2: Extend the guard** to `shell.rs` and `raw_ui.rs`. For `src/app.rs`, ban `RichText`, `theme::hint` and `Color32::from_rgb(`; painting over the picture may keep `FontId` through the theme functions.
- [ ] **Step 3: Keyboard pass.** With Tab, Enter, Space, arrows and Esc only: open each panel, change one slider, add metadata, save a copy, export. The focus ring is visible at each stop. Fix what fails, and record what was tried in `docs/STATUS.md`.
- [ ] **Step 4: Documents.** README: new layout, what moved, and the explanations taken off the screen (how to paint and navigate, method differences, both save modes). CHANGELOG under `### Changed`, in the person's terms. DESIGN.md: remove section 6 and the "Status" paragraph. ARCHITECTURE: source map. ROADMAP: remove 2c. MECHANICS and `mechanics.json`: any interface number they list. Refresh `docs/pano360.png` with `--screenshot`.
- [ ] **Step 5: Finish the task.** Commit: `Finish the interface redesign and update the documents`. Then offer the person a release; do not publish without their approval.
