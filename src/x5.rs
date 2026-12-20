//! Insta360 X5 72 MP DNG support: reading the file, the camera geometry and stitching the two
//! fisheye views into a 2:1 equirectangular panorama.
//!
//! This is a native port of the `x5.py` prototype (stitch model "x5-72mp-1"): lens centers come
//! from the calibration string in the file's trailer, the horizon is leveled from the gravity
//! samples recorded by the camera, and a fixed lens model estimated on two captures maps each
//! viewing direction to the sensor. The two views are blended along a fixed band around the
//! boundary. It is not Insta360's stitcher: there is no scene-dependent alignment, so nearby
//! objects can show double edges at the seam.

use crate::exif::PhotoInfo;
use crate::render::Mat3;
use rayon::prelude::*;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

/// Sensor frame of the supported 72 MP mode (both lenses side by side).
pub const RAW_W: usize = 11904;
pub const RAW_H: usize = 5952;
/// Identifies the geometry and blending below; part of the provenance written into results.
pub const STITCH_MODEL: &str = "x5-72mp-1";
/// Calibration coordinates in the file refer to a 10752-pixel-wide frame.
const CALIB_W: f64 = 10752.0;
/// Radius unit of the lens model: a quarter of the frame width.
const LENS_R: f32 = (RAW_W / 4) as f32;

/// What the DNG header says about the raw data.
pub struct Dng {
    pub width: usize,
    pub height: usize,
    /// Byte offset of the uncompressed 16-bit little-endian mosaic.
    raw_offset: usize,
    /// CFA colors of the 2 × 2 repeat (0 = red, 1 = green, 2 = blue), row by row.
    cfa: [u8; 4],
    pub black: f32,
    /// As-shot neutral (camera RGB of a white object).
    pub as_shot: [f32; 3],
    pub make: String,
    pub model: String,
    /// Capture time and GPS (from the DNG's EXIF and GPS directories).
    pub info: PhotoInfo,
}

struct Tiff<'a> {
    d: &'a [u8],
}

impl Tiff<'_> {
    fn u16(&self, o: usize) -> Option<u16> {
        self.d.get(o..o + 2).map(|b| u16::from_le_bytes([b[0], b[1]]))
    }
    fn u32(&self, o: usize) -> Option<u32> {
        self.d.get(o..o + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }
    /// All values of an entry as numbers (SHORT, LONG, RATIONAL, SRATIONAL, BYTE, UNDEFINED).
    fn values(&self, typ: u16, count: u32, field: usize) -> Vec<f64> {
        let size = match typ {
            1 | 2 | 6 | 7 => 1,
            3 | 8 => 2,
            4 | 9 => 4,
            5 | 10 => 8,
            _ => return Vec::new(),
        };
        let n = count as usize;
        let at = if size * n <= 4 { field } else { self.u32(field).unwrap_or(u32::MAX) as usize };
        (0..n.min(1 << 16))
            .filter_map(|i| {
                let o = at + i * size;
                Some(match typ {
                    1 | 7 => *self.d.get(o)? as f64,
                    6 => *self.d.get(o)? as i8 as f64,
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
                    _ => return None,
                })
            })
            .collect()
    }
    fn ascii(&self, count: u32, field: usize) -> String {
        let n = count as usize;
        let at = if n <= 4 { field } else { self.u32(field).unwrap_or(u32::MAX) as usize };
        self.d.get(at..at + n).map(|b| b.iter().take_while(|&&c| c != 0).map(|&c| c as char).collect::<String>()).unwrap_or_default().trim().to_string()
    }
}

impl Dng {
    /// Read the header of an X5 DNG (whole file in memory).
    pub fn parse(d: &[u8]) -> Result<Dng, String> {
        if d.len() < 16 || &d[..4] != b"II*\0" {
            return Err("This is not a DNG file from a supported camera (little-endian TIFF expected).".into());
        }
        let t = Tiff { d };
        let ifd = t.u32(4).ok_or("Damaged DNG header")? as usize;
        let n = t.u16(ifd).ok_or("Damaged DNG header")? as usize;
        let (mut w, mut h, mut bits, mut comp, mut spp) = (0usize, 0usize, 0u32, 0u32, 0u32);
        let (mut offsets, mut counts) = (Vec::new(), Vec::new());
        let mut cfa = None;
        let mut black = None;
        let mut as_shot = None;
        let (mut make, mut model) = (String::new(), String::new());
        let mut dng_version = false;
        for i in 0..n {
            let e = ifd + 2 + i * 12;
            let (Some(tag), Some(typ), Some(count)) = (t.u16(e), t.u16(e + 2), t.u32(e + 4)) else { break };
            let v = || t.values(typ, count, e + 8);
            match tag {
                256 => w = v().first().copied().unwrap_or(0.0) as usize,
                257 => h = v().first().copied().unwrap_or(0.0) as usize,
                258 => bits = v().first().copied().unwrap_or(0.0) as u32,
                259 => comp = v().first().copied().unwrap_or(0.0) as u32,
                277 => spp = v().first().copied().unwrap_or(0.0) as u32,
                273 => offsets = v(),
                279 => counts = v(),
                271 => make = t.ascii(count, e + 8),
                272 => model = t.ascii(count, e + 8),
                33422 => {
                    let c = v();
                    if c.len() == 4 {
                        cfa = Some([c[0] as u8, c[1] as u8, c[2] as u8, c[3] as u8]);
                    }
                }
                50706 => dng_version = true,
                50714 => black = v().first().copied(),
                50728 => {
                    let c = v();
                    if c.len() == 3 {
                        as_shot = Some([c[0] as f32, c[1] as f32, c[2] as f32]);
                    }
                }
                _ => {}
            }
        }
        if !dng_version {
            return Err("The file has no DNG version tag.".into());
        }
        if !model.contains("X5") {
            return Err(format!("Only Insta360 X5 DNG files are supported (this one is from \"{make} {model}\")."));
        }
        if (w, h) != (RAW_W, RAW_H) {
            return Err(format!("Unsupported X5 photo size {w} × {h}: only the 72 MP mode ({RAW_W} × {RAW_H}) can be stitched."));
        }
        if bits != 16 || comp != 1 || spp != 1 || offsets.len() != 1 || counts.first().copied() != Some((w * h * 2) as f64) {
            return Err("Unsupported DNG layout (expected one uncompressed 16-bit mosaic).".into());
        }
        let raw_offset = offsets[0] as usize;
        if raw_offset + w * h * 2 > d.len() {
            return Err("The DNG file is truncated.".into());
        }
        let cfa = cfa.ok_or("The DNG has no color filter pattern.")?;
        if cfa.iter().any(|&c| c > 2) || !cfa.contains(&0) || !cfa.contains(&2) {
            return Err("Unsupported color filter pattern.".into());
        }
        Ok(Dng {
            width: w,
            height: h,
            raw_offset,
            cfa,
            black: black.unwrap_or(0.0) as f32,
            as_shot: as_shot.unwrap_or([1.0; 3]),
            make,
            model,
            info: crate::exif::parse_tiff(d),
        })
    }

    #[inline]
    fn sample(&self, d: &[u8], x: usize, y: usize) -> f32 {
        let o = self.raw_offset + 2 * (y * self.width + x);
        u16::from_le_bytes([d[o], d[o + 1]]) as f32
    }
}

/// Cheap check before anything is developed: reads only the TIFF header, the main directory and
/// the trailer (a few hundred kB), not the sensor data.
pub fn quick_check(path: &std::path::Path) -> Result<(), String> {
    use std::io::{Read, Seek, SeekFrom};
    let mut f = std::fs::File::open(path).map_err(|e| format!("Could not open the DNG: {e}"))?;
    let len = f.metadata().map_err(|e| e.to_string())?.len();
    let mut head = [0u8; 8];
    f.read_exact(&mut head).map_err(|_| "This file is too short to be a DNG.".to_string())?;
    if &head[..4] != b"II*\0" {
        return Err("This is not a DNG file from a supported camera.".into());
    }
    let ifd = u32::from_le_bytes([head[4], head[5], head[6], head[7]]) as u64;
    // The main directory and the values it points to sit together in X5 files.
    let mut buf = vec![0u8; (len.saturating_sub(ifd)).min(64 * 1024) as usize];
    f.seek(SeekFrom::Start(ifd)).map_err(|e| e.to_string())?;
    f.read_exact(&mut buf).map_err(|_| "Damaged DNG header.".to_string())?;
    let n = u16::from_le_bytes([*buf.first().unwrap_or(&0), *buf.get(1).unwrap_or(&0)]) as usize;
    let (mut w, mut h, mut model, mut dng) = (0u64, 0u64, String::new(), false);
    for i in 0..n {
        let e = 2 + i * 12;
        let Some(b) = buf.get(e..e + 12) else { break };
        let tag = u16::from_le_bytes([b[0], b[1]]);
        let typ = u16::from_le_bytes([b[2], b[3]]);
        let count = u32::from_le_bytes([b[4], b[5], b[6], b[7]]) as u64;
        let val = if typ == 3 { u16::from_le_bytes([b[8], b[9]]) as u64 } else { u32::from_le_bytes([b[8], b[9], b[10], b[11]]) as u64 };
        match tag {
            256 => w = val,
            257 => h = val,
            50706 => dng = true,
            272 if count > 4 && val >= ifd => {
                let at = (val - ifd) as usize;
                if let Some(s) = buf.get(at..at + count as usize) {
                    model = s.iter().take_while(|&&c| c != 0).map(|&c| c as char).collect();
                }
            }
            _ => {}
        }
    }
    if !dng {
        return Err("The file has no DNG version tag.".into());
    }
    if !model.is_empty() && !model.contains("X5") {
        return Err(format!("Only Insta360 X5 DNG files are supported (this one is from \"{model}\")."));
    }
    if (w, h) != (RAW_W as u64, RAW_H as u64) {
        return Err(format!("Unsupported X5 photo size {w} × {h}: only the 72 MP mode ({RAW_W} × {RAW_H}) can be stitched."));
    }
    let tail = len.min(160_000);
    let mut trailer = vec![0u8; tail as usize];
    f.seek(SeekFrom::Start(len - tail)).map_err(|e| e.to_string())?;
    f.read_exact(&mut trailer).map_err(|e| e.to_string())?;
    calibration(&trailer).map(|_| ()).ok_or_else(|| "This X5 DNG has no lens calibration that Pano360 understands.".into())
}

// ---- Geometry -----------------------------------------------------------------------------------

/// Where each lens looks and how its fisheye maps angles to the sensor.
#[derive(Clone, Debug)]
pub struct Geometry {
    /// Optical centers in sensor pixels.
    pub center: [[f32; 2]; 2],
    /// World direction → lens coordinates (z = optical axis), including the leveling.
    pub rot: [Mat3; 2],
    /// Fisheye model: angle θ = r·(k1 + r²·(k2 + r²·k3)) for normalized radius r (0…1).
    pub poly: [[f32; 3]; 2],
    /// The horizon was leveled from the camera's gravity samples.
    pub leveled: bool,
}

fn rotvec(v: [f64; 3]) -> [[f64; 3]; 3] {
    let th = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    if th < 1e-12 {
        return [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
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

/// Lens centers from the calibration string ("2_…_10752_5376_113_…") in the file's trailer.
fn calibration(trailer: &[u8]) -> Option<[[f64; 2]; 2]> {
    let re = regex::bytes::Regex::new(r"(?-u)2_\d{4}\.\d+_[.\d_-]+_10752_5376_113_\d{4}\.[.\d_-]+").ok()?;
    let m = re.find(trailer)?;
    let f: Vec<&[u8]> = m.as_bytes().split(|&c| c == b'_').collect();
    let num = |i: usize| -> Option<f64> { std::str::from_utf8(f.get(i)?).ok()?.parse().ok() };
    Some([[num(2)?, num(3)?], [num(18)?, num(19)?]])
}

/// Rotation that levels the horizon, from the camera's gravity samples (record type 3:
/// 20-byte samples, gravity axes in camera order). `None` if no plausible reading exists.
fn gravity_level(trailer: &[u8]) -> Option<[[f64; 3]; 3]> {
    let mut end = trailer.len().checked_sub(72)?;
    for _ in 0..16 {
        if end < 6 {
            break;
        }
        let kind = trailer[end - 5];
        let len = u32::from_le_bytes(trailer[end - 4..end].try_into().ok()?) as usize;
        let Some(start) = (end - 6).checked_sub(len) else { break };
        if kind == 3 && len % 20 == 0 && len > 0 {
            let n = len / 20;
            let mut cols = [Vec::with_capacity(n), Vec::with_capacity(n), Vec::with_capacity(n)];
            for i in 0..n {
                for (c, col) in cols.iter_mut().enumerate() {
                    let o = start + i * 20 + (4 + c) * 2;
                    col.push(u16::from_le_bytes([trailer[o], trailer[o + 1]]) as f64);
                }
            }
            let g: Vec<f64> = cols.iter_mut().map(|c| median(c) - 32768.0).collect();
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
        end = start;
    }
    None
}

fn median(v: &mut [f64]) -> f64 {
    v.sort_by(|a, b| a.total_cmp(b));
    let n = v.len();
    if n % 2 == 1 { v[n / 2] } else { (v[n / 2 - 1] + v[n / 2]) / 2.0 }
}

impl Geometry {
    /// Geometry of one capture from the last 160 kB of its DNG.
    pub fn from_trailer(trailer: &[u8]) -> Result<Geometry, String> {
        let c = calibration(trailer).ok_or("This X5 DNG has no lens calibration that Pano360 understands.")?;
        let level = gravity_level(trailer);
        let l = level.unwrap_or([[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]]);
        // Fixed inter-lens transform and fisheye models estimated on two captures (x5.py).
        let back = mul64(&rotvec([-0.0024, 0.0027, 0.0078]), &[[-1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, -1.0]]);
        let shift = [[0.0006f64, -0.0003], [-0.0019, -0.0003]];
        let scale = RAW_W as f64 / CALIB_W;
        let center = [0, 1].map(|i| {
            [(c[i][0] * scale + LENS_R as f64 * shift[i][0]) as f32, (c[i][1] * scale + LENS_R as f64 * shift[i][1]) as f32]
        });
        Ok(Geometry {
            center,
            rot: [to32(&l), to32(&mul64(&back, &l))],
            poly: [[2.11, -0.45, 0.29], [2.104, -0.42, 0.25]],
            leveled: level.is_some(),
        })
    }
}

/// Inverse of the fisheye model as a lookup table over θ.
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

/// A source image for stitching: interleaved RGB at `scale` × sensor resolution.
pub struct Source<'a, T> {
    pub rgb: &'a [T],
    pub w: usize,
    pub h: usize,
}

impl<T: Copy + Into<f32>> Source<'_, T> {
    /// Bilinear sample at sensor-scale pixel coordinates (pixel centers at integers); black outside.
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

/// Stitch the dual-fisheye `src` into an `out_w` × `out_w/2` panorama. Source values are
/// divided by `unit` to give 0…255 (257 for 16-bit). Returns `None` when cancelled.
pub fn stitch<T: Copy + Into<f32> + Sync>(
    src: &Source<T>,
    unit: f32,
    geo: &Geometry,
    out_w: usize,
    cancel: &AtomicBool,
    progress: &(dyn Fn(f32) + Sync),
) -> Option<Vec<u8>> {
    let out_h = out_w / 2;
    let inv = [Inverse::new(geo.poly[0]), Inverse::new(geo.poly[1])];
    // Sensor → source pixel coordinates (pixel centers).
    let s = src.w as f32 / RAW_W as f32;
    let mut out = vec![0u8; out_w * out_h * 3];
    let done = AtomicUsize::new(0);
    let step = 2.0 * std::f32::consts::PI / out_w as f32;
    out.par_chunks_mut(out_w * 3).enumerate().for_each(|(y, row)| {
        if cancel.load(Ordering::Relaxed) {
            return;
        }
        // Latitude grows downwards here (x5 convention: y axis points down).
        let v = (y as f32 + 0.5 - out_w as f32 / 4.0) * step;
        let (sv, cv) = v.sin_cos();
        for x in 0..out_w {
            let u = (x as f32 + 0.5) * step;
            let (su, cu) = u.sin_cos();
            let ray = [su * cv, sv, cu * cv];
            let a0 = crate::render::apply(&geo.rot[0], ray);
            let w0 = (0.5 + 12.0 * a0[2]).clamp(0.0, 1.0);
            let mut c = [0.0f32; 3];
            for (lens, wgt) in [(0usize, w0), (1, 1.0 - w0)] {
                if wgt <= 0.0 {
                    continue;
                }
                let a = if lens == 0 { a0 } else { crate::render::apply(&geo.rot[1], ray) };
                let t = a[2].clamp(-1.0, 1.0).acos();
                let k = LENS_R * inv[lens].radius(t) / t.sin().max(1e-6);
                let px = geo.center[lens][0] + a[0] * k;
                let py = geo.center[lens][1] + a[1] * k;
                let p = src.bilinear((px + 0.5) * s - 0.5, (py + 0.5) * s - 0.5);
                for ch in 0..3 {
                    c[ch] += p[ch] * wgt;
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

/// A quick dual-fisheye RGB image straight from the mosaic (no demosaicing: each output pixel
/// averages `bin` × `bin` color quads) with the prototype's conservative daylight color model and
/// tone curve. Only for the preview shown while the full development runs.
pub fn preview_source(dng: &Dng, d: &[u8], bin: usize) -> (Vec<u8>, usize, usize) {
    let (w, h) = (dng.width / (2 * bin), dng.height / (2 * bin));
    // Camera RGB, black removed, per output pixel; plus the raw green level for highlight fade.
    let cam: Vec<[f32; 4]> = (0..h)
        .into_par_iter()
        .flat_map_iter(|y| {
            (0..w).map(move |x| {
                let mut sum = [0.0f32; 3];
                let mut cnt = [0.0f32; 3];
                for by in 0..bin {
                    for bx in 0..bin {
                        let (qx, qy) = ((x * bin + bx) * 2, (y * bin + by) * 2);
                        for (i, &col) in dng.cfa.iter().enumerate() {
                            sum[col as usize] += dng.sample(d, qx + (i & 1), qy + (i >> 1));
                            cnt[col as usize] += 1.0;
                        }
                    }
                }
                let g = sum[1] / cnt[1];
                [sum[0] / cnt[0] - dng.black, g - dng.black, sum[2] / cnt[2] - dng.black, g]
            })
        })
        .collect();
    let base = [[1.58f32, -0.50, -0.08], [-0.17, 1.48, -0.31], [-0.04, -0.48, 1.52]];
    let mut m = [[0.0f32; 3]; 3];
    for i in 0..3 {
        for j in 0..3 {
            m[i][j] = base[i][j] / dng.as_shot[j].max(1e-6) * if i == 2 { 0.92 } else { 1.0 };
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
            let fade = ((1.0 - mapped) * 4.0).clamp(0.0, 1.0) * ((62000.0 - c[3]) / 19000.0).clamp(0.0, 1.0);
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

    #[test]
    fn rotvec_matches_known_rotation() {
        // 90° about y maps z to x.
        let m = rotvec([0.0, std::f64::consts::FRAC_PI_2, 0.0]);
        let v = [m[0][2], m[1][2], m[2][2]];
        assert!((v[0] - 1.0).abs() < 1e-12 && v[1].abs() < 1e-12 && v[2].abs() < 1e-12, "{v:?}");
    }

    #[test]
    fn calibration_string_is_parsed() {
        let s = b"xx2_2657.555_2696.950_2688.230_0.229_-0.147_89.459_0.000000_0.000000_0.000000_1.00000000_-0.18644059_0.26869521_-0.08785752_10752_5376_113_2661.192_8078.360_2699.270_-0.334_-0.208_90.119_-0.000723_0.000129_-0.032198_1.00000000_-0.18833916_0.27112171_-0.08847088_10752_5376_113_132096yy";
        let c = calibration(s).unwrap();
        assert_eq!(c, [[2696.950, 2688.230], [8078.360, 2699.270]]);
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

    #[test]
    fn stitch_blends_two_uniform_lenses() {
        // Two solid half-frames (left lens red, right lens blue) at 1/8 scale.
        let (w, h) = (RAW_W / 8, RAW_H / 8);
        let mut rgb = vec![0u8; w * h * 3];
        for y in 0..h {
            for x in 0..w {
                let i = (y * w + x) * 3;
                if x < w / 2 { rgb[i] = 200 } else { rgb[i + 2] = 200 }
            }
        }
        let geo = Geometry {
            center: [[2976.0, 2976.0], [8928.0, 2976.0]],
            rot: [to32(&rotvec([0.0; 3])), to32(&[[-1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, -1.0]])],
            poly: [[2.11, -0.45, 0.29], [2.11, -0.45, 0.29]],
            leveled: true,
        };
        let out = stitch(&Source { rgb: &rgb, w, h }, 1.0, &geo, 512, &AtomicBool::new(false), &|_| {}).unwrap();
        let px = |x: usize, y: usize| [out[(y * 512 + x) * 3], out[(y * 512 + x) * 3 + 2]];
        // As in x5.py, the left edge (longitude 0) looks along lens 0 and the center along lens 1.
        assert_eq!(px(0, 128), [200, 0]);
        assert_eq!(px(256, 128), [0, 200]);
        // Near 90° (the seam) both contribute.
        let s = px(384, 128);
        assert!((s[0] as i32 + s[1] as i32 - 200).abs() <= 2 && (60..=140).contains(&s[0]), "{s:?}");
    }
}
