//! Encodes with the extensions of ISO/IEC 15444-2, as the facade answers them.
//!
//! Every adapter asks for the same ones in its own words, under the same
//! names, and has to give the same bytes or the same refusal. The numbers are
//! this project's own.

use emuella_j2k_core::{
    GeneralEncodeArray, GeneralEncodeBlockCoder, GeneralEncodeBypassStart,
    GeneralEncodeCodeBlockStyle, GeneralEncodeComponent, GeneralEncodeComponentCollection,
    GeneralEncodeComponentStage, GeneralEncodeControl, GeneralEncodeDcOffsets,
    GeneralEncodeDeadzone, GeneralEncodeDecomposition, GeneralEncodeGamma, GeneralEncodeHtPasses,
    GeneralEncodeImage, GeneralEncodeIrreversibleKernel, GeneralEncodeKernel, GeneralEncodeLayers,
    GeneralEncodeMarkers, GeneralEncodeOptions, GeneralEncodePart2, GeneralEncodePart2Component,
    GeneralEncodePointTable, GeneralEncodePointTransform, GeneralEncodeQuantization,
    GeneralEncodeReversibleKernel, GeneralEncodeReversibleStep, GeneralEncodeSplit,
    GeneralEncodeStep, J2kError, encode_general_with,
};

pub const WIDTH: usize = 40;
pub const HEIGHT: usize = 24;

/// What a case encodes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Picture {
    /// Three components of 8 bits.
    Color,
    /// The first of those alone.
    Grey,
    /// One component of 12 bits with signs, each sample in two bytes with the
    /// low one first.
    Signed,
}

impl Picture {
    pub fn name(self) -> &'static str {
        match self {
            Self::Color => "color",
            Self::Grey => "grey",
            Self::Signed => "signed",
        }
    }

    pub fn planes(self) -> Vec<Vec<u8>> {
        match self {
            Self::Color => [0, 1, 2].map(plane).to_vec(),
            Self::Grey => vec![plane(0)],
            Self::Signed => {
                let samples = plane(1).into_iter().enumerate();
                let samples = samples.map(|(at, high)| {
                    let low = (at * 11 % 16) as i16;
                    (i16::from(high) - 128) * 16 + low
                });
                vec![samples.flat_map(i16::to_le_bytes).collect()]
            }
        }
    }
}

fn plane(seed: usize) -> Vec<u8> {
    (0..HEIGHT)
        .flat_map(|y| (0..WIDTH).map(move |x| (x * 5 + y * 3 + seed * 60 + x * y % 7) as u8))
        .collect()
}

pub struct Case {
    pub name: &'static str,
    pub picture: Picture,
    pub result: Result<Vec<u8>, J2kError>,
}

type Component<'a> = GeneralEncodePart2Component<'a>;
type Part2<'a> = GeneralEncodePart2<'a>;
type Collection<'a> = GeneralEncodeComponentCollection<'a>;
type Transform<'a> = GeneralEncodePointTransform<'a>;
type Split = GeneralEncodeSplit;
type Array<'a> = GeneralEncodeArray<'a>;

const LOSSLESS: GeneralEncodeQuantization<'static> = GeneralEncodeQuantization::Reversible;

/// A line up to 1/8 and a curve above it, in parts of 65,535.
const GAMMA: [u32; 5] = [32768, 196605, 8192, 72089, 6560];
const TABLE: [u32; 6] = [0, 90, 250, 480, 700, 1000];

const COEFFICIENTS: [[i16; 2]; 2] = [[-5, -3], [3, 1]];
const REAL: [&[f64]; 3] = [&[-0.25, -0.1875], &[0.1875, 0.0625], &[-0.0625]];
const SCALE: f64 = 1.0625;

fn derived(exponent: u8, mantissa: u16) -> GeneralEncodeQuantization<'static> {
    let step = GeneralEncodeStep::new(exponent, mantissa).unwrap();
    GeneralEncodeQuantization::ScalarDerived(step)
}

fn reversible_steps() -> [GeneralEncodeReversibleStep<'static>; 2] {
    let [first, second] = &COEFFICIENTS;
    [
        GeneralEncodeReversibleStep::new(4, 8, first),
        GeneralEncodeReversibleStep::new(4, 8, second),
    ]
}

#[derive(Default)]
struct Cases(Vec<Case>);

impl Cases {
    /// `levels` is of every component, and `quantization` of each, of which
    /// the last holds for those after it.
    fn add(
        &mut self,
        name: &'static str,
        picture: Picture,
        options: &GeneralEncodeOptions,
        quantization: &[GeneralEncodeQuantization<'_>],
        part2: Part2<'_>,
    ) {
        let markers = GeneralEncodeMarkers::default().with_part2(part2);
        self.add_with(name, picture, options, quantization, &markers);
    }

    fn add_with(
        &mut self,
        name: &'static str,
        picture: Picture,
        options: &GeneralEncodeOptions,
        quantization: &[GeneralEncodeQuantization<'_>],
        markers: &GeneralEncodeMarkers<'_>,
    ) {
        let planes = picture.planes();
        let (bits, signed, bytes) = match picture {
            Picture::Signed => (12, true, 2),
            _ => (8, false, 1),
        };
        let quantization = quantization
            .iter()
            .chain(quantization.last().into_iter().cycle());
        let components: Vec<_> = planes
            .iter()
            .zip(quantization)
            .map(|(plane, quantization)| {
                GeneralEncodeComponent::new(bits, signed, plane, WIDTH * bytes)
                    .with_quantization(*quantization)
            })
            .collect();
        let result = encode_general_with(
            &GeneralEncodeImage::new(WIDTH as u32, HEIGHT as u32, &components),
            options,
            markers,
            &GeneralEncodeControl::default(),
        );
        self.0.push(Case {
            name,
            picture,
            result,
        });
    }
}

/// Every extension alone, and with others.
pub fn encoded() -> Vec<Case> {
    let mut cases = Cases::default();
    let options = GeneralEncodeOptions::default().with_decomposition_levels(2);
    let bypass = options.with_code_block_style(GeneralEncodeCodeBlockStyle::BYPASS);
    let ht = options.with_block_coder(GeneralEncodeBlockCoder::HighThroughput(
        GeneralEncodeHtPasses::Cleanup,
    ));
    let part2 = Part2::default();
    let own = Component::default();
    let (color, grey, signed) = (Picture::Color, Picture::Grey, Picture::Signed);

    for (name, start) in [
        ("bypass start 2", GeneralEncodeBypassStart::SecondBitplane),
        ("bypass start 3", GeneralEncodeBypassStart::ThirdBitplane),
        ("bypass start 4", GeneralEncodeBypassStart::FourthBitplane),
    ] {
        let part2 = part2.with_bypass_start(start);
        cases.add(name, grey, &bypass, &[LOSSLESS], part2);
    }

    let step = derived(9, 100);
    for (name, offsets, quantization) in [
        (
            "offsets unsigned 8",
            GeneralEncodeDcOffsets::Unsigned8(&[90, 0, 255]),
            LOSSLESS,
        ),
        (
            "offsets signed 16",
            GeneralEncodeDcOffsets::Signed16(&[-3, 120, 300]),
            LOSSLESS,
        ),
        (
            "offsets float 32",
            GeneralEncodeDcOffsets::Float32(&[100.25, -0.1, 1.5e2]),
            step,
        ),
        (
            "offsets float 64",
            GeneralEncodeDcOffsets::Float64(&[100.1, 0.0, -2.5e-3]),
            step,
        ),
    ] {
        let part2 = part2.with_dc_offsets(offsets);
        cases.add(name, color, &options, &[quantization], part2);
    }

    let entries = [9, 9, 9, 10, 9, 9, 10].map(|exponent| GeneralEncodeStep::new(exponent, 64));
    let entries = entries.map(Result::unwrap);
    let each_step = GeneralEncodeQuantization::ScalarExpounded(&entries);
    let derived_deadzone = own.with_deadzone(GeneralEncodeDeadzone::Derived(-9000));
    let adjustments = [0, 32767, -32768, 1, -1, 500, -12000];
    let each_deadzone = own.with_deadzone(GeneralEncodeDeadzone::Expounded(&adjustments));
    for (name, picture, quantization, components) in [
        ("deadzone of all", grey, step, &[derived_deadzone][..]),
        ("deadzones", grey, each_step, &[each_deadzone]),
        ("trellis", grey, step, &[own.with_trellis(true)]),
        (
            "trellis and deadzone of components",
            color,
            step,
            &[own.with_trellis(true), derived_deadzone, own],
        ),
    ] {
        let part2 = part2.with_components(components);
        cases.add(name, picture, &options, &[quantization], part2);
    }

    let gamma = Transform::Gamma(GeneralEncodeGamma::new(GAMMA, 10));
    let table = Transform::Table(GeneralEncodePointTable::new(10, &TABLE, 9));
    let signed_table = Transform::Table(
        GeneralEncodePointTable::new(10, &TABLE, 13)
            .with_range(1 << 30, 3 << 30)
            .with_coded_signed(true),
    );
    for (name, picture, transform) in [
        ("sign and magnitude", signed, Transform::SignMagnitude),
        ("gamma", grey, gamma),
        ("table", grey, table),
        ("table of signed samples", signed, signed_table),
    ] {
        let components = [own.with_point_transform(transform)];
        let part2 = part2.with_components(&components);
        cases.add(name, picture, &options, &[LOSSLESS], part2);
    }

    let uneven = [Split::Horizontal, Split::Both];
    let first_only = GeneralEncodeDecomposition::new(&uneven);
    let structure = [Split::None, Split::Vertical, Split::Both];
    let deeper =
        GeneralEncodeDecomposition::new(&[Split::Both, Split::Both]).with_sub_levels(&[2, 1], &[]);
    let steps = reversible_steps();
    let whole = GeneralEncodeReversibleKernel::new(false, &steps);
    let real = GeneralEncodeIrreversibleKernel::new(true, SCALE, &REAL);
    let whole = own.with_kernel(GeneralEncodeKernel::Reversible(whole));
    let real = own.with_kernel(GeneralEncodeKernel::Irreversible(real));
    let structured = GeneralEncodeDecomposition::new(&[Split::Both, Split::Both])
        .with_sub_levels(&[2], &structure);
    for (name, quantization, component) in [
        ("splits", LOSSLESS, own.with_decomposition(first_only)),
        ("depths", LOSSLESS, own.with_decomposition(deeper)),
        ("structure", LOSSLESS, own.with_decomposition(structured)),
        ("reversible kernel", LOSSLESS, whole),
        ("irreversible kernel", step, real),
    ] {
        let part2 = part2.with_components(core::slice::from_ref(&component));
        cases.add(name, grey, &options, &[quantization], part2);
    }

    // Each output is a sum of the inputs and an offset.
    let (all, pair) = ([0, 1, 2], [0, 1]);
    let wide = derived(16, 0);
    let square = Collection::new(&all, &all);
    let one = [square
        .with_array(Array::Signed16(&[1, 0, 0, -1, 1, 0, 2, 1, 1]))
        .with_offsets(Array::Signed32(&[100, -20, 70000]))];
    let whole_stage = [square
        .with_array(Array::Signed32(&[2, 0, 1, 0, 1, 0, -1, 0, 1]))
        .with_offsets(Array::Float32(&[0.5, 1.25e2, -0.1]))];
    let real_stage = [square
        .with_array(Array::Float64(&[
            0.6, 0.8, 0.0, -0.8, 0.6, 0.1, 0.0, 0.1, 1.0,
        ]))
        .with_offsets(Array::Float64(&[100.0, 0.1, -3e-2]))];
    let kept = [Collection::new(&pair, &all)
        .with_array(Array::Float32(&[0.5, 0.25, 0.75, -0.5, 0.625, 0.3]))
        .with_offsets(Array::Signed16(&[90, 100, 110]))];
    let apart = [
        Collection::new(&[2], &[0]),
        Collection::new(&pair, &[1, 2]).with_array(Array::Signed16(&[1, 0, 3, 1])),
    ];
    for (name, stages) in [
        ("stage of 16 and 32 bits", &[&one[..]][..]),
        ("stage of 32 bits and float", &[&whole_stage]),
        ("stage of 64 bits", &[&real_stage]),
        ("stage of fewer components", &[&kept]),
        ("two stages", &[&apart, &real_stage]),
    ] {
        let stages: Vec<_> = stages
            .iter()
            .copied()
            .map(GeneralEncodeComponentStage::new)
            .collect();
        let part2 = part2.with_component_stages(&stages);
        cases.add(name, color, &options, &[wide], part2);
    }

    // All but the stages, and all but the offsets of the image.
    let transformed = own
        .with_point_transform(gamma)
        .with_decomposition(deeper)
        .with_kernel(GeneralEncodeKernel::Irreversible(
            GeneralEncodeIrreversibleKernel::new(true, SCALE, &REAL),
        ));
    let several = [
        transformed.with_trellis(true),
        own.with_point_transform(table)
            .with_deadzone(GeneralEncodeDeadzone::Derived(4000)),
        whole,
    ];
    let together = part2
        .with_components(&several)
        .with_dc_offsets(GeneralEncodeDcOffsets::Signed16(&[500, 250, 128]));
    let mixed = [derived(12, 7), derived(12, 7), LOSSLESS];
    let raw = together.with_bypass_start(GeneralEncodeBypassStart::ThirdBitplane);
    cases.add("together", color, &bypass, &mixed, raw);
    cases.add("together in high throughput", color, &ht, &mixed, together);
    let stages = [
        GeneralEncodeComponentStage::new(&kept),
        GeneralEncodeComponentStage::new(&apart),
    ];
    let several = [
        transformed.with_trellis(true),
        own.with_deadzone(GeneralEncodeDeadzone::Derived(4000)),
        own.with_point_transform(table),
    ];
    let staged = part2
        .with_components(&several)
        .with_component_stages(&stages);
    let raw = staged.with_bypass_start(GeneralEncodeBypassStart::SecondBitplane);
    cases.add("together with stages", color, &bypass, &[wide], raw);
    cases.add(
        "together with stages in high throughput",
        color,
        &ht,
        &[wide],
        staged,
    );
    cases.0
}

/// What the facade refuses, by the name of each parameter.
pub fn refused() -> Vec<Case> {
    let mut cases = Cases::default();
    let options = GeneralEncodeOptions::default().with_decomposition_levels(2);
    let part2 = Part2::default();
    let own = Component::default();
    let (color, grey, signed) = (Picture::Color, Picture::Grey, Picture::Signed);
    let step = derived(9, 100);
    let start = part2.with_bypass_start(GeneralEncodeBypassStart::ThirdBitplane);
    cases.add(
        "a start without a bypass",
        grey,
        &options,
        &[LOSSLESS],
        start,
    );

    for (name, quantization, offsets) in [
        (
            "too few offsets",
            step,
            GeneralEncodeDcOffsets::Signed16(&[1, 2]),
        ),
        (
            "an infinite offset",
            step,
            GeneralEncodeDcOffsets::Float32(&[f32::INFINITY, 0.0, 0.0]),
        ),
        (
            "a fraction without quantisation",
            LOSSLESS,
            GeneralEncodeDcOffsets::Float64(&[0.5, 0.0, 0.0]),
        ),
        (
            "an offset far from the samples",
            LOSSLESS,
            GeneralEncodeDcOffsets::Float64(&[1e300, 0.0, 0.0]),
        ),
    ] {
        let part2 = part2.with_dc_offsets(offsets);
        cases.add(name, color, &options, &[quantization], part2);
    }

    let gamma = |parameters, bits| Transform::Gamma(GeneralEncodeGamma::new(parameters, bits));
    let table = |precision, values, bits| {
        Transform::Table(GeneralEncodePointTable::new(precision, values, bits))
    };
    let falling = [0, 500, 400];
    let deadzone = |one| own.with_deadzone(one);
    let dead = GeneralEncodeDeadzone::Derived(100);
    let adjustments = [1, 2, 3];
    let steps = reversible_steps();
    let whole = |steps| {
        let kernel = GeneralEncodeReversibleKernel::new(false, steps);
        own.with_kernel(GeneralEncodeKernel::Reversible(kernel))
    };
    let real = |scale, steps| {
        own.with_kernel(GeneralEncodeKernel::Irreversible(
            GeneralEncodeIrreversibleKernel::new(true, scale, steps),
        ))
    };
    let split = |splits| own.with_decomposition(GeneralEncodeDecomposition::new(splits));
    let sub_levels = GeneralEncodeDecomposition::new(&[Split::Both, Split::Both]);
    let transform = |one| own.with_point_transform(one);
    for (name, picture, quantization, component) in [
        (
            "a gamma curve of signs",
            signed,
            LOSSLESS,
            transform(gamma(GAMMA, 10)),
        ),
        (
            "a gamma curve without an exponent",
            grey,
            LOSSLESS,
            transform(gamma([0, 65535, 0, 65535, 0], 10)),
        ),
        (
            "a gamma parameter over 24 bits",
            grey,
            LOSSLESS,
            transform(gamma([u32::MAX, 65535, 0, 65535, 0], 10)),
        ),
        (
            "a table that falls",
            grey,
            LOSSLESS,
            transform(table(10, &falling, 9)),
        ),
        (
            "a table of one value",
            grey,
            LOSSLESS,
            transform(table(10, &[7], 9)),
        ),
        (
            "coded values of 28 bits",
            grey,
            LOSSLESS,
            transform(table(10, &TABLE, 28)),
        ),
        (
            "a deadzone without quantisation",
            grey,
            LOSSLESS,
            deadzone(dead),
        ),
        (
            "deadzones beside a derived step",
            grey,
            step,
            deadzone(GeneralEncodeDeadzone::Expounded(&adjustments)),
        ),
        (
            "a trellis without quantisation",
            grey,
            LOSSLESS,
            own.with_trellis(true),
        ),
        (
            "a trellis and a deadzone",
            grey,
            step,
            deadzone(dead).with_trellis(true),
        ),
        (
            "fewer splits than levels",
            grey,
            LOSSLESS,
            split(&[Split::Horizontal]),
        ),
        (
            "a level that does not split",
            grey,
            LOSSLESS,
            split(&[Split::None, Split::Both]),
        ),
        (
            "a depth of four",
            grey,
            LOSSLESS,
            own.with_decomposition(sub_levels.with_sub_levels(&[4], &[])),
        ),
        (
            "a structure that ends within a level",
            grey,
            LOSSLESS,
            own.with_decomposition(sub_levels.with_sub_levels(&[3], &[Split::Both])),
        ),
        ("a kernel of no gain", grey, LOSSLESS, whole(&steps[..1])),
        (
            "a reversible kernel with quantisation",
            grey,
            step,
            whole(&steps),
        ),
        (
            "an irreversible kernel without quantisation",
            grey,
            LOSSLESS,
            real(SCALE, &REAL),
        ),
        ("a scale of zero", grey, step, real(0.0, &REAL)),
        (
            "an infinite coefficient",
            grey,
            step,
            real(1.0, &[&[f64::NEG_INFINITY]]),
        ),
    ] {
        let part2 = part2.with_components(core::slice::from_ref(&component));
        cases.add(name, picture, &options, &[quantization], part2);
    }

    let wide = derived(16, 0);
    let all = [0, 1, 2];
    let square = Collection::new(&all, &all);
    for (name, quantization, collections) in [
        ("a stage without quantisation", LOSSLESS, &[square][..]),
        (
            "an array without an inverse",
            wide,
            &[square.with_array(Array::Signed16(&[1, 1, 0, 1, 1, 0, 0, 0, 1]))],
        ),
        (
            "an array of another size",
            wide,
            &[square.with_array(Array::Float64(&[1.0, 0.0]))],
        ),
        (
            "an infinite element",
            wide,
            &[square.with_offsets(Array::Float32(&[0.0, f32::NEG_INFINITY, 0.0]))],
        ),
        (
            "a component that no collection makes",
            wide,
            &[Collection::new(&[0, 1], &[0, 1])],
        ),
        (
            "more components than the image has",
            wide,
            &[Collection::new(&[0, 1, 2, 3], &all)],
        ),
    ] {
        let stages = [GeneralEncodeComponentStage::new(collections)];
        let part2 = part2.with_component_stages(&stages);
        cases.add(name, color, &options, &[quantization], part2);
    }
    let whole_stage = [square];
    let stages = [GeneralEncodeComponentStage::new(&whole_stage)];
    let staged = part2.with_component_stages(&stages);
    let offsets = GeneralEncodeDcOffsets::Unsigned8(&[1, 2, 3]);
    let offsets = staged.with_dc_offsets(offsets);
    cases.add("a stage and offsets", color, &options, &[wide], offsets);
    let mixing = options.with_component_transform(true);
    cases.add("a stage and a transform", color, &mixing, &[wide], staged);
    let kept = [Collection::new(&[0, 1], &all)
        .with_array(Array::Float32(&[0.5, 0.25, 0.75, -0.5, 0.625, 0.3]))];
    let stages = [GeneralEncodeComponentStage::new(&kept)];
    let last = [own, own, own.with_trellis(true)];
    let absent = part2.with_component_stages(&stages).with_components(&last);
    cases.add(
        "a trellis of no coded component",
        color,
        &options,
        &[wide],
        absent,
    );

    let curved = [transform(gamma(GAMMA, 10))];
    let quality = GeneralEncodeMarkers::default()
        .with_quality_layers(GeneralEncodeLayers::PsnrMillidecibels(&[30_000]))
        .with_part2(part2.with_components(&curved));
    cases.add_with(
        "a quality of a curve",
        grey,
        &options,
        &[LOSSLESS],
        &quality,
    );
    cases.0
}

#[cfg(test)]
mod tests {
    use super::{encoded, refused};

    #[test]
    fn the_facade_takes_what_is_encoded_and_refuses_the_rest() {
        for case in encoded() {
            assert!(case.result.is_ok(), "{}: {:?}", case.name, case.result);
        }
        for case in refused() {
            assert!(case.result.is_err(), "{}", case.name);
        }
    }
}
