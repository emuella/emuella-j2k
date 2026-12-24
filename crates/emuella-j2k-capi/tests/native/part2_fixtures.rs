// Encodes with the extensions of ISO/IEC 15444-2, each by itself, several
// together, and some that an encode refuses. They are described here once, and
// every adapter's tests repeat them from this description: the Rust tests of the
// C ABI and of the command, the native C tests for some, and those of Python and
// WebAssembly from the JSON that `support/part2_answers.rs` of
// `emuella-j2k-test-support` makes of them. Every number was chosen for these
// tests.

use emuella_j2k::GeneralEncodeSplit as Part2Split;

/// Numbers in the type that a codestream holds them in.
#[derive(Clone, Debug)]
pub enum Part2Numbers {
    Unsigned8(Vec<u8>),
    Signed16(Vec<i16>),
    Signed32(Vec<i32>),
    Float32(Vec<f32>),
    Float64(Vec<f64>),
}

impl Part2Numbers {
    pub fn dc_offsets(&self) -> emuella_j2k::GeneralEncodeDcOffsets<'_> {
        use emuella_j2k::GeneralEncodeDcOffsets as Offsets;
        match self {
            Self::Unsigned8(values) => Offsets::Unsigned8(values),
            Self::Signed16(values) => Offsets::Signed16(values),
            Self::Signed32(_) => unreachable!("no fixture has DC offsets of this type"),
            Self::Float32(values) => Offsets::Float32(values),
            Self::Float64(values) => Offsets::Float64(values),
        }
    }

    pub fn array(&self) -> emuella_j2k::GeneralEncodeArray<'_> {
        use emuella_j2k::GeneralEncodeArray as Array;
        match self {
            Self::Unsigned8(_) => unreachable!("no fixture has an array of this type"),
            Self::Signed16(values) => Array::Signed16(values),
            Self::Signed32(values) => Array::Signed32(values),
            Self::Float32(values) => Array::Float32(values),
            Self::Float64(values) => Array::Float64(values),
        }
    }
}

#[derive(Clone, Debug, Default)]
pub enum Part2Point {
    #[default]
    None,
    Gamma([u32; 5], u8),
    Table {
        range: (u32, u32),
        precision: u8,
        values: Vec<u32>,
        coded_bits: u8,
        coded_signed: bool,
    },
    SignMagnitude,
}

#[derive(Clone, Debug, Default)]
pub enum Part2Deadzone {
    #[default]
    Standard,
    Derived(i16),
    Expounded(Vec<i16>),
}

#[derive(Clone, Debug, Default)]
pub struct Part2Splits {
    pub splits: Vec<Part2Split>,
    pub depths: Vec<u8>,
    pub structure: Vec<Part2Split>,
}

impl Part2Splits {
    pub fn decomposition(&self) -> emuella_j2k::GeneralEncodeDecomposition<'_> {
        emuella_j2k::GeneralEncodeDecomposition::new(&self.splits)
            .with_sub_levels(&self.depths, &self.structure)
    }
}

/// A kernel by whether it starts at odd positions.
#[derive(Clone, Debug)]
pub enum Part2Kernel {
    /// Steps of an exponent, a residue and coefficients.
    Reversible(bool, Vec<(u8, i16, Vec<i16>)>),
    /// A scale, and steps of coefficients.
    Irreversible(bool, f64, Vec<Vec<f64>>),
}

/// The extensions of one component.
#[derive(Clone, Debug, Default)]
pub struct Part2Own {
    pub point: Part2Point,
    pub deadzone: Part2Deadzone,
    pub trellis: bool,
    pub decomposition: Option<Part2Splits>,
    pub kernel: Option<Part2Kernel>,
}

#[derive(Clone, Debug)]
pub struct Part2Collection {
    pub inputs: Vec<u16>,
    pub outputs: Vec<u16>,
    pub array: Option<Part2Numbers>,
    pub offsets: Option<Part2Numbers>,
}

#[derive(Clone, Debug, Default)]
pub struct Part2Parameters {
    pub dc_offsets: Option<Part2Numbers>,
    pub components: Vec<Part2Own>,
    pub stages: Vec<Vec<Part2Collection>>,
    /// 2 to 4, or 0 for the place of Part 1.
    pub bypass_start: u8,
}

impl Part2Parameters {
    /// Call `operation` with the facade's description.
    pub fn with<R>(&self, operation: impl FnOnce(emuella_j2k::GeneralEncodePart2<'_>) -> R) -> R {
        use emuella_j2k as j2k;
        let rounded: Vec<Vec<_>> = (self.components.iter())
            .map(|own| match &own.kernel {
                Some(Part2Kernel::Reversible(_, steps)) => (steps.iter())
                    .map(|(exponent, residue, coefficients)| {
                        j2k::GeneralEncodeReversibleStep::new(*exponent, *residue, coefficients)
                    })
                    .collect(),
                _ => Vec::new(),
            })
            .collect();
        let real: Vec<Vec<&[f64]>> = (self.components.iter())
            .map(|own| match &own.kernel {
                Some(Part2Kernel::Irreversible(_, _, steps)) => {
                    steps.iter().map(Vec::as_slice).collect()
                }
                _ => Vec::new(),
            })
            .collect();
        let components: Vec<_> = (self.components.iter().zip(rounded.iter().zip(&real)))
            .map(|(own, (rounded, real))| {
                let mut component = j2k::GeneralEncodePart2Component::default()
                    .with_trellis(own.trellis)
                    .with_point_transform(match &own.point {
                        Part2Point::None => j2k::GeneralEncodePointTransform::None,
                        Part2Point::Gamma(parameters, bits) => {
                            j2k::GeneralEncodePointTransform::Gamma(j2k::GeneralEncodeGamma::new(
                                *parameters,
                                *bits,
                            ))
                        }
                        Part2Point::Table {
                            range: (minimum, maximum),
                            precision,
                            values,
                            coded_bits,
                            coded_signed,
                        } => j2k::GeneralEncodePointTransform::Table(
                            j2k::GeneralEncodePointTable::new(*precision, values, *coded_bits)
                                .with_range(*minimum, *maximum)
                                .with_coded_signed(*coded_signed),
                        ),
                        Part2Point::SignMagnitude => {
                            j2k::GeneralEncodePointTransform::SignMagnitude
                        }
                    })
                    .with_deadzone(match &own.deadzone {
                        Part2Deadzone::Standard => j2k::GeneralEncodeDeadzone::Standard,
                        Part2Deadzone::Derived(one) => j2k::GeneralEncodeDeadzone::Derived(*one),
                        Part2Deadzone::Expounded(all) => j2k::GeneralEncodeDeadzone::Expounded(all),
                    });
                if let Some(splits) = &own.decomposition {
                    component = component.with_decomposition(splits.decomposition());
                }
                match &own.kernel {
                    None => component,
                    Some(Part2Kernel::Reversible(odd, _)) => {
                        component.with_kernel(j2k::GeneralEncodeKernel::Reversible(
                            j2k::GeneralEncodeReversibleKernel::new(*odd, rounded),
                        ))
                    }
                    Some(Part2Kernel::Irreversible(odd, scale, _)) => {
                        component.with_kernel(j2k::GeneralEncodeKernel::Irreversible(
                            j2k::GeneralEncodeIrreversibleKernel::new(*odd, *scale, real),
                        ))
                    }
                }
            })
            .collect();
        let collections: Vec<Vec<_>> = (self.stages.iter())
            .map(|stage| {
                (stage.iter())
                    .map(|own| {
                        let mut collection =
                            j2k::GeneralEncodeComponentCollection::new(&own.inputs, &own.outputs);
                        if let Some(array) = &own.array {
                            collection = collection.with_array(array.array());
                        }
                        if let Some(offsets) = &own.offsets {
                            collection = collection.with_offsets(offsets.array());
                        }
                        collection
                    })
                    .collect()
            })
            .collect();
        let stages: Vec<_> = (collections.iter())
            .map(|collections| j2k::GeneralEncodeComponentStage::new(collections))
            .collect();
        let mut part2 = j2k::GeneralEncodePart2::default()
            .with_components(&components)
            .with_component_stages(&stages);
        if let Some(offsets) = &self.dc_offsets {
            part2 = part2.with_dc_offsets(offsets.dc_offsets());
        }
        operation(match self.bypass_start {
            2 => part2.with_bypass_start(j2k::GeneralEncodeBypassStart::SecondBitplane),
            3 => part2.with_bypass_start(j2k::GeneralEncodeBypassStart::ThirdBitplane),
            4 => part2.with_bypass_start(j2k::GeneralEncodeBypassStart::FourthBitplane),
            _ => part2,
        })
    }
}

/// How a component is quantised, each step as its exponent and mantissa.
#[derive(Clone, Debug)]
pub enum Part2Steps {
    Reversible,
    Derived(u8, u16),
    Expounded(Vec<(u8, u16)>),
}

/// One component of an image, of packed little-endian samples of one or two
/// bytes.
#[derive(Clone, Debug)]
pub struct Part2Plane {
    pub bits: u8,
    pub signed: bool,
    pub samples: Vec<u8>,
    pub steps: Part2Steps,
}

/// An encode. Its image has one sample of each component for each point.
#[derive(Clone, Debug)]
pub struct Part2Case {
    pub name: &'static str,
    pub width: u32,
    pub height: u32,
    pub planes: Vec<Part2Plane>,
    pub levels: u8,
    /// The code-blocks bypass the arithmetic coder.
    pub bypass: bool,
    /// The code-blocks are coded as in Part 15.
    pub high_throughput: bool,
    pub component_transform: bool,
    pub tile: Option<(u32, u32)>,
    /// Quality layers by their coding passes, or one layer of everything.
    pub passes: Option<Vec<u8>>,
    pub part2: Part2Parameters,
}

impl Part2Case {
    fn new(name: &'static str, planes: Vec<Part2Plane>, part2: Part2Parameters) -> Self {
        Self {
            name,
            width: PART2_WIDTH,
            height: PART2_HEIGHT,
            planes,
            levels: 2,
            bypass: false,
            high_throughput: false,
            component_transform: false,
            tile: None,
            passes: None,
            part2,
        }
    }

    fn row_bytes(&self, plane: &Part2Plane) -> usize {
        self.width as usize * usize::from(plane.bits.div_ceil(8))
    }

    /// Call `operation` with the image, the options and the markers of the
    /// facade.
    pub fn with<R>(
        &self,
        operation: impl FnOnce(
            &emuella_j2k::GeneralEncodeImage<'_>,
            &emuella_j2k::GeneralEncodeOptions,
            &emuella_j2k::GeneralEncodeMarkers<'_>,
        ) -> R,
    ) -> R {
        use emuella_j2k as j2k;
        let step = |(exponent, mantissa)| j2k::GeneralEncodeStep::new(exponent, mantissa).unwrap();
        let steps: Vec<Vec<_>> = (self.planes.iter())
            .map(|plane| match &plane.steps {
                Part2Steps::Expounded(steps) => steps.iter().copied().map(step).collect(),
                _ => Vec::new(),
            })
            .collect();
        let components: Vec<_> = (self.planes.iter().zip(&steps))
            .map(|(plane, steps)| {
                let row = self.row_bytes(plane);
                j2k::GeneralEncodeComponent::new(plane.bits, plane.signed, &plane.samples, row)
                    .with_quantization(match plane.steps {
                        Part2Steps::Reversible => j2k::GeneralEncodeQuantization::Reversible,
                        Part2Steps::Derived(exponent, mantissa) => {
                            j2k::GeneralEncodeQuantization::ScalarDerived(step((exponent, mantissa)))
                        }
                        Part2Steps::Expounded(_) => {
                            j2k::GeneralEncodeQuantization::ScalarExpounded(steps)
                        }
                    })
            })
            .collect();
        let mut options = j2k::GeneralEncodeOptions::default()
            .with_decomposition_levels(self.levels)
            .with_component_transform(self.component_transform);
        if self.bypass {
            options = options.with_code_block_style(j2k::GeneralEncodeCodeBlockStyle::BYPASS);
        }
        if self.high_throughput {
            options = options.with_block_coder(j2k::GeneralEncodeBlockCoder::HighThroughput(
                j2k::GeneralEncodeHtPasses::Cleanup,
            ));
        }
        if let Some((width, height)) = self.tile {
            options = options.with_tile_size(width, height);
        }
        self.part2.with(|part2| {
            let mut markers = j2k::GeneralEncodeMarkers::default().with_part2(part2);
            if let Some(passes) = &self.passes {
                markers = markers.with_quality_layers(j2k::GeneralEncodeLayers::Passes(passes));
            }
            operation(
                &j2k::GeneralEncodeImage::new(self.width, self.height, &components),
                &options,
                &markers,
            )
        })
    }

    /// The facade's codestream.
    pub fn encode(&self) -> Result<Vec<u8>, emuella_j2k::J2kError> {
        self.with(|image, options, markers| {
            let control = emuella_j2k::GeneralEncodeControl::default();
            emuella_j2k::encode_general_with(image, options, markers, &control)
        })
    }
}

pub const PART2_WIDTH: u32 = 31;
pub const PART2_HEIGHT: u32 = 26;

/// The sample of component `c` at column `x` and row `y`: a slope of its own
/// with a ripple on it. Components of one image are alike, for the arrays to
/// have something to do. `part2_sample` in `encode_part2.h` is the same.
pub fn part2_sample(c: u32, x: u32, y: u32, bits: u8, signed: bool) -> i32 {
    let range = 1_u32 << bits;
    let value = (x * (5 + c) + y * 3 + (x * y + c * 7) % 11) * range / 512 % range;
    value as i32 - if signed { 1 << (bits - 1) } else { 0 }
}

/// Component `c` without quantisation.
pub fn part2_plane(c: u32, bits: u8, signed: bool) -> Part2Plane {
    let samples = (0..PART2_HEIGHT)
        .flat_map(|y| (0..PART2_WIDTH).map(move |x| part2_sample(c, x, y, bits, signed)))
        .flat_map(|value| value.to_le_bytes().into_iter().take(usize::from(bits.div_ceil(8))))
        .collect();
    Part2Plane {
        bits,
        signed,
        samples,
        steps: Part2Steps::Reversible,
    }
}

fn part2_quantised(plane: Part2Plane, exponent: u8, mantissa: u16) -> Part2Plane {
    Part2Plane {
        steps: Part2Steps::Derived(exponent, mantissa),
        ..plane
    }
}

/// A kernel with the scale that its steps give the low-pass band, as an encode
/// asks for.
fn part2_real_kernel(starts_odd: bool, steps: Vec<Vec<f64>>) -> Part2Kernel {
    let mut gains = [1.0, 1.0];
    for (index, step) in steps.iter().enumerate() {
        let changes = usize::from(starts_odd ^ ((steps.len() - 1 - index) % 2 == 1));
        gains[changes] += 2.0 * step.iter().sum::<f64>() * gains[1 - changes];
    }
    Part2Kernel::Irreversible(starts_odd, gains[0], steps)
}

fn part2_own(own: Part2Own) -> Part2Parameters {
    Part2Parameters {
        components: vec![own],
        ..Default::default()
    }
}

fn part2_collection(
    inputs: &[u16],
    outputs: &[u16],
    array: Option<Part2Numbers>,
    offsets: Option<Part2Numbers>,
) -> Part2Collection {
    Part2Collection {
        inputs: inputs.to_vec(),
        outputs: outputs.to_vec(),
        array,
        offsets,
    }
}

fn part2_stages(stages: Vec<Vec<Part2Collection>>) -> Part2Parameters {
    Part2Parameters {
        stages,
        ..Default::default()
    }
}

/// Splits below the first ones: two levels, the finest split along its rows and
/// its detail once more, the next in both directions with one of its parts
/// split along its columns.
fn part2_splits() -> Part2Splits {
    use Part2Split::{Both, Horizontal, None as Whole, Vertical};
    Part2Splits {
        splits: vec![Horizontal, Both],
        depths: vec![2],
        structure: vec![Vertical, Whole, Both, Vertical],
    }
}

/// Every extension by itself, in each of its forms.
pub fn part2_alone() -> Vec<Part2Case> {
    use Part2Numbers as Numbers;
    use Part2Split::{Both, Horizontal, Vertical};
    let gray = || part2_plane(0, 8, false);
    let fine = || part2_quantised(gray(), 10, 0);
    let three = || (0..3).map(|c| part2_plane(c, 8, false)).collect::<Vec<_>>();
    // Steps under stages are relative to depths that the stages say.
    let staged = || (three().into_iter()).map(|plane| part2_quantised(plane, 13, 64));
    let offsets = |numbers| Part2Parameters {
        dc_offsets: Some(numbers),
        ..Default::default()
    };
    let point = |point| {
        part2_own(Part2Own {
            point,
            ..Default::default()
        })
    };
    let deadzone = |deadzone| {
        part2_own(Part2Own {
            deadzone,
            ..Default::default()
        })
    };
    let divided = |splits| {
        part2_own(Part2Own {
            decomposition: Some(splits),
            ..Default::default()
        })
    };
    let kernel = |kernel| {
        part2_own(Part2Own {
            kernel: Some(kernel),
            ..Default::default()
        })
    };
    let bypassed = |name, bypass_start| Part2Case {
        bypass: true,
        ..Part2Case::new(
            name,
            vec![gray()],
            Part2Parameters {
                bypass_start,
                ..Default::default()
            },
        )
    };
    let middle = 128.0;
    vec![
        Part2Case::new(
            "dc-unsigned-8",
            three(),
            offsets(Numbers::Unsigned8(vec![90, 0, 255])),
        ),
        Part2Case::new(
            "dc-signed-16",
            vec![part2_plane(0, 12, true), gray()],
            offsets(Numbers::Signed16(vec![-300, 77])),
        ),
        Part2Case::new(
            "dc-float-32",
            vec![fine()],
            offsets(Numbers::Float32(vec![100.375])),
        ),
        Part2Case::new(
            "dc-float-64",
            vec![fine(), gray()],
            offsets(Numbers::Float64(vec![0.1, 64.0])),
        ),
        Part2Case::new(
            "gamma",
            vec![part2_plane(0, 10, false)],
            // A square root above a straight piece, over the scale of 65535.
            point(Part2Point::Gamma([131_070, 32_768, 3_000, 65_535, 0], 12)),
        ),
        Part2Case::new(
            "table",
            vec![part2_plane(0, 9, false)],
            point(Part2Point::Table {
                range: (0, u32::MAX),
                precision: 9,
                values: vec![0, 100, 300, 511],
                coded_bits: 11,
                coded_signed: false,
            }),
        ),
        Part2Case::new(
            "table-range-signed",
            vec![part2_plane(0, 8, true)],
            point(Part2Point::Table {
                range: (1 << 28, 15 << 28),
                precision: 32,
                values: vec![0, 1 << 30, u32::MAX],
                coded_bits: 10,
                coded_signed: true,
            }),
        ),
        Part2Case::new(
            "sign-magnitude",
            vec![part2_plane(0, 8, true)],
            point(Part2Point::SignMagnitude),
        ),
        Part2Case::new(
            "deadzone-derived",
            vec![part2_quantised(gray(), 8, 512)],
            deadzone(Part2Deadzone::Derived(-9_000)),
        ),
        Part2Case::new(
            "deadzone-expounded",
            vec![Part2Plane {
                steps: Part2Steps::Expounded((0..7).map(|band| (8 + band % 3, 64)).collect()),
                ..gray()
            }],
            deadzone(Part2Deadzone::Expounded(vec![
                0, 5_000, -5_000, 20_000, 32_767, -32_768, 1,
            ])),
        ),
        Part2Case::new(
            "trellis",
            vec![part2_quantised(gray(), 8, 100)],
            part2_own(Part2Own {
                trellis: true,
                ..Default::default()
            }),
        ),
        Part2Case::new(
            "first-splits",
            vec![gray()],
            divided(Part2Splits {
                splits: vec![Vertical, Horizontal],
                ..Default::default()
            }),
        ),
        Part2Case::new(
            "every-split-twice",
            vec![gray()],
            divided(Part2Splits {
                splits: vec![Both, Both],
                depths: vec![2, 1],
                ..Default::default()
            }),
        ),
        Part2Case::new("structure", vec![gray()], divided(part2_splits())),
        Part2Case::new(
            "reversible-kernel",
            vec![gray()],
            kernel(Part2Kernel::Reversible(
                false,
                vec![(4, 7, vec![-11, 3]), (3, 3, vec![2, 1])],
            )),
        ),
        Part2Case::new(
            "irreversible-kernel",
            vec![fine()],
            kernel(part2_real_kernel(
                true,
                vec![vec![-0.4375], vec![0.3125], vec![0.0625, -0.0625]],
            )),
        ),
        Part2Case::new(
            "irreversible-kernel-64",
            vec![fine()],
            kernel(part2_real_kernel(false, vec![vec![-0.6], vec![0.3]])),
        ),
        Part2Case::new(
            "stage-signed-16",
            staged().collect(),
            part2_stages(vec![vec![part2_collection(
                &[0, 1, 2],
                &[0, 1, 2],
                Some(Numbers::Signed16(vec![1, 1, 0, 1, -1, 0, 0, 1, 1])),
                Some(Numbers::Signed16(vec![128, 100, 130])),
            )]]),
        ),
        Part2Case::new(
            "stage-signed-32",
            staged().collect(),
            part2_stages(vec![vec![part2_collection(
                &[2, 0, 1],
                &[0, 1, 2],
                Some(Numbers::Signed32(vec![2, 1, 0, 0, 1, 0, 0, 0, 1])),
                Some(Numbers::Signed32(vec![128; 3])),
            )]]),
        ),
        Part2Case::new(
            "stage-float-32-fewer",
            staged().collect(),
            part2_stages(vec![vec![part2_collection(
                &[0, 1],
                &[0, 1, 2],
                Some(Numbers::Float32(vec![0.75, 0.5, 0.75, 0.0, 0.75, -0.5])),
                Some(Numbers::Float32(vec![middle; 3])),
            )]]),
        ),
        Part2Case::new(
            "stage-float-64",
            staged().collect(),
            part2_stages(vec![vec![
                part2_collection(
                    &[0, 1],
                    &[1, 0],
                    Some(Numbers::Float64(vec![0.8, 0.6, -0.6, 0.8])),
                    Some(Numbers::Float64(vec![f64::from(middle); 2])),
                ),
                part2_collection(&[2], &[2], None, Some(Numbers::Float64(vec![101.7]))),
            ]]),
        ),
        Part2Case::new(
            "two-stages",
            staged().collect(),
            part2_stages(vec![
                vec![
                    part2_collection(
                        &[0, 2],
                        &[0, 1],
                        Some(Numbers::Float32(vec![1.0, 0.25, -0.25, 1.0])),
                        None,
                    ),
                    part2_collection(&[1], &[2], None, None),
                ],
                vec![part2_collection(
                    &[2, 1, 0],
                    &[0, 1, 2],
                    None,
                    Some(Numbers::Float32(vec![middle; 3])),
                )],
            ]),
        ),
        bypassed("bypass-start-2", 2),
        bypassed("bypass-start-3", 3),
        bypassed("bypass-start-4", 4),
    ]
}

/// Several extensions at once, which together are all of them.
pub fn part2_together() -> Vec<Part2Case> {
    use Part2Numbers as Numbers;
    let splits = || Some(part2_splits());
    let bands = part2_splits().decomposition().sub_band_gains().unwrap().len() as u8;
    let table = |bits: u8| Part2Point::Table {
        range: (0, u32::MAX),
        precision: bits,
        values: vec![0, (1 << bits) - 1],
        coded_bits: bits + 2,
        coded_signed: false,
    };
    let steps = |plane, first: u8| Part2Plane {
        steps: Part2Steps::Expounded((0..bands).map(|band| (first + band % 2, 300)).collect()),
        ..plane
    };
    let real = || Some(part2_real_kernel(false, vec![vec![-0.625], vec![0.375]]));
    vec![
        Part2Case {
            bypass: true,
            tile: Some((20, 17)),
            component_transform: true,
            passes: Some(vec![4, 9, 255]),
            ..Part2Case::new(
                "together-reversible",
                (0..3).map(|c| part2_plane(c, 8, false)).collect(),
                Part2Parameters {
                    dc_offsets: Some(Numbers::Signed16(vec![500, 450, 400])),
                    components: (0..3)
                        .map(|_| Part2Own {
                            point: table(8),
                            decomposition: splits(),
                            kernel: Some(Part2Kernel::Reversible(
                                true,
                                vec![(2, 1, vec![-3, 1]), (3, 2, vec![1, 1]), (4, 5, vec![1, -1])],
                            )),
                            ..Default::default()
                        })
                        .collect(),
                    bypass_start: 3,
                    ..Default::default()
                },
            )
        },
        Part2Case {
            bypass: true,
            ..Part2Case::new(
                "together-staged",
                vec![
                    steps(part2_plane(0, 8, false), 13),
                    steps(part2_plane(1, 8, false), 13),
                    part2_quantised(part2_plane(2, 8, true), 12, 5),
                ],
                Part2Parameters {
                    components: vec![
                        Part2Own {
                            point: table(8),
                            deadzone: Part2Deadzone::Expounded(vec![4_000; bands.into()]),
                            decomposition: splits(),
                            kernel: real(),
                            ..Default::default()
                        },
                        Part2Own {
                            trellis: true,
                            decomposition: splits(),
                            ..Default::default()
                        },
                        Part2Own {
                            point: Part2Point::SignMagnitude,
                            deadzone: Part2Deadzone::Derived(-1_234),
                            kernel: real(),
                            ..Default::default()
                        },
                    ],
                    stages: vec![vec![
                        part2_collection(
                            &[0, 1],
                            &[0, 1],
                            Some(Numbers::Float64(vec![1.0, 0.5, 0.5, -1.0])),
                            Some(Numbers::Float32(vec![512.0, 128.0])),
                        ),
                        part2_collection(&[2], &[2], None, None),
                    ]],
                    bypass_start: 2,
                    ..Default::default()
                },
            )
        },
        Part2Case {
            high_throughput: true,
            ..Part2Case::new(
                "together-high-throughput",
                vec![
                    part2_quantised(part2_plane(0, 8, false), 9, 1),
                    steps(part2_plane(1, 10, false), 11),
                ],
                Part2Parameters {
                    dc_offsets: Some(Numbers::Float64(vec![200.5, 300.25])),
                    components: vec![
                        Part2Own {
                            point: Part2Point::Gamma([98_302, 65_535, 0, 65_535, 0], 9),
                            trellis: true,
                            kernel: real(),
                            ..Default::default()
                        },
                        Part2Own {
                            decomposition: splits(),
                            ..Default::default()
                        },
                    ],
                    ..Default::default()
                },
            )
        },
    ]
}

/// Encodes that are refused, each with a part of what the refusal says.
#[allow(clippy::too_many_lines, reason = "a list of refusals")]
pub fn part2_refused() -> Vec<(Part2Case, &'static str)> {
    use Part2Numbers as Numbers;
    use Part2Split::{Both, Horizontal, None as Whole};
    fn case(name: &'static str, quantised: bool, own: Part2Own) -> Part2Case {
        let mut plane = part2_plane(0, 8, false);
        if quantised {
            plane = part2_quantised(plane, 9, 0);
        }
        Part2Case::new(name, vec![plane], part2_own(own))
    }
    fn point(name: &'static str, point: Part2Point) -> Part2Case {
        let own = Part2Own {
            point,
            ..Default::default()
        };
        case(name, false, own)
    }
    fn table(name: &'static str, precision: u8, values: &[u32], coded_bits: u8) -> Part2Case {
        let values = values.to_vec();
        let table = Part2Point::Table {
            range: (0, u32::MAX),
            precision,
            values,
            coded_bits,
            coded_signed: false,
        };
        point(name, table)
    }
    fn deadzone(name: &'static str, quantised: bool, deadzone: Part2Deadzone) -> Part2Case {
        let own = Part2Own {
            deadzone,
            ..Default::default()
        };
        case(name, quantised, own)
    }
    fn splits(name: &'static str, splits: &[Part2Split], depths: &[u8], more: &[Part2Split]) -> Part2Case {
        let decomposition = Some(Part2Splits {
            splits: splits.to_vec(),
            depths: depths.to_vec(),
            structure: more.to_vec(),
        });
        let own = Part2Own {
            decomposition,
            ..Default::default()
        };
        case(name, false, own)
    }
    fn kernel(name: &'static str, quantised: bool, kernel: Part2Kernel) -> Part2Case {
        let own = Part2Own {
            kernel: Some(kernel),
            ..Default::default()
        };
        case(name, quantised, own)
    }
    fn planes() -> Vec<Part2Plane> {
        (0..3)
            .map(|c| part2_quantised(part2_plane(c, 8, false), 10, 0))
            .collect()
    }
    fn stages(name: &'static str, stages: Vec<Vec<Part2Collection>>) -> Part2Case {
        Part2Case::new(name, planes(), part2_stages(stages))
    }
    fn offsets(name: &'static str, quantised: bool, numbers: Numbers) -> Part2Case {
        let part2 = Part2Parameters {
            dc_offsets: Some(numbers),
            ..Default::default()
        };
        Part2Case {
            part2,
            ..case(name, quantised, Part2Own::default())
        }
    }
    let one = |inputs: &[u16], outputs: &[u16]| part2_collection(inputs, outputs, None, None);
    let whole = |array, offsets| {
        vec![vec![part2_collection(&[0, 1, 2], &[0, 1, 2], array, offsets)]]
    };
    let mut started = case("bypass-start-alone", false, Part2Own::default());
    started.part2 = Part2Parameters {
        bypass_start: 2,
        ..Default::default()
    };
    let mut own_missing = stages("own-missing", Vec::new());
    own_missing.part2.components = vec![Part2Own::default(); 2];
    let mut transformed = stages("stage-and-transform", whole(None, None));
    transformed.component_transform = true;
    // The stage makes three components of the two that are coded.
    let kept = Numbers::Float32(vec![0.5, 0.25, 0.75, -0.5, 0.625, 0.25]);
    let kept = part2_collection(&[0, 1], &[0, 1, 2], Some(kept), None);
    let mut absent = stages("own-uncoded", vec![vec![kept]]);
    absent.part2.components = vec![Part2Own::default(); 3];
    absent.part2.components[2].trellis = true;
    let mut offset = stages("stage-and-dc-offsets", whole(None, None));
    offset.part2.dc_offsets = Some(Numbers::Unsigned8(vec![1, 2, 3]));
    let mut reversible = stages(
        "stage-reversible",
        whole(
            Some(Numbers::Float32(vec![1.0, 0.5, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0])),
            None,
        ),
    );
    for plane in &mut reversible.planes {
        plane.steps = Part2Steps::Reversible;
    }
    let mut signed_gamma = point("gamma-signed", Part2Point::Gamma([65_535, 65_535, 0, 65_535, 0], 8));
    signed_gamma.planes[0].signed = true;
    vec![
        (own_missing, "for every component or for none"),
        (absent, "and none of this index"),
        (offsets("dc-count", false, Numbers::Unsigned8(vec![1, 2])), "a DC offset for each component"),
        (offsets("dc-nan", true, Numbers::Float32(vec![f32::NAN])), "a DC offset must be finite"),
        (offsets("dc-infinite", true, Numbers::Float64(vec![f64::NEG_INFINITY])), "a DC offset must be finite"),
        (offsets("dc-fraction", false, Numbers::Float32(vec![0.5])), "must be whole without quantisation"),
        (offsets("dc-far", true, Numbers::Float64(vec![1e300])), "beyond 27 bits"),
        (signed_gamma, "a gamma of signed components"),
        (point("gamma-wide", Part2Point::Gamma([1 << 24, 1, 0, 1, 0], 8)), "24 bits"),
        (point("gamma-zero", Part2Point::Gamma([0, 1, 0, 1, 0], 8)), "must not be zero"),
        (point("gamma-coded-bits", Part2Point::Gamma([1, 1, 0, 1, 0], 28)), "1 to 27 bits"),
        (table("table-coded-bits", 8, &[0, 255], 0), "1 to 27 bits"),
        (table("table-precision", 33, &[0, 255], 8), "entries of 1 to 32 bits"),
        (table("table-short", 8, &[0], 8), "2 to 8192 entries"),
        (table("table-long", 8, &[0; 8_193], 16), "2 to 8192 entries"),
        (table("table-crowded", 8, &[0, 1, 2], 1), "more entries than there are coded values"),
        (table("table-entry", 8, &[0, 256], 8), "exceeds its precision"),
        (table("table-falls", 8, &[9, 3], 8), "must not fall"),
        (
            point(
                "table-range",
                Part2Point::Table {
                    range: (5, 5),
                    precision: 8,
                    values: vec![0, 255],
                    coded_bits: 8,
                    coded_signed: false,
                },
            ),
            "must end above where it starts",
        ),
        (deadzone("deadzone-reversible", false, Part2Deadzone::Derived(1)), "a deadzone adjustment needs quantisation"),
        (deadzone("deadzone-count", true, Part2Deadzone::Expounded(vec![1; 6])), "for every sub-band"),
        (deadzone("deadzone-derived-steps", true, Part2Deadzone::Expounded(vec![1; 7])), "need expounded steps"),
        (
            case("trellis-reversible", false, Part2Own { trellis: true, ..Default::default() }),
            "a trellis needs quantisation",
        ),
        (
            case(
                "trellis-and-deadzone",
                true,
                Part2Own {
                    trellis: true,
                    deadzone: Part2Deadzone::Derived(100),
                    ..Default::default()
                },
            ),
            "a trellis has no deadzone",
        ),
        (splits("splits-short", &[Both], &[], &[]), "one first split for each"),
        (splits("splits-none", &[Both, Whole], &[], &[]), "divides something"),
        (splits("splits-many", &[Both; 33], &[], &[]), "at most 32 decomposition levels"),
        (splits("depths-many", &[Both; 2], &[1; 3], &[]), "more depths than decomposition levels"),
        (splits("depths-zero", &[Both; 2], &[0], &[]), "one to three times"),
        (splits("depths-four", &[Both; 2], &[4], &[]), "one to three times"),
        (splits("structure-over", &[Both, Horizontal], &[2], &[Both; 9]), "more splits than"),
        (splits("structure-short", &[Both; 2], &[3], &[Both]), "ends inside a decomposition level"),
        (splits("structure-long", &[Both; 2], &[3], &[Whole; 256]), "at most 255 splits"),
        (kernel("kernel-quantised", true, Part2Kernel::Reversible(false, vec![(4, 7, vec![-11, 3]), (3, 3, vec![2, 1])])), "a reversible kernel goes without quantisation"),
        (kernel("kernel-reversible", false, part2_real_kernel(false, vec![vec![0.3125, -0.6875]])), "a reversible kernel goes without quantisation"),
        (kernel("kernel-gain", false, Part2Kernel::Reversible(false, vec![(1, 0, vec![1])])), "do not give the low-pass band the gain"),
        (kernel("kernel-scale", true, Part2Kernel::Irreversible(false, 3.0, vec![vec![-0.4375], vec![0.3125]])), "do not give the low-pass band the gain"),
        (kernel("kernel-scale-zero", true, Part2Kernel::Irreversible(false, 0.0, vec![vec![-0.4375]])), "must not be zero"),
        (kernel("kernel-nan", true, Part2Kernel::Irreversible(false, 1.0, vec![vec![f64::NAN]])), "must be finite"),
        (kernel("kernel-long", true, Part2Kernel::Irreversible(false, 1.0, vec![vec![0.0; 64]])), "64 lifting steps and coefficients"),
        (transformed, "take the place of the component transform"),
        (offset, "offsets of their own"),
        (reversible, "need the irreversible transform"),
        (stages("stage-empty", vec![vec![]]), "a stage needs a component collection"),
        (stages("collection-empty", vec![vec![one(&[], &[0])]]), "needs an input and an output"),
        (stages("array-count", whole(Some(Numbers::Signed16(vec![1; 8])), None)), "an element for each input of each output"),
        (stages("offsets-count", whole(None, Some(Numbers::Signed32(vec![1; 2])))), "an offset for each output"),
        (stages("array-infinite", whole(Some(Numbers::Float32(vec![f32::INFINITY; 9])), None)), "must be finite"),
        (stages("offsets-nan", whole(None, Some(Numbers::Float64(vec![f64::NAN; 3])))), "must be finite"),
        (stages("array-singular", whole(Some(Numbers::Signed16(vec![1; 9])), None)), "so they have no inverse"),
        (stages("input-missing", vec![vec![one(&[0, 2], &[0, 1])]]), "must go into a collection"),
        (stages("output-missing", vec![vec![one(&[0, 1], &[0, 1])]]), "must make every component"),
        (stages("output-beyond", vec![vec![one(&[0, 1, 2], &[0, 1, 3])]]), "the image does not have"),
        (stages("output-twice", vec![vec![one(&[0, 1, 2], &[0, 1, 1])]]), "must not make the same component"),
        (stages("input-far", vec![vec![one(&[16_384], &[0])]]), "at most 16384 components"),
        (started, "no component has code-blocks with a bypass"),
    ]
}

/// A JPX file of one codestream of this encoder with extensions of Part 2, whose
/// image is `case`'s. The file states the depths of the image, for not every
/// codestream does.
pub fn part2_jpx(case: &Part2Case) -> emuella_j2k::JpxContents<'static> {
    use emuella_j2k as j2k;
    let color = match case.planes.len() {
        1 | 2 => 17,
        _ => 16,
    };
    let source = j2k::JpxCodestreamSource::new(case.encode().unwrap());
    let mut contents = j2k::JpxContents::new(vec![source], j2k::JpxColorSpecification::enumerated(color));
    let formats: Vec<_> = (case.planes.iter())
        .map(|plane| j2k::JpxSampleFormat::new(plane.bits, plane.signed))
        .collect();
    let one = (formats.iter().all(|format| *format == formats[0])).then(|| formats[0]);
    let count = case.planes.len() as u16;
    let header = &mut contents.default_codestream_header;
    header.image = Some(j2k::JpxImageHeader::new(case.width, case.height, count, one));
    header.component_formats = one.is_none().then_some(formats);
    if count == 2 {
        // The second channel says how opaque the first is.
        contents.default_layer_header.channel_definitions = Some(vec![
            j2k::JpxChannelDefinition::new(0, 0, 1),
            j2k::JpxChannelDefinition::new(1, 1, 0),
        ]);
    }
    contents
}
