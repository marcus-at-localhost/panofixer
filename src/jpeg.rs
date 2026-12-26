//! Minimal JPEG segment reader/writer.
//!
//! Only the header segments (everything before the first SOS marker) are parsed.
//! The entropy coded data is kept as one opaque blob, so metadata-only edits are
//! lossless: the image data is copied byte for byte.

pub const XMP_HEADER: &[u8] = b"http://ns.adobe.com/xap/1.0/\0";
const EXIF_HEADER: &[u8] = b"Exif\0\0";
const MAX_SEGMENT_PAYLOAD: usize = 65533;

#[derive(Clone, Debug, PartialEq)]
pub struct Segment {
    pub marker: u8,
    /// Payload without marker and length bytes.
    pub data: Vec<u8>,
}

impl Segment {
    fn is_app(&self) -> bool {
        (0xE0..=0xEF).contains(&self.marker) || self.marker == 0xFE
    }

    fn is_main_xmp(&self) -> bool {
        self.marker == 0xE1 && self.data.starts_with(XMP_HEADER)
    }

    fn is_exif(&self) -> bool {
        self.marker == 0xE1 && self.data.starts_with(EXIF_HEADER)
    }

    fn is_icc(&self) -> bool {
        self.marker == 0xE2 && self.data.starts_with(b"ICC_PROFILE\0")
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Jpeg {
    pub head: Vec<Segment>,
    /// Bytes from the SOS marker to the end of the file.
    pub rest: Vec<u8>,
}

fn is_standalone(marker: u8) -> bool {
    marker == 0x01 || (0xD0..=0xD7).contains(&marker)
}

impl Jpeg {
    pub fn parse(bytes: &[u8]) -> Result<Self, String> {
        if bytes.len() < 4 || bytes[0] != 0xFF || bytes[1] != 0xD8 {
            return Err("This is not a JPEG file.".into());
        }
        let mut pos = 2;
        let mut head = Vec::new();
        loop {
            if pos + 1 >= bytes.len() {
                return Err("The JPEG file ends unexpectedly.".into());
            }
            if bytes[pos] != 0xFF {
                return Err("The JPEG file structure is damaged.".into());
            }
            // Skip fill bytes.
            while pos + 1 < bytes.len() && bytes[pos + 1] == 0xFF {
                pos += 1;
            }
            let marker = bytes[pos + 1];
            if marker == 0xDA || marker == 0xD9 {
                return Ok(Jpeg { head, rest: bytes[pos..].to_vec() });
            }
            if is_standalone(marker) {
                head.push(Segment { marker, data: Vec::new() });
                pos += 2;
                continue;
            }
            if pos + 4 > bytes.len() {
                return Err("The JPEG file ends unexpectedly.".into());
            }
            let len = u16::from_be_bytes([bytes[pos + 2], bytes[pos + 3]]) as usize;
            if len < 2 || pos + 2 + len > bytes.len() {
                return Err("A JPEG segment has an invalid length.".into());
            }
            head.push(Segment { marker, data: bytes[pos + 4..pos + 2 + len].to_vec() });
            pos += 2 + len;
        }
    }

    pub fn to_bytes(&self) -> Vec<u8> {
        let size: usize = self.head.iter().map(|s| s.data.len() + 4).sum::<usize>() + self.rest.len() + 2;
        let mut out = Vec::with_capacity(size);
        out.extend_from_slice(&[0xFF, 0xD8]);
        for seg in &self.head {
            out.push(0xFF);
            out.push(seg.marker);
            if !is_standalone(seg.marker) {
                out.extend_from_slice(&((seg.data.len() + 2) as u16).to_be_bytes());
                out.extend_from_slice(&seg.data);
            }
        }
        out.extend_from_slice(&self.rest);
        out
    }

    /// The main (non-extended) XMP packet, if any.
    pub fn xmp(&self) -> Option<String> {
        self.head
            .iter()
            .find(|s| s.is_main_xmp())
            .map(|s| String::from_utf8_lossy(&s.data[XMP_HEADER.len()..]).into_owned())
    }

    /// Replace (or insert) the main XMP packet. `None` removes it.
    pub fn set_xmp(&mut self, xmp: Option<&str>) -> Result<(), String> {
        let new_seg = match xmp {
            Some(text) => {
                let mut data = XMP_HEADER.to_vec();
                data.extend_from_slice(text.as_bytes());
                if data.len() > MAX_SEGMENT_PAYLOAD {
                    // Editors often reserve kilobytes of whitespace padding; give some of it up.
                    data = XMP_HEADER.to_vec();
                    data.extend_from_slice(shrink_padding(text).as_bytes());
                }
                if data.len() > MAX_SEGMENT_PAYLOAD {
                    return Err("The XMP metadata of this file is too large to fit into a JPEG segment.".into());
                }
                Some(Segment { marker: 0xE1, data })
            }
            None => None,
        };
        if let Some(idx) = self.head.iter().position(|s| s.is_main_xmp()) {
            match new_seg {
                Some(seg) => self.head[idx] = seg,
                None => {
                    self.head.remove(idx);
                }
            }
        } else if let Some(seg) = new_seg {
            // Insert after JFIF (APP0) and EXIF (APP1) segments at the start.
            let mut idx = 0;
            while idx < self.head.len() && (self.head[idx].marker == 0xE0 || self.head[idx].is_exif()) {
                idx += 1;
            }
            self.head.insert(idx, seg);
        }
        Ok(())
    }

    /// The EXIF segment's payload, if any.
    pub fn exif(&self) -> Option<&[u8]> {
        self.head.iter().find(|s| s.is_exif()).map(|s| &s.data[..])
    }

    /// Replace the EXIF segment, or insert it after the JFIF header.
    pub fn set_exif(&mut self, data: Vec<u8>) {
        if let Some(s) = self.head.iter_mut().find(|s| s.is_exif()) {
            s.data = data;
        } else {
            let at = self.head.iter().take_while(|s| s.marker == 0xE0).count();
            self.head.insert(at, Segment { marker: 0xE1, data });
        }
    }

    pub fn has_icc(&self) -> bool {
        self.head.iter().any(|s| s.is_icc())
    }

    /// Whether the image data ends properly: a file that is still being written has no end marker yet.
    pub fn is_complete(&self) -> bool {
        self.rest.windows(2).rev().any(|b| b == [0xFF, 0xD9])
    }

    /// Copy the EXIF (APP1) and ICC profile (APP2) segments of `src` into this
    /// freshly encoded file, right after its JFIF header. Used for flat exports.
    pub fn copy_exif_and_icc_from(&mut self, src: &Jpeg) {
        let keep: Vec<Segment> = src
            .head
            .iter()
            .filter(|s| s.is_exif() || s.is_icc())
            .cloned()
            .collect();
        let at = self.head.iter().take_while(|s| s.marker == 0xE0).count();
        for (i, s) in keep.into_iter().enumerate() {
            self.head.insert(at + i, s);
        }
    }

    /// Build a new JPEG from freshly encoded image data, keeping all metadata
    /// segments (EXIF, XMP, ICC profile, comments, ...) of `self`.
    pub fn with_new_image_data(&self, encoded: &Jpeg) -> Jpeg {
        let mut head: Vec<Segment> = self.head.iter().filter(|s| s.is_app()).cloned().collect();
        let has_jfif = head.iter().any(|s| s.marker == 0xE0);
        let encoded_jfif: Vec<Segment> = if has_jfif {
            Vec::new()
        } else {
            encoded.head.iter().filter(|s| s.marker == 0xE0).cloned().collect()
        };
        for (i, s) in encoded_jfif.into_iter().enumerate() {
            head.insert(i, s);
        }
        head.extend(encoded.head.iter().filter(|s| !s.is_app()).cloned());
        Jpeg { head, rest: encoded.rest.clone() }
    }
}

/// Remove the whitespace padding in front of `<?xpacket end`, keeping one newline.
fn shrink_padding(text: &str) -> String {
    match text.rfind("<?xpacket end") {
        Some(end) => {
            let body = text[..end].trim_end();
            format!("{body}\n{}", &text[end..])
        }
        None => text.trim_end().to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn oversized_padding_is_trimmed() {
        let pad = " ".repeat(70_000);
        let xmp = format!("<x:xmpmeta>keep</x:xmpmeta>{pad}<?xpacket end=\"w\"?>");
        let mut j = Jpeg::parse(&sample_jpeg()).unwrap();
        j.set_xmp(Some(&xmp)).unwrap();
        assert_eq!(j.xmp().as_deref(), Some("<x:xmpmeta>keep</x:xmpmeta>\n<?xpacket end=\"w\"?>"));
    }

    fn sample_jpeg() -> Vec<u8> {
        let img = image::RgbImage::from_fn(64, 32, |x, y| image::Rgb([(x * 4) as u8, (y * 8) as u8, 128]));
        let mut buf = Vec::new();
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut buf, 90)
            .encode(img.as_raw(), 64, 32, image::ExtendedColorType::Rgb8)
            .unwrap();
        buf
    }

    #[test]
    fn xmp_roundtrip_is_lossless_for_image_data() {
        let bytes = sample_jpeg();
        let mut j = Jpeg::parse(&bytes).unwrap();
        assert!(j.xmp().is_none());
        let g = crate::gpano::GPano::suggest(64, 32);
        let xmp = crate::gpano::write(None, Some(&g)).unwrap();
        j.set_xmp(Some(&xmp)).unwrap();
        let out = j.to_bytes();
        let j2 = Jpeg::parse(&out).unwrap();
        assert_eq!(j2.rest, Jpeg::parse(&bytes).unwrap().rest);
        let found = crate::gpano::read(j2.xmp().as_deref());
        assert_eq!(found.full_w, Some(64));
        assert!(image::load_from_memory(&out).is_ok());
        // Removing it again.
        let mut j3 = j2.clone();
        j3.set_xmp(None).unwrap();
        assert!(j3.xmp().is_none());
    }

    #[test]
    fn a_cut_off_file_is_not_complete() {
        let bytes = sample_jpeg();
        assert!(Jpeg::parse(&bytes).unwrap().is_complete());
        let trailer = [&bytes[..], b"trailer"].concat();
        assert!(Jpeg::parse(&trailer).unwrap().is_complete());
        let mut cut = Jpeg::parse(&bytes).unwrap();
        cut.rest.truncate(cut.rest.len() / 2);
        assert!(!cut.is_complete());
    }

    #[test]
    fn exif_is_added_once() {
        let mut j = Jpeg::parse(&sample_jpeg()).unwrap();
        assert!(j.exif().is_none());
        j.set_exif(b"Exif\0\0one".to_vec());
        j.set_exif(b"Exif\0\0two".to_vec());
        assert_eq!(j.exif(), Some(&b"Exif\0\0two"[..]));
        assert_eq!(j.head.iter().filter(|s| s.is_exif()).count(), 1);
        assert!(image::load_from_memory(&j.to_bytes()).is_ok());
    }

    #[test]
    fn new_image_data_keeps_metadata() {
        let bytes = sample_jpeg();
        let mut orig = Jpeg::parse(&bytes).unwrap();
        orig.set_xmp(Some("<x:xmpmeta>keep</x:xmpmeta>")).unwrap();
        let fresh = Jpeg::parse(&sample_jpeg()).unwrap();
        let merged = orig.with_new_image_data(&fresh);
        assert_eq!(merged.xmp().as_deref(), Some("<x:xmpmeta>keep</x:xmpmeta>"));
        assert!(image::load_from_memory(&merged.to_bytes()).is_ok());
    }
}
