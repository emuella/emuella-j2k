//! Synthetic vectors for the general JP2 presentation: colour
//! specification, palette, component mapping and channel definitions
//! (ISO/IEC 15444-1:2024 I.5.3.3 to I.5.3.6, retrieval revision
//! `34e5d1639b9f121807e620c001893ca9d2c8f977`, PDF pages 171 to 178) applied
//! to codestreams only the general Part 1 path decodes, and component-mode
//! decoding of such JP2 files. JPH files present the same way
//! (ISO/IEC 15444-15:2019 Annex D, retrieval revision
//! `10baf9472429d52f5d6b5f9b7a892dbed395b1db`, PDF pages 62 to 64), with
//! HTJ2K codestreams from the same encoder's HT code-block mode.
//!
//! Codestreams come from the project's lossless synthetic encoder, so every
//! expected sample is computed here from the encoder's input samples and the
//! authored palette, independently of the decoder.
use emuella_j2k_codestream::ProgressionOrder;
use emuella_j2k_codestream::general_part1_fixture::{
    SyntheticComponent, SyntheticPacketLengths, SyntheticSpec, encode, synthetic_component,
    synthetic_component_around_centre,
};
use emuella_j2k_core::*;
use emuella_j2k_test_support::native_planes::jp2_box;

#[path = "general_presentation/parts.rs"]
mod parts;

const W: u32 = 13;
const H: u32 = 7;

/// Two quality layers in PCRL order with SOP and EPH markers, which no
/// profile-scoped route accepts.
fn spec() -> SyntheticSpec {
    let mut spec = SyntheticSpec::new(W, H);
    spec.layers = 2;
    spec.progression = ProgressionOrder::Pcrl;
    spec.sop = true;
    spec.eph = true;
    spec
}

fn component(bits: u8, signed: bool, seed: u32) -> SyntheticComponent {
    synthetic_component(bits, signed, W, H, seed)
}

/// A JP2 file with an enumerated colour specification and `extra` boxes
/// after it.
fn jp2(
    codestream: &[u8],
    components: &[&SyntheticComponent],
    colour: u32,
    extra: &[Vec<u8>],
) -> Vec<u8> {
    let mut colr = vec![1, 0, 0];
    colr.extend(colour.to_be_bytes());
    jp2_colr(codestream, components, &colr, extra)
}

/// A JP2 file whose first colour specification box holds `colr`, with
/// `extra` boxes after it.
fn jp2_colr(
    codestream: &[u8],
    components: &[&SyntheticComponent],
    colr: &[u8],
    extra: &[Vec<u8>],
) -> Vec<u8> {
    file(*b"jp2 ", codestream, components, Some(colr), extra)
}

/// [`spec`] with every code-block coded as HT, giving an HTJ2K codestream.
fn ht_spec() -> SyntheticSpec {
    let mut spec = spec();
    spec.code_block_style = 0x40;
    spec
}

/// A JPH file with an enumerated colour specification, or none, which
/// sets the header's unknown-colourspace flag (15444-15 D.2).
fn jph(
    codestream: &[u8],
    components: &[&SyntheticComponent],
    colour: Option<u32>,
    extra: &[Vec<u8>],
) -> Vec<u8> {
    let colr = colour.map(|colour| {
        let mut colr = vec![1, 0, 0];
        colr.extend(colour.to_be_bytes());
        colr
    });
    file(*b"jph ", codestream, components, colr.as_deref(), extra)
}

/// A JP2-family file of `brand` whose header holds `colr` when given.
fn file(
    brand: [u8; 4],
    codestream: &[u8],
    components: &[&SyntheticComponent],
    colr: Option<&[u8]>,
    extra: &[Vec<u8>],
) -> Vec<u8> {
    let depth = |component: &SyntheticComponent| {
        (component.bits_per_sample - 1) | (u8::from(component.signed) << 7)
    };
    let uniform = components.iter().all(|c| depth(c) == depth(components[0]));
    let mut ihdr = Vec::new();
    ihdr.extend(H.to_be_bytes());
    ihdr.extend(W.to_be_bytes());
    ihdr.extend((components.len() as u16).to_be_bytes());
    ihdr.extend([
        if uniform { depth(components[0]) } else { 255 },
        7,
        u8::from(colr.is_none()),
        0,
    ]);
    let mut header = jp2_box(*b"ihdr", &ihdr);
    if !uniform {
        let depths = components.iter().map(|c| depth(c)).collect::<Vec<_>>();
        header.extend(jp2_box(*b"bpcc", &depths));
    }
    if let Some(colr) = colr {
        header.extend(jp2_box(*b"colr", colr));
    }
    header.extend(extra.concat());
    let mut ftyp = brand.to_vec();
    ftyp.extend([0; 4]);
    ftyp.extend(brand);
    let mut bytes = jp2_box(*b"jP  ", &[13, 10, 135, 10]);
    bytes.extend(jp2_box(*b"ftyp", &ftyp));
    bytes.extend(jp2_box(*b"jp2h", &header));
    bytes.extend(jp2_box(*b"jp2c", codestream));
    bytes
}

/// A palette whose columns have the given (precision, signed) and whose
/// values are `columns[c][entry]`, each stored big-endian in whole bytes.
fn pclr(precisions: &[(u8, bool)], columns: &[Vec<i64>]) -> Vec<u8> {
    let entries = columns[0].len();
    let mut bytes = (entries as u16).to_be_bytes().to_vec();
    bytes.push(precisions.len() as u8);
    bytes.extend(
        precisions
            .iter()
            .map(|&(bits, signed)| (bits - 1) | (u8::from(signed) << 7)),
    );
    for entry in 0..entries {
        for (&(bits, _), column) in precisions.iter().zip(columns) {
            let width = usize::from(bits).div_ceil(8);
            let stored = (column[entry] as u64) & ((1_u64 << bits) - 1);
            bytes.extend(&stored.to_be_bytes()[8 - width..]);
        }
    }
    jp2_box(*b"pclr", &bytes)
}

/// Component mapping entries as (component, palette column), `None` for a
/// directly used component.
fn cmap(entries: &[(u16, Option<u8>)]) -> Vec<u8> {
    let mut bytes = Vec::new();
    for &(source, column) in entries {
        bytes.extend(source.to_be_bytes());
        bytes.extend(match column {
            Some(column) => [1, column],
            None => [0, 0],
        });
    }
    jp2_box(*b"cmap", &bytes)
}

/// Channel definitions as (channel, type, association).
fn cdef(entries: &[(u16, u16, u16)]) -> Vec<u8> {
    let mut bytes = (entries.len() as u16).to_be_bytes().to_vec();
    for &(channel, kind, association) in entries {
        bytes.extend(channel.to_be_bytes());
        bytes.extend(kind.to_be_bytes());
        bytes.extend(association.to_be_bytes());
    }
    jp2_box(*b"cdef", &bytes)
}

/// Deterministic values spanning a column of `bits` precision.
fn column(entries: usize, bits: u8, signed: bool, seed: u64) -> Vec<i64> {
    let range = 1_i64 << bits;
    (0..entries as u64)
        .map(|entry| {
            let value =
                (entry.wrapping_mul(2_654_435_761).wrapping_add(seed * 977) % range as u64) as i64;
            if signed { value - range / 2 } else { value }
        })
        .collect()
}

fn format(bits: u8, signed: bool) -> SampleFormat {
    SampleFormat::with_byte_order(bits, signed, (bits > 8).then_some(SampleEndian::Little)).unwrap()
}

/// One expected output plane: samples stored little-endian, sign-extended to
/// whole bytes.
struct Plane {
    format: SampleFormat,
    bytes: Vec<u8>,
}

fn plane(bits: u8, signed: bool, values: impl IntoIterator<Item = i64>) -> Plane {
    let width = usize::from(bits).div_ceil(8);
    Plane {
        format: format(bits, signed),
        bytes: values
            .into_iter()
            .flat_map(|value| value.to_le_bytes()[..width].to_vec())
            .collect(),
    }
}

fn direct(component: &SyntheticComponent) -> Plane {
    plane(
        component.bits_per_sample,
        component.signed,
        component.samples.iter().copied(),
    )
}

fn through(index: &SyntheticComponent, bits: u8, signed: bool, table: &[i64]) -> Plane {
    plane(
        bits,
        signed,
        index.samples.iter().map(|i| table[*i as usize]),
    )
}

fn interleave(planes: &[Plane]) -> Vec<u8> {
    let bytes = planes[0].format.bytes_per_sample();
    let pixels = (W * H) as usize;
    (0..pixels)
        .flat_map(|pixel| {
            planes
                .iter()
                .flat_map(move |plane| plane.bytes[pixel * bytes..(pixel + 1) * bytes].to_vec())
        })
        .collect()
}

/// The input renders through the general Part 1 path as `model` with the
/// expected planes, in both layouts when the formats agree, and its shape,
/// caller-owned output and parts agree with the owned image.
#[track_caller]
fn renders(input: &[u8], model: ColorModel, expected: &[Plane]) {
    assert_eq!(
        inspect(input, &InspectOptions::default()).unwrap().support,
        SupportStatus::Supported
    );
    renders_with(input, &DecodeOptions::default(), model, expected);
}

/// As [`renders`], with `base` options and without inspection.
#[track_caller]
fn renders_with(input: &[u8], base: &DecodeOptions, model: ColorModel, expected: &[Plane]) {
    let uniform = expected
        .iter()
        .all(|plane| plane.format == expected[0].format);
    let options = |layout| base.clone().with_target_layout(layout);
    let (image, route) = decode_with_route(input, &options(ComponentLayout::Planar)).unwrap();
    assert_eq!(route, DecodeRoute::GeneralPart1);
    assert_eq!(
        (
            image.info.width,
            image.info.height,
            image.info.components,
            image.info.color_model
        ),
        (W, H, expected.len() as u16, model)
    );
    assert_eq!(
        image
            .component_info
            .iter()
            .map(|info| info.sample_format)
            .collect::<Vec<_>>(),
        expected
            .iter()
            .map(|plane| plane.format)
            .collect::<Vec<_>>()
    );
    let ImageData::Planes(planes) = &image.data else {
        panic!("planar output expected")
    };
    for (index, (actual, plane)) in planes.iter().zip(expected).enumerate() {
        assert_eq!(actual, &plane.bytes, "channel {index}");
    }
    for layout in [ComponentLayout::Planar, ComponentLayout::Interleaved] {
        let options = options(layout);
        if layout == ComponentLayout::Interleaved && !uniform {
            for error in [
                decode(input, &options).unwrap_err(),
                decode_shape(input, &options).unwrap_err(),
                decode_rendered_description(input, &options).unwrap_err(),
            ] {
                assert!(matches!(
                    error,
                    J2kError::Unsupported {
                        feature: UnsupportedFeature::ComponentLayout,
                        ..
                    }
                ));
            }
            continue;
        }
        let shape = decode_shape(input, &options).unwrap();
        assert_eq!(
            (
                shape.width,
                shape.height,
                shape.output_components,
                shape.sample_format,
                shape.layout,
                shape.color_model,
                shape.mode
            ),
            (
                W,
                H,
                expected.len() as u16,
                expected[0].format,
                layout,
                model,
                DecodeMode::Rendered
            )
        );
        let description = decode_rendered_description(input, &options).unwrap();
        assert_eq!(description.channels, image.component_info);
        assert!(
            description
                .channels
                .iter()
                .all(|c| c.source_component.is_none())
        );
        if layout == ComponentLayout::Interleaved {
            let image = decode(input, &options).unwrap();
            assert_eq!(description.image, image.info);
            assert_eq!(image.data, ImageData::Interleaved(interleave(expected)));
        } else {
            assert_eq!(description.image, image.info);
        }
    }
    caller(input, base, model, expected);
    parts::agree(input, base);
}

/// Caller-owned output is written for one sample format across the
/// channels and refused, before mutation, otherwise.
#[track_caller]
fn caller(input: &[u8], base: &DecodeOptions, model: ColorModel, expected: &[Plane]) {
    let options = |layout| base.clone().with_target_layout(layout);
    let uniform = expected
        .iter()
        .all(|plane| plane.format == expected[0].format);
    let (width, height) = (W as usize, H as usize);
    let count = expected.len() as u16;
    let check = |result: Result<()>| {
        if uniform {
            result.unwrap();
        } else {
            assert!(matches!(
                result,
                Err(J2kError::Unsupported {
                    feature: UnsupportedFeature::ComponentLayout,
                    ..
                })
            ));
        }
    };

    // Planar targets, each in its channel's own format.
    let mut buffers = expected
        .iter()
        .map(|plane| vec![0x6d; (width * plane.format.bytes_per_sample() + 3) * height])
        .collect::<Vec<_>>();
    {
        let mut views = buffers
            .iter_mut()
            .zip(expected)
            .map(|(buffer, plane)| {
                let stride = width * plane.format.bytes_per_sample() + 3;
                PlaneMut::new(buffer, W, H, stride, plane.format).unwrap()
            })
            .collect::<Vec<_>>();
        let info = ImageInfo::new(
            W,
            H,
            count,
            expected[0].format,
            model,
            ComponentLayout::Planar,
        )
        .unwrap();
        check(decode_into(
            input,
            &mut ImageViewMut::Planar {
                info: &info,
                planes: &mut views,
            },
            &options(ComponentLayout::Planar),
        ));
    }
    for (buffer, plane) in buffers.iter().zip(expected) {
        let row = width * plane.format.bytes_per_sample();
        for y in 0..height {
            let line = &buffer[y * (row + 3)..(y + 1) * (row + 3)];
            if uniform {
                assert_eq!(&line[..row], &plane.bytes[y * row..(y + 1) * row]);
            } else {
                assert!(line[..row].iter().all(|byte| *byte == 0x6d));
            }
            assert!(line[row..].iter().all(|byte| *byte == 0x6d));
        }
    }
    if !uniform {
        return;
    }

    let bytes = expected[0].format.bytes_per_sample();
    let row = width * bytes * expected.len();
    let stride = row + 5;
    let mut buffer = vec![0x6d; stride * height];
    let info = ImageInfo::new(
        W,
        H,
        count,
        expected[0].format,
        model,
        ComponentLayout::Interleaved,
    )
    .unwrap();
    decode_into(
        input,
        &mut ImageViewMut::Interleaved {
            info: &info,
            samples: &mut buffer,
            stride_bytes: stride,
        },
        &options(ComponentLayout::Interleaved),
    )
    .unwrap();
    let packed = interleave(expected);
    for y in 0..height {
        assert_eq!(
            &buffer[y * stride..y * stride + row],
            &packed[y * row..(y + 1) * row]
        );
        assert!(
            buffer[y * stride + row..(y + 1) * stride]
                .iter()
                .all(|byte| *byte == 0x6d)
        );
    }
}

#[track_caller]
fn refused(input: &[u8], feature: UnsupportedFeature) {
    refused_with(input, &DecodeOptions::default(), feature);
}

/// A decode and its shape are refused alike.
#[track_caller]
fn refused_with(input: &[u8], options: &DecodeOptions, feature: UnsupportedFeature) {
    let error = decode(input, options).unwrap_err();
    assert!(
        matches!(&error, J2kError::Unsupported { feature: actual, .. } if *actual == feature),
        "{error:?}"
    );
    if options.any_icc_profile.is_some() {
        assert_eq!(decode_shape(input, options).unwrap_err(), error);
    }
}

#[test]
fn palette_columns_of_every_width_render_as_stored() {
    // An 8-bit index selects among 256 entries (I.5.3.4); each column's
    // values are big-endian in whole bytes and render in their own
    // precision. The container admits signed palette columns only for
    // auxiliary channels under the enumerated colourspaces, so each case's
    // signed fifth column is admitted and left out of the rendered image.
    let index = component(8, false, 1);
    let codestream = encode(&spec(), core::slice::from_ref(&index));
    for (seed, precisions) in [
        [(1, false), (7, false), (8, false), (7, false), (7, true)],
        [(9, false), (16, false), (17, false), (9, false), (9, true)],
        [
            (24, false),
            (31, false),
            (32, false),
            (32, false),
            (32, true),
        ],
        [(12, false), (2, false), (5, false), (17, false), (17, true)],
    ]
    .into_iter()
    .enumerate()
    {
        let columns = precisions
            .iter()
            .enumerate()
            .map(|(c, &(bits, signed))| column(256, bits, signed, (seed * 3 + c) as u64))
            .collect::<Vec<_>>();
        let mapping = cmap(&[
            (0, Some(0)),
            (0, Some(1)),
            (0, Some(2)),
            (0, Some(3)),
            (0, Some(4)),
        ]);
        let definitions = cdef(&[(0, 0, 1), (1, 0, 2), (2, 0, 3), (3, 1, 0), (4, 65535, 0)]);
        let input = jp2(
            &codestream,
            &[&index],
            16,
            &[pclr(&precisions, &columns), mapping, definitions],
        );
        let expected = precisions
            .iter()
            .zip(&columns)
            .take(4)
            .map(|(&(bits, signed), table)| through(&index, bits, signed, table))
            .collect::<Vec<_>>();
        renders(&input, ColorModel::Rgba, &expected);
    }

    // A single greyscale column, five decomposition levels.
    let mut deep = spec();
    deep.decomposition_levels = 5;
    let codestream = encode(&deep, core::slice::from_ref(&index));
    let table = column(256, 12, false, 41);
    let input = jp2(
        &codestream,
        &[&index],
        17,
        &[
            pclr(&[(12, false)], core::slice::from_ref(&table)),
            cmap(&[(0, Some(0))]),
        ],
    );
    renders(
        &input,
        ColorModel::Grayscale,
        &[through(&index, 12, false, &table)],
    );
}

#[test]
fn palette_columns_above_32_bits_are_refused() {
    let index = component(4, false, 2);
    let codestream = encode(&spec(), core::slice::from_ref(&index));
    for bits in [33, 38] {
        let table = column(16, bits, false, 3);
        let input = jp2(
            &codestream,
            &[&index],
            17,
            &[
                pclr(&[(bits, false)], core::slice::from_ref(&table)),
                cmap(&[(0, Some(0))]),
            ],
        );
        assert!(matches!(
            inspect(&input, &InspectOptions::default()).unwrap().support,
            SupportStatus::Unsupported { .. }
        ));
        refused(&input, UnsupportedFeature::ContainerBox);
        assert!(decode_shape(&input, &DecodeOptions::default()).is_err());
    }
}

#[test]
fn mapped_and_defined_channels_render_in_colour_order() {
    // Components: a 4-bit palette index, a 5-bit colour and a 12-bit
    // opacity. Channels mix direct and palette mappings; the definitions
    // reorder them into colours 1 to 3 and whole-image opacity (I.5.3.5,
    // I.5.3.6).
    let index = component(4, false, 3);
    let colour = component(5, false, 4);
    let opacity = component(12, false, 5);
    let components = [index.clone(), colour.clone(), opacity.clone()];
    let codestream = encode(&spec(), &components);
    let precisions = [(10, false), (6, false)];
    let columns = [column(16, 10, false, 6), column(16, 6, false, 7)];
    let mapping = cmap(&[(1, None), (0, Some(1)), (2, None), (0, Some(0))]);
    for (kind, model) in [(1, ColorModel::Rgba), (2, ColorModel::RgbaPremultiplied)] {
        let input = jp2(
            &codestream,
            &[&index, &colour, &opacity],
            16,
            &[
                pclr(&precisions, &columns),
                mapping.clone(),
                cdef(&[(0, 0, 3), (1, 0, 1), (2, kind, 0), (3, 0, 2)]),
            ],
        );
        renders(
            &input,
            model,
            &[
                through(&index, 6, false, &columns[1]),
                through(&index, 10, false, &columns[0]),
                direct(&colour),
                direct(&opacity),
            ],
        );
    }

    // Unmapped components are channels in order; an auxiliary channel of
    // unspecified type is left out.
    let input = jp2(
        &codestream,
        &[&index, &colour, &opacity],
        17,
        &[cdef(&[(0, 65535, 0), (1, 0, 1), (2, 65535, 65535)])],
    );
    renders(&input, ColorModel::Grayscale, &[direct(&colour)]);

    // One opacity channel associated with every colour is the whole-image
    // opacity; per-colour opacity that differs between colours is refused.
    let four = [
        component(8, false, 8),
        component(8, false, 9),
        component(8, false, 10),
        component(3, false, 11),
        component(17, true, 12),
        component(5, false, 13),
    ];
    let codestream = encode(&spec(), &four);
    let refs = four.iter().collect::<Vec<_>>();
    let shared = jp2(
        &codestream,
        &refs,
        16,
        &[cdef(&[
            (0, 0, 1),
            (1, 0, 2),
            (2, 0, 3),
            (3, 1, 1),
            (3, 1, 2),
            (3, 1, 3),
            (4, 65535, 0),
            (5, 65535, 65535),
        ])],
    );
    renders(
        &shared,
        ColorModel::Rgba,
        &[
            direct(&four[0]),
            direct(&four[1]),
            direct(&four[2]),
            direct(&four[3]),
        ],
    );
    let differing = jp2(
        &codestream,
        &refs,
        16,
        &[cdef(&[
            (0, 0, 1),
            (1, 0, 2),
            (2, 0, 3),
            (3, 1, 1),
            (4, 65535, 0),
            (5, 1, 2),
            (5, 1, 3),
        ])],
    );
    refused(&differing, UnsupportedFeature::ContainerBox);
}

#[test]
fn greyscale_opacity_repeats_grey_into_each_colour() {
    let grey = component(16, false, 13);
    let alpha = component(16, false, 14);
    let codestream = encode(&spec(), &[grey.clone(), alpha.clone()]);
    let input = jp2(
        &codestream,
        &[&grey, &alpha],
        17,
        &[cdef(&[(0, 0, 1), (1, 1, 0)])],
    );
    renders(
        &input,
        ColorModel::Rgba,
        &[direct(&grey), direct(&grey), direct(&grey), direct(&alpha)],
    );
}

#[test]
fn raw_codestreams_render_greyscale_or_rgb_at_native_formats() {
    for style in [0, 0x40] {
        let mut coding = spec();
        coding.code_block_style = style;
        let grey = component(17, true, 15);
        renders(
            &encode(&coding, core::slice::from_ref(&grey)),
            ColorModel::Grayscale,
            &[direct(&grey)],
        );
        let rgb = [
            component(16, true, 16),
            component(16, true, 17),
            component(16, true, 18),
        ];
        renders(
            &encode(&coding, &rgb),
            ColorModel::Rgb,
            &[direct(&rgb[0]), direct(&rgb[1]), direct(&rgb[2])],
        );
        let wide = synthetic_component_around_centre(32, false, 16, W, H, 19);
        renders(
            &encode(&coding, core::slice::from_ref(&wide)),
            ColorModel::Grayscale,
            &[direct(&wide)],
        );
        let pair = [component(8, false, 20), component(8, false, 21)];
        refused(&encode(&coding, &pair), UnsupportedFeature::ColorModel);
    }
}

#[test]
fn subsampled_rendered_channels_are_refused() {
    let mut coding = spec();
    coding.sampling = vec![(1, 1), (2, 1), (1, 1)];
    let components = (0..3)
        .map(|index| {
            let (width, height) = coding.component_dimensions(index);
            synthetic_component(8, false, width, height, 22 + index as u32)
        })
        .collect::<Vec<_>>();
    let codestream = encode(&coding, &components);
    refused(&codestream, UnsupportedFeature::ComponentLayout);
    let refs = components.iter().collect::<Vec<_>>();
    let input = jp2(&codestream, &refs, 16, &[]);
    assert!(matches!(
        inspect(&input, &InspectOptions::default()).unwrap().support,
        SupportStatus::Unsupported { .. }
    ));
    refused(&input, UnsupportedFeature::ComponentLayout);
}

#[test]
fn rendered_output_limits_count_every_channel() {
    let grey = component(16, false, 25);
    let alpha = component(16, false, 26);
    let codestream = encode(&spec(), &[grey.clone(), alpha.clone()]);
    let input = jp2(
        &codestream,
        &[&grey, &alpha],
        17,
        &[cdef(&[(0, 0, 1), (1, 1, 0)])],
    );
    let samples = u64::from(W * H) * 4;
    let limited = |maximum| {
        DecodeOptions::default()
            .with_limits(DecodeLimits::default().with_max_output_samples(maximum))
    };
    decode(&input, &limited(samples)).unwrap();
    for error in [
        decode(&input, &limited(samples - 1)).unwrap_err(),
        decode_shape(&input, &limited(samples - 1)).unwrap_err(),
        decode_rendered_description(&input, &limited(samples - 1)).unwrap_err(),
    ] {
        assert!(matches!(error, J2kError::LimitExceeded { requested, .. } if requested == samples));
    }
}

#[test]
fn palette_indices_outside_the_table_fail_closed() {
    // 200 entries for an 8-bit index whose samples reach 255: the rendered
    // value of a larger index is not defined, so the decode is refused and
    // caller-owned output is left untouched.
    let index = component(8, false, 27);
    assert!(index.samples.iter().any(|value| *value >= 200));
    let codestream = encode(&spec(), core::slice::from_ref(&index));
    let table = column(200, 8, false, 28);
    let input = jp2(
        &codestream,
        &[&index],
        17,
        &[
            pclr(&[(8, false)], core::slice::from_ref(&table)),
            cmap(&[(0, Some(0))]),
        ],
    );
    // Planning succeeds because it does not look up any sample.
    let description = decode_rendered_description(&input, &DecodeOptions::default()).unwrap();
    assert_eq!(description.channels.len(), 1);
    refused(&input, UnsupportedFeature::ContainerBox);
    let mut buffer = vec![0x6d; (W * H) as usize];
    let info = ImageInfo::new(
        W,
        H,
        1,
        SampleFormat::U8,
        ColorModel::Grayscale,
        ComponentLayout::Planar,
    )
    .unwrap();
    let mut views = [PlaneMut::new(&mut buffer, W, H, W as usize, SampleFormat::U8).unwrap()];
    assert!(
        decode_into(
            &input,
            &mut ImageViewMut::Planar {
                info: &info,
                planes: &mut views
            },
            &DecodeOptions::default()
        )
        .is_err()
    );
    assert!(buffer.iter().all(|byte| *byte == 0x6d));
}

#[test]
fn damaged_general_inputs_fail_closed() {
    let index = component(4, false, 29);
    let colour = component(12, false, 30);
    let codestream = encode(&spec(), &[index.clone(), colour.clone()]);
    let table = column(16, 9, false, 31);
    let input = jp2(
        &codestream,
        &[&index, &colour],
        16,
        &[
            pclr(&[(9, false)], core::slice::from_ref(&table)),
            cmap(&[(0, Some(0)), (1, None), (0, Some(0))]),
        ],
    );
    renders(
        &input,
        ColorModel::Rgb,
        &[
            through(&index, 9, false, &table),
            direct(&colour),
            through(&index, 9, false, &table),
        ],
    );
    // Every truncation of the file, and of the raw codestream, is refused.
    for length in (0..input.len())
        .step_by(7)
        .chain(input.len() - 8..input.len())
    {
        assert!(
            decode(&input[..length], &DecodeOptions::default()).is_err(),
            "file length {length}"
        );
    }
    let raw = encode(&spec(), &[colour.clone(), colour.clone(), colour.clone()]);
    for length in (0..raw.len() - 2)
        .step_by(5)
        .chain(raw.len() - 8..raw.len() - 2)
    {
        assert!(
            decode(&raw[..length], &DecodeOptions::default()).is_err(),
            "codestream length {length}"
        );
    }
}

#[test]
fn signed_enumerated_colour_is_refused() {
    // Enumerated sRGB and greyscale carry unsigned values only (I.5.3.3,
    // Table I.10): signed components used directly have no rendering, while
    // the same raw codestream renders its signed samples as stored.
    let rgb = [
        component(16, true, 32),
        component(16, true, 33),
        component(16, true, 34),
    ];
    let codestream = encode(&spec(), &rgb);
    let input = jp2(&codestream, &rgb.iter().collect::<Vec<_>>(), 16, &[]);
    assert!(matches!(
        inspect(&input, &InspectOptions::default()).unwrap().support,
        SupportStatus::Unsupported { .. }
    ));
    refused(&input, UnsupportedFeature::ColorModel);
    decodes_components(&input, &rgb.iter().collect::<Vec<_>>());
    renders(
        &codestream,
        ColorModel::Rgb,
        &[direct(&rgb[0]), direct(&rgb[1]), direct(&rgb[2])],
    );
}

/// R, G and B of unsigned Y, Cb and Cr components as `bits`-bit planes:
/// each value scaled to sYCC's 0 to 255 range (Table I.10), chroma centred
/// on 128, combined with the inverse irreversible component transform
/// coefficients (G.3), then scaled to `bits`, rounded half up and clipped.
fn sycc(
    y: &SyntheticComponent,
    cb: &SyntheticComponent,
    cr: &SyntheticComponent,
    bits: u8,
) -> [Plane; 3] {
    let unit = |component: &SyntheticComponent, index: usize| {
        let maximum = ((1_u64 << component.bits_per_sample) - 1) as f64;
        component.samples[index] as f64 * (255.0 / maximum)
    };
    let maximum = ((1_u64 << bits) - 1) as f64;
    let mut planes = [Vec::new(), Vec::new(), Vec::new()];
    for index in 0..y.samples.len() {
        let luma = unit(y, index);
        let blue = unit(cb, index) - 128.0;
        let red = unit(cr, index) - 128.0;
        let colours = [
            luma + 1.402 * red,
            luma - 0.344_13 * blue - 0.714_14 * red,
            luma + 1.772 * blue,
        ];
        for (plane, colour) in planes.iter_mut().zip(colours) {
            plane.push(((colour * (maximum / 255.0) + 0.5).floor()).clamp(0.0, maximum) as i64);
        }
    }
    planes.map(|values| plane(bits, false, values))
}

#[test]
fn sycc_renders_as_srgb_at_the_widest_channel_precision() {
    // Eight-bit channels are the sYCC encoding as stored.
    let ycc = [
        component(8, false, 40),
        component(8, false, 41),
        component(8, false, 42),
    ];
    let codestream = encode(&spec(), &ycc);
    let input = jp2(&codestream, &ycc.iter().collect::<Vec<_>>(), 18, &[]);
    renders(&input, ColorModel::Rgb, &sycc(&ycc[0], &ycc[1], &ycc[2], 8));

    // Channels of other precisions are scaled to that range first; the
    // colours share the widest channel's precision.
    let wide = [
        component(12, false, 43),
        component(5, false, 44),
        component(16, false, 45),
    ];
    let codestream = encode(&spec(), &wide);
    let input = jp2(&codestream, &wide.iter().collect::<Vec<_>>(), 18, &[]);
    renders(
        &input,
        ColorModel::Rgb,
        &sycc(&wide[0], &wide[1], &wide[2], 16),
    );
}

#[test]
fn sycc_channel_definitions_order_colours_and_keep_opacity() {
    // Components hold Cr, Cb, Y and opacity, as in a file whose definitions
    // reorder the colours (I.5.3.6, Table I.18).
    let parts = [
        component(8, false, 46),
        component(8, false, 47),
        component(8, false, 48),
        component(8, false, 49),
    ];
    let codestream = encode(&spec(), &parts);
    let refs = parts.iter().collect::<Vec<_>>();
    let input = jp2(
        &codestream,
        &refs,
        18,
        &[cdef(&[(0, 0, 3), (1, 0, 2), (2, 0, 1), (3, 1, 0)])],
    );
    let [red, green, blue] = sycc(&parts[2], &parts[1], &parts[0], 8);
    renders(
        &input,
        ColorModel::Rgba,
        &[red, green, blue, direct(&parts[3])],
    );

    // Premultiplied opacity would need the colours before conversion.
    let premultiplied = jp2(
        &codestream,
        &refs,
        18,
        &[cdef(&[(0, 0, 3), (1, 0, 2), (2, 0, 1), (3, 2, 0)])],
    );
    assert!(matches!(
        inspect(&premultiplied, &InspectOptions::default())
            .unwrap()
            .support,
        SupportStatus::Unsupported { .. }
    ));
    refused(&premultiplied, UnsupportedFeature::ContainerBox);
    decodes_components(&premultiplied, &refs);
}

#[test]
fn signed_sycc_is_refused() {
    let ycc = [
        component(8, true, 50),
        component(8, true, 51),
        component(8, true, 52),
    ];
    let codestream = encode(&spec(), &ycc);
    let refs = ycc.iter().collect::<Vec<_>>();
    let input = jp2(&codestream, &refs, 18, &[]);
    assert!(matches!(
        inspect(&input, &InspectOptions::default()).unwrap().support,
        SupportStatus::Unsupported { .. }
    ));
    refused(&input, UnsupportedFeature::ColorModel);
    decodes_components(&input, &refs);
}

#[test]
fn malformed_restricted_icc_and_unknown_colourspaces_are_not_rendered() {
    // A restricted ICC profile of 128 zero bytes has no tag count and a
    // size field that disagrees with its box; an enumerated value outside
    // Table I.10 names no Part 1 colourspace.
    let rgb = [
        component(8, false, 53),
        component(8, false, 54),
        component(8, false, 55),
    ];
    let codestream = encode(&spec(), &rgb);
    let refs = rgb.iter().collect::<Vec<_>>();
    let mut icc = vec![2, 0, 0];
    icc.extend(vec![0; 128]);
    let mut cmyk = vec![1, 0, 0];
    cmyk.extend(12_u32.to_be_bytes());
    for colr in [icc, cmyk] {
        let input = jp2_colr(&codestream, &refs, &colr, &[]);
        assert!(matches!(
            inspect(&input, &InspectOptions::default()).unwrap().support,
            SupportStatus::Unsupported { .. }
        ));
        refused(&input, UnsupportedFeature::ColorModel);
        decodes_components(&input, &refs);
    }
}

/// An ICC s15Fixed16Number (ICC.1:2010 4.6).
fn s15_fixed16(value: f64) -> [u8; 4] {
    ((value * 65536.0).round() as i32).to_be_bytes()
}

/// An ICC tag element: its type signature, four reserved bytes, then `body`.
fn icc_element(signature: &[u8; 4], body: &[u8]) -> Vec<u8> {
    let mut element = signature.to_vec();
    element.extend([0; 4]);
    element.extend(body);
    element
}

/// A curveType element with `entries` (ICC.1:2010 10.5).
fn curv(entries: &[u16]) -> Vec<u8> {
    let mut body = (entries.len() as u32).to_be_bytes().to_vec();
    body.extend(entries.iter().flat_map(|entry| entry.to_be_bytes()));
    icc_element(b"curv", &body)
}

/// A parametricCurveType element (ICC.1:2010 10.16).
fn para(function: u16, parameters: &[f64]) -> Vec<u8> {
    let mut body = function.to_be_bytes().to_vec();
    body.extend([0, 0]);
    body.extend(parameters.iter().flat_map(|value| s15_fixed16(*value)));
    icc_element(b"para", &body)
}

/// An XYZType element with one XYZNumber (ICC.1:2010 10.29).
fn xyz(value: [f64; 3]) -> Vec<u8> {
    icc_element(
        b"XYZ ",
        &value
            .iter()
            .flat_map(|value| s15_fixed16(*value))
            .collect::<Vec<_>>(),
    )
}

/// A synthetic ICC profile (ICC.1:2010 7.1 to 7.3): a 128-byte header of
/// major version 2 with `class`, data colour space `space` and an XYZ PCS,
/// then the tag table and each tag's element on a four-byte boundary.
fn icc_profile(class: &[u8; 4], space: &[u8; 4], tags: &[(&[u8; 4], Vec<u8>)]) -> Vec<u8> {
    let table_end = 132 + 12 * tags.len();
    let mut table = Vec::new();
    let mut elements = Vec::new();
    for (signature, element) in tags {
        table.extend(**signature);
        table.extend(((table_end + elements.len()) as u32).to_be_bytes());
        table.extend((element.len() as u32).to_be_bytes());
        elements.extend(element);
        elements.resize(elements.len().next_multiple_of(4), 0);
    }
    let mut profile = vec![0; 128];
    profile[8] = 2;
    profile[12..16].copy_from_slice(class);
    profile[16..20].copy_from_slice(space);
    profile[20..24].copy_from_slice(b"XYZ ");
    profile[36..40].copy_from_slice(b"acsp");
    profile.extend((tags.len() as u32).to_be_bytes());
    profile.extend(table);
    profile.extend(elements);
    let size = profile.len() as u32;
    profile[..4].copy_from_slice(&size.to_be_bytes());
    profile
}

/// A METH 2 colour specification box payload holding `profile`.
fn restricted_icc(profile: &[u8]) -> Vec<u8> {
    let mut colr = vec![2, 0, 0];
    colr.extend(profile);
    colr
}

/// Colourant tristimulus values for rXYZ, gXYZ and bXYZ.
const COLOURANTS: [[f64; 3]; 3] = [
    [0.4361, 0.2225, 0.0139],
    [0.3851, 0.7169, 0.0971],
    [0.1431, 0.0606, 0.7141],
];

/// The tags of a Three-Component Matrix-Based profile with `curves` for
/// rTRC, gTRC and bTRC.
fn matrix_tags(curves: [Vec<u8>; 3]) -> Vec<(&'static [u8; 4], Vec<u8>)> {
    let [red, green, blue] = curves;
    vec![
        (b"desc", icc_element(b"desc", &[0; 8])),
        (b"rXYZ", xyz(COLOURANTS[0])),
        (b"gXYZ", xyz(COLOURANTS[1])),
        (b"bXYZ", xyz(COLOURANTS[2])),
        (b"rTRC", red),
        (b"gTRC", green),
        (b"bTRC", blue),
    ]
}

/// The XYZNumber the profile stores for `value`.
fn stored(value: f64) -> f64 {
    f64::from(i32::from_be_bytes(s15_fixed16(value))) / 65536.0
}

/// Equation J-8 of ISO/IEC 15444-1 J.8.3 over a linear value clipped to 0
/// to 1, scaled to `bits`, rounded half up.
fn srgb(linear: f64, bits: u8) -> i64 {
    let linear = linear.clamp(0.0, 1.0);
    let encoded = if linear <= 0.003_130_8 {
        12.92 * linear
    } else {
        1.055 * linear.powf(1.0 / 2.4) - 0.055
    };
    let maximum = ((1_u64 << bits) - 1) as f64;
    (encoded * maximum + 0.5).floor().clamp(0.0, maximum) as i64
}

/// PCS XYZ as sRGB of `bits`, by Equations J-7 and J-8.
fn pcs_srgb(pcs: [f64; 3], bits: u8) -> [i64; 3] {
    const J7: [[f64; 3]; 3] = [
        [3.1337, -1.6173, -0.4907],
        [-0.9785, 1.9162, 0.0334],
        [0.0720, -0.2290, 1.4056],
    ];
    J7.map(|row| srgb(row[0] * pcs[0] + row[1] * pcs[1] + row[2] * pcs[2], bits))
}

/// The linear value of `value` of a `bits`-bit channel through a TRC.
fn linear(value: i64, bits: u8, curve: &dyn Fn(f64) -> f64) -> f64 {
    curve(value as f64 / ((1_u64 << bits) - 1) as f64).clamp(0.0, 1.0)
}

/// The sRGB planes of `bits` that a matrix profile with `curves` and
/// [`COLOURANTS`] gives for `channels`: each channel through its TRC, the
/// colourants weighted by the results (ICC.1:2010 F.3), and the PCS XYZ
/// converted by Equation J-7 then J-8.
fn matrix_srgb(
    channels: [&SyntheticComponent; 3],
    curves: [&dyn Fn(f64) -> f64; 3],
    bits: u8,
) -> [Plane; 3] {
    let mut planes = [Vec::new(), Vec::new(), Vec::new()];
    for index in 0..channels[0].samples.len() {
        let mut pcs = [0.0; 3];
        for (channel, (component, curve)) in channels.iter().zip(curves).enumerate() {
            let value = linear(component.samples[index], component.bits_per_sample, curve);
            for (total, colourant) in pcs.iter_mut().zip(COLOURANTS[channel]) {
                *total += stored(colourant) * value;
            }
        }
        for (plane, value) in planes.iter_mut().zip(pcs_srgb(pcs, bits)) {
            plane.push(value);
        }
    }
    planes.map(|values| plane(bits, false, values))
}

/// Linear interpolation of a curveType table over 0 to 1.
fn table_curve(entries: &[u16]) -> impl Fn(f64) -> f64 + '_ {
    move |x| {
        let position = x * (entries.len() - 1) as f64;
        let index = (position.floor() as usize).min(entries.len() - 2);
        let fraction = position - index as f64;
        let (low, high) = (f64::from(entries[index]), f64::from(entries[index + 1]));
        (low + fraction * (high - low)) / 65535.0
    }
}

#[test]
fn restricted_icc_matrix_profiles_render_as_srgb() {
    // An input profile whose TRCs are one gamma of 461/256 (u8Fixed8).
    let rgb = [
        component(8, false, 90),
        component(8, false, 91),
        component(8, false, 92),
    ];
    let codestream = encode(&spec(), &rgb);
    let refs = rgb.iter().collect::<Vec<_>>();
    let profile = icc_profile(
        b"scnr",
        b"RGB ",
        &matrix_tags([curv(&[461]), curv(&[461]), curv(&[461])]),
    );
    let gamma = |x: f64| x.powf(461.0 / 256.0);
    let expected = matrix_srgb([&rgb[0], &rgb[1], &rgb[2]], [&gamma; 3], 8);
    let input = jp2_colr(&codestream, &refs, &restricted_icc(&profile), &[]);
    renders(&input, ColorModel::Rgb, &expected);
    decodes_components(&input, &refs);
    // A later colour specification does not govern (I.5.3.3).
    let mut later = vec![1, 0, 0];
    later.extend(17_u32.to_be_bytes());
    let input = jp2_colr(
        &codestream,
        &refs,
        &restricted_icc(&profile),
        &[jp2_box(*b"colr", &later)],
    );
    renders(&input, ColorModel::Rgb, &expected);

    // A display profile with an identity, a table and a parametric TRC
    // over channels of 12, 5 and 16 bits renders at 16 bits; version 4
    // profiles share the elements read here.
    let wide = [
        component(12, false, 93),
        component(5, false, 94),
        component(16, false, 95),
    ];
    let codestream = encode(&spec(), &wide);
    let refs = wide.iter().collect::<Vec<_>>();
    let table = [0, 9000, 30000, 65535];
    let parameters = [2.4, 1.0 / 1.055, 0.055 / 1.055, 1.0 / 12.92, 0.04045];
    let mut profile = icc_profile(
        b"mntr",
        b"RGB ",
        &matrix_tags([curv(&[]), curv(&table), para(3, &parameters)]),
    );
    profile[8] = 4;
    let [g, a, b, c, d] = parameters.map(stored);
    let piecewise = move |x: f64| {
        if x >= d { (a * x + b).powf(g) } else { c * x }
    };
    let input = jp2_colr(&codestream, &refs, &restricted_icc(&profile), &[]);
    renders(
        &input,
        ColorModel::Rgb,
        &matrix_srgb(
            [&wide[0], &wide[1], &wide[2]],
            [&|x| x, &table_curve(&table), &piecewise],
            16,
        ),
    );
    decodes_components(&input, &refs);

    // A JPH file carries the same colour specification (ISO/IEC
    // 15444-15:2019 D.4).
    let codestream = encode(&ht_spec(), &rgb);
    let refs = rgb.iter().collect::<Vec<_>>();
    let profile = icc_profile(
        b"scnr",
        b"RGB ",
        &matrix_tags([
            para(0, &[2.2]),
            para(1, &[2.0, 1.25, -0.25]),
            para(2, &[1.5, 1.0, -0.1, 0.05]),
        ]),
    );
    let input = file(
        *b"jph ",
        &codestream,
        &refs,
        Some(&restricted_icc(&profile)),
        &[],
    );
    let [p0, p1, p2] = [stored(2.2), stored(2.0), stored(1.5)];
    let (a1, b1) = (stored(1.25), stored(-0.25));
    let (a2, b2, c2) = (stored(1.0), stored(-0.1), stored(0.05));
    renders(
        &input,
        ColorModel::Rgb,
        &matrix_srgb(
            [&rgb[0], &rgb[1], &rgb[2]],
            [
                &|x: f64| x.powf(p0),
                &|x: f64| {
                    if a1 * x + b1 >= 0.0 {
                        (a1 * x + b1).powf(p1)
                    } else {
                        0.0
                    }
                },
                &|x: f64| {
                    if a2 * x + b2 >= 0.0 {
                        (a2 * x + b2).powf(p2) + c2
                    } else {
                        c2
                    }
                },
            ],
            8,
        ),
    );
}

#[test]
fn restricted_icc_matrix_channels_follow_profile_order_for_non_rgb_data() {
    let channels = [
        component(6, false, 96),
        component(5, false, 97),
        component(7, false, 98),
    ];
    let refs = channels.each_ref();
    let definitions = [cdef(&[(0, 0, 2), (1, 0, 3), (2, 0, 1)])];
    let entries = [0, 0x3000, 0xFFFF];
    let tags = matrix_tags([curv(&[512]), curv(&entries), curv(&[])]);
    let expected = matrix_srgb(
        [refs[2], refs[0], refs[1]],
        [&|x| x * x, &table_curve(&entries), &|x| x],
        7,
    );
    // A general ICC transform would give at least eight bits per channel.
    // A restricted matrix keeps seven, even with an intent and compensation.
    let options = with_intent(RELATIVE).with_icc_black_point_compensation(true);
    for (brand, coding) in [(*b"jp2 ", spec()), (*b"jph ", ht_spec())] {
        let stream = encode(&coding, &channels);
        for profile in [
            version_2(icc_profile(b"scnr", b"YCbr", &tags)),
            version_4(icc_profile(b"scnr", b"Lab ", &tags), b"XYZ "),
            version_4(icc_profile(b"mntr", b"3CLR", &tags), b"XYZ "),
        ] {
            let colr = restricted_icc(&profile);
            let input = file(brand, &stream, &refs, Some(&colr), &definitions);
            renders(&input, ColorModel::Rgb, &expected);
            decodes_components(&input, &refs);
            let source = SourceFileDecoder::open(SliceSource::new(&input)).unwrap();
            let default = DecodeOptions::default();
            let whole = decode(&input, &default).unwrap();
            assert_eq!(source.metadata().support, SupportStatus::Supported);
            assert_eq!(
                source.rendered_shape(&default).unwrap(),
                decode_shape(&input, &default).unwrap()
            );
            assert_eq!(source.decode_rendered(&default).unwrap(), whole);
            assert_eq!(source.decode_rendered(&options).unwrap(), whole);
            assert_eq!(decode(&input, &options).unwrap(), whole);
        }
    }
}

#[test]
fn a_non_rgb_matrix_does_not_override_a_lookup_table() {
    let channels = [97, 98, 99].map(|seed| component(8, false, seed));
    let refs = channels.each_ref();
    let mut tags = matrix_tags([(); 3].map(|()| curv(&[])));
    tags.push((b"A2B0", table(3, |_| [0; 3])));
    let expected = [(); 3].map(|()| plane(8, false, vec![0; (W * H) as usize]));
    for (brand, coding) in [(*b"jp2 ", spec()), (*b"jph ", ht_spec())] {
        let stream = encode(&coding, &channels);
        let profile = version_4(icc_profile(b"scnr", b"3CLR", &tags), b"XYZ ");
        let input = file(brand, &stream, &refs, Some(&restricted_icc(&profile)), &[]);
        renders_when_asked(&input, &refs, RELATIVE, ColorModel::Rgb, &expected);
    }
}

#[test]
fn restricted_icc_monochrome_profiles_render_as_greyscale() {
    // The grey TRC gives the PCS luminance Y of a neutral (ICC.1:2010 F.2),
    // which is greyscale encoded by Equation J-8.
    let grey = component(12, false, 96);
    let alpha = component(12, false, 97);
    let codestream = encode(&spec(), std::slice::from_ref(&grey));
    let table = [0, 2000, 12000, 40000, 65535];
    let curve = table_curve(&table);
    let expected = plane(
        12,
        false,
        grey.samples
            .iter()
            .map(|value| srgb(linear(*value, 12, &curve), 12)),
    );
    for class in [b"scnr", b"mntr"] {
        let profile = icc_profile(class, b"GRAY", &[(b"kTRC", curv(&table))]);
        let input = jp2_colr(&codestream, &[&grey], &restricted_icc(&profile), &[]);
        renders(
            &input,
            ColorModel::Grayscale,
            std::slice::from_ref(&expected),
        );
    }

    // With opacity, the grey repeats into R, G and B; the opacity is used
    // as stored.
    let codestream = encode(&spec(), &[grey.clone(), alpha.clone()]);
    let profile = icc_profile(b"scnr", b"GRAY", &[(b"kTRC", curv(&table))]);
    let input = jp2_colr(
        &codestream,
        &[&grey, &alpha],
        &restricted_icc(&profile),
        &[cdef(&[(0, 0, 1), (1, 1, 0)])],
    );
    let repeated = || plane(12, false, expected_values(&expected));
    renders(
        &input,
        ColorModel::Rgba,
        &[repeated(), repeated(), repeated(), direct(&alpha)],
    );
    // Premultiplied opacity would need the colour before conversion.
    let premultiplied = jp2_colr(
        &codestream,
        &[&grey, &alpha],
        &restricted_icc(&profile),
        &[cdef(&[(0, 0, 1), (1, 2, 0)])],
    );
    refused(&premultiplied, UnsupportedFeature::ContainerBox);
    decodes_components(&premultiplied, &[&grey, &alpha]);
}

/// The 12-bit values of an expected plane.
fn expected_values(plane: &Plane) -> Vec<i64> {
    plane
        .bytes
        .as_chunks::<2>()
        .0
        .iter()
        .map(|pair| i64::from(u16::from_le_bytes(*pair)))
        .collect()
}

#[test]
fn restricted_icc_profiles_outside_part_1_are_refused() {
    let rgb = [
        component(8, false, 98),
        component(8, false, 99),
        component(8, false, 100),
    ];
    let codestream = encode(&spec(), &rgb);
    let refs = rgb.iter().collect::<Vec<_>>();
    let gamma = || [curv(&[461]), curv(&[461]), curv(&[461])];
    let valid = icc_profile(b"scnr", b"RGB ", &matrix_tags(gamma()));
    let mut profiles = Vec::new();
    // Output, device link, colour space, abstract and named colour classes.
    for class in [b"prtr", b"link", b"spac", b"abst", b"nmcl"] {
        profiles.push(icc_profile(class, b"RGB ", &matrix_tags(gamma())));
    }
    let mut lab = valid.clone();
    lab[20..24].copy_from_slice(b"Lab ");
    profiles.push(lab);
    for space in [b"CMYK", b"2CLR", b"4CLR", b"3clr", b"rgb "] {
        profiles.push(icc_profile(b"scnr", space, &matrix_tags(gamma())));
    }
    // A LUT-based profile without matrix and TRC tags.
    profiles.push(icc_profile(b"scnr", b"RGB ", &[(b"A2B0", vec![0; 32])]));
    let mut version = valid.clone();
    version[8] = 5;
    profiles.push(version);
    // Parametric function type 4, whose two branches this reader does not
    // interpret.
    profiles.push(icc_profile(
        b"scnr",
        b"RGB ",
        &matrix_tags([
            para(4, &[2.4, 1.0, 0.0, 1.0, 0.04, 0.0, 0.0]),
            curv(&[461]),
            curv(&[461]),
        ]),
    ));
    // Malformed and truncated profiles.
    profiles.push(valid[..valid.len() - 4].to_vec());
    let mut unsigned = valid.clone();
    unsigned[36..40].copy_from_slice(b"bad!");
    profiles.push(unsigned);
    let mut outside = valid.clone();
    outside[136..140].copy_from_slice(&(valid.len() as u32).to_be_bytes());
    profiles.push(outside);
    profiles.push(valid[..100].to_vec());
    for profile in profiles {
        let input = jp2_colr(&codestream, &refs, &restricted_icc(&profile), &[]);
        assert!(matches!(
            inspect(&input, &InspectOptions::default()).unwrap().support,
            SupportStatus::Unsupported { .. }
        ));
        let error = decode(&input, &DecodeOptions::default()).unwrap_err();
        assert!(
            matches!(
                &error,
                J2kError::Unsupported {
                    feature: UnsupportedFeature::ColorModel,
                    detail,
                } if detail.contains("ICC")
            ),
            "{error:?}"
        );
        decodes_components(&input, &refs);
    }
}

#[test]
fn restricted_icc_channels_outside_the_profile_are_refused() {
    let gamma = || [curv(&[461]), curv(&[461]), curv(&[461])];
    let matrix = restricted_icc(&icc_profile(b"scnr", b"RGB ", &matrix_tags(gamma())));
    let grey = restricted_icc(&icc_profile(b"scnr", b"GRAY", &[(b"kTRC", curv(&[461]))]));

    // Signed channels have no defined curve input.
    let signed = [
        component(8, true, 101),
        component(8, true, 102),
        component(8, true, 103),
    ];
    let codestream = encode(&spec(), &signed);
    let refs = signed.iter().collect::<Vec<_>>();
    let input = jp2_colr(&codestream, &refs, &matrix, &[]);
    refused(&input, UnsupportedFeature::ColorModel);
    decodes_components(&input, &refs);

    // A three-colour profile over one component, and a colour association
    // beyond a monochrome profile's one colour, have no rendering; the
    // established routes' refusals stand.
    let parts = [component(8, false, 104), component(8, false, 105)];
    let codestream = encode(&spec(), &parts);
    let refs = parts.iter().collect::<Vec<_>>();
    let single = encode(&spec(), &parts[..1]);
    let beyond = jp2_colr(&codestream, &refs, &grey, &[cdef(&[(0, 0, 1), (1, 0, 2)])]);
    for input in [jp2_colr(&single, &refs[..1], &matrix, &[]), beyond.clone()] {
        assert!(matches!(
            inspect(&input, &InspectOptions::default()).unwrap().support,
            SupportStatus::Unsupported { .. }
        ));
        assert!(matches!(
            decode(&input, &DecodeOptions::default()),
            Err(J2kError::Unsupported { .. })
        ));
    }
    decodes_components(&beyond, &refs);

    // Without channel definitions every channel is a colour, so channels
    // that the profile does not describe are not dropped.
    let four = [
        component(8, false, 106),
        component(8, false, 107),
        component(8, false, 108),
        component(8, false, 109),
    ];
    for (count, profile) in [(2, &grey), (3, &grey), (4, &matrix)] {
        let codestream = encode(&spec(), &four[..count]);
        let refs = four[..count].iter().collect::<Vec<_>>();
        let input = jp2_colr(&codestream, &refs, profile, &[]);
        assert!(matches!(
            inspect(&input, &InspectOptions::default()).unwrap().support,
            SupportStatus::Unsupported { .. }
        ));
        refused(&input, UnsupportedFeature::ColorModel);
        decodes_components(&input, &refs);
        // Definitions that leave the extra channels unspecified render.
        let defined = (0..count as u16)
            .map(|channel| match channel {
                0..3 if count == 4 => (channel, 0, channel + 1),
                0 => (0, 0, 1),
                _ => (channel, 0xffff, 0xffff),
            })
            .collect::<Vec<_>>();
        let input = jp2_colr(&codestream, &refs, profile, &[cdef(&defined)]);
        decode(&input, &DecodeOptions::default()).unwrap();
    }
}

/// `profile` as version 4.3 with the PCS `pcs` and the D50 illuminant, which
/// the rendering of any ICC profile checks.
fn version_4(mut profile: Vec<u8>, pcs: &[u8; 4]) -> Vec<u8> {
    profile[8..10].copy_from_slice(&[4, 0x30]);
    profile[20..24].copy_from_slice(pcs);
    for (index, value) in [0.9642, 1.0, 0.8249].into_iter().enumerate() {
        profile[68 + 4 * index..72 + 4 * index].copy_from_slice(&s15_fixed16(value));
    }
    profile
}

/// `profile` as version 2.4 with an XYZ PCS and the D50 illuminant.
fn version_2(profile: Vec<u8>) -> Vec<u8> {
    let mut profile = version_4(profile, b"XYZ ");
    profile[8..10].copy_from_slice(&[2, 0x40]);
    profile
}

/// A lut16Type element (ICC.1:2010 10.8) of `inputs` channels with two grid
/// points in each dimension and straight input and output tables. `grid`
/// gives the three output codes of the point whose channel `n` is at the end
/// of its range where bit `n` is set.
fn table(inputs: usize, grid: impl Fn(usize) -> [u16; 3]) -> Vec<u8> {
    let mut body = vec![inputs as u8, 3, 2, 0];
    for index in 0..9 {
        body.extend(s15_fixed16(if index % 4 == 0 { 1.0 } else { 0.0 }));
    }
    let mut codes = vec![2_u16, 2];
    codes.extend([0, 65535].repeat(inputs));
    for point in 0..1_usize << inputs {
        // The last channel varies fastest.
        let ends = (0..inputs)
            .map(|channel| (point >> (inputs - 1 - channel) & 1) << channel)
            .sum();
        codes.extend(grid(ends));
    }
    codes.extend([0, 65535].repeat(3));
    body.extend(codes.iter().flat_map(|code| code.to_be_bytes()));
    icc_element(b"mft2", &body)
}

/// Each ink's share of X, Y and Z that it lets through at full strength. The
/// model multiplies them, which interpolation between two grid points in each
/// dimension reproduces.
const INKS: [[f64; 3]; 4] = [
    [0.25, 0.5, 0.75],
    [0.5, 0.25, 0.5],
    [0.75, 0.75, 0.25],
    [0.25, 0.25, 0.25],
];

/// PCS XYZ of `inks` printed on paper of X, Y and Z 0.75.
fn printed(inks: &[f64]) -> [f64; 3] {
    std::array::from_fn(|index| {
        inks.iter().zip(INKS).fold(0.75, |light, (ink, passed)| {
            light * (1.0 - ink * (1.0 - passed[index]))
        })
    })
}

/// A CMYK output profile of [`printed`], as the perceptual table.
fn cmyk_profile() -> Vec<u8> {
    let element = table(4, |ends| {
        let inks: [f64; 4] = std::array::from_fn(|ink| (ends >> ink & 1) as f64);
        printed(&inks).map(|value| (value * 32768.0) as u16)
    });
    version_4(
        icc_profile(
            b"prtr",
            b"CMYK",
            &[(b"A2B0", element), (b"wtpt", xyz([0.75; 3]))],
        ),
        b"XYZ ",
    )
}

/// A METH 3 colour specification box payload holding `profile`.
fn any_icc(profile: &[u8]) -> Vec<u8> {
    let mut colr = restricted_icc(profile);
    colr[0] = 3;
    colr
}

fn with_intent(intent: IccRenderingIntent) -> DecodeOptions {
    DecodeOptions::default().with_any_icc_profile(Some(intent))
}

const RELATIVE: IccRenderingIntent = IccRenderingIntent::MediaRelativeColorimetric;

/// The device value of each sample.
fn device_values(components: &[&SyntheticComponent], index: usize) -> Vec<f64> {
    components
        .iter()
        .map(|component| {
            component.samples[index] as f64 / ((1_u64 << component.bits_per_sample) - 1) as f64
        })
        .collect()
}

/// The sRGB planes of `bits` that `colour` gives for the device values of
/// `components`.
fn srgb_planes(
    components: &[&SyntheticComponent],
    bits: u8,
    colour: impl Fn(&[f64]) -> [f64; 3],
) -> [Plane; 3] {
    let mut planes = [Vec::new(), Vec::new(), Vec::new()];
    for index in 0..components[0].samples.len() {
        let pcs = colour(&device_values(components, index));
        for (plane, value) in planes.iter_mut().zip(pcs_srgb(pcs, bits)) {
            plane.push(value);
        }
    }
    planes.map(|values| plane(bits, false, values))
}

/// The file is unsupported without the option, by inspection too, though its
/// components decode; with the option it renders as expected.
#[track_caller]
fn renders_when_asked(
    input: &[u8],
    components: &[&SyntheticComponent],
    intent: IccRenderingIntent,
    model: ColorModel,
    expected: &[Plane],
) {
    assert!(matches!(
        inspect(input, &InspectOptions::default()).unwrap().support,
        SupportStatus::Unsupported { .. }
    ));
    let error = decode(input, &DecodeOptions::default()).unwrap_err();
    assert!(matches!(error, J2kError::Unsupported { .. }), "{error:?}");
    assert!(decode_shape(input, &DecodeOptions::default()).is_err());
    // The component checks select two components.
    if components.len() > 1 {
        decodes_components(input, components);
    }
    renders_with(input, &with_intent(intent), model, expected);
}

#[test]
fn a_cmyk_profile_renders_only_when_asked() {
    let inks: [SyntheticComponent; 4] =
        std::array::from_fn(|index| component(8, false, 110 + index as u32));
    let refs = inks.iter().collect::<Vec<_>>();
    let expected = srgb_planes(&refs, 8, printed);
    let profile = cmyk_profile();
    // Part 1 admits this profile in no JP2 file, and Part 15 in the METH 3
    // colour specification of a JPH file. The option covers both forms in both
    // files, whichever route decodes the codestream.
    let codestreams = [
        (*b"jp2 ", encode(&spec(), &inks)),
        (*b"jp2 ", encode(&SyntheticSpec::new(W, H), &inks)),
        (*b"jph ", encode(&ht_spec(), &inks)),
    ];
    for (brand, codestream) in &codestreams {
        for colr in [restricted_icc(&profile), any_icc(&profile)] {
            let input = file(*brand, codestream, &refs, Some(&colr), &[]);
            renders_when_asked(&input, &refs, RELATIVE, ColorModel::Rgb, &expected);
            refused(&input, UnsupportedFeature::ColorModel);
        }
    }

    // The limit counts at least one channel for each codestream component.
    let input = jp2_colr(&codestreams[0].1, &refs, &any_icc(&profile), &[]);
    let limited = |maximum| {
        with_intent(RELATIVE).with_limits(DecodeLimits::default().with_max_output_samples(maximum))
    };
    let samples = u64::from(W * H) * 4;
    decode(&input, &limited(samples)).unwrap();
    assert!(matches!(
        decode(&input, &limited(samples - 1)),
        Err(J2kError::LimitExceeded { .. })
    ));
}

#[test]
fn channel_definitions_give_the_order_of_a_profile_colours() {
    // Stored K, opacity, C, Y and M, of different precisions. The device
    // channels follow their associations, which the profile numbers C, M, Y
    // and K, and the opacity keeps its own format.
    let parts = [
        component(8, false, 120),
        component(12, false, 121),
        component(5, false, 122),
        component(10, false, 123),
        component(3, false, 124),
    ];
    let refs = parts.iter().collect::<Vec<_>>();
    let ordered = [refs[2], refs[4], refs[3], refs[0]];
    let codestream = encode(&spec(), &parts);
    let colr = any_icc(&cmyk_profile());
    let definitions = |opacity| [(0, 0, 4), (1, opacity, 0), (2, 0, 1), (3, 0, 3), (4, 0, 2)];
    let input = jp2_colr(&codestream, &refs, &colr, &[cdef(&definitions(1))]);
    let mut expected = Vec::from(srgb_planes(&ordered, 10, printed));
    expected.push(direct(&parts[1]));
    renders_when_asked(&input, &refs, RELATIVE, ColorModel::Rgba, &expected);

    let input = jp2_colr(&codestream, &refs, &colr, &[cdef(&definitions(2))]);
    refused_with(
        &input,
        &with_intent(RELATIVE),
        UnsupportedFeature::ContainerBox,
    );

    // A palette supplies the device channels too.
    let index = component(4, false, 125);
    let columns = (0..4)
        .map(|seed| column(16, 8, false, 126 + seed))
        .collect::<Vec<_>>();
    let inks = columns
        .iter()
        .map(|column| SyntheticComponent {
            bits_per_sample: 8,
            signed: false,
            samples: index
                .samples
                .iter()
                .map(|entry| column[*entry as usize])
                .collect(),
        })
        .collect::<Vec<_>>();
    let input = jp2_colr(
        &encode(&spec(), std::slice::from_ref(&index)),
        &[&index],
        &colr,
        &[
            pclr(&[(8, false); 4], &columns),
            cmap(&[(0, Some(0)), (0, Some(1)), (0, Some(2)), (0, Some(3))]),
        ],
    );
    let expected = srgb_planes(&inks.iter().collect::<Vec<_>>(), 8, printed);
    renders_when_asked(&input, &[&index], RELATIVE, ColorModel::Rgb, &expected);

    // The limit counts the four planes that the palette gives, not only the
    // three rendered ones.
    let samples = u64::from(W * H) * 4;
    let limited = |maximum| {
        with_intent(RELATIVE).with_limits(DecodeLimits::default().with_max_output_samples(maximum))
    };
    decode(&input, &limited(samples)).unwrap();
    for error in [
        decode(&input, &limited(samples - 1)).unwrap_err(),
        decode_shape(&input, &limited(samples - 1)).unwrap_err(),
    ] {
        assert!(matches!(error, J2kError::LimitExceeded { requested, .. } if requested == samples));
    }
}

#[test]
fn every_kind_of_profile_and_intent_renders_when_asked() {
    let channels: [SyntheticComponent; 6] =
        std::array::from_fn(|index| component(8, false, 130 + index as u32));
    let refs = channels.iter().collect::<Vec<_>>();
    // A grey profile gives three planes, not one.
    let kinds: [(&[u8; 4], &[u8; 4], usize); 5] = [
        (b"prtr", b"GRAY", 1),
        (b"mntr", b"RGB ", 3),
        (b"spac", b"Lab ", 3),
        (b"scnr", b"5CLR", 5),
        (b"prtr", b"6CLR", 6),
    ];
    for (class, space, count) in kinds {
        // Each intent's table has its own level; the last channel darkens it.
        let level = |level: u16| {
            table(count, move |ends| {
                [if ends >> (count - 1) == 1 {
                    level / 2
                } else {
                    level
                }; 3]
            })
        };
        let profile = version_4(
            icc_profile(
                class,
                space,
                &[
                    (b"A2B0", level(0x6000)),
                    (b"A2B1", level(0x4000)),
                    (b"A2B2", level(0x2000)),
                    (b"wtpt", xyz([0.9642, 1.0, 0.8249])),
                ],
            ),
            b"XYZ ",
        );
        let input = jp2_colr(
            &encode(&spec(), &channels[..count]),
            &refs[..count],
            &any_icc(&profile),
            &[],
        );
        for (intent, level) in [
            (IccRenderingIntent::Perceptual, 0.75),
            (RELATIVE, 0.5),
            (IccRenderingIntent::Saturation, 0.25),
            // The media white point here is the PCS white point.
            (IccRenderingIntent::IccAbsoluteColorimetric, 0.5),
        ] {
            let expected = srgb_planes(&refs[..count], 8, |device| {
                [level * (1.0 - device[count - 1] / 2.0); 3]
            });
            renders_when_asked(&input, &refs[..count], intent, ColorModel::Rgb, &expected);
        }
    }

    // The ICC-absolute intent scales by the media white point.
    let input = jp2_colr(
        &encode(&spec(), &channels[..4]),
        &refs[..4],
        &any_icc(&cmyk_profile()),
        &[],
    );
    let expected = srgb_planes(&refs[..4], 8, |inks| {
        let [x, y, z] = printed(inks);
        let scale = |value: f64, white| value * 0.75 / stored(white);
        [scale(x, 0.9642), scale(y, 1.0), scale(z, 0.8249)]
    });
    renders_with(
        &input,
        &with_intent(IccRenderingIntent::IccAbsoluteColorimetric),
        ColorModel::Rgb,
        &expected,
    );
}

/// Version 2 matrix, grey and lookup-table profiles that Part 1 does not
/// admit: by their class, by their data colour space, or by `METH` 3.
#[test]
fn version_2_profiles_render_when_asked() {
    let channels: [SyntheticComponent; 4] =
        std::array::from_fn(|index| component(8, false, 174 + index as u32));
    let refs = channels.iter().collect::<Vec<_>>();
    let render = |profile: &[u8], method: u8, expected: &[Plane]| {
        let count = match &profile[16..20] {
            b"GRAY" => 1,
            b"CMYK" => 4,
            _ => 3,
        };
        let mut colr = restricted_icc(profile);
        colr[0] = method;
        for (brand, spec) in [(*b"jp2 ", spec()), (*b"jph ", ht_spec())] {
            let codestream = encode(&spec, &channels[..count]);
            let input = file(brand, &codestream, &refs[..count], Some(&colr), &[]);
            renders_when_asked(&input, &refs[..count], RELATIVE, ColorModel::Rgb, expected);
        }
        let image = components_image(&refs[..count], ComponentLayout::Planar);
        let converted = emuella_j2k::apply_icc_profile(&image, profile, RELATIVE).unwrap();
        let expected = expected.iter().map(|plane| plane.bytes.clone());
        assert_eq!(converted.data, ImageData::Planes(expected.collect()));
    };

    let gamma = |x: f64| x.powf(1.75);
    let entries = [0, 0x3000, 0xFFFF];
    let sampled = table_curve(&entries);
    let line = |x: f64| x;
    let tags = matrix_tags([curv(&[0x01C0]), curv(&entries), curv(&[])]);
    let expected = matrix_srgb(
        [&channels[0], &channels[1], &channels[2]],
        [&gamma, &sampled, &line],
        8,
    );
    let matrix = |class, space| version_2(icc_profile(class, space, &tags));
    render(&matrix(b"mntr", b"RGB "), 3, &expected);
    render(&matrix(b"scnr", b"YCbr"), 3, &expected);

    let grey = |class| {
        let tags = [(b"kTRC", curv(&entries))];
        version_2(icc_profile(class, b"GRAY", &tags))
    };
    let expected = srgb_planes(&refs[..1], 8, |device| {
        [0.9642, 1.0, 0.8249].map(|white| white * sampled(device[0]))
    });
    render(&grey(b"mntr"), 3, &expected);
    render(&grey(b"prtr"), 2, &expected);

    let expected = srgb_planes(&refs, 8, printed);
    for method in [2, 3] {
        render(&version_2(cmyk_profile()), method, &expected);
    }
}

#[test]
fn a_restricted_profile_renders_alike_with_the_option() {
    let rgb: [SyntheticComponent; 3] =
        std::array::from_fn(|index| component(8, false, 140 + index as u32));
    let refs = rgb.iter().collect::<Vec<_>>();
    let codestream = encode(&spec(), &rgb);
    let curve = curv(&[461]);
    let gamma = |x: f64| x.powf(461.0 / 256.0);
    let matrix = icc_profile(
        b"scnr",
        b"RGB ",
        &matrix_tags([(); 3].map(|()| curve.clone())),
    );
    let input = jp2_colr(&codestream, &refs, &restricted_icc(&matrix), &[]);
    let expected = matrix_srgb([&rgb[0], &rgb[1], &rgb[2]], [&gamma; 3], 8);
    renders(&input, ColorModel::Rgb, &expected);
    // Version 2, and a grey profile that stays one plane.
    renders_with(&input, &with_intent(RELATIVE), ColorModel::Rgb, &expected);
    let grey = icc_profile(b"mntr", b"GRAY", &[(b"kTRC", curve.clone())]);
    let input = jp2_colr(
        &encode(&spec(), &rgb[..1]),
        &refs[..1],
        &restricted_icc(&grey),
        &[],
    );
    let expected = plane(
        8,
        false,
        rgb[0]
            .samples
            .iter()
            .map(|value| srgb(linear(*value, 8, &gamma), 8)),
    );
    renders_with(
        &input,
        &with_intent(RELATIVE),
        ColorModel::Grayscale,
        &[expected],
    );
    // Files without an ICC profile are unaffected too.
    let input = jp2(&codestream, &refs, 16, &[]);
    let expected = [direct(&rgb[0]), direct(&rgb[1]), direct(&rgb[2])];
    renders_with(&input, &with_intent(RELATIVE), ColorModel::Rgb, &expected);

    // Parametric function type 4 is outside the restricted reading only.
    let mut tags = matrix_tags([(); 3].map(|()| curve.clone()));
    tags[4].1 = para(4, &[2.0, 0.5, 0.5, 0.25, 0.25, 0.0, 0.125]);
    let profile = version_4(icc_profile(b"scnr", b"RGB ", &tags), b"XYZ ");
    let input = jp2_colr(&codestream, &refs, &restricted_icc(&profile), &[]);
    let type_4 = |x: f64| {
        if x >= 0.25 {
            (0.5 * x + 0.5).powi(2)
        } else {
            0.25 * x + 0.125
        }
    };
    let expected = matrix_srgb([&rgb[0], &rgb[1], &rgb[2]], [&type_4, &gamma, &gamma], 8);
    renders_when_asked(&input, &refs, RELATIVE, ColorModel::Rgb, &expected);
}

#[test]
fn any_icc_rendering_refuses_what_it_cannot_map() {
    let asked = with_intent(RELATIVE);
    let valid = cmyk_profile();
    let four: [SyntheticComponent; 4] =
        std::array::from_fn(|index| component(8, false, 150 + index as u32));
    let refs = four.iter().collect::<Vec<_>>();
    let codestream = encode(&spec(), &four);

    // A profile that the ICC package refuses: version 5, a version 2 one with
    // an element type of version 4, a truncated element, no transform, and a
    // floating-point transform alone.
    let mut version_5 = valid.clone();
    version_5[8] = 5;
    let later = [(b"A2B0", icc_element(b"mAB ", &[0; 24]))];
    let later = version_2(icc_profile(b"prtr", b"CMYK", &later));
    let mut truncated = valid.clone();
    truncated.truncate(valid.len() - 4);
    let bare = |tag| version_4(icc_profile(b"prtr", b"CMYK", &[(tag, vec![0; 8])]), b"XYZ ");
    for (profile, reason) in [
        (version_5, "major version"),
        (later, "version 2 lookup table"),
        (truncated, "size"),
        (bare(b"cprt"), "A2B0"),
        (bare(b"D2B0"), "floating-point"),
    ] {
        for colr in [restricted_icc(&profile), any_icc(&profile)] {
            let input = jp2_colr(&codestream, &refs, &colr, &[]);
            refused_with(&input, &asked, UnsupportedFeature::ColorModel);
            let error = decode(&input, &asked).unwrap_err().to_string();
            assert!(error.contains(reason), "{error}");
        }
    }

    // More and fewer channels than the profile has, a colour association
    // beyond them, and a missing one.
    let colr = any_icc(&valid);
    let five = [&four[..], &[component(8, false, 154)]].concat();
    let five_refs = five.iter().collect::<Vec<_>>();
    let more = encode(&spec(), &five);
    let fewer = encode(&spec(), &four[..3]);
    for input in [
        jp2_colr(&more, &five_refs, &colr, &[]),
        jp2_colr(&fewer, &refs[..3], &colr, &[]),
        jp2_colr(
            &more,
            &five_refs,
            &colr,
            &[cdef(&[
                (0, 0, 1),
                (1, 0, 2),
                (2, 0, 3),
                (3, 0, 4),
                (4, 0, 5),
            ])],
        ),
    ] {
        refused_with(&input, &asked, UnsupportedFeature::ColorModel);
    }
    let missing = jp2_colr(
        &codestream,
        &refs,
        &colr,
        &[cdef(&[
            (0, 0, 1),
            (1, 0, 2),
            (2, 0, 3),
            (3, 0xffff, 0xffff),
        ])],
    );
    assert!(decode(&missing, &asked).is_err());

    // Signed samples have no device value, and subsampled channels are not
    // placed on the image grid.
    let mut signed = four.clone();
    signed[1] = component(8, true, 155);
    let signed_refs = signed.iter().collect::<Vec<_>>();
    let input = jp2_colr(&encode(&spec(), &signed), &signed_refs, &colr, &[]);
    refused_with(&input, &asked, UnsupportedFeature::ColorModel);
    let mut coding = spec();
    coding.sampling = vec![(1, 1), (2, 2), (1, 1), (1, 1)];
    let mut subsampled = four.clone();
    let (width, height) = coding.component_dimensions(1);
    subsampled[1] = synthetic_component(8, false, width, height, 156);
    let subsampled_refs = subsampled.iter().collect::<Vec<_>>();
    let input = jp2_colr(&encode(&coding, &subsampled), &subsampled_refs, &colr, &[]);
    refused_with(&input, &asked, UnsupportedFeature::ComponentLayout);
}

/// The components of an image, as component mode gives them.
fn components_image(components: &[&SyntheticComponent], layout: ComponentLayout) -> Image {
    decode(
        &encode(
            &spec(),
            &components.iter().map(|c| (*c).clone()).collect::<Vec<_>>(),
        ),
        &DecodeOptions::default()
            .with_mode(DecodeMode::Components)
            .with_target_layout(layout),
    )
    .unwrap()
}

#[test]
fn an_icc_profile_applies_to_decoded_components() {
    let inks = [
        component(12, false, 160),
        component(8, false, 161),
        component(3, false, 162),
        component(10, false, 163),
    ];
    let refs = inks.iter().collect::<Vec<_>>();
    let profile = cmyk_profile();
    let converted = |image: &Image| emuella_j2k::apply_icc_profile(image, &profile, RELATIVE);
    let expect = |image: &Image, bits, refs: &[&SyntheticComponent]| {
        let result = converted(image).unwrap();
        let expected = srgb_planes(refs, bits, printed).map(|plane| plane.bytes);
        assert_eq!(result.data, ImageData::Planes(expected.into()));
        assert_eq!(
            result.info,
            ImageInfo::new(
                W,
                H,
                3,
                format(bits, false),
                ColorModel::Rgb,
                ComponentLayout::Planar
            )
            .unwrap()
        );
        assert_eq!(result.component_info.len(), 3);
        for info in &result.component_info {
            assert_eq!((info.width, info.height), (W, H));
            assert_eq!(info.sample_format, format(bits, false));
            assert_eq!(info.source_component, None);
        }
    };
    let planar = components_image(&refs, ComponentLayout::Planar);
    expect(&planar, 12, &refs);

    // Fewer than 8 bits widen to 8, and interleaved samples convert alike.
    let coarse: [SyntheticComponent; 4] =
        std::array::from_fn(|index| component(5, false, 164 + index as u32));
    let coarse = coarse.iter().collect::<Vec<_>>();
    for layout in [ComponentLayout::Planar, ComponentLayout::Interleaved] {
        expect(&components_image(&coarse, layout), 8, &coarse);
    }
    let wide: [SyntheticComponent; 4] =
        std::array::from_fn(|index| component(16, false, 168 + index as u32));
    let wide = wide.iter().collect::<Vec<_>>();
    let mut interleaved = components_image(&wide, ComponentLayout::Interleaved);
    expect(&interleaved, 16, &wide);
    // Big-endian samples hold the same values.
    let ImageData::Interleaved(samples) = &mut interleaved.data else {
        panic!("interleaved output expected")
    };
    for pair in samples.as_chunks_mut::<2>().0 {
        pair.reverse();
    }
    for info in &mut interleaved.component_info {
        info.sample_format = SampleFormat::U16_BE;
    }
    expect(&interleaved, 16, &wide);

    // Images that do not hold the profile's channels.
    let invalid = |image: &Image| {
        assert!(matches!(
            converted(image),
            Err(J2kError::InvalidParameter {
                parameter: "image",
                ..
            })
        ));
    };
    invalid(&components_image(&refs[..3], ComponentLayout::Planar));
    // Sample formats that do not say how to read a sample. The planes of the
    // second hold what it declares: nothing.
    let mut image = planar.clone();
    image.component_info[0].sample_format.byte_order = None;
    invalid(&image);
    let mut image = planar.clone();
    image.component_info[1].sample_format.bits_per_sample = 0;
    let ImageData::Planes(planes) = &mut image.data else {
        panic!("planar output expected")
    };
    planes[1].clear();
    invalid(&image);
    let mut image = planar.clone();
    let ImageData::Planes(planes) = &mut image.data else {
        panic!("planar output expected")
    };
    planes[2].pop();
    invalid(&image);
    image.data = ImageData::Planes(Vec::new());
    invalid(&image);
    image.data = ImageData::Interleaved(vec![0; 4 * (W * H) as usize]);
    invalid(&image);
    let unsupported = |image: &Image, feature| {
        let error = converted(image).unwrap_err();
        assert!(
            matches!(&error, J2kError::Unsupported { feature: actual, .. } if *actual == feature),
            "{error:?}"
        );
    };
    let signed = component(8, true, 172);
    let image = components_image(
        &[&signed, refs[1], refs[2], refs[3]],
        ComponentLayout::Planar,
    );
    unsupported(&image, UnsupportedFeature::ColorModel);
    let mut image = planar.clone();
    image.component_info[3].horizontal_separation = 2;
    unsupported(&image, UnsupportedFeature::ComponentLayout);
    assert!(matches!(
        emuella_j2k::apply_icc_profile(&planar, &profile[..100], RELATIVE),
        Err(J2kError::Unsupported {
            feature: UnsupportedFeature::ColorModel,
            ..
        })
    ));
}

#[test]
fn black_point_compensation_applies_only_when_asked() {
    let inks: [SyntheticComponent; 4] =
        std::array::from_fn(|index| component(8, false, 180 + index as u32));
    let refs = inks.iter().collect::<Vec<_>>();
    let compensated = |intent| with_intent(intent).with_icc_black_point_compensation(true);
    let profile = cmyk_profile();
    // All four inks let through 3/128 of the paper's 0.75, which is 9/512. ISO
    // 18619:2015 4.2.6 and 4.2.7 (PDF pages 16 and 17) then scale XYZ by
    // 512/503 about the PCS white point.
    let colour = |device: &[f64]| {
        let xyz = printed(device);
        let white = [0.9642, 1.0, 0.8249];
        std::array::from_fn(|index| (512.0 * xyz[index] - 9.0 * white[index]) / 503.0)
    };
    let expected = srgb_planes(&refs, 8, colour);
    let plain = srgb_planes(&refs, 8, printed);
    assert_ne!(expected[1].bytes, plain[1].bytes);
    for (brand, spec) in [(*b"jp2 ", spec()), (*b"jph ", ht_spec())] {
        let input = file(
            brand,
            &encode(&spec, &inks),
            &refs,
            Some(&any_icc(&profile)),
            &[],
        );
        renders_with(&input, &with_intent(RELATIVE), ColorModel::Rgb, &plain);
        renders_with(&input, &compensated(RELATIVE), ColorModel::Rgb, &expected);
        // Alone, it does not ask for the profile, and component mode has no
        // use for either.
        let alone = DecodeOptions::default().with_icc_black_point_compensation(true);
        refused_with(&input, &alone, UnsupportedFeature::ColorModel);
        let components = DecodeOptions::default().with_mode(DecodeMode::Components);
        assert_eq!(
            decode(
                &input,
                &compensated(RELATIVE).with_mode(DecodeMode::Components)
            )
            .unwrap(),
            decode(&input, &components).unwrap()
        );
    }

    let image = components_image(&refs, ComponentLayout::Planar);
    let apply = emuella_j2k::apply_icc_profile_with_black_point_compensation;
    let bytes = |planes: [Plane; 3]| ImageData::Planes(planes.map(|plane| plane.bytes).into());
    assert_eq!(
        apply(&image, &profile, RELATIVE).unwrap().data,
        bytes(expected)
    );
    assert_eq!(
        emuella_j2k::apply_icc_profile(&image, &profile, RELATIVE)
            .unwrap()
            .data,
        bytes(plain)
    );

    // An intent, a data colour space and a profile that it does not serve are
    // refused, not rendered without it.
    let element = table(4, |_| [0; 3]);
    let refused: [(Vec<u8>, IccRenderingIntent, &str); 3] = [
        (
            profile,
            IccRenderingIntent::IccAbsoluteColorimetric,
            "ICC-absolute",
        ),
        (
            version_4(
                icc_profile(b"prtr", b"4CLR", &[(b"A2B0", element.clone())]),
                b"XYZ ",
            ),
            RELATIVE,
            "data colour spaces",
        ),
        (
            version_4(
                icc_profile(
                    b"prtr",
                    b"CMYK",
                    &[(b"A2B0", element), (b"B2A1", vec![0; 8])],
                ),
                b"XYZ ",
            ),
            RELATIVE,
            "B2A0",
        ),
    ];
    for (profile, intent, reason) in refused {
        let input = jp2_colr(&encode(&spec(), &inks), &refs, &any_icc(&profile), &[]);
        decode(&input, &with_intent(RELATIVE)).unwrap();
        refused_with(&input, &compensated(intent), UnsupportedFeature::ColorModel);
        for error in [
            decode(&input, &compensated(intent)).unwrap_err(),
            apply(&image, &profile, intent).unwrap_err(),
        ] {
            assert!(error.to_string().contains(reason), "{error}");
        }
    }
}

/// Part 1 states how a restricted profile renders, so the option leaves it
/// alone. The function compensates it.
#[test]
fn a_restricted_profile_is_compensated_by_the_function_only() {
    // A quarter of code FFFCh is 3FFFh, so black is a quarter of white: above
    // the luminance of L* 50, 35937 / 195112, to which it is limited.
    let grey = component(8, false, 184);
    let entries = [0x3FFF, 0xFFFC];
    let profile = icc_profile(b"scnr", b"GRAY", &[(b"kTRC", curv(&entries))]);
    let codestream = encode(&spec(), std::slice::from_ref(&grey));
    let input = jp2_colr(&codestream, &[&grey], &restricted_icc(&profile), &[]);
    let plain = decode(&input, &DecodeOptions::default()).unwrap();
    let options = with_intent(RELATIVE).with_icc_black_point_compensation(true);
    assert_eq!(decode(&input, &options).unwrap(), plain);

    let profile = version_4(profile, b"XYZ ");
    let image = components_image(&[&grey], ComponentLayout::Planar);
    let curve = table_curve(&entries);
    let expected = srgb_planes(&[&grey], 8, |device| {
        let level = (195_112.0 * curve(device[0]) - 35_937.0) / 159_175.0;
        [0.9642, 1.0, 0.8249].map(|white| level * white)
    });
    assert_eq!(
        emuella_j2k::apply_icc_profile_with_black_point_compensation(&image, &profile, RELATIVE)
            .unwrap()
            .data,
        ImageData::Planes(expected.map(|plane| plane.bytes).into())
    );
}

/// Each pixel of 15 channels reads 32,768 grid points, so 131,072 pixels are
/// the most.
#[test]
fn any_icc_rendering_bounds_its_work() {
    let profile = version_4(
        icc_profile(b"prtr", b"FCLR", &[(b"A2B0", table(15, |_| [0; 3]))]),
        b"XYZ ",
    );
    for (width, admitted) in [(512, true), (513, false)] {
        let height = 256;
        let zero = || SyntheticComponent {
            bits_per_sample: 1,
            signed: false,
            samples: vec![0; (width * height) as usize],
        };
        let channels = (0..15).map(|_| zero()).collect::<Vec<_>>();
        let refs = channels.iter().collect::<Vec<_>>();
        let codestream = encode(&SyntheticSpec::new(width, height), &channels);
        let mut input = jp2_colr(&codestream, &refs, &any_icc(&profile), &[]);
        let at = input.windows(4).position(|four| four == b"ihdr").unwrap() + 4;
        input[at..at + 4].copy_from_slice(&height.to_be_bytes());
        input[at + 4..at + 8].copy_from_slice(&width.to_be_bytes());
        let shape = decode_shape(&input, &with_intent(RELATIVE));
        if admitted {
            let shape = shape.unwrap();
            assert_eq!(
                (shape.output_components, shape.codestream_components),
                (3, 15)
            );
        } else {
            refused_with(
                &input,
                &with_intent(RELATIVE),
                UnsupportedFeature::ColorModel,
            );
            let image = decode(
                &input,
                &DecodeOptions::default().with_mode(DecodeMode::Components),
            )
            .unwrap();
            assert!(matches!(
                emuella_j2k::apply_icc_profile(&image, &profile, RELATIVE),
                Err(J2kError::Unsupported {
                    feature: UnsupportedFeature::ColorModel,
                    ..
                })
            ));
        }
    }
}

#[test]
fn jp2_components_decode_at_their_own_formats() {
    // Components that differ in precision and signedness have no single
    // image description; component mode decodes each at its own format.
    let parts = [
        component(4, false, 56),
        component(12, false, 57),
        component(17, true, 58),
    ];
    let codestream = encode(&spec(), &parts);
    let refs = parts.iter().collect::<Vec<_>>();
    let mixed = jp2(&codestream, &refs, 16, &[]);
    assert!(
        inspect(&mixed, &InspectOptions::default())
            .unwrap()
            .image
            .is_none()
    );
    decodes_components(&mixed, &refs);

    // A file the general presentation renders decodes its components too.
    let uniform = [
        component(10, false, 59),
        component(10, false, 60),
        component(10, false, 61),
    ];
    let codestream = encode(&spec(), &uniform);
    let refs = uniform.iter().collect::<Vec<_>>();
    let input = jp2(&codestream, &refs, 16, &[]);
    renders(
        &input,
        ColorModel::Rgb,
        &[
            direct(&uniform[0]),
            direct(&uniform[1]),
            direct(&uniform[2]),
        ],
    );
    decodes_components(&input, &refs);
}

/// The JP2 file decodes in component mode through the general Part 1 path
/// as its codestream components, each at its own format, whole or as a
/// reordered subset, owned or into caller planes, with agreeing shape and
/// descriptors.
#[track_caller]
fn decodes_components(input: &[u8], components: &[&SyntheticComponent]) {
    let count = components.len() as u16;
    let expected = components.iter().map(|c| direct(c)).collect::<Vec<_>>();
    let uniform = expected
        .iter()
        .all(|plane| plane.format == expected[0].format);
    let options = DecodeOptions::default().with_mode(DecodeMode::Components);
    let (image, route) = decode_with_route(input, &options).unwrap();
    assert_eq!(route, DecodeRoute::GeneralPart1);
    assert_eq!(
        (image.info.width, image.info.height, image.info.components),
        (W, H, count)
    );
    assert_eq!(
        image
            .component_info
            .iter()
            .map(|info| info.sample_format)
            .collect::<Vec<_>>(),
        expected
            .iter()
            .map(|plane| plane.format)
            .collect::<Vec<_>>()
    );
    let ImageData::Planes(planes) = &image.data else {
        panic!("planar output expected")
    };
    for (index, (actual, plane)) in planes.iter().zip(&expected).enumerate() {
        assert_eq!(actual, &plane.bytes, "component {index}");
    }
    let shape = decode_shape(input, &options).unwrap();
    assert_eq!(
        (
            shape.width,
            shape.height,
            shape.codestream_components,
            shape.output_components,
            shape.sample_format,
            shape.mode
        ),
        (
            W,
            H,
            count,
            count,
            expected[0].format,
            DecodeMode::Components
        )
    );
    assert_eq!(
        decode_component_info(input, &options).unwrap(),
        image.component_info
    );

    // The last and first components, in that order.
    let subset = options
        .clone()
        .with_requested_components(ComponentSelection::Indices(vec![count - 1, 0]));
    let (image, route) = decode_with_route(input, &subset).unwrap();
    assert_eq!(route, DecodeRoute::GeneralPart1);
    assert_eq!(
        image.data,
        ImageData::Planes(vec![
            expected[usize::from(count) - 1].bytes.clone(),
            expected[0].bytes.clone()
        ])
    );

    // Caller planes, each in its component's own format.
    let mut buffers = expected
        .iter()
        .map(|plane| vec![0x6d; W as usize * plane.format.bytes_per_sample() * H as usize])
        .collect::<Vec<_>>();
    {
        let mut views = buffers
            .iter_mut()
            .zip(&expected)
            .map(|(buffer, plane)| {
                let stride = W as usize * plane.format.bytes_per_sample();
                PlaneMut::new(buffer, W, H, stride, plane.format).unwrap()
            })
            .collect::<Vec<_>>();
        let info = ImageInfo::new(
            W,
            H,
            count,
            shape.sample_format,
            shape.color_model,
            ComponentLayout::Planar,
        )
        .unwrap();
        decode_into(
            input,
            &mut ImageViewMut::Planar {
                info: &info,
                planes: &mut views,
            },
            &options,
        )
        .unwrap();
    }
    for (buffer, plane) in buffers.iter().zip(&expected) {
        assert_eq!(buffer, &plane.bytes);
    }

    // Component partial requests decode on the general Part 1 path as the
    // file's codestream does, ignoring its presentation boxes: a region is
    // the window of each component and a subset the selected components,
    // with agreeing descriptions, incremental decode and caller planes.
    let region = Region {
        x: 2,
        y: 1,
        width: 5,
        height: 3,
    };
    let window = |plane: &Plane| -> Vec<u8> {
        let bytes = plane.format.bytes_per_sample();
        let stride = W as usize * bytes;
        (region.y..region.y + region.height)
            .flat_map(|row| {
                let start = row as usize * stride + region.x as usize * bytes;
                plane.bytes[start..start + region.width as usize * bytes].to_vec()
            })
            .collect()
    };
    let mut incremental = IncrementalDecoder::new();
    incremental.feed(input);
    for (partial, planes) in [
        (
            PartialDecodeOptions::default().with_region(Some(region)),
            expected.iter().map(window).collect::<Vec<_>>(),
        ),
        (
            PartialDecodeOptions::default()
                .with_components(ComponentSelection::Indices(vec![count - 1, 0])),
            vec![
                expected[usize::from(count) - 1].bytes.clone(),
                expected[0].bytes.clone(),
            ],
        ),
    ] {
        let image = decode_partial(input, &partial).unwrap();
        assert_eq!(image.data, ImageData::Planes(planes));
        assert_eq!(decode_partial_info(input, &partial).unwrap(), image.info);
        assert_eq!(
            decode_partial_component_info(input, &partial).unwrap(),
            image.component_info
        );
        assert_eq!(incremental.decode_partial(&partial).unwrap(), image);
        let mut buffers = image
            .component_info
            .iter()
            .map(|info| {
                vec![
                    0x6d;
                    info.width as usize
                        * info.sample_format.bytes_per_sample()
                        * info.height as usize
                ]
            })
            .collect::<Vec<_>>();
        {
            let mut views = buffers
                .iter_mut()
                .zip(&image.component_info)
                .map(|(buffer, info)| {
                    let stride = info.width as usize * info.sample_format.bytes_per_sample();
                    PlaneMut::new(buffer, info.width, info.height, stride, info.sample_format)
                        .unwrap()
                })
                .collect::<Vec<_>>();
            decode_partial_into(
                input,
                &mut ImageViewMut::Planar {
                    info: &image.info,
                    planes: &mut views,
                },
                &partial,
            )
            .unwrap();
        }
        assert_eq!(ImageData::Planes(buffers), image.data);
        // A rendered part has every channel, and a file is rendered in part
        // when it is rendered whole.
        let everything = partial.clone().with_components(ComponentSelection::All);
        let whole = decode(input, &DecodeOptions::default());
        assert_eq!(
            decode_rendered_partial(input, &everything).is_ok(),
            whole.is_ok()
        );
        assert!(matches!(
            decode_rendered_partial(
                input,
                &everything.with_components(ComponentSelection::Indices(vec![0]))
            ),
            Err(J2kError::Unsupported { .. })
        ));
    }

    let interleaved = options.with_target_layout(ComponentLayout::Interleaved);
    if uniform {
        assert_eq!(
            decode(input, &interleaved).unwrap().data,
            ImageData::Interleaved(interleave(&expected))
        );
    } else {
        assert!(matches!(
            decode(input, &interleaved),
            Err(J2kError::Unsupported {
                feature: UnsupportedFeature::ComponentLayout,
                ..
            })
        ));
    }
}

#[test]
fn jph_files_render_through_the_general_presentation() {
    let rgb = [
        component(8, false, 70),
        component(8, false, 71),
        component(8, false, 72),
    ];
    let codestream = encode(&ht_spec(), &rgb);
    let refs = rgb.iter().collect::<Vec<_>>();
    let input = jph(&codestream, &refs, Some(16), &[]);
    renders(
        &input,
        ColorModel::Rgb,
        &[direct(&rgb[0]), direct(&rgb[1]), direct(&rgb[2])],
    );
    decodes_components(&input, &refs);

    let grey = component(12, false, 73);
    let codestream = encode(&ht_spec(), std::slice::from_ref(&grey));
    let input = jph(&codestream, &[&grey], Some(17), &[]);
    renders(&input, ColorModel::Grayscale, &[direct(&grey)]);
    // The container parser admits a JP2 file carrying an HTJ2K codestream;
    // it renders as the JPH file does.
    let input = jp2(&codestream, &[&grey], 17, &[]);
    renders(&input, ColorModel::Grayscale, &[direct(&grey)]);
}

#[test]
fn mixed_precision_jph_components_decode_at_their_own_formats() {
    // A JPH file whose components differ in precision and signedness
    // carries a Bits Per Component box (I.5.3.2) and has no single image
    // description, so its component selection is validated against the
    // codestream's SIZ, as a JP2 file's is, and its components decode.
    let parts = [
        component(4, false, 77),
        component(12, false, 78),
        component(17, true, 79),
    ];
    let codestream = encode(&ht_spec(), &parts);
    let refs = parts.iter().collect::<Vec<_>>();
    let input = jph(&codestream, &refs, Some(16), &[]);
    assert!(
        inspect(&input, &InspectOptions::default())
            .unwrap()
            .image
            .is_none()
    );
    decodes_components(&input, &refs);
    // Rendering such a file stays refused.
    assert!(matches!(
        decode(&input, &DecodeOptions::default()),
        Err(J2kError::Unsupported { .. })
    ));

    // A selection outside the SIZ component count is still a parameter error.
    let outside = DecodeOptions::default()
        .with_mode(DecodeMode::Components)
        .with_requested_components(ComponentSelection::Indices(vec![3]));
    assert!(matches!(
        decode(&input, &outside),
        Err(J2kError::InvalidParameter {
            parameter: "components",
            ..
        })
    ));
}

#[test]
fn jph_without_a_colour_specification_decodes_only_components() {
    // With no colour specification the colourspace is unspecified (D.2), so
    // only component mode, which interprets no colour, decodes the file.
    let parts = [
        component(8, false, 74),
        component(8, false, 75),
        component(8, false, 76),
    ];
    let codestream = encode(&ht_spec(), &parts);
    let refs = parts.iter().collect::<Vec<_>>();
    let input = jph(&codestream, &refs, None, &[]);
    assert!(matches!(
        inspect(&input, &InspectOptions::default()).unwrap().support,
        SupportStatus::Unsupported { .. }
    ));
    refused(&input, UnsupportedFeature::ColorModel);
    decodes_components(&input, &refs);
}

#[test]
fn shared_and_application_defined_colours_are_not_rendered() {
    // Several channels may carry one colour, as in a colour filter array
    // (D.6.2), and a channel may carry an application-defined colour
    // (D.6.3); neither has one rendered value per colour.
    let parts = [
        component(8, false, 77),
        component(8, false, 78),
        component(8, false, 79),
        component(8, false, 80),
    ];
    let codestream = encode(&ht_spec(), &parts);
    let refs = parts.iter().collect::<Vec<_>>();
    for definitions in [
        [(0, 0, 1), (1, 0, 2), (2, 0, 2), (3, 0, 3)],
        [(0, 0, 1), (1, 0, 2), (2, 0, 3), (3, 3, 0)],
    ] {
        let input = jph(&codestream, &refs, Some(16), &[cdef(&definitions)]);
        assert!(matches!(
            inspect(&input, &InspectOptions::default()).unwrap().support,
            SupportStatus::Unsupported { .. }
        ));
        let error = decode(&input, &DecodeOptions::default()).unwrap_err();
        assert!(matches!(error, J2kError::Unsupported { .. }), "{error:?}");
        decodes_components(&input, &refs);
    }
    // A repeated identical entry names no second channel for the colour.
    let three = refs[..3].to_vec();
    let codestream = encode(&ht_spec(), &parts[..3]);
    let definitions = [(0, 0, 3), (1, 0, 2), (2, 0, 1), (2, 0, 1)];
    let input = jph(&codestream, &three, Some(16), &[cdef(&definitions)]);
    renders(
        &input,
        ColorModel::Rgb,
        &parts[..3].iter().rev().map(direct).collect::<Vec<_>>(),
    );
    let codestream = encode(&spec(), &parts[..3]);
    let input = jp2(&codestream, &three, 16, &[cdef(&definitions)]);
    renders(
        &input,
        ColorModel::Rgb,
        &parts[..3].iter().rev().map(direct).collect::<Vec<_>>(),
    );
}

/// `component` held on the image grid: each image sample takes the value of
/// the component sample whose grid area contains it (sample and hold). At an
/// image origin between component samples, the image's first grid points
/// precede every component sample and take the first one.
fn held(
    coding: &SyntheticSpec,
    index: usize,
    component: &SyntheticComponent,
) -> SyntheticComponent {
    let (separation_x, separation_y) = coding.sampling[index];
    let (origin_x, origin_y) = coding.image_origin;
    let (width, _) = coding.component_dimensions(index);
    let position = |origin: u32, offset: u32, separation: u8| {
        let separation = u32::from(separation);
        ((origin + offset) / separation).saturating_sub(origin.div_ceil(separation))
    };
    let samples = (0..H)
        .flat_map(|y| (0..W).map(move |x| (x, y)))
        .map(|(x, y)| {
            let column = position(origin_x, x, separation_x);
            let row = position(origin_y, y, separation_y);
            component.samples[(row * width + column) as usize]
        })
        .collect();
    SyntheticComponent {
        bits_per_sample: component.bits_per_sample,
        signed: component.signed,
        samples,
    }
}

#[test]
fn subsampled_sycc_chroma_is_held_on_the_image_grid() {
    // ISO/IEC 15444-4 G.3 upsamples subsampled sYCC chroma before the
    // conversion and leaves the method open; this presentation holds each
    // sample over its grid area, at an odd image origin as well as zero.
    for (origin, ht) in [((0, 0), false), ((3, 1), false), ((5, 2), true)] {
        let mut coding = if ht { ht_spec() } else { spec() };
        coding.image_origin = origin;
        coding.sampling = vec![(1, 1), (2, 2), (2, 2)];
        let ycc = (0..3)
            .map(|index| {
                let (width, height) = coding.component_dimensions(index);
                synthetic_component(8, false, width, height, 81 + index as u32)
            })
            .collect::<Vec<_>>();
        let codestream = encode(&coding, &ycc);
        let refs = ycc.iter().collect::<Vec<_>>();
        let input = if ht {
            jph(&codestream, &refs, Some(18), &[])
        } else {
            jp2(&codestream, &refs, 18, &[])
        };
        let chroma = [held(&coding, 1, &ycc[1]), held(&coding, 2, &ycc[2])];
        renders(
            &input,
            ColorModel::Rgb,
            &sycc(&ycc[0], &chroma[0], &chroma[1], 8),
        );

        // Other colourspaces keep subsampled channels unsupported.
        let input = if ht {
            jph(&codestream, &refs, Some(16), &[])
        } else {
            jp2(&codestream, &refs, 16, &[])
        };
        refused(&input, UnsupportedFeature::ComponentLayout);
    }
}

/// A JPH file whose colour specification has the code points `values`, and the
/// last byte `range`.
fn jph_points(
    codestream: &[u8],
    components: &[&SyntheticComponent],
    values: [u16; 3],
    range: u8,
    extra: &[Vec<u8>],
) -> Vec<u8> {
    let mut colr = vec![5, 0, 0];
    colr.extend(values.iter().flat_map(|value| value.to_be_bytes()));
    colr.push(range);
    file(*b"jph ", codestream, components, Some(&colr), extra)
}

/// R, G and B of `bits` from the narrow range of Y, Cb and Cr of the
/// MatrixCoefficients 1 of Rec. ITU-T H.273, whose operations 45 to 47 are
/// solved here for the three signals, where they are those of sRGB.
fn narrow_709(ycc: [&SyntheticComponent; 3], bits: u8) -> [Plane; 3] {
    let maximum = ((1_u64 << bits) - 1) as f64;
    let mut planes = [Vec::new(), Vec::new(), Vec::new()];
    for index in 0..ycc[0].samples.len() {
        let of = |component: &SyntheticComponent, black: f64, steps: f64| {
            let part = 2.0_f64.powi(i32::from(component.bits_per_sample) - 8);
            (component.samples[index] as f64 / part - black) / steps
        };
        let luma = of(ycc[0], 16.0, 219.0);
        let blue = luma + of(ycc[1], 128.0, 224.0) * 1.8556;
        let red = luma + of(ycc[2], 128.0, 224.0) * 1.5748;
        let green = (luma - 0.2126 * red - 0.0722 * blue) / 0.7152;
        for (plane, signal) in planes.iter_mut().zip([red, green, blue]) {
            plane.push((signal * maximum + 0.5).floor().clamp(0.0, maximum) as i64);
        }
    }
    planes.map(|values| plane(bits, false, values))
}

#[test]
fn jph_code_points_render_whole_and_in_parts() {
    // Y, Cb and Cr of the primaries and transfer of sRGB, in the narrow range,
    // at one precision and at several.
    for bits in [[8, 8, 8], [10, 8, 12]] {
        let ycc = [0, 1, 2].map(|at| component(bits[at], false, 90 + at as u32));
        let codestream = encode(&ht_spec(), &ycc);
        let refs = ycc.iter().collect::<Vec<_>>();
        let finest = bits.into_iter().max().unwrap();
        // The low bits of the last byte are reserved.
        for range in [0, 0x7f] {
            let input = jph_points(&codestream, &refs, [1, 13, 1], range, &[]);
            let expected = narrow_709([&ycc[0], &ycc[1], &ycc[2]], finest);
            renders(&input, ColorModel::Rgb, &expected);
            let points = ColorCodePoints::new(1, 13, 1, false);
            assert_eq!(inspect_color_code_points(&input).unwrap(), Some(points));
            decodes_components(&input, &refs);
        }
    }
    // The code points of sRGB leave the samples as they are.
    let rgb = [93, 94, 95].map(|seed| component(8, false, seed));
    let codestream = encode(&ht_spec(), &rgb);
    let refs = rgb.iter().collect::<Vec<_>>();
    let input = jph_points(&codestream, &refs, [1, 13, 0], 0x80, &[]);
    renders(
        &input,
        ColorModel::Rgb,
        &[direct(&rgb[0]), direct(&rgb[1]), direct(&rgb[2])],
    );
}

#[test]
fn jph_code_points_follow_channel_definitions_and_palettes() {
    let parts = [96, 97, 98, 99].map(|seed| component(8, false, seed));
    let codestream = encode(&ht_spec(), &parts);
    let refs = parts.iter().collect::<Vec<_>>();
    // Cr, Cb, Y and opacity.
    let defined = |kind| cdef(&[(0, 0, 3), (1, 0, 2), (2, 0, 1), (3, kind, 0)]);
    let input = jph_points(&codestream, &refs, [1, 13, 1], 0, &[defined(1)]);
    let [red, green, blue] = narrow_709([&parts[2], &parts[1], &parts[0]], 8);
    renders(
        &input,
        ColorModel::Rgba,
        &[red, green, blue, direct(&parts[3])],
    );
    let premultiplied = jph_points(&codestream, &refs, [1, 13, 1], 0, &[defined(2)]);
    refused(&premultiplied, UnsupportedFeature::ContainerBox);
    decodes_components(&premultiplied, &refs);

    // One component gives the three through a palette.
    let index = component(2, false, 100);
    let mut coding = ht_spec();
    // The fixture's HT blocks have two bit-planes at least.
    coding.finer_steps = 1;
    let codestream = encode(&coding, std::slice::from_ref(&index));
    let columns = [101, 102, 103].map(|seed| column(4, 8, false, seed));
    let extra = [
        pclr(&[(8, false); 3], &columns),
        cmap(&[(0, Some(0)), (0, Some(1)), (0, Some(2))]),
    ];
    let input = jph_points(&codestream, &[&index], [1, 13, 1], 0, &extra);
    let ycc = columns.map(|table| SyntheticComponent {
        bits_per_sample: 8,
        signed: false,
        samples: index.samples.iter().map(|at| table[*at as usize]).collect(),
    });
    let expected = narrow_709([&ycc[0], &ycc[1], &ycc[2]], 8);
    let image = decode(&input, &DecodeOptions::default()).unwrap();
    let planes = expected.map(|plane| plane.bytes);
    assert_eq!(image.data, ImageData::Planes(planes.to_vec()));
    // A row of the image.
    let row = Region {
        x: 0,
        y: 3,
        width: W,
        height: 1,
    };
    let options = PartialDecodeOptions::default().with_region(Some(row));
    let image = decode_rendered_partial(&input, &options).unwrap();
    let at = 3 * W as usize;
    let row = planes.map(|plane| plane[at..at + W as usize].to_vec());
    assert_eq!(image.data, ImageData::Planes(row.to_vec()));
}

#[test]
fn subsampled_chroma_of_jph_code_points_is_held_on_the_image_grid() {
    let mut coding = ht_spec();
    coding.image_origin = (5, 2);
    coding.sampling = vec![(1, 1), (2, 2), (2, 1)];
    let ycc = (0..3)
        .map(|index| {
            let (width, height) = coding.component_dimensions(index);
            synthetic_component(8, false, width, height, 104 + index as u32)
        })
        .collect::<Vec<_>>();
    let codestream = encode(&coding, &ycc);
    let refs = ycc.iter().collect::<Vec<_>>();
    let input = jph_points(&codestream, &refs, [1, 13, 1], 0, &[]);
    let chroma = [held(&coding, 1, &ycc[1]), held(&coding, 2, &ycc[2])];
    let expected = narrow_709([&ycc[0], &chroma[0], &chroma[1]], 8);
    renders(&input, ColorModel::Rgb, &expected);
    // Red, green and blue have no chroma.
    let input = jph_points(&codestream, &refs, [1, 13, 0], 0, &[]);
    refused(&input, UnsupportedFeature::ComponentLayout);
}

#[test]
fn jph_code_points_without_a_picture_are_refused() {
    let parts = [107, 108, 109, 110].map(|seed| component(8, false, seed));
    let refs = parts.iter().collect::<Vec<_>>();
    let three = encode(&ht_spec(), &parts[..3]);
    let refusal = |input: &[u8], named: &str| {
        assert!(matches!(
            inspect(input, &InspectOptions::default()).unwrap().support,
            SupportStatus::Unsupported { .. }
        ));
        refused(input, UnsupportedFeature::ColorModel);
        let error = decode(input, &DecodeOptions::default()).unwrap_err();
        assert!(error.to_string().contains(named), "{error}");
    };
    for (values, named) in [
        ([2, 1, 1], "ColourPrimaries 2 is unspecified"),
        ([1, 3, 1], "TransferCharacteristics 3 is reserved"),
        ([9, 16, 9], "TransferCharacteristics 16 (PQ)"),
        ([9, 18, 9], "TransferCharacteristics 18 (HLG)"),
        ([1, 1, 11], "MatrixCoefficients 11 (Y'D'ZD'X)"),
        ([1, 1, 15], "MatrixCoefficients 15 (IPT-C2)"),
        ([1, 1, 18], "MatrixCoefficients 18 is reserved"),
    ] {
        let input = jph_points(&three, &refs[..3], values, 0, &[]);
        refusal(&input, named);
        decodes_components(&input, &refs[..3]);
    }
    // There are three colours, whatever the file says of its channels.
    let count = |components: usize, extra: &[Vec<u8>]| {
        let codestream = encode(&ht_spec(), &parts[..components]);
        jph_points(&codestream, &refs[..components], [1, 1, 1], 0, extra)
    };
    refusal(&count(2, &[]), "fewer channels");
    refusal(&count(4, &[]), "more channels");
    let fourth = cdef(&[(0, 0, 1), (1, 0, 2), (2, 0, 3), (3, 0, 4)]);
    refusal(&count(4, &[fourth]), "not one of the three");
    let signed = [111, 112, 113].map(|seed| component(8, true, seed));
    let codestream = encode(&ht_spec(), &signed);
    let refs = signed.iter().collect::<Vec<_>>();
    let input = jph_points(&codestream, &refs, [1, 13, 1], 0, &[]);
    refusal(&input, "unsigned channel values only");
    // A JP2 file has no such method.
    let refs = parts[..3].iter().collect::<Vec<_>>();
    let colr = [5, 0, 0, 0, 1, 0, 13, 0, 1, 0];
    let input = jp2_colr(&three, &refs, &colr, &[]);
    refusal(&input, "not implemented for rendered output");
}

#[test]
fn a_parameterised_specification_of_another_length_is_malformed() {
    let parts = [114, 115, 116].map(|seed| component(8, false, seed));
    let codestream = encode(&ht_spec(), &parts);
    let refs = parts.iter().collect::<Vec<_>>();
    let colr = [5, 0, 0, 0, 1, 0, 13, 0, 1, 0, 0, 0];
    for length in 3..=colr.len() {
        let input = file(*b"jph ", &codestream, &refs, Some(&colr[..length]), &[]);
        let points = inspect_color_code_points(&input);
        let image = decode(&input, &DecodeOptions::default());
        if length == 10 {
            assert!(points.is_ok() && image.is_ok());
            continue;
        }
        for error in [points.unwrap_err(), image.unwrap_err()] {
            assert!(matches!(error, J2kError::InvalidInput { .. }), "{error:?}");
        }
    }
    // Every cut and every changed byte of the header has an answer.
    let input = jph_points(&codestream, &refs, [1, 13, 1], 0, &[]);
    let header = input.len() - codestream.len();
    for length in 0..header {
        assert!(decode(&input[..length], &DecodeOptions::default()).is_err());
        let _ = inspect_color_code_points(&input[..length]);
    }
    for at in 0..header {
        for value in [0, 1, 0x7f, 0xff] {
            let mut damaged = input.clone();
            damaged[at] = value;
            let _ = decode(&damaged, &DecodeOptions::default());
            let _ = inspect_color_code_points(&damaged);
        }
    }
}

#[test]
fn resolution_boxes_surface_as_stored() {
    let grey = component(8, false, 84);
    let codestream = encode(&spec(), std::slice::from_ref(&grey));
    let fields = |values: [u16; 4], exponents: [i8; 2]| {
        let mut bytes = values
            .iter()
            .flat_map(|value| value.to_be_bytes())
            .collect::<Vec<_>>();
        bytes.extend(exponents.map(|exponent| exponent as u8));
        bytes
    };
    let mut res = jp2_box(*b"resc", &fields([300, 1, 254, 2], [2, -1]));
    res.extend(jp2_box(
        *b"resd",
        &fields([7200, 254, 1, 65535], [-128, 127]),
    ));
    let input = jp2(&codestream, &[&grey], 17, &[jp2_box(*b"res ", &res)]);
    let resolution = inspect(&input, &InspectOptions::default())
        .unwrap()
        .container
        .unwrap()
        .resolution
        .unwrap();
    let grid = |capture: &GridResolution| {
        (
            capture.vertical_numerator,
            capture.vertical_denominator,
            capture.horizontal_numerator,
            capture.horizontal_denominator,
            capture.vertical_exponent,
            capture.horizontal_exponent,
        )
    };
    assert_eq!(
        grid(resolution.capture.as_ref().unwrap()),
        (300, 1, 254, 2, 2, -1)
    );
    assert_eq!(
        grid(resolution.default_display.as_ref().unwrap()),
        (7200, 254, 1, 65535, -128, 127)
    );
    renders(&input, ColorModel::Grayscale, &[direct(&grey)]);

    let display_only = jp2_box(*b"resd", &fields([1, 1, 1, 1], [0, 0]));
    let input = jp2(
        &codestream,
        &[&grey],
        17,
        &[jp2_box(*b"res ", &display_only)],
    );
    let resolution = inspect(&input, &InspectOptions::default())
        .unwrap()
        .container
        .unwrap()
        .resolution
        .unwrap();
    assert!(resolution.capture.is_none() && resolution.default_display.is_some());

    let input = jp2(&codestream, &[&grey], 17, &[]);
    assert!(
        inspect(&input, &InspectOptions::default())
            .unwrap()
            .container
            .unwrap()
            .resolution
            .is_none()
    );

    // A truncated child fails closed.
    let short = jp2_box(*b"resc", &fields([1, 1, 1, 1], [0, 0])[..9]);
    let input = jp2(&codestream, &[&grey], 17, &[jp2_box(*b"res ", &short)]);
    assert!(inspect(&input, &InspectOptions::default()).is_err());
}

/// A JP2 or JPH file whose codestream uses a Part 2 extension is refused
/// with the name of the extension, in the main header or a tile's, for each
/// colour specification, and whether or not any ICC profile may render.
#[test]
fn files_with_part_2_codestreams_are_refused_by_name() {
    use emuella_j2k_codestream::general_part1_fixture::SyntheticBand::{Across, Coded};
    use emuella_j2k_codestream::general_part1_fixture::{SyntheticKernel, SyntheticNumbers};
    use emuella_j2k_codestream::part2_fixture::{
        DFS, NonLinearity, Offsets, Segment, dco, nlt, with_dc_offsets, with_point_transforms,
        with_precinct_lengths,
    };
    let table = NonLinearity::LookUpTable(0, u32::MAX, 8, &[255, 0]);
    let curves: Vec<Segment> = vec![nlt(None, (8, false), table)];
    let offsets: Vec<Segment> = vec![dco(Offsets::I16(&[100, 128, 130]))];
    let profile = icc_profile(
        b"scnr",
        b"RGB ",
        &matrix_tags([curv(&[461]), curv(&[461]), curv(&[461])]),
    );
    let mut enumerated = vec![1, 0, 0];
    enumerated.extend(16_u32.to_be_bytes());
    let rgb = [1, 2, 3].map(|seed| component(8, false, seed));
    let refs = [&rgb[0], &rgb[1], &rgb[2]];
    for ht in [false, true] {
        let mut spec = SyntheticSpec::new(W, H);
        spec.progression = ProgressionOrder::Rpcl;
        spec.code_block_style = if ht { 0x40 } else { 0 };
        spec.packet_lengths = SyntheticPacketLengths::Plt;
        let plain = encode(&spec, &rgb);
        spec.irreversible = true;
        spec.deadzones = vec![1 << 14];
        let adjusted = encode(&spec, &rgb);
        spec.deadzones.clear();
        spec.trellis = true;
        let trellis = encode(&spec, &rgb);
        spec.trellis = false;
        // One level that splits rows alone.
        spec.decomposition_segments = vec![(DFS, vec![1, 1, 0x80])];
        spec.decompose(0x81, vec![Across(vec![Coded])]);
        let decomposed = encode(&spec, &rgb);
        spec.decomposition = None;
        // The coefficients stand for the samples of a lazy wavelet.
        let lazy = SyntheticKernel {
            index: 2,
            starts_odd: false,
            scale: None,
            steps: Vec::new(),
        };
        spec.decomposition_segments = vec![lazy.segment(SyntheticNumbers::I8)];
        spec.transform_with(&lazy);
        for (name, codestream) in [
            ("Annex K", with_point_transforms(&plain, &curves, &[])),
            (
                "Annex K",
                with_point_transforms(&plain, &[], &[(0, curves.clone())]),
            ),
            ("Annex B", with_dc_offsets(&plain, &offsets, &[])),
            (
                "Annex B",
                with_dc_offsets(&plain, &[], &[(0, offsets.clone())]),
            ),
            ("Annex C", adjusted),
            ("Annex D", trellis),
            ("Annex F", decomposed),
            ("Annex G", encode(&spec, &rgb)),
            ("A.3.14", with_precinct_lengths(&plain, 1, true)),
        ] {
            // The codestream by itself decodes.
            decode(&codestream, &DecodeOptions::default()).unwrap();
            for colr in [&enumerated, &restricted_icc(&profile)] {
                let brand = if ht { *b"jph " } else { *b"jp2 " };
                let input = file(brand, &codestream, &refs, Some(colr), &[]);
                for intent in [None, Some(IccRenderingIntent::MediaRelativeColorimetric)] {
                    for mode in [DecodeMode::Rendered, DecodeMode::Components] {
                        let options = DecodeOptions::default()
                            .with_mode(mode)
                            .with_any_icc_profile(intent);
                        let outcome = decode(&input, &options);
                        let Err(J2kError::Unsupported { detail, .. }) = &outcome else {
                            panic!("{name} {ht} {mode:?} {intent:?}: {outcome:?}");
                        };
                        assert!(detail.contains(name), "{name}: {detail}");
                    }
                }
                let partial = decode_partial(&input, &PartialDecodeOptions::default());
                assert!(matches!(partial, Err(J2kError::Unsupported { .. })));
            }
        }
    }
}
