//! The generated demo picture: a meadow with a path, distant hills and a tripod under the camera.
//! Also included by the `make_test_pano` example.

/// Color of the tripod under the camera, darker than anything around it (for the retouch check).
pub const TRIPOD: [u8; 3] = [46, 50, 38];

type V3 = [f32; 3];

fn mix(a: V3, b: V3, t: f32) -> V3 {
    std::array::from_fn(|i| a[i] + (b[i] - a[i]) * t)
}

fn scale(a: V3, k: f32) -> V3 {
    a.map(|v| v * k)
}

/// Smooth step from 0 at `a` to 1 at `b`; `a` may be the larger one.
fn smooth(a: f32, b: f32, x: f32) -> f32 {
    let t = ((x - a) / (b - a)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn hash(x: f32, y: f32) -> f32 {
    let (x, y) = ((x * 123.34).rem_euclid(1.0), (y * 345.45).rem_euclid(1.0));
    let d = x * (x + 34.345) + y * (y + 34.345);
    ((x + d) * (y + d)).rem_euclid(1.0)
}

fn noise(x: f32, y: f32) -> f32 {
    let (ix, iy) = (x.floor(), y.floor());
    let ease = |f: f32| f * f * (3.0 - 2.0 * f);
    let (fx, fy) = (ease(x - ix), ease(y - iy));
    let row = |y: f32| hash(ix, y) + (hash(ix + 1.0, y) - hash(ix, y)) * fx;
    row(iy) + (row(iy + 1.0) - row(iy)) * fy
}

/// Five octaves of noise, about 0 to 1.
fn clouds(mut x: f32, mut y: f32) -> f32 {
    let (mut sum, mut a) = (0.0, 0.5);
    for _ in 0..5 {
        sum += a * noise(x, y);
        (x, y) = (x * 2.03 + 7.1, y * 2.03 + 7.1);
        a *= 0.5;
    }
    sum
}

/// The meadow seen in direction `d` (x right, y up, z forward).
fn color(d: V3) -> V3 {
    let el = d[1].clamp(-1.0, 1.0).asin();
    if d[1] < -0.006 {
        return ground(d);
    }
    // Sky with a low sun and clouds.
    let sun = [-0.352, 0.241, 0.904];
    let mut c = mix([0.93, 0.84, 0.70], [0.25, 0.47, 0.74], smooth(-0.02, 0.75, el));
    let s = (d[0] * sun[0] + d[1] * sun[1] + d[2] * sun[2]).max(0.0);
    let glow = 0.35 * s.powi(10) + 0.5 * s.powi(120) + 3.0 * smooth(0.9988, 0.9994, s);
    c = [c[0] + glow, c[1] + 0.75 * glow, c[2] + 0.4 * glow];
    if d[1] > 0.02 {
        let (x, y) = (d[0] / (d[1] + 0.12), d[2] / (d[1] + 0.12));
        let white = mix([0.80, 0.80, 0.84], [1.0, 0.96, 0.9], clouds(x * 2.0, y * 2.0));
        c = mix(c, white, smooth(0.48, 0.78, clouds(x * 0.9 + 3.0, y * 0.9 + 3.0)) * 0.8 * smooth(0.02, 0.2, d[1]));
    }
    // Four ridges, from pale and far to dark and near; the nearest one has trees.
    let n = d[0].hypot(d[2]).max(1e-6);
    let (ax, az) = (d[0] / n, d[2] / n);
    for i in 0..4 {
        let f = i as f32;
        let k = 1.8 + f * 1.3;
        let mut top = 0.24 - f * 0.058 + 0.20 * (clouds(ax * k + f * 9.0, az * k + f * 9.0) - 0.5) * (1.4 - f * 0.2);
        if i == 3 {
            top += 0.022 * noise(ax * 95.0, az * 95.0) + 0.012 * noise(ax * 220.0, az * 220.0);
        }
        if el < top + 0.0025 {
            let texture = 0.82 + 0.36 * clouds(ax * 30.0 + az * 22.0, el * 60.0 + f * 5.0);
            let hill = scale(mix([0.47, 0.55, 0.66], [0.13, 0.24, 0.15], f / 3.0), texture);
            c = mix(c, hill, smooth(top + 0.0025, top - 0.0025, el));
        }
    }
    if d[1] < 0.0 { mix(c, ground(d), smooth(0.0, -0.006, d[1])) } else { c }
}

fn ground(d: V3) -> V3 {
    let (x, y) = (d[0] / -d[1], d[2] / -d[1]);
    let dist = x.hypot(y);
    let near = (-dist * 0.07).exp();
    let fine = clouds(x * 9.0, y * 9.0) * near + 0.5 * (1.0 - near);
    let mut c = scale(mix([0.20, 0.30, 0.09], [0.52, 0.55, 0.22], fine), 0.75 + 0.5 * clouds(x * 0.7 + 4.0, y * 0.7 + 4.0));
    if dist < 14.0 {
        let flower = smooth(0.93, 0.97, noise(x * 26.0, y * 26.0));
        c = mix(c, [0.95, 0.86, 0.45], flower * 0.8 * (1.0 - dist / 14.0));
    }
    let path = (x + 0.9 * (y * 0.28).sin() + 1.5).abs() + 0.3 * (noise(x * 3.0, y * 3.0) - 0.5);
    c = mix(c, scale([0.58, 0.49, 0.35], 0.8 + 0.4 * clouds(x * 6.0, y * 6.0)), smooth(0.75, 0.45, path));
    c = mix(c, [0.50, 0.55, 0.40], 1.0 - (-dist * 0.02).exp());
    // Three tripod legs around a hub, with a soft shadow. They end 18° from straight down.
    if dist < 1.0 {
        let dark = TRIPOD.map(|v| v as f32 / 255.0);
        c = scale(c, 1.0 - 0.45 * smooth(0.55, 0.0, (x - 0.12).hypot(y + 0.1)));
        let (leg, width) = ((y.atan2(x) * 1.5).sin().abs(), 0.035 / dist.max(0.05));
        if dist < 0.32 {
            c = mix(c, dark, smooth(width, width * 0.6, leg));
        }
        c = mix(c, dark, smooth(0.13, 0.115, dist));
    }
    c
}

/// The picture as a 2:1 panorama, `w` pixels wide.
pub fn image(w: u32) -> image::RgbImage {
    use rayon::prelude::*;
    let h = w / 2;
    let mut rgb = vec![0u8; (w * h * 3) as usize];
    rgb.par_chunks_exact_mut(w as usize * 3).enumerate().for_each(|(y, row)| {
        let (sin_el, cos_el) = ((0.5 - (y as f32 + 0.5) / h as f32) * std::f32::consts::PI).sin_cos();
        for (x, px) in row.chunks_exact_mut(3).enumerate() {
            let (sin, cos) = (((x as f32 + 0.5) / w as f32 - 0.5) * std::f32::consts::TAU).sin_cos();
            px.copy_from_slice(&color([sin * cos_el, sin_el, cos * cos_el]).map(|v| (v * 255.0).round() as u8));
        }
    });
    image::RgbImage::from_raw(w, h, rgb).expect("two to one")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn left_and_right_edges_meet() {
        let img = image(1024);
        let step = |a: u32, b: u32| {
            (0..img.height()).map(|y| (0..3).map(|c| img.get_pixel(a, y)[c].abs_diff(img.get_pixel(b, y)[c]) as u64).sum::<u64>()).sum::<u64>()
        };
        let (seam, inside) = (step(1023, 0), (step(255, 256) + step(511, 512) + step(767, 768)) / 3);
        assert!(inside > 0 && seam < inside * 2, "seam {seam}, inside {inside}");
    }

    #[test]
    fn sky_is_blue_and_ground_is_not() {
        let img = image(1024);
        for x in (0..1024).step_by(64) {
            let sky = img.get_pixel(x, 60);
            assert!(sky[2] > 120 && sky[2] >= sky[0].saturating_sub(20), "sky {sky:?} at {x}");
            let ground = img.get_pixel(x, 400);
            assert!(ground[1] > ground[2], "ground {ground:?} at {x}");
        }
    }

    #[test]
    fn a_dark_tripod_fills_the_last_five_degrees() {
        let img = image(1024);
        for y in (1024 * 175 / 360 + 1)..512 {
            for x in 0..1024 {
                let p = img.get_pixel(x, y);
                assert!(p[0] < 70 && p[1] < 70 && p[1] > p[2], "{p:?} at {x}, {y}");
            }
        }
    }
}
