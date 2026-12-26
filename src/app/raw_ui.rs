//! RAW (Insta360 ONE X2 / X5 DNG) parts of the window: opening a DNG, the development progress card,
//! the RAW development card (Balanced color rendering, RAW profile changes and comparison), the
//! engine setup dialog and the RAW section of Settings.

use super::*;
use crate::rawengine::{Engine, Manifest, Progress};
use crate::rawjob::Profile;
use crate::aimodel::Model;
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
}

enum InstallMsg {
    Progress(Progress),
    Done(Result<Engine, String>),
}

fn mb(b: u64) -> f64 {
    b as f64 / 1_048_576.0
}

impl App {
    /// Which photos the settings align.
    pub(super) fn align_wish(&self) -> seam::Wish {
        seam::Wish { camera: self.settings.align_camera, other: self.settings.seam_flow }
    }

    /// Open a DNG: check it, then develop it (or first ask for an engine).
    pub(super) fn open_dng(&mut self, ctx: &egui::Context, path: PathBuf) {
        if let Err(e) = x5::quick_check(&path) {
            self.load_error = Some(format!("{}: {e}", file_name(&path)));
            self.toast(ctx, e, true);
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
            self.toast(ctx, e, true);
            return;
        }
        if let Some(dir) = path.parent() {
            self.settings.last_dir = Some(dir.to_path_buf());
        }
        let (tx, rx) = channel();
        let cancel = Arc::new(AtomicBool::new(false));
        let c = ctx.clone();
        let opts = rawjob::Options { stitch: self.settings.stitch, alignment: self.align_wish(), ..Default::default() };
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
        let opts = rawjob::Options { stitch: self.settings.stitch, preview: true, alignment: self.align_wish(), ..Default::default() };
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
                            self.toast(ctx, format!("{verb} {} in {secs:.0} s", file_name(&job.path)), false);
                        }
                        Err(e) => {
                            // Don't leave the quick preview around as if it were a result.
                            if self.doc.as_ref().map(|d| d.raw.as_ref().map(|r| !r.full).unwrap_or(false)).unwrap_or(false) {
                                self.doc = None;
                                self.doc_serial += 1;
                            }
                            if e == "Canceled." {
                                self.toast(ctx, "Canceled. Nothing was saved", false);
                            } else {
                                self.load_error = Some(format!("{}: {e}", file_name(&job.path)));
                                self.toast(ctx, e, true);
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
        // Opening a DNG always starts with Natural, Balanced off and, for the X5, less blue tint
        // (`opened_grade`).
        self.new_document();
        self.update_browse_list(&doc.path);
        self.doc = Some(doc);
        self.doc_serial += 1;
        self.load_error = None;
        self.toast = after_open(self.toast.take());
        self.reset_edits();
        self.clear_history();
    }

    /// Stop a running development (the job removes its files).
    pub(super) fn cancel_develop(&mut self) {
        if let Some(j) = &mut self.develop {
            j.cancel.store(true, Ordering::Relaxed);
            j.stage = "Canceling…".into();
            j.fraction = None;
        }
    }

    /// Progress card at the bottom of the view while a DNG develops.
    pub(super) fn develop_card(&mut self, ui: &mut Ui, rect: Rect) {
        let Some(job) = &self.develop else { return };
        let preview = self.doc.as_ref().is_some_and(|d| d.path == job.path);
        let at = if preview { rect.center_bottom() - Vec2::new(0.0, 60.0) } else { rect.center() };
        let canceling = job.cancel.load(Ordering::Relaxed);
        let (text, fraction) = if canceling { ("Canceling…".to_string(), None) } else { (job.stage.clone(), job.fraction) };
        let mut cancel = false;
        w::float(ui, at, |ui| cancel = w::progress(ui, &text, fraction, !canceling));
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
        self.install = Some(Install { rx, cancel, progress: None });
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
        self.toast(ctx, format!("RawTherapee {} is ready", e.version), false);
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
            Some(Progress::Verifying) => ("Checking the download…".into(), None),
            Some(Progress::Extracting { done, total }) => {
                (format!("Unpacking {:.0} of {:.0} MB", mb(*done), mb(*total)), Some(*done as f32 / (*total).max(1) as f32))
            }
            Some(Progress::Testing) => ("Testing the engine…".into(), None),
        };
        let canceling = inst.cancel.load(Ordering::Relaxed);
        if w::progress(ui, if canceling { "Canceling…" } else { &text }, f, !canceling) {
            inst.cancel.store(true, Ordering::Relaxed);
        }
    }

    /// The engine window without a waiting DNG, for the self-test and screenshots.
    pub(super) fn open_engine_dialog(&mut self, ctx: &egui::Context) {
        self.engine_dialog = Some(EngineDialog::new(None, ctx));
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
        let esc = w::dialog(ctx, "raw-engine", "Develop RAW photos", 420.0, |ui| {
            w::text(ui, "DNG files need RawTherapee, a free RAW developer. It is separate GPL-3.0 software and not part of Pano360.");
            w::link(ui, "RawTherapee source code", &m.source);
            if installing {
                self.install_progress(ui);
                return;
            }
            w::section(ui, Some("On this PC"), |ui| {
                match &existing {
                    Some(list) if !list.is_empty() => {
                        for (p, v) in list {
                            let tested = rawengine::approved().iter().any(|a| &a.version == v);
                            w::row(ui, &format!("RawTherapee {v}{}", if tested { "" } else { ", untested" }), |ui| {
                                if w::button(ui, w::Kind::Secondary, "Use", 0.0, &p.display().to_string(), None).clicked() {
                                    use_path = Some(p.clone());
                                }
                            });
                        }
                    }
                    _ => w::note(ui, if scanning { "Looking for RawTherapee…" } else { "Not found." }),
                }
                if w::button(ui, w::Kind::Quiet, "Locate…", 0.0, "Choose rawtherapee-cli.exe", None).clicked() {
                    action = Some(1);
                }
            });
            if let Some(e) = dialog_error.as_ref().or(self.install_error.as_ref()) {
                w::status(ui, w::State::Bad, e, None);
            }
            w::actions(ui, |ui| {
                let text = format!("Download ({:.0} MB)", mb(m.archive_bytes));
                let tip = format!("RawTherapee {}, needs {:.0} MB on disk", m.version, mb(m.unpacked_bytes));
                if w::button(ui, w::Kind::Primary, &text, 0.0, &tip, None).clicked() {
                    action = Some(0);
                }
                if w::button(ui, w::Kind::Secondary, "Cancel", 0.0, "", None).clicked() {
                    action = Some(2);
                }
            });
        });
        if esc {
            action = Some(2);
        }
        if let Some(p) = use_path {
            self.use_external_path(ctx, &p);
        }
        match action {
            Some(0) => self.start_install(ctx, m),
            Some(1) => self.browse_for_cli(ctx),
            Some(2) => {
                self.engine_dialog = None;
                self.install_error = None;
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
        let installing = self.install.is_some();
        let mut close = false;
        let mut act: Option<&'static str> = None;
        let esc = w::dialog(ctx, "settings", "Settings", 420.0, |ui| {
            w::scroll(ui, |ui| {
                w::section(ui, Some("RAW processing"), |ui| {
                    match &active {
                        Some(e) => {
                            w::value_row(ui, "RawTherapee", &format!("{}{}", e.version, if e.tested() { "" } else { ", untested" }));
                            w::value_row(ui, "Location", &e.exe.display().to_string());
                        }
                        None => w::value_row(ui, "RawTherapee", "Not set up"),
                    }
                    if installing {
                        self.install_progress(ui);
                    } else {
                        let managed_ok = active.as_ref().is_some_and(|e| e.managed && e.version == m.version);
                        let has_old = !rawengine::installed_versions().is_empty();
                        let new = update.as_ref().map(|u| format!("Update to {}", u.version));
                        let new = new.or((!managed_ok).then(|| format!("Download ({:.0} MB)", mb(m.archive_bytes))));
                        let back = previous.as_ref().map(|p| format!("Back to {}", p.version));
                        let actions: Vec<_> = [
                            (new.as_deref(), "Installed next to the current version", "install"),
                            (Some("Use existing…"), "Choose rawtherapee-cli.exe", "browse"),
                            (back.as_deref(), "Use the previous version again", "rollback"),
                            (active.is_some().then_some("Stop using"), "The files stay. Opening a DNG asks again", "off"),
                            (Some("Open folder"), "Where downloaded versions are", "folder"),
                            (has_old.then_some("Remove unused"), "Keeps the active and the previous version", "clean"),
                        ]
                        .into_iter()
                        .filter_map(|(text, tip, name)| Some((text?, tip, name)))
                        .collect();
                        for line in actions.chunks(3) {
                            ui.horizontal(|ui| {
                                for &(text, tip, name) in line {
                                    if w::button(ui, w::Kind::Secondary, text, 0.0, tip, None).clicked() {
                                        act = Some(name);
                                    }
                                }
                            });
                        }
                    }
                    if let Some(e) = &self.install_error {
                        w::status(ui, w::State::Bad, e, None);
                    }
                });
                w::section(ui, Some("AI models"), |ui| self.model_settings(ui));
                w::section(ui, Some("Other apps"), |ui| {
                    if self.apps_settings(ui) {
                        act = Some("app");
                    }
                });
                w::section(ui, Some("Credits"), |ui| {
                    w::credit(ui, "RawTherapee · GPL-3.0 · by the RawTherapee project, not part of Pano360");
                    w::link(ui, "RawTherapee source code", &m.source);
                    w::credit(ui, "Camera-matched stitching inspired by insta360-stitch by Radosław Gryta");
                    w::link(ui, "insta360-stitch on GitHub", "https://github.com/rgryta/insta360-stitch");
                    for text in [Model::Lama.credit(), Model::Small.credit(), "Inter font · SIL Open Font License 1.1", "Phosphor Icons · MIT License"] {
                        w::credit(ui, text);
                    }
                });
            });
            w::actions(ui, |ui| close = w::button(ui, w::Kind::Secondary, "Close", 0.0, "", None).clicked());
        });
        close |= esc;
        match act {
            Some("install") => self.start_install(ctx, update.unwrap_or(m)),
            Some("app") => self.add_app(),
            Some("browse") => {
                self.install_error = None;
                self.browse_for_cli(ctx);
            }
            Some("rollback") => match rawengine::rollback() {
                Ok(e) => self.toast(ctx, format!("Using RawTherapee {}", e.version), false),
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
                Ok(n) => self.toast(ctx, format!("Removed {n} unused downloads"), false),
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
}

// ---- RAW profile changes in the open document -----------------------------------------------------

/// Rows per compressed chunk of the previous development.
const PACK_ROWS: usize = 32;
/// Largest compressed previous development kept in memory. Above it only the comparison preview is
/// kept and returning needs a new development.
const PREV_MAX_BYTES: usize = 192 << 20;
/// Width limit of the comparison preview of the previous development.
const PREV_PREVIEW_W: usize = 6144;

/// A same-document change (RAW profile or stitching) running in the background.
pub(super) struct SwitchJob {
    doc_id: u64,
    request: u64,
    /// The fixes it makes again on the new pixels.
    retouch: retouch::Stack,
    /// The change this job makes.
    pub(super) change: Change,
    /// What stays when it is canceled ("Natural").
    from: &'static str,
    /// Returning to the kept previous development (no engine run).
    pub(super) restoring: bool,
    rx: Receiver<SwitchMsg>,
    cancel: Arc<AtomicBool>,
    stage: String,
    fraction: Option<f32>,
    started: f64,
}

#[derive(Clone, Copy)]
pub(super) enum Change {
    Profile(&'static Profile),
    /// Method and seam alignment.
    Stitch(x5::StitchChoice, bool),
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
    raw: RawDoc,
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

/// Pack the current development as the "previous" one; the preview shows it with the retouch fixes.
fn keep_previous(base: &Pano, pano: &Pano, jpeg: &Jpeg, raw: &RawDoc, profile: &'static Profile, cancel: &AtomicBool) -> Option<PrevBase> {
    let src = &base.levels[0];
    let packed = pack(&src.rgb, src.w, src.h, cancel)?;
    let packed = (packed.bytes() <= PREV_MAX_BYTES).then_some(packed);
    let preview = Arc::new(reduced_pano(&pano.levels[0], PREV_PREVIEW_W));
    Some(PrevBase {
        profile,
        raw: raw.clone(),
        jpeg: jpeg.to_bytes(),
        packed,
        preview,
        w: src.w as u32,
        h: src.h as u32,
    })
}

impl PrevBase {
    /// Reduce blue tint works on this development.
    pub(super) fn blue_tint_ok(&self) -> bool {
        matches!(self.raw.blue_tint(), Some(Ok(())))
    }

    /// Kept in full, from the same photo at the same size.
    fn same_photo(&self, doc: &Doc) -> bool {
        self.packed.is_some() && (self.w, self.h) == (doc.w, doc.h) && doc.raw.as_ref().is_some_and(|r| r.source == self.raw.source)
    }

    /// Whether this kept development can stand in for `profile` on the open document: same DNG,
    /// size and geometry, the full pixels kept, and (with an engine set up) the same engine.
    pub(super) fn usable_for(&self, profile: &'static Profile, doc: &Doc, engine: Option<&Engine>) -> bool {
        let Some(raw) = &doc.raw else { return false };
        let (old, now) = (&self.raw.info, &raw.info);
        self.same_photo(doc)
            && self.profile.id == profile.id
            && old.profile_revision == now.layout.map_or(profile, |l| profile.for_layout(l)).revision
            && old.stitch == now.stitch
            && old.source_kind == now.source_kind
            && (old.alignment.requested, old.alignment.algorithm) == (now.alignment.requested, now.alignment.algorithm)
            && old.layout.map(|l| (l.key, l.revision)) == now.layout.map(|l| (l.key, l.revision))
            && engine.map(|e| e.version == old.engine_version).unwrap_or(true)
    }

    /// Whether this is the open development stitched with `choice` and `align`.
    fn usable_stitch(&self, doc: &Doc, choice: x5::StitchChoice, align: bool) -> bool {
        let old = &self.raw.info;
        self.same_photo(doc)
            && doc.raw.as_ref().is_some_and(|r| (r.info.profile_id, &r.info.engine) == (old.profile_id, &old.engine))
            && old.stitch_choice == choice
            && (old.alignment.requested == seam::Alignment::Flow) == align
    }

    fn restore(&self, path: PathBuf) -> Result<Doc, String> {
        let packed = self.packed.as_ref().ok_or("The previous development was too large to keep.")?;
        let rgb = unpack(packed)?;
        let jpeg = Jpeg::parse(&self.jpeg)?;
        Ok(make_doc(path, self.jpeg.len() as u64, jpeg, rgb, self.w, self.h, Some(self.raw.clone())))
    }
}

/// What a profile change starts from: the open document's development.
struct Current {
    path: PathBuf,
    /// As developed and as shown (with retouch fixes).
    base: Arc<Pano>,
    pano: Arc<Pano>,
    retouch: retouch::Stack,
    /// See `RetouchUi::versions`.
    known: Vec<Arc<retouch::Patch>>,
    jpeg: Jpeg,
    raw: RawDoc,
    profile: &'static Profile,
    w: u32,
}

enum Target {
    Develop { engine: Engine, profile: &'static Profile, opts: rawjob::Options },
    Restore(Arc<PrevBase>),
    /// From the kept lens image (DNG) or the photo itself (INSP).
    Restitch(rawjob::Options),
}

fn switch_worker(cur: Current, target: Target, cancel: &AtomicBool, send: &(dyn Fn(SwitchMsg) + Sync)) -> Result<(Doc, PrevBase), String> {
    // The file must still be the one this document was made from.
    send(SwitchMsg::Stage("Checking the photo…".into(), None));
    let now = rawjob::SourceId::read(&cur.path)?;
    if now != cur.raw.source {
        return Err("The photo changed since it was opened. Open it again.".into());
    }
    let (doc, prev) = std::thread::scope(|s| {
        // Keep the current development (compressed) while the new one is made.
        let keep = s.spawn(|| keep_previous(&cur.base, &cur.pano, &cur.jpeg, &cur.raw, cur.profile, cancel));
        let fwd = |m: rawjob::Msg| {
            if let rawjob::Msg::Stage(t, f) = m {
                send(SwitchMsg::Stage(t, f));
            }
        };
        let show = |d: rawjob::Developed| {
            if d.w as u32 != cur.w {
                return Err(format!("The new development is {} pixels wide instead of {}.", d.w, cur.w));
            }
            send(SwitchMsg::Stage("Preparing the view…".into(), None));
            doc_from_developed(cur.path.clone(), d)
        };
        let doc = match &target {
            Target::Develop { engine, profile, opts } => rawjob::run(&cur.path, engine, profile, *opts, cancel, &fwd).and_then(show),
            Target::Restitch(opts) => match cur.raw.lens.clone() {
                Some(lens) => {
                    let r = cur.raw.clone();
                    rawjob::restitch(&cur.path, lens, r.info, r.embedded, r.source, r.exif, *opts, cancel, &fwd)
                }
                None => rawjob::run_insp(&cur.path, *opts, cancel, &fwd),
            }
            .and_then(show),
            Target::Restore(p) => {
                send(SwitchMsg::Stage("Switching back…".into(), None));
                p.restore(cur.path.clone())
            }
        };
        (doc, keep.join().ok().flatten())
    });
    if cancel.load(Ordering::Relaxed) {
        return Err("Canceled.".into());
    }
    let mut doc = doc?;
    if !cur.retouch.is_empty() {
        send(SwitchMsg::Stage("Applying retouch…".into(), None));
        let (pano, stack) = retouch::renew(&doc.base, &cur.retouch, &cur.known, doc.made_on(), cancel).ok_or("Canceled.")?;
        doc.pano = Arc::new(pano);
        doc.applied = stack;
    }
    Ok((doc, prev.ok_or("Canceled.")?))
}

impl App {
    /// The active engine, looked up at most once a second (the lookup reads files).
    pub(super) fn engine_cached(&mut self, now: f64) -> Option<Engine> {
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
        self.rt.versions.clear();
        self.lost.clear();
        self.profile_compare = None;
        self.profile_pick = None;
        self.balanced_last = balanced::DEFAULT_AMOUNT;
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
        let Some(doc) = &self.doc else { return };
        let Some(raw) = doc.raw.as_ref().filter(|r| r.full) else { return };
        let from = raw.profile();
        if from.id == to.id {
            return;
        }
        let Some(layout) = raw.info.layout.filter(|_| raw.can_redevelop()) else { return };
        if let Err(e) = to.eligible(layout, &raw.embedded) {
            self.toast(ctx, e, true);
            return;
        }
        let engine = rawengine::active();
        let cached = self.prev.clone().filter(|p| p.usable_for(to, doc, engine.as_ref()));
        let target = match (cached, engine) {
            (Some(p), _) => Target::Restore(p),
            (None, Some(engine)) => {
                let width = (doc.w as usize != layout.out_w).then_some(doc.w as usize);
                Target::Develop { engine, profile: to, opts: rawjob::Options { stitch: raw.info.stitch_choice, width, preview: false, balanced: None, blue_tint: 0.0, alignment: seam::Wish::both(raw.info.alignment.requested) } }
            }
            (None, None) => {
                self.toast(ctx, "Set up RAW processing in Settings first", true);
                return;
            }
        };
        self.start_switch(ctx, Change::Profile(to), target);
    }

    /// Why the open photo cannot be stitched again now.
    pub(super) fn restitch_blocked(&self) -> Option<&'static str> {
        let raw = self.doc.as_ref().and_then(|d| d.raw.as_ref());
        if !raw.is_some_and(|r| r.info.layout.is_some()) {
            Some("Only for RAW and INSP photos")
        } else if !raw.is_some_and(|r| r.full) || self.switch.is_some() || self.busy() {
            Some("Wait until the current job ends")
        } else {
            None
        }
    }

    /// Stitch the open photo again with another method or alignment. Edits and view stay; a DNG is not
    /// developed again. The kept previous stitching is used when it is the wanted one.
    pub(super) fn start_restitch(&mut self, ctx: &egui::Context, choice: x5::StitchChoice, align: bool) {
        if let Some(why) = self.restitch_blocked() {
            self.toast(ctx, why, true);
            return;
        }
        let Some(doc) = &self.doc else { return };
        let Some((raw, layout)) = doc.raw.as_ref().and_then(|r| Some((r, r.info.layout?))) else { return };
        let width = (doc.w as usize != layout.out_w).then_some(doc.w as usize);
        let opts = rawjob::Options { stitch: choice, width, preview: false, balanced: None, blue_tint: 0.0, alignment: seam::Wish { camera: align, other: align } };
        let target = if let Some(p) = self.prev.clone().filter(|p| p.usable_stitch(doc, choice, align)) {
            Target::Restore(p)
        } else if raw.info.source_kind == x5::Format::Insp || raw.lens.as_ref().is_some_and(|l| l.exists()) {
            Target::Restitch(opts)
        } else if let Some(engine) = rawengine::active() {
            // The kept lens image is gone (someone emptied the work folder): develop once more.
            Target::Develop { engine, profile: raw.profile(), opts }
        } else {
            self.toast(ctx, "Set up RAW processing in Settings first", true);
            return;
        };
        self.start_switch(ctx, Change::Stitch(choice, align), target);
    }

    /// The kept previous version differs in the stitching, not in the RAW profile.
    pub(super) fn prev_is_stitch(&self) -> bool {
        let now = self.doc.as_ref().and_then(|d| d.raw.as_ref());
        self.prev.as_ref().zip(now).is_some_and(|(p, r)| p.raw.info.profile_id == r.info.profile_id)
    }

    fn start_switch(&mut self, ctx: &egui::Context, change: Change, target: Target) {
        let Some(doc) = &self.doc else { return };
        let Some(raw) = doc.raw.clone() else { return };
        let restoring = matches!(target, Target::Restore(_));
        let from = raw.profile();
        let retouch = self.retouch.clone();
        let cur = Current { path: doc.path.clone(), base: doc.base.clone(), pano: doc.pano.clone(), retouch: retouch.clone(), known: self.rt.versions.clone(), jpeg: doc.jpeg.clone(), raw, profile: from, w: doc.w };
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
        // The progress card appears where the last message was.
        self.toast = None;
        self.switch = Some(SwitchJob {
            doc_id: self.doc_id,
            request: self.request_id,
            retouch,
            change,
            from: from.name,
            restoring,
            rx,
            cancel,
            stage: if restoring { "Switching back…".into() } else { "Starting…".into() },
            fraction: None,
            started: ctx.input(|i| i.time),
        });
    }

    /// Called every frame: progress and the result of a profile change.
    pub(super) fn poll_switch(&mut self, ctx: &egui::Context) {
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
                            let fixes = doc.applied.clone();
                            self.doc = Some(doc);
                            self.set_retouch_before(false);
                            self.fixes_renewed(&job.retouch, &fixes);
                            self.doc_serial += 1;
                            self.prev = Some(Arc::new(prev));
                            self.profile_pick = None;
                            let t = match job.change {
                                Change::Profile(p) if job.restoring => format!("Back to {}", p.name),
                                Change::Profile(p) => format!("Developed with {} in {secs:.0} s", p.name),
                                Change::Stitch(choice, align) => {
                                    self.keep_stitch_choice(choice, align);
                                    format!("Stitched again in {secs:.0} s")
                                }
                            };
                            let no_model = job.retouch.0.iter().zip(fixes.0.iter()).any(|(a, b)| a.method != b.method);
                            self.toast(ctx, if no_model { format!("{t}. AI model missing: retouch redone with Texture") } else { t }, no_model);
                        }
                        Ok(_) => {}
                        Err(e) if e == "Canceled." => {
                            if current {
                                let t = match job.change {
                                    Change::Profile(_) => format!("Canceled. Still {}", job.from),
                                    Change::Stitch(..) => "Canceled. Nothing changed".into(),
                                };
                                self.toast(ctx, t, false);
                            }
                        }
                        Err(e) => {
                            if e.contains("photo changed") || e.contains("no longer available") {
                                self.prev = None;
                            }
                            if current {
                                self.toast(ctx, e, true);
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
        let (text, fraction, canceling) = (job.stage.clone(), job.fraction, job.cancel.load(Ordering::Relaxed));
        let mut cancel = false;
        w::float(ui, rect.center_bottom() - Vec2::new(0.0, 60.0), |ui| cancel = w::progress(ui, &text, fraction, !canceling));
        if cancel {
            self.cancel_switch(false);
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
    pub(super) fn base_hash(&self) -> String {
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
    pub(super) fn self_test_raw_save(&mut self, ctx: &egui::Context, a: &mut Auto) {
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
                    // X5: open with less blue tint, which is no edit; at 0 % nothing is changed.
                    let x5 = self.doc.as_ref().and_then(|d| d.raw.as_ref()).is_some_and(|r| r.info.blue_tint().is_some());
                    let opened = self.effective_grade();
                    if opened.blue_tint_active() != x5 || self.grade_changed() || (x5 && opened.blue_tint != bluetint::DEFAULT_AMOUNT) {
                        return fail(a, "raw balanced", format!("opened with Reduce blue tint at {}", opened.blue_tint));
                    }
                    if !(Grade { blue_tint: 0.0, ..opened }).is_identity() {
                        return fail(a, "raw balanced", "opened with other color changes".into());
                    }
                    (self.yaw, self.pitch, self.fov) = (37.0, 5.0, 64.0);
                    self.grade.enhance = 20.0;
                    if self.has_grade() && self.effective_grade().balanced_active() {
                        return fail(a, "raw balanced", "Balanced was on before it was chosen".into());
                    }
                    self.set_balanced(true);
                    if (self.grade.balanced_amount - 50.0).abs() > 1e-3 || !self.view_grade().balanced_active() {
                        return fail(a, "raw balanced", "Balanced did not start at 50 %".into());
                    }
                    self.compare = true;
                    let held = self.view_grade();
                    self.compare = false;
                    if held != Grade::default() || !self.view_grade().balanced_active() {
                        return fail(a, "raw balanced", "hold to compare did not show the original".into());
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
                    if !self.grade.balanced_on || self.grade.balanced_amount != 80.0 || self.grade.enhance != 0.0 || self.grade.blue_tint != keep.blue_tint {
                        return fail(a, "raw balanced", "the Neutral preset changed the RAW controls".into());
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
                    // Discard all: back to the document as opened (Original, no adjustments, the
                    // starting blue tint).
                    self.grade.blue_tint = 0.0;
                    self.reset_edits();
                    if self.grade.balanced_on || self.grade_changed() || self.grade.blue_tint != keep.blue_tint {
                        return fail(a, "raw balanced", "Discard all did not return to the photo as opened".into());
                    }
                    self.grade = keep;
                    a.record("raw balanced", true, format!(
                        "{}: starts at 50 %, hold to compare bypasses only Balanced, undo/redo per change, Neutral keeps it, Discard all returns to Original, blue tint starts at {} %{}",
                        t.id(),
                        self.effective_grade().blue_tint,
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
                // Only the open photo's own lens image is left.
                if f > 3 && own_job_dirs() == 1 {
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
                    if self.effective_grade().balanced_active() || self.effective_grade().blue_tint_active() {
                        return Err("Balanced or Reduce blue tint was applied to Soft".into());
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
                    // Only the Natural side has less blue tint, as that profile would show it.
                    let natural = self.view_grade();
                    self.profile_compare = Some(false);
                    let soft = self.view_grade();
                    let compare_ok = !natural.balanced_active() && natural.blue_tint_active() && !soft.blue_tint_active();
                    self.profile_compare = None;
                    if !compare_ok {
                        return Err("the profile comparison showed the wrong color corrections".into());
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
                    if !self.effective_grade().balanced_active() || !self.effective_grade().blue_tint_active() {
                        return Err("Balanced or Reduce blue tint did not come back with Natural".into());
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
                a.phase = 33;
                a.phase_frame = 0;
            }
            _ => a.finished = true,
        }
    }
}
