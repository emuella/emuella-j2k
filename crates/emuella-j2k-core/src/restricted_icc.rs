//! Restricted ICC profiles of a JP2 colour specification (ISO/IEC
//! 15444-1:2024 I.5.3.3, METH 2) and their rendering as sRGB.
//!
//! Part 1 admits the Monochrome and Three-Component Matrix-Based Input and
//! Display profile classes, which connect to the XYZ profile connection
//! space (PCS) through one tone reproduction curve (TRC) per channel and,
//! for three components, a matrix of colourant tristimulus values
//! (ICC.1:2010 8.3.3, 8.3.4, 8.4.3, 8.4.4 and Annex F). The profile
//! structure, header fields and tag types read here are those of
//! ICC.1:2010 clauses 7, 9 and 10. The PCS is converted to sRGB as Part 1
//! states numerically in J.8.3: the combined matrix of Equation J-7, then
//! the sRGB non-linearity of Equation J-8. See docs/jp2-presentation.md for
//! the contract.

use crate::*;
use alloc::vec::Vec;
use emuella_j2k_icc::math::{clip_unit, encode_srgb, power};

/// Bytes of the profile header (ICC.1:2010 7.2).
const HEADER: usize = 128;
/// Bytes of one tag table entry (ICC.1:2010 7.3).
const TAG_ENTRY: usize = 12;

/// Equation J-7: linear sRGB from D50 PCS XYZ, by row.
const PCS_TO_SRGB: [[f64; 3]; 3] = [
    [3.1337, -1.6173, -0.4907],
    [-0.9785, 1.9162, 0.0334],
    [0.0720, -0.2290, 1.4056],
];

/// The processing elements of a restricted ICC profile.
#[derive(Debug)]
pub(crate) enum Profile {
    /// A Monochrome profile's grey TRC (kTRC), whose output is the PCS
    /// luminance Y (ICC.1:2010 F.2).
    Monochrome(Curve),
    /// The TRCs and matrix columns in device channel order (ICC.1:2010
    /// F.3). The tag names use r, g and b even for other data spaces.
    Matrix {
        curves: [Curve; 3],
        columns: [[f64; 3]; 3],
    },
}

/// A tone reproduction curve over the domain and range 0 to 1.
#[derive(Debug)]
pub(crate) enum Curve {
    /// A curveType with no entries (ICC.1:2010 10.5).
    Identity,
    /// A curveType with one entry, the exponent of a gamma function.
    Gamma(f64),
    /// A curveType with two or more uniformly spaced entries, linearly
    /// interpolated.
    Table(Vec<u16>),
    /// A parametricCurveType of function type 0 to 3 (ICC.1:2010 10.16),
    /// with its parameters g, a, b, c and d; absent parameters are zero.
    Parametric { function: u16, parameters: [f64; 5] },
}

fn refuse(detail: &'static str) -> J2kError {
    unsupported(UnsupportedFeature::ColorModel, detail)
}

pub(crate) fn read_u16(bytes: &[u8], at: usize) -> Option<u16> {
    let pair = bytes.get(at..at.checked_add(2)?)?;
    Some(u16::from_be_bytes([pair[0], pair[1]]))
}

pub(crate) fn read_u32(bytes: &[u8], at: usize) -> Option<u32> {
    let word = bytes.get(at..at.checked_add(4)?)?;
    Some(u32::from_be_bytes([word[0], word[1], word[2], word[3]]))
}

/// An s15Fixed16Number (ICC.1:2010 4.6).
fn read_s15_fixed16(bytes: &[u8], at: usize) -> Option<f64> {
    read_u32(bytes, at).map(|word| f64::from(word as i32) / 65536.0)
}

/// The reader and writer recognise the same data colour space signatures
/// (ICC.1:2010 Table 19 and ICC.1:2001-04 Table 13).
pub(crate) fn data_channel_count(space: &[u8]) -> Option<usize> {
    Some(match space {
        b"GRAY" => 1,
        b"XYZ " | b"Lab " | b"Luv " | b"YCbr" | b"Yxy " | b"RGB " | b"HSV " | b"HLS " | b"CMY " => {
            3
        }
        b"CMYK" => 4,
        [digit @ b'2'..=b'9', b'C', b'L', b'R'] => usize::from(digit - b'0'),
        [digit @ b'A'..=b'F', b'C', b'L', b'R'] => usize::from(digit - b'A') + 10,
        _ => return None,
    })
}

/// Parse and validate the profile that follows the METH, PREC and APPROX
/// fields of a METH 2 colour specification box. Every profile that Part 1
/// does not admit, or that this reader cannot interpret unambiguously, is a
/// typed colour-model refusal.
pub(crate) fn parse(profile: &[u8]) -> Result<Profile> {
    let truncated = || refuse("the restricted ICC profile is truncated");
    if profile.len() < HEADER + 4 {
        return Err(truncated());
    }
    let declared = read_u32(profile, 0).ok_or_else(truncated)?;
    if usize::try_from(declared).ok() != Some(profile.len()) {
        return Err(refuse(
            "the restricted ICC profile size disagrees with its colour specification box",
        ));
    }
    if &profile[36..40] != b"acsp" {
        return Err(refuse(
            "the restricted ICC profile lacks the profile file signature",
        ));
    }
    if !matches!(profile[8], 2 | 4) {
        return Err(refuse(
            "restricted ICC rendering reads ICC profile major versions 2 and 4 only; request component mode",
        ));
    }
    if !matches!(&profile[12..16], b"scnr" | b"mntr") {
        return Err(refuse(
            "a restricted ICC profile must be of an input or display device class (ISO/IEC 15444-1 I.5.3.3); request component mode",
        ));
    }
    if &profile[20..24] != b"XYZ " {
        return Err(refuse(
            "a restricted ICC profile must connect to the XYZ profile connection space (ISO/IEC 15444-1 I.5.3.3); request component mode",
        ));
    }
    let space = &profile[16..20];
    if !matches!(data_channel_count(space), Some(1 | 3)) {
        return Err(refuse(
            "a restricted ICC profile must describe grey or three-channel data; request component mode",
        ));
    }
    let tags = Tags::read(profile)?;
    if space == b"GRAY" {
        return Ok(Profile::Monochrome(curve(tags.find(b"kTRC")?)?));
    }
    // Keep the existing RGB and grey reader's leniency. For other spaces
    // admit only the matrix model of the profile's version, and leave
    // overriding transforms to the optional general ICC renderer.
    let non_rgb_matrix = space != b"RGB ";
    if non_rgb_matrix {
        if profile[8] == 2 && &profile[12..16] == b"mntr" {
            return Err(refuse(
                "a version 2 ICC display matrix requires RGB data (ICC.1:2001-04 6.3.2.2)",
            ));
        }
        if tags.has_overriding_transform() {
            return Err(refuse(
                "an ICC transform tag overrides the matrix; request any_icc_profile or component mode",
            ));
        }
    }
    let trc = |name| {
        let data = tags.find(name)?;
        if non_rgb_matrix && profile[8] == 2 && data.starts_with(b"para") {
            return Err(refuse("a version 2 ICC matrix requires curveType curves"));
        }
        curve(data)
    };
    Ok(Profile::Matrix {
        curves: [trc(b"rTRC")?, trc(b"gTRC")?, trc(b"bTRC")?],
        columns: [
            tristimulus(tags.find(b"rXYZ")?)?,
            tristimulus(tags.find(b"gXYZ")?)?,
            tristimulus(tags.find(b"bXYZ")?)?,
        ],
    })
}

/// A validated tag table (ICC.1:2010 7.3).
pub(crate) struct Tags<'a> {
    profile: &'a [u8],
    count: usize,
}

impl<'a> Tags<'a> {
    /// Check that every entry lies within the profile, after the tag table
    /// and on a four-byte boundary.
    pub(crate) fn read(profile: &'a [u8]) -> Result<Self> {
        let malformed = || refuse("the restricted ICC profile tag table is malformed or truncated");
        let count = usize::try_from(read_u32(profile, HEADER).ok_or_else(malformed)?)
            .map_err(|_| malformed())?;
        let table_end = count
            .checked_mul(TAG_ENTRY)
            .and_then(|bytes| bytes.checked_add(HEADER + 4))
            .filter(|end| *end <= profile.len())
            .ok_or_else(malformed)?;
        let tags = Self { profile, count };
        for index in 0..count {
            let (_, offset, size) = tags.entry(index).ok_or_else(malformed)?;
            let in_bounds = offset
                .checked_add(size)
                .is_some_and(|end| end <= profile.len());
            if offset < table_end || offset % 4 != 0 || !in_bounds {
                return Err(malformed());
            }
        }
        Ok(tags)
    }

    fn entry(&self, index: usize) -> Option<([u8; 4], usize, usize)> {
        let at = HEADER + 4 + index * TAG_ENTRY;
        let signature = self.profile.get(at..at + 4)?.try_into().ok()?;
        let offset = usize::try_from(read_u32(self.profile, at + 4)?).ok()?;
        let size = usize::try_from(read_u32(self.profile, at + 8)?).ok()?;
        Some((signature, offset, size))
    }

    /// Whether any tag has `signature`.
    pub(crate) fn contains(&self, signature: &[u8; 4]) -> bool {
        (0..self.count).any(|index| {
            self.entry(index)
                .is_some_and(|(tag, _, _)| &tag == signature)
        })
    }

    /// A transform to the PCS can take precedence over the matrix
    /// (ICC.1:2010 8.10.2). Version 2 has no D2B tags.
    pub(crate) fn has_overriding_transform(&self) -> bool {
        [b"A2B0", b"A2B1", b"A2B2"]
            .iter()
            .any(|tag| self.contains(tag))
            || (self.profile[8] == 4
                && [b"D2B0", b"D2B1", b"D2B2", b"D2B3"]
                    .iter()
                    .any(|tag| self.contains(tag)))
    }

    /// The data of the one tag with `signature`. A missing tag means the
    /// profile is not of the class its header names; a repeated one is
    /// ambiguous.
    pub(crate) fn find(&self, signature: &[u8; 4]) -> Result<&'a [u8]> {
        let mut found = None;
        for index in 0..self.count {
            let Some((tag, offset, size)) = self.entry(index) else {
                return Err(sample_size_overflow());
            };
            if &tag == signature {
                if found.is_some() {
                    return Err(refuse(
                        "the restricted ICC profile repeats a tag that rendering reads",
                    ));
                }
                found = Some(&self.profile[offset..offset + size]);
            }
        }
        found.ok_or_else(|| {
            refuse(
                "the restricted ICC profile lacks a tone reproduction curve or colourant tag of its class; request component mode",
            )
        })
    }
}

/// A TRC tag of curveType or parametricCurveType (ICC.1:2010 10.5, 10.16).
fn curve(data: &[u8]) -> Result<Curve> {
    let truncated = || refuse("an ICC tone reproduction curve tag is truncated");
    if data.len() < 12 {
        return Err(truncated());
    }
    match &data[..4] {
        b"curv" => {
            let entries = usize::try_from(read_u32(data, 8).ok_or_else(truncated)?)
                .map_err(|_| truncated())?;
            let end = entries
                .checked_mul(2)
                .and_then(|bytes| bytes.checked_add(12))
                .filter(|end| *end <= data.len())
                .ok_or_else(truncated)?;
            let values = data[12..end]
                .as_chunks::<2>()
                .0
                .iter()
                .map(|pair| u16::from_be_bytes(*pair))
                .collect::<Vec<_>>();
            Ok(match values.as_slice() {
                [] => Curve::Identity,
                // A u8Fixed8Number exponent (ICC.1:2010 4.14).
                [gamma] => Curve::Gamma(f64::from(*gamma) / 256.0),
                _ => Curve::Table(values),
            })
        }
        b"para" => {
            let function = read_u16(data, 8).ok_or_else(truncated)?;
            let count = match function {
                0 => 1,
                1 => 3,
                2 => 4,
                3 => 5,
                _ => {
                    return Err(refuse(
                        "restricted ICC rendering evaluates parametric curve function types 0 to 3 only; request component mode",
                    ));
                }
            };
            if data.len() < 12 + 4 * count {
                return Err(truncated());
            }
            let mut parameters = [0.0; 5];
            for (index, parameter) in parameters.iter_mut().take(count).enumerate() {
                *parameter = read_s15_fixed16(data, 12 + 4 * index).ok_or_else(truncated)?;
            }
            let [g, a, b, _, d] = parameters;
            // The power function needs a positive exponent and, beyond the
            // threshold of function types 1 to 3, a non-negative base.
            let defined =
                g > 0.0 && (function == 0 || a > 0.0) && (function != 3 || a * d + b >= 0.0);
            if !defined {
                return Err(refuse(
                    "an ICC parametric curve's parameters leave it undefined over part of its domain",
                ));
            }
            Ok(Curve::Parametric {
                function,
                parameters,
            })
        }
        _ => Err(refuse(
            "an ICC tone reproduction curve tag must be of curveType or parametricCurveType",
        )),
    }
}

/// A matrix column tag of XYZType holding one XYZNumber, whose tristimulus
/// values are non-negative (ICC.1:2010 10.29).
fn tristimulus(data: &[u8]) -> Result<[f64; 3]> {
    if data.len() != 20 || &data[..4] != b"XYZ " {
        return Err(refuse(
            "an ICC colourant tag must be of XYZType with one tristimulus value",
        ));
    }
    let mut value = [0.0; 3];
    for (index, component) in value.iter_mut().enumerate() {
        *component = read_s15_fixed16(data, 8 + 4 * index).ok_or_else(sample_size_overflow)?;
    }
    if value.iter().any(|component| *component < 0.0) {
        return Err(refuse(
            "an ICC colourant tag has a negative tristimulus value",
        ));
    }
    Ok(value)
}

impl Curve {
    /// The curve's output for `x` in 0 to 1, clipped to 0 to 1.
    fn apply(&self, x: f64) -> f64 {
        let y = match self {
            Self::Identity => x,
            Self::Gamma(gamma) => power(x, *gamma),
            Self::Table(values) => {
                let last = values.len() - 1;
                let position = x * last as f64;
                // Non-negative, so truncation floors it.
                let index = (position as usize).min(last);
                if index == last {
                    f64::from(values[last]) / 65535.0
                } else {
                    let fraction = position - index as f64;
                    let low = f64::from(values[index]);
                    let high = f64::from(values[index + 1]);
                    (low + fraction * (high - low)) / 65535.0
                }
            }
            Self::Parametric {
                function,
                parameters: [g, a, b, c, d],
            } => match function {
                0 => power(x, *g),
                // Function types 1 and 2 apply the power function where
                // aX + b is non-negative, which with a positive a is where
                // X >= -b/a.
                1 | 2 => {
                    let base = a * x + b;
                    let offset = if *function == 2 { *c } else { 0.0 };
                    if base >= 0.0 {
                        power(base, *g) + offset
                    } else {
                        offset
                    }
                }
                _ => {
                    if x >= *d {
                        power(a * x + b, *g)
                    } else {
                        c * x
                    }
                }
            },
        };
        clip_unit(y)
    }
}

impl Profile {
    /// The number of colour channels the profile describes.
    pub(crate) fn colours(&self) -> usize {
        match self {
            Self::Monochrome(_) => 1,
            Self::Matrix { .. } => 3,
        }
    }

    /// The encoded sRGB colour, 0 to 1, of one device value for each colour, as
    /// [`Profile::render`] gives it. A Monochrome profile gives its grey three
    /// times. `None` when there are not as many values as colours.
    pub(crate) fn evaluate(&self, device: &[f64]) -> Option<[f64; 3]> {
        match (self, device) {
            (Self::Monochrome(curve), &[value]) => {
                Some([encode_srgb(curve.apply(clip_unit(value))); 3])
            }
            (Self::Matrix { curves, columns }, &[_, _, _]) => {
                let mut xyz = [0.0; 3];
                for ((curve, column), value) in curves.iter().zip(columns).zip(device) {
                    let linear = curve.apply(clip_unit(*value));
                    for (total, column) in xyz.iter_mut().zip(column) {
                        *total += column * linear;
                    }
                }
                Some(
                    PCS_TO_SRGB.map(|row| {
                        encode_srgb(row[0] * xyz[0] + row[1] * xyz[1] + row[2] * xyz[2])
                    }),
                )
            }
            _ => None,
        }
    }

    /// Render unsigned colour channel planes in place as `format` planes.
    ///
    /// Each channel value is divided by its maximum, `2^B - 1`, and passed
    /// through its TRC. A Monochrome profile gives the PCS luminance Y of a
    /// neutral (ICC.1:2010 F.2), which Equation J-7 takes to equal R, G and
    /// B within 0.0006; every plane given is rendered as greyscale encoded
    /// by Equation J-8, the greyscale non-linearity of Table I.10. Several
    /// planes are the one grey repeated for opacity. A Three-Component
    /// Matrix-Based profile gives PCS XYZ as its matrix columns weighted by
    /// the linear channels (F.3), converted by Equations J-7 and J-8. Each
    /// linear sRGB value is clipped to 0 to 1 before encoding, and each
    /// encoded value is scaled to the output precision, rounded to the
    /// nearest integer, halves upwards.
    pub(crate) fn render(
        &self,
        planes: &mut [Vec<u8>],
        stored: &[SampleFormat],
        format: SampleFormat,
    ) -> Result<()> {
        let mismatch = || J2kError::InternalInvariant {
            message: "restricted ICC channel planes disagree with the profile".into(),
        };
        if planes.len() != stored.len()
            || (matches!(self, Self::Matrix { .. }) && planes.len() != 3)
            || planes.is_empty()
        {
            return Err(mismatch());
        }
        let bytes = stored
            .iter()
            .map(|format| format.bytes_per_sample())
            .collect::<Vec<_>>();
        let pixels = planes[0].len() / bytes[0];
        if planes
            .iter()
            .zip(&bytes)
            .any(|(plane, bytes)| plane.len() != pixels * bytes)
        {
            return Err(mismatch());
        }
        let output_bytes = format.bytes_per_sample();
        let mut rendered = Vec::new();
        for _ in 0..planes.len() {
            let mut plane = Vec::new();
            plane
                .try_reserve_exact(
                    pixels
                        .checked_mul(output_bytes)
                        .ok_or_else(sample_size_overflow)?,
                )
                .map_err(|_| allocation_failed())?;
            rendered.push(plane);
        }
        let quantise = |plane: &mut Vec<u8>, linear: f64| {
            push_quantised(plane, encode_srgb(linear), format);
        };
        match self {
            Self::Monochrome(curve) => {
                for ((source, target), (stored, bytes)) in planes
                    .iter()
                    .zip(&mut rendered)
                    .zip(stored.iter().zip(&bytes))
                {
                    let linear = Linear::new(curve, stored.bits_per_sample)?;
                    for sample in source.chunks_exact(*bytes) {
                        quantise(target, linear.apply(native_unsigned(sample)));
                    }
                }
            }
            Self::Matrix { curves, columns } => {
                let linear = [
                    Linear::new(&curves[0], stored[0].bits_per_sample)?,
                    Linear::new(&curves[1], stored[1].bits_per_sample)?,
                    Linear::new(&curves[2], stored[2].bits_per_sample)?,
                ];
                for pixel in 0..pixels {
                    let mut xyz = [0.0; 3];
                    for channel in 0..3 {
                        let sample =
                            &planes[channel][pixel * bytes[channel]..(pixel + 1) * bytes[channel]];
                        let value = linear[channel].apply(native_unsigned(sample));
                        for (total, column) in xyz.iter_mut().zip(columns[channel]) {
                            *total += column * value;
                        }
                    }
                    for (target, row) in rendered.iter_mut().zip(PCS_TO_SRGB) {
                        quantise(target, row[0] * xyz[0] + row[1] * xyz[1] + row[2] * xyz[2]);
                    }
                }
            }
        }
        for (plane, converted) in planes.iter_mut().zip(rendered) {
            *plane = converted;
        }
        Ok(())
    }
}

/// A channel's TRC over its stored values, tabulated for precisions up to
/// 16 bits.
struct Linear<'a> {
    curve: &'a Curve,
    maximum: f64,
    table: Option<Vec<f64>>,
}

impl<'a> Linear<'a> {
    fn new(curve: &'a Curve, bits: u8) -> Result<Self> {
        let mut linear = Self {
            curve,
            maximum: maximum(bits),
            table: None,
        };
        if bits <= 16 {
            let entries = 1_usize << bits;
            let mut table = Vec::new();
            table
                .try_reserve_exact(entries)
                .map_err(|_| allocation_failed())?;
            table.extend((0..entries).map(|value| linear.evaluate(value as u64)));
            linear.table = Some(table);
        }
        Ok(linear)
    }

    fn evaluate(&self, value: u64) -> f64 {
        self.curve.apply(clip_unit(value as f64 / self.maximum))
    }

    fn apply(&self, value: u64) -> f64 {
        match &self.table {
            Some(table) => table
                .get(usize::try_from(value).unwrap_or(usize::MAX))
                .copied()
                .unwrap_or_else(|| self.evaluate(value)),
            None => self.evaluate(value),
        }
    }
}

/// Append `encoded`, 0 to 1, as an unsigned little-endian sample of `format`,
/// rounded to the nearest integer, halves upwards.
pub(crate) fn push_quantised(plane: &mut Vec<u8>, encoded: f64, format: SampleFormat) {
    push_rounded(plane, encoded * maximum(format.bits_per_sample), format);
}

/// Append `value`, in steps of `format`, as an unsigned little-endian sample,
/// rounded to the nearest integer, halves upwards, and clipped to its range.
pub(crate) fn push_rounded(plane: &mut Vec<u8>, value: f64, format: SampleFormat) {
    // The cast floors what is positive, and gives 0 for what is not.
    let value = ((value + 0.5) as u64).min(maximum(format.bits_per_sample) as u64);
    plane.extend_from_slice(&value.to_le_bytes()[..format.bytes_per_sample()]);
}

/// The largest unsigned value of `bits` precision.
pub(crate) fn maximum(bits: u8) -> f64 {
    ((1_u64 << bits) - 1) as f64
}

/// An unsigned native sample stored little-endian.
pub(crate) fn native_unsigned(sample: &[u8]) -> u64 {
    sample
        .iter()
        .rev()
        .fold(0_u64, |value, byte| (value << 8) | u64::from(*byte))
}

#[cfg(test)]
mod tests {
    use super::{Curve, Profile, encode_srgb, parse};
    use crate::{J2kError, SampleFormat, UnsupportedFeature};
    use alloc::vec;
    use alloc::vec::Vec;

    fn fixed(value: f64) -> [u8; 4] {
        ((value * 65536.0) as i32).to_be_bytes()
    }

    fn tag_type(signature: &[u8; 4], body: &[u8]) -> Vec<u8> {
        let mut data = signature.to_vec();
        data.extend([0; 4]);
        data.extend(body);
        data
    }

    fn curv(entries: &[u16]) -> Vec<u8> {
        let mut body = (entries.len() as u32).to_be_bytes().to_vec();
        for entry in entries {
            body.extend(entry.to_be_bytes());
        }
        tag_type(b"curv", &body)
    }

    fn para(function: u16, parameters: &[f64]) -> Vec<u8> {
        let mut body = function.to_be_bytes().to_vec();
        body.extend([0, 0]);
        for parameter in parameters {
            body.extend(fixed(*parameter));
        }
        tag_type(b"para", &body)
    }

    fn xyz(value: [f64; 3]) -> Vec<u8> {
        tag_type(
            b"XYZ ",
            &value.iter().flat_map(|v| fixed(*v)).collect::<Vec<_>>(),
        )
    }

    /// A synthetic profile with `header` fields and `tags` in order.
    fn profile(class: &[u8; 4], space: &[u8; 4], tags: &[(&[u8; 4], Vec<u8>)]) -> Vec<u8> {
        let table = 132 + 12 * tags.len();
        let mut data = Vec::new();
        let mut entries = Vec::new();
        for (signature, body) in tags {
            let offset = table + data.len();
            entries.extend(**signature);
            entries.extend((offset as u32).to_be_bytes());
            entries.extend((body.len() as u32).to_be_bytes());
            data.extend(body);
            while data.len() % 4 != 0 {
                data.push(0);
            }
        }
        let mut bytes = vec![0; 128];
        bytes[8] = 2;
        bytes[12..16].copy_from_slice(class);
        bytes[16..20].copy_from_slice(space);
        bytes[20..24].copy_from_slice(b"XYZ ");
        bytes[36..40].copy_from_slice(b"acsp");
        bytes.extend((tags.len() as u32).to_be_bytes());
        bytes.extend(entries);
        bytes.extend(data);
        let size = bytes.len() as u32;
        bytes[..4].copy_from_slice(&size.to_be_bytes());
        bytes
    }

    fn matrix_tags(trc: Vec<u8>) -> Vec<(&'static [u8; 4], Vec<u8>)> {
        vec![
            (b"rXYZ", xyz([0.4361, 0.2225, 0.0139])),
            (b"gXYZ", xyz([0.3851, 0.7169, 0.0971])),
            (b"bXYZ", xyz([0.1431, 0.0606, 0.7141])),
            (b"rTRC", trc.clone()),
            (b"gTRC", trc.clone()),
            (b"bTRC", trc),
        ]
    }

    fn refusal(bytes: &[u8]) -> alloc::string::String {
        match parse(bytes) {
            Err(J2kError::Unsupported {
                feature: UnsupportedFeature::ColorModel,
                detail,
            }) => detail,
            other => panic!("expected a colour-model refusal, got {other:?}"),
        }
    }

    #[test]
    fn curves_follow_their_types() {
        let gamma = Curve::Gamma(2.0);
        assert!((gamma.apply(0.5) - 0.25).abs() < 1e-15);
        let table = Curve::Table(vec![0, 65535, 0]);
        assert_eq!(table.apply(0.25), 0.5);
        assert_eq!(table.apply(1.0), 0.0);
        let parametric = |function, parameters| Curve::Parametric {
            function,
            parameters,
        };
        assert!((parametric(0, [2.0, 0.0, 0.0, 0.0, 0.0]).apply(0.5) - 0.25).abs() < 1e-15);
        // Below -b/a, type 1 is zero and type 2 is c.
        let below = [1.0, 2.0, -0.5, 0.125, 0.0];
        assert_eq!(parametric(1, below).apply(0.1), 0.0);
        assert_eq!(parametric(2, below).apply(0.1), 0.125);
        assert!((parametric(2, below).apply(0.5) - 0.625).abs() < 1e-15);
        // Type 3 is linear below d.
        let piecewise = [1.0, 0.5, 0.25, 2.0, 0.25];
        assert_eq!(parametric(3, piecewise).apply(0.125), 0.25);
        assert!((parametric(3, piecewise).apply(0.5) - 0.5).abs() < 1e-15);
        // Outputs clip to 0 to 1.
        assert_eq!(parametric(2, [1.0, 1.0, 0.0, 0.5, 0.0]).apply(0.75), 1.0);
    }

    #[test]
    fn admitted_profiles_parse() {
        let rgb = parse(&profile(b"scnr", b"RGB ", &matrix_tags(curv(&[461])))).unwrap();
        let Profile::Matrix { curves, columns } = rgb else {
            panic!("expected a matrix profile");
        };
        assert!(matches!(curves[0], Curve::Gamma(gamma) if gamma == 461.0 / 256.0));
        assert!((columns[1][1] - 0.7169).abs() < 1e-4);
        let display = profile(
            b"mntr",
            b"RGB ",
            &matrix_tags(para(3, &[2.4, 0.9, 0.1, 0.07, 0.04])),
        );
        assert!(matches!(
            parse(&display).unwrap(),
            Profile::Matrix {
                curves: [Curve::Parametric { function: 3, .. }, ..],
                ..
            }
        ));
        for class in [b"scnr", b"mntr"] {
            let grey = profile(class, b"GRAY", &[(b"kTRC", curv(&[0, 30000, 65535]))]);
            assert!(matches!(
                parse(&grey).unwrap(),
                Profile::Monochrome(Curve::Table(_))
            ));
        }
        let identity = profile(b"scnr", b"GRAY", &[(b"kTRC", curv(&[]))]);
        assert!(matches!(
            parse(&identity).unwrap(),
            Profile::Monochrome(Curve::Identity)
        ));
    }

    #[test]
    fn non_rgb_matrices_respect_the_profile_version_and_class() {
        let tags = matrix_tags(curv(&[]));
        for space in [
            b"XYZ ", b"Lab ", b"Luv ", b"YCbr", b"Yxy ", b"HSV ", b"HLS ", b"CMY ", b"3CLR",
        ] {
            for class in [b"scnr", b"mntr"] {
                let mut bytes = profile(class, space, &tags);
                if class == b"mntr" {
                    assert!(refusal(&bytes).contains("requires RGB"));
                } else {
                    assert!(matches!(parse(&bytes), Ok(Profile::Matrix { .. })));
                }
                bytes[8] = 4;
                assert!(matches!(parse(&bytes), Ok(Profile::Matrix { .. })));
            }
        }
        let mut bytes = profile(b"scnr", b"3CLR", &matrix_tags(para(0, &[2.2])));
        assert!(refusal(&bytes).contains("curveType"));
        bytes[8] = 4;
        assert!(parse(&bytes).is_ok());

        let mut tags = matrix_tags(curv(&[]));
        tags.push((b"D2B1", vec![0; 8]));
        let mut bytes = profile(b"scnr", b"3CLR", &tags);
        assert!(parse(&bytes).is_ok());
        bytes[8] = 4;
        assert!(refusal(&bytes).contains("overrides"));
    }

    #[test]
    fn profiles_outside_part_1_are_refused() {
        let gamma = || curv(&[461]);
        let valid = profile(b"scnr", b"RGB ", &matrix_tags(gamma()));
        // Output, device link, colour space, abstract and named colour
        // classes are outside I.5.3.3.
        for class in [b"prtr", b"link", b"spac", b"abst", b"nmcl"] {
            assert!(refusal(&profile(class, b"RGB ", &matrix_tags(gamma()))).contains("class"));
        }
        let mut lab = valid.clone();
        lab[20..24].copy_from_slice(b"Lab ");
        assert!(refusal(&lab).contains("XYZ"));
        let cmyk = profile(b"scnr", b"CMYK", &matrix_tags(gamma()));
        assert!(refusal(&cmyk).contains("grey or three-channel"));
        // A LUT-based profile without the matrix and TRC tags.
        let lut = profile(b"scnr", b"RGB ", &[(b"A2B0", vec![0; 32])]);
        assert!(refusal(&lut).contains("lacks"));
        let grey_without_curve = profile(b"scnr", b"GRAY", &[(b"rTRC", gamma())]);
        assert!(refusal(&grey_without_curve).contains("lacks"));
        for version in [0, 1, 3, 5] {
            let mut other = valid.clone();
            other[8] = version;
            assert!(refusal(&other).contains("versions"));
        }
        let mut version_four = valid.clone();
        version_four[8] = 4;
        assert!(parse(&version_four).is_ok());
        for function in [4, 5] {
            let curve = para(function, &[2.2, 1.0, 0.0, 1.0, 0.0, 0.0, 0.0]);
            assert!(
                refusal(&profile(b"scnr", b"GRAY", &[(b"kTRC", curve)])).contains("types 0 to 3")
            );
        }
        for parameters in [
            [0.0, 1.0, 0.0, 0.0, 0.0],
            [2.2, 0.0, 0.0, 0.0, 0.0],
            [2.2, -1.0, 1.0, 0.0, 0.0],
        ] {
            let curve = para(1, &parameters[..3]);
            assert!(refusal(&profile(b"scnr", b"GRAY", &[(b"kTRC", curve)])).contains("undefined"));
        }
        let negative_base = para(3, &[2.2, 1.0, -0.5, 1.0, 0.25]);
        assert!(
            refusal(&profile(b"scnr", b"GRAY", &[(b"kTRC", negative_base)])).contains("undefined")
        );
        let mut negative = matrix_tags(gamma());
        negative[0].1 = xyz([0.4, -0.1, 0.0]);
        assert!(refusal(&profile(b"scnr", b"RGB ", &negative)).contains("negative"));
        let mut wrong_type = matrix_tags(gamma());
        wrong_type[3].1 = xyz([0.4, 0.1, 0.0]);
        assert!(refusal(&profile(b"scnr", b"RGB ", &wrong_type)).contains("curveType"));
        let mut lut_curve = matrix_tags(gamma());
        lut_curve[0].1 = tag_type(b"sf32", &[0; 12]);
        assert!(refusal(&profile(b"scnr", b"RGB ", &lut_curve)).contains("XYZType"));
        let mut repeated = matrix_tags(gamma());
        repeated.push((b"rTRC", gamma()));
        assert!(refusal(&profile(b"scnr", b"RGB ", &repeated)).contains("repeats"));
    }

    #[test]
    fn malformed_and_truncated_profiles_are_refused() {
        let valid = profile(b"scnr", b"RGB ", &matrix_tags(curv(&[461])));
        assert!(refusal(&[]).contains("truncated"));
        assert!(refusal(&valid[..131]).contains("truncated"));
        // A profile cut short, or with trailing bytes, disagrees with its
        // size field.
        assert!(refusal(&valid[..valid.len() - 4]).contains("size"));
        let mut longer = valid.clone();
        longer.extend([0; 4]);
        assert!(refusal(&longer).contains("size"));
        let mut unsigned = valid.clone();
        unsigned[36] = b'b';
        assert!(refusal(&unsigned).contains("signature"));
        let mut many = valid.clone();
        many[128..132].copy_from_slice(&u32::MAX.to_be_bytes());
        assert!(refusal(&many).contains("tag table"));
        // Tag data beyond the profile, overlapping the tag table, or off a
        // four-byte boundary.
        for (offset, size) in [(valid.len() as u32 - 4, 20_u32), (128, 20), (134, 20)] {
            let mut moved = valid.clone();
            moved[136..140].copy_from_slice(&offset.to_be_bytes());
            moved[140..144].copy_from_slice(&size.to_be_bytes());
            assert!(refusal(&moved).contains("tag table"));
        }
        // A curve whose entry count exceeds its tag.
        let mut short_curve = matrix_tags(curv(&[461]));
        short_curve[3].1 = tag_type(b"curv", &3_u32.to_be_bytes());
        assert!(refusal(&profile(b"scnr", b"RGB ", &short_curve)).contains("truncated"));
        let mut short_para = matrix_tags(curv(&[461]));
        short_para[3].1 = para(3, &[2.4, 1.0]);
        assert!(refusal(&profile(b"scnr", b"RGB ", &short_para)).contains("truncated"));
        let mut long_xyz = matrix_tags(curv(&[461]));
        long_xyz[0].1.extend([0; 12]);
        assert!(refusal(&profile(b"scnr", b"RGB ", &long_xyz)).contains("XYZType"));
    }

    #[test]
    fn rendering_converts_through_the_pcs() {
        // A matrix profile with an identity TRC whose columns are the D50
        // PCS white split evenly: every grey stays neutral.
        let third = [0.9642 / 3.0, 1.0 / 3.0, 0.8249 / 3.0];
        let neutral = Profile::Matrix {
            curves: [Curve::Identity, Curve::Identity, Curve::Identity],
            columns: [third; 3],
        };
        let mut planes = vec![vec![0, 128, 255]; 3];
        neutral
            .render(&mut planes, &[SampleFormat::U8; 3], SampleFormat::U8)
            .unwrap();
        // 128/255 linear encodes to 0.7372..., which is 188 at 8 bits.
        for plane in &planes {
            assert_eq!(plane, &[0, 188, 255]);
        }
        // A monochrome gamma curve, rendered at 16 bits from 12-bit input.
        let grey = Profile::Monochrome(Curve::Gamma(2.0));
        let format =
            SampleFormat::with_byte_order(16, false, Some(crate::SampleEndian::Little)).unwrap();
        let stored =
            SampleFormat::with_byte_order(12, false, Some(crate::SampleEndian::Little)).unwrap();
        let mut planes = vec![2048_u16.to_le_bytes().to_vec()];
        grey.render(&mut planes, &[stored], format).unwrap();
        let x = 2048.0 / 4095.0;
        let expected = (encode_srgb(x * x) * 65535.0 + 0.5) as u16;
        assert_eq!(planes[0], expected.to_le_bytes());
        // A mismatched plane count is an internal invariant failure.
        let mut one = vec![vec![0]];
        assert!(
            neutral
                .render(&mut one, &[SampleFormat::U8], SampleFormat::U8)
                .is_err()
        );
    }
}
