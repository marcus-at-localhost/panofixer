//! Street View panel: what publishing needs, the account and the result.

use super::*;
use crate::widgets as w;

impl App {
    /// Compass heading of the image center: the 360° tags first, then the camera's EXIF direction.
    pub(super) fn sv_heading(&self) -> Option<f64> {
        let doc = self.doc.as_ref()?;
        doc.found.pose_heading.or(doc.photo.direction)
    }

    /// What Street View publishing needs, in plain words. `Block` items stop publishing.
    pub(super) fn sv_checks(&self) -> Vec<(Check, String, String)> {
        let Some(doc) = &self.doc else { return Vec::new() };
        let mut c = Vec::new();
        if doc.status() == Status::Ok {
            c.push((Check::Ok, "360° tags present".to_string(), String::new()));
        } else {
            c.push((Check::Block, "360° tags missing or incomplete".into(), "Add them under 360° metadata.".into()));
        }
        if !doc.repaired().is_full_sphere() {
            c.push((Check::Warn, "Not a full 360 × 180° panorama".into(), "Google may reject partial panoramas.".into()));
        }
        match doc.photo.gps {
            Some((lat, lng)) => c.push((Check::Ok, format!("Location {lat:.5}, {lng:.5}"), "From the photo's GPS data.".into())),
            None => c.push((
                Check::Block,
                "No GPS position".into(),
                "Add a location, then reopen the photo.".into(),
            )),
        }
        match self.sv_heading() {
            Some(h) => c.push((Check::Ok, format!("Compass heading {:.0}°", h.rem_euclid(360.0)), String::new())),
            None => c.push((
                Check::Warn,
                "No compass heading".into(),
                "Set it under 360° metadata, All tags.".into(),
            )),
        }
        match &doc.photo.taken {
            Some(t) => c.push((Check::Ok, format!("Taken {}", t.replace('T', " ")), String::new())),
            None => c.push((Check::Warn, "No capture date".into(), "Google will use the upload date.".into())),
        }
        let mp = doc.w as f64 * doc.h as f64 / 1e6;
        if mp < sv::MIN_MEGAPIXELS {
            c.push((Check::Warn, format!("Only {mp:.1} megapixels"), format!("Google asks for at least {} megapixels.", sv::MIN_MEGAPIXELS)));
        }
        if self.dirty() {
            c.push((Check::Block, "Unsaved changes".into(), "Save first: the file on disk is uploaded.".into()));
        }
        let path = doc.path.display().to_string();
        if let Some(m) = &doc.sv_mark {
            let when = m.published_at.get(..10).map(|d| format!(" on {d}")).unwrap_or_default();
            c.push((
                Check::Warn,
                "Already on Street View".into(),
                format!("Published{when}. Publishing again adds a copy."),
            ));
        } else if self.sv.history.iter().any(|p| p.file == path && p.size == doc.file_size) {
            c.push((Check::Warn, "Already on Street View".into(), "Publishing again adds a copy.".into()));
        }
        c
    }

    pub(super) fn sv_busy(&self) -> bool {
        self.sv.rx.is_some()
    }

    pub(super) fn sv_poll(&mut self, ctx: &egui::Context) {
        let Some(rx) = self.sv.rx.take() else { return };
        let mut done = false;
        let msgs: Vec<sv::Msg> = rx.try_iter().collect();
        self.sv.rx = Some(rx);
        for m in msgs {
            match m {
                sv::Msg::Progress(t) => self.sv.progress = t,
                sv::Msg::SignedIn(a) => {
                    self.sv.account = a;
                    self.sv.error = None;
                    done = true;
                    self.toast(ctx, "Google account connected", false);
                }
                sv::Msg::Published(p, marker) => {
                    self.sv.error = None;
                    done = true;
                    match marker {
                        Ok(m) => {
                            // Keep the open photo in step with the file on disk (metadata only).
                            if let Some(doc) = self.doc.as_mut().filter(|d| d.path.display().to_string() == p.file) {
                                let xmp = svmark::write(doc.xmp.as_deref(), &m);
                                if doc.jpeg.set_xmp(Some(&xmp)).is_ok() {
                                    doc.xmp = Some(xmp);
                                    doc.file_size = p.size;
                                    doc.sv_mark = Some(m);
                                }
                            }
                            self.toast(ctx, "Published to Street View", false);
                        }
                        Err(e) => {
                            self.sv.error = Some(format!("Published, but the photo ID was not saved: {e}"));
                            self.toast(ctx, "Published to Street View", false);
                        }
                    }
                    self.sv.history.push(p.clone());
                    self.sv.result = Some(p);
                }
                sv::Msg::Failed(e) => {
                    self.sv.error = Some(e);
                    done = true;
                }
            }
        }
        if done {
            self.sv.rx = None;
            self.sv.signing_in = false;
            self.sv.progress.clear();
        } else {
            ctx.request_repaint_after(std::time::Duration::from_millis(250));
        }
    }

    pub(super) fn sv_start_sign_in(&mut self, ctx: &egui::Context) {
        if self.auto.is_some() || self.sv_busy() {
            return;
        }
        let (tx, rx) = channel();
        self.sv.cancel = Arc::new(AtomicBool::new(false));
        self.sv.error = None;
        self.sv.signing_in = true;
        self.sv.progress = "Opening your browser…".into();
        sv::spawn_sign_in(self.sv.account.clone(), self.sv.cancel.clone(), tx, ctx.clone());
        self.sv.rx = Some(rx);
    }

    pub(super) fn sv_start_publish(&mut self, ctx: &egui::Context) {
        if self.auto.is_some() || self.sv_busy() {
            return;
        }
        let Some(doc) = &self.doc else { return };
        let Some((lat, lng)) = doc.photo.gps else { return };
        let pose = sv::Pose {
            lat,
            lng,
            altitude: doc.photo.altitude,
            heading: self.sv_heading(),
            capture_time: doc.photo.taken_rfc3339(),
        };
        let (tx, rx) = channel();
        self.sv.error = None;
        self.sv.result = None;
        self.sv.progress = "Starting…".into();
        sv::spawn_publish(self.sv.account.clone(), doc.path.clone(), pose, self.settings.keep_backup, tx, ctx.clone());
        self.sv.rx = Some(rx);
    }

    pub(super) fn street_panel(&mut self, ui: &mut Ui) {
        let checks = self.sv_checks();
        let blocked = checks.iter().any(|c| c.0 == Check::Block);
        let photo = self.doc.as_ref().map(|d| d.photo.clone()).unwrap_or_default();
        w::section(ui, None, |ui| {
            if checks.iter().all(|c| c.0 == Check::Ok) {
                w::status(ui, w::State::Ok, "Ready to publish", None);
            }
            for (state, title, detail) in &checks {
                let state = match state {
                    Check::Ok => continue,
                    Check::Warn => w::State::Warn,
                    Check::Block => w::State::Bad,
                };
                w::status(ui, state, title, Some(detail));
            }
            if let Some((lat, lng)) = photo.gps {
                w::row(ui, "Location", |ui| {
                    if w::row_icon(ui, ic::MAP_PIN, "Show on Google Maps").clicked() {
                        let _ = open::that(format!("https://www.google.com/maps/search/?api=1&query={lat:.6},{lng:.6}"));
                    }
                    w::value(ui, &format!("{lat:.4}, {lng:.4}"));
                });
            }
            if let Some(h) = self.sv_heading() {
                w::value_row(ui, "Heading", &format!("{:.0}°", h.rem_euclid(360.0)));
            }
            if let Some(t) = &photo.taken {
                w::value_row(ui, "Taken", &t.replace('T', " "));
            }
        });
        w::section(ui, None, |ui| self.account_controls(ui, blocked));
        self.published(ui);
    }

    fn account_controls(&mut self, ui: &mut Ui, blocked: bool) {
        let ctx = ui.ctx().clone();
        let (signed_in, has_client) = (self.sv.account.signed_in(), self.sv.account.has_client());
        let busy = self.sv_busy().then_some("Wait until the current job ends");
        w::value_row(ui, "Google account", if signed_in { "Connected" } else { "Not connected" });
        let width = ui.available_width();
        if self.sv_busy() {
            if w::progress(ui, &self.sv.progress, None, self.sv.signing_in) {
                self.sv.cancel.store(true, Ordering::SeqCst);
            }
        } else if !signed_in {
            let automated = self.auto.is_some().then_some("Not available in automated runs");
            if w::button(ui, w::Kind::Primary, "Connect Google account…", width, "Sign in with your browser", automated).clicked() {
                if has_client {
                    self.sv_start_sign_in(&ctx);
                } else {
                    self.sv_open_setup();
                }
            }
        } else {
            let why = blocked.then_some("Solve the problems above");
            if w::button(ui, w::Kind::Primary, "Publish…", width, "Upload the saved file with its location", why).clicked() {
                self.sv.confirm = true;
            }
        }
        if signed_in {
            if w::button(ui, w::Kind::Quiet, "Sign out", 0.0, "Forget the sign-in here and at Google", busy).clicked() {
                self.sv.account = sv::sign_out(&self.sv.account);
            }
        } else if has_client && w::button(ui, w::Kind::Quiet, "Setup", 0.0, "Change the Google Cloud client", busy).clicked() {
            self.sv_open_setup();
        }
        if let Some(e) = &self.sv.error {
            w::status(ui, w::State::Bad, e, None);
        }
    }

    /// The photo on Street View, from this session or from the mark in its metadata.
    fn published(&mut self, ui: &mut Ui) {
        let mark = self.doc.as_ref().and_then(|d| d.sv_mark.as_ref()).map(|m| (m.photo_id.clone(), m.share_link.clone()));
        let Some((id, link)) = mark.or_else(|| self.sv.result.as_ref().map(|p| (p.photo_id.clone(), p.share_link.clone()))) else { return };
        w::section(ui, None, |ui| {
            let detail = self.sv.result.is_some().then_some("Google may need a while to show it.");
            w::status(ui, w::State::Ok, "Published", detail);
            if !id.is_empty() {
                w::row(ui, "Photo ID", |ui| {
                    if w::row_icon(ui, ic::COPY, "Copy photo ID").clicked() {
                        ui.copy_text(id.clone());
                    }
                    w::value(ui, &id);
                });
            }
            if !link.is_empty() && w::button(ui, w::Kind::Quiet, "Open in Google Maps", 0.0, "", None).clicked() {
                let _ = open::that(&link);
            }
        });
    }

    pub(super) fn sv_open_setup(&mut self) {
        self.sv.setup = Some(SvSetup {
            client_id: self.sv.account.client_id.clone(),
            client_secret: self.sv.account.client_secret.clone(),
            error: None,
        });
    }

    /// One-time setup: the person's own Google Cloud project and OAuth client.
    pub(super) fn sv_setup_dialog(&mut self, ctx: &egui::Context) {
        let Some(mut d) = self.sv.setup.take() else { return };
        let (mut close, mut go) = (false, false);
        let esc = w::dialog(ctx, "street-view-setup", "Connect Google account", 460.0, |ui| {
            w::text(ui, "Pano360 publishes through your own free Google Cloud project. You set it up once.");
            for (i, (what, url)) in [
                ("Create a project. Any name works.", sv::CONSOLE_NEW_PROJECT),
                ("Turn on the Street View Publish API for it.", sv::CONSOLE_ENABLE_API),
                ("Set up the consent screen: External, an app name and your email. Add your Google account under Test users.", sv::CONSOLE_CONSENT),
                ("Create an OAuth client ID of type Desktop app and download its JSON file.", sv::CONSOLE_NEW_CLIENT),
            ]
            .into_iter()
            .enumerate()
            {
                if w::step(ui, i + 1, what, url) {
                    let _ = open::that(url);
                }
            }
            w::section(ui, None, |ui| {
                let width = ui.available_width();
                if w::button(ui, w::Kind::Secondary, "Load the JSON file…", width, "Fills in both fields", None).clicked() {
                    if let Some(p) = rfd::FileDialog::new().add_filter("Google client JSON", &["json"]).pick_file() {
                        match std::fs::read_to_string(&p).map_err(|e| e.to_string()).and_then(|t| sv::parse_client_json(&t)) {
                            Ok((id, secret)) => (d.client_id, d.client_secret, d.error) = (id, secret, None),
                            Err(e) => d.error = Some(e),
                        }
                    }
                }
                w::text_row(ui, "Client ID", &mut d.client_id, false, "….apps.googleusercontent.com");
                w::text_row(ui, "Client secret", &mut d.client_secret, true, "");
                w::value_row(ui, "Stored on this PC in", &sv::data_dir().display().to_string());
                if let Some(e) = &d.error {
                    w::status(ui, w::State::Bad, e, None);
                }
            });
            let ok = d.client_id.trim().ends_with(".apps.googleusercontent.com");
            w::actions(ui, |ui| {
                let blocked = (!ok).then_some("The Client ID ends with .apps.googleusercontent.com");
                go = w::button(ui, w::Kind::Primary, "Sign in", 0.0, "", blocked).clicked();
                close = w::button(ui, w::Kind::Secondary, "Cancel", 0.0, "", None).clicked();
            });
        });
        if go {
            let mut a = self.sv.account.clone();
            if a.client_id.trim() != d.client_id.trim() {
                a.refresh_token.clear();
            }
            a.client_id = d.client_id.trim().to_string();
            a.client_secret = d.client_secret.trim().to_string();
            match sv::save_account(&a) {
                Ok(()) => {
                    self.sv.account = a;
                    self.sv_start_sign_in(ctx);
                }
                Err(e) => {
                    d.error = Some(e);
                    self.sv.setup = Some(d);
                }
            }
        } else if !close && !esc {
            self.sv.setup = Some(d);
        }
    }

    /// Publishing makes the photo public, so it is confirmed first.
    pub(super) fn sv_confirm_dialog(&mut self, ctx: &egui::Context) {
        if !self.sv.confirm {
            return;
        }
        let Some(doc) = &self.doc else {
            self.sv.confirm = false;
            return;
        };
        let (lat, lng) = doc.photo.gps.unwrap_or_default();
        let heading = self.sv_heading().map(|h| format!("{:.0}°", h.rem_euclid(360.0))).unwrap_or_else(|| "Not set".into());
        let (mut go, mut close) = (false, false);
        let esc = w::dialog(ctx, "street-view-publish", "Publish to Street View?", 360.0, |ui| {
            w::value_row(ui, "Photo", &doc.name());
            w::value_row(ui, "Size", &format!("{:.1} MB", doc.file_size as f64 / 1_048_576.0));
            w::value_row(ui, "Location", &format!("{lat:.5}, {lng:.5}"));
            w::value_row(ui, "Heading", &heading);
            w::text(ui, "The photo becomes public under your Google account.");
            w::actions(ui, |ui| {
                go = w::button(ui, w::Kind::Primary, "Publish", 0.0, "", None).clicked();
                close = w::button(ui, w::Kind::Secondary, "Cancel", 0.0, "", None).clicked();
            });
        });
        if go || close || esc {
            self.sv.confirm = false;
        }
        if go {
            self.sv_start_publish(ctx);
        }
    }
}
