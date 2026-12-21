//! Color lookup tables in the `.cube` format: reading, applying and
//! writing.
//!
//! Supported keywords: `TITLE`, `LUT_3D_SIZE`, `LUT_1D_SIZE`, `DOMAIN_MIN`, `DOMAIN_MAX`,
//! `LUT_3D_INPUT_RANGE`, `LUT_1D_INPUT_RANGE`, `#` comments. A file may hold a 1D table, a 3D
//! table, or both ("shaper + cube": the 1D table is applied first). Data rows list red
//! fastest, then green, then blue. 3D tables are interpolated tetrahedrally.
//!
//! Pano360 treats LUT input and output as display-referred sRGB values 0…1 (the JPEG's own
//! values), the usual convention for "look" LUTs made for Rec.709 / sRGB footage and photos.

use std::sync::{Arc, Mutex};

/// Largest accepted table sizes (a 3D table of 129 holds 2.1 million entries, about 26 MB).
pub const MAX_3D: usize = 129;
pub const MAX_1D: usize = 65536;
/// Size of exported tables (33 is the common default of grading applications).
pub const EXPORT_SIZE: usize = 33;

#[derive(Clone, Debug, PartialEq)]
pub struct Lut {
    pub title: String,
    /// Optional per-channel 1D table applied before the 3D table.
    one_d: Option<Table1>,
    /// Optional 3D table.
    three_d: Option<Table3>,
}

#[derive(Clone, Debug, PartialEq)]
struct Table1 {
    min: [f32; 3],
    max: [f32; 3],
    data: Vec<[f32; 3]>,
}

#[derive(Clone, Debug, PartialEq)]
struct Table3 {
    size: usize,
    min: [f32; 3],
    max: [f32; 3],
    data: Vec<[f32; 3]>,
}

impl Lut {
    /// Parse `.cube` text. `fallback_title` is used when the file has no `TITLE`.
    pub fn parse(text: &str, fallback_title: &str) -> Result<Lut, String> {
        let mut title = String::new();
        let (mut n1, mut n3) = (0usize, 0usize);
        let (mut dmin, mut dmax) = ([0f32; 3], [1f32; 3]);
        let (mut r1, mut r3): (Option<(f32, f32)>, Option<(f32, f32)>) = (None, None);
        let mut rows: Vec<[f32; 3]> = Vec::new();
        for (no, raw) in text.lines().enumerate() {
            let line = raw.split('#').next().unwrap_or("").trim();
            if line.is_empty() {
                continue;
            }
            let err = |what: &str| format!("line {}: {what}", no + 1);
            let mut it = line.split_whitespace();
            let first = it.next().unwrap_or("");
            if first.starts_with(|c: char| c.is_ascii_digit() || c == '-' || c == '+' || c == '.') {
                let v: Vec<f32> = line.split_whitespace().map(|t| t.parse::<f32>()).collect::<Result<_, _>>().map_err(|_| err("not a number"))?;
                if v.len() != 3 || v.iter().any(|x| !x.is_finite()) {
                    return Err(err("expected three numbers"));
                }
                rows.push([v[0], v[1], v[2]]);
                continue;
            }
            if !rows.is_empty() {
                return Err(err("keyword after the table data"));
            }
            let nums = |it: std::str::SplitWhitespace| -> Result<Vec<f32>, String> {
                it.map(|t| t.parse::<f32>().map_err(|_| err("not a number"))).collect()
            };
            match first.to_ascii_uppercase().as_str() {
                "TITLE" => {
                    title = line[first.len()..].trim().trim_matches('"').to_string();
                }
                "LUT_3D_SIZE" => {
                    n3 = it.next().and_then(|t| t.parse().ok()).ok_or_else(|| err("bad LUT_3D_SIZE"))?;
                    if !(2..=MAX_3D).contains(&n3) {
                        return Err(err(&format!("LUT_3D_SIZE {n3} is outside 2…{MAX_3D}")));
                    }
                }
                "LUT_1D_SIZE" => {
                    n1 = it.next().and_then(|t| t.parse().ok()).ok_or_else(|| err("bad LUT_1D_SIZE"))?;
                    if !(2..=MAX_1D).contains(&n1) {
                        return Err(err(&format!("LUT_1D_SIZE {n1} is outside 2…{MAX_1D}")));
                    }
                }
                "DOMAIN_MIN" | "DOMAIN_MAX" => {
                    let v = nums(it)?;
                    if v.len() != 3 {
                        return Err(err("expected three numbers"));
                    }
                    let d = [v[0], v[1], v[2]];
                    if first.eq_ignore_ascii_case("DOMAIN_MIN") { dmin = d } else { dmax = d }
                }
                "LUT_1D_INPUT_RANGE" | "LUT_3D_INPUT_RANGE" => {
                    let v = nums(it)?;
                    if v.len() != 2 {
                        return Err(err("expected two numbers"));
                    }
                    if first.eq_ignore_ascii_case("LUT_1D_INPUT_RANGE") { r1 = Some((v[0], v[1])) } else { r3 = Some((v[0], v[1])) }
                }
                // Other keywords (e.g. LUT_IN_VIDEO_RANGE) are ignored.
                _ => {}
            }
        }
        if n1 == 0 && n3 == 0 {
            return Err("no LUT_3D_SIZE or LUT_1D_SIZE – not a .cube color table".into());
        }
        let want = n1 + n3 * n3 * n3;
        if rows.len() != want {
            return Err(format!("expected {want} table rows, found {}", rows.len()));
        }
        let range = |r: Option<(f32, f32)>| r.map(|(a, b)| ([a; 3], [b; 3])).unwrap_or((dmin, dmax));
        for (a, b) in [range(r1), range(r3)] {
            if (0..3).any(|i| !(b[i] > a[i]) || !a[i].is_finite() || !b[i].is_finite()) {
                return Err("the input range is empty".into());
            }
        }
        let one_d = (n1 > 0).then(|| {
            let (min, max) = range(r1);
            Table1 { min, max, data: rows[..n1].to_vec() }
        });
        let three_d = (n3 > 0).then(|| {
            let (min, max) = range(r3);
            Table3 { size: n3, min, max, data: rows[n1..].to_vec() }
        });
        if title.is_empty() {
            title = fallback_title.to_string();
        }
        Ok(Lut { title, one_d, three_d })
    }

    /// Same table contents (the title and file name do not count).
    pub fn same_table(&self, other: &Lut) -> bool {
        self.one_d == other.one_d && self.three_d == other.three_d
    }

    /// Short description, e.g. "33³" or "1D 1024 + 33³".
    pub fn describe(&self) -> String {
        match (&self.one_d, &self.three_d) {
            (Some(a), Some(b)) => format!("1D {} + {}³", a.data.len(), b.size),
            (None, Some(b)) => format!("{}³", b.size),
            (Some(a), None) => format!("1D {}", a.data.len()),
            (None, None) => String::new(),
        }
    }

    /// Map one display-referred RGB value (0…1).
    #[inline]
    pub fn apply(&self, mut c: [f32; 3]) -> [f32; 3] {
        if let Some(t) = &self.one_d {
            let n = t.data.len() - 1;
            for (ch, x) in c.iter_mut().enumerate() {
                let u = ((*x - t.min[ch]) / (t.max[ch] - t.min[ch])).clamp(0.0, 1.0) * n as f32;
                let i = (u as usize).min(n - 1);
                let f = u - i as f32;
                *x = t.data[i][ch] + (t.data[i + 1][ch] - t.data[i][ch]) * f;
            }
        }
        if let Some(t) = &self.three_d {
            c = t.sample(c);
        }
        c
    }
}

impl Table3 {
    #[inline]
    fn at(&self, r: usize, g: usize, b: usize) -> [f32; 3] {
        self.data[r + self.size * (g + self.size * b)]
    }

    /// Tetrahedral interpolation (smoother than trilinear along the gray axis, the
    /// standard choice in grading applications).
    #[inline]
    fn sample(&self, c: [f32; 3]) -> [f32; 3] {
        let n = self.size - 1;
        let mut i = [0usize; 3];
        let mut f = [0f32; 3];
        for ch in 0..3 {
            let u = ((c[ch] - self.min[ch]) / (self.max[ch] - self.min[ch])).clamp(0.0, 1.0) * n as f32;
            let k = (u as usize).min(n - 1);
            i[ch] = k;
            f[ch] = u - k as f32;
        }
        let (r, g, b) = (i[0], i[1], i[2]);
        let (fr, fg, fb) = (f[0], f[1], f[2]);
        let c000 = self.at(r, g, b);
        let c111 = self.at(r + 1, g + 1, b + 1);
        // Pick the tetrahedron by the order of the fractions; weights sum to 1.
        let (c1, c2, w0, w1, w2, w3) = if fr > fg {
            if fg > fb {
                (self.at(r + 1, g, b), self.at(r + 1, g + 1, b), 1.0 - fr, fr - fg, fg - fb, fb)
            } else if fr > fb {
                (self.at(r + 1, g, b), self.at(r + 1, g, b + 1), 1.0 - fr, fr - fb, fb - fg, fg)
            } else {
                (self.at(r, g, b + 1), self.at(r + 1, g, b + 1), 1.0 - fb, fb - fr, fr - fg, fg)
            }
        } else if fb > fg {
            (self.at(r, g, b + 1), self.at(r, g + 1, b + 1), 1.0 - fb, fb - fg, fg - fr, fr)
        } else if fb > fr {
            (self.at(r, g + 1, b), self.at(r, g + 1, b + 1), 1.0 - fg, fg - fb, fb - fr, fr)
        } else {
            (self.at(r, g + 1, b), self.at(r + 1, g + 1, b), 1.0 - fg, fg - fr, fr - fb, fb)
        };
        let mut o = [0f32; 3];
        for ch in 0..3 {
            o[ch] = w0 * c000[ch] + w1 * c1[ch] + w2 * c2[ch] + w3 * c111[ch];
        }
        o
    }
}

/// Write a 3D `.cube` table of `size`³ entries by sampling `f` on the 0…1 grid.
pub fn write_cube(title: &str, size: usize, f: impl Fn([f32; 3]) -> [f32; 3]) -> String {
    let n = (size - 1) as f32;
    let mut s = String::with_capacity(size * size * size * 28 + 256);
    let title = title.replace('"', "'");
    s.push_str(&format!("# Created by Pano360\nTITLE \"{title}\"\nLUT_3D_SIZE {size}\nDOMAIN_MIN 0 0 0\nDOMAIN_MAX 1 1 1\n"));
    for b in 0..size {
        for g in 0..size {
            for r in 0..size {
                let o = f([r as f32 / n, g as f32 / n, b as f32 / n]);
                s.push_str(&format!("{:.6} {:.6} {:.6}\n", o[0], o[1], o[2]));
            }
        }
    }
    s
}

// ---- Registry --------------------------------------------------------------------------------
//
// Imported tables live here for the whole session so a `Grade` can stay a small `Copy` value
// (undo snapshots hold only the id).

/// Handle to an imported table.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Hash)]
pub struct LutId(u32);

static REGISTRY: Mutex<Vec<Arc<Lut>>> = Mutex::new(Vec::new());

/// Keep a table for this session; an identical table already loaded returns its existing id.
pub fn register(lut: Lut) -> LutId {
    let mut reg = REGISTRY.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(i) = reg.iter().position(|l| **l == lut) {
        return LutId(i as u32);
    }
    reg.push(Arc::new(lut));
    LutId((reg.len() - 1) as u32)
}

pub fn get(id: LutId) -> Option<Arc<Lut>> {
    REGISTRY.lock().unwrap_or_else(|e| e.into_inner()).get(id.0 as usize).cloned()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn identity_cube(n: usize) -> String {
        write_cube("id", n, |c| c)
    }

    #[test]
    fn identity_round_trip() {
        let lut = Lut::parse(&identity_cube(17), "x").unwrap();
        assert_eq!(lut.title, "id");
        assert_eq!(lut.describe(), "17³");
        for c in [[0.0, 0.0, 0.0], [1.0, 1.0, 1.0], [0.3, 0.7, 0.11], [0.95, 0.02, 0.5]] {
            let o = lut.apply(c);
            for i in 0..3 {
                assert!((o[i] - c[i]).abs() < 1e-5, "{c:?} → {o:?}");
            }
        }
    }

    #[test]
    fn tetrahedral_is_exact_for_linear_maps() {
        // Any affine map is reproduced exactly by tetrahedral interpolation.
        let m = |c: [f32; 3]| [0.8 * c[0] + 0.1 * c[1] + 0.05, 0.2 * c[2] + 0.7 * c[1], 0.3 * c[0] + 0.6 * c[2] + 0.1];
        let lut = Lut::parse(&write_cube("m", 5, m), "x").unwrap();
        for c in [[0.13, 0.77, 0.42], [0.9, 0.1, 0.55], [0.5, 0.5, 0.5], [0.01, 0.99, 0.6]] {
            let (o, e) = (lut.apply(c), m(c));
            for i in 0..3 {
                assert!((o[i] - e[i]).abs() < 1e-5, "{c:?}: {o:?} vs {e:?}");
            }
        }
    }

    #[test]
    fn red_runs_fastest() {
        let t = "LUT_3D_SIZE 2\n0 0 0\n1 0 0\n0 1 0\n1 1 0\n0 0 1\n1 0 1\n0 1 1\n1 1 1\n";
        let lut = Lut::parse(t, "x").unwrap();
        assert_eq!(lut.apply([1.0, 0.0, 0.0]), [1.0, 0.0, 0.0]);
        assert_eq!(lut.apply([0.0, 0.0, 1.0]), [0.0, 0.0, 1.0]);
    }

    #[test]
    fn shaper_and_domain() {
        // 1D shaper squares the input, then an identity cube over 0…1.
        let mut t = String::from("TITLE \"shaped\"\nLUT_1D_SIZE 3\nLUT_3D_SIZE 2\n# comment\n0 0 0\n0.25 0.25 0.25\n1 1 1\n");
        for b in 0..2 {
            for g in 0..2 {
                for r in 0..2 {
                    t.push_str(&format!("{r} {g} {b}\n"));
                }
            }
        }
        let lut = Lut::parse(&t, "x").unwrap();
        assert_eq!(lut.describe(), "1D 3 + 2³");
        let o = lut.apply([0.5, 0.25, 1.0]);
        assert!((o[0] - 0.25).abs() < 1e-6 && (o[1] - 0.125).abs() < 1e-6 && (o[2] - 1.0).abs() < 1e-6, "{o:?}");

        let d = "DOMAIN_MIN 0 0 0\nDOMAIN_MAX 2 2 2\nLUT_3D_SIZE 2\n0 0 0\n2 0 0\n0 2 0\n2 2 0\n0 0 2\n2 0 2\n0 2 2\n2 2 2\n";
        let lut = Lut::parse(d, "x").unwrap();
        let o = lut.apply([0.5, 1.0, 0.25]);
        assert!((o[0] - 0.5).abs() < 1e-6 && (o[1] - 1.0).abs() < 1e-6 && (o[2] - 0.25).abs() < 1e-6, "{o:?}");
    }

    #[test]
    fn rejects_bad_files() {
        assert!(Lut::parse("hello", "x").is_err());
        assert!(Lut::parse("LUT_3D_SIZE 2\n0 0 0\n", "x").unwrap_err().contains("expected 8"));
        assert!(Lut::parse("LUT_3D_SIZE 1000\n", "x").is_err());
        assert!(Lut::parse("LUT_3D_SIZE 2\n0 0 x\n", "x").is_err());
        assert!(Lut::parse("LUT_3D_SIZE 2\n0 0 nan 0\n", "x").is_err());
        assert_eq!(Lut::parse(&identity_cube(2), "fallback").unwrap().title, "id");
        let no_title = identity_cube(2).replace("TITLE \"id\"\n", "");
        assert_eq!(Lut::parse(&no_title, "fallback").unwrap().title, "fallback");
    }

    #[test]
    fn registry_dedups() {
        let a = register(Lut::parse(&identity_cube(3), "x").unwrap());
        let b = register(Lut::parse(&identity_cube(3), "x").unwrap());
        assert_eq!(a, b);
        assert!(get(a).is_some());
    }
}
