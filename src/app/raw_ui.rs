//! RAW (Insta360 ONE X2 / X5 DNG) parts of the window: opening a DNG, the development progress card,
//! the engine setup dialog and the RAW section of Settings.

use super::*;
use crate::rawengine::{Engine, Manifest, Progress};
use std::sync::mpsc::Sender;

pub(super) struct DevelopJob {
    path: PathBuf,
    rx: Receiver<rawjob::Msg>,
    cancel: Arc<AtomicBool>,
    stage: String,
    fraction: Option<f32>,
    started: f64,
}

pub(super) struct EngineDialog {
    /// DNG to develop once an engine is ready.
    pending: Option<PathBuf>,
    /// Installations found on this PC (filled in by a background scan).
    existing: Option<Vec<(PathBuf, String)>>,
    scan: Option<Receiver<Vec<(PathBuf, String)>>>,
    error: Option<String>,
}

impl EngineDialog {
    fn new(pending: Option<PathBuf>, ctx: &egui::Context) -> EngineDialog {
        let (tx, rx) = channel();
        let c = ctx.clone();
        std::thread::spawn(move || {
            let _ = tx.send(rawengine::find_existing());
            c.request_repaint();
        });
        EngineDialog { pending, existing: None, scan: Some(rx), error: None }
    }
}

pub(super) struct Install {
    rx: Receiver<InstallMsg>,
    cancel: Arc<AtomicBool>,
    progress: Option<Progress>,
    manifest: Manifest,
}

enum InstallMsg {
    Progress(Progress),
    Done(Result<Engine, String>),
}

fn mb(b: u64) -> f64 {
    b as f64 / 1_048_576.0
}

impl App {
    /// Open a DNG: check it, then develop it (or first ask for an engine).
    pub(super) fn open_dng(&mut self, ctx: &egui::Context, path: PathBuf) {
        if let Err(e) = x5::quick_check(&path) {
            self.load_error = Some(format!("{}: {e}", file_name(&path)));
            self.toast(ctx, format!("{} {e}", ic::WARNING_CIRCLE), true);
            return;
        }
        match rawengine::active() {
            Some(engine) => self.start_develop(ctx, path, engine),
            None => {
                if matches!(self.auto.as_ref().map(|a| &a.kind), Some(auto::Kind::SelfTest(_))) {
                    // Self-tests never ask (and never download anything; screenshots click nothing).
                    self.load_error = Some("No RAW engine is set up.".into());
                    return;
                }
                self.engine_dialog = Some(EngineDialog::new(Some(path), ctx));
            }
        }
    }

    fn start_develop(&mut self, ctx: &egui::Context, path: PathBuf, engine: Engine) {
        if let Some(dir) = path.parent() {
            self.settings.last_dir = Some(dir.to_path_buf());
            self.list = list_jpegs(dir);
        }
        let (tx, rx) = channel();
        let cancel = Arc::new(AtomicBool::new(false));
        let c = ctx.clone();
        let opts = rawjob::Options { stitch: self.settings.x5_stitch, width: None };
        rawjob::spawn(path.clone(), engine, rawjob::default_profile(), opts, cancel.clone(), tx, move || c.request_repaint());
        self.load_error = None;
        self.develop = Some(DevelopJob {
            path,
            rx,
            cancel,
            stage: "Reading the DNG…".into(),
            fraction: None,
            started: ctx.input(|i| i.time),
        });
    }

    pub(super) fn poll_develop(&mut self, ctx: &egui::Context) {
        loop {
            let Some(job) = &mut self.develop else { return };
            let Ok(msg) = job.rx.try_recv() else { return };
            match msg {
                rawjob::Msg::Stage(s, f) => {
                    job.stage = s;
                    job.fraction = f;
                }
                rawjob::Msg::Preview(d) => {
                    let path = job.path.clone();
                    if let Ok(doc) = doc_from_developed(path, d) {
                        self.show_developed(doc);
                    }
                }
                rawjob::Msg::Done(res) => {
                    let job = self.develop.take().expect("job present");
                    let secs = ctx.input(|i| i.time) - job.started;
                    match res.and_then(|d| doc_from_developed(job.path.clone(), d)) {
                        Ok(doc) => {
                            self.show_developed(doc);
                            self.toast(ctx, format!("{} Developed {} in {secs:.0} s", ic::CHECK_CIRCLE, file_name(&job.path)), false);
                        }
                        Err(e) => {
                            // Don't leave the quick preview around as if it were a result.
                            if self.doc.as_ref().map(|d| d.raw.as_ref().map(|r| !r.full).unwrap_or(false)).unwrap_or(false) {
                                self.doc = None;
                                self.doc_serial += 1;
                            }
                            if e == "Cancelled." {
                                self.toast(ctx, format!("{} Development cancelled – nothing was saved", ic::X_CIRCLE), false);
                            } else {
                                self.load_error = Some(format!("{}: {e}", file_name(&job.path)));
                                self.toast(ctx, format!("{} {e}", ic::WARNING_CIRCLE), true);
                            }
                        }
                    }
                }
            }
        }
    }

    fn show_developed(&mut self, doc: Doc) {
        let same = self.doc.as_ref().map(|d| d.path == doc.path).unwrap_or(false);
        if !same {
            self.reset_view();
        }
        self.velocity = Vec2::ZERO;
        self.doc = Some(doc);
        self.doc_serial += 1;
        self.load_error = None;
        self.reset_edits();
        self.clear_history();
    }

    /// Stop a running development (the job removes its files).
    pub(super) fn cancel_develop(&mut self) {
        if let Some(j) = &mut self.develop {
            j.cancel.store(true, Ordering::Relaxed);
            j.stage = "Cancelling – removing work files…".into();
            j.fraction = None;
        }
    }

    /// Progress card at the bottom of the view while a DNG develops.
    pub(super) fn develop_card(&mut self, ui: &mut Ui, rect: Rect) {
        let Some(job) = &self.develop else { return };
        let now = ui.ctx().input(|i| i.time);
        let preview = self.doc.as_ref().map(|d| d.path == job.path).unwrap_or(false);
        let size = Vec2::new(420.0, 92.0);
        let center = if preview { Pos2::new(rect.center().x, rect.max.y - 70.0) } else { rect.center() };
        let r = Rect::from_center_size(center, size);
        let mut cancel = false;
        let cancelling = job.cancel.load(Ordering::Relaxed);
        let (stage, fraction, name) = (job.stage.clone(), job.fraction, file_name(&job.path));
        ui.scope_builder(egui::UiBuilder::new().max_rect(r), |ui| {
            egui::Frame::new()
                .fill(theme::CARD)
                .corner_radius(14)
                .stroke(Stroke::new(1.0, BORDER))
                .inner_margin(Margin::symmetric(16, 12))
                .show(ui, |ui| {
                    ui.set_width(size.x - 32.0);
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(ic::APERTURE).size(18.0).color(ACCENT));
                        ui.label(RichText::new(format!("Developing {name}")).size(13.5).strong().color(TEXT));
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            let b = egui::Button::new(RichText::new(if cancelling { "Cancelling…" } else { "Cancel" }).size(12.5));
                            if ui.add_enabled(!cancelling, b).on_hover_text("Stop and discard the development (the DNG is not changed)").clicked() {
                                cancel = true;
                            }
                        });
                    });
                    ui.label(RichText::new(&stage).size(12.5).color(WEAK));
                    let bar = match fraction {
                        Some(f) => egui::ProgressBar::new(f).desired_height(6.0),
                        // Indeterminate: a slow sweep.
                        None => egui::ProgressBar::new(((now * 0.35).fract()) as f32).desired_height(6.0),
                    };
                    ui.add(bar.fill(ACCENT));
                    if preview {
                        theme::hint(ui, "Quick preview – look around while the full-quality panorama is made.");
                    }
                });
        });
        ui.ctx().request_repaint_after(std::time::Duration::from_millis(100));
        if cancel {
            self.cancel_develop();
        }
    }

    /// Cancel a running development before the window closes and wait for its clean-up.
    pub(super) fn finish_develop_on_exit(&mut self) {
        let Some(job) = self.develop.take() else { return };
        job.cancel.store(true, Ordering::Relaxed);
        let until = std::time::Instant::now() + std::time::Duration::from_secs(8);
        while std::time::Instant::now() < until {
            match job.rx.recv_timeout(std::time::Duration::from_millis(200)) {
                Ok(rawjob::Msg::Done(_)) | Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
                _ => {}
            }
        }
    }

    // ---- Engine set-up ---------------------------------------------------------------------------

    fn start_install(&mut self, ctx: &egui::Context, m: Manifest) {
        if self.install.is_some() {
            return;
        }
        let (tx, rx): (Sender<InstallMsg>, _) = channel();
        let cancel = Arc::new(AtomicBool::new(false));
        let (c, cc, mm) = (ctx.clone(), cancel.clone(), m.clone());
        std::thread::spawn(move || {
            let t2 = tx.clone();
            let c2 = c.clone();
            let res = rawengine::install(
                &mm,
                &move |p| {
                    let _ = t2.send(InstallMsg::Progress(p));
                    c2.request_repaint();
                },
                &cc,
            );
            let _ = tx.send(InstallMsg::Done(res));
            c.request_repaint();
        });
        self.install_error = None;
        self.install = Some(Install { rx, cancel, progress: None, manifest: m });
    }

    pub(super) fn poll_install(&mut self, ctx: &egui::Context) {
        loop {
            let Some(inst) = &mut self.install else { return };
            let Ok(msg) = inst.rx.try_recv() else { return };
            match msg {
                InstallMsg::Progress(p) => inst.progress = Some(p),
                InstallMsg::Done(res) => {
                    self.install = None;
                    match res {
                        Ok(e) => self.engine_ready(ctx, e),
                        Err(e) if e == "Cancelled." => self.install_error = None,
                        Err(e) => self.install_error = Some(e),
                    }
                }
            }
        }
    }

    /// An engine was selected: continue with the waiting DNG, if any.
    fn engine_ready(&mut self, ctx: &egui::Context, e: Engine) {
        self.install_error = None;
        self.toast(ctx, format!("{} RawTherapee {} is ready", ic::CHECK_CIRCLE, e.version), false);
        if let Some(d) = self.engine_dialog.take() {
            if let Some(p) = d.pending {
                if !self.busy() {
                    self.start_develop(ctx, p, e);
                }
            }
        }
    }

    fn use_external_path(&mut self, ctx: &egui::Context, p: &Path) {
        match rawengine::use_external(p) {
            Ok(e) => self.engine_ready(ctx, e),
            Err(err) => {
                if let Some(d) = &mut self.engine_dialog {
                    d.error = Some(err.clone());
                }
                self.install_error = Some(err);
            }
        }
    }

    fn browse_for_cli(&mut self, ctx: &egui::Context) {
        let mut dlg = rfd::FileDialog::new().add_filter("rawtherapee-cli.exe", &["exe"]).set_title("Choose rawtherapee-cli.exe");
        if let Some(pf) = std::env::var_os("ProgramFiles") {
            dlg = dlg.set_directory(PathBuf::from(pf));
        }
        if let Some(p) = dlg.pick_file() {
            self.use_external_path(ctx, &p);
        }
    }

    /// Download progress line and Cancel button (shared by both dialogs).
    fn install_progress(&mut self, ui: &mut Ui) {
        let Some(inst) = &self.install else { return };
        let (text, f) = match &inst.progress {
            None => ("Connecting to GitHub…".to_string(), None),
            Some(Progress::Downloading { done, total }) => {
                (format!("Downloading {:.1} of {:.1} MB", mb(*done), mb(*total)), Some(*done as f32 / (*total).max(1) as f32))
            }
            Some(Progress::Verifying) => ("Checking the SHA-256 checksum…".into(), None),
            Some(Progress::Extracting { done, total }) => {
                (format!("Unpacking {:.0} of {:.0} MB", mb(*done), mb(*total)), Some(*done as f32 / (*total).max(1) as f32))
            }
            Some(Progress::Testing) => ("Testing the engine…".into(), None),
        };
        let now = ui.ctx().input(|i| i.time);
        ui.label(RichText::new(format!("{} RawTherapee {}", ic::DOWNLOAD_SIMPLE, inst.manifest.version)).size(13.0).strong().color(TEXT));
        ui.label(RichText::new(text).size(12.5).color(WEAK));
        ui.add(egui::ProgressBar::new(f.unwrap_or(((now * 0.35).fract()) as f32)).desired_height(6.0).fill(ACCENT));
        let cancelling = inst.cancel.load(Ordering::Relaxed);
        if ui.add_enabled(!cancelling, egui::Button::new(if cancelling { "Cancelling…" } else { "Cancel download" })).clicked() {
            inst.cancel.store(true, Ordering::Relaxed);
        }
        ui.ctx().request_repaint_after(std::time::Duration::from_millis(100));
    }

    /// First DNG without an engine: Download & Enable / Use existing installation / Cancel.
    pub(super) fn engine_dialog(&mut self, ctx: &egui::Context) {
        let Some(d) = &mut self.engine_dialog else { return };
        if let Some(rx) = &d.scan {
            if let Ok(v) = rx.try_recv() {
                d.existing = Some(v);
                d.scan = None;
            }
        }
        let existing = d.existing.clone();
        let scanning = d.scan.is_some();
        let dialog_error = d.error.clone();
        let m = rawengine::recommended();
        let installing = self.install.is_some();
        let mut action: Option<u8> = None;
        let mut use_path: Option<PathBuf> = None;
        let frame = egui::Frame::new().fill(theme::CARD).corner_radius(12).stroke(Stroke::new(1.0, BORDER)).inner_margin(Margin::same(20));
        egui::Modal::new(egui::Id::unique("pano360-raw-engine")).frame(frame).show(ctx, |ui| {
            ui.set_width(470.0);
            ui.spacing_mut().item_spacing.y = 6.0;
            ui.horizontal(|ui| {
                ui.label(RichText::new(ic::APERTURE).size(22.0).color(ACCENT));
                ui.label(RichText::new("Develop RAW photos").size(17.0).strong().color(TEXT));
            });
            ui.label(
                RichText::new(
                    "Pano360 develops Insta360 ONE X2 and X5 DNG files with RawTherapee, a free open-source RAW developer. \
                     It is not included with Pano360 and is only needed for DNG files. Your photos stay on this PC.",
                )
                .size(13.0)
                .color(WEAK),
            );
            ui.add_space(6.0);
            if installing {
                self.install_progress(ui);
                return;
            }
            // Option 1: download (recommended).
            egui::Frame::new().fill(theme::FIELD).corner_radius(10).inner_margin(Margin::same(12)).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.label(RichText::new(format!("{} Download & enable", ic::DOWNLOAD_SIMPLE)).size(14.0).strong().color(TEXT));
                    theme::badge(ui, ic::STAR, "Recommended", OK);
                });
                theme::hint(
                    ui,
                    &format!(
                        "RawTherapee {} for Windows x64 from the official GitHub release · {:.0} MB download, {:.0} MB on disk · \
                         checked against a pinned SHA-256 checksum · no administrator rights needed.",
                        m.version,
                        mb(m.archive_bytes),
                        mb(m.unpacked_bytes)
                    ),
                );
                if theme::primary(ui, true, format!("{}  Download & enable", ic::DOWNLOAD_SIMPLE), ui.available_width()).clicked() {
                    action = Some(0);
                }
            });
            // Option 2: an existing installation.
            egui::Frame::new().fill(theme::FIELD).corner_radius(10).inner_margin(Margin::same(12)).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.label(RichText::new(format!("{} Use existing installation", ic::FOLDER_OPEN)).size(14.0).strong().color(TEXT));
                match &existing {
                    None if scanning => theme::hint(ui, "Looking for RawTherapee on this PC…"),
                    Some(list) if !list.is_empty() => {
                        for (p, v) in list {
                            ui.horizontal(|ui| {
                                let tested = rawengine::approved().iter().any(|a| &a.version == v);
                                let t = format!("RawTherapee {v}{}", if tested { "" } else { " (untested version)" });
                                ui.label(RichText::new(t).size(12.5).color(if tested { TEXT } else { WARN }))
                                    .on_hover_text(p.display().to_string());
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    if ui.button("Use").clicked() {
                                        use_path = Some(p.clone());
                                    }
                                });
                            });
                        }
                    }
                    _ => theme::hint(ui, "No installation found in the usual folders."),
                }
                theme::hint(ui, "Pano360 only runs it; it never changes, updates or removes your installation or its settings.");
                if theme::secondary(ui, true, format!("{}  Locate rawtherapee-cli.exe…", ic::MAGNIFYING_GLASS), ui.available_width()).clicked() {
                    action = Some(1);
                }
            });
            if let Some(e) = dialog_error.as_ref().or(self.install_error.as_ref()) {
                ui.label(RichText::new(format!("{} {e}", ic::WARNING_CIRCLE)).size(12.5).color(BAD));
            }
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                theme::hint(ui, "RawTherapee is GPL-3.0 software by the RawTherapee project.");
                ui.hyperlink_to(RichText::new("Source").size(12.0), &m.source);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui.add(egui::Button::new("Cancel").min_size(Vec2::new(80.0, 30.0))).clicked() {
                        action = Some(2);
                    }
                });
            });
            if ui.input(|i| i.key_pressed(Key::Escape)) {
                action = Some(2);
            }
        });
        if let Some(p) = use_path {
            self.use_external_path(ctx, &p);
        }
        match action {
            Some(0) => self.start_install(ctx, m),
            Some(1) => self.browse_for_cli(ctx),
            Some(2) => {
                self.engine_dialog = None;
                self.install_error = None;
                self.toast(ctx, format!("{} RAW development not set up – JPEG panoramas work as before", ic::INFO), false);
            }
            _ => {}
        }
    }

    /// Settings: RAW processing.
    pub(super) fn settings_dialog(&mut self, ctx: &egui::Context) {
        if !self.settings_open {
            return;
        }
        let active = rawengine::active();
        let previous = rawengine::previous();
        let update = rawengine::update_available();
        let m = rawengine::recommended();
        let profile = rawjob::default_profile();
        let installing = self.install.is_some();
        let mut close = false;
        let mut act: Option<&'static str> = None;
        let frame = egui::Frame::new().fill(theme::CARD).corner_radius(12).stroke(Stroke::new(1.0, BORDER)).inner_margin(Margin::same(20));
        egui::Modal::new(egui::Id::unique("pano360-settings")).frame(frame).show(ctx, |ui| {
            ui.set_width(480.0);
            ui.spacing_mut().item_spacing.y = 6.0;
            ui.horizontal(|ui| {
                ui.label(RichText::new(ic::GEAR_SIX).size(22.0).color(ACCENT));
                ui.label(RichText::new("Settings").size(17.0).strong().color(TEXT));
            });
            ui.add_space(4.0);
            ui.label(RichText::new(format!("{} RAW processing", ic::APERTURE)).size(14.0).strong().color(TEXT));
            theme::hint(ui, "Only needed for Insta360 ONE X2 and X5 DNG files. JPEG panoramas never use it.");
            egui::Frame::new().fill(theme::FIELD).corner_radius(10).inner_margin(Margin::same(12)).show(ui, |ui| {
                ui.set_width(ui.available_width());
                match &active {
                    Some(e) => {
                        ui.horizontal(|ui| {
                            ui.label(RichText::new(format!("{} RawTherapee {}", ic::CHECK_CIRCLE, e.version)).size(13.5).strong().color(OK));
                            let who = if e.managed { "downloaded by Pano360" } else { "your installation" };
                            theme::hint(ui, who);
                            if e.tested() {
                                theme::badge(ui, ic::SEAL_CHECK, "Tested", OK);
                            } else {
                                theme::badge(ui, ic::WARNING, "Untested version", WARN);
                            }
                        });
                        ui.add(egui::Label::new(RichText::new(e.exe.display().to_string()).size(11.5).color(WEAK)).wrap());
                    }
                    None => {
                        ui.label(RichText::new(format!("{} Not set up", ic::CIRCLE_DASHED)).size(13.5).color(WEAK));
                        theme::hint(ui, "Opening a DNG offers to set it up.");
                    }
                }
                ui.label(RichText::new(format!("Profile: {} ({}) – the tested default for both cameras", profile.name, profile.revision)).size(12.5).color(TEXT));
            });
            // X5 stitch geometry (ONE X2 files always use the shared model).
            ui.label(RichText::new("X5 stitching").size(13.0).strong().color(TEXT));
            ui.horizontal_wrapped(|ui| {
                ui.radio_value(&mut self.settings.x5_stitch, x5::StitchChoice::Classic, "Classic (x5-72mp-1, default)")
                    .on_hover_text("The tested X5 geometry");
                ui.radio_value(&mut self.settings.x5_stitch, x5::StitchChoice::Shared, "Shared model (dual-x5-1, experimental)")
                    .on_hover_text("Uses the lens calibration stored in each photo. Tighter seams on most test scenes, worse on some. Files without that calibration use Classic.");
            });
            theme::hint(ui, "Applies to the next X5 DNG you open. ONE X2 photos always use the shared model (dual-x2-1).");
            if installing {
                self.install_progress(ui);
            } else {
                ui.horizontal_wrapped(|ui| {
                    let managed_ok = active.as_ref().map(|e| e.managed && e.version == m.version).unwrap_or(false);
                    if let Some(u) = &update {
                        if ui.button(format!("{} Update to RawTherapee {}", ic::ARROW_CIRCLE_UP, u.version)).on_hover_text("Installed next to the current version; you can switch back").clicked() {
                            act = Some("install");
                        }
                    } else if !managed_ok
                        && ui
                            .button(format!("{} Download RawTherapee {}", ic::DOWNLOAD_SIMPLE, m.version))
                            .on_hover_text(format!("{:.0} MB from the official GitHub release, SHA-256 checked", mb(m.archive_bytes)))
                            .clicked()
                    {
                        act = Some("install");
                    }
                    if ui.button(format!("{} Use existing installation…", ic::FOLDER_OPEN)).clicked() {
                        act = Some("browse");
                    }
                    if let Some(p) = &previous {
                        if ui.button(format!("{} Switch back to RawTherapee {}", ic::ARROW_COUNTER_CLOCKWISE, p.version)).clicked() {
                            act = Some("rollback");
                        }
                    }
                    if active.is_some() && ui.button(format!("{} Stop using it", ic::PROHIBIT)).on_hover_text("Files stay on disk; opening a DNG asks again").clicked() {
                        act = Some("off");
                    }
                    if ui.button(format!("{} Open engine folder", ic::FOLDER_SIMPLE)).clicked() {
                        act = Some("folder");
                    }
                    if !rawengine::installed_versions().is_empty()
                        && ui.button(format!("{} Remove unused downloads", ic::TRASH)).on_hover_text("Keeps the active and the previous version").clicked()
                    {
                        act = Some("clean");
                    }
                });
            }
            if let Some(e) = &self.install_error {
                ui.label(RichText::new(format!("{} {e}", ic::WARNING_CIRCLE)).size(12.5).color(BAD));
            }
            theme::hint(
                ui,
                "Pano360 never updates RawTherapee on its own: only versions tested with Pano360 are offered, \
                 each is checked against its SHA-256 checksum, installed next to the previous one and can be switched back. \
                 Developing works offline once it is set up.",
            );
            theme::hint(ui, &format!("Work files: {} (removed automatically).", rawjob::jobs_dir().display()));
            ui.horizontal_wrapped(|ui| {
                theme::hint(ui, "RawTherapee is GPL-3.0 software by the RawTherapee project, not part of Pano360.");
                ui.hyperlink_to(RichText::new("Source").size(12.0), &m.source);
            });
            ui.add_space(4.0);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if theme::primary(ui, true, "Close", 90.0).clicked() {
                    close = true;
                }
            });
            if ui.input(|i| i.key_pressed(Key::Escape)) {
                close = true;
            }
        });
        match act {
            Some("install") => self.start_install(ctx, update.unwrap_or(m)),
            Some("browse") => {
                self.install_error = None;
                self.browse_for_cli(ctx);
            }
            Some("rollback") => match rawengine::rollback() {
                Ok(e) => self.toast(ctx, format!("{} Using RawTherapee {} again", ic::CHECK_CIRCLE, e.version), false),
                Err(e) => self.install_error = Some(e),
            },
            Some("off") => {
                if let Err(e) = rawengine::deactivate() {
                    self.install_error = Some(e);
                }
            }
            Some("folder") => {
                let d = rawengine::engines_dir();
                let _ = std::fs::create_dir_all(&d);
                let _ = open::that(d);
            }
            Some("clean") => match rawengine::remove_unused() {
                Ok(n) => self.toast(ctx, format!("{} Removed {n} unused engine download(s)", ic::CHECK_CIRCLE), false),
                Err(e) => self.install_error = Some(e),
            },
            _ => {}
        }
        if close {
            self.settings_open = false;
            if self.install.is_none() {
                self.install_error = None;
            }
        }
    }

    /// Where a RAW panorama came from (shown in the file card).
    pub(super) fn raw_info(ui: &mut Ui, raw: &RawDoc) {
        let i = &raw.info;
        if !raw.full {
            ui.label(RichText::new(format!("{} Quick preview – developing…", ic::HOURGLASS)).size(12.5).color(WARN));
        }
        theme::hint(ui, &format!("{} Developed from the DNG with {} · {}", ic::APERTURE, i.engine, i.profile));
        let experimental = if i.stitch.starts_with("dual-x5") { ", experimental" } else { "" };
        theme::hint(ui, &format!("{} · stitched by Pano360 ({}{experimental}), not by the camera maker's software.", i.camera, i.stitch));
        if !i.leveled {
            let why = if i.camera.contains("ONE X2") { "Kept as shot (the ONE X2's tilt data is not read yet)" } else { "No gravity data in the file" };
            ui.label(RichText::new(format!("{} {why}: the horizon may tilt – use Recenter & level.", ic::WARNING)).size(12.5).color(WARN));
        }
        if raw.full {
            theme::hint(ui, "Not saved yet. \"Save as JPEG…\" writes a new file; the DNG is never changed.");
        }
    }
}
