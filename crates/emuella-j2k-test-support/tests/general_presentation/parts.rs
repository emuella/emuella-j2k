//! Rendered partial requests, against the whole render.
//!
//! At full resolution a part is the same part of the whole image. At a
//! reduced one the expected image is a whole render too: that of a file with
//! the same header whose codestream codes the reduced components on the
//! reduced reference grid. The components come from the component decode, and
//! the general presentation of whole images is checked against the authored
//! samples beside this module.

use super::*;
use emuella_j2k_codestream as codestream;

fn region(x: u32, y: u32, width: u32, height: u32) -> Region {
    Region {
        x,
        y,
        width,
        height,
    }
}

fn reduced(discard_levels: u8) -> ResolutionLevel {
    ResolutionLevel::Reduced { discard_levels }
}

/// The partial request that renders with `base`'s options.
fn request(base: &DecodeOptions) -> PartialDecodeOptions {
    PartialDecodeOptions::default()
        .with_target_layout(base.target_layout)
        .with_limits(base.limits)
        .with_any_icc_profile(base.any_icc_profile)
        .with_icc_black_point_compensation(base.icc_black_point_compensation)
}

/// `region` of a rendered image, with its place in it.
fn cut(whole: &Image, region: Region) -> Image {
    let cut = |samples: &[u8]| -> Vec<u8> {
        let row = samples.len() / whole.info.height as usize;
        let pixel = row / whole.info.width as usize;
        let columns = region.x as usize * pixel..(region.x + region.width) as usize * pixel;
        samples
            .chunks(row)
            .skip(region.y as usize)
            .take(region.height as usize)
            .flat_map(|line| &line[columns.clone()])
            .copied()
            .collect()
    };
    let mut part = whole.clone();
    part.data = match &whole.data {
        ImageData::Planes(planes) => {
            ImageData::Planes(planes.iter().map(|plane| cut(plane)).collect())
        }
        ImageData::Interleaved(samples) => ImageData::Interleaved(cut(samples)),
    };
    (part.info.width, part.info.height) = (region.width, region.height);
    for channel in &mut part.component_info {
        (channel.width, channel.height) = (region.width, region.height);
        (channel.x_origin, channel.y_origin) = (region.x, region.y);
    }
    part
}

/// Where the codestream of a file starts, or of a raw codestream.
fn codestream_start(input: &[u8]) -> usize {
    if input.starts_with(&[0xff, 0x4f]) {
        return 0;
    }
    input.windows(4).position(|name| name == b"jp2c").unwrap() + 4
}

fn siz(input: &[u8]) -> codestream::SizMarker {
    codestream::parse(&input[codestream_start(input)..])
        .unwrap()
        .siz
}

/// The samples of little-endian `bytes`.
fn values(format: SampleFormat, bytes: &[u8]) -> Vec<i64> {
    let width = format.bytes_per_sample();
    let unused = 64 - 8 * width as u32;
    bytes
        .chunks(width)
        .map(|bytes| {
            let mut value = [0; 8];
            value[..width].copy_from_slice(bytes);
            let value = u64::from_le_bytes(value) << unused;
            if format.signed {
                (value as i64) >> unused
            } else {
                (value >> unused) as i64
            }
        })
        .collect()
}

/// The file of `input` with its image at a lower resolution, from `layers`
/// quality layers: the same boxes, and the components of the component decode
/// coded without loss on the reduced reference grid. `None` when a component
/// has no sample there.
fn at_lower_quality(input: &[u8], discard_levels: u8, layers: Option<u16>) -> Option<Vec<u8>> {
    let siz = siz(input);
    let reduce = |coordinate: u32| coordinate.div_ceil(1 << discard_levels);
    let origin = (reduce(siz.image_origin_x), reduce(siz.image_origin_y));
    let end = (
        reduce(siz.reference_grid_width),
        reduce(siz.reference_grid_height),
    );
    if siz.components.iter().any(|component| {
        let empty = |origin: u32, end: u32, separation: u8| {
            origin.div_ceil(u32::from(separation)) == end.div_ceil(u32::from(separation))
        };
        empty(origin.0, end.0, component.horizontal_separation)
            || empty(origin.1, end.1, component.vertical_separation)
    }) {
        return None;
    }
    let image = decode_partial(
        input,
        &PartialDecodeOptions::default()
            .with_resolution(reduced(discard_levels))
            .with_max_quality_layers(layers),
    )
    .unwrap();
    let ImageData::Planes(planes) = image.data else {
        panic!("planar output expected")
    };
    let components = image
        .component_info
        .iter()
        .zip(planes)
        .map(|(info, bytes)| SyntheticComponent {
            bits_per_sample: info.sample_format.bits_per_sample,
            signed: info.sample_format.signed,
            samples: values(info.sample_format, &bytes),
        })
        .collect::<Vec<_>>();
    let mut spec = SyntheticSpec::new(end.0 - origin.0, end.1 - origin.1);
    spec.image_origin = origin;
    spec.sampling = siz
        .components
        .iter()
        .map(|component| {
            (
                component.horizontal_separation,
                component.vertical_separation,
            )
        })
        .collect();
    let start = codestream_start(input);
    if start == 0 {
        return Some(encode(&spec, &components));
    }
    let mut file = input[..start - 8].to_vec();
    if inspect_color_code_points(input).unwrap().is_some() {
        // Only a JPH file has them.
        spec.code_block_style = 0x40;
    } else {
        // The coding of the samples says nothing of how they are rendered.
        for brand in [20, 28] {
            file[brand..brand + 4].copy_from_slice(b"jp2 ");
        }
    }
    let codestream = encode(&spec, &components);
    let ihdr = file.windows(4).position(|name| name == b"ihdr").unwrap() + 4;
    file[ihdr..ihdr + 4].copy_from_slice(&spec.height.to_be_bytes());
    file[ihdr + 4..ihdr + 8].copy_from_slice(&spec.width.to_be_bytes());
    file.extend(jp2_box(*b"jp2c", &codestream));
    Some(file)
}

/// What the image of `request` is with a stop signal that stays unset, and,
/// for a file, through a source that is read as the request needs it.
fn other_readings(input: &[u8], request: &PartialDecodeOptions) -> Vec<Result<Image>> {
    let unset = std::sync::atomic::AtomicBool::new(false);
    let mut readings = vec![decode_rendered_partial_with_stop(input, request, &unset)];
    if codestream_start(input) != 0 {
        let source = SourceFileDecoder::open(SliceSource::new(input));
        readings.push(source.and_then(|source| {
            let image = source.decode_rendered_partial(request)?;
            assert_eq!(source.rendered_partial_info(request)?, image.info);
            let output = source.rendered_partial_description(request)?;
            assert_eq!(output.image, image.info);
            assert_eq!(output.channels, image.component_info);
            Ok(image)
        }));
    }
    readings
}

/// `request` gives `expected`, its description, and its samples in
/// caller-owned storage, or fails as `expected` does before it writes there.
/// Each other reading of the input gives the same.
#[track_caller]
fn gives(input: &[u8], request: &PartialDecodeOptions, expected: &Result<Image>) {
    let part = decode_rendered_partial(input, request);
    for other in other_readings(input, request) {
        match (&other, &part) {
            (Err(other), Err(error)) => assert_eq!(
                std::mem::discriminant(other),
                std::mem::discriminant(error),
                "{request:?}: {other:?}, {error:?}"
            ),
            _ => assert_eq!(other, part, "{request:?}"),
        }
    }
    let expected = match (&part, expected) {
        (Ok(part), Ok(expected)) => {
            assert_eq!(part, expected, "{request:?}");
            expected
        }
        (Err(error), Err(expected)) => {
            assert_eq!(
                std::mem::discriminant(error),
                std::mem::discriminant(expected),
                "{request:?}: {error:?}, {expected:?}"
            );
            return;
        }
        _ => panic!("{request:?}: {part:?}, {expected:?}"),
    };
    assert_eq!(
        decode_rendered_partial_info(input, request).unwrap(),
        expected.info
    );
    let description = decode_rendered_partial_description(input, request).unwrap();
    assert_eq!(description.image, expected.info);
    assert_eq!(description.channels, expected.component_info);
    let ImageData::Planes(planes) = &expected.data else {
        return;
    };
    let mut buffers = planes
        .iter()
        .map(|plane| vec![0x6d; plane.len()])
        .collect::<Vec<_>>();
    let mut views = buffers
        .iter_mut()
        .zip(&expected.component_info)
        .map(|(buffer, channel)| {
            let stride = channel.width as usize * channel.sample_format.bytes_per_sample();
            PlaneMut::new(
                buffer,
                channel.width,
                channel.height,
                stride,
                channel.sample_format,
            )
            .unwrap()
        })
        .collect::<Vec<_>>();
    let written = decode_rendered_partial_into(
        input,
        &mut ImageViewMut::Planar {
            info: &expected.info,
            planes: &mut views,
        },
        request,
    );
    let first = expected.component_info[0].sample_format;
    if expected
        .component_info
        .iter()
        .all(|channel| channel.sample_format == first)
    {
        written.unwrap();
        assert_eq!(&buffers, planes);
    } else {
        assert!(matches!(
            written,
            Err(J2kError::Unsupported {
                feature: UnsupportedFeature::ComponentLayout,
                ..
            })
        ));
        assert!(buffers.iter().flatten().all(|byte| *byte == 0x6d));
    }
}

/// The part of the image at `discard_levels` that `region` of the whole one
/// is, or `None` when it has no sample.
fn project(siz: &codestream::SizMarker, region: Region, discard_levels: u8) -> Option<Region> {
    let axis = |origin: u32, start: u32, length: u32| {
        let reduce = |coordinate: u32| coordinate.div_ceil(1 << discard_levels);
        let first = reduce(origin + start);
        let end = reduce(origin + start + length);
        (end > first).then(|| (first - reduce(origin), end - first))
    };
    let (x, width) = axis(siz.image_origin_x, region.x, region.width)?;
    let (y, height) = axis(siz.image_origin_y, region.y, region.height)?;
    Some(Region {
        x,
        y,
        width,
        height,
    })
}

/// Each window of the image at each resolution that `input` has, from every
/// layer and from the first, is that part of the image there.
#[track_caller]
fn windows(input: &[u8], base: &DecodeOptions, regions: &[Region]) {
    let grid = siz(input);
    let parsed = codestream::parse(&input[codestream_start(input)..]).unwrap();
    let levels = parsed.coding_style.unwrap().decomposition_levels;
    for discard_levels in 0..=levels {
        for layers in [None, Some(1)] {
            let request = request(base).with_max_quality_layers(layers);
            let (request, whole) = if discard_levels == 0 && layers.is_none() {
                (request, Ok(decode(input, base).unwrap()))
            } else {
                let request = request.with_resolution(reduced(discard_levels));
                let Some(file) = at_lower_quality(input, discard_levels, layers) else {
                    assert!(matches!(
                        decode_rendered_partial(input, &request),
                        Err(J2kError::Unsupported {
                            feature: UnsupportedFeature::ComponentLayout,
                            ..
                        })
                    ));
                    continue;
                };
                (request, decode(&file, base))
            };
            gives(input, &request, &whole);
            let Ok(whole) = whole else {
                continue;
            };
            for region in regions {
                let request = request.clone().with_region(Some(*region));
                match project(&grid, *region, discard_levels) {
                    Some(part) => gives(input, &request, &Ok(cut(&whole, part))),
                    None => assert!(
                        matches!(
                            decode_rendered_partial(input, &request),
                            Err(J2kError::InvalidParameter { .. })
                        ),
                        "{request:?}"
                    ),
                }
            }
        }
    }
}

/// Parts of the rendered `input`, whose whole render the caller has checked,
/// are those parts of it, with the options of `base`.
#[track_caller]
pub(super) fn agree(input: &[u8], base: &DecodeOptions) {
    let regions = [
        region(0, 0, W, H),
        region(0, 0, 1, 1),
        region(W - 1, H - 1, 1, 1),
        region(3, 1, 7, 4),
        region(2, 2, 11, 5),
    ];
    windows(input, base, &regions);
}

/// Every run of columns and every run of rows, each across the other axis.
fn runs(width: u32, height: u32) -> Vec<Region> {
    let runs = |length: u32| {
        (0..length).flat_map(move |start| (1..=length - start).map(move |run| (start, run)))
    };
    runs(width)
        .map(|(x, columns)| region(x, 1, columns, height - 2))
        .chain(runs(height).map(|(y, rows)| region(2, y, width - 3, rows)))
        .collect()
}

/// A picture of `count` channels in the colour specification `colour`.
fn picture(coding: &SyntheticSpec, count: usize, colour: u32) -> Vec<u8> {
    let components = (0..count)
        .map(|index| {
            let (width, height) = coding.component_dimensions(index);
            synthetic_component(8, false, width, height, 210 + index as u32)
        })
        .collect::<Vec<_>>();
    let refs = components.iter().collect::<Vec<_>>();
    let codestream = encode(coding, &components);
    if coding.code_block_style == 0x40 {
        jph(&codestream, &refs, Some(colour), &[])
    } else {
        jp2(&codestream, &refs, colour, &[])
    }
}

/// An sYCC picture whose components have `sampling`, off the grid's origin and
/// in tiles that agree with no separation.
fn off_origin(sampling: &[(u8, u8)]) -> SyntheticSpec {
    let mut coding = spec();
    coding.image_origin = (5, 3);
    coding.tile_origin = (3, 2);
    coding.tile_size = Some((7, 5));
    coding.sampling = sampling.to_vec();
    coding
}

#[test]
fn windows_hold_subsampled_components_as_the_whole_image_does() {
    let base = DecodeOptions::default();
    let regions = runs(W, H);
    for (sampling, ht, irreversible) in [
        ([(1, 1), (2, 2), (2, 2)], false, false),
        ([(1, 1), (2, 1), (2, 1)], true, false),
        ([(1, 1), (1, 1), (1, 1)], false, true),
        ([(1, 1), (4, 1), (2, 2)], false, true),
        // No component has a sample at every position.
        ([(2, 2), (2, 2), (2, 1)], true, true),
    ] {
        let mut coding = off_origin(&sampling);
        coding.irreversible = irreversible;
        coding.component_transform = sampling[1] == (1, 1);
        if ht {
            coding.code_block_style = 0x40;
        }
        windows(&picture(&coding, 3, 18), &base, &regions);
    }
}

#[test]
fn a_tile_is_its_part_of_the_rendered_image() {
    let input = picture(&off_origin(&[(1, 1), (2, 2), (2, 2)]), 3, 18);
    let grid = siz(&input);
    let base = DecodeOptions::default();
    let (mut tiles, mut empty) = (0, 0);
    for discard_levels in 0..=1 {
        let request = request(&base).with_resolution(reduced(discard_levels));
        let whole = decode_rendered_partial(&input, &request).unwrap();
        for tile_y in 0..2 {
            for tile_x in 0..3 {
                let axis = |tile: u32, tile_origin: u32, size: u32, origin: u32, length: u32| {
                    let start = (tile_origin + tile * size).max(origin);
                    let end = (tile_origin + (tile + 1) * size).min(origin + length);
                    (start - origin, end - start)
                };
                let (x, width) = axis(tile_x, 3, 7, 5, W);
                let (y, height) = axis(tile_y, 2, 5, 3, H);
                let request = request
                    .clone()
                    .with_tile(Some(TileSelection { tile_x, tile_y }));
                match project(&grid, region(x, y, width, height), discard_levels) {
                    Some(part) => gives(&input, &request, &Ok(cut(&whole, part))),
                    None => {
                        assert!(matches!(
                            decode_rendered_partial(&input, &request),
                            Err(J2kError::InvalidParameter { .. })
                        ));
                        empty += 1;
                    }
                }
                tiles += 1;
            }
        }
    }
    // The last column of tiles is one column wide, which half the image has
    // no sample of.
    assert_eq!((tiles, empty), (12, 2));
}

/// The request is refused with `error` by each entry point, and leaves the
/// caller's storage alone.
#[track_caller]
fn refuses(input: &[u8], request: &PartialDecodeOptions, error: fn(&J2kError) -> bool) {
    let owned = decode_rendered_partial(input, request).unwrap_err();
    assert!(error(&owned), "{request:?}: {owned:?}");
    assert_eq!(
        decode_rendered_partial_description(input, request).unwrap_err(),
        owned
    );
    if codestream_start(input) != 0 {
        let source = SourceFileDecoder::open(SliceSource::new(input)).unwrap();
        assert_eq!(
            source.rendered_partial_description(request).unwrap_err(),
            source.decode_rendered_partial(request).unwrap_err()
        );
    }
    for other in other_readings(input, request) {
        let other = other.unwrap_err();
        assert!(error(&other), "{request:?}: {other:?}");
    }
    let info = ImageInfo::new(
        W,
        H,
        3,
        SampleFormat::U8,
        ColorModel::Rgb,
        ComponentLayout::Interleaved,
    )
    .unwrap();
    let mut samples = vec![0x6d; (W * H * 3) as usize];
    let mut target = ImageViewMut::Interleaved {
        info: &info,
        samples: &mut samples,
        stride_bytes: (W * 3) as usize,
    };
    let written = decode_rendered_partial_into(input, &mut target, request).unwrap_err();
    assert_eq!(written, owned);
    assert!(samples.iter().all(|byte| *byte == 0x6d));
}

#[test]
fn version_2_non_rgb_display_matrices_are_refused_whole_and_in_parts() {
    let channels = [97, 98, 99].map(|seed| component(8, false, seed));
    let refs = channels.each_ref();
    let tags = matrix_tags([(); 3].map(|()| curv(&[])));
    let profile = version_2(icc_profile(b"mntr", b"YCbr", &tags));
    let colr = restricted_icc(&profile);
    for (brand, coding) in [(*b"jp2 ", spec()), (*b"jph ", ht_spec())] {
        let stream = encode(&coding, &channels);
        let input = file(brand, &stream, &refs, Some(&colr), &[]);
        let source = SourceFileDecoder::open(SliceSource::new(&input)).unwrap();
        assert!(matches!(
            source.metadata().support,
            SupportStatus::Unsupported { .. }
        ));
        for options in [DecodeOptions::default(), with_intent(RELATIVE)] {
            refused_with(&input, &options, UnsupportedFeature::ColorModel);
            assert!(matches!(
                source.decode_rendered(&options),
                Err(J2kError::Unsupported { .. })
            ));
            let part = request(&options).with_region(Some(region(2, 1, 5, 4)));
            refuses(&input, &part, |error| {
                matches!(error, J2kError::Unsupported { .. })
            });
        }
        decodes_components(&input, &refs);
    }
}

#[test]
fn requests_that_name_no_part_are_refused() {
    let input = picture(&off_origin(&[(1, 1), (2, 2), (2, 2)]), 3, 18);
    let all = PartialDecodeOptions::default();
    let tile = |tile_x| Some(TileSelection { tile_x, tile_y: 0 });
    let invalid = |error: &J2kError| matches!(error, J2kError::InvalidParameter { .. });
    let unsupported = |error: &J2kError| matches!(error, J2kError::Unsupported { .. });
    let huge = u32::MAX;
    for request in [
        all.clone().with_region(Some(region(0, 0, 0, 1))),
        all.clone().with_region(Some(region(0, 0, 1, 0))),
        all.clone().with_region(Some(region(W, 0, 1, 1))),
        all.clone().with_region(Some(region(1, 0, W, 1))),
        all.clone().with_region(Some(region(0, huge, 1, huge))),
        all.clone().with_region(Some(region(huge, 0, 1, 1))),
        all.clone().with_tile(tile(3)),
        all.clone().with_tile(tile(huge)),
        all.clone()
            .with_tile(tile(0))
            .with_region(Some(region(0, 0, 1, 1))),
        all.clone().with_max_quality_layers(Some(0)),
        // Column 5 of the grid has no sample of the half-size image.
        all.clone()
            .with_resolution(reduced(1))
            .with_region(Some(region(0, 0, 1, H))),
    ] {
        refuses(&input, &request, invalid);
        decode_rendered_partial_info(&input, &request).unwrap_err();
    }
    for request in [
        all.clone().with_resolution(reduced(9)),
        all.clone().with_resolution(reduced(u8::MAX)),
        all.clone()
            .with_components(ComponentSelection::Indices(vec![0, 1, 2])),
        all.clone()
            .with_component_domain(ComponentDomain::Codestream),
    ] {
        refuses(&input, &request, unsupported);
        decode_rendered_partial_info(&input, &request).unwrap_err();
    }
}

/// A component can have samples at full resolution and none at a lower one,
/// where there is nothing to hold.
#[test]
fn a_component_without_a_sample_at_the_resolution_is_refused() {
    let mut coding = spec();
    (coding.width, coding.height) = (8, 8);
    coding.image_origin = (5, 5);
    coding.sampling = vec![(1, 1), (4, 4), (4, 4)];
    coding.decomposition_levels = 2;
    let mut input = picture(&coding, 3, 18);
    let ihdr = input.windows(4).position(|name| name == b"ihdr").unwrap() + 4;
    input[ihdr + 3] = 8;
    input[ihdr + 7] = 8;
    let whole = PartialDecodeOptions::default();
    assert_eq!(
        decode_rendered_partial(&input, &whole),
        decode(&input, &DecodeOptions::default())
    );
    decode_rendered_partial(&input, &whole.clone().with_resolution(reduced(1))).unwrap();
    refuses(&input, &whole.with_resolution(reduced(2)), |error| {
        matches!(
            error,
            J2kError::Unsupported {
                feature: UnsupportedFeature::ComponentLayout,
                ..
            }
        )
    });
}

#[test]
fn only_the_part_counts_towards_the_limits_and_must_be_sound() {
    let mut coding = spec();
    coding.tile_size = Some((5, H));
    let mut input = picture(&coding, 3, 16);
    let whole = decode(&input, &DecodeOptions::default()).unwrap();
    let part = region(0, 1, 4, 5);
    let budget = |samples| {
        PartialDecodeOptions::default()
            .with_limits(DecodeLimits::default().with_max_output_samples(samples))
    };
    let window = budget(4 * 5 * 3).with_region(Some(part));
    gives(&input, &window, &Ok(cut(&whole, part)));
    for request in [
        budget(4 * 5 * 3 - 1).with_region(Some(part)),
        budget(u64::from(W * H * 3) - 1),
    ] {
        refuses(&input, &request, |error| {
            matches!(
                error,
                J2kError::LimitExceeded {
                    limit: "max_output_samples",
                    ..
                }
            )
        });
    }

    // The last tile is cut short.
    input.truncate(input.len() - 12);
    let jp2c = codestream_start(&input) - 8;
    let length = (input.len() - jp2c) as u32;
    input[jp2c..jp2c + 4].copy_from_slice(&length.to_be_bytes());
    decode(&input, &DecodeOptions::default()).unwrap_err();
    decode_rendered_partial(&input, &PartialDecodeOptions::default()).unwrap_err();
}

/// An index that the palette does not have is refused where it is shown.
#[test]
fn a_palette_index_outside_the_table_is_refused_in_the_parts_that_show_it() {
    let mut index = component(8, false, 220);
    for sample in &mut index.samples {
        *sample %= 4;
    }
    index.samples[(2 * W + 6) as usize] = 4;
    let table = [9_i64, 60, 120, 250];
    let input = jp2(
        &encode(&spec(), std::slice::from_ref(&index)),
        &[&index],
        17,
        &[
            pclr(&[(8, false)], &[table.to_vec()]),
            cmap(&[(0, Some(0))]),
        ],
    );
    let all = PartialDecodeOptions::default();
    for shows in [region(6, 2, 1, 1), region(0, 0, W, H), region(4, 0, 3, 3)] {
        let request = all.clone().with_region(Some(shows));
        decode_rendered_partial_description(&input, &request).unwrap();
        assert!(matches!(
            decode_rendered_partial(&input, &request),
            Err(J2kError::Unsupported {
                feature: UnsupportedFeature::ContainerBox,
                ..
            })
        ));
    }
    let part = region(7, 1, 5, 6);
    let image = decode_rendered_partial(&input, &all.with_region(Some(part))).unwrap();
    index.samples[(2 * W + 6) as usize] = 0;
    let whole = Image {
        data: ImageData::Planes(vec![through(&index, 8, false, &table).bytes]),
        info: ImageInfo {
            width: W,
            height: H,
            ..image.info.clone()
        },
        ..image.clone()
    };
    assert_eq!(image, cut(&whole, part));
}
