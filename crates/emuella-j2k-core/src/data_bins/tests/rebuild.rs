//! What a client holds of the data-bins becomes a codestream that decodes to
//! what the decoder gives for the same packets of the original.
//!
//! The expected pictures are the original's, decoded whole or with the
//! decoder's own limits on layers, resolutions, components and regions. The
//! expected bytes of the hand-built streams are worked out in the comments.

mod file;
pub(super) mod part2;

use super::*;
use alloc::collections::BTreeMap;
use alloc::string::{String, ToString};

const FORMS: [DataBinForm; 2] = [DataBinForm::Precincts, DataBinForm::Tiles];

/// What a client holds: the first bytes of each data-bin, and whether that is
/// all of it.
#[derive(Clone, Default)]
pub(super) struct Client(pub(super) BTreeMap<u8, BTreeMap<u64, (Vec<u8>, bool)>>);

fn key(bin: DataBin) -> (u8, u64) {
    match bin {
        DataBin::MainHeader => (0, 0),
        DataBin::TileHeader(tile) => (1, u64::from(tile)),
        DataBin::Tile(tile) => (2, u64::from(tile)),
        DataBin::Precinct(number) => (3, number),
        DataBin::Metadata(number) => (4, number),
        _ => unreachable!(),
    }
}

impl Client {
    pub(super) fn set(&mut self, bin: DataBin, bytes: &[u8], complete: bool) {
        let (class, number) = key(bin);
        let bins = self.0.entry(class).or_default();
        bins.insert(number, (bytes.to_vec(), complete));
    }

    pub(super) fn get(&self, bin: DataBin) -> Option<HeldDataBin<'_>> {
        let (class, number) = key(bin);
        let (bytes, complete) = self.0.get(&class)?.get(&number)?;
        Some(HeldDataBin::new(bytes, *complete))
    }

    /// Everything of one kind of stream, but for the metadata-bins.
    pub(super) fn whole<S: CodestreamSource>(index: &DataBinIndex<S>, form: DataBinForm) -> Self {
        let mut client = Self::default();
        let mut bins = alloc::vec![DataBin::MainHeader];
        let tiles = index.tiles().unwrap();
        for tile in (0..).map_while(|tile| tiles.bins(tile).unwrap()) {
            match form {
                DataBinForm::Tiles => bins.push(DataBin::Tile(tile.tile())),
                _ => {
                    bins.push(DataBin::TileHeader(tile.tile()));
                    for place in places(&tile, index.component_count()) {
                        let number = tile.precinct(place).unwrap();
                        let bytes = precinct(index, &tile, number, 1 << 20);
                        client.set(DataBin::Precinct(number), &bytes, true);
                    }
                }
            }
        }
        for bin in bins {
            client.set(bin, &whole(index, bin, 1 << 20), true);
        }
        client
    }

    /// Hold no more than the first `length` bytes of a data-bin.
    pub(super) fn cut(&mut self, bin: DataBin, length: usize) {
        let (class, number) = key(bin);
        let held = self.0.get_mut(&class).unwrap().get_mut(&number).unwrap();
        if length < held.0.len() {
            held.0.truncate(length);
            held.1 = false;
        }
    }

    pub(super) fn rebuild(&self, form: DataBinForm) -> Result<DataBinRebuild> {
        rebuild_codestream(&|bin| self.get(bin), form, &DataBinRebuildLimits::default())
    }
}

#[track_caller]
pub(super) fn rebuilt(result: Result<DataBinRebuild>) -> RebuiltImage {
    match result {
        Ok(DataBinRebuild::Rebuilt(image)) => image,
        other => panic!("{other:?}"),
    }
}

fn planar() -> PartialDecodeOptions {
    PartialDecodeOptions {
        target_layout: ComponentLayout::Planar,
        ..PartialDecodeOptions::default()
    }
}

#[track_caller]
fn decode(bytes: &[u8], options: &PartialDecodeOptions) -> Image {
    SourceDecoder::open(SliceSource::new(bytes))
        .unwrap()
        .decode(options)
        .unwrap()
}

/// [`streams`], with TLM where PPM needs it.
fn placed_streams() -> Vec<(String, Vec<u8>, u16)> {
    let mut streams = streams();
    streams.retain(|(name, ..)| !name.contains("Ppm"));
    for progression in PROGRESSIONS {
        let mut spec = spread(progression);
        spec.packet_headers = Headers::Ppm;
        spec.tlm = true;
        spec.eph = true;
        if progression == ProgressionOrder::Rlcp {
            spec.tile_part_order = SyntheticTilePartOrder::Interleaved;
        }
        streams.push((format!("{progression:?} PPM and TLM"), stream(&spec, 3), 3));
        spec.tile_size = None;
        spec.tlm = false;
        streams.push((
            format!("{progression:?} PPM of one tile"),
            stream(&spec, 3),
            3,
        ));
    }
    streams
}

#[test]
fn a_full_cache_gives_the_original_samples() {
    for (name, bytes, _) in &placed_streams() {
        let index = DataBinIndex::open(SliceSource::new(bytes)).unwrap();
        let expected = decode(bytes, &planar());
        for form in FORMS {
            let image = Client::whole(&index, form).rebuild(form);
            let image = image.unwrap_or_else(|error| panic!("{name} {form:?}: {error}"));
            let image = rebuilt(Ok(image));
            assert!(image.is_complete(), "{name} {form:?}");
            assert_eq!(decode(&image.bytes, &planar()), expected, "{name} {form:?}");
        }
    }
}

/// Cut every precinct after the packets of `layers(place)` layers.
fn keep_layers<S: CodestreamSource>(
    index: &DataBinIndex<S>,
    client: &mut Client,
    layers: impl Fn(PrecinctPlace) -> u64,
) {
    let tiles = index.tiles().unwrap();
    for tile in (0..).map_while(|tile| tiles.bins(tile).unwrap()) {
        for place in places(&tile, index.component_count()) {
            let number = tile.precinct(place).unwrap();
            let end = tile.layer_end(number, layers(place)).unwrap();
            client.cut(DataBin::Precinct(number), end as usize);
        }
    }
}

#[test]
fn part_of_a_cache_gives_the_picture_of_its_packets() {
    let form = DataBinForm::Precincts;
    for (name, bytes, _) in &placed_streams() {
        let index = DataBinIndex::open(SliceSource::new(bytes)).unwrap();
        let whole = Client::whole(&index, form);

        // One layer of the two.
        let mut client = whole.clone();
        keep_layers(&index, &mut client, |_| 1);
        let image = rebuilt(client.rebuild(form));
        let mut options = planar();
        options.max_quality_layers = Some(1);
        let expected = decode(bytes, &options);
        assert_eq!(decode(&image.bytes, &planar()), expected, "{name}");

        // Without the highest resolution, or with the lowest alone.
        for discard_levels in [1, 2] {
            let mut client = whole.clone();
            keep_layers(&index, &mut client, |place| {
                // One component of one tile may have fewer.
                let levels = index.tiles().unwrap().bins(place.tile).unwrap().unwrap();
                let most = (0..)
                    .take_while(|resolution| {
                        let grid = levels.precinct_grid(place.component, *resolution);
                        grid.is_some()
                    })
                    .last();
                if place.resolution + discard_levels <= most.unwrap() {
                    2
                } else {
                    0
                }
            });
            let image = rebuilt(client.rebuild(form));
            let mut options = planar();
            options.resolution = ResolutionLevel::Reduced { discard_levels };
            let decode = |bytes| {
                SourceDecoder::open(SliceSource::new(bytes))
                    .unwrap()
                    .decode(&options)
            };
            match decode(bytes) {
                Ok(expected) => assert_eq!(decode(&image.bytes).unwrap(), expected, "{name}"),
                // A component has one level only, or its lower resolution
                // is not halved both ways.
                Err(_) => assert!(
                    [("own coding", 2), ("Part 2", 1), ("Part 2", 2)]
                        .iter()
                        .any(|(part, levels)| { name.contains(part) && discard_levels == *levels }),
                    "{name}"
                ),
            }
        }

        // One component of the three. The others have the level shift alone.
        let mut client = whole.clone();
        keep_layers(&index, &mut client, |place| {
            2 * u64::from(place.component == 1)
        });
        let image = rebuilt(client.rebuild(form));
        for component in 0..3 {
            let mut options = planar();
            options.components = ComponentSelection::Indices(vec![component]);
            let found = decode(&image.bytes, &options);
            if component == 1 {
                assert_eq!(found, decode(bytes, &options), "{name}");
            } else {
                let ImageData::Planes(planes) = &found.data else {
                    panic!("{name}");
                };
                assert!(planes[0].iter().all(|sample| *sample == 128), "{name}");
            }
        }
    }
}

/// A client that has what a plan names has the window that it is for.
#[test]
fn what_a_window_needs_gives_the_window() {
    let form = DataBinForm::Precincts;
    for (name, bytes, _) in &placed_streams() {
        if name.contains("Part 2") {
            // A region of it is not decoded alone.
            continue;
        }
        let index = DataBinIndex::open(SliceSource::new(bytes)).unwrap();
        let tiles = index.tiles().unwrap();
        for (start, size, layers) in [([30, 20], [12, 14], None), ([4, 0], [9, 5], Some(1))] {
            // The image starts at column 5 and row 3 of the grid.
            let end = [start[0] + size[0] + 5, start[1] + size[1] + 3];
            let window =
                DataBinWindow::new(0, [start[0] + 5, start[1] + 3], end).with_layers(layers);
            let whole = Client::whole(&index, form);
            let mut client = Client::default();
            for step in tiles.plan(&window).unwrap().precinct_steps() {
                let held = whole.get(step.bin).unwrap();
                client.set(step.bin, held.bytes, held.complete);
                if let (DataBin::Precinct(number), DataBinAmount::Layers(layers)) =
                    (step.bin, step.amount)
                {
                    let bins = (0..4).map(|tile| tiles.bins(tile).unwrap().unwrap());
                    let end = bins
                        .filter_map(|bins| bins.layer_end(number, layers))
                        .next()
                        .unwrap();
                    client.cut(step.bin, end as usize);
                }
            }
            let image = rebuilt(client.rebuild(form));
            assert!(image.absent_packets > 0);
            let mut options = planar();
            options.max_quality_layers = layers;
            options.region = Some(Region {
                x: start[0] as u32,
                y: start[1] as u32,
                width: size[0] as u32,
                height: size[1] as u32,
            });
            let expected = decode(bytes, &options);
            options.max_quality_layers = None;
            assert_eq!(decode(&image.bytes, &options), expected, "{name}");
        }
    }
}

/// The packets of a stream of one tile in LRCP progression: its precinct, its
/// layer, and its bytes in the precinct.
type Packet = (u64, u64, core::ops::Range<usize>);

/// A stream of one tile in LRCP progression, whose order of packets needs no
/// geometry, and its packets.
fn single(spec: &SyntheticSpec) -> (Vec<u8>, Vec<Packet>) {
    let bytes = stream(spec, 2);
    let index = DataBinIndex::open(SliceSource::new(&bytes)).unwrap();
    let bins = index.tiles().unwrap().bins(0).unwrap().unwrap();
    let mut packets = Vec::new();
    for layer in 0..u64::from(spec.layers) {
        for resolution in 0..=spec.decomposition_levels {
            for component in 0..2 {
                let [across, down] = bins.precinct_grid(component, resolution).unwrap();
                for position in 0..across * down {
                    let place = PrecinctPlace {
                        tile: 0,
                        component,
                        resolution,
                        position,
                    };
                    let number = bins.precinct(place).unwrap();
                    let [start, end] = [layer, layer + 1]
                        .map(|layers| bins.layer_end(number, layers).unwrap() as usize);
                    packets.push((number, layer, start..end));
                }
            }
        }
    }
    (bytes, packets)
}

fn small() -> SyntheticSpec {
    let mut spec = SyntheticSpec::new(23, 17);
    spec.decomposition_levels = 1;
    spec.code_block_exponents = (2, 2);
    spec.precincts = Some(vec![(3, 3), (3, 3)]);
    spec.layers = 3;
    spec
}

/// The codestream with the packets that `held` picks and empty ones for the
/// others, put together from the pieces of the original.
fn spliced(bytes: &[u8], packets: &[Packet], eph: bool, held: impl Fn(&Packet) -> bool) -> Vec<u8> {
    let index = DataBinIndex::open(SliceSource::new(bytes)).unwrap();
    let client = Client::whole(&index, DataBinForm::Precincts);
    let (main, _) = walk(bytes);
    let mut spliced = bytes[..main].to_vec();
    spliced.extend([0xff, 0x90, 0, 10, 0, 0, 0, 0, 0, 0, 0, 1, 0xff, 0x93]);
    for packet in packets {
        if held(packet) {
            let bin = client.get(DataBin::Precinct(packet.0)).unwrap();
            spliced.extend_from_slice(&bin.bytes[packet.2.clone()]);
        } else {
            spliced.extend_from_slice(if eph { &[0, 0xff, 0x92] } else { &[0] });
        }
    }
    let length = (spliced.len() - main) as u32;
    spliced[main + 6..main + 10].copy_from_slice(&length.to_be_bytes());
    spliced.extend([0xff, 0xd9]);
    spliced
}

#[test]
fn absent_packets_are_empty_and_the_others_are_as_they_were() {
    for eph in [false, true] {
        let mut spec = small();
        spec.eph = eph;
        let (bytes, packets) = single(&spec);
        let index = DataBinIndex::open(SliceSource::new(&bytes)).unwrap();
        let whole = Client::whole(&index, DataBinForm::Precincts);

        // A number of layers for each precinct, without a pattern.
        for case in 0..40_u64 {
            let layers = |number: u64| ((number * 7 + case * 13) ^ (case * number)) % 4;
            let mut client = whole.clone();
            for (number, layer, range) in &packets {
                if *layer == layers(*number) {
                    client.cut(DataBin::Precinct(*number), range.start);
                }
            }
            let image = rebuilt(client.rebuild(DataBinForm::Precincts));
            let held = |packet: &Packet| packet.1 < layers(packet.0);
            assert_eq!(image.bytes, spliced(&bytes, &packets, eph, held));
            let held = packets.iter().filter(|packet| held(packet)).count() as u64;
            assert_eq!(image.packets, held);
            assert_eq!(image.absent_packets, packets.len() as u64 - held);
            decode(&image.bytes, &planar());
        }
    }
}

/// Every length to which a tile data-bin may be cut gives the packets that
/// are whole within it.
#[test]
fn a_tile_is_cut_after_any_byte() {
    for (sop, eph, tile_parts) in [(false, false, 1), (true, true, 3)] {
        let mut spec = small();
        (spec.sop, spec.eph) = (sop, eph);
        // `single` takes the packets without the SOP marker segments.
        let mut plain = spec.clone();
        plain.sop = false;
        let (reference, packets) = single(&plain);
        spec.tile_parts = tile_parts;
        let bytes = stream(&spec, 2);
        let (_, parts) = walk(&bytes);
        // The ends of the packets in the tile, whose tile-parts have as many
        // each as the encoder gave them, and where each one's header ends.
        let index = DataBinIndex::open(SliceSource::new(&bytes)).unwrap();
        let whole = Client::whole(&index, DataBinForm::Tiles);
        let tile = whole.get(DataBin::Tile(0)).unwrap().bytes;
        let (mut ends, mut at, mut next) = (Vec::new(), 0, parts.iter());
        let mut part_end = 0;
        for packet in &packets {
            if at == part_end {
                let part = next.next().unwrap();
                part_end += part.end - part.start;
                at += 14;
            }
            at += packet.2.len() + if sop { 6 } else { 0 };
            ends.push(at);
        }
        assert_eq!(at, tile.len());
        for length in 0..=tile.len() {
            let mut client = whole.clone();
            client.cut(DataBin::Tile(0), length);
            let image = rebuilt(client.rebuild(DataBinForm::Tiles));
            let held = ends.iter().filter(|end| **end <= length).count();
            assert_eq!(image.packets, held as u64, "{length}");
            assert_eq!(image.absent_tile_headers, u32::from(length < 14));
            let first = |packet: &Packet| packets[..held].contains(packet);
            let main = walk(&bytes).0;
            let expected = spliced(&reference, &packets, eph, first);
            // The two streams differ in Scod alone.
            assert_eq!(image.bytes[main..], expected[main..], "{length}");
        }
    }
}

/// Cut one data-bin at a time after any byte. No cut is an error, every
/// result decodes, and no byte of a packet that is not whole counts.
#[test]
fn any_data_bin_is_cut_after_any_byte() {
    let mut streams = placed_streams();
    streams.retain(|(name, ..)| {
        ["markers", "volumes", "own", "mixed", "Pcrl PPM"]
            .iter()
            .any(|part| name.contains(part))
    });
    assert_eq!(streams.len(), 7);
    for (name, bytes, _) in &streams {
        let index = DataBinIndex::open(SliceSource::new(bytes)).unwrap();
        let tiles = index.tiles().unwrap();
        for form in FORMS {
            let whole = Client::whole(&index, form);
            let full = rebuilt(whole.rebuild(form)).packets;
            for (class, bins) in &whole.0 {
                for (number, (held, _)) in bins {
                    let bin = match class {
                        0 => DataBin::MainHeader,
                        1 => DataBin::TileHeader(*number as u32),
                        2 => DataBin::Tile(*number as u32),
                        _ => DataBin::Precinct(*number),
                    };
                    // Many of the precincts are alike.
                    if *class == 3 && number % 29 != 0 {
                        continue;
                    }
                    let step = if *class == 2 { 31 } else { 1 };
                    let (mut before, mut last) = (0, None);
                    for length in (0..held.len()).step_by(step) {
                        let mut client = whole.clone();
                        client.cut(bin, length);
                        let result = client.rebuild(form);
                        if bin == DataBin::MainHeader {
                            assert_eq!(result, Ok(DataBinRebuild::Waiting(bin)));
                            continue;
                        }
                        let image = match result {
                            Ok(DataBinRebuild::Rebuilt(image)) => image,
                            other => panic!("{name} {bin:?} {length}: {other:?}"),
                        };
                        if image.absent_tile_headers == 0 {
                            assert_eq!(image.packets + image.absent_packets, full);
                        }
                        assert!(image.packets >= before, "{name} {bin:?} {length}");
                        before = image.packets;
                        if let DataBin::Precinct(number) = bin {
                            let bins = (0..4).map(|tile| tiles.bins(tile).unwrap().unwrap());
                            let complete = bins
                                .filter_map(|bins| bins.layers_complete(number, length as u64))
                                .next()
                                .unwrap();
                            let expected = 2 - u64::from(complete);
                            assert_eq!(
                                image.absent_packets,
                                expected,
                                "{name} {bin:?} {length} of {}",
                                held.len()
                            );
                        } else if matches!(bin, DataBin::TileHeader(_)) {
                            assert_eq!(image.absent_tile_headers, 1);
                        }
                        if last.as_ref() != Some(&image.bytes) {
                            let options = planar();
                            let decoded = SourceDecoder::open(SliceSource::new(&image.bytes))
                                .and_then(|decoder| decoder.decode(&options));
                            if let Err(error) = decoded {
                                panic!("{name} {bin:?} {length}: {error}");
                            }
                            last = Some(image.bytes);
                        }
                    }
                }
            }
        }
    }
}

/// The two tiles of [`worked`] as one tile-part each, with these packets.
fn rebuilt_worked(first: &[u8], second: &[u8]) -> Vec<u8> {
    let mut bytes = headers([8, 4], [4, 4], 2, 2, 1);
    let comment = [0xff, 0x64, 0, 5, 0, 1, b'n'];
    for mut part in [
        tile_part(0, 0, &comment, first),
        tile_part(1, 0, &[], second),
    ] {
        // One tile-part of one.
        part[11] = 1;
        bytes.extend(part);
    }
    bytes.extend([0xff, 0xd9]);
    bytes
}

#[test]
fn worked_data_bins_give_a_worked_codestream() {
    let bytes = worked();
    let index = DataBinIndex::open(SliceSource::new(&bytes)).unwrap();
    // The packets in LRCP order again, the last of tile 0 without its SOP
    // marker segment.
    let first = [0xe2, 0x11, 0x22, 0x00, 0xc2, 0x44, 0x00];
    let second = [0x00, 0x00, 0xb0, 0x80, 0x33, 0x00];
    for form in FORMS {
        let image = rebuilt(Client::whole(&index, form).rebuild(form));
        assert_eq!(image.bytes, rebuilt_worked(&first, &second));
        assert_eq!((image.packets, image.absent_packets), (8, 0));
        assert_eq!((image.absent_tile_headers, image.absent_boxes), (0, 0));
        assert!(image.is_complete());
    }

    // Precinct 0 up to the header of its second packet, precinct 1 up to the
    // body of its second, precinct 2 into the SOP marker segment of its second
    // and nothing of precinct 3.
    let mut client = Client::whole(&index, DataBinForm::Precincts);
    for (number, length) in [(0, 4), (1, 3), (2, 4), (3, 0)] {
        client.cut(DataBin::Precinct(number), length);
    }
    let image = rebuilt(client.rebuild(DataBinForm::Precincts));
    let expected = rebuilt_worked(&[0xe2, 0x11, 0x22, 0x00, 0x00, 0x00], &[0; 4]);
    assert_eq!(image.bytes, expected);
    // The first of precincts 0, 1 and 2.
    assert_eq!((image.packets, image.absent_packets), (3, 5));
    assert!(!image.is_complete());

    // Tile 1 without its header is empty, whatever is held of its precincts.
    let mut client = Client::whole(&index, DataBinForm::Precincts);
    client.set(DataBin::TileHeader(1), &[], false);
    let image = rebuilt(client.rebuild(DataBinForm::Precincts));
    assert_eq!(image.bytes, rebuilt_worked(&first, &[0; 4]));
    assert_eq!((image.packets, image.absent_packets), (4, 4));
    assert_eq!(image.absent_tile_headers, 1);

    // Tile 0 in its second tile-part, whose header is held, up to the SOP
    // marker segment. Tile 1 up to SOT.
    let mut client = Client::whole(&index, DataBinForm::Tiles);
    client.cut(DataBin::Tile(0), 18 + 14 + 7 + 2 + 5);
    client.cut(DataBin::Tile(1), 12);
    let image = rebuilt(client.rebuild(DataBinForm::Tiles));
    assert_eq!(image.bytes, rebuilt_worked(&first, &[0; 4]));
    // The last packet of tile 0 is empty either way.
    assert_eq!((image.packets, image.absent_packets), (3, 5));
    assert_eq!(image.absent_tile_headers, 1);

    // Without the header of that tile-part, its comment is not known.
    client.cut(DataBin::Tile(0), 18 + 14);
    let image = rebuilt(client.rebuild(DataBinForm::Tiles));
    let comment = image.bytes.windows(2).filter(|pair| *pair == [0xff, 0x64]);
    assert_eq!((image.packets, comment.count()), (2, 0));

    // Nothing at all of the packets, and nothing at all.
    let mut client = Client::default();
    for form in FORMS {
        let waiting = Ok(DataBinRebuild::Waiting(DataBin::MainHeader));
        assert_eq!(client.rebuild(form), waiting);
    }
    let main = index.length(DataBin::MainHeader).unwrap() as usize;
    client.set(DataBin::MainHeader, &bytes[..main - 1], false);
    let waiting = Ok(DataBinRebuild::Waiting(DataBin::MainHeader));
    assert_eq!(client.rebuild(DataBinForm::Tiles), waiting);
    client.set(DataBin::MainHeader, &bytes[..main], true);
    let image = rebuilt(client.rebuild(DataBinForm::Tiles));
    assert_eq!((image.packets, image.absent_packets), (0, 8));
    assert_eq!(image.absent_tile_headers, 2);
}

#[track_caller]
fn refused(result: Result<DataBinRebuild>) -> String {
    match result {
        Err(J2kError::InvalidInput { message, .. }) => message.to_string(),
        other => panic!("{other:?}"),
    }
}

/// What cannot be the start of any data-bin is damage, whether or not more of
/// it is to come.
#[test]
fn data_bins_that_are_damaged_are_refused() {
    let bytes = worked();
    let index = DataBinIndex::open(SliceSource::new(&bytes)).unwrap();
    let precincts = Client::whole(&index, DataBinForm::Precincts);
    let tiles = Client::whole(&index, DataBinForm::Tiles);
    let main = precincts.get(DataBin::MainHeader).unwrap().bytes.to_vec();
    let packets = precincts.get(DataBin::Precinct(2)).unwrap().bytes.to_vec();
    let tile = tiles.get(DataBin::Tile(0)).unwrap().bytes.to_vec();
    let with = |bytes: &[u8], at: usize, value: u8| {
        let mut bytes = bytes.to_vec();
        bytes[at] = value;
        bytes
    };
    let sot = [0xff, 0x90, 0, 10, 0, 0, 0, 0, 0, 0, 0, 1];
    for (bin, damaged) in [
        // No SOC, SIZ not first, a marker segment that is cut or is none.
        (DataBin::MainHeader, main[2..].to_vec()),
        (DataBin::MainHeader, [&main[..2], &main[45..]].concat()),
        (DataBin::MainHeader, main[..2].to_vec()),
        (DataBin::MainHeader, main[..main.len() - 1].to_vec()),
        (DataBin::MainHeader, [&main[..], &sot].concat()),
        (DataBin::MainHeader, with(&main, 45, 0)),
        // A second SIZ, the same as the first.
        (DataBin::MainHeader, [&main[..], &main[2..45]].concat()),
        (DataBin::TileHeader(0), sot.to_vec()),
        (DataBin::TileHeader(0), vec![0xff, 0x64, 0, 1]),
        (DataBin::TileHeader(0), vec![0xff, 0x64, 0, 9, 0]),
        (DataBin::TileHeader(0), vec![0]),
        // A packet too many and too few, half a packet, and SOP marker
        // segments of a wrong length, cut and twice.
        (DataBin::Precinct(2), [&packets[..], &[0]].concat()),
        (DataBin::Precinct(2), packets[..1].to_vec()),
        (DataBin::Precinct(0), vec![0xe2, 0x11, 0x22, 0xc2]),
        (DataBin::Precinct(0), Vec::new()),
        (DataBin::Precinct(2), with(&packets, 4, 5)),
        (DataBin::Precinct(2), packets[..6].to_vec()),
        (
            DataBin::Precinct(2),
            [&packets[..7], &packets[1..]].concat(),
        ),
    ] {
        let mut client = precincts.clone();
        client.set(bin, &damaged, true);
        refused(client.rebuild(DataBinForm::Precincts));
    }
    for damaged in [
        // Another tile, a tile-part out of its place, too many of them, too
        // short a one, an SOP number that is another packet's, a packet too
        // many, one tile-part of the two that TNsot would give and something
        // that is no tile-part, a cut one and none.
        with(&tile, 5, 1),
        with(&tile, 10, 1),
        with(&tile, 18 + 10, 2),
        with(&tile, 9, 13),
        with(&tile, tile.len() - 2, 2),
        with(&[&tile[..], &[0]].concat(), 18 + 9, 31),
        with(&with(&tile, 11, 3), 18 + 11, 3),
        with(&with(&tile, 11, 3), 18 + 11, 2),
        [&tile[..], &[0; 12]].concat(),
        tile[..20].to_vec(),
        tile[..tile.len() - 1].to_vec(),
        Vec::new(),
    ] {
        let mut client = tiles.clone();
        client.set(DataBin::Tile(0), &damaged, true);
        refused(client.rebuild(DataBinForm::Tiles));
    }

    // The same where more is to come, if no more could make it sound.
    let mut client = precincts.clone();
    client.set(DataBin::Precinct(2), &[&packets[..], &[0]].concat(), false);
    refused(client.rebuild(DataBinForm::Precincts));
    client.set(DataBin::Precinct(2), &with(&packets, 4, 5), false);
    refused(client.rebuild(DataBinForm::Precincts));
    let mut client = tiles.clone();
    client.set(DataBin::Tile(0), &with(&tile, 5, 1), false);
    refused(client.rebuild(DataBinForm::Tiles));
    client.set(DataBin::Tile(0), &with(&tile, tile.len() - 2, 2), false);
    refused(client.rebuild(DataBinForm::Tiles));

    // An SOP marker segment that has come in part, with a wrong length or
    // number, and the same without the byte that is wrong.
    let cut = |bytes: &[u8], length: usize| bytes[..length].to_vec();
    let mut client = precincts.clone();
    client.set(DataBin::Precinct(2), &cut(&with(&packets, 4, 5), 5), false);
    refused(client.rebuild(DataBinForm::Precincts));
    client.set(DataBin::Precinct(2), &cut(&packets, 4), false);
    rebuilt(client.rebuild(DataBinForm::Precincts));
    let (mut client, end) = (tiles.clone(), tile.len());
    client.set(
        DataBin::Tile(0),
        &cut(&with(&tile, end - 3, 1), end - 2),
        false,
    );
    refused(client.rebuild(DataBinForm::Tiles));
    client.set(DataBin::Tile(0), &cut(&tile, end - 3), false);
    rebuilt(client.rebuild(DataBinForm::Tiles));

    // The same second SIZ where no header of a tile has come, which could not
    // replace it.
    let mut client = Client::default();
    client.set(
        DataBin::MainHeader,
        &[&main[..], &main[2..45]].concat(),
        true,
    );
    for form in FORMS {
        let message = refused(client.rebuild(form));
        assert!(message.contains("SIZ"), "{message}");
    }

    // Without Scod's leave a packet has no SOP marker segment.
    let mut client = precincts.clone();
    client.set(DataBin::MainHeader, &with(&main, 45 + 4, 0), true);
    let message = refused(client.rebuild(DataBinForm::Precincts));
    assert!(message.contains("SOP"), "{message}");
}

/// Packed packet headers whose tile is not known, or that are not all there.
#[test]
fn packed_headers_belong_to_known_tiles() {
    let mut spec = spread(ProgressionOrder::Lrcp);
    spec.packet_headers = Headers::Ppm;
    let bytes = stream(&spec, 3);
    let index = DataBinIndex::open(SliceSource::new(&bytes)).unwrap();
    for form in FORMS {
        let result = Client::whole(&index, form).rebuild(form);
        let Err(J2kError::Unsupported {
            detail: message, ..
        }) = result
        else {
            panic!("{result:?}");
        };
        assert!(message.contains("TLM"), "{message}");
    }

    // PPT of a tile that lacks its last marker segment.
    spec.packet_headers = Headers::Ppt;
    let bytes = stream(&spec, 3);
    let index = DataBinIndex::open(SliceSource::new(&bytes)).unwrap();
    let mut client = Client::whole(&index, DataBinForm::Precincts);
    let header = client.get(DataBin::TileHeader(0)).unwrap().bytes.to_vec();
    let last = header
        .windows(2)
        .rposition(|pair| pair == [0xff, 0x61])
        .unwrap();
    client.set(DataBin::TileHeader(0), &header[..last], true);
    refused(client.rebuild(DataBinForm::Precincts));
}

/// Each limit is reached at the count that it gives and not before.
#[test]
fn limits_hold() {
    let bytes = worked();
    let index = DataBinIndex::open(SliceSource::new(&bytes)).unwrap();
    let limits = DataBinRebuildLimits::default();
    for form in FORMS {
        let client = Client::whole(&index, form);
        let rebuild = |limits: &DataBinRebuildLimits| {
            rebuild_codestream(&|bin| client.get(bin), form, limits)
        };
        let length = rebuilt(rebuild(&limits)).bytes.len() as u64;
        for (limit, most, limited) in [
            ("max_bytes", length, limits.with_max_bytes(length)),
            ("max_packets", 8, limits.with_max_packets(8)),
        ] {
            rebuilt(rebuild(&limited));
            let limited = match limit {
                "max_bytes" => limits.with_max_bytes(most - 1),
                _ => limits.with_max_packets(most - 1),
            };
            let expected = J2kError::LimitExceeded {
                limit,
                requested: most,
                maximum: most - 1,
            };
            assert_eq!(rebuild(&limited), Err(expected));
        }
        for limited in [
            limits.with_max_packet_state(1),
            limits.with_max_bytes(0),
            limits.with_codestream(Part1SourceIndexLimits::default().with_tile_parts(1)),
        ] {
            let result = rebuild(&limited);
            assert!(matches!(result, Err(J2kError::LimitExceeded { .. })));
        }
    }
}
