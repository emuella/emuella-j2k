//! Windows of images whose components hold more than 64 Mi samples.
//!
//! Codec revision `a143253` served such windows on the selective partial
//! route, the prepared items and the bounded rendered sYCC partial, which the
//! general path has since replaced. [`RECORDED`] holds that revision's answer
//! to every request here. The general path returns the same samples, and
//! where that revision refused a request for the size of the image or of its
//! tile, the samples are checked against a smaller image that repeats the
//! same precincts, whose window that revision served.
//!
//! Every image is project-authored and repeats the tiles or the precincts of
//! a small one ([`repeat_tiles`] and [`repeat_precincts`]).
use super::jp2_header_validation_tests as jp2;
use super::prepared_family_parity_tests::{caller_owned, sha256_hex, source_request};
use super::*;
use codestream::general_part1_fixture::{
    SyntheticSpec, empty_packet_tile, encode, repeat_precincts, repeat_tiles, synthetic_component,
};
use codestream::source::{CodestreamSource, SourceError};
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

const COMPONENT_CAP: u64 = 64 << 20;
/// Width and height of the image each large one repeats.
const PERIOD: u32 = 256;

/// Samples of `bits` bits that are mid-range outside scattered patches, so
/// that the many repeats of their code-blocks stay small.
fn patches(
    spec: &SyntheticSpec,
    components: usize,
    bits: u8,
) -> Vec<codestream::general_part1_fixture::SyntheticComponent> {
    (0..components)
        .map(|index| {
            let (width, height) = spec.component_dimensions(index);
            let mut component = synthetic_component(bits, false, width, height, index as u32 + 7);
            for (at, sample) in component.samples.iter_mut().enumerate() {
                let (x, y) = (at as u32 % width, at as u32 / width);
                if (x / 16 + 3 * (y / 16)) % 5 != 1 {
                    *sample = 1 << (bits - 1);
                }
            }
            component
        })
        .collect()
}

/// A one-tile image of `factor` by `factor` repeats.
fn one_tile(factor: u32, components: usize, bits: u8, set: impl Fn(&mut SyntheticSpec)) -> Vec<u8> {
    let mut spec = SyntheticSpec::new(PERIOD, PERIOD);
    spec.decomposition_levels = 2;
    spec.code_block_exponents = (6, 6);
    spec.precincts = Some(vec![(5, 5), (6, 6), (6, 6)]);
    spec.sop = true;
    set(&mut spec);
    let cell = encode(&spec, &patches(&spec, components, bits));
    repeat_precincts(&cell, &spec, components, factor)
}

/// A one-tile image whose precincts the retired direct route served.
fn precinct_tile(factor: u32) -> Vec<u8> {
    one_tile(factor, 1, 8, |spec| {
        spec.decomposition_levels = 1;
        spec.precincts = Some(vec![(6, 6), (7, 7)]);
    })
}

/// An image of `columns` by `rows` tiles of `tile` by `tile` samples, whose
/// four distinct tiles repeat.
fn tiled(
    tile: u32,
    (columns, rows): (u32, u32),
    components: usize,
    bits: u8,
    set: impl Fn(&mut SyntheticSpec),
) -> Vec<u8> {
    let mut spec = SyntheticSpec::new(2 * tile, 2 * tile);
    spec.decomposition_levels = 2;
    spec.tile_size = Some((tile, tile));
    set(&mut spec);
    let cell = encode(&spec, &patches(&spec, components, bits));
    repeat_tiles(&cell, columns, rows)
}

struct Large {
    name: &'static str,
    small: Vec<u8>,
    large: Vec<u8>,
    /// Repeats across and down the large image.
    factor: u32,
    components: u16,
    /// Samples of the largest component.
    samples: u64,
}

/// The images of [`RECORDED`], each with a component above 64 Mi samples.
fn images() -> [Large; 7] {
    let one = |name, factor, components: u16, bits, set: &dyn Fn(&mut SyntheticSpec)| Large {
        name,
        small: one_tile(4, usize::from(components), bits, set),
        large: one_tile(factor, usize::from(components), bits, set),
        factor,
        components,
        samples: (u64::from(factor) * u64::from(PERIOD)).pow(2),
    };
    let tiles = |name, components: u16, bits, style| Large {
        name,
        small: tiled(128, (8, 8), usize::from(components), bits, |spec| {
            spec.code_block_style = style;
        }),
        large: tiled(128, (70, 70), usize::from(components), bits, |spec| {
            spec.code_block_style = style;
        }),
        factor: 35,
        components,
        samples: (70 * 128_u64).pow(2),
    };
    [
        tiles("tiles", 1, 11, 0),
        tiles("tiles-ht", 1, 11, 0x40),
        // An image that the retired route served at every item.
        Large {
            name: "one-tile-precincts",
            small: precinct_tile(4),
            large: precinct_tile(33),
            factor: 33,
            components: 1,
            samples: (33 * u64::from(PERIOD)).pow(2),
        },
        one("one-tile", 33, 1, 8, &|_| {}),
        // (a): one irreversible tile-component above 16 Mi samples.
        one("one-tile-97", 33, 1, 8, &|spec| spec.irreversible = true),
        // (b): above 256 Mi samples over all components.
        one("one-tile-subsampled", 54, 3, 8, &|spec| {
            spec.sampling = vec![(1, 1), (2, 2), (2, 2)];
        }),
        // (c): a tile whose whole planes hold more than 256 Mi samples.
        one("one-tile-rct", 38, 3, 8, &|spec| {
            spec.component_transform = true;
        }),
    ]
}

fn windows(image: &Large) -> Vec<(&'static str, PartialDecodeOptions)> {
    let far = image.factor / 2 * PERIOD;
    let at = |x, y, width, height| {
        PartialDecodeOptions::default().with_region(Some(Region {
            x,
            y,
            width,
            height,
        }))
    };
    let reduced = ResolutionLevel::Reduced { discard_levels: 1 };
    let mut windows = vec![
        ("small", at(300, 300, 32, 32)),
        ("small-far", at(300 + far, 300 + far, 32, 32)),
        ("outer", at(284, 284, 64, 64)),
        ("wide", at(250, 260, 200, 150)),
        ("reduced", at(256, 256, 320, 320).with_resolution(reduced)),
        (
            "reduced-far",
            at(256 + far, 256, 320, 320).with_resolution(reduced),
        ),
    ];
    if image.components > 1 {
        windows.push((
            "last-component",
            at(300, 300, 32, 32)
                .with_components(ComponentSelection::Indices(vec![image.components - 1])),
        ));
    }
    if image.name.starts_with("tiles") {
        // Tile (4, 6) is at (512, 768), in both images; no source-backed
        // request names a tile.
        windows.push((
            "tile",
            PartialDecodeOptions::default().with_tile(Some(TileSelection {
                tile_x: 4,
                tile_y: 6,
            })),
        ));
    }
    // The slowest images keep fewer windows: the HTJ2K routes read every
    // packet before they refuse a request, and the subsampled image has the
    // most packets.
    match image.name {
        "tiles-ht" => windows.retain(|(name, _)| ["small", "small-far", "tile"].contains(name)),
        "one-tile-subsampled" => windows.retain(|(name, _)| !["outer", "wide"].contains(name)),
        _ => {}
    }
    windows
}

fn planes(data: ImageData) -> Vec<Vec<u8>> {
    match data {
        ImageData::Planes(planes) => planes,
        ImageData::Interleaved(_) => panic!("a planar request returned interleaved samples"),
    }
}

/// The planes that `prepared` writes, decoding in `workspace`.
fn execute(
    prepared: &PreparedPart1Decode<'_>,
    workspace: &mut Part1DecodeWorkspace,
) -> Result<Vec<Vec<u8>>> {
    caller_owned(prepared.info(), prepared.component_info(), |target| {
        execute_prepared_part1_decode(
            prepared,
            target,
            workspace,
            &Part1ExecutionOptions::default(),
        )
    })
    .map(|(data, _)| planes(data))
}

/// The public items that serve a window, in the order of a [`RECORDED`] row:
/// `decode_partial`, `decode_partial_into`, `prepare_part1_decode`,
/// `prepare_part1_decode_from_source` and `Part1SourceIndex::prepare`. The
/// last two take a region, so they have no answer to a tile request, and
/// the last none for an HTJ2K codestream. Without `decode`, the prepared items
/// only prepare, and the others are not called.
pub(super) fn answers(
    input: &[u8],
    request: &PartialDecodeOptions,
    decode: bool,
) -> Vec<Result<Vec<Vec<u8>>>> {
    let execute = |prepared: PreparedPart1Decode<'_>| {
        if decode {
            execute(&prepared, &mut Part1DecodeWorkspace::new())
        } else {
            Ok(Vec::new())
        }
    };
    let image = inspect(input, &InspectOptions::default())
        .unwrap()
        .image
        .unwrap();
    let indices = match &request.components {
        ComponentSelection::Indices(indices) => indices.clone(),
        ComponentSelection::All => (0..image.components).collect(),
    };
    let source = SliceSource::new(input);
    let mut answers = Vec::new();
    if decode {
        answers.push(decode_partial(input, request).map(|image| planes(image.data)));
        answers.push(decode_partial_info(input, request).and_then(|info| {
            let components = decode_partial_component_info(input, request)?;
            caller_owned(&info, &components, |target| {
                decode_partial_into(input, target, request)
            })
            .map(|(data, ())| planes(data))
        }));
    }
    answers.push(prepare_part1_decode(input, request).and_then(execute));
    if let Some(request) = source_request(image.width, image.height, request, &indices) {
        answers.push(prepare_part1_decode_from_source(&source, request).and_then(execute));
        // An index holds JPEG 2000 Part 1 codestreams alone.
        match Part1SourceIndex::new(&source) {
            Ok(index) => answers.push(index.prepare(request).and_then(execute)),
            Err(J2kError::Unsupported {
                feature: UnsupportedFeature::EntropyCoder,
                ..
            }) => {}
            Err(error) => panic!("{error}"),
        }
    }
    answers
}

fn digest(planes: &[Vec<u8>]) -> String {
    sha256_hex(&planes.concat())[..16].to_string()
}

/// One line per window of `image`: the digest each of the public items
/// returned (see [`answers`]), with `-` for a refusal.
fn answer_lines(
    image: &str,
    input: &[u8],
    windows: &[(&str, PartialDecodeOptions)],
) -> Vec<String> {
    windows
        .iter()
        .map(|(window, request)| {
            let mut line = format!("{image} {window}");
            for answer in answers(input, request, true) {
                line.push(' ');
                line.push_str(&answer.map_or_else(|_| "-".to_string(), |planes| digest(&planes)));
            }
            line
        })
        .collect()
}

/// What codec revision `a143253` answered, as [`answer_lines`] writes it.
const RECORDED: &str = "\
one-tile outer - - - - -
one-tile reduced - - - - -
one-tile reduced-far - - - - -
one-tile small - - - - -
one-tile small-far - - - - -
one-tile wide - - - - -
one-tile-97 outer - - - - -
one-tile-97 reduced - - - - -
one-tile-97 reduced-far - - - - -
one-tile-97 small - - - - -
one-tile-97 small-far - - - - -
one-tile-97 wide - - - - -
one-tile-97/small outer e5ef2385c622e601 e5ef2385c622e601 - - -
one-tile-97/small reduced 5aa2d27229e4d1d2 5aa2d27229e4d1d2 - - -
one-tile-97/small small c558c2cf5a113545 c558c2cf5a113545 - - -
one-tile-97/small wide ce220cd47db6b0d3 ce220cd47db6b0d3 - - -
one-tile-precincts outer 206ba1dc2602e22c 206ba1dc2602e22c 206ba1dc2602e22c 206ba1dc2602e22c 206ba1dc2602e22c
one-tile-precincts reduced a996fa105da59b77 a996fa105da59b77 a996fa105da59b77 a996fa105da59b77 a996fa105da59b77
one-tile-precincts reduced-far a996fa105da59b77 a996fa105da59b77 a996fa105da59b77 a996fa105da59b77 a996fa105da59b77
one-tile-precincts small ce66b41abdf09821 ce66b41abdf09821 ce66b41abdf09821 ce66b41abdf09821 ce66b41abdf09821
one-tile-precincts small-far ce66b41abdf09821 ce66b41abdf09821 ce66b41abdf09821 ce66b41abdf09821 ce66b41abdf09821
one-tile-precincts wide c7c970961da15d70 c7c970961da15d70 c7c970961da15d70 c7c970961da15d70 c7c970961da15d70
one-tile-precincts/small outer 206ba1dc2602e22c 206ba1dc2602e22c 206ba1dc2602e22c 206ba1dc2602e22c 206ba1dc2602e22c
one-tile-precincts/small reduced a996fa105da59b77 a996fa105da59b77 a996fa105da59b77 a996fa105da59b77 a996fa105da59b77
one-tile-precincts/small small ce66b41abdf09821 ce66b41abdf09821 ce66b41abdf09821 ce66b41abdf09821 ce66b41abdf09821
one-tile-precincts/small wide c7c970961da15d70 c7c970961da15d70 c7c970961da15d70 c7c970961da15d70 c7c970961da15d70
one-tile-rct last-component - - - - -
one-tile-rct outer - - - - -
one-tile-rct reduced - - - - -
one-tile-rct reduced-far - - - - -
one-tile-rct small - - - - -
one-tile-rct small-far - - - - -
one-tile-rct wide - - - - -
one-tile-rct/small last-component 0c6b22bbcd682706 0c6b22bbcd682706 - - -
one-tile-rct/small outer a4612fa8350718f0 a4612fa8350718f0 - - -
one-tile-rct/small reduced 36772cafd48604c1 36772cafd48604c1 - - -
one-tile-rct/small small 9a0affbccabfd32f 9a0affbccabfd32f - - -
one-tile-rct/small wide 305f0b0907c67df1 305f0b0907c67df1 - - -
one-tile-subsampled last-component - - - - -
one-tile-subsampled reduced - - - - -
one-tile-subsampled reduced-far - - - - -
one-tile-subsampled small - - - - -
one-tile-subsampled small-far - - - - -
one-tile-subsampled/small last-component 5a5f307aa9ce504d 5a5f307aa9ce504d - - -
one-tile-subsampled/small reduced d5e6afcadfc2a70b d5e6afcadfc2a70b - - -
one-tile-subsampled/small small 208a88d24a6c6178 208a88d24a6c6178 - - -
one-tile/small outer 206ba1dc2602e22c 206ba1dc2602e22c - - -
one-tile/small reduced 63c96ffbab9ed068 63c96ffbab9ed068 - - -
one-tile/small small ce66b41abdf09821 ce66b41abdf09821 - - -
one-tile/small wide b98868d41f39e3aa b98868d41f39e3aa - - -
reduced all ed01ba13176287c9 ed01ba13176287c9 ed01ba13176287c9 ed01ba13176287c9 ed01ba13176287c9
reduced-ht all - - - -
reduced-ht/cell all 068ef54de06fccef 068ef54de06fccef - -
reduced/cell all 068ef54de06fccef 068ef54de06fccef 068ef54de06fccef 068ef54de06fccef 068ef54de06fccef
sycc-empty far-Interleaved 4e38dba31f14dd39
sycc-empty far-Planar 4e38dba31f14dd39
sycc-empty near-Interleaved 4e38dba31f14dd39
sycc-empty near-Planar 4e38dba31f14dd39
sycc-large far-Interleaved 1fb73d806987d54e
sycc-large far-Planar c48081f9320432c3
sycc-large near-Interleaved 1fb73d806987d54e
sycc-large near-Planar c48081f9320432c3
sycc-small near-Interleaved 1fb73d806987d54e
sycc-small near-Planar c48081f9320432c3
tiles outer - - - 70791b7fb83ab162 70791b7fb83ab162
tiles reduced edeaadd39cc63625 edeaadd39cc63625 - edeaadd39cc63625 edeaadd39cc63625
tiles reduced-far edeaadd39cc63625 edeaadd39cc63625 - edeaadd39cc63625 edeaadd39cc63625
tiles small - - - 897be4592745fa7f 897be4592745fa7f
tiles small-far - - - 897be4592745fa7f 897be4592745fa7f
tiles tile - - -
tiles wide - - - a47fc2f34960074f a47fc2f34960074f
tiles-ht small - - - -
tiles-ht small-far - - - -
tiles-ht tile - - -
tiles-ht/small small 897be4592745fa7f 897be4592745fa7f - -
tiles-ht/small tile 87eeeb8638095c38 87eeeb8638095c38 -
tiles/small outer 70791b7fb83ab162 70791b7fb83ab162 - 70791b7fb83ab162 70791b7fb83ab162
tiles/small reduced edeaadd39cc63625 edeaadd39cc63625 - edeaadd39cc63625 edeaadd39cc63625
tiles/small small 897be4592745fa7f 897be4592745fa7f - 897be4592745fa7f 897be4592745fa7f
tiles/small tile 87eeeb8638095c38 87eeeb8638095c38 -
tiles/small wide a47fc2f34960074f a47fc2f34960074f - a47fc2f34960074f a47fc2f34960074f
whole all - - - 70f50add26eccf62 70f50add26eccf62
whole/cell all e128827f575b7fed e128827f575b7fed e128827f575b7fed e128827f575b7fed e128827f575b7fed
";

/// Compare lines with the recorded ones: a recorded digest is returned again,
/// and where the revision refused, the digest is that of `reference`.
fn assert_recorded(lines: &[String], reference: impl Fn(&str) -> Option<String>) {
    let mut wrong = Vec::new();
    for line in lines {
        let (head, digests) = line.split_at(line.match_indices(' ').nth(1).unwrap().0);
        let digests: Vec<&str> = digests.split_whitespace().collect();
        let recorded: Vec<&str> = RECORDED
            .lines()
            .find_map(|recorded| recorded.strip_prefix(head)?.strip_prefix(' '))
            .map(|recorded| recorded.split(' ').collect())
            .unwrap_or_default();
        let expected = recorded
            .iter()
            .find(|digest| **digest != "-")
            .map(|digest| digest.to_string())
            .or_else(|| reference(head));
        if recorded.len() != digests.len()
            || digests
                .iter()
                .any(|digest| Some(*digest) != expected.as_deref())
            || recorded
                .iter()
                .any(|digest| *digest != "-" && Some(*digest) != expected.as_deref())
        {
            wrong.push(line);
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// The windows of the image `name` return the recorded samples.
fn assert_windows_recorded(name: &str) {
    let image = images()
        .into_iter()
        .find(|image| image.name == name)
        .unwrap();
    assert!(image.samples > COMPONENT_CAP);
    let windows = windows(&image);
    let near: Vec<_> = windows
        .iter()
        .filter(|(name, _)| !name.ends_with("-far"))
        .cloned()
        .collect();
    let small_name = format!("{}/small", image.name);
    let small = answer_lines(&small_name, &image.small, &near);
    assert_recorded(&small, |_| None);
    // The same window of the small image, whose precincts and the
    // synthesis the window needs are the same.
    let reference = |head: &str| {
        let window = head.rsplit(' ').next()?.trim_end_matches("-far");
        small
            .iter()
            .find(|line| line.split(' ').nth(1) == Some(window))?
            .rsplit(' ')
            .next()
            .map(str::to_string)
    };
    let large = answer_lines(image.name, &image.large, &windows);
    assert_recorded(&large, reference);
    for line in &large {
        let head = &line[..line.match_indices(' ').nth(1).unwrap().0];
        assert_eq!(line.rsplit(' ').next().map(str::to_string), reference(head));
    }
}

/// One test per image of [`images`], so that they run in parallel.
macro_rules! windows_keep_their_recorded_samples {
    ($($test:ident: $name:literal,)*) => {
        $(#[test]
        fn $test() {
            assert_windows_recorded($name);
        })*

        #[test]
        fn every_large_image_has_a_test_of_its_windows() {
            let names = images().map(|image| image.name);
            assert_eq!(names, [$($name),*]);
        }
    };
}

windows_keep_their_recorded_samples! {
    windows_of_large_tiled_images: "tiles",
    windows_of_large_tiled_htj2k_images: "tiles-ht",
    windows_of_large_one_tile_images_with_small_precincts: "one-tile-precincts",
    windows_of_large_one_tile_images: "one-tile",
    windows_of_large_one_tile_irreversible_images: "one-tile-97",
    windows_of_large_one_tile_subsampled_images: "one-tile-subsampled",
    windows_of_large_one_tile_rct_images: "one-tile-rct",
}

/// Planes of `width` by `height` samples of `bytes` bytes each, stitched from
/// repeats of the planes of `cell_width` by `cell_height` samples in `cell`.
fn repeated(
    cell: &[Vec<u8>],
    (cell_width, cell_height): (usize, usize),
    (width, height): (usize, usize),
    bytes: usize,
) -> Vec<Vec<u8>> {
    cell.iter()
        .map(|plane| {
            (0..height)
                .flat_map(|y| {
                    let row = &plane[y % cell_height * cell_width * bytes..][..cell_width * bytes];
                    row.iter().cycle().take(width * bytes).copied()
                })
                .collect()
        })
        .collect()
}

/// `image` gives the repeated tiles of a small or of a large image as 2 by 2
/// or 70 by 70 tiles of 128 samples, each tile coded independently. So a
/// whole component of the large image, which `request` reduces by `scale`, is
/// the small image's, which `a143253` decoded, repeated.
fn assert_whole_component_repeats(
    name: &str,
    image: impl Fn((u32, u32)) -> Vec<u8>,
    request: PartialDecodeOptions,
    scale: usize,
    bytes: usize,
) -> (Vec<u8>, String) {
    let (small, large) = (image((2, 2)), image((70, 70)));
    let cell = decode_partial(&small, &request).unwrap();
    let expected = digest(&repeated(
        &planes(cell.data),
        (256 / scale, 256 / scale),
        (8960 / scale, 8960 / scale),
        bytes,
    ));
    let windows = [("all", request)];
    assert_recorded(
        &answer_lines(&format!("{name}/cell"), &small, &windows),
        |_| None,
    );
    assert_recorded(&answer_lines(name, &large, &windows), |_| {
        Some(expected.clone())
    });
    (large, expected)
}

/// Case (e): reduced requests for a whole component above 64 Mi samples
/// without a region.
#[test]
fn reduced_whole_components_repeat_the_tiles_of_a_small_image() {
    let reduced = PartialDecodeOptions::default()
        .with_resolution(ResolutionLevel::Reduced { discard_levels: 2 });
    for (name, style) in [("reduced", 0), ("reduced-ht", 0x40)] {
        let image = |grid| {
            tiled(128, grid, 1, 11, |spec| {
                spec.code_block_style = style;
            })
        };
        assert_whole_component_repeats(name, image, reduced.clone(), 4, 2);
    }
}

/// Case (d): requests for a whole component above 64 Mi samples without a
/// region, and the caller-owned whole-image writes, which `a143253` served.
#[test]
#[ignore = "decodes 80 Mi samples seven times; run in a release build"]
fn whole_components_repeat_the_tiles_of_a_small_image() {
    // No decomposition level, for speed at full resolution.
    let image = |grid| {
        tiled(128, grid, 1, 8, |spec| {
            spec.decomposition_levels = 0;
        })
    };
    let (large, expected) =
        assert_whole_component_repeats("whole", image, PartialDecodeOptions::default(), 1, 1);
    let [_, into, workspace] = whole_answers(&large, (8960, 8960));
    assert_eq!(digest(&into.unwrap()), expected);
    assert_eq!(digest(&workspace.unwrap()), expected);
}

/// One request at a bound: its label, the image and the request, and whether
/// the bound admits it.
type AtBound = (&'static str, usize, PartialDecodeOptions, bool);

/// Images and requests whose decoded samples are the most that one request
/// may return, 256 Mi, or just more.
fn requests_at_the_bound() -> (Vec<Vec<u8>>, Vec<AtBound>) {
    let style = |style| {
        move |spec: &mut SyntheticSpec| {
            spec.code_block_style = style;
            spec.code_block_exponents = (6, 6);
        }
    };
    let images = vec![
        // 16384 by 16384 samples, then one more row of tiles.
        tiled(256, (64, 64), 1, 8, style(0)),
        tiled(256, (64, 65), 1, 8, style(0)),
        // 32768 by 33024 samples.
        tiled(256, (128, 129), 1, 8, style(0)),
        tiled(256, (128, 129), 1, 8, style(0x40)),
        // Three components of 8192 by 11008 samples.
        tiled(256, (32, 43), 3, 8, style(0)),
    ];
    let whole = PartialDecodeOptions::default;
    let at = |width, height| {
        whole().with_region(Some(Region {
            x: 0,
            y: 0,
            width,
            height,
        }))
    };
    let half = ResolutionLevel::Reduced { discard_levels: 1 };
    let quarter = ResolutionLevel::Reduced { discard_levels: 2 };
    let requests = vec![
        ("whole 256 Mi", 0, whole(), true),
        ("whole region 256 Mi", 0, at(16_384, 16_384), true),
        ("whole above 256 Mi", 1, whole(), false),
        ("window 256 Mi", 1, at(16_384, 16_384), true),
        ("window above 256 Mi", 1, at(16_384, 16_385), false),
        (
            "reduced window 256 Mi",
            2,
            at(32_768, 32_768).with_resolution(half),
            true,
        ),
        (
            "reduced window above 256 Mi",
            2,
            at(32_768, 32_769).with_resolution(half),
            false,
        ),
        (
            "reduced whole above 256 Mi",
            2,
            whole().with_resolution(half),
            false,
        ),
        (
            "reduced whole 65 Mi",
            2,
            whole().with_resolution(quarter),
            true,
        ),
        (
            "HT reduced whole above 256 Mi",
            3,
            whole().with_resolution(half),
            false,
        ),
        (
            "HT reduced whole 65 Mi",
            3,
            whole().with_resolution(quarter),
            true,
        ),
        // 8192 by 10922 samples of three components are 268,419,072.
        ("three components within 256 Mi", 4, at(8192, 10_922), true),
        ("three components above 256 Mi", 4, at(8192, 10_923), false),
    ];
    (images, requests)
}

/// Every item that prepares a request admits 256 Mi samples and refuses
/// more. Preparing allocates no plane; [`bounds_hold_on_every_entry_point`]
/// decodes the same requests.
#[test]
fn prepared_requests_are_bounded_to_256_mi_samples() {
    let (images, requests) = requests_at_the_bound();
    for (label, image, request, admitted) in requests {
        for (entry, answer) in answers(&images[image], &request, false).iter().enumerate() {
            assert_eq!(
                answer.is_ok(),
                admitted,
                "{label}, item {entry}: {answer:?}"
            );
        }
        if !admitted {
            for answer in answers(&images[image], &request, true) {
                assert!(
                    matches!(
                        answer,
                        Err(J2kError::Unsupported { .. } | J2kError::LimitExceeded { .. })
                    ),
                    "{label}: {:?}",
                    answer.map(|_| ())
                );
            }
        }
    }
}

/// What the whole-image items answer: `decode`, `decode_into` and
/// `decode_into_with_workspace`.
fn whole_answers(input: &[u8], size: (u32, u32)) -> [Result<Vec<Vec<u8>>>; 3] {
    let options = DecodeOptions::default()
        .with_mode(DecodeMode::Components)
        .with_target_layout(ComponentLayout::Planar);
    [
        decode(input, &options).map(|image| planes(image.data)),
        whole_into(input, size, 1, None),
        whole_into(input, size, 1, Some(&mut Part1DecodeWorkspace::new())),
    ]
}

/// The planes that a planar caller-owned whole-image decode writes.
fn whole_into(
    input: &[u8],
    (width, height): (u32, u32),
    components: u16,
    workspace: Option<&mut Part1DecodeWorkspace>,
) -> Result<Vec<Vec<u8>>> {
    let options = DecodeOptions::default()
        .with_mode(DecodeMode::Components)
        .with_target_layout(ComponentLayout::Planar);
    let format = SampleFormat::new(8, false).unwrap();
    let model = match components {
        1 => ColorModel::Grayscale,
        _ => ColorModel::Rgb,
    };
    let info = ImageInfo::new(
        width,
        height,
        components,
        format,
        model,
        ComponentLayout::Planar,
    )
    .unwrap();
    let mut planes = vec![vec![0; width as usize * height as usize]; usize::from(components)];
    let mut views = planes
        .iter_mut()
        .map(|plane| PlaneMut::new(plane, width, height, width as usize, format).unwrap())
        .collect::<Vec<_>>();
    let mut target = ImageViewMut::Planar {
        info: &info,
        planes: &mut views,
    };
    match workspace {
        Some(workspace) => decode_into_with_workspace(input, &mut target, &options, workspace),
        None => decode_into(input, &mut target, &options),
    }?;
    Ok(planes)
}

/// Planar caller-owned whole-image decodes of two images above 64 Mi samples
/// that `a143253` refused by its direct route's own limits, a tile without
/// declared precincts and a tile with the reversible component transform,
/// return the samples that were coded.
#[test]
#[ignore = "encodes images of 71 and 214 Mi samples; run in a release build"]
fn planar_writes_of_large_reversible_tiles_return_the_coded_samples() {
    let size = 8448;
    let sample = |x: u32, y: u32, component: u32| {
        let (x, y) = (i64::from(x % 1024), i64::from(y % 1024));
        let patch = i64::from((x / 16 + y / 16 + i64::from(component)) % 5 == 1);
        128 + ((x * x * 17 + y * 29 + x * y) % 97 - 48) * patch
    };
    for components in [1, 3] {
        let mut spec = SyntheticSpec::new(size, size);
        spec.decomposition_levels = 2;
        spec.code_block_exponents = (6, 6);
        spec.component_transform = components == 3;
        let mut coded = patches(&SyntheticSpec::new(1, 1), usize::from(components), 8);
        for (index, component) in (0..).zip(&mut coded) {
            component.samples = (0..size * size)
                .map(|at| sample(at % size, at / size, index))
                .collect();
        }
        let input = encode(&spec, &coded);
        assert!(decode(&input, &DecodeOptions::default()).is_err());
        let written = whole_into(&input, (size, size), components, None).unwrap();
        let mut workspace = Part1DecodeWorkspace::new();
        let again = whole_into(&input, (size, size), components, Some(&mut workspace));
        assert!(again.unwrap() == written);
        for (plane, component) in written.iter().zip(&coded) {
            let equal = |(written, coded): (&u8, &i64)| i64::from(*written) == *coded;
            assert!(plane.iter().zip(&component.samples).all(equal));
        }
    }
}

/// A whole-image decode stays bounded to components of 64 Mi samples where
/// `a143253` bounded it: in `decode`, and in the caller-owned writes of the
/// images that its direct planar write did not serve, such as HTJ2K. That
/// write served larger images, whose samples a window repeats.
#[test]
fn whole_image_decodes_refuse_components_above_64_mi_samples() {
    let tiles = |style| {
        tiled(128, (64, 65), 1, 8, move |spec| {
            spec.code_block_style = style;
        })
    };
    let refused =
        |answer: &Result<Vec<Vec<u8>>>| matches!(answer, Err(J2kError::Unsupported { .. }));
    for (input, size) in [
        (tiles(0x40), (8192, 8320)),
        (one_tile(33, 1, 8, |_| {}), (8448, 8448)),
    ] {
        assert!(whole_answers(&input, size).iter().all(refused));
    }
    let options = DecodeOptions::default()
        .with_mode(DecodeMode::Components)
        .with_target_layout(ComponentLayout::Planar);
    let answer = decode(&tiles(0), &options).map(|image| planes(image.data));
    assert!(refused(&answer));
    let served = precinct_tile(33);
    let [whole, into, workspace] = whole_answers(&served, (8448, 8448));
    assert!(refused(&whole));
    let (into, workspace) = (into.unwrap(), workspace.unwrap());
    assert!(into == workspace);
    let region = Region {
        x: 4000,
        y: 8000,
        width: 448,
        height: 448,
    };
    let window = PartialDecodeOptions::default().with_region(Some(region));
    let crop: Vec<u8> = into[0]
        .chunks(8448)
        .skip(8000)
        .flat_map(|row| row[4000..4448].to_vec())
        .collect();
    let image = decode_partial(&served, &window).unwrap();
    assert!(planes(image.data) == [crop]);
}

/// The requests that the retired owned baseline route R11 served, on images
/// above 64 Mi samples per component: `decode` refuses every mode, layout and
/// quality-layer limit, `decode_shape` agrees with the caller-owned write,
/// and `decode_partial` returns a window's samples in either layout with or
/// without a layer limit. Codec revision `3fbe27b` gave these answers too,
/// except that its `decode_shape` described requests it then refused.
#[test]
fn owned_baseline_requests_above_64_mi_samples_keep_their_answers() {
    let layered = |spec: &mut SyntheticSpec| spec.layers = 2;
    let layouts = [ComponentLayout::Planar, ComponentLayout::Interleaved];
    let modes = [DecodeMode::Components, DecodeMode::Rendered];
    for (name, small, large, components) in [
        (
            "tiles",
            tiled(128, (4, 4), 1, 8, layered),
            tiled(128, (64, 65), 1, 8, layered),
            1,
        ),
        (
            "tiles-rgb",
            tiled(128, (4, 4), 3, 8, layered),
            tiled(128, (64, 65), 3, 8, layered),
            3,
        ),
        ("one-tile-precincts", precinct_tile(4), precinct_tile(33), 1),
    ] {
        for (mode, layout, layers) in modes.into_iter().flat_map(|mode| {
            layouts
                .into_iter()
                .flat_map(move |layout| [None, Some(1)].map(|layers| (mode, layout, layers)))
        }) {
            let options = DecodeOptions::default()
                .with_mode(mode)
                .with_target_layout(layout)
                .with_max_quality_layers(layers);
            let context = alloc::format!("{name} {mode:?} {layout:?} {layers:?}");
            let decoded = decode(&large, &options);
            assert!(
                matches!(decoded, Err(J2kError::Unsupported { .. })),
                "{context}"
            );
            // The caller-owned planar write serves every layer, which a
            // limit of one is where the image has one.
            let written = mode == DecodeMode::Components
                && layout == ComponentLayout::Planar
                && (layers.is_none() || name == "one-tile-precincts");
            assert_eq!(decode_shape(&large, &options).is_ok(), written, "{context}");
        }
        for (layout, layers) in layouts
            .into_iter()
            .flat_map(|layout| [None, Some(1)].map(|layers| (layout, layers)))
        {
            let window = |input: &[u8], x, y| {
                let region = Region {
                    x,
                    y,
                    width: 150,
                    height: 70,
                };
                let options = PartialDecodeOptions::default()
                    .with_region(Some(region))
                    .with_target_layout(layout)
                    .with_max_quality_layers(layers);
                let image = decode_partial(input, &options).unwrap();
                assert_eq!(image.info.components, components);
                image.data
            };
            let expected = window(&small, 40, 130);
            for (x, y) in [(40, 130), (40 + 30 * PERIOD, 130 + 31 * PERIOD)] {
                assert!(
                    window(&large, x, y) == expected,
                    "{name} {layout:?} {layers:?} at {x}, {y}"
                );
            }
        }
    }
}

/// Every bound at every item, decoding what is admitted: the success and
/// refusal matrix. Run with `--release -- --ignored --nocapture`; it holds
/// up to 2 GiB.
#[test]
#[ignore = "decodes 256 Mi samples at a time; run in a release build"]
fn bounds_hold_on_every_entry_point() {
    let mark = |answers: &[Result<Vec<Vec<u8>>>]| -> String {
        answers
            .iter()
            .map(|answer| {
                if answer.is_ok() {
                    " serves"
                } else {
                    " refuses"
                }
            })
            .collect()
    };
    let mut wrong = Vec::new();
    let (images, requests) = requests_at_the_bound();
    let tiles = |rows, style| {
        tiled(128, (64, rows), 1, 8, move |spec| {
            spec.code_block_style = style;
        })
    };
    for (label, input, size, expected) in [
        ("64 Mi", &tiles(64, 0), (8192, 8192), [true; 3]),
        ("64 Mi, HT", &tiles(64, 0x40), (8192, 8192), [true; 3]),
        (
            "above 64 Mi",
            &tiles(65, 0),
            (8192, 8320),
            [false, true, true],
        ),
        (
            "above 64 Mi, HT",
            &tiles(65, 0x40),
            (8192, 8320),
            [false; 3],
        ),
        (
            "above 64 Mi, one tile",
            &precinct_tile(33),
            (8448, 8448),
            [false, true, true],
        ),
        (
            "above 64 Mi, one tile, two decompositions",
            &one_tile(33, 1, 8, |_| {}),
            (8448, 8448),
            [false; 3],
        ),
        ("256 Mi", &images[0], (16_384, 16_384), [false, true, true]),
        ("above 256 Mi", &images[1], (16_384, 16_640), [false; 3]),
    ] {
        let answers = whole_answers(input, size);
        println!("whole image {label}:{}", mark(&answers));
        if answers.each_ref().map(Result::is_ok) != expected {
            wrong.push(label);
        }
    }
    for (label, image, request, admitted) in requests {
        let answers = answers(&images[image], &request, true);
        println!("{label}:{}", mark(&answers));
        if answers.iter().any(|answer| answer.is_ok() != admitted) {
            wrong.push(label);
        }
        let mut served = answers.iter().flatten();
        let first = served.next();
        assert!(served.all(|planes| Some(planes) == first), "{label}");
    }
    assert!(wrong.is_empty(), "{wrong:?}");
}

/// The caller's own `DecodeLimits` still bound a window that the built-in
/// limits of the retired routes no longer do, and a retained-memory limit is
/// still refused.
#[test]
fn caller_limits_bound_windows_of_large_images() {
    for image in images() {
        for (window, request) in windows(&image).into_iter().step_by(4) {
            let samples: u64 = decode_partial_component_info(&image.large, &request)
                .unwrap()
                .iter()
                .map(|component| u64::from(component.width) * u64::from(component.height))
                .sum();
            let limited = |maximum| {
                request
                    .clone()
                    .with_limits(DecodeLimits::default().with_max_output_samples(maximum))
            };
            let prepared = prepare_part1_decode(&image.large, &limited(samples));
            assert!(prepared.is_ok(), "{} {window}", image.name);
            let below = limited(samples - 1);
            for refusal in [
                prepare_part1_decode(&image.large, &below).map(|_| ()),
                decode_partial(&image.large, &below).map(|_| ()),
            ] {
                assert_eq!(
                    refusal,
                    Err(J2kError::LimitExceeded {
                        limit: "max_output_samples",
                        requested: samples,
                        maximum: samples - 1,
                    }),
                    "{} {window}",
                    image.name
                );
            }
        }
    }
}

/// The digests of `decode_rendered_partial` for a window near the origin and,
/// in the large image, for one 4096 samples further across, as planes and
/// interleaved.
fn rendered_lines(name: &str, input: &[u8], offsets: &[(&str, u32)]) -> Vec<String> {
    let mut lines = Vec::new();
    for (place, offset) in offsets {
        for layout in [ComponentLayout::Planar, ComponentLayout::Interleaved] {
            let request = PartialDecodeOptions::default()
                .with_target_layout(layout)
                .with_region(Some(Region {
                    x: 301 + offset,
                    y: 290,
                    width: 101,
                    height: 77,
                }));
            let answer = decode_rendered_partial(input, &request).map(|image| match image.data {
                ImageData::Planes(planes) => digest(&planes),
                ImageData::Interleaved(samples) => digest(&[samples]),
            });
            lines.push(format!(
                "{name} {place}-{layout:?} {}",
                answer.unwrap_or_else(|_| "-".to_string())
            ));
        }
    }
    lines
}

/// A one-tile 8-bit 4:2:0 sYCC image without declared precincts, as the
/// bounded rendered partial of revision `a143253` took.
fn sycc(size: u32, sample: impl Fn(u32, u32) -> i64) -> Vec<u8> {
    let mut spec = SyntheticSpec::new(size, size);
    spec.decomposition_levels = 1;
    spec.code_block_exponents = (6, 6);
    spec.sampling = vec![(1, 1), (2, 2), (2, 2)];
    let mut components = patches(&SyntheticSpec::new(1, 1), 3, 8);
    for (index, component) in components.iter_mut().enumerate() {
        let (width, height) = spec.component_dimensions(index);
        component.samples = (0..width * height)
            .map(|at| sample(at % width, at / width + index as u32))
            .collect();
    }
    encode(&spec, &components)
}

/// A rendered window of an image above 64 Mi samples, whose packets hold
/// nothing, is mid-grey.
#[test]
fn rendered_sycc_windows_of_a_large_empty_image_are_grey() {
    let mut raw = sycc(PERIOD, |_, _| 128);
    for at in [8, 12, 24, 28] {
        raw[at..at + 4].copy_from_slice(&8448_u32.to_be_bytes());
    }
    let input = jp2::wrap_sycc_jp2(&raw, 8448, 8448);
    let lines = rendered_lines("sycc-empty", &input, &[("near", 0), ("far", 4096)]);
    let grey = digest(&[vec![128; 3 * 101 * 77]]);
    assert!(lines.iter().all(|line| line.ends_with(&grey)), "{lines:#?}");
    assert_recorded(&lines, |_| None);
}

/// Rendered windows of a coded image above 64 Mi samples whose samples
/// repeat every 1024.
#[test]
#[ignore = "encodes an image of 71 Mi samples; run in a release build"]
fn rendered_sycc_windows_of_large_images_keep_their_samples() {
    let sample = |x: u32, y: u32| {
        let (x, y) = (i64::from(x % 1024), i64::from(y % 1024));
        128 + ((x * x * 17 + y * 29 + x * y) % 97 - 48) * i64::from((x / 16 + y / 16) % 5 == 1)
    };
    let small = jp2::wrap_sycc_jp2(&sycc(1024, sample), 1024, 1024);
    let large = jp2::wrap_sycc_jp2(&sycc(8448, sample), 8448, 8448);
    let mut lines = rendered_lines("sycc-small", &small, &[("near", 0)]);
    lines.extend(rendered_lines(
        "sycc-large",
        &large,
        &[("near", 0), ("far", 4096)],
    ));
    for pair in lines.chunks(2) {
        for (line, first) in pair.iter().zip(&lines) {
            assert_eq!(line.rsplit(' ').next(), first.rsplit(' ').next());
        }
    }
    assert_recorded(&lines, |_| None);
}

/// `a143253` prepared windows of one tile of many components, far above
/// 256 Mi samples in all, from a source, whatever the number of its
/// code-blocks: 45 million in the first image here. Every packet is empty,
/// so every sample is mid-range.
#[test]
fn source_windows_of_tiles_of_many_components_are_served() {
    for (size, components, block) in [(32_768, 8, (4, 4)), (20_000, 200, (6, 6))] {
        let input = empty_packet_tile(size, size, components, block);
        let source = SliceSource::new(&input);
        let every = (0..components).collect::<Vec<_>>();
        let request = |component_indices, side| Part1ComponentDecodeRequest {
            component_indices,
            region: TileRegionRequest {
                x: 8,
                y: 8,
                width: side,
                height: side,
            },
            discard_levels: 0,
            max_layers: None,
        };
        let prepared = prepare_part1_decode_from_source(&source, request(&every, 32)).unwrap();
        let planes = execute(&prepared, &mut Part1DecodeWorkspace::new()).unwrap();
        assert_eq!(planes, vec![vec![128; 32 * 32]; usize::from(components)]);
        drop(prepared);
        let index = Part1SourceIndex::new(&source).unwrap();
        let prepared = index.prepare(request(&[3], 256)).unwrap();
        let planes = execute(&prepared, &mut Part1DecodeWorkspace::new()).unwrap();
        assert_eq!(planes, [vec![128; 256 * 256]]);
    }
}

/// A source that counts the bytes read from it.
struct CountingSource<'a>(SliceSource<'a>, AtomicU64);

impl CodestreamSource for CountingSource<'_> {
    fn len(&self) -> core::result::Result<u64, SourceError> {
        self.0.len()
    }

    fn read_exact_at(
        &self,
        offset: u64,
        buffer: &mut [u8],
    ) -> core::result::Result<(), SourceError> {
        self.1.fetch_add(buffer.len() as u64, Relaxed);
        self.0.read_exact_at(offset, buffer)
    }
}

/// The requests that the GDAL plugin makes of a satellite image, one 11-bit
/// component of 1024 by 1024 tiles with packet lengths, in one workspace: a
/// region of 32 by 32 samples, the same again, a region around it and its
/// whole tile. The samples agree, the workspace keeps at most 8 MiB, and no
/// request, with the headers it scans, reads more than `a143253` read for the
/// whole tile. That revision read less for the small regions, whose packets
/// alone it selected; the general path reads the whole payload of a tile.
#[test]
fn a_plugin_journey_over_a_large_image_stays_within_its_budgets() {
    let input = tiled(1024, (9, 9), 1, 11, |spec| {
        spec.decomposition_levels = 5;
        spec.code_block_exponents = (6, 6);
        spec.tile_parts = 3;
        spec.packet_lengths = codestream::general_part1_fixture::SyntheticPacketLengths::Plt;
    });
    let request = |x, y, width, height| Part1ComponentDecodeRequest {
        component_indices: &[0],
        region: TileRegionRequest {
            x,
            y,
            width,
            height,
        },
        discard_levels: 0,
        max_layers: None,
    };
    let tile = (4096, 5120);
    let journey = [
        request(tile.0 + 500, tile.1 + 600, 32, 32),
        request(tile.0 + 500, tile.1 + 600, 32, 32),
        request(tile.0 + 484, tile.1 + 584, 64, 64),
        request(tile.0, tile.1, 1024, 1024),
    ];
    // The planes of a journey and the bytes read for each step, the first
    // including the index.
    let walk = |indexed: bool| {
        let source = CountingSource(SliceSource::new(&input), AtomicU64::new(0));
        let mut workspace = Part1DecodeWorkspace::new();
        let index = indexed.then(|| Part1SourceIndex::new(&source).unwrap());
        let mut read = Vec::new();
        let samples = journey.map(|request| {
            let prepared = match &index {
                Some(index) => index.prepare(request),
                None => prepare_part1_decode_from_source(&source, request),
            }
            .unwrap();
            let mut planes = execute(&prepared, &mut workspace).unwrap();
            read.push(source.1.swap(0, Relaxed));
            planes.remove(0)
        });
        assert!(
            workspace.retained_heap_bytes() <= 8 << 20,
            "{}",
            workspace.retained_heap_bytes()
        );
        (samples, read)
    };
    let ([region, repeat, outer, whole], plain) = walk(false);
    assert_eq!(region.len(), 32 * 32 * 2);
    assert_eq!(region, repeat);
    let crop = |plane: &[u8], width: usize, x: usize, y: usize| -> Vec<u8> {
        (y..y + 32)
            .flat_map(|y| plane[2 * (y * width + x)..][..64].to_vec())
            .collect()
    };
    assert_eq!(region, crop(&outer, 64, 16, 16));
    assert_eq!(region, crop(&whole, 1024, 500, 600));
    let (indexed_samples, indexed) = walk(true);
    assert_eq!(indexed_samples, [region, repeat, outer, whole]);
    println!("journey bytes: {plain:?} {indexed:?}");
    assert!(
        plain.iter().chain(&indexed).all(|&bytes| bytes <= 636_028),
        "{plain:?} {indexed:?}"
    );
}
