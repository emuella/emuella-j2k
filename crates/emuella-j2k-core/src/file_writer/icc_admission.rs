//! Which ICC profiles a colour specification box may hold.
//!
//! The clauses and PDF pages of ICC are those of ICC.1:2010 (retrieval
//! revision `f5cfea6325d627acd80467b4193ebdde46bf055c`), on which ISO 15076-1
//! is based. Table I.11 of ISO/IEC 15444-1:2024 (PDF page 173) also cites the
//! 1998 edition, whose profiles are of major version 2. What is read here is
//! common to both versions but for `parametricCurveType` and the `D2B0` to
//! `D2B3` tags, which version 2 does not define: see "Version 2" in the README
//! of `emuella-j2k-icc`.
//!
//! The checks are of a profile's kind and structure, not of its colour. See
//! docs/file-writing.md for what they leave unsaid.

use super::Channels;
use crate::restricted_icc::{Tags, read_u16, read_u32};
use crate::{J2kError, Result};

/// The shortest profile: its header and an empty tag table (7.2 and 7.3).
const SHORTEST: usize = 132;

/// Tags that every profile but a DeviceLink one holds (8.2, PDF page 41).
const COMMON_TAGS: [(&[u8; 4], &str); 3] = [
    (
        b"desc",
        "the ICC profile lacks or repeats its required description tag `desc`",
    ),
    (
        b"cprt",
        "the ICC profile lacks or repeats its required copyright tag `cprt`",
    ),
    (
        b"wtpt",
        "the ICC profile lacks or repeats its required media white point tag `wtpt`",
    ),
];

/// The tone reproduction curve of a Monochrome profile (8.3.4 and 8.4.4, PDF
/// pages 43 and 44).
const GREY_CURVE: [(&[u8; 4], &str); 1] = [(
    b"kTRC",
    "a Monochrome ICC profile lacks or repeats its required curve tag `kTRC`",
)];

/// The tone reproduction curves of a Three-Component Matrix-Based profile
/// (8.3.3 and 8.4.3, PDF pages 42 and 43).
const RGB_CURVES: [(&[u8; 4], &str); 3] = [
    (
        b"rTRC",
        "a Three-Component Matrix-Based ICC profile lacks or repeats its required curve tag `rTRC`",
    ),
    (
        b"gTRC",
        "a Three-Component Matrix-Based ICC profile lacks or repeats its required curve tag `gTRC`",
    ),
    (
        b"bTRC",
        "a Three-Component Matrix-Based ICC profile lacks or repeats its required curve tag `bTRC`",
    ),
];

/// The matrix columns of a Three-Component Matrix-Based profile (as above).
const RGB_COLUMNS: [(&[u8; 4], &str); 3] = [
    (
        b"rXYZ",
        "a Three-Component Matrix-Based ICC profile lacks or repeats its required colourant tag `rXYZ`",
    ),
    (
        b"gXYZ",
        "a Three-Component Matrix-Based ICC profile lacks or repeats its required colourant tag `gXYZ`",
    ),
    (
        b"bXYZ",
        "a Three-Component Matrix-Based ICC profile lacks or repeats its required colourant tag `bXYZ`",
    ),
];

/// Transforms to the profile connection space that take precedence over the
/// curves and matrix (8.10.2, PDF page 47). The `D2B` tags are of version 4
/// only.
const OVERRIDING_TABLES: [&[u8; 4]; 3] = [b"A2B0", b"A2B1", b"A2B2"];
const OVERRIDING_ELEMENTS: [&[u8; 4]; 4] = [b"D2B0", b"D2B1", b"D2B2", b"D2B3"];

fn refuse<T>(message: &'static str) -> Result<T> {
    Err(J2kError::InvalidParameter {
        parameter: "color",
        message,
    })
}

/// The channels of a profile that the restricted method admits: one of the
/// Monochrome or Three-Component Matrix-Based, input or display classes, with
/// their required tags and the XYZ profile connection space (ISO/IEC 15444-1
/// I.3.2 and Table I.9, PDF pages 162, 163 and 172).
pub(super) fn restricted(profile: &[u8]) -> Result<Channels> {
    let tags = structure(profile)?;
    let version_2 = profile[8] == 2;
    match &profile[12..16] {
        b"scnr" | b"mntr" => {}
        b"prtr" => {
            return refuse("the restricted method admits no ICC profile of the output class");
        }
        b"link" => {
            return refuse("the restricted method admits no ICC profile of the DeviceLink class");
        }
        b"spac" => {
            return refuse("the restricted method admits no ICC profile of the ColorSpace class");
        }
        b"abst" => {
            return refuse("the restricted method admits no ICC profile of the Abstract class");
        }
        b"nmcl" => {
            return refuse("the restricted method admits no ICC profile of the NamedColor class");
        }
        _ => return refuse("the ICC profile's class is not one that ICC.1:2010 7.2.5 lists"),
    }
    match &profile[20..24] {
        b"XYZ " => {}
        b"Lab " => {
            return refuse(
                "the restricted method admits no ICC profile whose connection space is Lab: it must be XYZ",
            );
        }
        _ => return refuse("the ICC profile's connection space is neither XYZ nor Lab"),
    }
    let monochrome = match &profile[16..20] {
        b"GRAY" => true,
        b"RGB " => false,
        _ => {
            return refuse(
                "the restricted method admits ICC profiles of GRAY and RGB data only: Monochrome and Three-Component Matrix-Based",
            );
        }
    };
    require(&tags, &COMMON_TAGS)?;
    // Such a tag, where present, is the profile's transform, so the profile
    // does not limit that to curves and a matrix as I.3.2 asks.
    let present = |signature: &&[u8; 4]| tags.contains(signature);
    if OVERRIDING_TABLES.iter().any(present)
        || (!version_2 && OVERRIDING_ELEMENTS.iter().any(present))
    {
        return refuse(
            "the restricted method admits no ICC profile with a transform tag (`A2B0` to `A2B2`, or `D2B0` to `D2B3` in version 4), which overrides its curves and matrix",
        );
    }
    let curves: &[_] = if monochrome { &GREY_CURVE } else { &RGB_CURVES };
    for (signature, missing) in curves {
        let data = find(&tags, signature, missing)?;
        if version_2 && data.starts_with(b"para") {
            return refuse(
                "an ICC profile of major version 2 has no parametricCurveType, and this one has it for a tone reproduction curve",
            );
        }
        if !is_curve(data) {
            return refuse(
                "a tone reproduction curve tag of the ICC profile is neither a whole curveType nor a whole parametricCurveType",
            );
        }
    }
    if monochrome {
        return Ok(Channels {
            count: 1,
            rgb: false,
        });
    }
    for (signature, missing) in &RGB_COLUMNS {
        // An XYZType holding one XYZNumber (10.29, PDF page 94).
        let data = find(&tags, signature, missing)?;
        if data.len() < 20 || !data.starts_with(b"XYZ ") {
            return refuse("a colourant tag of the ICC profile is not a whole XYZType");
        }
    }
    Ok(Channels {
        count: 3,
        rgb: true,
    })
}

/// The channels of any input profile, regardless of its class (ISO/IEC
/// 15444-15 D.4.2, PDF pages 62 and 63), if it says how to go from code values
/// to the profile connection space.
pub(super) fn any(profile: &[u8]) -> Result<Channels> {
    let tags = structure(profile)?;
    match &profile[12..16] {
        b"scnr" | b"mntr" | b"prtr" | b"spac" => {}
        b"link" | b"abst" | b"nmcl" => {
            return refuse(
                "an ICC profile of the DeviceLink, Abstract or NamedColor class has no transform from code values to the profile connection space",
            );
        }
        _ => return refuse("the ICC profile's class is not one that ICC.1:2010 7.2.5 lists"),
    }
    if !matches!(&profile[20..24], b"XYZ " | b"Lab ") {
        return refuse("the ICC profile's connection space is neither XYZ nor Lab");
    }
    let space = &profile[16..20];
    let Some(count) = data_channels(space) else {
        return refuse(
            "the ICC profile's data colour space is not one that ICC.1:2010 7.2.6 lists",
        );
    };
    require(&tags, &COMMON_TAGS)?;
    let has_all = |tag_names: &[(&[u8; 4], &str)]| {
        tag_names
            .iter()
            .all(|(signature, _)| tags.contains(signature))
    };
    // The curves are the transform of a Monochrome profile of any of three
    // classes, and with the matrix that of an input or display one (8.3 to
    // 8.5, PDF pages 42 to 45). Every other kind has the table (8.3.2, 8.4.2,
    // 8.5.2 and 8.7).
    let transforms = tags.contains(b"A2B0")
        || match (&profile[12..16], space) {
            (b"scnr" | b"mntr" | b"prtr", b"GRAY") => has_all(&GREY_CURVE),
            // The matrix gives XYZ and never Lab (8.3.3 and 8.4.3).
            (b"scnr" | b"mntr", b"RGB ") => {
                &profile[20..24] == b"XYZ " && has_all(&RGB_CURVES) && has_all(&RGB_COLUMNS)
            }
            _ => false,
        };
    if !transforms {
        return refuse(
            "the ICC profile has neither an `A2B0` tag nor the curves, and for RGB the matrix, that its class, data colour space and connection space allow instead",
        );
    }
    Ok(Channels {
        count,
        rgb: space == b"RGB ",
    })
}

/// The tags of a profile whose size, signature, version and tag table are
/// sound (7.2 and 7.3, PDF pages 35 to 41). It has a whole header.
fn structure(profile: &[u8]) -> Result<Tags<'_>> {
    if profile.len() < SHORTEST {
        return refuse("the ICC profile is shorter than its header and tag count");
    }
    if read_u32(profile, 0).map(u64::from) != Some(profile.len() as u64) {
        return refuse("the ICC profile's size field is not its length");
    }
    if &profile[36..40] != b"acsp" {
        return refuse("the ICC profile lacks the profile file signature `acsp`");
    }
    if !matches!(profile[8], 2 | 4) {
        return refuse(
            "the ICC profile is of a major version other than 2 and 4, those of the editions that ISO/IEC 15444-1 cites",
        );
    }
    Tags::read(profile).or_else(|_| {
        refuse("a tag of the ICC profile lies outside it, overlaps its tag table or is not aligned")
    })
}

fn find<'a>(tags: &Tags<'a>, signature: &[u8; 4], missing: &'static str) -> Result<&'a [u8]> {
    tags.find(signature).or_else(|_| refuse(missing))
}

fn require(tags: &Tags<'_>, required: &[(&[u8; 4], &'static str)]) -> Result<()> {
    required
        .iter()
        .try_for_each(|(signature, missing)| find(tags, signature, missing).map(|_| ()))
}

/// Whether `data` is a whole curveType (10.5, PDF page 63) or
/// parametricCurveType (10.16, PDF page 85).
fn is_curve(data: &[u8]) -> bool {
    let needed = match data.get(..4) {
        Some(b"curv") => read_u32(data, 8).map(|entries| 12 + 2 * u64::from(entries)),
        Some(b"para") => read_u16(data, 8)
            .and_then(|function| [1, 3, 4, 5, 7].get(usize::from(function)))
            .map(|parameters| 12 + 4 * parameters),
        _ => None,
    };
    needed.is_some_and(|needed| needed <= data.len() as u64)
}

/// The channels of a data colour space of Table 19 (PDF page 37).
fn data_channels(signature: &[u8]) -> Option<usize> {
    match signature {
        b"GRAY" => Some(1),
        b"XYZ " | b"Lab " | b"Luv " | b"YCbr" | b"Yxy " | b"RGB " | b"HSV " | b"HLS " | b"CMY " => {
            Some(3)
        }
        b"CMYK" => Some(4),
        [digit @ b'2'..=b'9', b'C', b'L', b'R'] => Some(usize::from(digit - b'0')),
        [digit @ b'A'..=b'F', b'C', b'L', b'R'] => Some(usize::from(digit - b'A') + 10),
        _ => None,
    }
}
