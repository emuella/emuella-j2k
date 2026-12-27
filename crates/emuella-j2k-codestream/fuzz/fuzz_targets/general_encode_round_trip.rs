#![no_main]

use emuella_j2k_codestream::general_encode::{
    GeneralEncodeArray, GeneralEncodeBlockCoder, GeneralEncodeBypassStart,
    GeneralEncodeCodeBlockStyle, GeneralEncodeCoding, GeneralEncodeComment, GeneralEncodeComponent,
    GeneralEncodeComponentCollection, GeneralEncodeComponentStage, GeneralEncodeControl,
    GeneralEncodeDcOffsets, GeneralEncodeDeadzone, GeneralEncodeDecomposition, GeneralEncodeError,
    GeneralEncodeGamma, GeneralEncodeHtPasses, GeneralEncodeImage, GeneralEncodeIrreversibleKernel,
    GeneralEncodeKernel, GeneralEncodeLayers, GeneralEncodeMarkers, GeneralEncodeOptions,
    GeneralEncodePacketHeaders, GeneralEncodePart2, GeneralEncodePart2Component,
    GeneralEncodePointTable, GeneralEncodePointTransform, GeneralEncodeQuantization,
    GeneralEncodeRegion, GeneralEncodeReversibleKernel, GeneralEncodeReversibleStep,
    GeneralEncodeSplit, GeneralEncodeStep, GeneralEncodeTileParts, GeneralEncodeVolume,
    encode_with_control, requirements,
};
use emuella_j2k_codestream::source::SliceSource;
use emuella_j2k_codestream::{
    CodestreamError, DecodedImage, GeneralPart1Request, GeneralPart1Source, Part1SourceIndexLimits,
    ProgressionOrder, UnsupportedConstruct,
};
use emuella_j2k_core::{DecodeLimits, DecodeOptions};
use libfuzzer_sys::fuzz_target;

#[path = "support/cinema.rs"]
mod cinema;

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

    fn split(&mut self) -> GeneralEncodeSplit {
        [
            GeneralEncodeSplit::Both,
            GeneralEncodeSplit::None,
            GeneralEncodeSplit::Horizontal,
            GeneralEncodeSplit::Vertical,
        ][usize::from(self.below(4))]
    }

    /// The first splits of `levels`, and the sub-levels of most of them.
    fn structure(&mut self, levels: u8) -> Structure {
        Structure {
            splits: (0..levels).map(|_| self.split()).collect(),
            depths: (0..self.below(4)).map(|_| 1 + self.below(3)).collect(),
            further: (0..self.below(12)).map(|_| self.split()).collect(),
        }
    }

    /// Two steps: a high-pass one that leaves nothing of a constant without
    /// quantisation, so that any low-pass one keeps to the gain of one, and
    /// otherwise the scale that the gain asks for.
    fn kernel(&mut self) -> Kernel {
        let exponent = 1 + self.below(12);
        let own = i16::from(self.byte().cast_signed());
        let [near, far] = [(); 2].map(|()| f64::from(self.byte().cast_signed()) / 128.0);
        Kernel {
            exponents: [exponent, self.below(16)],
            residues: [(); 2].map(|()| i16::from(self.byte().cast_signed())),
            whole: [
                [own, -(1 << (exponent - 1)) - own],
                [(); 2].map(|()| i16::from(self.byte().cast_signed())),
            ],
            scale: 1.0 + 2.0 * far * (1.0 + 2.0 * near),
            real: [near, far],
        }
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

/// A decomposition's strings.
#[derive(Clone)]
struct Structure {
    splits: Vec<GeneralEncodeSplit>,
    depths: Vec<u8>,
    further: Vec<GeneralEncodeSplit>,
}

impl Structure {
    fn of(&self) -> GeneralEncodeDecomposition<'_> {
        GeneralEncodeDecomposition::new(&self.splits).with_sub_levels(&self.depths, &self.further)
    }
}

/// The numbers of a kernel of either kind.
#[derive(Clone, Copy)]
struct Kernel {
    exponents: [u8; 2],
    residues: [i16; 2],
    whole: [[i16; 2]; 2],
    scale: f64,
    real: [f64; 2],
}

/// How a component's samples are bent before they are coded.
#[derive(Clone, Copy)]
enum Point {
    None,
    SignMagnitude,
    /// Three entries of eight bits, and the depth that is coded.
    Table([u32; 3], u8),
    /// A power function without a linear piece, and the depth that is coded.
    Gamma(u32, u8),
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
    deadzone: Option<i16>,
    point: Point,
    structure: Option<Structure>,
    kernel: Option<Kernel>,
    /// One for each sub-band, with a structure.
    steps: Vec<GeneralEncodeStep>,
    samples: Vec<u8>,
}

/// Decode a codestream with a byte changed, the end cut off, or bytes copied
/// over others. That may fail, but only with an error.
fn decode_damaged(mut codestream: Vec<u8>, [kind, at, further, value, length, to]: [u8; 6]) {
    if kind % 4 == 0 {
        return;
    }
    // Half of the time in the headers, which are short.
    let whole = codestream.len();
    let reach = if kind & 16 != 0 {
        whole
    } else {
        whole.min(256)
    };
    let at = (usize::from(at) << 8 | usize::from(further)) % reach;
    match kind % 4 {
        1 => codestream[at] = value,
        2 => codestream.truncate(at),
        _ => {
            let length = usize::from(length).min(whole - at);
            codestream.copy_within(at..at + length, usize::from(to) % (whole - length + 1));
        }
    }
    // A changed SIZ may ask for an image of any size.
    let mut limits = DecodeLimits::default().with_max_threads(1);
    limits.max_output_samples = 1 << 18;
    let _ = emuella_j2k_core::decode(&codestream, &DecodeOptions::default().with_limits(limits));
}

/// Decode the first layers of a codestream that may use Part 2. Nothing comes
/// back where a reversible kernel magnifies what the missing coding passes
/// leave out beyond the decoder's 32 bits.
fn decode(codestream: &[u8], max_layers: Option<u16>) -> Option<DecodedImage> {
    let limits = Part1SourceIndexLimits::default();
    let source =
        GeneralPart1Source::open(SliceSource::new(codestream), limits).expect("the headers parse");
    let request = GeneralPart1Request {
        max_layers,
        ..Default::default()
    };
    match source.decode(request, Default::default()) {
        Err(CodestreamError::Unsupported {
            construct: UnsupportedConstruct::SamplePrecision,
            message,
            ..
        }) if message.contains("reversible wavelet kernel") => None,
        decoded => decoded
            .expect("the codestream decodes")
            .expect("nothing stops the decode")
            .into(),
    }
}

/// Always reach a standard wavelet on one tile. With the fuzzing grain of 64
/// samples, even these small images can share both passes. Vary the width
/// across panel boundaries and leave the last source row without padding.
fn transform(choices: &mut Choices<'_>) {
    let width = 16 * (2 + choices.below(7)) - 1 + choices.below(3);
    let height = 8 + choices.below(41);
    let origin = [(); 2].map(|()| u32::from(choices.below(8)));
    let bits = if choices.flag() { 16 } else { 8 };
    let row = usize::from(width) * usize::from(bits / 8);
    let stride = row + usize::from(choices.below(8));
    let irreversible = choices.flag();
    let options = GeneralEncodeOptions::default().with_decomposition_levels(1 + choices.below(4));
    let markers = GeneralEncodeMarkers::default();
    let threads = [2, 3, 4, 8][usize::from(choices.below(4))];
    let extra = u64::from(choices.byte()) << (4 + choices.below(8));
    let mut noise = choices.0.iter().copied().cycle();
    let samples: Vec<_> = (0..stride * usize::from(height - 1) + row)
        .map(|at| noise.next().unwrap_or(0x5a).wrapping_add(at as u8))
        .collect();
    let mut component = GeneralEncodeComponent::new(bits, false, &samples, stride);
    if irreversible {
        let step = GeneralEncodeStep::new(bits, 0).expect("a step in range");
        component = component.with_quantization(GeneralEncodeQuantization::ScalarDerived(step));
    }
    let components = [component];
    let image = GeneralEncodeImage::new(width.into(), height.into(), &components)
        .with_origin(origin[0], origin[1]);
    let encode = |threads, working| {
        let control = GeneralEncodeControl::default()
            .with_max_threads(threads)
            .with_max_working_bytes(working)
            .with_max_output_bytes(OUTPUT_BYTES);
        encode_with_control(&image, &options, &markers, &control)
    };
    let expected = encode(1, WORKING_BYTES).expect("an admitted image");
    assert_eq!(encode(threads, WORKING_BYTES).as_deref(), Ok(&expected[..]));
    let tight = requirements(&image, &options, &markers)
        .unwrap()
        .working_bytes
        + extra;
    match encode(threads, tight) {
        // Several threads may fit where one does not. A refusal must
        // reproduce the serial failure under the very same limit.
        Err(
            error @ GeneralEncodeError::LimitExceeded {
                resource: "working bytes",
                ..
            },
        ) => {
            assert_eq!(encode(1, tight), Err(error));
        }
        limited => assert_eq!(limited.as_deref(), Ok(&expected[..])),
    }
    let decoded = decode(&expected, None).expect("the whole codestream decodes");
    let actual = &decoded.components[0].samples;
    assert_eq!(actual.len(), row * usize::from(height));
    if !irreversible {
        for (got, source) in actual.chunks_exact(row).zip(samples.chunks(stride)) {
            assert_eq!(got, &source[..row]);
        }
    }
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
// comes back is then one of its size, near or not. Any structure of sub-bands
// and any kernel that it admits must come back as Part 1's do. A damaged copy
// of the codestream must decode or fail with an error. A high first byte
// chooses a standard transform or a digital cinema frame instead.
fuzz_target!(|data: &[u8]| {
    if let Some((239, rest)) = data.split_first() {
        return transform(&mut Choices(rest));
    }
    if let Some((240.., rest)) = data.split_first() {
        return cinema::frame(&mut Choices(rest));
    }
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
            deadzone: None,
            point: Point::None,
            structure: None,
            kernel: None,
            steps: Vec::new(),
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
    for component in &mut described {
        let levels = component
            .coding
            .map_or(options.decomposition_levels, |own| own.decomposition_levels);
        component.structure = choices.flag().then(|| choices.structure(levels));
        component.kernel = choices.flag().then(|| choices.kernel());
    }
    if options.component_transform && choices.flag() {
        let kernel = described[0].kernel;
        for component in described.iter_mut().take(3) {
            component.kernel = kernel;
        }
    }
    for component in &mut described {
        let bands = component.structure.as_ref();
        let bands = bands.and_then(|structure| structure.of().sub_band_gains());
        if let (Some(bands), Some(step)) = (bands, component.step) {
            component.steps = vec![step; bands.len()];
        }
    }

    let start = [
        None,
        Some(GeneralEncodeBypassStart::SecondBitplane),
        Some(GeneralEncodeBypassStart::ThirdBitplane),
        Some(GeneralEncodeBypassStart::FourthBitplane),
    ][usize::from(choices.below(4))];
    let shifts = [(); 4].map(|()| i16::from(choices.byte().cast_signed()));
    let shifted = choices.flag() && !staged && !options.component_transform;
    for component in &mut described {
        if component.step.is_some() && choices.flag() {
            component.deadzone = Some(i16::from(choices.byte().cast_signed()) << 8);
            component.trellis = false;
        }
        let coded = if staged || options.component_transform {
            component.bits
        } else {
            1 + choices.below(27)
        };
        component.point = match choices.below(8) {
            0 if component.signed => Point::SignMagnitude,
            1 => {
                let mut values = [(); 3].map(|()| u32::from(choices.byte()));
                values.sort_unstable();
                Point::Table(values, coded)
            }
            2 if !component.signed => Point::Gamma(u32::from(choices.byte()) << 10, coded),
            _ => Point::None,
        };
    }
    let damage = [(); 6].map(|()| choices.byte());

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
                component = component.with_quantization(if from.steps.is_empty() {
                    GeneralEncodeQuantization::ScalarDerived(step)
                } else {
                    GeneralEncodeQuantization::ScalarExpounded(&from.steps)
                });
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
    // Both kinds of each kernel, of which its component takes one.
    let whole: Vec<_> = described
        .iter()
        .flat_map(|from| from.kernel.as_ref())
        .map(|kernel| {
            [0, 1].map(|step| {
                GeneralEncodeReversibleStep::new(
                    kernel.exponents[step],
                    kernel.residues[step],
                    &kernel.whole[step],
                )
            })
        })
        .collect();
    let real: Vec<_> = described
        .iter()
        .flat_map(|from| from.kernel.as_ref())
        .map(|kernel| [&kernel.real[..1], &kernel.real[1..]])
        .collect();
    let mut kernels = whole.iter().zip(&real);
    let own: Vec<_> = described
        .iter()
        .map(|from| {
            let mut own = GeneralEncodePart2Component::default()
                .with_trellis(from.trellis && from.step.is_some());
            if let Some(adjustment) = from.deadzone {
                own = own.with_deadzone(GeneralEncodeDeadzone::Derived(adjustment));
            }
            own = own.with_point_transform(match &from.point {
                Point::None => GeneralEncodePointTransform::None,
                Point::SignMagnitude => GeneralEncodePointTransform::SignMagnitude,
                Point::Table(values, bits) => GeneralEncodePointTransform::Table(
                    GeneralEncodePointTable::new(8, values, *bits),
                ),
                Point::Gamma(exponent, bits) => GeneralEncodePointTransform::Gamma(
                    GeneralEncodeGamma::new([*exponent, 65535, 0, 65535, 0], *bits),
                ),
            });
            if let Some(structure) = &from.structure {
                own = own.with_decomposition(structure.of());
            }
            let Some(kernel) = &from.kernel else {
                return own;
            };
            let (whole, real) = kernels.next().expect("one for each");
            own.with_kernel(if from.step.is_none() {
                GeneralEncodeKernel::Reversible(GeneralEncodeReversibleKernel::new(false, whole))
            } else {
                GeneralEncodeKernel::Irreversible(GeneralEncodeIrreversibleKernel::new(
                    false,
                    kernel.scale,
                    real,
                ))
            })
        })
        .collect();
    let mut part2 = GeneralEncodePart2::default().with_components(&own);
    if staged {
        part2 = part2.with_component_stages(&stages);
    }
    if let Some(start) = start {
        part2 = part2.with_bypass_start(start);
    }
    if shifted {
        let shifts = &shifts[..usize::from(count)];
        part2 = part2.with_dc_offsets(GeneralEncodeDcOffsets::Signed16(shifts));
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
    let whole = match markers.quality_layers {
        GeneralEncodeLayers::Bytes(_) => false,
        GeneralEncodeLayers::PsnrMillidecibels(_) => qualities.last() == Some(&u32::MAX),
        _ => layers.last().is_none_or(|&passes| passes == u8::MAX),
    };
    decode_damaged(codestream.clone(), damage);
    let decoded = decode(&codestream, None);
    assert!(decoded.is_some() || !whole, "the whole codestream decodes");
    if let Some(decoded) = &decoded {
        assert_eq!(decoded.components.len(), native.len());
    }
    let components = decoded.iter().flat_map(|decoded| &decoded.components);
    for (index, (component, (_, plane))) in components.zip(&native).enumerate() {
        assert_eq!(component.samples.len(), plane.len(), "component {index}");
        let described = &described[index];
        let bent = matches!(described.point, Point::Table(..) | Point::Gamma(..));
        if whole && described.step.is_none() && !bent {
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
        let [single, first] = [single, first].map(|decoded| {
            let components = decoded.map(|decoded| decoded.components)?;
            Some(components.into_iter().map(|component| component.samples))
        });
        assert_eq!(single.is_some(), first.is_some());
        if let (Some(single), Some(first)) = (single, first) {
            assert!(single.eq(first), "the first {count} layers");
        }
    }
});
