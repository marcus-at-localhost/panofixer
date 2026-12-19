//! Writes a synthetic 2:1 test panorama without any 360° metadata.
//! Usage: cargo run --example make_test_pano -- out.jpg [width]

fn main() {
    let mut args = std::env::args().skip(1);
    let out = args.next().unwrap_or_else(|| "test-pano.jpg".into());
    let w: u32 = args.next().and_then(|s| s.parse().ok()).unwrap_or(4096);
    let h = w / 2;
    let colors: [[u8; 3]; 8] = [
        [220, 80, 70], [240, 180, 60], [80, 190, 120], [70, 130, 220],
        [180, 90, 200], [230, 230, 230], [250, 120, 40], [60, 200, 210],
    ];
    let img = image::RgbImage::from_fn(w, h, |x, y| {
        let t = y as f32 / h as f32;
        let col = (x * 16 / w) as usize;
        let local = (x % (w / 16)) as f32 / (w / 16) as f32;
        let height = 0.08 + ((col * 97) % 300) as f32 / 300.0 * 0.15;
        if t < 0.5 && t > 0.5 - height && local > 0.1 && local < 0.85 {
            let c = colors[col % 8];
            // windows
            let wy = ((0.5 - t) * h as f32) as u32 % 40 < 18 && (x % 40) < 20;
            return if wy { image::Rgb([40, 44, 60]) } else { image::Rgb(c) };
        }
        if t < 0.5 {
            image::Rgb([(90.0 + 110.0 * t) as u8, (150.0 + 160.0 * t) as u8, 235])
        } else {
            // ground with a checker floor so distortion is visible
            let checker = ((x * 64 / w) + (y * 32 / h)) % 2 == 0;
            let k = if checker { 1.0 } else { 0.8 };
            image::Rgb([(110.0 * k) as u8, (120.0 * k) as u8, (70.0 * k) as u8])
        }
    });
    img.save_with_format(&out, image::ImageFormat::Jpeg).expect("write jpeg");
    println!("wrote {out} ({w} x {h})");
}
