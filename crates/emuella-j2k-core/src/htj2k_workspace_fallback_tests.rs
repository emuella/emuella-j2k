//! The general Part 1 fallback of [`decode_htj2k_with_workspace`]: a
//! component request that the native HTJ2K routes refuse as unsupported is
//! decoded as [`decode`] decodes it, while every request a native route
//! serves, and every refusal the general path does not take, is unchanged.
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
        (
            "high component",
            high_component(),
            planar(&[0]),
            DecodeRoute::HtHighComponent,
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
