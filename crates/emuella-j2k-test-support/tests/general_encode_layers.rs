//! Quality layers of the general encoder through the public decoder: every
//! prefix of the layers decodes to what its coding passes hold.
//!
//! What a prefix must decode to comes from two places apart from the layered
//! codestream: the squared error that the Tier-1 crate measures on the
//! coefficients, and a codestream whose only layer has the same passes.

use emuella_j2k_codestream::ProgressionOrder;
use emuella_j2k_codestream::general_encode::{
    GeneralEncodeArray, GeneralEncodeBlockCoder, GeneralEncodeCodeBlockStyle, GeneralEncodeCoding,
    GeneralEncodeComment, GeneralEncodeComponent, GeneralEncodeComponentCollection,
    GeneralEncodeComponentStage, GeneralEncodeControl, GeneralEncodeError, GeneralEncodeHtPasses,
    GeneralEncodeImage, GeneralEncodeLayers, GeneralEncodeMarkers, GeneralEncodeOptions,
    GeneralEncodePacketHeaders, GeneralEncodePart2, GeneralEncodePart2Component,
    GeneralEncodeQuantization, GeneralEncodeStep, GeneralEncodeTileParts, GeneralEncodeVolume,
    encode, encode_with_control, encode_with_markers,
};
use emuella_j2k_codestream::tier1::{
    CodeBlockDimensions, CodeBlockDistortionScratch, CodeBlockEncodeSpec, Subband,
    code_block_pass_squared_errors,
};
use emuella_j2k_core::{
    ComponentLayout, DecodeMode, DecodeOptions, ImageData, PartialDecodeOptions, ResolutionLevel,
    decode, decode_partial,
};

const PROGRESSIONS: [ProgressionOrder; 5] = [
    ProgressionOrder::Lrcp,
    ProgressionOrder::Rlcp,
    ProgressionOrder::Rpcl,
    ProgressionOrder::Pcrl,
    ProgressionOrder::Cprl,
];

/// Every pass that a code-block has.
const ALL: u8 = 255;

/// The styles whose bits of Table A.19 (PDF page 49) are set in `chosen`.
fn styles(chosen: u8) -> GeneralEncodeCodeBlockStyle {
    [
        GeneralEncodeCodeBlockStyle::BYPASS,
        GeneralEncodeCodeBlockStyle::RESET_CONTEXTS,
        GeneralEncodeCodeBlockStyle::TERMINATE_EACH_PASS,
        GeneralEncodeCodeBlockStyle::VERTICALLY_CAUSAL,
        GeneralEncodeCodeBlockStyle::PREDICTABLE_TERMINATION,
        GeneralEncodeCodeBlockStyle::SEGMENTATION_SYMBOLS,
    ]
    .into_iter()
    .enumerate()
    .filter(|(bit, _)| chosen & (1 << bit) != 0)
    .fold(GeneralEncodeCodeBlockStyle::NONE, |styles, (_, style)| {
        styles.with(style)
    })
}

/// The kinds of code-block, each with the bits that its style may have.
const CODERS: [(GeneralEncodeBlockCoder, u8); 5] = [
    (GeneralEncodeBlockCoder::Classic, 0b11_1111),
    (HIGH_THROUGHPUT, 0b00_1000),
    (
        GeneralEncodeBlockCoder::HighThroughput(GeneralEncodeHtPasses::Refinement),
        0b00_1000,
    ),
    (
        GeneralEncodeBlockCoder::Mixed(GeneralEncodeHtPasses::Cleanup),
        0b11_1010,
    ),
    (MIXED, 0b11_1010),
];
const HIGH_THROUGHPUT: GeneralEncodeBlockCoder =
    GeneralEncodeBlockCoder::HighThroughput(GeneralEncodeHtPasses::Cleanup);
const MIXED: GeneralEncodeBlockCoder =
    GeneralEncodeBlockCoder::Mixed(GeneralEncodeHtPasses::Refinement);

/// Each kind of code-block with every style that it takes, as a number.
fn coders_and_styles() -> impl Iterator<Item = (GeneralEncodeBlockCoder, u8)> {
    CODERS.into_iter().flat_map(|(coder, allowed)| {
        (0..64)
            .filter(move |chosen| chosen & !allowed == 0)
            .map(move |chosen| (coder, chosen))
    })
}

/// Samples of 9 to 16 bits, little-endian: noise over a slope, of which the
/// noise takes `spread` values.
fn samples(width: usize, height: usize, spread: u32, seed: u32) -> Vec<u8> {
    let mut state = seed.wrapping_mul(0x9e37_79b9) | 1;
    (0..width * height)
        .flat_map(|index| {
            state ^= state << 13;
            state ^= state >> 17;
            state ^= state << 5;
            let slope = (index % width + 2 * (index / width)) as u32;
            ((slope + state % spread) as u16).to_le_bytes()
        })
        .collect()
}

fn planar() -> DecodeOptions {
    DecodeOptions::default()
        .with_mode(DecodeMode::Components)
        .with_target_layout(ComponentLayout::Planar)
}

fn planes_of(data: ImageData) -> Vec<Vec<u8>> {
    match data {
        ImageData::Planes(planes) => planes,
        ImageData::Interleaved(_) => panic!("planes were asked for"),
    }
}

/// Decode the first `layers` of a codestream.
fn prefix(codestream: &[u8], layers: u16) -> Vec<Vec<u8>> {
    let request = planar().with_max_quality_layers(Some(layers));
    planes_of(decode(codestream, &request).unwrap().data)
}

/// Require every prefix of `passes` to decode as one layer of its passes
/// does, and the whole to decode as an encode without layers.
fn assert_prefixes(
    image: &GeneralEncodeImage<'_>,
    options: &GeneralEncodeOptions,
    markers: &GeneralEncodeMarkers<'_>,
    passes: &[u8],
) {
    let layers = GeneralEncodeLayers::Passes(passes);
    let layered = encode_with_markers(image, options, &markers.with_quality_layers(layers))
        .unwrap_or_else(|error| panic!("{options:?} {markers:?}: {error}"));
    assert_eq!(passes.last(), Some(&ALL));
    let plain = encode(image, options).unwrap();
    let whole = prefix(&plain, 1);
    assert!(
        planes_of(decode(&layered, &planar()).unwrap().data) == whole,
        "all layers differ from no layers: {options:?} {markers:?}"
    );
    for (count, held) in (1..).zip(passes) {
        let only = [*held];
        let single =
            GeneralEncodeMarkers::default().with_quality_layers(GeneralEncodeLayers::Passes(&only));
        let single = encode_with_markers(image, options, &single).unwrap();
        if *held == ALL {
            assert!(
                single == plain,
                "one layer of all passes is not the same: {options:?}"
            );
        }
        assert!(
            prefix(&layered, count) == prefix(&single, 1),
            "{count} layers up to {held} passes differ: {options:?} {markers:?}"
        );
    }
}

/// Without a wavelet transform the squared error of an image is that of its
/// coefficients, so each layer must lower it to exactly what the measure of
/// its passes says, in every style and progression.
#[test]
fn a_layer_leaves_the_error_measured_for_its_passes() {
    const WIDTH: usize = 45;
    const HEIGHT: usize = 35;
    const BLOCK: usize = 16;
    // Far enough within 12 bits that no partial sample reaches the range.
    let samples: Vec<_> = samples(WIDTH, HEIGHT, 900, 7)
        .chunks(2)
        .map(|sample| u16::from_le_bytes([sample[0], sample[1]]) + 1500)
        .collect();
    let bytes: Vec<_> = samples
        .iter()
        .flat_map(|value| value.to_le_bytes())
        .collect();
    let coefficients: Vec<_> = samples
        .iter()
        .map(|value| i32::from(*value) - 2048)
        .collect();
    let component = [GeneralEncodeComponent::new(12, false, &bytes, 2 * WIDTH)];
    let image = GeneralEncodeImage::new(WIDTH as u32, HEIGHT as u32, &component);
    let passes: Vec<u8> = (0..=30).chain([ALL]).collect();
    let mut scratch = CodeBlockDistortionScratch::new();
    for chosen in 0..64 {
        let mut expected = vec![0_u128; passes.len()];
        for y in (0..HEIGHT).step_by(BLOCK) {
            for x in (0..WIDTH).step_by(BLOCK) {
                let [width, height] = [WIDTH - x, HEIGHT - y].map(|left| left.min(BLOCK) as u16);
                let spec = CodeBlockEncodeSpec {
                    dimensions: CodeBlockDimensions::new(width, height).unwrap(),
                    subband: Subband::LowLow,
                    available_bitplanes: 13,
                    code_block_style: chosen,
                };
                let mut errors = Vec::new();
                let block = &coefficients[y * WIDTH + x..];
                code_block_pass_squared_errors(block, WIDTH, spec, true, &mut errors, &mut scratch)
                    .unwrap();
                for (expected, held) in expected.iter_mut().zip(&passes) {
                    *expected += errors[usize::from(*held).min(errors.len() - 1)];
                }
            }
        }
        let options = GeneralEncodeOptions::default()
            .with_decomposition_levels(0)
            .with_code_block_exponents(4, 4)
            .with_progression(PROGRESSIONS[usize::from(chosen) % 5])
            .with_code_block_style(styles(chosen));
        let markers = GeneralEncodeMarkers::default()
            .with_quality_layers(GeneralEncodeLayers::Passes(&passes));
        let codestream = encode_with_markers(&image, &options, &markers).unwrap();
        for (count, expected) in (1..).zip(&expected) {
            let error: u128 = prefix(&codestream, count)[0]
                .chunks(2)
                .zip(&samples)
                .map(|(decoded, sample)| {
                    let decoded = u16::from_le_bytes([decoded[0], decoded[1]]);
                    u128::from(decoded.abs_diff(*sample)).pow(2)
                })
                .sum();
            assert_eq!(4 * error, *expected, "style {chosen}, {count} layers");
        }
        assert_eq!(expected.last(), Some(&0));
        assert!(expected.is_sorted_by(|one, next| one >= next));
    }
}

/// Every style with every progression, over components of unlike sampling and
/// kind, tiles, precincts, tile-parts and every marker that points to packets
/// or gathers their headers.
#[test]
fn every_prefix_decodes_in_every_style_and_progression() {
    const SIZE: (usize, usize) = (34, 25);
    const ORIGIN: (usize, usize) = (3, 6);
    let separations = [(1, 1), (2, 1), (1, 2)];
    let planes = separations.map(|(across, down): (usize, usize)| {
        let span = |start: usize, size: usize, step: usize| {
            (start + size).div_ceil(step) - start.div_ceil(step)
        };
        let width = span(ORIGIN.0, SIZE.0, across);
        let height = span(ORIGIN.1, SIZE.1, down);
        (
            width,
            samples(width, height, 300, (across + 2 * down) as u32),
        )
    });
    let step = GeneralEncodeStep::new(11, 300).unwrap();
    let components: Vec<_> = planes
        .iter()
        .zip(separations)
        .enumerate()
        .map(|(index, ((width, samples), (across, down)))| {
            let component = GeneralEncodeComponent::new(10, false, samples, 2 * width)
                .with_separation(across as u8, down as u8);
            if index == 1 {
                component.with_quantization(GeneralEncodeQuantization::ScalarDerived(step))
            } else {
                component
            }
        })
        .collect();
    let image = GeneralEncodeImage::new(SIZE.0 as u32, SIZE.1 as u32, &components)
        .with_origin(ORIGIN.0 as u32, ORIGIN.1 as u32);
    let mut precincts = [(15, 15); 33];
    precincts[..3].copy_from_slice(&[(2, 3), (3, 3), (4, 3)]);
    let headers = [
        GeneralEncodePacketHeaders::BitStream,
        GeneralEncodePacketHeaders::MainHeader,
        GeneralEncodePacketHeaders::TilePartHeaders,
    ];
    let divisions = [
        GeneralEncodeTileParts::Single,
        GeneralEncodeTileParts::ByResolution,
        GeneralEncodeTileParts::ByComponent,
    ];
    let passes = [
        &[0, 1, 2, 5, 5, 12, 17, ALL][..],
        &[3, 4, 11, ALL, ALL],
        &[ALL],
        &[0, 0, 7, 13, 14, 15, 16, 19, 22, ALL],
    ];
    for (coder, chosen) in coders_and_styles() {
        for (index, progression) in PROGRESSIONS.into_iter().enumerate() {
            let turn = usize::from(chosen) + 3 * index;
            let mut options = GeneralEncodeOptions::default()
                .with_decomposition_levels(2)
                .with_code_block_exponents(3, 4)
                .with_progression(progression)
                .with_block_coder(coder)
                .with_code_block_style(styles(chosen))
                .with_tile_parts(divisions[turn % 3]);
            if turn & 1 != 0 {
                options = options.with_precinct_exponents(precincts);
            }
            if turn & 2 != 0 {
                options = options.with_tile_origin(1, 2).with_tile_size(19, 17);
            }
            let markers = GeneralEncodeMarkers::default()
                .with_packet_headers(headers[turn / 3 % 3])
                .with_start_of_packet(turn & 4 != 0)
                .with_end_of_packet_header(turn & 8 != 0)
                .with_tile_part_lengths(turn & 1 != 0)
                .with_packet_lengths(turn & 2 != 0);
            assert_prefixes(&image, &options, &markers, passes[turn % passes.len()]);
        }
    }
}

/// Both component transforms, over deeper decompositions, and a prefix of the
/// layers together with fewer resolution levels.
#[test]
fn prefixes_decode_under_component_transforms_and_reductions() {
    const SIDE: usize = 90;
    let planes = [1, 2, 3].map(|seed| samples(SIDE, SIDE, 3000, seed));
    let step = GeneralEncodeStep::new(13, 0).unwrap();
    let quantizations = [
        GeneralEncodeQuantization::Reversible,
        GeneralEncodeQuantization::ScalarDerived(step),
    ];
    for (quantization, (coder, _)) in quantizations
        .into_iter()
        .flat_map(|quantization| CODERS.map(|coder| (quantization, coder)))
    {
        let components = planes.each_ref().map(|samples| {
            GeneralEncodeComponent::new(12, false, samples, 2 * SIDE)
                .with_quantization(quantization)
        });
        let image = GeneralEncodeImage::new(SIDE as u32, SIDE as u32, &components);
        let options = GeneralEncodeOptions::default()
            .with_decomposition_levels(4)
            .with_code_block_exponents(4, 4)
            .with_block_coder(coder)
            .with_component_transform(true);
        let passes = [1, 4, 7, 10, 13, 16, ALL];
        for progression in PROGRESSIONS {
            let options = options.with_progression(progression);
            assert_prefixes(&image, &options, &Default::default(), &passes);
        }
        let layered = |passes: &[u8]| {
            let markers = GeneralEncodeMarkers::default()
                .with_quality_layers(GeneralEncodeLayers::Passes(passes));
            encode_with_markers(&image, &options, &markers).unwrap()
        };
        let codestream = layered(&passes);
        for (count, held) in (1..).zip(&passes) {
            let only = layered(&[*held]);
            for discard_levels in 1..=4 {
                let reduced = |codestream: &[u8], count| {
                    let request = PartialDecodeOptions::default()
                        .with_max_quality_layers(Some(count))
                        .with_target_layout(ComponentLayout::Planar)
                        .with_resolution(ResolutionLevel::Reduced { discard_levels });
                    planes_of(decode_partial(codestream, &request).unwrap().data)
                };
                assert!(
                    reduced(&codestream, count) == reduced(&only, 1),
                    "{count} layers less {discard_levels} levels"
                );
            }
        }
    }
}

/// Progression order changes whose volumes end at a layer: the packets that
/// one leaves are placed by those after it.
#[test]
fn volumes_that_end_at_a_layer_decode_in_every_prefix() {
    const SIDE: usize = 52;
    let planes = [4, 5].map(|seed| samples(SIDE, SIDE, 700, seed));
    let components = planes
        .each_ref()
        .map(|samples| GeneralEncodeComponent::new(11, false, samples, 2 * SIDE));
    let image = GeneralEncodeImage::new(SIDE as u32, SIDE as u32, &components);
    let volume = GeneralEncodeVolume::new;
    let passes = [2, 6, 9, 13, ALL];
    for first in PROGRESSIONS {
        for last in PROGRESSIONS {
            let volumes = [
                volume(first).with_end_layer(2).with_resolutions(0, 2),
                volume(last).with_end_layer(3).with_components(1, 2),
                volume(first).with_end_layer(1),
                volume(last).with_end_layer(40_000).with_resolutions(0, 1),
                volume(first),
            ];
            for division in [
                GeneralEncodeTileParts::Single,
                GeneralEncodeTileParts::ByResolution,
                GeneralEncodeTileParts::ByComponent,
            ] {
                let options = GeneralEncodeOptions::default()
                    .with_decomposition_levels(2)
                    .with_code_block_exponents(3, 3)
                    .with_tile_size(30, 60)
                    .with_tile_parts(division);
                let markers = GeneralEncodeMarkers::default()
                    .with_progression_volumes(&volumes)
                    .with_packet_lengths(true);
                assert_prefixes(&image, &options, &markers, &passes);
            }
        }
    }
}

/// The most layers there are, nearly all of them empty.
#[test]
fn the_most_layers_decode() {
    let samples = samples(5, 3, 500, 9);
    let component = [GeneralEncodeComponent::new(9, false, &samples, 10)];
    let image = GeneralEncodeImage::new(5, 3, &component);
    let passes: Vec<u8> = (0..65_535_u32)
        .map(|layer| u8::try_from(layer / 257).unwrap_or(ALL))
        .collect();
    assert_eq!(passes.last(), Some(&254));
    for progression in PROGRESSIONS {
        let options = GeneralEncodeOptions::default()
            .with_decomposition_levels(1)
            .with_progression(progression);
        let markers = GeneralEncodeMarkers::default()
            .with_quality_layers(GeneralEncodeLayers::Passes(&passes));
        let codestream = encode_with_markers(&image, &options, &markers).unwrap();
        assert!(prefix(&codestream, u16::MAX)[0] == samples);
        for held in [0, 1, 8, 20] {
            let only = [held];
            let single = GeneralEncodeMarkers::default()
                .with_quality_layers(GeneralEncodeLayers::Passes(&only));
            let single = encode_with_markers(&image, &options, &single).unwrap();
            let last = 257 * (u16::from(held) + 1);
            assert!(prefix(&codestream, last) == prefix(&single, 1));
        }
    }
}

/// Layers of target sizes in every style, progression and place of headers:
/// each prefix decodes, with no more error than the one before it, and the
/// codestream comes close to the last target without exceeding it.
#[test]
fn layers_of_a_target_size_lower_the_error() {
    const SIDE: usize = 64;
    let planes = [1, 2, 3].map(|seed| samples(SIDE, SIDE, 1500, seed));
    let step = GeneralEncodeStep::new(13, 0).unwrap();
    let headers = [
        GeneralEncodePacketHeaders::BitStream,
        GeneralEncodePacketHeaders::MainHeader,
        GeneralEncodePacketHeaders::TilePartHeaders,
    ];
    let targets = [2500, 4000, 7000, 12_000];
    for (coder, chosen) in coders_and_styles() {
        for (index, progression) in PROGRESSIONS.into_iter().enumerate() {
            let turn = usize::from(chosen) + 3 * index;
            let components = planes.each_ref().map(|samples| {
                let component = GeneralEncodeComponent::new(12, false, samples, 2 * SIDE);
                if turn & 1 != 0 {
                    component.with_quantization(GeneralEncodeQuantization::ScalarDerived(step))
                } else {
                    component
                }
            });
            let image = GeneralEncodeImage::new(SIDE as u32, SIDE as u32, &components);
            let mut options = GeneralEncodeOptions::default()
                .with_decomposition_levels(3)
                .with_code_block_exponents(4, 3)
                .with_progression(progression)
                .with_component_transform(turn & 2 != 0)
                .with_block_coder(coder)
                .with_code_block_style(styles(chosen));
            if turn & 4 != 0 {
                options = options.with_tile_size(35, 70);
            }
            let markers = GeneralEncodeMarkers::default()
                .with_packet_headers(headers[turn % 3])
                .with_packet_lengths(turn & 8 != 0)
                .with_quality_layers(GeneralEncodeLayers::Bytes(&targets));
            let codestream = encode_with_markers(&image, &options, &markers).unwrap();
            // An HT set is all of a code-block or nothing.
            let least = if coder == GeneralEncodeBlockCoder::Classic {
                11_960
            } else {
                11_900
            };
            let length = codestream.len();
            assert!(
                (least..=12_000).contains(&length),
                "{coder:?} {turn}: {length}"
            );
            let errors = [1, 2, 3, 4].map(|layers| -> u64 {
                let decoded = prefix(&codestream, layers).concat();
                let samples = planes.concat();
                decoded
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .zip(samples.as_chunks::<2>().0)
                    .map(|(one, other)| {
                        u64::from(u16::from_le_bytes(*one).abs_diff(u16::from_le_bytes(*other)))
                    })
                    .map(|error| error * error)
                    .sum()
            });
            assert!(
                errors.is_sorted_by(|one, next| one > next),
                "{coder:?} {turn} {errors:?}"
            );
        }
    }
}

/// The entries of TLM are wider once a tile-part may be long, so a few more
/// passes in one layer can take many bytes from the next. The ends of classic
/// code-blocks are chosen before their layers and those of HT code-blocks are
/// not, so where a codestream has both, the early layers must leave room for
/// the classic ones: neighbouring targets hold about as much of either.
#[test]
fn neighbouring_target_sizes_hold_as_much_in_both_kinds_of_code_block() {
    const SIDE: usize = 1024;
    // Noise in one tile, and in few code-blocks of another component's.
    let mut state = 0x9e37_79b9_u32;
    let mut plane = |noisy: &dyn Fn(usize, usize) -> bool| -> Vec<u8> {
        (0..SIDE * SIDE)
            .map(|index| {
                state ^= state << 13;
                state ^= state >> 17;
                state ^= state << 5;
                match noisy(index % SIDE, index / SIDE) {
                    true => (state >> 24) as u8,
                    false => 128,
                }
            })
            .collect()
    };
    let tile = plane(&|x, y| x < 256 && y < 256);
    let one = plane(&|x, y| x < 16 && y < 16);
    let some = plane(&|x, y| x < 256 && y < 256 && (x / 16 + y / 16) % 8 == 0);
    let options = GeneralEncodeOptions::default()
        .with_decomposition_levels(1)
        .with_code_block_exponents(4, 4)
        .with_precinct_exponents([(5, 5); 33])
        .with_tile_size(256, 256)
        .with_tile_parts(GeneralEncodeTileParts::ByResolution)
        .with_progression(ProgressionOrder::Rlcp);
    let coding = GeneralEncodeCoding::default()
        .with_decomposition_levels(1)
        .with_code_block_exponents(4, 4)
        .with_precinct_exponents([(5, 5); 33]);
    let markers = GeneralEncodeMarkers::default();
    let markers = [
        markers.with_tile_part_lengths(true),
        markers.with_packet_lengths(true),
        markers.with_packet_headers(GeneralEncodePacketHeaders::MainHeader),
        markers.with_packet_headers(GeneralEncodePacketHeaders::TilePartHeaders),
    ];
    let cases = markers.iter().map(|markers| (markers, &some));
    for (number, (markers, few)) in cases.chain([(&markers[0], &one)]).enumerate() {
        for (coder, _) in &CODERS[1..] {
            let own = coding.with_block_coder(*coder);
            let components = [
                GeneralEncodeComponent::new(8, false, &tile, SIDE).with_coding(&own),
                GeneralEncodeComponent::new(8, false, few, SIDE).with_coding(&coding),
            ];
            let image = GeneralEncodeImage::new(SIDE as u32, SIDE as u32, &components);
            let mut before = [u64::MAX; 2];
            let apart = if number % 4 == 0 { 250 } else { 1000 };
            for target in (68_500..=69_500).step_by(apart) {
                let layers = [target, target];
                let markers = markers.with_quality_layers(GeneralEncodeLayers::Bytes(&layers));
                let codestream = encode_with_markers(&image, &options, &markers).unwrap();
                assert!((target - 150..=target).contains(&(codestream.len() as u64)));
                let decoded = prefix(&codestream, 2);
                let errors = [(&tile, 0), (few, 1)].map(|(plane, component)| -> u64 {
                    let samples = plane.iter().zip(&decoded[component]);
                    samples
                        .map(|(one, other)| u64::from(one.abs_diff(*other)).pow(2))
                        .sum()
                });
                for (error, before) in errors.into_iter().zip(before) {
                    assert!(
                        error / 11 <= before / 10,
                        "{number} {coder:?} {target}: {errors:?} after {before}"
                    );
                }
                before = errors;
            }
        }
    }
}

/// The passes chosen for a size leave less than half the error of as many bytes
/// of passes that every code-block has alike.
#[test]
fn a_target_size_is_better_spent_than_on_equal_passes() {
    const SIDE: usize = 128;
    let samples = samples(SIDE, SIDE, 200, 5);
    let component = [GeneralEncodeComponent::new(10, false, &samples, 2 * SIDE)];
    let image = GeneralEncodeImage::new(SIDE as u32, SIDE as u32, &component);
    let options = GeneralEncodeOptions::default().with_code_block_exponents(4, 4);
    let encoded = |layers: GeneralEncodeLayers<'_>| {
        let markers = GeneralEncodeMarkers::default().with_quality_layers(layers);
        let codestream = encode_with_markers(&image, &options, &markers).unwrap();
        let error: u64 = prefix(&codestream, 1)[0]
            .as_chunks::<2>()
            .0
            .iter()
            .zip(samples.as_chunks::<2>().0)
            .map(|(one, other)| u16::from_le_bytes(*one).abs_diff(u16::from_le_bytes(*other)))
            .map(|error| u64::from(error).pow(2))
            .sum();
        (codestream.len() as u64, error)
    };
    for passes in [4, 7, 9, 12, 15, 18] {
        let (size, alike) = encoded(GeneralEncodeLayers::Passes(&[passes][..]));
        let (own, chosen) = encoded(GeneralEncodeLayers::Bytes(&[size][..]));
        assert!(own <= size && size - own < 30, "{passes}: {own} {size}");
        assert!(2 * chosen < alike, "{passes}: {chosen} {alike}");
    }
}

/// A target counts the comments: with long ones the coded data is what the rest
/// of the target has room for, and no coarser than that.
#[test]
fn a_size_leaves_room_for_comments() {
    const SIDE: usize = 96;
    let samples = samples(SIDE, SIDE, 1500, 5);
    let components = [GeneralEncodeComponent::new(12, false, &samples, 2 * SIDE)];
    let image = GeneralEncodeImage::new(SIDE as u32, SIDE as u32, &components);
    let options = GeneralEncodeOptions::default().with_code_block_exponents(4, 4);
    let texts = [vec![b'x'; 40_000], vec![b'y'; 7], vec![b'z'; 9000]];
    let comments = texts
        .each_ref()
        .map(|text| GeneralEncodeComment::Latin(text));
    // The marker, Lcom and Rcom come before each text.
    let taken: u64 = texts.iter().map(|text| 6 + text.len() as u64).sum();
    let encoded = |comments: &[_], targets: &[u64]| {
        let markers = GeneralEncodeMarkers::default()
            .with_comments(comments)
            .with_quality_layers(GeneralEncodeLayers::Bytes(targets));
        encode_with_markers(&image, &options, &markers)
    };
    let whole = GeneralEncodeMarkers::default();
    let whole = encode_with_markers(&image, &options, &whole).unwrap();
    let own = [2000, 5000];
    let whole = whole.len() as u64;
    assert!(whole > own[1] + 1000, "{whole}");

    let plain = encoded(&[], &own).unwrap();
    let marked = encoded(&comments, &own.map(|target| taken + target)).unwrap();
    let limit = taken + own[1];
    let length = marked.len() as u64;
    assert!((limit - 60..=limit).contains(&length), "{length} {limit}");
    assert_eq!(length, taken + plain.len() as u64);
    for layers in [1, 2] {
        assert!(
            prefix(&marked, layers) == prefix(&plain, layers),
            "{layers}"
        );
    }
    // What the comments alone take is no room for a layer.
    assert!(matches!(
        encoded(&comments, &[taken, limit]),
        Err(GeneralEncodeError::LayerTargetTooSmall { layer: 0, .. })
    ));
}

/// A big-endian number.
fn be(bytes: &[u8]) -> usize {
    bytes
        .iter()
        .fold(0, |value, byte| value << 8 | usize::from(*byte))
}

/// What a reader without a packet parser finds of the packets of a codestream:
/// its main header, and by tile the header of the one tile-part, without SOT,
/// PLT and SOD, and the packets, as long as PLT says.
type Tiles<'a> = Vec<(&'a [u8], Vec<&'a [u8]>)>;

fn packets_by_length(codestream: &[u8]) -> (&[u8], Tiles<'_>) {
    let segment = |at: usize| (be(&codestream[at..at + 2]), be(&codestream[at + 2..at + 4]));
    let mut at = 2;
    while segment(at).0 != 0xff90 {
        at += 2 + segment(at).1;
    }
    let main = &codestream[..at];
    let mut tiles = Vec::new();
    while at < codestream.len() - 2 {
        let end = at + be(&codestream[at + 6..at + 10]);
        at += 12;
        let mut lengths = Vec::new();
        while segment(at).0 == 0xff58 {
            let end = at + 2 + segment(at).1;
            let mut length = 0;
            for byte in &codestream[at + 5..end] {
                length = length << 7 | usize::from(byte & 0x7f);
                if byte & 0x80 == 0 {
                    lengths.push(core::mem::take(&mut length));
                }
            }
            at = end;
        }
        assert_eq!(be(&codestream[at..at + 2]), 0xff93);
        let sod = &codestream[at..at + 2];
        at += 2;
        let packets = lengths.iter().map(|length| {
            at += length;
            &codestream[at - length..at]
        });
        tiles.push((sod, packets.collect()));
        assert_eq!(at, end, "the packets fill their tile-part");
    }
    assert_eq!(&codestream[at..], [0xff, 0xd9]);
    (main, tiles)
}

/// A codestream of the first `layers`, of `count`, of another: with as many in
/// COD, and the packets of the others gone from the tile-parts and from PLT.
fn first_layers(codestream: &[u8], layers: usize, count: usize) -> Vec<u8> {
    let (main, tiles) = packets_by_length(codestream);
    let mut first = main.to_vec();
    let cod = main.windows(2).position(|pair| pair == [0xff, 0x52]);
    let cod = cod.expect("a main header has COD") + 6;
    assert_eq!(be(&main[cod..cod + 2]), count);
    first[cod..cod + 2].copy_from_slice(&(layers as u16).to_be_bytes());
    for (number, (sod, packets)) in tiles.into_iter().enumerate() {
        assert_eq!(packets.len() % count, 0);
        let packets = &packets[..packets.len() / count * layers];
        let mut lengths = Vec::new();
        for packet in packets {
            let groups = (0..5).rev().map(|group| packet.len() >> (7 * group));
            let bytes = groups.skip_while(|rest| *rest == 0).collect::<Vec<_>>();
            assert!(!bytes.is_empty(), "a packet is no shorter than a byte");
            let (last, others) = bytes.split_last().unwrap();
            lengths.extend(others.iter().map(|rest| *rest as u8 | 0x80));
            lengths.push(*last as u8 & 0x7f);
        }
        let body = packets.concat();
        first.extend([0xff, 0x90, 0, 10]);
        first.extend((number as u16).to_be_bytes());
        first.extend((12 + 5 + lengths.len() as u32 + 2 + body.len() as u32).to_be_bytes());
        first.extend([0, 1, 0xff, 0x58]);
        first.extend((3 + lengths.len() as u16).to_be_bytes());
        first.push(0);
        first.extend(lengths);
        first.extend(sod);
        first.extend(body);
    }
    first.extend([0xff, 0xd9]);
    first
}

/// The packet lengths of PLT, with nothing of the encoder's own packets, cut
/// each prefix of layers of a target size to a codestream of its own. It has
/// the size that was asked for and decodes to what those layers do.
#[test]
fn packet_lengths_cut_a_prefix_of_its_target_size() {
    const SIDE: usize = 90;
    let planes = [1, 2, 3].map(|seed| samples(SIDE, SIDE, 1500, seed));
    let targets = [2500, 4000, 6000, 9000, 16_000];
    for (coder, chosen) in coders_and_styles() {
        let components = planes
            .each_ref()
            .map(|samples| GeneralEncodeComponent::new(12, false, samples, 2 * SIDE));
        let image = GeneralEncodeImage::new(SIDE as u32, SIDE as u32, &components);
        let mut options = GeneralEncodeOptions::default()
            .with_decomposition_levels(3)
            .with_code_block_exponents(4, 3)
            .with_precinct_exponents([(5, 5); 33])
            .with_component_transform(chosen & 1 != 0)
            .with_block_coder(coder)
            .with_code_block_style(styles(chosen));
        if chosen & 2 != 0 {
            options = options.with_tile_size(47, 90);
        }
        let markers = GeneralEncodeMarkers::default()
            .with_packet_lengths(true)
            .with_start_of_packet(chosen & 4 != 0)
            .with_quality_layers(GeneralEncodeLayers::Bytes(&targets));
        let codestream = encode_with_markers(&image, &options, &markers).unwrap();
        for (layers, target) in (1..).zip(targets) {
            let first = first_layers(&codestream, layers, targets.len());
            assert!(first.len() as u64 <= target, "{coder:?} {chosen} {layers}");
            let slack = target - first.len() as u64;
            assert!(slack < 60, "{coder:?} {chosen} {layers}: {slack}");
            assert!(
                planes_of(decode(&first, &planar()).unwrap().data)
                    == prefix(&codestream, layers as u16),
                "{coder:?} {chosen} {layers}"
            );
            if layers == targets.len() {
                assert!(first == codestream, "{coder:?} {chosen}");
            }
        }
    }
}

/// What an image is made of.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Content {
    /// Noise that covers the range.
    Noise,
    /// Noise over a slope.
    Slope,
    /// Bilinear noise in each octave, stronger the coarser, as photographs
    /// have it.
    Octaves,
    /// Two waves, with no noise at all.
    Waves,
}

/// Samples of `bits`, as numbers.
fn content(content: Content, side: usize, bits: u8, seed: u32) -> Vec<u32> {
    let most = f64::from((1_u32 << bits) - 1);
    let mut state = seed.wrapping_mul(0x9e37_79b9) | 1;
    let mut noise = || {
        state ^= state << 13;
        state ^= state >> 17;
        state ^= state << 5;
        f64::from(state) / f64::from(u32::MAX)
    };
    let mut values: Vec<_> = (0..side * side)
        .map(|index| {
            let [x, y] = [index % side, index / side].map(|at| at as f64 / side as f64);
            match content {
                Content::Noise => noise(),
                Content::Slope => 0.1 + 0.3 * (x + y) + 0.2 * noise(),
                Content::Octaves => 0.0,
                Content::Waves => 0.5 + 0.4 * (7.0 * x + f64::from(seed)).sin() * (5.0 * y).cos(),
            }
        })
        .collect();
    if content == Content::Octaves {
        let (mut cells, mut part) = (2, 0.45);
        while cells <= side {
            let knots: Vec<_> = (0..(cells + 1) * (cells + 1)).map(|_| noise()).collect();
            for (index, value) in values.iter_mut().enumerate() {
                let [x, y] = [index % side, index / side].map(|at| at * cells);
                let [right, down] = [x, y].map(|at| (at % side) as f64 / side as f64);
                let row = |row: usize| {
                    let knot = row * (cells + 1) + x / side;
                    knots[knot] * (1.0 - right) + knots[knot + 1] * right
                };
                *value += part * (row(y / side) * (1.0 - down) + row(y / side + 1) * down);
            }
            (cells, part) = (2 * cells, 0.55 * part);
        }
    }
    values
        .into_iter()
        .map(|value| (value * most).round() as u32)
        .collect()
}

/// Little-endian samples in as few bytes as hold them.
fn packed(samples: &[u32], bits: u8) -> Vec<u8> {
    let bytes = usize::from(bits.div_ceil(8));
    let samples = samples.iter().map(|sample| sample.to_le_bytes());
    samples
        .flat_map(|sample| sample.into_iter().take(bytes))
        .collect()
}

/// The peak signal-to-noise ratio of decoded planes, in decibels, with each
/// error as a fraction of the largest value of its plane.
fn psnr(decoded: &[Vec<u8>], planes: &[(u8, Vec<u32>)]) -> f64 {
    let (mut sum, mut count) = (0.0, 0);
    for (decoded, (bits, plane)) in decoded.iter().zip(planes) {
        let decoded = decoded.chunks_exact(usize::from(bits.div_ceil(8)));
        assert_eq!(decoded.len(), plane.len());
        for (one, other) in decoded.zip(plane) {
            let one = one
                .iter()
                .rev()
                .fold(0, |value, byte| value << 8 | i64::from(*byte));
            let error = (one - i64::from(*other)) as f64 / f64::from((1_u32 << bits) - 1);
            sum += error * error;
        }
        count += plane.len();
    }
    -10.0 * (sum / count as f64).log10()
}

/// Encode with these targets, or with those that every pass reaches, in
/// thousandths of a decibel, and give what each layer decodes to.
fn reached(
    image: &GeneralEncodeImage<'_>,
    options: &GeneralEncodeOptions,
    markers: &GeneralEncodeMarkers<'_>,
    planes: &[(u8, Vec<u32>)],
    targets: &mut Vec<u32>,
) -> Vec<f64> {
    let codestream = loop {
        let layers = GeneralEncodeLayers::PsnrMillidecibels(targets);
        match encode_with_markers(image, options, &markers.with_quality_layers(layers)) {
            Ok(codestream) => break codestream,
            Err(GeneralEncodeError::LayerTargetTooHigh {
                layer,
                reached,
                target,
            }) => {
                let layer = usize::from(layer);
                assert!(reached < target && targets[layer] == target);
                assert!(layer == 0 || targets[layer - 1] <= reached);
                targets.truncate(layer);
                targets.push(reached);
            }
            Err(error) => panic!("{options:?} {markers:?}: {error}"),
        }
    };
    (1..=targets.len() as u16)
        .map(|layers| psnr(&prefix(&codestream, layers), planes))
        .collect()
}

/// Our decoder gives each layer the PSNR that was asked for, as nearly as the
/// guide says: closely where errors are independent, and with a shortfall
/// where a smooth image makes them alike.
#[test]
fn each_layer_decodes_to_its_target_quality() {
    const SIDE: usize = 128;
    let kinds = [
        (Content::Noise, 0.35),
        (Content::Slope, 1.6),
        (Content::Octaves, 2.4),
        (Content::Waves, 4.5),
    ];
    let coders = [GeneralEncodeBlockCoder::Classic, HIGH_THROUGHPUT, MIXED];
    for (coder, (kind, least)) in coders
        .into_iter()
        .flat_map(|coder| kinds.map(|kind| (coder, kind)))
    {
        let mut worst = (0.0, String::new());
        for bits in [8, 12] {
            for (levels, step, transformed) in [
                (0, None, false),
                (1, None, false),
                (5, None, true),
                (3, Some(3), false),
                (5, Some(1), true),
            ] {
                let planes = [1, 2, 3].map(|seed| (bits, content(kind, SIDE, bits, seed)));
                let bytes = planes.each_ref().map(|(bits, plane)| packed(plane, *bits));
                let components = bytes.each_ref().map(|plane| {
                    let component =
                        GeneralEncodeComponent::new(bits, false, plane, plane.len() / SIDE);
                    match step {
                        None => component,
                        Some(finer) => {
                            let step = GeneralEncodeStep::new(bits + finer, 0).unwrap();
                            component
                                .with_quantization(GeneralEncodeQuantization::ScalarDerived(step))
                        }
                    }
                });
                let image = GeneralEncodeImage::new(SIDE as u32, SIDE as u32, &components);
                let options = GeneralEncodeOptions::default()
                    .with_decomposition_levels(levels)
                    .with_code_block_exponents(4, 4)
                    .with_block_coder(coder)
                    .with_component_transform(transformed);
                let mut targets: Vec<_> = (8..=20).map(|step| 2500 * step).collect();
                let found = reached(
                    &image,
                    &options,
                    &GeneralEncodeMarkers::default(),
                    &planes,
                    &mut targets,
                );
                for (target, found) in targets.iter().zip(found) {
                    let target = f64::from(*target) / 1000.0;
                    let name = format!(
                        "{coder:?} {kind:?} {bits} {levels} {step:?} {transformed} {target}: {found}"
                    );
                    if levels == 0 {
                        // The error of the samples is that of the coefficients.
                        assert!(found >= target - 1e-9, "{name}");
                    }
                    // Nor does it spend much more than the target needs.
                    assert!(found < target + 3.6, "{name}");
                    if target - found > worst.0 {
                        worst = (target - found, name);
                    }
                }
            }
        }
        assert!(worst.0 < least, "{worst:?}");
    }
}

/// Targets hold where a trellis quantises: the errors are those of what it
/// decodes to, with and without the last pass of a code-block. Smaller half
/// steps give finer samples than the targets need.
#[test]
fn target_qualities_and_sizes_hold_under_a_trellis() {
    const SIDE: usize = 128;
    let own = [GeneralEncodePart2Component::default().with_trellis(true)];
    let trellis = GeneralEncodeMarkers::default()
        .with_part2(GeneralEncodePart2::default().with_components(&own));
    let step = GeneralEncodeStep::new(12, 0).unwrap();
    for coder in [GeneralEncodeBlockCoder::Classic, HIGH_THROUGHPUT, MIXED] {
        for (levels, short) in [(0, 0.0), (4, 0.35)] {
            let planes = [(12, content(Content::Noise, SIDE, 12, 9))];
            let bytes = packed(&planes[0].1, 12);
            let components = [GeneralEncodeComponent::new(12, false, &bytes, 2 * SIDE)
                .with_quantization(GeneralEncodeQuantization::ScalarDerived(step))];
            let image = GeneralEncodeImage::new(SIDE as u32, SIDE as u32, &components);
            let options = GeneralEncodeOptions::default()
                .with_decomposition_levels(levels)
                .with_code_block_exponents(4, 4)
                .with_block_coder(coder);
            let mut targets: Vec<_> = (8..=28).map(|step| 2500 * step).collect();
            let found = reached(&image, &options, &trellis, &planes, &mut targets);
            for (target, found) in targets.iter().zip(found) {
                let target = f64::from(*target) / 1000.0;
                let name = format!("{coder:?} {levels} {target}: {found}");
                assert!(found >= target - short - 1e-3, "{name}");
                assert!(found < target + 3.6, "{name}");
            }

            let sizes = [1000, 5000, 5001, 20_000];
            let layers = GeneralEncodeLayers::Bytes(&sizes);
            let markers = trellis.with_quality_layers(layers);
            let codestream = encode_with_markers(&image, &options, &markers).unwrap();
            assert!(codestream.len() as u64 <= sizes[3]);
            let mut before = 0.0;
            for layers in 1..=4 {
                let found = psnr(&prefix(&codestream, layers), &planes);
                assert!(found >= before, "{coder:?} {levels} {layers}: {found}");
                before = found;
            }
            assert!(before > 20.0, "{before}");
        }
    }
}

/// Targets hold where component stages make the image: its errors are those of
/// the codestream's components as the arrays weigh them, among components of
/// unlike depth and arrays that are neither orthogonal nor even.
#[test]
fn target_qualities_and_sizes_hold_under_component_stages() {
    const SIDE: usize = 128;
    let half = std::f64::consts::FRAC_1_SQRT_2;
    let turned = [half, half, 0.0, half, -half, 0.0, 0.0, 0.0, 1.0];
    let uneven = [1.0, 0.9, 0.0, 0.2, 3.0, 0.5, 0.0, 1.0, 0.25];
    let mut worst = (0.0, String::new());
    for array in [&turned, &uneven] {
        let collections = [
            GeneralEncodeComponentCollection::new(&[0, 1, 2], &[0, 1, 2])
                .with_array(GeneralEncodeArray::Float64(array)),
        ];
        let stages = [GeneralEncodeComponentStage::new(&collections)];
        let staged = GeneralEncodeMarkers::default()
            .with_part2(GeneralEncodePart2::default().with_component_stages(&stages));
        for (kind, coder) in [
            (Content::Noise, GeneralEncodeBlockCoder::Classic),
            (Content::Noise, HIGH_THROUGHPUT),
            (Content::Octaves, MIXED),
        ] {
            for levels in [0, 4] {
                let planes = [(8, 1), (10, 2), (8, 3)]
                    .map(|(bits, seed)| (bits, content(kind, SIDE, bits, seed)));
                let bytes = planes.each_ref().map(|(bits, plane)| packed(plane, *bits));
                let step = GeneralEncodeStep::new(14, 0).unwrap();
                let components: Vec<_> = bytes
                    .iter()
                    .zip(&planes)
                    .map(|(bytes, (bits, _))| {
                        GeneralEncodeComponent::new(*bits, false, bytes, bytes.len() / SIDE)
                            .with_quantization(GeneralEncodeQuantization::ScalarDerived(step))
                    })
                    .collect();
                let image = GeneralEncodeImage::new(SIDE as u32, SIDE as u32, &components);
                let options = GeneralEncodeOptions::default()
                    .with_decomposition_levels(levels)
                    .with_code_block_exponents(4, 4)
                    .with_block_coder(coder);
                let mut targets: Vec<_> = (8..=18).map(|step| 2500 * step).collect();
                let found = reached(&image, &options, &staged, &planes, &mut targets);
                for (target, found) in targets.iter().zip(found) {
                    let target = f64::from(*target) / 1000.0;
                    let name =
                        format!("{kind:?} {coder:?} {levels} {} {target}: {found}", array[1]);
                    // Errors that go together in a smooth image take from one
                    // another in some rows of an uneven array, which is not
                    // counted.
                    let over = if std::ptr::eq(array, &turned) {
                        3.6
                    } else {
                        7.5
                    };
                    assert!(found < target + over, "{name}");
                    if target - found > worst.0 {
                        worst = (target - found, name);
                    }
                }

                // More bytes never make a worse image, and none are wasted on
                // components that count for little.
                let sizes = [2000, 9000, 30_000];
                let layers = GeneralEncodeLayers::Bytes(&sizes);
                let markers = staged.with_quality_layers(layers);
                let codestream = encode_with_markers(&image, &options, &markers).unwrap();
                assert!(codestream.len() as u64 <= sizes[2]);
                let mut before = 0.0;
                for layers in 1..=3 {
                    let found = psnr(&prefix(&codestream, layers), &planes);
                    assert!(
                        found >= before,
                        "{kind:?} {coder:?} {levels} {layers}: {found}"
                    );
                    before = found;
                }
            }
        }
    }
    assert!(worst.0 < 0.1, "{worst:?}");
}

/// The same in every style and progression, in tiles, with components of
/// unlike sampling, precision and sign, and with each place of headers. Any
/// number of threads chooses the same.
#[test]
fn target_qualities_hold_in_every_style_and_progression() {
    const SIDE: usize = 96;
    let headers = [
        GeneralEncodePacketHeaders::BitStream,
        GeneralEncodePacketHeaders::MainHeader,
        GeneralEncodePacketHeaders::TilePartHeaders,
    ];
    for (coder, chosen) in coders_and_styles() {
        let turn = usize::from(chosen);
        let other = [8, 12, 16][turn % 3];
        let sides = [(8, SIDE, 1), (other, SIDE / 2, 2), (other, SIDE, 1)];
        let planes = [1, 2, 3].map(|seed| {
            let (bits, side, _) = sides[seed as usize - 1];
            (bits, content(Content::Noise, side, bits, seed))
        });
        let bytes = planes.each_ref().map(|(bits, plane)| packed(plane, *bits));
        let components: Vec<_> = bytes
            .iter()
            .zip(sides)
            .enumerate()
            .map(|(index, (plane, (bits, side, separation)))| {
                let component = GeneralEncodeComponent::new(bits, false, plane, plane.len() / side)
                    .with_separation(separation, separation);
                if (turn >> index) & 1 != 0 {
                    let step = GeneralEncodeStep::new(bits + 2, 700).unwrap();
                    component.with_quantization(GeneralEncodeQuantization::ScalarDerived(step))
                } else {
                    component
                }
            })
            .collect();
        let image = GeneralEncodeImage::new(SIDE as u32, SIDE as u32, &components);
        let mut options = GeneralEncodeOptions::default()
            .with_decomposition_levels(3)
            .with_code_block_exponents(3, 4)
            .with_progression(PROGRESSIONS[turn % 5])
            .with_block_coder(coder)
            .with_code_block_style(styles(chosen));
        if turn % 4 < 2 {
            options = options.with_tile_size(37, 61);
        }
        let markers = GeneralEncodeMarkers::default()
            .with_packet_headers(headers[turn % 3])
            .with_packet_lengths(turn & 8 != 0);
        let mut targets = vec![15_000, 25_000, 25_000, 40_000];
        let asked = targets.clone();
        let found = reached(&image, &options, &markers, &planes, &mut targets);
        assert_eq!(targets, asked);
        for (target, found) in targets.iter().zip(&found) {
            let over = found - f64::from(*target) / 1000.0;
            assert!(
                (-0.3..0.4).contains(&over),
                "{coder:?} {turn}: {found} {target}"
            );
        }
        assert!(found[1] == found[2], "a layer of no more quality is empty");
        let markers = markers.with_quality_layers(GeneralEncodeLayers::PsnrMillidecibels(&targets));
        let serial = encode_with_markers(&image, &options, &markers).unwrap();
        for threads in [2, 7] {
            let control = GeneralEncodeControl::default().with_max_threads(threads);
            let shared = encode_with_control(&image, &options, &markers, &control);
            assert!(shared.as_ref() == Ok(&serial), "{coder:?} {turn} {threads}");
        }
    }
}

/// A coarse step can lose more than the peak: -1, as the encoder sees a sample
/// 0 of one bit, decodes to 0, and so to the sample 1. Nothing is refused where
/// nothing is asked.
#[test]
fn a_target_of_zero_asks_for_nothing() {
    let step = GeneralEncodeStep::new(0, 0).unwrap();
    let component = [GeneralEncodeComponent::new(1, false, &[0; 160], 10)
        .with_quantization(GeneralEncodeQuantization::ScalarDerived(step))];
    let image = GeneralEncodeImage::new(10, 16, &component);
    let options = GeneralEncodeOptions::default().with_decomposition_levels(0);
    let encoded = |targets: &[u32]| {
        let layers = GeneralEncodeLayers::PsnrMillidecibels(targets);
        let markers = GeneralEncodeMarkers::default().with_quality_layers(layers);
        encode_with_markers(&image, &options, &markers)
    };
    let codestream = encoded(&[0, 0]).unwrap();
    assert_eq!(prefix(&codestream, 2), [[1; 160]]);
    let refused = Err(GeneralEncodeError::LayerTargetTooHigh {
        layer: 1,
        reached: 0,
        target: 1,
    });
    assert_eq!(encoded(&[0, 1]), refused);
}

/// `u32::MAX` is every pass, whatever the quantisation, and a reversible
/// component reaches any other target.
#[test]
fn the_highest_targets_keep_every_pass() {
    const SIDE: usize = 64;
    let samples = samples(SIDE, SIDE, 1500, 3);
    let steps = [None, Some(GeneralEncodeStep::new(4, 0).unwrap())];
    for (step, (coder, _)) in steps
        .into_iter()
        .flat_map(|step| CODERS.map(|coder| (step, coder)))
    {
        let component = GeneralEncodeComponent::new(12, false, &samples, 2 * SIDE);
        let component = [match step {
            Some(step) => {
                component.with_quantization(GeneralEncodeQuantization::ScalarDerived(step))
            }
            None => component,
        }];
        let image = GeneralEncodeImage::new(SIDE as u32, SIDE as u32, &component);
        let options = GeneralEncodeOptions::default()
            .with_decomposition_levels(2)
            .with_block_coder(coder);
        let encoded = |targets: &[u32]| {
            let layers = GeneralEncodeLayers::PsnrMillidecibels(targets);
            let markers = GeneralEncodeMarkers::default().with_quality_layers(layers);
            encode_with_markers(&image, &options, &markers)
        };
        let whole = encode(&image, &options).unwrap();
        let every = encoded(&[u32::MAX]).unwrap();
        if coder == GeneralEncodeBlockCoder::Classic {
            assert!(every == whole);
        } else {
            // An HT code-block may hold as much in another set.
            assert!(every.len() <= whole.len());
            assert!(prefix(&every, 1) == prefix(&whole, 1));
        }
        assert!(prefix(&encoded(&[9000, u32::MAX]).unwrap(), 2) == prefix(&whole, 1));
        let high = encoded(&[0, 9000, u32::MAX - 1]);
        if step.is_none() {
            assert!(prefix(&high.unwrap(), 3)[0] == samples);
        } else {
            assert!(
                matches!(
                    high,
                    Err(GeneralEncodeError::LayerTargetTooHigh {
                        layer: 2,
                        reached: 9000..,
                        target: 0xffff_fffe,
                    })
                ),
                "{high:?}"
            );
        }
    }
}
