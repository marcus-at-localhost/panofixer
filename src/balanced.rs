//! "Balanced" color rendering for developed RAW panoramas: one camera-specific 33³ sRGB table per
//! validated camera, measured for the Natural RAW profile (revision `x5-rt-1`) developed with
//! RawTherapee 5.13. It adjusts hues on the developed, ungraded sRGB panorama and is blended with
//! it by an amount (0…100 %); grays stay exactly gray.
//!
//! A table is only ever chosen from the validated camera layout, the actual profile ID and
//! revision and the engine version of the development (never from a file name or the shared
//! profile revision string). Any other combination is unsupported until it has been measured.

use crate::lut::Lut;
use std::sync::OnceLock;

/// A Balanced table (stable ID and revision).
#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub enum Table {
    X5V1,
    X2V1,
}

/// The engine version both tables were measured with.
pub const ENGINE_VERSION: &str = "5.13";
/// The RAW profile the tables belong to.
pub const PROFILE_ID: &str = "natural";
/// Starting amount when Balanced is chosen the first time for a document.
pub const DEFAULT_AMOUNT: f32 = 50.0;

static X5_TABLE: OnceLock<Lut> = OnceLock::new();
static X2_TABLE: OnceLock<Lut> = OnceLock::new();

impl Table {
    pub const ALL: [Table; 2] = [Table::X5V1, Table::X2V1];

    /// Stable ID, also written into the provenance.
    pub fn id(self) -> &'static str {
        match self {
            Table::X5V1 => "balanced-x5-v1",
            Table::X2V1 => "balanced-x2-v1",
        }
    }

    pub fn revision(self) -> u32 {
        1
    }

    /// The Natural revision the table is offered with. The X5 table was measured on `x5-rt-1`;
    /// `x5-rt-2` only adds noise reduction and sharpening, with the same color and tone.
    pub fn profile_revision(self) -> &'static str {
        match self {
            Table::X5V1 => "x5-rt-2",
            Table::X2V1 => "x5-rt-1",
        }
    }

    /// The validated camera layout the table belongs to: TIFF Model and sensor size (the same
    /// values as `x5::X5` and `x5::ONE_X2`).
    pub fn camera(self) -> (&'static str, (usize, usize)) {
        match self {
            Table::X5V1 => ("Insta360 X5", (11904, 5952)),
            Table::X2V1 => ("Insta360 ONE X2", (3040, 6080)),
        }
    }

    fn source(self) -> &'static str {
        match self {
            Table::X5V1 => include_str!("../assets/raw/looks/balanced-x5-v1.cube"),
            Table::X2V1 => include_str!("../assets/raw/looks/balanced-x2-v1.cube"),
        }
    }

    /// The parsed table (parsed once per session).
    pub fn lut(self) -> &'static Lut {
        let cell = match self {
            Table::X5V1 => &X5_TABLE,
            Table::X2V1 => &X2_TABLE,
        };
        cell.get_or_init(|| Lut::parse(self.source(), self.id()).expect("embedded Balanced table is valid"))
    }

    /// The table for a validated camera layout (TIFF Model and sensor size).
    fn for_camera(model: &str, sensor: (usize, usize)) -> Option<Table> {
        Table::ALL.into_iter().find(|t| t.camera() == (model, sensor))
    }

    /// Which Balanced table, if any, has exactly the same contents as `lut` (titles ignored).
    pub fn matching(lut: &Lut) -> Option<Table> {
        Table::ALL.into_iter().find(|t| t.lut().same_table(lut))
    }
}

/// Choose the table for a development (camera layout from `x5::Layout`: TIFF Model and sensor
/// size), or explain why Balanced is not available for it.
pub fn select(model: &str, sensor: (usize, usize), profile_id: &str, profile_revision: &str, engine_version: &str) -> Result<Table, String> {
    let Some(t) = Table::for_camera(model, sensor) else {
        return Err(format!("Balanced has not been measured for this camera layout ({model} {} × {}) yet.", sensor.0, sensor.1));
    };
    if profile_id != PROFILE_ID {
        return Err("Balanced is available with the Natural RAW profile.".into());
    }
    if profile_revision != t.profile_revision() {
        return Err(format!("Balanced was measured for Natural {}, not {profile_revision}.", t.profile_revision()));
    }
    if engine_version.trim() != ENGINE_VERSION {
        return Err(format!("Balanced was tested with RawTherapee {ENGINE_VERSION}; this panorama was developed with {engine_version}."));
    }
    Ok(t)
}

/// One pixel: mix(base, table(base), amount), amount 0…1.
#[inline]
pub fn mix(t: &Lut, c: [f32; 3], amount: f32) -> [f32; 3] {
    let o = t.apply(c);
    [c[0] + (o[0] - c[0]) * amount, c[1] + (o[1] - c[1]) * amount, c[2] + (o[2] - c[2]) * amount]
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Numerical fixtures from the color study: input → output at 100 %.
    const X5_CHECKS: [([u8; 3], [u8; 3]); 10] = [
        ([38, 48, 41], [38, 48, 41]),
        ([179, 63, 46], [179, 63, 46]),
        ([100, 145, 61], [107, 143, 59]),
        ([114, 114, 114], [114, 114, 114]),
        ([212, 138, 121], [212, 138, 121]),
        ([109, 169, 178], [117, 166, 181]),
        ([121, 174, 183], [128, 172, 186]),
        ([0, 160, 230], [25, 151, 244]),
        ([0, 173, 242], [31, 163, 252]),
        ([37, 125, 244], [54, 119, 251]),
    ];
    const X2_CHECKS: [([u8; 3], [u8; 3]); 10] = [
        ([38, 48, 41], [38, 48, 41]),
        ([179, 63, 46], [180, 63, 47]),
        ([100, 145, 61], [90, 148, 64]),
        ([114, 114, 114], [114, 114, 114]),
        ([212, 138, 121], [213, 138, 122]),
        ([109, 169, 178], [111, 168, 180]),
        ([121, 174, 183], [123, 173, 185]),
        ([0, 160, 230], [9, 156, 239]),
        ([0, 173, 242], [11, 169, 250]),
        ([37, 125, 244], [44, 122, 250]),
    ];

    fn unit(p: [u8; 3]) -> [f32; 3] {
        [p[0] as f32 / 255.0, p[1] as f32 / 255.0, p[2] as f32 / 255.0]
    }

    fn byte(c: [f32; 3]) -> [u8; 3] {
        c.map(|v| (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u8)
    }

    #[test]
    fn tables_parse_as_33_cubes() {
        for t in Table::ALL {
            assert_eq!(t.lut().describe(), "33³", "{}", t.id());
        }
        assert_ne!(Table::X5V1.lut(), Table::X2V1.lut());
        assert!(!Table::X5V1.lut().same_table(Table::X2V1.lut()));
    }

    #[test]
    fn fixtures_match_within_one_level() {
        for (t, checks) in [(Table::X5V1, &X5_CHECKS), (Table::X2V1, &X2_CHECKS)] {
            for (i, o) in checks.iter() {
                let got = byte(mix(t.lut(), unit(*i), 1.0));
                for c in 0..3 {
                    assert!(got[c].abs_diff(o[c]) <= 1, "{} {i:?}: {got:?} vs {o:?}", t.id());
                }
            }
        }
        // The headline fixture.
        assert!(byte(mix(Table::X5V1.lut(), unit([121, 174, 183]), 1.0)).iter().zip([128u8, 172, 186]).all(|(a, b)| a.abs_diff(b) <= 1));
        assert!(byte(mix(Table::X2V1.lut(), unit([121, 174, 183]), 1.0)).iter().zip([123u8, 173, 185]).all(|(a, b)| a.abs_diff(b) <= 1));
    }

    #[test]
    fn half_strength_is_the_unrounded_mix() {
        for t in Table::ALL {
            for (i, _) in X5_CHECKS {
                let base = unit(i);
                let full = t.lut().apply(base);
                let half = mix(t.lut(), base, 0.5);
                for c in 0..3 {
                    let want = (base[c] + full[c]) / 2.0;
                    assert!((half[c] - want).abs() < 1e-6, "{} {i:?}", t.id());
                }
            }
        }
    }

    #[test]
    fn all_256_grays_stay_exact() {
        for t in Table::ALL {
            for v in 0..=255u8 {
                for a in [0.5f32, 1.0] {
                    assert_eq!(byte(mix(t.lut(), unit([v, v, v]), a)), [v, v, v], "{} gray {v} at {a}", t.id());
                }
            }
        }
    }

    #[test]
    fn selection_needs_camera_profile_revision_and_engine() {
        let x5 = ("Insta360 X5", (11904, 5952));
        let x2 = ("Insta360 ONE X2", (3040, 6080));
        assert_eq!(select(x5.0, x5.1, "natural", "x5-rt-2", "5.13"), Ok(Table::X5V1));
        assert!(select(x5.0, x5.1, "natural", "x5-rt-1", "5.13").is_err());
        assert!(select(x2.0, x2.1, "natural", "x5-rt-2", "5.13").is_err());
        assert_eq!(select(x2.0, x2.1, "natural", "x5-rt-1", "5.13"), Ok(Table::X2V1));
        // Never another camera's table, never for other profiles, revisions or engines.
        assert!(select(x5.0, x5.1, "embedded", "x5-rt-2", "5.13").unwrap_err().contains("Natural"));
        assert!(select(x5.0, x5.1, "natural", "x5-rt-3", "5.13").unwrap_err().contains("x5-rt-3"));
        assert!(select(x2.0, x2.1, "natural", "x5-rt-1", "5.12").unwrap_err().contains("5.12"));
        // Layouts that are not validated: another X5 mode, a model/size mix, an unknown camera.
        assert!(select(x5.0, (5888, 2944), "natural", "x5-rt-2", "5.13").unwrap_err().contains("not been measured"));
        assert!(select(x2.0, x5.1, "natural", "x5-rt-1", "5.13").is_err());
        assert!(select("Other", x5.1, "natural", "x5-rt-1", "5.13").is_err());
    }

    #[test]
    fn renamed_copies_are_recognized() {
        let renamed = Table::X5V1.source().replace("TITLE \"X5 Balanced\"", "TITLE \"My look\"").replace("# Experimental", "# Copied");
        let l = Lut::parse(&renamed, "x").unwrap();
        assert_eq!(Table::matching(&l), Some(Table::X5V1));
        let other = Lut::parse(&crate::lut::write_cube("id", 33, |c| c), "x").unwrap();
        assert_eq!(Table::matching(&other), None);
    }
}
