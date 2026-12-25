//! Writing JP2 and JPH files round a codestream that exists or that the
//! general encoder writes. See docs/file-writing.md for the contract.
//!
//! The boxes are those of ISO/IEC 15444-1:2024 Annex I (PDF pages of
//! retrieval revision `34e5d1639b9f121807e620c001893ca9d2c8f977`) and
//! ISO/IEC 15444-15:2019 Annex D (retrieval revision
//! `10baf9472429d52f5d6b5f9b7a892dbed395b1db`).

mod channels;
pub(crate) mod icc_admission;
mod metadata;

pub use channels::{
    FileChannelAssociation, FileChannelDefinition, FileChannelKind, FileChannelSource, FilePalette,
};
pub use metadata::{read_file_icc_profiles, read_file_metadata};

use crate::*;
use alloc::vec;
use alloc::vec::Vec;

/// The most components a codestream may have (`Csiz`, Table A.9, PDF page 42).
const MAX_COMPONENTS: usize = 16_384;
/// The most bits of a component's samples (Table A.11, PDF page 44).
const MAX_COMPONENT_BITS: u8 = 38;

/// The kind of file that [`wrap_codestream`] and [`encode_general_file`]
/// write.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum FileFormat {
    /// A JP2 file (ISO/IEC 15444-1 Annex I), which holds a Part 1 codestream.
    Jp2,
    /// A JPH file (ISO/IEC 15444-15 Annex D), which holds an HTJ2K
    /// codestream.
    Jph,
}

/// What the colour specification box of a written file says of the samples.
///
/// It describes them and converts nothing: a caller that names sYCC supplies
/// sYCC samples, and one that embeds a profile supplies samples in that
/// profile's colour space.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum FileColor<'a> {
    /// One channel of greyscale with the sRGB non-linearity (`EnumCS` 17).
    Grayscale,
    /// Red, green and blue of sRGB (`EnumCS` 16).
    Srgb,
    /// Y, Cb and Cr of sYCC (`EnumCS` 18).
    Sycc,
    /// An ICC profile that ISO/IEC 15444-1 I.5.3.3 admits (`METH` 2):
    /// Monochrome or Three-Component Matrix-Based, of the input or display
    /// class, connecting to XYZ.
    RestrictedIccProfile(&'a [u8]),
    /// Any input ICC profile (`METH` 3, ISO/IEC 15444-15 D.4.2), in a JPH file
    /// only.
    AnyIccProfile(&'a [u8]),
    /// Code points of Rec. ITU-T H.273 | ISO/IEC 23091-2 (`METH` 5, ISO/IEC
    /// 15444-15 D.4.3), in a JPH file only. The channels are red, green and
    /// blue where the matrix is 0, and otherwise the luma and the two
    /// differences.
    CodePoints(ColorCodePoints),
    /// No colour specification, and an image header that says that the colour
    /// is unknown (`UnkC` 1, ISO/IEC 15444-15 D.2), in a JPH file only. No
    /// channel is then a colour.
    Unspecified,
}

/// An image header that a caller already holds, for the writer to check.
///
/// The writer takes the header box from the codestream, so a caller need not
/// give one. A caller that does learns of any contradiction as an error.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct FileImageHeader<'a> {
    /// Width of the image area on the reference grid: `Xsiz - XOsiz`, whatever
    /// the sampling of the components.
    pub width: u32,
    /// Height of the image area on the reference grid: `Ysiz - YOsiz`.
    pub height: u32,
    /// The precision and signedness of each component, in codestream order.
    /// Byte order says nothing of a codestream and is ignored.
    pub components: &'a [SampleFormat],
}

impl<'a> FileImageHeader<'a> {
    /// Describe a file's image.
    #[must_use]
    pub const fn new(width: u32, height: u32, components: &'a [SampleFormat]) -> Self {
        Self {
            width,
            height,
            components,
        }
    }
}

/// What to write round a codestream.
///
/// ```
/// use emuella_j2k_core::{
///     FileChannelDefinition, FileColor, FileFormat, FileWriteOptions, GridResolution,
///     ResolutionInfo,
/// };
///
/// // Blue, green and red with an opacity channel, captured at 300 dots per
/// // inch: 300 / 0.0254 is 30000 / 254 * 10^2 points per metre.
/// let channels = [
///     FileChannelDefinition::color(0, 3),
///     FileChannelDefinition::color(1, 2),
///     FileChannelDefinition::color(2, 1),
///     FileChannelDefinition::opacity(3),
/// ];
/// let capture = GridResolution::new((30_000, 254, 2), (30_000, 254, 2));
/// let options = FileWriteOptions::new(FileFormat::Jp2, FileColor::Srgb)
///     .with_channels(&channels)
///     .with_resolution(ResolutionInfo::new(Some(capture), None));
/// # let _ = options;
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct FileWriteOptions<'a> {
    /// The kind of file.
    pub format: FileFormat,
    /// The colour of its samples.
    pub color: FileColor<'a>,
    /// A header that the codestream must agree with, or `None`.
    pub header: Option<FileImageHeader<'a>>,
    /// A palette and the channels made with it, or `None` where each
    /// component is a channel.
    pub palette: Option<FilePalette<'a>>,
    /// What every channel is, or nothing where the channels are the colours of
    /// [`Self::color`], in their order.
    pub channels: &'a [FileChannelDefinition],
    /// The grid resolutions of the image, or `None`.
    pub resolution: Option<ResolutionInfo>,
    /// Boxes of metadata, in the order that the file has them.
    pub metadata: &'a [FileMetadata<'a>],
}

impl<'a> FileWriteOptions<'a> {
    /// Write a file of this kind and colour.
    #[must_use]
    pub const fn new(format: FileFormat, color: FileColor<'a>) -> Self {
        Self {
            format,
            color,
            header: None,
            palette: None,
            channels: &[],
            resolution: None,
            metadata: &[],
        }
    }

    /// Returns these options with a header that the codestream must agree
    /// with.
    #[must_use]
    pub const fn with_header(mut self, header: FileImageHeader<'a>) -> Self {
        self.header = Some(header);
        self
    }

    /// Returns these options with a palette and the channels made with it.
    #[must_use]
    pub const fn with_palette(mut self, palette: FilePalette<'a>) -> Self {
        self.palette = Some(palette);
        self
    }

    /// Returns these options with a definition of every channel.
    #[must_use]
    pub const fn with_channels(mut self, channels: &'a [FileChannelDefinition]) -> Self {
        self.channels = channels;
        self
    }

    /// Returns these options with the grid resolutions of the image.
    #[must_use]
    pub const fn with_resolution(mut self, resolution: ResolutionInfo) -> Self {
        self.resolution = Some(resolution);
        self
    }

    /// Returns these options with boxes of metadata.
    #[must_use]
    pub const fn with_metadata(mut self, metadata: &'a [FileMetadata<'a>]) -> Self {
        self.metadata = metadata;
        self
    }
}

/// Wrap a complete codestream in a JP2 or JPH file, or refuse it.
///
/// The file holds the signature, file type and JP2 header boxes, those of
/// [`FileWriteOptions::metadata`] and the contiguous codestream box in that
/// order, and the codestream's bytes unchanged. The image header comes from the
/// codestream's SIZ marker segment. No sample is decoded or converted.
///
/// ```
/// use emuella_j2k_core::{
///     FileColor, FileFormat, FileWriteOptions, GeneralEncodeComponent, GeneralEncodeImage,
///     GeneralEncodeOptions, encode_general, wrap_codestream,
/// };
///
/// let component = GeneralEncodeComponent::new(8, false, &[1, 2, 3, 4], 2);
/// let image = GeneralEncodeImage::new(2, 2, core::slice::from_ref(&component));
/// let codestream = encode_general(&image, &GeneralEncodeOptions::default())?;
/// let options = FileWriteOptions::new(FileFormat::Jp2, FileColor::Grayscale);
/// let file = wrap_codestream(&codestream, &options)?;
/// assert_eq!(file[4..8], *b"jP  ");
/// assert!(file.ends_with(&codestream));
/// # Ok::<(), emuella_j2k_core::J2kError>(())
/// ```
///
/// # Errors
/// The error of parsing the marker segments of a codestream that is malformed
/// or incomplete, or whose packets contradict its ISO/IEC 15444-15 signalling,
/// and [`J2kError::InvalidInput`] when bytes follow it. Packet and code-block
/// data is not decoded. The check of that signalling stops at a budget that
/// grows with the codestream's length, so a contradiction in a later tile may
/// go unreported, and builds without `std` do not make it.
/// [`J2kError::InvalidParameter`] when the codestream or another option
/// contradicts an option, which `parameter` names:
///
/// - a `format` that does not hold its kind of codestream;
/// - a `header` that differs from it;
/// - a `color` with more channels than there are, with signed channels, with a
///   component transform and no red, green and blue, or that the format does
///   not admit;
/// - a `palette` that is not whole, or whose mapping names what is not there;
/// - `channels` that leave out a channel or a colour, that give two channels
///   one meaning, or that the format does not admit;
/// - a `resolution` that gives none, or has a zero in a fraction; and
/// - `metadata` of more than 65536 boxes or 256 MiB, or with a UUID Info box
///   that cannot hold its UUIDs or URL.
///
/// [`J2kError::Unsupported`] for a codestream that uses ISO/IEC 15444-2.
pub fn wrap_codestream(codestream: &[u8], options: &FileWriteOptions<'_>) -> Result<Vec<u8>> {
    let mut output = Vec::new();
    wrap_codestream_into(codestream, &mut output, options)?;
    Ok(output)
}

/// Wrap a codestream as [`wrap_codestream`] does, appending the file to
/// `output`. Its spare capacity is used before it grows.
///
/// # Errors
/// As [`wrap_codestream`]. `output` then keeps exactly what it held.
pub fn wrap_codestream_into(
    codestream: &[u8],
    output: &mut Vec<u8>,
    options: &FileWriteOptions<'_>,
) -> Result<()> {
    let parsed = codestream::parse(codestream).map_err(map_codestream_error)?;
    let description = Description::of_codestream(codestream, &parsed)?;
    #[cfg(feature = "std")]
    codestream::validate_part15_packet_signalling(codestream, &parsed)
        .map_err(map_codestream_error)?;
    let boxes = description.boxes_before_codestream(options)?;
    let held = output.len();
    // The header of the codestream box is 8 or 16 bytes.
    let file_bytes = boxes
        .len()
        .checked_add(codestream.len())
        .and_then(|bytes| bytes.checked_add(16))
        .ok_or_else(sample_size_overflow)?;
    reserve(output, file_bytes)?;
    output.extend_from_slice(&boxes);
    container::write_contiguous_codestream_box(output, codestream)
        .map_err(map_container_error)
        .inspect_err(|_| output.truncate(held))
}

/// Encode an image as [`encode_general_with`] does and wrap the codestream in
/// a JP2 or JPH file, as [`wrap_codestream`] does.
///
/// [`FileFormat::Jph`] needs [`GeneralEncodeOptions::block_coder`], or that of
/// a component, to write high-throughput code-blocks, and [`FileFormat::Jp2`]
/// needs every one to be classic. `max_output_bytes` of `control` counts the
/// codestream alone.
///
/// # Errors
/// Those of [`encode_general_with`] and of [`wrap_codestream`]. The extensions
/// of [`GeneralEncodePart2`] are refused. An image that contradicts `file` is
/// refused before it is encoded.
pub fn encode_general_file(
    image: &GeneralEncodeImage<'_>,
    options: &GeneralEncodeOptions,
    markers: &GeneralEncodeMarkers<'_>,
    control: &GeneralEncodeControl<'_>,
    file: &FileWriteOptions<'_>,
) -> Result<Vec<u8>> {
    let mut output = Vec::new();
    encode_general_file_into(image, &mut output, options, markers, control, file)?;
    Ok(output)
}

/// Refuse the extensions of ISO/IEC 15444-2, which make a codestream that no
/// file of Part 1, Part 3 or Part 15 holds.
pub(crate) fn check_no_extension(markers: &GeneralEncodeMarkers<'_>) -> Result<()> {
    if markers.part2.is_used() {
        return Err(J2kError::InvalidParameter {
            parameter: "part2",
            message: "a JP2, JPH or Motion JPEG 2000 file cannot hold a codestream with extensions of Part 2",
        });
    }
    Ok(())
}

/// Encode an image as [`encode_general_file`] does, appending the file to
/// `output`. Its spare capacity is used before it grows.
///
/// # Errors
/// As [`encode_general_file`]. `output` then keeps exactly what it held.
pub fn encode_general_file_into(
    image: &GeneralEncodeImage<'_>,
    output: &mut Vec<u8>,
    options: &GeneralEncodeOptions,
    markers: &GeneralEncodeMarkers<'_>,
    control: &GeneralEncodeControl<'_>,
    file: &FileWriteOptions<'_>,
) -> Result<()> {
    check_no_extension(markers)?;
    let description = Description::of_image(image, options)?;
    let mut boxes = description.boxes_before_codestream(file)?;
    let codestream_box = boxes.len();
    container::write_contiguous_codestream_box(&mut boxes, &[]).map_err(map_container_error)?;
    let held = output.len();
    reserve(output, boxes.len())?;
    output.extend_from_slice(&boxes);
    let codestream = output.len();
    encode_general_into(image, output, options, markers, control)
        .and_then(|()| description.check_encoded(&output[codestream..]))
        .and_then(|()| close_box(output, held + codestream_box, u32::MAX))
        .inspect_err(|_| output.truncate(held))
}

/// What a file's header says of its codestream, or must not contradict.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Description {
    /// `Xsiz - XOsiz` and `Ysiz - YOsiz`.
    pub(super) width: u32,
    pub(super) height: u32,
    /// `Ssiz` of each component: 1 to [`MAX_COMPONENTS`] of a codestream, and
    /// each 1 to [`MAX_COMPONENT_BITS`] bits.
    pub(super) components: Vec<container::ComponentSampleFormat>,
    /// Whether any tile uses the multiple component transformation.
    pub(super) component_transform: bool,
    /// Whether this is an HTJ2K codestream (ISO/IEC 15444-15 6.1) rather than
    /// a Part 1 one.
    pub(super) high_throughput: bool,
}

impl Description {
    /// Describe the complete Part 1 or HTJ2K codestream that `bytes` hold.
    pub(super) fn of_codestream(bytes: &[u8], parsed: &codestream::Codestream) -> Result<Self> {
        let siz = &parsed.siz;
        let high_throughput = parsed.kind == codestream::CodestreamKind::Htj2k;
        // The four most significant bits of Rsiz are zero for Part 1 alone and
        // 0100 for the capabilities that CAP names (Table A.10, PDF page 43),
        // of which Part 15 is the 15th (Table A.11ter, PDF page 45).
        let (rsiz, pcap) = if high_throughput {
            (0x4000, Some(1 << (32 - 15)))
        } else {
            (0, None)
        };
        if siz.capabilities & 0xf000 != rsiz
            || parsed.capability.as_ref().map(|capability| capability.pcap) != pcap
        {
            return Err(unsupported(
                UnsupportedFeature::MarkerSegment,
                "a JP2 or JPH file is written only round a codestream whose Rsiz and CAP ask for no capability beyond ISO/IEC 15444-1 and 15444-15",
            ));
        }
        let end = codestream_end(parsed);
        if end != Some(bytes.len()) {
            return Err(J2kError::InvalidInput {
                offset: Some(end.unwrap_or(bytes.len()) as u64),
                message: "the codestream must end with its EOC marker, and nothing may follow"
                    .into(),
            });
        }
        if siz.components.len() > MAX_COMPONENTS
            || siz
                .components
                .iter()
                .any(|component| component.bits_per_sample > MAX_COMPONENT_BITS)
        {
            return Err(J2kError::InvalidInput {
                offset: None,
                message: "the SIZ marker segment has more than 16384 components or 38 bits".into(),
            });
        }
        Ok(Self {
            width: parsed.image_width(),
            height: parsed.image_height(),
            components: siz
                .components
                .iter()
                .map(|component| container::ComponentSampleFormat {
                    bits_per_sample: component.bits_per_sample,
                    signed: component.signed,
                })
                .collect(),
            component_transform: parsed
                .markers
                .iter()
                .filter(|segment| segment.marker == codestream::Marker::Cod)
                // Scod, the progression order and two bytes of layers come
                // before this byte of SGcod (Table A.14, PDF page 47).
                .any(|segment| bytes.get(segment.data_offset + 4) != Some(&0)),
            high_throughput,
        })
    }

    /// Describe the codestream that the general encoder writes for `image`,
    /// refusing only what a header could not describe.
    pub(super) fn of_image(
        image: &GeneralEncodeImage<'_>,
        options: &GeneralEncodeOptions,
    ) -> Result<Self> {
        let refuse = |parameter, message| Err(J2kError::InvalidParameter { parameter, message });
        if image.width == 0 || image.height == 0 {
            return refuse("image", "the image area must not be empty");
        }
        if !(1..=MAX_COMPONENTS).contains(&image.components.len()) {
            return refuse("components", "an image has 1 to 16384 components");
        }
        if image
            .components
            .iter()
            .any(|component| !(1..=MAX_COMPONENT_BITS).contains(&component.bits_per_sample))
        {
            return refuse("bits_per_sample", "a component has 1 to 38 bits");
        }
        Ok(Self {
            width: image.width,
            height: image.height,
            components: image
                .components
                .iter()
                .map(|component| container::ComponentSampleFormat {
                    bits_per_sample: component.bits_per_sample,
                    signed: component.signed,
                })
                .collect(),
            component_transform: options.component_transform,
            high_throughput: image.components.iter().any(|component| {
                let coder = component
                    .coding
                    .map_or(options.block_coder, |coding| coding.block_coder);
                coder != GeneralEncodeBlockCoder::Classic
            }),
        })
    }

    /// Check that `bytes`, which the encoder wrote, are what this describes.
    pub(super) fn check_encoded(&self, bytes: &[u8]) -> Result<()> {
        let encoded = codestream::parse(bytes)
            .map_err(map_codestream_error)
            .and_then(|parsed| Self::of_codestream(bytes, &parsed));
        match encoded {
            Ok(encoded) if encoded == *self => Ok(()),
            Err(error @ J2kError::AllocationFailed { .. }) => Err(error),
            _ => Err(J2kError::InternalInvariant {
                message: "the encoded codestream is not the one that its file header describes"
                    .into(),
            }),
        }
    }

    /// The boxes that come before the codestream box of a file with
    /// `options`, or what they contradict.
    fn boxes_before_codestream(&self, options: &FileWriteOptions<'_>) -> Result<Vec<u8>> {
        self.check(options)?;
        let metadata_bytes =
            container::file_metadata_size(options.metadata).map_err(|message| {
                J2kError::InvalidParameter {
                    parameter: "metadata",
                    message,
                }
            })?;
        let mut output = Vec::new();
        self.write_boxes(&mut output, options)
            .map_err(map_container_error)?;
        reserve(&mut output, metadata_bytes)?;
        container::write_file_metadata(&mut output, options.metadata);
        Ok(output)
    }

    /// Check that this codestream may go in a file with `options`.
    fn check(&self, options: &FileWriteOptions<'_>) -> Result<()> {
        let refuse = |parameter, message| Err(J2kError::InvalidParameter { parameter, message });
        match (options.format, self.high_throughput) {
            (FileFormat::Jp2, false) | (FileFormat::Jph, true) => {}
            // I.5.4 (PDF page 181) asks for a codestream of Annex A, and Table
            // A.10 (PDF page 43) says which Rsiz values conform to it alone.
            (FileFormat::Jp2, true) => {
                return refuse(
                    "format",
                    "a JP2 file holds a Part 1 codestream, and this one needs ISO/IEC 15444-15: write a JPH file",
                );
            }
            // ISO/IEC 15444-15 D.5 (PDF page 63).
            (FileFormat::Jph, false) => {
                return refuse(
                    "format",
                    "a JPH file holds an HTJ2K codestream, and this one is not: write a JP2 file",
                );
            }
        }
        self.check_header(options)
    }

    /// Check that a JP2 header box with `options` may describe this
    /// codestream, of whichever kind it is.
    pub(super) fn check_header(&self, options: &FileWriteOptions<'_>) -> Result<()> {
        let refuse = |parameter, message| Err(J2kError::InvalidParameter { parameter, message });
        if let Some(header) = options.header {
            if (header.width, header.height) != (self.width, self.height) {
                return refuse(
                    "header",
                    "the width or height contradicts the image area of the codestream's SIZ marker segment",
                );
            }
            let formats = header
                .components
                .iter()
                .map(|format| (format.bits_per_sample, format.signed));
            if !formats.eq(self
                .components
                .iter()
                .map(|format| (format.bits_per_sample, format.signed)))
            {
                return refuse(
                    "header",
                    "the number of components, or the precision or sign of one, contradicts the codestream's SIZ marker segment",
                );
            }
        }
        let color = Channels::of(options.format, options.color)?;
        let channels = channels::resolve(&self.components, options.palette.as_ref())?;
        channels::check(
            options.format,
            color,
            self.component_transform,
            &channels,
            options.channels,
        )?;
        options.resolution.as_ref().map_or(Ok(()), check_resolution)
    }

    /// Write the signature, file type and JP2 header boxes: I.5.1 to I.5.3
    /// (PDF pages 166 to 181), in the order of Figure I.7 (PDF page 168), and
    /// ISO/IEC 15444-15 D.3 (PDF page 62).
    fn write_boxes(
        &self,
        output: &mut Vec<u8>,
        options: &FileWriteOptions<'_>,
    ) -> container::Result<()> {
        let kind = match options.format {
            FileFormat::Jp2 => container::ContainerKind::Jp2,
            FileFormat::Jph => container::ContainerKind::Jph,
        };
        container::write_signature_box(output)?;
        container::write_file_type_box(output, kind, 0, &[])?;
        container::write_jp2_header_box(output, &self.header_contents(options)?)
    }

    /// The boxes in a JP2 header box with `options`, which
    /// [`check_header`](Self::check_header) has taken: I.5.3 (PDF pages 167 to
    /// 181) and ISO/IEC 15444-15 D.2 and D.4 (PDF pages 62 and 63).
    pub(super) fn header_contents(
        &self,
        options: &FileWriteOptions<'_>,
    ) -> container::Result<Vec<u8>> {
        let mut header = Vec::new();
        // I.5.3.1 and I.5.3.2: BPC 255 where components differ, and only then
        // a bits per component box.
        let uniform = self
            .components
            .iter()
            .all(|component| *component == self.components[0]);
        container::write_image_header_box(
            &mut header,
            container::ImageHeaderBox {
                width: self.width,
                height: self.height,
                // At most MAX_COMPONENTS.
                components: self.components.len() as u16,
                bits_per_component: if uniform {
                    self.components[0].to_bpc_byte()?
                } else {
                    255
                },
                compression_type: 7,
                unknown_color_space: options.color == FileColor::Unspecified,
                // I.5.3.1 (PDF page 169): whether the file has such a box.
                intellectual_property: options
                    .metadata
                    .iter()
                    .any(|each| matches!(each, FileMetadata::IntellectualProperty(_))),
            },
        )?;
        if !uniform {
            container::write_bits_per_component_box(
                &mut header,
                &container::BitsPerComponentBox {
                    components: self.components.clone(),
                },
            )?;
        }
        let enumerated = |space| container::ColorSpecificationBox {
            method: container::ColorSpecificationMethod::Enumerated,
            precedence: 0,
            approximation: 0,
            enumerated_color_space: Some(space),
        };
        match options.color {
            FileColor::Grayscale => container::write_color_specification_box(
                &mut header,
                enumerated(container::EnumeratedColorSpace::Greyscale),
            ),
            FileColor::Srgb => container::write_color_specification_box(
                &mut header,
                enumerated(container::EnumeratedColorSpace::SRgb),
            ),
            FileColor::Sycc => container::write_color_specification_box(
                &mut header,
                enumerated(container::EnumeratedColorSpace::SYcc),
            ),
            FileColor::RestrictedIccProfile(profile) => {
                container::write_icc_color_specification_box(
                    &mut header,
                    container::ColorSpecificationMethod::RestrictedIccProfile,
                    profile,
                )
            }
            FileColor::AnyIccProfile(profile) => container::write_icc_color_specification_box(
                &mut header,
                container::ColorSpecificationMethod::AnyIccProfile,
                profile,
            ),
            FileColor::CodePoints(points) => {
                let mut contents = vec![general_presentation::PARAMETERISED, 0, 0];
                contents.extend_from_slice(&points.fields());
                container::write_box(
                    &mut header,
                    container::boxes::COLOR_SPECIFICATION,
                    &contents,
                )
            }
            FileColor::Unspecified => Ok(()),
        }?;
        if let Some(palette) = &options.palette {
            channels::write_palette_boxes(&mut header, palette)?;
        }
        if !options.channels.is_empty() {
            channels::write_definition_box(&mut header, options.channels)?;
        }
        if let Some(resolution) = &options.resolution {
            write_resolution_box(&mut header, resolution)?;
        }
        Ok(header)
    }
}

/// Check that a resolution box may hold `resolution`: I.5.3.7 (PDF page 178)
/// and Tables I.20 and I.21 (PDF pages 179 and 181).
fn check_resolution(resolution: &ResolutionInfo) -> Result<()> {
    let refuse = |message| {
        Err(J2kError::InvalidParameter {
            parameter: "resolution",
            message,
        })
    };
    let grids = [resolution.capture, resolution.default_display];
    if grids == [None, None] {
        return refuse("a resolution box holds a capture or a default display resolution, or both");
    }
    let zero = |grid: &GridResolution| {
        [
            grid.vertical_numerator,
            grid.vertical_denominator,
            grid.horizontal_numerator,
            grid.horizontal_denominator,
        ]
        .contains(&0)
    };
    if grids.iter().flatten().any(zero) {
        return refuse("the numerators and denominators of a resolution must not be zero");
    }
    Ok(())
}

/// Write a resolution box of the grids that [`check_resolution`] has taken.
fn write_resolution_box(
    output: &mut Vec<u8>,
    resolution: &ResolutionInfo,
) -> container::Result<()> {
    let mut grids = Vec::new();
    for (kind, grid) in [
        (container::boxes::CAPTURE_RESOLUTION, resolution.capture),
        (
            container::boxes::DEFAULT_DISPLAY_RESOLUTION,
            resolution.default_display,
        ),
    ] {
        let Some(grid) = grid else { continue };
        let mut contents = Vec::new();
        for field in [
            grid.vertical_numerator,
            grid.vertical_denominator,
            grid.horizontal_numerator,
            grid.horizontal_denominator,
        ] {
            contents.extend_from_slice(&field.to_be_bytes());
        }
        contents.extend_from_slice(&grid.vertical_exponent.to_be_bytes());
        contents.extend_from_slice(&grid.horizontal_exponent.to_be_bytes());
        container::write_box(&mut grids, kind, &contents)?;
    }
    container::write_box(output, container::boxes::RESOLUTION, &grids)
}

/// The channels that a colour describes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Channels {
    /// How many there are: none of an unspecified colour.
    pub(super) count: usize,
    /// Whether they are red, green and blue in that order.
    rgb: bool,
}

impl Channels {
    /// The channels of `color`, if a file of `format` may specify it.
    pub(super) fn of(format: FileFormat, color: FileColor<'_>) -> Result<Self> {
        match color {
            FileColor::Grayscale => Ok(Self {
                count: 1,
                rgb: false,
            }),
            FileColor::Srgb => Ok(Self {
                count: 3,
                rgb: true,
            }),
            FileColor::Sycc => Ok(Self {
                count: 3,
                rgb: false,
            }),
            FileColor::RestrictedIccProfile(profile) => icc_admission::restricted(profile),
            FileColor::AnyIccProfile(profile) => {
                if format != FileFormat::Jph {
                    // Table I.9 (PDF page 172) and I.3.3 (PDF page 163).
                    return Err(J2kError::InvalidParameter {
                        parameter: "color",
                        message: "a JP2 file specifies an ICC profile by the restricted method only (ISO/IEC 15444-1 I.5.3.3)",
                    });
                }
                icc_admission::any(profile)
            }
            FileColor::CodePoints(points) => {
                let refuse = |message| {
                    Err(J2kError::InvalidParameter {
                        parameter: "color",
                        message,
                    })
                };
                if format != FileFormat::Jph {
                    // Table I.9 (PDF page 172).
                    return refuse(
                        "a JP2 file does not specify colour by code points (ISO/IEC 15444-1 I.5.3.3), and only a JPH file may",
                    );
                }
                if !points.are_defined() {
                    return refuse(
                        "a colour code point is one that Rec. ITU-T H.273 (07/2024) reserves",
                    );
                }
                Ok(Self {
                    count: 3,
                    rgb: points.matrix == 0,
                })
            }
            FileColor::Unspecified => {
                if format != FileFormat::Jph {
                    // I.5.3 (PDF page 168).
                    return Err(J2kError::InvalidParameter {
                        parameter: "color",
                        message: "a JP2 file must have a colour specification (ISO/IEC 15444-1 I.5.3), and only a JPH file may go without",
                    });
                }
                Ok(Self {
                    count: 0,
                    rgb: false,
                })
            }
        }
    }
}

/// Give the box whose 8-byte header is at `start`, and whose contents end
/// `output`, its length: in `LBox` up to `longest` bytes, and beyond that in
/// an `XLBox`, which moves the contents 8 bytes on (I.4, PDF pages 164 and
/// 165).
pub(super) fn close_box(output: &mut Vec<u8>, start: usize, longest: u32) -> Result<()> {
    let length = output.len() - start;
    let length_field = match u32::try_from(length) {
        Ok(length) if length <= longest => length,
        _ => {
            reserve(output, 8)?;
            let extended = (length as u64 + 8).to_be_bytes();
            output.splice(start + 8..start + 8, extended);
            1
        }
    };
    output[start..start + 4].copy_from_slice(&length_field.to_be_bytes());
    Ok(())
}

/// Make room for `bytes` more, or say that there is none.
pub(super) fn reserve(output: &mut Vec<u8>, bytes: usize) -> Result<()> {
    output.try_reserve(bytes).map_err(|_| allocation_of(bytes))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Boxes are aligned with nothing, and a box before the one being closed
    /// keeps its bytes.
    #[test]
    fn a_long_box_takes_an_extended_length() {
        let mut short = vec![9, 9, 9, 0, 0, 0, 8, b'j', b'p', b'2', b'c', 1, 2, 3];
        let mut long = short.clone();
        close_box(&mut short, 3, 11).unwrap();
        assert_eq!(
            short,
            [9, 9, 9, 0, 0, 0, 11, b'j', b'p', b'2', b'c', 1, 2, 3]
        );
        // One byte too many for LBox, so 8 + 8 + 3 bytes in XLBox.
        close_box(&mut long, 3, 10).unwrap();
        assert_eq!(
            long,
            [
                9, 9, 9, 0, 0, 0, 1, b'j', b'p', b'2', b'c', 0, 0, 0, 0, 0, 0, 0, 19, 1, 2, 3
            ]
        );
    }
}
