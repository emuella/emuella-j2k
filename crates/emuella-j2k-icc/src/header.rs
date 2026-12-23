//! The profile header (ICC.1:2010 7.2, and ICC.1:2001-04 6.1 for version 2).

use crate::element::{u32_at, xyz_number_at};
use crate::error::{Result, UnsupportedFeature, malformed, truncated, unsupported};

/// Bytes of the profile header.
pub(crate) const LENGTH: usize = 128;

/// The PCS illuminant and white point (ICC.1:2010 7.2.16 and Table 14).
pub(crate) const D50: [f64; 3] = [0.9642, 1.0, 0.8249];

/// Whether `value` rounds to [`D50`].
///
/// The text states the illuminant to four decimal places and not how to round
/// it to an s15Fixed16Number, so any encoding that rounds to the stated values
/// is accepted.
pub(crate) fn is_d50(value: [f64; 3]) -> bool {
    value
        .iter()
        .zip(D50)
        .all(|(value, stated)| (value - stated).abs() <= 0.000_05)
}

/// A profile version (ICC.1:2010 7.2.4).
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct Version {
    pub major: u8,
    pub minor: u8,
    pub bug_fix: u8,
}

/// A device class this crate parses (ICC.1:2010 Table 18).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub enum DeviceClass {
    Input,
    Display,
    Output,
    ColourSpace,
}

/// The data colour space on the device side (ICC.1:2010 Table 19).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub enum ColourSpace {
    Xyz,
    Lab,
    Luv,
    YCbCr,
    Yxy,
    Rgb,
    Grey,
    Hsv,
    Hls,
    Cmyk,
    Cmy,
    /// A space named only by its number of colours, 2 to 15.
    Colours(u8),
}

impl ColourSpace {
    /// The number of device channels, 1 to 15.
    #[must_use]
    pub const fn channels(self) -> usize {
        match self {
            Self::Grey => 1,
            Self::Cmyk => 4,
            Self::Colours(count) => count as usize,
            _ => 3,
        }
    }

    fn read(signature: [u8; 4]) -> Option<Self> {
        Some(match &signature {
            b"XYZ " => Self::Xyz,
            b"Lab " => Self::Lab,
            b"Luv " => Self::Luv,
            b"YCbr" => Self::YCbCr,
            b"Yxy " => Self::Yxy,
            b"RGB " => Self::Rgb,
            b"GRAY" => Self::Grey,
            b"HSV " => Self::Hsv,
            b"HLS " => Self::Hls,
            b"CMYK" => Self::Cmyk,
            b"CMY " => Self::Cmy,
            [digit @ b'2'..=b'9', b'C', b'L', b'R'] => Self::Colours(digit - b'0'),
            [digit @ b'A'..=b'F', b'C', b'L', b'R'] => Self::Colours(digit - b'A' + 10),
            _ => return None,
        })
    }
}

/// The profile connection space (ICC.1:2010 7.2.7).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Pcs {
    /// PCSXYZ.
    Xyz,
    /// PCSLAB.
    Lab,
}

/// A rendering intent (ICC.1:2010 Table 23).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RenderingIntent {
    Perceptual,
    MediaRelativeColorimetric,
    Saturation,
    IccAbsoluteColorimetric,
}

/// The header fields that select how a profile is evaluated.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub struct Header {
    pub version: Version,
    pub class: DeviceClass,
    pub colour_space: ColourSpace,
    pub pcs: Pcs,
    /// The intent the profile's header names. An application normally chooses
    /// its own (ICC.1:2010 7.2.15).
    pub rendering_intent: RenderingIntent,
}

impl Header {
    /// Whether ICC.1:2001-04 is the profile's authority, not ICC.1:2010.
    pub(crate) const fn is_version_2(&self) -> bool {
        self.version.major == 2
    }

    /// Read and check the header of `profile`, the complete profile.
    pub(crate) fn read(profile: &[u8]) -> Result<Self> {
        let header = profile
            .first_chunk::<LENGTH>()
            .ok_or_else(|| truncated("the profile ends within its header"))?;
        let field = |at: usize| [header[at], header[at + 1], header[at + 2], header[at + 3]];

        // 7.2.9 gives these characters with a hexadecimal value that is not
        // theirs; Table 17 gives the same characters with the value that is.
        if field(36) != *b"acsp" {
            return Err(malformed("the profile file signature is absent"));
        }
        let version = version(field(8))?;
        let version_2 = version.major == 2;
        let size = u32::from_be_bytes(field(0));
        check_size(size, profile.len())?;
        // 7.1, NOTE 1. ICC.1:2001-04 has no such rule.
        if !version_2 && size % 4 != 0 {
            return Err(malformed("the profile size is not a multiple of four"));
        }

        let class = match &field(12) {
            b"scnr" => DeviceClass::Input,
            b"mntr" => DeviceClass::Display,
            b"prtr" => DeviceClass::Output,
            b"spac" => DeviceClass::ColourSpace,
            b"link" | b"abst" | b"nmcl" => {
                return Err(unsupported(
                    UnsupportedFeature::DeviceClass,
                    "DeviceLink, Abstract and NamedColor profiles do not describe image colour",
                ));
            }
            _ => return Err(malformed("the profile class is not one of Table 18")),
        };
        let colour_space = ColourSpace::read(field(16))
            .ok_or_else(|| malformed("the data colour space is not one of Table 19"))?;
        let pcs = match &field(20) {
            b"XYZ " => Pcs::Xyz,
            b"Lab " => Pcs::Lab,
            _ => return Err(malformed("the PCS is neither PCSXYZ nor PCSLAB")),
        };
        // ICC.1:2001-04 6.1.11 (PDF page 25) leaves the upper 16 bits to others.
        let intent_bits = if version_2 { 0xFFFF } else { u32::MAX };
        let rendering_intent = match u32_at(header, 64).map(|intent| intent & intent_bits) {
            Some(0) => RenderingIntent::Perceptual,
            Some(1) => RenderingIntent::MediaRelativeColorimetric,
            Some(2) => RenderingIntent::Saturation,
            Some(3) => RenderingIntent::IccAbsoluteColorimetric,
            _ => return Err(malformed("the rendering intent is not one of Table 23")),
        };
        // A ColorSpace profile may set the fields that are not relevant to it
        // to zero (7.2.1, NOTE 2, and 8.7; ICC.1:2001-04 6.1, PDF page 21, and
        // 6.3.4.2, PDF page 35), without a list of which they are.
        // The PCS white point is D50 whatever this field holds.
        let illuminant = xyz_number_at(header, 68).unwrap_or_default();
        let omitted = class == DeviceClass::ColourSpace && illuminant == [0.0; 3];
        if !omitted && !is_d50(illuminant) {
            return Err(malformed("the PCS illuminant is not D50"));
        }
        // ICC.1:2001-04 Table 9 (PDF page 21) reserves bytes 84 to 127 without
        // requiring that they are zero.
        if !version_2 && header[100..].iter().any(|byte| *byte != 0) {
            return Err(malformed("the header's reserved bytes are not zero"));
        }
        Ok(Self {
            version,
            class,
            colour_space,
            pcs,
            rendering_intent,
        })
    }
}

/// The version field, in binary-coded decimal (7.2.4, and ICC.1:2001-04 6.1.3,
/// PDF page 22). Only major versions 2 and 4 are read. Minor versions keep
/// profiles readable by earlier software, so any is accepted.
fn version([major, minor, reserved @ ..]: [u8; 4]) -> Result<Version> {
    if !matches!(major, 2 | 4) {
        return Err(unsupported(
            UnsupportedFeature::Version,
            "only profiles of major versions 2 and 4 are read",
        ));
    }
    let (minor, bug_fix) = (minor >> 4, minor & 15);
    if minor > 9 || bug_fix > 9 || reserved != [0; 2] {
        return Err(malformed("the profile version field is not valid"));
    }
    Ok(Version {
        major,
        minor,
        bug_fix,
    })
}

/// The size field is the profile's exact length (7.2.2, and ICC.1:2001-04
/// 6.1.1, PDF page 21).
fn check_size(declared: u32, length: usize) -> Result<()> {
    let declared = u64::from(declared);
    let length = length as u64;
    if declared > length {
        return Err(truncated("the profile is shorter than its size field"));
    }
    if declared < length {
        return Err(malformed("the profile is longer than its size field"));
    }
    Ok(())
}
