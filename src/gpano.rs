//! Google Photo Sphere XMP metadata (GPano namespace).
//! Spec: https://developers.google.com/streetview/spherical-metadata

use regex::Regex;
use std::sync::OnceLock;

pub const NS: &str = "http://ns.google.com/photos/1.0/panorama/";

#[derive(Clone, Debug, PartialEq)]
pub struct GPano {
    pub use_viewer: bool,
    pub projection: String,
    pub crop_w: u32,
    pub crop_h: u32,
    pub full_w: u32,
    pub full_h: u32,
    pub crop_left: u32,
    pub crop_top: u32,
    pub pose_heading: Option<f64>,
    pub pose_pitch: Option<f64>,
    pub pose_roll: Option<f64>,
    pub init_heading: Option<f64>,
    pub init_pitch: Option<f64>,
    pub init_fov: Option<f64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    Missing,
    Incomplete,
    Ok,
}

/// The GPano values as read from a file. Every field is optional there.
#[derive(Clone, Debug, Default)]
pub struct Found {
    pub use_viewer: Option<bool>,
    pub projection: Option<String>,
    pub crop_w: Option<u32>,
    pub crop_h: Option<u32>,
    pub full_w: Option<u32>,
    pub full_h: Option<u32>,
    pub crop_left: Option<u32>,
    pub crop_top: Option<u32>,
    pub pose_heading: Option<f64>,
    pub pose_pitch: Option<f64>,
    pub pose_roll: Option<f64>,
    pub init_heading: Option<f64>,
    pub init_pitch: Option<f64>,
    pub init_fov: Option<f64>,
}

impl Found {
    pub fn any(&self) -> bool {
        self.projection.is_some()
            || self.use_viewer.is_some()
            || self.full_w.is_some()
            || self.crop_w.is_some()
            || self.pose_heading.is_some()
            || self.init_heading.is_some()
    }
}

fn read_prop(xmp: &str, name: &str) -> Option<String> {
    let attr = Regex::new(&format!(r#"GPano:{name}\s*=\s*["']([^"']*)["']"#)).ok()?;
    if let Some(c) = attr.captures(xmp) {
        return Some(c[1].trim().to_string());
    }
    let elem = Regex::new(&format!(r"<GPano:{name}>\s*([^<]*?)\s*</GPano:{name}>")).ok()?;
    elem.captures(xmp).map(|c| c[1].to_string())
}

fn real(xmp: &str, name: &str) -> Option<f64> {
    read_prop(xmp, name).and_then(|s| s.parse::<f64>().ok()).filter(|v| v.is_finite())
}

fn int(xmp: &str, name: &str) -> Option<u32> {
    // Integers are sometimes written as reals ("5504.0").
    real(xmp, name).filter(|v| *v >= 0.0).map(|v| v.round() as u32)
}

pub fn read(xmp: Option<&str>) -> Found {
    let Some(x) = xmp else { return Found::default() };
    let num = real;
    Found {
        use_viewer: read_prop(x, "UsePanoramaViewer").map(|v| v.eq_ignore_ascii_case("true")),
        projection: read_prop(x, "ProjectionType"),
        crop_w: int(x, "CroppedAreaImageWidthPixels"),
        crop_h: int(x, "CroppedAreaImageHeightPixels"),
        full_w: int(x, "FullPanoWidthPixels"),
        full_h: int(x, "FullPanoHeightPixels"),
        crop_left: int(x, "CroppedAreaLeftPixels"),
        crop_top: int(x, "CroppedAreaTopPixels"),
        pose_heading: num(x, "PoseHeadingDegrees"),
        pose_pitch: num(x, "PosePitchDegrees"),
        pose_roll: num(x, "PoseRollDegrees"),
        init_heading: num(x, "InitialViewHeadingDegrees"),
        init_pitch: num(x, "InitialViewPitchDegrees"),
        init_fov: num(x, "InitialHorizontalFOVDegrees"),
    }
}

impl GPano {
    /// Correct values for an image of `w` x `h` pixels.
    pub fn suggest(w: u32, h: u32) -> GPano {
        let (full_w, full_h, left, top) = if w == 2 * h || w.abs_diff(2 * h) <= 2 {
            (w, h, 0, 0)
        } else if w > 2 * h {
            // Full 360 horizontally, but the top/bottom are cut off.
            let full_h = w / 2;
            (w, full_h, 0, (full_h - h) / 2)
        } else {
            // Taller than 2:1: assume the full height and a partial horizontal range.
            let full_w = h * 2;
            (full_w, h, (full_w - w) / 2, 0)
        };
        GPano {
            use_viewer: true,
            projection: "equirectangular".into(),
            crop_w: w,
            crop_h: h,
            full_w,
            full_h,
            crop_left: left,
            crop_top: top,
            pose_heading: None,
            pose_pitch: None,
            pose_roll: None,
            init_heading: None,
            init_pitch: None,
            init_fov: None,
        }
    }

    /// Merge what the file has with the correct values: keeps the file's
    /// optional fields (pose, initial view) and its crop layout if it fits.
    pub fn repaired(found: &Found, w: u32, h: u32) -> GPano {
        let mut g = GPano::suggest(w, h);
        if let (Some(fw), Some(fh), Some(l), Some(t)) = (found.full_w, found.full_h, found.crop_left, found.crop_top) {
            if fw >= w && fh >= h && l + w <= fw && t + h <= fh && fw.abs_diff(2 * fh) <= 2 {
                g.full_w = fw;
                g.full_h = fh;
                g.crop_left = l;
                g.crop_top = t;
            }
        }
        g.pose_heading = found.pose_heading;
        g.pose_pitch = found.pose_pitch;
        g.pose_roll = found.pose_roll;
        g.init_heading = found.init_heading;
        g.init_pitch = found.init_pitch;
        g.init_fov = found.init_fov;
        g
    }

    pub fn is_full_sphere(&self) -> bool {
        self.crop_w == self.full_w && self.crop_h == self.full_h
    }

    pub fn is_full_horizontal(&self) -> bool {
        self.crop_w == self.full_w
    }

    fn attributes(&self) -> String {
        let mut a = vec![
            format!("GPano:UsePanoramaViewer=\"{}\"", if self.use_viewer { "True" } else { "False" }),
            format!("GPano:ProjectionType=\"{}\"", self.projection),
            format!("GPano:CroppedAreaImageWidthPixels=\"{}\"", self.crop_w),
            format!("GPano:CroppedAreaImageHeightPixels=\"{}\"", self.crop_h),
            format!("GPano:FullPanoWidthPixels=\"{}\"", self.full_w),
            format!("GPano:FullPanoHeightPixels=\"{}\"", self.full_h),
            format!("GPano:CroppedAreaLeftPixels=\"{}\"", self.crop_left),
            format!("GPano:CroppedAreaTopPixels=\"{}\"", self.crop_top),
        ];
        let real = |v: f64| {
            let r = (v * 10.0).round() / 10.0;
            if r.fract() == 0.0 { format!("{r:.0}") } else { format!("{r:.1}") }
        };
        if let Some(v) = self.pose_heading {
            a.push(format!("GPano:PoseHeadingDegrees=\"{}\"", real(v)));
        }
        if let Some(v) = self.pose_pitch {
            a.push(format!("GPano:PosePitchDegrees=\"{}\"", real(v)));
        }
        if let Some(v) = self.pose_roll {
            a.push(format!("GPano:PoseRollDegrees=\"{}\"", real(v)));
        }
        if let Some(v) = self.init_heading {
            a.push(format!("GPano:InitialViewHeadingDegrees=\"{}\"", v.round() as i64));
        }
        if let Some(v) = self.init_pitch {
            a.push(format!("GPano:InitialViewPitchDegrees=\"{}\"", v.round() as i64));
        }
        if let Some(v) = self.init_fov {
            a.push(format!("GPano:InitialHorizontalFOVDegrees=\"{}\"", real(v)));
        }
        a.join("\n    ")
    }
}

/// Problems with the file's metadata, in plain words. Empty means all good.
pub fn problems(found: &Found, w: u32, h: u32) -> Vec<String> {
    let mut p = Vec::new();
    if !found.any() {
        p.push("No 360° tags. Viewers will show this as a flat photo.".into());
        return p;
    }
    match &found.projection {
        None => p.push("ProjectionType is missing.".into()),
        Some(v) if !v.eq_ignore_ascii_case("equirectangular") => {
            p.push(format!("ProjectionType is \"{v}\" instead of equirectangular."))
        }
        _ => {}
    }
    if found.use_viewer == Some(false) {
        p.push("UsePanoramaViewer is turned off.".into());
    } else if found.use_viewer.is_none() {
        p.push("UsePanoramaViewer is missing.".into());
    }
    match (found.crop_w, found.crop_h) {
        (Some(cw), Some(ch)) if cw != w || ch != h => {
            p.push(format!("Tags say {cw} × {ch} px, but the image is {w} × {h} px."))
        }
        (None, _) | (_, None) => p.push("Cropped image size is missing.".into()),
        _ => {}
    }
    match (found.full_w, found.full_h) {
        (Some(fw), Some(fh)) => {
            if fw.abs_diff(2 * fh) > 2 {
                p.push(format!("Full panorama size {fw} × {fh} is not 2:1."));
            }
            if fw < w || fh < h {
                p.push("Full panorama size is smaller than the image.".into());
            }
        }
        _ => p.push("Full panorama size is missing.".into()),
    }
    if found.crop_left.is_none() || found.crop_top.is_none() {
        p.push("Crop position (left/top) is missing.".into());
    }
    p
}

pub fn status(found: &Found, w: u32, h: u32) -> Status {
    if !found.any() {
        Status::Missing
    } else if problems(found, w, h).is_empty() {
        Status::Ok
    } else {
        Status::Incomplete
    }
}

fn strip_patterns() -> &'static [Regex; 4] {
    static R: OnceLock<[Regex; 4]> = OnceLock::new();
    R.get_or_init(|| {
        [
            Regex::new(r#"\s+GPano:\w+\s*=\s*"[^"]*""#).unwrap(),
            Regex::new(r#"\s+GPano:\w+\s*=\s*'[^']*'"#).unwrap(),
            Regex::new(r"\s*<GPano:\w+>[^<]*</GPano:\w+>").unwrap(),
            Regex::new(r"\s*<GPano:\w+\s*/>").unwrap(),
        ]
    })
}

/// Remove all GPano properties, keeping everything else (digiKam tags,
/// ratings, captions, ...).
fn strip(xmp: &str) -> String {
    let mut s = xmp.to_string();
    for r in strip_patterns() {
        s = r.replace_all(&s, "").into_owned();
    }
    // Drop now-empty descriptions that only declared the GPano namespace.
    let empty = Regex::new(r#"\s*<rdf:Description\s+rdf:about=["'][^"']*["']\s+xmlns:GPano=["'][^"']*["']\s*(/>|>\s*</rdf:Description>)"#).unwrap();
    empty.replace_all(&s, "").into_owned()
}

fn description(g: &GPano) -> String {
    format!(
        "  <rdf:Description rdf:about=\"\"\n    xmlns:GPano=\"{NS}\"\n    {}/>\n",
        g.attributes()
    )
}

/// The new XMP packet with `g` written into it. `None` removes all GPano tags.
pub fn write(existing: Option<&str>, g: Option<&GPano>) -> Option<String> {
    let base = existing.map(strip);
    let Some(g) = g else { return base };
    if let Some(mut x) = base {
        if let Some(idx) = x.rfind("</rdf:RDF>") {
            x.insert_str(idx, &description(g));
            return Some(x);
        }
    }
    Some(format!(
        "<?xpacket begin=\"\u{feff}\" id=\"W5M0MpCehiHzreSzNTczkc9d\"?>\n\
<x:xmpmeta xmlns:x=\"adobe:ns:meta/\" x:xmptk=\"Pano360\">\n\
 <rdf:RDF xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\">\n{}\
 </rdf:RDF>\n\
</x:xmpmeta>\n\
<?xpacket end=\"w\"?>",
        description(g)
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip_keeps_other_tags() {
        let src = r#"<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#"><rdf:Description rdf:about="" xmlns:xmp="http://ns.adobe.com/xap/1.0/" xmlns:GPano="http://ns.google.com/photos/1.0/panorama/" xmp:Rating="4" GPano:ProjectionType="cylindrical"><GPano:FullPanoWidthPixels>100</GPano:FullPanoWidthPixels></rdf:Description></rdf:RDF></x:xmpmeta>"#;
        let g = GPano::suggest(8000, 4000);
        let out = write(Some(src), Some(&g)).unwrap();
        assert!(out.contains(r#"xmp:Rating="4""#));
        assert!(!out.contains("cylindrical"));
        let f = read(Some(&out));
        assert_eq!(f.full_w, Some(8000));
        assert_eq!(f.projection.as_deref(), Some("equirectangular"));
        assert!(problems(&f, 8000, 4000).is_empty());
        let removed = write(Some(&out), None).unwrap();
        assert!(!read(Some(&removed)).any());
        assert!(removed.contains(r#"xmp:Rating="4""#));
    }

    #[test]
    fn partial_pano_suggestion() {
        let g = GPano::suggest(8000, 3000);
        assert_eq!((g.full_w, g.full_h, g.crop_top), (8000, 4000, 500));
    }
}
