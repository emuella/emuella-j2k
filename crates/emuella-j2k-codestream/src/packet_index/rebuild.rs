//! A codestream from the data-bins that a client holds.
//!
//! What a client has of each data-bin is its first bytes, up to the first that
//! has not come (ISO/IEC 15444-9:2023 A.3.1). The packets wholly within those
//! bytes are copied. Every other packet is written as an empty one (ISO/IEC
//! 15444-1:2024 B.10.3), which tells a decoder that the packet adds nothing,
//! so the picture is that of the packets held.
//!
//! The headers are written first, without packets, and opened as any
//! codestream is. The packets of each tile are then found by the walk that a
//! decode makes and with its checks. [`HeldPackets`] is the source of that
//! walk: it tells packets that have not come from packets that are damaged.
//!
//! Each tile becomes one tile-part, in the order of the tiles, with the packet
//! headers in the bit stream and without SOP markers, packet lengths or
//! tile-part lengths.

use super::*;
use crate::part2::{PART2_RSIZ_BIT, admit_decoded, segments::RLT};
use core::cell::Cell;

/// Rsiz bit 14, which tells of a CAP marker segment.
const CAP_RSIZ_BIT: u16 = 0x4000;
/// The bit of Pcap for ISO/IEC 15444-2 (ISO/IEC 15444-1:2024 Table A.11ter).
const PART2_PCAP_BIT: u32 = 1 << (32 - 2);

/// What a client holds of one data-bin.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct HeldDataBin<'a> {
    /// The bytes from the first one on, up to the first that has not come.
    pub bytes: &'a [u8],
    /// Whether they are the whole of it.
    pub complete: bool,
}

impl<'a> HeldDataBin<'a> {
    /// The first bytes of a data-bin, and whether that is all of it.
    #[must_use]
    pub const fn new(bytes: &'a [u8], complete: bool) -> Self {
        Self { bytes, complete }
    }
}

/// Which data-bins hold the packets (A.3): those of the kind of stream that
/// the client asked for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum DataBinForm {
    /// Tile header and precinct data-bins, of a JPP-stream.
    Precincts,
    /// Tile data-bins, of a JPT-stream.
    Tiles,
}

/// Limits on what [`rebuild_codestream`] writes and on its work, which the
/// headers alone may make large.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct RebuildLimits {
    /// The most header bytes, markers and tile-parts of the codestream.
    pub index: Part1SourceIndexLimits,
    /// The most bytes written.
    pub max_bytes: u64,
    /// The most packets of all tiles, whether they are held or not.
    pub max_packets: u64,
    /// The most bytes of packet state set up for all tiles, one at a time.
    pub max_packet_state: u64,
}

impl RebuildLimits {
    /// Limits with every value given.
    #[must_use]
    pub const fn new(
        index: Part1SourceIndexLimits,
        max_bytes: u64,
        max_packets: u64,
        max_packet_state: u64,
    ) -> Self {
        Self {
            index,
            max_bytes,
            max_packets,
            max_packet_state,
        }
    }
}

/// Why no codestream was rebuilt.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum RebuildError {
    /// The data-bins are damaged, or of a codestream that is not supported.
    Codestream(CodestreamError),
    /// One of the [`RebuildLimits`] was reached.
    Limit {
        /// Its name.
        limit: &'static str,
        /// What was asked of it, or as much as was counted.
        requested: u64,
        /// What it allows.
        maximum: u64,
    },
}

impl From<CodestreamError> for RebuildError {
    fn from(error: CodestreamError) -> Self {
        Self::Codestream(error)
    }
}

/// A codestream made of what was held, and how much that was.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct RebuiltCodestream {
    /// The codestream.
    pub bytes: Vec<u8>,
    /// How many packets were held whole.
    pub packets: u64,
    /// How many were not, and were written as empty. Of a tile without its
    /// header, they are those that the main header alone would give it.
    pub absent_packets: u64,
    /// How many tiles have none of their packets because their headers are not
    /// held. The headers written for them are the main header's defaults.
    pub absent_tile_headers: u32,
}

/// What became of a client's data-bins.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum CodestreamRebuild {
    /// A codestream.
    Rebuilt(RebuiltCodestream),
    /// Nothing can be made until more of this data-bin comes.
    Waiting(DataBin),
}

type Rebuild<T> = core::result::Result<T, RebuildError>;

fn damaged(message: &'static str) -> CodestreamError {
    invalid(None, None, message)
}

fn within(limit: &'static str, requested: u64, maximum: u64) -> Rebuild<()> {
    if requested > maximum {
        return Err(RebuildError::Limit {
            limit,
            requested,
            maximum,
        });
    }
    Ok(())
}

/// Bytes written up to a limit.
struct Written {
    bytes: Vec<u8>,
    most: u64,
}

impl Written {
    const fn new(most: u64) -> Self {
        Self {
            bytes: Vec::new(),
            most,
        }
    }

    fn room(&mut self, more: u64) -> Rebuild<()> {
        let length = (self.bytes.len() as u64).saturating_add(more);
        within("max_bytes", length, self.most)?;
        let more = usize::try_from(more).map_err(|_| CodestreamError::SizeOverflow)?;
        self.bytes
            .try_reserve(more)
            .map_err(|_| CodestreamError::allocation_failed())?;
        Ok(())
    }

    fn put(&mut self, bytes: &[u8]) -> Rebuild<()> {
        self.room(bytes.len() as u64)?;
        self.bytes.extend_from_slice(bytes);
        Ok(())
    }

    /// Packets of a header alone, which says that they are empty (B.10.3).
    fn put_empty_packets(&mut self, count: u64, eph: bool) -> Rebuild<()> {
        const PACKET: [u8; 3] = [0x00, 0xff, 0x92];
        let packet = if eph { &PACKET[..] } else { &PACKET[..1] };
        self.room(count.saturating_mul(packet.len() as u64))?;
        for _ in 0..count {
            self.bytes.extend_from_slice(packet);
        }
        Ok(())
    }
}

/// One marker segment of a header, whole.
#[derive(Debug, Clone, Copy)]
struct Segment<'a> {
    marker: Marker,
    bytes: &'a [u8],
}

impl<'a> Segment<'a> {
    fn contents(&self) -> &'a [u8] {
        &self.bytes[4..]
    }
}

/// The marker segment at the start of `bytes`, or `None` where they end inside
/// it.
fn segment_at(bytes: &[u8]) -> Result<Option<Segment<'_>>> {
    let Some(code) = bytes.get(..2) else {
        return Ok(None);
    };
    let marker = Marker::from_code(read_u16(code, 0)?);
    if code[0] != 0xff
        || matches!(
            marker,
            Marker::Soc | Marker::Sot | Marker::Sod | Marker::Eoc | Marker::Sop | Marker::Eph
        )
    {
        return Err(damaged("a header data-bin holds more than marker segments"));
    }
    let Some(length) = bytes.get(2..4) else {
        return Ok(None);
    };
    let length = usize::from(read_u16(length, 0)?);
    if length < 2 {
        return Err(damaged("a marker segment is shorter than its length field"));
    }
    Ok(bytes
        .get(..length + 2)
        .map(|bytes| Segment { marker, bytes }))
}

/// The main header data-bin (A.3.5), which holds everything from SOC to the
/// first SOT.
struct MainHeader<'a> {
    bytes: &'a [u8],
    segments: Vec<MarkerSegment>,
    siz: SizMarker,
}

impl<'a> MainHeader<'a> {
    fn read(bytes: &'a [u8], limits: Part1SourceIndexLimits) -> Result<Self> {
        if bytes.get(..2) != Some(&Marker::Soc.code().to_be_bytes()) {
            return Err(damaged("the main header data-bin does not start with SOC"));
        }
        let mut segments = Vec::new();
        let mut at = 2;
        while at < bytes.len() {
            let segment = segment_at(&bytes[at..])?
                .ok_or_else(|| damaged("the main header data-bin ends inside a marker segment"))?;
            limits.check(bytes.len(), segments.len() + 1, 0)?;
            if segment.marker == Marker::Siz && !segments.is_empty() {
                return Err(damaged("the main header data-bin has a second SIZ"));
            }
            segments.push(MarkerSegment {
                marker: segment.marker,
                offset: at,
                data_offset: at + 4,
                data_len: segment.contents().len(),
            });
            at += segment.bytes.len();
        }
        let first = segments
            .first()
            .filter(|first| first.marker == Marker::Siz)
            .ok_or_else(|| damaged("the main header data-bin does not start with SOC and SIZ"))?;
        let siz = parse_siz(
            checked_slice(bytes, first.data_offset, first.data_len)?,
            first.offset,
        )?;
        Ok(Self {
            bytes,
            segments,
            siz,
        })
    }

    fn tile_count(&self) -> Result<u32> {
        let count = u64::from(self.siz.tile_count_x()?) * u64::from(self.siz.tile_count_y()?);
        u32::try_from(count)
            .ok()
            .filter(|count| (1..=65_535).contains(count))
            .ok_or_else(|| damaged("SIZ declares no tile, or more than 65535"))
    }

    /// The packet headers of every tile-part that PPM holds, in the order of
    /// the codestream (A.7.4).
    fn packed_headers(&self) -> Result<Option<PpmHeaders>> {
        let segments: Vec<_> = self
            .segments
            .iter()
            .filter(|segment| segment.marker == Marker::Ppm)
            .collect();
        if segments.is_empty() {
            return Ok(None);
        }
        let part_of = |tile_index| TilePartOrderEntry {
            tile_index,
            tile_part_index: 0,
            payload_len: None,
        };
        let order = if self.tile_count()? == 1 {
            alloc::vec![part_of(0); nppm_count(self.bytes, &segments)?]
        } else {
            // PPM does not say whose each collection is, and the data-bins do
            // not keep the order of the tile-parts. TLM does.
            let parts = parse_declared_tile_part_lengths(
                self.bytes,
                &self.siz,
                &self.segments,
                self.bytes.len(),
            )?;
            let Some(parts) = parts else {
                return Err(unsupported(
                    None,
                    Some(Marker::Ppm),
                    UnsupportedConstruct::MarkerSegment,
                    "PPM of several tiles without TLM does not tell whose packet headers it holds",
                ));
            };
            parts.iter().map(|part| part_of(part.tile_index)).collect()
        };
        let mut of_tile = BTreeMap::<u16, Vec<usize>>::new();
        for (collection, part) in order.iter().enumerate() {
            of_tile.entry(part.tile_index).or_default().push(collection);
        }
        Ok(Some(PpmHeaders {
            layout: PpmHeaderLayout::new(self.bytes, &segments, &order)?,
            of_tile,
        }))
    }
}

struct PpmHeaders {
    layout: PpmHeaderLayout,
    /// The places of each tile's collections, in order.
    of_tile: BTreeMap<u16, Vec<usize>>,
}

/// How many collections of packet headers PPM segments hold.
fn nppm_count(input: &[u8], segments: &[&MarkerSegment]) -> Result<usize> {
    let mut bytes = Vec::new();
    for fragment in indexed_marker_fragments(input, segments, Marker::Ppm)? {
        append_bounded_marker_bytes(&mut bytes, fragment, Marker::Ppm)?;
    }
    let (mut at, mut count) = (0_usize, 0);
    while at < bytes.len() {
        at = usize::try_from(read_u32(&bytes, at)?)
            .ok()
            .and_then(|length| at.checked_add(4)?.checked_add(length))
            .ok_or(CodestreamError::SizeOverflow)?;
        count += 1;
    }
    if count > usize::from(u8::MAX) {
        return Err(damaged("PPM has more tile-parts than one tile can have"));
    }
    Ok(count)
}

/// The packet headers that PPM or PPT holds of one tile.
struct PackedHeaders {
    bytes: Vec<u8>,
    /// The ends of the marker segments and of PPM's collections, which no
    /// packet's header crosses.
    segment_ends: Vec<usize>,
}

impl PackedHeaders {
    fn of_ppm(ppm: &PpmHeaders, tile: u16) -> Result<Self> {
        let collections = ppm.of_tile.get(&tile).map_or(&[][..], Vec::as_slice);
        let layout = &ppm.layout;
        let mut packed = Self::new();
        for &at in collections {
            let collection = &layout.collections[at];
            let start = packed.bytes.len();
            append_bounded_marker_bytes(
                &mut packed.bytes,
                &layout.packed[collection.start..collection.end],
                Marker::Ppm,
            )?;
            let first = at
                .checked_sub(1)
                .map_or(0, |before| layout.collections[before].segment_ends_end);
            for end in &layout.segment_ends[first..collection.segment_ends_end] {
                // A segment may end just before the collection's first byte.
                packed
                    .segment_ends
                    .push(start + end.saturating_sub(collection.start));
            }
            packed.segment_ends.push(packed.bytes.len());
        }
        Ok(packed)
    }

    /// Those of the PPT segments of each tile-part, whose numbers start at 0
    /// in each (A.7.5). A tile header data-bin joins all its tile-parts.
    fn of_ppt(parts: &[TilePart<'_>]) -> Result<Self> {
        let mut packed = Self::new();
        for part in parts {
            let mut next = 0_u16;
            for segment in &part.packed {
                let Some((index, bytes)) = segment.contents().split_first() else {
                    return Err(damaged("a PPT marker segment has no number"));
                };
                if *index != 0 && u16::from(*index) != next {
                    return Err(damaged("the numbers of the PPT marker segments skip one"));
                }
                next = u16::from(*index) + 1;
                append_bounded_marker_bytes(&mut packed.bytes, bytes, Marker::Ppt)?;
                packed.segment_ends.push(packed.bytes.len());
            }
        }
        Ok(packed)
    }

    const fn new() -> Self {
        Self {
            bytes: Vec::new(),
            segment_ends: Vec::new(),
        }
    }
}

/// One tile-part of a tile data-bin, or for a tile header data-bin all of them
/// without their packets.
struct TilePart<'a> {
    packed: Vec<Segment<'a>>,
    /// Its packets, as far as they are held, and whether that is to its end.
    body: Run<'a>,
}

/// A CAP marker segment, or none, without what it says of Part 2 (ISO/IEC
/// 15444-1:2024 A.5.2). Nothing is left of one that says no more.
fn capability_without_part2(segment: &[u8]) -> Result<Vec<u8>> {
    if segment.is_empty() {
        return Ok(Vec::new());
    }
    let pcap = read_u32(segment, 4)?;
    let others = pcap & !PART2_PCAP_BIT;
    if others == pcap {
        return Ok(segment.to_vec());
    }
    if others == 0 {
        return Ok(Vec::new());
    }
    // There is a Ccap for each bit of Pcap that is set, the highest first.
    let at = 8 + 2 * (pcap >> 31) as usize;
    let mut kept = segment.to_vec();
    kept.drain(at..at + 2);
    kept[4..8].copy_from_slice(&others.to_be_bytes());
    let length = read_u16(segment, 2)? - 2;
    kept[2..4].copy_from_slice(&length.to_be_bytes());
    Ok(kept)
}

/// The headers held of one tile, joined.
struct HeldTile<'a> {
    /// The marker segments to write.
    header: Vec<Segment<'a>>,
    parts: Vec<TilePart<'a>>,
    /// The header is held: all of it, or that of the first tile-part.
    has_header: bool,
    /// Every tile-part is held whole.
    complete: bool,
    /// It has precinct lengths, which are not written.
    measured: bool,
}

impl<'a> HeldTile<'a> {
    fn read(
        bin: Option<HeldDataBin<'a>>,
        form: DataBinForm,
        tile: u32,
        siz: &SizMarker,
    ) -> Result<Self> {
        let mut held = Self {
            header: Vec::new(),
            parts: Vec::new(),
            has_header: false,
            complete: false,
            measured: false,
        };
        let Some(bin) = bin else {
            return Ok(held);
        };
        match form {
            DataBinForm::Precincts => {
                if !bin.complete {
                    return Ok(held);
                }
                let mut bytes = bin.bytes;
                let mut packed = Vec::new();
                while !bytes.is_empty() {
                    // A server may leave the SOD of each tile-part (A.3.3).
                    if let Some(rest) = bytes.strip_prefix(&Marker::Sod.code().to_be_bytes()[..]) {
                        bytes = rest;
                        continue;
                    }
                    let segment = segment_at(bytes)?.ok_or_else(|| {
                        damaged("a tile header data-bin ends inside a marker segment")
                    })?;
                    bytes = &bytes[segment.bytes.len()..];
                    held.keep(segment, &mut packed);
                }
                held.parts.push(TilePart {
                    packed,
                    body: Run::new(&[], true),
                });
                held.has_header = true;
                held.complete = true;
            }
            DataBinForm::Tiles => {
                let (mut at, mut count) = (0, None);
                while let Some(length) = held.read_part(bin, at, tile, &mut count, siz)? {
                    at += length;
                }
                held.has_header = !held.parts.is_empty();
                // What stopped the reading was the end of the bytes.
                held.complete = bin.complete;
                if bin.complete
                    && (!held.has_header
                        || at != bin.bytes.len()
                        || count.is_some_and(|count| usize::from(count) != held.parts.len()))
                {
                    return Err(damaged(
                        "a whole tile data-bin does not have the tile-parts that it declares",
                    ));
                }
            }
        }
        Ok(held)
    }

    fn keep(&mut self, segment: Segment<'a>, packed: &mut Vec<Segment<'a>>) {
        match segment.marker {
            Marker::Ppt => packed.push(segment),
            // The packets that these measure are written anew, and those that
            // are absent take other lengths.
            Marker::Plt => {}
            RLT => self.measured = true,
            _ => self.header.push(segment),
        }
    }

    /// Read the next tile-part of a tile data-bin (A.3.4), which starts at
    /// `at`. `None` where its header is not held whole.
    fn read_part(
        &mut self,
        bin: HeldDataBin<'a>,
        at: usize,
        tile: u32,
        count: &mut Option<u8>,
        siz: &SizMarker,
    ) -> Result<Option<usize>> {
        let part = &bin.bytes[at..];
        let fields = sot_payload_len(siz);
        let Some(sot) = part.get(..fields + 4) else {
            return Ok(None);
        };
        if sot[..2] != Marker::Sot.code().to_be_bytes()
            || usize::from(read_u16(sot, 2)?) != fields + 2
        {
            return Err(damaged("a tile data-bin holds more than tile-parts"));
        }
        let state = parse_sot(&sot[4..], at)?;
        if u32::from(state.tile_index) != tile
            || usize::from(state.tile_part_index) != self.parts.len()
        {
            return Err(damaged(
                "a tile data-bin holds a tile-part that is out of its place",
            ));
        }
        if let Some(declared) = state.tile_part_count {
            if count.is_some_and(|count| count != declared) || state.tile_part_index >= declared {
                return Err(damaged("the tile-parts of a tile disagree on their number"));
            }
            *count = Some(declared);
        }
        let mut header = Vec::new();
        let mut packed = Vec::new();
        let mut body = fields + 4;
        loop {
            let rest = &part[body..];
            if rest.starts_with(&Marker::Sod.code().to_be_bytes()) {
                body += 2;
                break;
            }
            let Some(segment) = segment_at(rest)? else {
                return Ok(None);
            };
            header.push(segment);
            body += segment.bytes.len();
        }
        for segment in header {
            self.keep(segment, &mut packed);
        }
        let run = match state.tile_part_length {
            Some(length) => {
                let length = usize::try_from(length).map_err(|_| CodestreamError::SizeOverflow)?;
                if length < body {
                    return Err(damaged("a tile-part ends before its packets start"));
                }
                if length > part.len() && bin.complete {
                    return Err(damaged("a whole tile data-bin ends inside a tile-part"));
                }
                Run::new(&part[body..length.min(part.len())], length <= part.len())
            }
            // The last tile-part may run to the end of the codestream.
            None => Run::new(&part[body..], bin.complete),
        };
        let length = body + run.bytes.len();
        self.parts.push(TilePart { packed, body: run });
        Ok(Some(length))
    }

    /// Write the header of the one tile-part that the tile becomes, up to SOD,
    /// without the length of the tile-part.
    fn write(&self, tile: u32, siz: &SizMarker, out: &mut Written) -> Rebuild<()> {
        let fields = sot_payload_len(siz);
        out.put(&Marker::Sot.code().to_be_bytes())?;
        out.put(&(fields as u16 + 2).to_be_bytes())?;
        out.put(&(tile as u16).to_be_bytes())?;
        out.put(&[0; 4])?;
        // Tile-part 0 of 1, in fields of one byte or of two.
        out.put(if fields == 8 { &[0, 1] } else { &[0, 0, 0, 1] })?;
        let mut changes = Vec::new();
        for segment in &self.header {
            if segment.marker == Marker::Poc {
                changes.extend_from_slice(segment.contents());
            }
        }
        if !changes.is_empty() && !self.complete {
            // The changes of the tile-parts still to come schedule packets
            // that are absent, in an order that does not matter.
            changes.extend(every_packet(siz));
        }
        let mut changed = false;
        for segment in &self.header {
            if segment.marker != Marker::Poc {
                out.put(segment.bytes)?;
            } else if !changed {
                // One header has one POC, and this one was several.
                changed = true;
                let length = u16::try_from(changes.len() + 2).map_err(|_| {
                    unsupported(
                        None,
                        Some(Marker::Poc),
                        UnsupportedConstruct::MarkerSegment,
                        "the progression order changes of a tile's tile-parts do not fit one marker segment",
                    )
                })?;
                out.put(&Marker::Poc.code().to_be_bytes())?;
                out.put(&length.to_be_bytes())?;
                out.put(&changes)?;
            }
        }
        out.put(&Marker::Sod.code().to_be_bytes())
    }
}

/// A progression order change (ISO/IEC 15444-1:2024 A.6.6) for whatever packets
/// those before it leave.
fn every_packet(siz: &SizMarker) -> impl Iterator<Item = u8> {
    // The fields for components have one byte or two, where 0 stands for the
    // most components that they can number.
    let components = siz.component_count();
    let (start, end) = if components < 257 {
        (&[0][..], alloc::vec![components as u8])
    } else {
        (&[0, 0][..], components.to_be_bytes().to_vec())
    };
    let fields = [&[0], start, &[0xff, 0xff, 33], &end[..], &[0]].concat();
    fields.into_iter()
}

/// The bytes still to be read of a precinct, or of the packets of a tile-part.
#[derive(Debug, Clone, Copy)]
struct Run<'a> {
    bytes: &'a [u8],
    /// Nothing is still to come at the end.
    whole: bool,
    /// A packet of it was not held whole, so no later one is.
    ended: bool,
}

impl<'a> Run<'a> {
    const fn new(bytes: &'a [u8], whole: bool) -> Self {
        Self {
            bytes,
            whole,
            ended: false,
        }
    }
}

/// How the packets of a tile lie in what is held.
enum Order {
    /// A run for each precinct, in the order of [`TileGrid::slot`].
    Precincts,
    /// A run for each tile-part, one packet after another. `complete` says
    /// that no tile-part is still to come.
    TileParts { complete: bool },
}

struct Reading<'a> {
    runs: Vec<Run<'a>>,
    current: usize,
    /// How many bytes of packed headers the walk has read.
    headers: usize,
    /// How many packets the walk has passed.
    passed: u64,
    failure: Option<RebuildError>,
}

/// The packets held of one tile, as the source of a walk over all of them,
/// which writes each as it is found or found to be absent.
///
/// The walk reads each packet at the offset where the one before ended,
/// wherever the packet is. It sees no SOP markers.
struct HeldPackets<'a, 'o> {
    grid: &'o TileGrid,
    order: Order,
    sop: bool,
    eph: bool,
    packed: Option<PackedHeaders>,
    reading: RefCell<Reading<'a>>,
    out: RefCell<&'o mut Written>,
    /// What is left of the packet's run, and whether bytes of it are still to
    /// come. The first byte is at offset `base`.
    left: Cell<&'a [u8]>,
    more: Cell<bool>,
    base: Cell<usize>,
    /// The walk has asked for a byte that is still to come.
    short: Cell<bool>,
    written: Cell<u64>,
    absent: Cell<u64>,
}

const SOP: [u8; 2] = [0xff, 0x91];

impl<'a> HeldPackets<'a, '_> {
    /// The run that the next packet is in, or `None` when no packet of it can
    /// be held.
    fn choose(&self, reading: &mut Reading<'a>, packet: PacketKey) -> Result<Option<usize>> {
        let Order::TileParts { complete } = self.order else {
            return self
                .grid
                .slot(packet.component, packet.resolution, packet.precinct)
                .ok_or(CodestreamError::SizeOverflow)
                .map(Some);
        };
        let last = reading.runs.len() - 1;
        while reading.current < last
            && reading.runs[reading.current].bytes.is_empty()
            && reading.runs[reading.current].whole
        {
            reading.current += 1;
        }
        let run = &mut reading.runs[reading.current];
        if run.bytes.is_empty() {
            // The next packet may be in the next tile-part.
            run.whole &= complete;
        }
        let held = match &self.packed {
            None => run.whole || !run.bytes.is_empty(),
            Some(packed) => complete || reading.headers < packed.bytes.len(),
        };
        Ok(held.then_some(reading.current))
    }

    /// Pass over the SOP marker segment at the start of a packet (ISO/IEC
    /// 15444-1:2024 A.8.1). False where it is, or may be, cut short.
    fn pass_sop(&self, run: &mut Run<'a>, passed: u64) -> Result<bool> {
        let bytes = run.bytes;
        let starts = bytes.starts_with(&SOP);
        // A server may have removed POC from the tile header data-bin, so the
        // number says nothing of a packet that is found by its precinct.
        let numbered = matches!(self.order, Order::TileParts { .. });
        let number = ((passed % 65_536) as u16).to_be_bytes();
        let segment = [SOP[0], SOP[1], 0, 4, number[0], number[1]];
        let known = &segment[..if numbered { 6 } else { 4 }];
        if !self.sop {
            return if starts {
                Err(damaged(
                    "a packet has an SOP marker that COD does not permit",
                ))
            } else {
                Ok(true)
            };
        }
        if !starts {
            // One byte or none does not tell yet.
            return Ok(run.whole || !SOP.starts_with(bytes));
        }
        let misfit = || damaged("an SOP marker segment does not fit its packet");
        if bytes.iter().zip(known).any(|(held, known)| held != known) {
            return Err(misfit());
        }
        let Some((_, rest)) = bytes.split_at_checked(6) else {
            return if run.whole {
                Err(damaged("an SOP marker segment is cut short"))
            } else {
                Ok(false)
            };
        };
        if self.packed.is_none() && rest.starts_with(&SOP) {
            return Err(misfit());
        }
        run.bytes = rest;
        Ok(true)
    }

    /// Write that the packet is empty, and that no later one of its run is
    /// held.
    fn pass_absent(&self, reading: &mut Reading<'a>) -> Result<()> {
        if let Some(run) = reading.runs.get_mut(reading.current) {
            run.ended = true;
        }
        self.absent.set(self.absent.get() + 1);
        let result = self.out.borrow_mut().put_empty_packets(1, self.eph);
        self.keep_failure(reading, result)
    }

    fn keep_failure(&self, reading: &mut Reading<'a>, result: Rebuild<()>) -> Result<()> {
        result.map_err(|error| {
            reading.failure.get_or_insert(error);
            CodestreamError::SizeOverflow
        })
    }

    /// Write a packet that the walk has found.
    fn write(&self, packet: &WalkedPacket<'_>) -> Result<()> {
        let reading = &mut *self.reading.borrow_mut();
        let header = packet.packed_header.unwrap_or(&[]);
        reading.headers += header.len();
        let left = self.left.get();
        let length = packet.end - packet.start;
        self.base.set(packet.end);
        self.left.set(&[]);
        let current = reading.current;
        let run = &mut reading.runs[current];
        let Some((bytes, rest)) = left.split_at_checked(length).filter(|_| !run.ended) else {
            if !self.more.get() {
                return Err(damaged("a data-bin ends inside a packet"));
            }
            return self.pass_absent(reading);
        };
        run.bytes = rest;
        self.written.set(self.written.get() + 1);
        let mut out = self.out.borrow_mut();
        let result = out.put(header).and_then(|()| out.put(bytes));
        self.keep_failure(reading, result)
    }

    /// Check that what is held was packets and nothing else.
    fn check_end(&self) -> Result<()> {
        let reading = self.reading.borrow();
        let over = |run: &Run<'_>| !run.ended && !run.bytes.is_empty();
        let over = match self.order {
            Order::Precincts => reading.runs.iter().any(over),
            // Nothing follows a tile-part whose packets are absent.
            Order::TileParts { .. } => {
                !reading.runs[reading.current].ended && reading.runs.iter().any(over)
            }
        };
        if over {
            return Err(damaged("a data-bin holds more than its packets"));
        }
        Ok(())
    }
}

impl PacketByteSource for HeldPackets<'_, '_> {
    fn len(&self) -> usize {
        self.base.get() + self.left.get().len()
    }

    /// A byte of a packet's header. Bodies are not read, so where the headers
    /// are packed there is nothing to see.
    fn byte(&self, offset: usize) -> Option<u8> {
        if self.packed.is_some() {
            return None;
        }
        let byte = self.left.get().get(offset.checked_sub(self.base.get())?);
        if byte.is_none() && self.more.get() {
            self.short.set(true);
        }
        byte.copied()
    }

    /// A walk asks for none.
    fn contiguous_slice(&self, _offset: usize, _len: usize) -> Option<&[u8]> {
        None
    }

    fn append_range(&self, _offset: usize, _len: usize, _output: &mut Vec<u8>) -> Result<()> {
        Err(CodestreamError::SizeOverflow)
    }

    fn packet_tile_part_at(&self, _offset: usize) -> Option<usize> {
        // The tile becomes one tile-part.
        Some(0)
    }

    /// A body that reaches past what is held is told from damage once all of
    /// it is known, by [`Self::write`].
    fn require_range(&self, offset: usize, len: usize) -> Result<()> {
        let end = offset
            .checked_add(len)
            .ok_or(CodestreamError::SizeOverflow)?;
        if end > self.len() && !self.more.get() {
            return Err(CodestreamError::TruncatedInput {
                offset,
                needed: len,
                remaining: self.len().saturating_sub(offset),
            });
        }
        Ok(())
    }

    fn packed_headers(&self) -> Option<PackedPacketHeaderSource> {
        let packed = self.packed.as_ref()?;
        // Whatever held them, they are now those of one tile-part.
        Some(PackedPacketHeaderSource {
            kind: PacketHeaderSourceKind::Ppm,
            bytes: packed.bytes.clone(),
            segment_ends: packed.segment_ends.clone(),
            tile_part_ends: alloc::vec![packed.bytes.len()],
            availability_ends: Vec::new(),
        })
    }

    fn enter_packet(&self, packet: PacketKey) -> Result<bool> {
        let reading = &mut *self.reading.borrow_mut();
        let passed = reading.passed;
        reading.passed += 1;
        self.short.set(false);
        self.left.set(&[]);
        self.more.set(true);
        let Some(chosen) = self.choose(reading, packet)? else {
            self.pass_absent(reading)?;
            return Ok(false);
        };
        reading.current = chosen;
        let run = &mut reading.runs[chosen];
        if !run.ended && !self.pass_sop(run, passed)? {
            run.ended = true;
        }
        if !run.ended {
            self.left.set(run.bytes);
            self.more.set(!run.whole);
        }
        // Packed headers are read whether or not the bodies are held.
        if self.packed.is_none() && self.left.get().is_empty() && self.more.get() {
            self.pass_absent(reading)?;
            return Ok(false);
        }
        Ok(true)
    }

    fn leave_packet(&self, _packet: PacketKey, result: Result<()>) -> Result<()> {
        self.left.set(&[]);
        let reading = &mut *self.reading.borrow_mut();
        let damaged = result
            .as_ref()
            .is_err_and(|error| !error.is_allocation_failure());
        if damaged && self.short.get() && reading.failure.is_none() {
            return self.pass_absent(reading);
        }
        result
    }

    fn has_more_to_come(&self) -> bool {
        self.more.get()
    }
}

/// Make a codestream of what `held` gives of each data-bin.
///
/// The codestream has every packet that is held whole. Those that are not are
/// written as empty, so that a decoder gives the picture of the packets held.
/// See `docs/jpip.md` for the readings chosen.
///
/// Work and memory grow with what is held and, within `limits`, with what the
/// headers declare.
///
/// # Errors
/// [`RebuildError::Codestream`] for data-bins that cannot be those of a
/// codestream, whatever is still to come, and for a codestream that the
/// general decoder does not read. While the header of a tile is not held, COD
/// and QCD that do not agree with the rest of the main header give
/// [`CodestreamRebuild::Waiting`] instead, as a tile header may replace those
/// two, though never SIZ. [`RebuildError::Limit`] for `limits`.
pub fn rebuild_codestream<'a>(
    held: &dyn Fn(DataBin) -> Option<HeldDataBin<'a>>,
    form: DataBinForm,
    limits: &RebuildLimits,
) -> Rebuild<CodestreamRebuild> {
    let main = match held(DataBin::MainHeader) {
        Some(main) if main.complete => MainHeader::read(main.bytes, limits.index)?,
        _ => return Ok(CodestreamRebuild::Waiting(DataBin::MainHeader)),
    };
    let count = main.tile_count()?;
    within(
        "tile_parts",
        u64::from(count),
        limits.index.tile_parts as u64,
    )?;
    let bin_of = |tile| match form {
        DataBinForm::Precincts => DataBin::TileHeader(tile),
        DataBinForm::Tiles => DataBin::Tile(tile),
    };

    let mut headers = Written::new(limits.max_bytes);
    headers.put(&Marker::Soc.code().to_be_bytes())?;
    let mut capability = 0..0;
    for segment in &main.segments {
        let start = headers.bytes.len();
        // These tell of the tile-parts and packets that the codestream had.
        if !matches!(segment.marker, Marker::Tlm | Marker::Plm | Marker::Ppm) {
            headers.put(&main.bytes[segment.offset..segment.data_offset + segment.data_len])?;
        }
        if segment.marker == Marker::Cap {
            capability = start..headers.bytes.len();
        }
    }
    let mut tiles = Vec::new();
    tiles
        .try_reserve_exact(count as usize)
        .map_err(|_| CodestreamError::allocation_failed())?;
    // Where each tile's header starts, and where the last one ends.
    let mut starts = alloc::vec![headers.bytes.len()];
    for tile in 0..count {
        let held = HeldTile::read(held(bin_of(tile)), form, tile, &main.siz)?;
        held.write(tile, &main.siz, &mut headers)?;
        starts.push(headers.bytes.len());
        tiles.push(held);
    }
    // The length of each tile-part is known only now.
    for ends in starts.windows(2) {
        let length = u32::try_from(ends[1] - ends[0]).map_err(|_| CodestreamError::SizeOverflow)?;
        headers.bytes[ends[0] + 6..ends[0] + 10].copy_from_slice(&length.to_be_bytes());
    }
    headers.put(&Marker::Eoc.code().to_be_bytes())?;
    // Precinct lengths and the headers that are absent may hold all that a
    // codestream uses of Part 2, and no other bit of Rsiz tells of the lengths
    // (ISO/IEC 15444-2:2021 Table A.2). Nothing that is written is of Part 2
    // then, so neither Rsiz nor CAP declares it. A codestream that is held whole
    // and uses nothing of what it declares is left for the decoder to refuse, as
    // it does the original.
    if main.siz.capabilities & PART2_RSIZ_BIT != 0
        && tiles.iter().any(|tile| tile.measured || !tile.complete)
        && matches!(
            admit_decoded(
                &source::SliceSource::new(&headers.bytes),
                Some(limits.index)
            ),
            Ok(None)
        )
    {
        // Ccap^2 says more of Part 2, where CAP has it.
        let kept = capability_without_part2(&headers.bytes[capability.clone()])?;
        let rsiz = if kept.is_empty() {
            0
        } else {
            main.siz.capabilities & CAP_RSIZ_BIT
        };
        for start in &mut starts {
            *start -= capability.len() - kept.len();
        }
        headers.bytes.splice(capability, kept);
        // Rsiz is the first field of SIZ, which follows SOC.
        headers.bytes[6..8].copy_from_slice(&rsiz.to_be_bytes());
    }
    let opened = GeneralPart1Source::open(source::SliceSource::new(&headers.bytes), limits.index);
    let opened = match opened {
        Ok(opened) => opened,
        // COD and QCD of the main header are true only of the tiles whose own
        // headers do not replace them.
        Err(CodestreamError::InvalidMarker { .. }) if tiles.iter().any(|tile| !tile.has_header) => {
            let first = tiles.iter().position(|tile| !tile.has_header);
            return Ok(CodestreamRebuild::Waiting(
                bin_of(first.unwrap_or(0) as u32),
            ));
        }
        Err(error) => return Err(error.into()),
    };
    let ppm = main.packed_headers()?;
    if ppm.is_some()
        && tiles
            .iter()
            .flat_map(|tile| &tile.parts)
            .any(|part| !part.packed.is_empty())
    {
        return Err(damaged("a codestream has packet headers in both PPM and PPT").into());
    }

    let index = opened.tiles()?;
    let mut rebuilt = RebuiltCodestream {
        bytes: Vec::new(),
        packets: 0,
        absent_packets: 0,
        absent_tile_headers: 0,
    };
    let mut out = Written::new(limits.max_bytes);
    out.put(&headers.bytes[..starts[0]])?;
    let (mut packets, mut packet_state) = (0_u64, 0_u64);
    for (tile, held_tile) in tiles.into_iter().enumerate() {
        let rect = *index
            .rects
            .get(tile)
            .filter(|rect| usize::from(rect.tile_index) == tile)
            .ok_or(CodestreamError::SizeOverflow)?;
        let grid = index.grid(rect)?;
        let of_tile = grid.precincts as u64 * u64::from(grid.layers);
        // A resolution without precincts takes time too.
        let resolutions: usize = grid
            .components
            .iter()
            .map(|one| one.resolutions.len())
            .sum();
        packets += of_tile.max(resolutions as u64);
        within("max_packets", packets, limits.max_packets)?;
        if of_tile > MAX_PACKETS_PER_TILE as u64 {
            // Neither the walk below nor a decoder would take it.
            return Err(unsupported(
                None,
                Some(Marker::Cod),
                UnsupportedConstruct::PacketDecode,
                "packet count exceeds the bounded tile parser state",
            )
            .into());
        }

        let start = out.bytes.len();
        out.put(&headers.bytes[starts[tile]..starts[tile + 1]])?;
        let state = &index.scope.effective_headers()?.state;
        let styles = tile_component_styles(state, main.siz.component_count(), rect.tile_index)?;
        // SOP and EPH are of a tile, not of a component (A.6.1, A.6.2).
        let style = styles.first().ok_or(CodestreamError::SizeOverflow)?;
        rebuilt.absent_tile_headers += u32::from(!held_tile.has_header);
        let runs = if held_tile.has_header {
            let runs = match form {
                DataBinForm::Precincts => precinct_runs(&grid, held)?,
                DataBinForm::Tiles => held_tile.parts.iter().map(|part| part.body).collect(),
            };
            Some(runs).filter(|runs| runs.iter().any(|run| run.whole || !run.bytes.is_empty()))
        } else {
            None
        };
        let Some(runs) = runs else {
            out.put_empty_packets(of_tile, style.eph_markers)?;
            rebuilt.absent_packets += of_tile;
            end_tile_part(&mut out.bytes, start)?;
            continue;
        };
        packet_state = packet_state.saturating_add(packet_state::check_tile(
            &main.siz,
            rect,
            &styles,
            &mut TileDecompositions::new(state.decompositions.as_ref(), rect.tile_index),
        )?);
        within("max_packet_state", packet_state, limits.max_packet_state)?;
        let packed = match &ppm {
            Some(ppm) => Some(PackedHeaders::of_ppm(ppm, rect.tile_index)?),
            None if held_tile.parts.iter().any(|part| !part.packed.is_empty()) => {
                Some(PackedHeaders::of_ppt(&held_tile.parts)?)
            }
            None => None,
        };
        let source = HeldPackets {
            grid: &grid,
            order: match form {
                DataBinForm::Precincts => Order::Precincts,
                DataBinForm::Tiles => Order::TileParts {
                    complete: held_tile.complete,
                },
            },
            sop: style.sop_markers,
            eph: style.eph_markers,
            packed,
            reading: RefCell::new(Reading {
                runs,
                current: 0,
                headers: 0,
                passed: 0,
                failure: None,
            }),
            out: RefCell::new(&mut out),
            left: Cell::new(&[]),
            more: Cell::new(false),
            base: Cell::new(0),
            short: Cell::new(false),
            written: Cell::new(0),
            absent: Cell::new(0),
        };
        let result = walk_tile_packets(
            &index.scope,
            rect,
            &source,
            None,
            None,
            None,
            PacketOrganisationConfig::GENERAL_PART1,
            HtCodingSetRetention::Complete,
            Some(&mut |packet: WalkedPacket<'_>| source.write(&packet)),
        );
        if let Some(failure) = source.reading.borrow_mut().failure.take() {
            return Err(failure);
        }
        result.map_err(|error| match error {
            CodestreamError::TruncatedInput { .. } => {
                damaged("a data-bin that is whole ends inside a packet")
            }
            error => error,
        })?;
        source.check_end()?;
        rebuilt.packets += source.written.get();
        rebuilt.absent_packets += source.absent.get();
        end_tile_part(&mut out.bytes, start)?;
    }
    out.put(&Marker::Eoc.code().to_be_bytes())?;
    rebuilt.bytes = out.bytes;
    Ok(CodestreamRebuild::Rebuilt(rebuilt))
}

/// Give the tile-part that starts at `start` and ends here its length.
fn end_tile_part(bytes: &mut [u8], start: usize) -> Result<()> {
    let length = u32::try_from(bytes.len() - start).map_err(|_| {
        unsupported(
            None,
            Some(Marker::Sot),
            UnsupportedConstruct::PacketDecode,
            "a tile whose packets are longer than one tile-part can say",
        )
    })?;
    bytes[start + 6..start + 10].copy_from_slice(&length.to_be_bytes());
    Ok(())
}

/// What is held of each precinct of a tile, in the order of
/// [`TileGrid::slot`].
fn precinct_runs<'a>(
    grid: &TileGrid,
    held: &dyn Fn(DataBin) -> Option<HeldDataBin<'a>>,
) -> Result<Vec<Run<'a>>> {
    let mut runs = Vec::new();
    runs.try_reserve_exact(grid.precincts)
        .map_err(|_| CodestreamError::allocation_failed())?;
    let components = grid.components.len() as u64;
    for (component, places) in grid.components.iter().enumerate() {
        let count: u32 = places.resolutions.iter().map(|one| one.count).sum();
        for sequence in 0..count {
            let number = precinct_number(
                u64::from(grid.tile),
                grid.tiles,
                component as u64,
                components,
                u64::from(sequence),
            );
            runs.push(
                held(DataBin::Precinct(number)).map_or(Run::new(&[], false), |bin| {
                    Run::new(bin.bytes, bin.complete)
                }),
            );
        }
    }
    Ok(runs)
}
