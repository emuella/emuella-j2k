//! The answers of the retired owned baseline route R11 (`owned-baseline`),
//! including the region-selected and layer-limited partial requests that it
//! served, which the general Part 1 path now gives.
//!
//! The digests of R11's answers were recorded from the owned engine before
//! its removal, on fixtures that reached each of the 17 profiles it
//! admitted and every request form it served. The general path reproduces
//! each answer: samples, `ImageInfo` and component descriptors. Every
//! endpoint that describes a request or writes caller-owned output is then
//! required to agree with `decode`, which covers the requests that the
//! retirement added.

use super::prepared_family_parity_tests::{codestream_of, sha256_hex, source_decoder};
use super::*;

const SENTINEL: u8 = 0x5a;
const PADDING: usize = 5;

fn pattern(count: usize, seed: usize) -> Vec<u8> {
    (0..count)
        .map(|index| ((index * 37 + index / 7 * 11 + seed * 13) % 251) as u8)
        .collect()
}

/// Little-endian 16-bit samples of at most 14 significant bits.
fn pattern_u16(count: usize, seed: usize) -> Vec<u8> {
    pattern(count * 2, seed)
        .chunks(2)
        .flat_map(|pair| [pair[0], pair[1] & 0x3f])
        .collect()
}

/// The P4 fixtures, which include the authored multitile, multi-component,
/// quality-layer, sampled and 9-7 shapes, and encodings of each owned
/// profile: grey and RGB, 8 and 16 bits, zero to two decomposition levels,
/// single and multiple tiles, two and four components, sampled components,
/// precincts, an image origin, and the public encoder's raw and JP2 output.
fn fixtures() -> Vec<(String, Vec<u8>)> {
    let mut fixtures = super::prepared_family_parity_tests::fixtures()
        .into_iter()
        .map(|fixture| (fixture.name.to_string(), fixture.bytes))
        .collect::<Vec<_>>();
    let (width, height) = (61_u32, 47_u32);
    let (w, h) = (width as usize, height as usize);
    let grey8 = pattern(w * h, 1);
    let grey16 = pattern_u16(w * h, 2);
    let rgb8 = pattern(w * h * 3, 3);
    let rgb16 = pattern_u16(w * h * 3, 4);
    let g8 = codestream::GrayscaleU8Encode {
        width,
        height,
        samples: &grey8,
        stride_bytes: w,
    };
    let g16 = codestream::GrayscaleU16LeEncode {
        width,
        height,
        samples: &grey16,
        stride_bytes: w * 2,
    };
    let c8 = codestream::RgbU8Encode {
        width,
        height,
        samples: &rgb8,
        stride_bytes: w * 3,
    };
    let c16 = codestream::RgbU16LeEncode {
        width,
        height,
        samples: &rgb16,
        stride_bytes: w * 6,
    };
    let tile = codestream::TileSize {
        width: 32,
        height: 32,
    };
    let planes = (0..4)
        .map(|seed| pattern(w * h, seed + 5))
        .collect::<Vec<_>>();
    let plane_refs = planes.iter().map(Vec::as_slice).collect::<Vec<_>>();
    let half = pattern(w.div_ceil(2) * h, 9);
    let quarter = pattern(w.div_ceil(2) * h.div_ceil(2), 10);
    let sampled = [
        codestream::SubsampledU8TestComponent {
            horizontal_separation: 1,
            vertical_separation: 1,
            samples: &grey8,
        },
        codestream::SubsampledU8TestComponent {
            horizontal_separation: 2,
            vertical_separation: 1,
            samples: &half,
        },
        codestream::SubsampledU8TestComponent {
            horizontal_separation: 2,
            vertical_separation: 2,
            samples: &quarter,
        },
    ];
    let square = pattern(128 * 128, 11);
    let wide = pattern(256 * 192, 12);
    let encoded = [
        ("grey-u8-l0", codestream::encode_grayscale_u8_no_decomp(g8)),
        ("grey-u8-l1", codestream::encode_grayscale_u8_one_decomp(g8)),
        ("grey-u8-l2", codestream::encode_grayscale_u8_two_decomp(g8)),
        (
            "grey-u8-l2-tiles",
            codestream::encode_grayscale_u8_two_decomp_multitile(g8, tile),
        ),
        (
            "grey-u8-l2-tiles-origin",
            codestream::encode_grayscale_u8_two_decomp_multitile_test_fixture(
                g8,
                codestream::NativeMultitileTestGeometry {
                    image_origin_x: 4,
                    image_origin_y: 8,
                    tile_origin_x: 0,
                    tile_origin_y: 0,
                    tile_width: 24,
                    tile_height: 20,
                },
            ),
        ),
        (
            "grey-u16-l0",
            codestream::encode_grayscale_u16_le_no_decomp(g16),
        ),
        (
            "grey-u16-l1",
            codestream::encode_grayscale_u16_le_one_decomp(g16),
        ),
        (
            "grey-u16-l2",
            codestream::encode_grayscale_u16_le_two_decomp(g16),
        ),
        (
            "grey-u16-l2-tiles",
            codestream::encode_grayscale_u16_le_two_decomp_multitile(g16, tile),
        ),
        (
            "grey-u14-l1",
            codestream::encode_grayscale_u16_le_with_precision(g16, 14, 1, None),
        ),
        ("rgb-u8-l0", codestream::encode_rgb_u8_no_decomp(c8)),
        ("rgb-u8-l1", codestream::encode_rgb_u8_one_decomp(c8)),
        ("rgb-u8-l2", codestream::encode_rgb_u8_two_decomp(c8)),
        (
            "rgb-u8-l2-tiles",
            codestream::encode_rgb_u8_two_decomp_multitile(c8, tile),
        ),
        ("rgb-u16-l0", codestream::encode_rgb_u16_le_no_decomp(c16)),
        ("rgb-u16-l1", codestream::encode_rgb_u16_le_one_decomp(c16)),
        ("rgb-u16-l2", codestream::encode_rgb_u16_le_two_decomp(c16)),
        (
            "rgb-u16-l2-tiles",
            codestream::encode_rgb_u16_le_two_decomp_multitile(c16, tile),
        ),
        (
            "two-u8-l0",
            codestream::encode_planar_u8_no_decomp_test_fixture(width, height, &plane_refs[..2]),
        ),
        (
            "four-u8-l0",
            codestream::encode_planar_u8_no_decomp_test_fixture(width, height, &plane_refs),
        ),
        (
            "sampled-l0",
            codestream::encode_planar_u8_subsampled_no_decomp_test_fixture(width, height, &sampled),
        ),
        (
            "sampled-l1",
            codestream::encode_planar_u8_subsampled_one_decomp_test_fixture(
                width, height, &sampled,
            ),
        ),
        (
            "sampled-l2",
            codestream::encode_planar_u8_subsampled_two_decomp_test_fixture(
                width, height, &sampled,
            ),
        ),
        (
            "cprl-precincts",
            codestream::encode_grayscale_u8_cprl_precinct_test_fixture(
                codestream::GrayscaleU8Encode {
                    width: 128,
                    height: 128,
                    samples: &square,
                    stride_bytes: 128,
                },
            ),
        ),
        (
            "cprl-precincts-l1",
            codestream::encode_grayscale_u8_one_decomp_cprl_precinct_test_fixture(
                codestream::GrayscaleU8Encode {
                    width: 256,
                    height: 192,
                    samples: &wide,
                    stride_bytes: 256,
                },
            ),
        ),
    ];
    for (name, bytes) in encoded {
        fixtures.push((
            name.to_string(),
            bytes.unwrap_or_else(|error| panic!("{name}: {error:?}")),
        ));
    }
    // The public encoder, raw and wrapped, reversible and irreversible.
    for (components, format, samples) in [
        (1_u16, SampleFormat::U8, &grey8),
        (1, SampleFormat::U16_LE, &grey16),
        (3, SampleFormat::U8, &rgb8),
        (3, SampleFormat::U16_LE, &rgb16),
    ] {
        let info = ImageInfo::new(
            width,
            height,
            components,
            format,
            if components == 1 {
                ColorModel::Grayscale
            } else {
                ColorModel::Rgb
            },
            ComponentLayout::Interleaved,
        )
        .unwrap();
        let bits = format.bytes_per_sample() * 8;
        for (suffix, options) in [
            ("l0", EncodeOptions::default().with_decomposition_levels(0)),
            ("l2", EncodeOptions::default().with_decomposition_levels(2)),
            (
                "l0-jp2",
                EncodeOptions::default()
                    .with_decomposition_levels(0)
                    .with_format(OutputFormat::Jp2),
            ),
            (
                "l2-jp2",
                EncodeOptions::default()
                    .with_decomposition_levels(2)
                    .with_format(OutputFormat::Jp2),
            ),
            (
                "97",
                EncodeOptions::default()
                    .with_quality(EncodeQuality::TargetRate {
                        bits_per_pixel: 2.0,
                    })
                    .with_transform(WaveletTransform::Irreversible97)
                    .with_decomposition_levels(2),
            ),
        ] {
            let name = format!("encode-{components}x{bits}-{suffix}");
            let view = ImageView::Interleaved {
                info: &info,
                samples,
                stride_bytes: w * usize::from(components) * format.bytes_per_sample(),
            };
            let bytes =
                super::encode(view, &options).unwrap_or_else(|error| panic!("{name}: {error:?}"));
            fixtures.push((name, bytes));
        }
    }
    fixtures
}

fn component_count(input: &[u8]) -> u16 {
    codestream::parse(codestream_of(input))
        .unwrap()
        .siz
        .component_count()
}

/// The full-decode request forms, for an input of `components`: rendered,
/// whole, explicit and reordered component selections, layer limits, and
/// requests that every path refuses. Each runs in both layouts.
fn requests(components: u16) -> Vec<(&'static str, DecodeOptions)> {
    let last = components - 1;
    let base = DecodeOptions::default().with_mode(DecodeMode::Components);
    let mut requests = vec![
        (
            "rendered",
            DecodeOptions::default().with_mode(DecodeMode::Rendered),
        ),
        ("whole", base.clone()),
        (
            "identity",
            base.clone()
                .with_requested_components(ComponentSelection::Indices((0..components).collect())),
        ),
        (
            "component",
            base.clone()
                .with_requested_components(ComponentSelection::Indices(vec![last])),
        ),
        (
            "layer-limited",
            base.clone().with_max_quality_layers(Some(1)),
        ),
        (
            "all-layers",
            base.clone().with_max_quality_layers(Some(u16::MAX)),
        ),
        (
            "component-layer-limited",
            base.clone()
                .with_requested_components(ComponentSelection::Indices(vec![last]))
                .with_max_quality_layers(Some(1)),
        ),
        ("zero-layers", base.clone().with_max_quality_layers(Some(0))),
        (
            "component-outside",
            base.clone()
                .with_requested_components(ComponentSelection::Indices(vec![components])),
        ),
        (
            "rendered-component",
            DecodeOptions::default()
                .with_mode(DecodeMode::Rendered)
                .with_requested_components(ComponentSelection::Indices(vec![0])),
        ),
    ];
    if components > 1 {
        requests.push((
            "components",
            base.clone()
                .with_requested_components(ComponentSelection::Indices(vec![last, 0])),
        ));
        requests.push((
            "duplicate",
            base.with_requested_components(ComponentSelection::Indices(vec![0, 0])),
        ));
    }
    requests
}

/// The planes of caller-owned planar storage for `image`.
fn planes_of(image: &Image) -> Vec<(u32, u32, SampleFormat)> {
    if image.component_info.is_empty() {
        let info = &image.info;
        vec![(info.width, info.height, info.sample_format); usize::from(info.components)]
    } else {
        image
            .component_info
            .iter()
            .map(|component| (component.width, component.height, component.sample_format))
            .collect()
    }
}

/// Caller-owned output written by `decode` into padded storage shaped as
/// `info` and, for planar output, `planes`, filled with a sentinel: the
/// samples without the padding and whether the padding was left alone, or
/// the refusal and whether every byte was left alone.
fn write_padded(
    info: &ImageInfo,
    planes: &[(u32, u32, SampleFormat)],
    decode: impl FnOnce(&mut ImageViewMut<'_>) -> Result<()>,
) -> (Result<ImageData>, bool) {
    let rows = match info.layout {
        ComponentLayout::Planar => planes
            .iter()
            .map(|(width, height, format)| (*width as usize * format.bytes_per_sample(), *height))
            .collect::<Vec<_>>(),
        ComponentLayout::Interleaved => vec![(
            info.width as usize
                * usize::from(info.components)
                * info.sample_format.bytes_per_sample(),
            info.height,
        )],
    };
    let mut buffers = rows
        .iter()
        .map(|(row, height)| vec![SENTINEL; (row + PADDING) * *height as usize])
        .collect::<Vec<_>>();
    let result = match info.layout {
        ComponentLayout::Planar => {
            let mut views = buffers
                .iter_mut()
                .zip(planes.iter().zip(&rows))
                .map(|(buffer, ((width, height, format), (row, _)))| {
                    PlaneMut::new(buffer, *width, *height, row + PADDING, *format).unwrap()
                })
                .collect::<Vec<_>>();
            decode(&mut ImageViewMut::Planar {
                info,
                planes: &mut views,
            })
        }
        ComponentLayout::Interleaved => decode(&mut ImageViewMut::Interleaved {
            info,
            samples: &mut buffers[0],
            stride_bytes: rows[0].0 + PADDING,
        }),
    };
    match result {
        Ok(()) => {
            let mut untouched = true;
            let mut data = buffers
                .iter()
                .zip(&rows)
                .map(|(buffer, (row, _))| {
                    let mut plane = Vec::new();
                    for chunk in buffer.chunks(row + PADDING) {
                        plane.extend_from_slice(&chunk[..*row]);
                        untouched &= chunk[*row..].iter().all(|byte| *byte == SENTINEL);
                    }
                    plane
                })
                .collect::<Vec<_>>();
            (
                Ok(match info.layout {
                    ComponentLayout::Planar => ImageData::Planes(data),
                    ComponentLayout::Interleaved => ImageData::Interleaved(data.remove(0)),
                }),
                untouched,
            )
        }
        Err(error) => (
            Err(error),
            buffers
                .iter()
                .all(|buffer| buffer.iter().all(|byte| *byte == SENTINEL)),
        ),
    }
}

/// The partial requests that R11's region-selected and layer-limited forms
/// served, and reduced resolutions.
fn partial_requests(
    width: u32,
    height: u32,
    components: u16,
) -> Vec<(&'static str, PartialDecodeOptions)> {
    let interior = Some(Region {
        x: width / 3,
        y: height / 4,
        width: (width / 3).max(1),
        height: (height / 3).max(1),
    });
    let edge = Some(Region {
        x: width - (width / 5).max(1),
        y: height - (height / 4).max(1),
        width: (width / 5).max(1),
        height: (height / 4).max(1),
    });
    let reduced = ResolutionLevel::Reduced { discard_levels: 1 };
    let base = PartialDecodeOptions::default();
    vec![
        ("interior", base.clone().with_region(interior)),
        ("edge", base.clone().with_region(edge)),
        (
            "component-interior",
            base.clone()
                .with_region(interior)
                .with_components(ComponentSelection::Indices(vec![components - 1])),
        ),
        (
            "layer-limited-interior",
            base.clone()
                .with_region(interior)
                .with_max_quality_layers(Some(1)),
        ),
        (
            "layer-limited",
            base.clone().with_max_quality_layers(Some(1)),
        ),
        ("reduced", base.clone().with_resolution(reduced)),
        (
            "reduced-interior",
            base.with_region(interior).with_resolution(reduced),
        ),
    ]
}

/// One fixture's recorded answers: its name, then for the full and the
/// partial requests the set of those that R11 served, as one bit per request
/// and layout in the order of [`full_requests`] and [`part_requests`], and
/// the SHA-256 digest of those answers in that order.
type Recorded = (&'static str, u32, &'static str, u32, &'static str);

#[rustfmt::skip]
const RECORDED: &[Recorded] = &[
    ("grey-u8", 0x003fff, "95c4cf70d76af4424b385229394a0239f771b3c7614a513cc0351651511cc2f7", 0x03ff, "64fc5de59219559455960f48bdbcf59e18e10b55b9cedde84932a829f62e73b6"),
    ("grey-u16", 0x003ffc, "0ad2f4201027b1e609fb0d647aa39957cb2318750bed5b8caabbeafb8136a3b7", 0x03ff, "5507dc880f1e101202375cc9680b613a5447b21228783ca70d84a3b3204f3812"),
    ("rgb-u8-mct", 0x00003f, "0f977d8153a2dc85769a135b63d4e6ac124aaea2d1ce67077477b855bc06301a", 0x003f, "56bedb1f2e6f9c8b020e1263c79e9a2b86a57e631d2367aa596fe11d96cea247"),
    ("three-u8", 0x303ffc, "91fbd28851d1e095fb908b669b989c4fb28efe66afe1082d25a8c8dc79010626", 0x03ff, "95bebb778586d3c016ff696b37120b0cafc25e5f248ce7719e46e6c1bed83838"),
    ("three-u8-rct", 0x00003f, "701f3a18d96a252895159832679eabaffce743b73f3df0aca6241285bd23fbba", 0x003f, "1a26ff227391efac05ecd6def4df0ff544401dd219b069d43856d4d056fb0b00"),
    ("grey-97", 0x003fff, "07f263b4c37b02712ff450eb175b39855aea96180f04c81320ce2cb6ac456341", 0x03ff, "0992bfcfbe57efc18a9e898bcc398214dec3e4c7065ec7c72b80325022441c94"),
    ("three-97-l3", 0x303fc0, "ddf8c12e11bef1dedd414889271a4d9522198cc7908ed864e8d07c51dbff674d", 0x03ff, "86a2b3ba61e254a88b111f498b14215f69d18147bdc84ce54d6bc4a1bc1d99ed"),
    ("p0-09-shape", 0x003fff, "be8e4dbf93ce0df8d62b94b0547a6c54c195b03248e3631198b61d56c16f8d84", 0x03ff, "ab9b113d56b59da35512cd8aa04611fbb6e00bdd3554343cbd759b9b77ff6aea"),
    ("three-tiled", 0x303ffc, "91fbd28851d1e095fb908b669b989c4fb28efe66afe1082d25a8c8dc79010626", 0x0300, "c6edacc479f218cdc0184d17ca2f3ea6eba71dcd06eabbb6b28f6f6cfe930de4"),
    ("subsampled", 0x101554, "2036ce81a606c6074c6ff0d47877e8273435fb179a8a1fcec56bbd4edfb22deb", 0x0155, "126d683ba14342598b803c02e8a7c121eae84c58865da1684d6bb6d99aebc19f"),
    ("three-layers", 0x0000ff, "bca0131284faa3a37e147e8e514a610dd5b05fb0638a46ff023d14b5c0705ff3", 0x003f, "89ec78e8203a5c55e19ac27c9c237a434ddd8d319d5210cd52aad36357fbef5b"),
    ("native-multitile-jp2", 0x003fff, "1f6d6acbda930a3bdbe40865bc45f5a6c5f3994597e5bd129a25ffd3b39853ee", 0x0300, "92c341654e24b03733997f47e8f4ac9b890530f0a6d3951a4d87d16267ceb91f"),
    ("native-multitile", 0x003fff, "1f6d6acbda930a3bdbe40865bc45f5a6c5f3994597e5bd129a25ffd3b39853ee", 0x0000, "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"),
    ("native-quality-layers", 0x0015ff, "6f954ce0f8484df6a6e7870dc96e33c0dddc4843cbd4298ca454650cd249538c", 0x013f, "b7e5a1433cb1617dee61812c78c02b6b57b914e6673309a10e649ba10b30e04d"),
    ("rct-region", 0x00003c, "08fe56c76b64d90c622ee1b611e775bacd4db92d0320daca90400150bd2f92c6", 0x003f, "00f199e21a6b8040b4039adb191adb19249f142dc20c8e66a08653618b0746a6"),
    ("grey-u8-l0", 0x003fff, "040508263ef0566696768c34d117c632f6dbedeefebce765a3c86645513445ec", 0x03ff, "aaffe1cccb33627c67e2e405397420d3c87f2310bf64b259514aef335454b046"),
    ("grey-u8-l1", 0x003fff, "040508263ef0566696768c34d117c632f6dbedeefebce765a3c86645513445ec", 0x03ff, "aaffe1cccb33627c67e2e405397420d3c87f2310bf64b259514aef335454b046"),
    ("grey-u8-l2", 0x003fff, "040508263ef0566696768c34d117c632f6dbedeefebce765a3c86645513445ec", 0x03ff, "aaffe1cccb33627c67e2e405397420d3c87f2310bf64b259514aef335454b046"),
    ("grey-u8-l2-tiles", 0x003fff, "040508263ef0566696768c34d117c632f6dbedeefebce765a3c86645513445ec", 0x0000, "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"),
    ("grey-u8-l2-tiles-origin", 0x003fff, "3930facb8a7f4406bb5a53f7f95d7b5fb60de86839a9c6c558968959ae1ad976", 0x0000, "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"),
    ("grey-u16-l0", 0x003ffc, "14be7e41ce89d87220de0be1112f2ff3c7ea422923267846d5405c2f6d7b2bf6", 0x03ff, "c1e42bb1e65053a49eb0243989cd127d113bb6b15c2c945815cf9e48e7585564"),
    ("grey-u16-l1", 0x003ffc, "14be7e41ce89d87220de0be1112f2ff3c7ea422923267846d5405c2f6d7b2bf6", 0x03ff, "c1e42bb1e65053a49eb0243989cd127d113bb6b15c2c945815cf9e48e7585564"),
    ("grey-u16-l2", 0x003ffc, "14be7e41ce89d87220de0be1112f2ff3c7ea422923267846d5405c2f6d7b2bf6", 0x03ff, "c1e42bb1e65053a49eb0243989cd127d113bb6b15c2c945815cf9e48e7585564"),
    ("grey-u16-l2-tiles", 0x003ffc, "14be7e41ce89d87220de0be1112f2ff3c7ea422923267846d5405c2f6d7b2bf6", 0x0300, "095df27a1c786afcf1e1e3a90983376ed4c3f1ea2956f29a1d38541866b0eace"),
    ("grey-u14-l1", 0x003ffc, "b35715b662282f5e839a8777d67a3bd439949d1212b67ac3debdc4f80142b685", 0x03ff, "eccc0b6f1233cbed842dc52fc789da6e73180f3cbfb3726a00286f86fef35416"),
    ("rgb-u8-l0", 0x00003f, "9d6d6a894ce4b5529720e15ceeae7590f98f6381e5b370e47715217ddb1c2722", 0x003f, "aea5732cdf825d364b6c2e5c570e9665b615ec2d950aee2a4c4b7224bdbbeea5"),
    ("rgb-u8-l1", 0x00003f, "9d6d6a894ce4b5529720e15ceeae7590f98f6381e5b370e47715217ddb1c2722", 0x003f, "aea5732cdf825d364b6c2e5c570e9665b615ec2d950aee2a4c4b7224bdbbeea5"),
    ("rgb-u8-l2", 0x00003f, "9d6d6a894ce4b5529720e15ceeae7590f98f6381e5b370e47715217ddb1c2722", 0x003f, "aea5732cdf825d364b6c2e5c570e9665b615ec2d950aee2a4c4b7224bdbbeea5"),
    ("rgb-u8-l2-tiles", 0x00003f, "9d6d6a894ce4b5529720e15ceeae7590f98f6381e5b370e47715217ddb1c2722", 0x0000, "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"),
    ("rgb-u16-l0", 0x00003c, "8846fb2abe53427ae3a62d0bd2f2ecb185afd27bf1b9aa7bd8593ee2e869152d", 0x003f, "7b69733f855cc155678e52fc84700fc52d1592a2fedb37d906f0bfff340ff945"),
    ("rgb-u16-l1", 0x00003c, "8846fb2abe53427ae3a62d0bd2f2ecb185afd27bf1b9aa7bd8593ee2e869152d", 0x003f, "7b69733f855cc155678e52fc84700fc52d1592a2fedb37d906f0bfff340ff945"),
    ("rgb-u16-l2", 0x00003c, "8846fb2abe53427ae3a62d0bd2f2ecb185afd27bf1b9aa7bd8593ee2e869152d", 0x003f, "7b69733f855cc155678e52fc84700fc52d1592a2fedb37d906f0bfff340ff945"),
    ("rgb-u16-l2-tiles", 0x00003c, "8846fb2abe53427ae3a62d0bd2f2ecb185afd27bf1b9aa7bd8593ee2e869152d", 0x0000, "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"),
    ("two-u8-l0", 0x303ffc, "f51bb06d7db7fa4e8ea641c428ef8cf93b715798700b1ccd9ea6589dc4aae0ca", 0x03ff, "19df2e6e8a348090fab152b10befdc5add8f9f8b8105a7f3b8e43c3d52d59c39"),
    ("four-u8-l0", 0x303ffc, "0e882daf01fe74ac5acd48c0ce4b89b85143cd8be64dba215f05ac68ece68524", 0x03ff, "a4540ac0eb66657954c22e5fa0c312e844cf1b186427c9a3efaf05b32b6d8f73"),
    ("sampled-l0", 0x101554, "6a02d8a50a73639bb0e1654ac2c6dfbe3adfa30a782a23228570aeb3354c245a", 0x0155, "22ead321d6bd5a51920cb51eacda243ba891f8d4e2a37e23ea90ae97a2f37c31"),
    ("sampled-l1", 0x101554, "6a02d8a50a73639bb0e1654ac2c6dfbe3adfa30a782a23228570aeb3354c245a", 0x0155, "22ead321d6bd5a51920cb51eacda243ba891f8d4e2a37e23ea90ae97a2f37c31"),
    ("sampled-l2", 0x101554, "6a02d8a50a73639bb0e1654ac2c6dfbe3adfa30a782a23228570aeb3354c245a", 0x0155, "22ead321d6bd5a51920cb51eacda243ba891f8d4e2a37e23ea90ae97a2f37c31"),
    ("cprl-precincts", 0x003fff, "21e8bdc5b777ea4f8857c21d7e5a16c85a3b7fc80087f2c8468c1ad78ad7a24b", 0x03ff, "029a61242120ba659f89fd3a9abf4069f646f7df295cfa09d872b0da36c6d2a4"),
    ("cprl-precincts-l1", 0x003fff, "0ad7cc7698f4055982b51866f19cd507823b96a3198e6b10400e7f270738102c", 0x03ff, "d7afc7a4caaff5c47c88c00f0a24cce315945fc7d3ca5a59830e076b4a0646ae"),
    ("encode-1x8-l0", 0x003fff, "040508263ef0566696768c34d117c632f6dbedeefebce765a3c86645513445ec", 0x03ff, "aaffe1cccb33627c67e2e405397420d3c87f2310bf64b259514aef335454b046"),
    ("encode-1x8-l2", 0x003fff, "040508263ef0566696768c34d117c632f6dbedeefebce765a3c86645513445ec", 0x03ff, "aaffe1cccb33627c67e2e405397420d3c87f2310bf64b259514aef335454b046"),
    ("encode-1x8-l0-jp2", 0x003fff, "040508263ef0566696768c34d117c632f6dbedeefebce765a3c86645513445ec", 0x03ff, "aaffe1cccb33627c67e2e405397420d3c87f2310bf64b259514aef335454b046"),
    ("encode-1x8-l2-jp2", 0x003fff, "040508263ef0566696768c34d117c632f6dbedeefebce765a3c86645513445ec", 0x03ff, "aaffe1cccb33627c67e2e405397420d3c87f2310bf64b259514aef335454b046"),
    ("encode-1x8-97", 0x003fff, "cc25bdf96da74a5ad0a78fb996f81a89f1097d024658c2e3563b7a02c857b984", 0x03ff, "f8b10152efd6e29f88baac0a5c2131869d8521e699d1f4f49babf7ed1b5cac66"),
    ("encode-1x16-l0", 0x003ffc, "14be7e41ce89d87220de0be1112f2ff3c7ea422923267846d5405c2f6d7b2bf6", 0x03ff, "c1e42bb1e65053a49eb0243989cd127d113bb6b15c2c945815cf9e48e7585564"),
    ("encode-1x16-l2", 0x003ffc, "14be7e41ce89d87220de0be1112f2ff3c7ea422923267846d5405c2f6d7b2bf6", 0x03ff, "c1e42bb1e65053a49eb0243989cd127d113bb6b15c2c945815cf9e48e7585564"),
    ("encode-1x16-l0-jp2", 0x003ffc, "14be7e41ce89d87220de0be1112f2ff3c7ea422923267846d5405c2f6d7b2bf6", 0x03ff, "c1e42bb1e65053a49eb0243989cd127d113bb6b15c2c945815cf9e48e7585564"),
    ("encode-1x16-l2-jp2", 0x003ffc, "14be7e41ce89d87220de0be1112f2ff3c7ea422923267846d5405c2f6d7b2bf6", 0x03ff, "c1e42bb1e65053a49eb0243989cd127d113bb6b15c2c945815cf9e48e7585564"),
    ("encode-1x16-97", 0x003ffc, "abced6f31856970ee5bac1d7716a5f0d40e3fe60e6793620b742e715c6de163b", 0x03ff, "8750db1971b588cf62ca743cb7c0448c475d88df67dac7808cdaf012b9cb3481"),
    ("encode-3x8-l0", 0x00003f, "9d6d6a894ce4b5529720e15ceeae7590f98f6381e5b370e47715217ddb1c2722", 0x003f, "aea5732cdf825d364b6c2e5c570e9665b615ec2d950aee2a4c4b7224bdbbeea5"),
    ("encode-3x8-l2", 0x00003f, "9d6d6a894ce4b5529720e15ceeae7590f98f6381e5b370e47715217ddb1c2722", 0x003f, "aea5732cdf825d364b6c2e5c570e9665b615ec2d950aee2a4c4b7224bdbbeea5"),
    ("encode-3x8-l0-jp2", 0x00003f, "9d6d6a894ce4b5529720e15ceeae7590f98f6381e5b370e47715217ddb1c2722", 0x003f, "aea5732cdf825d364b6c2e5c570e9665b615ec2d950aee2a4c4b7224bdbbeea5"),
    ("encode-3x8-l2-jp2", 0x00003f, "9d6d6a894ce4b5529720e15ceeae7590f98f6381e5b370e47715217ddb1c2722", 0x003f, "aea5732cdf825d364b6c2e5c570e9665b615ec2d950aee2a4c4b7224bdbbeea5"),
    ("encode-3x8-97", 0x00003f, "bc1a42a2927fbe6388b72d64f9ad4482235f433824e991a0574f91400e300616", 0x0000, "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"),
    ("encode-3x16-l0", 0x00003c, "8846fb2abe53427ae3a62d0bd2f2ecb185afd27bf1b9aa7bd8593ee2e869152d", 0x003f, "7b69733f855cc155678e52fc84700fc52d1592a2fedb37d906f0bfff340ff945"),
    ("encode-3x16-l2", 0x00003c, "8846fb2abe53427ae3a62d0bd2f2ecb185afd27bf1b9aa7bd8593ee2e869152d", 0x003f, "7b69733f855cc155678e52fc84700fc52d1592a2fedb37d906f0bfff340ff945"),
    ("encode-3x16-l0-jp2", 0x00003c, "8846fb2abe53427ae3a62d0bd2f2ecb185afd27bf1b9aa7bd8593ee2e869152d", 0x003f, "7b69733f855cc155678e52fc84700fc52d1592a2fedb37d906f0bfff340ff945"),
    ("encode-3x16-l2-jp2", 0x00003c, "8846fb2abe53427ae3a62d0bd2f2ecb185afd27bf1b9aa7bd8593ee2e869152d", 0x003f, "7b69733f855cc155678e52fc84700fc52d1592a2fedb37d906f0bfff340ff945"),
    ("encode-3x16-97", 0x00003c, "e4f0ab90fd39d66c4db5afa92bc5ed8b068186571421eb4168ea437ae9d1ab13", 0x0000, "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"),
];

const LAYOUTS: [ComponentLayout; 2] = [ComponentLayout::Planar, ComponentLayout::Interleaved];

/// [`requests`], each in both layouts.
fn full_requests(input: &[u8]) -> Vec<(String, DecodeOptions)> {
    requests(component_count(input))
        .into_iter()
        .flat_map(|(label, options)| {
            LAYOUTS.map(|layout| {
                (
                    format!("{label} {layout:?}"),
                    options.clone().with_target_layout(layout),
                )
            })
        })
        .collect()
}

/// [`partial_requests`], each in both layouts.
fn part_requests(input: &[u8]) -> Vec<(String, PartialDecodeOptions)> {
    let parsed = codestream::parse(codestream_of(input)).unwrap();
    partial_requests(
        parsed.image_width(),
        parsed.image_height(),
        parsed.siz.component_count(),
    )
    .into_iter()
    .flat_map(|(label, options)| {
        LAYOUTS.map(|layout| {
            (
                format!("{label} {layout:?}"),
                options.clone().with_target_layout(layout),
            )
        })
    })
    .collect()
}

/// The digest of the answers to the requests that `recorded` names, each of
/// which the general path serves.
fn digest_of<T>(
    name: &str,
    recorded: u32,
    requests: &[(String, T)],
    decode: impl Fn(&T) -> Result<(Image, DecodeRoute)>,
) -> String {
    assert_eq!(recorded >> requests.len(), 0, "{name}: a recorded request");
    let mut answers = Vec::new();
    for (bit, (label, options)) in requests.iter().enumerate() {
        if recorded & (1 << bit) == 0 {
            continue;
        }
        let (image, route) =
            decode(options).unwrap_or_else(|error| panic!("{name} {label}: {error:?}"));
        assert_eq!(route, DecodeRoute::GeneralPart1, "{name} {label}");
        answers.extend_from_slice(format!("{:?}{:?}", image.info, image.component_info).as_bytes());
        match &image.data {
            ImageData::Planes(planes) => {
                planes
                    .iter()
                    .for_each(|plane| answers.extend_from_slice(plane));
            }
            ImageData::Interleaved(samples) => answers.extend_from_slice(samples),
        }
    }
    sha256_hex(&answers)
}

/// The general path gives every answer that R11 gave: samples, `ImageInfo`
/// and component descriptors, for full and partial requests.
#[test]
fn general_path_reproduces_the_retired_owned_baseline_answers() {
    let fixtures = fixtures();
    let (mut full_served, mut partial_served) = (0, 0);
    for (name, full, full_digest, partial, partial_digest) in RECORDED {
        let (_, input) = fixtures
            .iter()
            .find(|(fixture, _)| fixture == name)
            .unwrap_or_else(|| panic!("{name}: a recorded fixture"));
        assert_eq!(
            digest_of(name, *full, &full_requests(input), |options| {
                decode_with_route(input, options)
            }),
            *full_digest,
            "{name}: full decodes"
        );
        assert_eq!(
            digest_of(name, *partial, &part_requests(input), |options| {
                decode_partial_with_route(input, options)
            }),
            *partial_digest,
            "{name}: partial decodes"
        );
        full_served |= full;
        partial_served |= partial;
    }
    // Between them the records hold every form that R11 served, in both
    // layouts: the full forms below and the partial forms at full
    // resolution.
    assert_eq!(
        (full_served.count_ones(), partial_served),
        (FULL_FORMS_SERVED * 2, 0x03ff)
    );
}

/// The full request forms that R11 served on some fixture: rendered, whole,
/// identity, one component, reordered components and the three layer limits.
const FULL_FORMS_SERVED: u32 = 8;

/// Whether `decode_shape`'s description is that of the decoded image.
fn shape_matches(shape: &DecodeShape, info: &ImageInfo) -> bool {
    (
        shape.width,
        shape.height,
        shape.output_components,
        shape.sample_format,
        shape.layout,
        shape.color_model,
    ) == (
        info.width,
        info.height,
        info.components,
        info.sample_format,
        info.layout,
        info.color_model,
    )
}

/// Every endpoint agrees with `decode` on every fixture and request:
/// `decode_shape` and `decode_component_info` describe what it returns, and
/// `decode_into`, also with the one workspace that every request shares,
/// writes its samples and nothing else, or refuses without a write. R11's admission had made the endpoints disagree: `decode_into`
/// refused rendered three-component codestreams without a component
/// transformation, and `decode_component_info` refused planar component
/// requests on equal component grids.
#[test]
fn full_decode_endpoints_agree_on_owned_baseline_inputs() {
    let mut served = 0;
    let mut workspace = Part1DecodeWorkspace::new();
    for (name, input) in fixtures() {
        for (label, options) in full_requests(&input) {
            let place = format!("{name} {label}");
            let Ok(image) = decode(&input, &options) else {
                let info = ImageInfo {
                    width: 1,
                    height: 1,
                    components: 1,
                    sample_format: SampleFormat::U8,
                    color_model: ColorModel::Unknown,
                    layout: options.target_layout,
                };
                let (written, untouched) =
                    write_padded(&info, &[(1, 1, SampleFormat::U8)], |target| {
                        decode_into(&input, target, &options)
                    });
                assert!(written.is_err() && untouched, "{place}: refused write");
                continue;
            };
            served += 1;
            let shape =
                decode_shape(&input, &options).unwrap_or_else(|error| panic!("{place}: {error:?}"));
            assert!(shape_matches(&shape, &image.info), "{place}: {shape:?}");
            if options.mode == DecodeMode::Rendered {
                let output = decode_rendered_description(&input, &options).unwrap();
                assert_eq!(output.image, image.info, "{place}");
                assert_eq!(output.channels, image.component_info, "{place}");
            }
            if options.mode == DecodeMode::Components
                && options.target_layout == ComponentLayout::Planar
            {
                assert_eq!(
                    decode_component_info(&input, &options).as_ref(),
                    Ok(&image.component_info),
                    "{place}: descriptors"
                );
            }
            let (written, untouched) = write_padded(&image.info, &planes_of(&image), |target| {
                decode_into(&input, target, &options)
            });
            assert!(untouched, "{place}: bytes outside the written samples");
            let (reused, untouched) = write_padded(&image.info, &planes_of(&image), |target| {
                decode_into_with_workspace(&input, target, &options, &mut workspace)
            });
            assert!(untouched, "{place}: bytes outside the workspace's samples");
            assert_eq!(reused, written, "{place}: samples with a workspace");
            assert_eq!(written, Ok(image.data), "{place}: written samples");
        }
    }
    assert!(served > 600, "{served}");
    // The workspace keeps the general path's storage between requests.
    assert!(workspace.retained_heap_bytes() > 0);
    assert!(workspace.transform_capacity() > 0);
}

/// Every partial endpoint agrees with `decode_partial` on every fixture and
/// request.
#[test]
fn partial_decode_endpoints_agree_on_owned_baseline_inputs() {
    let mut served = 0;
    for (name, input) in fixtures() {
        for (label, request) in part_requests(&input) {
            let place = format!("{name} {label}");
            let Ok(image) = decode_partial(&input, &request) else {
                continue;
            };
            served += 1;
            assert_eq!(
                decode_partial_info(&input, &request).as_ref(),
                Ok(&image.info),
                "{place}"
            );
            if request.target_layout == ComponentLayout::Planar {
                assert_eq!(
                    decode_partial_component_info(&input, &request).as_ref(),
                    Ok(&image.component_info),
                    "{place}: descriptors"
                );
            }
            let (written, untouched) = write_padded(&image.info, &planes_of(&image), |target| {
                decode_partial_into(&input, target, &request)
            });
            assert!(untouched, "{place}: bytes outside the written samples");
            assert_eq!(written, Ok(image.data), "{place}: written samples");
        }
    }
    assert!(served > 500, "{served}");
}

/// R11 refused an odd image origin at a decomposed resolution. The general
/// path decodes it, on the full and the partial endpoints alike.
#[test]
fn odd_image_origins_decode_on_every_full_request_form() {
    let (_, input) = fixtures()
        .into_iter()
        .find(|(name, _)| name == "origin")
        .unwrap();
    let decoder = source_decoder(&input);
    for layout in LAYOUTS {
        let options = DecodeOptions::default()
            .with_mode(DecodeMode::Components)
            .with_target_layout(layout);
        let (image, route) = decode_with_route(&input, &options).unwrap();
        assert_eq!(route, DecodeRoute::GeneralPart1);
        let request = PartialDecodeOptions::default().with_target_layout(layout);
        assert_eq!(image.data, decoder.decode(&request).unwrap().data);
        assert!(decode(&input, &options.with_mode(DecodeMode::Rendered)).is_ok());
    }
}

/// The fixture named `name`, whose raw codestream starts with SIZ.
fn fixture(name: &str) -> Vec<u8> {
    let (_, input) = fixtures()
        .into_iter()
        .find(|(fixture, _)| fixture == name)
        .unwrap();
    assert_eq!(input[..4], [0xff, 0x4f, 0xff, 0x51]);
    input
}

/// R11 decoded codestreams whose headers contradict Part 1 in ways that do
/// not change the decode, which the general path then refused. It now admits
/// them: Part 2 capabilities flagged in SIZ over Part 1 coding, a component
/// transform flagged in COD for one component, and the reversible component
/// transform over components of unequal precision.
#[test]
fn harmless_header_contradictions_still_decode() {
    let whole = DecodeOptions::default()
        .with_mode(DecodeMode::Components)
        .with_target_layout(ComponentLayout::Planar);
    let window = PartialDecodeOptions::default()
        .with_region(Some(Region {
            x: 9,
            y: 7,
            width: 11,
            height: 6,
        }))
        .with_target_layout(ComponentLayout::Planar);
    let edited = |input: &[u8], at: usize, value: u8| {
        let mut edited = input.to_vec();
        assert_ne!(edited[at], value);
        edited[at] = value;
        edited
    };
    // The high byte of Rsiz.
    for name in ["grey-u8-l2", "grey-97", "rgb-u16-l2-tiles", "sampled-l1"] {
        let input = fixture(name);
        let flagged = edited(&input, 6, 0x80);
        let expected = decode(&input, &whole);
        assert!(expected.is_ok(), "{name}");
        assert_eq!(decode(&flagged, &whole), expected, "{name}");
        let expected = decode_partial(&input, &window);
        assert_eq!(decode_partial(&flagged, &window), expected, "{name}");
        // Every item that serves a window admits it, from a positioned source
        // and through a source index too.
        let expected = super::large_image_tests::answers(&input, &window, true);
        assert!(expected.iter().all(Result::is_ok), "{name}");
        let flagged = super::large_image_tests::answers(&flagged, &window, true);
        assert_eq!(flagged, expected, "{name}");
    }
    // The component transform byte of COD.
    for name in ["grey-u8-l0", "grey-u8-l2", "three-layers"] {
        let input = fixture(name);
        let cod = input
            .windows(2)
            .position(|pair| pair == [0xff, 0x52])
            .unwrap();
        let flagged = edited(&input, cod + 8, 1);
        let expected = decode(&input, &whole);
        assert!(expected.is_ok(), "{name}");
        assert_eq!(decode(&flagged, &whole), expected, "{name}");
    }
    // Ssiz of one component declares 6 bits instead of 8: the others keep
    // their samples, and its own are shifted and clamped to 6 bits.
    let input = fixture("rgb-u8-l1");
    let ImageData::Planes(planes) = decode(&input, &whole).unwrap().data else {
        panic!("a planar request returned interleaved samples");
    };
    for narrow in 0..3 {
        let image = decode(&edited(&input, 42 + 3 * narrow, 5), &whole).unwrap();
        let mut expected = planes.clone();
        for sample in &mut expected[narrow] {
            *sample = (i16::from(*sample) - 128 + 32).clamp(0, 63) as u8;
        }
        assert_eq!(image.data, ImageData::Planes(expected), "{narrow}");
        assert_eq!(
            image.component_info[narrow].sample_format.bits_per_sample,
            6
        );
    }
}

/// A PLM marker segment belongs in the main header alone. The header scan of
/// the retired strict source index passed over one in a tile-part header,
/// which every in-memory decode refused; the index now refuses it as well.
#[test]
fn a_packet_length_marker_of_the_wrong_header_is_refused() {
    let mut input = fixture("rct-region");
    assert!(Part1SourceIndex::new(SliceSource::new(&input)).is_ok());
    let plt = input
        .windows(2)
        .position(|pair| pair == [0xff, 0x58])
        .unwrap();
    input[plt + 1] = 0x57;
    let whole = DecodeOptions::default().with_mode(DecodeMode::Components);
    let refused = |error: Option<J2kError>| matches!(error, Some(J2kError::InvalidInput { .. }));
    assert!(refused(decode(&input, &whole).err()));
    assert!(refused(
        Part1SourceIndex::new(SliceSource::new(&input)).err()
    ));
}

/// Every plane of a whole 9-7 decode with sampled components holds the
/// samples that its descriptor declares, as the whole-image partial request
/// returns them. R11 returned planes of the image's size there, which its own
/// descriptors contradicted.
#[test]
fn sampled_irreversible_planes_follow_their_descriptors() {
    use codestream::general_part1_fixture::{SyntheticSpec, encode, synthetic_component};
    for (sampling, levels) in [
        (vec![(2, 1)], 1),
        (vec![(1, 2)], 2),
        (vec![(1, 1), (2, 2)], 0),
        (vec![(1, 1), (2, 2), (2, 2)], 3),
    ] {
        let mut spec = SyntheticSpec::new(61, 47);
        spec.decomposition_levels = levels;
        spec.irreversible = true;
        spec.sampling.clone_from(&sampling);
        let components = (0..sampling.len())
            .map(|index| {
                let (width, height) = spec.component_dimensions(index);
                synthetic_component(8, false, width, height, index as u32)
            })
            .collect::<Vec<_>>();
        let input = encode(&spec, &components);
        let image = decode(
            &input,
            &DecodeOptions::default()
                .with_mode(DecodeMode::Components)
                .with_target_layout(ComponentLayout::Planar),
        )
        .unwrap();
        let ImageData::Planes(planes) = &image.data else {
            panic!("a planar request returned interleaved samples");
        };
        for ((plane, info), coded) in planes.iter().zip(&image.component_info).zip(&components) {
            assert_eq!(plane.len(), (info.width * info.height) as usize);
            assert_eq!(plane.len(), coded.samples.len());
            let largest = plane
                .iter()
                .zip(&coded.samples)
                .map(|(decoded, coded)| (i64::from(*decoded) - coded).abs())
                .max();
            assert!(largest <= Some(2), "{sampling:?}: {largest:?}");
        }
        let partial = PartialDecodeOptions::default().with_target_layout(ComponentLayout::Planar);
        assert_eq!(decode_partial(&input, &partial).unwrap().data, image.data);
    }
}

/// The general path counts the work that the owned engine counted for a
/// component selection, on each fixture where R11 served it.
#[test]
fn general_path_counts_the_retired_owned_baseline_work() {
    // Bits of the planar `component` request in the recorded sets.
    let component = 1 << 6;
    let fixtures = fixtures();
    let mut counted = 0;
    let mut text = String::new();
    for (name, input) in &fixtures {
        if !RECORDED
            .iter()
            .any(|(recorded, full, ..)| recorded == name && full & component != 0)
        {
            continue;
        }
        let request =
            PartialDecodeOptions::default().with_components(ComponentSelection::Indices(vec![
                component_count(input) - 1,
            ]));
        let (_, work) = source_decoder(input)
            .decode_with_work(&request, None)
            .unwrap();
        counted += 1;
        text.push_str(&format!("{name} {work:?}\n"));
    }
    assert_eq!(
        (counted, sha256_hex(text.as_bytes()).as_str()),
        (
            39,
            "62807d434bbcb1fce4690d60afe52aa0af662ccc94c5774fc95a2f2636ddd032"
        )
    );
}
