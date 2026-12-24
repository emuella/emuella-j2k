//! The boxes of a JPX file that is described with the types that the reader
//! gives. What the file must be, beyond the form of its boxes, is for the
//! caller to establish: `emuella-j2k-core` does, with [`super::read_jpx`].

mod codestreams;
mod metadata;
mod signatures;

use super::{
    BASELINES, BRAND_JPX, CODESTREAM_HEADER, COLOR_GROUP, COMPOSITION, COMPOSITION_OPTIONS,
    INSTRUCTION_SET, JpxChannelDefinition, JpxChannelFormat, JpxChannelSource, JpxCodestreamHeader,
    JpxColorMethod, JpxColorSpecification, JpxComposition, JpxImageHeader, JpxInstructionSet,
    JpxLayerExtension, JpxLayerHeader, JpxMetadataBox, JpxMetadataPlace, JpxOpacity, JpxPalette,
    JpxPixelFormat, JpxRegistration, JpxRequirements, JpxSampleFormat, LAYER_EXTENSIONS,
    LAYER_EXTENSIONS_INFO, LAYER_HEADER, OPACITY, PIXEL_FORMAT, REGISTRATION, REQUIREMENTS,
};
use crate::{FourCc, ResolutionBox, boxes};
use alloc::vec::Vec;
pub use codestreams::{JpxCodestreamGroup, JpxCodestreamItem, JpxCodestreamSource};
use metadata::Metadata;
pub use metadata::codestream_rights;

/// Why the boxes of a file were not written.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum JpxWriteError {
    /// The description breaks a rule.
    Refused {
        /// The field of [`JpxContents`].
        parameter: &'static str,
        /// The rule.
        message: &'static str,
    },
    /// There was no room for this many bytes.
    Allocation(usize),
}

/// The result of writing the boxes of a file.
pub type WriteResult<T> = core::result::Result<T, JpxWriteError>;

pub(super) fn refuse<T>(parameter: &'static str, message: &'static str) -> WriteResult<T> {
    Err(JpxWriteError::Refused { parameter, message })
}

/// A feature that a vendor defines, for the Reader Requirements box (M.11.1,
/// page 185).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct JpxVendorFeature {
    /// The UUID of the feature.
    pub id: [u8; 16],
    /// Whether the contents cannot be displayed without it. They cannot be
    /// fully understood without it in any case.
    pub display: bool,
}

impl JpxVendorFeature {
    /// The feature `id`, which displaying the contents needs if `display` says
    /// so.
    #[must_use]
    pub const fn new(id: [u8; 16], display: bool) -> Self {
        Self { id, display }
    }
}

/// What a JPX file is to have.
///
/// The codestreams are numbered from 0: [`Self::codestreams`] and then those
/// of [`Self::codestream_groups`], in order. Their Image Header and Bits Per
/// Component boxes are made from the codestreams when a header does not have
/// them, and are checked against the codestreams when it does. Everything else
/// is as the type that a file is read into has it.
///
/// Start from [`JpxContents::new`] and fill in the rest.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
#[non_exhaustive]
pub struct JpxContents<'a> {
    /// The codestreams at the top level of the file. There is one at least.
    pub codestreams: Vec<JpxCodestreamSource<'a>>,
    /// Multiple Codestream boxes (M.11.23, pages 225 and 226).
    pub codestream_groups: Vec<JpxCodestreamGroup<'a>>,
    /// The codestreams that are in pieces, each piece as the number of its
    /// codestream and its own number, in the order in which the Media Data box
    /// at the end of the file is to have them. When this is empty, it has them
    /// in the order of their numbers.
    pub piece_order: Vec<(usize, usize)>,
    /// What the JP2 Header box says of a codestream without a header of its
    /// own.
    pub default_codestream_header: JpxCodestreamHeader<'a>,
    /// What the JP2 Header box says of a layer without a header of its own. It
    /// cannot have an opacity or a registration.
    pub default_layer_header: JpxLayerHeader<'a>,
    /// Codestream Header boxes: none, or one for each codestream that no
    /// extension has a header for.
    pub codestream_headers: Vec<JpxCodestreamHeader<'a>>,
    /// Compositing Layer Header boxes. Without a registration there is none, or
    /// one for each codestream in turn, up to those of the extensions. With
    /// registrations, there is one for each layer.
    pub layer_headers: Vec<JpxLayerHeader<'a>>,
    /// The Composition box.
    pub composition: Option<JpxComposition<'a>>,
    /// Compositing Layer Extensions boxes. Their `threads`, `first_codestream`
    /// and `first_layer` are not used.
    pub extensions: Vec<JpxLayerExtension<'a>>,
    /// The metadata boxes, a parent before what is in it.
    ///
    /// A Digital Signature box can state the range of bytes that it is of, which
    /// has to be right for the file that is written. A box at the top level can
    /// be written with a range of 0 and 0 first, all of the file: its fields do
    /// not move any other box.
    pub metadata: Vec<JpxMetadataBox<'a>>,
    /// Features for the Reader Requirements box that only the caller knows of:
    /// 36, 37 and 38, that there is metadata on the content, the history and
    /// the creation of the image, and 67, that an XML box has geographic
    /// metadata (Table M.14, pages 183 to 185). All other features are found
    /// from the contents.
    pub stated_features: Vec<u16>,
    /// Features that vendors define.
    pub vendor_features: Vec<JpxVendorFeature>,
    /// Whether the file is to say that any reader of the baseline can show its
    /// first layer (M.9.2, pages 175 to 177).
    pub baseline: bool,
}

impl<'a> JpxContents<'a> {
    /// The file of `codestreams`, all at its top level, each a layer of the
    /// colour that `color` describes.
    #[must_use]
    pub fn new(
        codestreams: Vec<JpxCodestreamSource<'a>>,
        color: JpxColorSpecification<'a>,
    ) -> Self {
        Self {
            codestreams,
            default_layer_header: JpxLayerHeader {
                color_specifications: Some(alloc::vec![color]),
                ..JpxLayerHeader::default()
            },
            ..Self::default()
        }
    }
}

/// Every codestream of `contents`, by number.
pub fn all_codestreams<'c, 'a>(
    contents: &'c JpxContents<'a>,
) -> WriteResult<Vec<&'c JpxCodestreamSource<'a>>> {
    let mut all: Vec<_> = contents.codestreams.iter().collect();
    for group in &contents.codestream_groups {
        group.collect(&mut all, 0)?;
    }
    Ok(all)
}

/// The headers of the codestreams, complete.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CodestreamHeaders<'a> {
    /// In the JP2 Header box.
    pub default: JpxCodestreamHeader<'a>,
    /// At the top level of the file.
    pub own: Vec<JpxCodestreamHeader<'a>>,
    /// In each extension.
    pub extended: Vec<Vec<JpxCodestreamHeader<'a>>>,
}

/// Write the file of `contents` with `headers` and `requirements`. `baseline`
/// is whether its first codestream is an HTONLY one, for a file that is to
/// claim the baseline. Unless `media` is set, every codestream is an empty
/// Contiguous Codestream box, for a file that says all but what they are.
pub fn write_jpx(
    contents: &JpxContents<'_>,
    headers: &CodestreamHeaders<'_>,
    requirements: &JpxRequirements,
    baseline: Option<bool>,
    media: bool,
) -> WriteResult<Vec<u8>> {
    let metadata = Metadata::new(contents, headers.own.len())?;
    let mut output = Vec::new();
    let out = &mut output;
    boxed(out, boxes::SIGNATURE, |out| {
        put(out, &[0x0d, 0x0a, 0x87, 0x0a])
    })?;
    // M.8 (page 175). The minor version is 1.
    boxed(out, boxes::FILE_TYPE, |out| {
        put(out, &BRAND_JPX.0)?;
        put(out, &1_u32.to_be_bytes())?;
        put(out, &BRAND_JPX.0)?;
        baseline.map_or(Ok(()), |only| put(out, &BASELINES[usize::from(only)].0))
    })?;
    boxed(out, REQUIREMENTS, |out| {
        write_requirements(out, requirements)
    })?;
    write_jp2_header(out, contents, headers, &metadata)?;
    for (index, header) in headers.own.iter().enumerate() {
        let place = JpxMetadataPlace::CodestreamHeader(index);
        write_codestream_header(out, header, &metadata, place)?;
    }
    for (index, header) in contents.layer_headers.iter().enumerate() {
        let place = JpxMetadataPlace::LayerHeader(index);
        write_layer_header(out, "layer_headers", header, &metadata, place)?;
    }
    if let Some(composition) = &contents.composition {
        write_composition(out, composition)?;
    }
    for (index, extension) in contents.extensions.iter().enumerate() {
        let last = index + 1 == contents.extensions.len();
        let codestream_headers = headers.extended.get(index).map_or(&[][..], Vec::as_slice);
        write_extension(out, (index, last), extension, codestream_headers, &metadata)?;
    }
    metadata.write(out, JpxMetadataPlace::File, |_| true)?;
    codestreams::write(out, contents, media)?;
    if media {
        signatures::check(contents, &output)?;
    }
    Ok(output)
}

/// Append `bytes`, if there is room.
fn put(output: &mut Vec<u8>, bytes: &[u8]) -> WriteResult<()> {
    output
        .try_reserve(bytes.len())
        .map_err(|_| JpxWriteError::Allocation(bytes.len()))?;
    output.extend_from_slice(bytes);
    Ok(())
}

/// The length of a box with `contents` bytes after its header.
fn box_length(contents: u64) -> u64 {
    let header = if contents > u64::from(u32::MAX) - 8 {
        16
    } else {
        8
    };
    contents.saturating_add(header)
}

/// The header of a box with `contents` bytes: `LBox`, `TBox` and, for a long
/// box, `XLBox` (Part 1, I.4).
fn put_header(output: &mut Vec<u8>, kind: FourCc, contents: u64) -> WriteResult<()> {
    let length = box_length(contents);
    let (short, extended) = match u32::try_from(length) {
        Ok(short) => (short, None),
        Err(_) => (1, Some(length)),
    };
    put(output, &short.to_be_bytes())?;
    put(output, &kind.0)?;
    extended.map_or(Ok(()), |length| put(output, &length.to_be_bytes()))
}

/// Append a box of what `contents` appends.
fn boxed(
    output: &mut Vec<u8>,
    kind: FourCc,
    contents: impl FnOnce(&mut Vec<u8>) -> WriteResult<()>,
) -> WriteResult<()> {
    let start = output.len();
    put_header(output, kind, 0)?;
    contents(output)?;
    let length = output.len() - start;
    if let Ok(short) = u32::try_from(length) {
        output[start..start + 4].copy_from_slice(&short.to_be_bytes());
        return Ok(());
    }
    // XLBox moves the contents on.
    put(output, &[0; 8])?;
    output.copy_within(start + 8..start + length, start + 16);
    output[start..start + 4].copy_from_slice(&1_u32.to_be_bytes());
    output[start + 8..start + 16].copy_from_slice(&(length as u64 + 8).to_be_bytes());
    Ok(())
}

/// M.11.1 (pages 182 to 185).
fn write_requirements(out: &mut Vec<u8>, requirements: &JpxRequirements) -> WriteResult<()> {
    let masks = requirements.fully_understand | requirements.display;
    let mask_length = [1, 2, 4]
        .into_iter()
        .find(|length| masks >> (8 * length) == 0)
        .unwrap_or(8);
    let mask = |out: &mut Vec<u8>, mask: u64| put(out, &mask.to_be_bytes()[8 - mask_length..]);
    let count = |out: &mut Vec<u8>, count: usize| match u16::try_from(count) {
        Ok(count) => put(out, &count.to_be_bytes()),
        Err(_) => refuse("vendor_features", "a file lists at most 65535 features"),
    };
    put(out, &[mask_length as u8])?;
    mask(out, requirements.fully_understand)?;
    mask(out, requirements.display)?;
    count(out, requirements.standard.len())?;
    for one in &requirements.standard {
        put(out, &one.feature.to_be_bytes())?;
        mask(out, one.mask)?;
    }
    count(out, requirements.vendor.len())?;
    for one in &requirements.vendor {
        put(out, &one.id)?;
        mask(out, one.mask)?;
    }
    Ok(())
}

/// M.11.5 (pages 187 to 189).
fn write_jp2_header(
    out: &mut Vec<u8>,
    contents: &JpxContents<'_>,
    headers: &CodestreamHeaders<'_>,
    metadata: &Metadata<'_>,
) -> WriteResult<()> {
    let layer = &contents.default_layer_header;
    if layer.opacity.is_some() || layer.registration.is_some() {
        return refuse(
            "default_layer_header",
            "a JP2 Header box has no Opacity and no Codestream Registration box",
        );
    }
    boxed(out, boxes::JP2_HEADER, |out| {
        write_codestream_boxes(out, "default_codestream_header", &headers.default)?;
        let parameter = "default_layer_header";
        write_colors(out, parameter, layer.color_specifications.as_deref())?;
        write_layer_boxes(out, parameter, layer)?;
        metadata.write(out, JpxMetadataPlace::Jp2Header, |_| true)
    })
}

/// M.11.6 (pages 190 and 191). A label comes first, as in Figure M.13.
fn write_codestream_header(
    out: &mut Vec<u8>,
    header: &JpxCodestreamHeader<'_>,
    metadata: &Metadata<'_>,
    place: JpxMetadataPlace,
) -> WriteResult<()> {
    boxed(out, CODESTREAM_HEADER, |out| {
        metadata.write(out, place, |label| label)?;
        write_codestream_boxes(out, "codestream_headers", header)?;
        metadata.write(out, place, |label| !label)
    })
}

/// M.11.7 (pages 191 and 192). A label comes first, as in Figure M.14.
fn write_layer_header(
    out: &mut Vec<u8>,
    parameter: &'static str,
    header: &JpxLayerHeader<'_>,
    metadata: &Metadata<'_>,
    place: JpxMetadataPlace,
) -> WriteResult<()> {
    if header.opacity.is_some() && header.channel_definitions.is_some() {
        return refuse(
            parameter,
            "a layer has an Opacity box or a Channel Definition box, and not both",
        );
    }
    boxed(out, LAYER_HEADER, |out| {
        metadata.write(out, place, |label| label)?;
        if let Some(colors) = &header.color_specifications {
            boxed(out, COLOR_GROUP, |out| {
                write_colors(out, parameter, Some(colors))
            })?;
        }
        if let Some(opacity) = &header.opacity {
            boxed(out, OPACITY, |out| write_opacity(out, opacity))?;
        }
        write_layer_boxes(out, parameter, header)?;
        metadata.write(out, place, |label| !label)
    })
}

fn format_byte(parameter: &'static str, format: JpxSampleFormat) -> WriteResult<u8> {
    if !(1..=38).contains(&format.bits_per_sample) {
        return refuse(parameter, "a component or palette column has 1 to 38 bits");
    }
    Ok((format.bits_per_sample - 1) | (u8::from(format.signed) << 7))
}

/// The boxes of a JP2 Header or Codestream Header box that describe a
/// codestream.
fn write_codestream_boxes(
    out: &mut Vec<u8>,
    parameter: &'static str,
    header: &JpxCodestreamHeader<'_>,
) -> WriteResult<()> {
    if let Some(image) = &header.image {
        boxed(out, boxes::IMAGE_HEADER, |out| {
            write_image_header(out, parameter, image)
        })?;
    }
    if let Some(formats) = &header.component_formats {
        boxed(out, boxes::BITS_PER_COMPONENT, |out| {
            formats
                .iter()
                .try_for_each(|format| put(out, &[format_byte(parameter, *format)?]))
        })?;
    }
    if let Some(palette) = &header.palette {
        boxed(out, boxes::PALETTE, |out| {
            write_palette(out, parameter, palette)
        })?;
    }
    if let Some(mapping) = &header.component_mapping {
        boxed(out, boxes::COMPONENT_MAPPING, |out| {
            mapping.iter().try_for_each(|source| {
                let (component, kind, column) = match *source {
                    JpxChannelSource::Component(component) => (component, 0, 0),
                    JpxChannelSource::Palette { component, column } => (component, 1, column),
                };
                put(out, &component.to_be_bytes())?;
                put(out, &[kind, column])
            })
        })?;
    }
    Ok(())
}

/// M.11.5.1 (pages 188 to 190).
fn write_image_header(
    out: &mut Vec<u8>,
    parameter: &'static str,
    image: &JpxImageHeader,
) -> WriteResult<()> {
    put(out, &image.height.to_be_bytes())?;
    put(out, &image.width.to_be_bytes())?;
    put(out, &image.components.to_be_bytes())?;
    let format = match image.sample_format {
        Some(format) => format_byte(parameter, format)?,
        None => 255,
    };
    put(out, &[format, image.compression_type])?;
    put(
        out,
        &[image.unknown_color_space, image.intellectual_property].map(u8::from),
    )
}

/// Part 1, I.5.3.4.
fn write_palette(
    out: &mut Vec<u8>,
    parameter: &'static str,
    palette: &JpxPalette<'_>,
) -> WriteResult<()> {
    let Ok(columns @ 1..) = u8::try_from(palette.columns.len()) else {
        return refuse(parameter, "a palette has 1 to 255 columns");
    };
    put(out, &palette.entries.to_be_bytes())?;
    put(out, &[columns])?;
    for column in &palette.columns {
        put(out, &[format_byte(parameter, *column)?])?;
    }
    put(out, &palette.values)
}

/// The boxes of a JP2 Header or Compositing Layer Header box that describe a
/// layer, and that both can have after its colour.
fn write_layer_boxes(
    out: &mut Vec<u8>,
    parameter: &'static str,
    header: &JpxLayerHeader<'_>,
) -> WriteResult<()> {
    if let Some(definitions) = &header.channel_definitions {
        boxed(out, boxes::CHANNEL_DEFINITION, |out| {
            put(out, &entries(parameter, definitions.len())?)?;
            definitions.iter().try_for_each(|one| {
                let JpxChannelDefinition {
                    channel,
                    kind,
                    association,
                } = *one;
                [channel, kind, association]
                    .iter()
                    .try_for_each(|field| put(out, &field.to_be_bytes()))
            })
        })?;
    }
    if let Some(registration) = &header.registration {
        boxed(out, REGISTRATION, |out| {
            write_registration(out, parameter, registration)
        })?;
    }
    if let Some(resolution) = &header.resolution {
        boxed(out, boxes::RESOLUTION, |out| {
            write_resolution(out, parameter, resolution)
        })?;
    }
    if let Some(formats) = &header.pixel_formats {
        boxed(out, PIXEL_FORMAT, |out| {
            put(out, &entries(parameter, formats.len())?)?;
            formats
                .iter()
                .try_for_each(|one| write_pixel_format(out, parameter, one))
        })?;
    }
    Ok(())
}

/// The count of the entries of a box, which cannot be empty.
fn entries(parameter: &'static str, count: usize) -> WriteResult<[u8; 2]> {
    match u16::try_from(count) {
        Ok(count @ 1..) => Ok(count.to_be_bytes()),
        _ => refuse(
            parameter,
            "a list of channel definitions or pixel formats has 1 to 65535 entries",
        ),
    }
}

/// M.11.7.2 and M.11.7.3 (pages 193 to 199).
fn write_colors(
    out: &mut Vec<u8>,
    parameter: &'static str,
    colors: Option<&[JpxColorSpecification<'_>]>,
) -> WriteResult<()> {
    let Some(colors) = colors else { return Ok(()) };
    if colors.is_empty() {
        return refuse(
            parameter,
            "a list of colour specifications has one at least",
        );
    }
    for color in colors {
        boxed(out, boxes::COLOR_SPECIFICATION, |out| {
            let method = match color.method {
                JpxColorMethod::Enumerated { .. } => 1,
                JpxColorMethod::RestrictedIcc(_) => 2,
                JpxColorMethod::AnyIcc(_) => 3,
                JpxColorMethod::Vendor { .. } => 4,
                JpxColorMethod::Parameterized { .. } => 5,
            };
            let [precedence] = color.precedence.to_be_bytes();
            put(out, &[method, precedence, color.approximation])?;
            match &color.method {
                JpxColorMethod::Enumerated { space, parameters } => {
                    put(out, &space.to_be_bytes())?;
                    put(out, parameters)
                }
                JpxColorMethod::RestrictedIcc(profile) | JpxColorMethod::AnyIcc(profile) => {
                    put(out, profile)
                }
                JpxColorMethod::Vendor { id, parameters } => {
                    put(out, id)?;
                    put(out, parameters)
                }
                JpxColorMethod::Parameterized {
                    primaries,
                    transfer,
                    matrix,
                    full_range,
                } => {
                    for point in [primaries, transfer, matrix] {
                        put(out, &point.to_be_bytes())?;
                    }
                    put(out, &[u8::from(*full_range) << 7])
                }
            }
        })?;
    }
    Ok(())
}

/// M.11.7.6 (pages 203 and 204).
fn write_opacity(out: &mut Vec<u8>, opacity: &JpxOpacity<'_>) -> WriteResult<()> {
    match opacity {
        JpxOpacity::LastChannel => put(out, &[0]),
        JpxOpacity::PremultipliedLastChannel => put(out, &[1]),
        JpxOpacity::ChromaKey { channels, values } => {
            put(out, &[2, *channels])?;
            put(out, values)
        }
    }
}

/// M.11.7.7 (pages 204 to 206).
fn write_registration(
    out: &mut Vec<u8>,
    parameter: &'static str,
    registration: &JpxRegistration,
) -> WriteResult<()> {
    let (across, down) = registration.grid;
    let steps = registration.codestreams.iter().map(|one| one.resolution);
    if across == 0 || down == 0 || steps.into_iter().any(|(x, y)| x == 0 || y == 0) {
        return refuse(
            parameter,
            "the grid points of a registration are some distance from one another",
        );
    }
    put(out, &across.to_be_bytes())?;
    put(out, &down.to_be_bytes())?;
    for one in &registration.codestreams {
        put(out, &one.codestream.to_be_bytes())?;
        let (step, offset) = (one.resolution, one.offset);
        put(out, &[step.0, step.1, offset.0, offset.1])?;
    }
    Ok(())
}

/// Part 1, I.5.3.7.
fn write_resolution(
    out: &mut Vec<u8>,
    parameter: &'static str,
    resolution: &ResolutionBox,
) -> WriteResult<()> {
    if resolution.capture.is_none() && resolution.default_display.is_none() {
        return refuse(
            parameter,
            "a Resolution box has a capture or a default display resolution, or both",
        );
    }
    for (kind, grid) in [
        (boxes::CAPTURE_RESOLUTION, resolution.capture),
        (
            boxes::DEFAULT_DISPLAY_RESOLUTION,
            resolution.default_display,
        ),
    ] {
        let Some(grid) = grid else { continue };
        let ratios = [
            grid.vertical_numerator,
            grid.vertical_denominator,
            grid.horizontal_numerator,
            grid.horizontal_denominator,
        ];
        if ratios.contains(&0) {
            return refuse(
                parameter,
                "the numerators and denominators of a resolution are not zero",
            );
        }
        boxed(out, kind, |out| {
            for field in ratios {
                put(out, &field.to_be_bytes())?;
            }
            put(out, &grid.vertical_exponent.to_be_bytes())?;
            put(out, &grid.horizontal_exponent.to_be_bytes())
        })?;
    }
    Ok(())
}

/// M.11.7.8 (pages 206 and 207).
fn write_pixel_format(
    out: &mut Vec<u8>,
    parameter: &'static str,
    one: &JpxPixelFormat,
) -> WriteResult<()> {
    let (kind, bits) = match one.format {
        JpxChannelFormat::Integer => (0, 0),
        JpxChannelFormat::Mantissa => (1, 0),
        JpxChannelFormat::Exponent => (2, 0),
        JpxChannelFormat::FixedPoint { fraction_bits } => (3, fraction_bits),
        JpxChannelFormat::FloatingPoint { mantissa_bits } => (4, mantissa_bits),
    };
    if bits > 0x0fff {
        return refuse(
            parameter,
            "a pixel format has at most 4095 fraction or mantissa bits",
        );
    }
    put(out, &one.channel.to_be_bytes())?;
    put(out, &(kind << 12 | bits).to_be_bytes())
}

/// M.11.10 (pages 208 to 212).
fn write_composition(out: &mut Vec<u8>, composition: &JpxComposition<'_>) -> WriteResult<()> {
    let parameter = "composition";
    if composition.repeats == Some(u8::MAX) {
        return refuse(
            parameter,
            "a composition is repeated at most 254 times, or without end",
        );
    }
    boxed(out, COMPOSITION, |out| {
        boxed(out, COMPOSITION_OPTIONS, |out| {
            put(out, &composition.height.to_be_bytes())?;
            put(out, &composition.width.to_be_bytes())?;
            put(out, &[composition.repeats.unwrap_or(u8::MAX)])
        })?;
        composition
            .instruction_sets
            .iter()
            .try_for_each(|set| write_instruction_set(out, parameter, set))
    })
}

/// M.11.10.2 (pages 209 to 212).
fn write_instruction_set(
    out: &mut Vec<u8>,
    parameter: &'static str,
    set: &JpxInstructionSet<'_>,
) -> WriteResult<()> {
    if set.reserved().is_some() || set.is_empty() {
        return refuse(
            parameter,
            "an instruction set has an instruction, and nothing that is reserved",
        );
    }
    if set.repeats == Some(u16::MAX) {
        return refuse(
            parameter,
            "an instruction set is repeated at most 65534 times, or without end",
        );
    }
    if set.tick != 0 && set.kind & super::composition::TIMING == 0 {
        return refuse(
            parameter,
            "an instruction set without timing has a tick of 0",
        );
    }
    boxed(out, INSTRUCTION_SET, |out| {
        put(out, &set.kind.to_be_bytes())?;
        put(out, &set.repeats.unwrap_or(u16::MAX).to_be_bytes())?;
        put(out, &set.tick.to_be_bytes())?;
        put(out, &set.data)
    })
}

/// M.11.21 and M.11.22 (pages 222 to 225): the Codestream Header boxes, then
/// each group and its instructions, and metadata after the last of them.
fn write_extension(
    out: &mut Vec<u8>,
    (index, last): (usize, bool),
    extension: &JpxLayerExtension<'_>,
    codestream_headers: &[JpxCodestreamHeader<'_>],
    metadata: &Metadata<'_>,
) -> WriteResult<()> {
    let parameter = "extensions";
    let mut next = 0;
    let mut threads = 0_usize;
    for (position, group) in extension.groups.iter().enumerate() {
        if group.layer_headers.start != next || group.layer_headers.is_empty() {
            return refuse(
                parameter,
                "the groups of an extension have all of its layer headers, in order",
            );
        }
        next = group.layer_headers.end;
        if !group.instruction_sets.is_empty() {
            threads += 1;
        } else if position + 1 != extension.groups.len() {
            return refuse(
                parameter,
                "each group of an extension but the last has instructions",
            );
        }
    }
    if next == 0 || next != extension.layer_headers.len() {
        return refuse(
            parameter,
            "the groups of an extension have all of its layer headers, in order",
        );
    }
    if extension.repetitions == 0 {
        return refuse(parameter, "an extension has a repetition at least");
    }
    if (threads == 0) != extension.start.is_none() {
        return refuse(
            parameter,
            "an extension has a start time when it has instructions, and only then",
        );
    }
    if match extension.frames {
        Some(frames) => frames == 0 || threads == 0,
        None => threads != 0 && !last,
    } {
        return refuse(
            parameter,
            "an extension states how many pictures its threads have when it has instructions, \
             and only the last one of a file can leave it out",
        );
    }
    boxed(out, LAYER_EXTENSIONS, |out| {
        boxed(out, LAYER_EXTENSIONS_INFO, |out| {
            let count = |count: usize| u32::try_from(count).unwrap_or(u32::MAX);
            for field in [
                extension.repetitions,
                count(codestream_headers.len()),
                count(extension.layer_headers.len()),
                count(threads),
                extension.frames.unwrap_or(0),
            ]
            .into_iter()
            .chain(extension.start)
            {
                put(out, &field.to_be_bytes())?;
            }
            Ok(())
        })?;
        for (header, codestream) in codestream_headers.iter().enumerate() {
            let place = JpxMetadataPlace::ExtensionCodestreamHeader {
                extension: index,
                header,
            };
            write_codestream_header(out, codestream, metadata, place)?;
        }
        for group in &extension.groups {
            for header in group.layer_headers.clone() {
                let place = JpxMetadataPlace::ExtensionLayerHeader {
                    extension: index,
                    header,
                };
                let layer = &extension.layer_headers[header];
                write_layer_header(out, parameter, layer, metadata, place)?;
            }
            for set in &group.instruction_sets {
                write_instruction_set(out, parameter, set)?;
            }
        }
        metadata.write(out, JpxMetadataPlace::LayerExtension(index), |_| true)
    })
}
