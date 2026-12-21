//! RAW (Insta360 ONE X2 / X5 DNG) parts of the window: opening a DNG, the development progress card,
//! the RAW development card (Balanced color rendering, RAW profile changes and comparison), the
//! engine setup dialog and the RAW section of Settings.

use super::*;
use crate::rawengine::{Engine, Manifest, Progress};
use crate::rawjob::Profile;
use crate::seam;
use rayon::prelude::*;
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

    /// Open one of the camera's own 360° photos (INSP): checked here, then decoded and stitched
    /// on the background worker without a RAW engine. The photo is never changed.
    pub(super) fn open_insp(&mut self, ctx: &egui::Context, path: PathBuf) {
        let checked = std::fs::read(&path).map_err(|e| format!("Could not read the photo: {e}")).and_then(|b| x5::Insp::parse(&b).map(|_| ()));
        if let Err(e) = checked {
            self.load_error = Some(format!("{}: {e}", file_name(&path)));
            self.toast(ctx, format!("{} {e}", ic::WARNING_CIRCLE), true);
            return;
        }
        if let Some(dir) = path.parent() {
            self.settings.last_dir = Some(dir.to_path_buf());
        }
        let (tx, rx) = channel();
        let cancel = Arc::new(AtomicBool::new(false));
        let c = ctx.clone();
        let alignment = if self.settings.seam_flow { seam::Alignment::Flow } else { seam::Alignment::Standard };
        let opts = rawjob::Options { stitch: self.settings.x5_stitch, width: None, preview: false, balanced: None, alignment };
        rawjob::spawn_insp(path.clone(), opts, cancel.clone(), tx, move || c.request_repaint());
        self.load_error = None;
        self.develop = Some(DevelopJob {
            path,
            rx,
            cancel,
            stage: "Reading the photo…".into(),
            fraction: None,
            started: ctx.input(|i| i.time),
        });
    }

    fn start_develop(&mut self, ctx: &egui::Context, path: PathBuf, engine: Engine) {
        if let Some(dir) = path.parent() {
            self.settings.last_dir = Some(dir.to_path_buf());
        }
        let (tx, rx) = channel();
        let cancel = Arc::new(AtomicBool::new(false));
        let c = ctx.clone();
        let alignment = if self.settings.seam_flow { seam::Alignment::Flow } else { seam::Alignment::Standard };
        let opts = rawjob::Options { stitch: self.settings.x5_stitch, width: None, preview: true, balanced: None, alignment };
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
                    let photo = x5::is_insp(&job.path);
                    match res.and_then(|d| doc_from_developed(job.path.clone(), d)) {
                        Ok(doc) => {
                            self.show_developed(doc);
                            let verb = if photo { "Stitched" } else { "Developed" };
                            self.toast(ctx, format!("{} {verb} {} in {secs:.0} s", ic::CHECK_CIRCLE, file_name(&job.path)), false);
                        }
                        Err(e) => {
                            // Don't leave the quick preview around as if it were a result.
                            if self.doc.as_ref().map(|d| d.raw.as_ref().map(|r| !r.full).unwrap_or(false)).unwrap_or(false) {
                                self.doc = None;
                                self.doc_serial += 1;
                            }
                            if e == "Canceled." {
                                self.toast(ctx, format!("{} Canceled – nothing was saved", ic::X_CIRCLE), false);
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
        // Opening a DNG always starts with Natural and Balanced off.
        self.new_document();
        self.update_browse_list(&doc.path);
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
                        ui.label(RichText::new(format!("{} {}", ic::APERTURE, if x5::is_insp(&job.path) { format!("Stitching {name}") } else { format!("Developing {name}") })).size(13.5).strong().color(TEXT));
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            let b = egui::Button::new(RichText::new(if cancelling { "Cancelling…" } else { "Cancel" }).size(12.5));
                            if ui.add_enabled(!cancelling, b).on_hover_text("Stop and discard the work (the original file is not changed)").clicked() {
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

    /// Cancel a running development or profile change before the window closes and wait for
    /// its clean-up.
    pub(super) fn finish_develop_on_exit(&mut self) {
        let until = std::time::Instant::now() + std::time::Duration::from_secs(8);
        if let Some(job) = self.develop.take() {
            job.cancel.store(true, Ordering::Relaxed);
            while std::time::Instant::now() < until {
                match job.rx.recv_timeout(std::time::Duration::from_millis(200)) {
                    Ok(rawjob::Msg::Done(_)) | Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
                    _ => {}
                }
            }
        }
        if let Some(job) = self.switch.take() {
            job.cancel.store(true, Ordering::Relaxed);
            while std::time::Instant::now() < until {
                match job.rx.recv_timeout(std::time::Duration::from_millis(200)) {
                    Ok(SwitchMsg::Done(_)) | Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
                    _ => {}
                }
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
                        Err(e) if e == "Canceled." => self.install_error = None,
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
                ui.label(RichText::new(format!("Default profile: {} ({}) for both cameras", profile.name, profile.revision)).size(12.5).color(TEXT));
                theme::hint(ui, "Every DNG opens with Natural. Change the profile or try Balanced per photo in the RAW development card.");
            });
            // Stitching: the X5 geometry and the optional seam alignment (no engine needed).
            ui.label(RichText::new("Stitching").size(13.0).strong().color(TEXT));
            ui.label(RichText::new("X5 geometry").size(12.5).color(TEXT));
            ui.horizontal_wrapped(|ui| {
                ui.radio_value(&mut self.settings.x5_stitch, x5::StitchChoice::Classic, "Classic (x5-72mp-1, default)")
                    .on_hover_text("The tested X5 geometry");
                ui.radio_value(&mut self.settings.x5_stitch, x5::StitchChoice::Shared, "Shared model (dual-x5-1, experimental)")
                    .on_hover_text("Uses the lens calibration stored in each photo. Tighter seams on most test scenes, worse on some. Files without that calibration use Classic.");
            });
            theme::hint(ui, "Applies to the next X5 DNG you open. ONE X2 photos always use the shared model (dual-x2-1).");
            ui.checkbox(&mut self.settings.seam_flow, "Improve seams with optical flow (experimental)")
                .on_hover_text("Matches detail across the seam and moves both lenses half way. Off by default.");
            theme::hint(ui, "Applies to the next supported DNG or INSP you open, ONE X2 and X5, with any geometry. May reduce double edges near the seam. Check fine lines and branches. Reopen the photo to change it.");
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

    /// Where a RAW panorama came from (shown in the file card), with the Balanced table and
    /// amount if it is applied.
    pub(super) fn raw_info(ui: &mut Ui, raw: &RawDoc, balanced: Option<String>) {
        let i = &raw.info;
        if !raw.full {
            ui.label(RichText::new(format!("{} Quick preview – developing…", ic::HOURGLASS)).size(12.5).color(WARN));
        }
        let photo = i.source_kind == x5::Format::Insp;
        if photo {
            theme::hint(ui, &format!("{} One of the camera's 360° photos (INSP), stitched into a panorama", ic::APERTURE));
        } else {
            theme::hint(ui, &format!("{} Developed from the DNG with {} · {}", ic::APERTURE, i.engine, i.profile));
        }
        if let Some(b) = balanced {
            theme::hint(ui, &format!("{} Color rendering: Balanced ({b})", ic::SWATCHES));
        }
        let experimental = if i.stitch.starts_with("dual-x5") { ", experimental" } else { "" };
        theme::hint(ui, &format!("{} · stitched by Pano360 ({}{experimental}), not by the camera maker's software.", i.camera, i.stitch));
        if i.alignment.requested == seam::Alignment::Flow || i.alignment.result == "flow" {
            let color = if i.alignment.result == "fallback" { WARN } else { WEAK };
            ui.label(RichText::new(format!("{} Seam alignment: {}", ic::FLOW_ARROW, i.alignment.status())).size(12.5).color(color));
        }
        if !i.leveled {
            let why = if i.camera.contains("ONE X2") { "Kept as shot (the ONE X2's tilt data is not read yet)" } else { "No gravity data in the file" };
            ui.label(RichText::new(format!("{} {why}: the horizon may tilt – use Recenter & level.", ic::WARNING)).size(12.5).color(WARN));
        }
        if raw.full {
            let original = if photo { "photo" } else { "DNG" };
            theme::hint(ui, &format!("Not saved yet. \"Save as JPEG…\" writes a new file; the {original} is never changed."));
        }
    }
}

// ---- RAW profile changes in the open document -----------------------------------------------------

/// Rows per compressed chunk of the previous development.
const PACK_ROWS: usize = 32;
/// Largest compressed previous development kept in memory. Above it only the comparison preview is
/// kept and returning needs a new development.
const PREV_MAX_BYTES: usize = 192 << 20;
/// Width limit of the comparison preview of the previous development.
const PREV_PREVIEW_W: usize = 6144;

/// A same-document RAW profile change running in the background.
pub(super) struct SwitchJob {
    doc_id: u64,
    request: u64,
    pub(super) from: &'static Profile,
    pub(super) to: &'static Profile,
    /// Returning to the kept previous development (no engine run).
    restoring: bool,
    rx: Receiver<SwitchMsg>,
    cancel: Arc<AtomicBool>,
    stage: String,
    fraction: Option<f32>,
    started: f64,
}

pub(super) enum SwitchMsg {
    Stage(String, Option<f32>),
    /// The new document and the packed previous one.
    Done(Result<(Doc, PrevBase), String>),
}

/// The previous development of the open DNG: lossless compressed pixels (if they fit the bound),
/// its JPEG bytes and a reduced preview for comparing at the same framing.
pub(super) struct PrevBase {
    pub(super) profile: &'static Profile,
    info: rawjob::Provenance,
    embedded: Result<(), String>,
    source: rawjob::SourceId,
    exif: rawjob::ExifSource,
    jpeg: Vec<u8>,
    packed: Option<Packed>,
    pub(super) preview: Arc<Pano>,
    w: u32,
    h: u32,
}

/// RGB rows, each filtered by the difference to the pixel on the left, then deflated in chunks.
pub(super) struct Packed {
    w: usize,
    h: usize,
    chunks: Vec<Vec<u8>>,
}

impl Packed {
    fn bytes(&self) -> usize {
        self.chunks.iter().map(|c| c.len()).sum()
    }
}

/// Compress an RGB8 image losslessly (all cores). `None` when canceled.
fn pack(rgb: &[u8], w: usize, h: usize, cancel: &AtomicBool) -> Option<Packed> {
    use flate2::{write::DeflateEncoder, Compression};
    use std::io::Write;
    let row = w * 3;
    let chunks: Option<Vec<Vec<u8>>> = rgb
        .par_chunks(row * PACK_ROWS)
        .map(|c| {
            if cancel.load(Ordering::Relaxed) {
                return None;
            }
            let mut f = Vec::with_capacity(c.len());
            for r in c.chunks(row) {
                f.extend_from_slice(&r[..3.min(r.len())]);
                f.extend(r.windows(4).map(|x| x[3].wrapping_sub(x[0])));
            }
            let mut e = DeflateEncoder::new(Vec::with_capacity(c.len() / 2), Compression::fast());
            e.write_all(&f).ok()?;
            e.finish().ok()
        })
        .collect();
    Some(Packed { w, h, chunks: chunks? })
}

/// The exact pixels back.
fn unpack(p: &Packed) -> Result<Vec<u8>, String> {
    use flate2::read::DeflateDecoder;
    use std::io::Read;
    let row = p.w * 3;
    let mut out = vec![0u8; row * p.h];
    if out.chunks(row * PACK_ROWS).count() != p.chunks.len() {
        return Err("The kept development is damaged.".into());
    }
    out.par_chunks_mut(row * PACK_ROWS).zip(p.chunks.par_iter()).try_for_each(|(o, c)| {
        DeflateDecoder::new(&c[..]).read_exact(o).map_err(|e| format!("The kept development is damaged ({e})."))?;
        for r in o.chunks_mut(row) {
            for i in 3..r.len() {
                r[i] = r[i].wrapping_add(r[i - 3]);
            }
        }
        Ok::<(), String>(())
    })?;
    Ok(out)
}

/// Box-filtered copy at most `max_w` wide, as a viewable full-sphere panorama.
fn reduced_pano(src: &Level, max_w: usize) -> Pano {
    let f = src.w.div_ceil(max_w).max(1);
    let (w, h) = (src.w / f, src.h / f);
    let mut rgb = vec![0u8; w * h * 3];
    rgb.par_chunks_mut(w * 3).enumerate().for_each(|(y, out)| {
        for x in 0..w {
            for c in 0..3 {
                let mut sum = 0u32;
                for dy in 0..f {
                    let row = (y * f + dy) * src.w;
                    for dx in 0..f {
                        sum += src.rgb[(row + x * f + dx) * 3 + c] as u32;
                    }
                }
                out[x * 3 + c] = ((sum + (f * f / 2) as u32) / (f * f) as u32) as u8;
            }
        }
    });
    let placement = Placement { full_w: w as f32, full_h: h as f32, left: 0.0, top: 0.0, crop_w: w as f32, crop_h: h as f32 };
    Pano::new(Level { w, h, rgb }, placement)
}

/// Pack the current development as the "previous" one.
fn keep_previous(pano: &Pano, jpeg: &Jpeg, raw: &RawDoc, profile: &'static Profile, cancel: &AtomicBool) -> Option<PrevBase> {
    let src = &pano.levels[0];
    let packed = pack(&src.rgb, src.w, src.h, cancel)?;
    let packed = (packed.bytes() <= PREV_MAX_BYTES).then_some(packed);
    let preview = Arc::new(reduced_pano(src, PREV_PREVIEW_W));
    Some(PrevBase {
        profile,
        info: raw.info.clone(),
        embedded: raw.embedded.clone(),
        source: raw.source.clone(),
        exif: raw.exif.clone(),
        jpeg: jpeg.to_bytes(),
        packed,
        preview,
        w: src.w as u32,
        h: src.h as u32,
    })
}

impl PrevBase {
    /// Whether this kept development can stand in for `profile` on the open document: same DNG,
    /// size and geometry, the full pixels kept, and (with an engine set up) the same engine.
    fn usable_for(&self, profile: &Profile, doc: &Doc, engine: Option<&Engine>) -> bool {
        let Some(raw) = &doc.raw else { return false };
        self.profile.id == profile.id
            && self.info.profile_revision == profile.revision
            && self.source == raw.source
            && (self.w, self.h) == (doc.w, doc.h)
            && self.info.stitch == raw.info.stitch
            && self.info.source_kind == raw.info.source_kind
            && (self.info.alignment.requested, self.info.alignment.algorithm) == (raw.info.alignment.requested, raw.info.alignment.algorithm)
            && self.info.layout.map(|l| (l.key, l.revision)) == raw.info.layout.map(|l| (l.key, l.revision))
            && self.packed.is_some()
            && engine.map(|e| e.version == self.info.engine_version).unwrap_or(true)
    }

    fn restore(&self, path: PathBuf) -> Result<Doc, String> {
        let packed = self.packed.as_ref().ok_or("The previous development was too large to keep.")?;
        let rgb = unpack(packed)?;
        let jpeg = Jpeg::parse(&self.jpeg)?;
        let raw = RawDoc { full: true, info: self.info.clone(), embedded: self.embedded.clone(), source: self.source.clone(), exif: self.exif.clone() };
        Ok(make_doc(path, self.jpeg.len() as u64, jpeg, rgb, self.w, self.h, Some(raw)))
    }
}

/// What a profile change starts from: the open document's development.
struct Current {
    path: PathBuf,
    pano: Arc<Pano>,
    jpeg: Jpeg,
    raw: RawDoc,
    profile: &'static Profile,
    w: u32,
}

enum Target {
    Develop { engine: Engine, profile: &'static Profile, opts: rawjob::Options },
    Restore(Arc<PrevBase>),
}

fn switch_worker(cur: Current, target: Target, cancel: &AtomicBool, send: &(dyn Fn(SwitchMsg) + Sync)) -> Result<(Doc, PrevBase), String> {
    // The DNG must still be the one this document was developed from.
    send(SwitchMsg::Stage("Checking the DNG…".into(), None));
    let now = rawjob::SourceId::read(&cur.path)?;
    if now != cur.raw.source {
        return Err("The DNG changed since it was developed. Open it again to develop the new version.".into());
    }
    let (doc, prev) = std::thread::scope(|s| {
        // Keep the current development (compressed) while the new one is made.
        let keep = s.spawn(|| keep_previous(&cur.pano, &cur.jpeg, &cur.raw, cur.profile, cancel));
        let doc = match &target {
            Target::Develop { engine, profile, opts } => {
                let fwd = |m: rawjob::Msg| {
                    if let rawjob::Msg::Stage(t, f) = m {
                        send(SwitchMsg::Stage(t, f));
                    }
                };
                rawjob::run(&cur.path, engine, profile, *opts, cancel, &fwd).and_then(|d| {
                    if d.w as u32 != cur.w {
                        return Err(format!("The new development is {} pixels wide instead of {}.", d.w, cur.w));
                    }
                    send(SwitchMsg::Stage("Preparing the view…".into(), None));
                    doc_from_developed(cur.path.clone(), d)
                })
            }
            Target::Restore(p) => {
                send(SwitchMsg::Stage(format!("Restoring {}…", p.profile.name), None));
                p.restore(cur.path.clone())
            }
        };
        (doc, keep.join().ok().flatten())
    });
    if cancel.load(Ordering::Relaxed) {
        return Err("Canceled.".into());
    }
    let doc = doc?;
    Ok((doc, prev.ok_or("Canceled.")?))
}

impl App {
    /// The active engine, looked up at most once a second (the lookup reads files).
    fn engine_cached(&mut self, now: f64) -> Option<Engine> {
        if self.engine_seen.as_ref().map(|(t, _)| now - t > 1.0 || now < *t).unwrap_or(true) {
            self.engine_seen = Some((now, rawengine::active()));
        }
        self.engine_seen.as_ref().and_then(|(_, e)| e.clone())
    }

    /// A different document (or the same file opened again): forget per-document RAW state.
    pub(super) fn new_document(&mut self) {
        self.cancel_switch(true);
        self.doc_id += 1;
        self.prev = None;
        self.profile_compare = None;
        self.profile_pick = None;
        self.profile_open = false;
        self.balanced_last = balanced::DEFAULT_AMOUNT;
        self.compare_balanced = false;
    }

    /// Choose Original (`false`) or Balanced. The first choice starts at 50 %, later ones at the
    /// last amount above zero.
    pub(super) fn set_balanced(&mut self, on: bool) {
        if on && self.grade.balanced_amount <= 0.0 {
            self.grade.balanced_amount = self.balanced_last;
        }
        self.grade.balanced_on = on;
    }

    /// Stop a pending profile change. With `drop_now` the result is ignored at once (another
    /// photo opens); otherwise the card shows the clean-up until the job ends.
    pub(super) fn cancel_switch(&mut self, drop_now: bool) {
        if let Some(j) = &mut self.switch {
            j.cancel.store(true, Ordering::Relaxed);
            j.stage = "Cancelling – removing work files…".into();
            j.fraction = None;
        }
        if drop_now {
            // The worker cleans up on its own; a late result no longer matches any request.
            self.switch = None;
            self.request_id += 1;
        }
    }

    /// Start developing the open DNG with `to`, or return to the kept previous development.
    pub(super) fn start_profile_switch(&mut self, ctx: &egui::Context, to: &'static Profile) {
        if self.switch.is_some() || self.busy() {
            return;
        }
        if !self.retouch.is_empty() {
            self.toast(ctx, format!("{} Retouch fixes belong to this development. Undo them (Ctrl+Z) before changing the RAW profile.", ic::WARNING_CIRCLE), true);
            return;
        }
        let Some(doc) = &self.doc else { return };
        let Some(raw) = doc.raw.as_ref().filter(|r| r.full) else { return };
        let from = raw.profile();
        if from.id == to.id {
            return;
        }
        let Some(layout) = raw.info.layout.filter(|_| raw.can_redevelop()) else { return };
        if let Err(e) = to.eligible(layout, &raw.embedded) {
            self.toast(ctx, format!("{} {e}", ic::WARNING_CIRCLE), true);
            return;
        }
        let engine = rawengine::active();
        let cached = self.prev.clone().filter(|p| p.usable_for(to, doc, engine.as_ref()));
        let target = match (cached, engine) {
            (Some(p), _) => Target::Restore(p),
            (None, Some(engine)) => {
                let width = (doc.w as usize != layout.out_w).then_some(doc.w as usize);
                Target::Develop { engine, profile: to, opts: rawjob::Options { stitch: raw.info.stitch_choice, width, preview: false, balanced: None, alignment: raw.info.alignment.requested } }
            }
            (None, None) => {
                self.toast(ctx, format!("{} No RAW engine is set up – see Settings.", ic::WARNING_CIRCLE), true);
                return;
            }
        };
        let restoring = matches!(target, Target::Restore(_));
        let cur = Current { path: doc.path.clone(), pano: doc.pano.clone(), jpeg: doc.jpeg.clone(), raw: RawDoc { full: true, info: raw.info.clone(), embedded: raw.embedded.clone(), source: raw.source.clone(), exif: raw.exif.clone() }, profile: from, w: doc.w };
        let (tx, rx) = channel();
        let cancel = Arc::new(AtomicBool::new(false));
        let (c, cc) = (ctx.clone(), cancel.clone());
        std::thread::spawn(move || {
            let send = |m: SwitchMsg| {
                let _ = tx.send(m);
                c.request_repaint();
            };
            let res = switch_worker(cur, target, &cc, &send);
            send(SwitchMsg::Done(res));
        });
        self.request_id += 1;
        self.profile_compare = None;
        self.switch = Some(SwitchJob {
            doc_id: self.doc_id,
            request: self.request_id,
            from,
            to,
            restoring,
            rx,
            cancel,
            stage: if restoring { format!("Restoring {}…", to.name) } else { "Starting…".into() },
            fraction: None,
            started: ctx.input(|i| i.time),
        });
    }

    /// Called every frame: progress and the result of a profile change.
    pub(super) fn poll_switch(&mut self, ctx: &egui::Context) {
        // Hold-to-compare for Balanced is re-read from its button every frame (released,
        // focus lost or not drawn = off).
        self.compare_balanced = false;
        if self.profile_compare.is_some() && ctx.input(|i| i.key_pressed(Key::Escape)) {
            self.profile_compare = None;
        }
        loop {
            let Some(job) = &mut self.switch else { return };
            let Ok(msg) = job.rx.try_recv() else { return };
            match msg {
                SwitchMsg::Stage(s, f) => {
                    job.stage = s;
                    job.fraction = f;
                }
                SwitchMsg::Done(res) => {
                    let job = self.switch.take().expect("job present");
                    let secs = ctx.input(|i| i.time) - job.started;
                    // A result for another document or an older request is dropped.
                    let current = job.doc_id == self.doc_id && job.request == self.request_id && self.doc.as_ref().map(|d| d.raw.is_some()).unwrap_or(false);
                    match res {
                        Ok((doc, prev)) if current => {
                            // One swap: base pixels, JPEG bytes, provenance and the view texture.
                            // View, edits, Balanced choice, look and history stay as they are.
                            self.doc = Some(doc);
                            self.doc_serial += 1;
                            self.prev = Some(Arc::new(prev));
                            self.profile_pick = None;
                            let t = if job.restoring {
                                format!("{} Back to {} ({} kept for comparing)", ic::CHECK_CIRCLE, job.to.name, job.from.name)
                            } else {
                                format!("{} Developed with {} in {secs:.0} s ({} kept for comparing)", ic::CHECK_CIRCLE, job.to.name, job.from.name)
                            };
                            self.toast(ctx, t, false);
                        }
                        Ok(_) => {}
                        Err(e) if e == "Canceled." => {
                            if current {
                                self.toast(ctx, format!("{} Kept {} – the profile change was canceled", ic::X_CIRCLE, job.from.name), false);
                            }
                        }
                        Err(e) => {
                            if e.contains("DNG changed") || e.contains("no longer available") {
                                self.prev = None;
                            }
                            if current {
                                self.toast(ctx, format!("{} {e} Kept {}.", ic::WARNING_CIRCLE, job.from.name), true);
                            }
                        }
                    }
                }
            }
        }
    }

    /// Progress card for a profile change (the current panorama stays visible and usable).
    pub(super) fn switch_card(&mut self, ui: &mut Ui, rect: Rect) {
        let Some(job) = &self.switch else { return };
        let now = ui.ctx().input(|i| i.time);
        let size = Vec2::new(420.0, 92.0);
        let r = Rect::from_center_size(Pos2::new(rect.center().x, rect.max.y - 70.0), size);
        let mut cancel = false;
        let cancelling = job.cancel.load(Ordering::Relaxed);
        let (stage, fraction, from, to) = (job.stage.clone(), job.fraction, job.from.name, job.to.name);
        ui.scope_builder(egui::UiBuilder::new().max_rect(r), |ui| {
            egui::Frame::new().fill(theme::CARD).corner_radius(14).stroke(Stroke::new(1.0, BORDER)).inner_margin(Margin::symmetric(16, 12)).show(ui, |ui| {
                ui.set_width(size.x - 32.0);
                ui.horizontal(|ui| {
                    ui.label(RichText::new(ic::APERTURE).size(18.0).color(ACCENT));
                    ui.label(RichText::new(format!("{from} {} {to}", ic::ARROW_RIGHT)).size(13.5).strong().color(TEXT));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let b = egui::Button::new(RichText::new(if cancelling { "Cancelling…" } else { "Cancel" }).size(12.5));
                        if ui.add_enabled(!cancelling, b).on_hover_text(format!("Stop and keep {from} with all your edits")).clicked() {
                            cancel = true;
                        }
                    });
                });
                ui.label(RichText::new(&stage).size(12.5).color(WEAK));
                let bar = match fraction {
                    Some(f) => egui::ProgressBar::new(f).desired_height(6.0),
                    None => egui::ProgressBar::new(((now * 0.35).fract()) as f32).desired_height(6.0),
                };
                ui.add(bar.fill(ACCENT));
                theme::hint(ui, &format!("You are looking at {from}. Look around and edit while {to} is made."));
            });
        });
        ui.ctx().request_repaint_after(std::time::Duration::from_millis(100));
        if cancel {
            self.cancel_switch(false);
        }
    }

    /// Label over the view while the previous development is shown for comparison.
    pub(super) fn compare_banner(&mut self, ui: &mut Ui, rect: Rect) {
        let Some(p) = &self.prev else { return };
        let t = format!("{} Previous: {} · reduced comparison preview · Balanced off", ic::EYE, p.profile.name);
        let painter = ui.painter_at(rect);
        let galley = painter.layout_no_wrap(t, FontId::proportional(13.5), TEXT);
        let size = galley.size() + Vec2::new(28.0, 14.0);
        let r = Rect::from_center_size(Pos2::new(rect.center().x, rect.min.y + 70.0), size);
        painter.rect_filled(r, CornerRadius::same(99), theme::CARD);
        painter.rect_stroke(r, CornerRadius::same(99), Stroke::new(1.0, ACCENT), egui::StrokeKind::Inside);
        painter.galley(r.min + Vec2::new(14.0, 7.0), galley, TEXT);
    }

    /// RAW development: color rendering (Original / Balanced), the profile chooser and the
    /// comparison with the previous development. Shown for developed DNGs only.
    pub(super) fn raw_card(&mut self, ui: &mut Ui) {
        let Some(doc) = &self.doc else { return };
        let Some(raw) = &doc.raw else { return };
        // RAW profiles and Balanced belong to developed DNGs; a photo stitched from an INSP
        // has neither.
        if raw.info.source_kind != x5::Format::Dng {
            return;
        }
        let active = raw.profile();
        let full = raw.full;
        let table = raw.balanced_table();
        // Profiles only apply to a full development from a known DNG layout.
        let Some(layout) = raw.info.layout else { return };
        let eligibility: Vec<(&'static Profile, Result<(), String>)> = rawjob::PROFILES.iter().map(|p| (p, p.eligible(layout, &raw.embedded))).collect();
        // The engine lookup reads files: only when a previous development is kept, at most once a second.
        let engine = if self.prev.is_some() { self.engine_cached(ui.ctx().input(|i| i.time)) } else { None };
        let Some(doc) = &self.doc else { return };
        let cached_profile = self.prev.as_ref().map(|p| (p.profile, p.usable_for(p.profile, doc, engine.as_ref())));
        let same_look = self.effective_grade().balanced_on
            && table.is_ok()
            && !self.effective_grade().balanced_active()
            && self.grade.balanced_amount > 0.0
            && self.grade.look_on
            && self.grade.look.is_some();
        let switching = self.switch.as_ref().map(|j| j.to.name);
        let now = ui.ctx().input(|i| i.time);
        let window_focused = ui.ctx().input(|i| i.focused);
        let before = self.grade;
        let mut open = self.settings.folds.raw;
        let mut hold = false;
        let mut start: Option<&'static Profile> = None;
        let mut set_on: Option<bool> = None;
        theme::fold_card(
            ui,
            &mut open,
            ic::APERTURE,
            "RAW development",
            |ui| theme::badge(ui, ic::FILM_STRIP, active.name, ACCENT),
            |ui| {
                // --- Color rendering (Natural with a validated table only) ---
                match &table {
                    Ok(_) => {
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing.x = 6.0;
                            ui.label(RichText::new("Color rendering").size(12.5).color(WEAK));
                            let on = self.grade.balanced_on;
                            if ui.selectable_label(!on, RichText::new("Original").size(12.5)).on_hover_text(format!("{} as developed, without the extra correction", active.name)).clicked() {
                                set_on = Some(false);
                            }
                            let b = if on { format!("Balanced {}", ic::CHECK) } else { "Balanced".to_string() };
                            if ui.selectable_label(on, RichText::new(b).size(12.5)).on_hover_text("Adjusts hues for this camera (applies to the whole picture)").clicked() {
                                set_on = Some(true);
                            }
                        });
                        if self.grade.balanced_on {
                            ui.horizontal(|ui| {
                                ui.allocate_ui_with_layout(Vec2::new(60.0, 20.0), Layout::left_to_right(Align::Center), |ui| {
                                    ui.set_min_width(60.0);
                                    ui.label(RichText::new("Amount").size(12.5).color(WEAK));
                                });
                                ui.spacing_mut().slider_width = (ui.available_width() - 70.0 - 64.0).max(60.0);
                                let r = ui
                                    .add(egui::Slider::new(&mut self.grade.balanced_amount, 0.0..=100.0).step_by(1.0).suffix("%"))
                                    .on_hover_text("0 % = Original, 100 % = full Balanced. Double-click for 50 %.");
                                if r.double_clicked() {
                                    self.grade.balanced_amount = balanced::DEFAULT_AMOUNT;
                                }
                                let at_full = (self.grade.balanced_amount - 100.0).abs() < 0.5;
                                if ui.add_enabled(!at_full, egui::Button::new(RichText::new("100%").size(11.5)).small()).on_hover_text("Try the full correction").clicked() {
                                    self.grade.balanced_amount = 100.0;
                                }
                                let reset = egui::Button::new(RichText::new(ic::ARROW_COUNTER_CLOCKWISE).size(13.0)).frame(false);
                                let is_default = (self.grade.balanced_amount - balanced::DEFAULT_AMOUNT).abs() < 0.5;
                                if ui.add_enabled(!is_default, reset).on_hover_text("Back to 50 %").clicked() {
                                    self.grade.balanced_amount = balanced::DEFAULT_AMOUNT;
                                }
                            });
                            let full_w = ui.available_width();
                            let b = egui::Button::new(RichText::new(format!("{}  Hold to compare", ic::EYE)).size(13.0)).min_size(Vec2::new(full_w, 28.0)).sense(Sense::click_and_drag());
                            let r = ui
                                .add_enabled(self.effective_grade().balanced_active(), b)
                                .on_hover_text("Press and hold (or hold Space while it has focus) to see the picture without Balanced. All other edits stay.");
                            hold = window_focused && (r.is_pointer_button_down_on() || (r.has_focus() && ui.input(|i| i.key_down(Key::Space))));
                        }
                        theme::hint(ui, "Adjusts hues for this camera. Try a lower amount if blues look too strong.");
                        if same_look {
                            theme::hint(ui, &format!("{} Balanced is not applied twice: the loaded look already holds the same table.", ic::INFO));
                        }
                    }
                    Err(e) if full => {
                        let state = if self.grade.balanced_on { " Your Balanced choice is kept and comes back with Natural." } else { "" };
                        theme::hint(ui, &format!("{} Color rendering: {e}{state}", ic::INFO));
                    }
                    Err(_) => theme::hint(ui, "Color rendering is available when the full development is ready."),
                }

                // --- Profile chooser (collapsed until asked for) ---
                ui.separator();
                let caret = if self.profile_open { ic::CARET_DOWN } else { ic::CARET_RIGHT };
                let toggle = egui::Button::new(RichText::new(format!("{caret} Change RAW profile")).size(12.5).color(TEXT)).frame(false);
                if ui.add_enabled(full, toggle).on_hover_text("Develop this DNG again with another RawTherapee profile (takes as long as opening it)").clicked() {
                    self.profile_open = !self.profile_open;
                }
                if self.profile_open && full {
                    let shown = self.profile_pick.unwrap_or(active);
                    egui::Grid::new("raw_profiles").num_columns(2).spacing([6.0, 6.0]).show(ui, |ui| {
                        for (i, (p, ok)) in eligibility.iter().enumerate() {
                            let label = if p.id == active.id { format!("{} {}", p.name, ic::CHECK) } else { p.name.to_string() };
                            let w = (ui.available_width().max(260.0) / 2.0 - 6.0).max(100.0);
                            let b = egui::Button::selectable(p.id == shown.id, RichText::new(label).size(12.5)).min_size(Vec2::new(w, 26.0));
                            let r = ui.add_enabled(ok.is_ok() && switching.is_none(), b);
                            let r = match ok {
                                Ok(()) => r.on_hover_text(p.help),
                                Err(e) => r.on_disabled_hover_text(e.as_str()),
                            };
                            if r.clicked() {
                                self.profile_pick = if p.id == active.id { None } else { Some(*p) };
                            }
                            if i % 2 == 1 {
                                ui.end_row();
                            }
                        }
                    });
                    let why = eligibility.iter().find(|(p, _)| p.id == shown.id).and_then(|(_, r)| r.clone().err());
                    theme::hint(ui, why.as_deref().unwrap_or(shown.help));
                    for (p, ok) in &eligibility {
                        if let Err(e) = ok {
                            if p.id == "embedded" {
                                theme::hint(ui, &format!("{} Embedded: {e}", ic::INFO));
                            }
                        }
                    }
                    if let Some(name) = switching {
                        theme::hint(ui, &format!("{} Developing with {name}…", ic::HOURGLASS));
                    } else if let Some(p) = self.profile_pick.filter(|p| p.id != active.id) {
                        if p.id != "natural" && self.grade.balanced_on && table.is_ok() {
                            theme::hint(ui, "Balanced is available with Natural. It is bypassed for other profiles and comes back with Natural.");
                        }
                        let instant = cached_profile.map(|(c, ok)| ok && c.id == p.id).unwrap_or(false);
                        ui.horizontal(|ui| {
                            let w = (ui.available_width() - ui.spacing().item_spacing.x) * 0.62;
                            let text = if instant { format!("{}  Switch back to {}", ic::ARROW_COUNTER_CLOCKWISE, p.name) } else { format!("{}  Develop with {}", ic::APERTURE, p.name) };
                            let tip = if instant { "Uses the kept development: no new run, the same framing" } else { "Runs RawTherapee again on the original DNG; your edits and framing stay" };
                            if theme::primary(ui, true, text, w).on_hover_text(tip).clicked() {
                                start = Some(p);
                            }
                            if theme::secondary(ui, true, "Cancel", ui.available_width()).clicked() {
                                self.profile_pick = None;
                            }
                        });
                    }
                }

                // --- Comparing with the previous development ---
                if let Some((prev, usable)) = cached_profile {
                    ui.separator();
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        ui.label(RichText::new("Compare").size(12.5).color(WEAK));
                        let showing_prev = self.profile_compare == Some(true);
                        let cur_label = format!("{} (now)", active.name);
                        if ui.selectable_label(self.profile_compare == Some(false), RichText::new(cur_label).size(12.5)).on_hover_text("Show the current development (Balanced off while comparing)").clicked() {
                            self.profile_compare = Some(false);
                        }
                        if ui.selectable_label(showing_prev, RichText::new(prev.name).size(12.5)).on_hover_text("Show the previous development at the same framing (reduced preview)").clicked() {
                            self.profile_compare = Some(true);
                        }
                        if self.profile_compare.is_some() && ui.small_button("Done").on_hover_text("End the comparison (Esc)").clicked() {
                            self.profile_compare = None;
                        }
                    });
                    if self.profile_compare.is_some() {
                        theme::hint(ui, "Profile comparison: Balanced is off on both sides; all other edits apply to both.");
                    }
                    if switching.is_none() && self.profile_pick.is_none() {
                        let label = if usable { format!("{}  Switch back to {}", ic::ARROW_COUNTER_CLOCKWISE, prev.name) } else { format!("{}  Develop with {} again", ic::APERTURE, prev.name) };
                        if theme::secondary(ui, true, label, ui.available_width()).clicked() {
                            start = Some(prev);
                        }
                    }
                }
            },
        );
        self.settings.folds.raw = open;
        if let Some(on) = set_on {
            self.set_balanced(on);
        }
        if self.grade.balanced_amount > 0.0 {
            self.balanced_last = self.grade.balanced_amount;
        }
        self.compare_balanced = hold;
        if self.grade != before {
            self.last_interaction = now;
        }
        if let Some(p) = start {
            let ctx = ui.ctx().clone();
            self.start_profile_switch(&ctx, p);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn packing_is_lossless_and_cancellable() {
        let (w, h) = (1001usize, 77usize);
        let rgb: Vec<u8> = (0..w * h * 3).map(|i| ((i * 7919) % 251) as u8 ^ ((i / 3) as u8)).collect();
        let p = pack(&rgb, w, h, &AtomicBool::new(false)).unwrap();
        assert_eq!(unpack(&p).unwrap(), rgb);
        // A smooth image compresses well.
        let smooth: Vec<u8> = (0..w * h).flat_map(|i| [(i % w / 4) as u8, (i / w) as u8, 128]).collect();
        let q = pack(&smooth, w, h, &AtomicBool::new(false)).unwrap();
        assert!(q.bytes() < smooth.len() / 4, "{} of {}", q.bytes(), smooth.len());
        assert_eq!(unpack(&q).unwrap(), smooth);
        assert!(pack(&rgb, w, h, &AtomicBool::new(true)).is_none());
        // Damage is reported, never a panic.
        let mut bad = pack(&rgb, w, h, &AtomicBool::new(false)).unwrap();
        bad.chunks[0].truncate(10);
        assert!(unpack(&bad).is_err());
        bad.chunks.pop();
        assert!(unpack(&bad).is_err());
    }

    #[test]
    fn reduced_preview_is_a_box_filter() {
        let (w, h) = (16usize, 8usize);
        let rgb: Vec<u8> = (0..w * h).flat_map(|i| if (i % w) % 2 == 0 { [0u8, 100, 200] } else { [100, 200, 0] }).collect();
        let p = reduced_pano(&Level { w, h, rgb }, 8);
        assert_eq!((p.levels[0].w, p.levels[0].h), (8, 4));
        assert_eq!(&p.levels[0].rgb[..3], &[50, 150, 100]);
    }
}

// ---- Self-test: Balanced and RAW profile changes (`PANO360_SELFTEST_DNG`) ---------------------------

fn sha256_hex(b: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    Sha256::digest(b).iter().map(|x| format!("{x:02x}")).collect()
}

/// Leftover work folders of this process.
fn own_job_dirs() -> usize {
    std::fs::read_dir(rawjob::jobs_dir())
        .map(|rd| rd.flatten().filter(|e| e.file_name().to_string_lossy().starts_with(&format!("{}-", std::process::id()))).count())
        .unwrap_or(0)
}

impl App {
    fn base_hash(&self) -> String {
        self.doc.as_ref().map(|d| sha256_hex(&d.pano.levels[0].rgb)).unwrap_or_default()
    }

    fn active_profile_id(&self) -> &'static str {
        self.doc.as_ref().and_then(|d| d.raw.as_ref()).map(|r| r.info.profile_id).unwrap_or("")
    }

    /// Edits and framing that must survive every profile change.
    fn kept_edits(&self) -> Result<(), String> {
        let g = &self.grade;
        if (self.yaw - 37.0).abs() > 1e-3 || (self.fov - 64.0).abs() > 1e-3 || (self.pitch - 5.0).abs() > 1e-3 {
            return Err(format!("the framing changed (yaw {}, pitch {}, fov {})", self.yaw, self.pitch, self.fov));
        }
        if !g.balanced_on || (g.balanced_amount - 80.0).abs() > 1e-3 || (g.enhance - 20.0).abs() > 1e-3 {
            return Err("the edits changed".into());
        }
        Ok(())
    }

    /// Finish the RAW checks: remember the expected pixels (Natural + Balanced 80 % applied
    /// once) and save; phase 21 checks the file.
    fn self_test_raw_save(&mut self, ctx: &egui::Context, a: &mut Auto) {
        let mut rgb = self.doc.as_ref().map(|d| d.pano.levels[0].rgb.clone()).unwrap_or_default();
        if let Some(p) = self.effective_grade().prepare() {
            p.apply_buffer(&mut rgb);
        }
        a.raw_expected = rgb;
        let _ = std::fs::create_dir_all(&a.work_dir);
        self.last_save = None;
        self.start_save(ctx, a.work_dir.join("selftest-raw-natural.jpg"));
        a.phase = 21;
        a.phase_frame = 0;
    }

    pub(super) fn self_test_raw_profiles(&mut self, ctx: &egui::Context, a: &mut Auto) {
        let fail = |a: &mut Auto, step: &str, e: String| {
            a.record(step, false, e);
            a.finished = true;
        };
        let f = a.phase_frame;
        match a.phase {
            // Balanced on the Natural development: default amount, compare, history, presets, an
            // imported copy of the table.
            22 => {
                if f == 1 {
                    let table = self.doc.as_ref().and_then(|d| d.raw.as_ref()).map(|r| r.balanced_table());
                    if !matches!(table, Some(Ok(_))) {
                        return fail(a, "raw balanced", format!("no Balanced table for this development: {table:?}"));
                    }
                    a.raw_base = self.base_hash();
                    (self.yaw, self.pitch, self.fov) = (37.0, 5.0, 64.0);
                    self.grade.enhance = 20.0;
                    if self.has_grade() && self.effective_grade().balanced_active() {
                        return fail(a, "raw balanced", "Balanced was on before it was chosen".into());
                    }
                    self.set_balanced(true);
                    if (self.grade.balanced_amount - 50.0).abs() > 1e-3 || !self.view_grade().balanced_active() {
                        return fail(a, "raw balanced", "Balanced did not start at 50 %".into());
                    }
                    self.compare_balanced = true;
                    let held = self.view_grade();
                    self.compare_balanced = false;
                    if held.balanced_active() || (held.enhance - 20.0).abs() > 1e-3 || !self.view_grade().balanced_active() {
                        return fail(a, "raw balanced", "hold to compare did not bypass only Balanced".into());
                    }
                } else if f == 4 {
                    self.grade.balanced_amount = 80.0;
                } else if f == 7 {
                    self.undo();
                    let after_undo = (self.grade.balanced_on, self.grade.balanced_amount);
                    self.redo();
                    if after_undo != (true, 50.0) || self.grade.balanced_amount != 80.0 {
                        return fail(a, "raw balanced", format!("undo/redo of the amount failed: {after_undo:?}"));
                    }
                    let keep = self.grade;
                    // Neutral resets only the adjustments.
                    self.grade = self.grade.with_sliders_of(&grade::presets()[0].grade);
                    if !self.grade.balanced_on || self.grade.balanced_amount != 80.0 || self.grade.enhance != 0.0 {
                        return fail(a, "raw balanced", "the Neutral preset changed Balanced".into());
                    }
                    // A renamed copy of this camera's table is not stacked as a look.
                    let t = self.doc_balanced_table().expect("checked above");
                    let p = a.work_dir.join("renamed-copy.cube");
                    let _ = std::fs::create_dir_all(&a.work_dir);
                    let text = crate::lut::write_cube("Renamed copy", 33, |c| t.lut().apply(c));
                    let _ = std::fs::write(&p, text.replace("# Created by Pano360\n", ""));
                    let copy_is_exact = crate::lut::Lut::parse(&text, "x").map(|l| l.same_table(t.lut())).unwrap_or(false);
                    let res = self.load_lut_file(&p);
                    let _ = std::fs::remove_file(&p);
                    if copy_is_exact && (self.grade.look.is_some() || self.grade.balanced_amount != 100.0 || !res.as_deref().map(|r| r.contains("Balanced is now on")).unwrap_or(false)) {
                        return fail(a, "raw balanced", format!("an identical table was loaded as a second look: {res:?}"));
                    }
                    // Discard all: back to the document as opened (Original, no adjustments).
                    self.reset_edits();
                    if self.grade.balanced_on || self.has_grade() {
                        return fail(a, "raw balanced", "Discard all kept Balanced".into());
                    }
                    self.grade = keep;
                    a.record("raw balanced", true, format!(
                        "{}: starts at 50 %, hold to compare bypasses only Balanced, undo/redo per change, Neutral keeps it, Discard all returns to Original{}",
                        t.id(),
                        if copy_is_exact { ", a renamed copy of the table turns Balanced on instead of stacking" } else { "" }
                    ));
                } else if f == 9 {
                    let Some(layout) = self.doc.as_ref().and_then(|d| d.raw.as_ref()).and_then(|r| r.info.layout) else {
                        return fail(a, "raw profiles", "the development has no camera layout".into());
                    };
                    if layout.caps.extended_profiles {
                        self.start_profile_switch(ctx, rawjob::profile("vivid").expect("vivid"));
                        if self.switch.is_none() {
                            return fail(a, "raw profiles", "the change to Vivid did not start".into());
                        }
                        a.next_phase();
                    } else {
                        // ONE X2: only Natural, with a reason for each other profile.
                        let raw = self.doc.as_ref().and_then(|d| d.raw.as_ref()).expect("raw");
                        let reasons: Vec<String> = rawjob::PROFILES.iter().skip(1).filter_map(|p| p.eligible(layout, &raw.embedded).err()).collect();
                        if reasons.len() != 3 || raw.embedded.is_ok() {
                            return fail(a, "raw profiles", format!("ONE X2 offers other profiles: {reasons:?}"));
                        }
                        a.record("raw profiles", true, format!("{}: Natural only; Embedded: {}", layout.short, reasons[0]));
                        self.self_test_raw_save(ctx, a);
                    }
                }
            }
            // Cancel a change (the card's Cancel): the document stays as it was.
            23 => {
                if f == 3 {
                    self.cancel_switch(false);
                }
                if f > 3 && self.switch.is_none() {
                    if self.base_hash() != a.raw_base || self.active_profile_id() != "natural" || self.prev.is_some() {
                        return fail(a, "raw profiles", "cancelling changed the document".into());
                    }
                    if let Err(e) = self.kept_edits() {
                        return fail(a, "raw profiles", format!("after cancelling, {e}"));
                    }
                    a.raw_notes.push("cancel keeps Natural and every edit".into());
                    self.start_profile_switch(ctx, rawjob::profile("embedded").expect("embedded"));
                    if self.switch.is_none() {
                        return fail(a, "raw profiles", "the change to Embedded did not start".into());
                    }
                    a.next_phase();
                }
            }
            // Opening another photo drops a pending change at once; its work folder disappears.
            24 => {
                if f == 3 {
                    self.cancel_switch(true);
                }
                if f > 3 && own_job_dirs() == 0 {
                    if self.base_hash() != a.raw_base || self.switch.is_some() {
                        return fail(a, "raw profiles", "dropping a pending change changed the document".into());
                    }
                    a.raw_notes.push("a dropped change leaves no work folder".into());
                    self.start_profile_switch(ctx, rawjob::profile("soft").expect("soft"));
                    a.next_phase();
                } else if f > 3000 {
                    return fail(a, "raw profiles", "the work folder of a dropped change was not removed".into());
                }
            }
            // Soft developed: same framing and edits, Balanced bypassed, Natural kept.
            25 => {
                if self.switch.is_some() {
                    if f == 2 && self.can_write() {
                        return fail(a, "raw profiles", "saving was possible during a profile change".into());
                    }
                    return;
                }
                let res = (|| -> Result<(), String> {
                    if self.active_profile_id() != "soft" {
                        return Err(format!("Soft was not developed: {}", self.toast.as_ref().map(|t| t.text.clone()).unwrap_or_default()));
                    }
                    self.kept_edits()?;
                    if self.effective_grade().balanced_active() {
                        return Err("Balanced was applied to Soft".into());
                    }
                    if self.base_hash() == a.raw_base {
                        return Err("Soft gave the same pixels as Natural".into());
                    }
                    let prev = self.prev.as_ref().ok_or("Natural was not kept")?;
                    if prev.profile.id != "natural" || prev.packed.is_none() {
                        return Err("Natural was not kept in full".into());
                    }
                    let mb = prev.packed.as_ref().map(|p| p.bytes()).unwrap_or(0) as f64 / 1_048_576.0;
                    // History still works and Balanced stays bypassed on this base.
                    self.undo();
                    let undone = self.grade.balanced_amount;
                    let bypassed = !self.effective_grade().balanced_active();
                    self.redo();
                    if undone != 50.0 || !bypassed {
                        return Err("undo on Soft did not keep Balanced bypassed".into());
                    }
                    self.profile_compare = Some(true);
                    let compare_ok = !self.view_grade().balanced_active();
                    self.profile_compare = None;
                    if !compare_ok {
                        return Err("the profile comparison kept Balanced".into());
                    }
                    a.raw_notes.push(format!("Soft keeps framing and edits with Balanced bypassed; Natural kept losslessly ({mb:.0} MB)"));
                    Ok(())
                })();
                if let Err(e) = res {
                    return fail(a, "raw profiles", e);
                }
                self.start_profile_switch(ctx, rawjob::default_profile());
                if !self.switch.as_ref().map(|j| j.restoring).unwrap_or(false) {
                    return fail(a, "raw profiles", "returning to Natural did not use the kept development".into());
                }
                a.next_phase();
            }
            // Back to Natural from the kept development: identical pixels, Balanced again.
            26 => {
                if self.switch.is_some() {
                    return;
                }
                let res = (|| -> Result<(), String> {
                    if self.active_profile_id() != "natural" || self.base_hash() != a.raw_base {
                        return Err("returning to Natural did not give the identical pixels".into());
                    }
                    self.kept_edits()?;
                    if !self.effective_grade().balanced_active() {
                        return Err("Balanced did not come back with Natural".into());
                    }
                    if self.prev.as_ref().map(|p| p.profile.id) != Some("soft") {
                        return Err("Soft was not kept for comparing".into());
                    }
                    Ok(())
                })();
                if let Err(e) = res {
                    return fail(a, "raw profiles", e);
                }
                a.raw_notes.push("returning to Natural restores identical pixels and Balanced".into());
                a.record("raw profiles", true, a.raw_notes.join("; "));
                a.raw_notes.clear();
                self.self_test_raw_save(ctx, a);
            }
            _ => a.finished = true,
        }
    }
}
