//! Seam alignment along the join of the two lenses. Two methods, picked by the geometry:
//!
//! - **`seam-shift-3`** for the camera-matched geometry (`estimate_shift`): with exact lenses, near
//!   objects only move across the seam. One shift per angle around it, half per lens, fading out 15°
//!   from the seam. This is how the camera's own pictures are joined.
//! - **`seam-flow-2`** for the other geometries: sparse optical flow, described below.
//!
//! Works on any resolved geometry and either decoded source (developed RGB16 or decoded RGB8):
//!
//! 1. Unroll the circular overlap in the geometry's seam frame into a narrow strip: row = angle
//!    `a` around the seam, column = angle `b` across it (camera ray
//!    `[cos b · cos a, cos b · sin a, −sin b]`, `b = 0` is the middle of the blend). Each lens is
//!    projected into its own brightness strip once, straight from the decoded source, with a
//!    separate validity mask.
//! 2. Coarse-to-fine bidirectional patch matching on high-pass brightness, with ambiguity and
//!    forward/backward checks, robust neighborhood consensus around the ring, periodic smoothing,
//!    a bounded step between neighbors and a displacement limit.
//! 3. Local safeguard: every proposed warp is validated on samples between and beside the
//!    matching patches against the unmodified geometry. It must clearly raise the agreement of
//!    the two lenses (and not soften the seam); worse or doubtful regions are attenuated smoothly
//!    and the result is checked again.
//! 4. The accepted field moves the two lenses' sampling directions half each, in opposite
//!    directions, tapered to nothing 6° from the seam. Weights keep the original direction. The
//!    source is still sampled once per lens and rounded once.

use crate::render::{self, Mat3};
use crate::x5::{Decoded, Geometry, GeometryKind, Layout, Pixels};
use rayon::prelude::*;
use serde::{Deserialize, Serialize};
use std::f32::consts::TAU;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

/// Changes whenever the estimator or the warp changes (part of cache identities and provenance).
pub const ALGORITHM: &str = "seam-flow-2";

/// The same for the shift alignment of the camera-matched geometry.
pub const SHIFT_ALGORITHM: &str = "seam-shift-3";

/// Matching rows are this many strip pixels apart.
const STEP: usize = 8;
/// Strip width in columns (176 each side of the seam: about 10.4° at the working pitch).
const STRIP_W: usize = 352;
/// Half-width of the corrected band and the taper, degrees.
const BAND_DEG: f32 = 6.0;
const TAPER_DEG: f32 = 4.3;
/// Largest accepted displacement, degrees (keeps the warp free of folds).
const MAX_DEG: f32 = 1.5;
/// Working ring length: about 6000 positions (finer outputs are filtered 2 × 2).
const RING_TARGET: usize = 6080;

/// Shift alignment: the correction fades out over this many degrees on each side of the seam.
const RAMP_DEG: f32 = 15.0;
/// Largest half shift tried, degrees (very near objects, such as the posts of a car). More finds false
/// matches. `Optics::shift_min` is the smallest.
const SHIFT_MAX_DEG: f32 = 4.0;
/// Within 45° of the camera's bottom (90° around the seam) the lenses see its own housing from 2° to 3° beyond the
/// seam, and the housings would match each other: smaller limit.
const SHIFT_BODY_DEG: f32 = 2.4;
const BODY_DEG: f32 = 45.0;
/// Compared window: half-width across the seam (1°) and length along it (2.9°), strip pixels of the
/// X5's 11904-pixel ring.
const SHIFT_HALF: usize = 33;
const SHIFT_ROWS: usize = 97;
/// One shift every this many ring positions, then a smooth curve through them.
const SHIFT_STEP: usize = 16;
/// Cost of changing the half shift from one knot to the next: per strip pixel, and at most (a knot where
/// nothing matches costs 1). Too low, and an even pattern such as floor boards pulls the seam one board
/// over and back on a short stretch, which bends the boards. Without the limit, narrow near objects
/// would stay doubled.
const SHIFT_BEND: f32 = 0.14;
const SHIFT_JUMP: f32 = 3.0;

/// Requested seam alignment.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Alignment {
    #[default]
    Standard,
    Flow,
}

impl Alignment {
    pub fn parse(s: &str) -> Option<Alignment> {
        match s.trim().to_ascii_lowercase().as_str() {
            "standard" => Some(Alignment::Standard),
            "flow" => Some(Alignment::Flow),
            _ => None,
        }
    }
    pub fn id(self) -> &'static str {
        match self {
            Alignment::Standard => "standard",
            Alignment::Flow => "flow",
        }
    }
}

/// What the alignment stage did for one panorama.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Report {
    pub requested: Alignment,
    /// "standard", "flow", "shift", "fallback", or "pending" for the quick preview.
    pub result: &'static str,
    /// Estimator revision when flow was requested (part of cache identities).
    pub algorithm: &'static str,
    /// Why flow was skipped or fell back.
    pub reason: Option<String>,
    /// Share of the seam circle with an accepted correction (0…1).
    pub coverage: f32,
    /// Estimation time in seconds.
    pub seconds: f32,
    /// Share of the seam with a proposed correction before the safeguard (0…1).
    pub proposed: f32,
    /// Mean difference of the two lenses' colors where both contribute to the output, before and
    /// after the accepted correction (0…255 levels); a diagnostic for reports.
    pub disagreement: Option<(f32, f32)>,
}

impl Report {
    pub fn standard() -> Report {
        Report { requested: Alignment::Standard, result: "standard", ..Default::default() }
    }
    /// Before the estimate ran: what was asked for `geo`.
    pub fn requested(want: Alignment, geo: &Geometry) -> Report {
        Report { requested: want, result: "standard", algorithm: if want == Alignment::Flow { algorithm(geo) } else { "" }, ..Default::default() }
    }
    /// A correction was applied.
    pub fn applied(&self) -> bool {
        matches!(self.result, "flow" | "shift")
    }
    /// One line for the interface.
    pub fn status(&self) -> String {
        match self.result {
            "pending" => "in the full render".into(),
            "shift" => format!("{} ({:.0} % of the seam matched)", self.algorithm, self.coverage * 100.0),
            "flow" => format!("optical flow ({}, {:.0} % of the seam)", ALGORITHM, self.coverage * 100.0),
            "fallback" => format!("none ({})", self.reason.as_deref().unwrap_or("no reliable matches")),
            _ => "standard".into(),
        }
    }
}

/// Whether to align the seam: by default only the camera-matched geometry is aligned (D12, D26).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Wish {
    /// For the camera-matched geometry.
    pub camera: bool,
    /// For all others.
    pub other: bool,
}

impl Default for Wish {
    fn default() -> Self {
        Wish { camera: true, other: false }
    }
}

impl Wish {
    pub fn both(a: Alignment) -> Wish {
        Wish { camera: a == Alignment::Flow, other: a == Alignment::Flow }
    }
    pub fn on(self, kind: GeometryKind) -> bool {
        if kind == GeometryKind::Factory { self.camera } else { self.other }
    }
    pub fn for_geometry(self, geo: &Geometry) -> Alignment {
        if self.on(geo.kind()) { Alignment::Flow } else { Alignment::Standard }
    }
}

/// The estimator that belongs to a geometry.
pub fn algorithm(geo: &Geometry) -> &'static str {
    if geo.kind() == GeometryKind::Factory { SHIFT_ALGORITHM } else { ALGORITHM }
}

/// An accepted displacement field around the seam circle.
#[derive(Clone, Debug)]
pub struct Field {
    /// World → seam frame.
    frame: Mat3,
    /// Seam frame → world.
    back: Mat3,
    /// Per ring position: displacement across and along the seam, radians.
    d: Vec<[f32; 2]>,
    /// Shift alignment: each lens fades with the angle from its own axis instead of `taper`.
    ramp: bool,
}

fn ease(v: f32) -> f32 {
    let v = v.clamp(0.0, 1.0);
    v * v * (3.0 - 2.0 * v)
}

/// Weight of the warp at cross-seam angle `b` (radians): 1 near the seam, 0 from 6° on.
#[inline]
fn taper(b: f32) -> f32 {
    ease((BAND_DEG - b.abs().to_degrees()) / TAPER_DEG)
}

/// Share of the shift for a lens at cross-seam angle `b` as seen from its own side (radians, positive
/// away from its axis): 0 up to 75° from the axis, 1 at the seam, still rising beyond.
#[inline]
fn ramp(b: f32) -> f32 {
    ((b.to_degrees() + RAMP_DEG) / RAMP_DEG).max(0.0)
}

#[inline]
fn seam_ray(a: f32, b: f32) -> [f32; 3] {
    let (sb, cb) = b.sin_cos();
    let (sa, ca) = a.sin_cos();
    [cb * ca, cb * sa, -sb]
}

impl Field {
    /// Replace the lens points of `lenses` (from `sample_lenses` for `ray`) by the aligned ones.
    /// Weights stay as they are; a lens whose moved point leaves its rectangle keeps the original
    /// point. Away from the seam nothing changes.
    #[inline]
    pub fn adjust(&self, geo: &Geometry, layout: &Layout, ray: [f32; 3], lenses: &mut [(f32, [f32; 2]); 2]) {
        let c = render::apply(&self.frame, ray);
        let b = (-c[2]).clamp(-1.0, 1.0).asin();
        // Share of the displacement per lens.
        let part = if self.ramp { [ramp(b), ramp(-b)] } else { [taper(b); 2] };
        if (0..2).all(|i| part[i] <= 0.0 || lenses[i].0 <= 0.0) {
            return;
        }
        let n = self.d.len();
        let a = c[1].atan2(c[0]).rem_euclid(TAU);
        let pos = a / TAU * n as f32 - 0.5;
        let i0 = pos.floor();
        let f = pos - i0;
        let i = (i0 as i64).rem_euclid(n as i64) as usize;
        let (p, q) = (self.d[i], self.d[(i + 1) % n]);
        let dx = p[0] + (q[0] - p[0]) * f;
        let dy = p[1] + (q[1] - p[1]) * f;
        if dx == 0.0 && dy == 0.0 {
            return;
        }
        for (lens, l) in lenses.iter_mut().enumerate() {
            if l.0 <= 0.0 || part[lens] <= 0.0 {
                continue;
            }
            let o = 0.5 * part[lens] * if lens == 0 { -1.0 } else { 1.0 };
            let moved = render::apply(&self.back, seam_ray(a + o * dy, b + o * dx));
            if let Some(pt) = geo.lens_point(layout, lens, moved) {
                l.1 = pt;
            }
        }
    }

    /// Largest displacement, radians.
    #[cfg(test)]
    fn max(&self) -> f32 {
        self.d.iter().map(|v| v[0].hypot(v[1])).fold(0.0, f32::max)
    }
}

// ---- Working strip ------------------------------------------------------------------------------

/// Brightness strip of one lens: `n` rows around the seam, `w` columns across it.
#[derive(Clone)]
struct Gray {
    w: usize,
    h: usize,
    p: Vec<f32>,
}

impl Gray {
    fn new(w: usize, h: usize) -> Gray {
        Gray { w, h, p: vec![0.0; w * h] }
    }
    #[inline]
    fn idx(&self, x: i32, y: i32) -> usize {
        y.rem_euclid(self.h as i32) as usize * self.w + x as usize
    }
    fn half(&self) -> Gray {
        let mut t = Gray::new(self.w / 2, self.h / 2);
        for y in 0..t.h {
            for x in 0..t.w {
                let i = 2 * (y * self.w + x);
                t.p[y * t.w + x] = (self.p[i] + self.p[i + 1] + self.p[i + self.w] + self.p[i + self.w + 1]) * 0.25;
            }
        }
        t
    }
    /// Subtract a local average (tolerates the exposure difference between the lenses).
    fn high(&self) -> Gray {
        let mut t = Gray::new(self.w, self.h);
        for y in 0..self.h {
            let a = self.idx(0, y as i32 - 3);
            let b = self.idx(0, y as i32 + 3);
            for x in 3..self.w - 3 {
                let i = y * self.w + x;
                t.p[i] = self.p[i] - (self.p[i - 3] + self.p[i + 3] + self.p[a + x] + self.p[b + x]) * 0.25;
            }
        }
        t
    }
    /// Bilinear sample (rows wrap, columns clamp).
    #[inline]
    fn at(&self, x: f32, y: f32) -> f32 {
        let x = x.clamp(0.0, (self.w - 1) as f32 - 1e-3);
        let (x0, y0) = (x.floor(), y.floor());
        let (fx, fy) = (x - x0, y - y0);
        let (i, j) = (self.idx(x0 as i32, y0 as i32), self.idx(x0 as i32, y0 as i32 + 1));
        let r0 = self.p[i] + (self.p[i + 1] - self.p[i]) * fx;
        let r1 = self.p[j] + (self.p[j + 1] - self.p[j]) * fx;
        r0 + (r1 - r0) * fy
    }
}

/// Both lenses' strips and validity masks.
struct Strip {
    a: Gray,
    b: Gray,
    /// 1 where both lenses see the strip pixel.
    valid: Vec<u8>,
    n: usize,
    /// Radians per strip pixel.
    pitch: f32,
}

#[inline]
fn bilinear<T: Copy + Into<f32>>(rgb: &[T], w: usize, h: usize, x: f32, y: f32) -> Option<[f32; 3]> {
    let (x0, y0) = (x.floor(), y.floor());
    if x0 < 0.0 || y0 < 0.0 || x0 as usize + 1 >= w || y0 as usize + 1 >= h {
        return None;
    }
    let (fx, fy) = (x - x0, y - y0);
    let (x0, y0) = (x0 as usize, y0 as usize);
    let mut o = [0.0f32; 3];
    for (dy, wy) in [(0, 1.0 - fy), (1, fy)] {
        for (dx, wx) in [(0, 1.0 - fx), (1, fx)] {
            let i = ((y0 + dy) * w + x0 + dx) * 3;
            for c in 0..3 {
                o[c] += rgb[i + c].into() * wx * wy;
            }
        }
    }
    Some(o)
}

fn make_strip(src: &Decoded, geo: &Geometry, layout: &Layout, frame: &Mat3, cancel: &AtomicBool) -> Option<Strip> {
    // Working pitch: about RING_TARGET positions around the seam; finer layouts are filtered 2 × 2.
    let sub = (layout.out_w as f32 / RING_TARGET as f32).round().max(1.0) as usize;
    strip(src, geo, layout, frame, (layout.out_w / sub) / STEP * STEP, STRIP_W, sub, cancel)
}

/// Both lenses unrolled along the seam: `n` ring positions, `width` columns, `sub` × `sub` samples each.
#[allow(clippy::too_many_arguments)]
fn strip(src: &Decoded, geo: &Geometry, layout: &Layout, frame: &Mat3, n: usize, width: usize, sub: usize, cancel: &AtomicBool) -> Option<Strip> {
    let pitch = TAU / n as f32;
    let back = render::transpose(frame);
    let (sx, sy) = (src.w as f32 / layout.sensor.0 as f32, src.h as f32 / layout.sensor.1 as f32);
    let sample = |lens: usize, a: f32, b: f32| -> Option<f32> {
        let ray = render::apply(&back, seam_ray(a, b));
        let p = geo.lens_point(layout, lens, ray)?;
        let (x, y) = ((p[0] + 0.5) * sx - 0.5, (p[1] + 0.5) * sy - 0.5);
        let (c, unit) = match &src.pixels {
            Pixels::Rgb16(v) => (bilinear(v, src.w, src.h, x, y)?, 257.0),
            Pixels::Rgb8(v) => (bilinear(v, src.w, src.h, x, y)?, 1.0),
        };
        Some((0.25 * c[0] + 0.625 * c[1] + 0.125 * c[2]) / unit)
    };
    let rows: Vec<Option<Vec<(f32, f32, u8)>>> = (0..n)
        .into_par_iter()
        .map(|i| {
            if i % 64 == 0 && cancel.load(Ordering::Relaxed) {
                return None;
            }
            Some(
                (0..width)
                    .map(|j| {
                        let (mut la, mut lb, mut ok) = (0.0, 0.0, true);
                        for s in 0..sub * sub {
                            let (di, dj) = ((s / sub) as f32, (s % sub) as f32);
                            let a = ((i * sub) as f32 + di + 0.5) * pitch / sub as f32;
                            let b = ((j * sub) as f32 + dj + 0.5 - (width * sub) as f32 / 2.0) * pitch / sub as f32;
                            match (sample(0, a, b), sample(1, a, b)) {
                                (Some(x), Some(y)) => {
                                    la += x;
                                    lb += y;
                                }
                                _ => ok = false,
                            }
                        }
                        let k = (sub * sub) as f32;
                        (la / k, lb / k, ok as u8)
                    })
                    .collect(),
            )
        })
        .collect();
    let mut a = Gray::new(width, n);
    let mut b = Gray::new(width, n);
    let mut valid = vec![0u8; width * n];
    for (i, row) in rows.into_iter().enumerate() {
        for (j, (x, y, v)) in row?.into_iter().enumerate() {
            a.p[i * width + j] = x;
            b.p[i * width + j] = y;
            valid[i * width + j] = v;
        }
    }
    Some(Strip { a, b, valid, n, pitch })
}

// ---- Matching (port of the study's estimator) ---------------------------------------------------

#[derive(Clone, Copy, Debug, Default)]
struct Flow {
    x: f32,
    y: f32,
    q: f32,
}

impl Flow {
    fn dist2(self, o: Flow) -> f32 {
        (self.x - o.x).powi(2) + (self.y - o.y).powi(2)
    }
}

fn score<const R: i32>(a: &Gray, b: &Gray, x: i32, y: i32, u: i32, v: i32) -> f32 {
    let (mut ab, mut aa, mut bb) = (0.0, 0.0, 0.0);
    let len = (R * 2 + 1) as usize;
    for k in -R..=R {
        let i = a.idx(x - R, y + k);
        let j = b.idx(x + u - R, y + k + v);
        let (p, q) = (&a.p[i..i + len], &b.p[j..j + len]);
        for l in 0..len {
            ab += p[l] * q[l];
            aa += p[l] * p[l];
            bb += q[l] * q[l];
        }
    }
    let eps = (2 * R + 1).pow(2) as f32 * 0.8;
    ab / ((aa + eps) * (bb + eps)).sqrt()
}

/// Coarse block correspondence at half resolution, then fine subpixel refinement.
fn find(a: &Gray, b: &Gray, c: &Gray, d: &Gray, x: i32, y: i32) -> Option<Flow> {
    let mut best = (0.40, 0, 0);
    let mut scores = [0f32; 25 * 13];
    for v in -6i32..=6 {
        for u in -12i32..=12 {
            let s = score::<4>(c, d, x / 2, y / 2, u, v);
            scores[((v + 6) * 25 + u + 12) as usize] = s;
            if s > best.0 {
                best = (s, u, v);
            }
        }
    }
    let (s, i, j) = best;
    if s < 0.44 || i.abs() == 12 || j.abs() == 6 {
        return None;
    }
    // Ambiguity: the best score must stand out from every clearly different candidate.
    let mut next = 0f32;
    for v in -6i32..=6 {
        for u in -12i32..=12 {
            if (u - i).abs().max((v - j).abs()) > 2 {
                next = next.max(scores[((v + 6) * 25 + u + 12) as usize]);
            }
        }
    }
    if s - next < 0.028 {
        return None;
    }
    let mut best = (0.0, 0, 0);
    for v in j * 2 - 2..=j * 2 + 2 {
        for u in i * 2 - 2..=i * 2 + 2 {
            let s = score::<7>(a, b, x, y, u, v);
            if s > best.0 {
                best = (s, u, v);
            }
        }
    }
    let (p, u, v) = best;
    if p < 0.46 {
        return None;
    }
    let interp = |l: f32, r: f32| ((r - l) / (2.0 * (2.0 * p - l - r).max(0.0001))).clamp(-0.5, 0.5);
    let dx = interp(score::<7>(a, b, x, y, u - 1, v), score::<7>(a, b, x, y, u + 1, v));
    let dy = interp(score::<7>(a, b, x, y, u, v - 1), score::<7>(a, b, x, y, u, v + 1));
    Some(Flow { x: u as f32 + dx, y: v as f32 + dy, q: ease((p - 0.42) / 0.31) * ease((s - next - 0.02) / 0.18) })
}

/// Forward/backward consistent match.
fn checked(a: &Gray, b: &Gray, c: &Gray, d: &Gray, x: i32, y: i32) -> Option<Flow> {
    let f = find(a, b, c, d, x, y)?;
    let (u, v) = (x + f.x.round() as i32, y + f.y.round() as i32);
    let r = find(b, a, d, c, u, v)?;
    let err = ((f.x + r.x).powi(2) + (f.y + r.y).powi(2)).sqrt();
    if err >= 1.8 {
        return None;
    }
    Some(Flow { x: (f.x - r.x) * 0.5, y: (f.y - r.y) * 0.5, q: (f.q * r.q).sqrt() * ease((1.8 - err) / 1.2) })
}

/// Whether every pixel the matching around (x, y) can touch is seen by both lenses.
fn probe_valid(s: &Strip, x: i32, y: i32) -> bool {
    // Fine search ±26 and patch ±7 across; ±14 and ±7 along (plus the backward check).
    (-36..=36).all(|dy| {
        let row = (y + dy).rem_euclid(s.n as i32) as usize * STRIP_W;
        (x - 44..=x + 44).all(|xx| xx >= 0 && (xx as usize) < STRIP_W && s.valid[row + xx as usize] == 1)
    })
}

/// Knots every STEP rows (displacements in strip pixels) and the number of accepted probes.
fn estimate_knots(s: &Strip, cancel: &AtomicBool) -> Option<(Vec<Flow>, usize)> {
    let (a0, b0) = (&s.a, &s.b);
    let (c, d) = (a0.half().high(), b0.half().high());
    let (a, b) = (a0.high(), b0.high());
    let len = s.n / STEP;
    let m = STRIP_W as i32;
    let probes: Vec<Option<Vec<Flow>>> = (0..len)
        .into_par_iter()
        .map(|k| {
            if k % 32 == 0 && cancel.load(Ordering::Relaxed) {
                return None;
            }
            let mut r = Vec::new();
            for t in [-16, 0, 16] {
                let (x, y) = (m / 2 + t, (k * STEP) as i32);
                if !probe_valid(s, x, y) {
                    continue;
                }
                if let Some(mut f) = checked(&a, &b, &c, &d, x, y) {
                    let delta = t as f32 + f.x * 0.5;
                    f.q *= 1.0 / (1.0 + (delta / 14.0).powi(2));
                    if f.q > 0.04 {
                        r.push(f);
                    }
                }
            }
            Some(r)
        })
        .collect();
    let probes: Vec<Vec<Flow>> = probes.into_iter().collect::<Option<_>>()?;
    let accepted = probes.iter().map(|p| p.len()).sum();
    // Robust local consensus around the ring; weak, ambiguous and blank regions get no correction.
    let wrap = |x: i32| x.rem_euclid(len as i32) as usize;
    let mut knots = Vec::with_capacity(len);
    for i in 0..len as i32 {
        let mut pool = Vec::new();
        for k in -3..=3 {
            for p in &probes[wrap(i + k)] {
                let mut f = *p;
                f.q *= 1.0 / (1.0 + (k as f32 / 1.6).powi(2));
                pool.push(f);
            }
        }
        let mut anchor = Flow::default();
        let total = pool.iter().map(|f| f.q).sum::<f32>();
        for p in &pool {
            let w = pool.iter().map(|f| f.q / (1.0 + p.dist2(*f) / 6.0)).sum::<f32>();
            if w > anchor.q {
                anchor = Flow { q: w, ..*p };
            }
        }
        let (mut zx, mut zy, mut zq) = (0.0, 0.0, 0.0);
        for p in &pool {
            let w = p.q * ease(1.0 - anchor.dist2(*p) / 25.0);
            zx += p.x * w;
            zy += p.y * w;
            zq += w;
        }
        if zq > 0.0 {
            zx /= zq;
            zy /= zq;
        }
        let q = ease((zq - 0.6) / 1.9) * ease((zq / total.max(0.01) - 0.25) / 0.39);
        knots.push(Flow { x: zx * q, y: zy * q, q });
    }
    Some((smooth(knots, s), accepted))
}

/// Periodic smoothing, a bounded step between neighbors and the displacement limit.
fn smooth(mut knots: Vec<Flow>, s: &Strip) -> Vec<Flow> {
    let len = knots.len();
    let wrap = |x: i32| x.rem_euclid(len as i32) as usize;
    for _ in 0..3 {
        knots = (0..len as i32)
            .map(|i| {
                let (a, b, c) = (knots[wrap(i - 1)], knots[wrap(i)], knots[wrap(i + 1)]);
                Flow { x: 0.25 * (a.x + 2.0 * b.x + c.x), y: 0.25 * (a.y + 2.0 * b.y + c.y), q: 0.25 * (a.q + 2.0 * b.q + c.q) }
            })
            .collect()
    }
    let limit = MAX_DEG.to_radians() / s.pitch;
    for k in knots.iter_mut() {
        let m = k.x.hypot(k.y);
        if m > limit {
            k.x *= limit / m;
            k.y *= limit / m;
        }
    }
    for _ in 0..12 {
        let prev = knots.clone();
        for i in 0..len {
            let mut z = prev[i];
            for j in [(i + len - 1) % len, (i + 1) % len] {
                let d = z.dist2(prev[j]).sqrt();
                if d > 2.5 {
                    let k = (d - 2.5) / d;
                    z.x += k * (prev[j].x - z.x);
                    z.y += k * (prev[j].y - z.y);
                }
            }
            knots[i] = z;
        }
    }
    knots
}

// ---- Local safeguard ----------------------------------------------------------------------------

/// Column centers of the safeguard samples (each ±4): beside the patches the matching around
/// the seam center reads in either lens (−49…49) and where the warp is still in full effect.
const CHECK_X: [f32; 6] = [-50.0, -38.0, -26.0, 26.0, 38.0, 50.0];
/// A warp must raise the lenses' edge agreement by this much over the unmodified geometry …
const NEED_GAIN: f32 = 0.05;
/// … and leave at least this agreement (1 = identical detail). On real photos the two lenses
/// agree far less than on test patterns even where a correction is right (measured on 5,246
/// proposed knots of 13 photos: 0.07 before, 0.24 after), so the floor only rules out noise.
const NEED_MIN: f32 = 0.05;

/// Agreement and sharpness of the blended seam around strip row `y` with the warp `f` (strip
/// pixels), on samples between the matching rows: the normalized correlation of high-passed
/// brightness between the two lenses (−1…1; independent of an exposure difference) beside the
/// matching patches, and the gradient energy of the blend where both lenses contribute (a
/// doubled edge has about half the energy of a single one). Both readings sample between pixels
/// the same way, with or without a warp.
fn local_quality(s: &Strip, ga: &Gray, gb: &Gray, y: f32, f: Flow, slope: f32) -> Option<(f32, f32)> {
    let mid = STRIP_W as f32 / 2.0;
    let (mut sa, mut sb, mut saa, mut sbb, mut sab) = (0.0f32, 0.0, 0.0, 0.0, 0.0);
    let mut sharp = 0.0f32;
    let mut n = 0.0f32;
    for cx in CHECK_X.into_iter().chain([-10.0f32, 0.0, 10.0]) {
        // Rows around the knot's own matching row (the neighbors' rows included): more samples
        // make the gain measurement steadier.
        for dy in -8..=8 {
            for dx in -4..=4 {
                let x = mid + cx + dx as f32;
                let yy = y + dy as f32;
                let row = (yy.round() as i32).rem_euclid(s.n as i32) as usize * STRIP_W;
                if s.valid[row + x as usize] == 0 {
                    return None;
                }
                let b = (x + 0.5 - mid) * s.pitch;
                let h = 0.5 * taper(b);
                let (ax, ay) = (x + 0.5 - h * f.x, yy + 0.5 - h * f.y);
                let (bx, by) = (x + 0.5 + h * f.x, yy + 0.5 + h * f.y);
                if cx.abs() > 20.0 {
                    let (p, q) = (ga.at(ax, ay), gb.at(bx, by));
                    sa += p;
                    sb += q;
                    saa += p * p;
                    sbb += q * q;
                    sab += p * q;
                    n += 1.0;
                } else if (0.15..0.85).contains(&(0.5 - slope * b.sin())) {
                    let grad = |g: &Gray, x: f32, y: f32| [g.at(x + 1.0, y) - g.at(x - 1.0, y), g.at(x, y + 1.0) - g.at(x, y - 1.0)];
                    let (u, v) = (grad(ga, ax, ay), grad(gb, bx, by));
                    let w = 0.5 - slope * b.sin();
                    let e = |a: f32, c: f32| (w * a + (1.0 - w) * c).powi(2);
                    sharp += e(u[0], v[0]) + e(u[1], v[1]);
                }
            }
        }
    }
    if n == 0.0 || sharp == 0.0 {
        return None;
    }
    let (ma, mb) = (sa / n, sb / n);
    let cov = sab / n - ma * mb;
    let var = (saa / n - ma * ma) * (sbb / n - mb * mb);
    let agree = if var > 1e-6 { cov / var.sqrt() } else { 0.0 };
    Some((agree, sharp))
}

/// Why the safeguard rejected knots in the last estimation: too little agreement afterwards, no
/// clear gain, or softer seam. A diagnostic for reports.
pub static REJECTIONS: [AtomicUsize; 3] = [AtomicUsize::new(0), AtomicUsize::new(0), AtomicUsize::new(0)];

// Each failed pass removes at least one nonzero knot. Revisit only intervals
// whose endpoints changed, including the interval across the ring boundary.
fn guard(knots: &mut [Flow], s: &Strip, ga: &Gray, gb: &Gray, slope: f32) -> usize {
    let count = |v: &[Flow]| v.iter().filter(|k| k.x.hypot(k.y) >= 0.18).count();
    let initial = count(knots);
    let mut dirty = vec![true; knots.len()];
    let mut taper = true;
    while reject_bad(knots, s, ga, gb, slope, taper, &mut dirty) {
        taper = false;
    }
    initial - count(knots)
}

fn reject_bad(knots: &mut [Flow], s: &Strip, ga: &Gray, gb: &Gray, slope: f32, taper: bool, dirty: &mut [bool]) -> bool {
    let len = knots.len();
    let verdict: Vec<bool> = (0..len)
        .into_par_iter()
        .map(|k| {
            let f = knots[k];
            if !dirty[k] { return false; }
            // Between this knot's matching row and the next one.
            let y = (k * STEP) as f32 + STEP as f32 / 2.0;
            let g = Flow { x: 0.5 * (f.x + knots[(k + 1) % len].x), y: 0.5 * (f.y + knots[(k + 1) % len].y), q: 0.0 };
            if g.x.abs() + g.y.abs() < 0.18 { return false; }
            match (local_quality(s, ga, gb, y, Flow::default(), slope), local_quality(s, ga, gb, y, g, slope)) {
                (Some((a0, s0)), Some((a1, s1))) => {
                    let why = if a1 < NEED_MIN { 0 } else if a1 < a0 + NEED_GAIN { 1 } else { 2 };
                    if a1 < (a0 + NEED_GAIN).max(NEED_MIN) || s1 < s0 * 0.9 {
                        REJECTIONS[why].fetch_add(1, Ordering::Relaxed);
                        true
                    } else {
                        false
                    }
                }
                // Not seen by both lenses: no correction there.
                _ => true,
            }
        })
        .collect();
    if !verdict.iter().any(|&v| v) {
        return false;
    }
    let mut scale = vec![1.0f32; len];
    for (i, &bad) in verdict.iter().enumerate() {
        if !bad { continue; }
        let k = if knots[i].x == 0.0 && knots[i].y == 0.0 { (i + 1) % len } else { i };
        scale[k] = 0.0;
        if taper {
            for j in [(k + len - 1) % len, (k + 1) % len] {
                scale[j] = scale[j].min(0.5);
            }
        }
    }
    for i in 0..len {
        dirty[i] = scale[i] != 1.0 || scale[(i + 1) % len] != 1.0;
    }
    for (k, a) in knots.iter_mut().zip(scale) {
        k.x *= a;
        k.y *= a;
    }
    true
}

// ---- Shift alignment (camera-matched geometry) ------------------------------------------------------

/// Gaussian blur; rows wrap around the ring, columns clamp.
fn blur(g: &Gray, sigma: f32) -> Gray {
    let r = (3.0 * sigma).ceil() as i32;
    let mut k: Vec<f32> = (-r..=r).map(|i| (-0.5 * (i as f32 / sigma).powi(2)).exp()).collect();
    let sum: f32 = k.iter().sum();
    k.iter_mut().for_each(|v| *v /= sum);
    let mut across = Gray::new(g.w, g.h);
    across.p.par_chunks_mut(g.w).zip(g.p.par_chunks(g.w)).for_each(|(out, row)| {
        for (x, o) in out.iter_mut().enumerate() {
            *o = k.iter().enumerate().map(|(i, v)| v * row[(x as i32 + i as i32 - r).clamp(0, g.w as i32 - 1) as usize]).sum();
        }
    });
    let mut out = Gray::new(g.w, g.h);
    out.p.par_chunks_mut(g.w).enumerate().for_each(|(y, out)| {
        for (i, v) in k.iter().enumerate() {
            let at = across.idx(0, y as i32 + i as i32 - r);
            for (o, s) in out.iter_mut().zip(&across.p[at..at + g.w]) {
                *o += v * s;
            }
        }
    });
    out
}

/// Detail without brightness: what the two lenses are compared on.
fn detail(g: &Gray) -> Gray {
    let (mut fine, coarse) = (blur(g, 1.5), blur(g, 12.0));
    fine.p.iter_mut().zip(&coarse.p).for_each(|(a, b)| *a -= b);
    fine
}

/// Half shift per ring position (strip pixels) and the share of the seam with a clear match: the
/// dissimilarity of the lenses for every shift, then the best smooth path through it around the ring.
fn best_shifts(s: &Strip, min_deg: f32, cancel: &AtomicBool) -> Option<(Vec<f32>, f32)> {
    let (a, b) = (detail(&s.a), detail(&s.b));
    let px = |deg: f32| (deg.to_radians() / s.pitch).round() as i32;
    let shifts: Vec<i32> = (px(min_deg)..=px(SHIFT_MAX_DEG)).collect();
    let (n, mid, len) = (s.n, s.a.w as i32 / 2, s.n / SHIFT_STEP);
    // Per shift: 1 − normalized correlation in the window around each knot. The constant keeps noise
    // in plain sky from counting as detail; the last term prefers no shift where nothing matches.
    let columns: Vec<Option<Vec<f32>>> = shifts
        .par_iter()
        .map(|&h| {
            if cancel.load(Ordering::Relaxed) {
                return None;
            }
            let from = |shift: i32| (mid - SHIFT_HALF as i32 + shift) as usize;
            let rows: Vec<[f32; 3]> = (0..n)
                .map(|y| {
                    let p = &a.p[y * a.w + from(h)..][..2 * SHIFT_HALF];
                    let q = &b.p[y * b.w + from(-h)..][..2 * SHIFT_HALF];
                    p.iter().zip(q).fold([0.0; 3], |t, (p, q)| [t[0] + p * q, t[1] + p * p, t[2] + q * q])
                })
                .collect();
            let cost = |k: usize| {
                let body = ((k as f32 + 0.5) * 360.0 / len as f32 - 90.0).abs() < BODY_DEG;
                if body && h > px(SHIFT_BODY_DEG) {
                    return f32::INFINITY;
                }
                let c = k * SHIFT_STEP + SHIFT_STEP / 2 + n - SHIFT_ROWS / 2;
                let t = (0..SHIFT_ROWS).map(|i| rows[(c + i) % n]).fold([0.0f32; 3], |t, r| [t[0] + r[0], t[1] + r[1], t[2] + r[2]]);
                let t = t.map(|v| v / (SHIFT_ROWS * 2 * SHIFT_HALF) as f32);
                1.0 - t[0] / ((t[1] + 6.0) * (t[2] + 6.0)).sqrt() + 0.0005 * h.abs() as f32
            };
            Some((0..len).map(cost).collect())
        })
        .collect();
    let columns: Vec<Vec<f32>> = columns.into_iter().collect::<Option<_>>()?;
    let cost = |k: usize, j: usize| columns[j][k % len];
    // Shortest path over three laps; the middle one is free of the ends.
    let m = shifts.len();
    let step = |i: usize, j: usize| (SHIFT_BEND * i.abs_diff(j) as f32).min(SHIFT_JUMP);
    let mut total: Vec<f32> = (0..m).map(|j| cost(0, j)).collect();
    let mut back: Vec<Vec<usize>> = vec![vec![0; m]];
    for k in 1..3 * len {
        let from: Vec<usize> = (0..m).map(|j| (0..m).min_by(|&p, &q| (total[p] + step(p, j)).total_cmp(&(total[q] + step(q, j)))).unwrap_or(0)).collect();
        total = (0..m).map(|j| total[from[j]] + step(from[j], j) + cost(k, j)).collect();
        back.push(from);
    }
    let mut j = (0..m).min_by(|&p, &q| total[p].total_cmp(&total[q])).unwrap_or(0);
    let mut path = vec![0usize; 3 * len];
    for k in (0..3 * len).rev() {
        path[k] = j;
        j = back[k][j];
    }
    let path = &path[len..2 * len];
    let clear = path.iter().enumerate().filter(|&(k, &j)| cost(k, j) < 0.5).count() as f32 / len as f32;
    // Smooth over 13 knots (raised cosine), then a straight line between knots.
    let win: Vec<f32> = (1..14).map(|i| 0.5 - 0.5 * (TAU * i as f32 / 14.0).cos()).collect();
    let sum: f32 = win.iter().sum();
    let knot: Vec<f32> = (0..len).map(|k| win.iter().enumerate().map(|(i, w)| w * shifts[path[(k + len + i - 6) % len]] as f32).sum::<f32>() / sum).collect();
    let line = (0..n)
        .map(|y| {
            let t = (y as f32 - SHIFT_STEP as f32 / 2.0) / SHIFT_STEP as f32;
            let k = (t.floor() as i64).rem_euclid(len as i64) as usize;
            knot[k] + (knot[(k + 1) % len] - knot[k]) * (t - t.floor())
        })
        .collect();
    Some((line, clear))
}

/// The shift alignment for a decoded source (see `estimate`).
fn estimate_shift(src: &Decoded, geo: &Geometry, layout: &Layout, cancel: &AtomicBool) -> Result<(Option<Field>, Report), String> {
    let t = std::time::Instant::now();
    let canceled = || "Canceled.".to_string();
    let frame = geo.seam_frame();
    let n = layout.out_w / SHIFT_STEP * SHIFT_STEP;
    // The compared window at the largest shift, plus what the blur reaches.
    let half = SHIFT_HALF + (SHIFT_MAX_DEG / 360.0 * n as f32).ceil() as usize + 37;
    let s = strip(src, geo, layout, &frame, n, 2 * half, 1, cancel).ok_or_else(canceled)?;
    let (shift, coverage) = best_shifts(&s, layout.optics.shift_min, cancel).ok_or_else(canceled)?;
    let mut report = Report { requested: Alignment::Flow, result: "fallback", algorithm: SHIFT_ALGORITHM, coverage, proposed: coverage, ..Default::default() };
    // `Field` holds the whole distance between the lenses; positive shifts pull lens 0 outwards.
    let field = Field { frame, back: render::transpose(&frame), d: shift.iter().map(|h| [-2.0 * h * s.pitch, 0.0]).collect(), ramp: true };
    if coverage < 0.02 {
        report.reason = Some("too little detail along the seam".into());
    } else {
        let (before, after) = (disagreement(src, geo, layout, None), disagreement(src, geo, layout, Some(&field)));
        report.disagreement = Some((before, after));
        if after < before {
            report.result = "shift";
        } else {
            report.reason = Some("the lenses already match".into());
        }
    }
    report.seconds = t.elapsed().as_secs_f32();
    let field = report.applied().then_some(field);
    Ok((field, report))
}

// ---- Entry point --------------------------------------------------------------------------------

/// Estimate the alignment for a decoded source. `Ok(None)` with a fallback report when there is
/// not enough reliable support; `Err` only when canceled.
pub fn estimate(src: &Decoded, geo: &Geometry, layout: &Layout, cancel: &AtomicBool) -> Result<(Option<Field>, Report), String> {
    if geo.kind() == GeometryKind::Factory && layout.caps.flow {
        return estimate_shift(src, geo, layout, cancel);
    }
    let t = std::time::Instant::now();
    let canceled = || "Canceled.".to_string();
    let fallback = |reason: &str, t: std::time::Instant| Report {
        requested: Alignment::Flow,
        result: "fallback",
        algorithm: ALGORITHM,
        reason: Some(reason.into()),
        coverage: 0.0,
        seconds: t.elapsed().as_secs_f32(),
        disagreement: None,
        proposed: 0.0,
    };
    if !layout.caps.flow {
        return Ok((None, fallback("not available for this camera layout", t)));
    }
    let frame = geo.seam_frame();
    let strip = make_strip(src, geo, layout, &frame, cancel).ok_or_else(canceled)?;
    REJECTIONS.iter().for_each(|r| r.store(0, Ordering::Relaxed));
    let (mut knots, accepted) = estimate_knots(&strip, cancel).ok_or_else(canceled)?;
    if accepted < 8 {
        return Ok((None, fallback("too little detail along the seam", t)));
    }
    // Validate on the high-passed strips (brightness with the local average removed): every
    // interval again after any changes.
    let slope = geo.blend_slope();
    let (ha, hb) = (strip.a.high(), strip.b.high());
    let had = knots.iter().filter(|k| k.x.hypot(k.y) >= 0.18).count();
    guard(&mut knots, &strip, &ha, &hb, slope);
    let moved = knots.iter().filter(|k| k.x.hypot(k.y) >= 0.18).count();
    let coverage = moved as f32 / knots.len() as f32;
    if moved == 0 {
        let why = if had > 0 { "the correction did not hold up locally" } else { "no reliable seam matches" };
        let mut report = fallback(why, t);
        report.proposed = had as f32 / knots.len() as f32;
        return Ok((None, report));
    }
    // Per ring position, radians.
    let len = knots.len();
    let d: Vec<[f32; 2]> = (0..strip.n)
        .map(|i| {
            let k = i / STEP;
            let (a, b) = (knots[k], knots[(k + 1) % len]);
            let f = (i % STEP) as f32 / STEP as f32;
            let (x, y) = (a.x + f * (b.x - a.x), a.y + f * (b.y - a.y));
            if x.abs() + y.abs() < 0.18 { [0.0, 0.0] } else { [x * strip.pitch, y * strip.pitch] }
        })
        .collect();
    let field = Field { frame, back: render::transpose(&frame), d, ramp: false };
    // What the correction changes where the lenses are blended, on a coarse grid of output pixels.
    let before = disagreement(src, geo, layout, None);
    let after = disagreement(src, geo, layout, Some(&field));
    if !after.is_finite() || !before.is_finite() || after >= before {
        let mut report = fallback("alignment did not improve overall lens agreement", t);
        report.disagreement = Some((before, after));
        report.proposed = had as f32 / len as f32;
        return Ok((None, report));
    }
    Ok((Some(field), Report { requested: Alignment::Flow, result: "flow", algorithm: ALGORITHM, reason: None, coverage, seconds: t.elapsed().as_secs_f32(), disagreement: Some((before, after)), proposed: had as f32 / knots.len() as f32 }))
}

/// Mean absolute difference of the two lenses' colors (0…255 levels) over output pixels where
/// both lenses contribute to the blend, sampled every eighth pixel.
pub fn disagreement(src: &Decoded, geo: &Geometry, layout: &Layout, field: Option<&Field>) -> f32 {
    let w = layout.out_w / 8;
    let (sx, sy) = (src.w as f32 / layout.sensor.0 as f32, src.h as f32 / layout.sensor.1 as f32);
    let mut sum = 0.0f64;
    let mut n = 0u64;
    for y in 0..w / 2 {
        for x in 0..w {
            let ray = crate::x5::pixel_ray((x * 8) as f32 + 4.0, (y * 8) as f32 + 4.0, layout.out_w);
            let mut lenses = crate::x5::sample_lenses(geo, layout, ray);
            if let Some(f) = field {
                f.adjust(geo, layout, ray, &mut lenses);
            }
            if lenses[0].0 <= 0.05 || lenses[1].0 <= 0.05 {
                continue;
            }
            let sample = |lens: usize| -> Option<[f32; 3]> {
                let (x, y) = ((lenses[lens].1[0] + 0.5) * sx - 0.5, (lenses[lens].1[1] + 0.5) * sy - 0.5);
                match &src.pixels {
                    Pixels::Rgb16(v) => bilinear(v, src.w, src.h, x, y).map(|c| c.map(|v| v / 257.0)),
                    Pixels::Rgb8(v) => bilinear(v, src.w, src.h, x, y),
                }
            };
            if let (Some(a), Some(b)) = (sample(0), sample(1)) {
                sum += (0..3).map(|c| (a[c] - b[c]).abs()).sum::<f32>() as f64 / 3.0;
                n += 1;
            }
        }
    }
    (sum / n.max(1) as f64) as f32
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Two strips of the same random texture, the second shifted by (dx, dy) pixels, at the
    /// angular pitch of a real 6080-pixel ring (detail at 3 and 7 px).
    fn textured(n: usize, dx: f32, dy: f32, gain: f32, flat: bool) -> Strip {
        textured_with(n, dx, dy, gain, flat, 0.0, 3.0)
    }

    /// `textured` with a texture seed and the size of its finer detail in pixels.
    fn textured_with(n: usize, dx: f32, dy: f32, gain: f32, flat: bool, seed: f32, fine: f32) -> Strip {
        let tex = |x: f32, y: f32| -> f32 {
            if flat {
                return 120.0;
            }
            let h = |x: f32, y: f32| ((x * 12.9898 + y * 78.233 + seed * 0.3717).sin() * 43758.547).fract().abs();
            let (x0, y0) = (x.floor(), y.floor());
            let (fx, fy) = (x - x0, y - y0);
            // Smooth value noise at two scales.
            let v = |s: f32| {
                let (x, y) = (x / s, y / s);
                let (x0, y0) = (x.floor(), y.floor());
                let (fx, fy) = (ease(x - x0), ease(y - y0));
                let a = h(x0, y0) + (h(x0 + 1.0, y0) - h(x0, y0)) * fx;
                let b = h(x0, y0 + 1.0) + (h(x0 + 1.0, y0 + 1.0) - h(x0, y0 + 1.0)) * fx;
                a + (b - a) * fy
            };
            let _ = (fx, fy);
            60.0 + 120.0 * (0.6 * v(fine) + 0.4 * v(fine * 7.0 / 3.0))
        };
        let mut a = Gray::new(STRIP_W, n);
        let mut b = Gray::new(STRIP_W, n);
        for y in 0..n {
            for x in 0..STRIP_W {
                let (fx, fy) = (x as f32, y as f32);
                a.p[y * STRIP_W + x] = tex(fx, fy);
                b.p[y * STRIP_W + x] = tex(fx - dx, fy - dy) * gain;
            }
        }
        Strip { a, b, valid: vec![1; STRIP_W * n], n, pitch: TAU / RING_TARGET as f32 }
    }

    fn knots_of(s: &Strip) -> (Vec<Flow>, usize) {
        estimate_knots(s, &AtomicBool::new(false)).unwrap()
    }

    fn median(v: &[Flow], f: impl Fn(&Flow) -> f32) -> f32 {
        let mut x: Vec<f32> = v.iter().map(f).collect();
        x.sort_by(|a, b| a.total_cmp(b));
        x[x.len() / 2]
    }

    #[test]
    fn known_shifts_are_found_with_sign() {
        for (dx, dy) in [(3.0f32, 0.0f32), (-4.0, 0.0), (0.0, 2.5), (-2.0, -3.0)] {
            let (k, n) = knots_of(&textured(1024, dx, dy, 1.0, false));
            assert!(n > 50, "{dx},{dy}: {n} probes");
            let (mx, my) = (median(&k, |f| f.x), median(&k, |f| f.y));
            assert!((mx - dx).abs() < 0.5 && (my - dy).abs() < 0.5, "{dx},{dy} → {mx},{my}");
        }
    }

    #[test]
    fn zero_motion_and_exposure_difference_give_no_shift() {
        for gain in [1.0f32, 0.7] {
            let (k, _) = knots_of(&textured(512, 0.0, 0.0, gain, false));
            assert!(k.iter().all(|f| f.x.hypot(f.y) < 0.3), "gain {gain}");
        }
    }

    #[test]
    fn flat_and_invalid_regions_get_no_correction() {
        let (k, n) = knots_of(&textured(512, 3.0, 0.0, 1.0, true));
        assert_eq!(n, 0);
        assert!(k.iter().all(|f| f.x == 0.0 && f.y == 0.0));
        let mut s = textured(512, 3.0, 0.0, 1.0, false);
        s.valid.iter_mut().for_each(|v| *v = 0);
        let (_, n) = knots_of(&s);
        assert_eq!(n, 0, "no probes where a lens is missing");
    }

    #[test]
    fn repetitive_texture_is_ambiguous() {
        let mut s = textured(512, 0.0, 0.0, 1.0, true);
        for y in 0..s.n {
            for x in 0..STRIP_W {
                let v = 120.0 + 80.0 * (x as f32 * TAU / 4.0).sin();
                s.a.p[y * STRIP_W + x] = v;
                s.b.p[y * STRIP_W + x] = 120.0 + 80.0 * ((x as f32 - 4.0) * TAU / 4.0).sin();
            }
        }
        let (k, _) = knots_of(&s);
        assert!(k.iter().all(|f| f.x.hypot(f.y) < 0.5), "periodic stripes must not produce a confident shift");
    }

    #[test]
    fn wraparound_and_bounded_steps() {
        // Shift only near row 0 (the 0°/360° join): the field must be continuous across it.
        let n = 1024;
        let mut s = textured(n, 0.0, 0.0, 1.0, false);
        let moved = textured(n, 4.0, 0.0, 1.0, false);
        for y in (0..80).chain(n - 80..n) {
            for x in 0..STRIP_W {
                s.b.p[y * STRIP_W + x] = moved.b.p[y * STRIP_W + x];
            }
        }
        let (k, _) = knots_of(&s);
        let len = k.len();
        assert!(k[0].x > 1.5 && k[len - 1].x > 1.5, "{} {}", k[0].x, k[len - 1].x);
        for i in 0..len {
            let j = (i + 1) % len;
            assert!(k[i].dist2(k[j]).sqrt() <= 2.5 + 1e-3, "step {i}");
        }
        assert!(k[len / 2].x.abs() < 0.3);
    }

    #[test]
    fn displacement_limit_holds() {
        let mut k = vec![Flow { x: 400.0, y: 0.0, q: 1.0 }; 16];
        let s = textured(128, 0.0, 0.0, 1.0, true);
        k = smooth(k, &s);
        let limit = MAX_DEG.to_radians() / s.pitch;
        assert!(k.iter().all(|f| f.x <= limit + 1e-3));
    }

    /// Run the safeguard on a strip with every knot set to `warp`: rejections and the knots after.
    fn run_guard(s: &Strip, warp: Flow) -> (usize, Vec<Flow>) {
        let (ha, hb) = (s.a.high(), s.b.high());
        let mut k = vec![warp; 32];
        let n = guard(&mut k, s, &ha, &hb, 18.0);
        (n, k)
    }

    /// A texture with `fine` detail (3–8 px), the second lens shifted by `dx` and 20 % darker.
    fn shifted(dx: f32, fine: f32, seed: f32) -> Strip {
        textured_with(256, dx, 0.0, 0.8, false, seed, fine)
    }

    #[test]
    fn guard_rechecks_tapered_neighbors_across_the_wrap() {
        let s = shifted(3.0, 3.0, 0.0);
        let (a, b) = (s.a.high(), s.b.high());
        let mut knots = vec![Flow { x: 3.0, y: 0.0, q: 1.0 }; 32];
        knots[0].x = -9.0;
        guard(&mut knots, &s, &a, &b, 18.0);
        assert!(knots.iter().any(|k| k.x > 0.0));
        assert_eq!(knots[0].x, 0.0);
        assert!(!reject_bad(&mut knots, &s, &a, &b, 18.0, false, &mut [true; 32]));
    }

    #[test]
    fn guard_keeps_a_warp_that_aligns_the_lenses() {
        for fine in [3.0f32, 5.0, 8.0] {
            for seed in [0.0f32, 1.0, 2.0] {
                let (n, k) = run_guard(&shifted(3.0, fine, seed), Flow { x: 3.0, y: 0.0, q: 1.0 });
                assert_eq!(n, 0, "detail {fine}, seed {seed}");
                assert!(k.iter().all(|f| f.x == 3.0));
            }
        }
    }

    #[test]
    fn guard_rejects_a_warp_in_the_wrong_direction() {
        // The opposite warp doubles the misalignment: no gain, so it is not applied.
        for fine in [3.0f32, 5.0, 8.0] {
            for seed in [0.0f32, 1.0, 2.0] {
                let (n, k) = run_guard(&shifted(3.0, fine, seed), Flow { x: -3.0, y: 0.0, q: 1.0 });
                assert!(n >= 24, "detail {fine}, seed {seed}: {n} of 32 rejected");
                assert!(k.iter().all(|f| f.x.abs() < 3.0));
            }
        }
    }

    #[test]
    fn guard_rejects_motion_where_none_is_needed_and_doubled_warps() {
        // Both lenses already agree: a warp only breaks that and is rejected.
        for warp in [1.0f32, 3.0, -3.0, 6.0] {
            let (n, k) = run_guard(&shifted(0.0, 3.0, 0.0), Flow { x: warp, y: 0.0, q: 1.0 });
            assert!(n >= 24, "warp {warp}: {n} of 32 rejected");
            assert!(k.iter().all(|f| f.x.abs() < warp.abs()));
        }
        // Twice the true shift leaves the lenses as far apart as without a warp: no gain, so at
        // least three quarters are rejected and little of it remains on average.
        let (n, k) = run_guard(&shifted(3.0, 3.0, 0.0), Flow { x: 6.0, y: 0.0, q: 1.0 });
        assert!(n >= 24, "{n} of 32 rejected");
        let kept = k.iter().map(|f| f.x.abs()).sum::<f32>() / k.len() as f32;
        assert!(kept < 2.0, "average remaining displacement {kept}");
    }

    #[test]
    fn estimation_is_deterministic() {
        let s = textured(512, 2.0, 1.0, 0.9, false);
        let (a, _) = knots_of(&s);
        let (b, _) = knots_of(&s);
        assert!(a.iter().zip(&b).all(|(p, q)| p.x == q.x && p.y == q.y));
    }

    #[test]
    fn cancellation_stops_estimation() {
        let s = textured(512, 2.0, 0.0, 1.0, false);
        let c = AtomicBool::new(true);
        assert!(estimate_knots(&s, &c).is_none());
    }

    #[test]
    fn taper_and_field_limits() {
        assert_eq!(taper(0.0), 1.0);
        assert_eq!(taper(6.0f32.to_radians()), 0.0);
        assert!(taper(3.0f32.to_radians()) > 0.0 && taper(3.0f32.to_radians()) < 1.0);
        let f = Field { frame: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]], back: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]], d: vec![[0.01, 0.0]; 64], ramp: false };
        assert!((f.max() - 0.01).abs() < 1e-6);
    }

    #[test]
    fn shift_ramp_starts_75_degrees_from_the_lens_axis() {
        assert_eq!(ramp((-15.0f32).to_radians()), 0.0);
        assert_eq!(ramp((-40.0f32).to_radians()), 0.0);
        assert!((ramp(0.0) - 1.0).abs() < 1e-5);
        assert!((ramp((-7.5f32).to_radians()) - 0.5).abs() < 1e-5);
        // Beyond the seam it keeps rising: both sides of the blend stay together.
        assert!((ramp(3.0f32.to_radians()) - 1.2).abs() < 1e-5);
    }

    #[test]
    fn half_shifts_are_found_and_plain_areas_stay_put() {
        let none = AtomicBool::new(false);
        // Lens 1 shows everything `-dx` further out: each lens moves half of it.
        for dx in [-6.0f32, -20.0, 4.0] {
            let s = textured_with(1024, dx, 0.0, 0.8, false, 0.0, 6.0);
            let (h, clear) = best_shifts(&s, -0.3, &none).unwrap();
            assert_eq!(h.len(), 1024);
            assert!(clear > 0.9, "{dx}: {clear}");
            assert!(h.iter().all(|v| (v + dx / 2.0).abs() < 0.6), "{dx}: {:?}", &h[..8]);
        }
        let (h, clear) = best_shifts(&textured(1024, 0.0, 0.0, 1.0, true), -0.3, &none).unwrap();
        assert!(clear == 0.0 && h.iter().all(|v| v.abs() < 1e-3));
        // Plain on one half of the ring: the shift there follows its neighbors.
        let mut s = textured_with(1024, -10.0, 0.0, 1.0, false, 0.0, 6.0);
        for g in [&mut s.a, &mut s.b] {
            g.p[400 * STRIP_W..600 * STRIP_W].fill(120.0);
        }
        let (h, _) = best_shifts(&s, -0.3, &none).unwrap();
        assert!(h.iter().all(|v| (v - 5.0).abs() < 1.5), "{:?}", &h[400..600]);
        assert!(best_shifts(&s, -0.3, &AtomicBool::new(true)).is_none());
    }

    /// Half shifts for a texture that lies 4 px apart, with rows 480 to 640 (10 knots) mixed from that
    /// match and one 64 px further: `far` is the share of the further one.
    fn with_far_match(far: f32) -> Vec<f32> {
        let mut s = textured_with(1024, -4.0, 0.0, 1.0, false, 0.0, 6.0);
        let other = textured_with(1024, -68.0, 0.0, 1.0, false, 0.0, 6.0);
        for i in 480 * STRIP_W..640 * STRIP_W {
            s.b.p[i] = (1.0 - far) * s.b.p[i] + far * other.b.p[i];
        }
        best_shifts(&s, -0.3, &AtomicBool::new(false)).unwrap().0
    }

    #[test]
    fn a_slightly_better_match_far_away_does_not_bend_the_seam() {
        // Like floor boards: one board further matches a little better on a short stretch.
        let h = with_far_match(0.62);
        assert!(h.iter().all(|v| (v - 2.0).abs() < 1.5), "{:?}", &h[540..580]);
    }

    #[test]
    fn a_near_object_keeps_its_own_shift() {
        let h = with_far_match(1.0);
        assert!(h[550..570].iter().all(|v| (v - 34.0).abs() < 3.0), "{:?}", &h[540..580]);
        assert!((h[300] - 2.0).abs() < 1.0 && (h[800] - 2.0).abs() < 1.0);
    }

    #[test]
    fn very_near_objects_are_within_reach_except_at_the_housing() {
        // Such as a window post beside the camera in a car: 3.5 degrees per lens.
        let pitch = TAU / RING_TARGET as f32;
        let dx = -2.0 * (3.5f32.to_radians() / pitch).round();
        let s = textured_with(1024, dx, 0.0, 1.0, false, 0.0, 6.0);
        let (h, _) = best_shifts(&s, -0.3, &AtomicBool::new(false)).unwrap();
        // Rows 128 to 384 are 45 to 135 degrees around the ring; the curve is smoothed near the ends.
        assert!(h[520..1000].iter().all(|v| (v + dx / 2.0).abs() < 0.6), "{:?}", &h[520..530]);
        assert!(h[140..370].iter().all(|v| *v < 3.2f32.to_radians() / pitch));
        assert!(h[240..270].iter().all(|v| *v <= (SHIFT_BODY_DEG.to_radians() / pitch).round() + 1e-3));
    }
}
