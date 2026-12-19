//! Reads the few EXIF/XMP values Street View publishing needs: GPS position,
//! altitude, compass direction and capture time. Read-only; nothing is rewritten.

use crate::jpeg::Jpeg;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct PhotoInfo {
    /// Latitude, longitude in decimal degrees (north / east positive).
    pub gps: Option<(f64, f64)>,
    /// Metres above sea level.
    pub altitude: Option<f64>,
    /// Compass direction the camera faced (EXIF GPSImgDirection), degrees.
    pub direction: Option<f64>,
    /// Capture time as written in the file, "YYYY-MM-DDTHH:MM:SS" plus the offset if known.
    pub taken: Option<String>,
    /// UTC offset ("+02:00") if the file records one.
    pub offset: Option<String>,
}

impl PhotoInfo {
    /// Capture time as RFC 3339 for Google (assumes UTC when the file has no offset).
    pub fn taken_rfc3339(&self) -> Option<String> {
        let t = self.taken.as_ref()?;
        Some(match &self.offset {
            Some(o) => format!("{t}{o}"),
            None => format!("{t}Z"),
        })
    }
}

pub fn read(jpeg: &Jpeg, xmp: Option<&str>) -> PhotoInfo {
    let mut info = jpeg
        .head
        .iter()
        .find(|s| s.marker == 0xE1 && s.data.starts_with(b"Exif\0\0"))
        .map(|s| parse_tiff(&s.data[6..]))
        .unwrap_or_default();
    // digiKam and others may keep the position only in XMP.
    if let Some(x) = xmp {
        if info.gps.is_none() {
            if let (Some(lat), Some(lng)) = (xmp_coord(x, "GPSLatitude"), xmp_coord(x, "GPSLongitude")) {
                info.gps = Some((lat, lng));
            }
        }
        if info.taken.is_none() {
            if let Some(d) = xmp_value(x, "exif:DateTimeOriginal").or_else(|| xmp_value(x, "xmp:CreateDate")) {
                // "2023-05-01T10:20:30+02:00" or without offset.
                if d.len() >= 19 {
                    info.taken = Some(d[..19].to_string());
                    let rest = &d[19..];
                    let rest = rest.trim_start_matches(|c: char| c == '.' || c.is_ascii_digit());
                    if rest.len() == 6 && (rest.starts_with('+') || rest.starts_with('-')) {
                        info.offset = Some(rest.to_string());
                    } else if rest == "Z" {
                        info.offset = Some("Z".into());
                    }
                }
            }
        }
    }
    info
}

struct Tiff<'a> {
    d: &'a [u8],
    le: bool,
}

impl Tiff<'_> {
    fn u16(&self, o: usize) -> Option<u16> {
        let b = self.d.get(o..o + 2)?;
        Some(if self.le { u16::from_le_bytes([b[0], b[1]]) } else { u16::from_be_bytes([b[0], b[1]]) })
    }
    fn u32(&self, o: usize) -> Option<u32> {
        let b = self.d.get(o..o + 4)?;
        let a = [b[0], b[1], b[2], b[3]];
        Some(if self.le { u32::from_le_bytes(a) } else { u32::from_be_bytes(a) })
    }
    fn rational(&self, o: usize) -> Option<f64> {
        let (n, d) = (self.u32(o)?, self.u32(o + 4)?);
        (d != 0).then(|| n as f64 / d as f64)
    }

    /// Entries of the IFD at `off`: (tag, type, count, value offset field position).
    fn entries(&self, off: usize) -> Vec<(u16, u16, u32, usize)> {
        let Some(n) = self.u16(off) else { return Vec::new() };
        (0..n as usize)
            .filter_map(|i| {
                let e = off + 2 + i * 12;
                Some((self.u16(e)?, self.u16(e + 2)?, self.u32(e + 4)?, e + 8))
            })
            .collect()
    }

    /// Where an entry's data lives (inline if it fits in 4 bytes).
    fn data_at(&self, typ: u16, count: u32, field: usize) -> Option<usize> {
        let size = match typ {
            1 | 2 | 7 => 1,
            3 => 2,
            4 | 9 => 4,
            5 | 10 => 8,
            _ => return None,
        } * count as usize;
        if size <= 4 { Some(field) } else { self.u32(field).map(|v| v as usize) }
    }

    fn ascii(&self, typ: u16, count: u32, field: usize) -> Option<String> {
        let at = self.data_at(typ, count, field)?;
        let b = self.d.get(at..at + count as usize)?;
        let s: String = b.iter().take_while(|&&c| c != 0).map(|&c| c as char).collect();
        Some(s.trim().to_string()).filter(|s| !s.is_empty())
    }
}

fn parse_tiff(d: &[u8]) -> PhotoInfo {
    let mut info = PhotoInfo::default();
    if d.len() < 8 {
        return info;
    }
    let t = Tiff { d, le: &d[..2] == b"II" };
    let Some(ifd0) = t.u32(4) else { return info };
    let mut gps_ifd = None;
    let mut exif_ifd = None;
    for (tag, _, _, field) in t.entries(ifd0 as usize) {
        match tag {
            0x8825 => gps_ifd = t.u32(field),
            0x8769 => exif_ifd = t.u32(field),
            _ => {}
        }
    }
    if let Some(g) = gps_ifd {
        let (mut lat, mut lng, mut lat_ref, mut lng_ref) = (None, None, 'N', 'E');
        let mut alt_below = false;
        for (tag, typ, count, field) in t.entries(g as usize) {
            let dms = |t: &Tiff| -> Option<f64> {
                let at = t.data_at(typ, count, field)?;
                if count < 3 || typ != 5 {
                    return None;
                }
                Some(t.rational(at)? + t.rational(at + 8)? / 60.0 + t.rational(at + 16)? / 3600.0)
            };
            match tag {
                1 => lat_ref = t.ascii(typ, count, field).and_then(|s| s.chars().next()).unwrap_or('N'),
                2 => lat = dms(&t),
                3 => lng_ref = t.ascii(typ, count, field).and_then(|s| s.chars().next()).unwrap_or('E'),
                4 => lng = dms(&t),
                5 => alt_below = t.data_at(typ, count, field).and_then(|a| t.d.get(a)).copied() == Some(1),
                6 => info.altitude = t.data_at(typ, count, field).and_then(|a| t.rational(a)),
                17 => info.direction = t.data_at(typ, count, field).and_then(|a| t.rational(a)),
                _ => {}
            }
        }
        if let (Some(a), Some(b)) = (lat, lng) {
            let a = if lat_ref == 'S' { -a } else { a };
            let b = if lng_ref == 'W' { -b } else { b };
            // 0,0 is what some cameras write when they had no fix.
            if a.abs() <= 90.0 && b.abs() <= 180.0 && !(a == 0.0 && b == 0.0) {
                info.gps = Some((a, b));
            }
        }
        if alt_below {
            info.altitude = info.altitude.map(|v| -v);
        }
    }
    if let Some(e) = exif_ifd {
        for (tag, typ, count, field) in t.entries(e as usize) {
            match tag {
                // "YYYY:MM:DD HH:MM:SS"
                0x9003 => {
                    if let Some(s) = t.ascii(typ, count, field).filter(|s| s.len() >= 19) {
                        let b = s.as_bytes();
                        if b[4] == b':' && b[7] == b':' {
                            info.taken = Some(format!("{}-{}-{}T{}", &s[0..4], &s[5..7], &s[8..10], &s[11..19]));
                        }
                    }
                }
                0x9011 => info.offset = t.ascii(typ, count, field).filter(|s| s.len() == 6),
                _ => {}
            }
        }
    }
    info
}

fn xmp_value(x: &str, name: &str) -> Option<String> {
    let re = regex::Regex::new(&format!(r#"{}\s*=\s*["']([^"']+)["']|<{0}>([^<]+)</{0}>"#, regex::escape(name))).ok()?;
    let c = re.captures(x)?;
    c.get(1).or_else(|| c.get(2)).map(|m| m.as_str().trim().to_string())
}

/// XMP GPS coordinates look like "52,31.2000N" or "52,31,12N".
fn xmp_coord(x: &str, name: &str) -> Option<f64> {
    let v = xmp_value(x, &format!("exif:{name}"))?;
    let (num, hemi) = v.split_at(v.len().checked_sub(1)?);
    let parts: Vec<f64> = num.split(',').filter_map(|p| p.trim().parse().ok()).collect();
    let deg = match parts.as_slice() {
        [d, m] => d + m / 60.0,
        [d, m, s] => d + m / 60.0 + s / 3600.0,
        [d] => *d,
        _ => return None,
    };
    Some(if hemi.eq_ignore_ascii_case("S") || hemi.eq_ignore_ascii_case("W") { -deg } else { deg })
}

/// A minimal EXIF segment payload (big-endian TIFF) with GPS, direction and capture time.
/// Used by the demo panorama and the tests.
pub fn build_exif(lat: f64, lng: f64, altitude: f64, direction: f64, taken: &str) -> Vec<u8> {
    fn rat(v: f64) -> [u8; 8] {
        let n = (v * 10000.0).round() as u32;
        let mut b = [0u8; 8];
        b[..4].copy_from_slice(&n.to_be_bytes());
        b[4..].copy_from_slice(&10000u32.to_be_bytes());
        b
    }
    fn dms(v: f64) -> Vec<u8> {
        let v = v.abs();
        let d = v.floor();
        let m = ((v - d) * 60.0).floor();
        let s = ((v - d) * 60.0 - m) * 60.0;
        [rat(d), rat(m), rat(s)].concat()
    }
    // Layout: header(8) | IFD0 (2 entries) | Exif IFD (1 entry) | GPS IFD (7 entries) | data.
    let ifd0 = 8u32;
    let ifd0_len = 2 + 2 * 12 + 4;
    let exif_ifd = ifd0 + ifd0_len;
    let exif_len = 2 + 12 + 4;
    let gps_ifd = exif_ifd + exif_len;
    let gps_len = 2 + 7 * 12 + 4;
    let mut data_off = gps_ifd + gps_len;
    let mut data = Vec::new();
    let mut put = |bytes: &[u8], data: &mut Vec<u8>| -> u32 {
        let at = data_off;
        data.extend_from_slice(bytes);
        data_off += bytes.len() as u32;
        at
    };
    let date = format!("{}\0", taken.replacen('-', ":", 2).replace('T', " "));
    let date_at = put(date.as_bytes(), &mut data);
    let lat_at = put(&dms(lat), &mut data);
    let lng_at = put(&dms(lng), &mut data);
    let alt_at = put(&rat(altitude.abs()), &mut data);
    let dir_at = put(&rat(direction), &mut data);

    let mut t = b"MM\0\x2a".to_vec();
    t.extend_from_slice(&ifd0.to_be_bytes());
    let entry = |t: &mut Vec<u8>, tag: u16, typ: u16, count: u32, value: [u8; 4]| {
        t.extend_from_slice(&tag.to_be_bytes());
        t.extend_from_slice(&typ.to_be_bytes());
        t.extend_from_slice(&count.to_be_bytes());
        t.extend_from_slice(&value);
    };
    t.extend_from_slice(&2u16.to_be_bytes());
    entry(&mut t, 0x8769, 4, 1, exif_ifd.to_be_bytes());
    entry(&mut t, 0x8825, 4, 1, gps_ifd.to_be_bytes());
    t.extend_from_slice(&0u32.to_be_bytes());
    t.extend_from_slice(&1u16.to_be_bytes());
    entry(&mut t, 0x9003, 2, date.len() as u32, date_at.to_be_bytes());
    t.extend_from_slice(&0u32.to_be_bytes());
    t.extend_from_slice(&7u16.to_be_bytes());
    let ns = if lat < 0.0 { b'S' } else { b'N' };
    let ew = if lng < 0.0 { b'W' } else { b'E' };
    entry(&mut t, 1, 2, 2, [ns, 0, 0, 0]);
    entry(&mut t, 2, 5, 3, lat_at.to_be_bytes());
    entry(&mut t, 3, 2, 2, [ew, 0, 0, 0]);
    entry(&mut t, 4, 5, 3, lng_at.to_be_bytes());
    entry(&mut t, 5, 1, 1, [(altitude < 0.0) as u8, 0, 0, 0]);
    entry(&mut t, 6, 5, 1, alt_at.to_be_bytes());
    entry(&mut t, 17, 5, 1, dir_at.to_be_bytes());
    t.extend_from_slice(&0u32.to_be_bytes());
    t.extend_from_slice(&data);
    let mut seg = b"Exif\0\0".to_vec();
    seg.extend_from_slice(&t);
    seg
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::jpeg::Segment;

    #[test]
    fn reads_gps_direction_and_time_from_exif() {
        let mut j = Jpeg { head: Vec::new(), rest: Vec::new() };
        j.head.push(Segment { marker: 0xE1, data: build_exif(-33.8568, 151.2153, 12.5, 271.3, "2024-06-01T09:15:00") });
        let i = read(&j, None);
        let (lat, lng) = i.gps.unwrap();
        assert!((lat + 33.8568).abs() < 1e-4 && (lng - 151.2153).abs() < 1e-4, "{lat},{lng}");
        assert!((i.altitude.unwrap() - 12.5).abs() < 1e-3);
        assert!((i.direction.unwrap() - 271.3).abs() < 1e-3);
        assert_eq!(i.taken.as_deref(), Some("2024-06-01T09:15:00"));
        assert_eq!(i.taken_rfc3339().as_deref(), Some("2024-06-01T09:15:00Z"));
    }

    #[test]
    fn reads_gps_from_xmp() {
        let x = r#"<rdf:Description exif:GPSLatitude="52,31.2000N" exif:GPSLongitude="13,24.0000W" exif:DateTimeOriginal="2023-05-01T10:20:30+02:00"/>"#;
        let i = read(&Jpeg { head: Vec::new(), rest: Vec::new() }, Some(x));
        let (lat, lng) = i.gps.unwrap();
        assert!((lat - 52.52).abs() < 1e-6 && (lng + 13.4).abs() < 1e-6);
        assert_eq!(i.taken_rfc3339().as_deref(), Some("2023-05-01T10:20:30+02:00"));
    }
}
