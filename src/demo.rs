//! The generated demo panorama (see `meadow.rs`) without 360° metadata, used by `--screenshot` and
//! `--self-test` when no file is given (same pattern as the make_test_pano example).

use std::path::{Path, PathBuf};

/// Sample location written into the demo panorama.
pub const DEMO_GPS: (f64, f64) = (47.3769, 8.5417);

/// Write the demo panorama as a JPEG (quality 90, no metadata) into `dir`.
pub fn write(dir: &Path) -> Result<PathBuf, String> {
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let p = dir.join("pano360-demo.jpg");
    let img = crate::meadow::image(4096);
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
