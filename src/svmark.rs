//! Street View marker: after a successful upload, the photo ID, the Google Maps link and the
//! publish time are written into the photo's XMP packet (own namespace, next to the GPano tags).
//! EXIF has no field for an external photo ID, so XMP is the place tools like ExifTool show it.
//! The marker travels with the file (rename, move, other PC) and tells Pano360 the photo is
//! already on Street View.

use regex::Regex;
use std::sync::OnceLock;

pub const NS: &str = "http://ns.pano360.app/streetview/1.0/";
const PREFIX: &str = "Pano360SV";

#[derive(Clone, Debug, PartialEq, Default)]
pub struct Marker {
    pub photo_id: String,
    pub share_link: String,
    /// RFC 3339, UTC.
    pub published_at: String,
}

fn escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

fn unescape(s: &str) -> String {
    s.replace("&quot;", "\"").replace("&apos;", "'").replace("&lt;", "<").replace("&gt;", ">").replace("&amp;", "&")
}

fn read_prop(xmp: &str, name: &str) -> Option<String> {
    let attr = Regex::new(&format!(r#"{PREFIX}:{name}\s*=\s*(?:"([^"]*)"|'([^']*)')"#)).ok()?;
    if let Some(c) = attr.captures(xmp) {
        return c.get(1).or(c.get(2)).map(|m| unescape(m.as_str().trim()));
    }
    let elem = Regex::new(&format!(r"<{PREFIX}:{name}>\s*([^<]*?)\s*</{PREFIX}:{name}>")).ok()?;
    elem.captures(xmp).map(|c| unescape(&c[1]))
}

/// The marker in `xmp`, if the photo was published before.
pub fn read(xmp: Option<&str>) -> Option<Marker> {
    let x = xmp?;
    let photo_id = read_prop(x, "PhotoId").filter(|s| !s.is_empty())?;
    Some(Marker {
        photo_id,
        share_link: read_prop(x, "ShareLink").unwrap_or_default(),
        published_at: read_prop(x, "PublishedAt").unwrap_or_default(),
    })
}

fn strip_patterns() -> &'static [Regex; 5] {
    static R: OnceLock<[Regex; 5]> = OnceLock::new();
    R.get_or_init(|| {
        [
            Regex::new(&format!(r#"\s+{PREFIX}:\w+\s*=\s*"[^"]*""#)).unwrap(),
            Regex::new(&format!(r#"\s+{PREFIX}:\w+\s*=\s*'[^']*'"#)).unwrap(),
            Regex::new(&format!(r"\s*<{PREFIX}:\w+>[^<]*</{PREFIX}:\w+>")).unwrap(),
            Regex::new(&format!(r"\s*<{PREFIX}:\w+\s*/>")).unwrap(),
            // A description that now only declares the marker namespace.
            Regex::new(&format!(
                r#"\s*<rdf:Description\s+rdf:about=["'][^"']*["']\s+xmlns:{PREFIX}=["'][^"']*["']\s*(/>|>\s*</rdf:Description>)"#
            ))
            .unwrap(),
        ]
    })
}

fn strip(xmp: &str) -> String {
    let mut s = xmp.to_string();
    for r in strip_patterns() {
        s = r.replace_all(&s, "").into_owned();
    }
    s
}

fn description(m: &Marker) -> String {
    format!(
        "  <rdf:Description rdf:about=\"\"\n    xmlns:{PREFIX}=\"{NS}\"\n    {PREFIX}:PhotoId=\"{}\"\n    {PREFIX}:ShareLink=\"{}\"\n    {PREFIX}:PublishedAt=\"{}\"/>\n",
        escape(&m.photo_id),
        escape(&m.share_link),
        escape(&m.published_at)
    )
}

/// The XMP packet with `m` written into it (an older marker is replaced, everything else kept).
pub fn write(existing: Option<&str>, m: &Marker) -> String {
    if let Some(mut x) = existing.map(strip) {
        if let Some(idx) = x.rfind("</rdf:RDF>") {
            x.insert_str(idx, &description(m));
            return x;
        }
    }
    format!(
        "<?xpacket begin=\"\u{feff}\" id=\"W5M0MpCehiHzreSzNTczkc9d\"?>\n\
<x:xmpmeta xmlns:x=\"adobe:ns:meta/\" x:xmptk=\"Pano360\">\n\
 <rdf:RDF xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\">\n{}\
 </rdf:RDF>\n\
</x:xmpmeta>\n\
<?xpacket end=\"w\"?>",
        description(m)
    )
}

/// Unix seconds as RFC 3339 UTC ("2026-12-19T10:20:30Z").
pub fn rfc3339_utc(secs: u64) -> String {
    let days = (secs / 86_400) as i64;
    let rem = secs % 86_400;
    // Civil date from days since 1970-01-01 (Howard Hinnant's algorithm).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + if m <= 2 { 1 } else { 0 };
    format!("{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z", rem / 3600, rem % 3600 / 60, rem % 60)
}

/// Write the marker into the JPEG at `path` without touching the image data.
/// Returns the new file size.
pub fn write_file(path: &std::path::Path, m: &Marker, backup: bool) -> Result<u64, String> {
    let bytes = std::fs::read(path).map_err(|e| format!("Could not read the file: {e}"))?;
    let mut jpeg = crate::jpeg::Jpeg::parse(&bytes)?;
    let xmp = write(jpeg.xmp().as_deref(), m);
    jpeg.set_xmp(Some(&xmp))?;
    let out = jpeg.to_bytes();
    if backup {
        let mut b = path.to_path_buf().into_os_string();
        b.push(".bak");
        let b = std::path::PathBuf::from(b);
        if !b.exists() {
            std::fs::copy(path, &b).map_err(|e| format!("Could not create the backup: {e}"))?;
        }
    }
    crate::app::write_atomic(path, &out)?;
    Ok(out.len() as u64)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Marker {
        Marker {
            photo_id: "CAoSLEFGMVFpcE1".into(),
            share_link: "https://www.google.com/maps/@?api=1&map_action=pano&pano=CAoS".into(),
            published_at: "2026-12-19T10:20:30Z".into(),
        }
    }

    #[test]
    fn roundtrip_keeps_other_tags_and_replaces_old_marker() {
        let src = r#"<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#"><rdf:Description rdf:about="" xmlns:xmp="http://ns.adobe.com/xap/1.0/" xmlns:GPano="http://ns.google.com/photos/1.0/panorama/" xmp:Rating="4" GPano:ProjectionType="equirectangular"/></rdf:RDF></x:xmpmeta>"#;
        assert_eq!(read(Some(src)), None);
        let once = write(Some(src), &Marker { photo_id: "old".into(), ..sample() });
        let twice = write(Some(&once), &sample());
        assert_eq!(read(Some(&twice)), Some(sample()));
        assert_eq!(twice.matches("PhotoId=").count(), 1);
        assert!(twice.contains(r#"xmp:Rating="4""#));
        assert!(twice.contains("&amp;map_action"));
        assert_eq!(crate::gpano::read(Some(&twice)).projection.as_deref(), Some("equirectangular"));
        // Rewriting the 360° tags keeps the marker.
        let g = crate::gpano::GPano::suggest(4000, 2000);
        let regp = crate::gpano::write(Some(&twice), Some(&g)).unwrap();
        assert_eq!(read(Some(&regp)), Some(sample()));
        // A file without XMP gets a fresh packet.
        assert_eq!(read(Some(&write(None, &sample()))), Some(sample()));
    }

    #[test]
    fn utc_dates() {
        assert_eq!(rfc3339_utc(0), "1970-01-01T00:00:00Z");
        assert_eq!(rfc3339_utc(951_782_400), "2000-02-29T00:00:00Z");
        assert_eq!(rfc3339_utc(1_798_000_000), "2026-12-23T04:26:40Z");
    }
}
