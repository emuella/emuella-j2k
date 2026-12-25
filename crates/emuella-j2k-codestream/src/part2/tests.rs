//! Hand-built headers for every marker segment and extended field of Annex A
//! of ISO/IEC 15444-2, and hostile variants of them.

use alloc::collections::BTreeSet;
use alloc::vec;
use alloc::vec::Vec;

use super::super::part2_fixture::*;
use super::super::source::{SliceSource, SourceError};
use super::super::{GeneralPart1Source, parse};
use super::*;

fn signalling(headers: &Headers) -> Part2Signalling {
    parse_part2_signalling(&headers.bytes()).unwrap().unwrap()
}

/// The content of the last segment with marker `code` in `headers`.
pub(crate) fn content(headers: &Headers, code: u16) -> Part2SegmentContent {
    let signalling = signalling(headers);
    core::iter::once(&signalling.main)
        .chain(&signalling.tile_parts)
        .flat_map(|header| &header.segments)
        .rfind(|segment| segment.marker.code() == code)
        .unwrap()
        .content
        .clone()
}

/// The message of the error that marker `code` causes.
#[track_caller]
fn rejection(headers: &Headers, code: u16) -> &'static str {
    match parse_part2_signalling(&headers.bytes()) {
        Err(CodestreamError::InvalidMarker {
            marker: Some(marker),
            message,
            ..
        }) if marker.code() == code => message,
        other => panic!("marker {code:#06x} is not rejected: {other:?}"),
    }
}

/// The extension that marker `code` is refused for.
#[track_caller]
fn refusal(headers: &Headers, code: u16) -> &'static str {
    match parse_part2_signalling(&headers.bytes()) {
        Err(CodestreamError::Unsupported {
            marker: Some(marker),
            construct: UnsupportedConstruct::Part2Capabilities,
            message,
            ..
        }) if marker.code() == code => message,
        other => panic!("marker {code:#06x} is not refused: {other:?}"),
    }
}

#[test]
fn every_extension_is_parsed_and_refused_by_name() {
    let mut covered = Vec::new();
    for (extension, headers) in extension_streams() {
        let bytes = headers.bytes();
        let signalling = parse_part2_signalling(&bytes).unwrap().unwrap();
        let used: Vec<_> = signalling.uses.iter().map(|used| used.extension).collect();
        assert_eq!(used, [extension]);
        let first = signalling.uses[0];
        assert_eq!(
            u16::from_be_bytes([bytes[first.offset], bytes[first.offset + 1]]),
            first.marker.code(),
            "{extension}"
        );
        let expected = CodestreamError::Unsupported {
            offset: Some(first.offset),
            marker: Some(first.marker),
            construct: UnsupportedConstruct::Part2Capabilities,
            message: extension.refusal(),
        };
        assert_eq!(parse(&bytes), Err(expected.clone()), "{extension}");
        // The extensions that the general source path decodes. The headers
        // of a component transform get past the gate, to quantisation that
        // 9-7 does not have.
        let opened = || {
            let limits = Part1SourceIndexLimits::default();
            GeneralPart1Source::open(SliceSource::new(&bytes), limits).err()
        };
        if extension == Part2Extension::MultipleComponentTransform {
            assert!(matches!(
                opened(),
                Some(CodestreamError::Unsupported {
                    construct: UnsupportedConstruct::PacketDecode,
                    ..
                })
            ));
            covered.push(extension);
            continue;
        }
        if matches!(
            extension,
            Part2Extension::NonLinearPointTransform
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
            assert_eq!(opened(), None);
            covered.push(extension);
            continue;
        }
        for refused in [
            GeneralPart1Source::open(SliceSource::new(&bytes), Part1SourceIndexLimits::default())
                .err(),
            GeneralPart1Source::open_index(
                SliceSource::new(&bytes),
                Part1SourceIndexLimits::default(),
            )
            .err(),
        ] {
            assert_eq!(refused, Some(expected.clone()), "{extension}");
        }
        let (described, count) = signalling.describe(usize::MAX);
        assert_eq!(described.len(), count);
        assert!(count >= 2, "{extension}");
        assert!(
            described
                .iter()
                .all(|segment| segment.name != "unknown" && !segment.description.is_empty())
        );
        assert_eq!(signalling.describe(1).0, described[..1]);
        covered.push(extension);
    }
    covered.sort();
    covered.dedup();
    assert_eq!(
        covered.len(),
        Part2Extension::ReservedCapability as usize + 1
    );
}

#[test]
fn rsiz_declares_extensions_without_using_them() {
    use Part2Extension as Extension;

    for (rsiz, declared) in [
        (0x8001, Extension::VariableDcOffset),
        (0x8002, Extension::VariableScalarQuantisation),
        (0x8004, Extension::TrellisCodedQuantisation),
        (0x8008, Extension::VisualMasking),
        (0x8020, Extension::ArbitraryDecomposition),
        (0x8040, Extension::ArbitraryKernel),
        (0x8080, Extension::WholeSampleSymmetricKernel),
        (0x8100, Extension::MultipleComponentTransform),
        (0x8200, Extension::NonLinearPointTransform),
        (0x8400, Extension::ArbitraryRegionOfInterest),
    ] {
        let headers = Headers::new(rsiz);
        let signalling = signalling(&headers);
        assert_eq!(signalling.declared().collect::<Vec<_>>(), [declared]);
        assert_eq!(signalling.uses, []);
        // The Part 1 parse reads the codestream, whose headers it defines.
        assert_eq!(parse(&headers.bytes()).unwrap().siz.capabilities, rsiz);
        let refusal = declared_refusal(rsiz);
        assert!(refusal.contains(declared.name()), "{refusal}");
        assert!(refusal.contains("no marker segment uses it"), "{refusal}");
    }
    // These two change fields that every codestream has.
    for (rsiz, used) in [
        (0x8800, Extension::PrecinctDependentQuantisation),
        (0xa000, Extension::ReservedCapability),
    ] {
        assert_eq!(signalling(&Headers::new(rsiz)).uses[0].extension, used);
    }
    // Table A.2 excludes a DC offset with a component transformation.
    assert!(rejection(&Headers::new(0x8101), 0xff51).contains("both"));
}

#[test]
fn a_codestream_without_part_2_signalling_is_not_walked() {
    let mut headers = component_transform();
    headers.rsiz = 0;
    headers.main[0].1[4] = 1;
    let bytes = headers.bytes();
    assert_eq!(parse_part2_signalling(&bytes), Ok(None));
    let parsed = parse(&bytes).unwrap();
    assert!(
        parsed
            .markers
            .iter()
            .any(|segment| segment.marker == Marker::Unknown(MCT))
    );
    assert_eq!(parse_part2_signalling(b""), Ok(None));
}

#[test]
fn component_transform_segments_are_typed() {
    let headers = component_transform();
    let parsed = signalling(&headers);
    let depth = Part2ComponentDepth {
        bits_per_sample: 10,
        signed: false,
    };
    assert_eq!(parsed.component_depths(), Some(&[depth; 4][..]));
    assert_eq!(parsed.decoded_depths(), [depth; 4]);
    assert!(matches!(
        content(&headers, COD),
        Part2SegmentContent::CodingStyle(Part2CodingStyle {
            component_transform: Some(Part2ComponentTransform::Array),
            wavelet: Part2WaveletReference::Irreversible97,
            decomposition: Part2Decomposition::Dyadic(1),
            code_block: (6, 6),
            layers: Some(1),
            ..
        })
    ));
    assert_eq!(
        content(&headers, MCO),
        Part2SegmentContent::ComponentTransformOrder(vec![5])
    );
    assert_eq!(
        content(&headers, MCC),
        Part2SegmentContent::ComponentCollections {
            index: 5,
            collections: vec![Part2McCollection {
                inputs: vec![0, 1],
                outputs: vec![0, 1, 2, 3],
                operator: Part2McOperator::Decorrelation {
                    array: Some(7),
                    reversible: false,
                },
                offsets: Some(2),
            }],
        }
    );
    assert_eq!(
        content(&headers, MCT),
        Part2SegmentContent::TransformArray {
            index: 7,
            kind: Part2ArrayKind::Decorrelation,
            elements: Part2Elements::F32(vec![1.0, 0.0, 0.0, 1.0, 0.5, 0.5, -1.0, 1.0]),
        }
    );
    for (field, transform) in [
        (4, Part2ComponentTransform::Wavelet),
        (6, Part2ComponentTransform::ArrayAndWavelet),
    ] {
        let mut headers = component_transform();
        headers.main[0].1[4] = field;
        assert!(matches!(
            content(&headers, COD),
            Part2SegmentContent::CodingStyle(style)
                if style.component_transform == Some(transform)
        ));
    }
    for field in [3, 5, 7, 0xff] {
        let mut headers = component_transform();
        headers.main[0].1[4] = field;
        assert!(rejection(&headers, COD).contains("reserved"));
    }
    // Without the capability, only the values of Part 1 are defined.
    assert!(
        rejection(&Headers::new(0x8000).main(COD, cod(0, 0, 2, 1, 1)), COD).contains("reserved")
    );
}

#[test]
fn a_transform_array_can_span_a_series() {
    let with = |segments: &[(u16, &[u8])]| {
        let mut headers = component_transform();
        headers.main.retain(|(code, _)| *code != MCT);
        for (code, payload) in segments {
            headers = headers.main(*code, *payload);
        }
        headers
    };
    let offsets = (MCT, &[0, 0, 2, 2, 0, 0, 0, 1][..]);
    // One element is split between two members, and another series is between
    // them.
    let split = with(&[
        (MCT, &[0, 0, 5, 7, 0, 2, 0, 0, 0, 1, 0xff]),
        offsets,
        (MCT, &[0, 1, 5, 7, 0xff, 0xff]),
        (MCT, &[0, 2, 5, 7, 0xfe]),
    ]);
    assert_eq!(
        content(&split, MCT),
        Part2SegmentContent::TransformArray {
            index: 7,
            kind: Part2ArrayKind::Decorrelation,
            elements: Part2Elements::I32(vec![1, -2]),
        }
    );
    let first = (MCT, &[0, 0, 5, 7, 0, 1, 0, 0][..]);
    for (segments, expected) in [
        (vec![offsets, first], "ends before its last member"),
        (vec![first, first], "defines the same index twice"),
        (vec![first, (MCT, &[0, 2, 5, 7, 0, 1])], "repeats or skips"),
        (vec![first, (MCT, &[0, 1, 1, 7, 0, 1])], "repeats or skips"),
        (
            vec![
                first,
                (MCT, &[0, 1, 5, 7, 0, 1]),
                (MCT, &[0, 1, 5, 7, 0, 1]),
            ],
            "repeats or skips",
        ),
        (vec![(MCT, &[0, 1, 5, 7, 0, 1])], "after its first member"),
        (vec![(MCT, &[0, 0, 5, 7, 0, 0, 0, 0])], "whole number"),
        (vec![(MCT, &[0, 0, 5, 7, 0, 0])], "whole number"),
        (vec![(MCT, &[0, 0, 5, 0, 0, 0, 0, 0, 0, 1])], "reserves"),
        (vec![(MCT, &[0, 0, 7, 7, 0, 0, 0, 0, 0, 1])], "reserves"),
        (vec![(MCT, &[0, 0, 0x15, 7, 0, 0, 0, 0, 0, 1])], "reserves"),
    ] {
        let message = rejection(&with(&segments), MCT);
        assert!(message.contains(expected), "{message}");
    }
}

#[test]
fn component_collections_are_typed_and_bounded() {
    let with = |payload: &[u8]| {
        let mut headers = component_transform();
        headers.main[3].1 = payload.to_vec();
        headers
    };
    // A dependency transform, a wavelet transform and 16-bit indices.
    let headers = with(&[
        0, 0, 5, 0, 0, 0, 2, 0, 0, 1, 0, 0, 1, 1, 1, 0, 0, 3, 0x80, 1, 1, 0, 0x80, 1, 0, 0, 2, 0,
        0, 0, 0, 0, 3,
    ]);
    assert_eq!(
        content(&headers, MCC),
        Part2SegmentContent::ComponentCollections {
            index: 5,
            collections: vec![
                Part2McCollection {
                    inputs: vec![0],
                    outputs: vec![1],
                    operator: Part2McOperator::Dependency {
                        array: None,
                        reversible: true,
                    },
                    offsets: None,
                },
                Part2McCollection {
                    inputs: vec![256],
                    outputs: vec![0],
                    operator: Part2McOperator::Wavelet {
                        wavelet: Part2WaveletReference::Irreversible97,
                        levels: 2,
                        origin: 3,
                    },
                    offsets: None,
                },
            ],
        }
    );
    for (payload, expected) in [
        // Collection types 2 and 4.
        (
            &[0, 0, 5, 0, 0, 0, 1, 2, 0, 1, 0, 0, 1, 0, 0, 0, 0][..],
            "reserves",
        ),
        (
            &[0, 0, 5, 0, 0, 0, 1, 4, 0, 1, 0, 0, 1, 0, 0, 0, 0],
            "reserves",
        ),
        // No inputs, and more than 16384 of them.
        (
            &[0, 0, 5, 0, 0, 0, 1, 1, 0, 0, 0, 1, 0, 0, 0, 0],
            "reserves",
        ),
        (&[0, 0, 5, 0, 0, 0, 1, 1, 0x7f, 0xff, 0], "reserves"),
        // An index above 16383.
        (
            &[0, 0, 5, 0, 0, 0, 1, 1, 0x80, 1, 0x40, 0, 0, 1, 0, 0, 0, 0],
            "reserves",
        ),
        // Reserved bits of Tmcc, and too many wavelet levels.
        (
            &[0, 0, 5, 0, 0, 0, 1, 1, 0, 1, 0, 0, 1, 0, 2, 0, 0],
            "reserves",
        ),
        (
            &[
                0, 0, 5, 0, 0, 0, 1, 3, 0, 1, 0, 0, 1, 0, 33, 0, 0, 0, 0, 0, 0,
            ],
            "reserves",
        ),
        // Unequal counts need an irreversible decorrelation.
        (
            &[0, 0, 5, 0, 0, 0, 1, 1, 0, 1, 0, 0, 2, 0, 1, 1, 0, 7],
            "as many outputs",
        ),
        (
            &[0, 0, 5, 0, 0, 0, 1, 1, 0, 1, 0, 0, 2, 0, 0, 0, 0, 7],
            "twice",
        ),
        (&[0, 0, 5, 0, 0, 0x40, 0], "reserves"),
        (&[0, 0, 5, 0, 0, 0, 1], "shorter"),
        (&[0, 0, 5, 0, 0, 0, 0, 1], "longer"),
        (&[0, 0, 5, 0, 1, 0, 0], "ends before its last member"),
    ] {
        let message = rejection(&with(payload), MCC);
        assert!(message.contains(expected), "{payload:?}: {message}");
    }
    // The bytes of a series are one list, whatever its members hold.
    let whole = component_transform();
    let list = whole.main[3].1[7..].to_vec();
    let mut split = with(&join(&[0, 0, 5, 0, 1, 0, 1], &list[..5]));
    split.main.push((MCC, join(&[0, 1, 5], &list[5..])));
    assert_eq!(content(&split, MCC), content(&whole, MCC));
}

#[test]
fn references_must_name_what_the_headers_define() {
    // Without its array, collection, stage or bit depths, the transform fails.
    for (removed, culprit) in [(MCT, MCC), (MCC, MCO), (CBD, COD)] {
        let mut headers = component_transform();
        headers.main.retain(|(code, _)| *code != removed);
        rejection(&headers, culprit);
    }
    // Definitions in the first tile-part header serve that tile only.
    let mut headers = component_transform();
    let position = headers.main.iter().position(|(code, _)| *code == MCO);
    let order = headers.main.remove(position.unwrap());
    let array = headers.main.pop().unwrap();
    rejection(&headers, MCC);
    let collections = headers.main.remove(2);
    headers.tile_parts[0] = vec![array, collections, order];
    assert_eq!(signalling(&headers).tile_parts[0].segments.len(), 3);

    for (headers, code) in [
        (Headers::new(0x8080).main(COD, cod(0, 0, 0, 1, 9)), COD),
        (Headers::new(0x8020).main(COD, cod(0, 0, 0, 0x81, 1)), COD),
        // A tile's COD names an ADS, not the DFS of the main header.
        (
            Headers::new(0x8020)
                .main(DFS, [1, 2, 0x60])
                .tile(COD, cod(0, 0, 0, 0x81, 1)),
            COD,
        ),
        (Headers::new(0x8008).main(VMS, [0, 3, 1, 4, 2, 90, 64]), VMS),
        (Headers::new(0x8200).main(NLT, [0, 3, 7, 3]), NLT),
        (Headers::new(0x8400).main(RGN, [0, 3, 0, 4]), RGN),
        (
            Headers::new(0x8000).main(QCC, [3, 0x40, 64, 72, 72, 80]),
            QCC,
        ),
    ] {
        rejection(&headers, code);
    }
}

#[test]
fn non_linearities_are_typed() {
    let with = |payload: &[u8]| Headers::new(0x8200).main(NLT, payload);
    let depth = |bits_per_sample, signed| Part2ComponentDepth {
        bits_per_sample,
        signed,
    };
    assert_eq!(
        content(&with(&gamma_nlt()), NLT),
        Part2SegmentContent::NonLinearity {
            component: None,
            depth: depth(12, false),
            transform: Part2NonLinearity::Gamma([0x8000, 0x1_0000, 0, 0x1_0000, 0]),
        }
    );
    assert_eq!(
        content(&with(&[0, 1, 0x8f, 3]), NLT),
        Part2SegmentContent::NonLinearity {
            component: Some(1),
            depth: depth(16, true),
            transform: Part2NonLinearity::SignMagnitude,
        }
    );
    for (precision, table, values) in [
        (8, &[1, 2, 0xff][..], vec![1, 2, 0xff]),
        (9, &[0, 1, 0, 2, 1, 0xff], vec![1, 2, 0x1ff]),
        (
            32,
            &[0, 0, 0, 1, 0, 0, 0, 2, 0xff, 0xff, 0xff, 0xff],
            vec![1, 2, u32::MAX],
        ),
    ] {
        let head = [0xff, 0xff, 7, 2, 0, 2, 0, 0, 0, 3, 0, 0, 0, 9, precision];
        assert_eq!(
            content(&with(&join(&head, table)), NLT),
            Part2SegmentContent::NonLinearity {
                component: None,
                depth: depth(8, false),
                transform: Part2NonLinearity::LookUpTable {
                    minimum: 3,
                    maximum: 9,
                    precision,
                    values,
                },
            }
        );
    }
    for payload in [
        // A component index between those of components and "all".
        &[0x40, 0, 7, 3][..],
        // A 39-bit depth, and transform types 4 and 255.
        &[0xff, 0xff, 38, 3],
        &[0xff, 0xff, 7, 4],
        &[0xff, 0xff, 7, 0xff],
        // Tables of one point, of 8193 points and of 33-bit points.
        &[0xff, 0xff, 7, 2, 0, 0, 0, 0, 0, 3, 0, 0, 0, 9, 8, 1],
        &[0xff, 0xff, 7, 2, 0x20, 0, 0, 0, 0, 3, 0, 0, 0, 9, 8, 1],
        &[0xff, 0xff, 7, 2, 0, 1, 0, 0, 0, 3, 0, 0, 0, 9, 33, 1, 2],
        // A table value above its precision.
        &[0xff, 0xff, 7, 2, 0, 1, 0, 0, 0, 3, 0, 0, 0, 9, 7, 1, 0x80],
    ] {
        rejection(&with(payload), NLT);
    }
    for zero in [6, 9, 15] {
        let mut payload = gamma_nlt();
        payload[zero - 2..=zero].fill(0);
        assert!(rejection(&with(&payload), NLT).contains("zero"), "{zero}");
    }

    // One component's segment overrides the one for all components, and type
    // zero leaves the reconstructed depth.
    let headers = with(&[0, 1, 0x8f, 3])
        .main(NLT, gamma_nlt())
        .main(NLT, [0, 2, 3, 0]);
    assert_eq!(
        signalling(&headers).decoded_depths(),
        [depth(12, false), depth(16, true), depth(8, false)]
    );
}

#[test]
fn quantisation_and_offsets_are_typed() {
    use Part2QuantisationStyle as Style;

    let quantised = |style, deadzones: &[i16], steps: &[u16]| Part2Quantisation {
        style,
        guard_bits: 2,
        deadzones: deadzones.to_vec(),
        steps: steps.to_vec(),
    };
    for (rsiz, payload, values) in [
        (
            0x8002,
            &[0x43, 0xff, 0x9c, 0x48, 1][..],
            quantised(Style::DeadzoneAndStepDerived, &[-100], &[0x4801]),
        ),
        (
            0x8002,
            &[0x44, 0, 9, 0x48, 1, 0x50, 2],
            quantised(Style::DeadzoneDerived, &[9], &[0x4801, 0x5002]),
        ),
        (
            0x8002,
            &[0x45, 0, 9, 0x48, 1, 0xff, 0xff, 0x50, 2],
            quantised(Style::DeadzoneExpounded, &[9, -1], &[0x4801, 0x5002]),
        ),
        (
            0x8004,
            &[0x49, 0x48, 1],
            quantised(Style::TrellisDerived, &[], &[0x4801]),
        ),
        (
            0x8004,
            &[0x4a, 0x48, 1, 0x50, 2],
            quantised(Style::TrellisExpounded, &[], &[0x4801, 0x5002]),
        ),
    ] {
        let headers = Headers::new(rsiz).main(QCD, payload);
        assert_eq!(
            content(&headers, QCD),
            Part2SegmentContent::Quantisation {
                component: None,
                values: values.clone(),
            }
        );
        let headers = Headers::new(rsiz).main(QCC, join(&[2], payload));
        assert_eq!(
            content(&headers, QCC),
            Part2SegmentContent::Quantisation {
                component: Some(2),
                values: values.clone(),
            }
        );
        // The style is reserved without its capability.
        assert!(rejection(&Headers::new(0x8001).main(QCD, payload), QCD).contains("reserved"));
        let headers = Headers::new(rsiz | 0x0800).tile(QPC, join(&[2, 0x81, 1, 0], payload));
        assert_eq!(
            content(&headers, QPC),
            Part2SegmentContent::PrecinctQuantisation(Part2PrecinctQuantisation {
                component: Some(2),
                resolution_level: 1,
                precinct: 256,
                values,
            })
        );
    }
    let wide = |payload: &[u8]| content(&Headers::new(0x8001).main(DCO, payload), DCO);
    let float: Vec<u8> = [0.5_f32, -1.0, 2.0]
        .iter()
        .flat_map(|value| value.to_be_bytes())
        .collect();
    let double: Vec<u8> = [0.5_f64, -1.0, 2.0]
        .iter()
        .flat_map(|value| value.to_be_bytes())
        .collect();
    for (payload, elements) in [
        (vec![0, 1, 2, 255], Part2Elements::U8(vec![1, 2, 255])),
        (
            vec![1, 0, 5, 0xff, 0xfb, 0, 0],
            Part2Elements::I16(vec![5, -5, 0]),
        ),
        (join(&[2], &float), Part2Elements::F32(vec![0.5, -1.0, 2.0])),
        (
            join(&[3], &double),
            Part2Elements::F64(vec![0.5, -1.0, 2.0]),
        ),
    ] {
        assert_eq!(wide(&payload), Part2SegmentContent::DcOffsets(elements));
    }
    rejection(&Headers::new(0x8001).main(DCO, [4, 1, 2, 3]), DCO);
}

#[test]
fn masking_regions_and_styles_are_typed() {
    assert_eq!(
        content(
            &Headers::new(0x8008).main(VMS, [0, 1, 0x82, 3, 5, 90, 64]),
            VMS
        ),
        Part2SegmentContent::VisualMasking(Part2VisualMasking {
            component: Some(1),
            minimum_level: 2,
            respect_block_boundaries: true,
            window_width: 3,
            bits_retained: 5,
            alpha: 90,
            beta: 64,
        })
    );
    rejection(&Headers::new(0x8008).main(VMS, [0, 1, 33, 3, 5, 9, 6]), VMS);
    rejection(&Headers::new(0x8008).main(VMS, [0, 1, 2, 9, 5, 9, 6]), VMS);

    let region = |payload: &[u8]| Headers::new(0x8400).main(RGN, payload);
    let corners = [0, 0, 0, 1, 0, 0, 0, 2, 0, 0, 0, 3, 0, 0, 0, 4];
    for (payload, component, wide_selector, shape) in [
        (
            vec![1, 0, 9],
            Some(1),
            false,
            Part2RegionShape::MaximumShift,
        ),
        (
            vec![0, 1, 0, 9],
            Some(1),
            true,
            Part2RegionShape::MaximumShift,
        ),
        (
            vec![0xff, 0xff, 0, 9],
            None,
            true,
            Part2RegionShape::MaximumShift,
        ),
        (
            join(&[1, 1, 9], &corners),
            Some(1),
            false,
            Part2RegionShape::Rectangle([1, 2, 3, 4]),
        ),
        (
            join(&[0, 1, 2, 9], &corners),
            Some(1),
            true,
            Part2RegionShape::Ellipse([1, 2, 3, 4]),
        ),
    ] {
        let headers = region(&payload);
        assert_eq!(
            content(&headers, RGN),
            Part2SegmentContent::RegionOfInterest(Part2RegionOfInterest {
                component,
                wide_selector,
                shift: 9,
                shape,
            })
        );
        // The maximum shift method in its Part 1 form is no extension.
        assert_eq!(signalling(&headers).uses.is_empty(), payload.len() == 3);
    }
    rejection(&region(&join(&[1, 3, 9], &corners)), RGN);
    rejection(
        &Headers::new(0x8000).main(RGN, join(&[1, 1, 9], &corners)),
        RGN,
    );

    assert_eq!(
        content(&Headers::new(0x8020).main(DFS, [127, 5, 0x1b, 0x40]), DFS),
        Part2SegmentContent::DownsamplingStyle {
            index: 127,
            sub_levels: vec![0, 1, 2, 3, 1],
        }
    );
    assert_eq!(
        content(&Headers::new(0x8020).main(ADS, [1, 1, 0x80, 2, 0xd0]), ADS),
        Part2SegmentContent::DecompositionStyle {
            index: 1,
            sub_levels: vec![2],
            structure: vec![3, 1],
        }
    );
    for (code, index) in [(DFS, 128), (ADS, 0), (ADS, 128)] {
        rejection(&Headers::new(0x8020).main(code, [index, 0, 0]), code);
    }
}

#[test]
fn dfs_width_is_local_to_each_segment() {
    let with = |payload: &[u8]| Headers::new(0x8020).main(DFS, payload);
    for (index, count, packed) in [
        (1, 2, &[0x60][..]),
        (4, 4, &[0x6d]),
        (5, 5, &[0x6d, 0xc0]),
        (15, 8, &[0x6d, 0x97]),
        (15, 32, &[0x6d; 8]),
    ] {
        let compact = join(&[index, count], packed);
        let wide = join(&[0], &compact);
        assert_eq!(content(&with(&wide), DFS), content(&with(&compact), DFS));
        rejection(&with(&wide).main(DFS, compact), DFS);
        rejection(&Headers::new(0x8020).tile(DFS, wide.as_slice()), DFS);
        rejection(&Headers::new(0x8000).main(DFS, wide), DFS);
    }

    // The low byte of a wide index could count the splits of compact
    // index zero. These segments fit both lengths, even at the boundaries.
    for (index, count, packed) in [
        (5, 1, &[0x40][..]),
        (8, 4, &[0x6d]),
        (9, 5, &[0x6d, 0x40]),
        (12, 8, &[0x6d, 0x97]),
        (13, 9, &[0x6d, 0x97, 0x80]),
        (15, 12, &[0x6d, 0x97, 0x56]),
    ] {
        let headers = with(&join(&[0, index, count], packed));
        assert_eq!(
            refusal(&headers, DFS),
            Part2Extension::ArbitraryDecomposition.refusal()
        );
    }
    assert_eq!(
        refusal(&with(&[0, 0, 1, 0x40]), DFS),
        Part2Extension::ArbitraryDecomposition.refusal()
    );
    for payload in [
        &[][..],
        &[0],
        &[0, 1],
        &[0, 1, 2],
        &[0, 1, 2, 0x60, 0],
        &[0, 1, 5, 0x6d],
        &[0, 16, 2, 0x60],
        &[0, 127, 2, 0x60],
        &[1, 2],
        &[1, 2, 0x60, 0],
        &[1, 5, 0x6d],
    ] {
        rejection(&with(payload), DFS);
    }
}

#[test]
fn kernels_are_typed() {
    let with = |payload: &[u8]| Headers::new(0x80c0).main(ATK, payload);
    assert_eq!(
        content(&with(&kernel(2, false)), ATK),
        Part2SegmentContent::Kernel(Part2Kernel {
            index: 2,
            reversible: true,
            whole_sample_symmetric: false,
            symmetric_extension: true,
            starts_odd: false,
            scale: None,
            steps: vec![
                Part2AtkStep {
                    offset: -1,
                    exponent: 2,
                    coefficients: 2,
                },
                Part2AtkStep {
                    offset: 0,
                    exponent: 3,
                    coefficients: 2,
                },
            ],
            residues: Part2Elements::I8(vec![1, 4]),
            coefficients: Part2Elements::I8(vec![-3, -1, 1, 2]),
        })
    );
    // An irreversible kernel in each number format of Table A.28.
    for (format, one, elements) in [
        (0, vec![1], Part2Elements::I8(vec![1])),
        (1, vec![0, 1], Part2Elements::I16(vec![1])),
        (
            2,
            1.0_f32.to_be_bytes().to_vec(),
            Part2Elements::F32(vec![1.0]),
        ),
        (
            3,
            1.0_f64.to_be_bytes().to_vec(),
            Part2Elements::F64(vec![1.0]),
        ),
        (4, vec![7; 16], Part2Elements::F128(vec![[7; 16]])),
    ] {
        let payload = [&[0x68 | format, 9][..], &one, &[1, 1], &one].concat();
        let Part2SegmentContent::Kernel(parsed) = content(&with(&payload), ATK) else {
            panic!("ATK is not a kernel");
        };
        assert_eq!(parsed.scale, Some(elements.clone()));
        assert_eq!(parsed.coefficients, elements);
        assert!(parsed.starts_odd && parsed.whole_sample_symmetric && !parsed.reversible);
        assert!(parsed.residues.is_empty());
    }
    for (high, index) in [
        // Indices of the Part 1 kernels, reserved formats, the reserved bit,
        // and symmetric filters without a symmetric extension.
        (0x50, 0),
        (0x50, 1),
        (0x55, 2),
        (0x57, 2),
        (0xd0, 2),
        (0x18, 2),
    ] {
        let mut payload = kernel(index, false);
        payload[0] = high;
        assert!(rejection(&with(&payload), ATK).contains("reserves"));
    }
}

#[test]
fn coding_style_extensions_are_typed() {
    let style = |headers: &Headers, code| match content(headers, code) {
        Part2SegmentContent::CodingStyle(style) => style,
        other => panic!("not a coding style: {other:?}"),
    };
    let overlap =
        Headers::new(0x8010).main(COD, join(&cod(1, 0, 0, 1, 1), &[0x48, 0x07, 0x77, 0x88]));
    let parsed = style(&overlap, COD);
    assert_eq!(parsed.single_sample_overlap, Some(0x4807));
    assert_eq!(parsed.precincts, [0x77, 0x88]);
    let coc = Headers::new(0x8010)
        .main(COD, join(&cod(0, 0, 0, 1, 1), &[0, 0]))
        .main(COC, [2, 0, 0, 4, 4, 0, 1, 0, 0]);
    assert_eq!(style(&coc, COC).component, Some(2));
    assert_eq!(style(&coc, COC).single_sample_overlap, Some(0));
    // Reserved overlap bits, and a block overlap without its flag.
    for field in [[1, 0], [0x08, 0]] {
        let headers = Headers::new(0x8010).main(COD, join(&cod(0, 0, 0, 1, 1), &field));
        assert!(rejection(&headers, COD).contains("overlap"));
    }

    // With a decomposition style, the segment's length counts the precincts.
    let styled = Headers::new(0x8020)
        .main(DFS, [3, 2, 0x60])
        .main(COD, join(&cod(1, 0, 0, 0x83, 1), &[0x07, 0x77, 0x88]));
    assert_eq!(style(&styled, COD).precincts, [0x07, 0x77, 0x88]);
    assert_eq!(
        style(&styled, COD).decomposition,
        Part2Decomposition::Style(3)
    );
    for decomposition in [33, 0x80] {
        let headers = Headers::new(0x8020).main(COD, cod(0, 0, 0, decomposition, 1));
        assert!(rejection(&headers, COD).contains("reserved"));
    }

    let extended = |ccap2: [u8; 2], payload: Vec<u8>| {
        Headers::new(0xc000)
            .main(CAP, join(&[0x40, 0, 0, 0], &ccap2))
            .main(COD, payload)
    };
    let delayed = extended([0x80, 0], join(&cod(0x20, 0, 0, 1, 1), &[0, 3]));
    assert_eq!(style(&delayed, COD).bypass_delay, Some(3));
    for (headers, expected) in [
        (
            extended([0x80, 0], join(&cod(0x20, 0, 0, 1, 1), &[0, 4])),
            "reserves",
        ),
        (
            extended([0x40, 0], join(&cod(0x20, 0, 0, 1, 1), &[0, 3])),
            "capability",
        ),
        (extended([0x80, 0], cod(0x40, 0, 0, 1, 1)), "reserves"),
        (extended([0x80, 0], cod(0, 5, 0, 1, 1)), "progression"),
        (extended([0x40, 0], cod(0, 6, 0, 1, 1)), "progression"),
    ] {
        let message = rejection(&headers, COD);
        assert!(message.contains(expected), "{message}");
    }
    rejection(&extended([0x20, 0], cod(0, 0, 0, 1, 1)), CAP);

    // No COC layout holds the block coder extension fields.
    let for_component = extended([0x80, 0], cod(0, 0, 0, 1, 1)).main(COC, [0, 0x20, 1, 4, 4, 0, 1]);
    assert!(matches!(
        parse_part2_signalling(&for_component.bytes()),
        Err(CodestreamError::Unsupported { message, .. })
            if message == Part2Extension::BlockCoderExtensions.refusal()
    ));
    let undeclared = extended([0x40, 0], cod(0, 0, 0, 1, 1)).main(COC, [0, 0x20, 1, 4, 4, 0, 1]);
    assert!(rejection(&undeclared, COC).contains("only COD defines"));

    let changed = Headers::new(0xc000)
        .main(CAP, [0x40, 0, 0, 0, 0x40, 0])
        .main(POC, [0, 0, 0, 1, 2, 0, 5]);
    assert_eq!(
        content(&changed, POC),
        Part2SegmentContent::ProgressionChanges(vec![Part2ProgressionChange {
            resolutions: (0, 2),
            components: (0, 256),
            layer_end: 1,
            progression: Part2Progression::Prcl,
        }])
    );
    assert_eq!(
        signalling(&changed).uses[0].extension,
        Part2Extension::PrclProgression
    );
}

/// Where the text and its tables differ on a width, a segment that fits only
/// the reading not chosen is refused by name rather than misread.
#[test]
fn segments_of_the_other_reading_are_refused_by_name() {
    let overlap = Headers::new(0x8010).main(COD, join(&cod(0, 0, 0, 1, 1), &[0xc8]));
    assert_eq!(
        refusal(&overlap, COD),
        Part2Extension::SingleSampleOverlap.refusal()
    );
    let summed = Headers::new(0x8020).main(ADS, [1, 1, 0x80, 1]);
    assert_eq!(
        refusal(&summed, ADS),
        Part2Extension::ArbitraryDecomposition.refusal()
    );
    let mut bytes = Headers::new(0x8800).bytes();
    let sot = bytes
        .windows(2)
        .position(|pair| pair == [0xff, 0x90])
        .unwrap();
    bytes[sot + 3] = 10;
    bytes.drain(sot + 10..sot + 12);
    bytes[sot + 9] -= 2;
    assert!(matches!(
        parse_part2_signalling(&bytes),
        Err(CodestreamError::Unsupported { message, .. })
            if message == Part2Extension::PrecinctDependentQuantisation.refusal()
    ));
}

#[test]
fn precinct_lengths_are_typed_and_checked() {
    let with = |segments: &[&[u8]]| {
        let mut headers = Headers::new(0x8000).main(COD, cod(0, 2, 0, 1, 1));
        for payload in segments {
            headers = headers.tile(RLT, *payload);
        }
        headers
    };
    let described = with(&[
        &[0, 0, 0, 24, 0, 4, 0, 3],
        &[0x80, 0, 0, 0, 0, 1, 0, 2],
        &[0x80, 0, 0, 1, 0, 1, 0, 0],
    ]);
    let parsed = signalling(&described);
    assert_eq!(
        parsed.tile_parts[0].segments[0].content,
        Part2SegmentContent::PrecinctLengths(Part2PrecinctLengths::Index {
            total_bytes: 24,
            descriptors: vec![4, 3],
        })
    );
    assert_eq!(
        content(&described, RLT),
        Part2SegmentContent::PrecinctLengths(Part2PrecinctLengths::Lengths(vec![0x1_0000]))
    );
    for (segments, expected) in [
        (&[&[0x80, 0, 0, 2, 0, 1][..]][..], "reserves"),
        (&[&[0x80, 0, 0, 0, 1]], "whole number"),
        (&[&[0x80, 0, 0, 0]], "whole number"),
        (&[&[0x80, 0, 0, 1, 0, 1]], "whole number"),
        (&[&[0, 0, 0, 20, 0, 4]], "omits"),
        (&[&[0, 0, 0, 20, 0, 4], &[0x80, 0, 0, 0, 0, 1]], "differs"),
        // One segment of ten bytes with its marker, by Lrlt eight.
        (&[&[0, 0, 0, 8, 0, 2], &[0x80, 0, 0, 0, 0, 1]], "total size"),
        (
            &[&[0, 0, 0, 11, 0, 2], &[0x80, 0, 0, 0, 0, 1]],
            "total size",
        ),
        (
            &[&[0x80, 0, 0, 0, 0, 1], &[0, 0, 0, 20, 0, 4]],
            "only the first",
        ),
    ] {
        let message = rejection(&with(segments), RLT);
        assert!(message.contains(expected), "{message}");
    }
    let lengths = [0x80, 0, 0, 0, 0, 1];
    let mut layered = with(&[&lengths]);
    layered.main[0].1[1] = 0;
    assert!(rejection(&layered, RLT).contains("progression"));
    assert!(rejection(&with(&[&lengths]).tile(PPT, [0, 0]), RLT).contains("packed"));
    let split = with(&[&lengths])
        .tile(0xff64, [0, 1, 65])
        .tile(RLT, lengths);
    assert!(rejection(&split, RLT).contains("contiguous"));
    let mut late = with(&[]);
    late.tile_parts.push(vec![(RLT, lengths.to_vec())]);
    assert!(rejection(&late, RLT).contains("first tile-part"));
    assert!(rejection(&Headers::new(0x8000).main(RLT, lengths), RLT).contains("tile-part"));
    let mut packed_later = with(&[&lengths]);
    packed_later.tile_parts.push(vec![(PPT, vec![0, 0])]);
    assert!(rejection(&packed_later, RLT).contains("packed"));
}

/// Any POC takes precedence over any COD, and a tile's own over the main
/// header's.
#[test]
fn precinct_lengths_follow_the_progression_in_force() {
    const LRCP: u8 = 0;
    const RPCL: u8 = 2;
    let poc = |progression: u8| [0, 0, 0, 1, 1, 1, progression];
    // Main COD, main POC, tile COD, tile POC, and the POC of a second part.
    for (main_cod, main_poc, tile_cod, tile_poc, later_poc, accepted) in [
        (RPCL, None, None, None, None, true),
        (LRCP, None, None, None, None, false),
        (LRCP, None, Some(RPCL), None, None, true),
        (RPCL, None, Some(LRCP), None, None, false),
        (RPCL, Some(RPCL), Some(LRCP), None, None, true),
        (RPCL, Some(LRCP), Some(RPCL), None, None, false),
        (RPCL, Some(LRCP), None, None, None, false),
        (LRCP, Some(LRCP), Some(LRCP), Some(RPCL), None, true),
        (RPCL, Some(RPCL), Some(RPCL), Some(LRCP), None, false),
        (RPCL, None, None, Some(RPCL), Some(RPCL), true),
        (RPCL, None, None, Some(RPCL), Some(LRCP), false),
    ] {
        let mut headers = Headers::new(0x8000).main(COD, cod(0, main_cod, 0, 1, 1));
        if let Some(progression) = main_poc {
            headers = headers.main(POC, poc(progression));
        }
        if let Some(progression) = tile_cod {
            headers = headers.tile(COD, cod(0, progression, 0, 1, 1));
        }
        if let Some(progression) = tile_poc {
            headers = headers.tile(POC, poc(progression));
        }
        headers = headers.tile(RLT, [0x80, 0, 0, 0, 0, 1]);
        if let Some(progression) = later_poc {
            headers
                .tile_parts
                .push(vec![(POC, poc(progression).to_vec())]);
        }
        if accepted {
            signalling(&headers);
        } else {
            assert!(rejection(&headers, RLT).contains("progression"));
        }
    }
}

#[test]
fn placement_capabilities_and_repetition_are_enforced() {
    let mut exercised = BTreeSet::new();
    for (extension, headers) in extension_streams() {
        for (index, (code, payload)) in headers.main.iter().enumerate() {
            let marker = Marker::from_code(*code);
            let Some(rule) = segments::placement(marker) else {
                continue;
            };
            let mut repeated = headers.clone();
            repeated.main.insert(index, (*code, payload.clone()));
            // One component can have several shaped regions.
            if extension == Part2Extension::ArbitraryRegionOfInterest {
                assert_eq!(signalling(&repeated).uses.len(), 1);
            } else {
                rejection(&repeated, *code);
            }

            let mut second_part = headers.clone();
            second_part.tile_parts.push(vec![(*code, payload.clone())]);
            rejection(&second_part, *code);

            let mut in_tile = headers.clone().tile(*code, payload.clone());
            if !rule.first_tile_part {
                rejection(&in_tile, *code);
            }
            if rule.capability != 0 {
                exercised.insert(*code);
                in_tile = Headers::new(0x8000).main(*code, payload.clone());
                assert!(
                    rejection(&in_tile, *code).contains("does not declare"),
                    "{extension}"
                );
            }
        }
    }
    assert_eq!(
        exercised.into_iter().collect::<Vec<_>>(),
        [DCO, VMS, DFS, MCT, MCC, NLT, MCO, CBD, ATK]
    );
    assert!(
        rejection(&Headers::new(0x8000).tile(QPD, [1, 0, 0x40, 72]), QPD)
            .contains("does not declare")
    );
}

#[test]
fn tile_part_structure_is_checked() {
    let bytes = Headers::new(0x8000).bytes();
    let sot = bytes
        .windows(2)
        .position(|pair| pair == [0xff, 0x90])
        .unwrap();
    let mutated = |edits: &[(usize, u8)]| {
        let mut bytes = bytes.clone();
        for (offset, value) in edits {
            bytes[sot + offset] = *value;
        }
        parse_part2_signalling(&bytes)
    };
    for edits in [
        // Tile 1 of a one-tile grid, a skipped tile-part, TPsot not below
        // TNsot, a length inside the header and one past the input.
        &[(5, 1)][..],
        &[(10, 1)],
        &[(10, 0xff)],
        &[(9, 13)],
        &[(9, 200)],
        // A length that ends before EOC.
        &[(9, 14)],
    ] {
        assert!(mutated(edits).is_err(), "{edits:?}");
    }
    // A zero length runs to EOC.
    assert!(mutated(&[(9, 0)]).is_ok());

    let mut parts = Headers::new(0x8000);
    parts.tile_parts.push(Vec::new());
    let mut bytes = parts.bytes();
    assert!(parse_part2_signalling(&bytes).is_ok());
    for offset in 0..bytes.len() {
        if bytes[offset..].starts_with(&[0xff, 0x90]) {
            bytes[offset + 11] = 1;
        }
    }
    assert!(matches!(
        parse_part2_signalling(&bytes),
        Err(CodestreamError::InvalidMarker { message, .. }) if message.contains("TNsot")
    ));
    // Zero leaves the count open, and the others have to agree.
    let starts = bytes
        .windows(2)
        .enumerate()
        .filter(|(_, pair)| *pair == [0xff, 0x90])
        .map(|(offset, _)| offset)
        .collect::<Vec<_>>();
    for (totals, consistent) in [
        ([2, 2], true),
        ([0, 2], true),
        ([2, 0], true),
        ([2, 3], false),
    ] {
        for (start, total) in starts.iter().zip(totals) {
            bytes[start + 11] = total;
        }
        match parse_part2_signalling(&bytes) {
            Ok(_) => assert!(consistent, "{totals:?}"),
            Err(CodestreamError::InvalidMarker { message, .. }) => {
                assert!(!consistent && message.contains("consistent"), "{message}");
            }
            Err(error) => panic!("{error:?}"),
        }
    }
}

#[test]
fn source_limits_bound_the_walk() {
    let mut headers = component_transform();
    headers.tile_parts.push(Vec::new());
    let bytes = headers.bytes();
    let default = Part1SourceIndexLimits::default();
    let source = SliceSource::new(&bytes);
    for limits in [
        default.with_header_bytes(80),
        default.with_markers(4),
        default.with_tile_parts(1),
    ] {
        assert_eq!(
            refuse_used_extensions(&source, Some(limits)),
            Err(super::super::source_index_limit_error())
        );
    }

    struct Failing;
    impl CodestreamSource for Failing {
        fn len(&self) -> core::result::Result<u64, SourceError> {
            Ok(u64::MAX)
        }
        fn read_exact_at(
            &self,
            offset: u64,
            destination: &mut [u8],
        ) -> core::result::Result<(), SourceError> {
            Err(SourceError::new(
                super::super::source::SourceErrorKind::Io,
                offset,
                destination.len() as u64,
                0,
                "unreadable",
            ))
        }
    }
    assert!(matches!(
        refuse_used_extensions(&Failing, Some(default)),
        Err(CodestreamError::Source { .. })
    ));
}

/// Every prefix that ends inside a header or before the end of a tile-part is
/// an error, and never a panic.
#[test]
fn truncated_headers_fail_closed() {
    for (extension, headers) in extension_streams() {
        let bytes = headers.bytes();
        let complete = bytes.len() - 2;
        for len in 0..bytes.len() {
            let parsed = parse_part2_signalling(&bytes[..len]);
            match len {
                0..7 => assert_eq!(parsed, Ok(None), "{extension} {len}"),
                _ if len == complete => assert!(parsed.is_ok(), "{extension}"),
                _ => assert!(parsed.is_err(), "{extension} {len}"),
            }
            assert!(parse(&bytes[..len]).is_err(), "{extension} {len}");
        }
    }
}

/// A segment whose length says one byte less or more than its fields is an
/// error.
#[test]
fn wrong_segment_lengths_fail_closed() {
    for (extension, headers) in extension_streams() {
        for index in 0..headers.main.len() {
            let mut short = headers.clone();
            short.main[index].1.pop();
            assert!(
                parse_part2_signalling(&short.bytes()).is_err(),
                "{extension} {index}"
            );
            let mut long = headers.clone();
            long.main[index].1.push(0);
            assert!(
                parse_part2_signalling(&long.bytes()).is_err(),
                "{extension} {index}"
            );
        }
    }
    for payload in [&[][..], &[1], &[0; 200]] {
        for (code, rsiz) in [
            (DCO, 0x8001),
            (VMS, 0x8008),
            (ADS, 0x8020),
            (MCT, 0x8100),
            (MCC, 0x8100),
            (NLT, 0x8200),
            (CBD, 0x8100),
            (ATK, 0x8040),
        ] {
            assert!(
                parse_part2_signalling(&Headers::new(rsiz).main(code, payload).bytes()).is_err()
            );
        }
    }
}

/// Overwriting any header byte gives a result, not a panic, and whatever
/// parses can be described.
#[test]
fn mutated_headers_do_not_panic() {
    let mut accepted = 0_usize;
    let mut rejected = 0_usize;
    for (_, headers) in extension_streams() {
        let bytes = headers.bytes();
        for offset in 2..bytes.len() {
            let original = bytes[offset];
            let flipped = (0..8).map(|bit| original ^ 1 << bit);
            for value in [0, 1, 0x7f, 0x80, 0xff].into_iter().chain(flipped) {
                let mut mutated = bytes.clone();
                mutated[offset] = value;
                match parse_part2_signalling(&mutated) {
                    Ok(Some(signalling)) => {
                        accepted += 1;
                        let (described, count) = signalling.describe(4);
                        assert_eq!(described.len(), count.min(4));
                        assert_eq!(
                            signalling.decoded_depths().len(),
                            signalling
                                .component_depths()
                                .map_or(signalling.siz.components.len(), <[_]>::len)
                        );
                    }
                    Ok(None) => {}
                    Err(_) => rejected += 1,
                }
                let _ = parse(&mutated);
            }
        }
    }
    assert!(accepted > 1000 && rejected > 1000, "{accepted} {rejected}");
}
