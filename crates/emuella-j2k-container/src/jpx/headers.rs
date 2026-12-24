//! The contents of the boxes that describe codestreams and compositing
//! layers.

use super::boxes_in_file::{Item, name};
use super::{
    JpxChannelDefinition, JpxChannelFormat, JpxChannelSource, JpxCodestreamHeader, JpxColorMethod,
    JpxColorSpecification, JpxImageHeader, JpxLayerHeader, JpxOpacity, JpxPalette, JpxPixelFormat,
    JpxRegisteredCodestream, JpxRegistration, JpxRequirement, JpxRequirements, JpxSampleFormat,
    JpxVendorRequirement, Result,
};
use crate::{
    ComponentSampleFormat, boxes, check_bits_per_component, parse_bits_per_component,
    parse_image_header, validate_palette,
};
use alloc::format;
use alloc::vec::Vec;

/// JPEG 2000 among the values of `C` (Table M.19, page 189).
pub(super) const JPEG_2000: u8 = 7;
/// The `BPC` of components that differ (M.11.5.1, page 189).
const DIFFERING: u8 = 255;
/// The most components that an ihdr box may describe.
const MAX_COMPONENTS: usize = 16_384;
impl JpxSampleFormat {
    fn of(format: ComponentSampleFormat) -> Self {
        Self {
            bits_per_sample: format.bits_per_sample,
            signed: format.signed,
        }
    }
}

/// Put `value` in `slot`, which another box of the same kind has not filled.
pub(super) fn once<T>(slot: &mut Option<T>, item: &Item<'_>, value: T) -> Result<()> {
    if slot.is_some() {
        return Err(item.error(format!(
            "a second {} box is in one header",
            name(item.kind())
        )));
    }
    *slot = Some(value);
    Ok(())
}

/// Take a box that describes a codestream into `header`, or return `false`.
pub(super) fn codestream_box<'a>(
    header: &mut JpxCodestreamHeader<'a>,
    item: &Item<'a>,
) -> Result<bool> {
    match item.kind() {
        boxes::IMAGE_HEADER => once(&mut header.image, item, image_header(item)?)?,
        boxes::BITS_PER_COMPONENT => {
            check_bits_per_component(&item.data, &item.record)?;
            // No ihdr box describes more, and it may still be to come.
            if item.len() > MAX_COMPONENTS {
                return Err(item.error("the bpcc box describes more than 16384 components"));
            }
            let formats = parse_bits_per_component(&item.data, &item.record)?;
            once(
                &mut header.component_formats,
                item,
                formats
                    .components
                    .into_iter()
                    .map(JpxSampleFormat::of)
                    .collect(),
            )?;
        }
        boxes::PALETTE => once(&mut header.palette, item, palette(item)?)?,
        boxes::COMPONENT_MAPPING => {
            once(
                &mut header.component_mapping,
                item,
                component_mapping(item)?,
            )?;
        }
        _ => return Ok(false),
    }
    Ok(true)
}

/// Take a box that describes a compositing layer, and that the JP2 Header box
/// can hold as well, into `header`, or return `false`. Colour Specification
/// and Resolution boxes, which need more than their own bytes, are not among
/// them.
pub(super) fn layer_box(header: &mut JpxLayerHeader<'_>, item: &Item<'_>) -> Result<bool> {
    match item.kind() {
        boxes::CHANNEL_DEFINITION => {
            once(&mut header.channel_definitions, item, definitions(item)?)?;
        }
        super::PIXEL_FORMAT => once(&mut header.pixel_formats, item, pixel_formats(item)?)?,
        _ => return Ok(false),
    }
    Ok(true)
}

/// Take an Opacity or Codestream Registration box, which only a Compositing
/// Layer Header box holds, into `header`, or return `false`.
pub(super) fn own_layer_box<'a>(header: &mut JpxLayerHeader<'a>, item: &Item<'a>) -> Result<bool> {
    match item.kind() {
        super::OPACITY => once(&mut header.opacity, item, opacity(item)?)?,
        super::REGISTRATION => once(&mut header.registration, item, registration(item)?)?,
        _ => return Ok(false),
    }
    Ok(true)
}

/// M.11.5.1 (pages 188 to 190).
fn image_header(item: &Item<'_>) -> Result<JpxImageHeader> {
    let fields = parse_image_header(&item.data, &item.record, false)?;
    let reserved =
        |field: &str| item.error(format!("the {field} field of an ihdr box is reserved"));
    if usize::from(fields.components) > MAX_COMPONENTS {
        return Err(item.error("the ihdr box has more than 16384 components"));
    }
    if fields.bits_per_component != DIFFERING && fields.bits_per_component & 0x7f > 37 {
        return Err(reserved("BPC"));
    }
    if fields.compression_type > 12 {
        return Err(reserved("C"));
    }
    if item.field::<14>(0)?[12..].iter().any(|flag| *flag > 1) {
        return Err(reserved("UnkC or IPR"));
    }
    Ok(JpxImageHeader {
        width: fields.width,
        height: fields.height,
        components: fields.components,
        sample_format: fields.sample_format().map(JpxSampleFormat::of),
        compression_type: fields.compression_type,
        unknown_color_space: fields.unknown_color_space,
        intellectual_property: fields.intellectual_property,
    })
}

/// Part 1, I.5.3.4.
fn palette<'a>(item: &Item<'a>) -> Result<JpxPalette<'a>> {
    let columns: Vec<_> = validate_palette(&item.data, &item.record)?
        .columns
        .into_iter()
        .map(JpxSampleFormat::of)
        .collect();
    Ok(JpxPalette {
        entries: item.u16(0)?,
        values: item.payload(3 + columns.len())?,
        columns,
    })
}

/// Part 1, I.5.3.5. Components and columns are checked with the header that
/// uses the mapping.
fn component_mapping(item: &Item<'_>) -> Result<Vec<JpxChannelSource>> {
    let (entries, rest) = item.contents()?.as_chunks::<4>();
    if entries.is_empty() || !rest.is_empty() || entries.len() > usize::from(u16::MAX) + 1 {
        return Err(item.error("the length of the cmap box does not fit its channels"));
    }
    entries
        .iter()
        .map(|&[high, low, kind, column]| {
            let component = u16::from_be_bytes([high, low]);
            match (kind, column) {
                (0, 0) => Ok(JpxChannelSource::Component(component)),
                (1, column) => Ok(JpxChannelSource::Palette { component, column }),
                _ => Err(item.error("a cmap entry has reserved values")),
            }
        })
        .collect()
}

/// Part 1, I.5.3.6, as M.11.7.5 (pages 202 and 203) extends it.
fn definitions(item: &Item<'_>) -> Result<Vec<JpxChannelDefinition>> {
    let count = usize::from(item.u16(0)?);
    let (entries, rest) = item.contents()?[2..].as_chunks::<6>();
    if count == 0 || entries.len() != count || !rest.is_empty() {
        return Err(item.error("the length of the cdef box does not fit its channels"));
    }
    entries
        .iter()
        .map(|entry| {
            let value = |at: usize| u16::from_be_bytes([entry[at], entry[at + 1]]);
            let definition = JpxChannelDefinition {
                channel: value(0),
                kind: value(2),
                association: value(4),
            };
            if !matches!(definition.kind, 0..=2 | u16::MAX) {
                return Err(item.error("a cdef entry has a reserved channel type"));
            }
            Ok(definition)
        })
        .collect()
}

/// M.11.7.6 (pages 203 and 204). Table M.34 gives the key to the types that
/// the text and Table M.33 say have none: the text is followed.
fn opacity<'a>(item: &Item<'a>) -> Result<JpxOpacity<'a>> {
    let [kind] = item.field(0)?;
    match (kind, item.len()) {
        (0, 1) => Ok(JpxOpacity::LastChannel),
        (1, 1) => Ok(JpxOpacity::PremultipliedLastChannel),
        (0 | 1, _) => Err(item.error("an opct box without a chroma key has more than its type")),
        (2, _) => {
            let [channels] = item.field(1)?;
            let values = item.payload(2)?;
            // A value has at least one byte, and at most five for 38 bits.
            let bytes = usize::from(channels)..=usize::from(channels) * 5;
            if channels == 0 || !bytes.contains(&values.len()) {
                return Err(item.error("the length of the opct box does not fit its channels"));
            }
            Ok(JpxOpacity::ChromaKey { channels, values })
        }
        _ => Err(item.error("the opct box has a reserved type")),
    }
}

/// M.11.7.7 (pages 204 to 206).
fn registration(item: &Item<'_>) -> Result<JpxRegistration> {
    let grid = (item.u16(0)?, item.u16(2)?);
    let (entries, rest) = item.contents()?[4..].as_chunks::<6>();
    if entries.is_empty() || !rest.is_empty() {
        return Err(item.error("the length of the creg box does not fit its codestreams"));
    }
    let codestreams = entries
        .iter()
        .map(|&[high, low, xr, yr, xo, yo]| {
            if u16::from(xo) >= grid.0 || u16::from(yo) >= grid.1 {
                return Err(item.error("a creg offset is not below the size of the grid"));
            }
            Ok(JpxRegisteredCodestream {
                codestream: u16::from_be_bytes([high, low]),
                resolution: (xr, yr),
                offset: (xo, yo),
            })
        })
        .collect::<Result<_>>()?;
    Ok(JpxRegistration { grid, codestreams })
}

/// M.11.7.8 (pages 206 and 207).
fn pixel_formats(item: &Item<'_>) -> Result<Vec<JpxPixelFormat>> {
    let count = usize::from(item.u16(0)?);
    let (entries, rest) = item.contents()?[2..].as_chunks::<4>();
    if count == 0 || entries.len() != count || !rest.is_empty() {
        return Err(item.error("the length of the pxfm box does not fit its channels"));
    }
    entries
        .iter()
        .map(|&[high, low, first, second]| {
            let field = u16::from_be_bytes([first, second]);
            let bits = field & 0x0fff;
            let format = match (field >> 12, bits) {
                (0, 0) => JpxChannelFormat::Integer,
                (1, 0) => JpxChannelFormat::Mantissa,
                (2, 0) => JpxChannelFormat::Exponent,
                (3, bits) => JpxChannelFormat::FixedPoint {
                    fraction_bits: bits,
                },
                (4, bits) => JpxChannelFormat::FloatingPoint {
                    mantissa_bits: bits,
                },
                _ => return Err(item.error("a pxfm entry has a reserved format")),
            };
            Ok(JpxPixelFormat {
                channel: u16::from_be_bytes([high, low]),
                format,
            })
        })
        .collect()
}

/// M.11.7.2 and M.11.7.3 (pages 193 to 199). `None` is a box of a method that
/// the standard does not list, which a reader ignores (page 194).
pub(super) fn color_specification<'a>(
    item: &Item<'a>,
    jpx_brand: bool,
) -> Result<Option<JpxColorSpecification<'a>>> {
    let [method, precedence, approximation] = item.field(0)?;
    let data = item.payload(3)?;
    let malformed = |what: &str| item.error(format!("the {what} of a colr box does not fit it"));
    let method = match method {
        1 => {
            let space = item.u32(3)?;
            let parameters = item.payload(7)?;
            // Table M.25 and Part 1 list the colourspaces, and only two of
            // them can have parameters (pages 196 and 197).
            let expected = match space {
                14 => Some(28),
                19 => Some(24),
                0 | 1 | 3 | 4 | 9 | 11..=26 => Some(0),
                _ => None,
            };
            if !parameters.is_empty() && expected.is_some_and(|len| parameters.len() != len) {
                return Err(malformed("length of the parameters"));
            }
            JpxColorMethod::Enumerated { space, parameters }
        }
        2 | 3 if data.is_empty() => return Err(malformed("absent profile")),
        2 => JpxColorMethod::RestrictedIcc(data),
        3 => JpxColorMethod::AnyIcc(data),
        4 => JpxColorMethod::Vendor {
            id: item.field(3)?,
            parameters: item.payload(19)?,
        },
        5 => {
            if data.len() != 7 {
                return Err(malformed("length of the code points"));
            }
            JpxColorMethod::Parameterized {
                primaries: item.u16(3)?,
                transfer: item.u16(5)?,
                matrix: item.u16(7)?,
                full_range: data[6] & 0x80 != 0,
            }
        }
        _ => return Ok(None),
    };
    // Table M.23 (page 195) is for files of this brand. JP2 has readers ignore
    // the field (Part 1, I.5.3.3).
    if jpx_brand && !(1..=4).contains(&approximation) {
        return Err(item.error("the APPROX field of a colr box is not legal"));
    }
    Ok(Some(JpxColorSpecification {
        method,
        precedence: i8::from_be_bytes([precedence]),
        approximation,
    }))
}

/// Refuse a set of colour specifications that has a method twice which it can
/// have once (M.11.7.1, page 192).
pub(super) fn repeated_method(specifications: &[JpxColorSpecification<'_>]) -> bool {
    let count = |matches: fn(&JpxColorMethod<'_>) -> bool| {
        specifications
            .iter()
            .filter(|one| matches(&one.method))
            .count()
    };
    count(|method| matches!(method, JpxColorMethod::Enumerated { .. })) > 1
        || count(|method| matches!(method, JpxColorMethod::RestrictedIcc(_))) > 1
}

/// M.11.1 (pages 182 to 185).
pub(super) fn requirements(item: &Item<'_>) -> Result<JpxRequirements> {
    let [length] = item.field(0)?;
    if !matches!(length, 1 | 2 | 4 | 8) {
        return Err(item.error("the ML field of the rreq box is not 1, 2, 4 or 8"));
    }
    let length = usize::from(length);
    let mask = |at: usize| -> Result<u64> {
        let bytes = item
            .contents()?
            .get(at..at + length)
            .ok_or_else(|| item.error("the rreq box is shorter than its fields"))?;
        Ok(bytes
            .iter()
            .fold(0, |mask, byte| mask << 8 | u64::from(*byte)))
    };
    let fully_understand = mask(1)?;
    let display = mask(1 + length)?;
    let mut at = 1 + 2 * length;
    let count = item.u16(at)?;
    at += 2;
    let mut standard = Vec::new();
    for _ in 0..count {
        standard.push(JpxRequirement {
            feature: item.u16(at)?,
            mask: mask(at + 2)?,
        });
        at += 2 + length;
    }
    let count = item.u16(at)?;
    at += 2;
    let mut vendor = Vec::new();
    for _ in 0..count {
        vendor.push(JpxVendorRequirement {
            id: item.field(at)?,
            mask: mask(at + 16)?,
        });
        at += 16 + length;
    }
    if at != item.len() {
        return Err(item.error("the rreq box is longer than its fields"));
    }
    Ok(JpxRequirements {
        fully_understand,
        display,
        standard,
        vendor,
    })
}
