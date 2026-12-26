//! Opening the photo in another app, and taking it back when that app has saved.

use super::*;
use crate::metaloss::{Before, Kind};
use crate::widgets as w;

/// A photo that another app got in this session.
pub(super) struct Handed {
    /// Its metadata at that time.
    before: Before,
    /// Pano360 saved the photo itself since the last look; true when that removed the 360° tags.
    own_save: Option<bool>,
}

/// The same file has one key, however its path is written. Only for lookups: other programs cannot
/// open every path this returns.
fn hand_key(p: &Path) -> PathBuf {
    p.canonicalize().unwrap_or_else(|_| p.to_path_buf())
}

type HandedPhotos = std::collections::HashMap<PathBuf, Handed>;

/// Another app gets this photo, or got it before: then what was lost since stays known.
fn remember(handed: &mut HandedPhotos, path: &Path, jpeg: &Jpeg, w: u32, h: u32) {
    match handed.get_mut(&hand_key(path)) {
        Some(known) => {
            let removed = known.own_save.take().unwrap_or(false);
            known.before.absorb(jpeg, w, h, removed);
        }
        None => {
            handed.insert(hand_key(path), Handed { before: Before::of(jpeg, w, h), own_save: None });
        }
    }
}

/// Pano360 saved this file; `same_photo` if it was the open one. Another photo saved over it starts anew.
fn note_save(handed: &mut HandedPhotos, path: &Path, same_photo: bool, removed: bool) {
    if !same_photo {
        handed.remove(&hand_key(path));
    } else if let Some(h) = handed.get_mut(&hand_key(path)) {
        h.own_save = Some(removed || h.own_save.unwrap_or(false));
    }
}

/// A made-up program for the self-test and screenshots.
pub(super) fn sample_app() -> OtherApp {
    OtherApp { name: "Photo editor".into(), path: r"C:\Apps\editor.exe".into() }
}

/// A report for screenshots.
pub(super) fn sample_losses() -> Vec<Loss> {
    [(Kind::Tags360, true), (Kind::Location, true), (Kind::Profile, false)].map(|(kind, fixable)| Loss { kind, fixable }).into()
}

impl App {
    /// Open the photo in `app`. Unsaved work is saved first, as a normal file.
    pub(super) fn open_in(&mut self, ctx: &egui::Context, app: OtherApp) {
        if !self.can_write() {
            return;
        }
        if self.is_raw_doc() {
            self.after_save = Some(Action::OpenIn(app));
            self.save_as(ctx);
        } else if self.dirty() {
            self.hand_ask = Some(app);
        } else if let Some(path) = self.doc.as_ref().map(|d| d.path.clone()) {
            // The other app writes over this file, so the backup is made now.
            if let Some(e) = self.settings.keep_backup.then(|| backup_once(&path)).and_then(Result::err) {
                self.toast(ctx, e, true);
                return;
            }
            if self.saves_as_new() {
                // Changed outside and not reloaded yet: show what the other app gets.
                self.hand_to = Some(app);
                self.reload_outside(ctx);
                return;
            }
            self.hand_over(ctx, app);
        }
    }

    /// Start `app` with the open photo, which has no unsaved changes.
    pub(super) fn hand_over(&mut self, ctx: &egui::Context, app: OtherApp) {
        let Some(doc) = &self.doc else { return };
        let started = if self.automated {
            // Checks never start a program.
            self.launched = std::path::absolute(&doc.path).ok().map(|p| (app.path.clone(), p));
            Ok(())
        } else {
            otherapps::launch(&app, &doc.path)
        };
        match started {
            Ok(()) => {
                remember(&mut self.handed, &doc.path, &doc.jpeg, doc.w, doc.h);
                self.settings.last_app = Some(app.path);
            }
            Err(e) => self.toast(ctx, e, true),
        }
    }

    /// Choose a program for the list.
    pub(super) fn add_app(&mut self) {
        if let Some(exe) = rfd::FileDialog::new().add_filter("Programs", &["exe"]).pick_file() {
            otherapps::add(&mut self.settings.other_apps, exe);
        }
    }

    /// Ctrl+Shift+E: the app used last, or the first one to add.
    pub(super) fn open_in_preferred(&mut self, ctx: &egui::Context) {
        match otherapps::preferred(&self.settings.other_apps, self.settings.last_app.as_deref()).cloned() {
            Some(app) => self.open_in(ctx, app),
            None => self.add_app(),
        }
    }

    pub(super) fn open_in_menu(&mut self, ui: &mut Ui) {
        let mut picked = None;
        for app in &self.settings.other_apps {
            if w::menu_item(ui, &app.label(), (!app.installed()).then_some("Program not found")) {
                picked = Some(app.clone());
            }
        }
        if !self.settings.other_apps.is_empty() {
            w::menu_line(ui);
        }
        if w::menu_item(ui, "Add app…", None) {
            self.add_app();
        }
        if let Some(app) = picked {
            let ctx = ui.ctx().clone();
            self.open_in(&ctx, app);
        }
    }

    /// The list in Settings. Returns whether to add an app.
    pub(super) fn apps_settings(&mut self, ui: &mut Ui) -> bool {
        let mut remove = None;
        for (i, app) in self.settings.other_apps.iter_mut().enumerate() {
            let tip = app.path.display().to_string();
            ui.push_id(&tip, |ui| {
                if w::name_row(ui, &mut app.name, &tip) {
                    remove = Some(i);
                }
            });
        }
        if let Some(i) = remove {
            self.settings.other_apps.remove(i);
        }
        w::button(ui, w::Kind::Secondary, "Add app…", 0.0, "Choose a program for photos", None).clicked()
    }

    /// The photo has unsaved changes, and only a saved file can be handed over.
    pub(super) fn hand_dialog(&mut self, ctx: &egui::Context) {
        let Some(app) = self.hand_ask.clone() else { return };
        let name = self.doc.as_ref().map(|d| d.name()).unwrap_or_default();
        let mut choice = None;
        let esc = w::dialog(ctx, "handover", "Save changes first?", 380.0, |ui| {
            w::text(ui, &format!("{name} has unsaved changes."));
            choice = three_buttons(ui, ["Save", "Save as copy…", "Cancel"]);
        });
        if esc || choice.is_some() {
            self.hand_ask = None;
        }
        match choice.filter(|_| !esc) {
            Some(0) => {
                self.after_save = Some(Action::OpenIn(app));
                self.save_now(ctx);
            }
            Some(1) => {
                self.after_save = Some(Action::OpenIn(app));
                self.save_as(ctx);
            }
            _ => {}
        }
    }

    /// Whether the open photo is a file that another app got.
    fn open_handed(&self) -> bool {
        !self.handed.is_empty() && self.doc.as_ref().is_some_and(|d| d.raw.is_none() && self.handed.contains_key(&hand_key(&d.path)))
    }

    /// Changes that a reload would discard. Painted marks are not an edit yet, but they are work.
    fn unsaved_work(&self) -> bool {
        self.dirty() || !self.rt.strokes.is_empty()
    }

    /// Saving needs a new file: nothing is saved yet, or another app changed the file since it was opened.
    pub(super) fn saves_as_new(&self) -> bool {
        let Some(doc) = &self.doc else { return false };
        doc.raw.is_some() || (self.open_handed() && differs_on_disk(&doc.path, &doc.jpeg))
    }

    /// Pano360 saved this file itself. Called while the edits are still known.
    pub(super) fn note_own_save(&mut self, path: &Path, same_photo: bool) {
        note_save(&mut self.handed, path, same_photo, self.meta == MetaChange::Remove);
    }

    /// Watch the open photo if another app has it, and take over what that app saved.
    pub(super) fn poll_outside(&mut self, ctx: &egui::Context) {
        let path = self.open_handed().then(|| self.doc.as_ref().map(|d| d.path.clone())).flatten();
        if self.watch.as_ref().map(|w| &w.path) != path.as_ref() {
            let c = ctx.clone();
            self.watch = path.map(|p| Watch::start(p, move || c.request_repaint()));
            self.outside_seen = false;
        }
        self.outside_seen |= self.watch.as_ref().is_some_and(|w| w.seen());
        let asking = self.confirm.is_some() || self.hand_ask.is_some() || self.reload_ask;
        if !self.outside_seen || self.busy() || self.switch.is_some() || asking {
            return;
        }
        self.outside_seen = false;
        let (dirty, marks) = (self.dirty(), !self.rt.strokes.is_empty());
        let Some(doc) = &self.doc else { return };
        let action = outside(differs_on_disk(&doc.path, &doc.jpeg), dirty, marks);
        if let Outside::Ignore = action {
            return;
        }
        // What the file had until now, such as tags added here since the handover, can be lost too.
        remember(&mut self.handed, &doc.path, &doc.jpeg, doc.w, doc.h);
        match action {
            Outside::Ask => self.reload_ask = true,
            _ => self.reload_outside(ctx),
        }
    }

    pub(super) fn reload_outside(&mut self, ctx: &egui::Context) {
        if let Some(path) = self.doc.as_ref().map(|d| d.path.clone()) {
            if let Some(doc) = self.doc.as_ref().filter(|_| self.open_handed()) {
                remember(&mut self.handed, &doc.path, &doc.jpeg, doc.w, doc.h);
            }
            self.reloading = true;
            self.start_load(ctx, path);
        }
    }

    /// A JPEG has just been opened: list what another app dropped from it.
    pub(super) fn check_handed(&mut self, ctx: &egui::Context) {
        let reloading = std::mem::take(&mut self.reloading);
        let Some(doc) = &self.doc else { return };
        let Some(handed) = self.handed.get_mut(&hand_key(&doc.path)) else { return };
        if let Some(removed) = handed.own_save.take() {
            handed.before.absorb(&doc.jpeg, doc.w, doc.h, removed);
        }
        self.lost = handed.before.losses(&doc.jpeg, doc.w, doc.h);
        if !handed.before.same_size(doc.w, doc.h) {
            self.saved_seams.remove(&doc.path);
        }
        if reloading {
            let text = if self.lost.is_empty() { format!("Reloaded {}", doc.name()) } else { "Reloaded, metadata missing".into() };
            self.toast(ctx, text, false);
        }
    }

    pub(super) fn reload_dialog(&mut self, ctx: &egui::Context) {
        if !self.reload_ask {
            return;
        }
        let name = self.doc.as_ref().map(|d| d.name()).unwrap_or_default();
        let mut choice = None;
        let esc = w::dialog(ctx, "reload", "Reload photo?", 380.0, |ui| {
            w::text(ui, &format!("{name} was changed in another app. Reloading discards your changes here."));
            choice = three_buttons(ui, ["Reload", "Save as copy…", "Cancel"]);
        });
        if esc || choice.is_some() {
            self.reload_ask = false;
        }
        match choice.filter(|_| !esc) {
            Some(0) => self.reload_outside(ctx),
            Some(1) => {
                self.after_save = self.doc.as_ref().map(|d| Action::Open(d.path.clone()));
                self.save_as(ctx);
            }
            _ => {}
        }
    }

    /// In the 360° metadata panel: what the other app dropped, and the way back.
    pub(super) fn lost_section(&mut self, ui: &mut Ui) {
        if self.lost.is_empty() {
            return;
        }
        let ctx = ui.ctx().clone();
        let fixable = self.lost.iter().any(|l| l.fixable);
        let blocked = self.unsaved_work().then_some("Save or discard your changes first");
        let blocked = blocked.or((!self.can_write()).then_some("Wait until the current job ends"));
        let (mut restore, mut dismiss) = (false, false);
        w::section(ui, Some("Lost in the other app"), |ui| {
            for l in &self.lost {
                w::status(ui, w::State::Bad, l.kind.label(), (!l.fixable).then_some("Cannot be restored"));
            }
            ui.horizontal(|ui| {
                restore = fixable && w::button(ui, w::Kind::Secondary, "Restore", 0.0, "The picture stays the same", blocked).clicked();
                dismiss = w::button(ui, w::Kind::Quiet, "Dismiss", 0.0, "Keep the file as it is", None).clicked();
            });
        });
        if restore {
            self.restore_lost(&ctx);
        } else if dismiss {
            self.dismiss_lost();
        }
    }

    pub(super) fn restore_lost(&mut self, ctx: &egui::Context) {
        let Some(doc) = &self.doc else { return };
        if differs_on_disk(&doc.path, &doc.jpeg) {
            // Saved again a moment ago: look at the new file first.
            self.reload_outside(ctx);
            return;
        }
        let Some(handed) = self.handed.get(&hand_key(&doc.path)) else { return };
        let path = doc.path.clone();
        match restore_file(&path, &handed.before, doc.w, doc.h, self.settings.keep_backup) {
            Ok(()) => {
                self.toast(ctx, "Metadata restored", false);
                self.start_load(ctx, path);
            }
            Err(e) => self.toast(ctx, e, true),
        }
    }

    /// Phases 70 to 75: hand a copy over, change it like another app would, and take it back.
    pub(super) fn self_test_open_in(&mut self, ctx: &egui::Context, a: &mut Auto) {
        const YAW: f32 = 33.0;
        let copy = a.work_dir.join("selftest-open-in.jpg");
        let now = ctx.input(|i| i.time) as f32;
        let step = if a.phase < 73 { "other app" } else { "other app, unsaved" };
        // What another app would leave: a new picture without any metadata.
        let overwrite = |shade: u8| -> Result<Vec<u8>, String> {
            let img = image::RgbImage::from_fn(1024, 512, |x, y| image::Rgb([(x / 4) as u8, (y / 2) as u8, shade]));
            img.save_with_format(&copy, image::ImageFormat::Jpeg).map_err(|e| e.to_string())?;
            std::fs::read(&copy).map_err(|e| e.to_string())
        };
        let res = match a.phase {
            70 => (|| {
                let doc = self.doc.as_ref().ok_or("no photo")?;
                a.path = Some(doc.path.clone());
                let mut j = Jpeg::parse(&std::fs::read(&doc.path).map_err(|e| e.to_string())?)?;
                j.set_xmp(gpano::write(j.xmp().as_deref(), Some(&GPano::suggest(1024, 512))).as_deref())?;
                let small = image::RgbImage::from_fn(1024, 512, |x, y| image::Rgb([(x / 4) as u8, (y / 2) as u8, 20]));
                let mut buf = Vec::new();
                small.write_to(&mut std::io::Cursor::new(&mut buf), image::ImageFormat::Jpeg).map_err(|e| e.to_string())?;
                std::fs::create_dir_all(&a.work_dir).map_err(|e| e.to_string())?;
                let _ = std::fs::remove_file(copy.with_extension("jpg.bak"));
                std::fs::write(&copy, j.with_new_image_data(&Jpeg::parse(&buf)?).to_bytes()).map_err(|e| e.to_string())?;
                self.start_load(ctx, copy.clone());
                Ok(true)
            })(),
            _ if self.busy() => return,
            71 => (|| {
                self.yaw = YAW;
                let original = std::fs::read(&copy).map_err(|e| e.to_string())?;
                self.open_in(ctx, sample_app());
                if self.launched.as_ref() != Some(&(sample_app().path, copy.clone())) {
                    return Err(format!("started {:?} instead of the app with the photo", self.launched));
                }
                if std::fs::read(copy.with_extension("jpg.bak")).ok().as_ref() != Some(&original) {
                    return Err("no backup before the other app got the photo".into());
                }
                a.scratch = overwrite(200)?;
                Ok(true)
            })(),
            72 if self.lost.is_empty() => Ok(false),
            72 => (|| {
                let kinds: Vec<_> = self.lost.iter().map(|l| l.kind.label()).collect();
                if !["360° tags", "Location", "Date taken", "Other XMP data"].iter().all(|k| kinds.contains(k)) {
                    return Err(format!("reported as lost: {}", kinds.join(", ")));
                }
                if self.yaw != YAW {
                    return Err("the view direction changed".into());
                }
                self.restore_lost(ctx);
                Ok(true)
            })(),
            73 => (|| {
                let doc = self.doc.as_ref().ok_or("no photo")?;
                if !self.lost.is_empty() || doc.status() != Status::Ok || doc.photo.gps.is_none() {
                    return Err("Restore did not bring the metadata back".into());
                }
                if doc.jpeg.rest != Jpeg::parse(&a.scratch)?.rest {
                    return Err("Restore changed the picture".into());
                }
                a.record("other app", true, "photo handed over with a backup; the change reloaded by itself with the same view; lost tags, location and date reported and restored without touching the picture");
                self.e_yaw = 10.0;
                a.scratch = overwrite(90)?;
                Ok(true)
            })(),
            74 if !self.reload_ask => Ok(false),
            74 => (|| {
                if self.e_yaw != 10.0 || !self.saves_as_new() {
                    return Err("the unsaved turn was dropped, or Save would overwrite the other app's change".into());
                }
                self.reload_ask = false;
                self.reload_outside(ctx);
                Ok(true)
            })(),
            _ => (|| {
                let third = self.doc.as_ref().is_some_and(|d| Jpeg::parse(&a.scratch).is_ok_and(|j| j == d.jpeg));
                if step == "other app, unsaved" && a.mark >= 0.0 {
                    a.record(step, third, if third { "asked before reloading; Save would write a new file; Reload opened the other app's version" } else { "Reload did not open the other app's version" });
                }
                self.lost.clear();
                self.handed.clear();
                self.reload_ask = false;
                self.launched = None;
                self.settings = Settings::default();
                self.reset_view();
                self.start_load(ctx, a.path.take().ok_or("no photo")?);
                Ok(true)
            })(),
        };
        match res {
            Ok(false) if now - a.mark < 20.0 => {}
            Ok(true) if a.phase == 75 => {
                a.phase = 40;
                a.phase_frame = 0;
            }
            Ok(true) => {
                a.mark = now;
                a.next_phase();
            }
            res => {
                a.record(step, false, res.err().unwrap_or_else(|| "the change was not noticed in 20 seconds".into()));
                // Back to the first photo, without a second result.
                (a.mark, a.phase, a.phase_frame) = (-1.0, 75, 0);
            }
        }
    }

    /// The person wants it that way: the file as it is now counts from here on.
    fn dismiss_lost(&mut self) {
        if let Some(doc) = &self.doc {
            self.handed.remove(&hand_key(&doc.path));
            remember(&mut self.handed, &doc.path, &doc.jpeg, doc.w, doc.h);
        }
        self.lost.clear();
    }
}

/// What to do about a photo that may have changed outside Pano360.
#[derive(Debug)]
enum Outside {
    Ignore,
    Reload,
    Ask,
}

fn outside(differs: bool, dirty: bool, marks: bool) -> Outside {
    match () {
        _ if !differs => Outside::Ignore,
        _ if dirty || marks => Outside::Ask,
        _ => Outside::Reload,
    }
}

/// Whether the file no longer is what is open. Pano360's own writes also change the open photo, so they
/// never differ. A file that is gone or unreadable has nothing to reload or protect.
fn differs_on_disk(path: &Path, open: &Jpeg) -> bool {
    std::fs::read(path).ok().and_then(|b| Jpeg::parse(&b).ok()).is_some_and(|j| j != *open)
}

/// Puts lost metadata back into the file without touching its picture.
fn restore_file(path: &Path, before: &Before, w: u32, h: u32, backup: bool) -> Result<(), String> {
    let bytes = std::fs::read(path).map_err(|e| format!("Could not read the file: {e}"))?;
    let fixed = before.restore(&Jpeg::parse(&bytes)?, w, h)?;
    if backup {
        backup_once(path)?;
    }
    write_atomic(path, &fixed.to_bytes())
}

/// The main button first; returns the clicked one.
fn three_buttons(ui: &mut Ui, texts: [&str; 3]) -> Option<usize> {
    let mut clicked = None;
    w::actions(ui, |ui| {
        for (i, text) in texts.into_iter().enumerate() {
            let kind = if i == 0 { w::Kind::Primary } else { w::Kind::Secondary };
            if w::button(ui, kind, text, 0.0, "", None).clicked() {
                clicked = Some(i);
            }
        }
    });
    clicked
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A 64 × 32 JPEG in its own folder.
    fn photo(name: &str, shade: u8) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("pano360-return-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("photo.jpg");
        picture(&p, shade);
        p
    }

    fn picture(p: &Path, shade: u8) {
        let img = image::RgbImage::from_fn(64, 32, |x, y| image::Rgb([x as u8 * 4, y as u8 * 8, shade]));
        img.save_with_format(p, image::ImageFormat::Jpeg).unwrap();
    }

    fn open(p: &Path) -> Jpeg {
        Jpeg::parse(&std::fs::read(p).unwrap()).unwrap()
    }

    #[test]
    fn an_outside_change_never_discards_work() {
        assert!(matches!(outside(false, true, true), Outside::Ignore));
        assert!(matches!(outside(true, false, false), Outside::Reload));
        assert!(matches!(outside(true, true, false), Outside::Ask));
        assert!(matches!(outside(true, false, true), Outside::Ask)); // painted marks
    }

    /// The original with 360° tags, and the file another app made of it.
    fn round_trip(name: &str) -> (PathBuf, Jpeg, Jpeg) {
        let p = photo(name, 40);
        let mut old = open(&p);
        old.set_xmp(gpano::write(None, Some(&GPano::suggest(64, 32))).as_deref()).unwrap();
        picture(&p, 200);
        let now = open(&p);
        (p, old, now)
    }

    #[test]
    fn a_second_handover_remembers_what_the_first_one_lost() {
        let (p, old, now) = round_trip("twice");
        let mut handed = std::collections::HashMap::new();
        remember(&mut handed, &p, &old, 64, 32);
        remember(&mut handed, &p, &now, 64, 32);
        let before = &handed[&hand_key(&p)].before;
        assert_eq!(before.losses(&now, 64, 32), [Loss { kind: Kind::Tags360, fixable: true }]);
        std::fs::remove_dir_all(p.parent().unwrap()).unwrap();
    }

    #[test]
    fn a_new_photo_in_an_old_file_has_lost_nothing() {
        let (p, old, now) = round_trip("replaced");
        let mut handed = std::collections::HashMap::new();
        remember(&mut handed, &p, &old, 64, 32);
        note_save(&mut handed, &p, true, false);
        assert_eq!(handed[&hand_key(&p)].own_save, Some(false));
        // Another photo saved over it, such as the next DNG.
        note_save(&mut handed, &p, false, false);
        remember(&mut handed, &p, &now, 64, 32);
        assert!(handed[&hand_key(&p)].before.losses(&now, 64, 32).is_empty());
        std::fs::remove_dir_all(p.parent().unwrap()).unwrap();
    }

    #[test]
    fn own_writes_do_not_look_like_outside_changes() {
        let p = photo("own", 40);
        let mut j = open(&p);
        assert!(!differs_on_disk(&p, &j));
        // The Street View marker is written by a worker; the open photo gets the same change.
        let m = svmark::Marker { photo_id: "id".into(), share_link: "link".into(), published_at: "2026".into() };
        svmark::write_file(&p, &m, false).unwrap();
        j.set_xmp(Some(&svmark::write(j.xmp().as_deref(), &m))).unwrap();
        assert!(!differs_on_disk(&p, &j));
        picture(&p, 200);
        assert!(differs_on_disk(&p, &j));
        std::fs::remove_dir_all(p.parent().unwrap()).unwrap();
        assert!(!differs_on_disk(&p, &j));
    }

    #[test]
    fn restoring_a_file_keeps_its_picture_and_first_backup() {
        let p = photo("restore", 40);
        let mut old = open(&p);
        old.set_exif(exif::build_exif(51.0, 13.7, 120.0, 90.0, "2026-12-01T10:20:30"));
        old.set_xmp(gpano::write(None, Some(&GPano::suggest(64, 32))).as_deref()).unwrap();
        let before = Before::of(&old, 64, 32);
        picture(&p, 200);
        let outside = std::fs::read(&p).unwrap();
        assert_eq!(before.losses(&open(&p), 64, 32).len(), 3);
        restore_file(&p, &before, 64, 32, true).unwrap();
        assert!(before.losses(&open(&p), 64, 32).is_empty());
        assert_eq!(open(&p).rest, Jpeg::parse(&outside).unwrap().rest);
        assert_eq!(std::fs::read(p.with_extension("jpg.bak")).unwrap(), outside);
        std::fs::remove_dir_all(p.parent().unwrap()).unwrap();
    }
}
