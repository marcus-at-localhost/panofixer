//! Opening the photo in another app, and taking it back when that app has saved.

use super::*;
use crate::metaloss::Before;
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

/// A made-up program for the self-test and screenshots.
pub(super) fn sample_app() -> OtherApp {
    OtherApp { name: "Photo editor".into(), path: r"C:\Apps\editor.exe".into() }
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
                let before = Before::of(&doc.jpeg, doc.w, doc.h);
                self.handed.insert(hand_key(&doc.path), Handed { before, own_save: None });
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
