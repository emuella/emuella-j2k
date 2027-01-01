//! Open-once general Part 1 decoding from a positioned source.
//!
//! [`GeneralPart1Source`] reads the main header and every tile-part header of
//! a raw codestream once, admits the codestream to the general Part 1 path
//! from those headers, and keeps them with the position of every tile-part
//! payload. Each later request reads only the payloads of the tiles it
//! decodes. The design is documented in `docs/general-part1-decode.md`.

use super::*;
use general_part1::{
    GeneralPart1Control, SourceReuse, TilePayloads, decode_admitted_controlled,
    decode_admitted_controlled_into, general_part1_request_tiles, plan_with_part2,
};

/// A raw codestream behind a positioned source, opened once for the general
/// Part 1 path.
///
/// It also admits the multiple component transformation of ISO/IEC
/// 15444-2 Annex J, which a whole-codestream parse refuses. Requests then
/// select the components of [`GeneralPart1Admission::image_siz`].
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
/// With the `std` feature, decodes keep a plan of each tile they decode, and
/// their coefficient planes and scratch storage, for later requests: a
/// request for a tile already planned with the same layers and components
/// reads the tile's payloads as before but neither resolves its coding
/// styles and precincts nor parses its packet headers again. Kept plans are
/// bounded by [`GENERAL_PART1_RETAINED_PLAN_BYTES`] and kept storage by
/// [`GENERAL_PART1_RETAINED_WORKSPACE_BYTES`]; [`Self::release_retained`]
/// releases both. Every decode returns the samples a decode without them
/// returns, and reads the same source bytes.
///
/// The value is `Send` and `Sync` when the source is: requests may run
/// concurrently.
pub struct GeneralPart1Source<S> {
    source: S,
    header_bytes: Vec<u8>,
    codestream: Codestream,
    uses_part2: bool,
    admission: GeneralPart1Admission,
    payload_spans: HeaderMap<u16, Vec<SourcePayloadSpan>>,
    reuse: SourceReuse,
}

impl<S: source::CodestreamSource> GeneralPart1Source<S> {
    /// Read and admit the headers of `source`, retaining at most the header
    /// bytes, markers and tile-parts `limits` allow.
    ///
    /// A final tile-part whose Psot is zero runs to the EOC that ends the
    /// source (A.4.2). Errors are those of the header scan, then those of the
    /// general admission.
    pub fn open(source: S, limits: Part1SourceIndexLimits) -> Result<Self> {
        Self::open_bounded(source, Some(limits), None)
    }

    /// [`Self::open`] without retained-resource ceilings, for a decoder that
    /// serves requests within `region` of the image alone, as a prepared
    /// request that holds its own decoder does. The PLT segments of the tiles
    /// outside `region` are passed over: neither read nor checked.
    pub fn open_for_region(source: S, region: TileRegionRequest) -> Result<Self> {
        Self::open_bounded(source, None, Some(region))
    }

    /// [`Self::open`] for a reusable source index: a source error names the
    /// index, and only a JPEG 2000 Part 1 codestream is indexed, as
    /// [`inspect_part1_source`] requires.
    pub fn open_index(source: S, limits: Part1SourceIndexLimits) -> Result<Self> {
        let opened = Self::open(source, limits).map_err(|error| match error {
            error if error.is_allocation_failure() => error,
            CodestreamError::Source {
                offset,
                requested,
                available,
                message,
            } => CodestreamError::Source {
                offset,
                requested,
                available,
                message: format!("source header index: {message}"),
            },
            error => error,
        })?;
        opened.inspect()?;
        Ok(opened)
    }

    fn open_bounded(
        source: S,
        limits: Option<Part1SourceIndexLimits>,
        region: Option<TileRegionRequest>,
    ) -> Result<Self> {
        let scan = scan_part1_source_headers_with_limits(&source, region, limits, true)?;
        validate_packet_organisation_markers(
            &scan.marker_bytes,
            &scan.codestream,
            &scan.work.tile_part_order,
        )?;
        let admission = plan_with_part2(&scan.marker_bytes, &scan.codestream, scan.part2.as_ref())?;
        Ok(Self {
            source,
            header_bytes: scan.marker_bytes,
            codestream: scan.codestream,
            uses_part2: scan.part2.is_some(),
            admission,
            payload_spans: scan.payload_spans,
            reuse: SourceReuse::default(),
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

    /// The image and component geometry of the headers, as
    /// [`inspect_part1_source`] reports it.
    pub fn inspect(&self) -> Result<Part1SourceInspection> {
        inspect_part1_source_codestream(&self.codestream, self.admission.image_siz())
    }

    /// Whether the headers use an extension of ISO/IEC 15444-2, which
    /// [`crate::parse`] refuses.
    pub fn uses_part2(&self) -> bool {
        self.uses_part2
    }

    /// Where the codestream ends in its source, just after the EOC marker that
    /// follows its last tile-part.
    pub fn end(&self) -> u64 {
        self.payload_spans
            .values()
            .flatten()
            .map(|span| span.source_offset + span.len as u64)
            .max()
            .unwrap_or(0)
            .saturating_add(2)
    }

    pub(crate) fn payload_spans(&self) -> &HeaderMap<u16, Vec<SourcePayloadSpan>> {
        &self.payload_spans
    }

    /// Whether some tile applies the multiple component transformation of
    /// ISO/IEC 15444-2, for which a sample may need any codestream component.
    pub(crate) fn joins_every_component(&self) -> bool {
        self.admission.applies_array_transform()
    }

    /// The number of tile-parts the headers hold.
    pub fn tile_part_count(&self) -> usize {
        self.codestream.tiles.len()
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
        Ok(self
            .decode_with_work(request, control)?
            .map(|(image, _)| image))
    }

    /// [`Self::decode`], with the work the decode did.
    pub fn decode_with_work(
        &self,
        request: GeneralPart1Request<'_>,
        control: GeneralPart1Control<'_>,
    ) -> Result<Option<(DecodedImage, GeneralPart1Work)>> {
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
            Some(&self.reuse),
        )
    }

    /// Decode `request` as [`Self::decode_with_work`] does and write its
    /// samples straight into `target`, as
    /// [`crate::decode_general_part1_controlled_into`] describes: the target
    /// is checked before any tile is decoded and written only after every
    /// needed tile has decoded.
    pub fn decode_into_with_work(
        &self,
        request: GeneralPart1Request<'_>,
        control: GeneralPart1Control<'_>,
        target: GeneralPart1Target<'_, '_>,
    ) -> Result<GeneralPart1Written> {
        decode_admitted_controlled_into(
            &self.header_bytes,
            &self.codestream,
            self.admission.admitted_tiles(),
            request,
            TilePayloads::Source {
                source: &self.source,
                spans: &self.payload_spans,
            },
            control,
            Some(&self.reuse),
            target,
        )
    }

    /// Capacity-based bytes of the tile plans and of the decode storage
    /// kept for later requests, at most
    /// [`GENERAL_PART1_RETAINED_PLAN_BYTES`] and
    /// [`GENERAL_PART1_RETAINED_WORKSPACE_BYTES`]. Storage a running request
    /// has taken is not counted.
    pub fn retained_bytes(&self) -> (u64, u64) {
        self.reuse.retained_bytes()
    }

    /// Release every kept tile plan and all kept decode storage. Later
    /// requests plan and allocate afresh.
    pub fn release_retained(&self) {
        self.reuse.release();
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
    fn four_parts_per_tile_keep_their_spans_and_sequence_checks() {
        let mut spec = spec(64, 32);
        spec.tile_parts = 4;
        let limits = Part1SourceIndexLimits::default().with_tile_parts(32);
        for order in [
            SyntheticTilePartOrder::TileMajor,
            SyntheticTilePartOrder::Interleaved,
        ] {
            spec.tile_part_order = order;
            for tlm in [false, true] {
                spec.tlm = tlm;
                let mut bytes = codestream_bytes(&spec, 1);
                let parsed = parse(&bytes).unwrap();
                let source = source::SliceSource::new(&bytes);
                let opened = GeneralPart1Source::open(&source, limits).unwrap();
                assert_eq!(opened.tile_part_count(), 32);
                for tile in 0..8 {
                    let spans = opened.payload_spans().get(&tile).unwrap();
                    let ranges = spans
                        .iter()
                        .map(|span| span.source_offset..span.source_offset + span.len as u64);
                    assert!(ranges.eq(payload_ranges(&parsed, tile)));
                }
                assert_eq!(
                    GeneralPart1Source::open(&source, limits.with_tile_parts(31)).err(),
                    Some(source_index_limit_error())
                );

                // Repeat TPsot in an earlier tile's final part. Opening must
                // still check it before the caller chooses a region.
                let sot = opened.payload_spans().get(&2).unwrap()[3].tile_part_offset;
                bytes[sot as usize + 10] = 2;
                let error = parse(&bytes).unwrap_err();
                assert!(matches!(
                    error,
                    CodestreamError::InvalidMarker {
                        marker: Some(Marker::Sot),
                        ..
                    }
                ));
                assert_eq!(
                    GeneralPart1Source::open(source::SliceSource::new(&bytes), limits).err(),
                    Some(error)
                );
            }
        }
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

    /// A source opened for a region passes over the PLT segments of the
    /// tiles outside it: they are neither read nor checked, while those of
    /// the region's tiles are both, and the region decodes the same samples.
    #[test]
    fn a_source_opened_for_a_region_skips_the_packet_lengths_of_other_tiles() {
        let mut spec = spec(48, 48);
        spec.packet_lengths = SyntheticPacketLengths::Plt;
        let bytes = codestream_bytes(&spec, 1);
        let parsed = parse(&bytes).unwrap();
        let region = TileRegionRequest {
            x: 20,
            y: 20,
            width: 5,
            height: 5,
        };
        // The data of the PLT segment in the tile-part of `tile`.
        let packet_lengths = |tile: u16| {
            let start = parsed
                .tiles
                .iter()
                .find(|part| part.tile_index == tile)
                .unwrap()
                .payload_offset
                .unwrap();
            let segment = parsed
                .markers
                .iter()
                .rfind(|segment| segment.marker == Marker::Plt && segment.offset < start)
                .unwrap();
            segment.data_offset as u64..(segment.data_offset + segment.data_len) as u64
        };
        let image = parsed.siz.image_reference_rect().unwrap();
        let request = GeneralPart1Request {
            region: Some(ReferenceGridRect::from_image_relative(image, 20, 20, 5, 5).unwrap()),
            ..GeneralPart1Request::default()
        };
        let decode = |source: &GeneralPart1Source<RecordingSource<'_>>| {
            source
                .decode(request, GeneralPart1Control::default())
                .unwrap()
        };
        let whole =
            GeneralPart1Source::open(RecordingSource::new(&bytes), Default::default()).unwrap();
        let opened =
            GeneralPart1Source::open_for_region(RecordingSource::new(&bytes), region).unwrap();
        assert_eq!(decode(&opened), decode(&whole));
        assert_eq!(
            opened.request_tiles(request).unwrap(),
            whole.request_tiles(request).unwrap()
        );
        // Tile 4, the middle of nine, holds the region.
        let count = |source: &GeneralPart1Source<RecordingSource<'_>>| {
            source
                .codestream()
                .markers
                .iter()
                .filter(|segment| segment.marker == Marker::Plt)
                .count()
        };
        assert_eq!((count(&whole), count(&opened)), (9, 1));

        // A damaged segment of a tile outside the region is not seen; one
        // of the region's tile is.
        for (tile, seen) in [(0, false), (8, false), (4, true)] {
            let mut damaged = bytes.clone();
            let data = packet_lengths(tile);
            damaged[data.end as usize - 1] |= 0x80;
            let opened = |region: Option<TileRegionRequest>| {
                let source = source::SliceSource::new(&damaged);
                match region {
                    Some(region) => GeneralPart1Source::open_for_region(source, region),
                    None => GeneralPart1Source::open(source, Default::default()),
                }
                .and_then(|source| source.decode(request, GeneralPart1Control::default()))
            };
            assert!(opened(None).is_err(), "tile {tile}");
            assert_eq!(opened(Some(region)).is_err(), seen, "tile {tile}");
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

    /// Codestreams for the tests of what a source keeps: those of [`specs`],
    /// one with HT code-blocks, and components above 16 bits in each
    /// transform, which reconstruct in `i32` with checked synthesis and in
    /// `f64`.
    fn reuse_cases() -> Vec<Vec<u8>> {
        let mut cases = specs()
            .into_iter()
            .map(|(spec, count)| codestream_bytes(&spec, count))
            .collect::<Vec<_>>();
        let mut ht = spec(45, 37);
        // SPcod bit 6: HT code-blocks (ISO/IEC 15444-15 Table A.3).
        ht.code_block_style = 0x40;
        cases.push(codestream_bytes(&ht, 2));
        for irreversible in [false, true] {
            let mut wide = spec(37, 29);
            wide.irreversible = irreversible;
            let components = (0..2)
                .map(|index| {
                    let (width, height) = wide.component_dimensions(index);
                    synthetic_component(20, index == 1, width, height, index as u32 + 1)
                })
                .collect::<Vec<_>>();
            cases.push(encode(&wide, &components));
        }
        cases
    }

    /// Requests that visit a window, revisit it, widen it, narrow it, move
    /// it across tiles and return to the whole image, for each selection of
    /// components, reduction and layers in [`requests`].
    fn window_sequence(
        codestream: &Codestream,
    ) -> Vec<(Vec<u16>, u8, Option<u16>, bool, Option<ReferenceGridRect>)> {
        let image = codestream.siz.image_reference_rect().unwrap();
        let window = |x, y, width, height| {
            Some(ReferenceGridRect::from_image_relative(image, x, y, width, height).unwrap())
        };
        let windows = [
            None,
            window(3, 2, 9, 7),
            window(3, 2, 9, 7),
            window(1, 1, 20, 18),
            window(5, 4, 3, 3),
            window(14, 12, 20, 15),
            window(3, 2, 9, 7),
            None,
        ];
        let count = codestream.siz.components.len();
        let mut sequence = Vec::new();
        for (components, discard_levels, max_layers, before) in [
            ((0..count as u16).collect::<Vec<_>>(), 0, None, false),
            ((0..count as u16).collect(), 1, Some(1), false),
            (vec![count as u16 - 1], 2, None, false),
            (vec![0], 1, None, count > 1),
        ] {
            for region in windows {
                sequence.push((
                    components.clone(),
                    discard_levels,
                    max_layers,
                    before,
                    region,
                ));
            }
        }
        sequence
    }

    /// A source keeps its tile plans and storage across requests that
    /// revisit, widen and narrow windows, and every request still returns
    /// the samples, error and work of a fresh decode, on one thread and
    /// several, and reads the same source bytes. What is kept stays within
    /// its bounds and is released on request.
    #[test]
    fn kept_plans_and_storage_decode_as_fresh_decodes() {
        let mut windowed = 0;
        let mut whole = 0;
        let mut planned = 0;
        let mut revisits = 0;
        let parsed_packets =
            |decode: &dyn Fn() -> Result<Option<(DecodedImage, GeneralPart1Work)>>| {
                crate::general_part1::PARSED_PACKETS.with(|packets| packets.set(0));
                let decoded = decode();
                (
                    decoded,
                    crate::general_part1::PARSED_PACKETS.with(core::cell::Cell::get),
                )
            };
        for bytes in reuse_cases() {
            let parsed = parse(&bytes).unwrap();
            let admission = plan_general_part1_codestream(&bytes, &parsed).unwrap();
            for threads in [1, 3] {
                let control = GeneralPart1Control::default().with_threads(threads);
                let kept = GeneralPart1Source::open(
                    RecordingSource::new(&bytes),
                    Part1SourceIndexLimits::default(),
                )
                .unwrap();
                let fresh = GeneralPart1Source::open(
                    RecordingSource::new(&bytes),
                    Part1SourceIndexLimits::default(),
                )
                .unwrap();
                kept.source().take_reads();
                fresh.source().take_reads();
                for (position, (components, discard_levels, max_layers, before, region)) in
                    window_sequence(&parsed).into_iter().enumerate()
                {
                    let request = GeneralPart1Request {
                        components: Some(&components),
                        max_layers,
                        discard_levels,
                        before_component_transform: before,
                        region,
                    };
                    let context = alloc::format!("{:?} {threads} {request:?}", parsed.siz);
                    fresh.release_retained();
                    assert_eq!(fresh.retained_bytes(), (0, 0), "{context}");
                    let (expected, fresh_packets) =
                        parsed_packets(&|| fresh.decode_with_work(request, control));
                    let (decoded, kept_packets) =
                        parsed_packets(&|| kept.decode_with_work(request, control));
                    assert_eq!(decoded, expected, "{context}");
                    // Packet headers are parsed on the threads that decode
                    // tiles, so only a serial decode counts them all here. A
                    // revisited window decodes from the plans of its tiles.
                    if threads == 1 && expected.is_ok() {
                        assert!(fresh_packets > 0, "{context}");
                        if position % 8 == 2 {
                            assert_eq!(kept_packets, 0, "{context}");
                            revisits += 1;
                        }
                    }
                    assert_eq!(
                        decoded
                            .clone()
                            .map(|decoded| decoded.map(|(image, _)| image)),
                        decode_general_part1_request(&bytes, &parsed, &admission, request)
                            .map(Some),
                        "{context}"
                    );
                    let mut kept_reads = kept.source().take_reads();
                    let mut fresh_reads = fresh.source().take_reads();
                    kept_reads.sort_by_key(|read| read.start);
                    fresh_reads.sort_by_key(|read| read.start);
                    assert_eq!(kept_reads, fresh_reads, "{context}");
                    let (plans, storage) = kept.retained_bytes();
                    assert!(plans <= GENERAL_PART1_RETAINED_PLAN_BYTES, "{context}");
                    assert!(
                        storage <= GENERAL_PART1_RETAINED_WORKSPACE_BYTES,
                        "{context}"
                    );
                    if let Ok(Some((_, work))) = decoded {
                        assert!(work.code_blocks_decoded > 0, "{context}");
                        assert!(
                            work.tier1_coefficients >= work.code_blocks_decoded,
                            "{context}"
                        );
                        assert_eq!(
                            work.windowed_synthesis_component_tiles > 0
                                || work.full_synthesis_component_tiles > 0,
                            work.synthesis_output_samples > 0,
                            "{context}"
                        );
                        windowed += work.windowed_synthesis_component_tiles;
                        whole += work.full_synthesis_component_tiles;
                        planned += usize::from(plans > 0 && storage > 0);
                    }
                }
                kept.release_retained();
                assert_eq!(kept.retained_bytes(), (0, 0));
            }
        }
        assert!(
            windowed > 0 && whole > 0 && planned > 0 && revisits > 0,
            "{windowed} {whole} {planned} {revisits}"
        );
    }

    /// Decision 13 of the engine-route consolidation (#225): a region
    /// reduction reads the tiles its region meets and no other, and parses
    /// and validates every packet of each tile it reads, including those of
    /// the resolutions it discards. A tile coded at fewer levels than the
    /// reduction lies outside every region decoded here, as in the region
    /// reductions the general path admits since #238.
    #[test]
    fn region_reductions_read_and_validate_every_packet_of_their_tiles_and_no_other() {
        let mut uniform = SyntheticSpec::new(32, 32);
        uniform.tile_size = Some((16, 16));
        uniform.decomposition_levels = 3;
        uniform.code_block_exponents = (2, 2);
        uniform.layers = 2;
        uniform.sop = true;
        uniform.eph = true;
        let mut shallow = uniform.clone();
        shallow.tile_size = None;
        shallow.decomposition_levels = 1;
        // Tile 3 is the lower-right one.
        let mut entry = crate::general_part1_fixture::SyntheticTileOverride::new(3, shallow);
        entry.cod = true;
        let mut mixed = uniform.clone();
        mixed.tile_overrides = vec![entry];
        let bytes = codestream_bytes(&mixed, 1);
        let parsed = parse(&bytes).unwrap();
        let image = parsed.siz.image_reference_rect().unwrap();
        let rect = |x, y, width, height| {
            Some(ReferenceGridRect::from_image_relative(image, x, y, width, height).unwrap())
        };
        fn open(bytes: &[u8]) -> GeneralPart1Source<RecordingSource<'_>> {
            let opened = GeneralPart1Source::open(
                RecordingSource::new(bytes),
                Part1SourceIndexLimits::default(),
            )
            .unwrap();
            opened.source().take_reads();
            opened
        }
        let counted = |opened: &GeneralPart1Source<RecordingSource<'_>>,
                       request: GeneralPart1Request<'_>| {
            crate::general_part1::PARSED_PACKETS.with(|packets| packets.set(0));
            crate::general_part1::DECODED_TILE_INDICES.with(|tiles| tiles.borrow_mut().clear());
            let decoded = opened.decode(request, GeneralPart1Control::default());
            let mut tiles = crate::general_part1::DECODED_TILE_INDICES
                .with(|tiles| core::mem::take(&mut *tiles.borrow_mut()));
            tiles.sort_unstable();
            let packets = crate::general_part1::PARSED_PACKETS.with(core::cell::Cell::get);
            let mut reads = opened.source().take_reads();
            reads.sort_by_key(|read| read.start);
            (decoded, tiles, packets, reads)
        };
        // Every packet of each tile, from a whole decode of that tile alone:
        // two layers of one precinct per resolution of one component.
        let tile_rects = [
            rect(0, 0, 16, 16),
            rect(16, 0, 16, 16),
            rect(0, 16, 16, 16),
            rect(16, 16, 16, 16),
        ];
        let mut tile_packets = Vec::new();
        for (index, region) in tile_rects.iter().enumerate() {
            let (decoded, tiles, packets, _) = counted(
                &open(&bytes),
                GeneralPart1Request {
                    region: *region,
                    ..GeneralPart1Request::default()
                },
            );
            assert!(decoded.unwrap().is_some());
            assert_eq!(tiles, [index as u16]);
            let levels = if index == 3 { 1 } else { 3 };
            assert_eq!(packets, 2 * (levels + 1), "{index}");
            tile_packets.push(packets);
        }

        // Damage every packet of tile 3, and separately the EPH of tile 0's
        // last packet, which belongs to its highest resolution and so to a
        // resolution every reduction here discards.
        let mut tile_three = bytes.clone();
        for range in payload_ranges(&parsed, 3) {
            tile_three[range.start as usize..range.end as usize].fill(0xff);
        }
        let mut tile_zero = bytes.clone();
        let last_eph = payload_ranges(&parsed, 0)
            .into_iter()
            .filter_map(|range| {
                bytes[range.start as usize..range.end as usize]
                    .windows(2)
                    .rposition(|pair| pair == [0xff, 0x92])
                    .map(|position| range.start as usize + position)
            })
            .next_back()
            .unwrap();
        tile_zero[last_eph..last_eph + 2].fill(0);
        // The whole image reads both tiles, so each damage fails it.
        for damaged in [&tile_three, &tile_zero] {
            assert!(
                open(damaged)
                    .decode(
                        GeneralPart1Request::default(),
                        GeneralPart1Control::default()
                    )
                    .is_err()
            );
        }

        for discard_levels in [2, 3] {
            for region in [
                rect(1, 2, 14, 13),
                rect(0, 0, 32, 16),
                rect(3, 17, 12, 15),
                rect(20, 4, 9, 9),
            ] {
                let request = GeneralPart1Request {
                    discard_levels,
                    region,
                    ..GeneralPart1Request::default()
                };
                let context = alloc::format!("{request:?}");
                let opened = open(&bytes);
                let expected_tiles = opened
                    .request_tiles(request)
                    .unwrap()
                    .iter()
                    .map(|tile| tile.tile_index)
                    .collect::<Vec<_>>();
                assert!(!expected_tiles.contains(&3), "{context}");
                let (decoded, tiles, packets, reads) = counted(&opened, request);
                let decoded = decoded.unwrap().unwrap();
                // Only the tiles the region meets are decoded and read...
                assert_eq!(tiles, expected_tiles, "{context}");
                assert_eq!(
                    reads,
                    expected_tiles
                        .iter()
                        .flat_map(|tile| payload_ranges(&parsed, *tile))
                        .collect::<Vec<_>>(),
                    "{context}"
                );
                // ...and every packet of each of them is parsed.
                assert_eq!(
                    packets,
                    expected_tiles
                        .iter()
                        .map(|tile| tile_packets[usize::from(*tile)])
                        .sum::<u64>(),
                    "{context}"
                );
                // Damage to the unread tile 3 changes nothing.
                assert_eq!(
                    open(&tile_three).decode(request, GeneralPart1Control::default()),
                    Ok(Some(decoded.clone())),
                    "{context}"
                );
                // Damage to a discarded resolution's packet fails every
                // request that reads its tile, and no other.
                let result = open(&tile_zero).decode(request, GeneralPart1Control::default());
                if expected_tiles.contains(&0) {
                    assert!(result.is_err(), "{context}: {result:?}");
                } else {
                    assert_eq!(result, Ok(Some(decoded)), "{context}");
                }
            }
        }
    }
}
