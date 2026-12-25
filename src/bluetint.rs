//! Reduce blue tint: weakens pale blue in developed X5 RAW panoramas, such as the cast on white
//! walls, paper and shade, and keeps strong blue, such as a clear sky. Lightness never changes and
//! grays stay gray.
//!
//! Tested on X5 photos developed with the Natural profile only, so it is offered for nothing else.

use crate::balanced;

/// Stable ID, also written into the provenance.
pub const ID: &str = "blue-tint-x5-v1";
/// Every X5 DNG opens with this amount (percent). In a comparison without labels it was preferred
/// over the unchanged picture for 10 of 10 photos.
pub const DEFAULT_AMOUNT: f32 = 60.0;

/// CIE Lab hue in degrees: the effect fades in, is full from cyan-blue to blue-violet, fades out.
const HUE_IN: (f32, f32) = (205.0, 240.0);
const HUE_OUT: (f32, f32) = (300.0, 325.0);
/// CIE Lab chroma: full effect up to the first value, none from the second.
const CHROMA_OUT: (f32, f32) = (14.0, 40.0);

/// D65 white, X and Z (Y = 1).
const WHITE_X: f32 = 0.950456;
const WHITE_Z: f32 = 1.088754;

/// Whether photos of this camera layout (TIFF Model, sensor size) can have the control at all.
pub fn for_camera(model: &str, sensor: (usize, usize)) -> bool {
    (model, sensor) == balanced::Table::X5V1.camera()
}

/// Whether this development can use it (Natural as tested), or a short reason why not.
pub fn available(model: &str, sensor: (usize, usize), profile_id: &str, profile_revision: &str, engine_version: &str) -> Result<(), &'static str> {
    if !for_camera(model, sensor) {
        return Err("Only for X5 photos");
    }
    if (profile_id, profile_revision) != (balanced::PROFILE_ID, balanced::Table::X5V1.profile_revision()) {
        return Err("Only with the Natural profile");
    }
    if engine_version.trim() != balanced::ENGINE_VERSION {
        return Err("Only with RawTherapee 5.13");
    }
    Ok(())
}

/// "blue-tint-x5-v1 60%" for provenance and reports.
pub fn label(amount: f32) -> String {
    format!("{ID} {}%", amount.round() as i32)
}

fn smooth(x: f32, (a, b): (f32, f32)) -> f32 {
    let t = ((x - a) / (b - a)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// How much a color takes part, 0…1, from its CIE Lab a* and b* (b* below zero).
fn weight(a: f32, b: f32) -> f32 {
    if b >= 0.0 {
        return 0.0;
    }
    let chroma = (a * a + b * b).sqrt();
    if chroma >= CHROMA_OUT.1 {
        return 0.0;
    }
    // b* is negative here, so the hue is between 180° and 360°.
    let hue = 270.0 + arc_tangent(a / -b);
    smooth(hue, HUE_IN) * (1.0 - smooth(hue, HUE_OUT)) * (1.0 - smooth(chroma, CHROMA_OUT))
}

/// Arc tangent in degrees, within 0.01° (much faster than the exact one; this runs for every pixel).
fn arc_tangent(x: f32) -> f32 {
    let flip = x.abs() > 1.0;
    let t = if flip { 1.0 / x } else { x };
    let s = t * t;
    let p = t * (0.999_866 + s * (-0.330_299_5 + s * (0.180_141 + s * (-0.085_156_35 + s * 0.020_845_1))));
    let r = if flip { std::f32::consts::FRAC_PI_2.copysign(x) - p } else { p };
    r.to_degrees()
}

/// Cube root of a positive number: a first guess from the exponent, then two Newton steps.
fn cube_root(t: f32) -> f32 {
    let y = f32::from_bits(t.to_bits() / 3 + 0x2a51_4067);
    let y = (2.0 * y + t / (y * y)) / 3.0;
    (2.0 * y + t / (y * y)) / 3.0
}

fn lab_f(t: f32) -> f32 {
    if t > 0.008856 { cube_root(t) } else { 7.787 * t + 16.0 / 116.0 }
}

fn lab_inv(f: f32) -> f32 {
    if f > 0.206893 { f * f * f } else { (f - 16.0 / 116.0) / 7.787 }
}

/// One pixel in linear light, amount 0…1. `None` when it stays exactly as it is.
#[inline]
pub fn reduce([r, g, b]: [f32; 3], amount: f32) -> Option<[f32; 3]> {
    let y = 0.212671 * r + 0.715160 * g + 0.072169 * b;
    let z = (0.019334 * r + 0.119193 * g + 0.950227 * b) / WHITE_Z;
    // Every hue in range has a negative b*: skip all other colors early.
    if z <= y {
        return None;
    }
    let x = (0.412453 * r + 0.357580 * g + 0.180423 * b) / WHITE_X;
    let (fx, fy, fz) = (lab_f(x), lab_f(y), lab_f(z));
    let w = weight(500.0 * (fx - fy), 200.0 * (fy - fz));
    if w <= 0.0 {
        return None;
    }
    // Scaling a* and b* moves f(x) and f(z) towards f(y); y, and with it the lightness, stays.
    let k = 1.0 - amount * w;
    let x = lab_inv(fy + (fx - fy) * k) * WHITE_X;
    let z = lab_inv(fy + (fz - fy) * k) * WHITE_Z;
    Some([
        3.240479 * x - 1.537150 * y - 0.498535 * z,
        -0.969256 * x + 1.875991 * y + 0.041556 * z,
        0.055648 * x - 0.204043 * y + 1.057311 * z,
    ])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::grade::Grade;

    fn at(amount: f32) -> Grade {
        Grade { blue_tint: amount, blue_tint_ok: true, ..Default::default() }
    }

    /// Input, then output at 60 % and 100 %, from the prototype that was compared on photos.
    const CHECKS: [([u8; 3], [u8; 3], [u8; 3]); 14] = [
        ([200, 212, 228], [206, 211, 217], [210, 210, 210]),
        ([150, 165, 185], [158, 164, 172], [163, 163, 163]),
        ([100, 110, 125], [105, 109, 115], [109, 109, 109]),
        ([60, 68, 80], [65, 67, 72], [67, 67, 67]),
        ([220, 226, 236], [223, 225, 229], [225, 225, 225]),
        ([175, 195, 215], [186, 193, 201], [192, 192, 192]),
        ([140, 170, 205], [155, 168, 186], [163, 168, 174]),
        ([70, 130, 200], [70, 130, 200], [70, 130, 200]),
        ([170, 190, 195], [174, 189, 193], [176, 188, 191]),
        ([190, 185, 205], [188, 186, 194], [187, 187, 187]),
        ([121, 174, 183], [125, 173, 181], [128, 173, 180]),
        ([200, 180, 160], [200, 180, 160], [200, 180, 160]),
        ([20, 24, 32], [23, 24, 27], [24, 24, 24]),
        ([245, 248, 255], [246, 247, 250], [247, 247, 247]),
    ];

    #[test]
    fn matches_the_prototype_within_one_level() {
        let (medium, full) = (at(60.0).prepare().unwrap(), at(100.0).prepare().unwrap());
        for (i, m, f) in CHECKS {
            for (got, want) in [(medium.apply(i), m), (full.apply(i), f)] {
                assert!(got.iter().zip(want).all(|(a, b)| a.abs_diff(b) <= 1), "{i:?}: {got:?}, expected {want:?}");
            }
        }
    }

    #[test]
    fn fast_math_is_close_enough() {
        for i in 1..=2000 {
            let t = i as f32 / 1500.0;
            assert!((cube_root(t) - t.cbrt()).abs() < 2e-5 * t.cbrt().max(0.1), "cube root of {t}");
            for x in [t * 20.0, -t, 1.0 / t] {
                assert!((arc_tangent(x) - x.atan().to_degrees()).abs() < 0.01, "arc tangent of {x}");
            }
        }
    }

    #[test]
    fn zero_or_an_untested_base_changes_nothing() {
        assert!(at(0.0).is_identity());
        assert!(Grade { blue_tint_ok: false, ..at(60.0) }.is_identity());
        assert!(!at(60.0).is_identity());
    }

    #[test]
    fn other_colors_stay_exact() {
        let p = at(100.0).prepare().unwrap();
        for v in 0..=255u8 {
            assert_eq!(p.apply([v, v, v]), [v, v, v]);
        }
        // Clear-sky blue, skin, grass, brick, violet and yellow.
        for c in [[37, 125, 244], [0, 160, 230], [224, 180, 160], [100, 145, 61], [179, 63, 46], [170, 90, 190], [240, 220, 60]] {
            assert_eq!(p.apply(c), c);
        }
    }

    /// Along a ramp from gray to strong blue the blue never turns back: no visible edge in a sky.
    #[test]
    fn a_blue_ramp_stays_in_order() {
        for amount in [60.0, 100.0] {
            let p = at(amount).prepare().unwrap();
            for level in [0.25f32, 0.5, 0.8] {
                let (mut last, mut step) = (0.0f32, 0.0f32);
                for i in 0..=1000 {
                    let t = i as f32 / 1000.0 * 0.5;
                    let c = p.apply_rgb([level * (1.0 - t), level * (1.0 - t * 0.4), level + (1.0 - level) * t * 0.6]);
                    let blue = c[2] - c[0];
                    assert!(blue >= last - 1e-4, "{amount} % at {level}: {blue} after {last}");
                    step = step.max(blue - last);
                    last = blue;
                }
                assert!(step < 0.004, "{amount} % at {level}: a step of {step}");
            }
        }
    }

    #[test]
    fn only_for_x5_natural_as_tested() {
        let (x5, x2) = (balanced::Table::X5V1.camera(), balanced::Table::X2V1.camera());
        let ok = |c: (&str, (usize, usize)), p, r, e| available(c.0, c.1, p, r, e).is_ok();
        assert!(ok(x5, "natural", "x5-rt-2", "5.13"));
        assert!(!ok(x2, "natural", "x5-rt-2", "5.13"));
        assert!(!ok(x5, "soft", "x5-rt-2", "5.13"));
        assert!(!ok(x5, "natural", "x5-rt-1", "5.13"));
        assert!(!ok(x5, "natural", "x5-rt-2", "5.12"));
        assert_eq!(label(DEFAULT_AMOUNT), "blue-tint-x5-v1 60%");
    }
}
