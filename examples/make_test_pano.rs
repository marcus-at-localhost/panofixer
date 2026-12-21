//! Writes a synthetic 2:1 test panorama without any 360° metadata.
//! Usage: cargo run --example make_test_pano -- out.jpg [width]

#[path = "../src/meadow.rs"]
mod meadow;

fn main() {
    let mut args = std::env::args().skip(1);
    let out = args.next().unwrap_or_else(|| "test-pano.jpg".into());
    let w: u32 = args.next().and_then(|s| s.parse().ok()).unwrap_or(4096);
    let img = meadow::image(w);
    img.save_with_format(&out, image::ImageFormat::Jpeg).expect("write jpeg");
    println!("wrote {out} ({w} x {})", w / 2);
}
