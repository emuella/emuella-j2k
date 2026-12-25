//! Every byte of a codestream is in one data-bin of each kind of stream, the
//! data-bins hold what the standard puts in them, and a plan holds what a
//! decode of its window needs.
//!
//! The expected values of the hand-built streams follow from ISO/IEC
//! 15444-9:2023 A.2.2 and A.3 and from the packet headers of ISO/IEC
//! 15444-1:2024 B.10, as each comment works them out.

mod metadata;
mod rebuild;

use crate::*;
use alloc::vec::Vec;
use alloc::{format, vec};
use codestream::general_part1_fixture::{
    SyntheticBand, SyntheticPacketHeaders as Headers, SyntheticPacketLengths as Lengths,
    SyntheticPoc, SyntheticSpec, SyntheticTileOverride, SyntheticTilePartOrder, encode,
    repeat_precincts, synthetic_component,
};
use std::sync::Mutex;

/// A source that notes every range read from it, and that can fail.
pub(super) struct Noted<'a> {
    bytes: &'a [u8],
    reads: Mutex<Vec<(usize, usize)>>,
    fail_from: Mutex<usize>,
}

impl<'a> Noted<'a> {
    pub(super) fn new(bytes: &'a [u8]) -> Self {
        Self {
            bytes,
            reads: Mutex::new(Vec::new()),
            fail_from: Mutex::new(usize::MAX),
        }
    }

    pub(super) fn take(&self) -> Vec<(usize, usize)> {
        core::mem::take(&mut self.reads.lock().unwrap())
    }

    fn fail_from(&self, read: usize) {
        *self.fail_from.lock().unwrap() = read;
    }
}

impl CodestreamSource for Noted<'_> {
    fn len(&self) -> core::result::Result<u64, SourceError> {
        Ok(self.bytes.len() as u64)
    }

    fn read_exact_at(
        &self,
        offset: u64,
        output: &mut [u8],
    ) -> core::result::Result<(), SourceError> {
        let mut reads = self.reads.lock().unwrap();
        if reads.len() >= *self.fail_from.lock().unwrap() {
            let length = output.len() as u64;
            let message = "the medium failed";
            return Err(SourceError::new(
                SourceErrorKind::Io,
                offset,
                length,
                0,
                message,
            ));
        }
        reads.push((offset as usize, output.len()));
        SliceSource::new(self.bytes).read_exact_at(offset, output)
    }
}

/// The whole of a data-bin that is not a precinct's, read in pieces of
/// `piece` bytes.
pub(super) fn whole<S: CodestreamSource>(
    index: &DataBinIndex<S>,
    bin: DataBin,
    piece: usize,
) -> Vec<u8> {
    let length = index.length(bin).unwrap() as usize;
    let mut bytes = vec![0; length];
    for (at, part) in bytes.chunks_mut(piece).enumerate() {
        assert!(index.read(bin, (at * piece) as u64, part).unwrap());
    }
    let mut more = vec![0; length + 1];
    assert!(!index.read(bin, 0, &mut more).unwrap());
    assert!(!index.read(bin, 1, &mut more[1..]).unwrap());
    assert!(!index.read(bin, length as u64 + 1, &mut []).unwrap());
    assert!(!index.read(bin, u64::MAX, &mut [0]).unwrap());
    bytes
}

fn precinct<S: CodestreamSource>(
    index: &DataBinIndex<S>,
    tile: &TileBins,
    number: u64,
    piece: usize,
) -> Vec<u8> {
    let length = tile.layer_end(number, u64::MAX).unwrap() as usize;
    let mut bytes = vec![0; length];
    for (at, part) in bytes.chunks_mut(piece).enumerate() {
        let offset = (at * piece) as u64;
        assert!(index.read_precinct(tile, number, offset, part).unwrap());
    }
    let mut more = vec![0; length + 1];
    assert!(!index.read_precinct(tile, number, 0, &mut more).unwrap());
    assert!(
        !index
            .read_precinct(tile, number, u64::MAX, &mut [0])
            .unwrap()
    );
    bytes
}

/// Every precinct of a tile, by component, resolution and place.
fn places(index: &TileBins, components: u16) -> Vec<PrecinctPlace> {
    let mut places = Vec::new();
    for component in 0..components {
        for resolution in 0.. {
            let Some([across, down]) = index.precinct_grid(component, resolution) else {
                break;
            };
            places.extend((0..across * down).map(|position| PrecinctPlace {
                tile: index.tile(),
                component,
                resolution,
                position,
            }));
        }
    }
    places
}

/// One tile-part, found by walking the markers.
struct Walked {
    tile: u32,
    start: usize,
    /// Its marker segments after SOT.
    segments: (usize, usize),
    end: usize,
}

/// The end, in the data-bin of the tile with these tile-parts, of the byte
/// before `offset` of the codestream.
fn in_tile(parts: &[&Walked], offset: usize) -> u64 {
    let mut before = 0;
    for part in parts {
        if offset > part.start && offset <= part.end {
            return (before + offset - part.start) as u64;
        }
        before += part.end - part.start;
    }
    0
}

fn be16(bytes: &[u8], at: usize) -> usize {
    usize::from(u16::from_be_bytes([bytes[at], bytes[at + 1]]))
}

/// The end of the main header and every tile-part, without the index.
fn walk(bytes: &[u8]) -> (usize, Vec<Walked>) {
    let mut at = 2;
    while bytes[at..at + 2] != [0xff, 0x90] {
        at += 2 + be16(bytes, at + 2);
    }
    let main = at;
    let mut parts = Vec::new();
    while bytes[at..at + 2] == [0xff, 0x90] {
        let length = u32::from_be_bytes(bytes[at + 6..at + 10].try_into().unwrap()) as usize;
        let end = if length == 0 {
            bytes.len() - 2
        } else {
            at + length
        };
        let first = at + 2 + be16(bytes, at + 2);
        let mut last = first;
        while bytes[last..last + 2] != [0xff, 0x93] {
            last += 2 + be16(bytes, last + 2);
        }
        parts.push(Walked {
            tile: be16(bytes, at + 4) as u32,
            start: at,
            segments: (first, last),
            end,
        });
        at = end;
    }
    assert_eq!(bytes[at..], [0xff, 0xd9]);
    (main, parts)
}

/// Encode `spec` with `components` components of 8 bits.
fn stream(spec: &SyntheticSpec, components: usize) -> Vec<u8> {
    let components: Vec<_> = (0..components)
        .map(|component| {
            let (width, height) = spec.component_dimensions(component);
            synthetic_component(8, false, width, height, 11 + component as u32)
        })
        .collect();
    encode(spec, &components)
}

const PROGRESSIONS: [ProgressionOrder; 5] = [
    ProgressionOrder::Lrcp,
    ProgressionOrder::Rlcp,
    ProgressionOrder::Rpcl,
    ProgressionOrder::Pcrl,
    ProgressionOrder::Cprl,
];

/// A tiled image of odd origin, whose three components are sampled
/// differently, with small precincts, two layers and several tile-parts.
fn spread(progression: ProgressionOrder) -> SyntheticSpec {
    let mut spec = SyntheticSpec::new(61, 45);
    spec.image_origin = (5, 3);
    spec.tile_origin = (2, 1);
    spec.tile_size = Some((36, 28));
    spec.sampling = vec![(1, 1), (2, 1), (2, 2)];
    spec.code_block_exponents = (2, 3);
    spec.precincts = Some(vec![(2, 3), (3, 3), (4, 3)]);
    spec.layers = 2;
    spec.progression = progression;
    spec.tile_parts = 3;
    spec
}

/// The streams that every reading must hold for, each with its number of
/// components.
fn streams() -> Vec<(alloc::string::String, Vec<u8>, u16)> {
    let mut streams = Vec::new();
    let mut add = |name: alloc::string::String, spec: &SyntheticSpec| {
        streams.push((name, stream(spec, 3), 3));
    };
    for progression in PROGRESSIONS {
        for headers in [Headers::InBitStream, Headers::Ppm, Headers::Ppt] {
            let mut spec = spread(progression);
            spec.packet_headers = headers;
            if progression == ProgressionOrder::Rlcp || progression == ProgressionOrder::Cprl {
                spec.tile_part_order = SyntheticTilePartOrder::Interleaved;
            }
            add(format!("{progression:?} {headers:?}"), &spec);
        }
    }

    let mut spec = spread(ProgressionOrder::Rpcl);
    spec.tile_parts = 1;
    spec.packet_lengths = Lengths::Plt;
    let measured = |spec: &SyntheticSpec| {
        codestream::part2_fixture::with_precinct_lengths_in_tile_parts(&stream(spec, 3), 2)
    };
    let lengths = measured(&spec);
    spec.irreversible = true;
    spec.code_block_style = 0x40;
    let high_throughput_lengths = measured(&spec);

    let mut spec = spread(ProgressionOrder::Lrcp);
    spec.sop = true;
    spec.eph = true;
    spec.tlm = true;
    spec.packet_lengths = Lengths::Both;
    add("markers".into(), &spec);
    spec.packet_headers = Headers::Ppt;
    spec.ppt_in_first_tile_part = true;
    add("markers and PPT in the first tile-part".into(), &spec);

    let volume = |resolution_start, resolution_end, layer_end, progression| SyntheticPoc {
        resolution_start,
        component_start: 0,
        layer_end,
        resolution_end,
        component_end: 3,
        progression,
    };
    let mut spec = spread(ProgressionOrder::Lrcp);
    spec.pocs = vec![
        volume(0, 2, 1, ProgressionOrder::Rpcl),
        volume(0, 3, 2, ProgressionOrder::Cprl),
    ];
    add("progression volumes".into(), &spec);
    let mut spec = spread(ProgressionOrder::Lrcp);
    spec.tile_parts = 1;
    let mut tile = SyntheticTileOverride::new(1, spec.clone());
    tile.poc_segments = vec![
        vec![volume(0, 3, 1, ProgressionOrder::Pcrl)],
        vec![volume(0, 3, 2, ProgressionOrder::Rlcp)],
    ];
    let mut coding = spec.clone();
    coding.decomposition_levels = 1;
    coding.precincts = Some(vec![(3, 3), (3, 4)]);
    tile.component_coding = vec![(1, coding)];
    spec.tile_overrides = vec![tile];
    add("a tile with its own coding".into(), &spec);

    let mut spec = spread(ProgressionOrder::Rpcl);
    spec.irreversible = true;
    spec.code_block_style = 0x40;
    add("high throughput".into(), &spec);
    spec.irreversible = false;
    spec.code_block_style = 0xc0;
    spec.part15_population = 0xc000;
    spec.mixed_classic_blocks = true;
    add("mixed block coders".into(), &spec);

    let mut spec = spread(ProgressionOrder::Pcrl);
    spec.code_block_exponents = (2, 2);
    spec.decomposition_segments = vec![(codestream::part2_fixture::DFS, vec![1, 2, 0x90])];
    spec.decompose(
        0x81,
        vec![
            SyntheticBand::Across(vec![SyntheticBand::Coded]),
            SyntheticBand::Joint(vec![SyntheticBand::Coded; 3]),
        ],
    );
    add("a decomposition of Part 2".into(), &spec);
    streams.push(("precinct lengths".into(), lengths, 3));
    streams.push((
        "precinct lengths of high throughput".into(),
        high_throughput_lengths,
        3,
    ));
    streams
}

/// Open the last tile-part's length, so that its SOT says it runs to EOC.
fn open_ended(mut bytes: Vec<u8>) -> Vec<u8> {
    let last = walk(&bytes).1.pop().unwrap().start;
    bytes[last + 6..last + 10].fill(0);
    bytes
}

#[test]
fn data_bins_hold_every_byte_once() {
    let mut streams = streams();
    let (_, bytes, components) = &streams[0];
    let last = (
        "no last length".into(),
        open_ended(bytes.clone()),
        *components,
    );
    streams.push(last);
    streams.extend(rebuild::part2::encoded_streams());
    for (name, bytes, components) in &streams {
        let noted = Noted::new(bytes);
        let index = DataBinIndex::open(&noted).unwrap_or_else(|error| panic!("{name}: {error}"));
        let (main, parts) = walk(bytes);
        assert_eq!(
            whole(&index, DataBin::MainHeader, 100),
            bytes[..main],
            "{name}"
        );
        assert_eq!(whole(&index, DataBin::Metadata(0), 1), [], "{name}");
        let tiles = index.tiles().unwrap();
        let count = parts.iter().map(|part| part.tile).max().unwrap() + 1;
        assert_eq!(index.length(DataBin::Tile(count)), None);
        assert_eq!(index.length(DataBin::TileHeader(count)), None);
        assert_eq!(index.length(DataBin::Tile(65536)), None);
        assert_eq!(index.length(DataBin::Metadata(1)), None);
        assert!(tiles.bins(count).unwrap().is_none());

        // SOT, SOD and EOC are in no data-bin of a JPP-stream (A.3.3).
        let mut left = bytes.clone();
        left[..main].fill(0);
        let mut held = vec![0_u8; bytes.len()];
        held[..main].fill(1);
        held[bytes.len() - 2..].fill(1);
        for part in &parts {
            held[part.start..part.segments.0].fill(1);
            held[part.segments.1..part.segments.1 + 2].fill(1);
        }
        let mut numbers = Vec::new();
        for tile in 0..count {
            let own: Vec<_> = parts.iter().filter(|part| part.tile == tile).collect();
            let expected = own.iter().map(|part| &bytes[part.start..part.end]);
            assert_eq!(
                whole(&index, DataBin::Tile(tile), 211),
                expected.collect::<Vec<_>>().concat(),
                "{name}"
            );
            noted.take();
            let header = whole(&index, DataBin::TileHeader(tile), usize::MAX);
            for (start, length) in noted.take() {
                held[start..start + length].iter_mut().for_each(|n| *n += 1);
            }
            let expected = own
                .iter()
                .map(|part| &bytes[part.segments.0..part.segments.1]);
            assert_eq!(header, expected.collect::<Vec<_>>().concat(), "{name}");

            let bins = tiles
                .bins(tile)
                .unwrap_or_else(|error| panic!("{name}: {error}"))
                .unwrap();
            assert_eq!((bins.tile(), bins.layers()), (tile, 2));
            let precincts = (0..10_000).filter(|id| bins.place(*id).is_some());
            assert_eq!(bins.packet_count(), precincts.count() * 2, "{name}");
            assert_eq!(bins.tile_parts() as usize, own.len());
            let mut start = 0;
            for (number, part) in own.iter().enumerate() {
                let end = start + (part.end - part.start) as u64;
                assert_eq!(bins.tile_part(number as u32), Some([start, end]));
                let bin = DataBin::Tile(tile);
                assert_eq!(index.boundary(bin, end), Some(end));
                assert_eq!(index.boundary(bin, end - 1), Some(start));
                start = end;
            }
            assert_eq!(bins.tile_part(own.len() as u32), None);

            // A.3.2.1 numbers a component's precincts from the lowest
            // resolution up.
            let mut before = [0_u64; 3];
            let mut ends = Vec::new();
            for place in places(&bins, *components) {
                let sequence = &mut before[usize::from(place.component)];
                let number = u64::from(tile)
                    + (u64::from(place.component) + *sequence * u64::from(*components))
                        * u64::from(count);
                *sequence += 1;
                assert_eq!(bins.precinct(place), Some(number), "{name}");
                assert_eq!(bins.place(number), Some(place), "{name}");
                assert_eq!(bins.place(number + 1), None, "{name}");
                numbers.push(number);

                noted.take();
                let content = precinct(&index, &bins, number, usize::MAX);
                let (mut read, mut last_read) = (Vec::new(), 0);
                for (start, length) in noted.take() {
                    last_read = last_read.max(start + length);
                    held[start..start + length].iter_mut().for_each(|n| *n += 1);
                    read.extend_from_slice(&bytes[start..start + length]);
                }
                assert_eq!(content, read, "{name}");
                ends.push((place, in_tile(&own, last_read)));
                assert_eq!(precinct(&index, &bins, number, 3), content, "{name}");

                let first = bins.layer_end(number, 1).unwrap();
                assert_eq!(bins.layer_end(number, 0), Some(0));
                assert_eq!(bins.layer_end(number, 2), Some(content.len() as u64));
                assert_eq!(bins.layers_complete(number, content.len() as u64), Some(2));
                if first > 0 {
                    assert_eq!(bins.layers_complete(number, first - 1), Some(0));
                }
                if first < content.len() as u64 {
                    assert_eq!(bins.layers_complete(number, first), Some(1));
                }
                if name.starts_with("markers") {
                    // Each packet starts with its SOP marker segment, and the
                    // first layer's comes earlier in the tile.
                    let first = first as usize;
                    assert_eq!(content[..4], [0xff, 0x91, 0, 4], "{name}");
                    assert_eq!(content[first..first + 4], [0xff, 0x91, 0, 4], "{name}");
                    assert!(be16(&content, 4) < be16(&content, first + 4), "{name}");
                }
            }
            // A.2.2: `n` is what is missing until every component with `n`
            // levels or more has all but its `n` highest resolutions. An empty
            // packet whose header is packed ends where it stands, which no
            // byte shows.
            let levels = [0, 1, 2].map(|component| {
                let has = |level: &u8| bins.precinct_grid(component, *level).is_some();
                (0..).take_while(has).count() as u8 - 1
            });
            for missing in 0..=2 {
                let end = ends
                    .iter()
                    .filter(|(place, _)| {
                        place.resolution + missing <= levels[usize::from(place.component)]
                    })
                    .map(|(_, end)| *end)
                    .max()
                    .unwrap();
                assert!(bins.levels_missing(end - 1) > missing, "{name}");
                if !name.contains("Pp") && !name.contains("PPT") {
                    assert!(bins.levels_missing(end) <= missing, "{name}");
                }
            }
            assert_eq!(bins.levels_missing(0), 3, "{name}");
            assert_eq!(bins.levels_missing(start), 0, "{name}");
            let beyond = u64::from(count) * u64::from(*components) * before.iter().max().unwrap();
            assert_eq!(bins.place(u64::from(tile) + beyond), None);
            assert_eq!(bins.layer_end(u64::from(tile) + beyond, 1), None);
            assert_eq!(bins.place(u64::MAX), None);
        }
        let every = numbers.len();
        numbers.sort_unstable();
        numbers.dedup();
        assert_eq!(numbers.len(), every, "{name}: two precincts of one number");
        let wrong = held.iter().position(|times| *times != 1);
        assert_eq!(wrong, None, "{name}: a byte that is not in one data-bin");
    }
}

/// The packets of a precinct are those that a PLT marker segment measures,
/// which this library did not read.
#[test]
fn packets_have_the_lengths_that_plt_gives() {
    for headers in [Headers::InBitStream, Headers::Ppt] {
        let mut spec = spread(ProgressionOrder::Rpcl);
        spec.packet_lengths = Lengths::Plt;
        spec.packet_headers = headers;
        let bytes = stream(&spec, 3);
        let index = DataBinIndex::open(SliceSource::new(&bytes)).unwrap();
        let tiles = index.tiles().unwrap();
        for tile in 0..4 {
            let mut expected = Vec::new();
            for part in walk(&bytes).1.iter().filter(|part| part.tile == tile) {
                let mut at = part.segments.0;
                while at < part.segments.1 {
                    let end = at + 2 + be16(&bytes, at + 2);
                    if bytes[at..at + 2] == [0xff, 0x58] {
                        let mut length = 0;
                        for byte in &bytes[at + 5..end] {
                            length = length << 7 | u64::from(byte & 0x7f);
                            if byte & 0x80 == 0 {
                                expected.push(length);
                                length = 0;
                            }
                        }
                    }
                    at = end;
                }
            }
            let bins = tiles.bins(tile).unwrap().unwrap();
            let mut found = Vec::new();
            for place in places(&bins, 3) {
                let number = bins.precinct(place).unwrap();
                let first = bins.layer_end(number, 1).unwrap();
                found.extend([first, bins.layer_end(number, 2).unwrap() - first]);
            }
            expected.sort_unstable();
            found.sort_unstable();
            assert_eq!(found, expected);
        }
    }
}

/// SIZ, COD and QCD of an 8-bit component of unit sampling.
fn headers(size: [u32; 2], tile: [u32; 2], scod: u8, layers: u8, levels: u8) -> Vec<u8> {
    let mut bytes = vec![0xff, 0x4f, 0xff, 0x51, 0, 41, 0, 0];
    for field in [size, [0, 0], tile, [0, 0]].concat() {
        bytes.extend(field.to_be_bytes());
    }
    bytes.extend([0, 1, 7, 1, 1]);
    // LRCP, no component transform, code-blocks of 16 by 16 and the 5-3
    // transform.
    bytes.extend([0xff, 0x52, 0, 12, scod, 0, 0, layers, 0, levels, 2, 2, 0, 1]);
    // Three guard bits and no quantization.
    bytes.extend([0xff, 0x5c, 0, 4 + 3 * levels, 0x60]);
    bytes.push(8 << 3);
    for _ in 0..levels {
        bytes.extend([9 << 3, 9 << 3, 10 << 3]);
    }
    bytes
}

/// Give both resolutions of [`headers`] precincts of this PPy and PPx.
fn explicit_precincts(bytes: &mut Vec<u8>, exponents: u8) {
    let cod = bytes
        .windows(2)
        .position(|pair| pair == [0xff, 0x52])
        .unwrap();
    bytes[cod + 3] = 14;
    bytes.splice(cod + 14..cod + 14, [exponents; 2]);
}

fn tile_part(tile: u8, part: u8, segments: &[u8], payload: &[u8]) -> Vec<u8> {
    let length = 14 + segments.len() + payload.len();
    let mut bytes = vec![0xff, 0x90, 0, 10, 0, tile, 0, 0, 0, length as u8, part, 0];
    bytes.extend_from_slice(segments);
    bytes.extend([0xff, 0x93]);
    bytes.extend_from_slice(payload);
    bytes
}

/// Two tiles of 4 by 4 samples with one level and two layers, so four packets
/// in each tile: layer 0 of the low and the high resolution, then layer 1.
///
/// Each resolution is one precinct. That of the low one has one code-block, so
/// its packet header is one bit for "not empty", the inclusion, the missing
/// bit-planes, the passes, the change of Lblock and three bits of length.
fn worked() -> Vec<u8> {
    let mut bytes = headers([8, 4], [4, 4], 2, 2, 1);
    // Included at once, no missing bit-plane, one pass, two bytes:
    // 1 1 1 0 0 010. Then an empty packet.
    let first = tile_part(0, 0, &[], &[0xe2, 0x11, 0x22, 0x00]);
    // Two empty packets. Then a first inclusion in layer 1, which the tag tree
    // gives as 0 1: 1 01 1 0 0 001. Then an empty packet.
    let other = tile_part(1, 0, &[], &[0x00, 0x00, 0xb0, 0x80, 0x33, 0x00]);
    // Included before, one pass, one byte: 1 1 0 0 001 0. Then an empty
    // packet, the fourth of the tile, after its SOP marker segment.
    let comment = [0xff, 0x64, 0, 5, 0, 1, b'n'];
    let last = [0xc2, 0x44, 0xff, 0x91, 0, 4, 0, 3, 0x00];
    bytes.extend(first);
    bytes.extend(other);
    bytes.extend(tile_part(0, 1, &comment, &last));
    bytes.extend([0xff, 0xd9]);
    bytes
}

#[test]
fn a_worked_codestream_has_its_data_bins() {
    let bytes = worked();
    let index = DataBinIndex::open(SliceSource::new(&bytes)).unwrap();
    assert_eq!(index.image_area(), [[0, 0], [8, 4]]);
    assert_eq!(index.component_count(), 1);
    assert_eq!(index.tile_grid(), [2, 1]);
    let tiles = index.tiles().unwrap();
    let bins = [0, 1].map(|tile| tiles.bins(tile).unwrap().unwrap());

    // Precinct s of tile t is number t + 2s.
    let read = |number| precinct(&index, &bins[number as usize % 2], number, 2);
    assert_eq!(read(0), [0xe2, 0x11, 0x22, 0xc2, 0x44]);
    assert_eq!(read(1), [0x00, 0xb0, 0x80, 0x33]);
    assert_eq!(read(2), [0x00, 0xff, 0x91, 0, 4, 0, 3, 0x00]);
    assert_eq!(read(3), [0x00, 0x00]);
    assert_eq!(bins[0].place(1), None);
    assert_eq!(bins[1].place(4), None);
    for (number, ends) in [(0, [3, 5]), (1, [1, 4]), (2, [1, 8]), (3, [1, 2])] {
        let bins = &bins[number as usize % 2];
        for bytes in 0..10 {
            let complete = ends.iter().filter(|end| **end <= bytes).count() as u16;
            assert_eq!(bins.layers_complete(number, bytes), Some(complete));
        }
        for layers in 1..4 {
            let end = ends[(layers - 1).min(1)];
            assert_eq!(bins.layer_end(number, layers as u64), Some(end));
        }
    }

    // The comment is all that the tile-part headers have.
    assert_eq!(
        whole(&index, DataBin::TileHeader(0), 9)[..4],
        [0xff, 0x64, 0, 5]
    );
    assert_eq!(index.length(DataBin::TileHeader(0)), Some(7));
    assert_eq!(index.length(DataBin::TileHeader(1)), Some(0));
    assert_eq!(index.boundary(DataBin::TileHeader(0), 6), Some(0));
    assert_eq!(index.boundary(DataBin::TileHeader(0), 7), Some(7));

    // Tile-parts of 14 + 4 and 14 + 7 + 9 bytes. The low resolution is
    // complete with the first packet of the second, at 18 + 21 + 2, and the
    // high one with its last.
    assert_eq!(bins[0].tile_part(0), Some([0, 18]));
    assert_eq!(bins[0].tile_part(1), Some([18, 48]));
    let missing = |bytes| bins[0].levels_missing(bytes);
    assert_eq!(
        [0, 18, 40, 41, 47, 48, 99].map(missing),
        [2, 2, 2, 1, 1, 0, 0]
    );
    // 14 + 5 and 14 + 6.
    let missing = |bytes| bins[1].levels_missing(bytes);
    assert_eq!([18, 19, 20].map(missing), [2, 1, 0]);
    let boundary = |at| index.boundary(DataBin::Tile(0), at);
    assert_eq!(
        [0, 17, 18, 47, 48].map(boundary),
        [0, 0, 18, 18, 48].map(Some)
    );

    // One layer of the whole image: what it needs of tile 0 ends with the
    // second packet, and of tile 1 too.
    let one = DataBinWindow::new(0, [0, 0], [8, 4]).with_layers(Some(1));
    assert_eq!(bins.each_ref().map(|bins| bins.window_end(&one)), [18, 16]);
    // The low resolution of the right half, in both layers.
    let half = DataBinWindow::new(1, [2, 0], [4, 2]);
    assert_eq!(bins.each_ref().map(|bins| bins.window_end(&half)), [0, 19]);
    let steps: Vec<_> = tiles.plan(&half).unwrap().precinct_steps().collect();
    let step = |bin, amount| DataBinStep { bin, amount };
    assert_eq!(
        steps,
        [
            step(DataBin::MainHeader, DataBinAmount::Whole),
            step(DataBin::TileHeader(1), DataBinAmount::Whole),
            step(DataBin::Precinct(1), DataBinAmount::Layers(1)),
            step(DataBin::Precinct(1), DataBinAmount::Layers(2)),
        ]
    );
    let plan = tiles.plan(&one).unwrap();
    assert_eq!(plan.tiles(), [0, 1]);
    // Two tiles with two resolutions each.
    assert_eq!((plan.layers(), plan.run_count()), (1, 4));
    let nothing = tiles.plan(&DataBinWindow::new(0, [8, 4], [9, 9])).unwrap();
    assert_eq!((nothing.layers(), nothing.run_count()), (0, 0));
    let order: Vec<_> = plan.precinct_steps().skip(3).map(|step| step.bin).collect();
    assert_eq!(order, [0, 1, 2, 3].map(DataBin::Precinct));
}

/// One row of 64 samples in precincts of 8, with one level.
///
/// The samples 20 to 27 come from places 18 to 29 of their resolution, as the
/// 5-3 transform reaches two further: its precincts 2 and 3. The low-pass half
/// of those places is 9 to 14, in precinct 1.
#[test]
fn a_plan_takes_the_precincts_that_synthesis_reaches() {
    let mut bytes = headers([64, 1], [64, 1], 1, 1, 1);
    explicit_precincts(&mut bytes, 0x33);
    // Four precincts, then eight.
    bytes.extend(tile_part(0, 0, &[], &[0; 12]));
    bytes.extend([0xff, 0xd9]);
    let index = DataBinIndex::open(SliceSource::new(&bytes)).unwrap();
    let tiles = index.tiles().unwrap();
    let plan = |discard, start, end| -> Vec<u64> {
        tiles
            .plan(&DataBinWindow::new(discard, [start, 0], [end, 1]))
            .unwrap()
            .precinct_steps()
            .filter_map(|step| match step.bin {
                DataBin::Precinct(number) => Some(number),
                _ => None,
            })
            .collect()
    };
    // The high resolution's precinct p is number 4 + p.
    assert_eq!(plan(0, 20, 28), [1, 4 + 2, 4 + 3]);
    // 18 to 21 reach 16 to 23: one precinct of each.
    assert_eq!(plan(0, 18, 22), [1, 4 + 2]);
    assert_eq!(plan(0, 0, 1), [0, 4]);
    assert_eq!(plan(0, 63, 64), [3, 4 + 7]);
    assert_eq!(plan(1, 8, 17), [1, 2]);
    // The lowest resolution serves where more halvings are asked for: 2 to 4
    // of a quarter is 3 to 8 of a half, whose edges move outwards.
    assert_eq!(plan(2, 2, 4), [0]);
    assert_eq!(plan(2, 2, 5), [0, 1]);
    // And 4 of a quarter is 7 and 8 of a half.
    assert_eq!(plan(2, 4, 5), [0, 1]);
    assert_eq!(plan(255, 0, 1), [0, 1, 2, 3]);
    assert_eq!(plan(0, 64, 90), []);
    assert_eq!(plan(0, 5, 5), []);
    assert_eq!(plan(0, u64::MAX - 1, u64::MAX), []);
    assert_eq!(plan(0, 0, u64::MAX).len(), 12);
}

/// One row from column 5 up to 37 of the reference grid, with a component that
/// has every fourth column. Its first sample is number 2, at column 8, and
/// shows from column 5 on, where the image starts.
#[test]
fn a_plan_takes_the_first_sample_before_its_own_column() {
    let codestream = |tile_size: u32, tile_origin: u32, exponents: Option<u8>| {
        let mut bytes = headers([37, 1], [tile_size, 1], 0, 1, 1);
        // XOsiz and XTOsiz.
        bytes[16..20].copy_from_slice(&5_u32.to_be_bytes());
        bytes[32..36].copy_from_slice(&tile_origin.to_be_bytes());
        // Two components, and so three bytes more.
        bytes[5] = 44;
        bytes[41] = 2;
        bytes.splice(45..45, [7, 4, 1]);
        if let Some(exponents) = exponents {
            let cod = bytes
                .windows(2)
                .position(|pair| pair == [0xff, 0x52])
                .unwrap();
            bytes[cod + 4] = 1;
            explicit_precincts(&mut bytes, exponents);
        }
        bytes
    };
    let plan = |index: &DataBinIndex<SliceSource<'_>>, window: &DataBinWindow| {
        let tiles = index.tiles().unwrap();
        let plan = tiles.plan(window).unwrap();
        let precincts: Vec<u64> = plan
            .precinct_steps()
            .filter_map(|step| match step.bin {
                DataBin::Precinct(number) => Some(number),
                _ => None,
            })
            .collect();
        (plan.tiles().to_vec(), precincts)
    };
    let of = |discard, start, end| {
        DataBinWindow::new(discard, [start, 0], [end, 1]).with_components(Some(vec![1]))
    };

    // One tile, in precincts of 2. The samples 2 to 9 of the second component
    // are in four of them, and the samples 1 to 4 of its low resolution in
    // three. Those of the first component are in 17 and 9.
    let mut bytes = codestream(37, 0, Some(0x11));
    bytes.extend(tile_part(0, 0, &[], &[0; 9 + 3 + 17 + 4]));
    bytes.extend([0xff, 0xd9]);
    let index = DataBinIndex::open(SliceSource::new(&bytes)).unwrap();
    // Sample 2 reaches 4: two precincts, over the low samples 1 and 2 in two.
    // Precinct s of the component is number 1 + 2s.
    let first = (vec![0], vec![1, 3, 1 + 2 * 3, 1 + 2 * 4]);
    assert_eq!(plan(&index, &of(0, 5, 6)), first);
    assert_eq!(plan(&index, &of(0, 5, 8)), first);
    assert_eq!(plan(&index, &of(0, 8, 9)), first);
    assert_eq!(plan(&index, &of(0, 0, 5)), (vec![], vec![]));
    let bins = index.tiles().unwrap().bins(0).unwrap().unwrap();
    // The second precinct of the high resolution ends the 31st packet.
    assert_eq!(bins.window_end(&of(0, 5, 8)), 14 + 31);
    assert_eq!(bins.window_end(&of(0, 0, 5)), 0);
    // Halved, the image starts at 3 and the first sample is at 4. Halved again
    // and again, the image starts at 2 and at 1, and that sample still serves.
    assert_eq!(plan(&index, &of(1, 3, 4)), (vec![0], vec![1]));
    assert_eq!(plan(&index, &of(1, 0, 3)), (vec![], vec![]));
    assert_eq!(plan(&index, &of(2, 2, 3)), (vec![0], vec![1]));
    assert_eq!(plan(&index, &of(2, 0, 2)), (vec![], vec![]));
    assert_eq!(plan(&index, &of(3, 1, 2)), (vec![0], vec![1]));

    // The most levels, and halvings without end: one sample in all.
    let mut bytes = headers([4, 1], [4, 1], 0, 1, 32);
    bytes.extend(tile_part(0, 0, &[], &[0; 3]));
    bytes.extend([0xff, 0xd9]);
    let index = DataBinIndex::open(SliceSource::new(&bytes)).unwrap();
    for discard in [32, 64, 71, 72, 73, 255] {
        let window = DataBinWindow::new(discard, [0, 0], [1, 1]);
        assert_eq!(plan(&index, &window), (vec![0], vec![0]), "{discard}");
    }

    // Six tiles from column 1, each of 6 columns. The first has the columns 5
    // and 6 of the image and none of the component's samples, so the second
    // has the sample that shows there. Precinct s of component c in tile t is
    // number t + 6(c + 2s).
    let mut bytes = codestream(6, 1, None);
    for tile in 0..6 {
        bytes.extend(tile_part(tile, 0, &[], &[0; 4]));
    }
    bytes.extend([0xff, 0xd9]);
    let index = DataBinIndex::open(SliceSource::new(&bytes)).unwrap();
    assert_eq!(plan(&index, &of(0, 5, 7)), (vec![1], vec![7, 19]));
    assert_eq!(
        plan(&index, &of(0, 5, 7).with_components(None)),
        (vec![0, 1], vec![0, 7, 12, 19])
    );
}

/// Spoil the body of every packet that a plan leaves out: the window must
/// decode to the same samples.
#[test]
fn a_plan_holds_what_its_window_needs() {
    let mut specs = Vec::new();
    for irreversible in [false, true] {
        let mut spec = SyntheticSpec::new(150, 122);
        spec.image_origin = (6, 10);
        spec.tile_size = Some((96, 160));
        spec.irreversible = irreversible;
        spec.code_block_exponents = (2, 2);
        spec.precincts = Some(vec![(2, 3), (3, 3), (3, 4)]);
        spec.packet_headers = Headers::Ppt;
        spec.tile_parts = 16;
        spec.layers = 2;
        specs.push(spec.clone());
        spec.component_transform = true;
        specs.push(spec.clone());
        spec.component_transform = false;
        spec.sampling = vec![(1, 1), (2, 1), (2, 2)];
        specs.push(spec.clone());
        spec.sampling.clear();
        let mut coding = spec.clone();
        coding.decomposition_levels = 1;
        coding.precincts = Some(vec![(3, 3), (4, 3)]);
        spec.component_coding = vec![(1, coding)];
        specs.push(spec);
    }
    for (case, spec) in specs.iter().enumerate() {
        let bytes = stream(spec, 3);
        let index = DataBinIndex::open(Noted::new(&bytes)).unwrap();
        let tiles = index.tiles().unwrap();
        let bins = [0, 1].map(|tile| tiles.bins(tile).unwrap().unwrap());
        for (discard, start, end) in [
            (0_u8, [40_u64, 60_u64], [52_u64, 76_u64]),
            (0, [92, 12], [101, 33]),
            // Synthesis of the first column and row reaches the precincts
            // that end one place before them.
            (0, [41, 65], [49, 77]),
            (0, [6, 10], [7, 11]),
            (1, [47, 30], [50, 39]),
            (2, [30, 20], [38, 27]),
        ] {
            for (components, layers) in [(None, None), (Some(vec![1]), Some(1))] {
                let window = DataBinWindow::new(discard, start, end)
                    .with_components(components.clone())
                    .with_layers(layers);
                let plan = tiles.plan(&window).unwrap();
                let mut kept = alloc::collections::BTreeMap::new();
                for step in plan.precinct_steps() {
                    if let (DataBin::Precinct(number), DataBinAmount::Layers(layers)) =
                        (step.bin, step.amount)
                    {
                        let before = kept.insert(number, layers);
                        assert!(before.is_none_or(|before| before < layers));
                    }
                }
                let mut spoilt = bytes.clone();
                let (mut all, mut wanted) = (0, 0);
                index.source().take();
                for bins in &bins {
                    for place in places(bins, 3) {
                        let number = bins.precinct(place).unwrap();
                        let layers = kept.get(&number).copied().unwrap_or(0);
                        let from = bins.layer_end(number, layers).unwrap();
                        let to = bins.layer_end(number, 2).unwrap();
                        (all, wanted) = (all + to, wanted + from);
                        let mut rest = vec![0; (to - from) as usize];
                        assert!(index.read_precinct(bins, number, from, &mut rest).unwrap());
                    }
                }
                for (start, length) in index.source().take() {
                    spoilt[start..start + length].fill(0x55);
                }
                assert!(wanted * 3 < all, "case {case}: {wanted} of {all} bytes");

                let mut options = PartialDecodeOptions::default();
                let scale = 1 << discard;
                let from = [start[0] * scale - 6, start[1] * scale - 10].map(|at| at as u32);
                let size = [end[0] - start[0], end[1] - start[1]].map(|at| (at * scale) as u32);
                options.region = Some(Region {
                    x: from[0],
                    y: from[1],
                    width: size[0].min(150 - from[0]),
                    height: size[1].min(122 - from[1]),
                });
                options.resolution = ResolutionLevel::Reduced {
                    discard_levels: discard,
                };
                if let Some(components) = &components {
                    options.components = ComponentSelection::Indices(components.clone());
                }
                options.max_quality_layers = layers;
                options.target_layout = ComponentLayout::Planar;
                let decode = |bytes: &[u8]| {
                    SourceDecoder::open(SliceSource::new(bytes))
                        .unwrap()
                        .decode(&options)
                };
                let Ok(expected) = decode(&bytes) else {
                    // A component with one level serves no reduction by two.
                    assert_eq!((case % 4, discard), (3, 2));
                    continue;
                };
                assert_eq!(
                    decode(&spoilt).unwrap(),
                    expected,
                    "case {case}, {window:?}"
                );
            }
        }
    }
}

/// Where Part 2 changes the sub-bands, a plan holds every precinct of the
/// resolutions and components it needs.
#[test]
fn a_plan_of_part_2_sub_bands_takes_whole_resolutions() {
    let (_, bytes, _) = streams()
        .into_iter()
        .find(|(name, ..)| name.contains("Part 2"))
        .unwrap();
    let index = DataBinIndex::open(SliceSource::new(&bytes)).unwrap();
    let tiles = index.tiles().unwrap();
    let window = DataBinWindow::new(1, [10, 8], [11, 9]).with_components(Some(vec![0]));
    let plan = tiles.plan(&window).unwrap();
    assert_eq!(plan.tiles(), [0]);
    let bins = tiles.bins(0).unwrap().unwrap();
    let mut expected: Vec<_> = places(&bins, 1)
        .into_iter()
        .filter(|place| place.resolution < 2)
        .map(|place| DataBin::Precinct(bins.precinct(place).unwrap()))
        .collect();
    let mut found: Vec<_> = plan
        .precinct_steps()
        .filter(|step| step.amount == DataBinAmount::Layers(1))
        .map(|step| step.bin)
        .collect();
    expected.sort_unstable();
    found.sort_unstable();
    assert_eq!(found, expected);
}

/// The component transforms of Part 2 may need any codestream component.
#[test]
fn a_plan_of_a_part_2_component_transform_takes_every_component() {
    let (bytes, _) = crate::part2_decode_tests::stream(false, &[(8, false); 2]);
    let index = DataBinIndex::open(SliceSource::new(&bytes)).unwrap();
    let tiles = index.tiles().unwrap();
    let window = DataBinWindow::new(2, [0, 0], [6, 4]);
    let all: Vec<_> = tiles.plan(&window).unwrap().precinct_steps().collect();
    let one = window.with_components(Some(vec![1]));
    let one: Vec<_> = tiles.plan(&one).unwrap().precinct_steps().collect();
    // Two tiles, as the second starts at 5 of a quarter, with three
    // components of one precinct.
    assert_eq!(all.len(), 1 + 2 * (1 + 3));
    assert_eq!(one, all);
    let none = DataBinWindow::new(2, [0, 0], [6, 4]).with_components(Some(vec![3]));
    assert_eq!(tiles.plan(&none).unwrap().precinct_steps().count(), 1);
}

/// The part of a tile's data-bin that a window needs is the shortest whose
/// packets are those of the plan.
#[test]
fn a_tile_prefix_ends_with_the_last_packet_of_the_plan() {
    for progression in PROGRESSIONS {
        let mut spec = spread(progression);
        spec.sop = true;
        let bytes = stream(&spec, 3);
        let index = DataBinIndex::open(Noted::new(&bytes)).unwrap();
        let tiles = index.tiles().unwrap();
        for layers in [None, Some(1)] {
            let window = DataBinWindow::new(1, [8, 8], [14, 12]).with_layers(layers);
            let plan = tiles.plan(&window).unwrap();
            for tile in 0..4 {
                let bins = tiles.bins(tile).unwrap().unwrap();
                let end = bins.window_end(&window);
                index.source().take();
                for step in plan.precinct_steps() {
                    if let (DataBin::Precinct(number), DataBinAmount::Layers(layers)) =
                        (step.bin, step.amount)
                        && bins.place(number).is_some()
                    {
                        let mut content = vec![0; bins.layer_end(number, layers).unwrap() as usize];
                        index.read_precinct(&bins, number, 0, &mut content).unwrap();
                    }
                }
                // The place in the file of the last byte that the plan reads.
                let last = index
                    .source()
                    .take()
                    .iter()
                    .map(|(start, length)| start + length)
                    .max()
                    .unwrap_or(0);
                let (_, parts) = walk(&bytes);
                let own: Vec<_> = parts.iter().filter(|part| part.tile == tile).collect();
                assert_eq!(end, in_tile(&own, last), "{progression:?} tile {tile}");
                assert_eq!(end != 0, plan.tiles().contains(&tile));
            }
        }
    }
}

#[test]
fn the_source_is_read_a_little_at_a_time() {
    let mut spec = SyntheticSpec::new(256, 256);
    spec.tile_parts = 2;
    let bytes = stream(&spec, 1);
    let index = DataBinIndex::open(Noted::new(&bytes)).unwrap();
    let opening = index.source().take();
    let payload: usize = walk(&bytes)
        .1
        .iter()
        .map(|part| part.end - part.start)
        .sum();
    assert!(payload > 30_000);
    let read: usize = opening.iter().map(|(_, length)| length).sum();
    assert!(read < bytes.len() - payload + 200, "{read}");
    let tiles = index.tiles().unwrap();
    let plan = tiles
        .plan(&DataBinWindow::new(0, [0, 0], [256, 256]))
        .unwrap();
    assert_eq!(plan.tiles(), [0]);
    assert_eq!(index.source().take(), []);
    tiles.bins(0).unwrap().unwrap();
    let reads = index.source().take();
    assert!(reads.iter().all(|(_, length)| *length <= 4096));

    // A failed read is that, with its place, and not a damaged tile.
    for (read, (at, _)) in reads.iter().enumerate() {
        index.source().fail_from(read);
        let error = tiles.bins(0).unwrap_err();
        let at = *at as u64;
        assert!(
            matches!(error, J2kError::Source { offset, .. } if offset == at),
            "{error}"
        );
        index.source().take();
    }
    index.source().fail_from(0);
    assert!(matches!(
        index.read(DataBin::MainHeader, 0, &mut [0]),
        Err(J2kError::Source { offset: 0, .. })
    ));
}

/// Damage fails with an error, and never otherwise.
#[test]
fn damaged_codestreams_fail_closed() {
    let whole_index = |bytes: &[u8]| -> Result<()> {
        let index = DataBinIndex::open(SliceSource::new(bytes))?;
        let tiles = index.tiles()?;
        let [_, end] = index.image_area();
        tiles.plan(&DataBinWindow::new(0, [0, 0], end))?;
        let mut tile = 0;
        while let Some(bins) = tiles.bins(tile)? {
            for place in places(&bins, index.component_count()) {
                let number = bins.precinct(place).unwrap();
                precinct(&index, &bins, number, usize::MAX);
            }
            tile += 1;
        }
        Ok(())
    };
    let mut spec = spread(ProgressionOrder::Rpcl);
    spec.width = 30;
    spec.height = 20;
    for headers in [Headers::InBitStream, Headers::Ppt] {
        spec.packet_headers = headers;
        let bytes = stream(&spec, 3);
        whole_index(&bytes).unwrap();
        for length in 0..bytes.len() - 2 {
            assert!(whole_index(&bytes[..length]).is_err(), "{length} bytes");
        }
        for at in 0..bytes.len() {
            for change in [0x01, 0x80, 0xff] {
                let mut damaged = bytes.clone();
                damaged[at] ^= change;
                let _ = whole_index(&damaged);
            }
        }
    }
    let worked = worked();
    let small: Vec<_> = (0..worked.len()).map(|length| &worked[..length]).collect();
    for bytes in &small[..worked.len() - 2] {
        assert!(whole_index(bytes).is_err());
    }
}

/// An image that claims more precincts, or a window more of them, than its
/// limits is refused by its headers.
#[test]
fn claims_beyond_the_limits_are_refused_early() {
    // Precincts of 2 by 2.
    let mut bytes = headers([1 << 13; 2], [1 << 13; 2], 1, 1, 1);
    explicit_precincts(&mut bytes, 0x11);
    bytes.extend(tile_part(0, 0, &[], &[0; 12]));
    bytes.extend([0xff, 0xd9]);
    let index = DataBinIndex::open(SliceSource::new(&bytes)).unwrap();
    let tiles = index.tiles().unwrap();
    assert!(matches!(tiles.bins(0), Err(J2kError::Unsupported { .. })));
    let window = DataBinWindow::new(0, [0, 0], [1, 1]);
    let plan = tiles.plan(&window);
    assert!(matches!(plan, Err(J2kError::Unsupported { .. })));

    // Many precincts, each of which is there.
    let mut spec = SyntheticSpec::new(32, 32);
    spec.decomposition_levels = 1;
    spec.code_block_exponents = (2, 2);
    spec.precincts = Some(vec![(3, 3), (3, 3)]);
    spec.sop = true;
    let cell = stream(&spec, 1);
    let bytes = repeat_precincts(&cell, &spec, 1, 16);
    let index = DataBinIndex::open(SliceSource::new(&bytes)).unwrap();
    let tiles = index.tiles().unwrap();
    let bins = tiles.bins(0).unwrap().unwrap();
    assert_eq!(bins.precinct_grid(0, 1), Some([64, 64]));
    let number = bins
        .precinct(PrecinctPlace {
            tile: 0,
            component: 0,
            resolution: 1,
            position: 64 * 64 - 1,
        })
        .unwrap();
    assert_eq!(number, 32 * 32 + 64 * 64 - 1);
    let plan = tiles
        .plan(&DataBinWindow::new(0, [0, 0], [512, 512]))
        .unwrap();
    assert_eq!(plan.precinct_steps().count(), 2 + 32 * 32 + 64 * 64);
}
