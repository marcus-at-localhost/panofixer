//! Non-destructive color grading for still JPEGs: a global per-pixel transform shared by the
//! viewer, flat exports and full-resolution saves. The original pixels are never changed; a
//! `Grade` is a small settings snapshot that is compiled into lookup tables (`Prepared`).
//!
//! Sliders are −100…100 (Enhance 0…100). Black point, Brightness, Temperature, Vibrance and
//! Enhance are calibrated against reference exports of one scene; Exposure, Highlights, Shadows,
//! Contrast, Saturation and Tint use Pano360's own uncalibrated shapes. See docs/GRADING.md.
//!
//! Neutral grays stay neutral for every control except Temperature and Tint.

use rayon::prelude::*;
use std::sync::Arc;

use crate::{balanced, bluetint};
use crate::lut::{self, Lut, LutId};

/// User-facing settings. Every slider is −100…100 (Enhance 0…100); 0 means "no change".
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Grade {
    pub enhance_on: bool,
    pub enhance: f32,
    pub adjust_on: bool,
    pub exposure: f32,
    pub highlights: f32,
    pub shadows: f32,
    pub contrast: f32,
    pub brightness: f32,
    pub black_point: f32,
    pub saturation: f32,
    pub vibrance: f32,
    pub temperature: f32,
    pub tint: f32,
    /// Look: an imported `.cube` table, applied last and blended by `look_amount` (0…100).
    pub look_on: bool,
    pub look: Option<LutId>,
    pub look_amount: f32,
    /// Balanced (developed RAW panoramas only): Original (off) or Balanced, and its amount
    /// 0…100. These are the user's choices; `balanced_table` comes from the document, so a base
    /// without a validated table bypasses Balanced.
    pub balanced_on: bool,
    pub balanced_amount: f32,
    pub balanced_table: Option<balanced::Table>,
    /// Reduce blue tint (developed X5 RAW panoramas only), 0…100. The amount is the user's choice;
    /// `blue_tint_ok` comes from the document, so a base it was not tested with bypasses it.
    pub blue_tint: f32,
    pub blue_tint_ok: bool,
}

impl Default for Grade {
    fn default() -> Self {
        Grade {
            enhance_on: true,
            enhance: 0.0,
            adjust_on: true,
            exposure: 0.0,
            highlights: 0.0,
            shadows: 0.0,
            contrast: 0.0,
            brightness: 0.0,
            black_point: 0.0,
            saturation: 0.0,
            vibrance: 0.0,
            temperature: 0.0,
            tint: 0.0,
            look_on: true,
            look: None,
            look_amount: 100.0,
            balanced_on: false,
            balanced_amount: balanced::DEFAULT_AMOUNT,
            balanced_table: None,
            blue_tint: 0.0,
            blue_tint_ok: false,
        }
    }
}

/// The manual sliders in display order: (label, tooltip, accessor).
pub type Field = (&'static str, &'static str, fn(&mut Grade) -> &mut f32);

pub const ADJUST_FIELDS: [Field; 10] = [
    ("Exposure", "Overall light", |g| &mut g.exposure),
    ("Highlights", "Bright tones darker (−) or brighter (+)", |g| &mut g.highlights),
    ("Shadows", "Dark tones darker (−) or brighter (+)", |g| &mut g.shadows),
    ("Contrast", "Difference between dark and bright", |g| &mut g.contrast),
    ("Brightness", "Midtones darker (−) or lighter (+)", |g| &mut g.brightness),
    ("Black point", "Lifts (−) or deepens (+) the blacks", |g| &mut g.black_point),
    ("Saturation", "All colors. −100 is black and white", |g| &mut g.saturation),
    ("Vibrance", "Muted colors more than strong ones", |g| &mut g.vibrance),
    ("Temperature", "Cooler (−) or warmer (+)", |g| &mut g.temperature),
    ("Tint", "Greener (−) or more magenta (+)", |g| &mut g.tint),
];

/// Named starting points. Values are on Pano360's scales; see docs/GRADING.md for their origin.
pub struct Preset {
    pub name: &'static str,
    pub tip: &'static str,
    pub grade: Grade,
}

pub fn presets() -> [Preset; 2] {
    [
        Preset { name: "Neutral", tip: "No color changes", grade: Grade::default() },
        Preset {
            name: "Woodland backlight",
            tip: "For scenes shot against the light under trees",
            grade: Grade {
                enhance_on: true,
                enhance: 43.0,
                adjust_on: true,
                exposure: 0.0,
                highlights: -1.0,
                shadows: 0.0,
                contrast: 1.0,
                brightness: 19.0,
                black_point: -41.0,
                saturation: 5.0,
                vibrance: 30.0,
                temperature: -7.0,
                tint: 0.0,
                ..Grade::default()
            },
        },
    ]
}

/// Effective strengths, each −1…1 (Enhance 0…1), after the bypass switches.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
struct Params {
    enhance: f32,
    exposure: f32,
    highlights: f32,
    shadows: f32,
    contrast: f32,
    brightness: f32,
    black_point: f32,
    saturation: f32,
    vibrance: f32,
    temperature: f32,
    tint: f32,
    /// Look table and its blend 0…1.
    look: Option<(LutId, f32)>,
    /// Balanced table and its blend 0…1 (applied first, on the developed base).
    balanced: Option<(balanced::Table, f32)>,
    /// Reduce blue tint, 0…1 (applied right after Balanced).
    blue_tint: f32,
}

impl Params {
    fn is_zero(&self) -> bool {
        *self == Params::default()
    }
}

fn unit(v: f32) -> f32 {
    if v.is_finite() { (v / 100.0).clamp(-1.0, 1.0) } else { 0.0 }
}

impl Grade {
    fn params(&self) -> Params {
        let mut p = Params::default();
        if self.adjust_on {
            p = Params {
                enhance: 0.0,
                exposure: unit(self.exposure),
                highlights: unit(self.highlights),
                shadows: unit(self.shadows),
                contrast: unit(self.contrast),
                brightness: unit(self.brightness),
                black_point: unit(self.black_point),
                saturation: unit(self.saturation),
                vibrance: unit(self.vibrance),
                temperature: unit(self.temperature),
                tint: unit(self.tint),
                look: None,
                balanced: None,
                blue_tint: 0.0,
            };
        }
        if self.enhance_on {
            p.enhance = unit(self.enhance).max(0.0);
        }
        if self.look_on {
            let a = unit(self.look_amount).max(0.0);
            if a > 0.0 {
                p.look = self.look.map(|id| (id, a));
            }
        }
        if let Some(t) = self.balanced_table.filter(|_| self.balanced_on) {
            let a = unit(self.balanced_amount).max(0.0);
            // Never apply the same table twice: a look with the Balanced table's contents
            // (whatever its name) takes the place of Balanced.
            let same_look = p.look.and_then(|(id, _)| lut::get(id)).map(|l| l.same_table(t.lut())).unwrap_or(false);
            if a > 0.0 && !same_look {
                p.balanced = Some((t, a));
            }
        }
        if self.blue_tint_ok {
            p.blue_tint = unit(self.blue_tint).max(0.0);
        }
        p
    }

    /// Balanced changes the picture (chosen, amount above zero, the base has a table and no
    /// identical look replaces it).
    pub fn balanced_active(&self) -> bool {
        self.params().balanced.is_some()
    }

    /// Reduce blue tint changes the picture (amount above zero on a base it was tested with).
    pub fn blue_tint_active(&self) -> bool {
        self.params().blue_tint > 0.0
    }

    /// Both grades give the same picture.
    pub fn same_result(&self, other: &Grade) -> bool {
        self.params() == other.params()
    }

    /// The same grade with Balanced bypassed (comparisons, ineligible bases).
    pub fn without_balanced(&self) -> Grade {
        Grade { balanced_table: None, ..*self }
    }

    /// Same Enhance and Adjust values, ignoring the Look and the RAW controls (used to match presets).
    pub fn same_sliders(&self, other: &Grade) -> bool {
        let strip = |g: &Grade| Grade {
            look_on: true,
            look: None,
            look_amount: 100.0,
            balanced_on: false,
            balanced_amount: 0.0,
            balanced_table: None,
            blue_tint: 0.0,
            blue_tint_ok: false,
            ..*g
        };
        strip(self) == strip(other)
    }

    /// Apply a preset's sliders, keeping the current Look and RAW controls.
    pub fn with_sliders_of(&self, preset: &Grade) -> Grade {
        Grade {
            look_on: self.look_on,
            look: self.look,
            look_amount: self.look_amount,
            balanced_on: self.balanced_on,
            balanced_amount: self.balanced_amount,
            balanced_table: self.balanced_table,
            blue_tint: self.blue_tint,
            blue_tint_ok: self.blue_tint_ok,
            ..*preset
        }
    }

    /// True when the grade changes nothing (all zero, or the active groups bypassed).
    /// Saves then keep the lossless metadata-only path.
    pub fn is_identity(&self) -> bool {
        self.params().is_zero()
    }

    /// Compile into lookup tables; `None` for an identity grade (callers then skip all work,
    /// which keeps output bytes identical).
    pub fn prepare(&self) -> Option<Prepared> {
        let p = self.params();
        if p.is_zero() {
            return None;
        }
        Some(Prepared::new(&p))
    }
}

// ---- Calibrated constants (docs/GRADING.md, "Calibration") -------------------------------------
//
// Fitted to aligned full-resolution reference exports of one backlit woodland panorama
// (11968 × 5984): black point from the black-point-only export, Enhance from the enhance-only
// export, brightness / temperature / vibrance jointly from the adjust-only export. The combined
// export was used only to choose the stage order and to check the result.

/// Black point: output change = −BP_LIFT × slider × (1 − luma)²; −41 lifts black by ≈12.9 levels.
const BP_LIFT: f32 = 0.1237;
/// Brightness, per channel: c + A·c^BR_POW·(1 − c), A = BR_GAIN × slider (capped for monotonicity).
const BR_GAIN: f32 = 1.095;
const BR_POW: f32 = 1.764;
const BR_CAP: f32 = 0.95;
/// Temperature: linear-light gains R × 2^(TEMP_R·t), B × 2^(TEMP_B·t), G unchanged.
const TEMP_R: f32 = 0.151;
const TEMP_B: f32 = -0.219;
/// Vibrance: chroma × (1 + VIB_GAIN·v·(1 − s)^VIB_POW), s = HSV saturation (v > 0).
const VIB_GAIN: f32 = 1.406;
const VIB_POW: f32 = 6.27;
/// Enhance is measured at strength 0.43 and scaled linearly from there (extrapolated above).
const ENH_REF: f32 = 0.43;
/// Enhance tone curve on the brightest channel (HSV value): V + Σ w_i·B_i(V), Bernstein degree 8
/// with both ends fixed, at the reference strength.
const ENH_CURVE: [f32; 7] = [-0.06991, -0.05724, 0.20214, -0.17115, 0.12070, 0.02160, 0.08075];
/// Enhance saturation gain (HSV, about the brightest channel) at the reference strength.
const ENH_SAT: f32 = 0.17177;

const TONE_N: usize = 1024;
const ENC_N: usize = 4096;

fn srgb_to_linear(c: f32) -> f32 {
    if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
}

fn linear_to_srgb(l: f32) -> f32 {
    if l <= 0.0031308 { l * 12.92 } else { 1.055 * l.powf(1.0 / 2.4) - 0.055 }
}

fn enhance_curve(v: f32, s: f32) -> f32 {
    // Bernstein basis of degree 8, terms 1…7 (ends stay put).
    let v = v.clamp(0.0, 1.0);
    let binom = [8.0, 28.0, 56.0, 70.0, 56.0, 28.0, 8.0];
    let mut d = 0.0;
    for (i, w) in ENH_CURVE.iter().enumerate() {
        let k = (i + 1) as i32;
        d += w * binom[i] * v.powi(k) * (1.0 - v).powi(8 - k);
    }
    v + s * d
}

/// Luma-additive tone change (black point, shadows, highlights, contrast) for luma `l` in 0…1.
fn tone(l: f32, p: &Params) -> f32 {
    let l = l.clamp(0.0, 1.0);
    let mut d = -BP_LIFT * p.black_point * (1.0 - l) * (1.0 - l);
    // Shadows / highlights: bumps peaking at 1/3 and 2/3 (not calibrated).
    d += 0.14 * p.shadows * 6.75 * l * (1.0 - l) * (1.0 - l);
    d += 0.14 * p.highlights * 6.75 * l * l * (1.0 - l);
    // Contrast: slope 1 ± 0.6 at mid gray (not calibrated).
    let tau = std::f32::consts::TAU;
    d -= p.contrast * 0.6 * (tau * l).sin() / tau;
    l + d
}

fn monotonic(mut t: Vec<f32>) -> Vec<f32> {
    for i in 1..t.len() {
        if t[i] < t[i - 1] {
            t[i] = t[i - 1];
        }
    }
    t
}

fn table(f: impl Fn(f32) -> f32) -> Vec<f32> {
    monotonic((0..=TONE_N).map(|i| f(i as f32 / TONE_N as f32)).collect())
}

#[inline]
fn lookup(t: &[f32], x: f32) -> f32 {
    if x >= 1.0 {
        return t[TONE_N] + (x - 1.0);
    }
    let x = x.max(0.0) * TONE_N as f32;
    let i = x as usize;
    let f = x - i as f32;
    t[i] + (t[(i + 1).min(TONE_N)] - t[i]) * f
}

/// A compiled grade. Apply per pixel (`apply`) or to whole RGB buffers (`apply_buffer`).
///
/// Stages: Balanced (camera table blended with the developed base) → Reduce blue tint →
/// Enhance (HSV value curve + saturation) → white balance and exposure (linear light) →
/// luma-additive tone (black point, shadows, highlights, contrast) → brightness per channel →
/// saturation and vibrance about luma → gamut compression → 8-bit.
pub struct Prepared {
    /// Enhance: value curve table and saturation gain, when active.
    enh: Option<(Vec<f32>, f32)>,
    /// Luma tone table, when any luma-additive control is active.
    tone: Option<Vec<f32>>,
    /// Per-channel brightness table, when active.
    bright: Option<Vec<f32>>,
    /// sRGB byte → linear.
    dec: [f32; 256],
    /// Linear 0…1 → sRGB (interpolated).
    enc: Vec<f32>,
    /// Linear-light gains (white balance × exposure); `None` when neutral.
    gains: Option<[f32; 3]>,
    /// Saturation × vibrance factor by HSV saturation (interpolated), when either is active.
    chroma: Option<Vec<f32>>,
    /// Look table and blend.
    look: Option<(Arc<Lut>, f32)>,
    /// Balanced table and blend.
    balanced: Option<(&'static Lut, f32)>,
    /// Reduce blue tint 0…1; 0 skips the stage.
    blue_tint: f32,
}

impl Prepared {
    fn new(p: &Params) -> Prepared {
        let enh = (p.enhance > 0.0).then(|| {
            let s = p.enhance / ENH_REF;
            (table(|v| enhance_curve(v, s)), 1.0 + ENH_SAT * s)
        });
        let tone_on = p.black_point != 0.0 || p.shadows != 0.0 || p.highlights != 0.0 || p.contrast != 0.0;
        let tone = tone_on.then(|| table(|l| tone(l, p)));
        let bright = (p.brightness != 0.0).then(|| {
            let a = (BR_GAIN * p.brightness).clamp(-BR_GAIN, BR_CAP);
            table(|c| c + a * c.powf(BR_POW) * (1.0 - c))
        });
        let mut dec = [0f32; 256];
        for (i, d) in dec.iter_mut().enumerate() {
            *d = srgb_to_linear(i as f32 / 255.0);
        }
        let enc = (0..=ENC_N).map(|i| linear_to_srgb(i as f32 / ENC_N as f32)).collect();
        let gains = if p.temperature != 0.0 || p.tint != 0.0 || p.exposure != 0.0 {
            let e = 2f32.powf(2.0 * p.exposure);
            let g = 2f32.powf(-0.20 * p.tint);
            Some([2f32.powf(TEMP_R * p.temperature) * e, g * e, 2f32.powf(TEMP_B * p.temperature) * e])
        } else {
            None
        };
        let chroma = (p.saturation != 0.0 || p.vibrance != 0.0).then(|| {
            let (sat, v) = (1.0 + p.saturation, p.vibrance);
            (0..=TONE_N)
                .map(|i| {
                    let w = (1.0 - i as f32 / TONE_N as f32).powf(VIB_POW);
                    let vib = if v >= 0.0 { 1.0 + VIB_GAIN * v * w } else { 1.0 + v * w };
                    (sat * vib).max(0.0)
                })
                .collect()
        });
        let look = p.look.and_then(|(id, a)| lut::get(id).map(|l| (l, a)));
        let balanced = p.balanced.map(|(t, a)| (t.lut(), a));
        Prepared { enh, tone, bright, dec, enc, gains, chroma, look, balanced, blue_tint: p.blue_tint }
    }

    #[inline]
    fn encode(&self, l: f32) -> f32 {
        if l >= 1.0 {
            return linear_to_srgb(l);
        }
        let x = l.max(0.0) * ENC_N as f32;
        let i = x as usize;
        let f = x - i as f32;
        self.enc[i] + (self.enc[(i + 1).min(ENC_N)] - self.enc[i]) * f
    }

    #[inline]
    fn decode(&self, c: f32) -> f32 {
        // Exact for 8-bit values; interpolated in between (after Enhance).
        let x = c.clamp(0.0, 1.0) * 255.0;
        let i = x as usize;
        let f = x - i as f32;
        if i >= 255 { self.dec[255] } else { self.dec[i] + (self.dec[i + 1] - self.dec[i]) * f }
    }

    /// Grade one sRGB pixel; result in 0…1 (sRGB encoded), before quantization.
    #[inline]
    pub fn apply_f(&self, px: [u8; 3]) -> [f32; 3] {
        self.apply_rgb([px[0] as f32 / 255.0, px[1] as f32 / 255.0, px[2] as f32 / 255.0])
    }

    /// Grade one sRGB value 0…1 (any precision); used for LUT export.
    #[inline]
    pub fn apply_rgb(&self, mut c: [f32; 3]) -> [f32; 3] {
        let luma = |c: &[f32; 3]| 0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2];

        // 0. Balanced: mix(base, table(base), amount) on the developed, ungraded base.
        if let Some((t, a)) = self.balanced {
            c = balanced::mix(t, c, a).map(|v| v.clamp(0.0, 1.0));
        }
        // Reduce blue tint, still on the developed base.
        if self.blue_tint > 0.0 {
            if let Some(l) = bluetint::reduce([self.decode(c[0]), self.decode(c[1]), self.decode(c[2])], self.blue_tint) {
                c = l.map(|v| self.encode(v).clamp(0.0, 1.0));
            }
        }
        // 1. Enhance: curve on the brightest channel, colors scaled with it and saturated about it.
        if let Some((curve, k)) = &self.enh {
            let v = c[0].max(c[1]).max(c[2]);
            if v > 1e-4 {
                let v2 = lookup(curve, v);
                let r = v2 / v * k;
                for x in c.iter_mut() {
                    *x = (v2 - (v - *x) * r).max(0.0);
                }
            }
        }
        // 2. White balance and exposure in linear light.
        if let Some(g) = self.gains {
            for (x, g) in c.iter_mut().zip(g) {
                *x = self.encode(self.decode(*x) * g);
            }
        }
        // 3. Luma-additive tone: every channel moves by the same amount (colorfulness kept).
        if let Some(t) = &self.tone {
            let l = luma(&c);
            let d = lookup(t, l.clamp(0.0, 1.0)) - l.clamp(0.0, 1.0);
            for x in c.iter_mut() {
                *x += d;
            }
        }
        // 4. Brightness per channel.
        if let Some(t) = &self.bright {
            for x in c.iter_mut() {
                *x = lookup(t, *x);
            }
        }
        // 5. Saturation and vibrance about the pixel's luma: grays never change.
        let l = luma(&c);
        let mut d = [c[0] - l, c[1] - l, c[2] - l];
        if let Some(t) = &self.chroma {
            let max = c[0].max(c[1]).max(c[2]);
            let min = c[0].min(c[1]).min(c[2]);
            let s = if max > 1e-4 { ((max - min) / max).clamp(0.0, 1.0) } else { 0.0 };
            let f = lookup(t, s);
            for x in d.iter_mut() {
                *x *= f;
            }
        }
        // 6. Gamut: shrink chroma towards the luma until every channel fits (keeps hue and luma).
        let l = l.clamp(0.0, 1.0);
        let mut t = 1.0f32;
        for x in d {
            if x > 1e-6 && l + x > 1.0 {
                t = t.min((1.0 - l) / x);
            } else if x < -1e-6 && l + x < 0.0 {
                t = t.min(l / -x);
            }
        }
        c = [l + d[0] * t, l + d[1] * t, l + d[2] * t];
        c = [c[0].clamp(0.0, 1.0), c[1].clamp(0.0, 1.0), c[2].clamp(0.0, 1.0)];
        // 7. Look table, blended with the graded value.
        if let Some((lut, a)) = &self.look {
            let o = lut.apply(c);
            for (x, o) in c.iter_mut().zip(o) {
                *x = (*x + (o - *x) * a).clamp(0.0, 1.0);
            }
        }
        c
    }

    #[inline]
    pub fn apply(&self, px: [u8; 3]) -> [u8; 3] {
        let c = self.apply_f(px);
        [(c[0] * 255.0 + 0.5) as u8, (c[1] * 255.0 + 0.5) as u8, (c[2] * 255.0 + 0.5) as u8]
    }

    /// The whole grade as a `.cube` 3D table (`lut::EXPORT_SIZE`³ entries).
    pub fn to_cube(&self, title: &str) -> String {
        lut::write_cube(title, lut::EXPORT_SIZE, |c| self.apply_rgb(c))
    }

    /// Grade a packed RGB8 buffer in place (all cores).
    pub fn apply_buffer(&self, rgb: &mut [u8]) {
        rgb.par_chunks_mut(3 * 4096).for_each(|chunk| {
            for px in chunk.chunks_exact_mut(3) {
                let o = self.apply([px[0], px[1], px[2]]);
                px.copy_from_slice(&o);
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn with(f: impl Fn(&mut Grade)) -> Grade {
        let mut g = Grade::default();
        f(&mut g);
        g
    }

    fn all_controls() -> Vec<(String, Grade)> {
        let mut v = Vec::new();
        for (name, _, acc) in ADJUST_FIELDS {
            for val in [-100.0, -40.0, 40.0, 100.0] {
                v.push((format!("{name} {val}"), with(|g| *acc(g) = val)));
            }
        }
        v.push(("Enhance 100".into(), with(|g| g.enhance = 100.0)));
        v
    }

    #[test]
    fn neutral_and_bypassed_grades_are_identity() {
        assert!(Grade::default().is_identity());
        assert!(Grade::default().prepare().is_none());
        // Enabled with strength zero.
        assert!(with(|g| {
            g.enhance_on = true;
            g.enhance = 0.0
        })
        .is_identity());
        // Bypassed groups with values set.
        let mut g = presets()[1].grade;
        assert!(!g.is_identity());
        g.enhance_on = false;
        g.adjust_on = false;
        assert!(g.is_identity());
    }

    #[test]
    fn greys_stay_neutral_except_white_balance() {
        for (name, g) in all_controls() {
            if name.starts_with("Temperature") || name.starts_with("Tint") {
                continue;
            }
            let p = g.prepare().unwrap();
            for v in (0..=255).step_by(5) {
                let o = p.apply([v, v, v]);
                assert!(o[0].abs_diff(o[1]) <= 1 && o[1].abs_diff(o[2]) <= 1, "{name}: {v} → {o:?}");
            }
        }
    }

    #[test]
    fn grey_ramps_stay_monotonic_and_in_range() {
        for (name, g) in all_controls() {
            let p = g.prepare().unwrap();
            let mut last = 0.0f32;
            for v in 0..=255u8 {
                let c = p.apply_f([v, v, v]);
                let y = 0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2];
                assert!(c.iter().all(|x| x.is_finite() && (0.0..=1.0).contains(x)), "{name}");
                assert!(y + 1e-4 >= last, "{name}: ramp drops at {v}");
                last = y;
            }
        }
    }

    #[test]
    fn black_point_direction() {
        let crush = with(|g| g.black_point = 100.0).prepare().unwrap();
        let lift = with(|g| g.black_point = -100.0).prepare().unwrap();
        assert_eq!(crush.apply([20, 20, 20]), [0, 0, 0]);
        assert!(lift.apply([0, 0, 0])[0] >= 20);
        assert_eq!(lift.apply([255, 255, 255]), [255, 255, 255]);
    }

    #[test]
    fn extreme_values_never_break() {
        let mut g = Grade::default();
        for (_, _, acc) in ADJUST_FIELDS {
            *acc(&mut g) = 100.0;
        }
        g.enhance = 100.0;
        let mut neg = g;
        for (_, _, acc) in ADJUST_FIELDS {
            *acc(&mut neg) = -100.0;
        }
        for g in [g, neg] {
            let p = g.prepare().unwrap();
            for r in (0..=255).step_by(17) {
                for gr in (0..=255).step_by(17) {
                    for b in (0..=255).step_by(17) {
                        let c = p.apply_f([r as u8, gr as u8, b as u8]);
                        assert!(c.iter().all(|x| x.is_finite() && (0.0..=1.0).contains(x)));
                    }
                }
            }
        }
    }

    #[test]
    fn vibrance_favors_muted_colors() {
        let p = with(|g| g.vibrance = 100.0).prepare().unwrap();
        let chroma = |c: [u8; 3]| *c.iter().max().unwrap() as f32 - *c.iter().min().unwrap() as f32;
        let muted = [120u8, 128, 140];
        let strong = [200u8, 60, 40];
        let gain_muted = chroma(p.apply(muted)) / chroma(muted);
        let gain_strong = chroma(p.apply(strong)) / chroma(strong);
        assert!(gain_muted > 1.3 && gain_muted > gain_strong + 0.25, "{gain_muted} vs {gain_strong}");
        // Saturation −100 gives gray.
        let bw = with(|g| g.saturation = -100.0).prepare().unwrap();
        let o = bw.apply(strong);
        assert!(o[0].abs_diff(o[1]) <= 1 && o[1].abs_diff(o[2]) <= 1);
    }

    #[test]
    fn temperature_direction() {
        let cool = with(|g| g.temperature = -50.0).prepare().unwrap();
        let o = cool.apply([128, 128, 128]);
        assert!(o[2] > o[0], "cool gray {o:?}");
        let warm = with(|g| g.temperature = 50.0).prepare().unwrap();
        let o = warm.apply([128, 128, 128]);
        assert!(o[0] > o[2], "warm gray {o:?}");
    }

    #[test]
    fn buffer_matches_per_pixel() {
        let p = presets()[1].grade.prepare().unwrap();
        let mut buf: Vec<u8> = (0..3 * 10_000).map(|i| ((i * 37) % 256) as u8).collect();
        let orig = buf.clone();
        p.apply_buffer(&mut buf);
        for (o, i) in buf.chunks(3).zip(orig.chunks(3)) {
            assert_eq!(o, p.apply([i[0], i[1], i[2]]));
        }
    }

    #[test]
    fn look_blend_and_bypass() {
        // A look that inverts every channel.
        let inv = crate::lut::Lut::parse(&crate::lut::write_cube("inv", 9, |c| [1.0 - c[0], 1.0 - c[1], 1.0 - c[2]]), "x").unwrap();
        let id = crate::lut::register(inv);
        let full = with(|g| g.look = Some(id));
        let p = full.prepare().unwrap();
        assert_eq!(p.apply([10, 128, 250]), [245, 127, 5]);
        let half = with(|g| {
            g.look = Some(id);
            g.look_amount = 50.0;
        });
        let o = half.prepare().unwrap().apply([0, 255, 100]);
        assert!(o.iter().all(|&v| (126..=129).contains(&v)), "{o:?}");
        // Amount 0 or bypassed: identity, so saves stay lossless.
        assert!(with(|g| {
            g.look = Some(id);
            g.look_amount = 0.0;
        })
        .is_identity());
        assert!(with(|g| {
            g.look = Some(id);
            g.look_on = false;
        })
        .is_identity());
        // Presets keep the look.
        let w = full.with_sliders_of(&presets()[1].grade);
        assert_eq!(w.look, Some(id));
        assert!(w.same_sliders(&presets()[1].grade));
    }

    #[test]
    fn exported_cube_matches_the_grade() {
        let p = presets()[1].grade.prepare().unwrap();
        let lut = crate::lut::Lut::parse(&p.to_cube("woodland"), "x").unwrap();
        assert_eq!(lut.describe(), "33³");
        let (mut sum, mut max, mut n) = (0f64, 0f32, 0);
        for i in 0..20_000u32 {
            let px = [(i * 37 % 256) as u8, (i * 101 % 256) as u8, (i * 59 % 256) as u8];
            let a = p.apply_f(px);
            let b = lut.apply([px[0] as f32 / 255.0, px[1] as f32 / 255.0, px[2] as f32 / 255.0]);
            for c in 0..3 {
                let d = (a[c] - b[c]).abs() * 255.0;
                sum += d as f64;
                max = max.max(d);
                n += 1;
            }
        }
        let mean = sum / n as f64;
        assert!(mean < 0.5 && max < 6.0, "mean {mean:.2} max {max:.2} levels");
    }

    fn balanced(t: balanced::Table, amount: f32) -> Grade {
        with(|g| {
            g.balanced_on = true;
            g.balanced_amount = amount;
            g.balanced_table = Some(t);
        })
    }

    #[test]
    fn balanced_original_and_zero_are_identity() {
        use balanced::Table;
        // Original (off), zero amount, or no table for this base: nothing to do.
        let mut g = balanced(Table::X5V1, 50.0);
        assert!(!g.is_identity());
        g.balanced_on = false;
        assert!(g.is_identity() && g.prepare().is_none());
        assert!(balanced(Table::X5V1, 0.0).is_identity());
        assert!(balanced(Table::X5V1, 100.0).without_balanced().is_identity());
        // The default amount is the conservative starting point.
        assert_eq!(Grade::default().balanced_amount, 50.0);
        assert!(!Grade::default().balanced_on);
    }

    #[test]
    fn balanced_full_strength_equals_loading_the_table_alone() {
        use balanced::Table;
        for t in Table::ALL {
            let b = balanced(t, 100.0).prepare().unwrap();
            let id = lut::register(t.lut().clone());
            let look = with(|g| g.look = Some(id)).prepare().unwrap();
            for i in 0..4096u32 {
                let px = [(i * 37 % 256) as u8, (i * 101 % 256) as u8, (i * 59 % 256) as u8];
                let (a, c) = (b.apply(px), look.apply(px));
                assert!(a.iter().zip(c).all(|(x, y)| x.abs_diff(y) <= 1), "{} {px:?}: {a:?} vs {c:?}", t.id());
            }
            // Grays stay exact at any amount.
            for a in [50.0, 100.0] {
                let p = balanced(t, a).prepare().unwrap();
                for v in 0..=255u8 {
                    assert_eq!(p.apply([v, v, v]), [v, v, v], "{} {a} gray {v}", t.id());
                }
            }
        }
    }

    #[test]
    fn balanced_runs_before_enhance_adjust_and_look() {
        use balanced::Table;
        let woodland = presets()[1].grade;
        let both = Grade { balanced_on: true, balanced_amount: 50.0, balanced_table: Some(Table::X5V1), ..woodland }.prepare().unwrap();
        let w = woodland.prepare().unwrap();
        for px in [[121u8, 174, 183], [0, 160, 230], [100, 145, 61], [212, 138, 121]] {
            let base = [px[0] as f32 / 255.0, px[1] as f32 / 255.0, px[2] as f32 / 255.0];
            let pre = balanced::mix(Table::X5V1.lut(), base, 0.5);
            let want = w.apply_rgb(pre);
            let got = both.apply_rgb(base);
            assert!((0..3).all(|c| (want[c] - got[c]).abs() < 1e-5), "{px:?}");
        }
        // Presets change only the adjustments and keep Balanced; matching ignores it.
        let g = balanced(Table::X5V1, 70.0).with_sliders_of(&woodland);
        assert!(g.balanced_on && g.balanced_amount == 70.0 && g.balanced_table == Some(Table::X5V1));
        assert!(g.same_sliders(&woodland));
        let n = g.with_sliders_of(&presets()[0].grade);
        assert!(n.balanced_active() && n.same_sliders(&Grade::default()));
        // Baked LUTs include Balanced.
        let cube = lut::Lut::parse(&balanced(Table::X5V1, 100.0).prepare().unwrap().to_cube("b"), "b").unwrap();
        let o = cube.apply([121.0 / 255.0, 174.0 / 255.0, 183.0 / 255.0]).map(|v| (v * 255.0).round() as i32);
        assert!((o[0] - 128).abs() <= 1 && (o[1] - 172).abs() <= 1 && (o[2] - 186).abs() <= 1, "{o:?}");
    }

    #[test]
    fn an_identical_look_never_applies_twice() {
        use balanced::Table;
        // The same contents under another name, loaded as a look.
        let renamed = lut::Lut::parse(&lut::write_cube("renamed", 33, |c| Table::X2V1.lut().apply(c)), "x").unwrap();
        assert!(renamed.same_table(&lut::Lut::parse(&lut::write_cube("other", 33, |c| Table::X2V1.lut().apply(c)), "y").unwrap()));
        let id = lut::register(Table::X2V1.lut().clone());
        let mut g = balanced(Table::X2V1, 100.0);
        g.look = Some(id);
        assert!(!g.balanced_active(), "the look replaces Balanced");
        let once = with(|g| g.look = Some(id)).prepare().unwrap();
        let p = g.prepare().unwrap();
        assert_eq!(p.apply([0, 160, 230]), once.apply([0, 160, 230]));
        // A different look keeps both.
        let inv = lut::register(lut::Lut::parse(&lut::write_cube("inv", 9, |c| [1.0 - c[0], 1.0 - c[1], 1.0 - c[2]]), "x").unwrap());
        g.look = Some(inv);
        assert!(g.balanced_active());
    }

    /// `cargo test --release grade_8k -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn grade_8k_benchmark() {
        let (w, h) = (8192usize, 4096usize);
        let mut buf: Vec<u8> = (0..w * h * 3).map(|i| (i % 251) as u8).collect();
        let p = presets()[1].grade.prepare().unwrap();
        let t = std::time::Instant::now();
        p.apply_buffer(&mut buf);
        println!("graded {w} × {h} in {:.0} ms ({} MB buffer)", t.elapsed().as_secs_f64() * 1000.0, buf.len() / 1_000_000);
        // One view (1920 × 1080), fastest of 40 runs. Pale blue is the slowest case of Reduce blue tint.
        let blue = with(|g| (g.blue_tint, g.blue_tint_ok) = (60.0, true)).prepare().unwrap();
        for (name, p) in [("preset", &p), ("blue tint", &blue)] {
            let best = (0..40).map(|_| {
                let mut view: Vec<u8> = (0..1920 * 1080).flat_map(|i| [150, 165 + (i % 9) as u8, 185]).collect();
                let t = std::time::Instant::now();
                p.apply_buffer(&mut view);
                t.elapsed().as_secs_f64() * 1000.0
            });
            println!("{name} 1920 × 1080: {:.1} ms", best.fold(f64::MAX, f64::min));
        }
    }
}
