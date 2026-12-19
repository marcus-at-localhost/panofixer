//! Non-destructive colour grading for still JPEGs: a global per-pixel transform shared by the
//! viewer, flat exports and full-resolution saves. The original pixels are never changed; a
//! `Grade` is a small settings snapshot that is compiled into lookup tables (`Prepared`).
//!
//! Scales are Pano360's own (sliders −100…100, Enhance 0…100). They are an approximate look and
//! are not calibrated against any other program. See docs/GRADING.md.
//!
//! Order: white balance and exposure in linear RGB → tone curve on luma (black point, shadows,
//! highlights, contrast, brightness) with hue-preserving chroma handling → saturation and
//! vibrance around neutral → gamut compression towards the pixel's own luma → 8-bit output.
//! Neutral greys stay neutral for every control except Temperature and Tint.

use rayon::prelude::*;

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
        }
    }
}

/// The manual sliders in display order: (label, tooltip, accessor).
pub type Field = (&'static str, &'static str, fn(&mut Grade) -> &mut f32);

pub const ADJUST_FIELDS: [Field; 10] = [
    ("Exposure", "Overall light, applied in linear light (±100 = ±2 stops on Pano360's scale)", |g| &mut g.exposure),
    ("Highlights", "Darken (−) or brighten (+) the bright tones; black and white stay fixed", |g| &mut g.highlights),
    ("Shadows", "Brighten (+) or darken (−) the dark tones; black and white stay fixed", |g| &mut g.shadows),
    ("Contrast", "S-curve around the middle grey", |g| &mut g.contrast),
    ("Brightness", "Midtones lighter (+) or darker (−); black and white stay fixed", |g| &mut g.brightness),
    ("Black point", "+ deepens blacks (more of the darkest tones become black), − lifts them (faded look)", |g| &mut g.black_point),
    ("Saturation", "All colours stronger (+) or weaker (−); −100 = black and white", |g| &mut g.saturation),
    ("Vibrance", "Boosts muted colours more than already strong ones; greys stay grey", |g| &mut g.vibrance),
    ("Temperature", "Cooler (−, bluer) or warmer (+, more yellow)", |g| &mut g.temperature),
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
        Preset { name: "Neutral", tip: "No colour changes", grade: Grade::default() },
        Preset {
            name: "Woodland backlight (approx.)",
            tip: "Transcribed slider positions from a reference screenshot of another editor (Enhance 43 and the Adjust values). \
                  The scales are not calibrated, so the result is only an approximate look.",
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
            },
        },
    ]
}

/// Effective strengths, each −1…1, after bypass switches and Enhance are folded in.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
struct Params {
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
            };
        }
        if self.enhance_on {
            // Enhance: a fixed blend of gentle shadow lift, highlight roll-off and selective vibrance,
            // scaled linearly from identity by its strength (a first guess, not a fitted model).
            let e = unit(self.enhance).max(0.0);
            p.shadows = (p.shadows + 0.35 * e).clamp(-1.0, 1.0);
            p.highlights = (p.highlights - 0.30 * e).clamp(-1.0, 1.0);
            p.contrast = (p.contrast + 0.10 * e).clamp(-1.0, 1.0);
            p.vibrance = (p.vibrance + 0.40 * e).clamp(-1.0, 1.0);
            p.saturation = (p.saturation + 0.05 * e).clamp(-1.0, 1.0);
        }
        p
    }

    /// True when the grade changes nothing (all zero, or the active groups bypassed).
    /// Saves then keep the lossless metadata-only path.
    pub fn is_identity(&self) -> bool {
        self.params().is_zero()
    }

    /// Any Adjust slider away from zero (whether or not the group is bypassed).
    pub fn adjust_values_set(&self) -> bool {
        let mut g = *self;
        ADJUST_FIELDS.iter().any(|f| f.2(&mut g).abs() > 1e-3)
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

const TONE_N: usize = 1024;
const ENC_N: usize = 4096;

fn srgb_to_linear(c: f32) -> f32 {
    if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
}

fn linear_to_srgb(l: f32) -> f32 {
    if l <= 0.0031308 { l * 12.92 } else { 1.055 * l.powf(1.0 / 2.4) - 0.055 }
}

/// Tone curve on luma in 0…1. Every step keeps 0 → 0 and 1 → 1 (except the black point) and is
/// monotonic for all slider values; the table is additionally forced to be non-decreasing.
fn tone(l: f32, p: &Params) -> f32 {
    let mut l = l.clamp(0.0, 1.0);
    // Black point: + raises the input black (crush), − raises the output black (lift).
    if p.black_point > 0.0 {
        let b = 0.12 * p.black_point;
        l = ((l - b) / (1.0 - b)).max(0.0);
    } else if p.black_point < 0.0 {
        let lift = 0.10 * -p.black_point;
        l = lift + (1.0 - lift) * l;
    }
    // Shadows and highlights: bumps peaking at 1/3 and 2/3, zero at both ends.
    l += 0.14 * p.shadows * 6.75 * l * (1.0 - l) * (1.0 - l);
    l += 0.14 * p.highlights * 6.75 * l * l * (1.0 - l);
    // Contrast: slope 1 + 0.6c in the middle, 1 − 0.6c at the ends.
    let tau = std::f32::consts::TAU;
    l -= p.contrast * 0.6 * (tau * l).sin() / tau;
    // Brightness: midtone gamma, ends fixed.
    if p.brightness != 0.0 {
        l = l.clamp(0.0, 1.0).powf(2f32.powf(-0.8 * p.brightness));
    }
    l.clamp(0.0, 1.0)
}

/// A compiled grade. Apply per pixel (`apply`) or to whole RGB buffers (`apply_buffer`).
pub struct Prepared {
    p: Params,
    tone: Vec<f32>,
    /// sRGB byte → linear.
    dec: [f32; 256],
    /// Linear 0…1 → sRGB (interpolated).
    enc: Vec<f32>,
    /// Linear-light gains (white balance × exposure); `None` when neutral.
    gains: Option<[f32; 3]>,
    sat: f32,
}

impl Prepared {
    fn new(p: &Params) -> Prepared {
        let mut tone: Vec<f32> = (0..=TONE_N).map(|i| tone(i as f32 / TONE_N as f32, p)).collect();
        for i in 1..tone.len() {
            if tone[i] < tone[i - 1] {
                tone[i] = tone[i - 1];
            }
        }
        let mut dec = [0f32; 256];
        for (i, d) in dec.iter_mut().enumerate() {
            *d = srgb_to_linear(i as f32 / 255.0);
        }
        let enc = (0..=ENC_N).map(|i| linear_to_srgb(i as f32 / ENC_N as f32)).collect();
        let gains = if p.temperature != 0.0 || p.tint != 0.0 || p.exposure != 0.0 {
            // Temperature tilts red against blue, tint moves green; normalised so a grey keeps its
            // luminance before exposure (±2 stops at ±1).
            let r = 2f32.powf(0.25 * p.temperature);
            let b = 2f32.powf(-0.25 * p.temperature);
            let g = 2f32.powf(-0.20 * p.tint);
            let y = 0.2126 * r + 0.7152 * g + 0.0722 * b;
            let e = 2f32.powf(2.0 * p.exposure);
            Some([r / y * e, g / y * e, b / y * e])
        } else {
            None
        };
        Prepared { p: *p, tone, dec, enc, gains, sat: 1.0 + p.saturation }
    }

    #[inline]
    fn tone_at(&self, l: f32) -> f32 {
        if l >= 1.0 {
            // Above white (positive exposure): keep the white end's slope, gamut step clips.
            return self.tone[TONE_N] + (l - 1.0);
        }
        let x = l.max(0.0) * TONE_N as f32;
        let i = x as usize;
        let f = x - i as f32;
        self.tone[i] + (self.tone[(i + 1).min(TONE_N)] - self.tone[i]) * f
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

    /// Grade one sRGB pixel; result in 0…1 (sRGB encoded), before quantisation.
    #[inline]
    pub fn apply_f(&self, px: [u8; 3]) -> [f32; 3] {
        let mut c = match self.gains {
            Some(g) => [
                self.encode(self.dec[px[0] as usize] * g[0]),
                self.encode(self.dec[px[1] as usize] * g[1]),
                self.encode(self.dec[px[2] as usize] * g[2]),
            ],
            None => [px[0] as f32 / 255.0, px[1] as f32 / 255.0, px[2] as f32 / 255.0],
        };
        let luma = |c: &[f32; 3]| 0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2];
        let l = luma(&c);
        let l2 = self.tone_at(l);
        // Chroma follows the tone change gently (square root of the luma ratio) so lifted shadows
        // don't turn neon and darkened highlights don't turn grey.
        let k = if l > 1e-4 { (l2 / l).sqrt().clamp(0.6, 1.6) } else { 1.0 };
        let mut d = [(c[0] - l) * k, (c[1] - l) * k, (c[2] - l) * k];
        // Saturation and vibrance around the pixel's own luma: greys (d = 0) never change.
        let max = d[0].max(d[1]).max(d[2]) + l2;
        let min = d[0].min(d[1]).min(d[2]) + l2;
        let s0 = if max > 1e-4 { ((max - min) / max).clamp(0.0, 1.0) } else { 0.0 };
        let v = self.p.vibrance;
        let vib = if v >= 0.0 { 1.0 + v * (1.0 - s0) * (1.0 - s0) } else { 1.0 + v * (1.0 - 0.5 * s0) };
        let f = (self.sat * vib).max(0.0);
        for x in d.iter_mut() {
            *x *= f;
        }
        // Gamut: shrink chroma towards the luma until every channel fits (keeps hue and luma).
        let l2 = l2.clamp(0.0, 1.0);
        let mut t = 1.0f32;
        for x in d {
            if x > 1e-6 && l2 + x > 1.0 {
                t = t.min((1.0 - l2) / x);
            } else if x < -1e-6 && l2 + x < 0.0 {
                t = t.min(l2 / -x);
            }
        }
        c = [l2 + d[0] * t, l2 + d[1] * t, l2 + d[2] * t];
        [c[0].clamp(0.0, 1.0), c[1].clamp(0.0, 1.0), c[2].clamp(0.0, 1.0)]
    }

    #[inline]
    pub fn apply(&self, px: [u8; 3]) -> [u8; 3] {
        let c = self.apply_f(px);
        [(c[0] * 255.0 + 0.5) as u8, (c[1] * 255.0 + 0.5) as u8, (c[2] * 255.0 + 0.5) as u8]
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
    fn vibrance_favours_muted_colours() {
        let p = with(|g| g.vibrance = 100.0).prepare().unwrap();
        let chroma = |c: [u8; 3]| *c.iter().max().unwrap() as f32 - *c.iter().min().unwrap() as f32;
        let muted = [120u8, 128, 140];
        let strong = [200u8, 60, 40];
        let gain_muted = chroma(p.apply(muted)) / chroma(muted);
        let gain_strong = chroma(p.apply(strong)) / chroma(strong);
        assert!(gain_muted > 1.5 && gain_muted > gain_strong + 0.3, "{gain_muted} vs {gain_strong}");
        // Saturation −100 gives grey.
        let bw = with(|g| g.saturation = -100.0).prepare().unwrap();
        let o = bw.apply(strong);
        assert!(o[0].abs_diff(o[1]) <= 1 && o[1].abs_diff(o[2]) <= 1);
    }

    #[test]
    fn temperature_direction() {
        let cool = with(|g| g.temperature = -50.0).prepare().unwrap();
        let o = cool.apply([128, 128, 128]);
        assert!(o[2] > o[0], "cool grey {o:?}");
        let warm = with(|g| g.temperature = 50.0).prepare().unwrap();
        let o = warm.apply([128, 128, 128]);
        assert!(o[0] > o[2], "warm grey {o:?}");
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
    }
}
