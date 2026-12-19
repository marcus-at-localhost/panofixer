//! JPEG compression settings: what the original file used, and re-encoding
//! with either the original's own quantization tables or a chosen quality.

use crate::jpeg::Jpeg;
use jpeg_encoder::{ColorType, Encoder, QuantizationTableType, SamplingFactor};

/// Maps the zig-zag position (as stored in a DQT segment) to the natural
/// row-major position of a coefficient in the 8 x 8 block.
const ZIGZAG_TO_NATURAL: [usize; 64] = [
    0, 1, 8, 16, 9, 2, 3, 10, 17, 24, 32, 25, 18, 11, 4, 5, 12, 19, 26, 33, 40, 48, 41, 34, 27, 20, 13, 6, 7, 14,
    21, 28, 35, 42, 49, 56, 57, 50, 43, 36, 29, 22, 15, 23, 30, 37, 44, 51, 58, 59, 52, 45, 38, 31, 39, 46, 53,
    60, 61, 54, 47, 55, 62, 63,
];

/// ITU-T T.81 Annex K tables (natural order), the base of the common
/// "quality 1-100" scale used by libjpeg, cameras and most editors.
const ANNEX_K_LUMA: [u16; 64] = [
    16, 11, 10, 16, 24, 40, 51, 61, 12, 12, 14, 19, 26, 58, 60, 55, 14, 13, 16, 24, 40, 57, 69, 56, 14, 17, 22, 29,
    51, 87, 80, 62, 18, 22, 37, 56, 68, 109, 103, 77, 24, 35, 55, 64, 81, 104, 113, 92, 49, 64, 78, 87, 103, 121,
    120, 101, 72, 92, 95, 98, 112, 100, 103, 99,
];
const ANNEX_K_CHROMA: [u16; 64] = [
    17, 18, 24, 47, 99, 99, 99, 99, 18, 21, 26, 66, 99, 99, 99, 99, 24, 26, 56, 99, 99, 99, 99, 99, 47, 66, 99, 99,
    99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99,
    99, 99, 99, 99, 99, 99, 99, 99,
];

/// Compression facts read from the original file's header.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SourceInfo {
    /// Luma quantization table, natural order.
    pub luma: Option<[u16; 64]>,
    /// Chroma quantization table, natural order.
    pub chroma: Option<[u16; 64]>,
    /// Sampling factors of the first (luma) component, e.g. (2, 2) for 4:2:0.
    pub sampling: (u8, u8),
    pub components: u8,
    pub progressive: bool,
    /// Estimated quality on the libjpeg 1-100 scale.
    pub quality: Option<u8>,
}

impl SourceInfo {
    pub fn read(jpeg: &Jpeg) -> SourceInfo {
        let mut tables: [Option<[u16; 64]>; 4] = [None; 4];
        let mut info = SourceInfo { sampling: (1, 1), ..Default::default() };
        let mut comp_tables: Vec<u8> = Vec::new();
        for seg in &jpeg.head {
            match seg.marker {
                0xDB => parse_dqt(&seg.data, &mut tables),
                0xC0 | 0xC1 | 0xC2 => {
                    let d = &seg.data;
                    if d.len() < 6 {
                        continue;
                    }
                    info.progressive = seg.marker == 0xC2;
                    let n = d[5] as usize;
                    info.components = n as u8;
                    for i in 0..n {
                        let o = 6 + i * 3;
                        if o + 2 >= d.len() {
                            break;
                        }
                        if i == 0 {
                            info.sampling = (d[o + 1] >> 4, d[o + 1] & 0x0F);
                        }
                        comp_tables.push(d[o + 2] & 0x03);
                    }
                }
                _ => {}
            }
        }
        info.luma = comp_tables.first().and_then(|&t| tables[t as usize]);
        info.chroma = comp_tables.get(1).and_then(|&t| tables[t as usize]);
        info.quality = info.luma.map(|l| estimate_quality(&l, info.chroma.as_ref()));
        info
    }

    /// Chroma subsampling in the usual notation.
    pub fn subsampling_label(&self) -> &'static str {
        if self.components == 1 {
            return "greyscale";
        }
        match self.sampling {
            (1, 1) => "4:4:4",
            (2, 1) => "4:2:2",
            (1, 2) => "4:4:0",
            (2, 2) => "4:2:0",
            (4, 1) => "4:1:1",
            _ => "custom",
        }
    }

    /// Can the original's own tables and layout be reused?
    pub fn reusable(&self) -> bool {
        self.luma.is_some()
            && (self.components == 1 || (self.components == 3 && self.chroma.is_some()))
            && SamplingFactor::from_factors(self.sampling.0, self.sampling.1).is_some()
    }
}

fn parse_dqt(d: &[u8], tables: &mut [Option<[u16; 64]>; 4]) {
    let mut p = 0;
    while p < d.len() {
        let precision16 = d[p] >> 4 != 0;
        let id = (d[p] & 0x0F) as usize;
        p += 1;
        let need = if precision16 { 128 } else { 64 };
        if p + need > d.len() || id > 3 {
            return;
        }
        let mut t = [0u16; 64];
        for (k, &nat) in ZIGZAG_TO_NATURAL.iter().enumerate() {
            t[nat] = if precision16 { u16::from_be_bytes([d[p + 2 * k], d[p + 2 * k + 1]]) } else { d[p + k] as u16 };
        }
        tables[id] = Some(t);
        p += need;
    }
}

/// The libjpeg table for quality `q` (baseline, values 1..=255).
pub fn scaled_table(base: &[u16; 64], q: u8) -> [u16; 64] {
    let q = q.clamp(1, 100) as u32;
    let scale = if q < 50 { 5000 / q } else { 200 - 2 * q };
    let mut t = [0u16; 64];
    for i in 0..64 {
        t[i] = ((base[i] as u32 * scale + 50) / 100).clamp(1, 255) as u16;
    }
    t
}

/// Closest libjpeg quality for the given tables.
pub fn estimate_quality(luma: &[u16; 64], chroma: Option<&[u16; 64]>) -> u8 {
    let diff = |a: &[u16; 64], b: &[u16; 64]| a.iter().zip(b).map(|(x, y)| (*x as i32 - *y as i32).unsigned_abs()).sum::<u32>();
    (1..=100u8)
        .min_by_key(|&q| {
            let mut d = diff(luma, &scaled_table(&ANNEX_K_LUMA, q));
            if let Some(c) = chroma {
                d += diff(c, &scaled_table(&ANNEX_K_CHROMA, q));
            }
            // Prefer the higher quality on ties.
            (d, 100 - q)
        })
        .unwrap_or(95)
}

/// How a re-encoded image is compressed.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EncodeChoice {
    /// Reuse the original's quantization tables, subsampling and baseline/progressive layout.
    pub same_as_original: bool,
    /// Used when not matching the original (or when that isn't possible).
    pub quality: u8,
    /// No chroma subsampling (4:4:4) for the custom quality.
    pub full_color: bool,
}

impl EncodeChoice {
    /// What will actually be used for a file, in plain words.
    pub fn describe(&self, src: &SourceInfo) -> String {
        if self.same_as_original && src.reusable() {
            let q = src.quality.map(|q| format!("quality ≈{q}, ")).unwrap_or_default();
            format!("Same compression as the original ({q}{})", src.subsampling_label())
        } else {
            let sub = if src.components == 1 { "greyscale" } else if self.full_color { "4:4:4" } else { "4:2:0" };
            format!("Quality {}, {sub}", self.quality)
        }
    }
}

/// Encode 8-bit RGB pixels as a JPEG (without any metadata segments).
pub fn encode(rgb: &[u8], w: usize, h: usize, choice: &EncodeChoice, src: &SourceInfo) -> Result<Vec<u8>, String> {
    if w > u16::MAX as usize || h > u16::MAX as usize {
        return Err("The image is larger than JPEG allows (65535 px).".into());
    }
    let grey = src.components == 1;
    let mut buf = Vec::with_capacity(w * h / 2);
    let mut enc = Encoder::new(&mut buf, choice.quality.clamp(1, 100));
    enc.set_optimized_huffman_tables(true);
    if choice.same_as_original && src.reusable() {
        let luma = src.luma.unwrap();
        let chroma = src.chroma.unwrap_or(luma);
        enc.set_quantization_tables(
            QuantizationTableType::Custom(Box::new(luma)),
            QuantizationTableType::Custom(Box::new(chroma)),
        );
        if let Some(s) = SamplingFactor::from_factors(src.sampling.0, src.sampling.1) {
            enc.set_sampling_factor(s);
        }
        enc.set_progressive(src.progressive);
    } else {
        enc.set_sampling_factor(if choice.full_color { SamplingFactor::F_1_1 } else { SamplingFactor::F_2_2 });
    }
    let res = if grey {
        let luma: Vec<u8> = rgb.chunks_exact(3).map(|p| p[0]).collect();
        enc.encode(&luma, w as u16, h as u16, ColorType::Luma)
    } else {
        enc.encode(rgb, w as u16, h as u16, ColorType::Rgb)
    };
    res.map_err(|e| format!("Could not encode the image: {e}"))?;
    Ok(buf)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn libjpeg_file(q: u8) -> Vec<u8> {
        let img = image::RgbImage::from_fn(64, 32, |x, y| image::Rgb([(x * 4) as u8, (y * 8) as u8, 128]));
        let mut buf = Vec::new();
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut buf, q)
            .encode(img.as_raw(), 64, 32, image::ExtendedColorType::Rgb8)
            .unwrap();
        buf
    }

    #[test]
    fn estimates_quality_of_standard_files() {
        for q in [60u8, 75, 85, 92, 98] {
            let info = SourceInfo::read(&Jpeg::parse(&libjpeg_file(q)).unwrap());
            let est = info.quality.unwrap();
            assert!(est.abs_diff(q) <= 1, "quality {q} estimated as {est}");
            assert_eq!(info.components, 3);
        }
    }

    #[test]
    fn same_as_original_reuses_tables_and_subsampling() {
        let img = image::RgbImage::from_fn(64, 32, |x, y| image::Rgb([(x * 4) as u8, (y * 8) as u8, 128]));
        // A 4:2:0 source at quality 80.
        let src_choice = EncodeChoice { same_as_original: false, quality: 80, full_color: false };
        let src_bytes = encode(img.as_raw(), 64, 32, &src_choice, &SourceInfo { components: 3, ..Default::default() }).unwrap();
        let src = SourceInfo::read(&Jpeg::parse(&src_bytes).unwrap());
        assert_eq!(src.sampling, (2, 2));
        assert!(src.reusable());
        let out = encode(img.as_raw(), 64, 32, &EncodeChoice { same_as_original: true, quality: 100, full_color: true }, &src).unwrap();
        let again = SourceInfo::read(&Jpeg::parse(&out).unwrap());
        assert_eq!(again.luma, src.luma);
        assert_eq!(again.chroma, src.chroma);
        assert_eq!(again.sampling, (2, 2));
        assert!(image::load_from_memory(&out).is_ok());
    }

    /// For a 4:4:4 source, turning by whole JPEG blocks and re-encoding with the
    /// original tables loses far less than an arbitrary shift. (With 4:2:0 the
    /// chroma resampling round trip eats most of that advantage.)
    #[test]
    fn block_aligned_turn_is_nearly_lossless() {
        let (w, h) = (256usize, 128usize);
        let img = image::RgbImage::from_fn(w as u32, h as u32, |x, y| {
            let n = (x.wrapping_mul(2654435761) ^ y.wrapping_mul(40503)) % 97;
            image::Rgb([(x * 3 + n) as u8, (y * 5 + n * 2) as u8, ((x ^ y) + n) as u8])
        });
        let first = encode(img.as_raw(), w, h, &EncodeChoice { same_as_original: false, quality: 85, full_color: true }, &SourceInfo { components: 3, ..Default::default() }).unwrap();
        let src = SourceInfo::read(&Jpeg::parse(&first).unwrap());
        let a = image::load_from_memory(&first).unwrap().to_rgb8().into_raw();
        let shift = |px: &[u8], s: usize| -> Vec<u8> {
            let mut out = vec![0u8; px.len()];
            for y in 0..h {
                for x in 0..w {
                    let sx = (x + s) % w;
                    out[(y * w + x) * 3..(y * w + x) * 3 + 3].copy_from_slice(&px[(y * w + sx) * 3..(y * w + sx) * 3 + 3]);
                }
            }
            out
        };
        let loss = |s: usize| -> f64 {
            let shifted = shift(&a, s);
            let again = encode(&shifted, w, h, &EncodeChoice { same_as_original: true, quality: 85, full_color: false }, &src).unwrap();
            let b = image::load_from_memory(&again).unwrap().to_rgb8().into_raw();
            shifted.iter().zip(&b).map(|(x, y)| (*x as i32 - *y as i32).unsigned_abs() as f64).sum::<f64>() / b.len() as f64
        };
        let aligned = loss(16);
        let unaligned = loss(5);
        assert!(aligned * 2.0 < unaligned, "aligned {aligned:.2} vs unaligned {unaligned:.2}");
    }

    #[test]
    fn custom_quality_and_full_colour() {
        let img = image::RgbImage::from_fn(64, 32, |x, y| image::Rgb([(x * 4) as u8, (y * 8) as u8, 128]));
        let src = SourceInfo { components: 3, ..Default::default() };
        let out = encode(img.as_raw(), 64, 32, &EncodeChoice { same_as_original: false, quality: 90, full_color: true }, &src).unwrap();
        let info = SourceInfo::read(&Jpeg::parse(&out).unwrap());
        assert_eq!(info.sampling, (1, 1));
        assert_eq!(info.quality, Some(90));
    }
}
