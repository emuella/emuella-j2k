//! Regions of interest of the general encoder through the public decoder.
//!
//! The decoder tells the region by the size of its coefficients alone, so what
//! it returns from the first layers shows that the encoder found every
//! coefficient that the region's samples are made of, and coded them first.

use emuella_j2k_codestream::ProgressionOrder;
use emuella_j2k_codestream::general_encode::{
    GeneralEncodeBlockCoder, GeneralEncodeCodeBlockStyle, GeneralEncodeCoding,
    GeneralEncodeComponent, GeneralEncodeControl, GeneralEncodeHtPasses, GeneralEncodeImage,
    GeneralEncodeLayers, GeneralEncodeMarkers, GeneralEncodeOptions, GeneralEncodeQuantization,
    GeneralEncodeRegion, GeneralEncodeStep, GeneralEncodeTileParts, encode, encode_with_control,
    encode_with_markers,
};
use emuella_j2k_core::{ComponentLayout, DecodeMode, DecodeOptions, ImageData, decode};

const PROGRESSIONS: [ProgressionOrder; 5] = [
    ProgressionOrder::Lrcp,
    ProgressionOrder::Rlcp,
    ProgressionOrder::Rpcl,
    ProgressionOrder::Pcrl,
    ProgressionOrder::Cprl,
];
const REFINED: GeneralEncodeHtPasses = GeneralEncodeHtPasses::Refinement;
const CODERS: [GeneralEncodeBlockCoder; 5] = [
    GeneralEncodeBlockCoder::Classic,
    GeneralEncodeBlockCoder::HighThroughput(GeneralEncodeHtPasses::Cleanup),
    GeneralEncodeBlockCoder::HighThroughput(REFINED),
    GeneralEncodeBlockCoder::Mixed(GeneralEncodeHtPasses::Cleanup),
    GeneralEncodeBlockCoder::Mixed(REFINED),
];

struct Noise(u32);

impl Noise {
    fn next(&mut self) -> u32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 17;
        self.0 ^= self.0 << 5;
        self.0
    }

    fn below(&mut self, end: u32) -> u32 {
        self.next() % end
    }
}

/// Samples and columns of a component of the image's columns and rows from
/// `origin` on that are multiples of `separation`.
struct Plane {
    bits: u8,
    separation: u8,
    columns: usize,
    samples: Vec<u8>,
    /// One byte a sample, not zero in the region, or none.
    mask: Option<Vec<u8>>,
}

impl Plane {
    fn new(
        noise: &mut Noise,
        (origin, size): (u32, u32),
        bits: u8,
        separation: u8,
        spread: u32,
    ) -> Self {
        let step = u32::from(separation);
        let columns = ((origin + size).div_ceil(step) - origin.div_ceil(step)) as usize;
        let samples = (0..columns * columns).flat_map(|index| {
            let slope = (index % columns + 2 * (index / columns)) as u32;
            let value = (slope + noise.below(spread)) & ((1 << bits) - 1);
            value
                .to_le_bytes()
                .into_iter()
                .take(bits.div_ceil(8).into())
        });
        Self {
            bits,
            separation,
            columns,
            samples: samples.collect(),
            mask: None,
        }
    }

    fn component(&self) -> GeneralEncodeComponent<'_> {
        let bytes = usize::from(self.bits.div_ceil(8));
        let component =
            GeneralEncodeComponent::new(self.bits, false, &self.samples, self.columns * bytes)
                .with_separation(self.separation, self.separation);
        match &self.mask {
            Some(samples) => component.with_region(GeneralEncodeRegion::Mask {
                samples,
                stride_bytes: self.columns,
            }),
            None => component,
        }
    }

    /// The bytes of the region's samples in `decoded`.
    fn of_region(&self, decoded: &[u8]) -> Vec<u8> {
        let mask = self.mask.as_ref().unwrap();
        let samples = decoded.chunks(self.bits.div_ceil(8).into());
        let inside = samples.zip(mask).filter(|(_, mask)| **mask != 0);
        inside.flat_map(|(sample, _)| sample).copied().collect()
    }

    /// Whether every sample is the one that no coefficient leaves.
    fn is_blank(&self, decoded: &[u8]) -> bool {
        let middle = (1_u32 << (self.bits - 1)).to_le_bytes();
        decoded
            .chunks(self.bits.div_ceil(8).into())
            .all(|sample| middle.starts_with(sample))
    }
}

fn planes(codestream: &[u8], layers: Option<u16>) -> Vec<Vec<u8>> {
    let options = DecodeOptions::default()
        .with_mode(DecodeMode::Components)
        .with_target_layout(ComponentLayout::Planar)
        .with_max_quality_layers(layers);
    match decode(codestream, &options).unwrap().data {
        ImageData::Planes(planes) => planes,
        ImageData::Interleaved(_) => panic!("planes were asked for"),
    }
}

fn without_regions<'a>(
    components: &[GeneralEncodeComponent<'a>],
) -> Vec<GeneralEncodeComponent<'a>> {
    let mut plain = components.to_vec();
    for component in &mut plain {
        component.region = None;
    }
    plain
}

/// Layers of eight sizes above `least`: as soon as one holds anything of the
/// last component, which has no region, it holds the whole region of the
/// others. The last has room for every coding pass, and all of them together
/// are the whole image, as an encode without regions is.
///
/// Returns how many of the prefixes have the whole region and not the whole
/// image.
fn assert_region_first(
    image: &GeneralEncodeImage<'_>,
    options: &GeneralEncodeOptions,
    planes_in: &[Plane],
    least: u64,
    name: &str,
) -> usize {
    let whole = planes(&encode(image, options).unwrap(), None);
    let components = without_regions(image.components);
    let mut plain = *image;
    plain.components = &components;
    let plain = encode(&plain, options).unwrap();
    assert!(whole == planes(&plain, None), "{name}: another image");

    let length = 2 * plain.len() as u64;
    let mut targets: Vec<_> = (1..=8).map(|part| least + length * part / 16).collect();
    // HT code-blocks take more bytes for every layer that refines them.
    targets[7] += 16 * length;
    let markers =
        GeneralEncodeMarkers::default().with_quality_layers(GeneralEncodeLayers::Bytes(&targets));
    let layered = encode_with_markers(image, options, &markers).unwrap();
    let (last, others) = planes_in.split_last().unwrap();
    let mut early = 0;
    for layers in 1..=8 {
        let decoded = planes(&layered, Some(layers));
        let is_whole = others.iter().enumerate().all(|(index, plane)| {
            plane.of_region(&decoded[index]) == plane.of_region(&whole[index])
        });
        assert!(
            is_whole || last.is_blank(&decoded[others.len()]),
            "{name}: {layers} layers have some of the background before all of the region"
        );
        early += usize::from(is_whole && decoded != whole);
        assert!(
            layers < 8 || decoded == whole,
            "{name}: not the whole image"
        );
    }
    early
}

/// Every kind of code-block, style of one and progression, with either
/// transform, tiles, origins, sub-sampling and the component transform.
#[test]
fn a_region_is_whole_before_anything_else_is_coded() {
    let styles = [
        GeneralEncodeCodeBlockStyle::NONE,
        GeneralEncodeCodeBlockStyle::BYPASS,
        GeneralEncodeCodeBlockStyle::RESET_CONTEXTS,
        GeneralEncodeCodeBlockStyle::TERMINATE_EACH_PASS,
        GeneralEncodeCodeBlockStyle::VERTICALLY_CAUSAL,
        GeneralEncodeCodeBlockStyle::PREDICTABLE_TERMINATION,
        GeneralEncodeCodeBlockStyle::SEGMENTATION_SYMBOLS,
    ];
    let step = GeneralEncodeStep::new(9, 700).unwrap();
    let mut noise = Noise(0x9e37_79b9);
    let (mut turn, mut early) = (0, 0);
    for coder in CODERS {
        for style in styles {
            let allowed = match coder {
                GeneralEncodeBlockCoder::Classic => true,
                GeneralEncodeBlockCoder::HighThroughput(_) => {
                    style == GeneralEncodeCodeBlockStyle::NONE
                        || style == GeneralEncodeCodeBlockStyle::VERTICALLY_CAUSAL
                }
                _ => {
                    style != GeneralEncodeCodeBlockStyle::BYPASS
                        && style != GeneralEncodeCodeBlockStyle::TERMINATE_EACH_PASS
                }
            };
            if !allowed {
                continue;
            }
            for progression in PROGRESSIONS {
                turn += 1;
                let size = 40 + noise.below(24);
                let origin = noise.below(9);
                let colour = turn % 3 == 0;
                let separation = |index| {
                    if colour || index == 0 {
                        1
                    } else {
                        2 * index as u8
                    }
                };
                let mut image_planes: Vec<_> = (0..4)
                    .map(|index| {
                        Plane::new(&mut noise, (origin, size), 8, separation(index % 3), 200)
                    })
                    .collect();
                // The same place of the image in each component: a corner of
                // it, a disc or samples here and there.
                let (x, y) = (noise.below(size), noise.below(size));
                for plane in &mut image_planes[..3] {
                    let step = u32::from(plane.separation);
                    let first = origin.div_ceil(step) * step - origin;
                    let mask = (0..plane.columns * plane.columns).map(|at| {
                        let own = [at % plane.columns, at / plane.columns]
                            .map(|at| first + at as u32 * step);
                        let (dx, dy) = (own[0].abs_diff(x), own[1].abs_diff(y));
                        u8::from(match turn % 3 {
                            0 => dx + dy < 9,
                            1 => own[0] < 12 && own[1] < 9,
                            _ => (at * 7919) % 131 == 5,
                        })
                    });
                    plane.mask = Some(mask.collect());
                }
                let components: Vec<_> = image_planes
                    .iter()
                    .map(|plane| match turn % 2 {
                        0 => plane.component(),
                        _ => plane
                            .component()
                            .with_quantization(GeneralEncodeQuantization::ScalarDerived(step)),
                    })
                    .collect();
                let image =
                    GeneralEncodeImage::new(size, size, &components).with_origin(origin, origin);
                let mut options = GeneralEncodeOptions::default()
                    .with_decomposition_levels(1 + turn % 4)
                    .with_code_block_exponents(3, 4)
                    .with_component_transform(colour)
                    .with_progression(progression)
                    .with_block_coder(coder)
                    .with_code_block_style(style);
                if turn % 4 > 1 {
                    options = options
                        .with_tile_size(27, 35)
                        .with_tile_parts(GeneralEncodeTileParts::ByResolution);
                }
                let name = format!("{coder:?} {style:?} {turn}");
                early += assert_region_first(&image, &options, &image_planes, 2000, &name);
            }
        }
    }
    assert!(early > 2 * usize::from(turn), "{early} of {turn}");
}

/// Once the region is whole, a layer takes as much of the background as it has
/// room for, whatever codes it.
#[test]
fn the_background_fills_what_the_region_leaves() {
    let mut noise = Noise(0x5851_f42d);
    let size = 96;
    let mut plane = Plane::new(&mut noise, (0, size), 8, 1, 256);
    let mask = (0..size * size).map(|at| u8::from(at % size < 16 && at / size < 16));
    plane.mask = Some(mask.collect());
    let components = [plane.component()];
    let image = GeneralEncodeImage::new(size, size, &components);
    for coder in CODERS {
        let options = GeneralEncodeOptions::default()
            .with_decomposition_levels(3)
            .with_code_block_exponents(4, 4)
            .with_block_coder(coder);
        let whole = encode(&image, &options).unwrap();
        let decoded = planes(&whole, None);
        let length = whole.len() as u64;
        for targets in [
            &[length * 6 / 10][..],
            &[length * 9 / 10],
            &[length * 3 / 10, length * 8 / 10],
        ] {
            let markers = GeneralEncodeMarkers::default()
                .with_quality_layers(GeneralEncodeLayers::Bytes(targets));
            let codestream = encode_with_markers(&image, &options, &markers).unwrap();
            let target = targets[targets.len() - 1];
            assert!(
                codestream.len() as u64 > target * 9 / 10,
                "{coder:?} {targets:?}: {}",
                codestream.len()
            );
            let layered = planes(&codestream, None);
            assert!(plane.of_region(&layered[0]) == plane.of_region(&decoded[0]));
        }
        for targets in [&[10 * length][..], &[length / 2, 10 * length]] {
            let markers = GeneralEncodeMarkers::default()
                .with_quality_layers(GeneralEncodeLayers::Bytes(targets));
            let codestream = encode_with_markers(&image, &options, &markers).unwrap();
            assert!(
                planes(&codestream, None) == decoded,
                "{coder:?} {targets:?}"
            );
        }
    }
}

/// HT code-blocks do not go on to the background with the bytes that a classic
/// one, which ended before them, leaves of the last layer.
#[test]
fn bytes_that_do_not_end_a_region_stay_unused() {
    let mut noise = Noise(0x2545_f491);
    let step = GeneralEncodeStep::new(12, 0).unwrap();
    let (mut cut, mut complete) = (0, 0);
    for turn in 0..60 {
        let size = 12 + noise.below(20);
        let mut image_planes = [
            Plane::new(&mut noise, (0, size), 12, 1, 1 << 11),
            Plane::new(&mut noise, (0, size), 12, 1, 1 << 11),
        ];
        let radius = size + noise.below(size);
        let mask = (0..size * size).map(|at| u8::from(at % size + at / size < radius));
        image_planes[0].mask = Some(mask.collect());
        let components = image_planes.each_ref().map(|plane| {
            let quantization = GeneralEncodeQuantization::ScalarDerived(step);
            plane.component().with_quantization(quantization)
        });
        let image = GeneralEncodeImage::new(size, size, &components);
        let options = GeneralEncodeOptions::default()
            .with_decomposition_levels(4)
            .with_code_block_exponents(3, 2)
            .with_block_coder(CODERS[3 + turn % 2]);
        let whole = encode(&image, &options).unwrap();
        let last = whole.len() as u64 * u64::from(20 + noise.below(50)) / 100;
        let targets = [1, 2, 3, 4, 5, 6].map(|part| 200 + last * part / 6);
        let markers = GeneralEncodeMarkers::default()
            .with_quality_layers(GeneralEncodeLayers::Bytes(&targets));
        let codestream = encode_with_markers(&image, &options, &markers).unwrap();
        let [whole, decoded] = [whole, codestream].map(|coded| planes(&coded, None));
        if image_planes[0].of_region(&decoded[0]) == image_planes[0].of_region(&whole[0]) {
            complete += 1;
        } else {
            cut += 1;
            assert!(image_planes[1].is_blank(&decoded[1]), "{turn}");
        }
    }
    assert!(cut > 10 && complete > 10, "{cut} {complete}");
}

/// Nor do they in an earlier layer, whose target may be so near the last one
/// that it has room for more than the region passes before those ends.
#[test]
fn layers_of_near_sizes_keep_the_region_first() {
    let mut noise = Noise(0x1b87_3593);
    let step = GeneralEncodeStep::new(12, 0).unwrap();
    let mut cut = 0;
    for turn in 0..240 {
        let size = 12 + noise.below(20);
        let mut image_planes = [
            Plane::new(&mut noise, (0, size), 12, 1, 1 << 11),
            Plane::new(&mut noise, (0, size), 12, 1, 1 << 11),
        ];
        let radius = size + noise.below(size);
        let mask = (0..size * size).map(|at| u8::from(at % size + at / size < radius));
        image_planes[0].mask = Some(mask.collect());
        // Either component is the one of HT code-blocks.
        let coding = GeneralEncodeCoding::default()
            .with_decomposition_levels(4)
            .with_code_block_exponents(2, 2)
            .with_block_coder(CODERS[1 + turn % 2]);
        let mut components = image_planes.each_ref().map(|plane| {
            let quantization = GeneralEncodeQuantization::ScalarDerived(step);
            plane.component().with_quantization(quantization)
        });
        let own = usize::from(turn % 8 < 6);
        components[own] = components[own].with_coding(&coding);
        let image = GeneralEncodeImage::new(size, size, &components);
        let options = GeneralEncodeOptions::default().with_decomposition_levels(4);
        let whole = encode(&image, &options).unwrap();
        let last = 200 + whole.len() as u64 * u64::from(20 + noise.below(50)) / 100;
        let gap = u64::from(noise.below(3) * 8);
        let targets = [last - 2 * gap, last - gap, last];
        let markers = GeneralEncodeMarkers::default()
            .with_quality_layers(GeneralEncodeLayers::Bytes(&targets));
        let codestream = encode_with_markers(&image, &options, &markers).unwrap();
        let whole = planes(&whole, None);
        for layers in 1..=3 {
            let decoded = planes(&codestream, Some(layers));
            if image_planes[0].of_region(&decoded[0]) != image_planes[0].of_region(&whole[0]) {
                cut += 1;
                assert!(
                    image_planes[1].is_blank(&decoded[1]),
                    "{turn} {targets:?}: layer {layers}"
                );
            }
        }
    }
    assert!(cut > 100, "{cut}");
}

/// The most bit-planes that a region leaves room for: 13-bit samples of the
/// whole range, and 14-bit ones that need no guard bit.
#[test]
fn regions_of_the_highest_precision_round_trip() {
    let mut noise = Noise(7);
    for (bits, spread) in [(1, 2), (2, 4), (12, 1 << 12), (13, 1 << 12), (14, 2000)] {
        for coder in CODERS {
            let mut image_planes = [
                Plane::new(&mut noise, (0, 48), bits, 1, spread),
                Plane::new(&mut noise, (0, 48), bits, 1, spread),
            ];
            if bits == 14 {
                // Noise from the middle of the range on.
                for plane in &mut image_planes {
                    for sample in plane.samples.as_chunks_mut::<2>().0 {
                        *sample = (u16::from_le_bytes(*sample) + (1 << 13)).to_le_bytes();
                    }
                }
            }
            image_planes[0].mask = Some((0..48 * 48).map(|at| u8::from(at % 48 < 7)).collect());
            let components = image_planes.each_ref().map(Plane::component);
            let image = GeneralEncodeImage::new(48, 48, &components);
            let options = GeneralEncodeOptions::default()
                .with_decomposition_levels(2)
                .with_code_block_exponents(4, 4)
                .with_block_coder(coder);
            let whole = planes(&encode(&image, &options).unwrap(), None);
            for (plane, whole) in image_planes.iter().zip(&whole) {
                assert!(plane.samples == *whole, "{bits} {coder:?}");
            }
            assert_region_first(
                &image,
                &options,
                &image_planes,
                400,
                &format!("{bits} {coder:?}"),
            );
        }
    }
}

/// A target quality that the region alone does not reach has all of it, and
/// the encoder's estimate of the quality holds.
#[test]
fn target_qualities_count_the_region_as_it_decodes() {
    let mut noise = Noise(11);
    let mut plane = Plane::new(&mut noise, (0, 96), 8, 1, 60);
    plane.mask = Some(
        (0..96 * 96)
            .map(|at| u8::from(at % 96 < 20 && at < 96 * 20))
            .collect(),
    );
    let components = [plane.component()];
    let image = GeneralEncodeImage::new(96, 96, &components);
    let targets = [25_000, 32_000, 40_000];
    let markers = GeneralEncodeMarkers::default()
        .with_quality_layers(GeneralEncodeLayers::PsnrMillidecibels(&targets));
    for coder in CODERS {
        let options = GeneralEncodeOptions::default()
            .with_decomposition_levels(3)
            .with_code_block_exponents(4, 4)
            .with_block_coder(coder);
        let codestream = encode_with_markers(&image, &options, &markers).unwrap();
        for (layers, target) in (1..).zip(targets) {
            let decoded = &planes(&codestream, Some(layers))[0];
            assert!(
                plane.of_region(decoded) == plane.of_region(&plane.samples),
                "{coder:?} {layers}"
            );
            let error: u64 = decoded
                .iter()
                .zip(&plane.samples)
                .map(|(one, other)| u64::from(one.abs_diff(*other)).pow(2))
                .sum();
            let mean = error as f64 / decoded.len() as f64;
            let psnr = 10.0 * (255.0 * 255.0 / mean).log10();
            assert!(
                (f64::from(target) / 1000.0 - 0.5..=f64::from(target) / 1000.0 + 3.0)
                    .contains(&psnr),
                "{coder:?} {target}: {psnr}"
            );
        }
    }
}

/// A rectangle is the mask of its samples, and neither it nor its layers depend
/// on the threads.
#[test]
fn rectangles_and_threads_do_not_change_the_codestream() {
    let mut noise = Noise(13);
    let plane = Plane::new(&mut noise, (3, 90), 10, 1, 700);
    let mask: Vec<_> = (0..90 * 90)
        .map(|at| u8::from((31..58).contains(&(at % 90)) && (12..40).contains(&(at / 90))))
        .collect();
    let regions = [
        GeneralEncodeRegion::Rectangle {
            x: 31,
            y: 12,
            width: 27,
            height: 28,
        },
        GeneralEncodeRegion::Mask {
            samples: &mask,
            stride_bytes: 90,
        },
    ];
    let layers = [3000, 6000];
    let markers =
        GeneralEncodeMarkers::default().with_quality_layers(GeneralEncodeLayers::Bytes(&layers));
    for coder in CODERS {
        let options = GeneralEncodeOptions::default()
            .with_tile_size(37, 41)
            .with_code_block_exponents(4, 4)
            .with_block_coder(coder);
        let encoded = regions.map(|region| {
            [1, 3].map(|threads| {
                let components = [plane.component().with_region(region)];
                let image = GeneralEncodeImage::new(90, 90, &components).with_origin(3, 3);
                let control = GeneralEncodeControl::default().with_max_threads(threads);
                encode_with_control(&image, &options, &markers, &control).unwrap()
            })
        });
        let first = &encoded[0][0];
        assert!(
            encoded.iter().flatten().all(|other| other == first),
            "{coder:?}"
        );
    }
}

/// A mask with no samples has its marker segment and changes nothing else that
/// decodes, and one of every sample codes an image of twice the bit-planes.
#[test]
fn empty_and_full_masks_round_trip() {
    let mut noise = Noise(17);
    let mut plane = Plane::new(&mut noise, (0, 33), 8, 1, 256);
    for value in [0, 1] {
        plane.mask = Some(vec![value; 33 * 33]);
        for coder in CODERS {
            let components = [plane.component()];
            let image = GeneralEncodeImage::new(33, 33, &components);
            let options = GeneralEncodeOptions::default()
                .with_code_block_exponents(4, 4)
                .with_block_coder(coder);
            let codestream = encode(&image, &options).unwrap();
            assert!(
                planes(&codestream, None)[0] == plane.samples,
                "{value} {coder:?}"
            );
        }
    }
}
