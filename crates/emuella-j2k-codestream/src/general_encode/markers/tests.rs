//! Marker tests of the general encoder: bytes worked out by hand from Annex
//! A, and pointers checked against what they point to. Round trips through
//! the public decoder are in `emuella-j2k-test-support`.

use alloc::vec;

use super::super::Settings;
use super::*;
use crate::general_encode::{
    GeneralEncodeComponent, GeneralEncodeImage, GeneralEncodeOptions, GeneralEncodeTileParts,
    Layers, MAXIMUM_PRECINCTS, check_grid, encode, encode_with_markers, plan_packets,
};

fn grey(samples: &[u8], stride: usize) -> GeneralEncodeComponent<'_> {
    GeneralEncodeComponent::new(8, false, samples, stride)
}

const PROGRESSIONS: [ProgressionOrder; 5] = [
    ProgressionOrder::Lrcp,
    ProgressionOrder::Rlcp,
    ProgressionOrder::Rpcl,
    ProgressionOrder::Pcrl,
    ProgressionOrder::Cprl,
];

const PACKET_HEADERS: [GeneralEncodePacketHeaders; 3] = [
    GeneralEncodePacketHeaders::BitStream,
    GeneralEncodePacketHeaders::MainHeader,
    GeneralEncodePacketHeaders::TilePartHeaders,
];

/// Options for components of separations 1 and 2 over columns 5 to 16, cut
/// into tiles at column 12. `general_encode/tests.rs` lists their packets:
/// seven in the first tile and eight in the second.
fn off_origin_options() -> GeneralEncodeOptions {
    let mut precincts = MAXIMUM_PRECINCTS;
    precincts[..2].copy_from_slice(&[(1, 0), (2, 3)]);
    GeneralEncodeOptions::default()
        .with_decomposition_levels(1)
        .with_precinct_exponents(precincts)
        .with_tile_origin(5, 0)
        .with_tile_size(7, 9)
}

/// Every byte of a codestream with all the markers that keep packet headers
/// in the bit stream, written out by hand. The samples are mid-grey, so that
/// a packet is one zero byte between its SOP marker segment and its EPH
/// marker: nine bytes.
#[test]
fn optional_markers_follow_annex_a() {
    let samples = [128; 12];
    let components = [grey(&samples, 12), grey(&samples, 12).with_separation(2, 1)];
    let image = GeneralEncodeImage::new(12, 1, &components).with_origin(5, 2);
    let volumes = [
        GeneralEncodeVolume::new(ProgressionOrder::Rlcp).with_resolutions(0, 1),
        GeneralEncodeVolume::new(ProgressionOrder::Cprl)
            .with_resolutions(0, 3)
            .with_components(1, 2),
        GeneralEncodeVolume::new(ProgressionOrder::Pcrl).with_resolutions(1, 2),
    ];
    let own = [GeneralEncodeVolume::new(ProgressionOrder::Rpcl)];
    let tiles = [GeneralEncodeTileProgression::new(1, &own)];
    let comments = [
        GeneralEncodeComment::Binary(&[0xff, 0xd9, 7]),
        GeneralEncodeComment::Latin(b"ab"),
    ];
    let markers = GeneralEncodeMarkers::default()
        .with_progression_volumes(&volumes)
        .with_tile_progressions(&tiles)
        .with_start_of_packet(true)
        .with_end_of_packet_header(true)
        .with_tile_part_lengths(true)
        .with_packet_lengths(true)
        .with_comments(&comments);
    #[rustfmt::skip]
    let mut expected = vec![
        0xff, 0x4f,
        0xff, 0x51, 0, 44, 0, 0,
        0, 0, 0, 17, 0, 0, 0, 3, 0, 0, 0, 5, 0, 0, 0, 2,
        0, 0, 0, 7, 0, 0, 0, 9, 0, 0, 0, 5, 0, 0, 0, 0,
        0, 2, 7, 1, 1, 7, 2, 1,
        // COD: precincts, SOP and EPH; LRCP.
        0xff, 0x52, 0, 14, 0b111, 0, 0, 1, 0, 1, 4, 4, 0, 1, 0x01, 0x32,
        0xff, 0x5c, 0, 7, 0x40, 8 << 3, 9 << 3, 9 << 3, 10 << 3,
        // POC: 2 + 3 * 7 bytes. Every volume ends at layer 1, and the first
        // and last at component 256, written as 0.
        0xff, 0x5f, 0, 23,
        0, 0, 0, 1, 1, 2, 1,
        0, 1, 0, 1, 3, 2, 4,
        1, 0, 0, 1, 2, 2, 3,
        // COM: binary, then Latin.
        0xff, 0x64, 0, 7, 0, 0, 0xff, 0xd9, 7,
        0xff, 0x64, 0, 6, 0, 1, b'a', b'b',
        // TLM: no tile indices, and lengths of two bytes.
        0xff, 0x55, 0, 8, 0, 0, 0, 89, 0, 110,
        // Tile 0: 12 bytes to the end of SOT, 12 of PLT, SOD and 63.
        0xff, 0x90, 0, 10, 0, 0, 0, 0, 0, 89, 0, 1,
        0xff, 0x58, 0, 10, 0, 9, 9, 9, 9, 9, 9, 9,
        0xff, 0x93,
    ];
    for packet in 0..7 {
        expected.extend([0xff, 0x91, 0, 4, 0, packet, 0, 0xff, 0x92]);
    }
    #[rustfmt::skip]
    expected.extend([
        // Tile 1: 12 bytes to the end of SOT, 11 of POC, 13 of PLT, SOD and
        // 72.
        0xff, 0x90, 0, 10, 0, 1, 0, 0, 0, 110, 0, 1,
        0xff, 0x5f, 0, 9, 0, 0, 0, 1, 33, 2, 2,
        0xff, 0x58, 0, 11, 0, 9, 9, 9, 9, 9, 9, 9, 9,
        0xff, 0x93,
    ]);
    for packet in 0..8 {
        expected.extend([0xff, 0x91, 0, 4, 0, packet, 0, 0xff, 0x92]);
    }
    expected.extend([0xff, 0xd9]);
    assert_eq!(
        encode_with_markers(&image, &off_origin_options(), &markers).unwrap(),
        expected
    );
}

/// Three tiles, of which the middle one has no packets, with their packet
/// headers in PPM and in PPT marker segments, written out by hand. The
/// samples are mid-grey, so the other tiles have one packet, of one header
/// byte and no data.
#[test]
fn packed_packet_headers_follow_annex_a() {
    let samples = [128; 2];
    let components = [grey(&samples, 2).with_separation(4, 1)];
    let image = GeneralEncodeImage::new(6, 1, &components);
    let options = GeneralEncodeOptions::default()
        .with_decomposition_levels(0)
        .with_tile_size(2, 1);
    let markers = GeneralEncodeMarkers::default()
        .with_end_of_packet_header(true)
        .with_packet_lengths(true);
    // Everything after SOC, SIZ, COD and QCD.
    let rest = |markers| {
        let codestream = encode_with_markers(&image, &options, &markers).unwrap();
        codestream[2 + 43 + 14 + 6..].to_vec()
    };
    #[rustfmt::skip]
    assert_eq!(rest(markers.with_packet_headers(GeneralEncodePacketHeaders::MainHeader)), [
        // PPM: headers of 3, 0 and 3 bytes for the three tile-parts.
        0xff, 0x60, 0, 21, 0,
        0, 0, 0, 3, 0, 0xff, 0x92, 0, 0, 0, 0, 0, 0, 0, 3, 0, 0xff, 0x92,
        // PLT: nothing of the packet is in the bit stream.
        0xff, 0x90, 0, 10, 0, 0, 0, 0, 0, 20, 0, 1,
        0xff, 0x58, 0, 4, 0, 0, 0xff, 0x93,
        0xff, 0x90, 0, 10, 0, 1, 0, 0, 0, 14, 0, 1, 0xff, 0x93,
        0xff, 0x90, 0, 10, 0, 2, 0, 0, 0, 20, 0, 1,
        0xff, 0x58, 0, 4, 0, 0, 0xff, 0x93,
        0xff, 0xd9,
    ]);
    let markers = markers
        .with_packet_headers(GeneralEncodePacketHeaders::TilePartHeaders)
        .with_start_of_packet(true)
        .with_tile_part_lengths(true);
    #[rustfmt::skip]
    assert_eq!(rest(markers), [
        0xff, 0x55, 0, 10, 0, 0, 0, 34, 0, 14, 0, 34,
        // PLT, then PPT: the SOP marker segment alone is in the bit stream.
        0xff, 0x90, 0, 10, 0, 0, 0, 0, 0, 34, 0, 1,
        0xff, 0x58, 0, 4, 0, 6, 0xff, 0x61, 0, 6, 0, 0, 0xff, 0x92, 0xff, 0x93,
        0xff, 0x91, 0, 4, 0, 0,
        0xff, 0x90, 0, 10, 0, 1, 0, 0, 0, 14, 0, 1, 0xff, 0x93,
        0xff, 0x90, 0, 10, 0, 2, 0, 0, 0, 34, 0, 1,
        0xff, 0x58, 0, 4, 0, 6, 0xff, 0x61, 0, 6, 0, 0, 0xff, 0x92, 0xff, 0x93,
        0xff, 0x91, 0, 4, 0, 0,
        0xff, 0xd9,
    ]);
}

/// Progression changes of 256 and 257 components: indices widen, an end past
/// the last component is written as their number, and 256 in one byte is 0.
#[test]
fn volumes_widen_at_257_components() {
    let volumes = |end| {
        [
            GeneralEncodeVolume::new(ProgressionOrder::Lrcp)
                .with_resolutions(3, 4)
                .with_components(255, end),
            GeneralEncodeVolume::new(ProgressionOrder::Rpcl).with_resolutions(0, 32),
        ]
    };
    let written = |volumes: [GeneralEncodeVolume; 2], components| {
        let execution = Execution::unlimited();
        let mut output = Store::new(&execution);
        put_progression_changes(&mut output, &volumes, components, 1).unwrap();
        output.to_vec()
    };
    #[rustfmt::skip]
    assert_eq!(written(volumes(256), 256), [
        0xff, 0x5f, 0, 16, 3, 255, 0, 1, 4, 0, 0, 0, 0, 0, 1, 32, 0, 2,
    ]);
    assert_eq!(written(volumes(900), 256), written(volumes(256), 256));
    #[rustfmt::skip]
    assert_eq!(written(volumes(256), 257), [
        0xff, 0x5f, 0, 20,
        3, 0, 255, 0, 1, 4, 1, 0, 0,
        0, 0, 0, 0, 1, 32, 1, 1, 2,
    ]);
}

/// Component, resolution and precinct column of a tile's packets in turn.
fn scheduled(
    tile: usize,
    markers: &GeneralEncodeMarkers<'_>,
    options: &GeneralEncodeOptions,
) -> Vec<(u16, u8, u64)> {
    let components = [grey(&[], 0), grey(&[], 0).with_separation(2, 1)];
    let image = GeneralEncodeImage::new(12, 1, &components).with_origin(5, 2);
    let rect = check_grid(&image, options)
        .unwrap()
        .tiles()
        .nth(tile)
        .unwrap();
    let execution = Execution::unlimited();
    let mut schedules = Schedules::new(markers, &image, options, 1, &execution).unwrap();
    let schedule = schedules.tile(tile as u16).unwrap();
    plan_packets(
        &image,
        &Settings::plain(options),
        &Layers::One,
        schedule,
        rect,
        &execution,
    )
    .unwrap()
    .iter()
    .map(|packet| (packet.component, packet.resolution, packet.precinct.0))
    .collect()
}

/// The packets of the first tile of [`off_origin_options`], scheduled by
/// volumes. Component 0 has precincts 1 and 2 at both levels, at columns 4
/// and 8; component 1 has precinct 1 at level 0, at column 8, and 0 and 1 at
/// level 1, at 0 and 8.
#[test]
fn volumes_place_packets_that_no_earlier_volume_has() {
    let options = off_origin_options();
    let volume = GeneralEncodeVolume::new;
    let all = [
        (0, 0, 1),
        (0, 0, 2),
        (1, 0, 1),
        (0, 1, 1),
        (0, 1, 2),
        (1, 1, 0),
        (1, 1, 1),
    ];
    let none = GeneralEncodeMarkers::default();
    assert_eq!(scheduled(0, &none, &options), all);

    // Component 1 first, whole; then what is left by position.
    let volumes = [
        volume(ProgressionOrder::Rlcp).with_components(1, 2),
        volume(ProgressionOrder::Pcrl),
        volume(ProgressionOrder::Cprl),
    ];
    let markers = none.with_progression_volumes(&volumes);
    let changed = [
        (1, 0, 1),
        (1, 1, 0),
        (1, 1, 1),
        (0, 0, 1),
        (0, 1, 1),
        (0, 0, 2),
        (0, 1, 2),
    ];
    assert_eq!(scheduled(0, &markers, &options), changed);
    // The progression of the options gives way.
    let options = options.with_progression(ProgressionOrder::Rpcl);
    assert_eq!(scheduled(0, &markers, &options), changed);

    // The highest level first, by component; then level 0 by position. The
    // second volume overlaps the first.
    let own = [
        volume(ProgressionOrder::Lrcp).with_resolutions(1, 2),
        volume(ProgressionOrder::Rpcl).with_resolutions(0, 2),
    ];
    let tiles = [GeneralEncodeTileProgression::new(0, &own)];
    let markers = markers.with_tile_progressions(&tiles);
    assert_eq!(
        scheduled(0, &markers, &options),
        [
            (0, 1, 1),
            (0, 1, 2),
            (1, 1, 0),
            (1, 1, 1),
            (0, 0, 1),
            (0, 0, 2),
            (1, 0, 1),
        ]
    );
    // The other tile keeps the image's volumes, its component 1 first.
    let other = scheduled(1, &markers, &options);
    assert_eq!(
        other.iter().map(|packet| packet.0).collect::<Vec<_>>(),
        [1, 1, 1, 1, 0, 0, 0, 0]
    );
}

/// The volume of each component, resolution and layer against a search for the
/// first that covers it, over ranges that nest, overlap, repeat and end past
/// the image.
#[test]
fn schedules_take_the_first_volume_that_covers() {
    const COMPONENTS: usize = 11;
    let mut state = 1_u32;
    let mut random = |limit: u32| {
        state ^= state << 13;
        state ^= state >> 17;
        state ^= state << 5;
        state % limit
    };
    for round in 0..500 {
        let layers = if round < 250 { 1 } else { 6 };
        let volumes: Vec<_> = (0..1 + random(12))
            .map(|_| {
                let (resolution, component) = (random(6) as u8, random(11) as u16);
                GeneralEncodeVolume::new(PROGRESSIONS[random(5) as usize])
                    .with_resolutions(resolution, resolution + 1 + random(4) as u8)
                    .with_components(component, component + 1 + random(12) as u16)
                    .with_end_layer(1 + random(8) as u16)
            })
            .collect();
        let schedule =
            Schedule::new(&volumes, COMPONENTS, 5, layers, &Execution::unlimited()).unwrap();
        for resolution in 0..5 {
            for component in 0..COMPONENTS as u16 {
                let covering = |layer| {
                    volumes.iter().position(|volume| {
                        (volume.first_resolution..volume.end_resolution).contains(&resolution)
                            && (volume.first_component..volume.end_component).contains(&component)
                            && layer < volume.end_layer
                    })
                };
                let expected: Vec<_> = (0..layers).map_while(covering).collect();
                let placed: Vec<_> = schedule.placed(component, resolution).collect();
                let volumes_of: Vec<_> = placed
                    .iter()
                    .flat_map(|placed| placed.layers.clone().map(|_| usize::from(placed.volume)))
                    .collect();
                assert_eq!(volumes_of, expected);
                let mut next = 0;
                for placed in placed {
                    assert_eq!(placed.layers.start, next);
                    next = placed.layers.end;
                }
            }
        }
    }
}

fn refusal(
    image: &GeneralEncodeImage<'_>,
    options: &GeneralEncodeOptions,
    markers: &GeneralEncodeMarkers<'_>,
) -> (&'static str, Option<u16>) {
    match encode_with_markers(image, options, markers) {
        Err(GeneralEncodeError::InvalidParameter {
            parameter,
            component,
            ..
        }) => (parameter, component),
        other => panic!("expected an invalid parameter, got {other:?}"),
    }
}

#[test]
fn volumes_outside_part_1_are_refused() {
    let samples = [0; 4];
    let components = [grey(&samples, 2), grey(&samples, 2)];
    let image = GeneralEncodeImage::new(2, 2, &components);
    let options = GeneralEncodeOptions::default().with_decomposition_levels(1);
    let all = GeneralEncodeVolume::new(ProgressionOrder::Lrcp);
    let attempt = |volume: GeneralEncodeVolume| {
        let volumes = [volume, all];
        let main = GeneralEncodeMarkers::default().with_progression_volumes(&volumes);
        let tiles = [GeneralEncodeTileProgression::new(0, &volumes)];
        let own = GeneralEncodeMarkers::default().with_tile_progressions(&tiles);
        let admitted = encode_with_markers(&image, &options, &main).is_ok();
        assert_eq!(
            encode_with_markers(&image, &options, &own).is_ok(),
            admitted
        );
        if !admitted {
            assert_eq!(refusal(&image, &options, &main), ("volume", None));
            assert_eq!(refusal(&image, &options, &own), ("volume", None));
        }
        admitted
    };
    assert!(attempt(all.with_resolutions(32, 33)));
    assert!(!attempt(all.with_resolutions(32, 34)));
    assert!(!attempt(all.with_resolutions(1, 1)));
    assert!(!attempt(all.with_resolutions(2, 1)));
    assert!(attempt(all.with_components(1, 16_384)));
    assert!(!attempt(all.with_components(1, 16_385)));
    assert!(!attempt(all.with_components(1, 1)));
    assert!(!attempt(all.with_components(1, 0)));
    // The image has no component 2 to start with.
    assert!(!attempt(all.with_components(2, 3)));
}

/// A POC marker segment's length holds 9361 volumes of seven bytes, or 7281
/// of nine.
#[test]
fn volumes_are_limited_by_their_marker_segment() {
    for (components, limit) in [(256, 9361), (257, 7281)] {
        let all = GeneralEncodeVolume::new(ProgressionOrder::Lrcp);
        let volumes = vec![all; limit + 1];
        assert_eq!(check_volumes(&volumes[1..], components), Ok(()));
        assert_eq!(
            check_volumes(&volumes, components),
            Err(GeneralEncodeError::LimitExceeded {
                resource: "progression order volumes in a header",
                requested: limit as u64 + 1,
                limit: limit as u64,
            })
        );
        let execution = Execution::unlimited();
        let mut output = Store::new(&execution);
        put_progression_changes(&mut output, &volumes[1..], components, 1).unwrap();
        let length = output.len() - 2;
        assert_eq!(output[2..4], (length as u16).to_be_bytes());
        assert!(length <= 65_535);
    }
}

/// Volumes must cover the packets there are, in every tile, and no more.
#[test]
fn volumes_that_leave_packets_out_are_refused() {
    // Component 1 has no sample in the second tile.
    let samples = [0; 4];
    let components = [grey(&samples, 4), grey(&samples, 1).with_separation(4, 1)];
    let image = GeneralEncodeImage::new(4, 1, &components);
    let options = GeneralEncodeOptions::default()
        .with_decomposition_levels(1)
        .with_tile_size(2, 1);
    let all = GeneralEncodeVolume::new(ProgressionOrder::Lrcp);
    let component = |index| [all.with_components(index, index + 1)];
    let (first, second) = (component(0), component(1));
    for division in [
        GeneralEncodeTileParts::Single,
        GeneralEncodeTileParts::ByResolution,
    ] {
        let options = options.with_tile_parts(division);
        let none = GeneralEncodeMarkers::default();
        let markers = none.with_progression_volumes(&first);
        assert_eq!(refusal(&image, &options, &markers), ("volumes", Some(1)));
        let markers = none.with_progression_volumes(&second);
        assert_eq!(refusal(&image, &options, &markers), ("volumes", Some(0)));
        let lowest = [all.with_resolutions(0, 1)];
        let markers = none.with_progression_volumes(&lowest);
        assert_eq!(refusal(&image, &options, &markers), ("volumes", Some(0)));

        let own = |tile, volumes| [GeneralEncodeTileProgression::new(tile, volumes)];
        let (tile_0, tile_1) = (own(0, &first), own(1, &first));
        let markers = none.with_tile_progressions(&tile_0);
        assert_eq!(refusal(&image, &options, &markers), ("volumes", Some(1)));
        let markers = none.with_tile_progressions(&tile_1);
        assert!(encode_with_markers(&image, &options, &markers).is_ok());
        // Volumes of a tile's own make up for the image's.
        let whole = [all];
        let tile_0 = own(0, &whole);
        let markers = none
            .with_progression_volumes(&first)
            .with_tile_progressions(&tile_0);
        assert!(encode_with_markers(&image, &options, &markers).is_ok());
    }
}

#[test]
fn tile_progressions_name_tiles_once_and_in_order() {
    let samples = [0; 3];
    let components = [grey(&samples, 3)];
    let image = GeneralEncodeImage::new(3, 1, &components);
    let options = GeneralEncodeOptions::default().with_tile_size(1, 1);
    let volumes = [GeneralEncodeVolume::new(ProgressionOrder::Lrcp)];
    let own = |tile| GeneralEncodeTileProgression::new(tile, &volumes);
    let attempt = |tiles: &[GeneralEncodeTileProgression<'_>]| {
        let markers = GeneralEncodeMarkers::default().with_tile_progressions(tiles);
        match encode_with_markers(&image, &options, &markers) {
            Ok(_) => true,
            Err(_) => {
                let refused = refusal(&image, &options, &markers);
                assert_eq!(refused, ("tile_progressions", None));
                false
            }
        }
    };
    assert!(attempt(&[own(0), own(2)]));
    assert!(!attempt(&[own(2), own(0)]));
    assert!(!attempt(&[own(1), own(1)]));
    assert!(!attempt(&[own(3)]));
    assert!(!attempt(&[GeneralEncodeTileProgression::new(0, &[])]));
}

/// The power-of-two rule of RPCL and PCRL holds for the volumes too.
#[test]
fn positional_volumes_need_power_of_two_sampling() {
    let samples = [0; 9];
    let components = [grey(&samples, 9), grey(&samples, 3).with_separation(3, 1)];
    let image = GeneralEncodeImage::new(9, 1, &components);
    let options = GeneralEncodeOptions::default();
    for progression in PROGRESSIONS {
        let volumes = [GeneralEncodeVolume::new(progression)];
        let tiles = [GeneralEncodeTileProgression::new(0, &volumes)];
        let none = GeneralEncodeMarkers::default();
        for markers in [
            none.with_progression_volumes(&volumes),
            none.with_tile_progressions(&tiles),
        ] {
            if matches!(progression, ProgressionOrder::Rpcl | ProgressionOrder::Pcrl) {
                let refused = refusal(&image, &options, &markers);
                assert_eq!(refused, ("separation", Some(1)));
            } else {
                assert!(encode_with_markers(&image, &options, &markers).is_ok());
            }
        }
    }
}

#[test]
fn comments_have_a_byte_and_fit_their_marker_segment() {
    let samples = [0; 1];
    let components = [grey(&samples, 1)];
    let image = GeneralEncodeImage::new(1, 1, &components);
    let options = GeneralEncodeOptions::default();
    let bytes = vec![0xff; MAX_COMMENT_BYTES + 1];
    for wrap in [GeneralEncodeComment::Binary, GeneralEncodeComment::Latin] {
        for refused in [&[][..], &bytes] {
            let comments = [wrap(&[1]), wrap(refused)];
            let markers = GeneralEncodeMarkers::default().with_comments(&comments);
            assert_eq!(refusal(&image, &options, &markers), ("comments", None));
        }
    }
    let comments = [GeneralEncodeComment::Latin(&bytes[1..])];
    let markers = GeneralEncodeMarkers::default().with_comments(&comments);
    let plain = encode(&image, &options).unwrap();
    let codestream = encode_with_markers(&image, &options, &markers).unwrap();
    let place = plain
        .windows(4)
        .position(|bytes| bytes == [0xff, 0x90, 0, 10])
        .unwrap();
    assert_eq!(codestream[..place], plain[..place]);
    let comment = &codestream[place..][..2 + 65_535];
    assert_eq!(comment[..6], [0xff, 0x64, 0xff, 0xff, 0, 1]);
    assert_eq!(comment[6..], bytes[1..]);
    assert_eq!(codestream[place + 2 + 65_535..], plain[place..]);
}

/// Packet lengths at the ends of what one to five bytes hold.
#[test]
fn packet_lengths_take_seven_bits_a_byte() {
    for (length, expected) in [
        (0_usize, &[0][..]),
        (127, &[0x7f]),
        (130, &[0x81, 0x02]),
        ((1 << 14) - 1, &[0xff, 0x7f]),
        (1 << 14, &[0x81, 0x80, 0]),
        ((1 << 21) - 1, &[0xff, 0xff, 0x7f]),
        (1 << 21, &[0x81, 0x80, 0x80, 0]),
        ((1 << 28) - 1, &[0xff, 0xff, 0xff, 0x7f]),
        (1 << 28, &[0x81, 0x80, 0x80, 0x80, 0]),
        (u32::MAX as usize, &[0x8f, 0xff, 0xff, 0xff, 0x7f]),
    ] {
        let execution = Execution::unlimited();
        let mut series = Series::new(&execution);
        series.push(&[9]).unwrap();
        series.push_packet_length(length).unwrap();
        assert_eq!(series.item(0), [9]);
        assert_eq!(series.item(1), expected, "{length}");
        assert_eq!(series.item(2), []);
    }
}

/// Marker, index and content of each segment in turn, checking that lengths
/// lead from one to the next.
fn segments(mut bytes: &[u8]) -> Vec<(u16, u8, &[u8])> {
    let mut found = Vec::new();
    while let [a, b, c, d, index, rest @ ..] = bytes {
        let length = usize::from(u16::from_be_bytes([*c, *d]));
        found.push((
            u16::from_be_bytes([*a, *b]),
            *index,
            &rest[..length.checked_sub(3).unwrap()],
        ));
        bytes = &rest[length - 3..];
    }
    assert_eq!(bytes, []);
    found
}

/// A series holds items of these lengths, each filled with its number.
fn series<'e>(execution: &'e Execution<'e>, lengths: &[usize]) -> Series<'e> {
    let mut series = Series::new(execution);
    for (length, number) in lengths.iter().zip((0..=250_u8).cycle()) {
        series.push(&vec![number; *length]).unwrap();
    }
    series
}

/// A segment has room for 65532 bytes, and items go to the next one whole.
#[test]
fn series_fill_segments_with_whole_items() {
    let split = |lengths: &[usize]| {
        let execution = Execution::unlimited();
        let series = series(&execution, lengths);
        let mut output = Store::new(&execution);
        series.put_packet_lengths(&mut output).unwrap();
        let segments = segments(&output);
        let mut content = Vec::new();
        for ((marker, index, bytes), expected) in segments.iter().zip(0..) {
            assert_eq!((*marker, *index), (0xff58, expected));
            content.extend_from_slice(bytes);
        }
        assert_eq!(content, *series.bytes);
        segments
            .iter()
            .map(|(.., bytes)| bytes.len())
            .collect::<Vec<_>>()
    };
    assert_eq!(split(&[]), []);
    assert_eq!(split(&[1]), [1]);
    assert_eq!(split(&[65_532]), [65_532]);
    assert_eq!(split(&[65_532, 1]), [65_532, 1]);
    assert_eq!(split(&[65_530, 2, 3]), [65_532, 3]);
    assert_eq!(split(&[65_530, 3, 65_529]), [65_530, 65_532]);
    assert_eq!(split(&[1, 65_532, 1]), [1, 65_532, 1]);
}

#[test]
fn series_that_do_not_fit_are_refused() {
    let put = |lengths: &[usize]| {
        let execution = Execution::unlimited();
        let mut output = Store::new(&execution);
        series(&execution, lengths)
            .put_tile_part_packet_headers(&mut output)
            .map(|()| segments(&output).len())
    };
    let too_long = Err(GeneralEncodeError::LimitExceeded {
        resource: "bytes for one packet header in a marker segment",
        requested: 65_533,
        limit: 65_532,
    });
    assert_eq!(put(&[65_533]), too_long);
    assert_eq!(put(&[7, 65_533, 7]), too_long);
    assert_eq!(put(&[40_000; 256]), Ok(256));
    assert_eq!(
        put(&[40_000; 257]),
        Err(GeneralEncodeError::LimitExceeded {
            resource: "PPT marker segments in a tile-part",
            requested: 257,
            limit: 256,
        })
    );
}

/// Nppm stays with the first packet header of its tile-part, so that no PPM
/// marker segment ends between the two; the headers after it may go on in the
/// next one.
#[test]
fn main_packet_headers_keep_each_length_with_a_header() {
    let split = |tile_parts: &[&[usize]]| {
        let execution = Execution::unlimited();
        let mut packed = Series::new(&execution);
        for lengths in tile_parts {
            packed.push_tile_part(&series(&execution, lengths)).unwrap();
        }
        let mut output = Store::new(&execution);
        packed.put_main_packet_headers(&mut output).map(|()| {
            let mut starts = Vec::new();
            for (marker, _, bytes) in segments(&output) {
                assert_eq!(marker, 0xff60);
                starts.push((bytes.len(), bytes[..bytes.len().min(4)].to_vec()));
            }
            starts
        })
    };
    // 4 + 60000, then 4 + 5524 fills the segment.
    assert_eq!(
        split(&[&[60_000], &[5524, 2]]).unwrap(),
        [(65_532, vec![0, 0, 0xea, 0x60]), (2, vec![1, 1])]
    );
    // One byte more and Nppm, 5525 + 2, moves with it.
    assert_eq!(
        split(&[&[60_000], &[5525, 2]]).unwrap(),
        [
            (60_004, vec![0, 0, 0xea, 0x60]),
            (5531, vec![0, 0, 0x15, 0x97])
        ]
    );
    // A tile-part without packets is its length alone.
    assert_eq!(split(&[&[], &[1]]).unwrap(), [(9, vec![0; 4])]);
    assert_eq!(split(&[&[65_528]]).unwrap()[0].0, 65_532);
    assert_eq!(
        split(&[&[65_529]]),
        Err(GeneralEncodeError::LimitExceeded {
            resource: "bytes for one packet header in a marker segment",
            requested: 65_533,
            limit: 65_532,
        })
    );
}

/// The four forms of TLM, and the smallest each admits.
#[test]
fn tile_part_lengths_take_the_smallest_fields() {
    let written = |tile_parts: &[(u16, u32)]| {
        let execution = Execution::unlimited();
        let mut output = Store::new(&execution);
        put_tile_part_lengths(&mut output, tile_parts).unwrap();
        output.to_vec()
    };
    assert_eq!(
        written(&[(0, 14), (1, 65_535)]),
        [0xff, 0x55, 0, 8, 0, 0x00, 0, 14, 0xff, 0xff]
    );
    assert_eq!(
        written(&[(0, 14), (1, 65_536)]),
        [0xff, 0x55, 0, 12, 0, 0x40, 0, 0, 0, 14, 0, 1, 0, 0]
    );
    assert_eq!(
        written(&[(0, 14), (0, 15), (1, 65_535)]),
        [
            0xff, 0x55, 0, 13, 0, 0x10, 0, 0, 14, 0, 0, 15, 1, 0xff, 0xff
        ]
    );
    assert_eq!(
        written(&[(0, 65_536), (0, 15)]),
        [0xff, 0x55, 0, 14, 0, 0x50, 0, 0, 1, 0, 0, 0, 0, 0, 0, 15]
    );
    // Tile 254 is the last for one byte, and only where a tile has more than
    // one tile-part does the index appear at all.
    let grid = |tiles: u16, twice: bool| {
        let first = twice.then_some((0, 14));
        let tiles: Vec<_> = first
            .into_iter()
            .chain((0..tiles).map(|tile| (tile, 14)))
            .collect();
        let output = written(&tiles);
        let segments = segments(&output);
        let content: usize = segments.iter().map(|(.., bytes)| bytes.len() - 1).sum();
        assert_eq!(content % tiles.len(), 0);
        (segments[0].2[0], content / tiles.len(), segments.len())
    };
    assert_eq!(grid(300, false), (0x00, 2, 1));
    assert_eq!(grid(255, true), (0x10, 3, 1));
    assert_eq!(grid(256, true), (0x20, 4, 1));
    // 65531 bytes of two-byte entries hold 32765.
    assert_eq!(grid(32_765, false), (0x00, 2, 1));
    assert_eq!(grid(32_766, false), (0x00, 2, 2));
    assert_eq!(grid(65_535, false), (0x00, 2, 3));
}

/// Noise in stretches of 1500 samples, between others of mid-grey, which
/// leave some packets empty.
fn noise(length: usize) -> Vec<u8> {
    let mut state = 7_u32;
    (0..length)
        .map(|place| {
            state ^= state << 13;
            state ^= state >> 17;
            state ^= state << 5;
            if place / 1500 % 2 == 0 {
                (state >> 5) as u8
            } else {
                128
            }
        })
        .collect()
}

/// A marker segment of a header: its marker and what follows its length.
type Segment<'a> = (u16, &'a [u8]);

struct ParsedTilePart<'a> {
    tile: u16,
    bytes: &'a [u8],
    segments: Vec<Segment<'a>>,
    data: &'a [u8],
}

/// The marker segments of a header, up to `end`, and what follows them.
fn header(mut bytes: &[u8], end: u16) -> (Vec<Segment<'_>>, &[u8]) {
    let mut segments = Vec::new();
    loop {
        let marker = u16::from_be_bytes([bytes[0], bytes[1]]);
        if marker == end {
            return (segments, bytes);
        }
        let length = usize::from(u16::from_be_bytes([bytes[2], bytes[3]]));
        segments.push((marker, &bytes[4..2 + length]));
        bytes = &bytes[2 + length..];
    }
}

/// The main header's segments, and the tile-parts that each Psot leads to.
fn walk(codestream: &[u8]) -> (Vec<Segment<'_>>, Vec<ParsedTilePart<'_>>) {
    assert_eq!(codestream[..2], [0xff, 0x4f]);
    let (main, mut rest) = header(&codestream[2..], 0xff90);
    let mut tile_parts = Vec::new();
    while rest != [0xff, 0xd9] {
        let length = u32::from_be_bytes(rest[6..10].try_into().unwrap()) as usize;
        let (bytes, next) = rest.split_at(length);
        let (segments, data) = header(bytes, 0xff93);
        tile_parts.push(ParsedTilePart {
            tile: u16::from_be_bytes([bytes[4], bytes[5]]),
            bytes,
            segments,
            data: &data[2..],
        });
        rest = next;
    }
    (main, tile_parts)
}

/// The content of a marker's segments, whose first byte must number them.
fn gathered(segments: &[Segment<'_>], marker: u16) -> Vec<u8> {
    let mut content = Vec::new();
    let series = segments.iter().filter(|segment| segment.0 == marker);
    for ((_, bytes), expected) in series.zip(0..) {
        assert_eq!(bytes[0], expected);
        content.extend_from_slice(&bytes[1..]);
    }
    content
}

/// Cut a tile-part's data where its PLT marker segments say.
fn packets<'a>(tile_part: &ParsedTilePart<'a>) -> Vec<&'a [u8]> {
    let mut packets = Vec::new();
    let mut data = tile_part.data;
    let mut length = 0;
    for byte in gathered(&tile_part.segments, 0xff58) {
        length = length << 7 | usize::from(byte & 0x7f);
        if byte & 0x80 == 0 {
            let (packet, rest) = data.split_at(length);
            packets.push(packet);
            (data, length) = (rest, 0);
        }
    }
    assert_eq!((data, length), (&[][..], 0));
    packets
}

/// Every pointer and packed header against the emitted bytes: TLM against
/// each Psot, PLT against the SOP marker segments that it must land on, and
/// PPM and PPT against the headers that EPH ends in the bit stream.
#[test]
fn marker_contents_match_the_emitted_bytes() {
    let samples = noise(61 * 47 + 200);
    let components = [
        grey(&samples, 61),
        grey(&samples[100..], 61).with_separation(2, 1),
        grey(&samples[200..], 61).with_separation(1, 2),
    ];
    let image = GeneralEncodeImage::new(61, 47, &components);
    let mut precincts = MAXIMUM_PRECINCTS;
    precincts[..3].copy_from_slice(&[(1, 2), (3, 2), (4, 3)]);
    let volumes = [
        GeneralEncodeVolume::new(ProgressionOrder::Pcrl).with_resolutions(0, 2),
        GeneralEncodeVolume::new(ProgressionOrder::Cprl),
    ];
    for progression in PROGRESSIONS {
        for division in [
            GeneralEncodeTileParts::Single,
            GeneralEncodeTileParts::ByResolution,
            GeneralEncodeTileParts::ByComponent,
        ] {
            for volumes in [&[][..], &volumes] {
                let options = GeneralEncodeOptions::default()
                    .with_decomposition_levels(2)
                    .with_code_block_exponents(2, 2)
                    .with_precinct_exponents(precincts)
                    .with_progression(progression)
                    .with_tile_size(40, 30)
                    .with_tile_parts(division);
                let markers = GeneralEncodeMarkers::default().with_progression_volumes(volumes);
                check_contents(&image, &options, markers);
            }
        }
    }
}

fn check_contents(
    image: &GeneralEncodeImage<'_>,
    options: &GeneralEncodeOptions,
    markers: GeneralEncodeMarkers<'_>,
) {
    let plain = encode_with_markers(image, options, &markers).unwrap();
    let (plain_main, plain) = walk(&plain);
    let markers = markers
        .with_tile_part_lengths(true)
        .with_packet_lengths(true)
        .with_start_of_packet(true)
        .with_end_of_packet_header(true);
    // The header of each packet by tile-part, and the rest of the packet.
    let mut reference = Vec::new();
    for packet_headers in PACKET_HEADERS {
        let inline = packet_headers == GeneralEncodePacketHeaders::BitStream;
        let markers = markers.with_packet_headers(packet_headers);
        let codestream = encode_with_markers(image, options, &markers).unwrap();
        let (main, tile_parts) = walk(&codestream);

        // Nothing else in the main header changes but Scod.
        let others: Vec<_> = main
            .iter()
            .filter(|segment| ![0xff55, 0xff60].contains(&segment.0))
            .collect();
        assert_eq!(others.len(), plain_main.len());
        for (with, without) in others.iter().zip(&plain_main) {
            if with.0 == 0xff52 {
                assert_eq!(with.1[0], without.1[0] | 6);
                assert_eq!(with.1[1..], without.1[1..]);
            } else {
                assert_eq!(*with, without);
            }
        }

        let lengths: Vec<_> = tile_parts
            .iter()
            .flat_map(|part| {
                let length = (part.bytes.len() as u16).to_be_bytes();
                [part.tile as u8, length[0], length[1]]
            })
            .collect();
        if options.tile_parts == GeneralEncodeTileParts::Single {
            let lengths: Vec<_> = lengths.chunks(3).flat_map(|entry| &entry[1..]).collect();
            assert!(gathered(&main, 0xff55)[1..].iter().eq(lengths));
        } else {
            let found = gathered(&main, 0xff55);
            assert_eq!((found[0], &found[1..]), (0x10, &lengths[..]));
        }

        let mut packed_main = &gathered(&main, 0xff60)[..];
        let mut number = 0_u16;
        for (place, part) in tile_parts.iter().enumerate() {
            if place == 0 || tile_parts[place - 1].tile != part.tile {
                number = 0;
            }
            let mut headers = Vec::new();
            let mut bodies = Vec::new();
            for packet in packets(part) {
                assert_eq!(packet[..4], [0xff, 0x91, 0, 4]);
                assert_eq!(packet[4..6], number.to_be_bytes());
                number += 1;
                let packet = &packet[6..];
                // Bit stuffing keeps 0xff92 out of a header.
                let end = packet
                    .windows(2)
                    .position(|bytes| bytes == [0xff, 0x92])
                    .filter(|_| inline)
                    .map_or(0, |end| end + 2);
                headers.push(packet[..end].to_vec());
                bodies.push(packet[end..].to_vec());
            }
            let packed_part = gathered(&part.segments, 0xff61);
            if inline {
                assert_eq!((packed_main, &packed_part[..]), (&[][..], &[][..]));
                assert!(headers.iter().all(|header| header.len() > 2));
                // The plain codestream has the same packets, bare.
                let bare: Vec<_> = headers
                    .iter()
                    .zip(&bodies)
                    .flat_map(|(header, body)| header[..header.len() - 2].iter().chain(body))
                    .copied()
                    .collect();
                assert_eq!(plain[place].data, bare);
                reference.push((headers.concat(), bodies));
                continue;
            }
            let packed = if packet_headers == GeneralEncodePacketHeaders::MainHeader {
                let (length, rest) = packed_main.split_at(4);
                let length = u32::from_be_bytes(length.try_into().unwrap()) as usize;
                let (packed, rest) = rest.split_at(length);
                packed_main = rest;
                assert!(packed_part.is_empty());
                packed.to_vec()
            } else {
                packed_part
            };
            assert_eq!((packed, bodies), reference[place]);
        }
        assert_eq!(packed_main, []);
        assert_eq!(tile_parts.len(), plain.len());
        assert_eq!(tile_parts.len(), reference.len());
    }
    // Tiles in one part hold packets with data and packets without.
    assert!(
        options.tile_parts != GeneralEncodeTileParts::Single
            || reference.iter().any(|(_, bodies)| {
                bodies.iter().any(Vec::is_empty) && !bodies.iter().all(Vec::is_empty)
            })
    );
}

/// 65792 packets in a tile: their numbers start again from 0 after 65535, and
/// their lengths and headers, a byte each, need a second marker segment.
#[test]
fn packets_beyond_two_bytes_of_count() {
    let samples = vec![128; 257 * 256];
    let components = [grey(&samples, 257)];
    let image = GeneralEncodeImage::new(257, 256, &components);
    let mut precincts = MAXIMUM_PRECINCTS;
    precincts[0] = (0, 0);
    let options = GeneralEncodeOptions::default()
        .with_decomposition_levels(0)
        .with_precinct_exponents(precincts);
    let markers = GeneralEncodeMarkers::default()
        .with_start_of_packet(true)
        .with_packet_lengths(true);
    let lengths = |segments: &[Segment<'_>], marker| {
        segments
            .iter()
            .filter(|segment| segment.0 == marker)
            .map(|segment| segment.1.len() - 1)
            .collect::<Vec<_>>()
    };

    let codestream = encode_with_markers(&image, &options, &markers).unwrap();
    let (_, tile_parts) = walk(&codestream);
    assert_eq!(lengths(&tile_parts[0].segments, 0xff58), [65_532, 260]);
    let packets = packets(&tile_parts[0]);
    assert_eq!(packets.len(), 65_792);
    for (packet, number) in packets.iter().zip(0_u32..) {
        let [_, _, high, low] = number.to_be_bytes();
        assert_eq!(*packet, [0xff, 0x91, 0, 4, high, low, 0]);
    }

    let markers = markers.with_packet_headers(GeneralEncodePacketHeaders::MainHeader);
    let codestream = encode_with_markers(&image, &options, &markers).unwrap();
    // Nppm is in the first of the two.
    assert_eq!(lengths(&walk(&codestream).0, 0xff60), [65_532, 264]);
}
