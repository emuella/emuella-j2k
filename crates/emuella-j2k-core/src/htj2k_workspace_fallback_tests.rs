//! The general Part 1 fallback of [`decode_htj2k_with_workspace`]: a
//! component request that the native HTJ2K routes refuse as unsupported is
//! decoded as [`decode`] decodes it, while every request a native route or
//! the domain adapter serves, and every refusal the general path does not
//! take, is unchanged.
use super::*;

const WIDTH: u32 = 67;
const HEIGHT: u32 = 45;

/// A raw HTJ2K codestream or JPH file of three project-authored 8-bit
/// planes, lossless (one 5/3 level) or lossy.
fn rgb(lossy: bool, jph: bool) -> Vec<u8> {
    let planes = (0..3_u32)
        .map(|c| {
            (0..WIDTH * HEIGHT)
                .map(|i| ((i * (c + 3) + i / WIDTH * 7) % 251) as u8)
                .collect::<Vec<_>>()
        })
        .collect::<Vec<_>>();
    let info = ImageInfo::new(
        WIDTH,
        HEIGHT,
        3,
        SampleFormat::U8,
        ColorModel::Rgb,
        ComponentLayout::Planar,
    )
    .unwrap();
    let views = planes
        .iter()
        .map(|p| Plane::new(p, WIDTH, HEIGHT, WIDTH as usize, SampleFormat::U8).unwrap())
        .collect::<Vec<_>>();
    let view = ImageView::Planar {
        info: &info,
        planes: &views,
    };
    let lossless = Htj2kEncodeOptions::default().with_decomposition_levels(1);
    let rate = Htj2kLossyEncodeOptions {
        bits_per_pixel: 2.0,
    };
    match (lossy, jph) {
        (false, false) => encode_htj2k(view, &lossless),
        (false, true) => encode_htj2k_jph(view, &lossless),
        (true, false) => encode_htj2k_lossy(view, &rate),
        (true, true) => encode_htj2k_lossy_jph(view, &rate),
    }
    .unwrap()
}

/// A three-level reversible RCT codestream that every native HTJ2K route
/// refuses, so support classification admits it to the general path.
fn general_only() -> Vec<u8> {
    let samples = (0..64 * 64 * 3_u32)
        .map(|i| ((i * 13 + i / 192 * 5) % 251) as u8)
        .collect::<Vec<_>>();
    codestream::encode_htj2k_rgb_u8_reversible_mct_decomp_test_fixture(
        codestream::RgbU8Encode {
            width: 64,
            height: 64,
            samples: &samples,
            stride_bytes: 192,
        },
        3,
    )
    .unwrap()
}

fn high_component() -> Vec<u8> {
    codestream::encode_htj2k_high_component_test_fixture(17, 29, 257).unwrap()
}

fn components(indices: &[u16], layout: ComponentLayout) -> DecodeOptions {
    DecodeOptions {
        mode: DecodeMode::Components,
        requested_components: if indices.is_empty() {
            ComponentSelection::All
        } else {
            ComponentSelection::Indices(indices.to_vec())
        },
        target_layout: layout,
        ..DecodeOptions::default()
    }
}

fn planar(indices: &[u16]) -> DecodeOptions {
    components(indices, ComponentLayout::Planar)
}

fn one_layer(indices: &[u16]) -> DecodeOptions {
    DecodeOptions {
        max_quality_layers: Some(1),
        ..planar(indices)
    }
}

fn subset_refusal() -> J2kError {
    unsupported(
        UnsupportedFeature::ComponentLayout,
        "component-subset full decode is not enabled for this HTJ2K profile",
    )
}

#[test]
fn native_routes_keep_the_requests_they_serve() {
    let interleaved = components(&[], ComponentLayout::Interleaved);
    for (name, input, options, route) in [
        (
            "lossless raw",
            rgb(false, false),
            planar(&[]),
            DecodeRoute::HtLosslessNative,
        ),
        (
            "lossless raw",
            rgb(false, false),
            interleaved.clone(),
            DecodeRoute::HtLosslessNative,
        ),
        (
            "lossless JPH",
            rgb(false, true),
            planar(&[]),
            DecodeRoute::HtLosslessNative,
        ),
        (
            "lossy raw",
            rgb(true, false),
            planar(&[]),
            DecodeRoute::HtLossyFull,
        ),
        (
            "lossy JPH",
            rgb(true, true),
            interleaved,
            DecodeRoute::HtLossyFull,
        ),
    ] {
        let (image, served) = decode_with_route(&input, &options).unwrap();
        assert_eq!(served, route, "{name} {options:?}");
        let mut workspace = Htj2kDecodeWorkspace::new();
        let decoded = decode_htj2k_with_workspace(&input, &options, &mut workspace).unwrap();
        assert_eq!(decoded, Some(image), "{name} {options:?}");
        // The native routes retain their coefficients in the workspace.
        assert_ne!(workspace.coefficient_len(), 0, "{name} {options:?}");
    }
    // The domain adapter serves component zero of a high-component
    // codestream on the general path, which does not use the workspace.
    let (image, served) = decode_with_route(&high_component(), &planar(&[0])).unwrap();
    assert_eq!(served, DecodeRoute::GeneralPart1DomainAdapter);
    let mut workspace = Htj2kDecodeWorkspace::new();
    assert_eq!(
        decode_htj2k_with_workspace(&high_component(), &planar(&[0]), &mut workspace),
        Ok(Some(image))
    );
    assert_eq!(workspace.coefficient_len(), 0);
    // An all-component request outside the native profiles is still
    // declined, not decoded.
    for input in [high_component(), general_only()] {
        assert_eq!(
            decode_htj2k_with_workspace(&input, &planar(&[]), &mut Htj2kDecodeWorkspace::new()),
            Ok(None)
        );
    }
}

#[test]
fn refused_component_requests_decode_on_the_general_path_as_decode_does() {
    let lossless = rgb(false, false);
    let lossless_jph = rgb(false, true);
    let lossy = rgb(true, false);
    let lossy_jph = rgb(true, true);
    let high = high_component();
    let general = general_only();
    let interleaved = components(&[2, 0], ComponentLayout::Interleaved);
    let cases: [(&str, &[u8], DecodeOptions); 15] = [
        ("lossy raw", &lossy, planar(&[0])),
        ("lossy raw", &lossy, planar(&[1])),
        ("lossy raw", &lossy, interleaved.clone()),
        ("high component", &high, planar(&[1])),
        ("high component", &high, interleaved.clone()),
        ("general only", &general, planar(&[0])),
        ("general only", &general, interleaved),
        ("lossless raw", &lossless, one_layer(&[])),
        ("lossless JPH", &lossless_jph, one_layer(&[])),
        ("lossy raw", &lossy, one_layer(&[])),
        ("lossy JPH", &lossy_jph, one_layer(&[])),
        ("high component", &high, one_layer(&[0])),
        ("high component", &high, one_layer(&[])),
        ("general only", &general, one_layer(&[1])),
        ("lossless raw", &lossless, one_layer(&[2])),
    ];
    // One workspace serves native and general requests in turn.
    let mut shared = Htj2kDecodeWorkspace::new();
    for (name, input, options) in cases {
        assert!(
            matches!(
                native_only(input, &options),
                Err(J2kError::Unsupported { .. })
            ),
            "{name} {options:?}"
        );
        let (image, route) = decode_with_route(input, &options).unwrap();
        assert_eq!(route, DecodeRoute::GeneralPart1, "{name} {options:?}");
        let mut workspace = Htj2kDecodeWorkspace::new();
        let decoded = decode_htj2k_with_workspace(input, &options, &mut workspace).unwrap();
        assert_eq!(decoded.as_ref(), Some(&image), "{name} {options:?}");
        // The general path does not use the workspace.
        assert_eq!(workspace.coefficient_len(), 0, "{name} {options:?}");
        assert_eq!(
            decode_htj2k_with_workspace(input, &options, &mut shared).unwrap(),
            Some(image),
            "{name} {options:?}"
        );
        assert_eq!(
            decode_htj2k_with_workspace(&lossless, &planar(&[]), &mut shared).unwrap(),
            Some(decode(&lossless, &planar(&[])).unwrap())
        );
    }
}

#[test]
fn requests_the_general_path_does_not_serve_keep_the_native_refusal() {
    let lossless = rgb(false, false);
    let lossless_jph = rgb(false, true);
    let lossy = rgb(true, false);
    let lossy_jph = rgb(true, true);
    let lossy_subset = unsupported(
        UnsupportedFeature::ComponentLayout,
        "full-image irreversible HT requires all native components; rendered and subset output are not admitted",
    );
    for (name, input, options, refusal) in [
        // `decode` refuses a component subset of a wrapped lossy
        // codestream, and the general path does not take a wrapped
        // codestream that the native routes admit.
        ("lossy JPH", &lossy_jph, planar(&[0]), lossy_subset.clone()),
        // `decode` serves a component subset of a native lossless
        // codestream, raw or wrapped, on the native lossless route, not the
        // general path.
        (
            "lossless JPH",
            &lossless_jph,
            planar(&[1]),
            subset_refusal(),
        ),
        ("lossless raw", &lossless, planar(&[0]), subset_refusal()),
        (
            "lossless raw",
            &lossless,
            components(&[2, 0], ComponentLayout::Interleaved),
            subset_refusal(),
        ),
        // Rendered requests are outside the fallback.
        ("lossy raw", &lossy, DecodeOptions::default(), lossy_subset),
        // `decode` refuses a component index outside the image.
        ("lossless raw", &lossless, planar(&[3]), subset_refusal()),
    ] {
        assert_eq!(
            native_only(input, &options),
            Err(refusal.clone()),
            "{name} {options:?}"
        );
        assert_eq!(
            decode_htj2k_with_workspace(input, &options, &mut Htj2kDecodeWorkspace::new()),
            Err(refusal),
            "{name} {options:?}"
        );
    }
    assert!(decode(&lossy_jph, &planar(&[0])).is_err());
    for (input, options) in [
        (&lossless_jph, planar(&[1])),
        (&lossless, planar(&[0])),
        (&lossless, components(&[2, 0], ComponentLayout::Interleaved)),
    ] {
        let (_, route) = decode_with_route(input, &options).unwrap();
        assert_eq!(route, DecodeRoute::HtLosslessNative, "{options:?}");
    }
    assert!(!matches!(
        decode(&lossless, &planar(&[3])),
        Ok(_) | Err(J2kError::Unsupported { .. })
    ));
}

/// The result of the native HTJ2K routes alone, without the fallback.
fn native_only(input: &[u8], options: &DecodeOptions) -> Result<Option<Image>> {
    let (metadata, general) = inspect_with_general_part1(input, &InspectOptions::default())?;
    enforce_decode_limits(input, &metadata, options)?;
    decode_native_htj2k_with_workspace(
        input,
        &metadata,
        options,
        &general,
        &mut Htj2kDecodeWorkspace::new(),
    )
}

#[test]
fn damaged_input_keeps_its_error() {
    let entropy = codestream::encode_htj2k_high_component_entropy_failure_test_fixture().unwrap();
    let mut lossy = rgb(true, false);
    // Invalidate the final cleanup segment's termination length, leaving
    // marker and packet headers intact.
    let end = lossy.len() - 2;
    lossy[end - 1] = 0;
    lossy[end - 2] &= 0xf0;
    let decode_error = |input: &[u8], options: &DecodeOptions| decode(input, options).unwrap_err();
    // A native route fails on the damaged data, and `decode` does not serve
    // the request on the general path either, so the native error stands.
    // For the lossy codestream, `decode` retries the native refusal on the
    // general path, which refuses the damaged data in its own terms.
    for (name, input, options) in [
        ("high component", &entropy, planar(&[0])),
        ("high component", &entropy, planar(&[1])),
        ("lossy raw", &lossy, planar(&[])),
    ] {
        let error = native_only(input, &options).unwrap_err();
        assert_eq!(
            decode_htj2k_with_workspace(input, &options, &mut Htj2kDecodeWorkspace::new()),
            Err(error),
            "{name} {options:?}"
        );
        assert!(decode(input, &options).is_err(), "{name} {options:?}");
    }
    assert!(matches!(
        decode_error(&lossy, &planar(&[])),
        J2kError::InvalidInput { .. }
    ));
    // The damage lies outside component zero, which the general path
    // decodes for `decode` and for the fallback alike.
    let options = planar(&[0]);
    let (image, route) = decode_with_route(&lossy, &options).unwrap();
    assert_eq!(route, DecodeRoute::GeneralPart1);
    assert_eq!(
        decode_htj2k_with_workspace(&lossy, &options, &mut Htj2kDecodeWorkspace::new()),
        Ok(Some(image))
    );
}

#[test]
fn classic_input_keeps_the_native_refusal() {
    let (width, height) = (40, 24);
    let planes = (0..3_u32)
        .map(|c| {
            (0..width * height)
                .map(|i| ((i * (c + 3)) % 251) as u8)
                .collect::<Vec<_>>()
        })
        .collect::<Vec<_>>();
    let info = ImageInfo::new(
        width,
        height,
        3,
        SampleFormat::U8,
        ColorModel::Rgb,
        ComponentLayout::Planar,
    )
    .unwrap();
    let views = planes
        .iter()
        .map(|p| Plane::new(p, width, height, width as usize, SampleFormat::U8).unwrap())
        .collect::<Vec<_>>();
    let samples = (0..32 * 32_u32)
        .map(|i| ((i * 7 + i / 32 * 3) % 251) as u8)
        .collect::<Vec<_>>();
    let two_layer = codestream::encode_grayscale_u8_two_decomp_quality_layer_test_fixture(
        codestream::GrayscaleU8Encode {
            width: 32,
            height: 32,
            samples: &samples,
            stride_bytes: 32,
        },
    )
    .unwrap()
    .two_layer_codestream;
    let mut cases = vec![(
        InputFormat::J2kCodestream,
        two_layer,
        DecodeOptions {
            max_quality_layers: Some(1),
            ..components(&[], ComponentLayout::Interleaved)
        },
    )];
    for format in [OutputFormat::J2kCodestream, OutputFormat::Jp2] {
        let bytes = encode(
            ImageView::Planar {
                info: &info,
                planes: &views,
            },
            &EncodeOptions::default().with_format(format),
        )
        .unwrap();
        let expected = inspect(&bytes, &InspectOptions::default()).unwrap().format;
        cases.push((expected, bytes.clone(), planar(&[1])));
        cases.push((
            expected,
            bytes,
            components(&[2, 0], ComponentLayout::Interleaved),
        ));
    }
    for (format, input, options) in cases {
        assert_eq!(
            inspect(&input, &InspectOptions::default()).unwrap().format,
            format
        );
        // `decode` serves these requests on the general path, but this
        // HTJ2K entry point does not decode classic input.
        let (_, route) = decode_with_route(&input, &options).unwrap();
        assert_eq!(route, DecodeRoute::GeneralPart1, "{format:?} {options:?}");
        let refusal = native_only(&input, &options).unwrap_err();
        assert!(
            matches!(refusal, J2kError::Unsupported { .. }),
            "{format:?} {options:?}"
        );
        assert_eq!(
            decode_htj2k_with_workspace(&input, &options, &mut Htj2kDecodeWorkspace::new()),
            Err(refusal),
            "{format:?} {options:?}"
        );
    }
}

/// The first plane of a planar decode.
fn first_plane(image: &Image) -> &[u8] {
    let ImageData::Planes(planes) = &image.data else {
        panic!("planar output");
    };
    &planes[0]
}

/// One former shape of a retired route: `request` names `route` and, when
/// given, decodes component zero to `expected`, and the workspace API returns
/// the same image without retaining coefficients.
fn assert_workspace_serves(
    input: &[u8],
    request: &DecodeOptions,
    route: DecodeRoute,
    expected: Option<&[u8]>,
    context: &str,
) {
    let (image, served) = decode_with_route(input, request).unwrap();
    assert_eq!(served, route, "{context} {request:?}");
    if let Some(expected) = expected {
        assert_eq!(first_plane(&image), expected, "{context} {request:?}");
    }
    let mut workspace = Htj2kDecodeWorkspace::new();
    assert_eq!(
        decode_htj2k_with_workspace(input, request, &mut workspace),
        Ok(Some(image)),
        "{context} {request:?}"
    );
    assert_eq!(workspace.coefficient_len(), 0, "{context} {request:?}");
}

/// The shapes of the retired high-component route (R5): every component
/// count, precision, region of interest and progression split of its
/// fixtures, and the discarded and inherited segments it admitted. The
/// workspace API serves component zero through the domain adapter, with the
/// samples of an independent oracle where one exists.
#[test]
fn former_high_component_shapes_are_served_by_the_workspace_api() {
    let request = planar(&[0]);
    let adapter = DecodeRoute::GeneralPart1DomainAdapter;
    for (count, split, roi, shift, width, height, bits, signed) in [
        (4_u16, 2_u16, 3_u16, 1_u8, 17_u32, 29_u32, 8_u8, false),
        (255, 127, 254, 3, 1, 1, 12, true),
        (256, 255, 255, 11, 3, 5, 16, false),
        (257, 256, 256, 15, 7, 3, 16, true),
        (257, 128, 3, 11, 1, 1, 8, false),
        (9, 4, 8, 7, 64, 64, 8, true),
    ] {
        let input = codestream::encode_htj2k_high_component_layout_test_fixture(
            width, height, count, bits, signed, roi, shift, split,
        )
        .unwrap();
        let oracle =
            codestream::htj2k_high_component_layout_test_oracle(width, height, bits, signed)
                .unwrap();
        assert_workspace_serves(
            &input,
            &request,
            adapter,
            Some(&oracle),
            &format!("layout {count} {split} {roi} {shift} {width}x{height} {bits} {signed}"),
        );
    }
    for (width, height, count, bits, signed) in [
        (17, 29, 257, 8, false),
        (64, 64, 4, 8, false),
        (33, 17, 100, 8, false),
        (64, 64, 257, 8, false),
        (17, 29, 257, 12, true),
        (17, 29, 257, 16, false),
        (17, 29, 257, 16, true),
    ] {
        let input = codestream::encode_htj2k_high_component_precision_test_fixture(
            width, height, count, bits, signed,
        )
        .unwrap();
        assert_workspace_serves(
            &input,
            &request,
            adapter,
            None,
            &format!("precision {width}x{height}x{count} {bits} {signed}"),
        );
    }
    let [coded, discarded, inherited] =
        codestream::encode_htj2k_high_component_discard_test_fixtures().unwrap();
    let samples = first_plane(&decode(&coded, &request).unwrap()).to_vec();
    for (name, input) in [
        ("as coded", coded),
        ("discarded", discarded),
        ("inherited", inherited),
    ] {
        assert_workspace_serves(&input, &request, adapter, Some(&samples), name);
    }
}

/// The shapes of the retired native component grid (R6): component zero of
/// its three-component MCT grids, with implicit and explicit precincts,
/// served through the domain adapter, and its single-component subsampled
/// grids, served by the general Part 1 path. The workspace API returns the
/// codestream component-zero samples that each fixture codes.
#[test]
fn former_native_component_grid_shapes_are_served_by_the_workspace_api() {
    use codestream::Htj2kNativeGridFixture as Fixture;
    let mut cases = Vec::new();
    for (origin, tile_origin, sampling) in [
        ((0, 0), (0, 0), (4, 4)),
        ((31, 23), (0, 0), (4, 3)),
        ((63, 47), (32, 24), (4, 3)),
    ] {
        for explicit in [false, true] {
            cases.push((
                Fixture::Mct {
                    origin,
                    tile_origin,
                    sampling,
                    explicit,
                },
                DecodeRoute::GeneralPart1DomainAdapter,
            ));
        }
    }
    for (origin, sampling) in [
        ((0, 0), (2, 1)),
        ((0, 0), (1, 3)),
        ((1023, 1534), (2, 3)),
        ((2047, 1023), (4, 2)),
    ] {
        cases.push((
            Fixture::Single { origin, sampling },
            DecodeRoute::GeneralPart1,
        ));
    }
    for origin in [(0, 0), (1023, 512)] {
        for precinct in [0x66, 0x77] {
            cases.push((
                Fixture::SingleExplicitPrecincts { origin, precinct },
                DecodeRoute::GeneralPart1,
            ));
        }
    }
    for fixture in [
        Fixture::SingleEightSamplePhase,
        Fixture::SingleSixLayers,
        Fixture::SingleMainCocAndQcc,
    ] {
        cases.push((fixture, DecodeRoute::GeneralPart1));
    }
    for (fixture, route) in cases {
        let (input, samples) =
            codestream::encode_htj2k_native_grid_variant_test_fixture(fixture).unwrap();
        let context = format!("{fixture:?}");
        assert_workspace_serves(&input, &planar(&[0]), route, Some(&samples), &context);
        if route == DecodeRoute::GeneralPart1 {
            // The single component is the whole image.
            assert_workspace_serves(&input, &planar(&[]), route, Some(&samples), &context);
            assert_reference_sized_plane_is_refused(&input, &context);
        }
    }
}

/// A planar target whose plane has the reference image's dimensions, not the
/// subsampled component's, is refused before any sample is written.
fn assert_reference_sized_plane_is_refused(input: &[u8], context: &str) {
    let request = planar(&[0]);
    let info = decode_shape(input, &request).unwrap().image_info().unwrap();
    let image = decode(input, &request).unwrap();
    assert_ne!(
        (
            image.component_info[0].width,
            image.component_info[0].height
        ),
        (info.width, info.height),
        "{context}"
    );
    let stride = usize::try_from(info.width).unwrap();
    let mut samples = vec![0xa5_u8; stride * usize::try_from(info.height).unwrap()];
    {
        let mut planes = vec![
            PlaneMut::new(
                &mut samples,
                info.width,
                info.height,
                stride,
                info.sample_format,
            )
            .unwrap(),
        ];
        let mut target = ImageViewMut::Planar {
            info: &info,
            planes: &mut planes,
        };
        assert!(
            matches!(
                decode_into(input, &mut target, &request),
                Err(J2kError::InvalidParameter {
                    parameter: "plane",
                    ..
                })
            ),
            "{context}"
        );
    }
    assert!(samples.iter().all(|byte| *byte == 0xa5), "{context}");
}
