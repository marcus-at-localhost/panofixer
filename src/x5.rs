//! Insta360 dual-fisheye support (ONE X2 and X5): identifying the camera and the stored layout
//! of its DNG and INSP files, reading the file, the lens geometry and stitching the two fisheye
//! views into a 2:1 equirectangular panorama.
//!
//! Three geometries exist:
//!
//! * `x5-factory-1` / `x2-factory-1` ("Camera-matched", the default): the lens calibration the camera
//!   stores in each photo, with the standard unified lens formula.
//! * `x5-72mp-1` ("Classic" for the X5): the native port of the `x5.py` prototype. Lens centers come
//!   from the extended calibration record, and a fixed lens model estimated on two captures maps
//!   each viewing direction to the sensor.
//! * `dual-x2-1` / `dual-x5-1` ("Shared"; "Classic" for the ONE X2, last resort for the X5): one
//!   projection driven by the compact calibration record in the file (radial scale, lens center and
//!   roll per lens) plus a pooled per-model correction fitted on overlap matches
//!   (`assets/raw/geometry/*.json`, port of `dual_render.py`).
//!
//! The X5 horizon is leveled from the gravity samples the camera records; ONE X2 files keep the
//! camera's own orientation (their gravity axes are not verified). No geometry is the camera
//! maker's stitcher: by itself it has no scene-dependent alignment, so nearby objects can show
//! double edges at the seam (the optional `seam` stage can move both lenses along the seam).

use crate::exif::PhotoInfo;
use crate::render::Mat3;
use crate::seam::Field;
use rayon::prelude::*;
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

/// Bytes at the end of a DNG that hold the calibration and motion records.
/// Usually about 60 kB; with 10 s of motion samples (often the first photo after switching on) about 200 kB.
pub const TRAILER: usize = 1_000_000;

// ---- Cameras, file formats and stored layouts -------------------------------------------------------
//
// A validated input is keyed by its container format, the exact camera model, the stored frame
// size and the evidence for its mode (the calibration record it must carry). Each `Layout`
// describes one such input: how the two lens images are arranged in the stored frame, how the
// file's calibration maps onto the camera's canonical frame (`Optics`, shared by every format of
// one body), the horizon policy, the geometries it supports and what it can be used for. Adding a
// format for a known camera is a new `Layout` that reuses the camera's `Optics`.

/// Container format of a dual-fisheye original.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Format {
    /// Sensor mosaic (developed with the RAW engine).
    #[default]
    Dng,
    /// The camera's unstitched dual-fisheye JPEG (decoded natively).
    Insp,
}

impl Format {
    pub fn name(self) -> &'static str {
        match self {
            Format::Dng => "DNG",
            Format::Insp => "INSP",
        }
    }
}

/// How the two lens images are stored in the frame (decides the lens rectangles only).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Arrangement {
    /// Lens 0 on top, lens 1 below.
    Stacked,
    /// Lens 0 left, lens 1 right.
    SideBySide,
}

/// Horizon policy.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Leveling {
    /// Keep the camera's own orientation.
    AsShot,
    /// Level from the recorded gravity samples when a plausible reading exists.
    Gravity,
}

/// A stitch geometry implementation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GeometryKind {
    /// `x5-factory-1`, `x2-factory-1` (full record: the camera's own lens calibration).
    Factory,
    /// `x5-72mp-1` (X5 extended record, fixed lens model).
    Classic,
    /// The shared dual-fisheye model (compact record and a per-model profile).
    Shared,
}

/// One camera body's lens optics in its canonical frame: the frame and calibration canvas the
/// shared profile was fitted in, the expected lens rolls and the profile itself.
#[derive(Debug, PartialEq)]
pub struct Optics {
    pub key: &'static str,
    /// Canonical frame (width, height) of the shared profile.
    frame: (usize, usize),
    /// Calibration canvas of the canonical frame.
    canvas: (u32, u32),
    /// Expected lens roll in the compact record, degrees.
    roll: [f64; 2],
    /// Shared geometry profile (JSON).
    shared: &'static str,
    /// The full calibration record its photos carry.
    record: &'static RecordForm,
    /// Smallest half shift between the lenses that the seam alignment looks for, degrees.
    pub shift_min: f32,
}

pub static ONE_X2_OPTICS: Optics = Optics {
    key: "one-x2",
    frame: (3040, 6080),
    canvas: (3040, 6080),
    roll: [180.0, 0.0],
    shared: include_str!("../assets/raw/geometry/dual-x2-1.json"),
    record: &ONE_X2_RECORD,
    // The lenses of the measured camera have moved by about 1° against each other since calibration.
    shift_min: -1.2,
};

pub static X5_OPTICS: Optics = Optics {
    key: "x5",
    frame: (11904, 5952),
    canvas: (10752, 5376),
    roll: [90.0, 90.0],
    shared: include_str!("../assets/raw/geometry/dual-x5-1.json"),
    record: &X5_RECORD,
    shift_min: -0.3,
};

/// What a validated input may be used for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Caps {
    /// RAW profiles beyond Natural (Embedded, Soft, Vivid) have been validated.
    pub extended_profiles: bool,
    /// The quick sensor preview uses the tuned daylight matrix instead of ColorMatrix1.
    pub tuned_preview: bool,
    /// Optical-flow seam alignment may be used.
    pub flow: bool,
}

/// A validated input: format, camera, stored frame and mode.
#[derive(Debug, PartialEq)]
pub struct Layout {
    /// Stable key, also part of cache identities ("one-x2-dng").
    pub key: &'static str,
    /// Changes whenever the layout's interpretation changes.
    pub revision: u32,
    pub format: Format,
    /// Model, exactly as written by the camera (EXIF/TIFF Model, trailing NULs trimmed).
    pub camera: &'static str,
    /// Short name for messages ("ONE X2").
    pub short: &'static str,
    /// Stored frame (width, height) in pixels.
    pub sensor: (usize, usize),
    pub arrangement: Arrangement,
    /// Width of the full panorama (height is half).
    pub out_w: usize,
    pub optics: &'static Optics,
    /// Calibration canvas named in this format's compact record.
    record_canvas: (u32, u32),
    /// Stored minus canonical position of each lens, in stored pixels (storage only; no rotation
    /// or scale).
    lens_shift: [[f64; 2]; 2],
    /// Pixels the camera cut from each side of a lens's sensor image before enlarging the rest to
    /// the stored size (0 = the whole sensor image as it is).
    lens_crop: f64,
    pub leveling: Leveling,
    /// Supported geometries; the first is the default, the rest are the fallback order.
    pub geometries: &'static [GeometryKind],
    pub caps: Caps,
}

pub static ONE_X2: Layout = Layout {
    key: "one-x2-dng",
    revision: 1,
    format: Format::Dng,
    camera: "Insta360 ONE X2",
    short: "ONE X2",
    sensor: (3040, 6080),
    arrangement: Arrangement::Stacked,
    out_w: 6080,
    optics: &ONE_X2_OPTICS,
    record_canvas: (3040, 6080),
    lens_shift: [[0.0, 0.0], [0.0, 0.0]],
    lens_crop: 0.0,
    leveling: Leveling::AsShot,
    geometries: &[GeometryKind::Factory, GeometryKind::Shared],
    caps: Caps { extended_profiles: false, tuned_preview: false, flow: true },
};

pub static X5: Layout = Layout {
    key: "x5-dng-72mp",
    revision: 1,
    format: Format::Dng,
    camera: "Insta360 X5",
    short: "X5",
    sensor: (11904, 5952),
    arrangement: Arrangement::SideBySide,
    out_w: 11904,
    optics: &X5_OPTICS,
    record_canvas: (10752, 5376),
    lens_shift: [[0.0, 0.0], [0.0, 0.0]],
    lens_crop: 0.0,
    leveling: Leveling::Gravity,
    geometries: &[GeometryKind::Factory, GeometryKind::Classic, GeometryKind::Shared],
    caps: Caps { extended_profiles: true, tuned_preview: true, flow: true },
};

/// ONE X2 360° photo as the camera's dual-fisheye JPEG: the lenses side by side, the compact
/// record on a 6080 × 3040 canvas with the second lens in the right half. Canonical = stored
/// − (3040, −3040) for lens 1.
pub static ONE_X2_INSP: Layout = Layout {
    key: "one-x2-insp",
    revision: 1,
    format: Format::Insp,
    camera: "Insta360 ONE X2",
    short: "ONE X2",
    sensor: (6080, 3040),
    arrangement: Arrangement::SideBySide,
    out_w: 6080,
    optics: &ONE_X2_OPTICS,
    record_canvas: (6080, 3040),
    lens_shift: [[0.0, 0.0], [3040.0, -3040.0]],
    lens_crop: 0.0,
    leveling: Leveling::AsShot,
    geometries: &[GeometryKind::Factory, GeometryKind::Shared],
    caps: Caps { extended_profiles: false, tuned_preview: false, flow: true },
};

/// X5 360° photo as the camera's dual-fisheye JPEG: the frame size and records of its DNG, but each
/// lens image is the calibration's 5376-pixel square (the DNG's without a border of 288 pixels)
/// enlarged to 5952. The shared model was fitted on the DNG's frame only and is not offered.
pub static X5_INSP: Layout = Layout {
    key: "x5-insp-72mp",
    revision: 1,
    format: Format::Insp,
    camera: "Insta360 X5",
    short: "X5",
    sensor: (11904, 5952),
    arrangement: Arrangement::SideBySide,
    out_w: 11904,
    optics: &X5_OPTICS,
    record_canvas: (10752, 5376),
    lens_shift: [[0.0, 0.0], [0.0, 0.0]],
    lens_crop: 288.0,
    leveling: Leveling::Gravity,
    geometries: &[GeometryKind::Factory, GeometryKind::Classic],
    caps: Caps { extended_profiles: false, tuned_preview: false, flow: true },
};

pub static LAYOUTS: [&Layout; 4] = [&ONE_X2, &X5, &ONE_X2_INSP, &X5_INSP];

fn supported_list(format: Format) -> String {
    LAYOUTS.iter().filter(|l| l.format == format).map(|l| format!("{} {} × {}", l.camera, l.sensor.0, l.sensor.1)).collect::<Vec<_>>().join(" and ")
}

/// Decide from the format, the Model and the actual stored size (never from names or aspect
/// ratio).
pub fn identify(format: Format, model: &str, w: usize, h: usize) -> Result<&'static Layout, String> {
    identify_in(&LAYOUTS, format, model, w, h)
}

fn identify_in(layouts: &[&'static Layout], format: Format, model: &str, w: usize, h: usize) -> Result<&'static Layout, String> {
    let model = model.trim_end_matches('\0').trim();
    if let Some(l) = layouts.iter().find(|l| l.format == format && l.camera == model && l.sensor == (w, h)) {
        return Ok(l);
    }
    let what = if model.is_empty() { "an unknown camera".to_string() } else { format!("\"{model}\"") };
    let hint = if layouts.iter().any(|l| l.camera == model) {
        "This photo mode has not been validated. Shoot 360° photos in the camera's full-resolution mode, or open a stitched 360° JPEG of the photo instead."
    } else {
        "Open a stitched 360° JPEG of this photo instead."
    };
    Err(format!("Pano360 can't stitch this {}: it is from {what} at {w} × {h}. Supported are {}. {hint}", format.name(), supported_list(format)))
}

impl Layout {
    /// Pixel rectangle (x, y, w, h) in the stored frame that belongs to lens `i`.
    pub fn lens_rect(&self, i: usize) -> (f32, f32, f32, f32) {
        let (w, h) = (self.sensor.0 as f32, self.sensor.1 as f32);
        match self.arrangement {
            Arrangement::Stacked => (0.0, i as f32 * h / 2.0, w, h / 2.0),
            Arrangement::SideBySide => (i as f32 * w / 2.0, 0.0, w / 2.0, h),
        }
    }
    /// Side length of one lens's square in the stored frame.
    fn lens_side(&self) -> f64 {
        match self.arrangement {
            Arrangement::Stacked => self.sensor.0 as f64,
            Arrangement::SideBySide => self.sensor.0 as f64 / 2.0,
        }
    }
    /// Enlargement of the lens images after cropping (1 = as on the sensor).
    fn lens_zoom(&self) -> f64 {
        self.lens_side() / (self.lens_side() - 2.0 * self.lens_crop)
    }
    /// Binning for the quick preview: about 1500 pixels per lens.
    pub fn preview_bin(&self) -> usize {
        (self.lens_side() as usize / 2976).max(1)
    }
    /// Stored pixels per calibration-record unit.
    fn record_scale(&self) -> f64 {
        self.sensor.0 as f64 / self.record_canvas.0 as f64
    }
}

// ---- DNG header ---------------------------------------------------------------------------------------

/// What the DNG header says about the raw data.
pub struct Dng {
    pub layout: &'static Layout,
    pub width: usize,
    pub height: usize,
    /// Byte offset of the uncompressed 16-bit little-endian mosaic.
    raw_offset: usize,
    /// CFA colors of the 2 × 2 repeat (0 = red, 1 = green, 2 = blue), row by row.
    cfa: [u8; 4],
    /// Black level per 2 × 2 position (BlackLevel with BlackLevelRepeatDim 2 × 2, or one value).
    pub black: [f32; 4],
    pub white: f32,
    /// As-shot neutral (camera RGB of a white object).
    pub as_shot: [f32; 3],
    /// ColorMatrix1 (XYZ → camera), row by row.
    color_matrix: Option<[[f64; 3]; 3]>,
    /// `Ok` when the DNG's own color profile can be used (see `Header::embedded_profile`).
    pub embedded: Result<(), String>,
    pub make: String,
    pub model: String,
    /// Capture time and GPS (from the DNG's EXIF and GPS directories).
    pub info: PhotoInfo,
}

/// Little-endian TIFF bytes; `d` holds the file from offset `base` on (a window of it for the
/// quick check). Every read is bounds-checked.
struct Tiff<'a> {
    d: &'a [u8],
    base: usize,
}

impl Tiff<'_> {
    fn get(&self, o: usize, n: usize) -> Option<&[u8]> {
        let s = o.checked_sub(self.base)?;
        self.d.get(s..s.checked_add(n)?)
    }
    fn u16(&self, o: usize) -> Option<u16> {
        self.get(o, 2).map(|b| u16::from_le_bytes([b[0], b[1]]))
    }
    fn u32(&self, o: usize) -> Option<u32> {
        self.get(o, 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }
    /// All values of an entry as numbers (SHORT, LONG, RATIONAL, SRATIONAL, BYTE, UNDEFINED).
    fn values(&self, typ: u16, count: u32, field: usize) -> Vec<f64> {
        let size = type_size(typ);
        if size == 0 {
            return Vec::new();
        }
        let n = count as usize;
        let at = if size * n <= 4 { field } else { self.u32(field).unwrap_or(u32::MAX) as usize };
        (0..n.min(1 << 16))
            .filter_map(|i| {
                let o = at.checked_add(i * size)?;
                Some(match typ {
                    1 | 7 => *self.get(o, 1)?.first()? as f64,
                    6 => *self.get(o, 1)?.first()? as i8 as f64,
                    3 => self.u16(o)? as f64,
                    8 => self.u16(o)? as i16 as f64,
                    4 => self.u32(o)? as f64,
                    9 => self.u32(o)? as i32 as f64,
                    5 => {
                        let (a, b) = (self.u32(o)? as f64, self.u32(o + 4)? as f64);
                        if b == 0.0 { return None } else { a / b }
                    }
                    10 => {
                        let (a, b) = (self.u32(o)? as i32 as f64, self.u32(o + 4)? as i32 as f64);
                        if b == 0.0 { return None } else { a / b }
                    }
                    11 => f32::from_bits(self.u32(o)?) as f64,
                    12 => f64::from_bits(u64::from_le_bytes(self.get(o, 8)?.try_into().ok()?)),
                    _ => return None,
                })
            })
            .collect()
    }
    fn ascii(&self, count: u32, field: usize) -> String {
        let n = count as usize;
        let at = if n <= 4 { field } else { self.u32(field).unwrap_or(u32::MAX) as usize };
        self.get(at, n).map(|b| b.iter().take_while(|&&c| c != 0).map(|&c| c as char).collect::<String>()).unwrap_or_default().trim().to_string()
    }
}

fn type_size(typ: u16) -> usize {
    match typ {
        1 | 2 | 6 | 7 => 1,
        3 | 8 => 2,
        4 | 9 | 11 => 4,
        5 | 10 | 12 => 8,
        _ => 0,
    }
}

/// The main-directory values Pano360 needs.
#[derive(Default)]
struct Header {
    w: usize,
    h: usize,
    bits: Vec<f64>,
    comp: u32,
    spp: u32,
    photometric: u32,
    planar: u32,
    orientation: u32,
    sample_format: u32,
    offsets: Vec<f64>,
    counts: Vec<f64>,
    cfa: Vec<f64>,
    cfa_dim: Vec<f64>,
    black: Vec<f64>,
    black_dim: Vec<f64>,
    white: Option<f64>,
    as_shot: Vec<f64>,
    color_matrix: Vec<f64>,
    /// CalibrationIlluminant1, ProfileHueSatMapDims and ProfileHueSatMapData1 (the DNG's own
    /// color profile, used by the Embedded RAW profile).
    illuminant: Option<f64>,
    hsm_dims: Vec<f64>,
    hsm_data: Vec<f64>,
    /// ProfileHueSatMapData1 count as written (to catch values the reader could not use).
    hsm_count: usize,
    make: String,
    model: String,
    date: String,
    dng: bool,
}

impl Header {
    fn read(t: &Tiff, ifd: usize) -> Result<Header, String> {
        let n = t.u16(ifd).ok_or("Damaged DNG header")? as usize;
        let mut hd = Header { spp: 1, planar: 1, orientation: 1, sample_format: 1, ..Default::default() };
        for i in 0..n {
            let e = ifd + 2 + i * 12;
            let (Some(tag), Some(typ), Some(count)) = (t.u16(e), t.u16(e + 2), t.u32(e + 4)) else { break };
            let v = || t.values(typ, count, e + 8);
            let first = || v().first().copied().unwrap_or(0.0);
            match tag {
                256 => hd.w = first() as usize,
                257 => hd.h = first() as usize,
                258 => hd.bits = v(),
                259 => hd.comp = first() as u32,
                262 => hd.photometric = first() as u32,
                271 => hd.make = t.ascii(count, e + 8),
                272 => hd.model = t.ascii(count, e + 8),
                273 => hd.offsets = v(),
                274 => hd.orientation = first() as u32,
                277 => hd.spp = first() as u32,
                279 => hd.counts = v(),
                284 => hd.planar = first() as u32,
                306 => hd.date = t.ascii(count, e + 8),
                339 => hd.sample_format = first() as u32,
                33421 => hd.cfa_dim = v(),
                33422 => hd.cfa = v(),
                50706 => hd.dng = true,
                50713 => hd.black_dim = v(),
                50714 => hd.black = v(),
                50717 => hd.white = v().first().copied(),
                50721 => hd.color_matrix = v(),
                50728 => hd.as_shot = v(),
                50778 => hd.illuminant = v().first().copied(),
                50937 => hd.hsm_dims = v(),
                50938 => {
                    hd.hsm_data = v();
                    hd.hsm_count = count as usize;
                }
                _ => {}
            }
        }
        Ok(hd)
    }

    /// Camera, layout and pixel format (everything except the presence of the pixel data).
    fn check(&self) -> Result<&'static Layout, String> {
        if !self.dng {
            return Err("The file has no DNG version tag.".into());
        }
        let layout = identify(Format::Dng, &self.model, self.w, self.h)?;
        let unsupported = |what: &str| Err(format!("Unsupported {} DNG ({what}); expected one uncompressed 16-bit sensor mosaic.", layout.short));
        if self.bits.len() != 1 || self.bits[0] != 16.0 || self.sample_format != 1 {
            return unsupported("sample format");
        }
        if self.comp != 1 || self.spp != 1 || self.planar != 1 || self.photometric != 32803 {
            return unsupported("compression or photometric layout");
        }
        if self.orientation != 1 {
            return unsupported(&format!("orientation {}", self.orientation));
        }
        if !self.cfa_dim.is_empty() && self.cfa_dim != [2.0, 2.0] {
            return unsupported("color filter repeat");
        }
        let bytes = (self.w as u64) * (self.h as u64) * 2;
        if self.offsets.len() != 1 || self.counts.len() != 1 || self.counts[0] != bytes as f64 {
            return unsupported("strip layout");
        }
        Ok(layout)
    }

    /// Whether the DNG carries a usable color profile of its own: ColorMatrix1,
    /// CalibrationIlluminant1 and a hue/saturation map with supported dimensions, a matching
    /// length and bounded, finite values. `Err` holds a short reason for the interface.
    fn embedded_profile(&self) -> Result<(), String> {
        let m = &self.color_matrix;
        if m.len() != 9 || m.iter().any(|v| !v.is_finite() || v.abs() > 16.0) {
            return Err("This DNG has no usable color matrix.".into());
        }
        let det = m[0] * (m[4] * m[8] - m[5] * m[7]) - m[1] * (m[3] * m[8] - m[5] * m[6]) + m[2] * (m[3] * m[7] - m[4] * m[6]);
        // The matrix maps XYZ to camera RGB: it must be invertible and keep a D65 white positive.
        let d65 = [0.9505, 1.0, 1.089];
        let white_ok = (0..3).all(|r| (0..3).map(|c| m[r * 3 + c] * d65[c]).sum::<f64>() > 0.0);
        if det.abs() < 1e-4 || !white_ok {
            return Err("This DNG's color matrix cannot be used.".into());
        }
        match self.illuminant {
            Some(i) if (1.0..=24.0).contains(&i) || i == 255.0 => {}
            _ => return Err("This DNG has no calibration illuminant for its color matrix.".into()),
        }
        if self.hsm_dims.is_empty() && self.hsm_data.is_empty() {
            return Err("This DNG has no embedded hue/saturation map.".into());
        }
        let d = &self.hsm_dims;
        let int = |v: f64| v.fract() == 0.0;
        if d.len() != 3 || !d.iter().all(|&v| int(v)) || !(1.0..=360.0).contains(&d[0]) || !(2.0..=64.0).contains(&d[1]) || !(1.0..=64.0).contains(&d[2]) {
            return Err("This DNG's hue/saturation map has unsupported dimensions.".into());
        }
        let n = (d[0] * d[1] * d[2]) as usize * 3;
        // Larger maps are not read by the quick check (it skips values over 4 KB).
        if n * 4 > 4096 {
            return Err("This DNG's hue/saturation map is larger than Pano360 has been tested with.".into());
        }
        if self.hsm_count != n || self.hsm_data.len() != n {
            return Err("This DNG's hue/saturation map has the wrong length.".into());
        }
        // Entries: hue shift in degrees, saturation scale, value scale.
        let ok = self.hsm_data.chunks_exact(3).all(|e| {
            e.iter().all(|v| v.is_finite()) && e[0].abs() <= 180.0 && (0.0..=4.0).contains(&e[1]) && (0.0..=4.0).contains(&e[2])
        });
        if !ok {
            return Err("This DNG's hue/saturation map has values out of range.".into());
        }
        Ok(())
    }
}

/// What the quick check found out about a DNG.
pub struct Inspection {
    pub layout: &'static Layout,
    /// `Ok` when the DNG's own color profile can be used (the Embedded RAW profile).
    pub embedded: Result<(), String>,
}

impl Dng {
    /// Read the header of a supported DNG (whole file in memory) and check the pixel data fits.
    pub fn parse(d: &[u8]) -> Result<Dng, String> {
        if d.len() < 16 || &d[..4] != b"II*\0" {
            return Err("This is not a DNG file from a supported camera (little-endian TIFF expected).".into());
        }
        let t = Tiff { d, base: 0 };
        let ifd = t.u32(4).ok_or("Damaged DNG header")? as usize;
        let hd = Header::read(&t, ifd)?;
        let layout = hd.check()?;
        let (w, h) = (hd.w, hd.h);
        let raw_offset = hd.offsets[0] as usize;
        if raw_offset.checked_add(w * h * 2).map(|end| end > d.len()).unwrap_or(true) {
            return Err("The DNG file is truncated.".into());
        }
        if hd.cfa.len() != 4 {
            return Err("The DNG has no 2 × 2 color filter pattern.".into());
        }
        let cfa = [hd.cfa[0] as u8, hd.cfa[1] as u8, hd.cfa[2] as u8, hd.cfa[3] as u8];
        let count = |c: u8| cfa.iter().filter(|&&v| v == c).count();
        if cfa.iter().any(|&c| c > 2) || count(0) != 1 || count(2) != 1 {
            return Err("Unsupported color filter pattern.".into());
        }
        let black = if hd.black.len() == 4 && hd.black_dim == [2.0, 2.0] {
            [hd.black[0] as f32, hd.black[1] as f32, hd.black[2] as f32, hd.black[3] as f32]
        } else if hd.black.len() == 1 {
            [hd.black[0] as f32; 4]
        } else if hd.black.is_empty() {
            [0.0; 4]
        } else {
            return Err("Unsupported black level layout.".into());
        };
        let white = hd.white.unwrap_or(65535.0) as f32;
        let max_black = black.iter().copied().fold(0.0, f32::max);
        if !black.iter().all(|b| b.is_finite() && *b >= 0.0) || !white.is_finite() || white <= max_black + 64.0 || white > 65535.0 {
            return Err("Implausible black or white level in the DNG.".into());
        }
        let as_shot = if hd.as_shot.len() == 3 && hd.as_shot.iter().all(|v| v.is_finite() && *v > 0.0) {
            [hd.as_shot[0] as f32, hd.as_shot[1] as f32, hd.as_shot[2] as f32]
        } else {
            [1.0; 3]
        };
        let color_matrix = (hd.color_matrix.len() == 9 && hd.color_matrix.iter().all(|v| v.is_finite()))
            .then(|| [0, 1, 2].map(|r| [0, 1, 2].map(|c| hd.color_matrix[r * 3 + c])));
        let mut info = crate::exif::parse_tiff(d);
        // ONE X2 files have no EXIF directory; their capture time is the main directory's DateTime.
        let date = hd.date.as_bytes();
        if info.taken.is_none() && date.len() >= 19 && date[4] == b':' && date[7] == b':' && hd.date.is_ascii() {
            let s = &hd.date;
            info.taken = Some(format!("{}-{}-{}T{}", &s[0..4], &s[5..7], &s[8..10], &s[11..19]));
        }
        let embedded = hd.embedded_profile();
        Ok(Dng { layout, width: w, height: h, raw_offset, cfa, black, white, as_shot, color_matrix, embedded, make: hd.make, model: hd.model, info })
    }

    #[inline]
    fn sample(&self, d: &[u8], x: usize, y: usize) -> f32 {
        let o = self.raw_offset + 2 * (y * self.width + x);
        u16::from_le_bytes([d[o], d[o + 1]]) as f32
    }
}

/// Cheap check before anything is developed or downloaded: reads only the TIFF header, the main
/// directory with the values it points to, and the trailer, never the sensor data. Returns the
/// camera layout.
pub fn quick_check(path: &std::path::Path) -> Result<&'static Layout, String> {
    inspect(path).map(|i| i.layout)
}

/// `quick_check` that also reports whether the DNG's own color profile is usable.
pub fn inspect(path: &std::path::Path) -> Result<Inspection, String> {
    use std::io::{Read, Seek, SeekFrom};
    let mut f = std::fs::File::open(path).map_err(|e| format!("Could not open the DNG: {e}"))?;
    let len = f.metadata().map_err(|e| e.to_string())?.len();
    let mut read_at = |at: u64, n: u64| -> Result<Vec<u8>, String> {
        if at.checked_add(n).map(|e| e > len).unwrap_or(true) || n > 4 << 20 {
            return Err("Damaged DNG header.".into());
        }
        let mut b = vec![0u8; n as usize];
        f.seek(SeekFrom::Start(at)).map_err(|e| e.to_string())?;
        f.read_exact(&mut b).map_err(|_| "Damaged DNG header.".to_string())?;
        Ok(b)
    };
    let head = read_at(0, 8).map_err(|_| "This file is too short to be a DNG.".to_string())?;
    if &head[..4] != b"II*\0" {
        return Err("This is not a DNG file from a supported camera.".into());
    }
    let ifd = u32::from_le_bytes([head[4], head[5], head[6], head[7]]) as u64;
    let n = u16::from_le_bytes(read_at(ifd, 2)?.try_into().unwrap_or([0, 0])) as u64;
    let entries = read_at(ifd + 2, n * 12)?;
    // One window covering the directory and every small value it points to (the camera writes
    // them next to each other; big blobs like opcode lists are skipped).
    let (mut lo, mut hi) = (ifd, ifd + 2 + n * 12);
    for e in entries.chunks_exact(12) {
        let bytes = type_size(u16::from_le_bytes([e[2], e[3]])) as u64 * u32::from_le_bytes([e[4], e[5], e[6], e[7]]) as u64;
        if bytes > 4 && bytes <= 4096 {
            let at = u32::from_le_bytes([e[8], e[9], e[10], e[11]]) as u64;
            lo = lo.min(at);
            hi = hi.max(at + bytes);
        }
    }
    let window = read_at(lo, hi - lo)?;
    let hd = Header::read(&Tiff { d: &window, base: lo as usize }, ifd as usize)?;
    let layout = hd.check()?;
    if hd.offsets[0] as u64 + hd.counts[0] as u64 > len {
        return Err("The DNG file is truncated.".into());
    }
    let tail = len.min(TRAILER as u64);
    let trailer = read_at(len - tail, tail)?;
    Geometry::for_capture(layout, &trailer, StitchChoice::Classic)?;
    Ok(Inspection { layout, embedded: hd.embedded_profile() })
}

// ---- INSP (the camera's dual-fisheye JPEG) ----------------------------------------------------------

/// Whether `p` is named as one of the camera's 360° photos.
pub fn is_insp(p: &std::path::Path) -> bool {
    p.extension().map(|e| e.eq_ignore_ascii_case("insp")).unwrap_or(false)
}

/// A validated ONE X2 or X5 360° photo in the camera's own JPEG container: the two fisheye images
/// side by side and the lens calibration stored after the image data.
pub struct Insp {
    pub layout: &'static Layout,
    pub make: String,
    pub model: String,
    /// Capture time and GPS from the photo's EXIF.
    pub info: PhotoInfo,
    /// Color profile segments (APP2) the photo carries, kept for the stitched copy.
    pub icc: Vec<crate::jpeg::Segment>,
    /// End of the JPEG data in the file (the trailing records are not part of the image).
    eoi: usize,
}

impl Insp {
    /// Check a whole file the way the window does before anything is decoded, and describe it:
    /// JPEG structure, camera, stored size, orientation and a consistent lens calibration. The
    /// image data is not decoded here.
    pub fn parse(d: &[u8]) -> Result<Insp, String> {
        let j = crate::jpeg::Jpeg::parse(d)?;
        let (mut tiff, mut frame, mut icc) = (None, None, Vec::new());
        for s in &j.head {
            if s.marker == 0xE1 && tiff.is_none() && s.data.starts_with(b"Exif\0\0") {
                tiff = Some(&s.data[6..]);
            } else if s.marker == 0xE2 && s.data.starts_with(b"ICC_PROFILE\0") {
                icc.push(s.clone());
            } else if (0xC0..=0xCF).contains(&s.marker) && s.marker != 0xC4 && s.marker != 0xC8 && s.marker != 0xCC && frame.is_none() && s.data.len() >= 6 {
                // Precision, height, width, component count.
                frame = Some((((s.data[1] as usize) << 8) | s.data[2] as usize, ((s.data[3] as usize) << 8) | s.data[4] as usize, s.data[5]));
            }
        }
        let (h, w, comps) = frame.ok_or("The file has no JPEG frame header.")?;
        let (make, model, orientation) = tiff.and_then(crate::exif::camera_tags).unwrap_or_default();
        let layout = identify(Format::Insp, &model, w, h)?;
        if comps != 3 {
            return Err(format!("This {} photo has {comps} color components; Pano360 reads the camera's own 360° photos.", layout.short));
        }
        if orientation != 1 {
            return Err(format!("This {} photo is stored with EXIF orientation {orientation}; Pano360 reads such photos only as shot.", layout.short));
        }
        // The image ends at its EOI marker (it cannot occur inside the coded data); the records follow.
        let eoi = j.rest.windows(2).position(|w| w == [0xFF, 0xD9]).ok_or("The JPEG data is truncated.")? + 2;
        Geometry::for_capture(layout, &j.rest[eoi..], StitchChoice::Classic)?;
        let info = tiff.map(crate::exif::parse_tiff).unwrap_or_default();
        Ok(Insp { layout, make, model, info, icc, eoi: d.len() - j.rest.len() + eoi })
    }

    /// Everything after the image data. The X5 puts a preview of about 4.9 MB behind the calibration
    /// and motion records, so a fixed window at the end of the file does not reach them.
    pub fn records<'a>(&self, d: &'a [u8]) -> &'a [u8] {
        &d[self.eoi..]
    }

    /// Decode the stored frame to RGB (the layout's sensor size).
    pub fn decode(&self, d: &[u8]) -> Result<Decoded, String> {
        let img = image::load_from_memory_with_format(&d[..self.eoi], image::ImageFormat::Jpeg)
            .map_err(|e| format!("Could not decode the photo: {e}"))?
            .to_rgb8();
        let (w, h) = (img.width() as usize, img.height() as usize);
        if (w, h) != self.layout.sensor {
            return Err(format!("The photo decodes to {w} × {h} instead of its stated {} × {}.", self.layout.sensor.0, self.layout.sensor.1));
        }
        Ok(Decoded { pixels: Pixels::Rgb8(img.into_raw()), w, h })
    }
}

// ---- Calibration records ------------------------------------------------------------------------------

/// The compact calibration record: per lens radial scale, center x, center y, two angles of
/// unknown meaning and roll (degrees), in calibration-canvas pixels.
#[derive(Clone, Debug, PartialEq)]
pub struct Compact {
    pub lens: [[f64; 6]; 2],
}

fn is_record_byte(c: u8) -> bool {
    c.is_ascii_digit() || c == b'.' || c == b'-' || c == b'_'
}

/// Find and validate the compact record "2_<12 numbers>_<canvas w>_<canvas h>_" for `layout`
/// (values in the layout's record canvas). The record must start at a field boundary; extended
/// records (more fields before the canvas) never match. Every valid copy must agree: conflicting
/// duplicates count as missing.
pub fn compact_record(trailer: &[u8], layout: &Layout) -> Option<Compact> {
    let canvas = (layout.record_canvas.0.to_string(), layout.record_canvas.1.to_string());
    let mut found: Option<Compact> = None;
    let mut i = 0;
    while i + 2 < trailer.len() {
        if trailer[i] == b'2' && trailer[i + 1] == b'_' && (i == 0 || !is_record_byte(trailer[i - 1])) {
            let end = trailer[i..].iter().position(|&c| !is_record_byte(c)).map(|p| i + p).unwrap_or(trailer.len());
            if let Some(c) = parse_compact(&trailer[i..end], &canvas, layout) {
                match &found {
                    Some(f) if *f != c => return None,
                    _ => found = Some(c),
                }
            }
            i = end;
        }
        i += 1;
    }
    found
}

fn parse_compact(rec: &[u8], canvas: &(String, String), layout: &Layout) -> Option<Compact> {
    let text = std::str::from_utf8(rec).ok()?;
    let tok: Vec<&str> = text.split('_').collect();
    // "2", twelve numbers, canvas width and height, then the separator before the next field.
    if tok.len() < 16 || tok[0] != "2" || tok[13] != canvas.0 || tok[14] != canvas.1 {
        return None;
    }
    let mut v = [0.0f64; 12];
    for (k, t) in tok[1..13].iter().enumerate() {
        v[k] = t.parse().ok().filter(|x: &f64| x.is_finite())?;
    }
    let c = Compact { lens: [[v[0], v[1], v[2], v[3], v[4], v[5]], [v[6], v[7], v[8], v[9], v[10], v[11]]] };
    validate_compact(&c, layout).then_some(c)
}

/// Plausibility: radius about half a lens square, each center inside its own lens half near the
/// middle, small angles and the expected roll.
fn validate_compact(c: &Compact, layout: &Layout) -> bool {
    let k = layout.record_scale();
    let side = layout.lens_side();
    (0..2).all(|i| {
        let l = &c.lens[i];
        let (x, y, w, h) = layout.lens_rect(i);
        let (cx, cy) = (x as f64 + w as f64 / 2.0, y as f64 + h as f64 / 2.0);
        let r = l[0] * k / side;
        let off = ((l[1] * k - cx).powi(2) + (l[2] * k - cy).powi(2)).sqrt() / side;
        let mut droll = (l[5] - layout.optics.roll[i]).rem_euclid(360.0);
        if droll > 180.0 {
            droll = 360.0 - droll;
        }
        (0.40..=0.60).contains(&r) && off < 0.1 && l[3].abs() < 10.0 && l[4].abs() < 10.0 && droll < 10.0
    })
}

/// Lens centers from the extended X5 record ("2_…_10752_5376_113_…") in the file's trailer.
fn calibration(trailer: &[u8]) -> Option<[[f64; 2]; 2]> {
    let re = regex::bytes::Regex::new(r"(?-u)2_\d{4}\.\d+_[.\d_-]+_10752_5376_113_\d{4}\.[.\d_-]+").ok()?;
    let m = re.find(trailer)?;
    let f: Vec<&[u8]> = m.as_bytes().split(|&c| c == b'_').collect();
    let num = |i: usize| -> Option<f64> { std::str::from_utf8(f.get(i)?).ok()?.parse().ok().filter(|v: &f64| v.is_finite()) };
    let c = [[num(2)?, num(3)?], [num(18)?, num(19)?]];
    // Each center inside its own half of the 10752-wide canvas, near the middle.
    let ok = (0..2).all(|i| (c[i][0] - (2 * i + 1) as f64 * 2688.0).abs() < 540.0 && (c[i][1] - 2688.0).abs() < 540.0);
    ok.then_some(c)
}

/// The camera's trailing records, last one first, as (kind, data): each is followed by its version, kind
/// and length, and the file ends with 72 other bytes.
fn trailing_records(trailer: &[u8]) -> Vec<(u8, &[u8])> {
    let mut out = Vec::new();
    let Some(mut end) = trailer.len().checked_sub(72) else { return out };
    while out.len() < 16 && end >= 6 {
        let len = u32::from_le_bytes([trailer[end - 4], trailer[end - 3], trailer[end - 2], trailer[end - 1]]) as usize;
        let Some(start) = (end - 6).checked_sub(len) else { break };
        out.push((trailer[end - 5], &trailer[start..end - 6]));
        end = start;
    }
    out
}

/// Capture time in microseconds from the metadata record (kind 1, protocol buffer field 24), on the
/// clock of the motion samples.
fn capture_time(meta: &[u8]) -> Option<u64> {
    let mut i = 0;
    let varint = |i: &mut usize| -> Option<u64> {
        let mut v = 0u64;
        for shift in (0..64).step_by(7) {
            let b = *meta.get(*i)?;
            *i += 1;
            v |= ((b & 127) as u64) << shift;
            if b < 128 {
                return Some(v);
            }
        }
        None
    };
    while i < meta.len() {
        let tag = varint(&mut i)?;
        match tag & 7 {
            0 => {
                let v = varint(&mut i)?;
                if tag >> 3 == 24 {
                    return Some(v);
                }
            }
            1 => i += 8,
            2 => {
                let n = varint(&mut i)?;
                i = i.checked_add(usize::try_from(n).ok()?)?;
            }
            5 => i += 4,
            _ => return None,
        }
    }
    None
}

/// Motion samples this close to the capture count for leveling, in microseconds. The usual record
/// covers exactly this span.
const LEVEL_SPAN: u64 = 50_000;

/// Rotation that levels the horizon, from the camera's gravity samples (record type 3: 20-byte
/// samples, a time and gravity axes in camera order) around the capture. Some photos hold several
/// seconds of motion, in which the camera was still being moved. `None` if no plausible reading exists.
fn gravity_level(trailer: &[u8]) -> Option<[[f64; 3]; 3]> {
    let records = trailing_records(trailer);
    let capture = records.iter().filter(|r| r.0 == 1).find_map(|r| capture_time(r.1));
    for (_, rec) in records.iter().filter(|r| r.0 == 3 && !r.1.is_empty() && r.1.len() % 20 == 0) {
        let time = |s: &[u8]| u64::from_le_bytes([s[0], s[1], s[2], s[3], s[4], s[5], s[6], s[7]]);
        let mut samples: Vec<&[u8]> = rec.chunks_exact(20).collect();
        let span = time(samples[samples.len() - 1]).saturating_sub(time(samples[0]));
        if span > 2 * LEVEL_SPAN {
            let Some(t) = capture else { continue };
            samples.retain(|s| time(s).abs_diff(t) <= LEVEL_SPAN);
            if samples.is_empty() {
                continue;
            }
        }
        let g: [f64; 3] = std::array::from_fn(|c| {
            let mut v: Vec<f64> = samples.iter().map(|s| u16::from_le_bytes([s[8 + 2 * c], s[9 + 2 * c]]) as f64).collect();
            median(&mut v) - 32768.0
        });
        let norm = (g[0] * g[0] + g[1] * g[1] + g[2] * g[2]).sqrt();
        if (850.0..1200.0).contains(&norm) {
            let down = [g[2] / norm, -g[0] / norm, g[1] / norm];
            // axis = (0, 1, 0) × down
            let axis = [down[2], 0.0, -down[0]];
            let an = (axis[0] * axis[0] + axis[2] * axis[2]).sqrt();
            if an < 1e-6 {
                return Some([[1.0, 0.0, 0.0], [0.0, down[1], 0.0], [0.0, 0.0, down[1]]]);
            }
            let ang = down[1].clamp(-1.0, 1.0).acos() / an;
            return Some(rotvec([axis[0] * ang, axis[1] * ang, axis[2] * ang]));
        }
    }
    None
}

fn median(v: &mut [f64]) -> f64 {
    v.sort_by(|a, b| a.total_cmp(b));
    let n = v.len();
    if n % 2 == 1 { v[n / 2] } else { (v[n / 2 - 1] + v[n / 2]) / 2.0 }
}

const IDENTITY: [[f64; 3]; 3] = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];

fn rotvec(v: [f64; 3]) -> [[f64; 3]; 3] {
    let th = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    if th < 1e-12 {
        return IDENTITY;
    }
    let (x, y, z) = (v[0] / th, v[1] / th, v[2] / th);
    let (s, c) = th.sin_cos();
    let k = 1.0 - c;
    [
        [c + x * x * k, x * y * k - z * s, x * z * k + y * s],
        [y * x * k + z * s, c + y * y * k, y * z * k - x * s],
        [z * x * k - y * s, z * y * k + x * s, c + z * z * k],
    ]
}

fn mul64(a: &[[f64; 3]; 3], b: &[[f64; 3]; 3]) -> [[f64; 3]; 3] {
    let mut r = [[0.0; 3]; 3];
    for i in 0..3 {
        for j in 0..3 {
            r[i][j] = (0..3).map(|k| a[i][k] * b[k][j]).sum();
        }
    }
    r
}

fn to32(m: &[[f64; 3]; 3]) -> Mat3 {
    m.map(|r| r.map(|v| v as f32))
}

// ---- Geometry -------------------------------------------------------------------------------------------

/// Which X5 geometry to use. ONE X2 files always use the shared one.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum StitchChoice {
    /// `x5-factory-1`, `x2-factory-1`: the lens calibration in the photo, as the maker uses it.
    #[default]
    Camera,
    /// The method before it: `x5-72mp-1` (fixed lens curves) or `dual-x2-1`.
    Classic,
}

impl StitchChoice {
    /// The geometry this choice prefers for a camera. "Classic" is the earlier method of each one.
    pub fn kind(self, layout: &Layout) -> GeometryKind {
        match self {
            StitchChoice::Camera => GeometryKind::Factory,
            StitchChoice::Classic if layout.geometries.contains(&GeometryKind::Classic) => GeometryKind::Classic,
            StitchChoice::Classic => GeometryKind::Shared,
        }
    }

    pub fn parse(s: &str) -> Option<StitchChoice> {
        match s.to_ascii_lowercase().as_str() {
            "camera" | "x5-factory-1" | "x2-factory-1" => Some(StitchChoice::Camera),
            "classic" | "x5-72mp-1" | "dual-x2-1" => Some(StitchChoice::Classic),
            _ => None,
        }
    }
}

/// How one capture maps viewing directions to the sensor.
#[derive(Clone, Debug)]
pub enum Geometry {
    Factory(Factory),
    Classic(Classic),
    Shared(Shared),
}

/// The `x5-72mp-1` geometry.
#[derive(Clone, Debug)]
pub struct Classic {
    /// Optical centers in stored pixels.
    center: [[f32; 2]; 2],
    /// Radius unit in stored pixels.
    unit: f32,
    /// World direction → lens coordinates (z = optical axis), including the leveling.
    rot: [Mat3; 2],
    /// Inverse of the fisheye model θ = r·(k1 + r²·(k2 + r²·k3)) per lens.
    inv: [Inverse; 2],
    leveled: bool,
}

/// Radius unit of the classic lens model: a quarter of the X5 frame width.
const CLASSIC_R: f32 = 2976.0;
/// Blend weight slope of the classic geometry.
const CLASSIC_SLOPE: f32 = 12.0;

impl Classic {
    fn new(center: [[f32; 2]; 2], rot: [Mat3; 2], poly: [[f32; 3]; 2], leveled: bool) -> Classic {
        Classic { center, unit: CLASSIC_R, rot, inv: [Inverse::new(poly[0]), Inverse::new(poly[1])], leveled }
    }
    fn from_trailer(layout: &Layout, trailer: &[u8], level: Option<[[f64; 3]; 3]>) -> Option<Classic> {
        // The extended record, fixed coefficients and offsets below belong to the X5 72 MP frame.
        if layout.optics != &X5_OPTICS || layout.sensor != X5.sensor || layout.record_canvas != X5.record_canvas {
            return None;
        }
        let c = calibration(trailer)?;
        let l = level.unwrap_or(IDENTITY);
        // Fixed inter-lens transform and fisheye models estimated on two captures (x5.py).
        let back = mul64(&rotvec([-0.0024, 0.0027, 0.0078]), &[[-1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, -1.0]]);
        let shift = [[0.0006f64, -0.0003], [-0.0019, -0.0003]];
        let scale = X5.sensor.0 as f64 / X5.record_canvas.0 as f64;
        let center = [0, 1].map(|i| {
            [(c[i][0] * scale + CLASSIC_R as f64 * shift[i][0]) as f32, (c[i][1] * scale + CLASSIC_R as f64 * shift[i][1]) as f32]
        });
        let mut c = Classic::new(center, [to32(&l), to32(&mul64(&back, &l))], [[2.11, -0.45, 0.29], [2.104, -0.42, 0.25]], level.is_some());
        // Sensor pixels → stored pixels.
        let (crop, zoom) = (layout.lens_crop as f32, layout.lens_zoom() as f32);
        for (i, p) in c.center.iter_mut().enumerate() {
            let (x, y, ..) = layout.lens_rect(i);
            *p = [(p[0] - x - crop) * zoom + x, (p[1] - y - crop) * zoom + y];
        }
        c.unit *= zoom;
        Some(c)
    }
    #[inline]
    fn point(&self, lens: usize, ray: [f32; 3]) -> [f32; 2] {
        let a = crate::render::apply(&self.rot[lens], ray);
        let t = a[2].clamp(-1.0, 1.0).acos();
        let k = self.unit * self.inv[lens].radius(t) / t.sin().max(1e-6);
        [self.center[lens][0] + a[0] * k, self.center[lens][1] + a[1] * k]
    }
}

/// The full lens calibration of one lens: the unified (sphere) lens model's values, the center
/// counted from the corner of the lens's own square in the calibration's pixels.
#[derive(Clone, Debug, PartialEq)]
struct LensRecord {
    xi: f64,
    focal: [f64; 2],
    center: [f64; 2],
    /// Mounting angles in degrees; the last one is the roll.
    angles: [f64; 3],
    /// Radial (5), tangential (4) and thin prism (4) terms.
    d: [f64; 13],
}

/// How a camera writes its full calibration record "2_<lens 0>_<lens 1>_<version>".
#[derive(Debug, PartialEq)]
struct RecordForm {
    version: i64,
    /// Values per lens; the last three are the canvas and a crop code.
    len: usize,
    /// Side by side canvas; one lens's square is as high as it.
    canvas: (u32, u32),
    /// Where the distortion terms go in `LensRecord::d`; they start at value 11.
    terms: &'static [usize],
    /// The sensor's lens image shows this many pixels more than the calibration's on each side.
    border: f64,
}

static X5_RECORD: RecordForm = RecordForm { version: 6, len: 27, canvas: (10752, 5376), terms: &[0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12], border: 288.0 };
static ONE_X2_RECORD: RecordForm = RecordForm { version: 3, len: 19, canvas: (6080, 3040), terms: &[0, 1, 2, 5, 6], border: 0.0 };

/// Blend weight slope of the factory geometry (a blend 4.8° wide).
const FACTORY_SLOPE: f32 = 12.0;
/// Directions more than about 107° from a lens's axis are outside its picture.
const FACTORY_MIN_Z: f32 = -0.3;

/// The full calibration record. The last valid copy counts.
fn factory_record(trailer: &[u8], optics: &Optics) -> Option<[LensRecord; 2]> {
    let form = optics.record;
    let mut found = None;
    for rec in trailer.split(|&c| !is_record_byte(c)) {
        let Ok(text) = std::str::from_utf8(rec) else { continue };
        let mut tok = text.split('_');
        if tok.next() != Some("2") {
            continue;
        }
        let v: Vec<f64> = tok.map_while(|t| t.parse().ok().filter(|x: &f64| x.is_finite())).take(2 * form.len + 1).collect();
        if v.len() < 2 * form.len + 1 || v[2 * form.len] as i64 >> 16 != form.version {
            continue;
        }
        let side = form.canvas.1 as f64;
        let lens = [0, 1].map(|l| {
            let p = &v[l * form.len..][..form.len];
            let mut d = [0.0; 13];
            for (k, &t) in form.terms.iter().enumerate() {
                d[t] = p[11 + k];
            }
            LensRecord { xi: p[0], focal: [p[1], p[2]], center: [p[3] - side * l as f64, p[4]], angles: [p[5], p[6], p[7]], d }
        });
        let canvas = |l: usize| (v[(l + 1) * form.len - 3], v[(l + 1) * form.len - 2]) == (form.canvas.0 as f64, side);
        if (0..2).all(|l| canvas(l) && plausible_factory(&lens[l], optics, l)) {
            found = Some(lens);
        }
    }
    found
}

/// Focal lengths, center (in its own square) and angles of one lens are as expected.
fn plausible_factory(p: &LensRecord, optics: &Optics, lens: usize) -> bool {
    let side = optics.record.canvas.1 as f64;
    (0.3..4.0).contains(&p.xi)
        && p.focal.iter().all(|v| (side * 0.4..side * 1.6).contains(v))
        && p.center.iter().all(|v| (v - side / 2.0).abs() < side * 0.1)
        && p.angles[0].abs() < 10.0
        && p.angles[1].abs() < 10.0
        && (p.angles[2] - optics.roll[lens]).abs() < 10.0
}

/// ONE X2 DNGs carry only the compact record. The camera's INSPs carry both, and the two differ by
/// the same small amounts per lens: this is one camera's full record with the photo's own size,
/// center and angles put in. For that camera it gives its full record exactly.
fn one_x2_from_compact(c: &Compact, layout: &Layout) -> Option<[LensRecord; 2]> {
    const FULL: &[u8] = b"2_1.728590_2316.730_2316.670_1528.930_1521.120_0.725_-0.349_179.662_0.000000_0.000000_0.000000_0.23022136_-0.16809623_-0.92443156_-0.00077146_0.00127858_6080_3040_41_1.728590_2323.590_2323.100_4565.130_1513.470_-0.731_-0.746_0.846_0.000252_-0.001756_-0.021508_0.24746321_-0.26876006_-0.76507002_0.00172660_-0.00051559_6080_3040_41_199680";
    /// Size, center and angles of the same camera's compact record.
    const COMPACT: [[f64; 6]; 2] = [[1477.600, 1533.510, 1518.850, 0.618, -0.438, 179.695], [1482.690, 1522.230, 1518.670, -0.558, -0.605, 0.827]];
    let mut full = factory_record(FULL, &ONE_X2_OPTICS)?;
    for (i, (f, c0)) in full.iter_mut().zip(&COMPACT).enumerate() {
        let (x, y, ..) = layout.lens_rect(i);
        let l = &c.lens[i];
        f.focal = f.focal.map(|v| v * l[0] / c0[0]);
        f.center = [f.center[0] + l[1] - x as f64 - c0[1], f.center[1] + l[2] - y as f64 - c0[2]];
        f.angles = std::array::from_fn(|k| f.angles[k] + l[3 + k] - c0[3 + k]);
    }
    (0..2).all(|l| plausible_factory(&full[l], &ONE_X2_OPTICS, l)).then_some(full)
}

/// The `x5-factory-1` and `x2-factory-1` geometry: the unified (sphere) lens model with radial,
/// tangential and thin prism terms, using the values the camera stores in each photo. In the camera
/// frame z is lens 0's axis; x and y are right and down in the picture of a lens rolled by 90°.
#[derive(Clone, Debug)]
pub struct Factory {
    id: &'static str,
    lens: [FactoryLens; 2],
    /// World direction → camera frame (leveling).
    level: Mat3,
    leveled: bool,
}

#[derive(Clone, Debug)]
struct FactoryLens {
    /// Camera frame → lens coordinates.
    rot: Mat3,
    xi: f32,
    focal: [f32; 2],
    /// Center in stored pixels.
    center: [f32; 2],
    d: [f32; 13],
}

impl FactoryLens {
    fn new(p: &LensRecord, lens: usize, layout: &Layout) -> FactoryLens {
        let rad = |d: f64| d.to_radians();
        let (rx, ry, rz) = (|d: f64| rotvec([rad(d), 0.0, 0.0]), |d: f64| rotvec([0.0, rad(d), 0.0]), |d: f64| rotvec([0.0, 0.0, rad(d)]));
        let turn = |a: f64, b: f64, g: f64| mul64(&ry(b + 90.0), &mul64(&rz(a), &rx(g)));
        // `nominal` is a perfectly mounted lens 0; its axes are the camera frame. The record's own
        // reference frame cancels out except for the tilt of each lens.
        let base = mul64(&rx(90.0), &ry(90.0));
        let nominal = mul64(&turn(0.0, 0.0, 90.0), &base);
        let back: [[f64; 3]; 3] = std::array::from_fn(|i| std::array::from_fn(|j| nominal[j][i]));
        let mut m = turn(p.angles[0], p.angles[1], p.angles[2]);
        if lens == 1 {
            m = mul64(&m, &rz(180.0));
        }
        let (x, y, ..) = layout.lens_rect(lens);
        // Calibration pixels → stored pixels.
        let (border, zoom) = (layout.optics.record.border - layout.lens_crop, layout.lens_zoom());
        FactoryLens {
            rot: to32(&mul64(&mul64(&m, &base), &back)),
            xi: p.xi as f32,
            focal: p.focal.map(|v| (v * zoom) as f32),
            center: [((p.center[0] + border) * zoom + x as f64) as f32, ((p.center[1] + border) * zoom + y as f64) as f32],
            d: p.d.map(|v| v as f32),
        }
    }

    /// Stored pixel for camera-frame direction `v`; NaN far outside the lens's picture.
    #[inline]
    fn project(&self, v: [f32; 3]) -> [f32; 2] {
        let a = crate::render::apply(&self.rot, v);
        let z = a[2] + self.xi;
        if a[2] < FACTORY_MIN_Z || z < 1e-3 {
            return [f32::NAN; 2];
        }
        let (x, y, d) = (a[0] / z, a[1] / z, &self.d);
        let r2 = x * x + y * y;
        let radial = 1.0 + r2 * (d[0] + r2 * (d[1] + r2 * (d[2] + r2 * (d[3] + r2 * d[4]))));
        let (p, q) = (d[5] + d[7] * r2, d[6] + d[8] * r2);
        let xd = x * radial + p * (r2 + 2.0 * x * x) + 2.0 * x * y * q + r2 * (d[9] + r2 * d[11]);
        let yd = y * radial + q * (r2 + 2.0 * y * y) + 2.0 * x * y * p + r2 * (d[10] + r2 * d[12]);
        [self.center[0] + self.focal[0] * xd, self.center[1] + self.focal[1] * yd]
    }
}

impl Factory {
    fn from_trailer(layout: &Layout, trailer: &[u8], level: Option<[[f64; 3]; 3]>) -> Option<Factory> {
        let own = factory_record(trailer, layout.optics);
        let p = if layout.optics == &ONE_X2_OPTICS { own.or_else(|| one_x2_from_compact(&compact_record(trailer, layout)?, layout)) } else { own }?;
        let id = if layout.optics == &ONE_X2_OPTICS { "x2-factory-1" } else { "x5-factory-1" };
        Some(Factory { id, lens: [0, 1].map(|l| FactoryLens::new(&p[l], l, layout)), level: to32(&level.unwrap_or(IDENTITY)), leveled: level.is_some() })
    }
}

/// A fitted shared-geometry profile (`assets/raw/geometry/*.json`).
#[derive(Clone, Debug, Deserialize)]
struct ProfileData {
    id: String,
    model: String,
    sensor: [usize; 2],
    canvas: [u32; 2],
    radial_base: f64,
    radial_step: f64,
    angle_steps: f64,
    blend_slope: f64,
    /// Rows: radial sum, angular displacement; columns: constant, cos, sin of the azimuth.
    harmonics: [[f64; 3]; 2],
}

fn shared_profile(layout: &Layout) -> Result<ProfileData, String> {
    let o = layout.optics;
    let p: ProfileData = serde_json::from_str(o.shared).map_err(|e| format!("Broken stitch profile: {e}"))?;
    let finite = p.harmonics.iter().flatten().chain([&p.radial_base, &p.radial_step, &p.angle_steps, &p.blend_slope]).all(|v| v.is_finite());
    if !finite
        || p.model != layout.camera
        || (p.sensor[0], p.sensor[1]) != o.frame
        || (p.canvas[0], p.canvas[1]) != o.canvas
        || p.angle_steps < 1.0
        || p.blend_slope <= 0.0
    {
        return Err(format!("Stitch profile {} does not fit {}.", p.id, layout.camera));
    }
    Ok(p)
}

/// The shared dual-fisheye geometry (port of `project` and `render_dual` in dual_render.py).
#[derive(Clone, Debug)]
pub struct Shared {
    id: String,
    /// Per lens: radial scale, center x, center y (sensor pixels), angle offset (radians).
    lens: [[f64; 4]; 2],
    h: [[f64; 3]; 2],
    radial_base: f64,
    radial_step: f64,
    /// Radians per angular index step.
    angle_unit: f64,
    slope: f32,
    /// World direction → camera coordinates (leveling).
    level: Mat3,
    leveled: bool,
    /// Stored minus canonical position per lens (the layout's storage offset).
    shift: [[f64; 2]; 2],
}

impl Shared {
    fn new(layout: &Layout, c: &Compact, level: Option<[[f64; 3]; 3]>) -> Result<Shared, String> {
        let p = shared_profile(layout)?;
        // Record values → stored pixels → canonical frame (storage offset only).
        let k = layout.record_scale();
        let sh = layout.lens_shift;
        let lens = [0, 1].map(|i| {
            let l = &c.lens[i];
            [l[0] * k, l[1] * k - sh[i][0], l[2] * k - sh[i][1], (90.0 - l[5]).to_radians()]
        });
        Ok(Shared {
            id: p.id,
            lens,
            h: p.harmonics,
            radial_base: p.radial_base,
            radial_step: p.radial_step,
            angle_unit: 2.0 * std::f64::consts::PI / p.angle_steps,
            slope: p.blend_slope as f32,
            level: to32(&level.unwrap_or(IDENTITY)),
            leveled: level.is_some(),
            shift: sh,
        })
    }

    /// Sensor position of camera-space direction `v` (unit length) in lens `i`: azimuth-dependent
    /// radial and angular corrections, with the radial one tapered towards the lens center.
    pub fn project(&self, i: usize, v: [f64; 3]) -> [f64; 2] {
        use std::f64::consts::{FRAC_PI_2, PI};
        let u = v[1].atan2(v[0]);
        let (su, cu) = u.sin_cos();
        let dr = self.h[0][0] + self.h[0][1] * cu + self.h[0][2] * su;
        let dy = self.h[1][0] + self.h[1][1] * cu + self.h[1][2] * su;
        let t = v[2].clamp(-1.0, 1.0).acos();
        let q = if i == 0 { t } else { PI - t } / FRAC_PI_2;
        let [r, cx, cy, off] = self.lens[i];
        let angle = if i == 0 { u } else { PI - u - dy * self.angle_unit } + off;
        let taper = q.min(1.0).powi(3);
        let rr = r * (q * (self.radial_base + self.radial_step * self.h[0][0]) + self.radial_step * (dr - self.h[0][0]) * taper);
        let (sa, ca) = angle.sin_cos();
        [cx + rr * ca, cy + rr * sa]
    }

    /// Weight of lens 0 for camera-space direction `v`.
    pub fn weight0(&self, v: [f32; 3]) -> f32 {
        (0.5 + self.slope * v[2]).clamp(0.0, 1.0)
    }
}

impl Geometry {
    /// Geometry of one capture from the records in its file: the last 1 MB of a DNG, everything
    /// after the image data of an INSP.
    ///
    /// The layout lists the geometries it supports, default first. `choice` moves the chosen one
    /// to the front when the layout supports it; when the file lacks the record a geometry needs,
    /// the next one is tried (X5 files without the full record keep the classic geometry; the
    /// shared one only opens X5 files that have neither). Gravity leveling only for layouts whose policy says so.
    pub fn for_capture(layout: &'static Layout, trailer: &[u8], choice: StitchChoice) -> Result<Geometry, String> {
        let missing = || format!("This {} {} has no lens calibration that Pano360 understands.", layout.short, layout.format.name());
        let level = match layout.leveling {
            Leveling::Gravity => gravity_level(trailer),
            Leveling::AsShot => None,
        };
        let want = choice.kind(layout);
        let order = layout.geometries.iter().filter(|&&g| g == want).chain(layout.geometries.iter().filter(|&&g| g != want));
        for kind in order {
            match kind {
                GeometryKind::Factory => {
                    if let Some(f) = Factory::from_trailer(layout, trailer, level) {
                        return Ok(Geometry::Factory(f));
                    }
                }
                GeometryKind::Classic => {
                    if let Some(c) = Classic::from_trailer(layout, trailer, level) {
                        return Ok(Geometry::Classic(c));
                    }
                }
                GeometryKind::Shared => {
                    if let Some(c) = compact_record(trailer, layout) {
                        return Shared::new(layout, &c, level).map(Geometry::Shared);
                    }
                }
            }
        }
        Err(missing())
    }

    pub fn kind(&self) -> GeometryKind {
        match self {
            Geometry::Factory(_) => GeometryKind::Factory,
            Geometry::Classic(_) => GeometryKind::Classic,
            Geometry::Shared(_) => GeometryKind::Shared,
        }
    }

    /// Provenance ID of the geometry.
    pub fn id(&self) -> &str {
        match self {
            Geometry::Factory(f) => f.id,
            Geometry::Classic(_) => "x5-72mp-1",
            Geometry::Shared(s) => &s.id,
        }
    }

    pub fn leveled(&self) -> bool {
        match self {
            Geometry::Factory(f) => f.leveled,
            Geometry::Classic(c) => c.leveled,
            Geometry::Shared(s) => s.leveled,
        }
    }

    /// Weight of lens 0 and the camera-space direction for world direction `ray`.
    #[inline]
    fn weight0(&self, ray: [f32; 3]) -> (f32, [f32; 3]) {
        match self {
            Geometry::Factory(f) => {
                let v = crate::render::apply(&f.level, ray);
                ((0.5 + FACTORY_SLOPE * v[2]).clamp(0.0, 1.0), v)
            }
            Geometry::Classic(c) => {
                let a0 = crate::render::apply(&c.rot[0], ray);
                ((0.5 + CLASSIC_SLOPE * a0[2]).clamp(0.0, 1.0), ray)
            }
            Geometry::Shared(s) => {
                let v = crate::render::apply(&s.level, ray);
                (s.weight0(v), v)
            }
        }
    }

    /// Sensor point of `lens` for world direction `ray` (`cam` from `weight0`).
    #[inline]
    fn point(&self, lens: usize, ray: [f32; 3], cam: [f32; 3]) -> [f32; 2] {
        match self {
            Geometry::Factory(f) => f.lens[lens].project(cam),
            Geometry::Classic(c) => c.point(lens, ray),
            Geometry::Shared(s) => {
                let p = s.project(lens, [cam[0] as f64, cam[1] as f64, cam[2] as f64]);
                [(p[0] + s.shift[lens][0]) as f32, (p[1] + s.shift[lens][1]) as f32]
            }
        }
    }

    /// World → seam frame: z is lens 0's side of the seam (z = 0 is the middle of the overlap).
    /// Classic uses its first lens rotation, the others the leveling (each already includes it).
    pub fn seam_frame(&self) -> Mat3 {
        match self {
            Geometry::Factory(f) => f.level,
            Geometry::Classic(c) => c.rot[0],
            Geometry::Shared(s) => s.level,
        }
    }

    /// Viewer direction (`render::lonlat_to_dir`) → seam frame. The viewer's axes all point the
    /// other way than those of `pixel_ray`.
    pub fn seam_in_view(&self) -> Mat3 {
        self.seam_frame().map(|row| row.map(|v| -v))
    }

    /// Blend slope across the seam (weight of lens 0 = 0.5 + slope · z in the seam frame).
    pub fn blend_slope(&self) -> f32 {
        match self {
            Geometry::Factory(_) => FACTORY_SLOPE,
            Geometry::Classic(_) => CLASSIC_SLOPE,
            Geometry::Shared(s) => s.slope,
        }
    }

    /// Stored-frame point of `lens` for world direction `ray` if it lies inside that lens's own
    /// rectangle, regardless of the blend weight (both lenses can be queried in the overlap).
    #[inline]
    pub fn lens_point(&self, layout: &Layout, lens: usize, ray: [f32; 3]) -> Option<[f32; 2]> {
        let (_, cam) = self.weight0(ray);
        let p = self.point(lens, ray, cam);
        inside(layout, lens, p).then_some(p)
    }
}

/// Whether stored point `p` lies inside lens `lens`'s own rectangle.
#[inline]
fn inside(layout: &Layout, lens: usize, p: [f32; 2]) -> bool {
    let (x, y, w, h) = layout.lens_rect(lens);
    p[0].is_finite() && p[1].is_finite() && p[0] >= x - 0.5 && p[0] < x + w - 0.5 && p[1] >= y - 0.5 && p[1] < y + h - 0.5
}

/// Inverse of the classic fisheye model as a lookup table over θ.
#[derive(Clone, Debug)]
struct Inverse {
    t_max: f32,
    r: Vec<f32>,
}

impl Inverse {
    const N: usize = 4096;
    fn new(k: [f32; 3]) -> Inverse {
        let theta = |r: f32| r * (k[0] + r * r * (k[1] + r * r * k[2]));
        let t_max = theta(1.0);
        // Invert a monotonic function by bisection at each table point.
        let r = (0..=Self::N)
            .map(|i| {
                let t = t_max * i as f32 / Self::N as f32;
                let (mut lo, mut hi) = (0.0f32, 1.0f32);
                for _ in 0..40 {
                    let mid = 0.5 * (lo + hi);
                    if theta(mid) < t { lo = mid } else { hi = mid }
                }
                0.5 * (lo + hi)
            })
            .collect();
        Inverse { t_max, r }
    }
    #[inline]
    fn radius(&self, t: f32) -> f32 {
        if t >= self.t_max {
            return 1.0;
        }
        let x = (t.max(0.0) / self.t_max) * Self::N as f32;
        let i = (x as usize).min(Self::N - 1);
        let f = x - i as f32;
        self.r[i] + (self.r[i + 1] - self.r[i]) * f
    }
}

// ---- Stitching ----------------------------------------------------------------------------------------

/// A source image for stitching: interleaved RGB covering the whole sensor frame at any scale
/// (the quick preview's binned image or the full development).
pub struct Source<'a, T> {
    pub rgb: &'a [T],
    pub w: usize,
    pub h: usize,
}

impl<T: Copy + Into<f32>> Source<'_, T> {
    /// Bilinear sample at source pixel coordinates (pixel centers at integers); black outside.
    #[inline]
    fn bilinear(&self, x: f32, y: f32) -> [f32; 3] {
        let (x0, y0) = (x.floor(), y.floor());
        let (fx, fy) = (x - x0, y - y0);
        let (x0, y0) = (x0 as i64, y0 as i64);
        let mut o = [0.0f32; 3];
        for (dy, wy) in [(0, 1.0 - fy), (1, fy)] {
            let yy = y0 + dy;
            if yy < 0 || yy >= self.h as i64 || wy == 0.0 {
                continue;
            }
            for (dx, wx) in [(0, 1.0 - fx), (1, fx)] {
                let xx = x0 + dx;
                if xx < 0 || xx >= self.w as i64 || wx == 0.0 {
                    continue;
                }
                let i = (yy as usize * self.w + xx as usize) * 3;
                let wgt = wx * wy;
                o[0] += self.rgb[i].into() * wgt;
                o[1] += self.rgb[i + 1].into() * wgt;
                o[2] += self.rgb[i + 2].into() * wgt;
            }
        }
        o
    }
}

/// Decoded pixels of a whole stored frame, from either source kind: a developed 16-bit RGB DNG or a
/// natively decoded 8-bit RGB JPEG. Both go through the same stitch.
pub enum Pixels {
    Rgb16(Vec<u16>),
    Rgb8(Vec<u8>),
}

pub struct Decoded {
    pub pixels: Pixels,
    pub w: usize,
    pub h: usize,
}

impl Decoded {
    /// Stitch into an `out_w` × `out_w/2` panorama (see `stitch`).
    pub fn stitch(&self, geo: &Geometry, align: Option<&Field>, layout: &Layout, out_w: usize, cancel: &AtomicBool, progress: &(dyn Fn(f32) + Sync)) -> Option<Vec<u8>> {
        match &self.pixels {
            Pixels::Rgb16(v) => stitch(&Source { rgb: v, w: self.w, h: self.h }, 257.0, geo, align, layout, out_w, cancel, progress),
            Pixels::Rgb8(v) => stitch(&Source { rgb: v, w: self.w, h: self.h }, 1.0, geo, align, layout, out_w, cancel, progress),
        }
    }
}

/// World direction of output position (x, y) in a `out_w` × `out_w/2` panorama (x5 convention:
/// the left edge looks along +z, y grows downwards).
#[inline]
pub fn pixel_ray(x: f32, y: f32, out_w: usize) -> [f32; 3] {
    let step = 2.0 * std::f32::consts::PI / out_w as f32;
    let v = (y - out_w as f32 / 4.0) * step;
    let u = x * step;
    let (sv, cv) = v.sin_cos();
    let (su, cu) = u.sin_cos();
    [su * cv, sv, cu * cv]
}

/// Lens weights and sensor points for one direction. A lens whose point falls outside its own
/// half of the sensor is dropped and the other lens takes over; weights always sum to 1 unless
/// neither lens sees the direction (then both are 0).
#[inline]
pub fn sample_lenses(geo: &Geometry, layout: &Layout, ray: [f32; 3]) -> [(f32, [f32; 2]); 2] {
    let (w0, cam) = geo.weight0(ray);
    let inside = |lens: usize, p: [f32; 2]| inside(layout, lens, p);
    let mut out = [(w0, [0.0f32; 2]), (1.0 - w0, [0.0f32; 2])];
    for (lens, o) in out.iter_mut().enumerate() {
        if o.0 > 0.0 {
            o.1 = geo.point(lens, ray, cam);
            if !inside(lens, o.1) {
                o.0 = 0.0;
            }
        }
    }
    let total = out[0].0 + out[1].0;
    if total <= 0.0 {
        // Neither weighted lens sees it: try each lens on its own.
        for lens in 0..2 {
            let p = geo.point(lens, ray, cam);
            if inside(lens, p) {
                out[lens] = (1.0, p);
                out[1 - lens].0 = 0.0;
                return out;
            }
        }
    } else if total < 1.0 {
        for o in out.iter_mut() {
            o.0 /= total;
        }
    }
    out
}

/// Stitch the dual-fisheye `src` into an `out_w` × `out_w/2` panorama. Source values are
/// divided by `unit` to give 0…255 (257 for 16-bit). `align` moves the lens sampling near the
/// seam (weights unchanged); without it every pixel is sampled exactly as before. Returns `None`
/// when canceled.
#[allow(clippy::too_many_arguments)]
pub fn stitch<T: Copy + Into<f32> + Sync>(
    src: &Source<T>,
    unit: f32,
    geo: &Geometry,
    align: Option<&Field>,
    layout: &Layout,
    out_w: usize,
    cancel: &AtomicBool,
    progress: &(dyn Fn(f32) + Sync),
) -> Option<Vec<u8>> {
    let out_h = out_w / 2;
    if src.rgb.len() < src.w * src.h * 3 {
        return None;
    }
    // Sensor → source pixel coordinates (pixel centers), independently per axis.
    let sx = src.w as f32 / layout.sensor.0 as f32;
    let sy = src.h as f32 / layout.sensor.1 as f32;
    let mut out = vec![0u8; out_w * out_h * 3];
    let done = AtomicUsize::new(0);
    out.par_chunks_mut(out_w * 3).enumerate().for_each(|(y, row)| {
        if cancel.load(Ordering::Relaxed) {
            return;
        }
        for x in 0..out_w {
            let ray = pixel_ray(x as f32 + 0.5, y as f32 + 0.5, out_w);
            let mut c = [0.0f32; 3];
            let mut lenses = sample_lenses(geo, layout, ray);
            if let Some(f) = align {
                f.adjust(geo, layout, ray, &mut lenses);
            }
            for (wgt, p) in lenses {
                if wgt <= 0.0 {
                    continue;
                }
                let s = src.bilinear((p[0] + 0.5) * sx - 0.5, (p[1] + 0.5) * sy - 0.5);
                for ch in 0..3 {
                    c[ch] += s[ch] * wgt;
                }
            }
            for ch in 0..3 {
                row[x * 3 + ch] = (c[ch] / unit).round().clamp(0.0, 255.0) as u8;
            }
        }
        let n = done.fetch_add(1, Ordering::Relaxed) + 1;
        if n % 64 == 0 {
            progress(n as f32 / out_h as f32);
        }
    });
    (!cancel.load(Ordering::Relaxed)).then_some(out)
}

// ---- Fast preview ---------------------------------------------------------------------------------

/// Camera → linear sRGB matrix with rows summing to 1 (white stays white after white balance),
/// from the DNG's ColorMatrix1 (XYZ → camera).
fn srgb_from_camera(cm: &[[f64; 3]; 3]) -> Option<[[f32; 3]; 3]> {
    const XYZ_FROM_SRGB: [[f64; 3]; 3] = [[0.4124564, 0.3575761, 0.1804375], [0.2126729, 0.7151522, 0.0721750], [0.0193339, 0.1191920, 0.9503041]];
    let mut cam = mul64(cm, &XYZ_FROM_SRGB);
    for row in cam.iter_mut() {
        let s: f64 = row.iter().sum();
        if s.abs() < 1e-9 {
            return None;
        }
        row.iter_mut().for_each(|v| *v /= s);
    }
    let inv = invert3(&cam)?;
    inv.iter().flatten().all(|v| v.is_finite() && v.abs() < 20.0).then(|| inv.map(|r| r.map(|v| v as f32)))
}

fn invert3(m: &[[f64; 3]; 3]) -> Option<[[f64; 3]; 3]> {
    let det = m[0][0] * (m[1][1] * m[2][2] - m[1][2] * m[2][1]) - m[0][1] * (m[1][0] * m[2][2] - m[1][2] * m[2][0])
        + m[0][2] * (m[1][0] * m[2][1] - m[1][1] * m[2][0]);
    if det.abs() < 1e-12 {
        return None;
    }
    Some([
        [(m[1][1] * m[2][2] - m[1][2] * m[2][1]) / det, (m[0][2] * m[2][1] - m[0][1] * m[2][2]) / det, (m[0][1] * m[1][2] - m[0][2] * m[1][1]) / det],
        [(m[1][2] * m[2][0] - m[1][0] * m[2][2]) / det, (m[0][0] * m[2][2] - m[0][2] * m[2][0]) / det, (m[0][2] * m[1][0] - m[0][0] * m[1][2]) / det],
        [(m[1][0] * m[2][1] - m[1][1] * m[2][0]) / det, (m[0][1] * m[2][0] - m[0][0] * m[2][1]) / det, (m[0][0] * m[1][1] - m[0][1] * m[1][0]) / det],
    ])
}

/// Signal range the preview's tone constants were tuned on (X5: black 4096, white 65472).
const PREVIEW_RANGE: f32 = 61376.0;

/// A quick dual-fisheye RGB image straight from the mosaic (no demosaicing: each output pixel
/// averages `bin` × `bin` color quads) with a conservative daylight color model and tone curve.
/// Only for the preview shown while the full development runs. Covers the whole sensor at
/// 1 / (2·bin) scale.
pub fn preview_source(dng: &Dng, d: &[u8], bin: usize) -> (Vec<u8>, usize, usize) {
    let bin = bin.max(1);
    let (w, h) = (dng.width / (2 * bin), dng.height / (2 * bin));
    // Signal above black per CFA position, scaled to the range the constants below were tuned on.
    let gain = [0, 1, 2, 3].map(|i| PREVIEW_RANGE / (dng.white - dng.black[i]).max(1.0));
    // Camera RGB per output pixel, plus the green level (0…1 of the range) for highlight fade.
    let cam: Vec<[f32; 4]> = (0..h)
        .into_par_iter()
        .flat_map_iter(|y| {
            let gain = &gain;
            (0..w).map(move |x| {
                let mut sum = [0.0f32; 3];
                let mut cnt = [0.0f32; 3];
                for by in 0..bin {
                    for bx in 0..bin {
                        let (qx, qy) = ((x * bin + bx) * 2, (y * bin + by) * 2);
                        for (i, &col) in dng.cfa.iter().enumerate() {
                            let v = dng.sample(d, qx + (i & 1), qy + (i >> 1)) - dng.black[i];
                            sum[col as usize] += v * gain[i];
                            cnt[col as usize] += 1.0;
                        }
                    }
                }
                let g = sum[1] / cnt[1];
                [sum[0] / cnt[0], g, sum[2] / cnt[2], g / PREVIEW_RANGE]
            })
        })
        .collect();
    // The X5 keeps the prototype's tuned daylight matrix; other cameras use their ColorMatrix1.
    let x5_base = [[1.58f32, -0.50, -0.08], [-0.17, 1.48, -0.31], [-0.04, -0.48, 1.52]];
    let (base, blue) = if dng.layout.caps.tuned_preview {
        (x5_base, 0.92)
    } else {
        (dng.color_matrix.as_ref().and_then(srgb_from_camera).unwrap_or(x5_base), 1.0)
    };
    let mut m = [[0.0f32; 3]; 3];
    for i in 0..3 {
        for j in 0..3 {
            m[i][j] = base[i][j] / dng.as_shot[j].max(1e-6) * if i == 2 { blue } else { 1.0 };
        }
    }
    let luma = |c: [f32; 3]| 0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2];
    let mix = |m: &[[f32; 3]; 3], c: &[f32; 4]| [0, 1, 2].map(|i| m[i][0] * c[0] + m[i][1] * c[1] + m[i][2] * c[2]);
    let mut light: Vec<f32> = cam.iter().step_by(7).map(|c| luma(mix(&m, c))).collect();
    let k = (light.len() as f32 * 0.98) as usize;
    let p98 = if light.is_empty() {
        200.0
    } else {
        let i = k.min(light.len() - 1);
        *light.select_nth_unstable_by(i, |a, b| a.total_cmp(b)).1
    };
    let scale = p98.max(200.0);
    for row in m.iter_mut() {
        for v in row.iter_mut() {
            *v /= scale;
        }
    }
    let rgb: Vec<u8> = cam
        .par_iter()
        .flat_map_iter(|c| {
            let b = mix(&m, c);
            let lum = luma(b).max(1e-5);
            let mapped = 1.12 * lum / (0.73 + lum);
            // Fade color near clipping (tuned on the X5 as (62000 − 4096) and 19000 of 61376).
            let fade = ((1.0 - mapped) * 4.0).clamp(0.0, 1.0) * ((0.943_43 - c[3]) / 0.309_57).clamp(0.0, 1.0);
            b.map(|v| {
                let o = mapped + (v - lum) * (mapped / lum * fade);
                let e = 1.055 * o.max(0.0).powf(1.0 / 2.4) - 0.055;
                (e.clamp(0.0, 1.0) * 255.0 + 0.5) as u8
            })
        })
        .collect();
    (rgb, w, h)
}

#[cfg(test)]
mod tests {
    use super::*;

    const X2_CAL: &str = "2_1477.600_1533.510_1518.850_0.618_-0.438_179.695_1482.690_1522.230_4558.670_-0.558_-0.605_0.827_3040_6080_";
    const X5_CAL: &str = "2_2648.275_2696.950_2688.230_0.229_-0.147_89.459_2650.640_8078.360_2699.270_-0.334_-0.208_90.119_10752_5376_";
    const X5_EXT: &str = "2_2657.555_2696.950_2688.230_0.229_-0.147_89.459_0.000000_0.000000_0.000000_1.00000000_-0.18644059_0.26869521_-0.08785752_10752_5376_113_2661.192_8078.360_2699.270_-0.334_-0.208_90.119_-0.000723_0.000129_-0.032198_1.00000000_-0.18833916_0.27112171_-0.08847088_10752_5376_113_132096";

    fn trailer(records: &[&str]) -> Vec<u8> {
        let mut t = vec![0u8; 64];
        for r in records {
            t.extend_from_slice(r.as_bytes());
            t.extend_from_slice(b"1137\0\0");
        }
        t.extend(std::iter::repeat_n(0u8, 200));
        t
    }

    #[test]
    fn rotvec_matches_known_rotation() {
        // 90° about y maps z to x.
        let m = rotvec([0.0, std::f64::consts::FRAC_PI_2, 0.0]);
        let v = [m[0][2], m[1][2], m[2][2]];
        assert!((v[0] - 1.0).abs() < 1e-12 && v[1].abs() < 1e-12 && v[2].abs() < 1e-12, "{v:?}");
    }

    #[test]
    fn identify_accepts_only_validated_layouts() {
        assert_eq!(identify(Format::Dng, "Insta360 ONE X2", 3040, 6080).unwrap().short, "ONE X2");
        assert_eq!(identify(Format::Dng, "Insta360 X5", 11904, 5952).unwrap().out_w, 11904);
        // Trailing NUL padding is trimmed; the INSP layout is separate from the DNG one.
        assert_eq!(identify(Format::Insp, "Insta360 ONE X2\0\0", 6080, 3040).unwrap().key, "one-x2-insp");
        assert!(identify(Format::Dng, "Insta360 ONE X2", 6080, 3040).is_err());
        assert!(identify(Format::Insp, "Insta360 ONE X2", 3040, 6080).is_err());
        assert!(identify(Format::Insp, "Insta360 ONE X2", 3040, 3040).unwrap_err().contains("INSP"));
        assert_eq!(identify(Format::Insp, "Insta360 X5", 11904, 5952).unwrap().key, "x5-insp-72mp");
        assert!(identify(Format::Insp, "Insta360 X5", 5888, 2944).unwrap_err().contains("Insta360 X5 11904 × 5952"));
        for (m, w, h) in [("Insta360 ONE X2", 3040, 3040), ("Insta360 X5", 5888, 2944), ("Insta360 X4", 11904, 5952), ("", 3040, 6080), ("Insta360 X5", 5952, 11904)] {
            let e = identify(Format::Dng, m, w, h).unwrap_err();
            assert!(e.contains(&format!("{w} × {h}")), "{e}");
            assert!(e.contains("Insta360 ONE X2 3040 × 6080") && e.contains("Insta360 X5 11904 × 5952"), "{e}");
        }
    }

    #[test]
    fn compact_records_are_parsed_and_validated() {
        let c = compact_record(&trailer(&[X2_CAL]), &ONE_X2).unwrap();
        assert_eq!(c.lens[1][2], 4558.670);
        let c = compact_record(&trailer(&[X5_EXT, X5_CAL]), &X5).unwrap();
        assert_eq!(c.lens[0][5], 89.459);
        // Extended records alone, and the other camera's record, never match.
        assert!(compact_record(&trailer(&[X5_EXT]), &X5).is_none());
        assert!(compact_record(&trailer(&[X2_CAL]), &X5).is_none());
        assert!(compact_record(&trailer(&[X5_CAL]), &ONE_X2).is_none());
        // Corrupt values: wrong field count, non-numbers, swapped lens halves, implausible radius
        // or roll, overflowing numbers.
        let bad = [
            X2_CAL.replacen("_0.618", "", 1),
            X2_CAL.replacen("1477.600", "1477.6.0", 1),
            X2_CAL.replacen("1518.850", "4558.670", 1),
            X2_CAL.replacen("1477.600", "577.600", 1),
            X2_CAL.replacen("179.695", "90.000", 1),
            X5_CAL.replacen("2696.950", "8078.360", 1),
            X2_CAL.replacen("1477.600", &"9".repeat(400), 1),
        ];
        for b in &bad {
            let layout = if b.contains("3040_6080") { &ONE_X2 } else { &X5 };
            assert!(compact_record(&trailer(&[b]), layout).is_none(), "{b}");
        }
        // A record that starts mid-field is ignored.
        assert!(compact_record(&trailer(&[&format!("7{X2_CAL}")]), &ONE_X2).is_none());
    }

    /// A photo's full calibration record (version 6).
    const X5_FULL: &str = "2_2.000000_4270.270_4269.100_2692.770_2686.100_0.182_-0.011_89.456_0.000000_0.000000_0.000000_0.23884273_1.37832451_-0.06043522_-4.79320621_0.00000000_-0.00219992_0.00161990_-0.00726516_-0.00614590_0.00313217_0.00090233_0.02304720_0.01231835_10752_5376_113_2.000000_4270.270_4269.780_8080.340_2699.420_-0.383_-0.348_90.120_-0.000003_0.000116_-0.031922_0.25127849_1.26835167_0.48601875_-5.66210175_0.00000000_-0.00015215_0.00016407_0.01008279_-0.00049308_-0.00562246_0.00030338_-0.01047617_0.00112505_10752_5376_113_394240\0";

    #[test]
    fn full_record_is_checked() {
        let p = factory_record(&trailer(&[X5_FULL]), &X5_OPTICS).unwrap();
        assert_eq!((p[0].focal[0], p[0].center[0], p[1].center[1], p[1].d[12]), (4270.270, 2692.770, 2699.420, 0.00112505));
        // Another version, a cut record, a center in the wrong half, or no start of a field.
        for bad in [
            X5_FULL.replace("394240", "132096"),
            X5_FULL.replace("_394240", ""),
            X5_FULL.replace("2692.770", "8080.340"),
            format!("7{X5_FULL}"),
        ] {
            assert!(factory_record(&trailer(&[&bad]), &X5_OPTICS).is_none(), "{bad}");
        }
        // The last valid copy counts.
        let newer = X5_FULL.replace("4270.270", "4271.000");
        assert_eq!(factory_record(&trailer(&[X5_FULL, &newer]), &X5_OPTICS).unwrap()[0].focal[0], 4271.0);
    }

    /// Points computed with the study's own implementation, which matched the camera's pictures.
    #[test]
    fn factory_projection_matches_the_study() {
        let geo = Geometry::for_capture(&X5, &trailer(&[X5_FULL]), StitchChoice::Camera).unwrap();
        let expected: [([f32; 3], usize, [f32; 2]); 6] = [
            ([0.0, 0.0, 1.0], 0, [2980.497, 2969.580]),
            ([0.6, 0.0, 0.8], 0, [3907.500, 2979.522]),
            ([0.0, 1.0, 0.0], 0, [2963.160, 5377.619]),
            ([1.0, 0.0, 0.0], 1, [6526.318, 2993.143]),
            ([0.0, -0.6, -0.8], 1, [8933.748, 2069.503]),
            ([-0.48, 0.64, -0.6], 1, [9754.972, 4081.774]),
        ];
        for (ray, lens, p) in expected {
            let q = geo.lens_point(&X5, lens, ray).unwrap();
            assert!((q[0] - p[0]).hypot(q[1] - p[1]) < 0.05, "{ray:?} lens {lens}: {q:?} instead of {p:?}");
        }
        // The other side of the sphere is not in a lens's picture.
        assert!(geo.lens_point(&X5, 0, [0.0, 0.0, -1.0]).is_none());
    }

    #[test]
    fn geometry_choice_and_fallbacks() {
        let all = trailer(&[X5_CAL, X5_EXT, X5_FULL]);
        assert_eq!(Geometry::for_capture(&X5, &all, StitchChoice::Camera).unwrap().id(), "x5-factory-1");
        assert_eq!(Geometry::for_capture(&X5, &all, StitchChoice::Classic).unwrap().id(), "x5-72mp-1");
        // Files without the full record use the classic geometry; the shared one is the last resort.
        assert_eq!(Geometry::for_capture(&X5, &trailer(&[X5_CAL, X5_EXT]), StitchChoice::Camera).unwrap().id(), "x5-72mp-1");
        assert_eq!(Geometry::for_capture(&X5, &trailer(&[X5_CAL]), StitchChoice::Classic).unwrap().id(), "dual-x5-1");
        let x2 = Geometry::for_capture(&ONE_X2, &trailer(&[X2_CAL]), StitchChoice::Classic).unwrap();
        assert_eq!(x2.id(), "dual-x2-1");
        assert!(!x2.leveled());
        assert!(Geometry::for_capture(&ONE_X2, &trailer(&[]), StitchChoice::Camera).unwrap_err().contains("ONE X2"));
        assert!(Geometry::for_capture(&X5, &trailer(&["garbage_2_1_2"]), StitchChoice::Classic).is_err());
        assert_eq!(StitchChoice::parse("Camera"), Some(StitchChoice::Camera));
        assert_eq!(StitchChoice::parse("shared"), None);
        assert_eq!(StitchChoice::parse("x5-72mp-1"), Some(StitchChoice::Classic));
    }

    /// The end of a ONE X2 INSP: compact and full record (version 3).
    const X2_FULL: &str = "2_1.728590_2316.730_2316.670_1528.930_1521.120_0.725_-0.349_179.662_0.000000_0.000000_0.000000_0.23022136_-0.16809623_-0.92443156_-0.00077146_0.00127858_6080_3040_41_1.728590_2323.590_2323.100_4565.130_1513.470_-0.731_-0.746_0.846_0.000252_-0.001756_-0.021508_0.24746321_-0.26876006_-0.76507002_0.00172660_-0.00051559_6080_3040_41_199680\0";

    #[test]
    fn one_x2_formats_share_the_camera_calibration() {
        let insp = Geometry::for_capture(&ONE_X2_INSP, &trailer(&[X2_INSP_CAL, X2_FULL]), StitchChoice::Camera).unwrap();
        let dng = Geometry::for_capture(&ONE_X2, &trailer(&[X2_CAL]), StitchChoice::Camera).unwrap();
        assert_eq!((insp.id(), dng.id()), ("x2-factory-1", "x2-factory-1"));
        for i in 0..400 {
            let (a, z) = (i as f32 * 0.7, i as f32 / 200.0 - 1.0);
            let r = (1.0 - z * z).max(0.0).sqrt();
            let ray = [r * a.cos(), r * a.sin(), z];
            for lens in 0..2 {
                let (p, q) = (dng.lens_point(&ONE_X2, lens, ray), insp.lens_point(&ONE_X2_INSP, lens, ray));
                let Some((p, q)) = p.zip(q) else { continue };
                let q = if lens == 1 { [q[0] - 3040.0, q[1] + 3040.0] } else { q };
                assert!((p[0] - q[0]).abs() < 0.01 && (p[1] - q[1]).abs() < 0.01, "{ray:?} {p:?} {q:?}");
            }
        }
        // Another camera's compact record moves the picture along.
        let other = X2_CAL.replace("1533.510", "1536.510");
        let moved = Geometry::for_capture(&ONE_X2, &trailer(&[&other]), StitchChoice::Camera).unwrap();
        let x = |g: &Geometry| g.lens_point(&ONE_X2, 0, [0.0, 0.0, 1.0]).unwrap()[0];
        assert!((x(&moved) - x(&dng) - 3.0).abs() < 0.01);
        // Values of the study's own implementation (research/x2-factory-test/model.py).
        let want = [[[1524.0, 1510.0], [4554.0, 1524.0]], [[1528.0, 954.0], [4547.0, 966.0]], [[2080.0, 1515.0], [3996.0, 1531.0]]];
        for (ray, want) in [[0.0, 0.0, 1.0f32], [0.6, 0.0, 0.8], [0.0, 0.6, 0.8]].into_iter().zip(want) {
            for lens in 0..2 {
                let p = insp.lens_point(&ONE_X2_INSP, lens, [ray[0], ray[1], if lens == 0 { ray[2] } else { -ray[2] }]).unwrap();
                assert!((p[0] - want[lens][0]).abs() < 0.6 && (p[1] - want[lens][1]).abs() < 0.6, "{p:?}");
            }
        }
        // The earlier method stays available.
        assert_eq!(Geometry::for_capture(&ONE_X2, &trailer(&[X2_CAL]), StitchChoice::Classic).unwrap().id(), "dual-x2-1");
    }

    /// Reference rays (camera space) and lens coordinates from dual-study/fixtures.json, made
    /// with dual_render.py's `project` and the pooled profiles.
    #[test]
    fn shared_projection_matches_study_fixtures() {
        let rays = [[1.0, 0.0, 0.0], [-1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, -1.0, 0.0], [0.6, 0.0, 0.8], [0.6, 0.0, -0.8]];
        let x2: [[[f64; 2]; 2]; 6] = [
            [[1540.8094482421875, 147.62606811523438], [1501.2698974609375, 3182.86279296875]],
            [[1526.222412109375, 2887.842529296875], [1537.51416015625, 5932.31298828125]],
            [[2906.849609375, 1526.16064453125], [144.16323852539062, 4566.67919921875]],
            [[166.63320922851562, 1511.57373046875], [2893.545166015625, 4530.48779296875]],
            [[1536.498291015625, 957.4871826171875], [1488.906494140625, 2371.3369140625]],
            [[1545.114990234375, -661.196044921875], [1513.649169921875, 3995.430908203125]],
        ];
        let x5: [[[f64; 2]; 2]; 6] = [
            [[5391.51708984375, 2998.9697265625], [6536.03759765625, 2992.088134765625]],
            [[581.3304443359375, 2953.54931640625], [11350.7265625, 2983.624755859375]],
            [[2963.1298828125, 5388.65478515625], [8946.6611328125, 5403.13818359375]],
            [[3008.550048828125, 578.4683227539062], [8938.2060546875, 588.4495849609375]],
            [[3971.22802734375, 2985.55859375], [5114.8984375, 2994.218994140625]],
            [[6811.326171875, 3012.376220703125], [7957.65673828125, 2989.956298828125]],
        ];
        for (layout, cal, exp) in [(&ONE_X2, X2_CAL, x2), (&X5, X5_CAL, x5)] {
            let c = compact_record(&trailer(&[cal]), layout).unwrap();
            let s = Shared::new(layout, &c, None).unwrap();
            let geo = Geometry::Shared(s.clone());
            for (ray, e) in rays.iter().zip(&exp) {
                let w0 = s.weight0([ray[0] as f32, ray[1] as f32, ray[2] as f32]);
                // In the blend band both lenses count; elsewhere only the contributing one.
                let lenses: Vec<usize> = (0..2).filter(|&i| if i == 0 { w0 > 0.0 } else { w0 < 1.0 }).collect();
                assert_eq!(lenses.len(), if ray[2] == 0.0 { 2 } else { 1 }, "{ray:?}");
                for &i in &lenses {
                    let p = s.project(i, *ray);
                    let d = ((p[0] - e[i][0]).powi(2) + (p[1] - e[i][1]).powi(2)).sqrt();
                    assert!(d < 0.1, "{} lens {i} ray {ray:?}: {p:?} vs {:?}", layout.short, e[i]);
                }
                // The common sampler (f32 path, bounds checks) agrees with the f64 projection.
                let r32 = [ray[0] as f32, ray[1] as f32, ray[2] as f32];
                for (i, (wgt, p)) in sample_lenses(&geo, layout, r32).into_iter().enumerate() {
                    if wgt > 0.0 {
                        assert!(lenses.contains(&i), "{} ray {ray:?}: lens {i} used", layout.short);
                        let d = ((p[0] as f64 - e[i][0]).powi(2) + (p[1] as f64 - e[i][1]).powi(2)).sqrt();
                        assert!(d < 0.1, "{} sampler lens {i} ray {ray:?}: {p:?}", layout.short);
                    }
                }
            }
        }
    }

    #[test]
    fn extended_calibration_string_is_parsed() {
        let mut s = b"xx".to_vec();
        s.extend_from_slice(X5_EXT.as_bytes());
        s.extend_from_slice(b"yy");
        assert_eq!(calibration(&s).unwrap(), [[2696.950, 2688.230], [8078.360, 2699.270]]);
        // Centers outside their own lens half are rejected.
        assert!(calibration(X5_EXT.replacen("2696.950", "8078.360", 1).as_bytes()).is_none());
    }

    #[test]
    fn inverse_lens_model_round_trips() {
        let k = [2.11f32, -0.45, 0.29];
        let inv = Inverse::new(k);
        for r in [0.0f32, 0.1, 0.5, 0.9, 0.999] {
            let t = r * (k[0] + r * r * (k[1] + r * r * k[2]));
            assert!((inv.radius(t) - r).abs() < 1e-3, "{r} → {}", inv.radius(t));
        }
        assert_eq!(inv.radius(10.0), 1.0);
    }

    #[test]
    fn level_gravity_straight_down_is_identity() {
        // One record of 20-byte samples with gravity along camera axis 1 (→ "down" = +y).
        let mut rec = Vec::new();
        for _ in 0..5 {
            // down = (g2, −g0, g1) / |g|: gravity −1000 on camera axis 0 means straight down.
            let mut s = [32768u16; 10];
            s[4] = 32768 - 1000;
            for v in s {
                rec.extend_from_slice(&v.to_le_bytes());
            }
        }
        let mut t = rec.clone();
        t.push(0);
        t.push(3);
        t.extend_from_slice(&(rec.len() as u32).to_le_bytes());
        t.extend(std::iter::repeat_n(0u8, 72));
        let l = gravity_level(&t).unwrap();
        for i in 0..3 {
            for j in 0..3 {
                let e = if i == j { 1.0 } else { 0.0 };
                assert!((l[i][j] - e).abs() < 1e-9, "{l:?}");
            }
        }
    }

    /// Trailing records as the camera writes them: data, version, kind, length; then 72 bytes.
    fn motion_file(capture: Option<u64>, samples: impl Iterator<Item = (u64, [i32; 3])>) -> Vec<u8> {
        let mut motion = Vec::new();
        for (t, g) in samples {
            motion.extend_from_slice(&t.to_le_bytes());
            for v in g.into_iter().chain([0; 3]) {
                motion.extend_from_slice(&((v + 32768) as u16).to_le_bytes());
            }
        }
        // Metadata: a text field, a 64-bit field and the capture time (field 24, a varint).
        let mut meta = vec![0x0A, 3, b'a', b'b', b'c', 0xC9, 0x01];
        meta.extend_from_slice(&1.5f64.to_le_bytes());
        if let Some(mut t) = capture {
            meta.extend_from_slice(&[0xC0, 0x01]);
            while t > 127 {
                meta.push(t as u8 | 128);
                t >>= 7;
            }
            meta.push(t as u8);
        }
        let mut f = Vec::new();
        for (kind, data) in [(3u8, motion), (1, meta)] {
            f.extend_from_slice(&data);
            f.extend_from_slice(&[0, kind]);
            f.extend_from_slice(&(data.len() as u32).to_le_bytes());
        }
        f.extend(std::iter::repeat_n(0u8, 72));
        f
    }

    #[test]
    fn leveling_uses_the_moment_of_the_capture() {
        // Ten seconds of motion; the camera is upright only around the capture at 0.9 s.
        let long = |capture| {
            motion_file(capture, (0..10_000u64).map(|i| (9_000_000 + i * 1000, if (800..1000).contains(&i) { [-1000, 0, 0] } else { [0, -1000, 0] })))
        };
        let upright = gravity_level(&long(Some(9_900_000))).unwrap();
        assert!((upright[0][0] - 1.0).abs() < 1e-9 && (upright[1][1] - 1.0).abs() < 1e-9, "{upright:?}");
        // Without a usable time, a long record says nothing about the capture.
        assert!(gravity_level(&long(None)).is_none());
        assert!(gravity_level(&long(Some(1))).is_none());
        // The usual record of 0.1 s around the capture works either way.
        let short = |capture| motion_file(capture, (0..100u64).map(|i| (512_814_250 + i * 1000, [-836, -567, 165])));
        let a = gravity_level(&short(Some(512_864_250))).unwrap();
        assert_eq!(Some(a), gravity_level(&short(None)));
        assert!((a[1][1] - 836.0 / 1023.5).abs() < 1e-3, "{a:?}");
        // The window for a DNG reaches past the longest record seen (10 s, 200 kB).
        assert!(TRAILER > 2 * long(None).len());
    }

    #[test]
    fn classic_stitch_blends_two_uniform_lenses() {
        // Two solid half-frames (left lens red, right lens blue) at 1/8 scale.
        let (w, h) = (X5.sensor.0 / 8, X5.sensor.1 / 8);
        let mut rgb = vec![0u8; w * h * 3];
        for y in 0..h {
            for x in 0..w {
                let i = (y * w + x) * 3;
                if x < w / 2 { rgb[i] = 200 } else { rgb[i + 2] = 200 }
            }
        }
        let geo = Geometry::Classic(Classic::new(
            [[2976.0, 2976.0], [8928.0, 2976.0]],
            [to32(&IDENTITY), to32(&[[-1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, -1.0]])],
            [[2.11, -0.45, 0.29], [2.11, -0.45, 0.29]],
            true,
        ));
        let out = stitch(&Source { rgb: &rgb, w, h }, 1.0, &geo, None, &X5, 512, &AtomicBool::new(false), &|_| {}).unwrap();
        let px = |x: usize, y: usize| [out[(y * 512 + x) * 3], out[(y * 512 + x) * 3 + 2]];
        // As in x5.py, the left edge (longitude 0) looks along lens 0 and the center along lens 1.
        assert_eq!(px(0, 128), [200, 0]);
        assert_eq!(px(256, 128), [0, 200]);
        // Near 90° (the seam) both contribute.
        let s = px(384, 128);
        assert!((s[0] as i32 + s[1] as i32 - 200).abs() <= 2 && (60..=140).contains(&s[0]), "{s:?}");
    }

    /// ONE X2 (lenses top / bottom): orientation, output size and preview/full scale parity.
    #[test]
    fn shared_stitch_x2_orientation_and_scale_parity() {
        let geo = Geometry::for_capture(&ONE_X2, &trailer(&[X2_CAL]), StitchChoice::Classic).unwrap();
        let render = |scale: usize| {
            let (w, h) = (ONE_X2.sensor.0 / scale, ONE_X2.sensor.1 / scale);
            let mut rgb = vec![0u8; w * h * 3];
            for y in 0..h {
                for x in 0..w {
                    // Top lens red, bottom lens blue, plus a horizontal ramp in green.
                    let i = (y * w + x) * 3;
                    if y < h / 2 { rgb[i] = 200 } else { rgb[i + 2] = 200 }
                    rgb[i + 1] = (x * 255 / w) as u8;
                }
            }
            stitch(&Source { rgb: &rgb, w, h }, 1.0, &geo, None, &ONE_X2, 512, &AtomicBool::new(false), &|_| {}).unwrap()
        };
        let (a, b) = (render(4), render(8));
        assert_eq!(a.len(), 512 * 256 * 3);
        let px = |o: &Vec<u8>, x: usize, y: usize| [o[(y * 512 + x) * 3], o[(y * 512 + x) * 3 + 2]];
        assert_eq!(px(&a, 0, 128), [200, 0], "left edge looks along the top lens");
        assert_eq!(px(&a, 256, 128), [0, 200], "center looks along the bottom lens");
        let diff = a.iter().zip(&b).map(|(p, q)| (*p as i32 - *q as i32).abs()).sum::<i32>() as f64 / a.len() as f64;
        assert!(diff < 2.0, "quarter and eighth scale sources disagree by {diff:.2} on average");
    }

    #[test]
    fn output_sizes_follow_the_layout() {
        for l in LAYOUTS {
            assert_eq!(l.out_w % 2, 0);
            assert_eq!(l.out_w, l.sensor.0.max(l.sensor.1));
        }
        assert_eq!(ONE_X2.preview_bin(), 1);
        assert_eq!(X5.preview_bin(), 2);
    }

    /// Synthetic DNG: header, raw strip, then the main directory and its values (ONE X2 order).
    fn fake_dng(model: &str, w: u32, h: u32, cfa: [u8; 4], black: [u32; 4], white: u32, raw: Option<u16>) -> Vec<u8> {
        fake_dng_with(model, w, h, cfa, black, white, raw, Vec::new())
    }

    type Entry = (u16, u16, u32, Vec<u8>);

    #[allow(clippy::too_many_arguments)]
    fn fake_dng_with(model: &str, w: u32, h: u32, cfa: [u8; 4], black: [u32; 4], white: u32, raw: Option<u16>, more: Vec<Entry>) -> Vec<u8> {
        let mut d = b"II*\0\0\0\0\0".to_vec();
        let raw_at = d.len() as u32;
        if let Some(v) = raw {
            let px = v.to_le_bytes();
            d.extend(std::iter::repeat_n(px, (w * h) as usize).flatten());
        }
        let rational = |v: &[u32]| -> Vec<u8> { v.iter().flat_map(|b| [b.to_le_bytes(), 1u32.to_le_bytes()].concat()).collect() };
        let mut entries: Vec<(u16, u16, u32, Vec<u8>)> = vec![
            (256, 4, 1, w.to_le_bytes().to_vec()),
            (257, 4, 1, h.to_le_bytes().to_vec()),
            (258, 3, 1, 16u16.to_le_bytes().to_vec()),
            (259, 3, 1, 1u16.to_le_bytes().to_vec()),
            (262, 3, 1, 32803u16.to_le_bytes().to_vec()),
            (272, 2, model.len() as u32 + 1, [model.as_bytes(), &[0]].concat()),
            (273, 4, 1, raw_at.to_le_bytes().to_vec()),
            (274, 3, 1, 1u16.to_le_bytes().to_vec()),
            (277, 3, 1, 1u16.to_le_bytes().to_vec()),
            (279, 4, 1, (w * h * 2).to_le_bytes().to_vec()),
            (306, 2, 20, b"2025:05:03 11:15:14\0".to_vec()),
            (33421, 3, 2, [2u16.to_le_bytes(), 2u16.to_le_bytes()].concat()),
            (33422, 1, 4, cfa.to_vec()),
            (50706, 1, 4, vec![1, 3, 0, 0]),
            (50713, 3, 2, [2u16.to_le_bytes(), 2u16.to_le_bytes()].concat()),
            (50714, 5, 4, rational(&black)),
            (50717, 4, 1, white.to_le_bytes().to_vec()),
            (50728, 5, 3, rational(&[1, 1, 1])),
        ];
        entries.extend(more);
        let ifd = d.len() as u32;
        d[4..8].copy_from_slice(&ifd.to_le_bytes());
        let extra_at = ifd + 2 + entries.len() as u32 * 12 + 4;
        let mut extra: Vec<u8> = Vec::new();
        d.extend_from_slice(&(entries.len() as u16).to_le_bytes());
        for (tag, typ, count, val) in entries.iter_mut() {
            d.extend_from_slice(&tag.to_le_bytes());
            d.extend_from_slice(&typ.to_le_bytes());
            d.extend_from_slice(&count.to_le_bytes());
            if val.len() <= 4 {
                val.resize(4, 0);
                d.extend_from_slice(val);
            } else {
                d.extend_from_slice(&(extra_at + extra.len() as u32).to_le_bytes());
                extra.extend_from_slice(val);
            }
        }
        d.extend_from_slice(&0u32.to_le_bytes());
        d.extend_from_slice(&extra);
        d
    }

    #[test]
    fn dng_header_reads_layout_levels_and_rejects_bad_files() {
        let d = fake_dng("Insta360 ONE X2", 3040, 6080, [1, 0, 2, 1], [1026, 1025, 1025, 1026], 16383, Some(2000));
        let dng = Dng::parse(&d).unwrap();
        assert_eq!(dng.layout.short, "ONE X2");
        assert_eq!(dng.black, [1026.0, 1025.0, 1025.0, 1026.0]);
        assert_eq!(dng.white, 16383.0);
        assert_eq!(dng.info.taken.as_deref(), Some("2025-05-03T11:15:14"));
        // Truncated pixel data, unvalidated layouts and a different model.
        assert!(Dng::parse(&fake_dng("Insta360 ONE X2", 3040, 6080, [1, 0, 2, 1], [1026; 4], 16383, None)).err().unwrap().contains("truncated"));
        assert!(Dng::parse(&fake_dng("Insta360 ONE X2", 3040, 3040, [1, 0, 2, 1], [1026; 4], 16383, None)).err().unwrap().contains("3040 × 3040"));
        assert!(Dng::parse(&fake_dng("Insta360 X5", 5888, 2944, [1, 2, 0, 1], [4096; 4], 65472, None)).err().unwrap().contains("5888 × 2944"));
        assert!(Dng::parse(&fake_dng("Other Cam", 3040, 6080, [1, 0, 2, 1], [0; 4], 16383, None)).err().unwrap().contains("Other Cam"));
        // Black above white, and a pattern without red.
        assert!(Dng::parse(&fake_dng("Insta360 ONE X2", 3040, 6080, [1, 0, 2, 1], [16380; 4], 16383, Some(0))).is_err());
        assert!(Dng::parse(&fake_dng("Insta360 ONE X2", 3040, 6080, [1, 1, 2, 1], [1026; 4], 16383, Some(0))).is_err());
        // Damaged headers never panic.
        for n in [0usize, 7, 16, 100, 4000] {
            let mut g = d[..n.min(d.len())].to_vec();
            g.extend(std::iter::repeat_n(0xFFu8, 64));
            assert!(Dng::parse(&g).is_err());
        }
    }

    #[test]
    fn quick_check_reads_header_from_file() {
        let dir = std::env::temp_dir().join(format!("pano360-x2-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        // The name says X5; only the header counts.
        let p = dir.join("IMG_X5_renamed.dng");
        let mut d = fake_dng("Insta360 ONE X2", 3040, 6080, [1, 0, 2, 1], [1026; 4], 16383, Some(0));
        d.extend_from_slice(&trailer(&[X2_CAL]));
        std::fs::write(&p, &d).unwrap();
        let ok = quick_check(&p).map(|l| l.short);
        // Without calibration the check fails before any engine is offered.
        let mut no_cal = fake_dng("Insta360 ONE X2", 3040, 6080, [1, 0, 2, 1], [1026; 4], 16383, Some(0));
        no_cal.extend(std::iter::repeat_n(0u8, 1000));
        std::fs::write(&p, &no_cal).unwrap();
        let missing = quick_check(&p);
        std::fs::write(&p, fake_dng("Insta360 ONE X2", 3040, 3040, [1, 0, 2, 1], [1026; 4], 16383, None)).unwrap();
        let square = quick_check(&p);
        std::fs::write(&p, b"II*\0\xff\xff\xff\x00").unwrap();
        let garbage = quick_check(&p);
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(ok, Ok("ONE X2"));
        assert!(missing.unwrap_err().contains("calibration"));
        assert!(square.unwrap_err().contains("3040 × 3040"));
        assert!(garbage.is_err());
    }

    /// ColorMatrix1, CalibrationIlluminant1 and the hue/saturation map as in the X5 files.
    fn x5_profile_tags(dims: [u32; 3], data: &[f32], illuminant: Option<u16>, matrix: &[i32]) -> Vec<Entry> {
        let srational: Vec<u8> = matrix.iter().flat_map(|v| [v.to_le_bytes(), 10000i32.to_le_bytes()].concat()).collect();
        let mut v: Vec<Entry> = vec![
            (50721, 10, matrix.len() as u32, srational),
            (50937, 4, 3, dims.iter().flat_map(|d| d.to_le_bytes()).collect()),
            (50938, 11, data.len() as u32, data.iter().flat_map(|f| f.to_le_bytes()).collect()),
        ];
        if let Some(i) = illuminant {
            v.push((50778, 3, 1, i.to_le_bytes().to_vec()));
        }
        v
    }

    #[test]
    fn embedded_profile_needs_valid_tags() {
        const M: [i32; 9] = [7034, -804, -1014, -4420, 12564, 2058, -851, 1994, 5758];
        let good = [1.0f32, 0.93, 1.0, 1.0, 0.93, 1.0];
        let check = |tags: Vec<Entry>, full_parse: bool| -> (Result<(), String>, Result<(), String>) {
            let tags_again = tags.clone();
            let mut d = fake_dng_with("Insta360 X5", 11904, 5952, [1, 2, 0, 1], [4096; 4], 65472, None, tags);
            // The full parser needs the pixel data (a zero strip of the right size, 140 MB): only
            // for some cases.
            let parsed = if full_parse {
                let mut f = d.clone();
                f.resize(f.len() + 11904 * 5952 * 2, 0);
                Dng::parse(&f).map(|g| g.embedded).unwrap_or_else(|e| Err(format!("parse: {e}")))
            } else {
                Err("not parsed: skipped".into())
            };
            // The quick check reads only the header and the trailer, but the file must be as long
            // as the pixel data says.
            let len = d.len() as u64 + 11904 * 5952 * 2;
            d.clear();
            let dir = std::env::temp_dir().join(format!("pano360-emb-{}-{:?}", std::process::id(), std::thread::current().id()));
            std::fs::create_dir_all(&dir).unwrap();
            let p = dir.join("t.dng");
            {
                use std::io::{Seek, SeekFrom, Write};
                let head = fake_dng_with("Insta360 X5", 11904, 5952, [1, 2, 0, 1], [4096; 4], 65472, None, tags_again.clone());
                let mut f = std::fs::File::create(&p).unwrap();
                f.write_all(&head).unwrap();
                f.set_len(len).unwrap();
                f.seek(SeekFrom::End(0)).unwrap();
                f.write_all(&trailer(&[X5_CAL])).unwrap();
            }
            let quick = inspect(&p).map(|i| i.embedded).unwrap_or_else(|e| Err(format!("inspect: {e}")));
            let _ = std::fs::remove_dir_all(&dir);
            (parsed, quick)
        };
        // As in the X5 files: usable, and both readers agree.
        let (a, b) = check(x5_profile_tags([1, 2, 1], &good, Some(21), &M), true);
        assert_eq!(a, Ok(()));
        assert_eq!(b, Ok(()));
        // No map at all (like the ONE X2 files), missing illuminant, wrong length, odd dimensions,
        // values out of range or not finite, and an unusable matrix.
        let cases: Vec<(&str, Vec<Entry>)> = vec![
            ("no embedded hue/saturation map", vec![(50721, 10, 9, M.iter().flat_map(|v| [v.to_le_bytes(), 10000i32.to_le_bytes()].concat()).collect()), (50778, 3, 1, 21u16.to_le_bytes().to_vec())]),
            ("illuminant", x5_profile_tags([1, 2, 1], &good, None, &M)),
            ("wrong length", x5_profile_tags([1, 2, 1], &good[..3], Some(21), &M)),
            ("dimensions", x5_profile_tags([1, 1, 1], &good[..3], Some(21), &M)),
            ("out of range", x5_profile_tags([1, 2, 1], &[1.0, 9.0, 1.0, 1.0, 0.93, 1.0], Some(21), &M)),
            ("out of range", x5_profile_tags([1, 2, 1], &[f32::NAN, 0.93, 1.0, 1.0, 0.93, 1.0], Some(21), &M)),
            ("cannot be used", x5_profile_tags([1, 2, 1], &good, Some(21), &[1, 2, 3, 2, 4, 6, 1, 1, 1])),
            ("color matrix", x5_profile_tags([1, 2, 1], &good, Some(21), &M[..6])),
        ];
        for (i, (want, tags)) in cases.into_iter().enumerate() {
            let (a, b) = check(tags, i == 0);
            let (a, b) = (a.unwrap_err(), b.unwrap_err());
            assert!(b.contains(want) && (i != 0 || a.contains(want)), "{want}: {a} / {b}");
        }
    }

    /// The preview must read each CFA layout correctly: a red scene stays red for GRBG and GBRG.
    #[test]
    fn preview_reads_both_cfa_patterns() {
        for (layout, cfa, black, white) in [(&ONE_X2, [1u8, 0, 2, 1], [1026.0f32, 1025.0, 1025.0, 1026.0], 16383.0f32), (&X5, [1, 2, 0, 1], [4096.0; 4], 65472.0)] {
            let (w, h) = (64usize, 32usize);
            let mut d = Vec::with_capacity(w * h * 2);
            for y in 0..h {
                for x in 0..w {
                    let i = (y & 1) * 2 + (x & 1);
                    let level = match cfa[i] {
                        0 => 0.30,
                        1 => 0.05,
                        _ => 0.02,
                    };
                    let v = black[i] + level * (white - black[i]);
                    d.extend_from_slice(&(v as u16).to_le_bytes());
                }
            }
            let dng = Dng {
                layout,
                width: w,
                height: h,
                raw_offset: 0,
                cfa,
                black,
                white,
                as_shot: [1.0; 3],
                color_matrix: None,
                embedded: Err(String::new()),
                make: String::new(),
                model: String::new(),
                info: PhotoInfo::default(),
            };
            let (rgb, pw, ph) = preview_source(&dng, &d, 1);
            assert_eq!((pw, ph), (32, 16));
            let p = &rgb[(8 * pw + 8) * 3..(8 * pw + 8) * 3 + 3];
            assert!(p[0] > 150 && p[0] as i32 > p[1] as i32 + 60 && p[0] as i32 > p[2] as i32 + 60, "{} {p:?}", layout.short);
        }
    }

    #[test]
    fn color_matrix_keeps_white_neutral() {
        // A plausible XYZ → camera matrix; camera white must map to sRGB white.
        let cm = [[0.9, -0.3, -0.1], [-0.4, 1.2, 0.2], [-0.05, 0.15, 0.6]];
        let m = srgb_from_camera(&cm).unwrap();
        for row in m {
            assert!((row.iter().sum::<f32>() - 1.0).abs() < 1e-4, "{row:?}");
        }
    }

    const X2_INSP_CAL: &str = "2_1477.600_1533.510_1518.850_0.618_-0.438_179.695_1482.690_4562.230_1518.670_-0.558_-0.605_0.827_6080_3040_3113";

    #[test]
    fn layouts_keep_policies_separate_from_arrangement() {
        // Arrangement decides rectangles only; leveling, geometries and capabilities are explicit.
        assert_eq!(ONE_X2.arrangement, Arrangement::Stacked);
        assert_eq!(ONE_X2_INSP.arrangement, Arrangement::SideBySide);
        assert_eq!(ONE_X2_INSP.leveling, Leveling::AsShot);
        assert_eq!(X5.leveling, Leveling::Gravity);
        assert!(!ONE_X2_INSP.geometries.contains(&GeometryKind::Classic));
        assert!(std::ptr::eq(ONE_X2.optics, ONE_X2_INSP.optics));
        let keys: Vec<&str> = LAYOUTS.iter().map(|l| l.key).collect();
        let mut unique = keys.clone();
        unique.dedup();
        assert_eq!(keys, unique);
        // Side-by-side layouts without the X5 optics never get the classic geometry, even with an
        // X5 extended record and gravity samples in the file.
        assert!(Classic::from_trailer(&ONE_X2_INSP, &trailer(&[X5_EXT]), None).is_none());
        let g = Geometry::for_capture(&ONE_X2_INSP, &trailer(&[X5_EXT, X2_INSP_CAL]), StitchChoice::Classic).unwrap();
        assert_eq!(g.id(), "dual-x2-1");
        assert!(!g.leveled());
    }

    /// An X5 photo without real image data: `Insp::parse` does not decode.
    fn fake_x5_insp(records: &[&str], after: usize) -> Vec<u8> {
        let exif = crate::exif::build_exif_for("Arashi Vision", "Insta360 X5", "camera", &PhotoInfo::default());
        let mut f = vec![0xFF, 0xD8, 0xFF, 0xE1];
        f.extend_from_slice(&((exif.len() + 2) as u16).to_be_bytes());
        f.extend_from_slice(&exif);
        let (h, w) = (5952u16.to_be_bytes(), 11904u16.to_be_bytes());
        f.extend_from_slice(&[0xFF, 0xC0, 0, 17, 8, h[0], h[1], w[0], w[1], 3, 1, 0x22, 0, 2, 0x11, 1, 3, 0x11, 1]);
        f.extend_from_slice(&[0xFF, 0xDA, 0, 12, 3, 1, 0, 2, 0x11, 3, 0x11, 0, 63, 0, 1, 2, 3, 0xFF, 0xD9]);
        f.extend_from_slice(&trailer(records));
        f.extend(std::iter::repeat_n(0x55u8, after));
        f
    }

    #[test]
    fn x5_insp_calibration_is_found_before_the_large_preview() {
        // The X5 writes a preview of about 4.9 MB after its calibration records.
        let f = fake_x5_insp(&[X5_CAL, X5_EXT, X5_FULL], 4_915_240);
        let insp = Insp::parse(&f).unwrap();
        assert!(std::ptr::eq(insp.layout, &X5_INSP));
        for (choice, id) in [(StitchChoice::Camera, "x5-factory-1"), (StitchChoice::Classic, "x5-72mp-1")] {
            let photo = Geometry::for_capture(&X5_INSP, insp.records(&f), choice).unwrap();
            let raw = Geometry::for_capture(&X5, &trailer(&[X5_CAL, X5_EXT, X5_FULL]), choice).unwrap();
            assert_eq!((photo.id(), raw.id()), (id, id));
            for ray in [[0.0, 0.0, 1.0], [0.6, 0.0, 0.8], [0.0, 1.0, 0.0], [0.0, -0.6, -0.8]] {
                for lens in 0..2 {
                    // The photo's lens image is the DNG's without 288 pixels on each side, enlarged.
                    let x = lens as f32 * 5952.0;
                    let to_photo = |v: f32| (v - 288.0) * 5952.0 / 5376.0;
                    let want = raw.lens_point(&X5, lens, ray).map(|p| [to_photo(p[0] - x) + x, to_photo(p[1])]).filter(|&p| inside(&X5_INSP, lens, p));
                    let got = photo.lens_point(&X5_INSP, lens, ray);
                    assert_eq!(got.is_some(), want.is_some(), "{id} lens {lens} {ray:?}");
                    if let (Some(g), Some(w)) = (got, want) {
                        assert!((g[0] - w[0]).hypot(g[1] - w[1]) < 0.01, "{id} lens {lens} {ray:?}: {g:?} instead of {w:?}");
                    }
                }
            }
        }
        assert!(Insp::parse(&fake_x5_insp(&[], 1000)).err().unwrap().contains("no lens calibration"));
    }

    #[test]
    fn duplicate_compact_records_must_agree() {
        assert!(compact_record(&trailer(&[X2_INSP_CAL, X2_INSP_CAL]), &ONE_X2_INSP).is_some());
        let other = X2_INSP_CAL.replacen("1477.600", "1478.600", 1);
        assert!(compact_record(&trailer(&[X2_INSP_CAL, &other]), &ONE_X2_INSP).is_none());
        // The stored record of one format never matches the other format's layout.
        assert!(compact_record(&trailer(&[X2_INSP_CAL]), &ONE_X2).is_none());
        assert!(compact_record(&trailer(&[X2_CAL]), &ONE_X2_INSP).is_none());
    }

    /// Smooth synthetic lens image: lens-local coordinates (0…1) → RGB 0…255.
    fn lens_color(lens: usize, u: f32, v: f32) -> [u8; 3] {
        let f = |a: f32| (a.clamp(0.0, 1.0) * 255.0).round() as u8;
        [f(0.5 + 0.45 * (7.0 * u + 3.0 * v).sin()), f(0.5 + 0.45 * (5.0 * v - 2.0 * u + lens as f32).cos()), f(0.2 + 0.6 * u * v + 0.1 * lens as f32)]
    }

    /// The same two lens images packed as the DNG stores them (stacked, RGB16) and as the INSP
    /// stores them (side by side, RGB8), at 1 / `scale`.
    fn x2_pair(scale: usize) -> (Decoded, Decoded) {
        let side = 3040 / scale;
        let mut stacked = vec![0u16; side * 2 * side * 3];
        let mut sbs = vec![0u8; side * 2 * side * 3];
        for lens in 0..2 {
            for y in 0..side {
                for x in 0..side {
                    let c = lens_color(lens, (x as f32 + 0.5) / side as f32, (y as f32 + 0.5) / side as f32);
                    let a = ((lens * side + y) * side + x) * 3;
                    let b = (y * 2 * side + lens * side + x) * 3;
                    for ch in 0..3 {
                        stacked[a + ch] = c[ch] as u16 * 257;
                        sbs[b + ch] = c[ch];
                    }
                }
            }
        }
        (Decoded { pixels: Pixels::Rgb16(stacked), w: side, h: 2 * side }, Decoded { pixels: Pixels::Rgb8(sbs), w: 2 * side, h: side })
    }

    #[test]
    fn seam_in_view_follows_the_blend() {
        use crate::render::{apply, lonlat_to_dir};
        let level = rotvec([0.2, 0.0, -0.1]);
        let c = compact_record(&trailer(&[X5_CAL]), &X5).unwrap();
        for geo in [Geometry::Shared(Shared::new(&X5, &c, Some(level)).unwrap()), Geometry::for_capture(&X5, &trailer(&[X5_EXT]), StitchChoice::Classic).unwrap()] {
            let m = geo.seam_in_view();
            for (x, y) in [(10.5f32, 300.5f32), (500.5, 511.5), (1023.5, 100.5), (1800.5, 900.5)] {
                // The same picture position, as the stitcher and as the viewer see it.
                let ray = pixel_ray(x, y, 2048);
                let dir = lonlat_to_dir((x / 2048.0 * 360.0 - 180.0).to_radians(), (90.0 - y / 1024.0 * 180.0).to_radians());
                let want = (0.5 + geo.blend_slope() * apply(&m, dir)[2]).clamp(0.0, 1.0);
                assert!((geo.weight0(ray).0 - want).abs() < 1e-3, "{} at {x}, {y}", geo.id());
            }
        }
    }

    #[test]
    fn x2_dng_and_insp_storage_render_the_same_panorama() {
        let dng = Geometry::for_capture(&ONE_X2, &trailer(&[X2_CAL]), StitchChoice::Classic).unwrap();
        let insp = Geometry::for_capture(&ONE_X2_INSP, &trailer(&[X2_INSP_CAL, X2_INSP_CAL]), StitchChoice::Classic).unwrap();
        assert_eq!((dng.id(), insp.id()), ("dual-x2-1", "dual-x2-1"));
        // Corresponding rays: lens 0 at the same stored point, lens 1 shifted by (+3040, −3040),
        // in the overlap (both lenses), across 0°/360° and near both poles.
        let mut rays = vec![];
        for x in [0.0f32, 0.5, 1.0, 1519.5, 3039.5, 4559.0, 6079.0, 6079.9] {
            for y in [1.0f32, 700.0, 1519.5, 1520.0, 2300.0, 3039.0] {
                rays.push(pixel_ray(x, y, 6080));
            }
        }
        let mut both = 0;
        for ray in rays {
            let a = sample_lenses(&dng, &ONE_X2, ray);
            let b = sample_lenses(&insp, &ONE_X2_INSP, ray);
            for lens in 0..2 {
                assert!((a[lens].0 - b[lens].0).abs() < 1e-6, "weights {ray:?}");
                let pa = dng.lens_point(&ONE_X2, lens, ray);
                let pb = insp.lens_point(&ONE_X2_INSP, lens, ray);
                assert_eq!(pa.is_some(), pb.is_some(), "{ray:?} lens {lens}");
                if let (Some(pa), Some(pb)) = (pa, pb) {
                    let want = if lens == 0 { pa } else { [pa[0] + 3040.0, pa[1] - 3040.0] };
                    assert!((pb[0] - want[0]).abs() < 1e-3 && (pb[1] - want[1]).abs() < 1e-3, "{ray:?} lens {lens}: {pb:?} vs {want:?}");
                }
            }
            if a[0].0 > 0.0 && a[1].0 > 0.0 {
                both += 1;
            }
        }
        assert!(both > 0, "no ray in the overlap");
        // Whole panoramas from the two storages agree within one level.
        let (s16, s8) = x2_pair(4);
        let none = AtomicBool::new(false);
        let a = s16.stitch(&dng, None, &ONE_X2, 1024, &none, &|_| {}).unwrap();
        let b = s8.stitch(&insp, None, &ONE_X2_INSP, 1024, &none, &|_| {}).unwrap();
        let worst = a.iter().zip(&b).map(|(p, q)| (*p as i32 - *q as i32).abs()).max().unwrap();
        assert!(worst <= 1, "DNG and INSP storage differ by {worst} levels");
    }

    /// A test-only third layout: side by side, no gravity, no classic geometry, its own camera
    /// name, reusing the compact parser, the shared model and the one stitch loop.
    #[test]
    fn a_synthetic_third_layout_needs_no_new_stitch_code() {
        let json: &'static str = Box::leak(ONE_X2_OPTICS.shared.replace("Insta360 ONE X2", "Test Cam").replace("dual-x2-1", "test-sbs-1").into_boxed_str());
        let optics: &'static Optics = Box::leak(Box::new(Optics { key: "test", frame: (3040, 6080), canvas: (3040, 6080), roll: [180.0, 0.0], shared: json, ..ONE_X2_OPTICS }));
        let layout: &'static Layout = Box::leak(Box::new(Layout {
            key: "test-sbs",
            revision: 1,
            format: Format::Dng,
            camera: "Test Cam",
            short: "Test",
            sensor: (6080, 3040),
            arrangement: Arrangement::SideBySide,
            out_w: 6080,
            optics,
            record_canvas: (6080, 3040),
            lens_shift: [[0.0, 0.0], [3040.0, -3040.0]],
            lens_crop: 0.0,
            leveling: Leveling::AsShot,
            geometries: &[GeometryKind::Shared],
            caps: Caps { extended_profiles: false, tuned_preview: false, flow: false },
        }));
        // Lookup in its own registry; never in the production one.
        assert!(std::ptr::eq(identify_in(&[layout], Format::Dng, "Test Cam", 6080, 3040).unwrap(), layout));
        assert!(identify(Format::Dng, "Test Cam", 6080, 3040).is_err());
        let rec = X2_INSP_CAL.to_string();
        assert!(compact_record(&trailer(&[&rec]), layout).is_some());
        assert!(compact_record(&trailer(&[&rec.replacen("179.695", "90.000", 1)]), layout).is_none());
        let geo = Geometry::for_capture(layout, &trailer(&[&rec]), StitchChoice::Classic).unwrap();
        assert_eq!(geo.id(), "test-sbs-1");
        assert!(Geometry::for_capture(layout, &trailer(&[X5_EXT]), StitchChoice::Classic).is_err());
        // Tiny render: the same panorama as the INSP layout of the real camera.
        let (_, s8) = x2_pair(8);
        let insp = Geometry::for_capture(&ONE_X2_INSP, &trailer(&[X2_INSP_CAL]), StitchChoice::Classic).unwrap();
        let none = AtomicBool::new(false);
        let a = s8.stitch(&geo, None, layout, 512, &none, &|_| {}).unwrap();
        let b = s8.stitch(&insp, None, &ONE_X2_INSP, 512, &none, &|_| {}).unwrap();
        assert_eq!(a, b);
    }

    // ---- Seam alignment on decoded sources --------------------------------------------------------

    fn smooth01(v: f32) -> f32 {
        let v = v.clamp(0.0, 1.0);
        v * v * (3.0 - 2.0 * v)
    }

    /// A world-space scene with structure at several scales, the same everywhere on the sphere:
    /// soft waves in longitude and latitude over 3D value noise on the viewing direction with
    /// cells of 0.4° and 1.2° (about 6 and 20 panorama pixels, the grain of a real photo).
    fn scene(ray: [f32; 3]) -> [f32; 3] {
        let (lon, lat) = (ray[0].atan2(ray[2]), ray[1].asin());
        let noise = |k: f32| -> f32 {
            let h = |x: f32, y: f32, z: f32| ((x * 12.9898 + y * 78.233 + z * 37.719).sin() * 43758.5453).fract().abs();
            let (x, y, z) = (ray[0] * k + 100.0, ray[1] * k + 100.0, ray[2] * k + 100.0);
            let (x0, y0, z0) = (x.floor(), y.floor(), z.floor());
            let (fx, fy, fz) = (smooth01(x - x0), smooth01(y - y0), smooth01(z - z0));
            let (c00, c10, c01, c11) = (h(x0, y0, z0), h(x0 + 1.0, y0, z0), h(x0, y0 + 1.0, z0), h(x0 + 1.0, y0 + 1.0, z0));
            let (d00, d10, d01, d11) = (h(x0, y0, z0 + 1.0), h(x0 + 1.0, y0, z0 + 1.0), h(x0, y0 + 1.0, z0 + 1.0), h(x0 + 1.0, y0 + 1.0, z0 + 1.0));
            let l = |a: f32, b: f32, t: f32| a + (b - a) * t;
            l(l(l(c00, c10, fx), l(c01, c11, fx), fy), l(l(d00, d10, fx), l(d01, d11, fx), fy), fz)
        };
        let waves = 0.14 * (9.0 * lon + 1.3 * (4.0 * lat).sin()).sin() + 0.14 * (7.0 * lat + 2.1 * (5.0 * lon).sin()).sin();
        let t = (0.5 + waves + 0.6 * (noise(150.0) - 0.5) + 0.2 * (noise(50.0) - 0.5)).clamp(0.0, 1.0);
        [255.0 * t, 255.0 * (0.55 + 0.4 * t), 255.0 * (1.0 - t)]
    }

    /// World direction that lens `i` of the shared geometry sees at canonical pixel `p` (the
    /// stacked frame `project` returns, lens `i` in the `i`-th square), when the lens image is first
    /// turned by `roll` degrees about the center of its square: the inverse of `project`.
    fn shared_ray(s: &Shared, side: f64, i: usize, p: [f64; 2], roll: f32) -> [f32; 3] {
        use std::f64::consts::PI;
        let [r, cx, cy, off] = s.lens[i];
        let (mx, my) = (side / 2.0, i as f64 * side + side / 2.0);
        let (dx, dy) = (p[0] - mx, p[1] - my);
        let (sn, c) = (-roll as f64).to_radians().sin_cos();
        let (ox, oy) = (mx + c * dx - sn * dy - cx, my + sn * dx + c * dy - cy);
        let rho = (ox * ox + oy * oy).sqrt();
        let ang = oy.atan2(ox);
        // Azimuth: lens 1's angle includes the derivative term, which depends on it.
        let mut u = if i == 0 { ang - off } else { PI + off - ang };
        for _ in 0..4 {
            let d = s.h[1][0] + s.h[1][1] * u.cos() + s.h[1][2] * u.sin();
            u = if i == 0 { ang - off } else { PI + off - ang - d * s.angle_unit };
        }
        let dr = s.h[0][0] + s.h[0][1] * u.cos() + s.h[0][2] * u.sin();
        // rho / r = q · A + B · min(q, 1)³ with q the angle from the axis in quarter turns.
        let (a, b) = (s.radial_base + s.radial_step * s.h[0][0], s.radial_step * (dr - s.h[0][0]));
        let mut q = rho / r / a;
        if (rho / r - b) / a > 1.0 {
            q = (rho / r - b) / a;
        } else {
            for _ in 0..8 {
                q = (rho / r - b * q * q * q) / a;
            }
        }
        let t = if i == 0 { q * PI / 2.0 } else { PI - q * PI / 2.0 };
        let v = [(t.sin() * u.cos()) as f32, (t.sin() * u.sin()) as f32, t.cos() as f32];
        crate::render::apply(&crate::render::transpose(&s.level), v)
    }

    /// Both lenses' stored images of `scene` for `layout` (RGB16 as a DNG stores them, RGB8 as an
    /// INSP): only the band around the seam ring, where the estimator looks. Lens 1's image is
    /// turned by `roll` degrees about its center, which moves it along the seam everywhere.
    /// `flat` gives each lens one uniform color instead.
    fn scene_source(layout: &'static Layout, geo: &Geometry, roll: f32, flat: bool) -> Decoded {
        let Geometry::Shared(s) = geo else { panic!("the test source needs the shared geometry") };
        let side = layout.lens_side() as usize;
        let mut lens: Vec<Vec<[u8; 3]>> = (0..2).map(|_| vec![[0u8; 3]; side * side]).collect();
        for l in 0..2 {
            let (cx, cy) = (s.lens[l][1], s.lens[l][2]);
            let (rx, ry) = (0.0, l as f64 * side as f64);
            let (rw, rh) = (side as f64, side as f64);
            // Radial range of 84°…96° from the axis (the seam is at 90°).
            let mut range = [f64::MAX, 0.0f64];
            for deg in [84.0f64, 96.0] {
                for k in 0..8 {
                    let (u, t) = (k as f64 * std::f64::consts::FRAC_PI_4, if l == 0 { deg } else { 180.0 - deg }.to_radians());
                    let p = s.project(l, [t.sin() * u.cos(), t.sin() * u.sin(), t.cos()]);
                    let r = ((p[0] - cx).powi(2) + (p[1] - cy).powi(2)).sqrt();
                    range[0] = range[0].min(r);
                    range[1] = range[1].max(r);
                }
            }
            let (x0, x1) = (((cx - range[1] - 2.0).max(rx)) as usize, ((cx + range[1] + 2.0).min(rx + rw)) as usize);
            let (y0, y1) = (((cy - range[1] - 2.0).max(ry)) as usize, ((cy + range[1] + 2.0).min(ry + rh)) as usize);
            for py in y0..y1 {
                for px in x0..x1 {
                    let d = ((px as f64 + 0.5 - cx).powi(2) + (py as f64 + 0.5 - cy).powi(2)).sqrt();
                    if d < range[0] || d > range[1] {
                        continue;
                    }
                    let ray = shared_ray(s, side as f64, l, [px as f64 + 0.5, py as f64 + 0.5], if l == 1 { roll } else { 0.0 });
                    let c = if flat { [170, 125 + 20 * l as u8, 90] } else { scene(ray).map(|v| v as u8) };
                    lens[l][(py - l * side) * side + px] = c;
                }
            }
        }
        // Stored frame of the layout.
        let (sw, sh) = (layout.sensor.0, layout.sensor.1);
        let at = |l: usize, x: usize, y: usize| match layout.arrangement {
            Arrangement::Stacked => (l * side + y) * sw + x,
            Arrangement::SideBySide => y * sw + l * side + x,
        };
        if layout.format == Format::Dng {
            let mut v = vec![0u16; sw * sh * 3];
            for l in 0..2 {
                for y in 0..side {
                    for x in 0..side {
                        for c in 0..3 {
                            v[at(l, x, y) * 3 + c] = lens[l][y * side + x][c] as u16 * 257;
                        }
                    }
                }
            }
            Decoded { pixels: Pixels::Rgb16(v), w: sw, h: sh }
        } else {
            let mut v = vec![0u8; sw * sh * 3];
            for l in 0..2 {
                for y in 0..side {
                    for x in 0..side {
                        for c in 0..3 {
                            v[at(l, x, y) * 3 + c] = lens[l][y * side + x][c];
                        }
                    }
                }
            }
            Decoded { pixels: Pixels::Rgb8(v), w: sw, h: sh }
        }
    }

    /// How much the two lenses disagree where both contribute to the output (mean absolute
    /// difference of their colors, 0…255), without or with an alignment field.
    fn seam_disagreement(src: &Decoded, geo: &Geometry, layout: &Layout, field: Option<&crate::seam::Field>) -> f32 {
        let w = 512;
        let (mut sum, mut n) = (0.0f32, 0usize);
        let unit = match src.pixels {
            Pixels::Rgb16(_) => 257.0,
            Pixels::Rgb8(_) => 1.0,
        };
        let rgb = match &src.pixels {
            Pixels::Rgb16(v) => v.iter().map(|p| *p as f32).collect::<Vec<f32>>(),
            Pixels::Rgb8(v) => v.iter().map(|p| *p as f32).collect::<Vec<f32>>(),
        };
        let px = |p: [f32; 2]| -> [f32; 3] {
            let (x, y) = (p[0].clamp(0.0, src.w as f32 - 1.0), p[1].clamp(0.0, src.h as f32 - 1.0));
            let (x0, y0) = (x.floor() as usize, y.floor() as usize);
            let (x1, y1) = ((x0 + 1).min(src.w - 1), (y0 + 1).min(src.h - 1));
            let (fx, fy) = (x - x0 as f32, y - y0 as f32);
            let at = |xx: usize, yy: usize| -> [f32; 3] {
                let i = (yy * src.w + xx) * 3;
                [rgb[i] / unit, rgb[i + 1] / unit, rgb[i + 2] / unit]
            };
            let mut o = [0.0f32; 3];
            for (xx, yy, wgt) in [(x0, y0, (1.0 - fx) * (1.0 - fy)), (x1, y0, fx * (1.0 - fy)), (x0, y1, (1.0 - fx) * fy), (x1, y1, fx * fy)] {
                for c in 0..3 {
                    o[c] += at(xx, yy)[c] * wgt;
                }
            }
            o
        };
        for y in 0..w / 2 {
            for x in 0..w {
                let ray = pixel_ray(x as f32 + 0.5, y as f32 + 0.5, w);
                let mut l = sample_lenses(geo, layout, ray);
                if let Some(f) = field {
                    f.adjust(geo, layout, ray, &mut l);
                }
                if l[0].0 > 0.05 && l[1].0 > 0.05 {
                    let (a, b) = (px(l[0].1), px(l[1].1));
                    sum += (0..3).map(|c| (a[c] - b[c]).abs()).sum::<f32>() / 3.0;
                    n += 1;
                }
            }
        }
        assert!(n > 1000, "only {n} blended output pixels");
        sum / n as f32
    }

    // ---- ONE X2 photos in the camera's JPEG container (INSP) --------------------------------------

    /// A little TIFF header with Make, Model and Orientation (as the camera writes them).
    fn tiff_camera(make: &str, model: &str, orientation: u16) -> Vec<u8> {
        let mut t = b"II*\0\x08\x00\x00\x00".to_vec();
        t.extend_from_slice(&3u16.to_le_bytes());
        let (mb, db) = (format!("{make}\0").into_bytes(), format!("{model}\0").into_bytes());
        let at = 8 + 2 + 3 * 12 + 4;
        let mut entry = |tag: u16, typ: u16, count: u32, value: u32| {
            t.extend_from_slice(&tag.to_le_bytes());
            t.extend_from_slice(&typ.to_le_bytes());
            t.extend_from_slice(&count.to_le_bytes());
            t.extend_from_slice(&value.to_le_bytes());
        };
        entry(0x010f, 2, mb.len() as u32, at as u32);
        entry(0x0110, 2, db.len() as u32, (at + mb.len()) as u32);
        entry(0x0112, 3, 1, orientation as u32);
        t.extend_from_slice(&0u32.to_le_bytes());
        t.extend_from_slice(&mb);
        t.extend_from_slice(&db);
        t
    }

    /// Bytes shaped like one of the camera's photos: EXIF, a frame header of `w × h` with three
    /// components, image data that ends with an EOI marker (unless `eoi` is false), then records.
    fn insp_bytes(w: u16, h: u16, model: &str, orientation: u16, records: &[&str], eoi: bool) -> Vec<u8> {
        let mut b = vec![0xFF, 0xD8];
        let mut seg = |marker: u8, payload: &[u8]| {
            b.push(0xFF);
            b.push(marker);
            b.extend_from_slice(&((payload.len() + 2) as u16).to_be_bytes());
            b.extend_from_slice(payload);
        };
        let mut app1 = b"Exif\0\0".to_vec();
        app1.extend(tiff_camera("Insta360", model, orientation));
        seg(0xE1, &app1);
        let mut sof = vec![8];
        sof.extend_from_slice(&h.to_be_bytes());
        sof.extend_from_slice(&w.to_be_bytes());
        sof.push(3);
        for id in 1..=3 {
            sof.extend_from_slice(&[id, 0x11, 0]);
        }
        seg(0xC0, &sof);
        seg(0xDA, &[3, 1, 0, 2, 0x11, 3, 0x11, 0x3F, 0]);
        b.extend_from_slice(&[0x12, 0x34, 0x56]);
        if eoi {
            b.extend_from_slice(&[0xFF, 0xD9]);
        }
        for r in records {
            b.extend_from_slice(r.as_bytes());
            b.extend_from_slice(&[0, 0]);
        }
        b
    }

    #[test]
    fn insp_photo_is_checked_by_camera_size_orientation_and_calibration() {
        let photo = |records: &[&str]| insp_bytes(6080, 3040, "Insta360 ONE X2\0\0", 1, records, true);
        let p = Insp::parse(&photo(&[X2_INSP_CAL, X2_INSP_CAL])).unwrap();
        assert_eq!(p.layout.key, "one-x2-insp");
        assert_eq!((p.make.as_str(), p.model.as_str()), ("Insta360", "Insta360 ONE X2"));
        assert!(p.icc.is_empty());
        // The check does not decode the image data (these bytes hold no real image).
        assert!(p.decode(&photo(&[X2_INSP_CAL])).is_err());
        assert!(is_insp(std::path::Path::new("IMG_1.INSP")) && is_insp(std::path::Path::new("IMG_1.insp")));
        assert!(!is_insp(std::path::Path::new("IMG_1.jpg")) && !is_insp(std::path::Path::new("IMG_1.insv")));
        let refuse = |bytes: &[u8], why: &str| match Insp::parse(bytes) {
            Err(e) => assert!(e.contains(why), "expected {why:?} in: {e}"),
            Ok(_) => panic!("accepted a photo that should be refused: {why}"),
        };
        // Another camera or another mode is refused with its name and size, never as a flat JPEG.
        refuse(&insp_bytes(6080, 3040, "Other Cam\0", 1, &[X2_INSP_CAL], true), "\"Other Cam\" at 6080 × 3040");
        refuse(&insp_bytes(3040, 3040, "Insta360 ONE X2\0", 1, &[X2_INSP_CAL], true), "3040 × 3040");
        refuse(&insp_bytes(6080, 3040, "Insta360 ONE X2\0", 6, &[X2_INSP_CAL], true), "orientation 6");
        // Missing, conflicting or truncated calibration, and truncated image data.
        refuse(&photo(&[]), "no lens calibration");
        let other = X2_INSP_CAL.replacen("1477.600", "1478.600", 1);
        refuse(&photo(&[X2_INSP_CAL, &other]), "no lens calibration");
        refuse(&insp_bytes(6080, 3040, "Insta360 ONE X2\0", 1, &[X2_INSP_CAL], false), "truncated");
        refuse(&[0xFF, 0xD8, 0xFF, 0xE1, 0x00, 0x04, b'E'], "A JPEG segment has an invalid length");
        // The DNG's record (other canvas) never validates for the photo's layout and vice versa.
        assert!(Insp::parse(&photo(&[X2_CAL])).is_err());
    }

    #[test]
    fn flow_alignment_corrects_a_known_misalignment_in_both_storages() {
        let dng = Geometry::for_capture(&ONE_X2, &trailer(&[X2_CAL]), StitchChoice::Classic).unwrap();
        let insp = Geometry::for_capture(&ONE_X2_INSP, &trailer(&[X2_INSP_CAL, X2_INSP_CAL]), StitchChoice::Classic).unwrap();
        let none = AtomicBool::new(false);
        let mut results = Vec::new();
        // Lens 1 turned by ±0.3° (about 5 panorama pixels at the seam): the estimate must find it
        // and the correction must bring the two lenses clearly closer in the stitched output.
        for (layout, geo) in [(&ONE_X2, &dng), (&ONE_X2_INSP, &insp)] {
            for roll in [0.3f32, -0.3] {
                let src = scene_source(layout, geo, roll, false);
                let base = seam_disagreement(&src, geo, layout, None);
                let (field, report) = crate::seam::estimate(&src, geo, layout, &none).unwrap();
                assert_eq!(report.result, "flow", "{} {roll}°: {}", layout.key, report.status());
                assert!(report.coverage > 0.3, "{} {roll}°: {}", layout.key, report.status());
                let with = seam_disagreement(&src, geo, layout, field.as_ref());
                assert!(with < base * 0.8, "{} {roll}°: disagreement {base} → {with}", layout.key);
                results.push((layout.key, roll, with / base, report.coverage));
            }
            // The same scene without a misalignment: whatever the estimate does must not harm it.
            let src = scene_source(layout, geo, 0.0, false);
            let base = seam_disagreement(&src, geo, layout, None);
            let (field, report) = crate::seam::estimate(&src, geo, layout, &none).unwrap();
            let with = seam_disagreement(&src, geo, layout, field.as_ref());
            assert!(with <= base * 1.05, "{} aligned: {base} → {with} ({})", layout.key, report.status());
        }
        // 16-bit (DNG) and 8-bit (INSP) storage of the same scene agree.
        let (a, b) = (&results[0], &results[2]);
        assert!((a.2 - b.2).abs() < 0.05 && (a.3 - b.3).abs() < 0.1, "{results:?}");
    }

    #[test]
    fn flow_alignment_is_refused_where_it_is_not_available_or_useless() {
        // A layout without the capability (the synthetic third layout) never runs the estimator.
        let json: &'static str = Box::leak(ONE_X2_OPTICS.shared.replace("dual-x2-1", "test-noflow-1").into_boxed_str());
        let optics: &'static Optics = Box::leak(Box::new(Optics { shared: json, ..ONE_X2_OPTICS }));
        let layout: &'static Layout = Box::leak(Box::new(Layout { key: "test-noflow", optics, caps: Caps { flow: false, ..ONE_X2.caps }, ..ONE_X2 }));
        let geo = Geometry::for_capture(layout, &trailer(&[X2_CAL]), StitchChoice::Classic).unwrap();
        let src = scene_source(layout, &geo, 0.3, false);
        let none = AtomicBool::new(false);
        let (field, report) = crate::seam::estimate(&src, &geo, layout, &none).unwrap();
        assert!(field.is_none());
        assert_eq!((report.result, report.reason.as_deref()), ("fallback", Some("not available for this camera layout")));
        // Uniform lenses: nothing to match, so the base geometry is kept.
        let src = scene_source(&ONE_X2, &geo, 0.0, true);
        let dng = Geometry::for_capture(&ONE_X2, &trailer(&[X2_CAL]), StitchChoice::Classic).unwrap();
        let (field, report) = crate::seam::estimate(&src, &dng, &ONE_X2, &none).unwrap();
        assert!(field.is_none());
        assert_eq!((report.result, report.reason.as_deref()), ("fallback", Some("too little detail along the seam")));
        assert!(!report.status().is_empty());
    }
}
