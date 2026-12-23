//! JP2 and JPH files read through positioned reads.
//!
//! A file is walked by its box headers alone. The boxes that a request needs
//! are read whole, and every other one, a codestream above all, is passed
//! over. What was read is laid out as a small file of the same structure, an
//! outline, in which a box that was passed over is empty. The container parser
//! judges the outline exactly as it judges a whole file, so a file that it
//! refuses in memory is refused here. The general Part 1 path then reads the
//! codestream from its place in the file.

use crate::*;
use alloc::vec::Vec;
use core::sync::atomic::AtomicBool;

const FILE_BOXES: &str = "max_boxes";
const FILE_BYTES: &str = "max_bytes";

fn outline_overflow() -> J2kError {
    J2kError::InvalidInput {
        offset: None,
        message: "container size overflowed parser limits".into(),
    }
}

/// The boxes of a file whose other contents are left in its source.
struct FileOutline {
    /// The boxes in the order of the file. Those passed over are empty.
    bytes: Vec<u8>,
    /// Where stretches of `bytes` are in the file: an offset in `bytes`, and
    /// the file's offset of the same byte.
    places: Vec<(usize, u64)>,
    /// Offset and length of the contents of each contiguous codestream box.
    codestreams: Vec<(u64, u64)>,
}

impl FileOutline {
    /// Walk the top-level boxes of `source`, reading the contents of those
    /// that `keep` selects.
    fn read(
        source: &dyn codestream::source::CodestreamSource,
        limits: &FileMetadataLimits,
        keep: impl Fn(container::FourCc) -> bool,
    ) -> Result<Self> {
        let source_error =
            |error: codestream::source::SourceError| map_codestream_error(error.into());
        let end = source.len().map_err(source_error)?;
        let mut outline = Self {
            bytes: Vec::new(),
            places: Vec::new(),
            codestreams: Vec::new(),
        };
        let truncated = |needed: u64, remaining: u64| J2kError::TruncatedInput {
            needed: usize::try_from(needed.saturating_sub(remaining)).unwrap_or(usize::MAX),
            remaining: usize::try_from(remaining).unwrap_or(usize::MAX),
        };
        let (mut offset, mut boxes, mut kept) = (0_u64, 0_usize, 0_u64);
        while offset < end {
            let remaining = end - offset;
            if boxes == limits.max_boxes {
                return Err(J2kError::LimitExceeded {
                    limit: FILE_BOXES,
                    requested: boxes as u64 + 1,
                    maximum: limits.max_boxes as u64,
                });
            }
            boxes += 1;
            if remaining < 8 {
                return Err(truncated(8, remaining));
            }
            let mut header = [0_u8; 16];
            source
                .read_exact_at(offset, &mut header[..8])
                .map_err(source_error)?;
            if offset == 0 && header.starts_with(&[0xff, 0x4f]) {
                return Err(unsupported(
                    UnsupportedFeature::InputFormat,
                    "a raw codestream has no boxes",
                ));
            }
            let [l0, l1, l2, l3, t0, t1, t2, t3, ..] = header;
            let box_type = container::FourCc::new([t0, t1, t2, t3]);
            let (header_len, total_len) = match u32::from_be_bytes([l0, l1, l2, l3]) {
                // The box runs to the end of the file (I.4).
                0 => (8, remaining),
                1 => {
                    if remaining < 16 {
                        return Err(truncated(16, remaining));
                    }
                    source
                        .read_exact_at(offset + 8, &mut header[8..])
                        .map_err(source_error)?;
                    let [.., e0, e1, e2, e3, e4, e5, e6, e7] = header;
                    (16, u64::from_be_bytes([e0, e1, e2, e3, e4, e5, e6, e7]))
                }
                length => (8, u64::from(length)),
            };
            if total_len < header_len {
                return Err(J2kError::InvalidInput {
                    offset: Some(offset),
                    message: "box length is smaller than its header".into(),
                });
            }
            if total_len > remaining {
                return Err(truncated(total_len, remaining));
            }
            let (data_offset, data_len) = (offset + header_len, total_len - header_len);
            if box_type == container::boxes::CONTIGUOUS_CODESTREAM {
                outline.codestreams.push((data_offset, data_len));
            }
            let stored = if keep(box_type) { data_len } else { 0 };
            kept = kept.saturating_add(stored);
            if kept > limits.max_bytes {
                return Err(J2kError::LimitExceeded {
                    limit: FILE_BYTES,
                    requested: kept,
                    maximum: limits.max_bytes,
                });
            }
            let start = outline.bytes.len();
            let stored = usize::try_from(stored).map_err(|_| outline_overflow())?;
            let length = stored
                .checked_add(8)
                .and_then(|length| u32::try_from(length).ok())
                .ok_or_else(outline_overflow)?;
            outline
                .bytes
                .try_reserve(length as usize)
                .map_err(|_| outline_overflow())?;
            outline.bytes.extend_from_slice(&length.to_be_bytes());
            outline.bytes.extend_from_slice(&header[4..8]);
            outline.bytes.resize(start + length as usize, 0);
            if stored != 0 {
                source
                    .read_exact_at(data_offset, &mut outline.bytes[start + 8..])
                    .map_err(source_error)?;
            }
            outline.places.push((start, offset));
            outline.places.push((start + 8, data_offset));
            offset += total_len;
        }
        Ok(outline)
    }

    /// `error` with the file's offset for one that indexes the outline.
    fn place(&self, error: J2kError) -> J2kError {
        match error {
            J2kError::InvalidInput {
                offset: Some(offset),
                message,
            } => {
                let after = self
                    .places
                    .partition_point(|(start, _)| *start as u64 <= offset);
                let offset = match after.checked_sub(1).map(|index| self.places[index]) {
                    Some((start, place)) => place + (offset - start as u64),
                    None => offset,
                };
                J2kError::InvalidInput {
                    offset: Some(offset),
                    message,
                }
            }
            error => error,
        }
    }
}

/// Limits on what opening a [`SourceFileDecoder`] keeps of its file.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct SourceFileLimits {
    /// The most boxes at the top level of the file, and the most bytes in the
    /// contents of those that are read whole: the signature, File Type and
    /// JP2 Header boxes.
    pub boxes: FileMetadataLimits,
    /// The most header bytes, markers and tile-parts of a codestream.
    pub codestream: Part1SourceIndexLimits,
}

impl SourceFileLimits {
    /// Returns these limits with `boxes` replaced.
    #[must_use]
    pub const fn with_boxes(mut self, boxes: FileMetadataLimits) -> Self {
        self.boxes = boxes;
        self
    }

    /// Returns these limits with `codestream` replaced.
    #[must_use]
    pub const fn with_codestream(mut self, codestream: Part1SourceIndexLimits) -> Self {
        self.codestream = codestream;
        self
    }
}

/// A JP2 or JPH file opened over positioned reads, for decoding without
/// reading the whole file.
///
/// Opening reads the headers of the file's top-level boxes, the contents of
/// its signature, File Type and JP2 Header boxes, and the main header and
/// tile-part headers of its codestream. A request then reads the payloads of
/// the tiles that it needs, as one of [`SourceDecoder`] does.
///
/// Opening refuses what [`inspect`] refuses of the file's boxes, of its
/// codestream's headers and of the agreement between them. Two things differ,
/// because the codestream is not read whole. The packets of an HTJ2K tile are
/// first examined when a request reads the tile, so that damage there fails
/// the request and not the opening. And a codestream outside the general
/// Part 1 admission, which every request needs, is refused when the file is
/// opened; for a JPH file that is so of each codestream in it.
///
/// [`Self::decode_rendered`] gives the image that [`decode`] gives of the same
/// file in [`DecodeMode::Rendered`], and [`Self::decode_partial`] the samples
/// that [`SourceDecoder::decode`] gives of its codestream.
///
/// ```
/// use emuella_j2k_core::{
///     DecodeMode, DecodeOptions, FileColor, FileFormat, FileWriteOptions, GeneralEncodeComponent,
///     GeneralEncodeImage, GeneralEncodeOptions, SliceSource, SourceFileDecoder, decode,
///     encode_general, wrap_codestream,
/// };
///
/// let component = GeneralEncodeComponent::new(8, false, &[1, 2, 3, 4], 2);
/// let image = GeneralEncodeImage::new(2, 2, core::slice::from_ref(&component));
/// let codestream = encode_general(&image, &GeneralEncodeOptions::default())?;
/// let file = wrap_codestream(
///     &codestream,
///     &FileWriteOptions::new(FileFormat::Jp2, FileColor::Grayscale),
/// )?;
///
/// let decoder = SourceFileDecoder::open(SliceSource::new(&file))?;
/// let mut options = DecodeOptions::default();
/// options.mode = DecodeMode::Rendered;
/// assert_eq!(decoder.decode_rendered(&options)?, decode(&file, &options)?);
/// # Ok::<(), emuella_j2k_core::J2kError>(())
/// ```
pub struct SourceFileDecoder<S> {
    outline: FileOutline,
    container: container::Container,
    metadata: Metadata,
    codestream: codestream::GeneralPart1Source<codestream::source::SubrangeSource<S>>,
    /// Whether the codestream's box ends with EOC.
    ends_at_eoc: bool,
}

impl<S: codestream::source::CodestreamSource> SourceFileDecoder<S> {
    /// Open `source` with the default [`SourceFileLimits`].
    ///
    /// # Errors
    /// As for [`Self::open_with_limits`].
    pub fn open(source: S) -> Result<Self> {
        Self::open_with_limits(source, SourceFileLimits::default())
    }

    /// Open `source`, keeping no more of it than `limits` allow.
    ///
    /// # Errors
    /// [`J2kError::Unsupported`] for a raw codestream, for a file of another
    /// brand, and for a codestream that the general Part 1 admission refuses.
    /// [`J2kError::LimitExceeded`], naming the field of [`FileMetadataLimits`],
    /// before more of the boxes is kept than it allows. [`J2kError::Source`] for
    /// a read that fails. Otherwise the error of [`inspect`] for a malformed
    /// file. The offset of a source error and of a malformed box is into the
    /// file, and that of a malformed codestream is into its headers.
    pub fn open_with_limits(source: S, limits: SourceFileLimits) -> Result<Self> {
        let outline = FileOutline::read(&source, &limits.boxes, |box_type| {
            matches!(
                box_type,
                container::boxes::SIGNATURE
                    | container::boxes::FILE_TYPE
                    | container::boxes::JP2_HEADER
            )
        })?;
        let container = container::parse(&outline.bytes)
            .map_err(|error| outline.place(map_container_error(error)))?;
        let &(offset, length) = outline.codestreams.first().ok_or_else(|| {
            unsupported(
                UnsupportedFeature::InputFormat,
                "the file has no contiguous codestream",
            )
        })?;
        if container.kind == container::ContainerKind::Jph {
            for (index, &(offset, length)) in outline.codestreams.iter().enumerate() {
                let opened = open_codestream(&source, offset, length, limits.codestream)?;
                require_whole_htj2k(&opened, offset, length, index)?;
            }
        }
        let codestream = open_codestream(source, offset, length, limits.codestream)?;
        let parsed = codestream.codestream();
        validate_container_header_against_siz(&container, parsed)?;
        let ends_at_eoc = ends_with_eoc(codestream.source(), (offset, length))?;
        let format = match container.kind {
            container::ContainerKind::Jp2 => InputFormat::Jp2,
            container::ContainerKind::Jph => InputFormat::Jph,
        };
        let support = match general_presentation::check_file(
            &outline.bytes,
            &container,
            codestream.header_bytes(),
            parsed,
        ) {
            Ok(()) => SupportStatus::Supported,
            Err(J2kError::Unsupported { feature, detail }) => {
                SupportStatus::Unsupported { feature, detail }
            }
            // A malformed presentation leaves component requests, as it does
            // in memory, and refuses a rendered one with this error.
            Err(error) => SupportStatus::Unsupported {
                feature: UnsupportedFeature::ContainerBox,
                detail: alloc::format!("{error}"),
            },
        };
        let metadata = Metadata {
            format,
            image: image_info_from_container(&container),
            codestream: Some(codestream_info_from_codestream(
                parsed,
                codestream.header_bytes(),
            )),
            container: Some(container_info(&container, &outline.bytes)?),
            support,
            records: Vec::new(),
        };
        Ok(Self {
            outline,
            container,
            metadata,
            codestream,
            ends_at_eoc,
        })
    }

    /// The immutable source of the whole file, for example for its read
    /// metrics.
    pub fn source(&self) -> &S {
        self.codestream.source().inner()
    }

    /// What [`inspect`] says of the file, without [`Metadata::records`] and
    /// without [`CodestreamInfo::part2`], which a codestream can have that
    /// declares Part 2 and uses none of it.
    ///
    /// [`Metadata::support`] is of rendering with the default options. A file
    /// that has none may still serve component requests.
    pub const fn metadata(&self) -> &Metadata {
        &self.metadata
    }

    /// The shape of the image that [`Self::decode_rendered`] gives for
    /// `options`, without source reads.
    ///
    /// # Errors
    /// As for [`Self::decode_rendered`], but for damage in the codestream's
    /// packets and a failed read.
    pub fn rendered_shape(&self, options: &DecodeOptions) -> Result<DecodeShape> {
        self.presentation(options)
            .map(|plan| plan.shape(options.target_layout))
    }

    /// Render the whole image as [`decode`] does, with its palette, channels
    /// and colour.
    ///
    /// # Errors
    /// [`J2kError::InvalidParameter`] for a request in another mode than
    /// [`DecodeMode::Rendered`]. [`J2kError::Unsupported`] for a file that has
    /// no rendering, as [`Metadata::support`] says for the default options.
    /// Otherwise as for [`decode`], and [`J2kError::Source`] for a read that
    /// fails.
    pub fn decode_rendered(&self, options: &DecodeOptions) -> Result<Image> {
        self.render(options, None)
    }

    /// [`Self::decode_rendered`] that stops with [`J2kError::Cancelled`] once
    /// `stop` is found set. The flag is checked before each tile and each
    /// code-block, and once more before the colours are converted.
    ///
    /// # Errors
    /// [`J2kError::Cancelled`], and otherwise as for [`Self::decode_rendered`].
    pub fn decode_rendered_with_stop(
        &self,
        options: &DecodeOptions,
        stop: &AtomicBool,
    ) -> Result<Image> {
        self.render(options, Some(stop))
    }

    /// The image description that [`Self::decode_partial`] returns for
    /// `options`, without source reads.
    ///
    /// # Errors
    /// As for [`SourceDecoder::info`].
    pub fn partial_info(&self, options: &PartialDecodeOptions) -> Result<ImageInfo> {
        plan_general_source_request(&self.codestream, options).map(|plan| plan.info)
    }

    /// The descriptors of each component that [`Self::decode_partial`] returns
    /// for `options`, without source reads.
    ///
    /// # Errors
    /// As for [`SourceDecoder::component_info`].
    pub fn partial_component_info(
        &self,
        options: &PartialDecodeOptions,
    ) -> Result<Vec<ComponentInfo>> {
        plan_general_source_request(&self.codestream, options).map(|plan| plan.component_info)
    }

    /// Decode components of the codestream, without the file's palette,
    /// channels or colour, reading the payloads of the tiles that `options`
    /// needs.
    ///
    /// # Errors
    /// As for [`SourceDecoder::decode`].
    pub fn decode_partial(&self, options: &PartialDecodeOptions) -> Result<Image> {
        self.decode_components(options, None)
    }

    /// [`Self::decode_partial`] that stops with [`J2kError::Cancelled`] once
    /// `stop` is found set. The flag is checked before each tile and each
    /// code-block.
    ///
    /// # Errors
    /// [`J2kError::Cancelled`], and otherwise as for [`Self::decode_partial`].
    pub fn decode_partial_with_stop(
        &self,
        options: &PartialDecodeOptions,
        stop: &AtomicBool,
    ) -> Result<Image> {
        self.decode_components(options, Some(stop))
    }

    /// Render a region of the image as [`decode_rendered_partial`] does, for
    /// the one profile that it serves.
    ///
    /// # Errors
    /// As for [`decode_rendered_partial`], and [`J2kError::Source`] for a read
    /// that fails.
    pub fn decode_rendered_partial(&self, options: &PartialDecodeOptions) -> Result<Image> {
        self.render_window(options, None)
    }

    /// [`Self::decode_rendered_partial`] that stops with
    /// [`J2kError::Cancelled`] once `stop` is found set. The flag is checked
    /// before each tile and each code-block.
    ///
    /// # Errors
    /// [`J2kError::Cancelled`], and otherwise as for
    /// [`Self::decode_rendered_partial`].
    pub fn decode_rendered_partial_with_stop(
        &self,
        options: &PartialDecodeOptions,
        stop: &AtomicBool,
    ) -> Result<Image> {
        self.render_window(options, Some(stop))
    }

    /// The image description that [`Self::decode_rendered_partial`] returns for
    /// `options`, without source reads.
    ///
    /// # Errors
    /// As for [`decode_rendered_partial_info`].
    pub fn rendered_partial_info(&self, options: &PartialDecodeOptions) -> Result<ImageInfo> {
        bounded_sycc_output_info(self.rendered_window(options)?, options.target_layout)
    }

    fn presentation(&self, options: &DecodeOptions) -> Result<general_presentation::Plan<'_>> {
        if options.mode != DecodeMode::Rendered {
            return Err(J2kError::InvalidParameter {
                parameter: "mode",
                message: "rendering a file serves only rendered requests",
            });
        }
        // The checks of the request that `decode` makes.
        validate_full_decode_options(&self.outline.bytes, options)?;
        general_presentation::for_file(
            &self.outline.bytes,
            &self.container,
            &self.codestream,
            options,
        )
    }

    fn render(&self, options: &DecodeOptions, stop: Option<&AtomicBool>) -> Result<Image> {
        self.presentation(options)?
            .render(options, stop, |request| {
                self.codestream
                    .decode_with_work(request, general_part1_control(&options.limits, stop))
                    .map(|decoded| decoded.map(|(image, _)| image))
            })
            .map_err(|error| self.source_place(error))
    }

    fn decode_components(
        &self,
        options: &PartialDecodeOptions,
        stop: Option<&AtomicBool>,
    ) -> Result<Image> {
        let plan = plan_general_source_request(&self.codestream, options)?;
        let (decoded, _) = self
            .codestream
            .decode_with_work(plan.request(), general_part1_control(&options.limits, stop))
            .map_err(|error| self.source_place(map_codestream_error(error)))?
            .ok_or(J2kError::Cancelled)?;
        general_part1_plan_image(decoded, plan, options)
    }

    /// The region of a rendered window, once the file and the request are of
    /// the profile that has them.
    fn rendered_window(&self, options: &PartialDecodeOptions) -> Result<Region> {
        refuse_rendered_codestream_domain(options)?;
        let maximum = options.limits.lowered_max_output_samples()?;
        if self.metadata.format != InputFormat::Jp2 {
            return Err(unsupported(
                UnsupportedFeature::InputFormat,
                "rendered partial decode requires one JP2 Part 1 image",
            ));
        }
        let region = validate_bounded_sycc_partial_options(&self.metadata, options)?;
        if let Some(maximum) = maximum {
            let samples = u64::from(region.width) * u64::from(region.height);
            check_output_sample_limit(samples.checked_mul(3), maximum)?;
        }
        require_bounded_sycc_partial_profile(
            &self.container,
            self.codestream.header_bytes(),
            self.codestream.codestream(),
            self.ends_at_eoc,
        )?;
        Ok(region)
    }

    fn render_window(
        &self,
        options: &PartialDecodeOptions,
        stop: Option<&AtomicBool>,
    ) -> Result<Image> {
        let region = self.rendered_window(options)?;
        render_bounded_sycc_window(
            self.codestream.codestream(),
            region,
            options.target_layout,
            &options.limits,
            |request| {
                self.codestream
                    .decode_with_work(request, general_part1_control(&options.limits, stop))
            },
        )
        .map(|(image, _)| image)
        .map_err(|error| self.source_place(error))
    }

    /// An error of reading the codestream, as the file's.
    fn source_place(&self, error: J2kError) -> J2kError {
        let place = self.outline.codestreams.first().copied();
        codestream_error(error, place.unwrap_or_default())
    }
}

/// `error` of a codestream in the box contents of `length` bytes at `offset`
/// of a file. The place of a source error becomes the file's, and a read past
/// the end of the box, which the headers asked for, is the file's fault.
fn codestream_error(error: J2kError, (offset, length): (u64, u64)) -> J2kError {
    match error {
        J2kError::Source {
            offset: at,
            requested,
            available,
            ..
        } if at.saturating_add(requested) > length => J2kError::TruncatedInput {
            needed: usize::try_from(requested.saturating_sub(available)).unwrap_or(usize::MAX),
            remaining: usize::try_from(available).unwrap_or(usize::MAX),
        },
        J2kError::Source {
            offset: at,
            requested,
            available,
            message,
        } => J2kError::Source {
            offset: at.saturating_add(offset),
            requested,
            available,
            message,
        },
        error => error,
    }
}

/// Open the codestream of `length` bytes at `offset` of a file.
fn open_codestream<S: codestream::source::CodestreamSource>(
    source: S,
    offset: u64,
    length: u64,
    limits: Part1SourceIndexLimits,
) -> Result<codestream::GeneralPart1Source<codestream::source::SubrangeSource<S>>> {
    let opened = codestream::source::SubrangeSource::new(source, offset, length)
        .map_err(|error| map_codestream_error(error.into()))
        .and_then(|range| {
            codestream::GeneralPart1Source::open(range, limits)
                .map_err(|error| codestream_error(map_codestream_error(error), (offset, length)))
        })?;
    // The parse that a file is inspected with refuses each Part 2 extension.
    if opened.uses_part2() {
        return Err(unsupported(
            UnsupportedFeature::MarkerSegment,
            "a codestream with Part 2 extensions is not decoded from a JP2 or JPH file",
        ));
    }
    Ok(opened)
}

/// Whether the last two bytes of `source`, which is the box contents at
/// `place`, are EOC.
fn ends_with_eoc(
    source: &dyn codestream::source::CodestreamSource,
    place: (u64, u64),
) -> Result<bool> {
    let mut last = [0_u8; 2];
    let Some(start) = place.1.checked_sub(2) else {
        return Ok(false);
    };
    source
        .read_exact_at(start, &mut last)
        .map_err(|error| codestream_error(map_codestream_error(error.into()), place))?;
    Ok(last == codestream::Marker::Eoc.code().to_be_bytes())
}

/// Check that a JPH file's codestream box holds one complete HTJ2K codestream
/// that ends with it, as [`validate_jph_codestreams`] does in memory.
fn require_whole_htj2k<S: codestream::source::CodestreamSource>(
    opened: &codestream::GeneralPart1Source<S>,
    offset: u64,
    length: u64,
    index: usize,
) -> Result<()> {
    let parsed = opened.codestream();
    if parsed.kind != codestream::CodestreamKind::Htj2k {
        return Err(J2kError::InvalidInput {
            offset: Some(offset),
            message: alloc::format!(
                "JPH contiguous codestream box {index} does not contain an HTJ2K codestream"
            ),
        });
    }
    let end = opened.end();
    if end != length {
        return Err(J2kError::InvalidInput {
            offset: Some(offset.saturating_add(end.saturating_sub(2))),
            message: alloc::format!(
                "JPH contiguous codestream box {index} must contain one complete HTJ2K codestream ending at EOC"
            ),
        });
    }
    Ok(())
}

/// The metadata boxes that [`read_source_file_metadata`] read, with their
/// contents.
pub struct SourceFileMetadata {
    outline: FileOutline,
    limits: FileMetadataLimits,
}

impl SourceFileMetadata {
    /// The boxes, as [`read_file_metadata`] gives them of the same file.
    ///
    /// # Errors
    /// None that [`read_source_file_metadata`] did not already return.
    pub fn boxes(&self) -> Result<Vec<FileMetadataBox<'_>>> {
        read_file_metadata(&self.outline.bytes, &self.limits)
            .map_err(|error| self.outline.place(error))
    }
}

/// [`read_file_metadata`] over positioned reads, passing over the codestream
/// and every other box that is not needed.
///
/// `limits` bound the file's boxes at the top level as well as those that are
/// returned, and the contents of the signature, File Type and JP2 Header boxes,
/// which are read, as well as those of the metadata boxes.
///
/// # Errors
/// As for [`read_file_metadata`], and [`J2kError::Source`] for a read that
/// fails.
pub fn read_source_file_metadata(
    source: &dyn CodestreamSource,
    limits: &FileMetadataLimits,
) -> Result<SourceFileMetadata> {
    let outline = FileOutline::read(source, limits, |box_type| {
        matches!(
            box_type,
            container::boxes::SIGNATURE
                | container::boxes::FILE_TYPE
                | container::boxes::JP2_HEADER
                | container::boxes::XML
                | container::boxes::UUID
                | container::boxes::UUID_INFO
                | container::boxes::INTELLECTUAL_PROPERTY
        )
    })?;
    let read = SourceFileMetadata {
        outline,
        limits: *limits,
    };
    read.boxes()?;
    Ok(read)
}
