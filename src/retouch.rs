//! Retouch: remove the tripod, a hand or anything else from a panorama.
//!
//! Marks are brush stamps on the sphere in source image directions, so they stay on the scene
//! while the view moves. A fix renders a flat (rectilinear) work picture around the marks – near
//! the nadir the ground then looks like an ordinary photo – fills the marked pixels there and keeps
//! the result as a [`Patch`]. Patches are blended back into the equirectangular pixels, in order,
//! on the original pixel grid; the original pixels outside the patches never change.
//!
//! Four methods:
//! - **Fill** (content-aware): multi-scale patch matching (randomized nearest-neighbor search with
//!   propagation) plus weighted voting rebuilds the marked area from texture around it.
//! - **AI** (optional LaMa model, about 208 MB) and **AI small** (optional MI-GAN model, about
//!   30 MB), both downloaded on demand: fill a crop around the hole with a pure-Rust ONNX inference
//!   engine. Large areas combine the consistent crop-wide fill with native-resolution tiles that
//!   restore sharp texture detail.
//! - **Clone**: copies another part of the sphere (rotated so the brush offset is kept).

use crate::render::{self, Level, Mat3, Pano, Placement};
use rayon::prelude::*;
use std::f32::consts::PI;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::Relaxed};
use std::sync::Arc;

/// Patch side of the content-aware fill: 7 × 7 pixels.
pub const PATCH_RADIUS: i32 = 3;
/// Longest side of the flat work picture for Fill and Clone.
pub const FILL_MAX_PX: usize = 3072;
pub const CLONE_MAX_PX: usize = 3072;
/// Largest marked area (angular radius from its center) one fix can handle.
pub const MAX_AREA_DEG: f32 = 65.0;
/// Context around the marks the fill may copy from: work picture half angle = marked radius +
/// marked radius × CONTEXT_FACTOR, clamped to CONTEXT_MIN_DEG..CONTEXT_EXTRA_MAX_DEG (at most
/// CONTEXT_MAX_DEG in total). A fixed-size margin keeps large or long marks (a shadow) at full
/// detail instead of spreading the work picture over a huge, stretched view.
pub const CONTEXT_FACTOR: f32 = 0.5;
pub const CONTEXT_MIN_DEG: f32 = 4.0;
pub const CONTEXT_EXTRA_MAX_DEG: f32 = 15.0;
pub const CONTEXT_MAX_DEG: f32 = 72.0;
/// The fill grows the marked area by this share of the work picture (at least 2 px) so the
/// object's edge is replaced too, and blends over a soft edge of the same width.
pub const GROW_SHARE: f32 = 1.0 / 300.0;
pub const FEATHER_SHARE: f32 = 1.0 / 250.0;
/// Voting weight scale: the match distance at this quantile counts e^-1/2 (lower = sharper, fewer
/// sources mixed); the last pass at full size uses the sharper value.
pub const VOTE_SHARP: f32 = 0.25;
pub const VOTE_SHARP_FINAL: f32 = 0.1;
/// AI fill: the model sees the hole's bounding box × this factor (context), scaled to 512 × 512.
pub const AI_CONTEXT: f32 = 2.0;
/// AI fill detail pass (for crops larger than the model input): native-resolution tiles of the
/// model's 512 px size cover the hole's bounding box plus this much context and overlap their
/// neighbors by at least this much. At most AI_MAX_TILES tile positions are used; hole pixels
/// outside the tile budget keep the crop-wide fill. Inferences run in a pool of AI_MAX_THREADS.
pub const AI_TILE_MARGIN: usize = 48;
pub const AI_TILE_OVERLAP: usize = 128;
pub const AI_MAX_TILES: usize = 9;
pub const AI_MAX_THREADS: usize = 5;
/// Detail transfer from each tile result: the tile result minus a Gaussian blur of this sigma
/// (pixels), weighted across overlapping tiles with a linear fade over this many pixels.
pub const AI_DETAIL_SIGMA: f32 = 3.0;
pub const AI_TILE_FADE: f32 = 64.0;
/// Small AI model only (LaMa keeps tile detail unchanged): its native tiles can invent sharp
/// grid- or ladder-like lines, so their detail is guarded twice. (1) Distance fade: full detail up
/// to AI_SMALL_DETAIL_FULL pixels from the tile's nearest kept pixel, none from
/// AI_SMALL_DETAIL_ZERO; deeper inside the hole the smooth crop-wide fill stays. (2) Strength
/// clamp: each detail pixel is limited to AI_SMALL_DETAIL_CLAMP × the mean detail strength of the
/// real photo within AI_SMALL_DETAIL_WINDOW pixels (kept pixels at least AI_SMALL_DETAIL_ERODE
/// pixels away from the hole), so smooth surfaces such as water stay smooth while leaves and
/// gravel keep their texture.
pub const AI_SMALL_DETAIL_FULL: f32 = 64.0;
pub const AI_SMALL_DETAIL_ZERO: f32 = 160.0;
pub const AI_SMALL_DETAIL_CLAMP: f32 = 2.0;
pub const AI_SMALL_DETAIL_WINDOW: usize = 48;
pub const AI_SMALL_DETAIL_ERODE: f32 = 10.0;

/// How much tile detail an AI fill may add (see AI_SMALL_DETAIL_*).
#[derive(Clone, Copy, Debug)]
struct DetailGuard {
    full: f32,
    zero: f32,
    clamp: f32,
    window: usize,
    erode: f32,
}

const SMALL_GUARD: DetailGuard = DetailGuard {
    full: AI_SMALL_DETAIL_FULL,
    zero: AI_SMALL_DETAIL_ZERO,
    clamp: AI_SMALL_DETAIL_CLAMP,
    window: AI_SMALL_DETAIL_WINDOW,
    erode: AI_SMALL_DETAIL_ERODE,
};

/// Per-pixel detail limit of one tile: `clamp` × the local mean high-pass strength of the tile's
/// real (kept) pixels, measured away from the hole and averaged over a square window; pixels
/// without enough real neighbors use the tile-wide mean.
fn detail_limits(input: &[u8], keep: &[bool], m: usize, g: &DetailGuard) -> Vec<f32> {
    let hp = high_pass_detail(input, m, AI_DETAIL_SIGMA);
    let hole: Vec<bool> = keep.iter().map(|&k| !k).collect();
    let away = distance_to(&hole, m, m);
    let w = m + 1;
    let mut sum = vec![0f64; w * w];
    let mut cnt = vec![0u32; w * w];
    let (mut tot, mut tot_n) = (0f64, 0u32);
    for y in 0..m {
        for x in 0..m {
            let i = y * m + x;
            let (e, c) = if away[i] > g.erode {
                let d = hp[i];
                (d[0].abs().max(d[1].abs()).max(d[2].abs()) as f64, 1u32)
            } else {
                (0.0, 0)
            };
            tot += e;
            tot_n += c;
            let j = (y + 1) * w + x + 1;
            sum[j] = e + sum[j - 1] + sum[j - w] - sum[j - w - 1];
            cnt[j] = c + cnt[j - 1] + cnt[j - w] - cnt[j - w - 1];
        }
    }
    let fallback = if tot_n > 0 { (tot / tot_n as f64) as f32 } else { 0.0 };
    let r = g.window;
    let min_n = ((2 * r + 1) * (2 * r + 1) / 10) as u32;
    let mut out = vec![0f32; m * m];
    for y in 0..m {
        let (y0, y1) = (y.saturating_sub(r), (y + r + 1).min(m));
        for x in 0..m {
            let (x0, x1) = (x.saturating_sub(r), (x + r + 1).min(m));
            let s = sum[y1 * w + x1] - sum[y0 * w + x1] - sum[y1 * w + x0] + sum[y0 * w + x0];
            let n = cnt[y1 * w + x1] + cnt[y0 * w + x0] - cnt[y0 * w + x1] - cnt[y1 * w + x0];
            let mean = if n >= min_n.max(1) { (s / n as f64) as f32 } else { fallback };
            out[y * m + x] = g.clamp * mean;
        }
    }
    out
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Stamp {
    /// Unit direction in source image coordinates.
    pub dir: [f32; 3],
    /// Angular radius in radians.
    pub r: f32,
}

#[derive(Clone, Debug, Default)]
pub struct Stroke {
    pub stamps: Vec<Stamp>,
    pub erase: bool,
}

impl From<Vec<Stamp>> for Stroke {
    fn from(stamps: Vec<Stamp>) -> Self {
        Self { stamps, erase: false }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Method {
    /// Content-aware fill from texture around the area (built in).
    Fill,
    Clone,
    /// AI fill with the optional LaMa model (about 208 MB, downloaded on demand).
    Ai,
    /// AI fill with the optional small MI-GAN model (about 30 MB, downloaded on demand).
    AiSmall,
}

impl Method {
    /// The AI model behind an AI method.
    pub fn ai_model(self) -> Option<crate::aimodel::Model> {
        match self {
            Method::Ai => Some(crate::aimodel::Model::Lama),
            Method::AiSmall => Some(crate::aimodel::Model::Small),
            Method::Fill | Method::Clone => None,
        }
    }

    /// The fill methods offered for removing a marked area, in button order.
    pub const REMOVE: [Method; 3] = [Method::Fill, Method::Ai, Method::AiSmall];
}

/// One finished fix: a flat picture with a soft-edged mask, placed on the sphere.
pub struct Patch {
    pub method: Method,
    /// Local (right, up, forward) → source direction. Forward is the patch center.
    pub frame: Mat3,
    pub tan_half: f32,
    pub n: usize,
    pub rgb: Vec<u8>,
    pub alpha: Vec<u8>,
    /// Angular radius (radians) of the area the mask covers.
    pub reach: f32,
    /// How it was made, to make it again when the pixels below change. The versions of one fix share it.
    pub job: Arc<Job>,
    /// The development and stitching it was made on.
    pub made_on: u64,
}

/// The applied fixes, in order (part of the edit history; compared by identity).
#[derive(Clone, Default)]
pub struct Stack(pub Arc<Vec<Arc<Patch>>>);

impl PartialEq for Stack {
    fn eq(&self, o: &Self) -> bool {
        Arc::ptr_eq(&self.0, &o.0) || (self.0.len() == o.0.len() && self.0.iter().zip(o.0.iter()).all(|(a, b)| Arc::ptr_eq(a, b)))
    }
}

impl Stack {
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
    pub fn len(&self) -> usize {
        self.0.len()
    }
    pub fn with(&self, p: Arc<Patch>) -> Stack {
        let mut v: Vec<Arc<Patch>> = self.0.as_ref().clone();
        v.push(p);
        Stack(Arc::new(v))
    }

    /// The same steps with the fixes of `old` replaced by those at the same place in `new`.
    pub fn remapped(&self, old: &Stack, new: &Stack) -> Stack {
        let swap = |p: &Arc<Patch>| old.0.iter().position(|o| Arc::ptr_eq(o, p)).and_then(|i| new.0.get(i)).unwrap_or(p).clone();
        Stack(Arc::new(self.0.iter().map(swap).collect()))
    }

    pub fn replacing_last(&self, patch: Arc<Patch>) -> Stack {
        let mut patches = self.0.as_ref().clone();
        if let Some(last) = patches.last_mut() {
            *last = patch;
        }
        Stack(Arc::new(patches))
    }
}

// ---------------------------------------------------------------------------------------------
// Sphere helpers

fn norm(v: [f32; 3]) -> [f32; 3] {
    let n = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt().max(1e-12);
    [v[0] / n, v[1] / n, v[2] / n]
}

fn dot(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn cross(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

/// Angle between two unit directions (radians).
pub fn angle(a: [f32; 3], b: [f32; 3]) -> f32 {
    dot(a, b).clamp(-1.0, 1.0).acos()
}

/// Frame whose forward axis is `f` (columns: right, up, forward).
fn frame_for(f: [f32; 3]) -> Mat3 {
    let f = norm(f);
    let up_ref = if f[1].abs() < 0.95 { [0.0, 1.0, 0.0] } else { [0.0, 0.0, 1.0] };
    let r = norm(cross(up_ref, f));
    let u = cross(f, r);
    [[r[0], u[0], f[0]], [r[1], u[1], f[1]], [r[2], u[2], f[2]]]
}

/// The smallest rotation taking unit direction `a` to `b`.
pub fn rotation_between(a: [f32; 3], b: [f32; 3]) -> Mat3 {
    let v = cross(a, b);
    let c = dot(a, b);
    if c < -0.9999 {
        // Opposite: half turn around any axis perpendicular to a.
        let axis = norm(cross(a, if a[0].abs() < 0.9 { [1.0, 0.0, 0.0] } else { [0.0, 1.0, 0.0] }));
        let mut m = [[0.0; 3]; 3];
        for i in 0..3 {
            for j in 0..3 {
                m[i][j] = 2.0 * axis[i] * axis[j] - if i == j { 1.0 } else { 0.0 };
            }
        }
        return m;
    }
    let k = 1.0 / (1.0 + c);
    let vx = [[0.0, -v[2], v[1]], [v[2], 0.0, -v[0]], [-v[1], v[0], 0.0]];
    let vx2 = render::mul(&vx, &vx);
    let mut m = [[0.0; 3]; 3];
    for i in 0..3 {
        for j in 0..3 {
            m[i][j] = if i == j { 1.0 } else { 0.0 } + vx[i][j] + vx2[i][j] * k;
        }
    }
    m
}

/// Center and angular radius of a set of marks.
pub fn extent(strokes: &[Stroke]) -> Option<([f32; 3], f32)> {
    let mut s = [0.0f32; 3];
    let mut any = false;
    let stamps = || strokes.iter().filter(|s| !s.erase).flat_map(|s| &s.stamps);
    for st in stamps() {
        let w = st.r * st.r;
        for i in 0..3 {
            s[i] += st.dir[i] * w;
        }
        any = true;
    }
    if !any {
        return None;
    }
    let c = if s.iter().all(|v| v.abs() < 1e-9) { stamps().next()?.dir } else { norm(s) };
    let r = stamps().map(|st| angle(c, st.dir) + st.r).fold(0.0f32, f32::max);
    Some((c, r))
}

/// A flat (rectilinear) n × n grid around `frame`'s forward axis.
struct Grid {
    frame: Mat3,
    tan_half: f32,
    n: usize,
}

impl Grid {
    fn dir(&self, x: usize, y: usize) -> [f32; 3] {
        let u = ((x as f32 + 0.5) / self.n as f32 * 2.0 - 1.0) * self.tan_half;
        let v = -((y as f32 + 0.5) / self.n as f32 * 2.0 - 1.0) * self.tan_half;
        norm(render::apply(&self.frame, [u, v, 1.0]))
    }

    /// Grid pixel coordinates of a source direction (continuous, pixel centers at +0.5).
    fn to_px(frame: &Mat3, tan_half: f32, n: usize, d: [f32; 3]) -> Option<(f32, f32)> {
        let l = render::apply(&render::transpose(frame), d);
        if l[2] <= 1e-4 {
            return None;
        }
        let (u, v) = (l[0] / l[2], l[1] / l[2]);
        Some(((u / tan_half + 1.0) * 0.5 * n as f32, (1.0 - v / tan_half) * 0.5 * n as f32))
    }

    /// Rasterize marks into a boolean mask.
    fn mask(&self, strokes: &[Stroke]) -> Vec<bool> {
        let n = self.n;
        let mut m = vec![false; n * n];
        let px_per_plane = n as f32 / (2.0 * self.tan_half);
        let t = render::transpose(&self.frame);
        let stamps = strokes.iter().flat_map(|s| s.stamps.iter().map(move |stamp| (stamp, !s.erase)));
        for (st, paint) in stamps {
            let l = render::apply(&t, st.dir);
            if l[2] <= 1e-3 {
                if !paint && l[2].clamp(-1.0, 1.0).acos() < st.r + (self.tan_half * 2.0_f32.sqrt()).atan() {
                    let cr = st.r.cos();
                    for (i, marked) in m.iter_mut().enumerate() {
                        if *marked && dot(self.dir(i % n, i / n), st.dir) >= cr {
                            *marked = false;
                        }
                    }
                }
                continue;
            }
            let theta = l[2].clamp(-1.0, 1.0).acos();
            let outer = (theta + st.r).min(1.5);
            // Upper bound of the stamp's size on the plane (radial stretch of a rectilinear view).
            let half = (outer.tan() - (theta - st.r).max(0.0).tan()).max(st.r / outer.cos().powi(2)) * px_per_plane + 2.0;
            let Some((cx, cy)) = Grid::to_px(&self.frame, self.tan_half, n, st.dir) else { continue };
            let x0 = ((cx - half).floor().max(0.0)) as usize;
            let y0 = ((cy - half).floor().max(0.0)) as usize;
            let x1 = ((cx + half).ceil().min(n as f32)) as usize;
            let y1 = ((cy + half).ceil().min(n as f32)) as usize;
            let cr = st.r.cos();
            for y in y0..y1 {
                for x in x0..x1 {
                    let i = y * n + x;
                    if m[i] != paint && dot(self.dir(x, y), st.dir) >= cr {
                        m[i] = paint;
                    }
                }
            }
        }
        m
    }
}

/// City-block distance (in pixels) to the nearest `true` pixel (two-pass chamfer).
fn distance_to(mask: &[bool], w: usize, h: usize) -> Vec<f32> {
    let inf = (w + h) as f32 * 2.0;
    let mut d: Vec<f32> = mask.iter().map(|&m| if m { 0.0 } else { inf }).collect();
    let (a, b) = (1.0f32, std::f32::consts::SQRT_2);
    for y in 0..h {
        for x in 0..w {
            let i = y * w + x;
            let mut v = d[i];
            if x > 0 {
                v = v.min(d[i - 1] + a);
            }
            if y > 0 {
                v = v.min(d[i - w] + a);
                if x > 0 {
                    v = v.min(d[i - w - 1] + b);
                }
                if x + 1 < w {
                    v = v.min(d[i - w + 1] + b);
                }
            }
            d[i] = v;
        }
    }
    for y in (0..h).rev() {
        for x in (0..w).rev() {
            let i = y * w + x;
            let mut v = d[i];
            if x + 1 < w {
                v = v.min(d[i + 1] + a);
            }
            if y + 1 < h {
                v = v.min(d[i + w] + a);
                if x + 1 < w {
                    v = v.min(d[i + w + 1] + b);
                }
                if x > 0 {
                    v = v.min(d[i + w - 1] + b);
                }
            }
            d[i] = v;
        }
    }
    d
}

// ---------------------------------------------------------------------------------------------
// Making a fix

/// What a fix needs from the open panorama. Directions, so it fits any stitching of the photo.
#[derive(Clone, Debug)]
pub struct Job {
    pub method: Method,
    pub strokes: Vec<Stroke>,
    /// Clone only: target → source rotation.
    pub clone_rot: Option<Mat3>,
}

/// Compute one fix from the current (already retouched) panorama. `made_on` identifies its base.
pub fn make_patch(pano: &Pano, job: &Job, made_on: u64) -> Result<Patch, String> {
    let (center, radius) = extent(&job.strokes).ok_or("Mark the area first.")?;
    if radius.to_degrees() > MAX_AREA_DEG {
        return Err(format!("The marked area is too large ({:.0}° across). Fix it in parts of up to {:.0}°.", radius.to_degrees() * 2.0, MAX_AREA_DEG * 2.0));
    }
    let frame = frame_for(center);
    let half = match job.method {
        Method::Fill | Method::Ai | Method::AiSmall => (radius + (radius * CONTEXT_FACTOR).clamp(CONTEXT_MIN_DEG.to_radians(), CONTEXT_EXTRA_MAX_DEG.to_radians())).min(CONTEXT_MAX_DEG.to_radians()),
        Method::Clone => radius + 1.0f32.to_radians(),
    };
    let tan_half = half.tan();
    let max_px = if job.method == Method::Clone { CLONE_MAX_PX } else { FILL_MAX_PX };
    // About one panorama pixel per work pixel in the middle.
    let n = ((2.0 * tan_half * pano.px_per_rad()).ceil() as usize).clamp(64, max_px);
    let grid = Grid { frame, tan_half, n };
    let mut hole = grid.mask(&job.strokes);
    if !hole.iter().any(|&h| h) {
        return Err("The marked area is too small.".into());
    }
    let refined = job.strokes.iter().any(|s| s.erase);
    let grow = if refined { 0 } else { ((n as f32 * GROW_SHARE).round() as usize).max(2) };
    let feather = ((n as f32 * FEATHER_SHARE).round() as usize).max(2) as f32;

    let mut rgb = vec![[0.0f32; 3]; n * n];
    let mut valid = vec![true; n * n];
    match job.method {
        Method::Fill | Method::Ai | Method::AiSmall => {
            rgb.par_chunks_mut(n).zip(valid.par_chunks_mut(n)).enumerate().for_each(|(y, (row, vrow))| {
                for x in 0..n {
                    match pano.sample_rgb(grid.dir(x, y)) {
                        Some(c) => row[x] = c,
                        None => vrow[x] = false,
                    }
                }
            });
            let d = distance_to(&hole, n, n);
            for (h, dv) in hole.iter_mut().zip(&d) {
                *h = *dv <= grow as f32;
            }
            let usable: Vec<bool> = hole.iter().zip(&valid).map(|(&h, &v)| !h && v).collect();
            if let Some(model) = job.method.ai_model() {
                ai_fill(model, &mut rgb, n, &hole, &usable)?;
            } else {
                inpaint(&mut rgb, n, n, &hole, &usable)?;
            }
        }
        Method::Clone => {
            let q = job.clone_rot.ok_or("Alt+click where to copy from first.")?;
            rgb.par_chunks_mut(n).zip(valid.par_chunks_mut(n)).enumerate().for_each(|(y, (row, vrow))| {
                for x in 0..n {
                    match pano.sample_rgb(norm(render::apply(&q, grid.dir(x, y)))) {
                        Some(c) => row[x] = c,
                        None => vrow[x] = false,
                    }
                }
            });
        }
    }
    // Soft edge outside the (grown) mask.
    let d = distance_to(&hole, n, n);
    let mut alpha = vec![0u8; n * n];
    let mut reach = 0.0f32;
    for y in 0..n {
        for x in 0..n {
            let i = y * n + x;
            let a = if !valid[i] { 0.0 } else { (1.0 - d[i] / (feather + 1.0)).clamp(0.0, 1.0) };
            alpha[i] = (a * 255.0).round() as u8;
            if alpha[i] > 0 {
                reach = reach.max(angle(center, grid.dir(x, y)));
            }
        }
    }
    let rgb8: Vec<u8> = rgb.iter().flat_map(|c| [c[0].round().clamp(0.0, 255.0) as u8, c[1].round().clamp(0.0, 255.0) as u8, c[2].round().clamp(0.0, 255.0) as u8]).collect();
    Ok(Patch { method: job.method, frame, tan_half, n, rgb: rgb8, alpha, reach: reach + 0.002, job: Arc::new(job.clone()), made_on })
}

/// Square crop around the hole for the AI model: the hole's bounding box × AI_CONTEXT, inside the
/// work picture. Returns (x0, y0, side).
fn ai_crop(hole: &[bool], n: usize) -> Option<(usize, usize, usize)> {
    let (mut x0, mut y0, mut x1, mut y1) = (n, n, 0, 0);
    for y in 0..n {
        for x in 0..n {
            if hole[y * n + x] {
                x0 = x0.min(x);
                y0 = y0.min(y);
                x1 = x1.max(x + 1);
                y1 = y1.max(y + 1);
            }
        }
    }
    if x1 <= x0 {
        return None;
    }
    let side = ((((x1 - x0).max(y1 - y0)) as f32 * AI_CONTEXT).ceil() as usize).clamp(64, n);
    let cx = (x0 + x1) / 2;
    let cy = (y0 + y1) / 2;
    let sx = cx.saturating_sub(side / 2).min(n - side);
    let sy = cy.saturating_sub(side / 2).min(n - side);
    Some((sx, sy, side))
}

/// Resample a `side` × `side` region of `img` (stride `n`) to `to` × `to` (box average when shrinking,
/// bilinear when enlarging).
fn resample(img: &[[f32; 3]], n: usize, x0: usize, y0: usize, side: usize, to: usize) -> Vec<[f32; 3]> {
    let k = side as f32 / to as f32;
    let mut out = vec![[0.0f32; 3]; to * to];
    out.par_chunks_mut(to).enumerate().for_each(|(y, row)| {
        for (x, px) in row.iter_mut().enumerate() {
            if k > 1.0 {
                let (a0, a1) = ((x as f32 * k) as usize, (((x + 1) as f32 * k).ceil() as usize).min(side));
                let (b0, b1) = ((y as f32 * k) as usize, (((y + 1) as f32 * k).ceil() as usize).min(side));
                let mut acc = [0.0f32; 3];
                let mut c = 0.0;
                for yy in b0..b1.max(b0 + 1) {
                    for xx in a0..a1.max(a0 + 1) {
                        let p = img[(y0 + yy.min(side - 1)) * n + x0 + xx.min(side - 1)];
                        for i in 0..3 {
                            acc[i] += p[i];
                        }
                        c += 1.0;
                    }
                }
                *px = [acc[0] / c, acc[1] / c, acc[2] / c];
            } else {
                let fx = ((x as f32 + 0.5) * k - 0.5).clamp(0.0, (side - 1) as f32);
                let fy = ((y as f32 + 0.5) * k - 0.5).clamp(0.0, (side - 1) as f32);
                let (xa, ya) = (fx as usize, fy as usize);
                let (xb, yb) = ((xa + 1).min(side - 1), (ya + 1).min(side - 1));
                let (tx, ty) = (fx - xa as f32, fy - ya as f32);
                let g = |xx: usize, yy: usize| img[(y0 + yy) * n + x0 + xx];
                for i in 0..3 {
                    let t = g(xa, ya)[i] + (g(xb, ya)[i] - g(xa, ya)[i]) * tx;
                    let b = g(xa, yb)[i] + (g(xb, yb)[i] - g(xa, yb)[i]) * tx;
                    px[i] = t + (b - t) * ty;
                }
            }
        }
    });
    out
}

/// Pixels the model may copy from: the same source footprint the RGB sampler uses. Scattering the
/// work mask into model pixels leaves gaps when a small crop is enlarged.
fn ai_keep_mask(usable: &[bool], n: usize, x0: usize, y0: usize, side: usize, m: usize) -> Vec<bool> {
    let k = side as f32 / m as f32;
    let bounds = |i: usize| {
        if k > 1.0 {
            ((i as f32 * k) as usize, (((i + 1) as f32 * k).ceil() as usize).min(side))
        } else {
            let p = ((i as f32 + 0.5) * k - 0.5).clamp(0.0, (side - 1) as f32);
            (p.floor() as usize, p.ceil() as usize + 1)
        }
    };
    (0..m * m).map(|i| {
        let (a, b) = bounds(i % m);
        let (c, d) = bounds(i / m);
        (c..d).all(|y| (a..b).all(|x| usable[(y0 + y) * n + x0 + x]))
    }).collect()
}

fn rgb8(c: [f32; 3]) -> [u8; 3] {
    [c[0].round().clamp(0.0, 255.0) as u8, c[1].round().clamp(0.0, 255.0) as u8, c[2].round().clamp(0.0, 255.0) as u8]
}

fn rgb_f32(out: &[u8]) -> Vec<[f32; 3]> {
    out.chunks_exact(3).map(|c| [c[0] as f32, c[1] as f32, c[2] as f32]).collect()
}

/// Separable Gaussian blur with edge pixels repeated; used for the AI tile detail split.
fn gaussian_blur(src: &[[f32; 3]], w: usize, h: usize, sigma: f32) -> Vec<[f32; 3]> {
    let radius = (sigma * 3.0).ceil() as isize;
    let mut kernel = Vec::with_capacity((2 * radius + 1) as usize);
    let mut sum = 0.0f32;
    for i in -radius..=radius {
        let v = (-(i * i) as f32 / (2.0 * sigma * sigma)).exp();
        kernel.push(v);
        sum += v;
    }
    for v in &mut kernel {
        *v /= sum;
    }
    let mut tmp = vec![[0.0f32; 3]; w * h];
    for y in 0..h {
        for x in 0..w {
            let mut acc = [0.0f32; 3];
            for (j, &kv) in kernel.iter().enumerate() {
                let sx = (x as isize + j as isize - radius).clamp(0, (w - 1) as isize) as usize;
                let p = src[y * w + sx];
                for c in 0..3 {
                    acc[c] += p[c] * kv;
                }
            }
            tmp[y * w + x] = acc;
        }
    }
    let mut dst = vec![[0.0f32; 3]; w * h];
    for y in 0..h {
        for x in 0..w {
            let mut acc = [0.0f32; 3];
            for (j, &kv) in kernel.iter().enumerate() {
                let sy = (y as isize + j as isize - radius).clamp(0, (h - 1) as isize) as usize;
                let p = tmp[sy * w + x];
                for c in 0..3 {
                    acc[c] += p[c] * kv;
                }
            }
            dst[y * w + x] = acc;
        }
    }
    dst
}

/// High-frequency detail of one tile result: the model output minus its Gaussian blur.
fn high_pass_detail(out: &[u8], m: usize, sigma: f32) -> Vec<[f32; 3]> {
    let img = rgb_f32(out);
    let blur = gaussian_blur(&img, m, m, sigma);
    img.iter().zip(&blur).map(|(a, b)| [a[0] - b[0], a[1] - b[1], a[2] - b[2]]).collect()
}

/// Evenly spaced offsets of `side`-long tiles covering `[lo, hi)` inside `0..n`, keeping at least
/// `overlap` pixels shared by neighboring tiles when the span needs more than one tile.
fn ai_tile_axis(lo: usize, hi: usize, n: usize, side: usize, overlap: usize) -> Vec<usize> {
    debug_assert!(hi > lo && hi <= n && side <= n && overlap < side);
    let extent = hi - lo;
    if extent <= side {
        let center = (lo + hi) / 2;
        return vec![center.saturating_sub(side / 2).min(n - side)];
    }
    let stride = side - overlap;
    let span = extent - side;
    let count = 1 + (span + stride - 1) / stride;
    (0..count).map(|i| lo + (i * span + (count - 1) / 2) / (count - 1)).collect()
}

fn ai_tile_hole_count(hole: &[bool], n: usize, tx: usize, ty: usize, side: usize) -> usize {
    (ty..ty + side).map(|y| hole[y * n + tx..y * n + tx + side].iter().filter(|&&h| h).count()).sum()
}

fn ai_tile_grid(hole: &[bool], n: usize, side: usize, x0: usize, x1: usize, y0: usize, y1: usize, margin: usize, overlap: usize) -> Vec<(usize, usize)> {
    let lo_x = x0.saturating_sub(margin);
    let hi_x = (x1 + margin).min(n);
    let lo_y = y0.saturating_sub(margin);
    let hi_y = (y1 + margin).min(n);
    let xs = ai_tile_axis(lo_x, hi_x, n, side, overlap);
    let ys = ai_tile_axis(lo_y, hi_y, n, side, overlap);
    let mut tiles = Vec::new();
    for &ty in &ys {
        for &tx in &xs {
            if ai_tile_hole_count(hole, n, tx, ty, side) > 0 {
                tiles.push((tx, ty));
            }
        }
    }
    tiles
}

/// Native-resolution tiles covering the hole (and its margin context). If the regular grid would
/// exceed the tile budget it first drops the overlap and margin; any tiles still over budget are
/// dropped so the crop-wide pass covers those pixels.
fn ai_tile_plan(hole: &[bool], n: usize, side: usize) -> Vec<(usize, usize)> {
    let (mut x0, mut y0, mut x1, mut y1) = (n, n, 0, 0);
    let mut any = false;
    for y in 0..n {
        for x in 0..n {
            if hole[y * n + x] {
                any = true;
                x0 = x0.min(x);
                y0 = y0.min(y);
                x1 = x1.max(x + 1);
                y1 = y1.max(y + 1);
            }
        }
    }
    if !any || side > n {
        return Vec::new();
    }
    let mut tiles = ai_tile_grid(hole, n, side, x0, x1, y0, y1, AI_TILE_MARGIN, AI_TILE_OVERLAP);
    if tiles.len() > AI_MAX_TILES {
        tiles = ai_tile_grid(hole, n, side, x0, x1, y0, y1, 0, 0);
    }
    if tiles.len() > AI_MAX_TILES {
        let mut ranked: Vec<(usize, usize, usize)> = tiles.iter().map(|&(tx, ty)| (tx, ty, ai_tile_hole_count(hole, n, tx, ty, side))).collect();
        ranked.sort_by(|a, b| b.2.cmp(&a.2).then(a.1.cmp(&b.1)).then(a.0.cmp(&b.0)));
        ranked.truncate(AI_MAX_TILES);
        ranked.sort_by_key(|&(tx, ty, _)| (ty, tx));
        tiles = ranked.into_iter().map(|(tx, ty, _)| (tx, ty)).collect();
    }
    tiles
}

fn tile_weight(x: usize, y: usize, side: usize) -> f32 {
    let d = x.min(y).min(side - 1 - x).min(side - 1 - y) as f32;
    ((d + 1.0) / AI_TILE_FADE).clamp(0.02, 1.0)
}

enum AiTask {
    Global,
    Tile { tx: usize, ty: usize, input: Vec<u8>, keep: Vec<bool> },
}

/// AI fill. Small crops use one pass of the 512 × 512 model. Larger crops combine a crop-wide
/// pass (consistent color and structure across the whole hole) with native-resolution tiles: each
/// tile result contributes its high-frequency detail (the result minus a Gaussian blur) into the
/// hole, blended across overlaps. This keeps large repairs sharp instead of enlarging a single
/// 512 px result over the whole hole.
fn ai_fill_with<F>(rgb: &mut [[f32; 3]], n: usize, hole: &[bool], usable: &[bool], guard: Option<DetailGuard>, infer: &F) -> Result<(), String>
where
    F: Fn(&[u8], &[bool]) -> Result<Vec<u8>, String> + Sync,
{
    let (x0, y0, side) = ai_crop(hole, n).ok_or("The marked area is too small.")?;
    let m = crate::aimodel::SIZE;
    let small = resample(rgb, n, x0, y0, side, m);
    let keep = ai_keep_mask(usable, n, x0, y0, side, m);
    let small8: Vec<u8> = small.iter().flat_map(|c| rgb8(*c)).collect();
    #[cfg(test)]
    let external = std::env::var_os("PANO360_RETOUCH_AI_OUTPUT").map(|path| -> Result<Vec<u8>, String> {
        let im = image::open(path).map_err(|e| e.to_string())?.to_rgb8();
        if im.dimensions() != (m as u32, m as u32) {
            return Err("Comparison output must have the model input dimensions.".into());
        }
        Ok(im.into_raw())
    }).transpose()?;
    #[cfg(not(test))]
    let external: Option<Vec<u8>> = None;
    let write_global = |rgb: &mut [[f32; 3]], out: &[u8]| {
        let outf = rgb_f32(out);
        let big = resample(&outf, m, 0, 0, m, side);
        for y in 0..side {
            for x in 0..side {
                let i = (y0 + y) * n + x0 + x;
                if hole[i] {
                    rgb[i] = big[y * side + x];
                }
            }
        }
    };
    if side <= m || external.is_some() {
        let out = match external {
            Some(out) => out,
            None => infer(&small8, &keep)?,
        };
        #[cfg(test)]
        if let Some(dir) = std::env::var_os("PANO360_RETOUCH_DEBUG") {
            let d = std::path::Path::new(&dir);
            let _ = image::RgbImage::from_raw(m as u32, m as u32, small8.clone()).unwrap().save(d.join("ai_in.png"));
            let _ = image::GrayImage::from_raw(m as u32, m as u32, keep.iter().map(|&k| if k { 255 } else { 0 }).collect()).unwrap().save(d.join("ai_keep.png"));
            let _ = image::RgbImage::from_raw(m as u32, m as u32, out.clone()).unwrap().save(d.join("ai_out.png"));
        }
        write_global(rgb, &out);
        return Ok(());
    }
    let tiles = ai_tile_plan(hole, n, m);
    let mut tasks = Vec::with_capacity(tiles.len() + 1);
    tasks.push(AiTask::Global);
    for &(tx, ty) in &tiles {
        let mut input = Vec::with_capacity(m * m * 3);
        let mut keep = Vec::with_capacity(m * m);
        for y in ty..ty + m {
            for x in tx..tx + m {
                input.extend_from_slice(&rgb8(rgb[y * n + x]));
                keep.push(usable[y * n + x]);
            }
        }
        tasks.push(AiTask::Tile { tx, ty, input, keep });
    }
    let run = |task: &AiTask| -> Result<Vec<u8>, String> {
        match task {
            AiTask::Global => infer(&small8, &keep),
            AiTask::Tile { input, keep, .. } => infer(input, keep),
        }
    };
    let pool = rayon::ThreadPoolBuilder::new().num_threads(AI_MAX_THREADS).build().map_err(|e| format!("The AI worker pool could not start: {e}"))?;
    let results: Vec<Result<Vec<u8>, String>> = pool.install(|| tasks.par_iter().map(run).collect());
    let mut results = results.into_iter();
    let global_out = results.next().ok_or("internal: missing AI crop result")??;
    let big = resample(&rgb_f32(&global_out), m, 0, 0, m, side);
    let mut detail = vec![[0.0f32; 3]; n * n];
    let mut weights = vec![0.0f32; n * n];
    for (task, result) in tasks.iter().skip(1).zip(results) {
        let AiTask::Tile { tx, ty, input: tile_input, keep: tile_keep } = task else { continue };
        let (tx, ty) = (*tx, *ty);
        let out = result?;
        let mut tile_detail = high_pass_detail(&out, m, AI_DETAIL_SIGMA);
        // Guarded models: limit each detail pixel to the photo's own nearby texture strength, and
        // fade it with the distance to the tile's own context (1 = full trust).
        let trust: Option<Vec<f32>> = guard.map(|g| {
            let limits = detail_limits(tile_input, tile_keep, m, &g);
            for (d, &lim) in tile_detail.iter_mut().zip(&limits) {
                let peak = d[0].abs().max(d[1].abs()).max(d[2].abs());
                if peak > lim {
                    let k = lim / peak;
                    for c in d.iter_mut() {
                        *c *= k;
                    }
                }
            }
            distance_to(tile_keep, m, m).iter().map(|&d| ((g.zero - d) / (g.zero - g.full).max(1.0)).clamp(0.0, 1.0)).collect()
        });
        for y in 0..m {
            let iy = ty + y;
            for x in 0..m {
                let ix = tx + x;
                let i = iy * n + ix;
                if !hole[i] {
                    continue;
                }
                let w = tile_weight(x, y, m);
                weights[i] += w;
                let t = trust.as_ref().map_or(1.0, |t| t[y * m + x]);
                let d = tile_detail[y * m + x];
                for c in 0..3 {
                    detail[i][c] += d[c] * w * t;
                }
            }
        }
    }
    for y in y0..(y0 + side).min(n) {
        for x in x0..(x0 + side).min(n) {
            let i = y * n + x;
            if !hole[i] {
                continue;
            }
            let g = big[(y - y0) * side + (x - x0)];
            for c in 0..3 {
                let v = if weights[i] > 0.0 { g[c] + detail[i][c] / weights[i] } else { g[c] };
                rgb[i][c] = v.clamp(0.0, 255.0);
            }
        }
    }
    Ok(())
}

/// AI fill: prepare the shared model when native tiles will run, then fill with it.
fn ai_fill(model: crate::aimodel::Model, rgb: &mut [[f32; 3]], n: usize, hole: &[bool], usable: &[bool]) -> Result<(), String> {
    let side = ai_crop(hole, n).map(|(_, _, side)| side).unwrap_or(0);
    #[cfg(test)]
    let needs_model = side > crate::aimodel::SIZE && std::env::var_os("PANO360_RETOUCH_AI_OUTPUT").is_none();
    #[cfg(not(test))]
    let needs_model = side > crate::aimodel::SIZE;
    if needs_model {
        crate::aimodel::prepare(model)?;
    }
    let guard = (model == crate::aimodel::Model::Small).then_some(SMALL_GUARD);
    ai_fill_with(rgb, n, hole, usable, guard, &|input, keep| crate::aimodel::inpaint(model, input, keep))
}

#[inline]
fn bilerp_u8(buf: &[u8], n: usize, ch: usize, c: usize, fx: f32, fy: f32) -> f32 {
    let fx = (fx - 0.5).clamp(0.0, (n - 1) as f32);
    let fy = (fy - 0.5).clamp(0.0, (n - 1) as f32);
    let (x0, y0) = (fx as usize, fy as usize);
    let (x1, y1) = ((x0 + 1).min(n - 1), (y0 + 1).min(n - 1));
    let (tx, ty) = (fx - x0 as f32, fy - y0 as f32);
    let p = |x: usize, y: usize| buf[(y * n + x) * ch + c] as f32;
    let top = p(x0, y0) + (p(x1, y0) - p(x0, y0)) * tx;
    let bot = p(x0, y1) + (p(x1, y1) - p(x0, y1)) * tx;
    top + (bot - top) * ty
}

/// Blend fixes into one pyramid level (normally level 0, the full-resolution pixels).
pub fn apply(level: &mut Level, placement: &Placement, patches: &[Arc<Patch>]) {
    let (w, h) = (level.w, level.h);
    for p in patches {
        let center = [p.frame[0][2], p.frame[1][2], p.frame[2][2]];
        let (_, clat) = render::dir_to_lonlat(center);
        let lat_hi = (clat + p.reach).min(PI / 2.0);
        let lat_lo = (clat - p.reach).max(-PI / 2.0);
        // Rows of this level that can be touched.
        let row_of = |lat: f32| ((0.5 - lat / PI) * placement.full_h - placement.top) * h as f32 / placement.crop_h;
        let y0 = row_of(lat_hi).floor().max(0.0) as usize;
        let y1 = (row_of(lat_lo).ceil().max(0.0) as usize).min(h);
        if y0 >= y1 {
            continue;
        }
        let cos_reach = p.reach.cos();
        let t = render::transpose(&p.frame);
        level.rgb[y0 * w * 3..y1 * w * 3].par_chunks_mut(w * 3).enumerate().for_each(|(k, row)| {
            let y = y0 + k;
            let fy = (y as f32 + 0.5) * placement.crop_h / h as f32 + placement.top;
            let lat = (0.5 - fy / placement.full_h) * PI;
            for x in 0..w {
                let fx = (x as f32 + 0.5) * placement.crop_w / w as f32 + placement.left;
                let lon = (fx / placement.full_w - 0.5) * 2.0 * PI;
                let d = render::lonlat_to_dir(lon, lat);
                if dot(d, center) < cos_reach {
                    continue;
                }
                let l = render::apply(&t, d);
                if l[2] <= 1e-4 {
                    continue;
                }
                let px = (l[0] / l[2] / p.tan_half + 1.0) * 0.5 * p.n as f32;
                let py = (1.0 - l[1] / l[2] / p.tan_half) * 0.5 * p.n as f32;
                if px < 0.0 || py < 0.0 || px > p.n as f32 || py > p.n as f32 {
                    continue;
                }
                let a = bilerp_u8(&p.alpha, p.n, 1, 0, px, py) / 255.0;
                if a <= 0.002 {
                    continue;
                }
                for c in 0..3 {
                    let v = bilerp_u8(&p.rgb, p.n, 3, c, px, py);
                    let o = row[x * 3 + c] as f32;
                    row[x * 3 + c] = (o + (v - o) * a).round().clamp(0.0, 255.0) as u8;
                }
            }
        });
    }
}

/// A new panorama with `patches` blended into `base`'s full-resolution pixels.
pub fn rebuild(base: &Pano, patches: &[Arc<Patch>]) -> Pano {
    let src = &base.levels[0];
    let mut l0 = Level { w: src.w, h: src.h, rgb: src.rgb.clone() };
    apply(&mut l0, &base.placement, patches);
    Pano::new(l0, base.placement)
}

/// Blend `stack` into `base`. Fixes made on another development or stitching are made again first,
/// each on the result of those before it. An AI fix whose model is gone gets the built-in fill; one
/// that cannot be made again at all keeps its old pixels. A version in `known` is used as it is, so
/// going back gives the same pixels at once. `None` when canceled.
pub fn renew(base: &Pano, stack: &Stack, known: &[Arc<Patch>], made_on: u64, cancel: &AtomicBool) -> Option<(Pano, Stack)> {
    if stack.0.iter().all(|p| p.made_on == made_on) {
        return Some((rebuild(base, &stack.0), stack.clone()));
    }
    let src = &base.levels[0];
    // Without the smaller levels: only full-resolution pixels are read here.
    let mut work = Pano { levels: vec![Level { w: src.w, h: src.h, rgb: src.rgb.clone() }], placement: base.placement };
    let mut done = Stack::default();
    for p in stack.0.iter() {
        if cancel.load(Relaxed) {
            return None;
        }
        let again = |job: &Job| make_patch(&work, job, made_on).ok().map(|new| Arc::new(Patch { job: p.job.clone(), ..new }));
        let new = if p.made_on == made_on {
            p.clone()
        } else if let Some(k) = known.iter().find(|k| k.made_on == made_on && Arc::ptr_eq(&k.job, &p.job)) {
            k.clone()
        } else {
            let builtin = || p.job.method.ai_model().and_then(|_| again(&Job { method: Method::Fill, ..(*p.job).clone() }));
            again(&p.job).or_else(builtin).unwrap_or_else(|| p.clone())
        };
        apply(&mut work.levels[0], &base.placement, std::slice::from_ref(&new));
        done = done.with(new);
    }
    let level = work.levels.pop()?;
    Some((Pano::new(level, base.placement), done))
}

// ---------------------------------------------------------------------------------------------
// Marks overlay: a low-resolution equirectangular map of the marked area (source coordinates).

pub const MARK_MAP_W: usize = 2048;

pub struct MarkMap {
    pub w: usize,
    pub h: usize,
    pub px: Vec<u8>,
    count: usize,
}

impl Default for MarkMap {
    fn default() -> Self {
        MarkMap { w: MARK_MAP_W, h: MARK_MAP_W / 2, px: vec![0; MARK_MAP_W * MARK_MAP_W / 2], count: 0 }
    }
}

impl MarkMap {
    pub fn clear(&mut self) {
        self.px.iter_mut().for_each(|v| *v = 0);
        self.count = 0;
    }

    pub fn is_empty(&self) -> bool {
        self.count == 0
    }

    pub fn stamp(&mut self, s: &Stamp, erase: bool) {
        let (w, h) = (self.w, self.h);
        let (_, lat) = render::dir_to_lonlat(s.dir);
        let row = |lat: f32| (0.5 - lat / PI) * h as f32;
        let y0 = row((lat + s.r).min(PI / 2.0)).floor().max(0.0) as usize;
        let y1 = (row((lat - s.r).max(-PI / 2.0)).ceil() as usize).min(h);
        let cr = s.r.cos();
        for y in y0..y1 {
            let la = (0.5 - (y as f32 + 0.5) / h as f32) * PI;
            for x in 0..w {
                let lo = ((x as f32 + 0.5) / w as f32 - 0.5) * 2.0 * PI;
                let px = &mut self.px[y * w + x];
                if (*px == 0) != erase && dot(render::lonlat_to_dir(lo, la), s.dir) >= cr {
                    if erase {
                        *px = 0;
                        self.count -= 1;
                    } else {
                        *px = 255;
                        self.count += 1;
                    }
                }
            }
        }
    }

    #[inline]
    pub fn at(&self, d: [f32; 3]) -> bool {
        let (lon, lat) = render::dir_to_lonlat(d);
        let x = (((lon / (2.0 * PI) + 0.5) * self.w as f32) as usize).min(self.w - 1);
        let y = (((0.5 - lat / PI) * self.h as f32) as usize).min(self.h - 1);
        self.px[y * self.w + x] != 0
    }

    /// A see-through picture of the marks for the 360° view (same camera as the view).
    pub fn overlay(&self, w: usize, h: usize, hfov_deg: f32, dist: f32, m: &Mat3, color: eframe::egui::Color32) -> Vec<eframe::egui::Color32> {
        let tx = (hfov_deg.to_radians() / 2.0).tan();
        let ty = tx * h as f32 / w as f32;
        let mut out = vec![eframe::egui::Color32::TRANSPARENT; w * h];
        out.par_chunks_mut(w).enumerate().for_each(|(y, row)| {
            let sy = ((y as f32 + 0.5) / h as f32) * 2.0 - 1.0;
            for (x, px) in row.iter_mut().enumerate() {
                let sx = ((x as f32 + 0.5) / w as f32) * 2.0 - 1.0;
                let Some(ray) = render::camera_ray(sx * tx, -sy * ty, dist) else { continue };
                if self.at(render::apply(m, norm(ray))) {
                    *px = color;
                }
            }
        });
        out
    }
}

// ---------------------------------------------------------------------------------------------
// Content-aware fill: multi-scale patch matching with weighted voting.

struct Lv {
    w: usize,
    h: usize,
    img: Vec<[f32; 3]>,
    hole: Vec<bool>,
    usable: Vec<bool>,
}

fn downsample(l: &Lv) -> Lv {
    let (w, h) = ((l.w / 2).max(1), (l.h / 2).max(1));
    let mut img = vec![[0.0f32; 3]; w * h];
    let mut hole = vec![false; w * h];
    let mut usable = vec![false; w * h];
    for y in 0..h {
        for x in 0..w {
            let mut acc = [0.0f32; 3];
            let mut cnt = 0.0;
            let mut any_hole = false;
            let mut all_usable = true;
            for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                let (sx, sy) = ((2 * x + dx).min(l.w - 1), (2 * y + dy).min(l.h - 1));
                let i = sy * l.w + sx;
                any_hole |= l.hole[i];
                all_usable &= l.usable[i];
                if !l.hole[i] {
                    for c in 0..3 {
                        acc[c] += l.img[i][c];
                    }
                    cnt += 1.0;
                }
            }
            let i = y * w + x;
            if cnt > 0.0 {
                img[i] = [acc[0] / cnt, acc[1] / cnt, acc[2] / cnt];
            }
            hole[i] = any_hole;
            usable[i] = all_usable && !any_hole;
        }
    }
    Lv { w, h, img, hole, usable }
}

/// Patch centers whose whole patch is usable.
fn valid_sources(l: &Lv) -> Vec<bool> {
    let (w, h, r) = (l.w, l.h, PATCH_RADIUS as usize);
    // Integral image of unusable pixels.
    let mut ii = vec![0u32; (w + 1) * (h + 1)];
    for y in 0..h {
        let mut run = 0u32;
        for x in 0..w {
            run += (!l.usable[y * w + x]) as u32;
            ii[(y + 1) * (w + 1) + x + 1] = ii[y * (w + 1) + x + 1] + run;
        }
    }
    let mut v = vec![false; w * h];
    if w <= 2 * r || h <= 2 * r {
        return v;
    }
    for y in r..h - r {
        for x in r..w - r {
            let (x0, y0, x1, y1) = (x - r, y - r, x + r + 1, y + r + 1);
            let bad = ii[y1 * (w + 1) + x1] + ii[y0 * (w + 1) + x0] - ii[y0 * (w + 1) + x1] - ii[y1 * (w + 1) + x0];
            v[y * w + x] = bad == 0;
        }
    }
    v
}

/// Pixels whose patch touches the hole.
fn targets(l: &Lv) -> Vec<bool> {
    let (w, h, r) = (l.w, l.h, PATCH_RADIUS as usize);
    let mut t = vec![false; w * h];
    for y in 0..h {
        for x in 0..w {
            if l.hole[y * w + x] {
                for yy in y.saturating_sub(r)..(y + r + 1).min(h) {
                    for xx in x.saturating_sub(r)..(x + r + 1).min(w) {
                        t[yy * w + xx] = true;
                    }
                }
            }
        }
    }
    t
}

#[inline]
fn hash(mut x: u64) -> u64 {
    x ^= x >> 33;
    x = x.wrapping_mul(0xff51afd7ed558ccd);
    x ^= x >> 33;
    x = x.wrapping_mul(0xc4ceb9fe1a85ec53);
    x ^ (x >> 33)
}

/// Sum of squared differences between the patches at p and q (q is a valid source).
#[inline]
fn patch_dist(img: &[[f32; 3]], w: usize, h: usize, p: usize, q: usize, best: f32) -> f32 {
    let r = PATCH_RADIUS;
    let (px, py) = ((p % w) as i32, (p / w) as i32);
    let (qx, qy) = ((q % w) as i32, (q / w) as i32);
    let mut s = 0.0f32;
    let mut cnt = 0u32;
    for dy in -r..=r {
        let y = py + dy;
        if y < 0 || y >= h as i32 {
            continue;
        }
        let prow = y as usize * w;
        let qrow = (qy + dy) as usize * w;
        for dx in -r..=r {
            let x = px + dx;
            if x < 0 || x >= w as i32 {
                continue;
            }
            let a = img[prow + x as usize];
            let b = img[qrow + (qx + dx) as usize];
            let (d0, d1, d2) = (a[0] - b[0], a[1] - b[1], a[2] - b[2]);
            s += d0 * d0 + d1 * d1 + d2 * d2;
            cnt += 1;
        }
        if s >= best {
            return f32::MAX;
        }
    }
    // Patches cut by the picture edge are scaled to a full patch.
    let full = ((2 * r + 1) * (2 * r + 1)) as f32;
    s * full / cnt.max(1) as f32
}

/// Fill the `hole` pixels of `img` from the `usable` ones.
pub fn inpaint(img: &mut [[f32; 3]], w: usize, h: usize, hole: &[bool], usable: &[bool]) -> Result<(), String> {
    let mut levels = vec![Lv { w, h, img: img.to_vec(), hole: hole.to_vec(), usable: usable.to_vec() }];
    loop {
        let l = levels.last().unwrap();
        if l.w.min(l.h) / 2 < 40 {
            break;
        }
        let next = downsample(l);
        if valid_sources(&next).iter().filter(|&&v| v).count() < 300 {
            break;
        }
        levels.push(next);
    }
    let top = levels.len() - 1;

    // Coarsest level: fill the hole ring by ring from its edge (onion peel). Each pixel takes the
    // center of the source patch that best matches its already known neighbors, so the start
    // already carries texture instead of a smooth blur.
    {
        let l = &mut levels[top];
        let (w, h) = (l.w, l.h);
        let valid = valid_sources(l);
        let sources: Vec<usize> = valid.iter().enumerate().filter(|(_, &v)| v).map(|(i, _)| i).collect();
        if sources.is_empty() {
            return Err("Not enough picture around the marked area to fill it from.".into());
        }
        let mut known: Vec<bool> = l.hole.iter().map(|&x| !x).collect();
        let r = PATCH_RADIUS;
        loop {
            let frontier: Vec<usize> = (0..w * h)
                .filter(|&i| {
                    if known[i] {
                        return false;
                    }
                    let (x, y) = ((i % w) as i32, (i / w) as i32);
                    [(-1i32, 0i32), (1, 0), (0, -1), (0, 1), (-1, -1), (1, 1), (-1, 1), (1, -1)].iter().any(|(dx, dy)| {
                        let (xx, yy) = (x + dx, y + dy);
                        xx >= 0 && yy >= 0 && xx < w as i32 && yy < h as i32 && known[yy as usize * w + xx as usize]
                    })
                })
                .collect();
            if frontier.is_empty() {
                break;
            }
            let img = &l.img;
            let kn = &known;
            let picks: Vec<(usize, [f32; 3])> = frontier
                .par_iter()
                .map(|&p| {
                    let (px, py) = ((p % w) as i32, (p / w) as i32);
                    let mut offs = Vec::with_capacity(49);
                    for dy in -r..=r {
                        for dx in -r..=r {
                            let (x, y) = (px + dx, py + dy);
                            if x >= 0 && y >= 0 && x < w as i32 && y < h as i32 && kn[y as usize * w + x as usize] {
                                offs.push((dx, dy, img[y as usize * w + x as usize]));
                            }
                        }
                    }
                    let (mut best, mut bq) = (f32::MAX, sources[0]);
                    for &q in &sources {
                        let (qx, qy) = ((q % w) as i32, (q / w) as i32);
                        let mut s = 0.0;
                        for &(dx, dy, a) in &offs {
                            let b = img[(qy + dy) as usize * w + (qx + dx) as usize];
                            s += (a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2);
                            if s >= best {
                                break;
                            }
                        }
                        if s < best {
                            best = s;
                            bq = q;
                        }
                    }
                    (p, img[bq])
                })
                .collect();
            for (p, c) in picks {
                l.img[p] = c;
                known[p] = true;
            }
        }
    }

    let mut prev_nnf: Option<(usize, usize, Vec<u32>)> = None;
    for li in (0..=top).rev() {
        let l = &mut levels[li];
        let (w, h) = (l.w, l.h);
        let valid = valid_sources(l);
        let sources: Vec<u32> = valid.iter().enumerate().filter(|(_, &v)| v).map(|(i, _)| i as u32).collect();
        if sources.is_empty() {
            return Err("Not enough picture around the marked area to fill it from.".into());
        }
        let tset = targets(l);
        let tlist: Vec<usize> = tset.iter().enumerate().filter(|(_, &t)| t).map(|(i, _)| i).collect();
        let holes: Vec<usize> = l.hole.iter().enumerate().filter(|(_, &v)| v).map(|(i, _)| i).collect();
        let pick = |seed: u64| sources[(hash(seed) % sources.len() as u64) as usize];

        // Start: upsample the coarser match (and its picture) or start at random.
        let mut nnf = vec![u32::MAX; w * h];
        if let Some((cw, ch, cn)) = &prev_nnf {
            for &p in &tlist {
                let (x, y) = (p % w, p / w);
                let (cx, cy) = ((x / 2).min(cw - 1), (y / 2).min(ch - 1));
                let cq = cn[cy * cw + cx];
                let mut q = u32::MAX;
                if cq != u32::MAX {
                    let (qx, qy) = ((cq as usize % cw) * 2 + (x & 1), (cq as usize / cw) * 2 + (y & 1));
                    if qx < w && qy < h && valid[qy * w + qx] {
                        q = (qy * w + qx) as u32;
                    }
                }
                nnf[p] = if q == u32::MAX { pick(p as u64 ^ 0x9e37) } else { q };
            }
        } else {
            for &p in &tlist {
                nnf[p] = pick(p as u64);
            }
        }
        if li < top {
            // Picture: the coarser result, upsampled into the hole.
            let coarse = &levels[li + 1];
            let (cw, ch) = (coarse.w, coarse.h);
            let up: Vec<(usize, [f32; 3])> = holes
                .iter()
                .map(|&i| {
                    let (x, y) = (i % w, i / w);
                    let fx = ((x as f32 + 0.5) / 2.0 - 0.5).clamp(0.0, (cw - 1) as f32);
                    let fy = ((y as f32 + 0.5) / 2.0 - 0.5).clamp(0.0, (ch - 1) as f32);
                    let (x0, y0) = (fx as usize, fy as usize);
                    let (x1, y1) = ((x0 + 1).min(cw - 1), (y0 + 1).min(ch - 1));
                    let (tx, ty) = (fx - x0 as f32, fy - y0 as f32);
                    let g = |xx: usize, yy: usize| coarse.img[yy * cw + xx];
                    let mut c = [0.0; 3];
                    for k in 0..3 {
                        let top = g(x0, y0)[k] + (g(x1, y0)[k] - g(x0, y0)[k]) * tx;
                        let bot = g(x0, y1)[k] + (g(x1, y1)[k] - g(x0, y1)[k]) * tx;
                        c[k] = top + (bot - top) * ty;
                    }
                    (i, c)
                })
                .collect();
            let l = &mut levels[li];
            for (i, c) in up {
                l.img[i] = c;
            }
        }
        let l = &mut levels[li];

        let em_iters = if li == top {
8
        } else if li == 0 {
            4
        } else {
            5
        };
        let mut dist = vec![f32::MAX; w * h];
        for em in 0..em_iters {
            // Distances of the current matches on the current picture.
            {
                let img = &l.img;
                let d: Vec<(usize, f32)> = tlist.par_iter().map(|&p| (p, patch_dist(img, w, h, p, nnf[p] as usize, f32::MAX))).collect();
                for (p, v) in d {
                    dist[p] = v;
                }
            }
            // A finer level first rebuilds its picture through the matches carried over from the
            // coarser one (sharp source texture), then refines them.
            let pm_iters = if em == 0 && li < top { 0 } else if em <= 1 { 3 } else { 2 };
            // Patch matching in scanline order (good matches travel along to the next pixel, which
            // keeps neighboring pixels copying from neighboring places), alternating direction.
            // Horizontal strips run in parallel; neighbors across a strip edge are read as they are.
            {
                let nn: Vec<AtomicU32> = nnf.iter().map(|&v| AtomicU32::new(v)).collect();
                let dd: Vec<AtomicU32> = dist.iter().map(|d| AtomicU32::new(d.to_bits())).collect();
                let img = &l.img;
                let tset = &tset;
                const STRIP: usize = 16;
                for it in 0..pm_iters {
                    let fwd = it % 2 == 0;
                    let s: i64 = if fwd { 1 } else { -1 };
                    (0..h.div_ceil(STRIP)).into_par_iter().for_each(|si| {
                        let y0 = si * STRIP;
                        let y1 = ((si + 1) * STRIP).min(h);
                        for k in 0..(y1 - y0) {
                            let y = if fwd { y0 + k } else { y1 - 1 - k };
                            for j in 0..w {
                                let x = if fwd { j } else { w - 1 - j };
                                let p = y * w + x;
                                if !tset[p] {
                                    continue;
                                }
                                let mut bq = nn[p].load(Relaxed);
                                let mut bd = f32::from_bits(dd[p].load(Relaxed));
                                let try_q = |q: u32, bq: &mut u32, bd: &mut f32| {
                                    if q != *bq && valid[q as usize] {
                                        let d = patch_dist(img, w, h, p, q as usize, *bd);
                                        if d < *bd {
                                            *bd = d;
                                            *bq = q;
                                        }
                                    }
                                };
                                let (px, py) = (x as i64, y as i64);
                                for (dx, dy) in [(-s, 0i64), (0, -s)] {
                                    let (nx, ny) = (px + dx, py + dy);
                                    if nx < 0 || ny < 0 || nx >= w as i64 || ny >= h as i64 {
                                        continue;
                                    }
                                    let nq = nn[ny as usize * w + nx as usize].load(Relaxed);
                                    if nq == u32::MAX {
                                        continue;
                                    }
                                    let (qx, qy) = ((nq as usize % w) as i64 - dx, (nq as usize / w) as i64 - dy);
                                    if qx < 0 || qy < 0 || qx >= w as i64 || qy >= h as i64 {
                                        continue;
                                    }
                                    try_q((qy * w as i64 + qx) as u32, &mut bq, &mut bd);
                                }
                                // Random search around the best match, shrinking the radius.
                                let mut radius = w.max(h) as i64;
                                let mut k2 = 0u64;
                                while radius >= 1 {
                                    let r = hash((p as u64) << 20 ^ (it as u64) << 12 ^ (em as u64) << 8 ^ (li as u64) << 4 ^ k2);
                                    let (cx, cy) = ((bq as usize % w) as i64, (bq as usize / w) as i64);
                                    let rx = cx + (r % (2 * radius as u64 + 1)) as i64 - radius;
                                    let ry = cy + ((r >> 32) % (2 * radius as u64 + 1)) as i64 - radius;
                                    if rx >= 0 && ry >= 0 && rx < w as i64 && ry < h as i64 {
                                        try_q((ry * w as i64 + rx) as u32, &mut bq, &mut bd);
                                    }
                                    radius /= 2;
                                    k2 += 1;
                                }
                                nn[p].store(bq, Relaxed);
                                dd[p].store(bd.to_bits(), Relaxed);
                            }
                        }
                    });
                }
                for (i, v) in nn.iter().enumerate() {
                    nnf[i] = v.load(Relaxed);
                    dist[i] = f32::from_bits(dd[i].load(Relaxed));
                }
            }
            // Voting: every patch that covers a hole pixel proposes its source color, weighted by
            // how well the patch matches (only the better matches count much, which keeps texture).
            let mut ds: Vec<f32> = tlist.iter().map(|&p| dist[p]).filter(|d| d.is_finite() && *d < f32::MAX).collect();
            let q = if li == 0 && em + 1 == em_iters { VOTE_SHARP_FINAL } else { VOTE_SHARP };
            let sigma2 = if ds.is_empty() {
                1.0
            } else {
                let k = ((ds.len() - 1) as f32 * q) as usize;
                ds.select_nth_unstable_by(k, |a, b| a.partial_cmp(b).unwrap());
                ds[k].max(1.0)
            };
            let img = &l.img;
            let r = PATCH_RADIUS as i64;
            let voted: Vec<(usize, [f32; 3])> = holes
                .par_iter()
                .map(|&i| {
                    let (x, y) = ((i % w) as i64, (i / w) as i64);
                    let mut acc = [0.0f64; 3];
                    let mut ws = 0.0f64;
                    for oy in -r..=r {
                        for ox in -r..=r {
                            let (px, py) = (x - ox, y - oy);
                            if px < 0 || py < 0 || px >= w as i64 || py >= h as i64 {
                                continue;
                            }
                            let p = py as usize * w + px as usize;
                            let q = nnf[p];
                            if q == u32::MAX {
                                continue;
                            }
                            let (sx, sy) = ((q as usize % w) as i64 + ox, (q as usize / w) as i64 + oy);
                            let s = img[sy as usize * w + sx as usize];
                            let wt = (-(dist[p] as f64) / (2.0 * sigma2 as f64)).exp().max(1e-12);
                            for c in 0..3 {
                                acc[c] += s[c] as f64 * wt;
                            }
                            ws += wt;
                        }
                    }
                    if ws > 0.0 {
                        (i, [(acc[0] / ws) as f32, (acc[1] / ws) as f32, (acc[2] / ws) as f32])
                    } else {
                        (i, img[i])
                    }
                })
                .collect();
            for (i, c) in voted {
                l.img[i] = c;
            }
        }
        #[cfg(test)]
        if let Some(dir) = std::env::var_os("PANO360_RETOUCH_DEBUG") {
            let px: Vec<u8> = l.img.iter().flat_map(|c| [c[0] as u8, c[1] as u8, c[2] as u8]).collect();
            let _ = image::RgbImage::from_raw(w as u32, h as u32, px).unwrap().save(std::path::Path::new(&dir).join(format!("level{li}.png")));
        }
        prev_nnf = Some((w, h, nnf));
    }
    for (i, &hl) in hole.iter().enumerate() {
        if hl {
            img[i] = levels[0].img[i];
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;

    fn pano_from(w: usize, f: impl Fn(usize, usize) -> [u8; 3]) -> Pano {
        let h = w / 2;
        let rgb: Vec<u8> = (0..w * h).flat_map(|i| f(i % w, i / w)).collect();
        let placement = Placement { full_w: w as f32, full_h: h as f32, left: 0.0, top: 0.0, crop_w: w as f32, crop_h: h as f32 };
        Pano::new(Level { w, h, rgb }, placement)
    }

    #[test]
    fn rotation_between_maps_a_to_b() {
        let a = norm([0.3, -0.9, 0.2]);
        let b = norm([-0.5, -0.7, 0.4]);
        let m = rotation_between(a, b);
        let r = render::apply(&m, a);
        assert!(angle(r, b) < 1e-4);
    }

    #[test]
    fn fixes_are_made_again_on_another_stitching() {
        // The same scene in two brightnesses with a black spot: each fix must take its surroundings
        // from the picture it is shown on.
        let (w, h) = (1024usize, 512usize);
        let spot = |v: u8| {
            let mut rgb = vec![v; w * h * 3];
            for y in 246..266 {
                for x in 502..522 {
                    rgb[(y * w + x) * 3..][..3].fill(0);
                }
            }
            let placement = Placement { full_w: w as f32, full_h: h as f32, left: 0.0, top: 0.0, crop_w: w as f32, crop_h: h as f32 };
            Pano::new(Level { w, h, rgb }, placement)
        };
        let (a, b, go) = (spot(90), spot(180), AtomicBool::new(false));
        let job = |method| Job { method, strokes: vec![vec![Stamp { dir: render::lonlat_to_dir(0.0, 0.0), r: 6.0f32.to_radians() }].into()], clone_rot: None };
        let first = Arc::new(make_patch(&a, &job(Method::Fill), 1).unwrap());
        let turn = rotation_between(render::lonlat_to_dir(0.0, 0.0), render::lonlat_to_dir(0.5, 0.0));
        let second = Arc::new(make_patch(&a, &Job { clone_rot: Some(turn), ..job(Method::Clone) }, 1).unwrap());
        let old = Stack::default().with(first.clone()).with(second);
        let middle = |p: &Pano| p.levels[0].rgb[(256 * w + 512) * 3];

        let (same, kept) = renew(&a, &old, &[], 1, &go).unwrap();
        assert!(kept == old && middle(&same).abs_diff(90) < 3);
        let (pano, new) = renew(&b, &old, &[], 2, &go).unwrap();
        assert!(middle(&pano).abs_diff(180) < 3, "{}", middle(&pano));
        assert!(new.len() == 2 && new.0.iter().all(|p| p.made_on == 2) && new.0[1].method == Method::Clone);
        // Going back gives the first fixes and pixels again.
        let (back, first_again) = renew(&a, &new, &old.0, 1, &go).unwrap();
        assert!(first_again == old);
        assert!(back.levels[0].rgb == same.levels[0].rgb);
        // Other steps that share a fix follow; the rest stays.
        let one = Stack::default().with(first);
        assert!(Arc::ptr_eq(&one.remapped(&old, &new).0[0], &new.0[0]));
        assert!(new.remapped(&old, &one) == new);
        assert!(renew(&b, &old, &[], 2, &AtomicBool::new(true)).is_none());
    }

    #[test]
    fn stack_compares_by_identity() {
        let p = Arc::new(Patch { method: Method::Fill, frame: frame_for([0.0, -1.0, 0.0]), tan_half: 0.5, n: 2, rgb: vec![0; 12], alpha: vec![0; 4], reach: 0.1, job: Arc::new(Job { method: Method::Fill, strokes: vec![], clone_rot: None }), made_on: 0 });
        let a = Stack::default().with(p.clone());
        let b = Stack::default().with(p);
        assert!(a == b);
        assert!(a != Stack::default());
    }

    #[test]
    fn inpaint_rebuilds_stripes() {
        // Vertical stripes with a square hole: the fill should continue the stripe pattern.
        let (w, h) = (96usize, 96usize);
        let color = |x: usize| if (x / 6) % 2 == 0 { [200.0f32, 40.0, 40.0] } else { [30.0, 30.0, 180.0] };
        let mut img: Vec<[f32; 3]> = (0..w * h).map(|i| color(i % w)).collect();
        let hole: Vec<bool> = (0..w * h).map(|i| (36..60).contains(&(i % w)) && (36..60).contains(&(i / w))).collect();
        for (i, &hl) in hole.iter().enumerate() {
            if hl {
                img[i] = [0.0, 255.0, 0.0];
            }
        }
        let usable: Vec<bool> = hole.iter().map(|&x| !x).collect();
        inpaint(&mut img, w, h, &hole, &usable).unwrap();
        let mut err = 0.0;
        let mut n = 0.0;
        for i in 0..w * h {
            if hole[i] {
                let want = color(i % w);
                // A shift of the stripes by whole periods is fine; compare against both phases.
                let alt = color(i % w + 6);
                let d = |a: [f32; 3], b: [f32; 3]| (a[0] - b[0]).abs() + (a[1] - b[1]).abs() + (a[2] - b[2]).abs();
                err += d(img[i], want).min(d(img[i], alt));
                n += 1.0;
                assert!(img[i][1] < 120.0, "green hole color left at {i}: {:?}", img[i]);
            }
        }
        // Mostly in phase: the mean error stays well below the stripe contrast (~480).
        let m = err / n;
        let in_phase: f32 = (0..w * h).filter(|&i| hole[i]).map(|i| {
            let want = color(i % w);
            (img[i][0] - want[0]).abs() + (img[i][1] - want[1]).abs() + (img[i][2] - want[2]).abs()
        }).sum::<f32>() / n;
        assert!(m < 120.0 && in_phase < 200.0, "mean error {m}, in phase {in_phase}");
    }

    #[test]
    fn nadir_fill_removes_a_dark_disk_and_keeps_the_rest() {
        let w = 1024;
        let h = w / 2;
        let pano = pano_from(w, |x, y| {
            let t = y as f32 / h as f32;
            if t > 0.94 {
                [40, 40, 40]
            } else if t > 0.5 {
                let c = ((x * 64 / w) + (y * 32 / h)) % 2 == 0;
                if c { [110, 120, 70] } else { [88, 96, 56] }
            } else {
                [120, 170, 235]
            }
        });
        let job = Job { method: Method::Fill, strokes: vec![vec![Stamp { dir: [0.0, -1.0, 0.0], r: 15f32.to_radians() }].into()], clone_rot: None };
        let patch = make_patch(&pano, &job, 0).unwrap();
        let out = rebuild(&pano, &[Arc::new(patch)]);
        let l = &out.levels[0];
        // Nadir rows are no longer dark.
        let mut s = 0.0;
        let mut n = 0.0;
        for y in h - 12..h {
            for x in 0..w {
                s += l.rgb[(y * w + x) * 3 + 1] as f32;
                n += 1.0;
            }
        }
        assert!(s / n > 80.0, "nadir mean green {}", s / n);
        // Far from the patch nothing changes.
        let cut = h / 2 + h / 8;
        assert_eq!(&l.rgb[..cut * w * 3], &pano.levels[0].rgb[..cut * w * 3]);
    }

    #[test]
    fn clone_copies_from_the_source_direction() {
        let w = 512;
        let pano = pano_from(w, |x, _| if x < w / 2 { [255, 0, 0] } else { [0, 0, 255] });
        // Target left of the seam (red), source on the blue half.
        let t = render::lonlat_to_dir(-0.6, 0.0);
        let s = render::lonlat_to_dir(0.6, 0.0);
        let job = Job { method: Method::Clone, strokes: vec![vec![Stamp { dir: t, r: 0.1 }].into()], clone_rot: Some(rotation_between(t, s)) };
        let patch = make_patch(&pano, &job, 0).unwrap();
        let out = rebuild(&pano, &[Arc::new(patch)]);
        let (lon, _) = (-0.6f32, 0.0f32);
        let x = ((lon / (2.0 * PI) + 0.5) * w as f32) as usize;
        let y = w / 4;
        let i = (y * w + x) * 3;
        assert!(out.levels[0].rgb[i + 2] > 200 && out.levels[0].rgb[i] < 50, "{:?}", &out.levels[0].rgb[i..i + 3]);
    }

    /// Manual check on a real photo: `PANO360_RETOUCH_SAMPLE=photo.jpg cargo test --release
    /// real_nadir -- --ignored --nocapture` writes the filled panorama to `shots/`.
    #[test]
    #[ignore]
    fn real_nadir_fill() {
        let Some(p) = std::env::var_os("PANO360_RETOUCH_SAMPLE") else { return };
        let img = image::open(&p).unwrap().to_rgb8();
        let (w, h) = (img.width() as usize, img.height() as usize);
        let placement = Placement { full_w: w as f32, full_h: h as f32, left: 0.0, top: 0.0, crop_w: w as f32, crop_h: h as f32 };
        let pano = Pano::new(Level { w, h, rgb: img.into_raw() }, placement);
        let deg: f32 = std::env::var("PANO360_RETOUCH_DEG").ok().and_then(|v| v.parse().ok()).unwrap_or(20.0);
        let job = Job { method: Method::Fill, strokes: vec![vec![Stamp { dir: [0.0, -1.0, 0.0], r: deg.to_radians() }].into()], clone_rot: None };
        let t0 = std::time::Instant::now();
        let patch = make_patch(&pano, &job, 0).unwrap();
        let t1 = t0.elapsed();
        let out = rebuild(&pano, &[Arc::new(patch)]);
        println!("fill {:.2} s, total {:.2} s", t1.as_secs_f32(), t0.elapsed().as_secs_f32());
        let l = &out.levels[0];
        std::fs::create_dir_all("shots").unwrap();
        image::RgbImage::from_raw(l.w as u32, l.h as u32, l.rgb.clone()).unwrap().save("shots/retouch-sample.jpg").unwrap();
    }


    /// Manual comparison on a real photo: marks given in a straight-down 110° view of 700 px
    /// (`PANO360_RETOUCH_MARKS="x,y,r_deg;..."`), method from `PANO360_RETOUCH_METHOD` (fill/ai/small).
    #[test]
    #[ignore]
    fn real_marks_fill() {
        let Some(p) = std::env::var_os("PANO360_RETOUCH_SAMPLE") else { return };
        let marks = std::env::var("PANO360_RETOUCH_MARKS").unwrap_or_default();
        let method = match std::env::var("PANO360_RETOUCH_METHOD").as_deref() {
            Ok("ai") => Method::Ai,
            Ok("small") => Method::AiSmall,
            _ => Method::Fill,
        };
        let img = image::open(&p).unwrap().to_rgb8();
        let (w, h) = (img.width() as usize, img.height() as usize);
        let placement = Placement { full_w: w as f32, full_h: h as f32, left: 0.0, top: 0.0, crop_w: w as f32, crop_h: h as f32 };
        let pano = Pano::new(Level { w, h, rgb: img.into_raw() }, placement);
        let t = 55f32.to_radians().tan();
        let stamps: Vec<Stamp> = marks
            .split(';')
            .filter(|m| !m.is_empty())
            .map(|m| {
                let v: Vec<f32> = m.split(',').map(|x| x.trim().parse().unwrap()).collect();
                let u = -t + 2.0 * t * v[0] / 699.0;
                let z = t - 2.0 * t * v[1] / 699.0;
                Stamp { dir: norm([u, -1.0, z]), r: v[2].to_radians() }
            })
            .collect();
        let job = Job { method, strokes: vec![stamps.into()], clone_rot: None };
        let t0 = std::time::Instant::now();
        let patch = make_patch(&pano, &job, 0).unwrap();
        println!("{method:?} {:.2} s", t0.elapsed().as_secs_f32());
        let out = rebuild(&pano, &[Arc::new(patch)]);
        let l = &out.levels[0];
        std::fs::create_dir_all("shots").unwrap();
        image::RgbImage::from_raw(l.w as u32, l.h as u32, l.rgb.clone()).unwrap().save(format!("shots/retouch-{method:?}.jpg")).unwrap();
    }


    /// Manual comparison on a flat picture with a hole mask (`PANO360_FLAT_IMG`, `PANO360_FLAT_HOLE`).
    #[test]
    #[ignore]
    fn flat_fill_compare() {
        let (Some(ip), Some(hp)) = (std::env::var_os("PANO360_FLAT_IMG"), std::env::var_os("PANO360_FLAT_HOLE")) else { return };
        let im = image::open(ip).unwrap().to_rgb8();
        let hm = image::open(hp).unwrap().to_luma8();
        let (w, h) = (im.width() as usize, im.height() as usize);
        let n = w.max(h);
        let mut rgb = vec![[0.0f32; 3]; n * n];
        let mut hole = vec![false; n * n];
        let mut usable = vec![false; n * n];
        for y in 0..h {
            for x in 0..w {
                let p = im.get_pixel(x as u32, y as u32);
                rgb[y * n + x] = [p[0] as f32, p[1] as f32, p[2] as f32];
                hole[y * n + x] = hm.get_pixel(x as u32, y as u32)[0] > 127;
                usable[y * n + x] = !hole[y * n + x];
            }
        }
        for (name, ai) in [("fill", None), ("ai", Some(crate::aimodel::Model::Lama)), ("small", Some(crate::aimodel::Model::Small))] {
            let mut r = rgb.clone();
            let t0 = std::time::Instant::now();
            if let Some(model) = ai {
                if !crate::aimodel::installed(model) {
                    continue;
                }
                ai_fill(model, &mut r, n, &hole, &usable).unwrap();
            } else {
                inpaint(&mut r, n, n, &hole, &usable).unwrap();
            }
            println!("{name} {:.2} s", t0.elapsed().as_secs_f32());
            let out: Vec<u8> = (0..h).flat_map(|y| (0..w).map(move |x| (y, x))).flat_map(|(y, x)| r[y * n + x].map(|v| v.round().clamp(0.0, 255.0) as u8)).collect();
            std::fs::create_dir_all("shots").unwrap();
            image::RgbImage::from_raw(w as u32, h as u32, out).unwrap().save(format!("shots/flat-{name}.png")).unwrap();
        }
    }


    #[test]
    fn eraser_and_repaint_match_the_overlay_at_the_seam_and_nadir() {
        for dir in [[0.0, 0.0, -1.0], [0.0, -1.0, 0.0]] {
            let brush = Stroke::from(vec![Stamp { dir, r: 0.2 }]);
            let erase = Stroke { stamps: vec![Stamp { dir, r: 0.1 }], erase: true };
            let repaint = Stroke::from(vec![Stamp { dir, r: 0.025 }]);
            let grid = Grid { frame: frame_for(dir), tan_half: 0.3, n: 101 };
            let mut overlay = MarkMap::default();
            let mut strokes = Vec::new();
            for (stroke, expected) in [(brush, true), (erase, false), (repaint, true)] {
                for stamp in &stroke.stamps {
                    overlay.stamp(stamp, stroke.erase);
                }
                strokes.push(stroke);
                let mask = grid.mask(&strokes);
                assert_eq!(mask[50 * 101 + 50], expected);
                assert_eq!(overlay.at(dir), expected);
                assert!(mask[50 * 101 + 75]);
                assert!(overlay.at(grid.dir(75, 50)));
            }
        }
    }

    fn rect_hole(n: usize, x0: usize, x1: usize, y0: usize, y1: usize) -> Vec<bool> {
        (0..n * n).map(|i| (x0..x1).contains(&(i % n)) && (y0..y1).contains(&(i / n))).collect()
    }

    #[test]
    fn ai_tiles_cover_the_hole_inside_bounds() {
        let n = 778;
        let side = crate::aimodel::SIZE;
        // Large hole, like a person with a shadow: four overlapping tiles.
        let hole = rect_hole(n, 152, 681, 92, 761);
        let tiles = ai_tile_plan(&hole, n, side);
        assert_eq!(tiles.len(), 4, "tiles: {tiles:?}");
        for &(tx, ty) in &tiles {
            assert!(tx + side <= n && ty + side <= n);
            assert!(ai_tile_hole_count(&hole, n, tx, ty, side) > 0);
        }
        for y in 0..n {
            for x in 0..n {
                if hole[y * n + x] {
                    assert!(tiles.iter().any(|&(tx, ty)| (tx..tx + side).contains(&x) && (ty..ty + side).contains(&y)), "hole pixel {x},{y} not tiled");
                }
            }
        }
        // A small hole gets one tile with context around it.
        let small = rect_hole(n, 300, 400, 300, 400);
        let one = ai_tile_plan(&small, n, side);
        assert_eq!(one.len(), 1);
        let (tx, ty) = one[0];
        assert!(tx <= 300 - AI_TILE_MARGIN.min(300) && tx + side >= 400);
        assert!(ty <= 300 - AI_TILE_MARGIN.min(300) && ty + side >= 400);
        // A huge hole falls back to the minimal grid, capped at the tile budget.
        let huge = rect_hole(1600, 0, 1600, 0, 1600);
        let capped = ai_tile_plan(&huge, 1600, side);
        assert_eq!(capped.len(), AI_MAX_TILES);
        for &(tx, ty) in &capped {
            assert!(tx + side <= 1600 && ty + side <= 1600);
        }
        assert!(ai_tile_plan(&vec![false; n * n], n, side).is_empty());
    }

    #[test]
    fn ai_detail_split_keeps_texture_and_drops_the_gradient() {
        let m = 64;
        let mut tile = vec![0u8; m * m * 3];
        for y in 0..m {
            for x in 0..m {
                let smooth = 60.0 + 80.0 * (x + y) as f32 / (2 * m) as f32;
                let check = if (x / 3 + y / 3) % 2 == 0 { 20.0 } else { -20.0 };
                let v = (smooth + check).round() as u8;
                tile[(y * m + x) * 3..(y * m + x) * 3 + 3].copy_from_slice(&[v, v, v]);
            }
        }
        let detail = high_pass_detail(&tile, m, AI_DETAIL_SIGMA);
        let mut max_err = 0.0f32;
        let mut mean = 0.0f32;
        for y in 2..m - 2 {
            for x in 2..m - 2 {
                let check = if (x / 3 + y / 3) % 2 == 0 { 20.0 } else { -20.0 };
                max_err = max_err.max((detail[y * m + x][0] - check).abs());
                mean += detail[y * m + x][0];
            }
        }
        mean /= ((m - 4) * (m - 4)) as f32;
        assert!(max_err < 8.0, "detail error {max_err}");
        assert!(mean.abs() < 1.0, "detail mean {mean}");
    }

    #[test]
    fn ai_fill_large_hole_runs_global_and_native_tiles() {
        let n = 800;
        let hole = rect_hole(n, 150, 650, 200, 600);
        let usable: Vec<bool> = hole.iter().map(|&h| !h).collect();
        let original = [11.0f32, 22.0, 33.0];
        let tiles = ai_tile_plan(&hole, n, crate::aimodel::SIZE);
        assert!(tiles.len() >= 2, "expected native tiles, got {tiles:?}");
        let calls = AtomicUsize::new(0);
        let mut rgb = vec![original; n * n];
        let fake = |input: &[u8], keep: &[bool]| -> Result<Vec<u8>, String> {
            assert_eq!(input.len(), 512 * 512 * 3);
            assert_eq!(keep.len(), 512 * 512);
            calls.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            Ok(vec![128u8; 512 * 512 * 3])
        };
        ai_fill_with(&mut rgb, n, &hole, &usable, None, &fake).unwrap();
        assert_eq!(calls.load(std::sync::atomic::Ordering::Relaxed), 1 + tiles.len());
        for i in 0..n * n {
            if hole[i] {
                assert!((rgb[i][0] - 128.0).abs() <= 1.0 && (rgb[i][1] - 128.0).abs() <= 1.0, "pixel {i}: {:?}", rgb[i]);
            } else {
                assert_eq!(rgb[i], original);
            }
        }
    }

    #[test]
    fn ai_fill_large_hole_adds_sharp_tile_detail() {
        let n = 800;
        let hole = rect_hole(n, 150, 650, 200, 600);
        let usable: Vec<bool> = hole.iter().map(|&h| !h).collect();
        let mut rgb = vec![[10.0f32, 20.0, 30.0]; n * n];
        let pattern = |i: usize| -> u8 {
            let (x, y) = (i % 512, i / 512);
            if (x / 4 + y / 4) % 2 == 0 { 158 } else { 98 }
        };
        let fake = |_: &[u8], _: &[bool]| -> Result<Vec<u8>, String> {
            let mut out = vec![0u8; 512 * 512 * 3];
            for i in 0..512 * 512 {
                let v = pattern(i);
                out[i * 3..i * 3 + 3].copy_from_slice(&[v, v, v]);
            }
            Ok(out)
        };
        ai_fill_with(&mut rgb, n, &hole, &usable, None, &fake).unwrap();
        // The native tile detail reaches the hole instead of the blurry enlarged crop-wide pattern.
        let vals: Vec<f32> = (0..n * n).filter(|&i| hole[i]).map(|i| rgb[i][0]).collect();
        let mean = vals.iter().sum::<f32>() / vals.len() as f32;
        let var = vals.iter().map(|v| (v - mean) * (v - mean)).sum::<f32>() / vals.len() as f32;
        assert!(var.sqrt() > 18.0, "detail lost: mean {mean}, std {}", var.sqrt());
        assert!((mean - 128.0).abs() < 8.0, "unexpected mean {mean}");
        assert_eq!(rgb[0], [10.0, 20.0, 30.0]);
    }

    /// Small-model guard: invented sharp lines on a smooth surface are flattened, while the same
    /// tile detail next to real texture survives near the hole edge.
    #[test]
    fn small_model_guard_follows_real_texture() {
        let n = 800;
        let (x0, x1, y0, y1) = (150, 650, 200, 600);
        let hole = rect_hole(n, x0, x1, y0, y1);
        let usable: Vec<bool> = hole.iter().map(|&h| !h).collect();
        // Native tiles (mostly hole here) get invented lines; the crop-wide pass stays flat.
        let lines = |_: &[u8], keep: &[bool]| -> Result<Vec<u8>, String> {
            let mut out = vec![128u8; 512 * 512 * 3];
            let hole_share = keep.iter().filter(|&&k| !k).count() as f32 / keep.len() as f32;
            if hole_share < 0.5 {
                return Ok(out);
            }
            for i in 0..512 * 512 {
                if (i % 512) % 16 < 2 {
                    out[i * 3..i * 3 + 3].copy_from_slice(&[20, 20, 20]);
                }
            }
            Ok(out)
        };
        let edge_std = |rgb: &[[f32; 3]]| -> f32 {
            // Hole pixels within 30 px of the hole's left edge.
            let vals: Vec<f32> = (y0..y1).flat_map(|y| (x0..x0 + 30).map(move |x| y * n + x)).map(|i| rgb[i][0]).collect();
            let mean = vals.iter().sum::<f32>() / vals.len() as f32;
            (vals.iter().map(|v| (v - mean) * (v - mean)).sum::<f32>() / vals.len() as f32).sqrt()
        };
        // Smooth surroundings: the lines are flattened.
        let mut smooth = vec![[128.0f32; 3]; n * n];
        ai_fill_with(&mut smooth, n, &hole, &usable, Some(SMALL_GUARD), &lines).unwrap();
        let unguarded = {
            let mut rgb = vec![[128.0f32; 3]; n * n];
            ai_fill_with(&mut rgb, n, &hole, &usable, None, &lines).unwrap();
            edge_std(&rgb)
        };
        assert!(unguarded > 15.0, "test lines too weak: {unguarded}");
        assert!(edge_std(&smooth) < 2.0, "lines kept on a smooth surface: {}", edge_std(&smooth));
        // Textured surroundings: detail survives near the edge.
        let mut textured: Vec<[f32; 3]> = (0..n * n).map(|i| {
            let v = if ((i % n) / 3 + (i / n) / 3) % 2 == 0 { 170.0 } else { 86.0 };
            [v; 3]
        }).collect();
        ai_fill_with(&mut textured, n, &hole, &usable, Some(SMALL_GUARD), &lines).unwrap();
        assert!(edge_std(&textured) > 8.0, "detail lost next to real texture: {}", edge_std(&textured));
    }

    #[test]
    fn ai_fill_small_hole_uses_one_pass() {
        let n = 600;
        let hole = rect_hole(n, 200, 340, 200, 340);
        let usable: Vec<bool> = hole.iter().map(|&h| !h).collect();
        let calls = AtomicUsize::new(0);
        let mut rgb = vec![[10.0f32, 20.0, 30.0]; n * n];
        let fake = |_: &[u8], _: &[bool]| -> Result<Vec<u8>, String> {
            calls.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            Ok(vec![64u8; 512 * 512 * 3])
        };
        ai_fill_with(&mut rgb, n, &hole, &usable, None, &fake).unwrap();
        assert_eq!(calls.load(std::sync::atomic::Ordering::Relaxed), 1);
        assert!((rgb[250 * n + 250][1] - 64.0).abs() <= 1.0);
        assert_eq!(rgb[0], [10.0, 20.0, 30.0]);
    }
}
