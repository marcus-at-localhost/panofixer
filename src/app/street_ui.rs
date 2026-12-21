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
                    self.toast(ctx, format!("{} Google account connected", ic::CHECK_CIRCLE), false);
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
                            self.toast(ctx, format!("{} Published – Street View ID saved in the photo", ic::CHECK_CIRCLE), false);
                        }
                        Err(e) => {
                            self.sv.error = Some(format!("Published, but the Street View ID could not be saved in the photo: {e}"));
                            self.toast(ctx, format!("{} Published to Street View", ic::CHECK_CIRCLE), false);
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
}
