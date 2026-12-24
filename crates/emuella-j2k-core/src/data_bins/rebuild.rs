//! A codestream or a file made of the data-bins that a client holds.
//!
//! The codestream is the codestream crate's work. Here are the boxes around
//! it: those of the metadata-bins, with what each placeholder stands for in
//! its place (ISO/IEC 15444-9:2023 A.3.6).

use super::metadata::holds_boxes;
use crate::*;
use alloc::vec::Vec;
use codestream::{CodestreamRebuild, DataBin, DataBinForm, HeldDataBin, RebuildError};
use container::FourCc;

/// Limits on what [`rebuild_codestream`] and [`rebuild_file`] write and on
/// their work, which a few bytes of headers may make large.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct DataBinRebuildLimits {
    /// The most header bytes, markers and tile-parts of the codestream.
    pub codestream: Part1SourceIndexLimits,
    /// The most bytes written, and the most copied of the metadata-bins.
    /// Defaults to 256 MiB.
    pub max_bytes: u64,
    /// The most packets of the codestream, whether they are held or not. A
    /// resolution of a tile-component counts as one at least. Defaults to
    /// 2<sup>25</sup>.
    pub max_packets: u64,
    /// The most bytes of packet state for all tiles that have packets, which
    /// is set up for one tile at a time. Defaults to 8 GiB.
    pub max_packet_state: u64,
    /// The most boxes read, placeholders among them. A box counts again each
    /// time that it is read, and whether or not it is then left out. Defaults
    /// to 65536.
    pub max_boxes: usize,
}

impl DataBinRebuildLimits {
    /// Returns these limits with `codestream` replaced.
    #[must_use]
    pub const fn with_codestream(mut self, codestream: Part1SourceIndexLimits) -> Self {
        self.codestream = codestream;
        self
    }

    /// Returns these limits with `max_bytes` replaced.
    #[must_use]
    pub const fn with_max_bytes(mut self, max_bytes: u64) -> Self {
        self.max_bytes = max_bytes;
        self
    }

    /// Returns these limits with `max_packets` replaced.
    #[must_use]
    pub const fn with_max_packets(mut self, max_packets: u64) -> Self {
        self.max_packets = max_packets;
        self
    }

    /// Returns these limits with `max_packet_state` replaced.
    #[must_use]
    pub const fn with_max_packet_state(mut self, max_packet_state: u64) -> Self {
        self.max_packet_state = max_packet_state;
        self
    }

    /// Returns these limits with `max_boxes` replaced.
    #[must_use]
    pub const fn with_max_boxes(mut self, max_boxes: usize) -> Self {
        self.max_boxes = max_boxes;
        self
    }
}

impl Default for DataBinRebuildLimits {
    fn default() -> Self {
        Self {
            codestream: Part1SourceIndexLimits::default(),
            max_bytes: 1 << 28,
            max_packets: 1 << 25,
            max_packet_state: 1 << 33,
            max_boxes: 1 << 16,
        }
    }
}

/// A codestream or a file made of data-bins, and how much of the original it
/// has.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct RebuiltImage {
    /// The codestream or the file.
    pub bytes: Vec<u8>,
    /// How many packets were held whole and are in it.
    pub packets: u64,
    /// How many were not, and are written as empty. Of a tile without its
    /// header, they are those that the main header alone would give it.
    pub absent_packets: u64,
    /// How many tiles have none of their packets because their own headers
    /// were not held. They decode as tiles without any data.
    pub absent_tile_headers: u32,
    /// How many boxes, of those that the metadata-bins held name, were left
    /// out: their contents were not held whole, or tell of places in the
    /// original file.
    pub absent_boxes: u64,
}

impl RebuiltImage {
    /// Whether it has every packet and box of the original.
    #[must_use]
    pub const fn is_complete(&self) -> bool {
        self.absent_packets == 0 && self.absent_tile_headers == 0 && self.absent_boxes == 0
    }
}

/// What became of a client's data-bins.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum DataBinRebuild {
    /// A codestream or a file that a decoder reads.
    Rebuilt(RebuiltImage),
    /// Nothing can be made until more of this data-bin comes.
    Waiting(DataBin),
}

/// Make a codestream of the data-bins that a client holds.
///
/// `held` gives what the client has of a data-bin: its first bytes, up to the
/// first that has not come, and whether that is all of it. `None` is the same
/// as no bytes. `form` says which data-bins have the packets.
///
/// Every packet that is held whole is copied. The others are written as empty
/// packets, by which the decoder gives the picture of the packets held, and
/// [`RebuiltImage`] tells how many there are. More data gives a better picture
/// and never another one. Nothing is concealed: data-bins that cannot be those
/// of any codestream are refused, as damage is in a decode. The header of a tile
/// may replace COD and QCD of the main header, though not SIZ. So where those
/// two do not agree with the rest, the answer is [`DataBinRebuild::Waiting`]
/// until the header of every tile is held.
///
/// The codestream has the original's coding, but neither its tile-parts nor
/// its order of packets where a server removed POC.
///
/// ```
/// use emuella_j2k_core::{
///     DataBin, DataBinForm, DataBinIndex, DataBinRebuild, DataBinRebuildLimits,
///     GeneralEncodeComponent, GeneralEncodeImage, GeneralEncodeOptions, HeldDataBin,
///     SliceSource, encode_general, rebuild_codestream,
/// };
///
/// let component = GeneralEncodeComponent::new(8, false, &[1, 2, 3, 4], 2);
/// let image = GeneralEncodeImage::new(2, 2, core::slice::from_ref(&component));
/// let codestream = encode_general(&image, &GeneralEncodeOptions::default())?;
///
/// // A client that has the two header data-bins and no packet.
/// let index = DataBinIndex::open(SliceSource::new(&codestream))?;
/// let mut main = vec![0; index.length(DataBin::MainHeader).unwrap() as usize];
/// assert!(index.read(DataBin::MainHeader, 0, &mut main)?);
/// let held = |bin| match bin {
///     DataBin::MainHeader => Some(HeldDataBin::new(&main[..], true)),
///     DataBin::TileHeader(0) => Some(HeldDataBin::new(&[], true)),
///     _ => None,
/// };
/// let limits = DataBinRebuildLimits::default();
/// let rebuilt = rebuild_codestream(&held, DataBinForm::Precincts, &limits)?;
/// let DataBinRebuild::Rebuilt(image) = rebuilt else {
///     panic!("the main header is held");
/// };
/// assert_eq!(image.packets, 0);
/// assert!(image.absent_packets > 0);
/// # Ok::<(), emuella_j2k_core::J2kError>(())
/// ```
///
/// # Errors
/// [`J2kError::InvalidInput`] or [`J2kError::TruncatedInput`] for data-bins
/// that are damaged. [`J2kError::Unsupported`] for a codestream that the
/// general decoder does not read, and for one of several tiles with PPM and
/// without TLM, whose packet headers have no known tile.
/// [`J2kError::LimitExceeded`] for `limits`.
pub fn rebuild_codestream<'a>(
    held: &dyn Fn(DataBin) -> Option<HeldDataBin<'a>>,
    form: DataBinForm,
    limits: &DataBinRebuildLimits,
) -> Result<DataBinRebuild> {
    let limits = codestream::RebuildLimits::new(
        limits.codestream,
        limits.max_bytes,
        limits.max_packets,
        limits.max_packet_state,
    );
    match codestream::rebuild_codestream(held, form, &limits) {
        Ok(CodestreamRebuild::Rebuilt(rebuilt)) => Ok(DataBinRebuild::Rebuilt(RebuiltImage {
            bytes: rebuilt.bytes,
            packets: rebuilt.packets,
            absent_packets: rebuilt.absent_packets,
            absent_tile_headers: rebuilt.absent_tile_headers,
            absent_boxes: 0,
        })),
        Ok(CodestreamRebuild::Waiting(bin)) => Ok(DataBinRebuild::Waiting(bin)),
        Err(RebuildError::Codestream(error)) => Err(map_codestream_error(error)),
        Err(RebuildError::Limit {
            limit,
            requested,
            maximum,
        }) => Err(J2kError::LimitExceeded {
            limit,
            requested,
            maximum,
        }),
        Ok(_) | Err(_) => Err(invalid("a rebuilding ended in an unknown way")),
    }
}

/// Make the file that a client's data-bins are of, or its codestream where the
/// file is a raw one.
///
/// The codestream is as [`rebuild_codestream`] gives it. The boxes around it
/// are those of the metadata-bins, with each placeholder replaced by what it
/// stands for. A box that a picture needs is waited for: the signature, File
/// Type, JP2 Header, Reader Requirements, Codestream Header, Compositing Layer
/// Header, Composition and Compositing Layer Extensions boxes, but not a
/// colour specification after the first one, which governs. Any other box that
/// is not held whole is left out and counted, and so are the boxes that tell
/// of places in the original file, which would now be false.
///
/// # Errors
/// As for [`rebuild_codestream`], and [`J2kError::Unsupported`] for a file
/// with any number of codestreams but one.
pub fn rebuild_file<'a>(
    held: &dyn Fn(DataBin) -> Option<HeldDataBin<'a>>,
    form: DataBinForm,
    limits: &DataBinRebuildLimits,
) -> Result<DataBinRebuild> {
    let root = match held(DataBin::Metadata(0)) {
        Some(root) if root.complete => root.bytes,
        _ => return Ok(DataBinRebuild::Waiting(DataBin::Metadata(0))),
    };
    if root.is_empty() {
        return rebuild_codestream(held, form, limits);
    }
    let mut file = File {
        held,
        limits,
        bytes: Vec::new(),
        copied: 0,
        boxes: 0,
        absent: 0,
        codestreams: 0,
        streamed: None,
    };
    if !file.are_boxes(root)? {
        return Err(no_boxes());
    }
    if let Some(missing) = file.put_boxes(root, Place::File, Level::Bin, 0)? {
        return match missing {
            Missing::Bin(bin) => Ok(DataBinRebuild::Waiting(DataBin::Metadata(bin))),
            Missing::Moved => Err(unsupported(
                UnsupportedFeature::ContainerBox,
                "a box that the picture needs is somewhere else in the original file",
            )),
        };
    }
    if file.codestreams != 1 {
        return Err(unsupported(
            UnsupportedFeature::ContainerBox,
            "a file is made of data-bins only where it has one codestream",
        ));
    }
    let mut image = RebuiltImage {
        bytes: Vec::new(),
        packets: 0,
        absent_packets: 0,
        absent_tile_headers: 0,
        absent_boxes: file.absent,
    };
    if let Some(at) = file.streamed {
        // The longer header, and the room that the boxes leave.
        let boxes = file.bytes.len() as u64 + 16;
        let rest = limits.with_max_bytes(limits.max_bytes.saturating_sub(boxes));
        match rebuild_codestream(held, form, &rest)? {
            DataBinRebuild::Waiting(bin) => return Ok(DataBinRebuild::Waiting(bin)),
            DataBinRebuild::Rebuilt(codestream) => {
                let after = file.bytes.split_off(at);
                let length = codestream.bytes.len() as u64;
                put_header(
                    &mut file.bytes,
                    container::boxes::CONTIGUOUS_CODESTREAM,
                    length,
                    false,
                );
                file.bytes
                    .try_reserve_exact(codestream.bytes.len() + after.len())
                    .map_err(|_| invalid("a file is too long for this platform"))?;
                file.bytes.extend_from_slice(&codestream.bytes);
                file.bytes.extend_from_slice(&after);
                image.packets = codestream.packets;
                image.absent_packets = codestream.absent_packets;
                image.absent_tile_headers = codestream.absent_tile_headers;
            }
        }
    }
    image.bytes = file.bytes;
    Ok(DataBinRebuild::Rebuilt(image))
}

/// How deep boxes may be in boxes, which a placeholder may make endless.
const MAX_DEPTH: usize = 32;

/// Where a box is, by which its absence is judged.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Place {
    /// At the top level of the file.
    File,
    /// Immediately in a box that has the colour specifications of an image.
    Colours,
    Other,
}

/// Which boxes a run of boxes is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Level {
    /// The top level of a metadata-bin, where alone a placeholder may be
    /// (A.3.6.2).
    Bin,
    /// In a box whose contents are in the same metadata-bin.
    Inline,
}

/// Why a box cannot be written.
#[derive(Debug, Clone, Copy)]
enum Missing {
    /// More of this metadata-bin has to come.
    Bin(u64),
    /// Its contents are elsewhere in the original file.
    Moved,
}

/// The box type and length that a header gives.
#[derive(Debug, Clone, Copy)]
struct Header {
    box_type: FourCc,
    long: bool,
    /// The bytes of the contents, unless they run to the end of the file.
    contents: Option<u64>,
}

impl Header {
    /// The header at the start of `bytes`.
    fn read(bytes: &[u8]) -> Option<Self> {
        let (length, rest) = bytes.split_first_chunk::<4>()?;
        let (box_type, rest) = rest.split_first_chunk::<4>()?;
        let (long, contents) = match u32::from_be_bytes(*length) {
            0 => (false, None),
            1 => {
                let length = u64::from_be_bytes(*rest.first_chunk::<8>()?);
                (true, Some(length.checked_sub(16)?))
            }
            length => (false, Some(u64::from(length).checked_sub(8)?)),
        };
        Some(Self {
            box_type: FourCc::new(*box_type),
            long,
            contents,
        })
    }

    const fn len(&self) -> usize {
        if self.long { 16 } else { 8 }
    }

    /// The box at the start of `bytes`: its header, its contents and what
    /// follows it.
    fn split(bytes: &[u8]) -> Option<(Self, &[u8], &[u8])> {
        let header = Self::read(bytes)?;
        let bytes = &bytes[header.len()..];
        let length = match header.contents {
            None => bytes.len(),
            Some(length) => usize::try_from(length).ok()?,
        };
        let (contents, rest) = bytes.split_at_checked(length)?;
        Some((header, contents, rest))
    }
}

/// Write the header of a box with this many bytes of contents.
fn put_header(bytes: &mut Vec<u8>, box_type: FourCc, contents: u64, long: bool) {
    let short = (contents + 8).try_into().ok().filter(|_| !long);
    bytes.extend_from_slice(&short.unwrap_or(1_u32).to_be_bytes());
    bytes.extend_from_slice(&box_type.0);
    if short.is_none() {
        bytes.extend_from_slice(&(contents + 16).to_be_bytes());
    }
}

/// What a Placeholder box says (A.3.6.3).
struct Placeholder {
    /// The original box, and the metadata-bin of its contents.
    original: (Header, Option<u64>),
    /// The box whose contents are equivalent, with its metadata-bin.
    equivalent: Option<(Header, u64)>,
    /// The first of the codestreams that stand for the box, and their number.
    codestreams: Option<(u64, u32)>,
}

impl Placeholder {
    fn read(contents: &[u8]) -> Result<Self> {
        Self::fields(contents).ok_or_else(|| invalid("a Placeholder box is cut short"))
    }

    fn fields(contents: &[u8]) -> Option<Self> {
        let (flags, rest) = contents.split_first_chunk::<4>()?;
        let flags = u32::from_be_bytes(*flags);
        let (original_bin, rest) = rest.split_first_chunk::<8>()?;
        let original = Header::read(rest)?;
        let mut rest = &rest[original.len()..];
        let mut placeholder = Self {
            original: (
                original,
                (flags & 1 != 0).then_some(u64::from_be_bytes(*original_bin)),
            ),
            equivalent: None,
            codestreams: None,
        };
        // The box may end after the last field that its flags use.
        if flags & 0b110 != 0 {
            let (bin, after) = rest.split_first_chunk::<8>()?;
            // The header of no box may be zeros.
            let long = after.first_chunk::<4>()? == &1_u32.to_be_bytes();
            rest = after.get(if long { 16 } else { 8 }..)?;
            if flags & 0b10 != 0 {
                placeholder.equivalent = Some((Header::read(after)?, u64::from_be_bytes(*bin)));
            }
        }
        if flags & 0b100 != 0 {
            let (first, rest) = rest.split_first_chunk::<8>()?;
            let count = if flags & 0b1000 != 0 {
                rest.first_chunk::<4>()
                    .map_or(1, |count| u32::from_be_bytes(*count))
            } else {
                1
            };
            placeholder.codestreams = Some((u64::from_be_bytes(*first), count));
        }
        Some(placeholder)
    }
}

/// The boxes whose absence changes the picture, so that it is waited for.
fn needed(box_type: FourCc) -> bool {
    use container::boxes::{CONTIGUOUS_CODESTREAM, FILE_TYPE, JP2_HEADER, SIGNATURE};
    matches!(
        box_type,
        SIGNATURE | FILE_TYPE | JP2_HEADER | CONTIGUOUS_CODESTREAM
    ) || is_any(
        box_type,
        &[b"rreq", b"jpch", b"jplh", b"comp", b"jclx", b"ftbl"],
    )
}

/// The boxes that say where in the file something is: a fragment table and a
/// cross-reference (ISO/IEC 15444-2), the movie of ISO/IEC 15444-3, and the
/// indexes of ISO/IEC 15444-9 Annex I.
fn tells_of_places(box_type: FourCc) -> bool {
    is_any(
        box_type,
        &[b"ftbl", b"cref", b"moov", b"cidx", b"fidx", b"iptr"],
    )
}

fn is_any(box_type: FourCc, names: &[&[u8; 4]]) -> bool {
    names.iter().any(|name| box_type == FourCc::new(**name))
}

/// The file being written.
struct File<'a, 'b> {
    held: &'b dyn Fn(DataBin) -> Option<HeldDataBin<'a>>,
    limits: &'b DataBinRebuildLimits,
    bytes: Vec<u8>,
    /// What was ever written, with what was then left out.
    copied: u64,
    boxes: usize,
    absent: u64,
    codestreams: u64,
    /// Where the box of the codestream in the other data-bins goes.
    streamed: Option<usize>,
}

impl<'a> File<'a, '_> {
    fn put(&mut self, bytes: &[u8]) -> Result<()> {
        self.copied = self.copied.saturating_add(bytes.len() as u64);
        if self.copied > self.limits.max_bytes {
            return Err(J2kError::LimitExceeded {
                limit: "max_bytes",
                requested: self.copied,
                maximum: self.limits.max_bytes,
            });
        }
        self.bytes
            .try_reserve(bytes.len())
            .map_err(|_| invalid("a file is too long for this platform"))?;
        self.bytes.extend_from_slice(bytes);
        Ok(())
    }

    /// Whether all of `contents` is boxes. Every one that is read counts, so
    /// this comes before anything else is done with them.
    fn are_boxes(&mut self, mut contents: &[u8]) -> Result<bool> {
        while !contents.is_empty() {
            self.boxes += 1;
            if self.boxes > self.limits.max_boxes {
                return Err(J2kError::LimitExceeded {
                    limit: "max_boxes",
                    requested: self.boxes as u64,
                    maximum: self.limits.max_boxes as u64,
                });
            }
            let Some((_, _, rest)) = Header::split(contents) else {
                return Ok(false);
            };
            contents = rest;
        }
        Ok(true)
    }

    /// Write the boxes that `contents` is, as [`Self::are_boxes`] has found.
    /// Answers why one of them, without which these are nothing, cannot be
    /// written.
    fn put_boxes(
        &mut self,
        mut contents: &'a [u8],
        place: Place,
        level: Level,
        depth: usize,
    ) -> Result<Option<Missing>> {
        if depth > MAX_DEPTH {
            return Err(J2kError::LimitExceeded {
                limit: "box_depth",
                requested: depth as u64,
                maximum: MAX_DEPTH as u64,
            });
        }
        let mut colours = 0;
        while !contents.is_empty() {
            let (header, inside, rest) = Header::split(contents).ok_or_else(no_boxes)?;
            contents = rest;
            let (start, absent) = (self.bytes.len(), self.absent);
            let (box_type, missing) = if is_any(header.box_type, &[b"phld"]) {
                if level == Level::Inline {
                    return Err(invalid("a Placeholder box is inside another box"));
                }
                self.put_replaced(&Placeholder::read(inside)?, place, depth)?
            } else {
                let missing = self.put_box(header, inside, place, Level::Inline, depth)?;
                (header.box_type, missing)
            };
            let colour =
                place == Place::Colours && box_type == container::boxes::COLOR_SPECIFICATION;
            colours += usize::from(colour);
            let Some(missing) = missing else {
                continue;
            };
            // A reader of JP2 files ignores the colour specifications after
            // the first (ISO/IEC 15444-1:2024 I.5.3.3).
            let spare = match place {
                Place::File => !needed(box_type),
                Place::Colours => colour && colours > 1,
                Place::Other => false,
            };
            if !spare {
                return Ok(Some(missing));
            }
            self.bytes.truncate(start);
            self.absent = absent + 1;
        }
        Ok(None)
    }

    /// Write a box whose contents are held whole, and are a metadata-bin or
    /// part of one.
    fn put_box(
        &mut self,
        header: Header,
        contents: &'a [u8],
        place: Place,
        level: Level,
        depth: usize,
    ) -> Result<Option<Missing>> {
        let box_type = header.box_type;
        if tells_of_places(box_type) {
            return Ok(Some(Missing::Moved));
        }
        if box_type == container::boxes::CONTIGUOUS_CODESTREAM {
            self.add_codestream(place)?;
        }
        let start = self.bytes.len();
        self.put(&[0; 16][..header.len()])?;
        let absent = self.absent;
        if holds_boxes(box_type) && self.are_boxes(contents)? {
            let place = if box_type == container::boxes::JP2_HEADER || is_any(box_type, &[b"cgrp"])
            {
                Place::Colours
            } else {
                Place::Other
            };
            if let Some(missing) = self.put_boxes(contents, place, level, depth + 1)? {
                return Ok(Some(missing));
            }
        } else {
            self.put(contents)?;
        }
        let length = (self.bytes.len() - start - header.len()) as u64;
        if self.absent == absent && header.contents.is_some_and(|declared| declared != length) {
            return Err(invalid(
                "a box does not have the length that its header gives",
            ));
        }
        let mut written = Vec::new();
        put_header(&mut written, box_type, length, header.long);
        if written.len() != header.len() {
            return Err(invalid("a box is longer than its header can say"));
        }
        self.bytes[start..start + written.len()].copy_from_slice(&written);
        Ok(None)
    }

    fn add_codestream(&mut self, place: Place) -> Result<()> {
        self.codestreams += 1;
        if self.codestreams > 1 || place != Place::File {
            return Err(unsupported(
                UnsupportedFeature::ContainerBox,
                "a file is made of data-bins only where it has one codestream",
            ));
        }
        Ok(())
    }

    /// Write the box that a placeholder stands for. Answers its type too.
    fn put_replaced(
        &mut self,
        placeholder: &Placeholder,
        place: Place,
        depth: usize,
    ) -> Result<(FourCc, Option<Missing>)> {
        let (original, bin) = placeholder.original;
        let box_type = original.box_type;
        if let Some(codestreams) = placeholder.codestreams {
            self.add_codestream(place)?;
            if codestreams != (0, 1)
                || !(box_type == container::boxes::CONTIGUOUS_CODESTREAM
                    || is_any(box_type, &[b"ftbl"]))
            {
                return Err(unsupported(
                    UnsupportedFeature::ContainerBox,
                    "a placeholder stands for something other than the file's one codestream",
                ));
            }
            self.streamed = Some(self.bytes.len());
            return Ok((box_type, None));
        }
        let whole = |file: &Self, bin| {
            (file.held)(DataBin::Metadata(bin))
                .filter(|held| held.complete)
                .map(|held| held.bytes)
        };
        if let Some(contents) = bin.and_then(|bin| whole(self, bin)) {
            let missing = self.put_box(original, contents, place, Level::Bin, depth)?;
            return Ok((box_type, missing));
        }
        if let Some((equivalent, bin)) = placeholder.equivalent {
            let missing = match whole(self, bin) {
                Some(contents) => self.put_box(equivalent, contents, place, Level::Bin, depth)?,
                None => Some(Missing::Bin(bin)),
            };
            return Ok((equivalent.box_type, missing));
        }
        Ok((box_type, Some(bin.map_or(Missing::Moved, Missing::Bin))))
    }
}

fn no_boxes() -> J2kError {
    invalid("a metadata-bin holds something that is no box")
}

fn invalid(message: &'static str) -> J2kError {
    J2kError::InvalidInput {
        offset: None,
        message: message.into(),
    }
}
