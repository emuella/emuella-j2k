//! Quality layers of the general encoder through the public decoder: every
//! prefix of the layers decodes to what its coding passes hold.
//!
//! What a prefix must decode to comes from two places apart from the layered
//! codestream: the squared error that the Tier-1 crate measures on the
//! coefficients, and a codestream whose only layer has the same passes.

use emuella_j2k_codestream::ProgressionOrder;
use emuella_j2k_codestream::general_encode::{
    GeneralEncodeCodeBlockStyle, GeneralEncodeComponent, GeneralEncodeImage, GeneralEncodeLayers,
    GeneralEncodeMarkers, GeneralEncodeOptions, GeneralEncodePacketHeaders,
    GeneralEncodeQuantization, GeneralEncodeTileParts, GeneralEncodeVolume, encode,
    encode_with_markers,
};
use emuella_j2k_codestream::tier1::{
    CodeBlockDimensions, CodeBlockDistortionScratch, CodeBlockEncodeSpec, Subband,
    code_block_pass_squared_errors,
};
use emuella_j2k_codestream::transform::IrreversibleQuantizationStep;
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
    let step = IrreversibleQuantizationStep::new(11, 300).unwrap();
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
    for chosen in 0..64_u8 {
        for (index, progression) in PROGRESSIONS.into_iter().enumerate() {
            let turn = usize::from(chosen) + 3 * index;
            let mut options = GeneralEncodeOptions::default()
                .with_decomposition_levels(2)
                .with_code_block_exponents(3, 4)
                .with_progression(progression)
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
    let step = IrreversibleQuantizationStep::new(13, 0).unwrap();
    for quantization in [
        GeneralEncodeQuantization::Reversible,
        GeneralEncodeQuantization::ScalarDerived(step),
    ] {
        let components = planes.each_ref().map(|samples| {
            GeneralEncodeComponent::new(12, false, samples, 2 * SIDE)
                .with_quantization(quantization)
        });
        let image = GeneralEncodeImage::new(SIDE as u32, SIDE as u32, &components);
        let options = GeneralEncodeOptions::default()
            .with_decomposition_levels(4)
            .with_code_block_exponents(4, 4)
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
    let step = IrreversibleQuantizationStep::new(13, 0).unwrap();
    let headers = [
        GeneralEncodePacketHeaders::BitStream,
        GeneralEncodePacketHeaders::MainHeader,
        GeneralEncodePacketHeaders::TilePartHeaders,
    ];
    let targets = [2500, 4000, 7000, 12_000];
    for chosen in 0..64_u8 {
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
                .with_code_block_style(styles(chosen));
            if turn & 4 != 0 {
                options = options.with_tile_size(35, 70);
            }
            let markers = GeneralEncodeMarkers::default()
                .with_packet_headers(headers[turn % 3])
                .with_packet_lengths(turn & 8 != 0)
                .with_quality_layers(GeneralEncodeLayers::Bytes(&targets));
            let codestream = encode_with_markers(&image, &options, &markers).unwrap();
            assert!((11_960..=12_000).contains(&codestream.len()), "{turn}");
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
                "{turn} {errors:?}"
            );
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
