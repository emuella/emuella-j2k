#![no_main]

use emuella_j2k_codestream::general_encode::{
    GeneralEncodeArray, GeneralEncodeBlockCoder, GeneralEncodeCodeBlockStyle, GeneralEncodeCoding,
    GeneralEncodeComment, GeneralEncodeComponent, GeneralEncodeComponentCollection,
    GeneralEncodeComponentStage, GeneralEncodeControl, GeneralEncodeError, GeneralEncodeHtPasses,
    GeneralEncodeImage, GeneralEncodeLayers, GeneralEncodeMarkers, GeneralEncodeOptions,
    GeneralEncodePacketHeaders, GeneralEncodePart2, GeneralEncodePart2Component,
    GeneralEncodeQuantization, GeneralEncodeRegion, GeneralEncodeStep, GeneralEncodeTileParts,
    GeneralEncodeVolume, encode_with_control, requirements,
};
use emuella_j2k_codestream::source::SliceSource;
use emuella_j2k_codestream::{
    DecodedImage, GeneralPart1Request, GeneralPart1Source, Part1SourceIndexLimits, ProgressionOrder,
};
use libfuzzer_sys::fuzz_target;

/// What an encode may use unless the input sets less. Neither is met by an image
/// of this size, so an encode refused for either is a finding.
const WORKING_BYTES: u64 = 64 << 20;
const OUTPUT_BYTES: u64 = 16 << 20;

/// The bytes that choose the image and its coding, and zeros after them.
struct Choices<'a>(&'a [u8]);

impl Choices<'_> {
    fn byte(&mut self) -> u8 {
        self.0.split_off_first().copied().unwrap_or(0)
    }

    /// A number below `end`.
    fn below(&mut self, end: u8) -> u8 {
        self.byte() % end
    }

    fn flag(&mut self) -> bool {
        self.byte() & 1 != 0
    }

    fn progression(&mut self) -> ProgressionOrder {
        [
            ProgressionOrder::Lrcp,
            ProgressionOrder::Rlcp,
            ProgressionOrder::Rpcl,
            ProgressionOrder::Pcrl,
            ProgressionOrder::Cprl,
        ][usize::from(self.below(5))]
    }

    fn coding(&mut self) -> GeneralEncodeCoding {
        let passes = [
            GeneralEncodeHtPasses::Cleanup,
            GeneralEncodeHtPasses::Refinement,
        ][usize::from(self.below(2))];
        let mut style = GeneralEncodeCodeBlockStyle::NONE;
        for each in [
            GeneralEncodeCodeBlockStyle::BYPASS,
            GeneralEncodeCodeBlockStyle::RESET_CONTEXTS,
            GeneralEncodeCodeBlockStyle::TERMINATE_EACH_PASS,
            GeneralEncodeCodeBlockStyle::VERTICALLY_CAUSAL,
            GeneralEncodeCodeBlockStyle::PREDICTABLE_TERMINATION,
            GeneralEncodeCodeBlockStyle::SEGMENTATION_SYMBOLS,
        ] {
            if self.flag() {
                style = style.with(each);
            }
        }
        let coding = GeneralEncodeCoding::default()
            .with_decomposition_levels(self.below(7))
            .with_code_block_exponents(2 + self.below(9), 2 + self.below(9))
            .with_code_block_style(style)
            .with_block_coder(match self.below(3) {
                0 => GeneralEncodeBlockCoder::Classic,
                1 => GeneralEncodeBlockCoder::HighThroughput(passes),
                _ => GeneralEncodeBlockCoder::Mixed(passes),
            });
        if self.flag() {
            let exponents = (self.below(16), self.below(16));
            coding.with_precinct_exponents([exponents; 33])
        } else {
            coding
        }
    }
}

/// One component's choices, which its description borrows.
struct Described {
    bits: u8,
    signed: bool,
    separation: (u8, u8),
    step: Option<GeneralEncodeStep>,
    coding: Option<GeneralEncodeCoding>,
    big_endian: bool,
    /// Where a rectangle starts and its size, before they are fitted.
    region: Option<[u32; 4]>,
    trellis: bool,
    samples: Vec<u8>,
}

/// Decode the first layers of a codestream that may use Part 2.
fn decode(codestream: &[u8], max_layers: Option<u16>) -> DecodedImage {
    let limits = Part1SourceIndexLimits::default();
    let source =
        GeneralPart1Source::open(SliceSource::new(codestream), limits).expect("the headers parse");
    let request = GeneralPart1Request {
        max_layers,
        ..Default::default()
    };
    let decoded = source.decode(request, Default::default());
    decoded
        .expect("the codestream decodes")
        .expect("nothing stops the decode")
}

// The general encoder over small images: the first bytes choose the image, its
// components, their coding, the markers and the threads, and the rest are the
// samples, repeated. An encode may refuse a choice, but not for limits that no
// such image meets. Under limits that the input chooses it may, and it changes
// nothing else.
// What it writes must decode, to the samples given where nothing is quantised or
// left out, and must not depend on the threads. The first quality layers of it
// must decode as one layer of their coding passes does, and those of a target
// size must keep it. Those of a target quality must decode. A component stage
// may make the image of as many codestream components or fewer; the image that
// comes back is then one of its size, near or not.
fuzz_target!(|data: &[u8]| {
    let mut choices = Choices(data);
    let size = [1, 1].map(|least| least + u32::from(choices.below(48)));
    let origin = [(); 2].map(|()| u32::from(choices.below(32)));
    let mut options = GeneralEncodeOptions::default()
        .with_progression(choices.progression())
        .with_component_transform(choices.flag())
        .with_tile_parts(
            [
                GeneralEncodeTileParts::Single,
                GeneralEncodeTileParts::ByResolution,
                GeneralEncodeTileParts::ByComponent,
            ][usize::from(choices.below(3))],
        );
    let shared = choices.coding();
    options.decomposition_levels = shared.decomposition_levels;
    options.code_block_exponents = shared.code_block_exponents;
    options.code_block_style = shared.code_block_style;
    options.block_coder = shared.block_coder;
    options.precinct_exponents = shared.precinct_exponents;
    if choices.flag() {
        options = options
            .with_tile_size(
                8 + u32::from(choices.below(48)),
                8 + u32::from(choices.below(48)),
            )
            .with_tile_origin(
                u32::from(choices.byte()) % (origin[0] + 1),
                u32::from(choices.byte()) % (origin[1] + 1),
            );
    }
    let comments = [GeneralEncodeComment::Binary(&data[..data.len().min(16)])];
    let volumes = [
        GeneralEncodeVolume::new(choices.progression())
            .with_resolutions(0, 1 + choices.below(8))
            .with_end_layer(1 + u16::from(choices.below(6))),
        GeneralEncodeVolume::new(choices.progression()),
    ];
    // Up to five layers.
    let mut passes = [(); 5].map(|()| choices.byte());
    passes.sort_unstable();
    let layers = &passes[..usize::from(choices.below(6))];
    // Or as many of target sizes, any of which may be too small, or qualities,
    // too high.
    let mut targets = [(); 5].map(|()| u64::from(choices.byte()) << choices.below(12));
    targets.sort_unstable();
    let targets = &targets[..layers.len()];
    let qualities = targets.iter().map(|target| match u32::try_from(*target) {
        Ok(target) if target < 255 << 10 => target,
        _ => u32::MAX,
    });
    let qualities: Vec<_> = qualities.collect();
    let (rated, by_size) = (choices.flag() && !layers.is_empty(), choices.flag());
    let sized = rated && by_size;
    let markers = GeneralEncodeMarkers::default()
        .with_quality_layers(if sized {
            GeneralEncodeLayers::Bytes(targets)
        } else if rated {
            GeneralEncodeLayers::PsnrMillidecibels(&qualities)
        } else if layers.is_empty() {
            GeneralEncodeLayers::One
        } else {
            GeneralEncodeLayers::Passes(layers)
        })
        .with_start_of_packet(choices.flag())
        .with_end_of_packet_header(choices.flag())
        .with_tile_part_lengths(choices.flag())
        .with_packet_lengths(choices.flag())
        .with_packet_headers(
            [
                GeneralEncodePacketHeaders::BitStream,
                GeneralEncodePacketHeaders::MainHeader,
                GeneralEncodePacketHeaders::TilePartHeaders,
            ][usize::from(choices.below(3))],
        )
        .with_comments(if choices.flag() { &comments } else { &[] })
        .with_progression_volumes(if choices.flag() { &volumes } else { &[] });
    let threads = 2 + usize::from(choices.below(3));
    // From nothing to more than most images here need.
    let [working, output] = [17, 12].map(|end| u64::from(choices.byte()) << choices.below(end));

    let count = 1 + choices.below(4);
    let mut described: Vec<Described> = (0..count)
        .map(|_| Described {
            bits: 1 + choices.below(27),
            signed: choices.flag(),
            separation: (1 + choices.below(3), 1 + choices.below(3)),
            step: choices
                .flag()
                .then(|| {
                    let mantissa = u16::from(choices.byte()) << 3;
                    GeneralEncodeStep::new(choices.below(32), mantissa).ok()
                })
                .flatten(),
            coding: choices.flag().then(|| choices.coding()),
            big_endian: choices.flag(),
            region: choices
                .flag()
                .then(|| [(); 4].map(|()| u32::from(choices.byte()))),
            trellis: choices.flag(),
            samples: Vec::new(),
        })
        .collect();
    // An array of eighths, whose rows an image of so few components may reject.
    let staged = choices.flag();
    let inputs = 1 + usize::from(choices.below(count));
    let indices = [0, 1, 2, 3];
    let eighths: Vec<f32> = (0..inputs * usize::from(count))
        .map(|_| f32::from(choices.byte().cast_signed()) / 8.0)
        .collect();
    let offsets = [(); 4].map(|()| f32::from(choices.byte().cast_signed()));
    let mut collection =
        GeneralEncodeComponentCollection::new(&indices[..inputs], &indices[..usize::from(count)])
            .with_array(GeneralEncodeArray::Float32(&eighths));
    if choices.flag() {
        collection =
            collection.with_offsets(GeneralEncodeArray::Float32(&offsets[..usize::from(count)]));
    }
    let collections = [collection];
    let stages = [GeneralEncodeComponentStage::new(&collections)];
    if staged {
        // What a stage needs of every component, as chance seldom has it.
        options.component_transform = false;
        let separation = described[0].separation;
        for (index, component) in described.iter_mut().enumerate() {
            component.separation = separation;
            component.step = component
                .step
                .or_else(|| GeneralEncodeStep::new(component.bits.min(31), 0).ok());
            if index >= inputs {
                (component.region, component.trellis) = (None, false);
            }
        }
    }
    if options.component_transform {
        // Alike where the transform needs it, as chance seldom has them.
        for index in 1..described.len().min(3) {
            let (bits, separation) = (described[0].bits, described[0].separation);
            let reversible = described[0].step.is_none();
            let component = &mut described[index];
            (component.bits, component.separation) = (bits, separation);
            if component.step.is_none() != reversible {
                component.step = (!reversible)
                    .then(|| GeneralEncodeStep::new(bits.min(31), 0).ok())
                    .flatten();
            }
        }
    }

    // The planes that the decoder must return, in its form.
    let mut noise = choices.0.iter().copied().cycle();
    let mut native = Vec::new();
    for component in &mut described {
        let [columns, rows] = [component.separation.0, component.separation.1]
            .map(u32::from)
            .into_iter()
            .zip(origin.into_iter().zip(size))
            .map(|(step, (start, length))| (start + length).div_ceil(step) - start.div_ceil(step))
            .collect::<Vec<_>>()[..]
        else {
            unreachable!("two axes give two counts");
        };
        let bytes = usize::from(component.bits.div_ceil(8));
        let mut plane = Vec::new();
        for _ in 0..columns * rows {
            let mut word = [0; 4];
            word[..bytes].fill_with(|| noise.next().unwrap_or(0x5a));
            let unused = 32 - u32::from(component.bits);
            let value = u32::from_le_bytes(word) << unused;
            let value = if component.signed {
                (value.cast_signed() >> unused).cast_unsigned()
            } else {
                value >> unused
            };
            plane.extend_from_slice(&value.to_le_bytes()[..bytes]);
        }
        component.samples.clone_from(&plane);
        if component.big_endian {
            component
                .samples
                .chunks_exact_mut(bytes)
                .for_each(<[u8]>::reverse);
        }
        native.push((columns as usize * bytes, plane));
    }
    let components: Vec<GeneralEncodeComponent<'_>> = described
        .iter()
        .zip(&native)
        .map(|(from, (stride, _))| {
            let mut component =
                GeneralEncodeComponent::new(from.bits, from.signed, &from.samples, *stride)
                    .with_separation(from.separation.0, from.separation.1)
                    .with_big_endian(from.big_endian);
            if let Some(step) = from.step {
                component =
                    component.with_quantization(GeneralEncodeQuantization::ScalarDerived(step));
            }
            component.coding = from.coding.as_ref();
            // A rectangle in the component, or a mask of its rows.
            if let Some([x, y, width, height]) = from.region {
                let columns = *stride as u32 / u32::from(from.bits.div_ceil(8));
                let rows = from.samples.len().checked_div(*stride).unwrap_or(0) as u32;
                component = component.with_region(if width % 4 == 0 {
                    GeneralEncodeRegion::Mask {
                        samples: &from.samples,
                        stride_bytes: *stride,
                    }
                } else {
                    let (x, y) = (x % columns.max(1), y % rows.max(1));
                    GeneralEncodeRegion::Rectangle {
                        x,
                        y,
                        width: 1 + width % (columns - x).max(1),
                        height: 1 + height % (rows - y).max(1),
                    }
                });
            }
            component
        })
        .collect();
    let image =
        GeneralEncodeImage::new(size[0], size[1], &components).with_origin(origin[0], origin[1]);

    let control = GeneralEncodeControl::default()
        .with_max_working_bytes(WORKING_BYTES)
        .with_max_output_bytes(OUTPUT_BYTES);
    let own: Vec<_> = described
        .iter()
        .map(|from| {
            GeneralEncodePart2Component::default().with_trellis(from.trellis && from.step.is_some())
        })
        .collect();
    let mut part2 = GeneralEncodePart2::default().with_components(&own);
    if staged {
        part2 = part2.with_component_stages(&stages);
    }
    let markers = markers.with_part2(part2);
    let encode = |markers: &GeneralEncodeMarkers<'_>, threads| {
        encode_with_control(
            &image,
            &options,
            markers,
            &control.with_max_threads(threads),
        )
    };
    let encoded = encode(&markers, 1);
    assert_eq!(
        encode(&markers, threads),
        encoded,
        "{threads} threads changed the result"
    );
    let within = |working, output| {
        let control = control
            .with_max_threads(threads)
            .with_max_working_bytes(working)
            .with_max_output_bytes(output);
        encode_with_control(&image, &options, &markers, &control)
    };
    match within(working, output) {
        Err(GeneralEncodeError::LimitExceeded {
            resource: "working bytes" | "output bytes",
            ..
        }) => {}
        limited => assert_eq!(limited, encoded, "a limit changed the result"),
    }
    let codestream = match encoded {
        Ok(codestream) => codestream,
        Err(
            GeneralEncodeError::InvalidParameter { .. }
            | GeneralEncodeError::MagnitudeOverflow { .. },
        ) => return,
        Err(GeneralEncodeError::LayerTargetTooSmall { needed, target, .. }) => {
            assert!(sized && needed > target);
            return;
        }
        Err(GeneralEncodeError::LayerTargetTooHigh {
            layer,
            reached,
            target,
        }) => {
            assert!(rated && !sized && reached < target);
            assert_eq!(target, qualities[usize::from(layer)]);
            return;
        }
        Err(GeneralEncodeError::LimitExceeded { resource, .. })
            if !matches!(resource, "working bytes" | "output bytes") =>
        {
            return;
        }
        Err(error) => panic!("an image in range failed: {error}"),
    };
    let least = requirements(&image, &options, &markers)
        .expect("an encoded image has requirements")
        .working_bytes;
    assert!(
        working >= least || within(working, OUTPUT_BYTES).is_err(),
        "an encode needs {least} bytes and took {working}"
    );
    assert_eq!(
        within(WORKING_BYTES, output).is_ok(),
        codestream.len() as u64 <= output,
        "{output} bytes of output for {}",
        codestream.len()
    );
    let decoded = decode(&codestream, None);
    assert_eq!(decoded.components.len(), native.len());
    for (index, (component, (_, plane))) in decoded.components.iter().zip(&native).enumerate() {
        assert_eq!(component.samples.len(), plane.len(), "component {index}");
        let whole = match markers.quality_layers {
            GeneralEncodeLayers::Bytes(_) => false,
            GeneralEncodeLayers::PsnrMillidecibels(_) => qualities.last() == Some(&u32::MAX),
            _ => layers.last().is_none_or(|&passes| passes == u8::MAX),
        };
        if whole && described[index].step.is_none() {
            assert!(component.samples == *plane, "component {index} differs");
        }
    }
    if rated {
        assert!(!sized || targets.last() >= Some(&(codestream.len() as u64)));
        for count in 1..targets.len() as u16 {
            decode(&codestream, Some(count));
        }
        return;
    }
    for (count, passes) in (1..).zip(layers) {
        let passes = [*passes];
        let single = markers.with_quality_layers(GeneralEncodeLayers::Passes(&passes));
        let single = encode(&single, 1).expect("one layer of an encoded image has less");
        let single = decode(&single, None);
        let first = decode(&codestream, Some(count));
        for (single, first) in single.components.iter().zip(&first.components) {
            assert!(single.samples == first.samples, "the first {count} layers");
        }
    }
});
