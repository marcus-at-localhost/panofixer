# Open in Another App Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Open the current panorama in a registered program, reload it after that program saves, and report and restore lost metadata.

**Architecture:** Two new modules without interface code: `metaloss.rs` compares and restores JPEG metadata, `otherapps.rs` holds the program list, starts a program and watches a file. `src/app/open_in_ui.rs` connects them to `App`. Handing over reuses the existing save path through a new `Action::OpenIn`; coming back reuses `start_load`.

**Tech Stack:** Rust, eframe/egui 0.38, rfd, regex, serde. No new dependency.

**Spec:** [Open in another app and come back](../specs/2026-12-26-open-in-other-app-design.md)

## Global Constraints

- No temporary or hidden picture files. DNG and INSP files are never written.
- Never overwrite an outside edit, or discard an edit in Pano360, without asking.
- Restoring metadata keeps the image data (`Jpeg::rest`) byte for byte.
- A new JPEG from a DNG or INSP keeps quality 95 and full color detail (`rawjob::OUTPUT_QUALITY`).
- Follow `docs/DESIGN.md`: shared widgets only, at most one primary button per panel or dialog, no notes.
- American English. Never name another program in the interface, documentation, comments or tests.
- Debug builds only. Do not copy anything to `dist/`. Commit to `main` after every task.
- Commit messages end with the attribution line that the session gives.

## Review Focus

1. **Ctrl+S right after the other program saved**, before the watch notices: Save must not overwrite the outside edit (Task 4).
2. **A slow save:** size and time stand still while the JPEG is incomplete. It is not loaded (Task 2).
3. **A relative path, spaces or umlauts:** the program gets one absolute path without the `\\?\` prefix, which many programs reject (Task 2).
4. **Painted retouch marks that are not removed yet** when the reload arrives: Pano360 asks first (Task 4).
5. **Tags added in Pano360 after the first return**, then dropped by the next outside save: they count as lost (Task 1).

## Decisions made while planning

- "Own" changes are recognized by content, not by bookkeeping: a change is an outside change only if the parsed file differs from `Doc::jpeg`. This covers own saves, Restore and the Street View marker, which a worker thread in `streetview.rs` writes.
- The program starts after the saved JPEG is loaded. `after_open` drops error messages when a photo opens, so an earlier start would hide its own error.
- The section gets a quiet `Dismiss` button. Without it, the red dot would stay all session for metadata removed on purpose.

## Files

| File | Change |
| --- | --- |
| `src/metaloss.rs` (new) | Metadata before and after, losses, restore |
| `src/otherapps.rs` (new) | `OtherApp`, start a program, watch a file |
| `src/app/open_in_ui.rs` (new) | Menu, dialogs, Settings section, lost section, poll, self-test phases |
| `src/jpeg.rs`, `src/exif.rs` | Small helpers for the above |
| `src/app.rs` | Settings fields, `Action::OpenIn`, state, hooks in load and save, shortcut |
| `src/app/shell.rs`, `meta_ui.rs`, `raw_ui.rs` | Top bar icon, dot, `save_now`; section calls |
| `src/widgets.rs` | `name_row`; add `open_in_ui.rs` to `CONVERTED` |
| `src/svmark.rs` | Use the shared backup helper |

---

### Task 1: Compare and restore metadata

**Files:**
- Create: `src/metaloss.rs` (tests inside); register the module in `src/main.rs`
- Modify: `src/jpeg.rs`, `src/exif.rs`

**Interfaces:**
- Consumes: `gpano::{read, write, GPano::repaired}`, `svmark::{read, write}`, `exif::{read, camera, build_exif_for}`.
- Produces:
  - `jpeg.rs`: `Segment` and `Jpeg` derive `PartialEq`; `Jpeg::exif(&self) -> Option<&[u8]>`; `Jpeg::set_exif(&mut self, data: Vec<u8>)`; `Jpeg::has_icc(&self) -> bool`; `Jpeg::is_complete(&self) -> bool`
  - `exif.rs`: `pub fn make_upright(exif: &mut [u8])` sets an existing orientation tag (0x0112) to 1 in place
  - `metaloss.rs`: `enum Kind { Tags360, Location, Taken, Camera, StreetView, OtherXmp, Profile }`, `Kind::label(self) -> &'static str`, `struct Loss { kind: Kind, fixable: bool }`, `struct Before`, `Before::of(&Jpeg, w: u32, h: u32) -> Before`, `Before::absorb(&mut self, saved: &Jpeg, w: u32, h: u32, tags_removed: bool)`, `Before::losses(&self, now: &Jpeg, w: u32, h: u32) -> Vec<Loss>`, `Before::restore(&self, now: &Jpeg, w: u32, h: u32) -> Result<Jpeg, String>`

**Rules the signatures do not show**
- `Before` stores each part on its own: EXIF bytes, XMP text, GPano values, Street View marker, ICC flag, size. `absorb` replaces a part when the saved file has it and otherwise keeps the old one; `tags_removed` clears the GPano part, also inside the stored XMP.
- Presence: GPano `Found::any`; `PhotoInfo::gps` and `taken` (they already fall back to XMP); `exif::camera`; `svmark::read`.
- `OtherXmp` is lost only when the whole packet is gone **and** the old one had a property outside the prefixes `GPano`, `Pano360SV`, `rdf`, `x`, `xml`, `xmlns`. A packet with only our own tags must not be reported twice.
- `restore`: start from the current XMP, or the old packet if there is none. Write GPano back only if the size is equal; if it differs, strip GPano from an old packet. Then write the marker. If Location, Taken or Camera is lost, put the whole old EXIF block back after `make_upright`. Never touch ICC.
- `fixable` is true when the loss is gone from the result of `restore`. No second rule set.
- `is_complete`: `rest` contains the bytes `FF D9`. Trailing data after them is allowed.

Labels, exact: `360° tags`, `Location`, `Date taken`, `Camera`, `Street View link`, `Other XMP data`, `Color profile`.

- [x] **Step 1: Write the failing tests** in `src/metaloss.rs`. Helper `full()` builds a 64 × 32 JPEG with `build_exif_for("Insta360", "X5", …)` including GPS and date, XMP with `xmp:Rating="4"`, GPano tags, a marker, and an `ICC_PROFILE\0` segment. `bare()` is a different 64 × 32 picture without metadata.

```rust
fn kinds(l: &[Loss]) -> Vec<Kind> { l.iter().map(|x| x.kind).collect() }

#[test]
fn everything_dropped_is_reported_and_restored_except_the_profile() {
    let (old, new) = (full(), bare());
    let b = Before::of(&old, 64, 32);
    use Kind::*;
    assert_eq!(kinds(&b.losses(&new, 64, 32)), [Tags360, Location, Taken, Camera, StreetView, OtherXmp, Profile]);
    let fixed = b.restore(&new, 64, 32).unwrap();
    assert_eq!(fixed.rest, new.rest);
    assert!(!fixed.has_icc());
    let left = b.losses(&fixed, 64, 32);
    assert_eq!((kinds(&left), left[0].fixable), (vec![Profile], false));
}

#[test]
fn nothing_lost_reports_nothing() {
    assert!(Before::of(&full(), 64, 32).losses(&full(), 64, 32).is_empty());
    assert!(Before::of(&bare(), 64, 32).losses(&bare(), 64, 32).is_empty());
}

#[test]
fn changed_values_and_added_xmp_survive() {
    // `new` has its own packet with dc:subject="kept" and no GPano.
    let mut new = bare();
    new.set_xmp(Some(&packet(r#"dc:subject="kept""#))).unwrap();
    let b = Before::of(&full(), 64, 32);
    assert!(!kinds(&b.losses(&new, 64, 32)).contains(&Kind::OtherXmp));
    let x = b.restore(&new, 64, 32).unwrap().xmp().unwrap();
    assert!(x.contains(r#"dc:subject="kept""#) && gpano::read(Some(&x)).any() && svmark::read(Some(&x)).is_some());
}

#[test]
fn a_new_size_gets_no_old_360_tags() {
    let b = Before::of(&full(), 64, 32);
    let l = b.losses(&bare(), 32, 16);
    assert!(l.iter().any(|x| x.kind == Kind::Tags360 && !x.fixable));
    assert!(!gpano::read(b.restore(&bare(), 32, 16).unwrap().xmp().as_deref()).any());
}

#[test]
fn only_our_own_tags_are_not_reported_twice() {
    let mut old = bare();
    old.set_xmp(gpano::write(None, Some(&GPano::suggest(64, 32))).as_deref()).unwrap();
    assert_eq!(kinds(&Before::of(&old, 64, 32).losses(&bare(), 64, 32)), [Kind::Tags360]);
}

#[test]
fn tags_added_or_removed_here_later_move_the_baseline() {
    let mut b = Before::of(&bare(), 64, 32);
    b.absorb(&full(), 64, 32, false);
    assert!(kinds(&b.losses(&bare(), 64, 32)).contains(&Kind::Tags360));
    b.absorb(&bare(), 64, 32, true);
    let k = kinds(&b.losses(&bare(), 64, 32));
    assert!(!k.contains(&Kind::Tags360) && k.contains(&Kind::Location));
}
```

In `src/jpeg.rs`: `is_complete` is true for `sample_jpeg()`, true with `b"trailer"` appended, false when `rest` is cut to half. In `src/exif.rs`: a TIFF with orientation 6 reads 1 through `camera_tags` after `make_upright`, and data without the tag stays unchanged.

- [x] **Step 2: Run** `cargo test metaloss` – expected: does not compile, the items are missing.
- [x] **Step 3: Implement** the interfaces above. `set_exif` replaces the EXIF segment or inserts one after the JFIF header.
- [x] **Step 4: Run** `cargo test` – expected: all pass.
- [x] **Step 5: Commit** `Compare and restore JPEG metadata after an outside edit`

---

### Task 2: Program list, start and file watch

**Files:**
- Create: `src/otherapps.rs` (tests inside); register the module in `src/main.rs`
- Modify: `src/app.rs` (`Settings`)

**Interfaces:**
- Consumes: `Jpeg::parse`, `Jpeg::is_complete`.
- Produces:
  - `#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)] struct OtherApp { pub name: String, pub path: PathBuf }`
  - `OtherApp::label(&self) -> String` (the name, or the file stem when the name is blank), `OtherApp::installed(&self) -> bool`
  - `fn add(list: &mut Vec<OtherApp>, exe: PathBuf)`: the name is the file stem; a path already listed is not added again (ignore case)
  - `fn preferred<'a>(list: &'a [OtherApp], last: Option<&Path>) -> Option<&'a OtherApp>`: the one used last if it is still listed, else the first
  - `fn command(app: &OtherApp, photo: &Path) -> std::io::Result<Command>`, `fn launch(app: &OtherApp, photo: &Path) -> Result<(), String>`
  - `const POLL: Duration = Duration::from_secs(1)`; `struct Watch { pub path: PathBuf, .. }`, `Watch::start(path: PathBuf, wake: impl Fn() + Send + 'static) -> Watch`, `Watch::seen(&self) -> bool`; dropping it ends the thread
  - `Settings { other_apps: Vec<OtherApp>, last_app: Option<PathBuf> }`, both empty by default

**Rules the signatures do not show**
- `command` uses `std::path::absolute`, not `canonicalize` (`\\?\` prefix), one `.arg`, and the program's folder as working directory.
- `launch` spawns and never waits. Windows error 740 becomes `<label> needs administrator rights`; any other error becomes `Could not start <label>: <error>`.
- The debouncing is a plain struct so that it can be tested without time: `Settle::check(&mut self, now: Option<Stamp>) -> bool` with `Stamp { len: u64, modified: SystemTime }` returns true when `now` is present, equals the check before, and was not marked handled; `Settle::handled(&mut self, Stamp)`.
- The worker marks a stamp handled and reports it only if the file parses and `is_complete`. Otherwise it tries again at the next check. It starts with nothing handled, so it always reports once; Task 4 drops that report because the content is equal.

- [x] **Step 1: Write the failing tests**

```rust
#[test]
fn a_change_counts_after_two_equal_checks() {
    let mut s = Settle::default();
    let (a, b) = (stamp(1), stamp(2));
    assert!(!s.check(Some(a)));
    assert!(s.check(Some(a)));
    s.handled(a);
    assert!(!s.check(Some(a)));
    assert!(!s.check(None));          // replaced: missing for a moment
    assert!(!s.check(Some(b)));
    assert!(s.check(Some(b)));
    assert!(s.check(Some(b)));        // not handled yet: tried again
}

#[test]
fn the_photo_is_one_absolute_argument() {
    let app = OtherApp { name: "Editor".into(), path: r"C:\Apps\edit.exe".into() };
    let c = command(&app, Path::new("My Größe 1.jpg")).unwrap();
    let args: Vec<_> = c.get_args().map(|a| a.to_string_lossy().into_owned()).collect();
    assert_eq!(args.len(), 1);
    assert!(Path::new(&args[0]).is_absolute() && args[0].ends_with("My Größe 1.jpg") && !args[0].starts_with(r"\\?\"));
}

#[test]
fn a_program_is_listed_once() {
    let mut l = Vec::new();
    add(&mut l, r"C:\Apps\Edit.exe".into());
    add(&mut l, r"c:\apps\edit.EXE".into());
    assert_eq!((l.len(), l[0].name.as_str()), (1, "Edit"));
    l[0].name = " ".into();
    assert_eq!(l[0].label(), "Edit");
}

#[test]
fn a_missing_program_says_so() {
    let app = OtherApp { name: "Editor".into(), path: r"C:\none\edit.exe".into() };
    assert!(!app.installed());
    assert!(launch(&app, Path::new("x.jpg")).unwrap_err().starts_with("Could not start Editor"));
}

#[test]
fn an_unfinished_jpeg_is_not_reported() {
    // Write half of a JPEG, start a Watch, wait 3 × POLL: seen() is false.
    // Write the whole file: seen() becomes true within 4 × POLL.
}
```

Also test `preferred` (last listed, last removed, empty list), and extend `settings_from_0_6_1_still_load` in `src/app/shell.rs` with `s.other_apps.is_empty() && s.last_app.is_none()`.

- [x] **Step 2: Run** `cargo test otherapps` – expected: does not compile.
- [x] **Step 3: Implement** the interfaces above.
- [x] **Step 4: Run** `cargo test` – expected: all pass.
- [x] **Step 5: Commit** `Add the list of other apps, starting them and watching a file`

---

### Task 3: Hand the photo over

**Files:**
- Create: `src/app/open_in_ui.rs`
- Modify: `src/app.rs` (`Action`, `App`, `App::new`, `perform`, `poll_job`, `windows`, `open_window`, shortcut, `save`), `src/app/shell.rs` (`top_bar`, `SHORTCUTS`), `src/app/raw_ui.rs` (`settings_dialog`), `src/widgets.rs`, `src/svmark.rs`

**Interfaces:**
- Consumes: everything from Task 2; `Before::of`; `App::{can_write, dirty, is_raw_doc, save_as, save_now, start_load}`.
- Produces:
  - `pub(crate) fn backup_once(path: &Path) -> Result<(), String>` in `src/app.rs`, taken out of `save` and used by `svmark::write_file` too
  - `Action::OpenIn(OtherApp)`
  - `struct Handed { before: Before, own_save: Option<bool> }` in `open_in_ui.rs`
  - `App` fields: `handed: HashMap<PathBuf, Handed>`, `hand_to: Option<OtherApp>`, `hand_ask: Option<OtherApp>`, `launched: Option<(PathBuf, PathBuf)>` (automated runs: program and photo)
  - `App::open_in(&mut self, ctx, app: OtherApp)`, `App::hand_over(&mut self, ctx, app: OtherApp)`, `App::add_app(&mut self)`, `App::open_in_menu(&mut self, ui)`, `App::hand_dialog(&mut self, ctx)`, `App::apps_settings(&mut self, ui)`
  - `fn hand_key(p: &Path) -> PathBuf`: the canonical path, or `p`; only for map keys, never for a program
  - `w::name_row(ui, v: &mut String, tip: &str) -> bool`: name field with tooltip and accessible name `App name`, trash icon `Remove`; true when it was clicked

**Flow**

```
open_in ── raw photo ──► after_save = OpenIn(app); save_as ─┐
        ── dirty ──────► hand_ask = app ─► Save / Save as copy… ─┤ perform(OpenIn): hand_to = app,
        │                                                        │ start_load(path in last_save)
        └─ clean ──────► backup_once if keep_backup ─► hand_over ◄┘ Job::Load Ok: hand_to.take()
```

- `hand_over` works on the open photo: start the program (`launched` instead when `automated`), then insert a fresh `Handed` with `own_save: None` and set `last_app`. On an error it shows a sticky toast and changes nothing else. A failed backup also stops the handover.
- `after_save = None` already covers every canceled or refused save. `Job::Load` with an error clears `hand_to`.
- In `poll_job`, all three save branches already call `perform` when `after_save` is set, so a copy becomes the open photo without a new branch.

**Interface, exact text**
- Icon `ic::ARROW_SQUARE_OUT` between Export and Keyboard shortcuts, tooltip `Open in another app (Ctrl+Shift+E)`. Blocked by `Open a panorama first`, else `Wait until the current job ends` when `!can_write()`.
- Menu, width 270: one `menu_item` per program (`Program not found` when not installed), `menu_line`, `Add app…`. Without programs: only `Add app…`.
- Dialog, title `Save changes first?`, text `<name> has unsaved changes.`, buttons `Save` (primary), `Save as copy…`, `Cancel`. Add it to `windows()` and `open_window` as `handover`.
- Settings section `Other apps` between `AI models` and `Credits`: one `name_row` per program with the path as tooltip, then secondary button `Add app…`.
- `add_app` opens a file window with the filter `Programs` (`exe`), and only adds.
- `SHORTCUTS`, group File, after Export: `("Open in another app", "Ctrl+Shift+E")`. Test `cmd && shift && e` before `cmd && e`. Without a program it calls `add_app`.

- [x] **Step 1: Write the failing tests:** in `src/app.rs`, `backup_once` creates `x.jpg.bak`, and a second call after the photo changed leaves the first backup as it is. In `src/widgets.rs`, use the `Rig`: `name_row` exposes `App name` and `Remove`, and a click on `Remove` returns true. Add `open_in_ui.rs` to `CONVERTED`.
- [x] **Step 2: Run** `cargo test` – expected: does not compile.
- [x] **Step 3: Implement** the backup helper, `name_row`, the flow and the interface.
- [x] **Step 4: Run** `cargo test`, then `cargo build` – expected: all pass, no warnings.
- [x] **Step 5: Look at it:** `PANO360_SCREENSHOT_SCENE=handover` and `=settings` with `--screenshot shots\handover.png` / `shots\settings.png`. Check the top bar for overlap at the minimum width of 960 with `Save as…` showing.
- [x] **Step 6: Commit** `Open the current panorama in another app`

---

### Task 4: Come back, report and restore

**Files:**
- Modify: `src/app/open_in_ui.rs` (tests inside), `src/app.rs` (`App`, `poll_job`, `ui`, `windows`, `open_window`), `src/app/shell.rs` (`save_now`, `Marks`, `dot`, `strip`), `src/app/meta_ui.rs`, `src/app/raw_ui.rs` (`new_document`)

**Interfaces:**
- Consumes: `Watch`, `Before`, `Loss`, `Handed`, `hand_key`, `backup_once`, `write_atomic`.
- Produces:
  - `App` fields: `watch: Option<Watch>`, `outside_seen: bool`, `reloading: bool`, `reload_ask: bool`, `lost: Vec<Loss>`
  - `enum Outside { Ignore, Reload, Ask }`, `fn outside(differs: bool, dirty: bool, marks: bool) -> Outside`
  - `fn differs_on_disk(path: &Path, open: &Jpeg) -> bool`: parses the file and compares; a missing or unreadable file gives `false`
  - `fn restore_file(path: &Path, before: &Before, w: u32, h: u32, backup: bool) -> Result<(), String>`
  - `App::poll_outside(&mut self, ctx)`, `App::reload_outside(&mut self, ctx)`, `App::check_handed(&mut self, ctx)`, `App::reload_dialog(&mut self, ctx)`, `App::lost_section(&mut self, ui)`
  - `Marks { lost: bool, .. }`

**Behavior**
- `poll_outside` runs in `ui` right after `sv_poll`, so the Street View marker is already in `Doc::jpeg`. It keeps one `Watch` while the open photo is a JPEG in `handed`, and drops it otherwise. A report sets `outside_seen`, which waits while `busy()`, a profile switch, `confirm` or `hand_ask` is active, then `outside(...)` decides. `marks` is `!self.rt.strokes.is_empty()`.
- `reload_outside` sets `reloading` and calls `start_load` with the same path; the view direction then stays by itself.
- `Job::Save` Ok on a handed path sets `own_save = Some(self.meta == MetaChange::Remove)` before the edits are reset.
- `check_handed` runs at the end of `Job::Load` Ok: apply `own_save` through `absorb`, set `lost`, and if `reloading`, show the toast `Reloaded, metadata missing` or `Reloaded <name>`. Remove the `saved_seams` entry when the size changed. `new_document` clears `lost`. A load error clears `reloading` and keeps the photo.
- `App::saves_as_new(&self) -> bool`: a raw photo, or a handed photo with `differs_on_disk`. `save_now` calls `save_as` then, else `start_save`. No separate "outdated" flag.
- `reload_dialog`, title `Reload photo?`, text `<name> was changed in another app. Reloading discards your changes here.`, buttons `Reload` (primary), `Save as copy…` (sets `after_save = Action::Open(path)`, then `save_as`), `Cancel`. Add it to `windows()` and `open_window` as `reload`.
- `lost_section`, directly below the state of the tags: section `Lost in the other app`, one `status(Bad, label, …)` per loss with the detail `Cannot be restored` when not fixable. Then secondary `Restore` if anything is fixable, and quiet `Dismiss` with the tooltip `Keep the file as it is`. `Restore` is blocked by `Save or discard your changes first` when dirty.
- `Restore` calls `restore_file` (fresh read from disk, `backup_once` if set, `write_atomic`), then `start_load`. `Dismiss` replaces `before` with `Before::of` the open photo and clears `lost`.
- `dot`: Metadata with `lost` returns `Dot::Missing` before every other rule.

- [x] **Step 1: Write the failing tests**

```rust
#[test]
fn an_outside_change_never_discards_work() {
    assert!(matches!(outside(false, true, true), Outside::Ignore));
    assert!(matches!(outside(true, false, false), Outside::Reload));
    assert!(matches!(outside(true, true, false), Outside::Ask));
    assert!(matches!(outside(true, false, true), Outside::Ask)); // painted marks
}

#[test]
fn own_writes_do_not_look_like_outside_changes() {
    // Load a JPEG copy; differs_on_disk is false. svmark::write_file on the file and the same
    // svmark::write + set_xmp on the open Jpeg: still false. Other picture written: true. File deleted: false.
}

#[test]
fn restoring_a_file_keeps_its_picture_and_first_backup() {
    // File without metadata, Before with tags and GPS: after restore_file(.., true) the losses are empty,
    // `rest` equals the file's before, and <file>.bak holds the bytes from before the restore.
}
```

In `src/app/shell.rs`, extend `dots_show_missing_and_changed`: `Marks { lost: true, meta_edited: true, meta: Status::Ok, .. }` gives `Dot::Missing`.

- [x] **Step 2: Run** `cargo test` – expected: does not compile.
- [x] **Step 3: Implement** the behavior above.
- [x] **Step 4: Run** `cargo test`, then `cargo build` – expected: all pass, no warnings.
- [x] **Step 5: Commit** `Reload photos changed in another app and restore lost metadata`

---

### Task 5: Self-test, documentation and a real round trip

**Files:**
- Modify: `src/app.rs` (`auto_tick`), `src/app/open_in_ui.rs`, `src/auto.rs` (`back: Option<PathBuf>`), `README.md`, `CHANGELOG.md`, `mechanics.json`, `docs/{ARCHITECTURE,DECISIONS,DESIGN,MECHANICS,ROADMAP,STATUS}.md`, `docs/pano360.png`

**Interfaces:**
- Consumes: `App::{open_in, launched, lost, reload_ask, reload_outside, saves_as_new}`.
- Produces: `App::self_test_open_in(&mut self, ctx, a: &mut Auto)` for phases 60 to 65; steps `other app` and `other app, unsaved`.

- [x] **Step 1: Add the phases.** Phase 18 goes to 60 instead of 40; phase 65 opens the photo in `a.back` again and goes to 40. Work only on a copy, `work.join("selftest-open-in.jpg")`. A phase that waits gives up after 900 frames and records a failed step.

| Phase | Does | Passes when |
| --- | --- | --- |
| 60 | Remember the open path, copy the file, load the copy | – |
| 61 | `open_in` with a made-up program, then overwrite the copy with a re-encoded picture without metadata | `launched` has the copy's absolute path; the `.bak` equals the original |
| 62 | Wait for the reload, then Restore | view direction kept; `lost` names every kind the copy had |
| 63 | Wait for the load, set `e_yaw = 10.0`, overwrite the copy with a third picture | `lost` is empty; `rest` equals the overwritten file's |
| 64 | Wait for `reload_ask` | the turn is still there and `saves_as_new()` is true; after `reload_outside` the third picture is open |
| 65 | Back to the first photo | – |

- [x] **Step 2: Run** `target\debug\pano360.exe --self-test shots\selftest.json` after `cargo build` – expected: every step has `"passed": true`, including both new ones.
- [x] **Step 3: Update the documents.**
  - `README.md`: section `Edit in another app` after `Open photos from Windows` with the steps, Restore, and the three limits from the spec; the shortcut under Keys.
  - `CHANGELOG.md`: `### Added` under Unreleased.
  - `DECISIONS.md`: `D30 – Other apps get the saved file, not a temporary copy`, with approaches B and C and why not.
  - `MECHANICS.md` and `mechanics.json`: outside change check, 1 s, two equal checks, `otherapps::POLL`; the shortcut.
  - `ARCHITECTURE.md`: source map and data flow. `DESIGN.md`: top bar and the 360° metadata panel. `ROADMAP.md`: remove 5b. `STATUS.md`: state and the check results.
- [x] **Step 4: Refresh the screenshot:** `target\debug\pano360.exe --screenshot docs\pano360.png`, look at it, and go through the checklist in `DESIGN.md`.
- [x] **Step 5: One round trip by hand** with a program the person uses, for a JPEG copy and a DNG. Ask the person to do it if no program is available, and record the result in `STATUS.md`. Do not claim it before it is done.
- [x] **Step 6: Run** `cargo test`, then commit `Check and document editing in another app`. Offer the person a release; do not publish.
