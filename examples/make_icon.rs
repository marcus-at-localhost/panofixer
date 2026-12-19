//! Renders the app icon from the same Phosphor glyph and colour as the header
//! (GLOBE_HEMISPHERE_WEST in the accent blue) and writes:
//!   assets/icon-256.png  – window/taskbar icon (loaded by main.rs)
//!   assets/pano360.ico   – embedded into pano360.exe by build.rs
//! Usage: cargo run --example make_icon --features icon-tool

use ab_glyph::{Font, FontRef, PxScale};

/// theme::ACCENT
const ACCENT: [u8; 3] = [79, 140, 255];
const SIZES: [u32; 7] = [16, 20, 24, 32, 48, 64, 256];

fn render(font: &FontRef, size: u32) -> image::RgbaImage {
    let ch = egui_phosphor::regular::GLOBE_HEMISPHERE_WEST.chars().next().unwrap();
    let id = font.glyph_id(ch);
    // Measure at a reference scale, then scale so the outline fills the square with a small margin.
    let probe = font.outline_glyph(id.with_scale(PxScale::from(1000.0))).expect("glyph has an outline");
    let b = probe.px_bounds();
    let target = size as f32 * if size <= 24 { 0.98 } else { 0.94 };
    let k = target / b.width().max(b.height());
    let glyph = id.with_scale_and_position(PxScale::from(1000.0 * k), ab_glyph::point(0.0, 0.0));
    let outlined = font.outline_glyph(glyph).unwrap();
    let ob = outlined.px_bounds();
    let ox = ((size as f32 - ob.width()) / 2.0).round() as i32;
    let oy = ((size as f32 - ob.height()) / 2.0).round() as i32;
    let mut img = image::RgbaImage::new(size, size);
    outlined.draw(|x, y, c| {
        let (px, py) = (x as i32 + ox, y as i32 + oy);
        if px >= 0 && py >= 0 && (px as u32) < size && (py as u32) < size {
            let a = (c.clamp(0.0, 1.0) * 255.0).round() as u8;
            let p = img.get_pixel_mut(px as u32, py as u32);
            if a > p[3] {
                *p = image::Rgba([ACCENT[0], ACCENT[1], ACCENT[2], a]);
            }
        }
    });
    img
}

fn png(img: &image::RgbaImage) -> Vec<u8> {
    let mut buf = std::io::Cursor::new(Vec::new());
    img.write_to(&mut buf, image::ImageFormat::Png).unwrap();
    buf.into_inner()
}

fn main() {
    let font = FontRef::try_from_slice(egui_phosphor::Variant::Regular.font_bytes()).expect("Phosphor font");
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("assets");
    std::fs::create_dir_all(&dir).unwrap();

    let images: Vec<(u32, Vec<u8>)> = SIZES.iter().map(|&s| (s, png(&render(&font, s)))).collect();
    std::fs::write(dir.join("icon-256.png"), &images.last().unwrap().1).unwrap();

    // ICO with PNG-compressed entries (supported since Windows Vista).
    let mut ico = Vec::new();
    ico.extend_from_slice(&[0, 0, 1, 0]);
    ico.extend_from_slice(&(images.len() as u16).to_le_bytes());
    let mut offset = 6 + 16 * images.len() as u32;
    for (s, data) in &images {
        let d = if *s >= 256 { 0 } else { *s as u8 };
        ico.extend_from_slice(&[d, d, 0, 0]);
        ico.extend_from_slice(&1u16.to_le_bytes());
        ico.extend_from_slice(&32u16.to_le_bytes());
        ico.extend_from_slice(&(data.len() as u32).to_le_bytes());
        ico.extend_from_slice(&offset.to_le_bytes());
        offset += data.len() as u32;
    }
    for (_, data) in &images {
        ico.extend_from_slice(data);
    }
    std::fs::write(dir.join("pano360.ico"), ico).unwrap();
    println!("wrote assets/icon-256.png and assets/pano360.ico ({} sizes)", images.len());
}
