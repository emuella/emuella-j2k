use core::fmt;

/// A four-byte ICC signature, such as a tag, tag type or colour space.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct Signature(pub [u8; 4]);

impl fmt::Display for Signature {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "'{}'", self.0.escape_ascii())
    }
}

/// The part of a profile that this crate does not evaluate.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub enum UnsupportedFeature {
    /// The profile's major version (ICC.1:2010 7.2.4).
    Version,
    /// The profile's device class (ICC.1:2010 7.2.5).
    DeviceClass,
    /// A parametricCurveType function type (ICC.1:2010 10.16).
    CurveFunction,
    /// A lookup table that does not give the three components of a PCS
    /// colour, or gives them in no encoding that the text defines.
    LookupTable,
    /// The floating-point transforms of a DToB0Tag to DToB3Tag (ICC.1:2010
    /// 9.2.24 to 9.2.27), in a profile with no other transform for the
    /// rendering intent.
    FloatingPointTransform,
    /// The computational model asked of a profile whose class, data colour
    /// space or PCS does not permit it (ICC.1:2010 clause 8 and Annex F).
    Model,
    /// Black-point compensation of an ICC-absolute transform, or of a data
    /// colour space to which ISO 18619:2015 does not apply (its 4.1).
    BlackPointCompensation,
}

/// Why a profile, element or model was refused.
///
/// The text in `detail` is for people and is not a stable contract.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub enum Error {
    /// The data ends before a field that it declares or requires.
    Truncated { detail: &'static str },
    /// The data contradicts the edition of ICC.1 that states its version.
    Malformed { detail: &'static str },
    /// The data is outside what this crate evaluates.
    Unsupported {
        feature: UnsupportedFeature,
        detail: &'static str,
    },
    /// The model needs a tag that the profile does not hold.
    MissingTag { tag: Signature },
    /// Storage for curves could not be allocated.
    OutOfMemory,
}

pub(crate) type Result<T> = core::result::Result<T, Error>;

pub(crate) fn truncated(detail: &'static str) -> Error {
    Error::Truncated { detail }
}

pub(crate) fn malformed(detail: &'static str) -> Error {
    Error::Malformed { detail }
}

pub(crate) fn unsupported(feature: UnsupportedFeature, detail: &'static str) -> Error {
    Error::Unsupported { feature, detail }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Truncated { detail } => write!(f, "truncated ICC data: {detail}"),
            Self::Malformed { detail } => write!(f, "malformed ICC data: {detail}"),
            Self::Unsupported { detail, .. } => write!(f, "unsupported ICC data: {detail}"),
            Self::MissingTag { tag } => write!(f, "the ICC profile lacks its {tag} tag"),
            Self::OutOfMemory => f.write_str("storage for ICC data could not be allocated"),
        }
    }
}

impl core::error::Error for Error {}
