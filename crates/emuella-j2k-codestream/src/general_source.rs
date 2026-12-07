//! Open-once general Part 1 decoding from a positioned source.
//!
//! [`GeneralPart1Source`] reads the main header and every tile-part header of
//! a raw codestream once, admits the codestream to the general Part 1 path
//! from those headers, and keeps them with the position of every tile-part
//! payload. Each later request reads only the payloads of the tiles it
//! decodes. The design is documented in `docs/general-part1-decode.md`.

use super::*;
use general_part1::{
    GeneralPart1Control, TilePayloads, decode_admitted_controlled, general_part1_request_tiles,
};

/// A raw codestream behind a positioned source, opened once for the general
/// Part 1 path.
///
/// Opening reads the main header and every tile-part header (A.4), checks
/// the tile-part sequence, and admits the codestream as
/// [`plan_general_part1_codestream`] does. It retains the header marker
/// segments as compact bytes and the source position of each tile-part
/// payload, but no packet data. A decode reads the payloads of the tiles its
/// request needs, and nothing else, from the source; the headers are neither
/// read nor parsed again. Source bytes and length must stay unchanged for
/// the life of the value.
///
/// The value is `Send` and `Sync` when the source is: requests may run
/// concurrently.
pub struct GeneralPart1Source<S> {
    source: S,
    header_bytes: Vec<u8>,
    codestream: Codestream,
    admission: GeneralPart1Admission,
    payload_spans: BTreeMap<u16, Vec<SourcePayloadSpan>>,
}

impl<S: source::CodestreamSource> GeneralPart1Source<S> {
    /// Read and admit the headers of `source`, retaining at most the header
    /// bytes, markers and tile-parts `limits` allow.
    ///
    /// A final tile-part whose Psot is zero runs to the EOC that ends the
    /// source (A.4.2). Errors are those of the header scan, then those of the
    /// general admission.
    pub fn open(source: S, limits: Part1SourceIndexLimits) -> Result<Self> {
        let scan = scan_part1_source_headers_with_limits(
            &source,
            TileRegionRequest {
                x: 0,
                y: 0,
                width: u32::MAX,
                height: u32::MAX,
            },
            Some(limits),
            true,
        )?;
        validate_packet_organisation_markers(
            &scan.marker_bytes,
            &scan.codestream,
            &scan.work.tile_part_order,
        )?;
        let admission = plan_general_part1_codestream(&scan.marker_bytes, &scan.codestream)?;
        Ok(Self {
            source,
            header_bytes: scan.marker_bytes,
            codestream: scan.codestream,
            admission,
            payload_spans: scan.payload_spans,
        })
    }

    /// The bound source.
    pub fn source(&self) -> &S {
        &self.source
    }

    /// The retained header marker segments, which the offsets of
    /// [`Self::codestream`] index. Functions that take a codestream's bytes
    /// and its parse, such as [`general_part1_decomposition_levels`] and
    /// [`signals_component_transform`], accept them in place of the
    /// codestream bytes.
    pub fn header_bytes(&self) -> &[u8] {
        &self.header_bytes
    }

    /// The parsed headers: every main and tile-part header marker segment and
    /// every tile-part, with offsets into [`Self::header_bytes`].
    pub fn codestream(&self) -> &Codestream {
        &self.codestream
    }

    /// The general Part 1 admission of the headers.
    pub fn admission(&self) -> &GeneralPart1Admission {
        &self.admission
    }

    /// The tiles `request` reads, as [`general_part1_request_tiles`] reports
    /// them.
    pub fn request_tiles(&self, request: GeneralPart1Request<'_>) -> Result<Vec<TileRect>> {
        general_part1_request_tiles(
            &self.header_bytes,
            &self.codestream,
            &self.admission,
            request,
        )
    }

    /// Decode `request` as [`decode_general_part1_request`] does for the same
    /// codestream in memory, reading only the payloads of the tiles it needs.
    /// Returns `Ok(None)` when `control`'s stop flag was found set.
    pub fn decode(
        &self,
        request: GeneralPart1Request<'_>,
        control: GeneralPart1Control<'_>,
    ) -> Result<Option<DecodedImage>> {
        decode_admitted_controlled(
            &self.header_bytes,
            &self.codestream,
            self.admission.admitted_tiles(),
            request,
            TilePayloads::Source {
                source: &self.source,
                spans: &self.payload_spans,
            },
            control,
        )
    }
}

#[cfg(all(test, feature = "std"))]
mod tests {
    use super::*;
    use crate::general_part1_fixture::{
        SyntheticPacketHeaders, SyntheticPacketLengths, SyntheticSpec, SyntheticTilePartOrder,
        encode, synthetic_component,
    };
    use core::ops::Range;
    use core::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Mutex;

    /// A slice source that records every read and can set a stop flag on its
    /// first read.
    struct RecordingSource<'a> {
        bytes: &'a [u8],
        reads: Mutex<Vec<Range<u64>>>,
        stop_on_read: Option<&'a AtomicBool>,
    }

    impl<'a> RecordingSource<'a> {
        fn new(bytes: &'a [u8]) -> Self {
            Self {
                bytes,
                reads: Mutex::new(Vec::new()),
                stop_on_read: None,
            }
        }

        fn take_reads(&self) -> Vec<Range<u64>> {
            core::mem::take(&mut *self.reads.lock().unwrap())
        }
    }

    impl source::CodestreamSource for RecordingSource<'_> {
        fn len(&self) -> core::result::Result<u64, source::SourceError> {
            Ok(self.bytes.len() as u64)
        }

        fn read_exact_at(
            &self,
            offset: u64,
            destination: &mut [u8],
        ) -> core::result::Result<(), source::SourceError> {
            self.reads
                .lock()
                .unwrap()
                .push(offset..offset + destination.len() as u64);
            if let Some(stop) = self.stop_on_read {
                stop.store(true, Ordering::Relaxed);
            }
            source::SliceSource::new(self.bytes).read_exact_at(offset, destination)
        }
    }

    fn spec(width: u32, height: u32) -> SyntheticSpec {
        let mut spec = SyntheticSpec::new(width, height);
        spec.decomposition_levels = 2;
        spec.code_block_exponents = (3, 3);
        spec.layers = 2;
        spec.tile_size = Some((16, 16));
        spec
    }

    /// Codestreams across the general admission's header organisations:
    /// tile-parts, PPM, PPT, PLM and PLT, TLM, origins, subsampling and both
    /// transforms with a component transform.
    fn specs() -> Vec<(SyntheticSpec, usize)> {
        let mut specs = Vec::new();
        specs.push((spec(45, 37), 1));
        let mut origin = spec(41, 30);
        origin.image_origin = (5, 3);
        origin.tile_origin = (2, 1);
        origin.irreversible = true;
        origin.component_transform = true;
        specs.push((origin, 3));
        let mut parts = spec(40, 33);
        parts.tile_parts = 2;
        parts.tile_part_order = SyntheticTilePartOrder::Interleaved;
        parts.packet_headers = SyntheticPacketHeaders::Ppm;
        parts.packet_lengths = SyntheticPacketLengths::Both;
        parts.tlm = true;
        specs.push((parts, 2));
        let mut ppt = spec(35, 35);
        ppt.packet_headers = SyntheticPacketHeaders::Ppt;
        ppt.sampling = vec![(1, 1), (2, 1), (1, 2)];
        ppt.sop = true;
        ppt.eph = true;
        specs.push((ppt, 3));
        specs
    }

    fn codestream_bytes(spec: &SyntheticSpec, count: usize) -> Vec<u8> {
        let components = (0..count)
            .map(|index| {
                let (width, height) = spec.component_dimensions(index);
                synthetic_component(8, false, width, height, index as u32 + 1)
            })
            .collect::<Vec<_>>();
        encode(spec, &components)
    }

    fn requests(spec: &SyntheticSpec, count: usize) -> Vec<(Vec<u16>, u8, Option<u16>, bool)> {
        let all = (0..count as u16).collect::<Vec<_>>();
        let mut requests = vec![
            (all.clone(), 0, None, false),
            (all.clone(), 1, Some(1), false),
            (
                vec![count as u16 - 1],
                spec.decomposition_levels,
                None,
                false,
            ),
        ];
        if count > 1 {
            requests.push((vec![0], 1, None, true));
        }
        requests
    }

    fn regions(codestream: &Codestream) -> Vec<Option<ReferenceGridRect>> {
        let image = codestream.siz.image_reference_rect().unwrap();
        vec![
            None,
            Some(ReferenceGridRect::from_image_relative(image, 3, 2, 9, 7).unwrap()),
            Some(ReferenceGridRect::from_image_relative(image, 14, 12, 20, 15).unwrap()),
        ]
    }

    #[test]
    fn source_decodes_equal_in_memory_decodes() {
        for (spec, count) in specs() {
            let bytes = codestream_bytes(&spec, count);
            let parsed = parse(&bytes).unwrap();
            let admission = plan_general_part1_codestream(&bytes, &parsed).unwrap();
            let opened = GeneralPart1Source::open(
                source::SliceSource::new(&bytes),
                Part1SourceIndexLimits::default(),
            )
            .unwrap_or_else(|error| panic!("{spec:?}: {error}"));
            for (components, discard_levels, max_layers, before) in requests(&spec, count) {
                for region in regions(&parsed) {
                    let request = GeneralPart1Request {
                        components: Some(&components),
                        max_layers,
                        discard_levels,
                        before_component_transform: before,
                        region,
                    };
                    let context = alloc::format!("{spec:?} {request:?}");
                    let expected =
                        decode_general_part1_request(&bytes, &parsed, &admission, request);
                    let decoded = opened.decode(request, GeneralPart1Control::default());
                    match expected {
                        Ok(expected) => {
                            assert_eq!(decoded, Ok(Some(expected)), "{context}");
                            assert_eq!(
                                opened.request_tiles(request).unwrap(),
                                general_part1_request_tiles(&bytes, &parsed, &admission, request)
                                    .unwrap(),
                                "{context}"
                            );
                        }
                        Err(error) => assert_eq!(decoded, Err(error), "{context}"),
                    }
                }
            }
        }
    }

    #[test]
    fn a_final_tile_part_with_psot_zero_runs_to_the_ending_eoc() {
        let spec = spec(45, 37);
        let mut bytes = codestream_bytes(&spec, 1);
        let last_sot = bytes
            .windows(4)
            .rposition(|window| window == [0xff, 0x90, 0x00, 0x0a])
            .unwrap();
        bytes[last_sot + 6..last_sot + 10].fill(0);
        let parsed = parse(&bytes).unwrap();
        let admission = plan_general_part1_codestream(&bytes, &parsed).unwrap();
        let expected = decode_general_part1_request(
            &bytes,
            &parsed,
            &admission,
            GeneralPart1Request::default(),
        )
        .unwrap();
        let opened = GeneralPart1Source::open(
            source::SliceSource::new(&bytes),
            Part1SourceIndexLimits::default(),
        )
        .unwrap();
        assert_eq!(
            opened.decode(
                GeneralPart1Request::default(),
                GeneralPart1Control::default()
            ),
            Ok(Some(expected))
        );
        // Without the EOC that ends the source, the zero Psot is refused.
        let mut trailing = bytes.clone();
        trailing.extend_from_slice(&[0, 0]);
        assert!(matches!(
            GeneralPart1Source::open(
                source::SliceSource::new(&trailing),
                Part1SourceIndexLimits::default()
            ),
            Err(CodestreamError::InvalidMarker { .. })
        ));
    }

    /// The source ranges of one tile's tile-part payloads in `bytes`.
    fn payload_ranges(parsed: &Codestream, tile_index: u16) -> Vec<Range<u64>> {
        parsed
            .tiles
            .iter()
            .filter(|tile| tile.tile_index == tile_index)
            .map(|tile| {
                let start = tile.payload_offset.unwrap() as u64;
                start..start + tile.payload_len.unwrap() as u64
            })
            .collect()
    }

    #[test]
    fn repeated_requests_read_only_the_payloads_of_their_tiles() {
        let (spec, count) = specs().swap_remove(2);
        let bytes = codestream_bytes(&spec, count);
        let parsed = parse(&bytes).unwrap();
        let opened = GeneralPart1Source::open(
            RecordingSource::new(&bytes),
            Part1SourceIndexLimits::default(),
        )
        .unwrap();
        // Opening reads headers only: no read reaches into a payload.
        let payloads = parsed
            .tiles
            .iter()
            .map(|tile| payload_ranges(&parsed, tile.tile_index))
            .collect::<Vec<_>>()
            .concat();
        let header_reads = opened.source().take_reads();
        assert!(!header_reads.is_empty());
        for read in &header_reads {
            assert!(
                payloads
                    .iter()
                    .all(|payload| read.end <= payload.start || payload.end <= read.start),
                "{read:?}"
            );
        }
        let image = parsed.siz.image_reference_rect().unwrap();
        for (x, y) in [(3, 2), (20, 18), (3, 2)] {
            let region = ReferenceGridRect::from_image_relative(image, x, y, 5, 5).unwrap();
            let request = GeneralPart1Request {
                region: Some(region),
                ..GeneralPart1Request::default()
            };
            let tiles = opened.request_tiles(request).unwrap();
            assert_eq!(tiles.len(), 1);
            assert!(
                opened
                    .decode(request, GeneralPart1Control::default())
                    .unwrap()
                    .is_some()
            );
            let mut reads = opened.source().take_reads();
            reads.sort_by_key(|read| read.start);
            assert_eq!(
                reads,
                payload_ranges(&parsed, tiles[0].tile_index),
                "{x}, {y}"
            );
        }
    }

    #[test]
    fn a_set_stop_flag_stops_the_decode() {
        let (spec, count) = specs().swap_remove(0);
        let bytes = codestream_bytes(&spec, count);
        let stop = AtomicBool::new(true);
        let opened = GeneralPart1Source::open(
            RecordingSource::new(&bytes),
            Part1SourceIndexLimits::default(),
        )
        .unwrap();
        opened.source().take_reads();
        for threads in [1, 3] {
            let control = GeneralPart1Control::default()
                .with_stop(&stop)
                .with_threads(threads);
            assert_eq!(
                opened.decode(GeneralPart1Request::default(), control),
                Ok(None)
            );
            assert!(opened.source().take_reads().is_empty());
        }
        // A flag set during the decode, here by its first payload read,
        // stops it before the next code-block.
        let late = AtomicBool::new(false);
        let mut source = RecordingSource::new(&bytes);
        source.stop_on_read = Some(&late);
        let opened = GeneralPart1Source::open(source, Part1SourceIndexLimits::default()).unwrap();
        late.store(false, Ordering::Relaxed);
        opened.source().take_reads();
        let control = GeneralPart1Control::default().with_stop(&late);
        assert_eq!(
            opened.decode(GeneralPart1Request::default(), control),
            Ok(None)
        );
        assert_eq!(opened.source().take_reads().len(), 1);
        // A clear flag changes nothing.
        let clear = AtomicBool::new(false);
        let parsed = parse(&bytes).unwrap();
        let admission = plan_general_part1_codestream(&bytes, &parsed).unwrap();
        let control = GeneralPart1Control::default().with_stop(&clear);
        assert_eq!(
            decode_general_part1_controlled(
                &bytes,
                &parsed,
                &admission,
                GeneralPart1Request::default(),
                control
            ),
            decode_general_part1_request(
                &bytes,
                &parsed,
                &admission,
                GeneralPart1Request::default()
            )
            .map(Some)
        );
    }

    #[test]
    fn threaded_decodes_equal_serial_decodes() {
        for (spec, count) in specs() {
            let bytes = codestream_bytes(&spec, count);
            let parsed = parse(&bytes).unwrap();
            let opened = GeneralPart1Source::open(
                source::SliceSource::new(&bytes),
                Part1SourceIndexLimits::default(),
            )
            .unwrap();
            for region in regions(&parsed) {
                let request = GeneralPart1Request {
                    region,
                    ..GeneralPart1Request::default()
                };
                let serial = opened
                    .decode(request, GeneralPart1Control::default())
                    .unwrap();
                for threads in [2, 3, 8] {
                    let control = GeneralPart1Control::default().with_threads(threads);
                    assert_eq!(
                        opened.decode(request, control).unwrap(),
                        serial,
                        "{spec:?} {threads}"
                    );
                }
            }
        }
    }

    #[test]
    fn threaded_decodes_report_the_serial_error() {
        let (spec, count) = specs().swap_remove(0);
        let mut bytes = codestream_bytes(&spec, count);
        let parsed = parse(&bytes).unwrap();
        // Damage the first packet of the last two tiles.
        let tile_count = parsed.tiles.len();
        for tile in &parsed.tiles[tile_count - 2..] {
            let start = tile.payload_offset.unwrap();
            bytes[start..start + tile.payload_len.unwrap()].fill(0xff);
        }
        let opened = GeneralPart1Source::open(
            source::SliceSource::new(&bytes),
            Part1SourceIndexLimits::default(),
        )
        .unwrap();
        let serial = opened
            .decode(
                GeneralPart1Request::default(),
                GeneralPart1Control::default(),
            )
            .unwrap_err();
        for threads in [2, 4, 16] {
            for _ in 0..8 {
                let control = GeneralPart1Control::default().with_threads(threads);
                assert_eq!(
                    opened.decode(GeneralPart1Request::default(), control),
                    Err(serial.clone())
                );
            }
        }
    }

    #[test]
    fn damaged_headers_fail_alike_in_the_source_scan_and_in_memory() {
        let mut all = specs();
        let mut ht = spec(40, 33);
        ht.code_block_style = 0x40;
        ht.tile_parts = 2;
        all.push((ht, 2));
        for (spec, count) in all {
            let bytes = codestream_bytes(&spec, count);
            let parsed = parse(&bytes).unwrap();
            let offsets = |marker| {
                parsed
                    .markers
                    .iter()
                    .filter(move |segment| segment.marker == marker)
                    .map(|segment| segment.offset)
            };
            // Every main-header byte after SOC, and every byte of the first
            // three tile-part headers from SOT to SOD.
            let mut positions: Vec<usize> = (2..offsets(Marker::Sot).next().unwrap()).collect();
            for (sot, sod) in offsets(Marker::Sot).zip(offsets(Marker::Sod)).take(3) {
                positions.extend(sot..sod + 2);
            }
            let (mut refused, mut admitted) = (0, 0);
            for position in positions {
                for value in [bytes[position] ^ 0xff, bytes[position].wrapping_add(1)] {
                    let mut damaged = bytes.clone();
                    damaged[position] = value;
                    let context = alloc::format!("{value:#04x} at {position} of {spec:?}");
                    let memory = parse(&damaged).and_then(|codestream| {
                        plan_general_part1_codestream(&damaged, &codestream)
                            .map(|admission| (codestream, admission))
                    });
                    let opened = GeneralPart1Source::open(
                        source::SliceSource::new(&damaged),
                        Part1SourceIndexLimits::default(),
                    );
                    // The two read the headers differently, so their errors
                    // may name different offsets, but neither admits what
                    // the other refuses.
                    let ((codestream, admission), opened) = match (memory, opened) {
                        (Ok(memory), Ok(opened)) => (memory, opened),
                        (memory, opened) => {
                            assert!(memory.is_err() && opened.is_err(), "{context}");
                            refused += 1;
                            continue;
                        }
                    };
                    admitted += 1;
                    let request = GeneralPart1Request::default();
                    let expected =
                        decode_general_part1_request(&damaged, &codestream, &admission, request);
                    let decoded = opened.decode(request, GeneralPart1Control::default());
                    match expected {
                        Ok(expected) => assert_eq!(decoded, Ok(Some(expected)), "{context}"),
                        Err(_) => assert!(decoded.is_err(), "{context}"),
                    }
                }
            }
            assert!(refused > 0 && admitted > 0, "{refused} {admitted} {spec:?}");
        }
    }
}
