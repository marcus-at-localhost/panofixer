//! Evaluate the color grade against reference exports (developer tool).
//!
//!   cargo run --release --example grade_eval -- <original.jpg> <reference-dir>
//!
//! The reference directory holds aligned exports of the same photo from another editor:
//! 02-color-plus-43.jpg, 03-adjust.jpg, 04-combined.jpg, 05-black-point-minus41.jpg. Pano360 grades
//! the original with the matching settings; the report lists the RMS / mean absolute error against
//! each export (8-bit levels, every 8th row and column) and the mean luma change by luma range
//! for both, plus the RGB spread (mean max − min).
//!
//!   ... -- <original.jpg> <reference-dir> --crops out.png x,y x,y ...
//!
//! writes 480 × 320 crops (full resolution, top-left corners given in pixels) as rows of
//! original | Pano360 Woodland preset | reference 04-combined, for visual inspection.

#[path = "../src/balanced.rs"]
#[allow(dead_code)]
mod balanced;
#[path = "../src/bluetint.rs"]
#[allow(dead_code)]
mod bluetint;
#[path = "../src/grade.rs"]
#[allow(dead_code)]
mod grade;
#[path = "../src/lut.rs"]
#[allow(dead_code)]
mod lut;

use grade::Grade;

const W: [f64; 3] = [0.2126, 0.7152, 0.0722];

fn luma(p: [u8; 3]) -> f64 {
    W[0] * p[0] as f64 + W[1] * p[1] as f64 + W[2] * p[2] as f64
}

fn sample(path: &str) -> (Vec<[u8; 3]>, u32, u32) {
    let img = image::open(path).unwrap_or_else(|e| panic!("{path}: {e}")).to_rgb8();
    let (w, h) = img.dimensions();
    let mut v = Vec::new();
    for y in (0..h).step_by(8) {
        for x in (0..w).step_by(8) {
            v.push(img.get_pixel(x, y).0);
        }
    }
    (v, w, h)
}

const BINS: [(f64, f64); 5] = [(0.0, 32.0), (32.0, 64.0), (64.0, 128.0), (128.0, 192.0), (192.0, 256.0)];

fn table(base: &[[u8; 3]], out: &[[u8; 3]]) -> ([f64; 5], f64) {
    let mut s = [0f64; 5];
    let mut c = [0f64; 5];
    for (a, b) in base.iter().zip(out) {
        let la = luma(*a);
        for (i, (lo, hi)) in BINS.iter().enumerate() {
            if la >= *lo && la < *hi {
                s[i] += luma(*b) - la;
                c[i] += 1.0;
            }
        }
    }
    let spread = out.iter().map(|p| (*p.iter().max().unwrap() as f64) - (*p.iter().min().unwrap() as f64)).sum::<f64>() / out.len() as f64;
    let mut r = [0f64; 5];
    for i in 0..5 {
        r[i] = s[i] / c[i].max(1.0);
    }
    (r, spread)
}

fn fmt(t: &([f64; 5], f64)) -> String {
    format!("{}  spread {:.2}", t.0.iter().map(|v| format!("{v:+6.2}")).collect::<Vec<_>>().join(" "), t.1)
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.len() < 2 {
        eprintln!("usage: grade_eval <original.jpg> <reference-dir>");
        std::process::exit(1);
    }
    if let Some(i) = args.iter().position(|a| a == "--crops") {
        crops(&args[0], &args[1], &args[i + 1], &args[i + 2..]);
        return;
    }
    let (orig, w, h) = sample(&args[0]);
    let dir = std::path::Path::new(&args[1]);
    let preset = grade::presets()[1].grade;
    let adjust_only = Grade { enhance_on: false, ..preset };
    let enhance_only = Grade { adjust_on: false, ..preset };
    let bp_only = Grade { enhance_on: false, black_point: preset.black_point, ..Grade::default() };
    let cases = [
        ("05-black-point-minus41.jpg", "Black point −41", bp_only),
        ("02-color-plus-43.jpg", "Enhance 43 (Color Plus 43)", enhance_only),
        ("03-adjust.jpg", "Adjust values", adjust_only),
        ("04-combined.jpg", "Woodland preset (combined)", preset),
    ];
    println!("original {w} × {h}, {} samples\n", orig.len());
    let mut total = 0.0;
    for (file, name, g) in cases {
        let (refp, rw, rh) = sample(dir.join(file).to_str().unwrap());
        assert_eq!((rw, rh), (w, h), "{file}: size differs");
        let ours: Vec<[u8; 3]> = match g.prepare() {
            Some(p) => orig.iter().map(|px| p.apply(*px)).collect(),
            None => orig.clone(),
        };
        let (mut se, mut ae, mut se0) = (0f64, 0f64, 0f64);
        for ((o, r), i) in ours.iter().zip(&refp).zip(&orig) {
            for c in 0..3 {
                let d = o[c] as f64 - r[c] as f64;
                se += d * d;
                ae += d.abs();
                let d0 = i[c] as f64 - r[c] as f64;
                se0 += d0 * d0;
            }
        }
        let n = ours.len() as f64 * 3.0;
        let rms = (se / n).sqrt();
        total += rms;
        println!("{name}  [{file}]");
        println!("  RMS {rms:.2}  MAE {:.2}   (no grade: RMS {:.2})", ae / n, (se0 / n).sqrt());
        println!("  reference Δluma by range: {}", fmt(&table(&orig, &refp)));
        println!("  Pano360   Δluma by range: {}", fmt(&table(&orig, &ours)));
        let clip = |v: &[[u8; 3]]| {
            let n = v.len() as f64 / 100.0;
            (v.iter().filter(|p| p.iter().all(|c| *c <= 2)).count() as f64 / n, v.iter().filter(|p| p.iter().any(|c| *c >= 253)).count() as f64 / n)
        };
        let (rb, rw) = clip(&refp);
        let (ob, ow) = clip(&ours);
        println!("  clipped black / white: reference {rb:.2}% / {rw:.2}%   Pano360 {ob:.2}% / {ow:.2}%");
        println!();
    }
    println!("sum of RMS over the four cases: {total:.2}");
}

fn crops(orig: &str, dir: &str, out: &str, corners: &[String]) {
    let o = image::open(orig).expect("original").to_rgb8();
    let r = image::open(std::path::Path::new(dir).join("04-combined.jpg")).expect("reference").to_rgb8();
    let prep = grade::presets()[1].grade.prepare().expect("preset");
    let (cw, ch) = (480u32, 320u32);
    let mut sheet = image::RgbImage::new(cw * 3 + 8, (ch + 4) * corners.len() as u32);
    for (row, c) in corners.iter().enumerate() {
        let mut it = c.split(',').map(|v| v.trim().parse::<u32>().unwrap());
        let (x0, y0) = (it.next().unwrap(), it.next().unwrap());
        for y in 0..ch {
            for x in 0..cw {
                let po = o.get_pixel(x0 + x, y0 + y).0;
                let oy = row as u32 * (ch + 4) + y;
                sheet.put_pixel(x, oy, image::Rgb(po));
                sheet.put_pixel(cw + 4 + x, oy, image::Rgb(prep.apply(po)));
                sheet.put_pixel(2 * cw + 8 + x, oy, *r.get_pixel(x0 + x, y0 + y));
            }
        }
    }
    sheet.save(out).expect("write crops");
    println!("wrote {out}");
}
