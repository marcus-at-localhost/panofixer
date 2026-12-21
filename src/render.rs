//! Equirectangular sampling, the 360 viewer projection and full resolution
//! re-projection (recenter / level horizon).
//!
//! Conventions: direction (x right, y up, z forward). The image center is
//! longitude 0, latitude 0. Longitude grows to the right.

use crate::grade::Prepared;
use eframe::egui::Color32;
use rayon::prelude::*;
use std::f32::consts::PI;

pub type Mat3 = [[f32; 3]; 3];

pub fn mul(a: &Mat3, b: &Mat3) -> Mat3 {
    let mut r = [[0.0; 3]; 3];
    for i in 0..3 {
        for j in 0..3 {
            r[i][j] = a[i][0] * b[0][j] + a[i][1] * b[1][j] + a[i][2] * b[2][j];
        }
    }
    r
}

pub fn apply(m: &Mat3, v: [f32; 3]) -> [f32; 3] {
    [
        m[0][0] * v[0] + m[0][1] * v[1] + m[0][2] * v[2],
        m[1][0] * v[0] + m[1][1] * v[1] + m[1][2] * v[2],
        m[2][0] * v[0] + m[2][1] * v[1] + m[2][2] * v[2],
    ]
}

pub fn transpose(m: &Mat3) -> Mat3 {
    let mut r = [[0.0; 3]; 3];
    for i in 0..3 {
        for j in 0..3 {
            r[i][j] = m[j][i];
        }
    }
    r
}

/// Turn right by `a` radians: forward goes to (sin a, 0, cos a).
pub fn rot_y(a: f32) -> Mat3 {
    let (s, c) = a.sin_cos();
    [[c, 0.0, s], [0.0, 1.0, 0.0], [-s, 0.0, c]]
}

/// Look up by `a` radians: forward goes to (0, sin a, cos a).
pub fn rot_x(a: f32) -> Mat3 {
    let (s, c) = a.sin_cos();
    [[1.0, 0.0, 0.0], [0.0, c, s], [0.0, -s, c]]
}

/// Roll around the forward axis.
pub fn rot_z(a: f32) -> Mat3 {
    let (s, c) = a.sin_cos();
    [[c, -s, 0.0], [s, c, 0.0], [0.0, 0.0, 1.0]]
}

/// Camera orientation for a view looking at (yaw, pitch), in degrees.
pub fn view_matrix(yaw_deg: f32, pitch_deg: f32) -> Mat3 {
    mul(&rot_y(yaw_deg.to_radians()), &rot_x(pitch_deg.to_radians()))
}

/// Maps a direction of the edited (output) image to the source image.
/// The output center shows the source at (yaw, pitch), rolled by `roll`.
pub fn edit_matrix(yaw_deg: f32, pitch_deg: f32, roll_deg: f32) -> Mat3 {
    mul(
        &mul(&rot_y(yaw_deg.to_radians()), &rot_x(pitch_deg.to_radians())),
        &rot_z(roll_deg.to_radians()),
    )
}

pub fn dir_to_lonlat(d: [f32; 3]) -> (f32, f32) {
    let lon = d[0].atan2(d[2]);
    let lat = d[1].atan2((d[0] * d[0] + d[2] * d[2]).sqrt());
    (lon, lat)
}

pub fn lonlat_to_dir(lon: f32, lat: f32) -> [f32; 3] {
    let (sl, cl) = lon.sin_cos();
    let (sp, cp) = lat.sin_cos();
    [cp * sl, sp, cp * cl]
}

/// Direction on the sphere seen through image-plane point (u, v) by a camera
/// sitting `dist` behind the sphere center (looking along +z). `None` when
/// the ray misses the sphere (only possible for `dist` > 1).
#[inline]
pub fn camera_ray(u: f32, v: f32, dist: f32) -> Option<[f32; 3]> {
    if dist < 1e-4 {
        return Some([u, v, 1.0]);
    }
    // Camera at C = (0, 0, -d), ray C + t (u, v, 1); far intersection with the unit sphere.
    let dd = u * u + v * v + 1.0;
    let disc = dist * dist - dd * (dist * dist - 1.0);
    if disc < 0.0 {
        return None;
    }
    let t = (dist + disc.sqrt()) / dd;
    Some([t * u, t * v, t - dist])
}

/// Inverse of [`camera_ray`]: image-plane point of a unit direction `c`
/// (camera frame), if it is visible.
#[inline]
pub fn project_dir(c: [f32; 3], dist: f32) -> Option<(f32, f32)> {
    let den = dist + c[2];
    if den <= 0.02 || 1.0 + dist * c[2] < 0.0 {
        return None;
    }
    Some((c[0] / den, c[1] / den))
}

/// Pan, tilt and an optional rotation of the picture around the view axis.
pub fn view_matrix_rolled(yaw_deg: f32, pitch_deg: f32, roll_deg: f32) -> Mat3 {
    mul(&view_matrix(yaw_deg, pitch_deg), &rot_z(roll_deg.to_radians()))
}

/// One level of the image pyramid (RGB, 8 bit).
pub struct Level {
    pub w: usize,
    pub h: usize,
    pub rgb: Vec<u8>,
}

impl Level {
    fn half(&self) -> Level {
        let w = (self.w / 2).max(1);
        let h = (self.h / 2).max(1);
        let mut rgb = vec![0u8; w * h * 3];
        rgb.par_chunks_mut(w * 3).enumerate().for_each(|(y, row)| {
            let y0 = (2 * y).min(self.h - 1);
            let y1 = (2 * y + 1).min(self.h - 1);
            for x in 0..w {
                let x0 = (2 * x).min(self.w - 1);
                let x1 = (2 * x + 1).min(self.w - 1);
                for c in 0..3 {
                    let s = self.rgb[(y0 * self.w + x0) * 3 + c] as u32
                        + self.rgb[(y0 * self.w + x1) * 3 + c] as u32
                        + self.rgb[(y1 * self.w + x0) * 3 + c] as u32
                        + self.rgb[(y1 * self.w + x1) * 3 + c] as u32;
                    row[x * 3 + c] = ((s + 2) / 4) as u8;
                }
            }
        });
        Level { w, h, rgb }
    }

    #[inline]
    fn px(&self, x: usize, y: usize) -> [f32; 3] {
        let i = (y * self.w + x) * 3;
        [self.rgb[i] as f32, self.rgb[i + 1] as f32, self.rgb[i + 2] as f32]
    }

    /// Bilinear sample at pixel coordinates, wrapping horizontally if `wrap`.
    #[inline]
    pub fn bilinear(&self, fx: f32, fy: f32, wrap: bool) -> [f32; 3] {
        let fx = fx - 0.5;
        let fy = (fy - 0.5).clamp(0.0, (self.h - 1) as f32);
        let x0f = fx.floor();
        let y0 = fy.floor() as usize;
        let tx = fx - x0f;
        let ty = fy - y0 as f32;
        let w = self.w as i64;
        let (x0, x1) = if wrap {
            let a = (x0f as i64).rem_euclid(w) as usize;
            (a, (a + 1) % self.w)
        } else {
            let a = (x0f as i64).clamp(0, w - 1) as usize;
            (a, (a + 1).min(self.w - 1))
        };
        let y1 = (y0 + 1).min(self.h - 1);
        let a = self.px(x0, y0);
        let b = self.px(x1, y0);
        let c = self.px(x0, y1);
        let d = self.px(x1, y1);
        let mut out = [0.0; 3];
        for i in 0..3 {
            let top = a[i] + (b[i] - a[i]) * tx;
            let bot = c[i] + (d[i] - c[i]) * tx;
            out[i] = top + (bot - top) * ty;
        }
        out
    }
}

/// Where the image sits on the full sphere (from GPano tags).
#[derive(Clone, Copy, Debug)]
pub struct Placement {
    pub full_w: f32,
    pub full_h: f32,
    pub left: f32,
    pub top: f32,
    pub crop_w: f32,
    pub crop_h: f32,
}

impl Placement {
    fn wraps(&self) -> bool {
        (self.crop_w - self.full_w).abs() < 1.0
    }
}

pub struct Pano {
    pub levels: Vec<Level>,
    pub placement: Placement,
}

/// Outside the sphere (crystal ball) and outside partial panoramas: black.
pub const BACKGROUND: Color32 = Color32::BLACK;

/// Where the horizon of a view looking straight down lands, as a share of the half frame width
/// (tiny planet size). `hfov_deg` is the camera's horizontal field of view.
pub fn planet_horizon_ratio(hfov_deg: f32, dist: f32) -> f32 {
    // Horizon = 90° from the view axis: image radius sin 90° / (d + cos 90°) = 1 / d.
    (1.0 / dist.max(1e-3)) / (hfov_deg.to_radians() / 2.0).tan()
}

/// Size of the whole sphere's outline seen from outside (distortion > 1), as a share of the
/// half frame width; values below 1 mean the ball floats inside the frame.
#[cfg(test)]
pub fn ball_outline_ratio(hfov_deg: f32, dist: f32) -> Option<f32> {
    if dist <= 1.0 {
        return None;
    }
    // The outline is where camera rays touch the sphere: half angle asin(1 / d).
    Some((1.0 / dist).asin().tan() / (hfov_deg.to_radians() / 2.0).tan())
}

impl Pano {
    pub fn new(base: Level, placement: Placement) -> Pano {
        let mut levels = vec![base];
        while levels.last().unwrap().w > 1024 {
            let next = levels.last().unwrap().half();
            levels.push(next);
        }
        Pano { levels, placement }
    }

    /// Pick the pyramid level so a screen pixel covers about one image pixel.
    pub fn level_for(&self, src_px_per_screen_px: f32) -> usize {
        let mut l = 0;
        let mut r = src_px_per_screen_px;
        while r > 1.6 && l + 1 < self.levels.len() {
            r /= 2.0;
            l += 1;
        }
        l
    }

    /// Full-resolution pixels per radian of the sphere.
    pub fn px_per_rad(&self) -> f32 {
        self.placement.full_w / (2.0 * PI) * self.levels[0].w as f32 / self.placement.crop_w
    }

    /// Bilinear full-resolution color at a source direction (`None` outside partial panoramas).
    pub fn sample_rgb(&self, d: [f32; 3]) -> Option<[f32; 3]> {
        let (lon, lat) = dir_to_lonlat(d);
        let p = &self.placement;
        let lv = &self.levels[0];
        let mut x = (lon / (2.0 * PI) + 0.5) * p.full_w - p.left;
        let y = (0.5 - lat / PI) * p.full_h - p.top;
        if p.wraps() {
            x = x.rem_euclid(p.full_w);
        }
        if x < 0.0 || y < 0.0 || x >= p.crop_w || y >= p.crop_h {
            return None;
        }
        Some(lv.bilinear(x * lv.w as f32 / p.crop_w, y * lv.h as f32 / p.crop_h, p.wraps()))
    }

    #[inline]
    fn sample(&self, level: usize, d: [f32; 3], bilinear: bool) -> Option<Color32> {
        let (lon, lat) = dir_to_lonlat(d);
        let p = &self.placement;
        let lv = &self.levels[level];
        let u = lon / (2.0 * PI) + 0.5;
        let v = 0.5 - lat / PI;
        let mut x = u * p.full_w - p.left;
        let y = v * p.full_h - p.top;
        if p.wraps() {
            x = x.rem_euclid(p.full_w);
        }
        if x < 0.0 || y < 0.0 || x >= p.crop_w || y >= p.crop_h {
            return None;
        }
        let sx = x * lv.w as f32 / p.crop_w;
        let sy = y * lv.h as f32 / p.crop_h;
        if bilinear {
            let c = self.levels[level].bilinear(sx, sy, p.wraps());
            Some(Color32::from_rgb(c[0] as u8, c[1] as u8, c[2] as u8))
        } else {
            let px = lv.px((sx as usize).min(lv.w - 1), (sy as usize).min(lv.h - 1));
            Some(Color32::from_rgb(px[0] as u8, px[1] as u8, px[2] as u8))
        }
    }

    /// Render a view. `m` maps camera rays to source directions.
    ///
    /// `dist` is the camera's distance from the sphere center (sphere radius 1):
    /// 0 = rectilinear ("dewarp"), 1 = stereographic ("tiny planet" when looking down),
    /// values in between give wide/fisheye looks, above 1 the sphere is seen from outside.
    /// `hfov_deg` is the camera's own horizontal field of view. `grade` colors valid pixels only
    /// (black outside the sphere and missing areas stay untouched).
    pub fn render_perspective(&self, w: usize, h: usize, hfov_deg: f32, dist: f32, m: &Mat3, fast: bool, grade: Option<&Prepared>) -> Vec<Color32> {
        let tx = (hfov_deg.to_radians() / 2.0).tan();
        let ty = tx * h as f32 / w as f32;
        // Detail level per pixel: wide lenses squeeze the middle and stretch the edges (a tiny
        // planet shows the ground at a fraction of the sky's scale), so one level for the whole
        // view is either blurry at the edges or grainy in the middle. Each pixel measures how much
        // of the sphere it covers and blends the two nearest pyramid levels (trilinear).
        let src_per_rad = self.placement.full_w / (2.0 * PI) * self.levels[0].w as f32 / self.placement.crop_w;
        let max_level = (self.levels.len() - 1) as f32;
        let (dx, dy) = (2.0 / w as f32, 2.0 / h as f32);
        let unit = |r: [f32; 3]| {
            let n = (r[0] * r[0] + r[1] * r[1] + r[2] * r[2]).sqrt().max(1e-9);
            [r[0] / n, r[1] / n, r[2] / n]
        };
        let gap = |a: [f32; 3], b: [f32; 3]| ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)).sqrt();
        let mut out = vec![BACKGROUND; w * h];
        out.par_chunks_mut(w).enumerate().for_each(|(y, row)| {
            let sy = ((y as f32 + 0.5) / h as f32) * 2.0 - 1.0;
            for (x, px) in row.iter_mut().enumerate() {
                let sx = ((x as f32 + 0.5) / w as f32) * 2.0 - 1.0;
                let Some(ray) = camera_ray(sx * tx, -sy * ty, dist) else { continue };
                let r0 = unit(ray);
                let rx = camera_ray((sx + dx) * tx, -sy * ty, dist).or_else(|| camera_ray((sx - dx) * tx, -sy * ty, dist));
                let ry = camera_ray(sx * tx, -(sy + dy) * ty, dist).or_else(|| camera_ray(sx * tx, -(sy - dy) * ty, dist));
                let step = rx.map(|r| gap(unit(r), r0)).unwrap_or(0.0).max(ry.map(|r| gap(unit(r), r0)).unwrap_or(0.0));
                // About one source pixel per screen pixel on the chosen level.
                let lf = (step * src_per_rad / 1.2).max(1e-6).log2().clamp(0.0, max_level);
                let d = apply(m, r0);
                let c = if fast {
                    self.sample(lf.round() as usize, d, false)
                } else {
                    let l0 = lf.floor() as usize;
                    let f = lf - l0 as f32;
                    self.sample(l0, d, true).map(|a| {
                        if f < 0.02 || l0 as f32 >= max_level {
                            a
                        } else {
                            self.sample(l0 + 1, d, true).map(|b| a.lerp_to_gamma(b, f)).unwrap_or(a)
                        }
                    })
                };
                if let Some(c) = c {
                    *px = graded(c, grade);
                }
            }
        });
        out
    }

    /// Render the whole sphere as a flat 2:1 image. `m` maps output directions
    /// to source directions.
    pub fn render_flat(&self, w: usize, h: usize, m: &Mat3, fast: bool, grade: Option<&Prepared>) -> Vec<Color32> {
        let level = self.level_for(self.levels[0].w as f32 / self.placement.crop_w * self.placement.full_w / w as f32);
        let mut out = vec![BACKGROUND; w * h];
        out.par_chunks_mut(w).enumerate().for_each(|(y, row)| {
            let lat = (0.5 - (y as f32 + 0.5) / h as f32) * PI;
            for (x, px) in row.iter_mut().enumerate() {
                let lon = ((x as f32 + 0.5) / w as f32 - 0.5) * 2.0 * PI;
                let d = apply(m, lonlat_to_dir(lon, lat));
                if let Some(c) = self.sample(level, d, !fast) {
                    *px = graded(c, grade);
                }
            }
        });
        out
    }
}

#[inline]
fn graded(c: Color32, grade: Option<&Prepared>) -> Color32 {
    match grade {
        Some(g) => {
            let o = g.apply([c.r(), c.g(), c.b()]);
            Color32::from_rgb(o[0], o[1], o[2])
        }
        None => c,
    }
}

/// Full resolution re-projection of a full 360 x 180 image.
/// Yaw only: exact pixel shift with wrap-around (no resampling).
pub fn reproject_full(src: &Level, yaw: f32, pitch: f32, roll: f32) -> Vec<u8> {
    let (w, h) = (src.w, src.h);
    if pitch.abs() < 1e-4 && roll.abs() < 1e-4 {
        let shift = ((yaw / 360.0) * w as f32).round() as i64;
        let mut out = vec![0u8; w * h * 3];
        out.par_chunks_mut(w * 3).enumerate().for_each(|(y, row)| {
            let srow = &src.rgb[y * w * 3..(y + 1) * w * 3];
            for x in 0..w {
                let sx = (x as i64 + shift).rem_euclid(w as i64) as usize;
                row[x * 3..x * 3 + 3].copy_from_slice(&srow[sx * 3..sx * 3 + 3]);
            }
        });
        return out;
    }
    let m = edit_matrix(yaw, pitch, roll);
    let mut out = vec![0u8; w * h * 3];
    out.par_chunks_mut(w * 3).enumerate().for_each(|(y, row)| {
        let lat = (0.5 - (y as f32 + 0.5) / h as f32) * PI;
        for x in 0..w {
            let lon = ((x as f32 + 0.5) / w as f32 - 0.5) * 2.0 * PI;
            let d = apply(&m, lonlat_to_dir(lon, lat));
            let (slon, slat) = dir_to_lonlat(d);
            let sx = (slon / (2.0 * PI) + 0.5) * w as f32;
            let sy = (0.5 - slat / PI) * h as f32;
            let c = src.bilinear(sx, sy, true);
            row[x * 3] = (c[0] + 0.5) as u8;
            row[x * 3 + 1] = (c[1] + 0.5) as u8;
            row[x * 3 + 2] = (c[2] + 0.5) as u8;
        }
    });
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn edit_center_points_at_yaw_pitch() {
        let m = edit_matrix(90.0, 30.0, 0.0);
        let (lon, lat) = dir_to_lonlat(apply(&m, [0.0, 0.0, 1.0]));
        assert!((lon.to_degrees() - 90.0).abs() < 1e-3);
        assert!((lat.to_degrees() - 30.0).abs() < 1e-3);
    }

    /// Proportions measured in reference screenshots (1:1 frame, 150° field of view):
    /// distortion 0.95 → planet horizon at ≈0.29 of the half width (attachments/picture-6.png),
    /// distortion 1.04 → whole ball outline at ≈0.938 (picture-8.png: ball radius 416 of 444 px).
    #[test]
    fn lens_model_matches_reference_proportions() {
        let planet = planet_horizon_ratio(150.0, 0.95);
        assert!((planet - 0.29).abs() < 0.015, "planet {planet}");
        let ball = ball_outline_ratio(150.0, 1.04).unwrap();
        assert!((ball - 0.938).abs() < 0.01, "ball {ball}");
        assert!(ball_outline_ratio(150.0, 1.0).is_none());
    }

    #[test]
    fn camera_ray_and_projection_are_inverse() {
        for dist in [0.0f32, 0.4, 0.8, 1.0, 1.5] {
            for (u, v) in [(0.0f32, 0.0f32), (0.5, -0.3), (1.2, 0.7)] {
                let Some(r) = camera_ray(u, v, dist) else { continue };
                let n = (r[0] * r[0] + r[1] * r[1] + r[2] * r[2]).sqrt();
                let (pu, pv) = project_dir([r[0] / n, r[1] / n, r[2] / n], dist).unwrap();
                assert!((pu - u).abs() < 1e-3 && (pv - v).abs() < 1e-3, "dist {dist}: {u},{v} -> {pu},{pv}");
            }
        }
        // Stereographic: the image plane radius is tan(theta / 2).
        let r = camera_ray(1.0, 0.0, 1.0).unwrap();
        let (lon, _) = dir_to_lonlat(r);
        assert!((lon.to_degrees() - 90.0).abs() < 1e-3);
    }

    #[test]
    fn yaw_shift_is_exact() {
        let w = 8;
        let h = 4;
        let rgb: Vec<u8> = (0..w * h).flat_map(|i| [i as u8, 0, 0]).collect();
        let src = Level { w, h, rgb };
        let out = reproject_full(&src, 90.0, 0.0, 0.0);
        // Output column 0 shows source column 2 (90° of 360° = 2 of 8 px).
        assert_eq!(out[0], 2);
    }
}
