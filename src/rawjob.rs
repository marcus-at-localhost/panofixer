//! Developing an Insta360 ONE X2 or X5 DNG into a 360° panorama, off the UI thread:
//!
//! 1. Read the DNG, check the camera, sensor layout and lens calibration (fails fast for
//!    unsupported files).
//! 2. Quick preview straight from the sensor data, stitched at 2048 × 1024 (about a second).
//! 3. Full development with RawTherapee and the chosen profile (default "Natural") into a 16-bit
//!    TIFF in a private job folder.
//! 4. Stitch the full-resolution dual-fisheye image with the same geometry as the preview into a
//!    full-size panorama (ONE X2 6080 × 3040, X5 11904 × 5952; one rounding to 8 bits at the very
//!    end), then encode it as a high-quality JPEG with 360° tags, the capture time, GPS and the
//!    camera from the DNG.
//!
//! The original DNG is only read. Intermediate files live in `<data>/jobs/<id>/` and are removed
//! when the job ends (success, failure or cancellation); folders left behind by a crash are
//! removed the next time Pano360 starts.

use crate::grade::Grade;
use crate::{balanced, bluetint};
use crate::exif::{self, PhotoInfo};
use crate::gpano::{self, GPano};
use crate::jpeg::{Jpeg, Segment};
use crate::quality::{self, EncodeChoice, SourceInfo};
use crate::rawengine::{self, Engine};
use crate::seam::{self, Alignment};
use crate::x5::{self, Decoded, Dng, Format, Geometry, Layout, Pixels, Source, StitchChoice};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// A RawTherapee processing profile shipped with Pano360.
#[derive(Debug, PartialEq)]
pub struct Profile {
    /// Stable ID (`--profile`, provenance).
    pub id: &'static str,
    pub name: &'static str,
    /// Changes whenever the profile's settings change (part of the provenance).
    pub revision: &'static str,
    /// One line for the interface.
    pub help: &'static str,
    pub eligibility: Eligibility,
    pub pp3: &'static str,
}

/// Which DNGs a profile is offered for.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Eligibility {
    /// Every supported camera.
    All,
    /// Validated on the X5 only.
    X5,
    /// X5 DNGs with a usable embedded color profile (checked in the file).
    X5Embedded,
}

/// Profiles in the order offered. The first one is the default for every camera. Adaptive (which
/// needs a separate analysis pass) is not offered.
pub const PROFILES: &[Profile] = &[
    Profile {
        id: "natural",
        name: "Natural",
        revision: "x5-rt-1",
        help: "The tested default: camera white balance, gentle contrast and color.",
        eligibility: Eligibility::All,
        pp3: include_str!("../assets/raw/x5-natural.pp3"),
    },
    Profile {
        id: "embedded",
        name: "Embedded",
        revision: "x5-rt-embedded-1",
        help: "Uses the color profile in this X5 DNG.",
        eligibility: Eligibility::X5Embedded,
        pp3: include_str!("../assets/raw/x5-embedded.pp3"),
    },
    Profile {
        id: "soft",
        name: "Soft",
        revision: "x5-rt-soft-1",
        help: "Camera white balance and highlight recovery, less contrast and color.",
        eligibility: Eligibility::X5,
        pp3: include_str!("../assets/raw/x5-soft.pp3"),
    },
    Profile {
        id: "vivid",
        name: "Vivid",
        revision: "x5-rt-vivid-1",
        help: "Stronger color and contrast. Bright colors can look overdone.",
        eligibility: Eligibility::X5,
        pp3: include_str!("../assets/raw/x5-vivid.pp3"),
    },
];

/// Natural for the X5: the same color and tone plus noise reduction and sharpening, preferred
/// over the version without them in a comparison without labels (18 of 19 details).
const NATURAL_X5: Profile = Profile {
    id: "natural",
    name: "Natural",
    revision: "x5-rt-2",
    help: "The tested default: camera white balance, gentle contrast and color.",
    eligibility: Eligibility::All,
    pp3: include_str!("../assets/raw/x5-natural-detail.pp3"),
};

pub fn default_profile() -> &'static Profile {
    &PROFILES[0]
}

/// A profile by its ID (`natural`, `embedded`, `soft`, `vivid`).
pub fn profile(id: &str) -> Option<&'static Profile> {
    PROFILES.iter().find(|p| p.id.eq_ignore_ascii_case(id.trim()))
}

impl Profile {
    /// The settings this profile develops with for a camera layout. Only Natural differs: X5 DNGs
    /// are also cleaned and sharpened; the ONE X2 keeps the settings it was tested with.
    pub fn for_layout(&'static self, layout: &Layout) -> &'static Profile {
        let x5 = layout.format == Format::Dng && layout.caps.extended_profiles;
        if x5 && self.id == "natural" {
            &NATURAL_X5
        } else {
            self
        }
    }

    /// Whether this profile can be used for a DNG; `Err` holds the reason shown to the user.
    pub fn eligible(&self, layout: &Layout, embedded: &Result<(), String>) -> Result<(), String> {
        let x5 = layout.format == Format::Dng && layout.caps.extended_profiles;
        if layout.format != Format::Dng {
            return Err(format!("RAW profiles need a DNG; this is an {} file.", layout.format.name()));
        }
        match self.eligibility {
            Eligibility::All => Ok(()),
            Eligibility::X5 if x5 => Ok(()),
            Eligibility::X5Embedded if x5 => embedded.clone().map_err(|e| format!("{e} {} needs it.", self.name)),
            Eligibility::X5Embedded => {
                let why = embedded.as_ref().err().map(|e| format!("{e} ")).unwrap_or_default();
                Err(format!("{why}{} has been validated on the X5 only.", self.name))
            }
            _ => Err(format!("{} has not been validated for the {} yet.", self.name, layout.short)),
        }
    }
}

/// Identity of a DNG file, to notice when it changes or disappears: size, modification time and a
/// hash of its first and last 64 KB.
#[derive(Clone, Debug, PartialEq)]
pub struct SourceId {
    pub len: u64,
    pub modified: Option<std::time::SystemTime>,
    pub hash: [u8; 32],
}

impl SourceId {
    fn from_bytes(bytes: &[u8], modified: Option<std::time::SystemTime>) -> SourceId {
        use sha2::{Digest, Sha256};
        const N: usize = 64 * 1024;
        let mut h = Sha256::new();
        h.update(&bytes[..bytes.len().min(N)]);
        h.update(&bytes[bytes.len().saturating_sub(N)..]);
        SourceId { len: bytes.len() as u64, modified, hash: h.finalize().into() }
    }

    /// Read the identity of `path` now (only the first and last 64 KB are read).
    pub fn read(path: &Path) -> Result<SourceId, String> {
        use sha2::{Digest, Sha256};
        const N: u64 = 64 * 1024;
        let missing = |e: std::io::Error| format!("The original DNG is no longer available ({e}).");
        let mut f = std::fs::File::open(path).map_err(missing)?;
        let meta = f.metadata().map_err(missing)?;
        let len = meta.len();
        let mut h = Sha256::new();
        let mut first = vec![0u8; len.min(N) as usize];
        f.read_exact(&mut first).map_err(missing)?;
        h.update(&first);
        let mut last = vec![0u8; len.min(N) as usize];
        f.seek(SeekFrom::Start(len - last.len() as u64)).map_err(missing)?;
        f.read_exact(&mut last).map_err(missing)?;
        h.update(&last);
        Ok(SourceId { len, modified: meta.modified().ok(), hash: h.finalize().into() })
    }
}

/// What the EXIF of the developed panorama is made from (kept so a save can record the final
/// rendering in EXIF Software).
#[derive(Clone, Debug, Default)]
pub struct ExifSource {
    pub make: String,
    pub model: String,
    pub info: PhotoInfo,
}

impl ExifSource {
    /// The EXIF segment (APP1 payload) with `software` as EXIF Software.
    pub fn segment(&self, software: &str) -> Vec<u8> {
        exif::build_exif_for(&self.make, &self.model, software, &self.info)
    }
}

/// Width of the quick preview panorama.
pub const PREVIEW_W: usize = 2048;
/// JPEG quality of the developed panorama (4:4:4).
pub const OUTPUT_QUALITY: u8 = 95;

pub fn is_dng(p: &Path) -> bool {
    p.extension().map(|e| e.eq_ignore_ascii_case("dng")).unwrap_or(false)
}

/// The developed lens image of an open DNG, kept in its work folder on disk (about 425 MB for the X5) so
/// that the photo can be stitched again without developing it again. Dropping it removes the folder.
pub struct LensImage {
    tiff: PathBuf,
    _job: JobDir,
}

impl LensImage {
    pub fn exists(&self) -> bool {
        self.tiff.is_file()
    }
}

/// A developed (or preview) panorama.
pub struct Developed {
    pub rgb: Vec<u8>,
    pub w: usize,
    pub h: usize,
    /// The panorama as a JPEG file (360° tags, EXIF), ready to save.
    pub jpeg: Vec<u8>,
    /// Full development (false = quick preview).
    pub full: bool,
    pub info: Provenance,
    /// Whether the DNG's own color profile is usable (the Embedded profile).
    pub embedded: Result<(), String>,
    /// Identity of the DNG when it was read.
    pub source: SourceId,
    pub exif: ExifSource,
    /// DNG only, full development only.
    pub lens: Option<Arc<LensImage>>,
}

/// How a panorama was made.
#[derive(Clone, Debug, Default)]
pub struct Provenance {
    pub engine: String,
    /// RawTherapee version alone ("5.13").
    pub engine_version: String,
    /// "Natural (x5-rt-1)".
    pub profile: String,
    pub profile_id: &'static str,
    pub profile_name: &'static str,
    pub profile_revision: &'static str,
    /// Stitch geometry ID (`x5-factory-1`, `x2-factory-1`, `x5-72mp-1`, …).
    pub stitch: String,
    /// Camera model from the DNG.
    pub camera: String,
    /// The validated input layout (format, camera, stored frame).
    pub layout: Option<&'static Layout>,
    /// Container the panorama was stitched from.
    pub source_kind: Format,
    /// The X5 stitch choice used (kept when the profile changes).
    pub stitch_choice: StitchChoice,
    /// The geometry it led to (another one when the photo lacks the record the choice needs).
    pub geometry: Option<x5::GeometryKind>,
    pub leveled: bool,
    /// Viewer direction → seam frame: where the two lenses meet (for the seam marker).
    pub seam: Option<crate::render::Mat3>,
    /// Balanced baked into the pixels (command line only): "balanced-x5-v1 50%".
    pub balanced: Option<String>,
    /// Reduce blue tint baked into the pixels (command line only): "blue-tint-x5-v1 60%".
    pub blue_tint: Option<String>,
    /// Seam alignment requested and what it did.
    pub alignment: seam::Report,
    /// Seconds per stage: read, develop, stitch, encode.
    pub timings: Vec<(&'static str, f32)>,
}

impl Provenance {
    fn set_geometry(&mut self, geo: &Geometry, choice: StitchChoice, want: Alignment) {
        self.stitch = geo.id().to_string();
        self.stitch_choice = choice;
        self.geometry = Some(geo.kind());
        self.leveled = geo.leveled();
        self.seam = Some(geo.seam_in_view());
        self.alignment = seam::Report::requested(want, geo);
    }

    pub fn software(&self) -> String {
        self.software_with(&[self.balanced.as_deref(), self.blue_tint.as_deref()])
    }

    /// EXIF Software text, with the labels of the color corrections that were applied
    /// (Balanced, Reduce blue tint).
    pub fn software_with(&self, corrections: &[Option<&str>]) -> String {
        let b: String = corrections.iter().flatten().map(|b| format!(" · {b}")).collect();
        // Only an applied alignment is named.
        let f = if self.alignment.applied() { format!(" + {}", self.alignment.algorithm) } else { String::new() };
        if self.source_kind == x5::Format::Insp {
            // A stitched photo: no engine and no RAW profile took part.
            return format!("Pano360 {} · photo stitched · stitch {}{f}", env!("CARGO_PKG_VERSION"), self.stitch);
        }
        format!("Pano360 {} · {} · {} · stitch {}{f}{b}", env!("CARGO_PKG_VERSION"), self.engine, self.profile, self.stitch)
    }

    /// The Balanced table for this development, or why there is none.
    pub fn balanced_table(&self) -> Result<balanced::Table, String> {
        let layout = self.layout.filter(|l| l.format == Format::Dng).ok_or("Balanced needs a developed DNG.")?;
        balanced::select(layout.camera, layout.sensor, self.profile_id, self.profile_revision, &self.engine_version)
    }

    /// Whether this development can use Reduce blue tint: `None` when this input never can,
    /// otherwise yes or a short reason why not.
    pub fn blue_tint(&self) -> Option<Result<(), &'static str>> {
        let layout = self.layout.filter(|l| l.format == Format::Dng && bluetint::for_camera(l.camera, l.sensor))?;
        Some(bluetint::available(layout.camera, layout.sensor, self.profile_id, self.profile_revision, &self.engine_version))
    }
}

/// "balanced-x5-v1 50%" for provenance and reports.
pub fn balanced_label(t: balanced::Table, amount: f32) -> String {
    format!("{} {}%", t.id(), amount.round() as i32)
}

pub enum Msg {
    /// Current stage and its progress (0…1) if known.
    Stage(String, Option<f32>),
    Preview(Developed),
    Done(Result<Developed, String>),
}

/// A synthetic ONE X2 360° photo (INSP) for automated checks: the stored frame 6080 × 3040 with
/// the two lenses side by side (lens 0 warm, lens 1 cool), EXIF and the compact calibration.
pub fn demo_insp() -> Vec<u8> {
    const CAL: &str = "2_1477.600_1533.510_1518.850_0.618_-0.438_179.695_1482.690_4562.230_1518.670_-0.558_-0.605_0.827_6080_3040_3113";
    let (w, h) = (6080usize, 3040);
    let mut rgb = vec![0u8; w * h * 3];
    for (i, px) in rgb.chunks_exact_mut(3).enumerate() {
        px.copy_from_slice(if i % w < w / 2 { &[220, 90, 60] } else { &[60, 110, 220] });
    }
    let img = match quality::encode(&rgb, w, h, &EncodeChoice { same_as_original: false, quality: 90, full_color: true }, &SourceInfo::default()) {
        Ok(img) => img,
        Err(e) => {
            eprintln!("could not encode the test photo: {e}");
            return Vec::new();
        }
    };
    let info = PhotoInfo { taken: Some("2025-05-03T11:15:13".into()), gps: Some((52.5, 13.4)), ..Default::default() };
    let exif = crate::exif::build_exif_for("Insta360", "Insta360 ONE X2", "camera", &info);
    let mut file = img[..2].to_vec();
    file.extend_from_slice(&[0xFF, 0xE1]);
    file.extend_from_slice(&((exif.len() + 2) as u16).to_be_bytes());
    file.extend_from_slice(&exif);
    file.extend_from_slice(&img[2..]);
    for r in [CAL, CAL] {
        file.extend_from_slice(r.as_bytes());
        file.extend_from_slice(&[0, 0]);
    }
    file
}

// ---- Job folders --------------------------------------------------------------------------------

pub fn jobs_dir() -> PathBuf {
    rawengine::data_root().join("jobs")
}

/// A private folder for one job. A lock file opened without sharing marks it as in use, so
/// `cleanup_stale` (run at start-up) cannot remove a folder another Pano360 window is using.
pub struct JobDir {
    pub path: PathBuf,
    lock: Option<std::fs::File>,
}

impl JobDir {
    pub fn new() -> Result<JobDir, String> {
        let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
        let path = jobs_dir().join(format!("{}-{stamp}", std::process::id()));
        std::fs::create_dir_all(&path).map_err(|e| format!("Could not create a work folder in {}: {e}", jobs_dir().display()))?;
        let lock = open_lock(&path.join("lock")).ok();
        Ok(JobDir { path, lock })
    }
}

impl Drop for JobDir {
    fn drop(&mut self) {
        drop(self.lock.take());
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

#[cfg(windows)]
fn open_lock(p: &Path) -> std::io::Result<std::fs::File> {
    use std::os::windows::fs::OpenOptionsExt;
    std::fs::OpenOptions::new().write(true).create(true).truncate(true).share_mode(0).open(p)
}

#[cfg(not(windows))]
fn open_lock(p: &Path) -> std::io::Result<std::fs::File> {
    std::fs::OpenOptions::new().write(true).create(true).truncate(true).open(p)
}

/// Remove job folders left by a crash or a killed process (folders still in use are skipped).
/// Returns the number of folders removed.
pub fn cleanup_stale() -> usize {
    let mut n = 0;
    for e in std::fs::read_dir(jobs_dir()).into_iter().flatten().flatten() {
        let p = e.path();
        if !p.is_dir() {
            continue;
        }
        let lock = p.join("lock");
        // A lock held open by a running job cannot be removed.
        if lock.exists() && std::fs::remove_file(&lock).is_err() {
            continue;
        }
        if std::fs::remove_dir_all(&p).is_ok() {
            n += 1;
        }
    }
    n
}

// ---- The job --------------------------------------------------------------------------------------

/// What to make: the X5 geometry, an optional smaller output width (`None` = the camera's full
/// panorama width), whether to send the quick sensor preview first (not when the profile of an
/// open panorama changes: the preview does not depend on the profile), and Balanced and Reduce blue
/// tint to bake into the result (command line only; the app applies them as non-destructive edits).
#[derive(Clone, Copy, Debug, Default)]
pub struct Options {
    pub stitch: StitchChoice,
    pub width: Option<usize>,
    pub preview: bool,
    pub balanced: Option<(balanced::Table, f32)>,
    /// Reduce blue tint, 0…100.
    pub blue_tint: f32,
    pub alignment: seam::Wish,
}

/// Develop `dng` on a background thread. Messages arrive on `tx`; `repaint` is called after each.
pub fn spawn(dng: PathBuf, engine: Engine, profile: &'static Profile, opts: Options, cancel: Arc<AtomicBool>, tx: Sender<Msg>, repaint: impl Fn() + Send + Sync + 'static) {
    std::thread::spawn(move || {
        let send = |m: Msg| {
            let _ = tx.send(m);
            repaint();
        };
        let res = run(&dng, &engine, profile, opts, &cancel, &send);
        send(Msg::Done(res));
    });
}

fn canceled(c: &AtomicBool) -> Result<(), String> {
    if c.load(Ordering::Relaxed) { Err("Canceled.".into()) } else { Ok(()) }
}

/// Develop on the calling thread (see `spawn`).
pub fn run(path: &Path, engine: &Engine, profile: &'static Profile, opts: Options, cancel: &AtomicBool, send: &(dyn Fn(Msg) + Sync)) -> Result<Developed, String> {
    // 1. Read and check.
    send(Msg::Stage("Reading the DNG…".into(), None));
    let t = Instant::now();
    let modified = std::fs::metadata(path).and_then(|m| m.modified()).ok();
    let bytes = std::fs::read(path).map_err(|e| format!("Could not read the DNG: {e}"))?;
    let source = SourceId::from_bytes(&bytes, modified);
    let dng = Dng::parse(&bytes)?;
    let layout = dng.layout;
    profile.eligible(layout, &dng.embedded)?;
    let profile = profile.for_layout(layout);
    let geo = Geometry::for_capture(layout, &bytes[bytes.len().saturating_sub(x5::TRAILER)..], opts.stitch)?;
    let want = opts.alignment.for_geometry(&geo);
    let mut info = Provenance {
        engine: format!("RawTherapee {}", engine.version),
        engine_version: engine.version.clone(),
        profile: format!("{} ({})", profile.name, profile.revision),
        profile_id: profile.id,
        profile_name: profile.name,
        profile_revision: profile.revision,
        camera: layout.camera.to_string(),
        layout: Some(layout),
        source_kind: layout.format,
        ..Default::default()
    };
    info.set_geometry(&geo, opts.stitch, want);
    // Color corrections to bake in (command line): only for a validated combination.
    let mut bake = Grade::default();
    match opts.balanced {
        Some((t, a)) if a > 0.0 => {
            let want = info.balanced_table()?;
            if want != t {
                return Err(format!("{} does not belong to this development (expected {}).", t.id(), want.id()));
            }
            info.balanced = Some(balanced_label(t, a));
            bake = Grade { balanced_on: true, balanced_amount: a.min(100.0), balanced_table: Some(t), ..bake };
        }
        _ => {}
    }
    if opts.blue_tint > 0.0 {
        info.blue_tint().unwrap_or(Err("Only for X5 photos")).map_err(|e| format!("Reduce blue tint: {e}."))?;
        info.blue_tint = Some(bluetint::label(opts.blue_tint));
        bake = Grade { blue_tint: opts.blue_tint, blue_tint_ok: true, ..bake };
    }
    let exif_src = ExifSource { make: dng.make.clone(), model: dng.model.clone(), info: dng.info.clone() };
    info.timings.push(("read", t.elapsed().as_secs_f32()));
    canceled(cancel)?;

    // 2. Quick preview (same geometry as the final render; never with the color corrections, which
    //    belong to the developed result).
    if opts.preview {
        send(Msg::Stage("Preparing a quick preview…".into(), None));
        let (prgb, pw, ph) = x5::preview_source(&dng, &bytes, layout.preview_bin());
        // Base geometry only: the seam updates in the full render.
        let pano = x5::stitch(&Source { rgb: &prgb, w: pw, h: ph }, 1.0, &geo, None, layout, PREVIEW_W, cancel, &|_| {}).ok_or("Canceled.")?;
        let mut preview_info = Provenance { balanced: None, blue_tint: None, ..info.clone() };
        if want == Alignment::Flow {
            preview_info.alignment.result = "pending";
        }
        let jpeg = output_jpeg(&pano, PREVIEW_W, PREVIEW_W / 2, 90, &exif_src, &preview_info, &[])?;
        send(Msg::Preview(Developed {
            rgb: pano,
            w: PREVIEW_W,
            h: PREVIEW_W / 2,
            jpeg,
            full: false,
            info: preview_info,
            embedded: dng.embedded.clone(),
            source: source.clone(),
            exif: exif_src.clone(),
            lens: None,
        }));
    }
    drop(bytes);
    canceled(cancel)?;

    // 3. Full development.
    let job = JobDir::new()?;
    let t = Instant::now();
    let tiff = develop(path, engine, profile, &job.path, cancel, send)?;
    info.timings.push(("develop", t.elapsed().as_secs_f32()));
    canceled(cancel)?;
    let lens = LensImage { tiff, _job: job };
    let decoded = lens.read(layout, send)?;
    canceled(cancel)?;

    // 4. Align and stitch at full resolution.
    let (rgb, w, jpeg) = finish(decoded, &geo, layout, opts.width, want, bake, &exif_src, &[], &mut info, cancel, send)?;
    Ok(Developed { rgb, w, h: w / 2, jpeg, full: true, info, embedded: dng.embedded.clone(), source, exif: exif_src, lens: Some(Arc::new(lens)) })
}

impl LensImage {
    fn read(&self, layout: &Layout, send: &(dyn Fn(Msg) + Sync)) -> Result<Decoded, String> {
        send(Msg::Stage("Reading the developed image…".into(), None));
        let (rgb16, w, h) = read_tiff16(&self.tiff)?;
        if (w, h) != layout.sensor {
            return Err(format!("RawTherapee produced {w} × {h} instead of the {} sensor's {} × {}. Check the profile's RAW border setting.", layout.short, layout.sensor.0, layout.sensor.1));
        }
        Ok(Decoded { pixels: Pixels::Rgb16(rgb16), w, h })
    }
}

/// Stitch an open DNG again with another method or alignment, from its kept lens image. `info`, `embedded`,
/// `source` and `exif` are those of the open development.
#[allow(clippy::too_many_arguments)]
pub fn restitch(path: &Path, lens: Arc<LensImage>, mut info: Provenance, embedded: Result<(), String>, source: SourceId, exif: ExifSource, opts: Options, cancel: &AtomicBool, send: &(dyn Fn(Msg) + Sync)) -> Result<Developed, String> {
    let layout = info.layout.ok_or("This photo was not stitched here.")?;
    let read = || -> std::io::Result<Vec<u8>> {
        let mut f = std::fs::File::open(path)?;
        let len = f.metadata()?.len();
        f.seek(SeekFrom::Start(len.saturating_sub(x5::TRAILER as u64)))?;
        let mut b = Vec::new();
        f.read_to_end(&mut b)?;
        Ok(b)
    };
    let trailer = read().map_err(|e| format!("Could not read the DNG: {e}"))?;
    let geo = Geometry::for_capture(layout, &trailer, opts.stitch)?;
    let want = opts.alignment.for_geometry(&geo);
    info.set_geometry(&geo, opts.stitch, want);
    info.timings.clear();
    let decoded = lens.read(layout, send)?;
    canceled(cancel)?;
    let (rgb, w, jpeg) = finish(decoded, &geo, layout, opts.width, want, Grade::default(), &exif, &[], &mut info, cancel, send)?;
    Ok(Developed { rgb, w, h: w / 2, jpeg, full: true, info, embedded, source, exif, lens: Some(lens) })
}

/// From the decoded lens image to the finished panorama: align, stitch, bake the color corrections in (command
/// line) and make the JPEG. Returns pixels, width and JPEG.
#[allow(clippy::too_many_arguments)]
fn finish(
    decoded: Decoded,
    geo: &Geometry,
    layout: &Layout,
    width: Option<usize>,
    want: Alignment,
    bake: Grade,
    exif: &ExifSource,
    icc: &[crate::jpeg::Segment],
    info: &mut Provenance,
    cancel: &AtomicBool,
    send: &(dyn Fn(Msg) + Sync),
) -> Result<(Vec<u8>, usize, Vec<u8>), String> {
    let field = align(&decoded, geo, layout, want, info, cancel, send)?;
    let t = Instant::now();
    send(Msg::Stage("Stitching the two lenses…".into(), Some(0.0)));
    let w = width.unwrap_or(layout.out_w).clamp(512, layout.out_w) / 2 * 2;
    let mut pano = decoded.stitch(geo, field.as_ref(), layout, w, cancel, &|f| send(Msg::Stage("Stitching the two lenses…".into(), Some(f)))).ok_or("Canceled.")?;
    drop(decoded);
    info.timings.push(("stitch", t.elapsed().as_secs_f32()));
    canceled(cancel)?;
    if let Some(p) = bake.prepare() {
        p.apply_buffer(&mut pano);
    }
    // A new panorama with 360° tags, the photo's EXIF and color profile, orientation 1.
    let t = Instant::now();
    send(Msg::Stage("Preparing the panorama…".into(), None));
    let jpeg = output_jpeg(&pano, w, w / 2, OUTPUT_QUALITY, exif, info, icc)?;
    info.timings.push(("encode", t.elapsed().as_secs_f32()));
    Ok((pano, w, jpeg))
}

/// The optional seam alignment stage, on the freshly decoded source, before the final stitch.
/// Records the outcome in `info`; only cancellation is an error.
#[allow(clippy::too_many_arguments)]
pub fn align(src: &Decoded, geo: &Geometry, layout: &Layout, want: Alignment, info: &mut Provenance, cancel: &AtomicBool, send: &(dyn Fn(Msg) + Sync)) -> Result<Option<seam::Field>, String> {
    if want == Alignment::Standard {
        info.alignment = seam::Report::standard();
        return Ok(None);
    }
    send(Msg::Stage("Aligning seams…".into(), None));
    let (field, report) = seam::estimate(src, geo, layout, cancel)?;
    canceled(cancel)?;
    info.timings.push(("align", report.seconds));
    info.alignment = report;
    Ok(field)
}

/// Stitch a validated INSP (the camera's dual-fisheye JPEG) on a background thread; no RAW
/// engine is involved. Messages arrive on `tx`; `repaint` is called after each.
pub fn spawn_insp(path: PathBuf, opts: Options, cancel: Arc<AtomicBool>, tx: Sender<Msg>, repaint: impl Fn() + Send + Sync + 'static) {
    std::thread::spawn(move || {
        let send = |m: Msg| {
            let _ = tx.send(m);
            repaint();
        };
        let res = run_insp(&path, opts, &cancel, &send);
        send(Msg::Done(res));
    });
}

/// Check, decode and stitch an INSP on the calling thread (see `spawn_insp`). The file is
/// validated the way the window does before anything is decoded, and it is never changed.
pub fn run_insp(path: &Path, opts: Options, cancel: &AtomicBool, send: &(dyn Fn(Msg) + Sync)) -> Result<Developed, String> {
    send(Msg::Stage("Reading the photo…".into(), None));
    let t = Instant::now();
    let modified = std::fs::metadata(path).and_then(|m| m.modified()).ok();
    let bytes = std::fs::read(path).map_err(|e| format!("Could not read the photo: {e}"))?;
    let source = SourceId::from_bytes(&bytes, modified);
    let insp = x5::Insp::parse(&bytes)?;
    let layout = insp.layout;
    let geo = Geometry::for_capture(layout, insp.records(&bytes), opts.stitch)?;
    let want = opts.alignment.for_geometry(&geo);
    // A stitched photo: no engine and no RAW profile took part.
    let mut info = Provenance {
        camera: layout.camera.to_string(),
        layout: Some(layout),
        source_kind: layout.format,
        ..Default::default()
    };
    info.set_geometry(&geo, opts.stitch, want);
    let exif_src = ExifSource { make: insp.make.clone(), model: insp.model.clone(), info: insp.info.clone() };
    info.timings.push(("read", t.elapsed().as_secs_f32()));
    canceled(cancel)?;

    // 1. Decode the stored frame.
    let t = Instant::now();
    send(Msg::Stage("Decoding the photo…".into(), None));
    let decoded = insp.decode(&bytes)?;
    drop(bytes);
    info.timings.push(("decode", t.elapsed().as_secs_f32()));
    canceled(cancel)?;

    // 2. Align and stitch at full resolution.
    let (rgb, w, jpeg) = finish(decoded, &geo, layout, opts.width, want, Grade::default(), &exif_src, &insp.icc, &mut info, cancel, send)?;
    Ok(Developed { rgb, w, h: w / 2, jpeg, full: true, info, embedded: Err("This photo is not a RAW file.".into()), source, exif: exif_src, lens: None })
}

/// Run RawTherapee; returns the 16-bit TIFF it wrote.
fn develop(dng: &Path, engine: &Engine, profile: &Profile, dir: &Path, cancel: &AtomicBool, send: &(dyn Fn(Msg) + Sync)) -> Result<PathBuf, String> {
    let pp3 = dir.join(format!("{}.pp3", profile.id));
    std::fs::write(&pp3, profile.pp3).map_err(|e| e.to_string())?;
    let out = dir.join("developed.tif");
    let log_path = dir.join("rawtherapee.log");
    let log = std::fs::File::create(&log_path).map_err(|e| e.to_string())?;
    let mut c = engine.command();
    c.arg("-o").arg(&out).arg("-t").arg("-b16").arg("-Y").arg("-p").arg(&pp3).arg("-c").arg(dng);
    c.stdout(Stdio::from(log.try_clone().map_err(|e| e.to_string())?)).stderr(Stdio::from(log));
    let mut child = c.spawn().map_err(|e| format!("Could not start RawTherapee ({}): {e}", engine.exe.display()))?;
    end_with_us(&child);
    let start = Instant::now();
    let label = |s: u64| format!("Developing with RawTherapee {} · {} · {s} s", engine.version, profile.name);
    send(Msg::Stage(label(0), None));
    let mut shown = 0;
    let status = loop {
        if let Some(s) = child.try_wait().map_err(|e| e.to_string())? {
            break s;
        }
        if cancel.load(Ordering::Relaxed) {
            let _ = child.kill();
            let _ = child.wait();
            return Err("Canceled.".into());
        }
        let s = start.elapsed().as_secs();
        if s != shown {
            shown = s;
            send(Msg::Stage(label(s), None));
        }
        if start.elapsed() > Duration::from_secs(30 * 60) {
            let _ = child.kill();
            return Err("RawTherapee did not finish within 30 minutes.".into());
        }
        std::thread::sleep(Duration::from_millis(100));
    };
    if !status.success() || !out.is_file() {
        let text = std::fs::read_to_string(&log_path).unwrap_or_default();
        let tail: Vec<&str> = text.lines().filter(|l| !l.trim().is_empty()).rev().take(3).collect();
        let tail: Vec<&str> = tail.into_iter().rev().collect();
        return Err(format!("RawTherapee could not develop the photo ({status}). {}", tail.join(" ")));
    }
    Ok(out)
}

/// Put the child into a Windows job object that ends it when Pano360 ends, even after a crash,
/// so no RawTherapee keeps running (and writing into a job folder) without us.
#[cfg(windows)]
fn end_with_us(child: &std::process::Child) {
    use std::os::windows::io::AsRawHandle;
    use std::sync::OnceLock;
    use windows_sys::Win32::System::JobObjects::{
        AssignProcessToJobObject, CreateJobObjectW, JobObjectExtendedLimitInformation, SetInformationJobObject,
        JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
    };
    static JOB: OnceLock<usize> = OnceLock::new();
    let job = *JOB.get_or_init(|| unsafe {
        // The handle stays open for the life of the process; Windows closes it on exit.
        let h = CreateJobObjectW(std::ptr::null(), std::ptr::null());
        if h.is_null() {
            return 0;
        }
        let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
        info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        SetInformationJobObject(
            h,
            JobObjectExtendedLimitInformation,
            &info as *const _ as *const core::ffi::c_void,
            std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
        );
        h as usize
    });
    if job != 0 {
        unsafe {
            AssignProcessToJobObject(job as _, child.as_raw_handle() as _);
        }
    }
}

#[cfg(not(windows))]
fn end_with_us(_: &std::process::Child) {}

/// Read an uncompressed 16-bit RGB TIFF (as written by RawTherapee) strip by strip.
pub fn read_tiff16(p: &Path) -> Result<(Vec<u16>, usize, usize), String> {
    let mut f = std::fs::File::open(p).map_err(|e| format!("Could not open the developed image: {e}"))?;
    let bad = || "The developed image is not an uncompressed 16-bit RGB TIFF.".to_string();
    let mut head = [0u8; 8];
    f.read_exact(&mut head).map_err(|_| bad())?;
    let le = match &head[..4] {
        b"II*\0" => true,
        b"MM\0*" => false,
        _ => return Err(bad()),
    };
    let u16_ = |b: &[u8]| if le { u16::from_le_bytes([b[0], b[1]]) } else { u16::from_be_bytes([b[0], b[1]]) };
    let u32_ = |b: &[u8]| if le { u32::from_le_bytes([b[0], b[1], b[2], b[3]]) } else { u32::from_be_bytes([b[0], b[1], b[2], b[3]]) };
    let read_at = |f: &mut std::fs::File, off: u64, len: usize| -> Result<Vec<u8>, String> {
        let mut b = vec![0u8; len];
        f.seek(SeekFrom::Start(off)).map_err(|e| e.to_string())?;
        f.read_exact(&mut b).map_err(|_| bad())?;
        Ok(b)
    };
    let ifd = u32_(&head[4..8]) as u64;
    let n = u16_(&read_at(&mut f, ifd, 2)?) as usize;
    let entries = read_at(&mut f, ifd + 2, n * 12)?;
    let (mut w, mut h, mut spp, mut comp, mut planar) = (0usize, 0usize, 1u32, 1u32, 1u32);
    let mut bits = Vec::new();
    let (mut offs, mut counts) = (Vec::new(), Vec::new());
    for e in entries.chunks_exact(12) {
        let (tag, typ, count) = (u16_(&e[0..2]), u16_(&e[2..4]), u32_(&e[4..8]) as usize);
        let size = match typ {
            3 => 2,
            4 => 4,
            _ => continue,
        };
        let data = if size * count <= 4 { e[8..8 + size * count].to_vec() } else { read_at(&mut f, u32_(&e[8..12]) as u64, size * count)? };
        let vals: Vec<u64> = data.chunks_exact(size).map(|c| if size == 2 { u16_(c) as u64 } else { u32_(c) as u64 }).collect();
        let first = vals.first().copied().unwrap_or(0);
        match tag {
            256 => w = first as usize,
            257 => h = first as usize,
            258 => bits = vals,
            259 => comp = first as u32,
            277 => spp = first as u32,
            284 => planar = first as u32,
            273 => offs = vals,
            279 => counts = vals,
            _ => {}
        }
    }
    if w == 0 || h == 0 || spp != 3 || comp != 1 || planar != 1 || bits.iter().any(|&b| b != 16) || offs.len() != counts.len() || offs.is_empty() {
        return Err(bad());
    }
    // Plausible size before allocating (the largest supported sensor is 11904 × 6080), every
    // strip inside the file and even-sized.
    let file_len = f.metadata().map_err(|e| e.to_string())?.len();
    if w > 16384 || h > 16384 {
        return Err(format!("The developed image is implausibly large ({w} × {h})."));
    }
    let total = w * h * 3;
    if counts.iter().sum::<u64>() != (total * 2) as u64 || offs.iter().zip(&counts).any(|(&o, &c)| c % 2 != 0 || o.saturating_add(c) > file_len) {
        return Err(bad());
    }
    let mut out = vec![0u16; total];
    let mut at = 0usize;
    let mut buf = Vec::new();
    for (&o, &c) in offs.iter().zip(&counts) {
        buf.resize(c as usize, 0);
        f.seek(SeekFrom::Start(o)).map_err(|e| e.to_string())?;
        f.read_exact(&mut buf).map_err(|_| bad())?;
        for (d, s) in out[at..at + c as usize / 2].iter_mut().zip(buf.chunks_exact(2)) {
            *d = u16_(s);
        }
        at += c as usize / 2;
    }
    Ok((out, w, h))
}

/// Encode the panorama with 360° tags and EXIF taken from the source; `icc` (APP2 segments of
/// the source) is kept as the color profile.
fn output_jpeg(rgb: &[u8], w: usize, h: usize, q: u8, src: &ExifSource, info: &Provenance, icc: &[crate::jpeg::Segment]) -> Result<Vec<u8>, String> {
    let choice = EncodeChoice { same_as_original: false, quality: q, full_color: true };
    let buf = quality::encode(rgb, w, h, &choice, &SourceInfo::default())?;
    let mut j = Jpeg::parse(&buf)?;
    let exif = src.segment(&info.software());
    // EXIF goes right after a JFIF header, else first; the color profile follows it.
    let at = j.head.iter().position(|s| s.marker != 0xE0).unwrap_or(j.head.len());
    j.head.insert(at, Segment { marker: 0xE1, data: exif });
    for (k, s) in icc.iter().enumerate() {
        j.head.insert(at + 1 + k, s.clone());
    }
    let g = GPano::suggest(w as u32, h as u32);
    j.set_xmp(gpano::write(None, Some(&g)).as_deref())?;
    Ok(j.to_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tiff16_reader_reads_strips() {
        // 3 × 2 RGB, two strips, little endian.
        let (w, h) = (3u32, 2u32);
        let px: Vec<u16> = (0..18).map(|i| i * 1000).collect();
        let mut t = b"II*\0".to_vec();
        t.extend_from_slice(&8u32.to_le_bytes());
        let entries: Vec<(u16, u16, u32, u32)> = vec![
            (256, 4, 1, w),
            (257, 4, 1, h),
            (258, 3, 3, 0), // filled below (offset)
            (259, 3, 1, 1),
            (262, 3, 1, 2),
            (273, 4, 2, 0),
            (277, 3, 1, 3),
            (278, 4, 1, 1),
            (279, 4, 2, 0),
            (284, 3, 1, 1),
        ];
        let ifd_len = 2 + entries.len() * 12 + 4;
        let extra = 8 + ifd_len;
        let bits_at = extra;
        let offs_at = bits_at + 6 + 2;
        let counts_at = offs_at + 8;
        let data_at = counts_at + 8;
        t.extend_from_slice(&(entries.len() as u16).to_le_bytes());
        for (tag, typ, count, v) in entries {
            t.extend_from_slice(&tag.to_le_bytes());
            t.extend_from_slice(&typ.to_le_bytes());
            t.extend_from_slice(&count.to_le_bytes());
            let v = match tag {
                258 => bits_at as u32,
                273 => offs_at as u32,
                279 => counts_at as u32,
                _ => v,
            };
            if typ == 3 && count == 1 {
                t.extend_from_slice(&(v as u16).to_le_bytes());
                t.extend_from_slice(&[0, 0]);
            } else {
                t.extend_from_slice(&v.to_le_bytes());
            }
        }
        t.extend_from_slice(&0u32.to_le_bytes());
        for _ in 0..3 {
            t.extend_from_slice(&16u16.to_le_bytes());
        }
        t.extend_from_slice(&[0, 0]);
        t.extend_from_slice(&(data_at as u32).to_le_bytes());
        t.extend_from_slice(&((data_at + 18) as u32).to_le_bytes());
        t.extend_from_slice(&18u32.to_le_bytes());
        t.extend_from_slice(&18u32.to_le_bytes());
        for v in &px {
            t.extend_from_slice(&v.to_le_bytes());
        }
        let dir = std::env::temp_dir().join(format!("pano360-tiff-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("t.tif");
        std::fs::write(&p, &t).unwrap();
        let (out, rw, rh) = read_tiff16(&p).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!((rw, rh), (3, 2));
        assert_eq!(out, px);
    }

    #[test]
    fn job_dirs_are_removed_and_locked_ones_survive_cleanup() {
        let j = JobDir::new().unwrap();
        std::fs::write(j.path.join("x.tif"), b"1").unwrap();
        // Held lock: cleanup must not remove it (on Windows the lock is exclusive).
        cleanup_stale();
        if cfg!(windows) {
            assert!(j.path.is_dir());
        }
        let p = j.path.clone();
        drop(j);
        assert!(!p.exists());
        // A stale folder without a live lock is removed.
        let stale = jobs_dir().join("999999-stale-test");
        std::fs::create_dir_all(&stale).unwrap();
        std::fs::write(stale.join("lock"), b"").unwrap();
        cleanup_stale();
        assert!(!stale.exists());
    }

    #[test]
    fn profiles_have_stable_ids_and_eligibility() {
        let ids: Vec<&str> = PROFILES.iter().map(|p| p.id).collect();
        assert_eq!(ids, ["natural", "embedded", "soft", "vivid"]);
        assert_eq!(profile("Vivid").map(|p| p.name), Some("Vivid"));
        assert!(profile("adaptive").is_none());
        let ok: Result<(), String> = Ok(());
        let no_map: Result<(), String> = Err("This DNG has no embedded hue/saturation map.".into());
        for p in PROFILES {
            // Everything on a validated X5 with a usable embedded profile.
            assert_eq!(p.eligible(&x5::X5, &ok), Ok(()), "{}", p.id);
        }
        // Natural everywhere; Embedded only with the map; Soft and Vivid not on the ONE X2 yet.
        assert_eq!(profile("natural").unwrap().eligible(&x5::ONE_X2, &no_map), Ok(()));
        assert!(profile("embedded").unwrap().eligible(&x5::X5, &no_map).unwrap_err().contains("no embedded hue/saturation map"));
        assert!(profile("embedded").unwrap().eligible(&x5::ONE_X2, &ok).unwrap_err().contains("X5 only"));
        assert!(profile("embedded").unwrap().eligible(&x5::ONE_X2, &no_map).unwrap_err().contains("no embedded hue/saturation map"));
        assert!(profile("soft").unwrap().eligible(&x5::ONE_X2, &ok).unwrap_err().contains("not been validated"));
        assert!(profile("vivid").unwrap().eligible(&x5::ONE_X2, &ok).is_err());
        // No fixed Kelvin values and every profile keeps the full sensor frame.
        for p in PROFILES {
            assert!(p.pp3.contains("Border=0"), "{}", p.id);
            assert!(!p.pp3.contains("Temperature="), "{}", p.id);
            assert!(p.pp3.contains("Setting=Camera"), "{}", p.id);
        }
        let emb = profile("embedded").unwrap().pp3;
        assert!(emb.contains("InputProfile=(embedded)") && emb.contains("ApplyHueSatMap=true"));
        // Embedded is Natural plus the color management lines.
        let lines = |s: &str| s.lines().map(|l| l.trim_end().to_string()).filter(|l| !l.is_empty()).collect::<Vec<_>>();
        let (n, e) = (lines(default_profile().pp3), lines(emb));
        assert_eq!(&e[..n.len()], &n[..]);
        assert_eq!(&e[n.len()..], ["[Color Management]", "InputProfile=(embedded)", "ApplyHueSatMap=true"]);
        assert!(profile("vivid").unwrap().pp3.contains("Pastels=36"));
        assert!(!profile("soft").unwrap().pp3.contains("[Vibrance]"));
    }

    #[test]
    fn natural_cleans_and_sharpens_x5_photos_only() {
        let natural = default_profile();
        let x5 = natural.for_layout(&x5::X5);
        assert_eq!((x5.id, x5.name, x5.revision), ("natural", "Natural", "x5-rt-2"));
        for section in ["[Directional Pyramid Denoising]", "[PostDemosaicSharpening]", "[Sharpening]"] {
            assert!(x5.pp3.contains(section), "{section}");
            assert!(!natural.pp3.contains(section), "{section}");
        }
        // The same color and tone as before; only detail settings are added.
        let lines = |s: &str| s.lines().map(|l| l.trim_end().to_string()).filter(|l| !l.is_empty()).collect::<Vec<_>>();
        let (base, detail) = (lines(natural.pp3), lines(x5.pp3));
        assert_eq!(&detail[..base.len()], &base[..]);
        assert_eq!(natural.for_layout(&x5::ONE_X2), natural);
        for p in PROFILES.iter().skip(1) {
            assert_eq!(p.for_layout(&x5::X5), p, "{}", p.id);
        }
    }

    #[test]
    fn balanced_follows_the_development() {
        let mut info = Provenance { engine_version: "5.13".into(), profile_id: "natural", profile_revision: "x5-rt-2", layout: Some(&x5::X5), ..Default::default() };
        assert_eq!(info.balanced_table(), Ok(balanced::Table::X5V1));
        assert_eq!(info.blue_tint(), Some(Ok(())));
        // A photo of the same camera and size has the camera's own colors: no RAW corrections.
        info.layout = Some(&x5::X5_INSP);
        assert!(info.balanced_table().is_err());
        assert_eq!(info.blue_tint(), None);
        info.layout = Some(&x5::ONE_X2);
        info.profile_revision = "x5-rt-1";
        assert_eq!(info.balanced_table(), Ok(balanced::Table::X2V1));
        info.profile_id = "vivid";
        assert!(info.balanced_table().is_err());
        info.profile_id = "natural";
        info.engine_version = "5.12".into();
        assert!(info.balanced_table().is_err());
        info.layout = None;
        assert!(info.balanced_table().is_err());
        assert_eq!(balanced_label(balanced::Table::X5V1, 49.6), "balanced-x5-v1 50%");
        // The tables name exactly the validated layouts.
        assert_eq!(balanced::Table::X5V1.camera(), (x5::X5.camera, x5::X5.sensor));
        assert_eq!(balanced::Table::X2V1.camera(), (x5::ONE_X2.camera, x5::ONE_X2.sensor));
        let p = Provenance { engine: "RawTherapee 5.13".into(), profile: "Natural (x5-rt-1)".into(), stitch: "x5-72mp-1".into(), ..Default::default() };
        assert!(p.software_with(&[Some("balanced-x5-v1 50%"), None]).ends_with("stitch x5-72mp-1 · balanced-x5-v1 50%"));
        assert!(p.software_with(&[Some("balanced-x5-v1 50%"), Some("blue-tint-x5-v1 60%")]).ends_with("· balanced-x5-v1 50% · blue-tint-x5-v1 60%"));
        assert!(p.software().ends_with("stitch x5-72mp-1"));
    }

    #[test]
    fn an_insp_is_stitched_into_a_tagged_panorama_without_an_engine() {
        let dir = std::env::temp_dir().join(format!("pano360-insp-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("IMG_1.insp");
        let file = demo_insp();
        assert!(file.len() > 100_000, "the test photo was not encoded");
        std::fs::write(&p, &file).unwrap();
        let before = SourceId::read(&p).unwrap();

        let d = run_insp(&p, Options { width: Some(1024), ..Default::default() }, &AtomicBool::new(false), &|_| {}).unwrap();

        assert_eq!(SourceId::read(&p).unwrap(), before, "the photo is never changed");
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!((d.w, d.h, d.full), (1024, 512, true));
        assert!(d.embedded.is_err());
        assert_eq!(d.info.source_kind, x5::Format::Insp);
        assert_eq!((d.info.camera.as_str(), d.info.stitch.as_str()), ("Insta360 ONE X2", "x2-factory-1"));
        assert!(!d.info.leveled);
        // Plain colors: nothing to align.
        assert_eq!(d.info.alignment.result, "fallback");
        assert!(d.info.software().contains("photo stitched") && !d.info.software().contains("RawTherapee"));
        // The left edge looks along lens 0 (stored left), the center along lens 1 (stored right).
        let px = |x: usize| [d.rgb[(256 * 1024 + x) * 3], d.rgb[(256 * 1024 + x) * 3 + 1], d.rgb[(256 * 1024 + x) * 3 + 2]];
        let (left, center) = (px(2), px(512));
        assert!(left[0] > left[2] + 100, "left edge {left:?}");
        assert!(center[2] > center[0] + 100, "center {center:?}");
        // A complete panorama file: 360° tags with the output size, EXIF with camera, date and GPS.
        let j = Jpeg::parse(&d.jpeg).unwrap();
        let xmp = j.xmp();
        let g = gpano::read(xmp.as_deref());
        assert!(matches!(gpano::status(&g, d.w as u32, d.h as u32), gpano::Status::Ok));
        let photo = crate::exif::read(&j, xmp.as_deref());
        assert_eq!(photo.taken.as_deref(), Some("2025-05-03T11:15:13"));
        assert!(photo.gps.map(|(a, b)| (a - 52.5).abs() < 1e-6 && (b - 13.4).abs() < 1e-6).unwrap_or(false));
        assert!(j.head.iter().any(|s| s.marker == 0xE1 && s.data.windows(6).any(|w| w == b"Insta360 ONE X2".windows(6).next().unwrap())));
        // No stale records or fisheye preview travel with the panorama.
        assert!(d.jpeg.windows(5).all(|w| w != b"2_1477"), "calibration record copied into the output");
    }

    #[test]
    fn source_id_notices_changes() {
        let dir = std::env::temp_dir().join(format!("pano360-srcid-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("a.dng");
        let data: Vec<u8> = (0..300_000u32).map(|i| (i % 251) as u8).collect();
        std::fs::write(&p, &data).unwrap();
        let a = SourceId::read(&p).unwrap();
        let modified = std::fs::metadata(&p).unwrap().modified().ok();
        assert_eq!(a, SourceId::from_bytes(&data, modified));
        let mut changed = data.clone();
        changed[10] ^= 1;
        std::fs::write(&p, &changed).unwrap();
        let b = SourceId::read(&p).unwrap();
        std::fs::remove_file(&p).unwrap();
        let gone = SourceId::read(&p);
        let _ = std::fs::remove_dir_all(&dir);
        assert_ne!(a.hash, b.hash);
        assert!(gone.unwrap_err().contains("no longer available"));
    }

    #[test]
    fn default_profile_is_the_tested_natural_one() {
        let p = default_profile();
        assert_eq!(p.id, "natural");
        assert!(p.pp3.contains("[Exposure]\nAuto=true") || p.pp3.contains("[Exposure]\r\nAuto=true"));
        assert!(p.pp3.contains("Border=0"));
        assert!(p.pp3.contains("Pastels=19"));
    }
}
