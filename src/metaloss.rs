//! What another program dropped from a JPEG, and how to put it back without touching the picture.

use crate::exif::{self, PhotoInfo};
use crate::gpano::{self, GPano};
use crate::jpeg::Jpeg;
use crate::svmark::{self, Marker};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Tags360,
    Location,
    Taken,
    Camera,
    StreetView,
    OtherXmp,
    Profile,
}

impl Kind {
    pub fn label(self) -> &'static str {
        match self {
            Kind::Tags360 => "360° tags",
            Kind::Location => "Location",
            Kind::Taken => "Date taken",
            Kind::Camera => "Camera",
            Kind::StreetView => "Street View link",
            Kind::OtherXmp => "Other XMP data",
            Kind::Profile => "Color profile",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Loss {
    pub kind: Kind,
    /// `Before::restore` brings it back.
    pub fixable: bool,
}

/// The metadata of a photo before another program got it.
#[derive(Clone, Default)]
pub struct Before {
    exif: Option<Vec<u8>>,
    xmp: Option<String>,
    tags: Option<GPano>,
    marker: Option<Marker>,
    info: PhotoInfo,
    camera: Option<String>,
    icc: bool,
    size: (u32, u32),
}

impl Before {
    pub fn of(j: &Jpeg, w: u32, h: u32) -> Before {
        let xmp = j.xmp();
        let found = gpano::read(xmp.as_deref());
        Before {
            exif: j.exif().map(<[u8]>::to_vec),
            tags: found.any().then(|| GPano::repaired(&found, w, h)),
            marker: svmark::read(xmp.as_deref()),
            info: exif::read(j, xmp.as_deref()),
            camera: exif::camera(j),
            icc: j.has_icc(),
            size: (w, h),
            xmp,
        }
    }

    /// Pano360 saved the photo itself: what the file has now counts from here on. What it lacks was
    /// lost before and stays known, except 360° tags that the person removed.
    pub fn absorb(&mut self, saved: &Jpeg, w: u32, h: u32, tags_removed: bool) {
        let old = std::mem::replace(self, Before::of(saved, w, h));
        // 360° tags for another size never come back, not even as part of the old packet.
        let keep_tags = !tags_removed && old.size == self.size;
        let old_xmp = if keep_tags { old.xmp } else { old.xmp.and_then(|x| gpano::write(Some(&x), None)) };
        self.xmp = self.xmp.take().or(old_xmp);
        self.tags = self.tags.take().or(old.tags.filter(|_| keep_tags));
        // EXIF is one block: the one with the lost values stays the one to restore.
        let lost = [
            old.info.gps.is_some() && self.info.gps.is_none(),
            old.info.taken.is_some() && self.info.taken.is_none(),
            old.camera.is_some() && self.camera.is_none(),
        ];
        if self.exif.is_none() || lost.contains(&true) {
            self.exif = old.exif;
        }
        self.info.gps = self.info.gps.or(old.info.gps);
        self.info.taken = self.info.taken.take().or(old.info.taken);
        self.camera = self.camera.take().or(old.camera);
        self.marker = self.marker.take().or(old.marker);
        self.icc |= old.icc;
    }

    pub fn same_size(&self, w: u32, h: u32) -> bool {
        self.size == (w, h)
    }

    fn missing(&self, now: &Jpeg) -> Vec<Kind> {
        let xmp = now.xmp();
        let info = exif::read(now, xmp.as_deref());
        [
            (Kind::Tags360, self.tags.is_some() && !gpano::read(xmp.as_deref()).any()),
            (Kind::Location, self.info.gps.is_some() && info.gps.is_none()),
            (Kind::Taken, self.info.taken.is_some() && info.taken.is_none()),
            (Kind::Camera, self.camera.is_some() && exif::camera(now).is_none()),
            (Kind::StreetView, self.marker.is_some() && svmark::read(xmp.as_deref()).is_none()),
            (Kind::OtherXmp, xmp.is_none() && self.xmp.as_deref().is_some_and(has_other_properties)),
            (Kind::Profile, self.icc && !now.has_icc()),
        ]
        .into_iter()
        .filter_map(|(k, lost)| lost.then_some(k))
        .collect()
    }

    /// What `now` no longer has. Changed and added values are not losses.
    pub fn losses(&self, now: &Jpeg, w: u32, h: u32) -> Vec<Loss> {
        let lost = self.missing(now);
        if lost.is_empty() {
            return Vec::new();
        }
        let left = self.restore(now, w, h).map(|j| self.missing(&j)).unwrap_or_else(|_| lost.clone());
        lost.into_iter().map(|kind| Loss { kind, fixable: !left.contains(&kind) }).collect()
    }

    /// `now` with the lost metadata put back. The image data and the color profile stay as they are.
    pub fn restore(&self, now: &Jpeg, w: u32, h: u32) -> Result<Jpeg, String> {
        let lost = self.missing(now);
        let same_size = self.same_size(w, h);
        let mut out = now.clone();
        // Without a packet the old one comes back whole; tags for another size stay out of it.
        let mut xmp = now.xmp().or_else(|| match &self.xmp {
            Some(x) if !same_size => gpano::write(Some(x), None),
            x => x.clone(),
        });
        if let Some(g) = self.tags.as_ref().filter(|_| same_size && lost.contains(&Kind::Tags360)) {
            xmp = gpano::write(xmp.as_deref(), Some(g));
        }
        if let Some(m) = self.marker.as_ref().filter(|_| lost.contains(&Kind::StreetView)) {
            xmp = Some(svmark::write(xmp.as_deref(), m));
        }
        if xmp != now.xmp() {
            out.set_xmp(xmp.as_deref())?;
        }
        if [Kind::Location, Kind::Taken, Kind::Camera].iter().any(|k| lost.contains(k)) {
            if let Some(mut e) = self.exif.clone() {
                exif::make_upright(&mut e);
                out.set_exif(e);
            }
        }
        Ok(out)
    }
}

/// Whether an XMP packet has anything besides the 360° tags and Pano360's own marker.
fn has_other_properties(xmp: &str) -> bool {
    let name = regex::Regex::new(r"[\s<]([A-Za-z_][\w.-]*):[A-Za-z_]").unwrap();
    let other = name.captures_iter(xmp).any(|c| !matches!(&c[1], "GPano" | "Pano360SV" | "rdf" | "x" | "xml" | "xmlns"));
    other
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::exif::{build_exif_for, PhotoInfo};
    use crate::jpeg::Segment;

    fn picture(shade: u8) -> Jpeg {
        let img = image::RgbImage::from_fn(64, 32, |x, y| image::Rgb([(x * 4) as u8, (y * 8) as u8, shade]));
        let mut b = Vec::new();
        img.write_to(&mut std::io::Cursor::new(&mut b), image::ImageFormat::Jpeg).unwrap();
        Jpeg::parse(&b).unwrap()
    }

    fn bare() -> Jpeg {
        picture(200)
    }

    fn packet(attr: &str) -> String {
        format!(
            r#"<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#"><rdf:Description rdf:about="" xmlns:xmp="http://ns.adobe.com/xap/1.0/" xmlns:dc="http://purl.org/dc/elements/1.1/" {attr}/></rdf:RDF></x:xmpmeta>"#
        )
    }

    /// Camera, position, date, rating, 360° tags, Street View marker and color profile.
    fn full() -> Jpeg {
        let mut j = picture(40);
        let info = PhotoInfo { gps: Some((51.0, 13.7)), altitude: Some(120.0), taken: Some("2026-12-01T10:20:30".into()), ..Default::default() };
        j.set_exif(build_exif_for("Insta360", "X5", "test", &info));
        let x = gpano::write(Some(&packet(r#"xmp:Rating="4""#)), Some(&GPano::suggest(64, 32))).unwrap();
        let m = Marker { photo_id: "id".into(), share_link: "link".into(), published_at: "2026-12-02T00:00:00Z".into() };
        j.set_xmp(Some(&svmark::write(Some(&x), &m))).unwrap();
        let at = j.head.iter().position(|s| !matches!(s.marker, 0xE0 | 0xE1)).unwrap();
        j.head.insert(at, Segment { marker: 0xE2, data: b"ICC_PROFILE\0\x01\x01profile".to_vec() });
        j
    }

    fn kinds(l: &[Loss]) -> Vec<Kind> {
        l.iter().map(|x| x.kind).collect()
    }

    #[test]
    fn everything_dropped_is_reported_and_restored_except_the_profile() {
        let (old, new) = (full(), bare());
        let b = Before::of(&old, 64, 32);
        use Kind::*;
        assert_eq!(kinds(&b.losses(&new, 64, 32)), [Tags360, Location, Taken, Camera, StreetView, OtherXmp, Profile]);
        let fixed = b.restore(&new, 64, 32).unwrap();
        assert_eq!(fixed.rest, new.rest);
        assert!(!fixed.has_icc());
        assert!(fixed.xmp().unwrap().contains(r#"xmp:Rating="4""#));
        assert!(image::load_from_memory(&fixed.to_bytes()).is_ok());
        let left = b.losses(&fixed, 64, 32);
        assert_eq!((kinds(&left), left[0].fixable), (vec![Profile], false));
    }

    #[test]
    fn nothing_lost_reports_nothing() {
        assert!(Before::of(&full(), 64, 32).losses(&full(), 64, 32).is_empty());
        assert!(Before::of(&bare(), 64, 32).losses(&bare(), 64, 32).is_empty());
    }

    #[test]
    fn changed_values_and_added_xmp_survive() {
        let mut new = bare();
        new.set_xmp(Some(&packet(r#"dc:subject="kept""#))).unwrap();
        let b = Before::of(&full(), 64, 32);
        assert!(!kinds(&b.losses(&new, 64, 32)).contains(&Kind::OtherXmp));
        let x = b.restore(&new, 64, 32).unwrap().xmp().unwrap();
        assert!(x.contains(r#"dc:subject="kept""#));
        assert!(gpano::read(Some(&x)).any() && svmark::read(Some(&x)).is_some());
    }

    #[test]
    fn values_that_are_still_there_are_not_replaced() {
        // Only the position is gone; the 360° tags have a new heading that must stay.
        let mut new = full();
        let info = PhotoInfo { taken: Some("2026-12-01T10:20:30".into()), ..Default::default() };
        new.set_exif(build_exif_for("Insta360", "X5", "test", &info));
        let g = GPano { pose_heading: Some(77.0), ..GPano::suggest(64, 32) };
        new.set_xmp(gpano::write(new.xmp().as_deref(), Some(&g)).as_deref()).unwrap();
        let b = Before::of(&full(), 64, 32);
        assert_eq!(kinds(&b.losses(&new, 64, 32)), [Kind::Location]);
        let fixed = b.restore(&new, 64, 32).unwrap();
        assert!(b.losses(&fixed, 64, 32).is_empty());
        assert_eq!(gpano::read(fixed.xmp().as_deref()).pose_heading, Some(77.0));
    }

    #[test]
    fn a_new_size_gets_no_old_360_tags() {
        let b = Before::of(&full(), 64, 32);
        let l = b.losses(&bare(), 32, 16);
        assert!(l.iter().any(|x| x.kind == Kind::Tags360 && !x.fixable));
        assert!(!gpano::read(b.restore(&bare(), 32, 16).unwrap().xmp().as_deref()).any());
    }

    #[test]
    fn old_360_tags_stay_away_after_a_second_save_in_the_new_size() {
        let mut b = Before::of(&full(), 64, 32);
        b.absorb(&bare(), 32, 16, false);
        let x = b.restore(&bare(), 32, 16).unwrap().xmp().unwrap();
        assert!(!gpano::read(Some(&x)).any());
        assert!(x.contains(r#"xmp:Rating="4""#));
    }

    #[test]
    fn only_our_own_tags_are_not_reported_twice() {
        let mut old = bare();
        old.set_xmp(gpano::write(None, Some(&GPano::suggest(64, 32))).as_deref()).unwrap();
        assert_eq!(kinds(&Before::of(&old, 64, 32).losses(&bare(), 64, 32)), [Kind::Tags360]);
    }

    #[test]
    fn tags_added_or_removed_here_later_move_the_baseline() {
        let mut b = Before::of(&bare(), 64, 32);
        b.absorb(&full(), 64, 32, false);
        assert!(kinds(&b.losses(&bare(), 64, 32)).contains(&Kind::Tags360));
        b.absorb(&bare(), 64, 32, true);
        let k = kinds(&b.losses(&bare(), 64, 32));
        assert!(!k.contains(&Kind::Tags360) && k.contains(&Kind::Location));
        assert!(!gpano::read(b.restore(&bare(), 64, 32).unwrap().xmp().as_deref()).any());
    }
}
