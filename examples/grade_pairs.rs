//! Calibration helper for the color grade (developer tool, not part of the app).
//!
//!   cargo run --release --example grade_pairs -- chart chart.jpg
//!       Writes a 4096 × 2048 test chart: gray ramp, gray and color patches repeated on dark,
//!       mid and light surrounds, a saturation sweep and a sky-like gradient.
//!
//!   cargo run --release --example grade_pairs -- compare neutral.jpg graded.jpg [--preset N]
//!       Compares two aligned exports of the same image (same size and projection): tone mapping
//!       by luma bin, percentiles, clipping, chroma change by starting saturation, and a test for
//!       spatial (surround-dependent) processing. With --preset N it also grades `neutral.jpg`
//!       with Pano360 preset N (see src/grade.rs `presets()`) and reports the residual.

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

use image::RgbImage;

fn luma(p: [u8; 3]) -> f32 {
    0.2126 * p[0] as f32 + 0.7152 * p[1] as f32 + 0.0722 * p[2] as f32
}

fn sat(p: [u8; 3]) -> f32 {
    let mx = *p.iter().max().unwrap() as f32;
    let mn = *p.iter().min().unwrap() as f32;
    if mx < 1.0 { 0.0 } else { (mx - mn) / mx }
}

fn chroma(p: [u8; 3]) -> f32 {
    *p.iter().max().unwrap() as f32 - *p.iter().min().unwrap() as f32
}

fn percentile(v: &mut [f32], q: f32) -> f32 {
    if v.is_empty() {
        return f32::NAN;
    }
    let i = ((v.len() - 1) as f32 * q).round() as usize;
    v.select_nth_unstable_by(i, |a, b| a.total_cmp(b));
    v[i]
}

const PATCHES: [[u8; 3]; 12] = [
    [128, 128, 128],
    [64, 64, 64],
    [192, 192, 192],
    [180, 120, 95],  // skin-like
    [90, 140, 200],  // sky
    [70, 110, 50],   // foliage
    [200, 60, 50],
    [60, 160, 80],
    [60, 80, 190],
    [220, 200, 80],
    [150, 80, 160],
    [40, 30, 25],
];

fn chart(path: &str) {
    let (w, h) = (4096u32, 2048u32);
    let mut img = RgbImage::from_pixel(w, h, image::Rgb([128, 128, 128]));
    // Gray ramp: top band, 256 steps.
    for y in 0..256 {
        for x in 0..w {
            let v = (x * 256 / w) as u8;
            img.put_pixel(x, y, image::Rgb([v, v, v]));
        }
    }
    // Patches on three surrounds; each row repeats the same 12 patches.
    for (row, surround) in [12u8, 128, 240].into_iter().enumerate() {
        let y0 = 320 + row as u32 * 380;
        for y in y0..y0 + 340 {
            for x in 0..w {
                img.put_pixel(x, y, image::Rgb([surround; 3]));
            }
        }
        for (i, c) in PATCHES.iter().enumerate() {
            let x0 = 64 + i as u32 * 334;
            for y in y0 + 70..y0 + 270 {
                for x in x0..x0 + 200 {
                    img.put_pixel(x, y, image::Rgb(*c));
                }
            }
        }
    }
    // Saturation sweep and a sky gradient at the bottom.
    for y in 1480..1760 {
        for x in 0..w {
            let s = x as f32 / w as f32;
            let hue = (y - 1480) as f32 / 280.0 * 6.0;
            let (r, g, b) = hsv(hue, s, 0.8);
            img.put_pixel(x, y, image::Rgb([r, g, b]));
        }
    }
    for y in 1760..h {
        let t = (y - 1760) as f32 / (h - 1760) as f32;
        for x in 0..w {
            img.put_pixel(x, y, image::Rgb([(70.0 + 150.0 * t) as u8, (120.0 + 110.0 * t) as u8, (210.0 + 40.0 * t) as u8]));
        }
    }
    img.save_with_format(path, image::ImageFormat::Jpeg).expect("write chart");
    println!("wrote {path} ({w} × {h})");
}

fn hsv(h: f32, s: f32, v: f32) -> (u8, u8, u8) {
    let c = v * s;
    let x = c * (1.0 - ((h % 2.0) - 1.0).abs());
    let (r, g, b) = match h as i32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    let m = v - c;
    (((r + m) * 255.0) as u8, ((g + m) * 255.0) as u8, ((b + m) * 255.0) as u8)
}

fn load(p: &str) -> RgbImage {
    image::open(p).unwrap_or_else(|e| panic!("{p}: {e}")).to_rgb8()
}

fn compare(a: &str, b: &str, preset: Option<usize>) {
    let (na, gb) = (load(a), load(b));
    if na.dimensions() != gb.dimensions() {
        eprintln!("sizes differ: {:?} vs {:?} – exports must be aligned", na.dimensions(), gb.dimensions());
        std::process::exit(2);
    }
    let pairs: Vec<([u8; 3], [u8; 3])> = na.pixels().zip(gb.pixels()).map(|(x, y)| (x.0, y.0)).collect();
    let n = pairs.len() as f32;
    println!("{} × {} px, {} pixel pairs", na.width(), na.height(), pairs.len());

    println!("\nTone mapping (input luma bin → median output luma, pixels):");
    for bin in 0..16 {
        let lo = bin as f32 * 16.0;
        let mut outs: Vec<f32> = pairs.iter().filter(|(x, _)| (lo..lo + 16.0).contains(&luma(*x))).map(|(_, y)| luma(*y)).collect();
        if outs.len() > 100 {
            let c = outs.len();
            println!("  {:>5.0}–{:<5.0} → {:>6.1}   ({c})", lo, lo + 16.0, percentile(&mut outs, 0.5));
        }
    }
    let mut la: Vec<f32> = pairs.iter().map(|(x, _)| luma(*x)).collect();
    let mut lb: Vec<f32> = pairs.iter().map(|(_, y)| luma(*y)).collect();
    print!("\nLuma percentiles  in / out:");
    for q in [0.01, 0.05, 0.5, 0.95, 0.99] {
        print!("  p{:.0} {:.0}/{:.0}", q * 100.0, percentile(&mut la, q), percentile(&mut lb, q));
    }
    let clip = |v: &[([u8; 3], [u8; 3])], f: &dyn Fn(&([u8; 3], [u8; 3])) -> [u8; 3]| {
        let lo = v.iter().filter(|p| f(p).iter().all(|c| *c <= 2)).count() as f32 / n;
        let hi = v.iter().filter(|p| f(p).iter().any(|c| *c >= 253)).count() as f32 / n;
        (lo * 100.0, hi * 100.0)
    };
    let (a0, a1) = clip(&pairs, &|p| p.0);
    let (b0, b1) = clip(&pairs, &|p| p.1);
    println!("\nClipped black / white: in {a0:.2}% / {a1:.2}%   out {b0:.2}% / {b1:.2}%");

    println!("\nChroma gain by input saturation (mean out chroma ÷ in chroma):");
    for bin in 0..5 {
        let lo = bin as f32 * 0.2;
        let sel: Vec<_> = pairs.iter().filter(|(x, _)| chroma(*x) > 6.0 && (lo..lo + 0.2).contains(&sat(*x))).collect();
        if sel.len() > 100 {
            let g = sel.iter().map(|(_, y)| chroma(*y)).sum::<f32>() / sel.iter().map(|(x, _)| chroma(*x)).sum::<f32>();
            println!("  saturation {:.1}–{:.1}: ×{g:.2}  ({})", lo, lo + 0.2, sel.len());
        }
    }

    // Spatial test: identical input colors (quantized to 4 levels per step) should map to one
    // output color for a global transform. Spread well above JPEG noise suggests local processing.
    let mut groups: std::collections::HashMap<[u8; 3], Vec<f32>> = std::collections::HashMap::new();
    for (x, y) in &pairs {
        groups.entry([x[0] / 4, x[1] / 4, x[2] / 4]).or_default().push(luma(*y));
    }
    let mut spreads: Vec<f32> = groups
        .values_mut()
        .filter(|v| v.len() >= 200)
        .map(|v| percentile(v, 0.9) - percentile(v, 0.1))
        .collect();
    let groups_used = spreads.len();
    println!(
        "\nSame-input spread (output luma p90−p10 over {groups_used} color groups): median {:.1}, p90 {:.1}",
        percentile(&mut spreads, 0.5),
        percentile(&mut spreads, 0.9)
    );
    println!("  Compare with the same number for two neutral exports (JPEG baseline); a clearly larger value means the edit depends on surroundings.");

    if let Some(i) = preset {
        let presets = grade::presets();
        let p = &presets[i.min(presets.len() - 1)];
        match p.grade.prepare() {
            Some(prep) => {
                let mut sum = 0f64;
                let mut sq = 0f64;
                for (x, y) in &pairs {
                    let e = prep.apply(*x);
                    for c in 0..3 {
                        let d = e[c] as f64 - y[c] as f64;
                        sum += d.abs();
                        sq += d * d;
                    }
                }
                let m = pairs.len() as f64 * 3.0;
                println!("\nPano360 preset \"{}\" vs graded export: mean |error| {:.2}, RMS {:.2} (8-bit levels)", p.name, sum / m, (sq / m).sqrt());
            }
            None => println!("\nPreset \"{}\" is neutral.", p.name),
        }
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("chart") if args.len() >= 2 => chart(&args[1]),
        Some("compare") if args.len() >= 3 => {
            let preset = args.iter().position(|a| a == "--preset").and_then(|i| args.get(i + 1)).and_then(|s| s.parse().ok());
            compare(&args[1], &args[2], preset)
        }
        _ => {
            eprintln!("usage: grade_pairs chart <out.jpg> | compare <neutral.jpg> <graded.jpg> [--preset N]");
            std::process::exit(1);
        }
    }
}
