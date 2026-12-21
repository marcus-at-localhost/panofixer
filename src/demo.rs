//! A synthetic 2:1 panorama without metadata, used by `--screenshot` and
//! `--self-test` when no file is given (same pattern as the make_test_pano example).

use std::path::{Path, PathBuf};

/// Sample location written into the demo panorama.
pub const DEMO_GPS: (f64, f64) = (47.3769, 8.5417);
/// The dark spot under the camera (rows below this share of the height: the last 12°).
pub const DEMO_TRIPOD_T: f32 = 1.0 - 12.0 / 180.0;
pub const DEMO_TRIPOD: [u8; 3] = [46, 50, 38];

pub fn image(w: u32) -> image::RgbImage {
    let h = w / 2;
    let colors: [[u8; 3]; 8] = [
        [220, 80, 70],
        [240, 180, 60],
        [80, 190, 120],
        [70, 130, 220],
        [180, 90, 200],
        [230, 230, 230],
        [250, 120, 40],
        [60, 200, 210],
    ];
    image::RgbImage::from_fn(w, h, |x, y| {
        let t = y as f32 / h as f32;
        let col = (x * 16 / w) as usize;
        let local = (x % (w / 16)) as f32 / (w / 16) as f32;
        let height = 0.08 + ((col * 97) % 300) as f32 / 300.0 * 0.15;
        if t < 0.5 && t > 0.5 - height && local > 0.1 && local < 0.85 {
            let c = colors[col % 8];
            let window = ((0.5 - t) * h as f32) as u32 % 40 < 18 && (x % 40) < 20;
            return if window { image::Rgb([40, 44, 60]) } else { image::Rgb(c) };
        }
        if t > DEMO_TRIPOD_T {
            // A dark tripod foot under the camera, for the retouch check.
            return image::Rgb(DEMO_TRIPOD);
        }
        if t < 0.5 {
            image::Rgb([(90.0 + 110.0 * t) as u8, (150.0 + 160.0 * t) as u8, 235])
        } else {
            let checker = ((x * 64 / w) + (y * 32 / h)) % 2 == 0;
            let k = if checker { 1.0 } else { 0.8 };
            image::Rgb([(110.0 * k) as u8, (120.0 * k) as u8, (70.0 * k) as u8])
        }
    })
}

/// Write the demo panorama as a JPEG (quality 90, no metadata) into `dir`.
pub fn write(dir: &Path) -> Result<PathBuf, String> {
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let p = dir.join("pano360-demo.jpg");
    let img = image(2048);
    let mut buf = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut buf, 90)
        .encode(img.as_raw(), img.width(), img.height(), image::ExtendedColorType::Rgb8)
        .map_err(|e| e.to_string())?;
    // Include unrelated metadata to verify that edits preserve it.
    let mut j = crate::jpeg::Jpeg::parse(&buf)?;
    j.set_xmp(Some(
        "<x:xmpmeta xmlns:x=\"adobe:ns:meta/\"><rdf:RDF xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\">\
         <rdf:Description rdf:about=\"\" xmlns:xmp=\"http://ns.adobe.com/xap/1.0/\" xmp:Rating=\"4\"/>\
         </rdf:RDF></x:xmpmeta>",
    ))?;
    j.head.insert(1, crate::jpeg::Segment { marker: 0xFE, data: b"Pano360 demo panorama".to_vec() });
    // A sample position, camera direction and date, as a phone or 360° camera writes them.
    j.head.insert(1, crate::jpeg::Segment { marker: 0xE1, data: crate::exif::build_exif(DEMO_GPS.0, DEMO_GPS.1, 408.0, 0.0, "2024-06-01T12:00:00") });
    std::fs::write(&p, j.to_bytes()).map_err(|e| e.to_string())?;
    Ok(p)
}
