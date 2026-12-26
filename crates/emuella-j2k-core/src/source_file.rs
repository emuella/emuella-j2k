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

/// Make room for one more item of `items`.
fn reserve_one<T>(items: &mut Vec<T>) -> Result<()> {
    items.try_reserve(1).map_err(|_| allocation_failed())
}

/// Refuse `boxes` of them where `limits` admit fewer.
fn check_boxes(boxes: usize, limits: &FileMetadataLimits) -> Result<()> {
    if boxes <= limits.max_boxes {
        return Ok(());
    }
    Err(J2kError::LimitExceeded {
        limit: FILE_BOXES,
        requested: boxes as u64,
        maximum: limits.max_boxes as u64,
    })
}

/// Bytes of the header of a box in an outline.
const OUTLINE_HEADER: usize = 8;

/// Where a box of an outline is.
struct OutlineBox {
    /// Its offset in the outline.
    start: usize,
    /// The file's offsets of the box and of its contents.
    header: u64,
    contents: u64,
    box_type: container::FourCc,
}

/// The boxes that `contents` of a superbox begin with, counted to one past
/// `room`. The count stops at a malformed box, which the parser refuses.
fn children(mut contents: &[u8], room: usize) -> usize {
    let mut count = 0;
    while count <= room
        && let Some((&[l0, l1, l2, l3, ..], rest)) = contents.split_first_chunk::<8>()
    {
        count += 1;
        let length = match u32::from_be_bytes([l0, l1, l2, l3]) {
            1 => rest
                .first_chunk()
                .map_or(0, |length| u64::from_be_bytes(*length)),
            length => u64::from(length),
        };
        let after = usize::try_from(length)
            .ok()
            .filter(|length| *length >= 8)
            .and_then(|length| contents.get(length..));
        let Some(after) = after else { break };
        contents = after;
    }
    count
}

/// The boxes of a file whose other contents are left in its source.
struct FileOutline {
    /// The boxes in the order of the file. Those passed over are empty.
    bytes: Vec<u8>,
    /// What `bytes` holds, in its order.
    boxes: Vec<OutlineBox>,
    /// Offset and length of the contents of each contiguous codestream box.
    codestreams: Vec<(u64, u64)>,
}

impl FileOutline {
    /// Walk the top-level boxes of `source`, then read the contents of those
    /// that `keep` selects.
    ///
    /// Memory holds an [`OutlineBox`] of 32 bytes for each box, in a vector that
    /// has room for at most twice as many, and then the outline, reserved once
    /// at its length: 8 bytes for each box and the contents that are kept. The
    /// place of a codestream takes 16 bytes more, in a vector of the same kind.
    ///
    /// The container parser keeps a record of each box within the JP2 Header
    /// box and of each compatible brand of the File Type box, so those count
    /// as boxes here, before the parser sees them.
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
            boxes: Vec::new(),
            codestreams: Vec::new(),
        };
        let truncated = |needed: u64, remaining: u64| J2kError::TruncatedInput {
            needed: usize::try_from(needed.saturating_sub(remaining)).unwrap_or(usize::MAX),
            remaining: usize::try_from(remaining).unwrap_or(usize::MAX),
        };
        let (mut offset, mut kept) = (0_u64, 0_u64);
        let (mut length, mut counted) = (0_usize, 0_usize);
        while offset < end {
            let remaining = end - offset;
            counted += 1;
            check_boxes(counted, limits)?;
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
                reserve_one(&mut outline.codestreams)?;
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
            reserve_one(&mut outline.boxes)?;
            outline.boxes.push(OutlineBox {
                start: length,
                header: offset,
                contents: data_offset,
                box_type,
            });
            length = usize::try_from(stored)
                .ok()
                .and_then(|stored| stored.checked_add(OUTLINE_HEADER))
                .filter(|stored| u32::try_from(*stored).is_ok())
                .and_then(|stored| length.checked_add(stored))
                .ok_or_else(outline_overflow)?;
            offset += total_len;
        }
        let bytes = &mut outline.bytes;
        bytes
            .try_reserve_exact(length)
            .map_err(|_| allocation_of(length))?;
        let ends = outline.boxes.iter().skip(1).map(|next| next.start);
        for (entry, end) in outline.boxes.iter().zip(ends.chain([length])) {
            // Fits, as the walk checked.
            let boxed = (end - entry.start) as u32;
            bytes.extend_from_slice(&boxed.to_be_bytes());
            bytes.extend_from_slice(&entry.box_type.as_bytes());
            bytes.resize(end, 0);
            let contents = &mut bytes[entry.start + OUTLINE_HEADER..];
            if contents.is_empty() {
                continue;
            }
            source
                .read_exact_at(entry.contents, contents)
                .map_err(source_error)?;
            let room = limits.max_boxes - counted;
            counted += match entry.box_type {
                // The brand and its version come first (I.5.2).
                container::boxes::FILE_TYPE => (contents.len() / 4).saturating_sub(2),
                container::boxes::JP2_HEADER => children(contents, room),
                _ => 0,
            };
            check_boxes(counted, limits)?;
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
                    .boxes
                    .partition_point(|entry| entry.start as u64 <= offset);
                let offset = match after.checked_sub(1).map(|index| &self.boxes[index]) {
                    Some(entry) => {
                        let within = offset - entry.start as u64;
                        match within.checked_sub(OUTLINE_HEADER as u64) {
                            Some(within) => entry.contents + within,
                            None => entry.header + within,
                        }
                    }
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
    /// The most boxes, and the most bytes in the contents of those that are
    /// read whole: the signature, File Type and JP2 Header boxes.
    ///
    /// [`FileMetadataLimits::max_boxes`] counts the boxes at the top level of
    /// the file, those directly within the JP2 Header box and the compatible
    /// brands of the File Type box, all together. Each takes up to 240 bytes
    /// of memory besides its contents while the file is open, and up to 400
    /// while it is being opened. The contents that are read take up to twice
    /// their length, and four bytes more for each component that the Image
    /// Header box states, of which there are at most 16,384.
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
            Err(error @ J2kError::AllocationFailed { .. }) => return Err(error),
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
            )?),
            container: Some(container_info(&container, &outline.bytes)?),
            support,
            records: Vec::new(),
        };
        Ok(Self {
            outline,
            container,
            metadata,
            codestream,
        })
    }

    /// The immutable source of the whole file, for example for its read
    /// metrics.
    pub fn source(&self) -> &S {
        self.codestream.source().inner()
    }

    /// The codestream that requests are served from, and the offset and length
    /// of the contents of each contiguous codestream box.
    #[allow(clippy::type_complexity)]
    pub(crate) fn into_codestream(
        self,
    ) -> (
        codestream::GeneralPart1Source<codestream::source::SubrangeSource<S>>,
        Vec<(u64, u64)>,
    ) {
        (self.codestream, self.outline.codestreams)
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

    /// Describe the image and each channel of [`Self::decode_rendered`]
    /// without further source reads or pixel reconstruction.
    ///
    /// # Errors
    /// As for [`Self::rendered_shape`]. Packet or palette-index errors
    /// can still arise during decode.
    pub fn rendered_description(&self, options: &DecodeOptions) -> Result<RenderedDescription> {
        self.presentation(options)?
            .description(options.target_layout)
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

    /// Render a part of the image as [`decode_rendered_partial`] does, reading
    /// the payloads of the tiles that the part needs.
    ///
    /// # Errors
    /// As for [`decode_rendered_partial`], and [`J2kError::Source`] for a read
    /// that fails.
    pub fn decode_rendered_partial(&self, options: &PartialDecodeOptions) -> Result<Image> {
        self.render_part(options, None)
    }

    /// [`Self::decode_rendered_partial`] that stops with
    /// [`J2kError::Cancelled`] once `stop` is found set. The flag is checked
    /// before each tile and each code-block, and once more before the colours
    /// are converted.
    ///
    /// # Errors
    /// [`J2kError::Cancelled`], and otherwise as for
    /// [`Self::decode_rendered_partial`].
    pub fn decode_rendered_partial_with_stop(
        &self,
        options: &PartialDecodeOptions,
        stop: &AtomicBool,
    ) -> Result<Image> {
        self.render_part(options, Some(stop))
    }

    /// The image description that [`Self::decode_rendered_partial`] returns for
    /// `options`, without source reads.
    ///
    /// # Errors
    /// As for [`decode_rendered_partial_info`].
    pub fn rendered_partial_info(&self, options: &PartialDecodeOptions) -> Result<ImageInfo> {
        self.partial_presentation(options)?.info()
    }

    /// Describe the image and each channel of [`Self::decode_rendered_partial`]
    /// without further source reads or pixel reconstruction.
    ///
    /// # Errors
    /// As for [`Self::rendered_partial_info`]. Packet or palette-index errors
    /// can still arise during decode.
    pub fn rendered_partial_description(
        &self,
        options: &PartialDecodeOptions,
    ) -> Result<RenderedDescription> {
        self.partial_presentation(options)?.description()
    }

    /// Bytes of tile plans and decode storage the decoder keeps for later
    /// requests, as [`SourceDecoder::retained_bytes`] counts them and with the
    /// same bound, [`SourceDecoder::MAX_RETAINED_BYTES`].
    pub fn retained_bytes(&self) -> u64 {
        let (plans, storage) = self.codestream.retained_bytes();
        plans.saturating_add(storage)
    }

    /// Release every kept tile plan and all kept decode storage. Later
    /// requests plan and allocate afresh, with the same results.
    pub fn release_retained(&self) {
        self.codestream.release_retained();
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
        decode_general_source_plan(&self.codestream, plan, options, stop)
            .map(|(image, _)| image)
            .map_err(|error| self.source_place(error))
    }

    fn partial_presentation(
        &self,
        options: &PartialDecodeOptions,
    ) -> Result<general_presentation::PartialPlan<'_>> {
        // The checks of the request that `decode_rendered_partial` makes.
        refuse_rendered_codestream_domain(options)?;
        if let Some(maximum) = options.limits.lowered_max_output_samples()? {
            let parsed = self.codestream.codestream();
            check_partial_output_samples(parsed, options, DecodeMode::Rendered, maximum)?;
        }
        refuse_rendered_partial_selection(options)?;
        general_presentation::PartialPlan::for_file(
            &self.outline.bytes,
            &self.container,
            &self.codestream,
            options,
        )
    }

    fn render_part(
        &self,
        options: &PartialDecodeOptions,
        stop: Option<&AtomicBool>,
    ) -> Result<Image> {
        self.partial_presentation(options)?
            .render(stop, |request, control| {
                self.codestream.decode_with_work(request, control)
            })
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
pub(crate) fn codestream_error(error: J2kError, (offset, length): (u64, u64)) -> J2kError {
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
/// [`FileMetadataLimits::max_boxes`] counts every box at the top level of the
/// file and directly within its JP2 Header box, whether or not it is returned,
/// and the compatible brands of the File Type box, all together. `max_bytes`
/// counts the contents of the signature, File Type and JP2 Header boxes, which
/// are read, with those of the metadata boxes. Each that `max_boxes` counts
/// takes up to 400 bytes of memory besides its contents while the file is read,
/// and up to 110 in the result.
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

/// The ICC profiles that [`read_source_file_icc_profiles`] read, with their
/// bytes.
pub struct SourceFileIccProfiles {
    outline: FileOutline,
    limits: FileMetadataLimits,
}

impl SourceFileIccProfiles {
    /// The profiles, as [`read_file_icc_profiles`] gives them of the same file.
    ///
    /// # Errors
    /// None that [`read_source_file_icc_profiles`] did not already return.
    pub fn profiles(&self) -> Result<Vec<FileIccProfile<'_>>> {
        read_file_icc_profiles(&self.outline.bytes, &self.limits)
            .map_err(|error| self.outline.place(error))
    }
}

/// [`read_file_icc_profiles`] over positioned reads, passing over the codestream
/// and every other box that is not needed.
///
/// [`FileMetadataLimits`] counts what [`read_source_file_metadata`] counts, but
/// for the contents of the metadata boxes at the top level of the file, which are
/// passed over. So `max_bytes` bounds the contents of the signature, File Type and
/// JP2 Header boxes together.
///
/// # Errors
/// As for [`read_file_icc_profiles`], and [`J2kError::Source`] for a read that
/// fails.
pub fn read_source_file_icc_profiles(
    source: &dyn CodestreamSource,
    limits: &FileMetadataLimits,
) -> Result<SourceFileIccProfiles> {
    let outline = FileOutline::read(source, limits, |box_type| {
        matches!(
            box_type,
            container::boxes::SIGNATURE
                | container::boxes::FILE_TYPE
                | container::boxes::JP2_HEADER
        )
    })?;
    let read = SourceFileIccProfiles {
        outline,
        limits: *limits,
    };
    read.profiles()?;
    Ok(read)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_outline_of_many_boxes_reserves_what_it_holds() {
        const BOXES: usize = 5_000;
        let mut file = Vec::new();
        for index in 0..BOXES {
            let contents = &[7_u8; 3][..index % 4];
            file.extend_from_slice(&(contents.len() as u32 + 8).to_be_bytes());
            file.extend_from_slice(if index % 2 == 0 { b"xml " } else { b"free" });
            file.extend_from_slice(contents);
        }
        let limits = FileMetadataLimits::default().with_max_boxes(BOXES);
        let source = SliceSource::new(&file);
        let outline =
            FileOutline::read(&source, &limits, |kind| kind == container::boxes::XML).unwrap();
        // Two bytes in the third box of each four, and none in the first.
        assert_eq!(outline.bytes.len(), 8 * BOXES + 2 * (BOXES / 4));
        assert_eq!(outline.bytes.capacity(), outline.bytes.len());
        assert_eq!(outline.boxes.len(), BOXES);
        assert!(outline.boxes.capacity() <= 2 * BOXES);

        // `SourceFileLimits::boxes` states what a box takes: this outline, and
        // the records that the container parser keeps, each in a vector with
        // room for at most twice as many. A box within the JP2 Header box has
        // the same records and no place in the outline.
        let outline = 8 + 2 * size_of::<OutlineBox>();
        let record = 2 * size_of::<container::BoxRecord>();
        let metadata = 2 * size_of::<container::MetadataBox>();
        let codestream = 2 * (size_of::<(u64, u64)>() + size_of::<container::CodestreamBox>());
        assert!(outline + record + metadata.max(codestream) <= 240);
    }
}
