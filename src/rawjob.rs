//! Developing an Insta360 ONE X2 or X5 DNG into a 360° panorama, off the UI thread:
//!
//! 1. Read the DNG, check the camera, sensor layout and lens calibration (fails fast for
//!    unsupported files).
//! 2. Quick preview straight from the sensor data, stitched at 2048 × 1024 (about a second).
//! 3. Full development with RawTherapee and the tested "Natural" profile into a 16-bit TIFF in a
//!    private job folder.
//! 4. Stitch the full-resolution dual-fisheye image with the same geometry as the preview into a
//!    full-size panorama (ONE X2 6080 × 3040, X5 11904 × 5952; one rounding to 8 bits at the very
//!    end), then encode it as a high-quality JPEG with 360° tags, the capture time, GPS and the
//!    camera from the DNG.
//!
//! The original DNG is only read. Intermediate files live in `<data>/jobs/<id>/` and are removed
//! when the job ends (success, failure or cancellation); folders left behind by a crash are
//! removed the next time Pano360 starts.

use crate::exif;
use crate::gpano::{self, GPano};
use crate::jpeg::{Jpeg, Segment};
use crate::quality::{self, EncodeChoice, SourceInfo};
use crate::rawengine::{self, Engine};
use crate::x5::{self, Dng, Geometry, Source, StitchChoice};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// A RawTherapee processing profile shipped with Pano360.
pub struct Profile {
    pub id: &'static str,
    pub name: &'static str,
    /// Changes whenever the profile's settings change (part of the provenance).
    pub revision: &'static str,
    pub pp3: &'static str,
}

/// Profiles in the order offered. The first one is the default. Vivid and Adaptive can be added
/// here later (Adaptive needs a baseline render to measure the scene first).
pub const PROFILES: &[Profile] = &[Profile { id: "natural", name: "Natural", revision: "x5-rt-1", pp3: include_str!("../assets/raw/x5-natural.pp3") }];

pub fn default_profile() -> &'static Profile {
    &PROFILES[0]
}

/// Width of the quick preview panorama.
pub const PREVIEW_W: usize = 2048;
/// JPEG quality of the developed panorama (4:4:4).
pub const OUTPUT_QUALITY: u8 = 95;

pub fn is_dng(p: &Path) -> bool {
    p.extension().map(|e| e.eq_ignore_ascii_case("dng")).unwrap_or(false)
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
}

/// How a panorama was made.
#[derive(Clone, Debug, Default)]
pub struct Provenance {
    pub engine: String,
    pub profile: String,
    /// Stitch geometry ID (`x5-72mp-1`, `dual-x5-1`, `dual-x2-1`).
    pub stitch: String,
    /// Camera model from the DNG.
    pub camera: String,
    pub leveled: bool,
    /// Seconds per stage: read, develop, stitch, encode.
    pub timings: Vec<(&'static str, f32)>,
}

impl Provenance {
    pub fn software(&self) -> String {
        format!("Pano360 {} · {} · {} · stitch {}", env!("CARGO_PKG_VERSION"), self.engine, self.profile, self.stitch)
    }
}

pub enum Msg {
    /// Current stage and its progress (0…1) if known.
    Stage(String, Option<f32>),
    Preview(Developed),
    Done(Result<Developed, String>),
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

/// What to make: the X5 geometry and an optional smaller output width (`None` = the camera's
/// full panorama width).
#[derive(Clone, Copy, Debug, Default)]
pub struct Options {
    pub stitch: StitchChoice,
    pub width: Option<usize>,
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

fn cancelled(c: &AtomicBool) -> Result<(), String> {
    if c.load(Ordering::Relaxed) { Err("Cancelled.".into()) } else { Ok(()) }
}

fn run(path: &Path, engine: &Engine, profile: &Profile, opts: Options, cancel: &AtomicBool, send: &(dyn Fn(Msg) + Sync)) -> Result<Developed, String> {
    // 1. Read and check.
    send(Msg::Stage("Reading the DNG…".into(), None));
    let t = Instant::now();
    let bytes = std::fs::read(path).map_err(|e| format!("Could not read the DNG: {e}"))?;
    let dng = Dng::parse(&bytes)?;
    let layout = dng.layout;
    let geo = Geometry::for_capture(layout, &bytes[bytes.len().saturating_sub(x5::TRAILER)..], opts.stitch)?;
    let mut info = Provenance {
        engine: format!("RawTherapee {}", engine.version),
        profile: format!("{} ({})", profile.name, profile.revision),
        stitch: geo.id().to_string(),
        camera: layout.camera.to_string(),
        leveled: geo.leveled(),
        ..Default::default()
    };
    info.timings.push(("read", t.elapsed().as_secs_f32()));
    cancelled(cancel)?;

    // 2. Quick preview (same geometry as the final render).
    send(Msg::Stage("Preparing a quick preview…".into(), None));
    let (prgb, pw, ph) = x5::preview_source(&dng, &bytes, layout.preview_bin());
    let pano = x5::stitch(&Source { rgb: &prgb, w: pw, h: ph }, 1.0, &geo, layout, PREVIEW_W, cancel, &|_| {}).ok_or("Cancelled.")?;
    let jpeg = output_jpeg(&pano, PREVIEW_W, PREVIEW_W / 2, 90, &dng, &info)?;
    send(Msg::Preview(Developed { rgb: pano, w: PREVIEW_W, h: PREVIEW_W / 2, jpeg, full: false, info: info.clone() }));
    drop(bytes);
    cancelled(cancel)?;

    // 3. Full development.
    let job = JobDir::new()?;
    let t = Instant::now();
    let tiff = develop(path, engine, profile, &job.path, cancel, send)?;
    info.timings.push(("develop", t.elapsed().as_secs_f32()));
    cancelled(cancel)?;
    send(Msg::Stage("Reading the developed image…".into(), None));
    let (rgb16, w, h) = read_tiff16(&tiff)?;
    let _ = std::fs::remove_file(&tiff);
    if (w, h) != layout.sensor {
        return Err(format!("RawTherapee produced {w} × {h} instead of the {} sensor's {} × {}. Check the profile's RAW border setting.", layout.short, layout.sensor.0, layout.sensor.1));
    }
    cancelled(cancel)?;

    // 4. Stitch at full resolution.
    let t = Instant::now();
    send(Msg::Stage("Stitching the two lenses…".into(), Some(0.0)));
    let out_w = opts.width.unwrap_or(layout.out_w).clamp(512, layout.out_w) / 2 * 2;
    let pano = x5::stitch(&Source { rgb: &rgb16, w, h }, 257.0, &geo, layout, out_w, cancel, &|f| send(Msg::Stage("Stitching the two lenses…".into(), Some(f)))).ok_or("Cancelled.")?;
    drop(rgb16);
    info.timings.push(("stitch", t.elapsed().as_secs_f32()));
    cancelled(cancel)?;

    let t = Instant::now();
    send(Msg::Stage("Preparing the panorama…".into(), None));
    let jpeg = output_jpeg(&pano, out_w, out_w / 2, OUTPUT_QUALITY, &dng, &info)?;
    info.timings.push(("encode", t.elapsed().as_secs_f32()));
    drop(job);
    Ok(Developed { rgb: pano, w: out_w, h: out_w / 2, jpeg, full: true, info })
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
            return Err("Cancelled.".into());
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

/// Encode the panorama with 360° tags and EXIF taken from the DNG.
fn output_jpeg(rgb: &[u8], w: usize, h: usize, q: u8, dng: &Dng, info: &Provenance) -> Result<Vec<u8>, String> {
    let choice = EncodeChoice { same_as_original: false, quality: q, full_color: true };
    let buf = quality::encode(rgb, w, h, &choice, &SourceInfo::default())?;
    let mut j = Jpeg::parse(&buf)?;
    let exif = exif::build_exif_for(&dng.make, &dng.model, &info.software(), &dng.info);
    // EXIF goes right after a JFIF header, else first.
    let at = j.head.iter().position(|s| s.marker != 0xE0).unwrap_or(j.head.len());
    j.head.insert(at, Segment { marker: 0xE1, data: exif });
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
    fn default_profile_is_the_tested_natural_one() {
        let p = default_profile();
        assert_eq!(p.id, "natural");
        assert!(p.pp3.contains("[Exposure]\nAuto=true") || p.pp3.contains("[Exposure]\r\nAuto=true"));
        assert!(p.pp3.contains("Border=0"));
        assert!(p.pp3.contains("Pastels=19"));
    }
}
