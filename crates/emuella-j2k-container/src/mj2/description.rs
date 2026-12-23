//! The sample entries that say how a track's samples are coded (Part 3, 6.1,
//! pages 10 to 12).

use super::{Boxes, Fields, MJP2, VIDEO_HANDLER, at, find, full_box, refused, required};
use crate::{
    BitsPerComponentBox, BoxRecord, ColorSpecificationBox, ContainerKind, FourCc, ImageHeaderBox,
    Result, boxes, checked_slice, parse_jp2_header,
};
use alloc::boxed::Box;
use alloc::vec::Vec;

const RAW_AUDIO: FourCc = FourCc::new(*b"raw ");
const TWOS_COMPLEMENT_AUDIO: FourCc = FourCc::new(*b"twos");
const FIELD_CODING: FourCc = FourCc::new(*b"fiel");
const ORIGINAL_FORMAT: FourCc = FourCc::new(*b"orfo");
const PROFILES: FourCc = FourCc::new(*b"jp2p");
const PREFIX: FourCc = FourCc::new(*b"jp2x");
const SUBSAMPLING: FourCc = FourCc::new(*b"jsub");
const PIXEL_ASPECT_RATIO: FourCc = FourCc::new(*b"pasp");
const CLEAN_APERTURE: FourCc = FourCc::new(*b"clap");
const SAMPLING_RATE: FourCc = FourCc::new(*b"srat");

/// Bytes of a video sample entry before its boxes: 8 of any sample entry and
/// 70 of any video one (Part 12, 8.5.2, page 54, and 12.1.3, page 190).
const VIDEO_FIELDS: usize = 78;

/// Bytes of an audio sample entry before its boxes: 8 of any sample entry and
/// 20 of any audio one (Part 12, 8.5.2, page 54, and 12.2.3, page 195).
const AUDIO_FIELDS: usize = 28;

/// A sample entry of a video track.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum VideoDescription<'a> {
    /// Motion JPEG 2000 frames (`mjp2`).
    MotionJpeg2000(Box<FrameDescription<'a>>),
    /// Another format, whose samples are not read as frames.
    Other(FourCc),
}

/// What an `mjp2` sample entry says of its frames.
///
/// The width and height agree with those of the JP2 Header box. Nothing else
/// that both state is compared here, so `depth` and the resolutions are as
/// given.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct FrameDescription<'a> {
    /// Width of the frame. An image wider than 65535 has its width only in
    /// `image_header`.
    pub width: u16,
    /// Height of the frame, with both of its fields where it has two.
    pub height: u16,
    /// Pixels per inch across, a 16.16 fixed-point number, of the component
    /// with the highest resolution.
    pub horizontal_resolution: u32,
    /// Pixels per inch down, likewise.
    pub vertical_resolution: u32,
    /// What the pictures hold, as given: 0x18 is colour without alpha, 0x28
    /// greyscale without alpha, and 0x20 either with alpha.
    pub depth: u16,
    /// The contents of the JP2 Header box: child boxes that apply to each
    /// frame as they would to the image of a JP2 file.
    pub jp2_header: &'a [u8],
    /// The Image Header box in `jp2_header`.
    pub image_header: ImageHeaderBox,
    /// The Bits Per Component box in `jp2_header`.
    pub bits_per_component: Option<BitsPerComponentBox>,
    /// The first Colour Specification box in `jp2_header`.
    pub color_specification: ColorSpecificationBox,
    /// How many codestreams a frame has (`fiel`).
    pub fields: FieldCoding,
    /// How the material was scanned before it was coded (`orfo`).
    pub original_format: Option<OriginalFormat>,
    /// The JPEG 2000 profiles that the codestreams conform to (`jp2p`), as
    /// brands.
    pub profiles: Option<&'a [[u8; 4]]>,
    /// The start of each codestream (`jp2x`), which the samples leave out.
    /// Empty where codestreams are whole.
    pub prefix: &'a [u8],
    /// Where chroma samples lie (`jsub`), which takes precedence over what the
    /// codestream registers.
    pub subsampling: Option<Subsampling>,
    /// The shape of a pixel (`pasp`).
    pub pixel_aspect_ratio: Option<PixelAspectRatio>,
    /// The part of the picture to show (`clap`). Frames are not cropped to it.
    pub clean_aperture: Option<CleanAperture>,
}

/// The number of fields in each sample (Part 3, 6.1, page 12).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum FieldCoding {
    /// A sample has one codestream, of the whole frame.
    Whole,
    /// A sample has two codestreams, one for each field. The field with the
    /// top line has the extra line where the frame's height is odd.
    TwoFields(FieldOrder),
}

/// Which field of a sample comes first, in the sample and in time.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum FieldOrder {
    /// The file does not say.
    Unknown,
    /// The field that has the top line of the frame.
    TopFirst,
    /// The field that has the second line of the frame.
    BottomFirst,
}

/// How the material was scanned before it was coded (Part 3, 6.1, page 12).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum OriginalFormat {
    /// In whole frames.
    Whole,
    /// In two fields.
    TwoFields(OriginalFieldOrder),
}

/// Which line of a frame came from the earlier field.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum OriginalFieldOrder {
    /// The file does not say.
    Unknown,
    /// The top line.
    TopEarlier,
    /// The second line.
    TopLater,
}

/// Where chroma samples lie among luminance samples (Part 3, 6.1, page 12,
/// with examples in Annex C, pages 25 and 26).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct Subsampling {
    /// Luminance samples for each chroma sample across.
    pub horizontal: u8,
    /// Luminance samples for each chroma sample down.
    pub vertical: u8,
    /// Where the first chroma sample is across, as given.
    pub horizontal_offset: u8,
    /// Where the first chroma sample is down, as given.
    pub vertical_offset: u8,
}

/// The ratio of a pixel's width to its height (Part 12, 12.1.4, pages 190 and
/// 191). Neither is zero.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct PixelAspectRatio {
    pub horizontal_spacing: u32,
    pub vertical_spacing: u32,
}

impl PixelAspectRatio {
    /// Describe a pixel that is `horizontal` wide where it is `vertical` high.
    #[must_use]
    pub const fn new(horizontal: u32, vertical: u32) -> Self {
        Self {
            horizontal_spacing: horizontal,
            vertical_spacing: vertical,
        }
    }
}

/// A part of the picture, each of its measures a numerator and a denominator
/// in pixels (Part 12, 12.1.4, pages 190 and 191). The numerator of an offset can
/// be zero or below it, and everything else is from 1 to `i32::MAX`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct CleanAperture {
    pub width: [u32; 2],
    pub height: [u32; 2],
    pub horizontal_offset: (i32, u32),
    pub vertical_offset: (i32, u32),
}

impl CleanAperture {
    /// Describe a part of the picture by its width and height, and by how far
    /// its centre is to the right of and below that of the picture.
    #[must_use]
    pub const fn new(size: [[u32; 2]; 2], offset: [(i32, u32); 2]) -> Self {
        Self {
            width: size[0],
            height: size[1],
            horizontal_offset: offset[0],
            vertical_offset: offset[1],
        }
    }
}

/// A sample entry of an audio track.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum AudioDescription {
    /// Uncompressed audio in offset binary (`raw `).
    OffsetBinary(PcmDescription),
    /// Uncompressed audio in two's complement, most significant byte first
    /// (`twos`).
    TwosComplement(PcmDescription),
    /// Another format.
    Other(FourCc),
}

/// What an uncompressed audio sample entry says of its samples, as given.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct PcmDescription {
    /// Channels, whose samples are interleaved.
    pub channels: u16,
    /// Bits in the sample of one channel.
    pub bits_per_sample: u16,
    /// Samples per second, a 16.16 fixed-point number, as the entry's own field
    /// states it. This field cannot hold a rate above 65535.
    pub sample_rate: u32,
    /// Whole samples per second, as an `srat` box in the entry states them.
    /// Where the box is there, Part 12 makes this the rate. The box is newer
    /// than Part 3, so an older reader knows `sample_rate` alone.
    pub sampling_rate: Option<u32>,
}

/// A sample entry that has been found and not yet read.
pub(super) struct Entry {
    record: BoxRecord,
    data_reference: u16,
    /// The version of the Sample Description box that it is in.
    list_version: u8,
}

/// The sample entries of a Sample Description box (Part 12, 8.5.2, pages 53
/// to 55).
pub(super) fn entries(input: &[u8], list: &BoxRecord) -> Result<Vec<Entry>> {
    let (list_version, _, mut fields) = full_box(input, list, 1)?;
    let count = fields.u32()?;
    let mut boxes = Boxes::after(input, list, 8)?;
    let mut entries = Vec::new();
    for _ in 0..count {
        let record = boxes.expect_next()?;
        let mut fields = Fields::of(input, &record)?;
        fields.take::<6>()?;
        entries.push(Entry {
            data_reference: fields.u16()?,
            record,
            list_version,
        });
    }
    Ok(entries)
}

impl Entry {
    pub(super) fn record(&self) -> &BoxRecord {
        &self.record
    }

    pub(super) fn format(&self) -> FourCc {
        self.record.box_type
    }

    pub(super) fn data_reference(&self) -> u16 {
        self.data_reference
    }

    /// Whether a track with this handler and entry has samples to be read.
    pub(super) fn is_read(&self, handler: FourCc) -> bool {
        if handler == VIDEO_HANDLER {
            self.format() == MJP2
        } else {
            matches!(self.format(), RAW_AUDIO | TWOS_COMPLEMENT_AUDIO)
        }
    }

    pub(super) fn video<'a>(&self, input: &'a [u8]) -> Result<VideoDescription<'a>> {
        if self.format() != MJP2 {
            return Ok(VideoDescription::Other(self.format()));
        }
        let record = &self.record;
        let mut fields = Fields::of(input, record)?;
        fields.take::<24>()?;
        let width = fields.u16()?;
        let height = fields.u16()?;
        let horizontal_resolution = fields.u32()?;
        let vertical_resolution = fields.u32()?;
        fields.take::<4>()?;
        let frames = fields.u16()?;
        if frames != 1 {
            return Err(refused(
                record,
                "a sample of more than one frame is not read",
            ));
        }
        // The compressor's name, which is for display.
        fields.take::<32>()?;
        let depth = fields.u16()?;
        fields.take::<2>()?;

        let [
            header,
            field_coding,
            original_format,
            profiles,
            prefix,
            subsampling,
            pixel_aspect_ratio,
            clean_aperture,
        ] = find(
            Boxes::after(input, record, VIDEO_FIELDS)?,
            [
                boxes::JP2_HEADER,
                FIELD_CODING,
                ORIGINAL_FORMAT,
                PROFILES,
                PREFIX,
                SUBSAMPLING,
                PIXEL_ASPECT_RATIO,
                CLEAN_APERTURE,
            ],
        )?;
        let header = required(header, record, boxes::JP2_HEADER)?;
        let parsed = parse_jp2_header(ContainerKind::Jp2, input, &header)?;
        let agree = |field: u16, image: u32| {
            // A 16-bit field cannot hold the size of a larger image.
            u16::try_from(image).map_or(true, |image| image == field)
        };
        if !agree(width, parsed.image_header.width) || !agree(height, parsed.image_header.height) {
            return Err(at(
                record,
                "the sample entry and its image header box state different sizes",
            ));
        }
        let color_specification = parsed
            .color_specification
            .ok_or_else(|| at(&header, "the JP2 header box has no colour specification"))?;
        Ok(VideoDescription::MotionJpeg2000(Box::new(
            FrameDescription {
                width,
                height,
                horizontal_resolution,
                vertical_resolution,
                depth,
                jp2_header: checked_slice(input, header.data_offset, header.data_len)?,
                image_header: parsed.image_header,
                bits_per_component: parsed.bits_per_component,
                color_specification,
                fields: field_coding
                    .map_or(Ok(FieldCoding::Whole), |record| field_order(input, &record))?,
                original_format: original_format
                    .map(|record| original_field_order(input, &record))
                    .transpose()?,
                profiles: profiles
                    .map(|record| profile_list(input, &record))
                    .transpose()?,
                prefix: prefix.map_or(Ok(&[][..]), |record| {
                    checked_slice(input, record.data_offset, record.data_len)
                })?,
                subsampling: subsampling
                    .map(|record| read_subsampling(input, &record))
                    .transpose()?,
                pixel_aspect_ratio: pixel_aspect_ratio
                    .map(|record| read_pixel_aspect_ratio(input, &record))
                    .transpose()?,
                clean_aperture: clean_aperture
                    .map(|record| read_clean_aperture(input, &record))
                    .transpose()?,
            },
        )))
    }

    /// Reads an audio sample entry (Part 12, 12.2.3, pages 195 to 197).
    pub(super) fn audio(&self, input: &[u8]) -> Result<AudioDescription> {
        let format = self.format();
        if !matches!(format, RAW_AUDIO | TWOS_COMPLEMENT_AUDIO) {
            return Ok(AudioDescription::Other(format));
        }
        if self.list_version != 0 {
            return Err(refused(
                &self.record,
                "audio in version 1 of the sample description box is not read",
            ));
        }
        let mut fields = Fields::of(input, &self.record)?;
        fields.take::<16>()?;
        let channels = fields.u16()?;
        let bits_per_sample = fields.u16()?;
        fields.take::<4>()?;
        let sample_rate = fields.u32()?;
        let [sampling_rate] = find(
            Boxes::after(input, &self.record, AUDIO_FIELDS)?,
            [SAMPLING_RATE],
        )?;
        let sampling_rate = sampling_rate
            .map(|record| {
                let (_, _, mut fields) = full_box(input, &record, 0)?;
                match fields.u32()? {
                    0 => Err(at(&record, "a sampling rate must not be zero")),
                    rate => Ok(rate),
                }
            })
            .transpose()?;
        let description = PcmDescription {
            channels,
            bits_per_sample,
            sample_rate,
            sampling_rate,
        };
        Ok(if format == RAW_AUDIO {
            AudioDescription::OffsetBinary(description)
        } else {
            AudioDescription::TwosComplement(description)
        })
    }
}

fn field_order(input: &[u8], record: &BoxRecord) -> Result<FieldCoding> {
    let mut fields = Fields::of(input, record)?;
    Ok(match (fields.u8()?, fields.u8()?) {
        // The order says something only of two fields.
        (1, _) => FieldCoding::Whole,
        (2, 0) => FieldCoding::TwoFields(FieldOrder::Unknown),
        (2, 1) => FieldCoding::TwoFields(FieldOrder::TopFirst),
        (2, 6) => FieldCoding::TwoFields(FieldOrder::BottomFirst),
        _ => return Err(at(record, "undefined field count or order")),
    })
}

fn original_field_order(input: &[u8], record: &BoxRecord) -> Result<OriginalFormat> {
    let mut fields = Fields::of(input, record)?;
    Ok(match (fields.u8()?, fields.u8()?) {
        (1, _) => OriginalFormat::Whole,
        (2, 0) => OriginalFormat::TwoFields(OriginalFieldOrder::Unknown),
        (2, 11) => OriginalFormat::TwoFields(OriginalFieldOrder::TopEarlier),
        (2, 16) => OriginalFormat::TwoFields(OriginalFieldOrder::TopLater),
        _ => return Err(at(record, "undefined field count or order")),
    })
}

fn profile_list<'a>(input: &'a [u8], record: &BoxRecord) -> Result<&'a [[u8; 4]]> {
    let (_, _, fields) = full_box(input, record, 0)?;
    match fields.bytes.as_chunks() {
        (brands, []) => Ok(brands),
        _ => Err(at(record, "a profile must have four bytes")),
    }
}

fn read_subsampling(input: &[u8], record: &BoxRecord) -> Result<Subsampling> {
    let mut fields = Fields::of(input, record)?;
    let [horizontal, vertical, horizontal_offset, vertical_offset] = fields.take()?;
    if horizontal == 0 || vertical == 0 {
        return Err(at(record, "a subsampling factor must not be zero"));
    }
    Ok(Subsampling {
        horizontal,
        vertical,
        horizontal_offset,
        vertical_offset,
    })
}

fn read_pixel_aspect_ratio(input: &[u8], record: &BoxRecord) -> Result<PixelAspectRatio> {
    let mut fields = Fields::of(input, record)?;
    let [horizontal_spacing, vertical_spacing] = [fields.u32()?, fields.u32()?];
    if horizontal_spacing == 0 || vertical_spacing == 0 {
        return Err(at(record, "a pixel's sides must not be zero"));
    }
    Ok(PixelAspectRatio {
        horizontal_spacing,
        vertical_spacing,
    })
}

/// The eight fields are signed, and only the numerator of an offset may be zero
/// or below it.
fn read_clean_aperture(input: &[u8], record: &BoxRecord) -> Result<CleanAperture> {
    let mut fields = Fields::of(input, record)?;
    let positive = |fields: &mut Fields<'_>| {
        u32::try_from(fields.i32()?)
            .ok()
            .filter(|&value| value != 0)
            .ok_or_else(|| at(record, "a size or a denominator must be above zero"))
    };
    Ok(CleanAperture {
        width: [positive(&mut fields)?, positive(&mut fields)?],
        height: [positive(&mut fields)?, positive(&mut fields)?],
        horizontal_offset: (fields.i32()?, positive(&mut fields)?),
        vertical_offset: (fields.i32()?, positive(&mut fields)?),
    })
}
