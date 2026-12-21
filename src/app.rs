use crate::auto::{self, Auto};
use crate::gpano::{self, GPano, Status};
use crate::jpeg::Jpeg;
use crate::quality::{self, EncodeChoice, SourceInfo};
use crate::render::{self, Level, Pano, Placement};
use crate::streetview::{self as sv, Account, Published};
use crate::exif::{self, PhotoInfo};
use crate::grade::{self, Grade};
use crate::{balanced, clip, lut, rawengine, rawjob, retouch, svmark, x5};
use crate::theme::{self, ACCENT, BAD, BG, BORDER, OK, TEXT, WARN, WEAK};
use eframe::egui::{
    self, Align, Align2, Color32, ColorImage, CornerRadius, FontId, Key, Layout, Margin, Pos2, Rect, RichText, Sense,
    Shape, Stroke, TextureHandle, TextureOptions, Ui, Vec2,
};
use egui_phosphor::regular as ic;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

mod raw_ui;
mod retouch_ui;

#[derive(Serialize, Deserialize)]
#[serde(default)]
struct Settings {
    keep_backup: bool,
    /// Re-encode with the original's own compression tables.
    same_as_original: bool,
    /// Quality for "Custom".
    quality: u8,
    /// 4:4:4 (no chroma subsampling) for "Custom".
    full_color: bool,
    show_grid: bool,
    last_dir: Option<PathBuf>,
    /// Which side panel sections are unfolded.
    folds: Folds,
    show_panel: bool,
    /// Frame of the 360° view, also used for exporting it.
    aspect: Aspect,
    export_quality: u8,
    export_dir: Option<PathBuf>,
    /// X5 RAW stitch geometry (ONE X2 files always use the shared one).
    x5_stitch: x5::StitchChoice,
    /// Improve seams with optical flow (experimental) for the next DNG or INSP opened.
    seam_flow: bool,
    /// Retouch: remove with an optional AI model (when installed) instead of texture.
    retouch_ai: bool,
    /// Retouch: the preferred AI model is the small one (else LaMa).
    retouch_ai_small: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            keep_backup: true,
            same_as_original: true,
            quality: 92,
            full_color: true,
            show_grid: false,
            last_dir: None,
            folds: Folds::default(),
            show_panel: true,
            aspect: Aspect::Free,
            export_quality: 92,
            export_dir: None,
            x5_stitch: x5::StitchChoice::Classic,
            seam_flow: false,
            retouch_ai: false,
            retouch_ai_small: false,
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Copy)]
#[serde(default)]
struct Folds {
    file: bool,
    raw: bool,
    view: bool,
    meta: bool,
    start: bool,
    recenter: bool,
    color: bool,
    streetview: bool,
    retouch: bool,
}

impl Default for Folds {
    fn default() -> Self {
        Folds { file: true, raw: true, view: true, meta: true, start: true, recenter: true, color: true, streetview: true, retouch: true }
    }
}

/// Frame of the 360° view (and of exported flat photos).
#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug)]
enum Aspect {
    Free,
    R1x1,
    R9x16,
    R16x9,
    R4x3,
    R3x4,
    R235x1,
}

impl Aspect {
    const ALL: [Aspect; 7] = [Aspect::Free, Aspect::R1x1, Aspect::R9x16, Aspect::R16x9, Aspect::R4x3, Aspect::R3x4, Aspect::R235x1];

    /// Width / height, `None` = follows the window.
    fn ratio(self) -> Option<f32> {
        match self {
            Aspect::Free => None,
            Aspect::R1x1 => Some(1.0),
            Aspect::R9x16 => Some(9.0 / 16.0),
            Aspect::R16x9 => Some(16.0 / 9.0),
            Aspect::R4x3 => Some(4.0 / 3.0),
            Aspect::R3x4 => Some(3.0 / 4.0),
            Aspect::R235x1 => Some(2.35),
        }
    }

    fn label(self) -> &'static str {
        match self {
            Aspect::Free => "Free",
            Aspect::R1x1 => "1:1",
            Aspect::R9x16 => "9:16",
            Aspect::R16x9 => "16:9",
            Aspect::R4x3 => "4:3",
            Aspect::R3x4 => "3:4",
            Aspect::R235x1 => "2.35:1",
        }
    }

    /// A small rectangle with the frame's shape, for menus.
    fn paint_icon(self, ui: &mut Ui, color: Color32) {
        let (rect, _) = ui.allocate_exact_size(Vec2::new(18.0, 14.0), Sense::hover());
        let r = self.ratio().unwrap_or(1.5);
        let (w, h) = if r >= 1.0 { (16.0, 16.0 / r) } else { (14.0 * r, 14.0) };
        let shape = Rect::from_center_size(rect.center(), Vec2::new(w.max(4.0), h.max(4.0)));
        let stroke = if self == Aspect::Free { Stroke::new(1.0, color.gamma_multiply(0.6)) } else { Stroke::new(1.3, color) };
        ui.painter().rect_stroke(shape, CornerRadius::same(2), stroke, egui::StrokeKind::Inside);
    }
}

/// Lens presets for the 360° view: camera field of view and distance from the sphere center.
struct Lens {
    name: &'static str,
    icon: &'static str,
    tip: &'static str,
    fov: f32,
    dist: f32,
    /// Tiny planet looks straight down.
    pitch: Option<f32>,
}

const LENSES: [Lens; 4] = [
    Lens { name: "Dewarp", icon: ic::FRAME_CORNERS, tip: "Straight lines, like a normal camera (1) · 90°, distortion 0", fov: 90.0, dist: 0.0, pitch: None },
    Lens { name: "Wide", icon: ic::ARROWS_OUT_LINE_HORIZONTAL, tip: "Wide angle with gentle curve (2) · 110°, distortion 0.40", fov: 110.0, dist: 0.4, pitch: None },
    Lens { name: "Fisheye", icon: ic::APERTURE, tip: "Very wide, strongly curved (3) · 130°, distortion 0.80", fov: 130.0, dist: 0.8, pitch: None },
    // Classic tiny planet: 150° field of view, distortion 0.95, looking straight down –
    // a small planet with the sky wrapped around it. Scroll to grow or shrink the planet.
    Lens { name: "Tiny planet", icon: ic::PLANET, tip: "Small planet with the sky around it (4) · 150°, distortion 0.95, looking straight down", fov: 150.0, dist: 0.95, pitch: Some(-89.9) },
];

const FOV_MIN: f32 = 10.0;
const FOV_MAX: f32 = 170.0;
const DIST_MAX: f32 = 1.5;
/// Zooming out widens the field of view up to here, then adds lens distortion.
const ZOOM_WIDE_FOV: f32 = 120.0;

/// Street View publishing state.
#[derive(Default)]
struct StreetView {
    account: Account,
    history: Vec<Published>,
    /// Background sign-in or upload.
    rx: Option<Receiver<sv::Msg>>,
    cancel: Arc<AtomicBool>,
    /// What the background work is doing now ("Uploading 12.3 MB…").
    progress: String,
    signing_in: bool,
    error: Option<String>,
    /// Last photo published in this session (for the link).
    result: Option<Published>,
    setup: Option<SvSetup>,
    /// "Publish to Street View?" confirmation is open.
    confirm: bool,
}

struct SvSetup {
    client_id: String,
    client_secret: String,
    error: Option<String>,
}

#[derive(Clone, Copy, PartialEq)]
enum Check {
    Ok,
    Warn,
    Block,
}

struct ExportDialog {
    /// false = flat photo of the current view, true = 360° copy.
    panorama: bool,
    name: String,
    dir: PathBuf,
    w: u32,
    h: u32,
    /// Ratio used when the frame is "Free" (the view's shape when the dialog opened).
    free_ratio: f32,
    /// Width of the view at one source pixel per output pixel in the center.
    native_w: u32,
}

impl Settings {
    fn encode_choice(&self) -> EncodeChoice {
        EncodeChoice { same_as_original: self.same_as_original, quality: self.quality, full_color: self.full_color }
    }
}

/// Which parts of the interface were drawn this frame (checked by `--self-test`).
#[derive(Default, Clone, Copy)]
struct HudSeen {
    file_name: bool,
    view_readout: bool,
    metadata_card: bool,
    start_view_card: bool,
    recenter_card: bool,
    save_section: bool,
    view_card: bool,
    color_card: bool,
    streetview_card: bool,
    retouch_card: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Sphere,
    Flat,
}

struct Doc {
    path: PathBuf,
    file_size: u64,
    jpeg: Jpeg,
    xmp: Option<String>,
    found: gpano::Found,
    pano: Arc<Pano>,
    w: u32,
    h: u32,
    src_info: SourceInfo,
    /// GPS, direction and capture time (for Street View).
    photo: PhotoInfo,
    /// Street View photo ID stored in the file after an earlier upload.
    sv_mark: Option<svmark::Marker>,
    /// Developed from a RAW file (`path` is the DNG); not saved anywhere yet.
    raw: Option<RawDoc>,
    /// The pixels as opened; `pano` is this plus the retouch fixes in `applied`.
    base: Arc<Pano>,
    applied: retouch::Stack,
}

struct RawDoc {
    /// Full development (false = quick preview while it runs).
    full: bool,
    info: rawjob::Provenance,
    /// Whether the DNG's own color profile is usable (the Embedded profile).
    embedded: Result<(), String>,
    /// Identity of the DNG when it was developed.
    source: rawjob::SourceId,
    exif: rawjob::ExifSource,
}

impl RawDoc {
    /// The Balanced table for this base, or why Balanced is not available.
    fn balanced_table(&self) -> Result<balanced::Table, String> {
        if !self.full {
            return Err("Available when the full development is ready.".into());
        }
        self.info.balanced_table()
    }

    fn profile(&self) -> &'static rawjob::Profile {
        rawjob::profile(self.info.profile_id).unwrap_or(rawjob::default_profile())
    }

    /// Whether the original can be developed again (another RAW profile): a full development
    /// of a DNG. Every stitched document is an unsaved new panorama either way.
    fn can_redevelop(&self) -> bool {
        self.full && self.info.source_kind == x5::Format::Dng && self.info.layout.is_some_and(|l| l.format == x5::Format::Dng)
    }
}

impl Doc {
    fn name(&self) -> String {
        file_name(&self.path)
    }
    fn status(&self) -> Status {
        gpano::status(&self.found, self.w, self.h)
    }
    fn repaired(&self) -> GPano {
        GPano::repaired(&self.found, self.w, self.h)
    }
}

#[derive(Clone, PartialEq)]
enum MetaChange {
    Keep,
    Set(GPano),
    Remove,
}

/// The edits that a save writes (what Ctrl+Z / Ctrl+Y step through). Looking around is not part of it.
#[derive(Clone, PartialEq)]
struct Snapshot {
    e_yaw: f32,
    e_pitch: f32,
    e_roll: f32,
    meta: MetaChange,
    grade: Grade,
    retouch: retouch::Stack,
}

impl Default for Snapshot {
    fn default() -> Self {
        Snapshot { e_yaw: 0.0, e_pitch: 0.0, e_roll: 0.0, meta: MetaChange::Keep, grade: Grade::default(), retouch: retouch::Stack::default() }
    }
}

/// Undo/redo history of the current photo's edits. A slider drag or a typed value is one step:
/// changes are recorded once the mouse button is up and no text field is being edited.
#[derive(Default)]
struct History {
    undo: Vec<Snapshot>,
    redo: Vec<Snapshot>,
    /// The state the last step ended in.
    base: Snapshot,
}

impl History {
    fn replace_retouch(&mut self, old: &retouch::Stack, new: &retouch::Stack) {
        for snapshot in self.undo.iter_mut().chain(&mut self.redo).chain(std::iter::once(&mut self.base)) {
            if snapshot.retouch == *old {
                snapshot.retouch = new.clone();
            }
        }
    }
}

/// Steps kept per photo.
const HISTORY_MAX: usize = 100;

#[derive(Clone)]
enum Action {
    Open(PathBuf),
    OpenDialog,
    Quit,
}

enum Job {
    Load(Receiver<Result<Doc, String>>),
    Save(Receiver<Result<PathBuf, String>>),
    Export(Receiver<Result<PathBuf, String>>),
}

#[derive(Clone, Copy, PartialEq)]
struct RenderKey {
    /// Showing the previous RAW profile's comparison preview.
    alt: bool,
    mode: Mode,
    w: usize,
    h: usize,
    view: [f32; 5],
    edit: [f32; 3],
    grade: Grade,
    fast: bool,
    doc: usize,
}

struct Toast {
    text: String,
    error: bool,
    until: f64,
}

pub struct App {
    settings: Settings,
    doc: Option<Doc>,
    doc_serial: usize,
    job: Option<Job>,
    job_label: String,
    mode: Mode,
    yaw: f32,
    pitch: f32,
    fov: f32,
    /// Lens: camera distance from the sphere center (0 = dewarp, 1 = stereographic).
    dist: f32,
    /// Rotation of the picture around the viewing axis (view only, not saved into the image).
    view_roll: f32,
    export: Option<ExportDialog>,
    last_export: Option<Result<PathBuf, String>>,
    fullscreen: bool,
    /// Where the viewer toolbar was drawn last frame (keeps the view from reacting under it).
    toolbar_rect: Rect,
    sv: StreetView,
    velocity: Vec2,
    last_interaction: f64,
    e_yaw: f32,
    e_pitch: f32,
    e_roll: f32,
    meta: MetaChange,
    /// Color grade (non-destructive; applied to views, exports and saves).
    grade: Grade,
    /// Retouch fixes (part of the edit history) and the retouch tool's state.
    retouch: retouch::Stack,
    rt: retouch_ui::RetouchUi,
    /// "Hold to compare": show the ungraded picture while held.
    compare: bool,
    /// "Hold to compare" for Balanced only (all other edits stay).
    compare_balanced: bool,
    /// Last Balanced amount above zero in this document (the first choice starts at 50 %).
    balanced_last: f32,
    /// "Change RAW profile" is unfolded, and the selection not developed yet.
    profile_open: bool,
    profile_pick: Option<&'static rawjob::Profile>,
    /// Same-document RAW profile change in progress.
    switch: Option<raw_ui::SwitchJob>,
    /// The previous development of this document (one slot, for returning and comparing).
    prev: Option<Arc<raw_ui::PrevBase>>,
    /// Profile comparison: `None` off, `Some(true)` shows the previous development.
    profile_compare: Option<bool>,
    /// Identity of the open document across profile changes, and of switch requests.
    doc_id: u64,
    request_id: u64,
    /// After saving a developed panorama: (saved JPEG, the DNG it came from).
    developed_from: Option<(PathBuf, PathBuf)>,
    /// Last engine lookup for the RAW card (time, result).
    engine_seen: Option<(f64, Option<rawengine::Engine>)>,
    history: History,
    list: Vec<PathBuf>,
    texture: Option<TextureHandle>,
    last_key: Option<RenderKey>,
    toast: Option<Toast>,
    confirm: Option<Action>,
    after_save: Option<Action>,
    allow_close: bool,
    load_error: Option<String>,
    last_title: String,
    last_save: Option<Result<PathBuf, String>>,
    viewer_rect: Rect,
    hud: HudSeen,
    auto: Option<Auto>,
    /// Started with `--screenshot` or `--self-test` (stays true while `auto` is taken out for a step).
    automated: bool,
    /// RAW development in progress (the view stays usable with its preview).
    develop: Option<raw_ui::DevelopJob>,
    /// "Develop RAW photos" engine setup dialog.
    engine_dialog: Option<raw_ui::EngineDialog>,
    /// Engine download in progress.
    install: Option<raw_ui::Install>,
    install_error: Option<String>,
    settings_open: bool,
}

fn file_name(p: &Path) -> String {
    p.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default()
}

fn is_jpeg(p: &Path) -> bool {
    p.extension()
        .map(|e| {
            let e = e.to_string_lossy().to_ascii_lowercase();
            e == "jpg" || e == "jpeg"
        })
        .unwrap_or(false)
}

/// JPEG panoramas, Insta360 ONE X2 / X5 RAW files and ONE X2 360° photos (INSP).
fn is_supported(p: &Path) -> bool {
    is_jpeg(p) || rawjob::is_dng(p) || x5::is_insp(p)
}

fn list_photos(path: &Path) -> Vec<PathBuf> {
    let dir = path.parent().unwrap_or(Path::new(""));
    let matches: fn(&Path) -> bool = if x5::is_insp(path) { x5::is_insp } else if rawjob::is_dng(path) { rawjob::is_dng } else { is_jpeg };
    let mut v: Vec<PathBuf> = std::fs::read_dir(if dir.as_os_str().is_empty() { Path::new(".") } else { dir })
        .map(|rd| rd.filter_map(|e| e.ok().map(|e| dir.join(e.file_name()))).filter(|p| matches(p) && p.is_file()).collect())
        .unwrap_or_default();
    v.sort_by_key(|p| file_name(p).to_lowercase());
    v
}

fn wrap360(v: f64) -> f64 {
    v.rem_euclid(360.0)
}

fn wrap180(v: f32) -> f32 {
    (v + 180.0).rem_euclid(360.0) - 180.0
}

fn load(path: PathBuf) -> Result<Doc, String> {
    let bytes = std::fs::read(&path).map_err(|e| format!("Could not read the file: {e}"))?;
    let jpeg = Jpeg::parse(&bytes)?;
    let img = image::load_from_memory_with_format(&bytes, image::ImageFormat::Jpeg)
        .map_err(|e| format!("Could not decode the image: {e}"))?
        .to_rgb8();
    let (w, h) = img.dimensions();
    Ok(make_doc(path, bytes.len() as u64, jpeg, img.into_raw(), w, h, None))
}

/// A document for a panorama developed from a RAW file (kept in memory until saved).
fn doc_from_developed(dng: PathBuf, d: rawjob::Developed) -> Result<Doc, String> {
    let jpeg = Jpeg::parse(&d.jpeg)?;
    let raw = RawDoc { full: d.full, info: d.info, embedded: d.embedded, source: d.source, exif: d.exif };
    Ok(make_doc(dng, d.jpeg.len() as u64, jpeg, d.rgb, d.w as u32, d.h as u32, Some(raw)))
}

fn make_doc(path: PathBuf, file_size: u64, jpeg: Jpeg, rgb: Vec<u8>, w: u32, h: u32, raw: Option<RawDoc>) -> Doc {
    let xmp = jpeg.xmp();
    let found = gpano::read(xmp.as_deref());
    let g = GPano::repaired(&found, w, h);
    let placement = Placement {
        full_w: g.full_w as f32,
        full_h: g.full_h as f32,
        left: g.crop_left as f32,
        top: g.crop_top as f32,
        crop_w: w as f32,
        crop_h: h as f32,
    };
    let pano = Pano::new(Level { w: w as usize, h: h as usize, rgb }, placement);
    let src_info = SourceInfo::read(&jpeg);
    let photo = exif::read(&jpeg, xmp.as_deref());
    let sv_mark = svmark::read(xmp.as_deref());
    let pano = Arc::new(pano);
    Doc { path, file_size, jpeg, xmp, found, pano: pano.clone(), w, h, src_info, photo, sv_mark, raw, base: pano, applied: retouch::Stack::default() }
}

struct SaveTask {
    jpeg: Jpeg,
    xmp: Option<String>,
    pano: Arc<Pano>,
    edit: Option<[f32; 3]>,
    /// Color grade snapshot; `None` keeps the pixels' colors.
    grade: Option<Grade>,
    /// `pano` carries retouch fixes (the image data must be encoded again).
    retouched: bool,
    meta: Option<Option<GPano>>,
    target: PathBuf,
    backup: bool,
    encode: EncodeChoice,
    src_info: SourceInfo,
}

fn save(t: SaveTask) -> Result<PathBuf, String> {
    let prepared = t.grade.and_then(|g| g.prepare());
    let mut jpeg = if t.edit.is_some() || prepared.is_some() || t.retouched {
        let src = &t.pano.levels[0];
        // Geometry first (full sphere only), then the grade on the result: one encode.
        // A grade alone works on the original pixel grid, so partial panoramas keep their size.
        let mut rgb = match t.edit {
            Some([y, p, r]) => render::reproject_full(src, y, p, r),
            None => src.rgb.clone(),
        };
        if let Some(g) = &prepared {
            g.apply_buffer(&mut rgb);
        }
        let buf = quality::encode(&rgb, src.w, src.h, &t.encode, &t.src_info)?;
        t.jpeg.with_new_image_data(&Jpeg::parse(&buf)?)
    } else {
        t.jpeg.clone()
    };
    if let Some(g) = &t.meta {
        let new_xmp = gpano::write(t.xmp.as_deref(), g.as_ref());
        jpeg.set_xmp(new_xmp.as_deref())?;
    }
    let bytes = jpeg.to_bytes();
    if t.backup && t.target.exists() {
        let mut b = t.target.clone().into_os_string();
        b.push(".bak");
        let b = PathBuf::from(b);
        // Keep the very first original: never overwrite an existing backup.
        if !b.exists() {
            std::fs::copy(&t.target, &b).map_err(|e| format!("Could not create the backup: {e}"))?;
        }
    }
    write_atomic(&t.target, &bytes)?;
    Ok(t.target)
}

/// Write to a temporary file next to `target`, then replace `target` with it.
pub(crate) fn write_atomic(target: &Path, bytes: &[u8]) -> Result<(), String> {
    let mut tmp = target.to_path_buf().into_os_string();
    tmp.push(".pano360-tmp");
    let tmp = PathBuf::from(tmp);
    std::fs::write(&tmp, bytes).map_err(|e| format!("Could not write the file: {e}"))?;
    std::fs::rename(&tmp, target).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        format!("Could not replace the file: {e}")
    })
}

/// Scale (w, h) down so the longer side is at most `max`.
fn fit_long_side(w: &mut u32, h: &mut u32, max: u32) {
    let long = (*w).max(*h);
    if long > max {
        let k = max as f64 / long as f64;
        *w = ((*w as f64 * k).round() as u32).max(16);
        *h = ((*h as f64 * k).round() as u32).max(16);
    }
}

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>, args: Vec<PathBuf>, auto: Option<auto::Kind>) -> Self {
        theme::apply(&cc.egui_ctx);
        // Automated runs always start from the defaults so they are repeatable.
        let settings: Settings = if auto.is_some() {
            Settings::default()
        } else {
            cc.storage.and_then(|s| eframe::get_value(s, eframe::APP_KEY)).unwrap_or_default()
        };
        let sv_account = if auto.is_some() { Account::default() } else { sv::load_account() };
        let sv_history = if auto.is_some() { Vec::new() } else { sv::load_history() };
        let mut app = App {
            settings,
            doc: None,
            doc_serial: 0,
            job: None,
            job_label: String::new(),
            mode: Mode::Sphere,
            yaw: 0.0,
            pitch: 0.0,
            fov: 90.0,
            dist: 0.0,
            view_roll: 0.0,
            export: None,
            last_export: None,
            fullscreen: false,
            toolbar_rect: Rect::NOTHING,
            sv: StreetView::default(),
            velocity: Vec2::ZERO,
            last_interaction: 0.0,
            e_yaw: 0.0,
            e_pitch: 0.0,
            e_roll: 0.0,
            meta: MetaChange::Keep,
            grade: Grade::default(),
            retouch: retouch::Stack::default(),
            rt: retouch_ui::RetouchUi::default(),
            compare: false,
            compare_balanced: false,
            balanced_last: balanced::DEFAULT_AMOUNT,
            profile_open: false,
            profile_pick: None,
            switch: None,
            prev: None,
            profile_compare: None,
            doc_id: 0,
            request_id: 0,
            developed_from: None,
            engine_seen: None,
            history: History::default(),
            list: Vec::new(),
            texture: None,
            last_key: None,
            toast: None,
            confirm: None,
            after_save: None,
            allow_close: false,
            load_error: None,
            last_title: String::new(),
            last_save: None,
            viewer_rect: Rect::NOTHING,
            hud: HudSeen::default(),
            automated: auto.is_some(),
            auto: auto.map(Auto::new),
            develop: None,
            engine_dialog: None,
            install: None,
            install_error: None,
            settings_open: false,
        };
        // Remove work folders a crash may have left behind (never touches running jobs).
        std::thread::spawn(rawjob::cleanup_stale);
        app.sv.account = sv_account;
        app.sv.history = sv_history;
        let files: Vec<PathBuf> = args.into_iter().filter(|p| is_supported(p)).collect();
        if let Some(first) = files.first().cloned() {
            if files.len() > 1 {
                app.list = files;
            }
            app.start_load(&cc.egui_ctx, first);
        }
        app
    }

    /// Turn / tilt / roll (needs a full panorama).
    fn has_geometry_edit(&self) -> bool {
        self.e_yaw.abs() > 1e-3 || self.e_pitch.abs() > 1e-3 || self.e_roll.abs() > 1e-3
    }

    /// An effective color grade (bypassed or all-zero grades don't count).
    fn has_grade(&self) -> bool {
        !self.effective_grade().is_identity()
    }

    /// The Balanced table of the current base (`None` for JPEGs, quick previews and bases
    /// without a validated table: Balanced is then bypassed, the choice is kept).
    fn doc_balanced_table(&self) -> Option<balanced::Table> {
        self.doc.as_ref()?.raw.as_ref()?.balanced_table().ok()
    }

    /// The grade with Balanced resolved for the current base: what saves and exports apply.
    fn effective_grade(&self) -> Grade {
        Grade { balanced_table: self.doc_balanced_table(), ..self.grade }
    }

    /// Saving and exporting wait for a RAW profile change to finish or be canceled.
    fn can_write(&self) -> bool {
        !self.busy()
            && self.switch.is_none()
            && self.doc.as_ref().map(|d| d.raw.as_ref().map(|r| r.full).unwrap_or(true) && d.applied == self.retouch).unwrap_or(false)
    }

    /// Anything that changes pixels and needs re-encoding.
    fn has_pixel_edit(&self) -> bool {
        self.has_geometry_edit() || self.has_grade() || !self.retouch.is_empty()
    }

    /// The grade the views show: none while "hold to compare" is pressed; without Balanced while
    /// its own compare button is held or RAW profiles are compared.
    fn view_grade(&self) -> Grade {
        if self.compare {
            Grade::default()
        } else if self.compare_balanced || self.profile_compare.is_some() {
            self.effective_grade().without_balanced()
        } else {
            self.effective_grade()
        }
    }

    fn dirty(&self) -> bool {
        // A panorama developed from RAW exists only in memory until it is saved.
        self.doc.as_ref().map(|d| d.raw.is_some()).unwrap_or(false)
            || (self.doc.is_some() && (self.has_pixel_edit() || self.meta != MetaChange::Keep))
    }

    fn busy(&self) -> bool {
        self.job.is_some() || self.develop.is_some() || self.rt.job.is_some()
    }

    fn is_raw_doc(&self) -> bool {
        self.doc.as_ref().map(|d| d.raw.is_some()).unwrap_or(false)
    }

    fn edit_matrix(&self) -> render::Mat3 {
        render::edit_matrix(self.e_yaw, self.e_pitch, self.e_roll)
    }

    /// The GPano values that would be written (or the file's own).
    fn working_gpano(&self) -> Option<GPano> {
        let doc = self.doc.as_ref()?;
        match &self.meta {
            MetaChange::Set(g) => Some(g.clone()),
            MetaChange::Remove => None,
            MetaChange::Keep => doc.found.any().then(|| doc.repaired()),
        }
    }

    /// Current view direction in source image coordinates (degrees).
    fn view_dir_source(&self) -> (f32, f32) {
        let m = render::mul(&self.edit_matrix(), &render::view_matrix(self.yaw, self.pitch));
        let (lon, lat) = render::dir_to_lonlat(render::apply(&m, [0.0, 0.0, 1.0]));
        (lon.to_degrees(), lat.to_degrees())
    }

    fn reset_edits(&mut self) {
        self.e_yaw = 0.0;
        self.e_pitch = 0.0;
        self.e_roll = 0.0;
        self.meta = MetaChange::Keep;
        self.grade = Grade::default();
        self.retouch = retouch::Stack::default();
        self.rt.clear_marks();
    }

    fn snapshot(&self) -> Snapshot {
        Snapshot { e_yaw: self.e_yaw, e_pitch: self.e_pitch, e_roll: self.e_roll, meta: self.meta.clone(), grade: self.grade, retouch: self.retouch.clone() }
    }

    fn restore(&mut self, s: Snapshot) {
        self.set_retouch_before(false);
        self.e_yaw = s.e_yaw;
        self.e_pitch = s.e_pitch;
        self.e_roll = s.e_roll;
        self.meta = s.meta;
        self.grade = s.grade;
        self.retouch = s.retouch;
    }

    /// Start a fresh history (new photo, or the file was saved and reloaded).
    fn clear_history(&mut self) {
        self.history = History { base: self.snapshot(), ..Default::default() };
    }

    fn commit_step(&mut self, cur: Snapshot) {
        let prev = std::mem::replace(&mut self.history.base, cur);
        self.history.undo.push(prev);
        if self.history.undo.len() > HISTORY_MAX {
            self.history.undo.remove(0);
        }
        self.history.redo.clear();
    }

    /// Record a finished change as one step (called every frame).
    fn track_history(&mut self, ctx: &egui::Context) {
        let cur = self.snapshot();
        if cur == self.history.base {
            return;
        }
        let in_progress = ctx.input(|i| i.pointer.any_down()) || ctx.egui_wants_keyboard_input();
        if !in_progress {
            self.commit_step(cur);
        }
    }

    fn can_undo(&self) -> bool {
        !self.history.undo.is_empty() || self.snapshot() != self.history.base
    }

    fn can_redo(&self) -> bool {
        !self.history.redo.is_empty() && self.snapshot() == self.history.base
    }

    fn undo(&mut self) {
        let cur = self.snapshot();
        if cur != self.history.base {
            self.commit_step(cur);
        }
        if let Some(prev) = self.history.undo.pop() {
            let now = std::mem::replace(&mut self.history.base, prev.clone());
            self.history.redo.push(now);
            self.restore(prev);
        }
    }

    fn redo(&mut self) {
        if !self.can_redo() {
            return;
        }
        if let Some(next) = self.history.redo.pop() {
            let now = std::mem::replace(&mut self.history.base, next.clone());
            self.history.undo.push(now);
            self.restore(next);
        }
    }

    fn reset_view(&mut self) {
        self.yaw = 0.0;
        self.pitch = 0.0;
        self.fov = 90.0;
        self.dist = 0.0;
        self.view_roll = 0.0;
        self.velocity = Vec2::ZERO;
    }

    /// Camera orientation including the view rotation.
    fn view_m(&self) -> render::Mat3 {
        render::view_matrix_rolled(self.yaw, self.pitch, self.view_roll)
    }

    /// Zoom by `factor` (> 1 zooms out). Out: widen the field of view up to
    /// ZOOM_WIDE_FOV, then bend the lens towards fisheye / tiny planet / crystal ball.
    /// In: undo the crystal ball, narrow a very wide view (the planet grows), then
    /// straighten the lens, then narrow the field of view.
    fn zoom(&mut self, factor: f32) {
        let s = factor.ln();
        if s > 0.0 {
            if self.fov < ZOOM_WIDE_FOV {
                self.fov = (self.fov * s.exp()).min(ZOOM_WIDE_FOV);
            } else {
                self.dist = (self.dist + s * 1.2).min(DIST_MAX);
            }
        } else if s < 0.0 {
            if self.dist > 1.0 {
                self.dist = (self.dist + s * 1.2).max(1.0);
            } else if self.fov > ZOOM_WIDE_FOV {
                // Very wide views (tiny planet) first narrow back to the wide limit: the planet grows
                // and keeps its shape instead of turning into a stretched flat view.
                self.fov = (self.fov * s.exp()).max(ZOOM_WIDE_FOV);
            } else if self.dist > 0.0 {
                self.dist = (self.dist + s * 1.2).max(0.0);
            } else {
                self.fov = (self.fov * s.exp()).max(FOV_MIN);
            }
        }
    }

    fn apply_lens(&mut self, i: usize) {
        let l = &LENSES[i];
        self.fov = l.fov;
        self.dist = l.dist;
        if let Some(p) = l.pitch {
            self.pitch = p;
        } else if self.pitch < -80.0 {
            // Coming back from tiny planet: look at the horizon again.
            self.pitch = 0.0;
        }
        self.mode = Mode::Sphere;
        self.velocity = Vec2::ZERO;
    }

    fn active_lens(&self) -> Option<usize> {
        LENSES.iter().position(|l| {
            (l.fov - self.fov).abs() < 0.5
                && (l.dist - self.dist).abs() < 0.01
                && l.pitch.map(|p| (p - self.pitch).abs() < 0.5).unwrap_or(true)
        })
    }

    /// Name of the current look and what the distortion value does, following the common 360° lens model:
    /// 0 straight lines, up to 1 more and more curved, 1 = stereographic (tiny planet when looking down),
    /// above 1 the camera leaves the sphere and the whole ball floats in the frame.
    fn lens_look(&self) -> (&'static str, &'static str) {
        let down = self.pitch < -60.0;
        let up = self.pitch > 60.0;
        let d = self.dist;
        if d < 0.05 {
            if self.fov > 150.0 {
                ("Dewarp, very wide", "Straight lines, but the edges stretch a lot – add distortion for a rounder look.")
            } else {
                ("Dewarp", "Straight lines like a normal camera. Best for buildings and rooms.")
            }
        } else if d < 0.6 {
            ("Wide", "Lines bend gently towards the edges; faces at the edges stay natural.")
        } else if d < 0.9 {
            ("Fisheye", "Strong curve, very wide. Good for action and tight spaces.")
        } else if d <= 1.005 {
            if down {
                ("Tiny planet", "The ground becomes a small planet with the sky around it.")
            } else if up {
                ("Rabbit hole", "Looking up: the sky becomes a hole surrounded by the scene.")
            } else {
                ("Stereographic", "Extremely wide while shapes stay round. Look straight down for a tiny planet.")
            }
        } else {
            match render::ball_outline_ratio(self.fov, d) {
                Some(r) if r < 1.0 => ("Crystal ball", "The whole sphere floats in the frame, black around it."),
                _ => ("Crystal ball (cropped)", "Above 1 the camera leaves the sphere; increase distortion to see the whole ball."),
            }
        }
    }

    /// Below the lens sliders: the current look and, for planets, the tips that make them work.
    fn lens_guide(&mut self, ui: &mut Ui) {
        let (name, what) = self.lens_look();
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            ui.label(RichText::new(format!("{} {name}", ic::EYE)).size(12.5).color(TEXT));
            ui.label(RichText::new(format!("– {what}")).size(12.0).color(WEAK));
        });
        let planet = self.dist >= 0.9 && self.pitch.abs() > 60.0;
        if !planet {
            return;
        }
        let tip = |ui: &mut Ui, t: &str| {
            ui.horizontal_wrapped(|ui| {
                ui.add_space(4.0);
                ui.label(RichText::new(format!("{} {t}", ic::DOT_OUTLINE)).size(12.0).color(WEAK));
            });
        };
        tip(ui, "Drag sideways to turn the planet – put your subject at the top.");
        tip(ui, "Distortion sets the size: lower = bigger planet, above 1 = crystal ball.");
        tip(ui, "Level the horizon first (Recenter & level) so the planet is round.");
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            if self.settings.aspect != Aspect::R1x1 {
                if ui.small_button(format!("{} Use 1:1 frame", ic::SQUARE)).on_hover_text("Planets look best in a square frame").clicked() {
                    self.settings.aspect = Aspect::R1x1;
                }
            }
            let (label, hover) = if self.pitch < 0.0 {
                (format!("{} Flip to rabbit hole", ic::ARROWS_DOWN_UP), "Look straight up instead of down")
            } else {
                (format!("{} Flip to tiny planet", ic::ARROWS_DOWN_UP), "Look straight down instead of up")
            };
            if ui.small_button(label).on_hover_text(hover).clicked() {
                self.pitch = -self.pitch;
            }
        });
    }

    /// Where the 360° view is drawn inside the viewer: the whole area, or the chosen frame.
    fn frame_rect(&self, area: Rect) -> Rect {
        match self.settings.aspect.ratio() {
            None => area,
            Some(r) => {
                let a = area.shrink(14.0);
                let (mut w, mut h) = (a.width(), a.width() / r);
                if h > a.height() {
                    h = a.height();
                    w = h * r;
                }
                Rect::from_center_size(a.center(), Vec2::new(w, h))
            }
        }
    }

    fn toast(&mut self, ctx: &egui::Context, text: impl Into<String>, error: bool) {
        let now = ctx.input(|i| i.time);
        self.toast = Some(Toast { text: text.into(), error, until: now + if error { 7.0 } else { 3.0 } });
    }

    fn request(&mut self, ctx: &egui::Context, action: Action) {
        if self.busy() {
            return;
        }
        if self.dirty() {
            self.confirm = Some(action);
        } else {
            self.perform(ctx, action);
        }
    }

    fn perform(&mut self, ctx: &egui::Context, action: Action) {
        match action {
            Action::Open(p) => self.start_load(ctx, p),
            Action::OpenDialog => {
                let mut dlg = rfd::FileDialog::new()
                    .add_filter("Panoramas (JPEG, Insta360 RAW and 360° photos)", &["jpg", "jpeg", "JPG", "JPEG", "dng", "DNG", "insp", "INSP"])
                    .add_filter("JPEG images", &["jpg", "jpeg", "JPG", "JPEG"])
                    .add_filter("Insta360 ONE X2 / X5 RAW (DNG)", &["dng", "DNG"])
                    .add_filter("Insta360 ONE X2 360° photo (INSP)", &["insp", "INSP"]);
                let dir = self
                    .doc
                    .as_ref()
                    .and_then(|d| d.path.parent().map(Path::to_path_buf))
                    .or(self.settings.last_dir.clone());
                if let Some(dir) = dir {
                    dlg = dlg.set_directory(dir);
                }
                if let Some(p) = dlg.pick_file() {
                    self.list.clear();
                    self.start_load(ctx, p);
                }
            }
            Action::Quit => {
                self.allow_close = true;
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
        }
    }

    fn start_load(&mut self, ctx: &egui::Context, path: PathBuf) {
        // Opening another photo (or the same one again) ends a pending RAW profile change; the
        // current document stays until the new one is ready.
        self.cancel_switch(true);
        if rawjob::is_dng(&path) {
            self.open_dng(ctx, path);
            return;
        }
        if x5::is_insp(&path) {
            // One of the camera's own 360° photos: a failed check is never opened as a flat JPEG.
            self.open_insp(ctx, path);
            return;
        }
        let (tx, rx) = channel();
        let c = ctx.clone();
        self.job_label = format!("Opening {}…", file_name(&path));
        if let Some(dir) = path.parent() {
            self.settings.last_dir = Some(dir.to_path_buf());
        }
        std::thread::spawn(move || {
            let _ = tx.send(load(path));
            c.request_repaint();
        });
        self.job = Some(Job::Load(rx));
    }

    fn update_browse_list(&mut self, path: &Path) {
        if !self.list.iter().any(|p| p == path) {
            self.list = list_photos(path);
        }
    }

    fn step(&mut self, ctx: &egui::Context, delta: i64) {
        let Some(doc) = &self.doc else { return };
        if self.list.is_empty() || self.busy() {
            return;
        }
        let idx = self.list.iter().position(|p| p == &doc.path).unwrap_or(0) as i64;
        let n = self.list.len() as i64;
        let next = (idx + delta).rem_euclid(n);
        if next != idx {
            let p = self.list[next as usize].clone();
            self.request(ctx, Action::Open(p));
        }
    }

    /// Turn-only edits move whole pixel columns, so the saved turn is the
    /// requested angle snapped to a whole number of columns.
    fn effective_turn(&self) -> f32 {
        let Some(doc) = &self.doc else { return self.e_yaw };
        if self.e_pitch.abs() > 1e-3 || self.e_roll.abs() > 1e-3 {
            return self.e_yaw;
        }
        let w = doc.w as f32;
        ((self.e_yaw / 360.0) * w).round() * 360.0 / w
    }

    /// Write the starting view (lossless) so viewers open where you look now.
    fn use_current_view(&mut self) {
        let Some(doc) = &self.doc else { return };
        let (lon, _) = self.view_dir_source();
        let mut ng = self.working_gpano().unwrap_or_else(|| doc.repaired());
        ng.init_heading = Some(wrap360(ng.pose_heading.unwrap_or(0.0) + lon as f64).round());
        ng.init_pitch = Some(self.pitch.round() as f64);
        // Viewers show the starting view without lens distortion, so only the field of view is stored.
        ng.init_fov = Some(self.fov.clamp(FOV_MIN, 150.0).round() as f64);
        self.meta = MetaChange::Set(ng);
    }

    /// "Add / Repair 360° metadata".
    fn add_or_repair(&mut self) {
        if let Some(doc) = &self.doc {
            self.meta = MetaChange::Set(doc.repaired());
        }
    }

    fn start_save(&mut self, ctx: &egui::Context, target: PathBuf) {
        if rawjob::is_dng(&target) || x5::is_insp(&target) {
            // Never write into a RAW file or one of the camera's own photos.
            self.after_save = None;
            self.toast(ctx, format!("{} Save the stitched panorama as a JPEG – the original file is never changed.", ic::WARNING_CIRCLE), true);
            return;
        }
        if self.switch.is_some() {
            self.after_save = None;
            self.toast(ctx, format!("{} Wait for the RAW profile change to finish, or cancel it, before saving.", ic::WARNING_CIRCLE), true);
            return;
        }
        // What is saved is what the view shows outside a comparison.
        self.profile_compare = None;
        let turn = self.effective_turn();
        let Some(doc) = &self.doc else { return };
        if doc.applied != self.retouch {
            self.after_save = None;
            self.toast(ctx, format!("{} Wait until the retouch fix is applied, then save.", ic::WARNING_CIRCLE), true);
            return;
        }
        let geometry = self.has_geometry_edit();
        let retouched = !self.retouch.is_empty();
        let pixel = geometry || self.has_grade() || retouched;
        let mut meta: Option<Option<GPano>> = match &self.meta {
            MetaChange::Keep => None,
            MetaChange::Set(g) => Some(Some(g.clone())),
            MetaChange::Remove => Some(None),
        };
        if geometry {
            let base = match &meta {
                Some(g) => g.clone(),
                None if doc.found.any() => Some(doc.repaired()),
                None => None,
            };
            if let Some(mut g) = base {
                // Keep the compass heading / starting view pointing at the same spot.
                if let Some(p) = g.pose_heading {
                    g.pose_heading = Some(wrap360(p + turn as f64));
                } else if let Some(i) = g.init_heading {
                    g.init_heading = Some(wrap360(i - turn as f64));
                }
                meta = Some(Some(g));
            }
        }
        let same_file = target == doc.path;
        let mut jpeg = doc.jpeg.clone();
        let eff = self.effective_grade();
        if let (Some(raw), Some(t)) = (&doc.raw, eff.balanced_table.filter(|_| eff.balanced_active())) {
            // Record the Balanced table and amount in EXIF Software (applied once, here).
            let software = raw.info.software_with(Some(&rawjob::balanced_label(t, eff.balanced_amount)));
            if let Some(seg) = jpeg.head.iter_mut().find(|s| s.marker == 0xE1 && s.data.starts_with(b"Exif")) {
                seg.data = raw.exif.segment(&software);
            }
        }
        let task = SaveTask {
            jpeg,
            xmp: doc.xmp.clone(),
            pano: doc.pano.clone(),
            edit: geometry.then_some([turn, self.e_pitch, self.e_roll]),
            grade: self.has_grade().then_some(self.effective_grade()),
            retouched,
            meta,
            target,
            backup: self.settings.keep_backup && same_file,
            encode: self.settings.encode_choice(),
            src_info: doc.src_info.clone(),
        };
        let (tx, rx) = channel();
        let c = ctx.clone();
        self.last_save = None;
        self.job_label = if pixel { "Saving – re-encoding the image…".into() } else { "Saving metadata (lossless)…".into() };
        std::thread::spawn(move || {
            let _ = tx.send(save(task));
            c.request_repaint();
        });
        self.job = Some(Job::Save(rx));
    }

    fn save_as(&mut self, ctx: &egui::Context) {
        let Some(doc) = &self.doc else { return };
        let stem = doc.path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        let name = match &doc.raw {
            // One of the camera's own photos: the stitched copy gets its own name.
            Some(r) if r.info.source_kind == x5::Format::Insp => format!("{stem}-stitched.jpg"),
            Some(r) => {
                let b = if self.effective_grade().balanced_active() { "-Balanced" } else { "" };
                format!("{stem}-{}{b}.jpg", r.info.profile_name)
            }
            None => format!("{stem}_360.jpg"),
        };
        let mut dlg = rfd::FileDialog::new().add_filter("JPEG image", &["jpg"]).set_file_name(name);
        if let Some(dir) = doc.path.parent() {
            dlg = dlg.set_directory(dir);
        }
        if let Some(p) = dlg.save_file() {
            self.start_save(ctx, p);
        } else {
            self.after_save = None;
        }
    }

    /// Width/height ratio the flat export will have.
    fn export_ratio(&self, free_ratio: f32) -> f32 {
        self.settings.aspect.ratio().unwrap_or(free_ratio)
    }

    fn open_export_dialog(&mut self) {
        let Some(doc) = &self.doc else { return };
        let stem = doc.path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        let dir = self
            .settings
            .export_dir
            .clone()
            .filter(|d| d.is_dir())
            .or_else(|| doc.path.parent().map(Path::to_path_buf))
            .unwrap_or_default();
        let frame = self.frame_rect(self.viewer_rect);
        let free_ratio = if frame.height() > 1.0 { frame.width() / frame.height() } else { 16.0 / 9.0 };
        // One source pixel per output pixel at the center of the view.
        let tx = (self.fov.to_radians() / 2.0).tan();
        let native_w = (doc.w as f32 * (1.0 + self.dist) * 2.0 * tx / (2.0 * std::f32::consts::PI)).round().max(256.0) as u32;
        let mut d = ExportDialog {
            panorama: false,
            name: format!("{stem}_view.jpg"),
            dir,
            w: 0,
            h: 0,
            free_ratio,
            native_w,
        };
        let ratio = self.export_ratio(free_ratio);
        let w = native_w.clamp(1080, 6000);
        d.w = w;
        d.h = ((w as f32 / ratio).round() as u32).max(16);
        fit_long_side(&mut d.w, &mut d.h, 8000);
        self.export = Some(d);
    }

    /// Render the current view at full quality and write it as a JPEG.
    fn start_flat_export(&mut self, ctx: &egui::Context, target: PathBuf, w: u32, h: u32) {
        if self.switch.is_some() {
            self.toast(ctx, format!("{} Wait for the RAW profile change to finish, or cancel it, before exporting.", ic::WARNING_CIRCLE), true);
            return;
        }
        self.profile_compare = None;
        let Some(doc) = &self.doc else { return };
        let pano = doc.pano.clone();
        let src_jpeg = doc.jpeg.clone();
        let src_info = doc.src_info.clone();
        let m = render::mul(&self.edit_matrix(), &self.view_m());
        let (fov, dist) = (self.fov, self.dist);
        let grade = self.effective_grade();
        let choice = EncodeChoice { same_as_original: false, quality: self.settings.export_quality, full_color: true };
        let (tx, rx) = channel();
        let c = ctx.clone();
        self.last_export = None;
        self.job_label = format!("Exporting {w} × {h} view…");
        std::thread::spawn(move || {
            let res = (|| -> Result<PathBuf, String> {
                let prepared = grade.prepare();
                let px = pano.render_perspective(w as usize, h as usize, fov, dist, &m, false, prepared.as_ref());
                let rgb: Vec<u8> = px.iter().flat_map(|c| [c.r(), c.g(), c.b()]).collect();
                let buf = quality::encode(&rgb, w as usize, h as usize, &choice, &src_info)?;
                let mut out = Jpeg::parse(&buf)?;
                // Keep camera, date, GPS (EXIF) and the color profile; leave out the 360° XMP.
                out.copy_exif_and_icc_from(&src_jpeg);
                write_atomic(&target, &out.to_bytes())?;
                Ok(target)
            })();
            let _ = tx.send(res);
            c.request_repaint();
        });
        self.job = Some(Job::Export(rx));
    }

    fn poll_job(&mut self, ctx: &egui::Context) {
        let Some(job) = &self.job else { return };
        match job {
            Job::Load(rx) => {
                let Ok(res) = rx.try_recv() else { return };
                self.job = None;
                match res {
                    Ok(doc) => {
                        let same = self.doc.as_ref().map(|d| d.path == doc.path).unwrap_or(false);
                        if !same {
                            self.reset_view();
                        }
                        self.velocity = Vec2::ZERO;
                        self.new_document();
                        self.update_browse_list(&doc.path);
                        self.doc = Some(doc);
                        self.doc_serial += 1;
                        self.load_error = None;
                        self.reset_edits();
                        self.clear_history();
                    }
                    Err(e) => {
                        self.load_error = Some(e.clone());
                        self.toast(ctx, format!("{} {e}", ic::WARNING_CIRCLE), true);
                    }
                }
            }
            Job::Save(rx) => {
                let Ok(res) = rx.try_recv() else { return };
                self.job = None;
                self.last_save = Some(res.clone());
                match res {
                    Ok(path) => {
                        let same = self.doc.as_ref().map(|d| d.path == path).unwrap_or(false);
                        self.toast(ctx, format!("{} Saved {}", ic::CHECK_CIRCLE, file_name(&path)), false);
                        let after = self.after_save.take();
                        if self.is_raw_doc() && is_jpeg(&path) {
                            // The stitched panorama now exists as a file: continue with it. Only
                            // a DNG can be opened again to change its profile or Balanced.
                            if let Some(src) = self.doc.as_ref().map(|d| d.path.clone()).filter(|_| self.doc.as_ref().and_then(|d| d.raw.as_ref()).map(|r| r.info.source_kind == x5::Format::Dng).unwrap_or(false)) {
                                self.developed_from = Some((path.clone(), src));
                            }
                            self.reset_edits();
                            match after {
                                Some(a) => self.perform(ctx, a),
                                None => self.start_load(ctx, path),
                            }
                        } else if same {
                            self.reset_edits();
                            match after {
                                Some(a) => self.perform(ctx, a),
                                // Reload so the view shows exactly what is in the file now.
                                None => self.start_load(ctx, path),
                            }
                        } else if let Some(a) = after {
                            self.reset_edits();
                            self.perform(ctx, a);
                        }
                    }
                    Err(e) => {
                        self.after_save = None;
                        self.toast(ctx, format!("{} {e}", ic::WARNING_CIRCLE), true);
                    }
                }
            }
            Job::Export(rx) => {
                let Ok(res) = rx.try_recv() else { return };
                self.job = None;
                self.last_export = Some(res.clone());
                match res {
                    Ok(path) => self.toast(ctx, format!("{} Exported {}", ic::CHECK_CIRCLE, file_name(&path)), false),
                    Err(e) => self.toast(ctx, format!("{} {e}", ic::WARNING_CIRCLE), true),
                }
            }
        }
    }

    fn handle_global_input(&mut self, ctx: &egui::Context) {
        let dropped: Vec<PathBuf> = ctx.input(|i| i.raw.dropped_files.iter().map(|f| f.path().to_path_buf()).collect());
        if let Some(p) = dropped.into_iter().find(|p| is_supported(p)) {
            self.request(ctx, Action::Open(p));
        }

        if ctx.input(|i| i.viewport().close_requested()) && !self.allow_close {
            if self.dirty() || matches!(self.job, Some(Job::Save(_))) {
                ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
                if !self.busy() {
                    self.confirm = Some(Action::Quit);
                }
            }
        }

        if ctx.egui_wants_keyboard_input()
            || self.confirm.is_some()
            || self.export.is_some()
            || self.sv.setup.is_some()
            || self.sv.confirm
            || self.engine_dialog.is_some()
            || self.settings_open
        {
            return;
        }
        let (cmd, keys) = ctx.input(|i| {
            (
                i.modifiers.command,
                [
                    i.key_pressed(Key::O),
                    i.key_pressed(Key::S),
                    i.key_pressed(Key::F),
                    i.key_pressed(Key::G),
                    i.key_pressed(Key::R),
                    i.key_pressed(Key::PageDown),
                    i.key_pressed(Key::PageUp),
                    i.key_pressed(Key::Z),
                    i.key_pressed(Key::Y),
                    i.key_pressed(Key::E),
                    i.key_pressed(Key::F11),
                    i.key_pressed(Key::Num1),
                    i.key_pressed(Key::Num2),
                    i.key_pressed(Key::Num3),
                    i.key_pressed(Key::Num4),
                    i.key_pressed(Key::Escape),
                    i.key_pressed(Key::Delete) || i.key_pressed(Key::Backspace),
                ],
            )
        });
        let [o, s, f, g, r, next, prev, z, y, e, f11, k1, k2, k3, k4, esc, del] = keys;
        // Delete (or Backspace) drops all pending retouch marks at once.
        if del && !cmd {
            self.rt.clear_pending_marks();
        }
        if esc && self.rt.tool != retouch_ui::Tool::Look {
            self.rt.tool = retouch_ui::Tool::Look;
            self.set_retouch_before(false);
        }
        let shift = ctx.input(|i| i.modifiers.shift);
        if f11 {
            self.toggle_fullscreen(ctx);
        }
        if cmd && o {
            self.request(ctx, Action::OpenDialog);
        } else if cmd && s && self.dirty() && self.can_write() {
            if self.is_raw_doc() {
                self.save_as(ctx);
            } else if let Some(p) = self.doc.as_ref().map(|d| d.path.clone()) {
                self.start_save(ctx, p);
            }
        } else if cmd && (y || (z && shift)) && !self.busy() {
            self.redo();
        } else if cmd && z && !self.busy() {
            // While marks wait for "Remove marked area", Ctrl+Z takes back the last brush stroke.
            if !(self.rt.tool != retouch_ui::Tool::Look && self.rt.pop_stroke()) {
                self.undo();
            }
        } else if cmd && e && self.doc.is_some() && self.can_write() {
            self.open_export_dialog();
        } else if !cmd && self.doc.is_some() {
            for (i, k) in [k1, k2, k3, k4].into_iter().enumerate() {
                if k {
                    self.apply_lens(i);
                }
            }
            if f {
                self.mode = if self.mode == Mode::Sphere { Mode::Flat } else { Mode::Sphere };
            }
            if g {
                self.settings.show_grid = !self.settings.show_grid;
            }
            if r {
                self.reset_view();
            }
        }
        if next {
            self.step(ctx, 1);
        }
        if prev {
            self.step(ctx, -1);
        }

        // Arrow keys look around, +/- zoom.
        let (dt, l, rt, up, dn, zin, zout) = ctx.input(|i| {
            (
                i.stable_dt.min(0.05),
                i.key_down(Key::ArrowLeft),
                i.key_down(Key::ArrowRight),
                i.key_down(Key::ArrowUp),
                i.key_down(Key::ArrowDown),
                i.key_down(Key::Plus) || i.key_down(Key::Equals),
                i.key_down(Key::Minus),
            )
        });
        let speed = self.fov * 0.9 * dt;
        let mut moved = false;
        if l || rt || up || dn {
            self.yaw = wrap180(self.yaw + (rt as i32 - l as i32) as f32 * speed);
            self.pitch = (self.pitch + (up as i32 - dn as i32) as f32 * speed).clamp(-89.9, 89.9);
            moved = true;
        }
        if zin || zout {
            self.zoom((1.0 + (zout as i32 - zin as i32) as f32 * dt * 1.2).max(0.01));
            moved = true;
        }
        if moved {
            self.last_interaction = ctx.input(|i| i.time);
            ctx.request_repaint();
        }
    }

    fn toggle_fullscreen(&mut self, ctx: &egui::Context) {
        self.fullscreen = !self.fullscreen;
        ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(self.fullscreen));
    }

    fn top_bar(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        ui.horizontal_centered(|ui| {
            ui.add_space(4.0);
            ui.label(RichText::new(ic::GLOBE_HEMISPHERE_WEST).size(22.0).color(ACCENT));
            ui.label(RichText::new("Pano360").size(16.0).strong().color(TEXT));
            ui.add_space(10.0);
            if theme::bar_button(ui, !self.busy(), &format!("{}  Open", ic::FOLDER_OPEN))
                .on_hover_text("Open a JPEG (Ctrl+O)")
                .clicked()
            {
                self.request(&ctx, Action::OpenDialog);
            }
            ui.add_space(6.0);
            ui.separator();
            let can_step = self.doc.is_some() && self.list.len() > 1 && !self.busy();
            if theme::icon_button(ui, can_step, ic::CARET_LEFT, "Previous image (Page Up)").clicked() {
                self.step(&ctx, -1);
            }
            if theme::icon_button(ui, can_step, ic::CARET_RIGHT, "Next image (Page Down)").clicked() {
                self.step(&ctx, 1);
            }
            if let Some(doc) = &self.doc {
                let idx = self.list.iter().position(|p| p == &doc.path);
                ui.label(RichText::new(doc.name()).size(14.0).color(TEXT));
                self.hud.file_name = true;
                if self.dirty() {
                    ui.label(RichText::new(ic::CIRCLE).size(10.0).color(WARN)).on_hover_text("Unsaved changes");
                }
                if let Some(i) = idx {
                    ui.label(RichText::new(format!("{} / {}", i + 1, self.list.len())).size(12.5).color(WEAK));
                }
            }

            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.add_space(6.0);
                let has = self.doc.is_some();
                let panel_tip = if self.settings.show_panel { "Hide the side panel" } else { "Show the side panel" };
                if theme::tool_toggle(ui, true, ic::SIDEBAR_SIMPLE, self.settings.show_panel, panel_tip).clicked() {
                    self.settings.show_panel = !self.settings.show_panel;
                }
                if theme::icon_button(ui, true, ic::GEAR_SIX, "Settings (RAW processing)").clicked() {
                    self.settings_open = true;
                }
                ui.add_space(4.0);
                if theme::bar_button(ui, has && !self.busy(), &format!("{}  Export", ic::EXPORT))
                    .on_hover_text("Export the current view as a flat photo, or the 360° image as a copy (Ctrl+E)")
                    .clicked()
                {
                    self.open_export_dialog();
                }
                ui.add_space(6.0);
                ui.separator();
                if theme::icon_button(ui, has, ic::ARROW_COUNTER_CLOCKWISE, "Reset view (R)").clicked() {
                    self.reset_view();
                }
                let tip = if self.settings.show_grid { "Hide horizon guides (G)" } else { "Show horizon guides (G)" };
                if theme::tool_toggle(ui, has, ic::GRID_FOUR, self.settings.show_grid, tip).clicked() {
                    self.settings.show_grid = !self.settings.show_grid;
                }
                ui.add_space(6.0);
                // Segmented control: 360 / flat.
                egui::Frame::new().fill(theme::FIELD).corner_radius(9).inner_margin(Margin::same(3)).show(ui, |ui| {
                    ui.spacing_mut().item_spacing.x = 2.0;
                    // Parent layout is right-to-left, so list the buttons in reverse.
                    {
                        for (mode, icon, label, tip) in [
                            (Mode::Flat, ic::IMAGE_SQUARE, "Flat", "Whole panorama as a flat image (F)"),
                            (Mode::Sphere, ic::GLOBE, "360°", "Look around in 360° (F)"),
                        ] {
                            let on = self.mode == mode;
                            let btn = egui::Button::new(
                                RichText::new(format!("{icon} {label}")).color(if on { Color32::WHITE } else { WEAK }),
                            )
                            .fill(if on { ACCENT } else { Color32::TRANSPARENT })
                            .corner_radius(7)
                            .min_size(Vec2::new(74.0, theme::TOOL_H - 6.0));
                            if ui.add_enabled(has, btn).on_hover_text(tip).clicked() {
                                self.mode = mode;
                            }
                        }
                    }
                });
            });
        });
    }

    fn status_bar(&mut self, ui: &mut Ui) {
        ui.horizontal_centered(|ui| {
            ui.add_space(6.0);
            let hint = |ui: &mut Ui, icon: &str, text: &str| {
                ui.label(RichText::new(icon).size(14.0).color(WEAK));
                ui.label(RichText::new(text).size(12.0).color(WEAK));
                ui.add_space(8.0);
            };
            if self.doc.is_some() {
                match self.mode {
                    Mode::Sphere if self.retouch_painting() => {
                        let t = match self.rt.tool {
                            retouch_ui::Tool::Clone => "Alt+click: copy from · paint to clone",
                            retouch_ui::Tool::Erase => "Erase from the selection",
                            _ => "Paint over what should go",
                        };
                        hint(ui, ic::PAINT_BRUSH, t);
                        hint(ui, ic::HAND_GRABBING, "Space+drag or right-drag moves the view · Esc ends the brush");
                    }
                    Mode::Sphere => {
                        hint(ui, ic::HAND_GRABBING, "Drag to look around");
                        hint(ui, ic::MOUSE_SCROLL, "Scroll to zoom – keep zooming out for fisheye");
                    }
                    Mode::Flat => hint(ui, ic::CURSOR_CLICK, "Click to aim the 360° view, double-click to look there"),
                }
                hint(ui, ic::KEYBOARD, "1–4 lens · F flat · G guides · PgUp/PgDn browse");
            } else {
                hint(ui, ic::INFO, "Open or drop a 360° JPEG or an Insta360 ONE X2 / X5 DNG to start");
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.add_space(8.0);
                if self.doc.is_some() {
                    let lens = if self.dist > 0.005 { format!("    {} {:.2}", ic::APERTURE, self.dist) } else { String::new() };
                    let t = format!(
                        "{} {:.0}°    {} {:+.0}°    {} {:.0}°{lens}",
                        ic::COMPASS,
                        wrap360(self.yaw as f64),
                        ic::ARROWS_DOWN_UP,
                        self.pitch,
                        ic::MAGNIFYING_GLASS,
                        self.fov
                    );
                    ui.label(RichText::new(t).size(12.0).color(WEAK)).on_hover_text("View heading · tilt · field of view · lens distortion");
                    self.hud.view_readout = true;
                }
            });
        });
    }

    fn side_panel(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        let Some(doc) = &self.doc else {
            egui::Frame::new().inner_margin(Margin::same(14)).show(ui, |ui| {
                theme::card(ui, ic::INFO, "How it works", |_| {}, |ui| {
                    theme::hint(ui, "1. Open a 360° JPEG or drag it into this window.");
                    theme::hint(ui, "2. Add or repair the 360° tags so viewers recognize it.");
                    theme::hint(ui, "3. Set the starting view, or turn and level the image.");
                    theme::hint(ui, "4. Save. Your other metadata (tags, ratings, GPS) is kept.");
                });
            });
            return;
        };

        let name = doc.name();
        let (w, h) = (doc.w, doc.h);
        let file_size = doc.file_size;
        let status = doc.status();
        let problems = gpano::problems(&doc.found, w, h);
        let found_any = doc.found.any();
        let repaired = doc.repaired();
        let full_sphere = repaired.is_full_sphere();
        let full_horizontal = repaired.is_full_horizontal();
        let busy = self.busy();

        egui::Panel::bottom("save_bar")
            .frame(
                egui::Frame::new()
                    .fill(theme::PANEL)
                    .stroke(Stroke::new(1.0, BORDER))
                    .inner_margin(Margin { left: 14, right: 14, top: 10, bottom: 12 }),
            )
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                self.hud.save_section = true;
                let dirty = self.dirty();
                let pixel = self.has_pixel_edit();
                let mut changes = Vec::new();
                match &self.meta {
                    MetaChange::Set(_) => changes.push("360° tags"),
                    MetaChange::Remove => changes.push("remove 360° tags"),
                    MetaChange::Keep => {}
                }
                if self.e_yaw.abs() > 1e-3 {
                    changes.push("turn");
                }
                if self.e_pitch.abs() > 1e-3 || self.e_roll.abs() > 1e-3 {
                    changes.push("level");
                }
                let eff = self.effective_grade();
                if eff.balanced_active() {
                    changes.push("Balanced");
                }
                if !eff.without_balanced().is_identity() {
                    changes.push("color");
                }
                if !self.retouch.is_empty() {
                    changes.push("retouch");
                }
                let can_write = self.can_write();

                // Which of the two save modes applies.
                let raw = self.is_raw_doc();
                // One of the camera's own 360° photos (INSP) has no RAW development behind it.
                let photo = self.doc.as_ref().and_then(|d| d.raw.as_ref()).map(|r| r.info.source_kind == x5::Format::Insp).unwrap_or(false);
                ui.horizontal(|ui| {
                    if raw {
                        theme::badge(ui, ic::APERTURE, if photo { "Stitched photo" } else { "Developed from RAW" }, ACCENT);
                    } else if !dirty {
                        theme::hint(ui, &format!("{} No changes", ic::CHECK));
                    } else if pixel {
                        theme::badge(ui, ic::IMAGE, "Re-encodes image", WARN);
                    } else {
                        theme::badge(ui, ic::SPARKLE, "Lossless", OK);
                    }
                    let (can_undo, can_redo) = (self.can_undo(), self.can_redo());
                    if dirty || can_undo || can_redo {
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            ui.spacing_mut().item_spacing.x = 2.0;
                            let small = |icon: &str| egui::Button::new(RichText::new(icon).size(15.0)).frame_when_inactive(false).min_size(Vec2::new(24.0, 22.0));
                            if ui.add_enabled(!busy && can_redo, small(ic::ARROW_U_UP_RIGHT)).on_hover_text("Redo (Ctrl+Y)").clicked() {
                                self.redo();
                            }
                            if ui.add_enabled(!busy && can_undo, small(ic::ARROW_U_UP_LEFT)).on_hover_text("Undo (Ctrl+Z)").clicked() {
                                self.undo();
                            }
                            if dirty {
                                let all = egui::Button::new(RichText::new("Discard all").size(12.5)).frame(false);
                                if ui.add_enabled(!busy, all).on_hover_text("Drop every unsaved change (Ctrl+Z brings them back)").clicked() {
                                    self.reset_edits();
                                }
                            }
                        });
                    }
                });
                if raw {
                    if !changes.is_empty() {
                        let t = format!("{} {}", ic::PENCIL_SIMPLE, capitalize(&changes.join(", ")));
                        ui.label(RichText::new(t).size(12.5).color(TEXT));
                    }
                    let original = if photo { "photo" } else { "DNG" };
                    theme::hint(ui, &format!("New panorama, not saved yet. Saving writes a new JPEG next to the {original}; the {original} is never changed."));
                    if pixel {
                        self.quality_controls(ui);
                    }
                } else if dirty {
                    let t = format!("{} {}", ic::PENCIL_SIMPLE, capitalize(&changes.join(", ")));
                    ui.label(RichText::new(t).size(12.5).color(TEXT));
                    if pixel {
                        theme::hint(ui, "The image data is encoded again. EXIF, XMP, ICC profile and all other metadata are kept.");
                        self.quality_controls(ui);
                    } else {
                        theme::hint(ui, "Only metadata is written. The image data is copied byte for byte.");
                    }
                }
                let full = ui.available_width();
                if self.is_raw_doc() {
                    let label = format!("{}  Save as JPEG…", ic::FLOPPY_DISK);
                    if self.switch.is_some() {
                        theme::hint(ui, "Saving is available again when the RAW profile change finishes or is canceled.");
                    }
                    if theme::primary(ui, can_write, label, full)
                        .on_hover_text("Write the stitched panorama (with your edits) as a new JPEG next to the original file (Ctrl+S)")
                        .clicked()
                    {
                        self.save_as(&ctx);
                    }
                    return;
                }
                let (label, tip) = if !dirty {
                    (format!("{}  Save", ic::FLOPPY_DISK), "Nothing to save yet")
                } else if pixel {
                    (format!("{}  Save – re-encode image", ic::FLOPPY_DISK), "Write the changed image (turned, leveled, graded or retouched) into this file (Ctrl+S)")
                } else {
                    (format!("{}  Save – metadata only", ic::FLOPPY_DISK), "Write only the tags into this file, image untouched (Ctrl+S)")
                };
                if theme::primary(ui, dirty && can_write, label, full).on_hover_text(tip).clicked() {
                    if let Some(p) = self.doc.as_ref().map(|d| d.path.clone()) {
                        self.start_save(&ctx, p);
                    }
                }
                ui.horizontal(|ui| {
                    let copy = egui::Button::new(RichText::new(format!("{} Save as copy…", ic::COPY)).size(13.0));
                    if ui.add_enabled(dirty && !busy, copy).clicked() {
                        self.save_as(&ctx);
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.checkbox(&mut self.settings.keep_backup, RichText::new("Keep .bak backup").size(12.5))
                            .on_hover_text("Before the first overwrite, copy the original to name.jpg.bak next to it.");
                    });
                });
            });

        let mut panel = egui::ScrollArea::vertical().auto_shrink([false, false]);
        if self.auto.is_some() {
            // Screenshots and self-tests start at the top, whatever the last session scrolled to.
            panel = panel.vertical_scroll_offset(0.0);
        }
        panel.show(ui, |ui| {
            egui::Frame::new().inner_margin(Margin { left: 12, right: 12, top: 12, bottom: 8 }).show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 8.0;

                let title: String = if name.chars().count() > 30 {
                    format!("{}…", name.chars().take(29).collect::<String>())
                } else {
                    name.clone()
                };
                let mut open = self.settings.folds.file;
                theme::fold_card(ui, &mut open, ic::FILE_IMAGE, &title, |_| {}, |ui| {
                    let ratio_ok = w.abs_diff(2 * h) <= 2;
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 5.0;
                        theme::hint(ui, &format!("{w} × {h} px"));
                        theme::hint(ui, "·");
                        theme::hint(ui, &format!("{:.1} MB", file_size as f64 / 1_048_576.0));
                        theme::hint(ui, "·");
                        if ratio_ok {
                            ui.label(RichText::new(format!("{} 2:1", ic::CHECK)).size(12.5).color(OK))
                                .on_hover_text("Correct shape for a full 360 × 180° panorama");
                        } else {
                            let t = format!("{} {:.2}:1", ic::WARNING, w as f32 / h as f32);
                            ui.label(RichText::new(t).size(12.5).color(WARN))
                                .on_hover_text("Not 2:1 – treated as a partial panorama (top and bottom missing).");
                        }
                    });
                    let eff = self.effective_grade();
                    let bal = eff.balanced_table.filter(|_| eff.balanced_active()).map(|t| rawjob::balanced_label(t, eff.balanced_amount));
                    if let Some(raw) = self.doc.as_ref().and_then(|d| d.raw.as_ref()) {
                        App::raw_info(ui, raw, bal);
                    } else if let Some((jpg, dng)) = &self.developed_from {
                        if self.doc.as_ref().map(|d| &d.path == jpg).unwrap_or(false) {
                            theme::hint(ui, &format!("{} Developed from {}. To change the RAW profile or Balanced, open the DNG again.", ic::APERTURE, file_name(dng)));
                        }
                    }
                });
                self.settings.folds.file = open;
                if self.is_raw_doc() {
                    self.raw_card(ui);
                }

                self.view_card(ui);
                self.metadata_card(ui, status, &problems, found_any);
                self.start_view_card(ui);
                self.recenter_card(ui, full_sphere, full_horizontal);
                self.retouch_card(ui);
                self.color_card(ui);
                self.streetview_card(ui);
            });
        });
    }

    /// Viewing direction, lens (field of view + distortion), frame and export.
    fn view_card(&mut self, ui: &mut Ui) {
        self.hud.view_card = true;
        let now = ui.ctx().input(|i| i.time);
        let mut open = self.settings.folds.view;
        let mut reset = false;
        let mut export = false;
        let busy = self.busy();
        theme::fold_card(
            ui,
            &mut open,
            ic::CAMERA,
            "View",
            |ui| {
                if theme::icon_button(ui, true, ic::ARROW_COUNTER_CLOCKWISE, "Reset direction, lens and rotation (R)").clicked() {
                    reset = true;
                }
            },
            |ui| {
                let before = (self.yaw, self.pitch, self.view_roll, self.fov, self.dist);
                theme::hint(ui, "Viewing direction");
                egui::Grid::new("view_dir").num_columns(4).spacing([6.0, 6.0]).show(ui, |ui| {
                    let val = |ui: &mut Ui, icon: &str, tip: &str, v: &mut f32, range: std::ops::RangeInclusive<f32>| {
                        let name = tip.split(' ').next().unwrap_or("");
                        ui.label(RichText::new(format!("{icon} {name}")).size(13.0).color(WEAK)).on_hover_text(tip);
                        let (lo, hi) = (*range.start() as f64, *range.end() as f64);
                        let r = ui
                            .add(
                                egui::DragValue::new(v)
                                    .range(range)
                                    .speed(0.2)
                                    .fixed_decimals(1)
                                    .suffix("°"),
                            )
                            .on_hover_text(format!("{tip} – drag or type a value"));
                        clip::number_menu(&r, v, lo..=hi, 1);
                    };
                    val(ui, ic::ARROWS_LEFT_RIGHT, "Pan – heading", &mut self.yaw, -180.0..=180.0);
                    val(ui, ic::ARROW_ARC_RIGHT, "Rotate – turns the picture around the viewing axis (view only, not saved into the image)", &mut self.view_roll, -180.0..=180.0);
                    ui.end_row();
                    val(ui, ic::ARROWS_DOWN_UP, "Tilt", &mut self.pitch, -89.9..=89.9);
                    ui.end_row();
                });

                ui.add_space(2.0);
                ui.separator();
                theme::hint(ui, "Lens");
                let active = self.active_lens();
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    let w = ((ui.available_width() - 18.0) / 4.0).floor();
                    for (i, l) in LENSES.iter().enumerate() {
                        let on = active == Some(i);
                        let text = RichText::new(format!("{}\n{}", l.icon, l.name)).size(12.0).color(if on { Color32::WHITE } else { TEXT });
                        let btn = egui::Button::new(text)
                            .fill(if on { ACCENT } else { Color32::from_rgb(44, 49, 59) })
                            .corner_radius(8)
                            .min_size(Vec2::new(w, 44.0));
                        if ui.add(btn).on_hover_text(l.tip).clicked() {
                            self.apply_lens(i);
                        }
                    }
                });
                let slider = |ui: &mut Ui, icon: &str, label: &str, tip: &str, v: &mut f32, range: std::ops::RangeInclusive<f32>, deg: bool| {
                    ui.horizontal(|ui| {
                        ui.allocate_ui_with_layout(Vec2::new(112.0, 20.0), Layout::left_to_right(Align::Center), |ui| {
                            ui.set_min_width(112.0);
                            ui.label(RichText::new(format!("{icon} {label}")).size(13.0).color(WEAK)).on_hover_text(tip);
                        });
                        ui.spacing_mut().slider_width = (ui.available_width() - 70.0).max(60.0);
                        let (lo, hi) = (*range.start() as f64, *range.end() as f64);
                        let s = egui::Slider::new(v, range);
                        let s = if deg { s.fixed_decimals(0).suffix("°") } else { s.fixed_decimals(2) };
                        let r = ui.add(s).on_hover_text(tip);
                        clip::number_menu(&r, v, lo..=hi, if deg { 0 } else { 2 });
                    });
                };
                slider(ui, ic::MAGNIFYING_GLASS, "Field of view", "How much of the scene fits across the view (scroll to zoom)", &mut self.fov, FOV_MIN..=FOV_MAX, true);
                slider(
                    ui,
                    ic::APERTURE,
                    "Distortion",
                    "0 = straight lines (dewarp) · 1 = stereographic / tiny planet · above 1 = crystal ball. Zooming out past 120° adds it.",
                    &mut self.dist,
                    0.0..=DIST_MAX,
                    false,
                );
                self.lens_guide(ui);

                ui.add_space(2.0);
                ui.separator();
                ui.horizontal(|ui| {
                    theme::hint(ui, "Frame");
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        self.aspect_menu(ui, false);
                    });
                });
                let full = ui.available_width();
                if theme::secondary(ui, !busy, format!("{}  Export this view…", ic::EXPORT), full)
                    .on_hover_text("Render what you see as a flat photo (Ctrl+E)")
                    .clicked()
                {
                    export = true;
                }

                if before != (self.yaw, self.pitch, self.view_roll, self.fov, self.dist) {
                    self.mode = Mode::Sphere;
                    self.velocity = Vec2::ZERO;
                    self.last_interaction = now;
                }
            },
        );
        self.settings.folds.view = open;
        if reset {
            self.reset_view();
        }
        if export {
            self.open_export_dialog();
        }
    }

    /// Drop-down with the frame shapes (Free, 1:1, 9:16 …). `in_toolbar`: borderless and opening
    /// upwards (viewer toolbar); otherwise a field-like button opening downwards (panel, dialog).
    fn aspect_menu(&mut self, ui: &mut Ui, in_toolbar: bool) {
        let current = self.settings.aspect;
        let label = format!("{}  {}  {}", ic::CROP, current.label(), ic::CARET_DOWN);
        let tip = "Frame of the view and of exported photos";
        let resp = if in_toolbar {
            theme::tool_text(ui, true, &label, tip)
        } else {
            let btn = egui::Button::new(RichText::new(&label).size(13.0).color(TEXT))
                .corner_radius(7)
                .min_size(Vec2::new(96.0, theme::TOOL_H));
            ui.add(btn).on_hover_text(tip)
        };
        let align = if in_toolbar { egui::RectAlign::TOP_END } else { egui::RectAlign::BOTTOM_END };
        egui::Popup::menu(&resp).align(align).gap(4.0).show(|ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            for a in Aspect::ALL {
                let on = a == self.settings.aspect;
                // One full-width row per entry: check mark, name, frame shape.
                let (row, r) = ui.allocate_exact_size(Vec2::new(150.0, 28.0), Sense::click());
                if r.hovered() {
                    ui.painter().rect_filled(row, CornerRadius::same(6), Color32::from_rgb(56, 63, 76));
                }
                let p = ui.painter();
                if on {
                    p.text(row.left_center() + Vec2::new(14.0, 0.0), Align2::CENTER_CENTER, ic::CHECK, FontId::proportional(13.0), ACCENT);
                }
                p.text(row.left_center() + Vec2::new(30.0, 0.0), Align2::LEFT_CENTER, a.label(), FontId::proportional(13.0), if on { ACCENT } else { TEXT });
                let mut icon_ui = ui.new_child(
                    egui::UiBuilder::new()
                        .max_rect(Rect::from_center_size(row.right_center() - Vec2::new(18.0, 0.0), Vec2::new(18.0, 14.0))),
                );
                a.paint_icon(&mut icon_ui, if on { ACCENT } else { WEAK });
                if r.clicked() {
                    self.settings.aspect = a;
                    self.mode = Mode::Sphere;
                    ui.close();
                }
            }
        });
    }

    /// Compass heading of the image center: the 360° tags first, then the camera's EXIF direction.
    fn sv_heading(&self) -> Option<f64> {
        let doc = self.doc.as_ref()?;
        doc.found.pose_heading.or(doc.photo.direction)
    }

    /// What Street View publishing needs, in plain words. `Block` items stop publishing.
    fn sv_checks(&self) -> Vec<(Check, String, String)> {
        let Some(doc) = &self.doc else { return Vec::new() };
        let mut c = Vec::new();
        if doc.status() == Status::Ok {
            c.push((Check::Ok, "360° tags present".to_string(), String::new()));
        } else {
            c.push((Check::Block, "360° tags missing or incomplete".into(), "Add or repair them under 360° metadata, then save.".into()));
        }
        if !doc.repaired().is_full_sphere() {
            c.push((Check::Warn, "Not a full 360 × 180° panorama".into(), "Google may reject partial panoramas.".into()));
        }
        match doc.photo.gps {
            Some((lat, lng)) => c.push((Check::Ok, format!("Location {lat:.5}, {lng:.5}"), "From the photo's GPS data.".into())),
            None => c.push((
                Check::Block,
                "No GPS position in the photo".into(),
                "Add a location with your photo manager's geotagging tool, then reopen the photo.".into(),
            )),
        }
        match self.sv_heading() {
            Some(h) => c.push((Check::Ok, format!("Compass heading {:.0}°", h.rem_euclid(360.0)), String::new())),
            None => c.push((
                Check::Warn,
                "No compass heading".into(),
                "Google may turn the photo the wrong way. Set \"Compass heading\" under 360° metadata → All tags.".into(),
            )),
        }
        match &doc.photo.taken {
            Some(t) => c.push((Check::Ok, format!("Taken {}", t.replace('T', " ")), String::new())),
            None => c.push((Check::Warn, "No capture date".into(), "Google will use the upload date.".into())),
        }
        let mp = doc.w as f64 * doc.h as f64 / 1e6;
        if mp < sv::MIN_MEGAPIXELS {
            c.push((Check::Warn, format!("Only {mp:.1} megapixels"), format!("Google asks for at least {} MP for 360° photos.", sv::MIN_MEGAPIXELS)));
        }
        if self.dirty() {
            c.push((Check::Block, "Unsaved changes".into(), "The file on disk is uploaded – save first.".into()));
        }
        let path = doc.path.display().to_string();
        if let Some(m) = &doc.sv_mark {
            let when = m.published_at.get(..10).map(|d| format!(" on {d}")).unwrap_or_default();
            c.push((
                Check::Warn,
                "Already on Street View".into(),
                format!("Published{when} (ID {}). Publishing again creates a second copy.", m.photo_id),
            ));
        } else if let Some(p) = self.sv.history.iter().rev().find(|p| p.file == path && p.size == doc.file_size) {
            c.push((Check::Warn, "Already on Street View".into(), format!("This file was uploaded before (ID {}).", p.photo_id)));
        }
        c
    }

    fn sv_busy(&self) -> bool {
        self.sv.rx.is_some()
    }

    fn sv_poll(&mut self, ctx: &egui::Context) {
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

    fn sv_start_sign_in(&mut self, ctx: &egui::Context) {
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

    fn sv_start_publish(&mut self, ctx: &egui::Context) {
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

    fn streetview_card(&mut self, ui: &mut Ui) {
        self.hud.streetview_card = true;
        let ctx = ui.ctx().clone();
        let checks = self.sv_checks();
        let blocked = checks.iter().any(|c| c.0 == Check::Block);
        let signed_in = self.sv.account.signed_in();
        let ready = !blocked && signed_in;
        let gps = self.doc.as_ref().and_then(|d| d.photo.gps);
        let mut open = self.settings.folds.streetview;
        theme::fold_card(
            ui,
            &mut open,
            ic::MAP_TRIFOLD,
            "Street View",
            |ui| {
                if blocked {
                    theme::badge(ui, ic::X_CIRCLE, "Not ready", WEAK);
                } else if ready {
                    theme::badge(ui, ic::CHECK_CIRCLE, "Ready", OK);
                } else {
                    theme::badge(ui, ic::USER_CIRCLE, "Sign in", ACCENT);
                }
            },
            |ui| {
                theme::hint(ui, "Publish this panorama on Google Maps. It becomes public under your Google account.");
                ui.add_space(2.0);
                ui.spacing_mut().item_spacing.y = 3.0;
                for (state, title, detail) in &checks {
                    let (icon, color) = match state {
                        Check::Ok => (ic::CHECK_CIRCLE, OK),
                        Check::Warn => (ic::WARNING_CIRCLE, WARN),
                        Check::Block => (ic::X_CIRCLE, BAD),
                    };
                    ui.horizontal(|ui| {
                        ui.set_min_height(22.0);
                        ui.spacing_mut().item_spacing.x = 6.0;
                        let r = ui.label(RichText::new(format!("{icon} {title}")).size(12.5).color(if *state == Check::Ok { TEXT } else { color }));
                        if !detail.is_empty() {
                            r.on_hover_text(detail);
                        }
                        if title.starts_with("Location") {
                            if let Some((lat, lng)) = gps {
                                let b = egui::Button::new(RichText::new(ic::ARROW_SQUARE_OUT).size(14.0).color(ACCENT)).frame_when_inactive(false).min_size(Vec2::new(22.0, 22.0));
                                if ui.add(b).on_hover_text("Show this place in Google Maps").clicked() {
                                    let _ = open::that(format!("https://www.google.com/maps/search/?api=1&query={lat:.6},{lng:.6}"));
                                }
                            }
                        }
                    });
                    if *state != Check::Ok && !detail.is_empty() {
                        ui.horizontal(|ui| {
                            ui.add_space(20.0);
                            ui.add(egui::Label::new(RichText::new(detail).size(12.0).color(WEAK)).wrap());
                        });
                    }
                }
                ui.spacing_mut().item_spacing.y = 8.0;
                ui.add_space(2.0);
                ui.separator();

                // Account row.
                ui.horizontal(|ui| {
                    if signed_in {
                        ui.label(RichText::new(format!("{} Google account connected", ic::GOOGLE_LOGO)).size(12.5).color(OK));
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            let b = egui::Button::new(RichText::new(format!("{} Sign out", ic::SIGN_OUT)).size(12.5)).frame(false);
                            if ui.add_enabled(!self.sv_busy(), b).on_hover_text("Forget the sign-in on this PC and revoke it at Google").clicked() {
                                self.sv.account = sv::sign_out(&self.sv.account);
                            }
                        });
                    } else {
                        ui.label(RichText::new(format!("{} Not connected", ic::GOOGLE_LOGO)).size(12.5).color(WEAK));
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if self.sv.account.has_client() {
                                let b = egui::Button::new(RichText::new(format!("{} Setup", ic::KEY)).size(12.5)).frame(false);
                                if ui.add_enabled(!self.sv_busy(), b).on_hover_text("Change the Google Cloud client").clicked() {
                                    self.sv_open_setup();
                                }
                            }
                        });
                    }
                });
                let full = ui.available_width();
                if self.sv_busy() {
                    ui.horizontal(|ui| {
                        ui.add(egui::Spinner::new().size(16.0).color(ACCENT));
                        ui.label(RichText::new(&self.sv.progress).size(12.5).color(TEXT));
                    });
                    if self.sv.signing_in && theme::secondary(ui, true, "Cancel sign-in", full).clicked() {
                        self.sv.cancel.store(true, Ordering::SeqCst);
                    }
                } else if !signed_in {
                    if theme::secondary(ui, self.auto.is_none(), format!("{}  Connect Google account…", ic::SIGN_IN), full)
                        .on_hover_text("Sign in through your browser (one-time setup with your own Google Cloud project)")
                        .clicked()
                    {
                        if self.sv.account.has_client() {
                            self.sv_start_sign_in(&ctx);
                        } else {
                            self.sv_open_setup();
                        }
                    }
                } else {
                    let tip = if blocked { "Fix the red items above first" } else { "Upload the saved file with its location" };
                    if theme::primary(ui, ready, format!("{}  Publish to Street View…", ic::CLOUD_ARROW_UP), full).on_hover_text(tip).clicked() {
                        self.sv.confirm = true;
                    }
                }
                if let Some(e) = &self.sv.error {
                    ui.add(egui::Label::new(RichText::new(format!("{} {e}", ic::WARNING_CIRCLE)).size(12.5).color(BAD)).wrap());
                }
                let mark = self.doc.as_ref().and_then(|d| d.sv_mark.clone());
                let fresh = self.sv.result.clone();
                if fresh.is_some() || mark.is_some() {
                    let (id, link) = match (&mark, &fresh) {
                        (Some(m), _) => (m.photo_id.clone(), m.share_link.clone()),
                        (None, Some(p)) => (p.photo_id.clone(), p.share_link.clone()),
                        _ => unreachable!(),
                    };
                    ui.horizontal_wrapped(|ui| {
                        let title = if fresh.is_some() { "Published" } else { "On Street View" };
                        ui.label(RichText::new(format!("{} {title}", ic::CHECK_CIRCLE)).size(12.5).color(OK));
                        if !link.is_empty() && ui.link(RichText::new("Open in Google Maps").size(12.5)).clicked() {
                            let _ = open::that(&link);
                        }
                    });
                    if !id.is_empty() {
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 6.0;
                            let short = if id.chars().count() > 26 { format!("{}…", id.chars().take(26).collect::<String>()) } else { id.clone() };
                            ui.label(RichText::new(format!("ID {short}")).size(12.0).color(WEAK).monospace()).on_hover_text(&id);
                            let b = egui::Button::new(RichText::new(ic::COPY).size(13.0).color(ACCENT)).frame_when_inactive(false).min_size(Vec2::new(22.0, 22.0));
                            if ui.add(b).on_hover_text("Copy the Street View photo ID").clicked() {
                                ui.ctx().copy_text(id.clone());
                            }
                        });
                        if mark.is_some() {
                            theme::hint(ui, "The ID is stored in the photo's metadata, so Pano360 recognizes it even after renaming or moving.");
                        }
                    }
                    if fresh.is_some() {
                        theme::hint(ui, "Google reviews new photos; it can take a while until they show on the map.");
                    }
                }
            },
        );
        self.settings.folds.streetview = open;
    }

    fn sv_open_setup(&mut self) {
        self.sv.setup = Some(SvSetup {
            client_id: self.sv.account.client_id.clone(),
            client_secret: self.sv.account.client_secret.clone(),
            error: None,
        });
    }

    /// One-time setup: the person's own Google Cloud project and OAuth client.
    fn sv_setup_dialog(&mut self, ctx: &egui::Context) {
        let Some(mut d) = self.sv.setup.take() else { return };
        let mut close = false;
        let mut go = false;
        let frame = egui::Frame::new().fill(theme::CARD).corner_radius(12).stroke(Stroke::new(1.0, BORDER)).inner_margin(Margin::same(20));
        egui::Modal::new(egui::Id::unique("pano360-sv-setup")).frame(frame).show(ctx, |ui| {
            ui.set_width(470.0);
            ui.horizontal(|ui| {
                ui.label(RichText::new(ic::GOOGLE_LOGO).size(22.0).color(ACCENT));
                ui.label(RichText::new("Connect your Google account").size(17.0).strong().color(TEXT));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if theme::icon_button(ui, true, ic::X, "Close (Esc)").clicked() {
                        close = true;
                    }
                });
            });
            theme::hint(ui, "Pano360 publishes through your own free Google Cloud project. One-time setup, about 5 minutes:");
            ui.add_space(4.0);
            let step = |ui: &mut Ui, n: u8, text: &str, url: &str| {
                ui.horizontal(|ui| {
                    // Step number in a small accent circle, text left-aligned and wrapping.
                    let (r, _) = ui.allocate_exact_size(Vec2::new(22.0, 22.0), Sense::hover());
                    ui.painter().circle_filled(r.center(), 10.0, ACCENT.gamma_multiply(0.2));
                    ui.painter().text(r.center(), Align2::CENTER_CENTER, n.to_string(), FontId::proportional(12.0), ACCENT);
                    let w = ui.available_width() - 80.0;
                    ui.allocate_ui_with_layout(Vec2::new(w, 0.0), Layout::left_to_right(Align::Center), |ui| {
                        ui.set_width(w);
                        ui.add(egui::Label::new(RichText::new(text).size(12.5).color(TEXT)).wrap());
                    });
                    if theme::bar_button(ui, true, &format!("Open {}", ic::ARROW_SQUARE_OUT)).on_hover_text(url).clicked() {
                        let _ = open::that(url);
                    }
                });
            };
            step(ui, 1, "Create a project (any name) in the Google Cloud console.", sv::CONSOLE_NEW_PROJECT);
            step(ui, 2, "Turn on the \"Street View Publish API\" for that project.", sv::CONSOLE_ENABLE_API);
            step(
                ui,
                3,
                "Set up the consent screen: choose External, enter an app name and your email, then add your own Google account under Test users.",
                sv::CONSOLE_CONSENT,
            );
            step(ui, 4, "Create an OAuth client ID of type \"Desktop app\" and download its JSON file.", sv::CONSOLE_NEW_CLIENT);
            ui.add_space(4.0);
            ui.separator();
            ui.horizontal(|ui| {
                let (r, _) = ui.allocate_exact_size(Vec2::new(22.0, 22.0), Sense::hover());
                ui.painter().circle_filled(r.center(), 10.0, ACCENT.gamma_multiply(0.2));
                ui.painter().text(r.center(), Align2::CENTER_CENTER, "5", FontId::proportional(12.0), ACCENT);
                ui.label(RichText::new("Load that JSON file, or paste the two values:").size(12.5).color(TEXT));
            });
            if theme::secondary(ui, true, format!("{}  Load client JSON…", ic::FILE_ARROW_UP), ui.available_width()).clicked() {
                if let Some(p) = rfd::FileDialog::new().add_filter("Google client JSON", &["json"]).pick_file() {
                    match std::fs::read_to_string(&p).map_err(|e| e.to_string()).and_then(|t| sv::parse_client_json(&t)) {
                        Ok((id, secret)) => {
                            d.client_id = id;
                            d.client_secret = secret;
                            d.error = None;
                        }
                        Err(e) => d.error = Some(e),
                    }
                }
            }
            egui::Grid::new("sv_client").num_columns(2).spacing([10.0, 6.0]).show(ui, |ui| {
                ui.label(RichText::new("Client ID").size(12.5).color(WEAK));
                let r = ui.add(egui::TextEdit::singleline(&mut d.client_id).hint_text("….apps.googleusercontent.com").desired_width(340.0));
                clip::text_menu(&r, &mut d.client_id, false);
                ui.end_row();
                ui.label(RichText::new("Client secret").size(12.5).color(WEAK));
                let r = ui.add(egui::TextEdit::singleline(&mut d.client_secret).password(true).desired_width(340.0));
                clip::text_menu(&r, &mut d.client_secret, true);
                ui.end_row();
            });
            theme::hint(ui, &format!("{} Stored only on this PC, in {}.", ic::LOCK_SIMPLE, sv::data_dir().display()));
            if let Some(e) = &d.error {
                ui.label(RichText::new(format!("{} {e}", ic::WARNING_CIRCLE)).size(12.5).color(BAD));
            }
            ui.add_space(8.0);
            let ok = d.client_id.trim().ends_with(".apps.googleusercontent.com");
            ui.horizontal(|ui| {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if theme::primary(ui, ok, format!("{}  Save & sign in", ic::SIGN_IN), 150.0)
                        .on_disabled_hover_text("The Client ID ends with .apps.googleusercontent.com")
                        .clicked()
                    {
                        go = true;
                    }
                    if ui.add(egui::Button::new("Cancel").frame(false).min_size(Vec2::new(80.0, 34.0))).clicked() {
                        close = true;
                    }
                });
            });
            if ui.input(|i| i.key_pressed(Key::Escape)) {
                close = true;
            }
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
        } else if !close {
            self.sv.setup = Some(d);
        }
    }

    /// Publishing makes the photo public, so it is confirmed first.
    fn sv_confirm_dialog(&mut self, ctx: &egui::Context) {
        if !self.sv.confirm {
            return;
        }
        let Some(doc) = &self.doc else {
            self.sv.confirm = false;
            return;
        };
        let name = doc.name();
        let (lat, lng) = doc.photo.gps.unwrap_or_default();
        let size = doc.file_size as f64 / 1_048_576.0;
        let heading = self.sv_heading().map(|h| format!("{:.0}°", h.rem_euclid(360.0))).unwrap_or_else(|| "not set".into());
        let mut choice = None;
        let frame = egui::Frame::new().fill(theme::CARD).corner_radius(12).stroke(Stroke::new(1.0, BORDER)).inner_margin(Margin::same(20));
        egui::Modal::new(egui::Id::unique("pano360-sv-confirm")).frame(frame).show(ctx, |ui| {
            ui.set_width(400.0);
            ui.horizontal(|ui| {
                ui.label(RichText::new(ic::CLOUD_ARROW_UP).size(22.0).color(ACCENT));
                ui.label(RichText::new("Publish to Street View?").size(17.0).strong().color(TEXT));
            });
            ui.add_space(4.0);
            egui::Grid::new("sv_confirm").num_columns(2).spacing([12.0, 4.0]).show(ui, |ui| {
                for (k, v) in [
                    ("Photo", format!("{name} ({size:.1} MB)")),
                    ("Location", format!("{lat:.5}, {lng:.5}")),
                    ("Heading", heading.clone()),
                ] {
                    ui.label(RichText::new(k).size(12.5).color(WEAK));
                    ui.label(RichText::new(v).size(12.5).color(TEXT));
                    ui.end_row();
                }
            });
            ui.add_space(6.0);
            theme::hint(ui, "The photo becomes public on Google Maps under your Google account. You can remove it later in Google Maps (Contribute → Photos).");
            theme::hint(ui, "Afterwards the Street View ID is saved into the photo's metadata (image data untouched).");
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if theme::primary(ui, true, format!("{}  Publish", ic::CLOUD_ARROW_UP), 120.0).clicked() {
                        choice = Some(true);
                    }
                    if ui.add(egui::Button::new("Cancel").frame(false).min_size(Vec2::new(80.0, 34.0))).clicked() {
                        choice = Some(false);
                    }
                });
            });
            if ui.input(|i| i.key_pressed(Key::Escape)) {
                choice = Some(false);
            }
        });
        match choice {
            Some(true) => {
                self.sv.confirm = false;
                self.sv_start_publish(ctx);
            }
            Some(false) => self.sv.confirm = false,
            None => {}
        }
    }

    fn metadata_card(&mut self, ui: &mut Ui, status: Status, problems: &[String], found_any: bool) {
        self.hud.metadata_card = true;
        let pending = self.meta.clone();
        let mut open = self.settings.folds.meta;
        theme::fold_card(
            ui,
            &mut open,
            ic::TAG,
            "360° metadata",
            |ui| match (&pending, status) {
                (MetaChange::Set(_), _) => theme::badge(ui, ic::CLOCK, "On save", ACCENT),
                (MetaChange::Remove, _) => theme::badge(ui, ic::CLOCK, "Removing", WARN),
                (_, Status::Ok) => theme::badge(ui, ic::CHECK_CIRCLE, "Ready", OK),
                (_, Status::Incomplete) => theme::badge(ui, ic::WARNING_CIRCLE, "Incomplete", WARN),
                (_, Status::Missing) => theme::badge(ui, ic::X_CIRCLE, "Missing", BAD),
            },
            |ui| {
                match &pending {
                    MetaChange::Set(_) => {
                        theme::hint(ui, "Correct GPano tags will be written when you save. Your other metadata stays untouched.")
                    }
                    MetaChange::Remove => theme::hint(ui, "All GPano tags will be removed when you save."),
                    MetaChange::Keep => {
                        if problems.is_empty() {
                            theme::hint(ui, "All required GPano tags are present and match the image. 360° viewers will recognize it.");
                        } else {
                            let dot = if status == Status::Missing { BAD } else { WARN };
                            for p in problems {
                                ui.horizontal_wrapped(|ui| {
                                    ui.spacing_mut().item_spacing.x = 6.0;
                                    ui.label(RichText::new(ic::DOT_OUTLINE).color(dot));
                                    theme::hint(ui, p);
                                });
                            }
                        }
                    }
                }
                ui.add_space(2.0);
                let full = ui.available_width();
                match (&pending, status) {
                    (MetaChange::Keep, Status::Missing) => {
                        if theme::primary(ui, true, format!("{}  Add 360° metadata", ic::MAGIC_WAND), full).clicked() {
                            self.add_or_repair();
                        }
                    }
                    (MetaChange::Keep, Status::Incomplete) => {
                        if theme::primary(ui, true, format!("{}  Repair 360° metadata", ic::WRENCH), full).clicked() {
                            self.add_or_repair();
                        }
                    }
                    (MetaChange::Keep, Status::Ok) => {}
                    _ => {
                        if theme::secondary(ui, true, format!("{}  Revert tag changes", ic::ARROW_U_UP_LEFT), full).clicked() {
                            self.meta = MetaChange::Keep;
                        }
                    }
                }

                if let Some(mut g) = self.working_gpano() {
                    let before = g.clone();
                    egui::CollapsingHeader::new(RichText::new(format!("{} All tags", ic::SLIDERS_HORIZONTAL)).size(13.0).color(WEAK))
                        .id_salt("gpano_details")
                        .show(ui, |ui| gpano_editor(ui, &mut g));
                    if g != before {
                        self.meta = MetaChange::Set(g);
                    }
                }
                if found_any && self.meta != MetaChange::Remove {
                    let rm = egui::Button::new(RichText::new(format!("{} Remove 360° tags", ic::TRASH)).size(12.5).color(WEAK)).frame(false);
                    if ui.add(rm).on_hover_text("Strip all GPano tags from this file on save").clicked() {
                        self.meta = MetaChange::Remove;
                    }
                }
            },
        );
        self.settings.folds.meta = open;
    }

    fn start_view_card(&mut self, ui: &mut Ui) {
        self.hud.start_view_card = true;
        let g = self.working_gpano();
        let init = g.as_ref().and_then(|g| g.init_heading.map(|hd| (hd, g.init_pitch.unwrap_or(0.0), g.init_fov)));
        let pose = g.as_ref().and_then(|g| g.pose_heading).unwrap_or(0.0);
        let mut open = self.settings.folds.start;
        theme::fold_card(
            ui,
            &mut open,
            ic::EYE,
            "Starting view",
            |ui| theme::badge(ui, ic::SPARKLE, "Lossless", OK),
            |ui| {
                theme::hint(ui, "Where 360° viewers start looking. Only metadata changes.");
                match init {
                    Some((hd, pt, fv)) => {
                        let fov_txt = fv.map(|f| format!(", zoom {f:.0}°")).unwrap_or_default();
                        let t = format!("{} Heading {hd:.0}°, tilt {pt:+.0}°{fov_txt}", ic::NAVIGATION_ARROW);
                        ui.label(RichText::new(t).size(13.0).color(TEXT));
                    }
                    None => {
                        let t = format!("{} Not set – viewers start at the image center", ic::NAVIGATION_ARROW);
                        ui.label(RichText::new(t).size(13.0).color(WEAK));
                    }
                }
                ui.horizontal(|ui| {
                    let use_btn = egui::Button::new(format!("{} Use current view", ic::CROSSHAIR_SIMPLE)).min_size(Vec2::new(0.0, 30.0));
                    if ui.add(use_btn).on_hover_text("Viewers will open the photo looking where you look now").clicked() {
                        self.use_current_view();
                    }
                    if let Some((hd, pt, fv)) = init {
                        if theme::icon_button(ui, true, ic::EYE, "Preview the starting view").clicked() {
                            self.yaw = wrap180((hd - pose) as f32 - self.e_yaw);
                            self.pitch = (pt as f32).clamp(-89.9, 89.9);
                            if let Some(f) = fv {
                                self.fov = (f as f32).clamp(20.0, 120.0);
                            }
                            self.mode = Mode::Sphere;
                        }
                        if theme::icon_button(ui, true, ic::X, "Clear the starting view").clicked() {
                            if let Some(mut ng) = g.clone() {
                                ng.init_heading = None;
                                ng.init_pitch = None;
                                ng.init_fov = None;
                                self.meta = MetaChange::Set(ng);
                            }
                        }
                    }
                });
            },
        );
        self.settings.folds.start = open;
    }

    /// Color: presets, Enhance (one-slider boost) and Adjust (manual), each with its own bypass.
    fn color_card(&mut self, ui: &mut Ui) {
        self.hud.color_card = true;
        let now = ui.ctx().input(|i| i.time);
        let active = self.has_grade();
        let before = self.grade;
        let mut open = self.settings.folds.color;
        let mut compare = false;
        let (mut load_lut, mut save_lut) = (false, false);
        theme::fold_card(
            ui,
            &mut open,
            ic::PALETTE,
            "Color",
            |ui| theme::badge(ui, ic::IMAGE, "Changes pixels", if active { WARN } else { WEAK }),
            |ui| {
                theme::hint(ui, "Non-destructive until you save. Pano360's own approximate scales – not a copy of any other editor's processing.");
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    ui.label(RichText::new("Adjustments").size(12.5).color(WEAK))
                        .on_hover_text("Starting points for Enhance and Adjust. They keep the look and Balanced.");
                    for p in grade::presets() {
                        let on = self.grade.same_sliders(&p.grade);
                        if ui.selectable_label(on, RichText::new(p.name).size(12.5)).on_hover_text(p.tip).clicked() {
                            self.grade = self.grade.with_sliders_of(&p.grade);
                        }
                    }
                });
                ui.separator();

                let group = |ui: &mut Ui, on: &mut bool, title: &str, tip: &str, can_reset: bool| -> bool {
                    let mut reset = false;
                    ui.horizontal(|ui| {
                        ui.checkbox(on, RichText::new(title).size(13.0).strong().color(TEXT)).on_hover_text(tip);
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            let b = egui::Button::new(RichText::new(ic::ARROW_COUNTER_CLOCKWISE).size(13.0)).frame(false);
                            if ui.add_enabled(can_reset, b).on_hover_text(format!("Reset {title}")).clicked() {
                                reset = true;
                            }
                        });
                    });
                    reset
                };

                let can = self.grade.enhance.abs() > 1e-3;
                if group(ui, &mut self.grade.enhance_on, "Enhance", "One slider: lifts shadows, softens highlights and adds vibrance to muted colors. Untick to bypass.", can) {
                    self.grade.enhance = 0.0;
                }
                let on = self.grade.enhance_on;
                grade_row(ui, "Strength", "0 = off, 100 = strongest", &mut self.grade.enhance, 0.0..=100.0, on);
                ui.separator();

                let can = self.grade.adjust_values_set();
                if group(ui, &mut self.grade.adjust_on, "Adjust", "Manual sliders. Untick to bypass them all; the values are kept.", can) {
                    let keep = self.grade.adjust_on;
                    let (e_on, e) = (self.grade.enhance_on, self.grade.enhance);
                    let cleared = Grade { enhance_on: e_on, enhance: e, adjust_on: keep, ..Grade::default() };
                    self.grade = self.grade.with_sliders_of(&cleared);
                }
                let on = self.grade.adjust_on;
                for (label, tip, acc) in grade::ADJUST_FIELDS {
                    grade_row(ui, label, tip, acc(&mut self.grade), -100.0..=100.0, on);
                }
                ui.separator();

                let can = self.grade.look.is_some();
                if group(
                    ui,
                    &mut self.grade.look_on,
                    "Look (LUT)",
                    "A color look from a .cube file (3D LUT from a video or photo editor), applied after                      Enhance and Adjust. Values are treated as sRGB. Untick to bypass.",
                    can,
                ) {
                    self.grade.look = None;
                    self.grade.look_amount = 100.0;
                }
                match self.grade.look.and_then(lut::get) {
                    Some(l) => {
                        theme::hint(ui, &format!("{} {} · {}", ic::SWATCHES, l.title, l.describe()));
                        let on = self.grade.look_on;
                        grade_row(ui, "Amount", "How strongly the look is applied: 0 = none, 100 = as in the file", &mut self.grade.look_amount, 0.0..=100.0, on);
                    }
                    None => theme::hint(ui, "No look loaded."),
                }
                ui.horizontal(|ui| {
                    let w = (ui.available_width() - ui.spacing().item_spacing.x) / 2.0;
                    if theme::secondary(ui, true, format!("{}  Load .cube…", ic::FOLDER_OPEN), w)
                        .on_hover_text("Load a 3D LUT (.cube) as the look")
                        .clicked()
                    {
                        load_lut = true;
                    }
                    if theme::secondary(ui, active, format!("{}  Save as .cube…", ic::EXPORT), w)
                        .on_hover_text("Save the whole grade (Enhance, Adjust and Look) as a 33³ 3D LUT for other apps")
                        .clicked()
                    {
                        save_lut = true;
                    }
                });
                ui.separator();
                theme::hint(ui, "Definition and Clarity (local contrast, haze) are not available yet.");
                ui.add_space(2.0);
                let full = ui.available_width();
                let b = egui::Button::new(RichText::new(format!("{}  Hold to compare with the original", ic::EYE)).size(13.0))
                    .min_size(Vec2::new(full, 30.0))
                    .sense(Sense::click_and_drag());
                let r = ui.add_enabled(active, b).on_hover_text("Press and hold to see the picture without color changes");
                compare = active && r.is_pointer_button_down_on();
            },
        );
        self.settings.folds.color = open;
        if load_lut {
            self.load_lut(ui.ctx());
        }
        if save_lut {
            self.save_lut(ui.ctx());
        }
        if compare != self.compare {
            self.compare = compare;
        }
        if self.grade != before {
            // Fast preview while dragging a slider, full quality when it settles.
            self.last_interaction = now;
        }
    }

    fn lut_dir(&self) -> Option<PathBuf> {
        self.doc.as_ref().and_then(|d| d.path.parent().map(|p| p.to_path_buf()))
    }

    /// Pick a `.cube` file and use it as the look.
    fn load_lut(&mut self, ctx: &egui::Context) {
        let mut dlg = rfd::FileDialog::new().add_filter("3D LUT", &["cube", "CUBE"]);
        if let Some(d) = self.lut_dir() {
            dlg = dlg.set_directory(d);
        }
        let Some(p) = dlg.pick_file() else { return };
        match self.load_lut_file(&p) {
            Ok(name) if name.contains("Balanced is now on") => self.toast(ctx, name, false),
            Ok(name) => self.toast(ctx, format!("Look loaded: {name}"), false),
            Err(e) => self.toast(ctx, format!("Could not load {}: {e}", p.display()), true),
        }
    }

    fn load_lut_file(&mut self, p: &Path) -> Result<String, String> {
        let text = std::fs::read_to_string(p).map_err(|e| e.to_string())?;
        let stem = p.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        let l = lut::Lut::parse(&text, &stem)?;
        let name = format!("{} ({})", l.title, l.describe());
        // The built-in Balanced table of this camera (under any name) is not stacked as a look:
        // it switches Balanced on at full strength instead, and the look slot stays as it was.
        if let Some(t) = balanced::Table::matching(&l) {
            if self.doc_balanced_table() == Some(t) {
                self.grade.balanced_on = true;
                self.grade.balanced_amount = 100.0;
                return Ok(format!("{name} is this camera's Balanced table: Balanced is now on at 100 % instead of a second copy as a look."));
            }
        }
        self.grade.look = Some(lut::register(l));
        self.grade.look_on = true;
        self.grade.look_amount = 100.0;
        Ok(name)
    }

    /// Save the current grade as a `.cube` file.
    fn save_lut(&mut self, ctx: &egui::Context) {
        let Some(prep) = self.effective_grade().prepare() else { return };
        let stem = self.doc.as_ref().and_then(|d| d.path.file_stem()).map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "pano360".into());
        let mut dlg = rfd::FileDialog::new().add_filter("3D LUT", &["cube"]).set_file_name(format!("{stem}_grade.cube"));
        if let Some(d) = self.lut_dir() {
            dlg = dlg.set_directory(d);
        }
        let Some(p) = dlg.save_file() else { return };
        let title = p.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        match std::fs::write(&p, prep.to_cube(&title)) {
            Ok(()) => self.toast(ctx, format!("Saved the grade as {}", p.display()), false),
            Err(e) => self.toast(ctx, format!("Could not save {}: {e}", p.display()), true),
        }
    }

    fn recenter_card(&mut self, ui: &mut Ui, full_sphere: bool, full_horizontal: bool) {
        self.hud.recenter_card = true;
        let ctx = ui.ctx().clone();
        let mut open = self.settings.folds.recenter;
        theme::fold_card(
            ui,
            &mut open,
            ic::ARROWS_CLOCKWISE,
            "Recenter & level",
            |ui| theme::badge(ui, ic::IMAGE, "Changes pixels", WEAK),
            |ui| {
                if !full_horizontal {
                    theme::hint(ui, "Only available for full 360° panoramas.");
                    return;
                }
                let full = ui.available_width();
                if theme::secondary(ui, true, format!("{}  Center on current view", ic::CROSSHAIR), full)
                    .on_hover_text("Turn the image so what you look at now becomes its center")
                    .clicked()
                {
                    let (lon, _) = self.view_dir_source();
                    self.e_yaw = (lon * 10.0).round() / 10.0;
                    self.yaw = 0.0;
                    self.last_interaction = ctx.input(|i| i.time);
                }
                ui.add_space(2.0);
                let mut changed = false;
                changed |= angle_row(ui, ic::ARROWS_LEFT_RIGHT, "Turn", &mut self.e_yaw, 180.0, true, "Horizontal shift with wrap-around (yaw)");
                changed |= angle_row(ui, ic::ARROWS_DOWN_UP, "Tilt", &mut self.e_pitch, 45.0, full_sphere, "Tip the horizon forward or back (pitch)");
                changed |= angle_row(ui, ic::ARROW_ARC_RIGHT, "Roll", &mut self.e_roll, 45.0, full_sphere, "Rotate a crooked horizon (roll)");
                if changed {
                    self.last_interaction = ctx.input(|i| i.time);
                    if self.e_pitch.abs() > 1e-3 || self.e_roll.abs() > 1e-3 {
                        self.settings.show_grid = true;
                    }
                }
                if !full_sphere {
                    theme::hint(ui, "Tilt and roll need a full 360 × 180° panorama.");
                }
                if self.has_geometry_edit() {
                    let turn_only = self.e_pitch.abs() < 1e-3 && self.e_roll.abs() < 1e-3;
                    let text = if turn_only {
                        let snapped = self.effective_turn();
                        let snap = if (snapped - self.e_yaw).abs() > 0.005 {
                            format!(" Snapped to whole pixel columns: {snapped:.2}°.")
                        } else {
                            String::new()
                        };
                        format!("{} Turning only moves pixel columns (no resampling).{snap}", ic::INFO)
                    } else {
                        format!("{} Tilt and roll re-project every pixel with bilinear resampling.", ic::INFO)
                    };
                    theme::hint(ui, &text);
                    theme::hint(ui, &format!("{} Saving encodes the JPEG again – choose the quality below.", ic::ARROW_DOWN));
                }
            },
        );
        self.settings.folds.recenter = open;
    }

    /// JPEG quality for saves that re-encode the image.
    fn quality_controls(&mut self, ui: &mut Ui) {
        let Some(src) = self.doc.as_ref().map(|d| d.src_info.clone()) else { return };
        let reusable = src.reusable();
        if !reusable {
            self.settings.same_as_original = false;
        }
        egui::Frame::new().fill(theme::FIELD).corner_radius(8).inner_margin(Margin::same(8)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 4.0;
            ui.label(RichText::new(format!("{} JPEG quality", ic::SLIDERS)).size(13.0).strong().color(TEXT));
            let orig = match src.quality {
                Some(q) => format!("≈{q} · {}", src.subsampling_label()),
                None => "unknown".to_string(),
            };
            ui.add_enabled_ui(reusable, |ui| {
                ui.horizontal(|ui| {
                    ui.radio_value(&mut self.settings.same_as_original, true, RichText::new("Same as original").size(13.0))
                        .on_hover_text(
                            "Reuses the original's own compression tables and color sampling, \
                             so quality and file size stay as close to the original as possible.",
                        );
                    theme::hint(ui, &orig);
                });
            });
            if !reusable {
                theme::hint(ui, "The original's compression can't be reused for this file.");
            }
            ui.horizontal(|ui| {
                ui.radio_value(&mut self.settings.same_as_original, false, RichText::new("Custom").size(13.0));
                ui.add_enabled_ui(!self.settings.same_as_original, |ui| {
                    ui.spacing_mut().slider_width = (ui.available_width() - 60.0).max(60.0);
                    let r = ui
                        .add(egui::Slider::new(&mut self.settings.quality, 50..=100))
                        .on_hover_text("Higher is better and bigger. 90–95 is visually lossless for most photos.");
                    clip::number_menu(&r, &mut self.settings.quality, 50.0..=100.0, 0);
                });
            });
            if !self.settings.same_as_original && src.components != 1 {
                ui.checkbox(&mut self.settings.full_color, RichText::new("Full color detail (4:4:4)").size(12.5))
                    .on_hover_text("Keep color at full resolution. Off uses 4:2:0, which makes smaller files.");
            }
            if let Some(q) = src.quality {
                if !self.settings.same_as_original && self.settings.quality < q {
                    theme::hint(ui, &format!("{} Lower than the original (≈{q}).", ic::WARNING));
                }
            }
            if !self.settings.same_as_original {
                let t = format!("{} {}", ic::ARROW_RIGHT, self.settings.encode_choice().describe(&src));
                ui.label(RichText::new(t).size(12.0).color(WEAK));
            }
        });
    }

    fn viewer(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        let rect = ui.available_rect_before_wrap();
        self.viewer_rect = rect;
        let resp = ui.allocate_rect(rect, Sense::click_and_drag());
        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, CornerRadius::ZERO, BG);
        let now = ctx.input(|i| i.time);
        let dt = ctx.input(|i| i.stable_dt).min(0.05);

        let alt = self.profile_compare == Some(true) && self.prev.is_some();
        let shown = if alt {
            self.prev.as_ref().map(|p| p.preview.clone())
        } else {
            self.retouch_before().or_else(|| self.doc.as_ref().map(|d| d.pano.clone()))
        };
        if let Some(pano) = shown {
            let ppp = ctx.pixels_per_point();
            match self.mode {
                Mode::Sphere => {
                    let frame = self.frame_rect(rect);
                    let over_toolbar = ctx.pointer_hover_pos().map(|p| self.toolbar_rect.contains(p)).unwrap_or(false);
                    // Lens distortion magnifies the center, so drag a little faster to keep it under the cursor.
                    let deg_per_pt = self.fov / frame.width().max(1.0) * (1.0 + self.dist);
                    // Retouch brush: the left button paints. Hold Space, or drag with the right or
                    // middle button, to move the view while a paint tool is selected.
                    let space = ctx.input(|i| i.key_down(Key::Space));
                    let painting = self.retouch_painting() && !alt && !space;
                    let paint_drag = painting && resp.dragged_by(egui::PointerButton::Primary);
                    if resp.drag_started() {
                        self.velocity = Vec2::ZERO;
                    }
                    if resp.dragged() && !paint_drag {
                        let d = resp.drag_delta();
                        self.yaw -= d.x * deg_per_pt;
                        self.pitch = (self.pitch + d.y * deg_per_pt).clamp(-89.9, 89.9);
                        if dt > 0.0 {
                            let v = Vec2::new(-d.x, d.y) * deg_per_pt / dt;
                            self.velocity = self.velocity * 0.5 + v * 0.5;
                        }
                        self.last_interaction = now;
                        ctx.set_cursor_icon(egui::CursorIcon::Grabbing);
                    } else {
                        if resp.hovered() && !over_toolbar {
                            ctx.set_cursor_icon(if painting { egui::CursorIcon::None } else { egui::CursorIcon::Grab });
                        }
                        if self.velocity.length() > 2.0 {
                            self.yaw += self.velocity.x * dt;
                            self.pitch = (self.pitch + self.velocity.y * dt).clamp(-89.9, 89.9);
                            self.velocity *= (-dt * 6.0).exp();
                            self.last_interaction = now;
                            ctx.request_repaint();
                        } else {
                            self.velocity = Vec2::ZERO;
                        }
                    }
                    if resp.hovered() && !over_toolbar {
                        let (scroll, zoom) = ctx.input(|i| (i.smooth_scroll_delta.y, i.zoom_delta()));
                        if scroll != 0.0 || zoom != 1.0 {
                            self.zoom((-scroll * 0.0015).exp() / zoom);
                            self.last_interaction = now;
                        }
                    }
                    if resp.double_clicked() && !painting {
                        if self.dist > 0.005 {
                            self.apply_lens(0);
                        } else {
                            self.fov = if self.fov > 60.0 { 50.0 } else { 90.0 };
                        }
                        self.last_interaction = now;
                    }
                    self.yaw = wrap180(self.yaw);

                    let fast = now - self.last_interaction < 0.18;
                    let scale = if fast { 0.5 } else { 1.0 };
                    let pw = ((frame.width() * ppp * scale) as usize).clamp(16, 3200);
                    let ph = ((frame.height() * ppp * scale) as usize).clamp(16, 2000);
                    let key = RenderKey {
                        alt,
                        mode: Mode::Sphere,
                        w: pw,
                        h: ph,
                        view: [self.yaw, self.pitch, self.fov, self.dist, self.view_roll],
                        edit: [self.e_yaw, self.e_pitch, self.e_roll],
                        grade: self.view_grade(),
                        fast,
                        doc: self.doc_serial,
                    };
                    if self.last_key != Some(key) {
                        let m = render::mul(&self.edit_matrix(), &self.view_m());
                        let prepared = self.view_grade().prepare();
                        let px = pano.render_perspective(pw, ph, self.fov, self.dist, &m, fast, prepared.as_ref());
                        self.upload(&ctx, pw, ph, px);
                        self.last_key = Some(key);
                    }
                    if fast {
                        ctx.request_repaint_after(std::time::Duration::from_millis(200));
                    }
                    if let Some(t) = &self.texture {
                        painter.image(t.id(), frame, Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)), Color32::WHITE);
                    }
                    if !alt {
                        self.retouch_view(&ctx, &resp, &ui.painter_at(frame), frame, key, painting && !over_toolbar);
                    }
                    if frame != rect {
                        painter.rect_stroke(frame, CornerRadius::ZERO, Stroke::new(1.0, BORDER), egui::StrokeKind::Outside);
                    }
                    if self.settings.show_grid {
                        self.draw_sphere_guides(&ui.painter_at(frame), frame);
                    }
                    self.view_toolbar(ui, rect);
                }
                Mode::Flat => {
                    let avail = rect.shrink2(Vec2::new(24.0, 34.0));
                    let mut iw = avail.width();
                    let mut ih = iw / 2.0;
                    if ih > avail.height() {
                        ih = avail.height();
                        iw = ih * 2.0;
                    }
                    let img = Rect::from_center_size(avail.center() - Vec2::new(0.0, 6.0), Vec2::new(iw, ih));

                    if let Some(pos) = resp.interact_pointer_pos() {
                        if (resp.dragged() || resp.clicked() || resp.double_clicked()) && img.expand(4.0).contains(pos) {
                            let u = ((pos.x - img.min.x) / img.width()).clamp(0.0, 1.0);
                            let v = ((pos.y - img.min.y) / img.height()).clamp(0.0, 1.0);
                            self.yaw = wrap180(u * 360.0 - 180.0);
                            self.pitch = (90.0 - v * 180.0).clamp(-89.9, 89.9);
                        }
                    }
                    if resp.double_clicked() {
                        self.mode = Mode::Sphere;
                    }
                    if resp.hover_pos().map(|p| img.contains(p)).unwrap_or(false) {
                        ctx.set_cursor_icon(egui::CursorIcon::Crosshair);
                    }

                    let fast = now - self.last_interaction < 0.18;
                    let scale = if fast { 0.5 } else { 1.0 };
                    let pw = ((iw * ppp * scale) as usize).clamp(16, 4096);
                    let ph = (pw / 2).max(8);
                    let key = RenderKey {
                        alt,
                        mode: Mode::Flat,
                        w: pw,
                        h: ph,
                        view: [0.0; 5],
                        edit: [self.e_yaw, self.e_pitch, self.e_roll],
                        grade: self.view_grade(),
                        fast,
                        doc: self.doc_serial,
                    };
                    if self.last_key != Some(key) {
                        let prepared = self.view_grade().prepare();
                        let px = pano.render_flat(pw, ph, &self.edit_matrix(), fast, prepared.as_ref());
                        self.upload(&ctx, pw, ph, px);
                        self.last_key = Some(key);
                    }
                    if fast {
                        ctx.request_repaint_after(std::time::Duration::from_millis(200));
                    }
                    if let Some(t) = &self.texture {
                        painter.image(t.id(), img, Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)), Color32::WHITE);
                    }
                    painter.rect_stroke(img, CornerRadius::ZERO, Stroke::new(1.0, BORDER), egui::StrokeKind::Outside);
                    self.draw_flat_guides(&painter, img);
                }
            }
        } else if !self.busy() {
            self.empty_state(ui, rect);
        }

        // Drop target highlight.
        if ctx.input(|i| !i.raw.hovered_files.is_empty()) {
            let r = rect.shrink(14.0);
            painter.rect_filled(r, CornerRadius::same(16), ACCENT.gamma_multiply(0.12));
            painter.rect_stroke(r, CornerRadius::same(16), Stroke::new(2.0, ACCENT), egui::StrokeKind::Inside);
            painter.text(r.center() - Vec2::new(0.0, 18.0), Align2::CENTER_CENTER, ic::DOWNLOAD_SIMPLE, FontId::proportional(40.0), ACCENT);
            painter.text(r.center() + Vec2::new(0.0, 22.0), Align2::CENTER_CENTER, "Drop to open", FontId::proportional(18.0), TEXT);
        }

        if self.develop.is_some() {
            self.develop_card(ui, rect);
        }
        if self.switch.is_some() {
            self.switch_card(ui, rect);
        }
        if alt {
            self.compare_banner(ui, rect);
        }
        // Busy overlay with a spinning arc.
        if self.job.is_some() {
            if self.doc.is_some() {
                painter.rect_filled(rect, CornerRadius::ZERO, Color32::from_black_alpha(120));
            }
            let pill = Rect::from_center_size(rect.center(), Vec2::new(330.0, 54.0));
            painter.rect_filled(pill, CornerRadius::same(27), theme::CARD);
            painter.rect_stroke(pill, CornerRadius::same(27), Stroke::new(1.0, BORDER), egui::StrokeKind::Inside);
            let t = now as f32 * 6.0;
            let c = pill.left_center() + Vec2::new(30.0, 0.0);
            let pts: Vec<Pos2> = (0..=20)
                .map(|i| {
                    let a = t + i as f32 / 20.0 * 4.5;
                    c + Vec2::new(a.cos(), a.sin()) * 10.0
                })
                .collect();
            painter.add(Shape::line(pts, Stroke::new(2.5, ACCENT)));
            painter.text(pill.left_center() + Vec2::new(52.0, 0.0), Align2::LEFT_CENTER, &self.job_label, FontId::proportional(14.0), TEXT);
            ctx.request_repaint();
        }

        // Toast.
        let mut expired = false;
        if let Some(t) = &self.toast {
            if now > t.until {
                expired = true;
            } else {
                let alpha = ((t.until - now) as f32 * 3.0).clamp(0.0, 1.0);
                let color = if t.error { BAD } else { TEXT };
                let galley = painter.layout_no_wrap(t.text.clone(), FontId::proportional(14.0), color.gamma_multiply(alpha));
                let size = galley.size() + Vec2::new(36.0, 20.0);
                let r = Rect::from_center_size(Pos2::new(rect.center().x, rect.max.y - 40.0), size);
                painter.rect_filled(r, CornerRadius::same(99), theme::CARD.gamma_multiply(alpha));
                let edge = if t.error { BAD } else { OK };
                painter.rect_stroke(r, CornerRadius::same(99), Stroke::new(1.0, edge.gamma_multiply(alpha)), egui::StrokeKind::Inside);
                painter.galley(r.min + Vec2::new(18.0, 10.0), galley, TEXT);
                ctx.request_repaint_after(std::time::Duration::from_millis(100));
            }
        }
        if expired {
            self.toast = None;
        }
    }

    fn upload(&mut self, ctx: &egui::Context, w: usize, h: usize, px: Vec<Color32>) {
        let img = ColorImage::new([w, h], px);
        match &mut self.texture {
            Some(t) => t.set(img, TextureOptions::LINEAR),
            None => self.texture = Some(ctx.load_texture("pano-view", img, TextureOptions::LINEAR)),
        }
    }

    fn empty_state(&mut self, ui: &mut Ui, rect: Rect) {
        let ctx = ui.ctx().clone();
        let inner = Rect::from_center_size(rect.center(), Vec2::new(440.0, 320.0));
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(inner).layout(Layout::top_down(Align::Center)));
        let ui = &mut child;
        ui.add_space(10.0);
        ui.label(RichText::new(ic::PANORAMA).size(72.0).color(ACCENT.gamma_multiply(0.85)));
        ui.add_space(4.0);
        ui.label(RichText::new("Open a 360° panorama").size(22.0).strong().color(TEXT));
        ui.label(
            RichText::new("Drop a JPEG or an Insta360 ONE X2 / X5 DNG here, or choose one. View it in 360°, fix its 360° tags, recenter and level it.")
                .size(13.5)
                .color(WEAK),
        );
        ui.add_space(14.0);
        if theme::primary(ui, true, format!("{}  Open image…", ic::FOLDER_OPEN), 200.0).clicked() {
            self.request(&ctx, Action::OpenDialog);
        }
        ui.add_space(14.0);
        let tip = format!("{} Tip: right-click a JPEG in File Explorer → Open with → Pano360", ic::LIGHTBULB);
        ui.label(RichText::new(tip).size(12.5).color(WEAK));
        if let Some(e) = &self.load_error {
            ui.add_space(8.0);
            ui.label(RichText::new(format!("{} {e}", ic::WARNING_CIRCLE)).size(12.5).color(BAD));
        }
    }

    fn draw_sphere_guides(&self, painter: &egui::Painter, rect: Rect) {
        let vt = render::transpose(&self.view_m());
        let tx = (self.fov.to_radians() / 2.0).tan();
        let ty = tx * rect.height() / rect.width();
        let dist = self.dist;
        let project = |d: [f32; 3]| -> Option<Pos2> {
            let (u, v) = render::project_dir(render::apply(&vt, d), dist)?;
            let x = rect.center().x + u / tx * rect.width() / 2.0;
            let y = rect.center().y - v / ty * rect.height() / 2.0;
            Some(Pos2::new(x, y))
        };
        let bounds = rect.expand(400.0);
        let draw_curve = |points: Vec<[f32; 3]>, stroke: Stroke| {
            let mut run: Vec<Pos2> = Vec::new();
            for d in points {
                match project(d) {
                    Some(p) if bounds.contains(p) => run.push(p),
                    _ => {
                        if run.len() > 1 {
                            painter.add(Shape::line(std::mem::take(&mut run), stroke));
                        }
                        run.clear();
                    }
                }
            }
            if run.len() > 1 {
                painter.add(Shape::line(run, stroke));
            }
        };
        let faint = Stroke::new(1.0, Color32::from_white_alpha(70));
        for lat in [-60.0f32, -30.0, 30.0, 60.0] {
            draw_curve((0..=360).map(|i| render::lonlat_to_dir((i as f32).to_radians(), lat.to_radians())).collect(), faint);
        }
        for k in 0..8 {
            let lon = (k as f32 * 45.0).to_radians();
            let s = if k == 0 { Stroke::new(1.5, Color32::from_white_alpha(140)) } else { faint };
            draw_curve((-89..=89).map(|i| render::lonlat_to_dir(lon, (i as f32).to_radians())).collect(), s);
        }
        draw_curve(
            (0..=720).map(|i| render::lonlat_to_dir((i as f32 * 0.5).to_radians(), 0.0)).collect(),
            Stroke::new(2.0, ACCENT),
        );
        let c = rect.center();
        let s = Stroke::new(1.5, Color32::from_white_alpha(200));
        painter.line_segment([c - Vec2::new(10.0, 0.0), c - Vec2::new(3.0, 0.0)], s);
        painter.line_segment([c + Vec2::new(3.0, 0.0), c + Vec2::new(10.0, 0.0)], s);
        painter.line_segment([c - Vec2::new(0.0, 10.0), c - Vec2::new(0.0, 3.0)], s);
        painter.line_segment([c + Vec2::new(0.0, 3.0), c + Vec2::new(0.0, 10.0)], s);
    }

    fn draw_flat_guides(&self, painter: &egui::Painter, img: Rect) {
        let x_of = |lon: f32| img.min.x + (lon + 180.0) / 360.0 * img.width();
        let y_of = |lat: f32| img.min.y + (90.0 - lat) / 180.0 * img.height();
        if self.settings.show_grid {
            let faint = Stroke::new(1.0, Color32::from_white_alpha(60));
            for k in -3..=3 {
                let x = x_of(k as f32 * 45.0);
                let s = if k == 0 { Stroke::new(1.5, Color32::from_white_alpha(140)) } else { faint };
                painter.line_segment([Pos2::new(x, img.min.y), Pos2::new(x, img.max.y)], s);
            }
            for lat in [-60.0, -30.0, 30.0, 60.0] {
                let y = y_of(lat);
                painter.line_segment([Pos2::new(img.min.x, y), Pos2::new(img.max.x, y)], faint);
            }
            let y = y_of(0.0);
            painter.line_segment([Pos2::new(img.min.x, y), Pos2::new(img.max.x, y)], Stroke::new(2.0, ACCENT));
        }
        for k in -4..=4 {
            let lon = k as f32 * 45.0;
            painter.text(Pos2::new(x_of(lon), img.max.y + 12.0), Align2::CENTER_CENTER, format!("{lon:.0}°"), FontId::proportional(11.0), WEAK);
        }
        // Where the 360° view is looking, with its approximate field of view.
        let p = Pos2::new(x_of(wrap180(self.yaw)), y_of(self.pitch));
        let half_w = self.fov / 360.0 * img.width() / 2.0;
        let half_h = (self.fov * 0.6) / 180.0 * img.height() / 2.0;
        let frame = Rect::from_center_size(p, Vec2::new(half_w * 2.0, half_h * 2.0));
        painter.rect_stroke(frame, CornerRadius::same(4), Stroke::new(1.5, Color32::from_white_alpha(200)), egui::StrokeKind::Middle);
        painter.circle_filled(p, 4.0, ACCENT);
        painter.circle_stroke(p, 4.0, Stroke::new(1.5, Color32::WHITE));
    }

    /// Small floating toolbar in the viewer's bottom-right corner: frame, guides, export, full screen.
    /// All controls share one height (theme::TOOL_H) and one hover style.
    fn view_toolbar(&mut self, ui: &mut Ui, area: Rect) {
        let ctx = ui.ctx().clone();
        // Its own layer above the view: the view below gets no hover, drag or scroll from it.
        let shown = egui::Area::new(egui::Id::unique("viewer_toolbar"))
            .order(egui::Order::Middle)
            .pivot(Align2::RIGHT_BOTTOM)
            .fixed_pos(area.max - Vec2::new(12.0, 12.0))
            .constrain_to(area)
            .show(&ctx, |ui| self.toolbar_contents(ui));
        self.toolbar_rect = shown.response.rect;
    }

    fn toolbar_contents(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        egui::Frame::new()
            .fill(theme::PANEL.gamma_multiply(0.94))
            .stroke(Stroke::new(1.0, BORDER))
            .corner_radius(10)
            .inner_margin(Margin::same(4))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 2.0;
                    self.aspect_menu(ui, true);
                    theme::tool_divider(ui);
                    let tip = if self.settings.show_grid { "Hide horizon guides (G)" } else { "Show horizon guides (G)" };
                    if theme::tool_toggle(ui, true, ic::GRID_FOUR, self.settings.show_grid, tip).clicked() {
                        self.settings.show_grid = !self.settings.show_grid;
                    }
                    if theme::icon_button(ui, !self.busy(), ic::EXPORT, "Export this view… (Ctrl+E)").clicked() {
                        self.open_export_dialog();
                    }
                    let (icon, tip) = if self.fullscreen { (ic::CORNERS_IN, "Leave full screen (F11)") } else { (ic::CORNERS_OUT, "Full screen (F11)") };
                    if theme::tool_toggle(ui, true, icon, self.fullscreen, tip).clicked() {
                        self.toggle_fullscreen(&ctx);
                    }
                });
            });
    }

    /// The export window: a flat photo of the current view, or a 360° copy.
    fn export_dialog(&mut self, ctx: &egui::Context) {
        let Some(mut d) = self.export.take() else { return };
        let mut close = false;
        let mut go = false;
        let frame = egui::Frame::new().fill(theme::CARD).corner_radius(12).stroke(Stroke::new(1.0, BORDER)).inner_margin(Margin::same(20));
        egui::Modal::new(egui::Id::unique("pano360-export")).frame(frame).show(ctx, |ui| {
            ui.set_width(440.0);
            ui.horizontal(|ui| {
                ui.label(RichText::new(ic::EXPORT).size(22.0).color(ACCENT));
                ui.label(RichText::new("Export").size(17.0).strong().color(TEXT));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if theme::icon_button(ui, true, ic::X, "Close (Esc)").clicked() {
                        close = true;
                    }
                });
            });
            ui.add_space(6.0);
            let label_w = 92.0;
            let row = |ui: &mut Ui, label: &str, add: &mut dyn FnMut(&mut Ui)| {
                ui.horizontal(|ui| {
                    ui.add_sized(Vec2::new(label_w, 24.0), egui::Label::new(RichText::new(label).size(13.0).color(WEAK)));
                    add(ui);
                });
            };
            let before = d.panorama;
            row(ui, "Export as", &mut |ui| {
                ui.radio_value(&mut d.panorama, false, "Flat photo").on_hover_text("What you see now, rendered as a normal photo");
                ui.radio_value(&mut d.panorama, true, "360° panorama").on_hover_text("The whole 360° image with your edits, as a copy");
            });
            if d.panorama != before {
                // Suggest a matching file name.
                let swap = if d.panorama { ("_view.jpg", "_360.jpg") } else { ("_360.jpg", "_view.jpg") };
                if let Some(stem) = d.name.strip_suffix(swap.0) {
                    d.name = format!("{stem}{}", swap.1);
                }
            }
            ui.separator();
            row(ui, "File name", &mut |ui| {
                let r = ui.add(egui::TextEdit::singleline(&mut d.name).desired_width(ui.available_width()));
                clip::text_menu(&r, &mut d.name, false);
            });
            let mut pick = false;
            row(ui, "Folder", &mut |ui| {
                let shown = d.dir.display().to_string();
                let w = ui.available_width() - 84.0;
                ui.add_sized(Vec2::new(w, 24.0), egui::Label::new(RichText::new(shown.clone()).size(12.5).color(TEXT)).truncate())
                    .on_hover_text(shown);
                if ui.button(format!("{} Change…", ic::FOLDER_SIMPLE)).clicked() {
                    pick = true;
                }
            });
            if pick {
                if let Some(p) = rfd::FileDialog::new().set_directory(&d.dir).pick_folder() {
                    d.dir = p;
                }
            }
            ui.separator();
            if d.panorama {
                theme::hint(ui, "Saves the full 360° image as a new file, with your turn/level edits and 360° tags – like \"Save as copy\". The original stays untouched.");
                if self.has_pixel_edit() {
                    theme::hint(ui, &format!("{} Re-encoded with the JPEG quality chosen under Save.", ic::INFO));
                } else {
                    theme::hint(ui, &format!("{} No pixel edits: the image data is copied byte for byte.", ic::SPARKLE));
                }
            } else {
                let ratio = self.export_ratio(d.free_ratio);
                row(ui, "Frame", &mut |ui| {
                    let before = self.settings.aspect;
                    self.aspect_menu(ui, false);
                    if self.settings.aspect != before {
                        let r = self.export_ratio(d.free_ratio);
                        let long = d.w.max(d.h);
                        if r >= 1.0 {
                            d.w = long;
                            d.h = ((long as f32 / r).round() as u32).max(16);
                        } else {
                            d.h = long;
                            d.w = ((long as f32 * r).round() as u32).max(16);
                        }
                    }
                    theme::hint(ui, "(shown in the viewer)");
                });
                row(ui, "Resolution", &mut |ui| {
                    let (ow, oh) = (d.w, d.h);
                    let r = ui.add(egui::DragValue::new(&mut d.w).range(16..=8000).suffix(" px"));
                    clip::number_menu(&r, &mut d.w, 16.0..=8000.0, 0);
                    ui.label(RichText::new("×").color(WEAK));
                    let r = ui.add(egui::DragValue::new(&mut d.h).range(16..=8000).suffix(" px"));
                    clip::number_menu(&r, &mut d.h, 16.0..=8000.0, 0);
                    // Width and height stay linked to the frame.
                    if d.w != ow {
                        d.h = ((d.w as f32 / ratio).round() as u32).clamp(16, 8000);
                    } else if d.h != oh {
                        d.w = ((d.h as f32 * ratio).round() as u32).clamp(16, 8000);
                    }
                });
                row(ui, "", &mut |ui| {
                    let mut set_short = |ui: &mut Ui, label: &str, tip: &str, short: u32| {
                        if ui.small_button(label).on_hover_text(tip).clicked() {
                            if ratio >= 1.0 {
                                d.h = short;
                                d.w = (short as f32 * ratio).round() as u32;
                            } else {
                                d.w = short;
                                d.h = (short as f32 / ratio).round() as u32;
                            }
                            fit_long_side(&mut d.w, &mut d.h, 8000);
                        }
                    };
                    set_short(ui, "HD", "Short side 1080 px", 1080);
                    set_short(ui, "4K", "Short side 2160 px", 2160);
                    let native = d.native_w;
                    if ui.small_button("Sharpest").on_hover_text("One panorama pixel per photo pixel in the middle – the most detail the panorama has").clicked() {
                        d.w = native;
                        d.h = ((native as f32 / ratio).round() as u32).max(16);
                        fit_long_side(&mut d.w, &mut d.h, 8000);
                    }
                    if d.w > native.saturating_mul(5) / 4 {
                        ui.label(RichText::new(format!("{} upscaled", ic::WARNING)).size(12.0).color(WARN))
                            .on_hover_text(format!("Wider than the panorama's detail (about {native} px) – it will look soft."));
                    }
                });
                row(ui, "JPEG quality", &mut |ui| {
                    ui.spacing_mut().slider_width = ui.available_width() - 60.0;
                    let r = ui.add(egui::Slider::new(&mut self.settings.export_quality, 50..=100));
                    clip::number_menu(&r, &mut self.settings.export_quality, 50.0..=100.0, 0);
                });
                let lens = match self.active_lens() {
                    Some(i) => LENSES[i].name.to_string(),
                    None => format!("field of view {:.0}°, distortion {:.2}", self.fov, self.dist),
                };
                theme::hint(ui, &format!("{} Lens: {lens}. Keeps EXIF (camera, date, GPS) and the color profile; no 360° tags.", ic::INFO));
            }

            let name_ok = !d.name.trim().is_empty() && !d.name.contains(['\\', '/', ':', '*', '?', '"', '<', '>', '|']);
            let target = d.dir.join(with_jpg_ext(d.name.trim()));
            let is_source = self.doc.as_ref().map(|doc| doc.path == target).unwrap_or(false);
            if !name_ok {
                ui.label(RichText::new(format!("{} Enter a valid file name.", ic::WARNING)).size(12.5).color(BAD));
            } else if is_source {
                ui.label(RichText::new(format!("{} That is the open file – use Save instead.", ic::WARNING)).size(12.5).color(BAD));
            } else if target.exists() {
                ui.label(RichText::new(format!("{} A file with this name exists and will be replaced.", ic::WARNING)).size(12.5).color(WARN));
            }
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if theme::primary(ui, name_ok && !is_source && !self.busy(), format!("{}  Export", ic::EXPORT), 120.0).clicked() {
                        go = true;
                    }
                    if ui.add(egui::Button::new("Cancel").frame(false).min_size(Vec2::new(80.0, 34.0))).clicked() {
                        close = true;
                    }
                });
            });
            if ui.input(|i| i.key_pressed(Key::Escape)) {
                close = true;
            }
        });
        if go {
            let target = d.dir.join(with_jpg_ext(d.name.trim()));
            self.settings.export_dir = Some(d.dir.clone());
            if d.panorama {
                self.start_save(ctx, target);
            } else {
                self.start_flat_export(ctx, target, d.w, d.h);
            }
        } else if !close {
            self.export = Some(d);
        }
    }

    fn confirm_dialog(&mut self, ctx: &egui::Context) {
        let Some(action) = self.confirm.clone() else { return };
        let name = self.doc.as_ref().map(|d| d.name()).unwrap_or_default();
        let mut choice: Option<u8> = None;
        let frame = egui::Frame::new()
            .fill(theme::CARD)
            .corner_radius(12)
            .stroke(Stroke::new(1.0, BORDER))
            .inner_margin(Margin::same(20));
        egui::Modal::new(egui::Id::unique("pano360-unsaved")).frame(frame).show(ctx, |ui| {
            ui.set_width(380.0);
            ui.horizontal(|ui| {
                ui.label(RichText::new(ic::WARNING_CIRCLE).size(22.0).color(WARN));
                ui.label(RichText::new("Unsaved changes").size(17.0).strong().color(TEXT));
            });
            ui.add_space(4.0);
            ui.label(RichText::new(format!("Save the changes to {name} first?")).color(WEAK));
            ui.add_space(12.0);
            ui.horizontal(|ui| {
                if theme::primary(ui, true, format!("{} Save", ic::FLOPPY_DISK), 110.0).clicked() {
                    choice = Some(0);
                }
                if theme::secondary(ui, true, "Don't save", 110.0).clicked() {
                    choice = Some(1);
                }
                if ui.add(egui::Button::new("Cancel").frame(false).min_size(Vec2::new(80.0, 34.0))).clicked() {
                    choice = Some(2);
                }
            });
            if ui.input(|i| i.key_pressed(Key::Escape)) {
                choice = Some(2);
            }
        });
        match choice {
            Some(0) => {
                self.confirm = None;
                self.after_save = Some(action);
                if self.is_raw_doc() {
                    self.save_as(ctx);
                } else if let Some(p) = self.doc.as_ref().map(|d| d.path.clone()) {
                    self.start_save(ctx, p);
                }
            }
            Some(1) => {
                self.confirm = None;
                self.reset_edits();
                self.perform(ctx, action);
            }
            Some(2) => self.confirm = None,
            _ => {}
        }
    }

    fn update_title(&mut self, ctx: &egui::Context) {
        let title = match &self.doc {
            Some(d) => format!("{}{} — Pano360", if self.dirty() { "● " } else { "" }, d.name()),
            None => "Pano360".to_string(),
        };
        if title != self.last_title {
            ctx.send_viewport_cmd(egui::ViewportCommand::Title(title.clone()));
            self.last_title = title;
        }
    }
}

/// SHA-256 of a file as hex (empty if it can't be read).
fn sha256_file(p: &Path) -> String {
    use sha2::{Digest, Sha256};
    std::fs::read(p).map(|b| Sha256::digest(&b).iter().map(|x| format!("{x:02x}")).collect()).unwrap_or_default()
}

/// Add ".jpg" unless the name already ends in .jpg / .jpeg.
fn with_jpg_ext(name: &str) -> String {
    let lower = name.to_ascii_lowercase();
    if lower.ends_with(".jpg") || lower.ends_with(".jpeg") {
        name.to_string()
    } else {
        format!("{name}.jpg")
    }
}

fn capitalize(s: &str) -> String {
    let mut c = s.chars();
    match c.next() {
        Some(f) => f.to_uppercase().collect::<String>() + c.as_str(),
        None => String::new(),
    }
}

fn angle_row(ui: &mut Ui, icon: &str, label: &str, value: &mut f32, max: f32, enabled: bool, tip: &str) -> bool {
    let mut changed = false;
    ui.add_enabled_ui(enabled, |ui| {
        ui.horizontal(|ui| {
            ui.label(RichText::new(icon).size(16.0).color(WEAK)).on_hover_text(tip);
            ui.add_sized(Vec2::new(34.0, 20.0), egui::Label::new(RichText::new(label).size(13.0)));
            ui.spacing_mut().slider_width = (ui.available_width() - 26.0 - 80.0).max(60.0);
            let r = ui
                .add(egui::Slider::new(value, -max..=max).step_by(0.1).fixed_decimals(1).suffix("°"))
                .on_hover_text(tip);
            changed |= r.changed();
            changed |= clip::number_menu(&r, value, -max as f64..=max as f64, 1);
            let reset = egui::Button::new(RichText::new(ic::ARROW_COUNTER_CLOCKWISE).size(14.0)).frame(false);
            if ui.add_enabled(value.abs() > 1e-3, reset).on_hover_text("Reset").clicked() {
                *value = 0.0;
                changed = true;
            }
        });
    });
    changed
}

/// One color slider: label, slider with signed value, right-click copy/paste, reset.
fn grade_row(ui: &mut Ui, label: &str, tip: &str, v: &mut f32, range: std::ops::RangeInclusive<f32>, enabled: bool) -> bool {
    let mut changed = false;
    ui.add_enabled_ui(enabled, |ui| {
        ui.horizontal(|ui| {
            ui.allocate_ui_with_layout(Vec2::new(84.0, 20.0), Layout::left_to_right(Align::Center), |ui| {
                ui.set_min_width(84.0);
                ui.label(RichText::new(label).size(12.5).color(WEAK)).on_hover_text(tip);
            });
            ui.spacing_mut().slider_width = (ui.available_width() - 26.0 - 64.0).max(60.0);
            let (lo, hi) = (*range.start() as f64, *range.end() as f64);
            let signed = lo < 0.0;
            let r = ui
                .add(
                    egui::Slider::new(v, range)
                        .step_by(1.0)
                        .trailing_fill(!signed)
                        .custom_formatter(move |n, _| if signed && n > 0.0 { format!("+{n:.0}") } else { format!("{n:.0}") })
                        .custom_parser(|t| t.trim().trim_start_matches('+').replace(',', ".").parse::<f64>().ok()),
                )
                .on_hover_text(format!("{tip}. Double-click to reset."));
            changed |= r.changed();
            changed |= clip::number_menu(&r, v, lo..=hi, 0);
            if r.double_clicked() {
                *v = 0.0;
                changed = true;
            }
            let reset = egui::Button::new(RichText::new(ic::ARROW_COUNTER_CLOCKWISE).size(13.0)).frame(false);
            if ui.add_enabled(v.abs() > 1e-3, reset).on_hover_text("Reset").clicked() {
                *v = 0.0;
                changed = true;
            }
        });
    });
    changed
}

fn gpano_editor(ui: &mut Ui, g: &mut GPano) {
    egui::Grid::new("gpano_grid").num_columns(2).spacing([10.0, 6.0]).show(ui, |ui| {
        let lbl = |ui: &mut Ui, t: &str, tip: &str| {
            ui.label(RichText::new(t).size(12.5).color(WEAK)).on_hover_text(tip);
        };
        lbl(ui, "Projection", "ProjectionType");
        ui.label(RichText::new(&g.projection).size(12.5));
        ui.end_row();
        lbl(ui, "Panorama viewer", "UsePanoramaViewer");
        ui.checkbox(&mut g.use_viewer, "");
        ui.end_row();
        for (name, tip, v) in [
            ("Full width", "FullPanoWidthPixels", &mut g.full_w),
            ("Full height", "FullPanoHeightPixels", &mut g.full_h),
            ("Image width", "CroppedAreaImageWidthPixels", &mut g.crop_w),
            ("Image height", "CroppedAreaImageHeightPixels", &mut g.crop_h),
            ("Crop left", "CroppedAreaLeftPixels", &mut g.crop_left),
            ("Crop top", "CroppedAreaTopPixels", &mut g.crop_top),
        ] {
            lbl(ui, name, tip);
            let r = ui.add(egui::DragValue::new(v).range(0..=200_000).suffix(" px"));
            clip::number_menu(&r, v, 0.0..=200_000.0, 0);
            ui.end_row();
        }
        let opt = |ui: &mut Ui, name: &str, tip: &str, v: &mut Option<f64>, range: std::ops::RangeInclusive<f64>| {
            ui.label(RichText::new(name).size(12.5).color(WEAK)).on_hover_text(tip);
            ui.horizontal(|ui| {
                let mut on = v.is_some();
                if ui.checkbox(&mut on, "").changed() {
                    *v = if on { Some(0.0) } else { None };
                }
                if let Some(x) = v {
                    let r = ui.add(egui::DragValue::new(x).range(range.clone()).speed(0.5).fixed_decimals(1).suffix("°"));
                    clip::number_menu(&r, x, range, 1);
                }
            });
            ui.end_row();
        };
        opt(
            ui,
            "Compass heading",
            "PoseHeadingDegrees – compass direction of the image center. Some sites also use it as the starting direction.",
            &mut g.pose_heading,
            0.0..=359.9,
        );
        opt(ui, "Pose pitch", "PosePitchDegrees", &mut g.pose_pitch, -90.0..=90.0);
        opt(ui, "Pose roll", "PoseRollDegrees", &mut g.pose_roll, -180.0..=180.0);
        opt(ui, "Start heading", "InitialViewHeadingDegrees", &mut g.init_heading, 0.0..=359.0);
        opt(ui, "Start tilt", "InitialViewPitchDegrees", &mut g.init_pitch, -90.0..=90.0);
        opt(ui, "Start zoom", "InitialHorizontalFOVDegrees", &mut g.init_fov, 10.0..=150.0);
    });
}

/// Checks a saved copy against the open document.
fn verify_copy(path: &Path, doc: &Doc) -> Result<Doc, String> {
    let saved = load(path.to_path_buf())?;
    if (saved.w, saved.h) != (doc.w, doc.h) {
        return Err(format!("size changed to {} × {}", saved.w, saved.h));
    }
    // Unrelated metadata must survive: the comment segment and the other XMP properties.
    let comments = |j: &Jpeg| j.head.iter().filter(|s| s.marker == 0xFE).map(|s| s.data.clone()).collect::<Vec<_>>();
    if comments(&saved.jpeg) != comments(&doc.jpeg) {
        return Err("a comment segment was lost".into());
    }
    if let Some(x) = &doc.xmp {
        if x.contains("xmp:Rating=\"4\"") && !saved.xmp.as_deref().unwrap_or("").contains("xmp:Rating=\"4\"") {
            return Err("the rating in the XMP was lost".into());
        }
    }
    Ok(saved)
}

impl App {
    /// Drives `--screenshot` and `--self-test`. Runs once per frame after drawing.
    fn auto_tick(&mut self, ctx: &egui::Context) {
        let Some(mut a) = self.auto.take() else { return };
        a.frame += 1;
        a.phase_frame += 1;
        ctx.request_repaint();
        let ready = self.doc.is_some() && self.job.is_none() && self.develop.is_none();
        // RAW development takes a while: allow up to five minutes before giving up.
        let limit = if self.develop.is_some() { 30_000 } else { 900 };
        match a.kind.clone() {
            auto::Kind::Screenshot(path) => {
                // PANO360_SCREENSHOT_SCENE=retouch (or retouch_ai / retouch_small): the Retouch card
                // with the nadir marked and, for retouch_ai / retouch_small, that AI method selected.
                let scene = std::env::var("PANO360_SCREENSHOT_SCENE").unwrap_or_default();
                if ready && a.phase == 0 && a.frame >= 10 && (scene == "retouch" || scene == "retouch_ai" || scene == "retouch_small") {
                    a.phase = 1;
                    let f = &mut self.settings.folds;
                    (f.view, f.meta, f.start, f.recenter) = (false, false, false, false);
                    f.retouch = true;
                    self.look_down(ctx.input(|i| i.time));
                    self.rt.tool = retouch_ui::Tool::Mark;
                    self.rt.nadir_deg = 14.0;
                    if scene == "retouch_ai" {
                        self.rt.method_choice = Some(retouch::Method::Ai);
                    } else if scene == "retouch_small" {
                        self.rt.method_choice = Some(retouch::Method::AiSmall);
                    }
                    self.mark_nadir();
                    let c = self.frame_rect(self.viewer_rect).center();
                    a.pointer_move(c + Vec2::new(260.0, 120.0));
                }
                if !a.shot_requested && ((ready && a.frame >= 120) || a.frame >= limit) {
                    a.request_screenshot(ctx, path);
                } else if a.shot_requested && a.shot_finished() && !a.finished {
                    if let Some(e) = a.shot_error.lock().unwrap().take() {
                        eprintln!("screenshot failed: {e}");
                    }
                    a.finished = true;
                }
            }
            auto::Kind::SelfTest(path) => {
                if !a.finished {
                    self.self_test_step(ctx, &mut a);
                    let limit = if a.phase >= 19 { 40_000 } else { 3000 };
                    if a.frame > limit && !a.finished {
                        a.record("timeout", false, format!("stopped in phase {} after {} frames", a.phase, a.frame));
                        a.finished = true;
                    }
                    if a.finished {
                        let _ = std::fs::create_dir_all(path.parent().unwrap_or(Path::new(".")));
                        a.write_report(&path);
                    }
                }
            }
        }
        if a.finished {
            self.allow_close = true;
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
        self.auto = Some(a);
    }

    fn self_test_step(&mut self, ctx: &egui::Context, a: &mut Auto) {
        let ready = self.doc.is_some() && self.job.is_none();
        let work = a.work_dir.clone();
        let saved_ok = |app: &App| matches!(app.last_save, Some(Ok(_)));
        match a.phase {
            // Wait for the panorama, then hold the right arrow key.
            0 => {
                if ready && a.phase_frame >= 5 {
                    a.mark = self.yaw;
                    a.key(Key::ArrowRight, true);
                    a.next_phase();
                } else if a.frame > 900 {
                    a.record("move", false, format!("no panorama loaded: {}", self.load_error.clone().unwrap_or_default()));
                    a.finished = true;
                }
            }
            1 => {
                if a.phase_frame >= 40 {
                    a.key(Key::ArrowRight, false);
                    a.next_phase();
                }
            }
            // Measure the key turn, then drag the view to the left with the mouse.
            2 => {
                if a.phase_frame >= 3 {
                    let key_turn = wrap180(self.yaw - a.mark);
                    a.record("move: arrow keys", key_turn > 1.0, format!("holding → turned the view {key_turn:.1}°"));
                    let c = self.viewer_rect.center();
                    a.pointer_move(c);
                    a.pointer_button(c, true);
                    a.mark = self.yaw;
                    a.next_phase();
                }
            }
            3 => {
                let c = self.viewer_rect.center();
                let k = a.phase_frame.min(20) as f32;
                let p = c - Vec2::new(10.0 * k, 0.0);
                a.pointer_move(p);
                if a.phase_frame >= 20 {
                    a.pointer_button(p, false);
                    a.next_phase();
                }
            }
            4 => {
                if a.phase_frame >= 2 {
                    let drag_turn = wrap180(self.yaw - a.mark);
                    // Dragging left looks right (yaw grows).
                    let ok = drag_turn > 5.0;
                    let key_ok = a.steps.iter().any(|s| s.step == "move: arrow keys" && s.passed);
                    a.record("move", ok && key_ok, format!("mouse drag of 200 px turned the view {drag_turn:.1}° (yaw now {:.1}°, view {:.0} × {:.0} pt)", wrap360(self.yaw as f64), self.viewer_rect.width(), self.viewer_rect.height()));
                    a.tap(Key::F);
                    a.next_phase();
                }
            }
            5 => {
                if a.phase_frame >= 4 {
                    a.mark = if self.mode == Mode::Flat { 1.0 } else { 0.0 };
                    a.tap(Key::F);
                    a.next_phase();
                }
            }
            // Flat/360 toggle, the on-screen information, then a lossless metadata save.
            6 => {
                if a.phase_frame >= 4 {
                    let ok = a.mark == 1.0 && self.mode == Mode::Sphere;
                    a.record("flat view", ok, "F switched to the flat view and back to 360°");
                    let h = self.hud;
                    let mut drawn = Vec::new();
                    let mut missing = Vec::new();
                    for (on, name) in [
                        (h.file_name, "file name"),
                        (h.view_readout, "heading/tilt/zoom readout"),
                        (h.metadata_card, "360° metadata card"),
                        (h.start_view_card, "starting view card"),
                        (h.recenter_card, "recenter & level card"),
                        (h.save_section, "save section"),
                        (h.view_card, "view card (direction, lens, frame)"),
                        (h.color_card, "color card"),
                        (h.streetview_card, "Street View card"),
                        (h.retouch_card, "retouch card"),
                    ] {
                        if on { drawn.push(name) } else { missing.push(name) }
                    }
                    let detail = if missing.is_empty() {
                        format!("drawn: {}", drawn.join(", "))
                    } else {
                        format!("missing: {}", missing.join(", "))
                    };
                    a.record("hud", missing.is_empty(), detail);

                    let _ = std::fs::create_dir_all(&work);
                    self.add_or_repair();
                    self.use_current_view();
                    self.start_save(ctx, work.join("selftest-lossless.jpg"));
                    a.next_phase();
                }
            }
            7 => {
                if self.job.is_none() && self.last_save.is_some() {
                    let doc = self.doc.as_ref().unwrap();
                    let res = match &self.last_save {
                        Some(Ok(p)) => verify_copy(p, doc).and_then(|s| {
                            if s.jpeg.rest != doc.jpeg.rest {
                                return Err("image data changed".into());
                            }
                            if s.status() != Status::Ok {
                                return Err("tags still incomplete".into());
                            }
                            let g = s.repaired();
                            Ok(format!(
                                "tags added, start view heading {:.0}° stored, image data byte-identical, rating and comment kept",
                                g.init_heading.unwrap_or(-1.0)
                            ))
                        }),
                        Some(Err(e)) => Err(e.clone()),
                        None => Err("no result".into()),
                    };
                    a.record("save lossless", res.is_ok(), res.unwrap_or_else(|e| e));
                    self.reset_edits();
                    self.e_yaw = 90.0;
                    self.settings.same_as_original = true;
                    self.start_save(ctx, work.join("selftest-turned.jpg"));
                    a.next_phase();
                }
            }
            8 => {
                if self.job.is_none() && self.last_save.is_some() {
                    let doc = self.doc.as_ref().unwrap();
                    let res = match &self.last_save {
                        Some(Ok(p)) => verify_copy(p, doc).and_then(|s| {
                            if s.src_info.luma != doc.src_info.luma || s.src_info.sampling != doc.src_info.sampling {
                                return Err("compression differs from the original".into());
                            }
                            // Output column 0 must show source column w/4 (90° of 360°).
                            let (w, h) = (doc.w as usize, doc.h as usize);
                            let a0 = &doc.pano.levels[0].rgb;
                            let b0 = &s.pano.levels[0].rgb;
                            let mut diff = 0u64;
                            for y in 0..h {
                                for c in 0..3 {
                                    diff += (a0[(y * w + w / 4) * 3 + c] as i64 - b0[(y * w) * 3 + c] as i64).unsigned_abs();
                                }
                            }
                            let mean = diff as f64 / (h * 3) as f64;
                            if mean > 8.0 {
                                return Err(format!("columns not shifted as expected (mean difference {mean:.1})"));
                            }
                            Ok(format!(
                                "turned 90°, re-encoded with the original's tables (≈Q{} {}), column shift exact (mean diff {mean:.1})",
                                s.src_info.quality.unwrap_or(0),
                                s.src_info.subsampling_label()
                            ))
                        }),
                        Some(Err(e)) => Err(e.clone()),
                        None => Err("no result".into()),
                    };
                    a.record("save re-encoded", res.is_ok(), res.unwrap_or_else(|e| e));
                    self.reset_edits();
                    self.e_roll = 4.0;
                    self.settings.same_as_original = false;
                    self.settings.quality = 85;
                    self.settings.full_color = false;
                    self.start_save(ctx, work.join("selftest-leveled.jpg"));
                    a.next_phase();
                }
            }
            9 => {
                if self.job.is_none() && self.last_save.is_some() {
                    let doc = self.doc.as_ref().unwrap();
                    let ok_save = saved_ok(self);
                    let res = match &self.last_save {
                        Some(Ok(p)) => verify_copy(p, doc).and_then(|s| {
                            let q = s.src_info.quality.unwrap_or(0);
                            if q.abs_diff(85) > 1 || s.src_info.sampling != (2, 2) {
                                return Err(format!("expected quality 85 4:2:0, got ≈{q} {}", s.src_info.subsampling_label()));
                            }
                            Ok(format!("rolled 4°, re-encoded at custom quality ≈{q} {}", s.src_info.subsampling_label()))
                        }),
                        Some(Err(e)) => Err(e.clone()),
                        None => Err("no result".into()),
                    };
                    a.record("level + custom quality", res.is_ok() && ok_save, res.unwrap_or_else(|e| e));
                    self.reset_edits();
                    self.settings = Settings::default();
                    // Lens: switch to tiny planet with the "4" key, as a person would.
                    a.tap(Key::Num4);
                    a.next_phase();
                }
            }
            10 => {
                if a.phase_frame >= 4 {
                    let planet = self.active_lens() == Some(3);
                    let drawn = self.last_key.map(|k| k.view[3] == self.dist && k.view[1] == self.pitch).unwrap_or(false);
                    // Zooming in grows the planet (narrower view, same lens); zooming out shrinks it.
                    let (f0, d0) = (self.fov, self.dist);
                    self.zoom(0.9);
                    let grows = self.fov < f0 && self.dist == d0;
                    let f_in = self.fov;
                    self.apply_lens(3);
                    self.zoom(1.1);
                    let shrinks = self.dist > d0 && self.fov == f0;
                    self.apply_lens(3);
                    // Named looks and the crystal ball (black around the whole sphere).
                    let named_planet = self.lens_look().0 == "Tiny planet";
                    self.pitch = -self.pitch;
                    let named_hole = self.lens_look().0 == "Rabbit hole";
                    self.pitch = -self.pitch;
                    let ball = self.doc.as_ref().map(|d| {
                        let m = render::view_matrix(self.yaw, self.pitch);
                        let px = d.pano.render_perspective(64, 64, 150.0, 1.04, &m, false, None);
                        px[0] == render::BACKGROUND && px[32 * 64 + 32] != render::BACKGROUND && px[32 * 64 + 4] != render::BACKGROUND
                    }) == Some(true);
                    let ok = planet && drawn && grows && shrinks && named_planet && named_hole && ball;
                    a.record(
                        "lens",
                        ok,
                        format!(
                            "key 4 → tiny planet (field of view {:.0}°, distortion {:.2}, tilt {:.1}°), rendered; zoom in narrowed the view to {:.0}° with the same lens, zoom out bent it further; looks named (tiny planet / rabbit hole); crystal ball 150°/1.04 floats on black",
                            f0, d0, self.pitch, f_in
                        ),
                    );
                    // Export a square flat photo of this view.
                    self.settings.aspect = Aspect::R1x1;
                    let _ = std::fs::create_dir_all(&work);
                    self.start_flat_export(ctx, work.join("selftest-view.jpg"), 640, 640);
                    a.next_phase();
                }
            }
            11 => {
                if self.job.is_none() && self.last_export.is_some() {
                    let res = match &self.last_export {
                        Some(Ok(p)) => load(p.clone()).and_then(|e| {
                            if (e.w, e.h) != (640, 640) {
                                return Err(format!("exported {} × {} instead of 640 × 640", e.w, e.h));
                            }
                            if e.found.any() {
                                return Err("flat export carries 360° tags".into());
                            }
                            let px = &e.pano.levels[0].rgb;
                            let mean = px.iter().map(|&v| v as f64).sum::<f64>() / px.len() as f64;
                            let var = px.iter().map(|&v| (v as f64 - mean).powi(2)).sum::<f64>() / px.len() as f64;
                            if var < 100.0 {
                                return Err("exported picture is blank".into());
                            }
                            // The center of a tiny planet looks straight down: the ground color of the demo.
                            let c = (320 * 640 + 320) * 3;
                            let (r, g, b) = (px[c] as i32, px[c + 1] as i32, px[c + 2] as i32);
                            let ground = |x: usize, y: usize| {
                                let i = (y * 640 + x) * 3;
                                (px[i + 1] as i32) > (px[i + 2] as i32) && (px[i] as i32) < 160
                            };
                            if !ground(320, 320) {
                                return Err(format!("center is rgb({r},{g},{b}), expected ground"));
                            }
                            // Like Insta360: a small planet, sky all around it up to the frame edges. The
                            // horizon is where the pale far meadow meets the dark hills, searched from the
                            // edge inwards in 16 directions.
                            let meadow = |x: usize, y: usize| {
                                let i = (y * 640 + x) * 3;
                                let (r, g, b) = (px[i] as i32, px[i + 1] as i32, px[i + 2] as i32);
                                r > 90 && g > b + 15 && b < 130
                            };
                            let mut radii: Vec<i32> = (0..16)
                                .map(|k| {
                                    let (sin, cos) = (k as f32 * std::f32::consts::TAU / 16.0).sin_cos();
                                    let at = |v: f32, d: i32| (320.0 + v * d as f32).round() as usize;
                                    (1..310).rev().find(|&d| meadow(at(cos, d), at(sin, d))).unwrap_or(0)
                                })
                                .collect();
                            radii.sort_unstable();
                            let planet_r = radii[8];
                            // Lens model prediction (matches the reference proportions, see render tests).
                            let expected = render::planet_horizon_ratio(150.0, 0.95) * 320.0;
                            if (planet_r as f32 - expected).abs() > 12.0 {
                                return Err(format!("planet radius {planet_r} px of 320, expected {expected:.0}"));
                            }
                            for (x, y) in [(320, 6), (6, 320), (633, 320), (320, 633), (12, 12), (627, 627)] {
                                let i = (y * 640 + x) * 3;
                                let (r, g, b) = (px[i] as i32, px[i + 1] as i32, px[i + 2] as i32);
                                if b < 120 || b + 20 < r {
                                    return Err(format!("frame edge at ({x},{y}) is rgb({r},{g},{b}), expected sky"));
                                }
                            }
                            Ok(format!(
                                "1:1 tiny planet exported at 640 × 640: ground in the center, planet radius {planet_r} px of 320 with sky up to every edge, no 360° tags (contrast σ {:.0})",
                                var.sqrt()
                            ))
                        }),
                        Some(Err(e)) => Err(e.clone()),
                        None => Err("no result".into()),
                    };
                    a.record("export", res.is_ok(), res.unwrap_or_else(|e| e));
                    // Street View: what the card reports for the demo (has GPS, no 360° tags, not signed in).
                    let sv_res = (|| -> Result<String, String> {
                        let doc = self.doc.as_ref().ok_or("no photo")?;
                        let (lat, lng) = doc.photo.gps.ok_or("GPS not read from EXIF")?;
                        if (lat - crate::demo::DEMO_GPS.0).abs() > 1e-4 || (lng - crate::demo::DEMO_GPS.1).abs() > 1e-4 {
                            return Err(format!("GPS read as {lat}, {lng}"));
                        }
                        let checks = self.sv_checks();
                        let has = |st: Check, start: &str| checks.iter().any(|c| c.0 == st && c.1.starts_with(start));
                        if !(has(Check::Ok, "Location") && has(Check::Ok, "Compass heading") && has(Check::Ok, "Taken") && has(Check::Block, "360° tags")) {
                            return Err("checklist does not match the demo photo".into());
                        }
                        if self.sv.account.signed_in() {
                            return Err("self-test must not use a Google account".into());
                        }
                        self.add_or_repair();
                        let unsaved = self.sv_checks().iter().any(|c| c.0 == Check::Block && c.1 == "Unsaved changes");
                        self.reset_edits();
                        if !unsaved {
                            return Err("unsaved changes not reported".into());
                        }
                        // The ID Google returns is written into a copy of the photo (as after an upload).
                        let doc = self.doc.as_ref().ok_or("no photo")?;
                        let copy = std::env::temp_dir().join("pano360-auto").join("pano360-svmark.jpg");
                        std::fs::copy(&doc.path, &copy).map_err(|e| e.to_string())?;
                        let m = svmark::Marker {
                            photo_id: "CAoSSelfTestPhotoId".into(),
                            share_link: "https://www.google.com/maps/@?api=1&map_action=pano&pano=CAoSSelfTest".into(),
                            published_at: svmark::rfc3339_utc(1_798_000_000),
                        };
                        svmark::write_file(&copy, &m, false)?;
                        let marked = load(copy.clone())?;
                        let _ = std::fs::remove_file(&copy);
                        if marked.sv_mark.as_ref() != Some(&m) {
                            return Err("Street View ID not read back from the file".into());
                        }
                        if marked.jpeg.rest != doc.jpeg.rest || marked.photo.gps != doc.photo.gps {
                            return Err("writing the Street View ID changed image data or EXIF".into());
                        }
                        if !marked.xmp.as_deref().unwrap_or("").contains("xmp:Rating=\"4\"") {
                            return Err("writing the Street View ID dropped other XMP tags".into());
                        }
                        let orig = self.doc.replace(marked);
                        let flagged = self.sv_checks().iter().any(|c| c.0 == Check::Warn && c.1 == "Already on Street View");
                        self.doc = orig;
                        if !flagged {
                            return Err("published photo not recognized from its metadata".into());
                        }
                        Ok(format!("GPS {lat:.4}, {lng:.4}, heading and date read; blocks on missing tags and unsaved changes; no upload without sign-in; Street View ID saved into the file losslessly and recognized"))
                    })();
                    a.record("street view checks", sv_res.is_ok(), sv_res.unwrap_or_else(|e| e));
                    self.settings = Settings::default();
                    self.reset_view();
                    let done: Vec<_> = a
                        .steps
                        .iter()
                        .filter(|s| s.step.starts_with("save") || s.step.starts_with("level") || s.step == "export")
                        .cloned()
                        .collect();
                    let all = done.len() == 4 && done.iter().all(|s| s.passed);
                    a.record(
                        "act",
                        all,
                        format!(
                            "{} of 4 verified: lossless tags + start view, 90° turn, 4° level, flat view export",
                            done.iter().filter(|s| s.passed).count()
                        ),
                    );
                    // Undo/redo: two edits, then Ctrl+Z / Ctrl+Y as a person would press them.
                    self.reset_edits();
                    self.clear_history();
                    self.e_yaw = 10.0;
                    a.mark = 0.0;
                    a.next_phase();
                }
            }
            12 => {
                if a.phase_frame >= 2 {
                    self.e_roll = 3.0;
                    a.next_phase();
                }
            }
            13 => {
                if a.phase_frame >= 2 {
                    a.tap_ctrl(Key::Z);
                    a.next_phase();
                }
            }
            14 => {
                if a.phase_frame >= 2 {
                    // One step back: the roll is gone, the turn stays.
                    if self.e_roll == 0.0 && self.e_yaw == 10.0 && self.can_redo() {
                        a.mark += 1.0;
                    }
                    a.tap_ctrl(Key::Y);
                    a.next_phase();
                }
            }
            15 => {
                if a.phase_frame >= 2 {
                    if self.e_roll == 3.0 && self.e_yaw == 10.0 {
                        a.mark += 1.0;
                    }
                    a.tap_ctrl(Key::Z);
                    a.next_phase();
                }
            }
            16 => {
                if a.phase_frame >= 2 {
                    a.tap_ctrl(Key::Z);
                    a.next_phase();
                }
            }
            17 => {
                if a.phase_frame >= 2 {
                    let back_to_start = !self.dirty() && !self.can_undo();
                    let ok = a.mark == 2.0 && back_to_start;
                    a.record(
                        "undo/redo",
                        ok,
                        format!(
                            "turn 10° then roll 3°; Ctrl+Z removed the roll, Ctrl+Y brought it back, two more Ctrl+Z left no changes ({} of 3 checks)",
                            a.mark as u32 + back_to_start as u32
                        ),
                    );
                    self.clear_history();
                    // Color grade: woodland preset, saved as a copy and compared with the preview transform.
                    let preset = grade::presets()[1].grade;
                    let mut bypassed = preset;
                    bypassed.enhance_on = false;
                    bypassed.adjust_on = false;
                    a.mark = if bypassed.is_identity() { 1.0 } else { 0.0 };
                    self.grade = preset;
                    let _ = std::fs::create_dir_all(&work);
                    self.start_save(ctx, work.join("selftest-graded.jpg"));
                    a.next_phase();
                }
            }
            18 => {
                if self.job.is_none() && self.last_save.is_some() {
                    let doc = self.doc.as_ref().unwrap();
                    let res = match &self.last_save {
                        Some(Ok(p)) => verify_copy(p, doc).and_then(|s| {
                            if (s.w, s.h) != (doc.w, doc.h) {
                                return Err(format!("graded copy is {} × {}", s.w, s.h));
                            }
                            if a.mark != 1.0 {
                                return Err("bypassing both groups is not neutral".into());
                            }
                            let prep = grade::presets()[1].grade.prepare().ok_or("preset is neutral")?;
                            let (src, out) = (&doc.pano.levels[0].rgb, &s.pano.levels[0].rgb);
                            let (mut diff, mut l_in, mut l_out) = (0u64, 0u64, 0u64);
                            let n = src.len() / 3;
                            for i in (0..n).step_by(7) {
                                let e = prep.apply([src[i * 3], src[i * 3 + 1], src[i * 3 + 2]]);
                                for c in 0..3 {
                                    diff += (e[c] as i64 - out[i * 3 + c] as i64).unsigned_abs();
                                    l_in += src[i * 3 + c] as u64;
                                    l_out += out[i * 3 + c] as u64;
                                }
                            }
                            let samples = n.div_ceil(7) as f64 * 3.0;
                            let mean = diff as f64 / samples;
                            if mean > 4.0 {
                                return Err(format!("saved colors differ from the preview transform by {mean:.1} on average"));
                            }
                            if l_out <= l_in {
                                return Err("preset did not brighten the picture".into());
                            }
                            Ok(format!(
                                "woodland preset saved as a copy: same size {} × {}, matches the preview transform (mean difference {mean:.1} after JPEG), brighter (mean {:.0} → {:.0}), rating and comment kept; bypassing both groups is neutral",
                                s.w,
                                s.h,
                                l_in as f64 / samples,
                                l_out as f64 / samples
                            ))
                        }),
                        Some(Err(e)) => Err(e.clone()),
                        None => Err("no result".into()),
                    };
                    a.record("color grade", res.is_ok(), res.unwrap_or_else(|e| e));
                    // LUT: save the preset as a .cube, load it back as a look and compare.
                    let res = (|| -> Result<String, String> {
                        let prep = grade::presets()[1].grade.prepare().ok_or("preset is neutral")?;
                        let path = work.join("selftest-woodland.cube");
                        std::fs::write(&path, prep.to_cube("selftest-woodland")).map_err(|e| e.to_string())?;
                        self.grade = Grade::default();
                        let name = self.load_lut_file(&path)?;
                        let look = self.grade.prepare().ok_or("loaded look is neutral")?;
                        let src = &self.doc.as_ref().ok_or("no photo")?.pano.levels[0].rgb;
                        let (mut sum, mut max, mut n) = (0u64, 0u8, 0u64);
                        for px in src.chunks_exact(3).step_by(5) {
                            let (e, o) = (prep.apply([px[0], px[1], px[2]]), look.apply([px[0], px[1], px[2]]));
                            for c in 0..3 {
                                let d = e[c].abs_diff(o[c]);
                                sum += d as u64;
                                max = max.max(d);
                                n += 1;
                            }
                        }
                        let mean = sum as f64 / n.max(1) as f64;
                        if mean > 1.0 || max > 8 {
                            return Err(format!("look from the saved .cube differs from the grade: mean {mean:.2}, max {max} levels"));
                        }
                        Ok(format!("woodland grade saved as .cube and loaded back as a look ({name}): mean difference {mean:.2}, max {max} levels"))
                    })();
                    a.record("color lut", res.is_ok(), res.unwrap_or_else(|e| e));
                    self.reset_edits();
                    self.clear_history();
                    // Retouch: remove the demo's tripod spot, clone, undo, save.
                    a.phase = 40;
                    a.phase_frame = 0;
                }
            }
            40..=53 => self.self_test_retouch(ctx, a),
            19 => {
                let Some((p, _, _)) = a.raw.clone() else { a.finished = true; return };
                let hash = sha256_file(&p);
                a.raw = Some((p.clone(), hash, false));
                self.request(ctx, Action::Open(p));
                if self.develop.is_none() {
                    a.record("raw dng", false, format!("development did not start: {}", self.load_error.clone().unwrap_or_default()));
                    a.finished = true;
                } else {
                    a.next_phase();
                }
            }
            20 => {
                let preview = self.doc.as_ref().and_then(|d| d.raw.as_ref()).map(|r| !r.full).unwrap_or(false);
                if let Some(r) = a.raw.as_mut() {
                    r.2 |= preview && self.develop.is_some();
                }
                if self.develop.is_none() {
                    let want = a.raw.as_ref().and_then(|r| x5::quick_check(&r.0).ok()).map(|l| l.out_w as u32);
                    let ok = self.doc.as_ref().map(|d| d.raw.as_ref().map(|r| r.full).unwrap_or(false) && Some(d.w) == want).unwrap_or(false);
                    if !ok {
                        a.record("raw dng", false, format!("no developed panorama: {}", self.load_error.clone().unwrap_or_default()));
                        a.finished = true;
                    } else {
                        a.phase = 22;
                        a.phase_frame = 0;
                    }
                }
            }
            21 => {
                if self.job.is_none() && self.last_save.is_some() {
                    let (dng, hash, saw_preview) = a.raw.clone().unwrap_or_default();
                    let res = match self.last_save.clone() {
                        Some(Ok(out)) => (|| -> Result<String, String> {
                            let bytes = std::fs::read(&out).map_err(|e| e.to_string())?;
                            let j = Jpeg::parse(&bytes)?;
                            let img = image::load_from_memory(&bytes).map_err(|e| e.to_string())?;
                            let layout = x5::quick_check(&dng)?;
                            if (img.width(), img.height()) != (layout.out_w as u32, layout.out_w as u32 / 2) {
                                return Err(format!("saved {} × {} instead of {} × {}", img.width(), img.height(), layout.out_w, layout.out_w / 2));
                            }
                            let g = gpano::read(j.xmp().as_deref());
                            if !GPano::repaired(&g, img.width(), img.height()).is_full_sphere() || g.projection.as_deref() != Some("equirectangular") {
                                return Err("saved file lacks full-sphere 360° tags".into());
                            }
                            let model = layout.camera.as_bytes();
                            let exif_ok = j.head.iter().any(|s| s.marker == 0xE1 && s.data.starts_with(b"Exif") && s.data.windows(model.len()).any(|w| w == model));
                            if !exif_ok {
                                return Err("saved file lacks the camera EXIF".into());
                            }
                            if sha256_file(&dng) != hash {
                                return Err("the DNG changed".into());
                            }
                            let leftovers = std::fs::read_dir(rawjob::jobs_dir())
                                .map(|rd| rd.flatten().filter(|e| e.file_name().to_string_lossy().starts_with(&format!("{}-", std::process::id()))).count())
                                .unwrap_or(0);
                            if leftovers > 0 {
                                return Err(format!("{leftovers} work folder(s) left behind"));
                            }
                            if !saw_preview {
                                return Err("no quick preview was shown during development".into());
                            }
                            // Balanced 80 % is recorded in EXIF Software and applied exactly once.
                            let table = rawjob::Provenance { engine_version: rawengine::active().map(|e| e.version).unwrap_or_default(), profile_id: "natural", profile_revision: "x5-rt-1", layout: Some(layout), ..Default::default() }.balanced_table();
                            if let Ok(t) = table {
                                let label = rawjob::balanced_label(t, 80.0);
                                let exif = j.head.iter().find(|s| s.marker == 0xE1 && s.data.starts_with(b"Exif")).map(|s| s.data.clone()).unwrap_or_default();
                                if !exif.windows(label.len()).any(|w| w == label.as_bytes()) {
                                    return Err(format!("EXIF Software lacks \"{label}\""));
                                }
                                let want = std::mem::take(&mut a.raw_expected);
                                let got = img.to_rgb8().into_raw();
                                let mean = if want.len() == got.len() && !got.is_empty() {
                                    want.iter().zip(&got).map(|(x, y)| x.abs_diff(*y) as u64).sum::<u64>() as f64 / got.len() as f64
                                } else {
                                    f64::MAX
                                };
                                if mean > 1.5 {
                                    return Err(format!("saved pixels differ from Natural + Balanced 80 % applied once (mean {mean:.2} levels)"));
                                }
                                a.raw_notes.push(format!("saved with {label} applied once (mean difference {mean:.2} levels after JPEG)"));
                            }
                            let reopened = self.doc.as_ref().map(|d| d.raw.is_none() && d.path == out).unwrap_or(false);
                            let hint = matches!(&self.developed_from, Some((j, d)) if j == &out && d == &dng);
                            if !reopened || !hint {
                                return Err("after saving, the JPEG did not open as a normal photo with the reopen-the-DNG hint".into());
                            }
                            Ok(format!(
                                "{} developed (quick preview first), saved as {} × {} JPEG with 360° tags and camera EXIF; DNG unchanged, work folder removed; {}",
                                file_name(&dng),
                                img.width(),
                                img.height(),
                                a.raw_notes.join("; ")
                            ))
                        })(),
                        Some(Err(e)) => Err(e),
                        None => Err("no result".into()),
                    };
                    a.record("raw dng", res.is_ok(), res.unwrap_or_else(|e| e));
                    // The photo check (INSP) follows.
                    a.phase = 30;
                    a.phase_frame = 0;
                }
            }
            22..=27 => self.self_test_raw_profiles(ctx, a),
            // One of the camera's own 360° photos (made here): opened, stitched without a RAW
            // engine, saved as a new JPEG and reopened as a normal photo.
            30 => {
                let p = work.join("pano360-insp-demo.insp");
                let bytes = rawjob::demo_insp();
                if bytes.is_empty() || std::fs::write(&p, &bytes).is_err() {
                    a.record("insp photo", false, "could not write the test photo");
                    a.finished = true;
                } else {
                    a.raw = Some((p.clone(), sha256_file(&p), false));
                    self.request(ctx, Action::Open(p));
                    a.next_phase();
                }
            }
            31 => {
                if self.develop.is_none() {
                    let stitched = self.doc.as_ref().and_then(|d| d.raw.as_ref()).map(|r| r.full && r.info.source_kind == x5::Format::Insp).unwrap_or(false);
                    let size = self.doc.as_ref().map(|d| d.w as usize) == Some(x5::ONE_X2_INSP.out_w);
                    if !(stitched && size) {
                        a.record("insp photo", false, format!("no stitched panorama: {}", self.load_error.clone().unwrap_or_default()));
                        a.finished = true;
                    } else if a.phase_frame >= 2 {
                        self.start_save(ctx, work.join("selftest-insp.jpg"));
                        a.next_phase();
                    }
                } else if a.phase_frame > 900 {
                    a.record("insp photo", false, "the photo was not stitched in time");
                    a.finished = true;
                }
            }
            32 => {
                if self.job.is_none() && self.last_save.is_some() {
                    let (src, hash, _) = a.raw.clone().unwrap_or_default();
                    let res = match self.last_save.clone() {
                        Some(Ok(out)) => (|| -> Result<String, String> {
                            let bytes = std::fs::read(&out).map_err(|e| e.to_string())?;
                            let j = Jpeg::parse(&bytes)?;
                            let img = image::load_from_memory(&bytes).map_err(|e| e.to_string())?;
                            if (img.width(), img.height()) != (6080, 3040) {
                                return Err(format!("saved {} × {} instead of 6080 × 3040", img.width(), img.height()));
                            }
                            let g = gpano::read(j.xmp().as_deref());
                            if !GPano::repaired(&g, img.width(), img.height()).is_full_sphere() || g.projection.as_deref() != Some("equirectangular") {
                                return Err("saved file lacks full-sphere 360° tags".into());
                            }
                            let exif = j.head.iter().find(|s| s.marker == 0xE1 && s.data.starts_with(b"Exif")).map(|s| s.data.clone()).unwrap_or_default();
                            if !exif.windows(15).any(|w| w == b"Insta360 ONE X2") || !exif.windows(14).any(|w| w == b"photo stitched") {
                                return Err("saved file lacks the camera EXIF or the stitched note".into());
                            }
                            if sha256_file(&src) != hash {
                                return Err("the photo changed".into());
                            }
                            let leftovers = std::fs::read_dir(rawjob::jobs_dir()).map(|rd| rd.flatten().count()).unwrap_or(0);
                            if leftovers > 0 {
                                return Err(format!("{leftovers} work folder(s) left behind"));
                            }
                            let reopened = self.doc.as_ref().map(|d| d.raw.is_none() && d.path == out).unwrap_or(false);
                            if !reopened || self.developed_from.is_some() {
                                return Err("after saving, the JPEG did not open as a normal photo".into());
                            }
                            Ok(format!("photo checked, stitched and saved as a 6080 × 3040 JPEG with 360° tags and camera EXIF without a RAW engine; photo unchanged; the saved JPEG reopened as a normal photo"))
                        })(),
                        Some(Err(e)) => Err(e),
                        None => Err("no result".into()),
                    };
                    a.record("insp photo", res.is_ok(), res.unwrap_or_else(|e| e));
                    a.finished = true;
                }
            }
            _ => a.finished = true,
        }
    }
}

impl eframe::App for App {
    fn raw_input_hook(&mut self, _ctx: &egui::Context, raw_input: &mut egui::RawInput) {
        if let Some(a) = &mut self.auto {
            // The window never takes focus during checks; treat it as focused so input is handled.
            raw_input.focused = true;
            // Ignore the real mouse: only scripted pointer events may drive the checks.
            raw_input.events.retain(|e| {
                !matches!(
                    e,
                    egui::Event::PointerMoved(_)
                        | egui::Event::MouseMoved(_)
                        | egui::Event::PointerButton { .. }
                        | egui::Event::PointerGone
                        | egui::Event::MouseWheel { .. }
                        | egui::Event::Touch { .. }
                )
            });
            if std::mem::take(&mut a.release_ctrl) {
                raw_input.events.push(egui::Event::ModifiersChanged(egui::Modifiers::NONE));
            }
            if a.alt != a.alt_sent {
                a.alt_sent = a.alt;
                raw_input.events.push(egui::Event::ModifiersChanged(if a.alt { egui::Modifiers::ALT } else { egui::Modifiers::NONE }));
            }
            raw_input.events.append(&mut a.events);
            if std::mem::take(&mut a.ctrl) {
                a.release_ctrl = true;
            }
        }
    }

    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        if self.auto.is_some() && ctx.content_rect().width() < 900.0 {
            // Windows may start a background window minimised (e.g. while the screen is locked):
            // restore the normal size so the checks measure a real layout.
            ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
            ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(Vec2::new(1280.0, 760.0)));
        }
        self.hud = HudSeen::default();
        self.poll_job(&ctx);
        self.poll_develop(&ctx);
        self.poll_switch(&ctx);
        self.poll_install(&ctx);
        self.sv_poll(&ctx);
        self.retouch_sync(&ctx);
        self.track_history(&ctx);
        self.handle_global_input(&ctx);

        let bar = |m: Margin| egui::Frame::new().fill(theme::PANEL).inner_margin(m).stroke(Stroke::new(1.0, BORDER));
        egui::Panel::top("top_bar").frame(bar(Margin::symmetric(8, 0))).exact_size(50.0).show(ui, |ui| self.top_bar(ui));
        egui::Panel::bottom("status_bar").frame(bar(Margin::symmetric(8, 0))).exact_size(28.0).show(ui, |ui| self.status_bar(ui));
        if self.settings.show_panel {
            egui::Panel::right("side")
                .frame(bar(Margin::ZERO))
                .resizable(false)
                .exact_size(360.0)
                .show(ui, |ui| self.side_panel(ui));
        }
        egui::CentralPanel::default().frame(egui::Frame::new().fill(BG)).show(ui, |ui| self.viewer(ui));

        self.export_dialog(&ctx);
        self.sv_setup_dialog(&ctx);
        self.sv_confirm_dialog(&ctx);
        self.confirm_dialog(&ctx);
        self.engine_dialog(&ctx);
        self.settings_dialog(&ctx);
        self.update_title(&ctx);
        self.auto_tick(&ctx);
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        // Stop RawTherapee and remove the work folder before the process ends.
        self.finish_develop_on_exit();
    }

    fn save(&mut self, storage: &mut dyn eframe::Storage) {
        // Automated runs must not change the person's saved settings.
        if self.auto.is_none() {
            eframe::set_value(storage, eframe::APP_KEY, &self.settings);
        }
    }

    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        [BG.r() as f32 / 255.0, BG.g() as f32 / 255.0, BG.b() as f32 / 255.0, 1.0]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replacing_retouch_variant_preserves_other_history_steps() {
        let patch = |method| Arc::new(retouch::Patch {
            method,
            frame: render::edit_matrix(0.0, 0.0, 0.0),
            tan_half: 1.0,
            n: 1,
            rgb: vec![0; 3],
            alpha: vec![255],
            reach: 0.1,
        });
        let initial = Snapshot::default();
        let old = initial.retouch.with(patch(retouch::Method::Fill));
        let new = old.replacing_last(patch(retouch::Method::Ai));
        let repaired = Snapshot { retouch: old.clone(), ..initial.clone() };
        let turned = Snapshot { e_yaw: 33.0, ..repaired.clone() };
        let leveled = Snapshot { e_pitch: -4.0, ..turned.clone() };
        let mut history = History {
            undo: vec![initial, repaired],
            redo: vec![leveled],
            base: turned,
        };
        history.replace_retouch(&old, &new);
        assert_eq!(history.undo.len(), 2);
        assert!(history.undo[0].retouch.is_empty());
        assert!(history.undo[1].retouch == new);
        assert!(history.base.retouch == new);
        assert_eq!(history.base.e_yaw, 33.0);
        assert!(history.redo[0].retouch == new);
        assert_eq!(history.redo[0].e_pitch, -4.0);
    }

    #[test]
    fn browse_by_source_format() {
        let dir = std::env::temp_dir().join(format!("pano-browse-{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let paths = ["a.INSP", "B.insp", "c.DnG", "d.jpeg", "e.JPG", "f.txt"].map(|name| dir.join(name));
        for p in &paths { std::fs::File::create_new(p).unwrap(); }
        assert_eq!(list_photos(&paths[1]), paths[..2]);
        assert_eq!(list_photos(&paths[2]), paths[2..3]);
        assert_eq!(list_photos(&paths[3]), paths[3..5]);
        for p in paths { std::fs::remove_file(p).unwrap(); }
        std::fs::remove_dir(dir).unwrap();
    }

    fn temp_copy(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join("pano360-unit");
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join(name);
        let img = image::RgbImage::from_fn(256, 128, |x, y| image::Rgb([x as u8, y as u8 * 2, 90]));
        img.save_with_format(&p, image::ImageFormat::Jpeg).unwrap();
        let _ = std::fs::remove_file(p.with_extension("jpg.bak"));
        p
    }

    #[test]
    fn add_metadata_then_turn_and_save() {
        let p = temp_copy("cycle.jpg");
        let doc = load(p.clone()).unwrap();
        assert_eq!(doc.status(), Status::Missing);
        let g = doc.repaired();
        // 1) metadata only
        save(SaveTask {
            jpeg: doc.jpeg.clone(),
            xmp: doc.xmp.clone(),
            pano: doc.pano.clone(),
            edit: None,
            grade: None,
            retouched: false,
            meta: Some(Some(g.clone())),
            target: p.clone(),
            backup: true,
            encode: Settings::default().encode_choice(),
            src_info: SourceInfo::default(),
        })
        .unwrap();
        let doc2 = load(p.clone()).unwrap();
        assert_eq!(doc2.status(), Status::Ok);
        assert_eq!(doc2.jpeg.rest, doc.jpeg.rest, "metadata save must not touch image data");
        assert!(PathBuf::from(format!("{}.bak", p.display())).exists());
        // 2) turn by 90 degrees, metadata preserved
        save(SaveTask {
            jpeg: doc2.jpeg.clone(),
            xmp: doc2.xmp.clone(),
            pano: doc2.pano.clone(),
            edit: Some([90.0, 0.0, 0.0]),
            grade: None,
            retouched: false,
            meta: None,
            target: p.clone(),
            backup: true,
            encode: Settings::default().encode_choice(),
            src_info: doc2.src_info.clone(),
        })
        .unwrap();
        let doc3 = load(p.clone()).unwrap();
        assert_eq!(doc3.status(), Status::Ok);
        // "Same as original" reuses the original's compression.
        assert_eq!(doc3.src_info.luma, doc2.src_info.luma);
        assert_eq!(doc3.src_info.chroma, doc2.src_info.chroma);
        assert_eq!(doc3.src_info.sampling, doc2.src_info.sampling);
        assert_eq!((doc3.w, doc3.h), (256, 128));
        // Column 0 of the result should look like source column 64 (red channel ~ x).
        let r = doc3.pano.levels[0].rgb[(64 * 256) * 3] as i32;
        assert!((r - 64).abs() < 12, "red at column 0 was {r}");
    }

    /// A partial panorama (not 2:1, can't be rotated) can still be graded; a bypassed grade
    /// keeps the lossless byte path.
    #[test]
    fn grade_only_saves_keep_size_and_bypass_is_lossless() {
        let dir = std::env::temp_dir().join("pano360-unit");
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("partial.jpg");
        let img = image::RgbImage::from_fn(300, 100, |x, y| image::Rgb([(x % 256) as u8, (y * 2) as u8, 128]));
        img.save_with_format(&p, image::ImageFormat::Jpeg).unwrap();
        let doc = load(p.clone()).unwrap();
        let task = |grade: Option<Grade>, target: PathBuf| SaveTask {
            jpeg: doc.jpeg.clone(),
            xmp: doc.xmp.clone(),
            pano: doc.pano.clone(),
            edit: None,
            grade,
            retouched: false,
            meta: None,
            target,
            backup: false,
            encode: Settings::default().encode_choice(),
            src_info: doc.src_info.clone(),
        };
        let mut bypassed = grade::presets()[1].grade;
        bypassed.enhance_on = false;
        bypassed.adjust_on = false;
        let q = dir.join("partial-bypassed.jpg");
        save(task(Some(bypassed), q.clone())).unwrap();
        assert_eq!(std::fs::read(&q).unwrap(), std::fs::read(&p).unwrap(), "bypassed grade must keep the file byte for byte");
        let q = dir.join("partial-graded.jpg");
        save(task(Some(grade::presets()[1].grade), q.clone())).unwrap();
        let graded = load(q).unwrap();
        assert_eq!((graded.w, graded.h), (300, 100));
        assert_ne!(graded.jpeg.rest, doc.jpeg.rest);
    }
}
