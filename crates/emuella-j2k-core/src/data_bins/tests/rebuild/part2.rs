//! The general encoder's codestreams with extensions of ISO/IEC 15444-2.

use super::*;
use alloc::collections::BTreeSet;

const SIZE: [u32; 2] = [45, 38];

/// A codestream of three components in four tiles and two layers, with its name
/// and the extensions that it uses.
struct Encoded {
    name: String,
    bytes: Vec<u8>,
    used: Vec<Part2Extension>,
}

/// How [`encoded`] codes, besides the extensions: the block coder, its style,
/// the passes of each layer and the progression order.
type Coding = (
    GeneralEncodeBlockCoder,
    GeneralEncodeCodeBlockStyle,
    [u8; 2],
    ProgressionOrder,
);

const CLASSIC: Coding = (
    GeneralEncodeBlockCoder::Classic,
    GeneralEncodeCodeBlockStyle::NONE,
    [5, 255],
    ProgressionOrder::Rpcl,
);
const BYPASS: Coding = (
    GeneralEncodeBlockCoder::Classic,
    GeneralEncodeCodeBlockStyle::BYPASS,
    [7, 255],
    ProgressionOrder::Pcrl,
);
const HIGH_THROUGHPUT: Coding = (
    GeneralEncodeBlockCoder::HighThroughput(GeneralEncodeHtPasses::Refinement),
    GeneralEncodeCodeBlockStyle::NONE,
    [1, 255],
    ProgressionOrder::Lrcp,
);

fn encoded(
    name: &str,
    (coder, style, layers, progression): Coding,
    quantizations: [GeneralEncodeQuantization<'_>; 3],
    part2: GeneralEncodePart2<'_>,
    used: &[Part2Extension],
) -> Encoded {
    let planes = [3_u32, 7, 12].map(|step| {
        (0..SIZE[1])
            .flat_map(|y| (0..SIZE[0]).map(move |x| (x * step + y * y / 5 + (x ^ y)) as u8))
            .collect::<Vec<_>>()
    });
    let components = [0, 1, 2].map(|component| {
        GeneralEncodeComponent::new(8, false, &planes[component], SIZE[0] as usize)
            .with_quantization(quantizations[component])
    });
    let options = GeneralEncodeOptions::default()
        .with_decomposition_levels(2)
        .with_code_block_exponents(3, 3)
        .with_precinct_exponents([(4, 4); 33])
        .with_tile_size(25, 21)
        .with_tile_parts(GeneralEncodeTileParts::ByResolution)
        .with_block_coder(coder)
        .with_code_block_style(style)
        .with_progression(progression);
    let markers = GeneralEncodeMarkers::default()
        .with_quality_layers(GeneralEncodeLayers::Passes(&layers))
        .with_part2(part2);
    let image = GeneralEncodeImage::new(SIZE[0], SIZE[1], &components);
    let name = format!("encoded Part 2, {name}");
    let bytes = encode_general_with(&image, &options, &markers, &Default::default())
        .unwrap_or_else(|error| panic!("{name}: {error}"));
    Encoded {
        name,
        bytes,
        used: used.to_vec(),
    }
}

fn streams() -> Vec<Encoded> {
    let step = GeneralEncodeStep::new(9, 700).unwrap();
    let derived = GeneralEncodeQuantization::ScalarDerived(step);
    let expounded = GeneralEncodeQuantization::ScalarExpounded(&[step; 7]);
    let reversible = GeneralEncodeQuantization::Reversible;
    let own = GeneralEncodePart2Component::default();
    let mut streams = Vec::new();

    // Curves, a deadzone, a trellis and DC offsets, each component with others.
    // The last component has no quantisation.
    let components = [
        own.with_point_transform(GeneralEncodePointTransform::Gamma(GeneralEncodeGamma::new(
            [30_000, 65_535, 0, 65_535, 0],
            10,
        )))
        .with_deadzone(GeneralEncodeDeadzone::Derived(-6000)),
        own.with_trellis(true),
        own.with_point_transform(GeneralEncodePointTransform::Table(
            GeneralEncodePointTable::new(8, &[0, 90, 170, 255], 9),
        )),
    ];
    let part2 = GeneralEncodePart2::default()
        .with_dc_offsets(GeneralEncodeDcOffsets::Signed16(&[400, 120, 260]))
        .with_components(&components);
    for (name, coding) in [("classic", CLASSIC), ("high throughput", HIGH_THROUGHPUT)] {
        streams.push(encoded(
            name,
            coding,
            [derived, expounded, reversible],
            part2,
            &[
                Part2Extension::NonLinearPointTransform,
                Part2Extension::VariableDcOffset,
                Part2Extension::VariableScalarQuantisation,
                Part2Extension::TrellisCodedQuantisation,
            ],
        ));
    }

    // Every component of the image is made of all three of the codestream.
    let collections = [
        GeneralEncodeComponentCollection::new(&[0, 1, 2], &[0, 1, 2])
            .with_array(GeneralEncodeArray::Signed16(&[4, 1, -2, 1, 5, 1, -1, 2, 6]))
            .with_offsets(GeneralEncodeArray::Signed16(&[110, 97, 140])),
    ];
    let stages = [GeneralEncodeComponentStage::new(&collections)];
    streams.push(encoded(
        "component stages",
        CLASSIC,
        [derived, expounded, derived],
        GeneralEncodePart2::default().with_component_stages(&stages),
        &[Part2Extension::MultipleComponentTransform],
    ));

    // One component splits its coarsest level across alone, which a reduction
    // by one level still leaves whole, one splits its high-pass parts again,
    // and one is as Part 1 has it.
    let across = [GeneralEncodeSplit::Both, GeneralEncodeSplit::Horizontal];
    let components = [
        own.with_decomposition(GeneralEncodeDecomposition::new(&across)),
        own.with_decomposition(
            GeneralEncodeDecomposition::new(&[GeneralEncodeSplit::Both; 2])
                .with_sub_levels(&[2], &[]),
        ),
        own,
    ];
    streams.push(encoded(
        "decompositions",
        HIGH_THROUGHPUT,
        [reversible, derived, expounded],
        GeneralEncodePart2::default().with_components(&components),
        &[Part2Extension::ArbitraryDecomposition],
    ));

    // A kernel of each kind, and 9-7.
    let steps = [
        GeneralEncodeReversibleStep::new(3, 0, &[-7, 3]),
        GeneralEncodeReversibleStep::new(3, 4, &[1, 1]),
    ];
    let components = [
        own.with_kernel(GeneralEncodeKernel::Reversible(
            GeneralEncodeReversibleKernel::new(false, &steps),
        )),
        own.with_kernel(GeneralEncodeKernel::Irreversible(
            GeneralEncodeIrreversibleKernel::new(false, 1.12, &[&[-0.4], &[0.25, 0.05]]),
        )),
        own,
    ];
    streams.push(encoded(
        "kernels",
        CLASSIC,
        [reversible, derived, expounded],
        GeneralEncodePart2::default().with_components(&components),
        &[Part2Extension::WholeSampleSymmetricKernel],
    ));

    // Raw bits from the third bit-plane. The first layer ends in the cleanup pass
    // of the second, before any of them.
    streams.push(encoded(
        "bypass start",
        BYPASS,
        [reversible, derived, expounded],
        GeneralEncodePart2::default().with_bypass_start(GeneralEncodeBypassStart::ThirdBitplane),
        &[Part2Extension::BlockCoderExtensions],
    ));
    streams
}

/// Each codestream with its name and its number of components.
pub(in crate::data_bins::tests) fn encoded_streams() -> Vec<(String, Vec<u8>, u16)> {
    let streams = streams().into_iter();
    streams.map(|own| (own.name, own.bytes, 3)).collect()
}

/// The extensions change samples and coefficients, never what a packet is. So
/// data-bins hold and rebuild these codestreams as they do any other.
#[test]
fn an_encoded_part_2_codestream_is_rebuilt() {
    for Encoded { name, bytes, used } in &streams() {
        let info = inspect(bytes, &InspectOptions::default()).unwrap();
        let part2 = info.codestream.unwrap().part2.unwrap();
        let expected: BTreeSet<_> = used.iter().map(|own| own.name()).collect();
        let found = part2.used.iter().map(|own| own.name());
        assert_eq!(found.collect::<BTreeSet<_>>(), expected, "{name}");

        let index = DataBinIndex::open(SliceSource::new(bytes)).unwrap();
        let original = decode(bytes, &planar());
        for form in FORMS {
            let image = rebuilt(Client::whole(&index, form).rebuild(form));
            assert!(image.is_complete(), "{name} {form:?}");
            assert_eq!(decode(&image.bytes, &planar()), original, "{name} {form:?}");
        }

        let form = DataBinForm::Precincts;
        let whole = Client::whole(&index, form);
        let mut client = whole.clone();
        keep_layers(&index, &mut client, |_| 1);
        let image = rebuilt(client.rebuild(form));
        assert!(image.absent_packets > 0, "{name}");
        let mut options = planar();
        options.max_quality_layers = Some(1);
        let expected = decode(bytes, &options);
        assert_ne!(expected, original, "{name}");
        assert_eq!(decode(&image.bytes, &planar()), expected, "{name}");

        let mut client = whole.clone();
        keep_layers(&index, &mut client, |place| {
            2 * u64::from(place.resolution < 2)
        });
        let image = rebuilt(client.rebuild(form));
        let mut options = planar();
        options.resolution = ResolutionLevel::Reduced { discard_levels: 1 };
        let expected = decode(bytes, &options);
        assert_eq!(decode(&image.bytes, &options), expected, "{name}");

        // One window, with what its plan names and no more.
        let window = DataBinWindow::new(0, [8, 6], [20, 17]);
        let mut client = Client::default();
        let plan = index.tiles().unwrap().plan(&window).unwrap();
        for step in plan.precinct_steps() {
            let held = whole.get(step.bin).unwrap();
            client.set(step.bin, held.bytes, held.complete);
        }
        let image = rebuilt(client.rebuild(form));
        assert!(image.absent_packets > 0, "{name}");
        let mut options = planar();
        options.region = Some(Region {
            x: 8,
            y: 6,
            width: 12,
            height: 11,
        });
        let expected = decode(bytes, &options);
        assert_eq!(decode(&image.bytes, &options), expected, "{name}");
    }
}
