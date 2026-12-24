//! The general encoder's codestreams with extensions of ISO/IEC 15444-2.

use super::*;

const SIZE: [u32; 2] = [45, 38];

/// Curves, a deadzone, a trellis and DC offsets, each component with others,
/// in four tiles and two layers. The last component has no quantisation.
pub(in crate::data_bins::tests) fn encoded_streams() -> Vec<(String, Vec<u8>, u16)> {
    let planes = [3_u32, 7, 12].map(|step| {
        (0..SIZE[1])
            .flat_map(|y| (0..SIZE[0]).map(move |x| (x * step + y * y / 5 + (x ^ y)) as u8))
            .collect::<Vec<_>>()
    });
    let step = GeneralEncodeStep::new(9, 700).unwrap();
    let quantizations = [
        GeneralEncodeQuantization::ScalarDerived(step),
        GeneralEncodeQuantization::ScalarExpounded(&[step; 7]),
        GeneralEncodeQuantization::Reversible,
    ];
    let components = [0, 1, 2].map(|component| {
        GeneralEncodeComponent::new(8, false, &planes[component], SIZE[0] as usize)
            .with_quantization(quantizations[component])
    });
    let own = GeneralEncodePart2Component::default();
    let own = [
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
        .with_components(&own);
    let mut streams = Vec::new();
    for (name, coder, layers, progression) in [
        (
            "classic",
            GeneralEncodeBlockCoder::Classic,
            [5, 255],
            ProgressionOrder::Rpcl,
        ),
        (
            "high throughput",
            GeneralEncodeBlockCoder::HighThroughput(GeneralEncodeHtPasses::Refinement),
            [1, 255],
            ProgressionOrder::Lrcp,
        ),
    ] {
        let options = GeneralEncodeOptions::default()
            .with_decomposition_levels(2)
            .with_code_block_exponents(3, 3)
            .with_precinct_exponents([(4, 4); 33])
            .with_tile_size(25, 21)
            .with_tile_parts(GeneralEncodeTileParts::ByResolution)
            .with_block_coder(coder)
            .with_progression(progression);
        let markers = GeneralEncodeMarkers::default()
            .with_quality_layers(GeneralEncodeLayers::Passes(&layers))
            .with_part2(part2);
        let image = GeneralEncodeImage::new(SIZE[0], SIZE[1], &components);
        let bytes = encode_general_with(&image, &options, &markers, &Default::default());
        streams.push((format!("encoded Part 2, {name}"), bytes.unwrap(), 3));
    }
    streams
}

/// The extensions change samples and coefficients, never what a packet is. So
/// data-bins hold and rebuild these codestreams as they do any other.
#[test]
fn an_encoded_part_2_codestream_is_rebuilt() {
    for (name, bytes, _) in &encoded_streams() {
        let info = inspect(bytes, &InspectOptions::default()).unwrap();
        let used = info.codestream.unwrap().part2.unwrap().used;
        for extension in [
            Part2Extension::NonLinearPointTransform,
            Part2Extension::VariableDcOffset,
            Part2Extension::VariableScalarQuantisation,
            Part2Extension::TrellisCodedQuantisation,
        ] {
            assert!(used.contains(&extension), "{name}: {used:?}");
        }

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
