//! Inspection and refusal of codestreams that signal ISO/IEC 15444-2.
use super::*;
use codestream::part2::Part2Extension;
use codestream::part2_fixture::{self as fixture, Headers};

/// The detail of the refusal that a request reports.
#[track_caller]
fn refusal<T: core::fmt::Debug>(outcome: Result<T>) -> String {
    match outcome {
        Err(J2kError::Unsupported {
            feature: UnsupportedFeature::MarkerSegment,
            detail,
        }) => detail,
        other => panic!("not refused: {other:?}"),
    }
}

/// Every public decode entry point refuses each extension by its name,
/// except those that `part2_decode_tests` covers.
#[test]
fn every_decode_route_refuses_each_extension_by_name() {
    for (extension, headers) in fixture::extension_streams() {
        if matches!(
            extension,
            Part2Extension::MultipleComponentTransform
                | Part2Extension::NonLinearPointTransform
                | Part2Extension::VariableDcOffset
                | Part2Extension::VariableScalarQuantisation
                | Part2Extension::TrellisCodedQuantisation
                | Part2Extension::ArbitraryDecomposition
                | Part2Extension::WholeSampleSymmetricKernel
                | Part2Extension::PrecinctLengths
                | Part2Extension::PrecinctDependentQuantisation
                | Part2Extension::BlockCoderExtensions
                | Part2Extension::VisualMasking
        ) {
            continue;
        }
        let input = headers.bytes();
        // What the codestream crate names the extension in its refusal.
        let expected = refusal(codestream::parse(&input).map_err(map_codestream_error));
        let named = |detail: String| {
            assert!(
                detail == expected || detail.contains(extension.name()),
                "{extension}: {detail}"
            );
        };
        let partial = PartialDecodeOptions::default().with_target_layout(ComponentLayout::Planar);
        let request = Part1ComponentDecodeRequest {
            component_indices: &[0],
            region: TileRegionRequest {
                x: 0,
                y: 0,
                width: 8,
                height: 8,
            },
            discard_levels: 0,
            max_layers: None,
        };
        let mut plane = [0xa5; 64];
        let info = ImageInfo::new(
            8,
            8,
            1,
            SampleFormat::U8,
            ColorModel::Grayscale,
            ComponentLayout::Planar,
        )
        .unwrap();
        let mut planes = [PlaneMut::new(&mut plane, 8, 8, 8, SampleFormat::U8).unwrap()];
        let mut target = ImageViewMut::Planar {
            info: &info,
            planes: &mut planes,
        };
        for mode in [DecodeMode::Components, DecodeMode::Rendered] {
            for allow_best_effort_backend_decode in [false, true] {
                let options = DecodeOptions {
                    mode,
                    allow_best_effort_backend_decode,
                    target_layout: ComponentLayout::Planar,
                    ..DecodeOptions::default()
                };
                named(refusal(decode(&input, &options)));
                named(refusal(decode_into(&input, &mut target, &options)));
                named(refusal(decode_shape(&input, &options)));
                // This route hands a request on or refuses it.
                assert!(!matches!(
                    decode_htj2k_with_workspace(&input, &options, &mut Htj2kDecodeWorkspace::new(),),
                    Ok(Some(_))
                ));
            }
        }
        let native = DecodeOptions {
            mode: DecodeMode::Components,
            target_layout: ComponentLayout::Planar,
            ..DecodeOptions::default()
        };
        named(refusal(decode_component_info(&input, &native)));
        named(refusal(decode_partial(&input, &partial)));
        named(refusal(decode_partial_info(&input, &partial)));
        named(refusal(decode_partial_component_info(&input, &partial)));
        named(refusal(decode_partial_into(&input, &mut target, &partial)));
        // A raw codestream that needs Part 2 is rendered whole or not at all.
        assert!(matches!(
            decode_rendered_partial(&input, &partial),
            Err(J2kError::Unsupported { .. })
        ));
        assert!(matches!(
            decode_rendered_partial_info(&input, &partial),
            Err(J2kError::Unsupported { .. })
        ));
        let source = || SliceSource::new(&input);
        assert_eq!(
            refusal(prepare_part1_decode(&input, &partial).map(drop)),
            expected
        );
        assert_eq!(
            refusal(prepare_part1_decode_from_source(&source(), request).map(drop)),
            expected
        );
        assert_eq!(refusal(inspect_part1_source(&source())), expected);
        assert_eq!(refusal(Part1SourceIndex::new(source()).map(drop)), expected);
        assert_eq!(refusal(SourceDecoder::open(source()).map(drop)), expected);

        let mut incremental = IncrementalDecoder::new();
        incremental.feed(&input);
        named(refusal(incremental.decode(&DecodeOptions::default())));
        assert_eq!(plane, [0xa5; 64], "a refused request leaves its target");
    }
}

/// An HTJ2K codestream declares Part 15 and Part 2 in one CAP.
#[test]
fn an_htj2k_codestream_with_part_2_extensions_is_described_and_refused() {
    let input = Headers::new(0xc400)
        .main(fixture::CAP, [0, 2, 0, 0, 0, 0])
        .main(
            fixture::RGN,
            [0, 1, 9, 0, 0, 0, 1, 0, 0, 0, 2, 0, 0, 0, 5, 0, 0, 0, 6],
        )
        .main(fixture::COD, [0, 0, 0, 1, 0, 1, 4, 4, 0x40, 1])
        .bytes();
    let metadata = inspect(&input, &InspectOptions::default()).unwrap();
    assert_eq!(metadata.format, InputFormat::Htj2kCodestream);
    let info = metadata.codestream.unwrap();
    assert_eq!(info.entropy_coder, Some(EntropyCoder::HtBlockCoding));
    assert_eq!(
        info.part2.unwrap().used,
        [Part2Extension::ArbitraryRegionOfInterest]
    );
    let options = DecodeOptions::default();
    let detail = refusal(decode(&input, &options));
    assert!(detail.contains(Part2Extension::ArbitraryRegionOfInterest.name()));
    // This route hands an HTJ2K request on or refuses it, and does not decode.
    assert!(!matches!(
        decode_htj2k_with_workspace(&input, &options, &mut Htj2kDecodeWorkspace::new()),
        Ok(Some(_))
    ));
}

#[test]
fn inspection_describes_each_extension() {
    for (extension, headers) in fixture::extension_streams() {
        let input = headers.bytes();
        let metadata = inspect(&input, &InspectOptions::default()).unwrap();
        assert_eq!(metadata.format, InputFormat::J2kCodestream);
        // The general path reads the headers of a component transform, and
        // refuses the quantisation of this one. It admits the others that it
        // decodes.
        match &metadata.support {
            SupportStatus::Supported => {
                assert!(
                    matches!(
                        extension,
                        Part2Extension::NonLinearPointTransform
                            | Part2Extension::VariableDcOffset
                            | Part2Extension::VariableScalarQuantisation
                            | Part2Extension::TrellisCodedQuantisation
                            | Part2Extension::ArbitraryDecomposition
                            | Part2Extension::WholeSampleSymmetricKernel
                            | Part2Extension::VisualMasking
                            | Part2Extension::PrecinctLengths
                            | Part2Extension::PrecinctDependentQuantisation
                            | Part2Extension::BlockCoderExtensions
                    ),
                    "{extension}"
                );
            }
            SupportStatus::Unsupported { detail, .. }
                if extension == Part2Extension::MultipleComponentTransform =>
            {
                assert!(detail.contains("QCD"), "{detail}");
            }
            SupportStatus::Unsupported { feature, detail } => {
                assert_eq!(*feature, UnsupportedFeature::MarkerSegment);
                assert!(detail.contains(extension.name()), "{detail}");
            }
            other => panic!("{extension}: {other:?}"),
        }
        let info = metadata.codestream.unwrap();
        assert_eq!(info.kind, CodestreamKind::J2k);
        assert_eq!(info.tile_grid.unwrap().tile_width, 8);
        let part2 = info.part2.unwrap();
        assert_eq!(part2.used, [extension]);
        assert_eq!(part2.segments.len(), part2.segment_count);
        for (code, _) in headers.main.iter().chain(&headers.tile_parts[0]) {
            assert!(
                *code == fixture::CAP || part2.segments.iter().any(|segment| segment.code == *code)
            );
        }
        // Support classification stays optional.
        let options = InspectOptions {
            classify_support: false,
            ..InspectOptions::default()
        };
        assert!(matches!(
            inspect(&input, &options).unwrap().support,
            SupportStatus::Unknown { .. }
        ));
    }
}

#[test]
fn inspection_reports_the_decoded_components() {
    let input = fixture::component_transform().bytes();
    let metadata = inspect(&input, &InspectOptions::default()).unwrap();
    let image = metadata.image.unwrap();
    assert_eq!((image.width, image.height, image.components), (8, 8, 4));
    assert_eq!(image.sample_format.bits_per_sample, 10);
    assert!(!image.sample_format.signed);
    let info = metadata.codestream.unwrap();
    assert_eq!(info.progression_order, Some(ProgressionOrder::Lrcp));
    assert_eq!(info.transform, Some(WaveletTransform::Irreversible97));
    let part2 = info.part2.unwrap();
    assert_eq!(part2.reconstructed_components, Some(4));
    assert_eq!(part2.declared, [Part2Extension::MultipleComponentTransform]);
    let described: Vec<_> = part2
        .segments
        .iter()
        .map(|segment| {
            (
                segment.marker.as_str(),
                segment.tile_index,
                segment.description.as_str(),
            )
        })
        .collect();
    assert_eq!(
        described,
        [
            (
                "COD",
                None,
                "all components, Lrcp progression, 1 layers, array-based component transform, \
                 1 dyadic levels, 9-7 irreversible wavelet"
            ),
            ("MCO", None, "1 stages: 5"),
            ("CBD", None, "4 reconstructed components: 10-bit unsigned"),
            (
                "MCC",
                None,
                "stage 5 with 1 collections: 2 to 4 components, irreversible decorrelation \
                 array 7, offset array 2"
            ),
            ("MCT", None, "offset array 2: 4 16-bit signed values"),
            (
                "MCT",
                None,
                "decorrelation array 7: 8 32-bit floating-point values"
            ),
            (
                "QCD",
                None,
                "all components: no quantisation, 2 guard bits, 4 values"
            ),
        ]
    );

    // The output sample limit counts the created components.
    let limited = |maximum| {
        let mut options = InspectOptions::default();
        options.limits.max_output_samples = maximum;
        inspect(&input, &options)
    };
    assert!(limited(256).is_ok());
    assert!(matches!(
        limited(255),
        Err(J2kError::LimitExceeded {
            requested: 256,
            maximum: 255,
            ..
        })
    ));

    // A point transform sets the depth of what is decoded.
    let input = Headers::new(0x8200)
        .main(fixture::NLT, fixture::gamma_nlt())
        .bytes();
    let metadata = inspect(&input, &InspectOptions::default()).unwrap();
    let image = metadata.image.unwrap();
    assert_eq!(
        (image.components, image.sample_format.bits_per_sample),
        (3, 12)
    );
    let part2 = metadata.codestream.unwrap().part2.unwrap();
    assert_eq!(part2.reconstructed_components, None);
}

#[test]
fn described_segments_are_bounded() {
    let mut headers = Headers::new(0x8000).main(fixture::COD, fixture::cod(0, 2, 0, 1, 1));
    // The tile holds one byte of packets.
    for index in 0..1500 {
        headers = headers.tile(fixture::RLT, [0x80, 0, 0, 0, 0, u8::from(index == 0)]);
    }
    let metadata = inspect(&headers.bytes(), &InspectOptions::default()).unwrap();
    let part2 = metadata.codestream.unwrap().part2.unwrap();
    assert_eq!(part2.segment_count, 1502);
    assert_eq!(part2.segments.len(), 1024);
    assert_eq!(part2.segments[2].tile_index, Some(0));
}

/// A codestream that declares extensions and uses none of them keeps the
/// route and the samples that it had, and inspection says what it declares.
#[test]
fn declared_extensions_that_are_not_used_change_nothing() {
    let samples: Vec<u8> = (0..64).map(|index| index * 3).collect();
    let plain = codestream::encode_planar_u8_no_decomp_test_fixture(8, 8, &[&samples]).unwrap();
    let mut declared = plain.clone();
    declared[6..8].copy_from_slice(&0x8200_u16.to_be_bytes());
    let metadata = inspect(&declared, &InspectOptions::default()).unwrap();
    assert_eq!(metadata.support, SupportStatus::Supported);
    let part2 = metadata.codestream.unwrap().part2.unwrap();
    assert_eq!(part2.declared, [Part2Extension::NonLinearPointTransform]);
    assert!(part2.used.is_empty());
    assert_eq!(
        decode(&declared, &DecodeOptions::default()).unwrap(),
        decode(&plain, &DecodeOptions::default()).unwrap()
    );
    let metadata = inspect(&plain, &InspectOptions::default()).unwrap();
    assert_eq!(metadata.codestream.unwrap().part2, None);
}

/// A damaged Part 2 header is an error of inspection, not a description.
#[test]
fn damaged_part_2_headers_fail_inspection() {
    let mut headers = fixture::component_transform();
    headers.main[3].1.pop();
    assert!(matches!(
        inspect(&headers.bytes(), &InspectOptions::default()),
        Err(J2kError::InvalidInput { .. })
    ));
    let input = fixture::component_transform().bytes();
    for len in 1..input.len() - 2 {
        assert!(
            inspect(&input[..len], &InspectOptions::default()).is_err(),
            "{len}"
        );
    }
}

/// A JP2 or JPH file holds a Part 1 or Part 15 codestream, so inspection of
/// one that wraps a Part 2 codestream reports the named refusal.
#[test]
fn a_jp2_file_with_a_part_2_codestream_is_refused_by_name() {
    let samples = [0_u8; 64];
    let request = codestream::encode_planar_u8_no_decomp_test_fixture(8, 8, &[&samples]).unwrap();
    let mut file = wrap_grey_jp2(&request);
    assert!(inspect(&file, &InspectOptions::default()).is_ok());
    let position = file.len() - request.len();
    file.truncate(position);
    let input = Headers::new(0x8200)
        .components(&[7])
        .main(fixture::NLT, fixture::gamma_nlt())
        .bytes();
    file.extend(&input);
    file[position - 8..position - 4]
        .copy_from_slice(&u32::try_from(input.len() + 8).unwrap().to_be_bytes());
    let detail = refusal(inspect(&file, &InspectOptions::default()));
    assert!(detail.contains(Part2Extension::NonLinearPointTransform.name()));
    assert_eq!(refusal(decode(&file, &DecodeOptions::default())), detail);
}

/// A minimal JP2 file of one 8 × 8, 8-bit grey component.
fn wrap_grey_jp2(codestream: &[u8]) -> Vec<u8> {
    let mut file = Vec::new();
    let mut push = |kind: &[u8; 4], payload: &[u8]| {
        file.extend(u32::try_from(payload.len() + 8).unwrap().to_be_bytes());
        file.extend(kind);
        file.extend(payload);
    };
    push(b"jP  ", &[0x0d, 0x0a, 0x87, 0x0a]);
    push(b"ftyp", b"jp2 \0\0\0\0jp2 ");
    let header = [
        &[0, 0, 0, 22][..],
        b"ihdr",
        &[0, 0, 0, 8, 0, 0, 0, 8, 0, 1, 7, 7, 0, 0],
        &[0, 0, 0, 15],
        b"colr",
        &[1, 0, 0, 0, 0, 0, 17],
    ]
    .concat();
    push(b"jp2h", &header);
    push(b"jp2c", codestream);
    file
}
