//! Arbitrary decompositions of synthetic codestreams, against structures
//! written out by hand and an encoder that is given their sub-bands rather
//! than the strings of DFS and ADS.

use alloc::vec;
use alloc::vec::Vec;

use super::super::point_transform::tests::{
    NEGATIVE, decode, decode_request, open, refused, rejected,
};
use super::*;
use crate::general_part1_fixture::SyntheticBand::{self as Tree, Across, Coded, Down, Joint};
use crate::general_part1_fixture::{
    SyntheticComponent, SyntheticPacketHeaders, SyntheticPoc, SyntheticQuantisation, SyntheticRoi,
    SyntheticSpec, SyntheticTileOverride, encode, reduced_reference, synthetic_component,
};
use crate::part2_fixture::{self as fixture, Headers, cod, join, with_dc_offsets};
use crate::part2_fixture::{COD, Offsets, dco, nlt, with_point_transforms};
use crate::{GeneralPart1Request, ProgressionOrder, ReferenceGridRect};

const DFS_CODE: u16 = 0xff72;
const ADS_CODE: u16 = 0xff73;

/// Pack two-bit elements from the high bits of each byte down.
fn packed(elements: &[u8]) -> Vec<u8> {
    let mut bytes = vec![0; elements.len().div_ceil(4)];
    for (at, element) in elements.iter().enumerate() {
        bytes[at / 4] |= element << (6 - 2 * (at % 4));
    }
    bytes
}

pub(crate) fn dfs(index: u8, splits: &[u8]) -> (u16, Vec<u8>) {
    let payload = [&[index, splits.len() as u8][..], &packed(splits)].concat();
    (DFS_CODE, payload)
}

pub(crate) fn ads(index: u8, depths: &[u8], splits: &[u8]) -> (u16, Vec<u8>) {
    let mut payload = vec![index, depths.len() as u8];
    payload.extend(packed(depths));
    payload.push(splits.len() as u8);
    payload.extend(packed(splits));
    (ADS_CODE, payload)
}

/// The structure of the strings d_R, d_theta and d_S.
pub(crate) fn structure(splits: &[u8], strings: Option<(&[u8], &[u8])>) -> Result<Decomposition> {
    let sub_levels = strings.map(|(depths, splits)| SubLevels {
        depths: depths.to_vec(),
        splits: splits.to_vec(),
    });
    let structure = Structure {
        levels: Levels::Downsampled(splits),
        sub_levels: sub_levels.as_ref(),
    };
    let built = structure.build()?;
    assert_eq!(structure.subband_count()?, built.bands().len());
    assert_eq!(structure.reducible_levels(), built.reducible_levels());
    Ok(built)
}

/// Three levels, split across, both ways and down, with sub-bands of every
/// kind in the second.
const SPLITS: [u8; 3] = [2, 1, 3];
const DEPTHS: [u8; 3] = [2, 3, 1];
/// The first level's HX splits both ways. In the second HH stands, LH splits
/// down and its XH across, and HL splits across and its LX both ways. The
/// third has one sub-level, which takes no element.
const STRUCTURE: [u8; 8] = [1, 0, 3, 2, 0, 2, 0, 1];

/// [`STRUCTURE`] as the encoder takes it.
fn tree() -> Vec<Tree> {
    let quarters = || Joint(vec![Coded; 4]);
    vec![
        Across(vec![quarters()]),
        Joint(vec![
            Across(vec![quarters(), Coded]),
            Down(vec![Coded, Across(vec![Coded, Coded])]),
            Coded,
        ]),
        Down(vec![Coded]),
    ]
}

/// The levels of [`tree`] without an ADS marker segment.
fn first_splits() -> Vec<Tree> {
    vec![
        Across(vec![Coded]),
        Joint(vec![Coded; 3]),
        Down(vec![Coded]),
    ]
}

/// The bounds, layout, depths, gain and levels of each sub-band of a
/// tile-component from (5, 3) to (42, 30), worked by hand.
///
/// The low part of a split starts and ends at the halves rounded up, and the
/// high part at the halves rounded down. Level 1 leaves LX, 3 to 21 across,
/// and splits HX, 2 to 21 across, which lies right of the 18 columns of LX.
/// Level 2 leaves 2 to 11 by 2 to 15 of it, 9 by 13 samples, and level 3 the
/// rows 1 to 8 of that, 7 of them.
#[test]
fn sub_bands_have_the_geometry_worked_by_hand() {
    use PacketSubbandKind::{HighHigh, HighLow, LowHigh, LowLow};
    let built = structure(&SPLITS, Some((&DEPTHS, &STRUCTURE))).unwrap();
    let tile_component = Part1GridRect {
        x0: 5,
        y0: 3,
        x1: 42,
        y1: 30,
    };
    let bounds = |resolution: u8| {
        let (x, y) = built.depths(built.levels.len() as u8 - resolution);
        Part1GridRect {
            x0: tile_component.x0.div_ceil(1 << x),
            y0: tile_component.y0.div_ceil(1 << y),
            x1: tile_component.x1.div_ceil(1 << x),
            y1: tile_component.y1.div_ceil(1 << y),
        }
    };
    let bands = built
        .bands()
        .iter()
        .map(|band| {
            let (rect, x, y) = band.path.project(bounds(band.resolution));
            (
                band.resolution,
                [rect.x0, rect.y0, rect.x1, rect.y1],
                (x, y),
                band.path.depths(),
                band.kind(),
                band.log2_gain(),
                band.half_levels,
            )
        })
        .collect::<Vec<_>>();
    let expected = [
        (0, [2, 1, 11, 8], (0, 0), (0, 0), LowLow, 0, 4),
        // XH of level 3.
        (1, [2, 1, 11, 7], (0, 7), (0, 1), LowHigh, 1, 4),
        // HL of level 2: the parts of LX, then HX.
        (2, [1, 1, 3, 8], (9, 0), (3, 2), HighLow, 1, 6),
        (2, [0, 1, 2, 8], (11, 0), (3, 2), HighLow, 2, 6),
        (2, [1, 1, 3, 7], (9, 7), (3, 2), HighLow, 2, 6),
        (2, [0, 1, 2, 7], (11, 7), (3, 2), HighLow, 3, 6),
        (2, [0, 2, 5, 15], (13, 0), (2, 1), HighLow, 2, 4),
        // LH of level 2: XL, then the parts of XH.
        (2, [2, 1, 11, 8], (0, 13), (1, 2), LowHigh, 1, 4),
        (2, [1, 0, 6, 7], (0, 20), (2, 2), LowHigh, 2, 5),
        (2, [1, 0, 5, 7], (5, 20), (2, 2), LowHigh, 3, 5),
        (2, [1, 1, 10, 15], (9, 13), (1, 1), HighHigh, 2, 3),
        // HX of level 1.
        (3, [1, 2, 11, 15], (18, 0), (2, 1), HighLow, 1, 3),
        (3, [1, 2, 10, 15], (28, 0), (2, 1), HighLow, 2, 3),
        (3, [1, 1, 11, 15], (18, 13), (2, 1), HighLow, 2, 3),
        (3, [1, 1, 10, 15], (28, 13), (2, 1), HighLow, 3, 3),
    ];
    assert_eq!(bands, expected);
    assert_eq!(
        [0, 1, 2, 3].map(|resolution| (
            built.bands_of(resolution).0,
            built.bands_of(resolution).1.len()
        )),
        [(0, 1), (1, 1), (2, 9), (11, 4)]
    );
}

/// The structure of [`tree`], with 15 sub-bands.
pub(crate) fn three_levels() -> Arc<Decomposition> {
    Arc::new(structure(&SPLITS, Some((&DEPTHS, &STRUCTURE))).unwrap())
}

/// The path of each sub-band of `built`, with its resolution level.
fn places(built: &Decomposition) -> Vec<(u8, Path)> {
    built
        .bands()
        .iter()
        .map(|band| (band.resolution, band.path))
        .collect()
}

/// A string that ends with a level starts again at the first element of that
/// level, which gives the later levels its structure.
#[test]
fn a_structure_that_ends_with_a_level_repeats_that_level() {
    // The first level codes its three bands whole. The second splits HH both
    // ways and HL across.
    let short: &[u8] = &[0, 0, 0, 1, 0, 2];
    let long: &[u8] = &[0, 0, 0, 1, 0, 2, 1, 0, 2, 1, 0, 2];
    let repeated = structure(&[1; 4], Some((&[2], short))).unwrap();
    let whole = structure(&[1; 4], Some((&[2, 2, 2, 2, 0, 0], long))).unwrap();
    assert_eq!(repeated, whole);
    // LL, then HL as two, LH, and HH as four in each of three levels, then
    // the three of the first.
    assert_eq!(repeated.bands().len(), 1 + 3 * 7 + 3);
    let per_level = [1, 2, 3, 4].map(|resolution| repeated.bands_of(resolution).1.len());
    assert_eq!(per_level, [7, 7, 7, 3]);
    // One element serves every band of the only direction.
    let one = structure(&[2, 3, 2], Some((&[2], &[3]))).unwrap();
    assert_eq!(one.bands().len(), 1 + 3 * 2);
}

/// Without elements every split is joint, to the depth of the level.
#[test]
fn an_empty_structure_splits_every_band_to_the_full_depth() {
    for (depths, count) in [(&[1][..], 3), (&[2], 12), (&[3], 48), (&[], 3)] {
        let built = structure(&[1, 1], Some((depths, &[]))).unwrap();
        assert_eq!(built.bands().len(), 1 + 2 * count);
    }
    let built = structure(&[2, 3], Some((&[3, 2], &[]))).unwrap();
    // HX into sixteen, and XH into four.
    assert_eq!(built.bands_of(2).1.len(), 16);
    assert_eq!(built.bands_of(1).1.len(), 4);
    let deepest = structure(&[1; 32], Some((&[3], &[]))).unwrap();
    assert_eq!(deepest.bands().len(), 1537);
    assert_eq!(deepest.bands_of(1).1.last().unwrap().log2_gain(), 6);
}

#[test]
fn strings_that_do_not_fit_the_levels_are_rejected() {
    let message = |splits: &[u8], strings| match structure(splits, strings) {
        Err(CodestreamError::InvalidMarker { message, .. }) => message,
        other => panic!("{other:?}"),
    };
    // The third band of the only level has no element.
    assert!(message(&[1], Some((&[2], &[0, 0]))).contains("ends inside"));
    assert!(message(&[1, 1], Some((&[2], &[0, 0, 0, 1]))).contains("ends inside"));
    assert!(message(&[1], Some((&[2], &[0, 0, 0, 0]))).contains("more elements"));
    assert!(message(&[1], Some((&[1], &[0]))).contains("more elements"));
    assert!(message(&[1, 0], None).contains("selects no split"));
    assert!(matches!(
        structure(&[1, 1], Some((&[1, 0], &[]))),
        Err(CodestreamError::Unsupported { .. })
    ));
}

/// Equation E-5 with n_b of whole levels: the exponent falls by one for each
/// level between a sub-band and the lowest.
#[test]
fn derived_steps_follow_the_depth_of_each_band() {
    let exponents = |built: &Decomposition| {
        built
            .derived_exponents(10)
            .map(|exponent| built.bands().iter().map(exponent).collect::<Vec<_>>())
    };
    // Level 1 splits its HL both ways, and so is one level deeper there.
    let built = structure(&[1, 1], Some((&[2, 1], &[0, 0, 1]))).unwrap();
    assert_eq!(
        exponents(&built),
        Ok(vec![10, 10, 10, 10, 10, 10, 10, 10, 9, 9])
    );
    let built = structure(&[1, 1], None).unwrap();
    assert_eq!(exponents(&built), Ok(vec![10, 10, 10, 10, 9, 9, 9]));
    // A level that splits one way, and a band split one way.
    assert_eq!(
        exponents(&structure(&[2, 2], None).unwrap()),
        Err("derived quantisation is not defined where a decomposition level splits one direction")
    );
    let built = structure(&[1], Some((&[2], &[0, 2, 0]))).unwrap();
    let message = exponents(&built).unwrap_err();
    assert!(message.contains("an odd number of sub-levels split"));
}

/// An image of three components whose spec `change` completes.
pub(crate) fn image(
    (width, height): (u32, u32),
    bits: u8,
    change: impl Fn(&mut SyntheticSpec),
) -> (SyntheticSpec, Vec<SyntheticComponent>) {
    let mut spec = SyntheticSpec::new(width, height);
    change(&mut spec);
    let components = (0..3)
        .map(|index| {
            let (across, down) = spec.sampling.get(index).copied().unwrap_or((1, 1));
            let side = |origin: u32, length: u32, separation: u8| {
                let separation = u32::from(separation);
                (origin + length).div_ceil(separation) - origin.div_ceil(separation)
            };
            synthetic_component(
                bits,
                index == 1,
                side(spec.image_origin.0, width, across),
                side(spec.image_origin.1, height, down),
                70 + index as u32,
            )
        })
        .collect();
    (spec, components)
}

/// Give the first tile [`STRUCTURE`] through an ADS marker segment of its
/// header, over the DFS marker segment that the main header names.
fn structured(spec: &mut SyntheticSpec) {
    spec.decomposition_segments = vec![dfs(1, &SPLITS)];
    spec.decompose(0x81, first_splits());
    let mut coding = spec.clone();
    coding.decomposition_segments = vec![ads(2, &DEPTHS, &STRUCTURE)];
    coding.decompose(0x82, tree());
    let mut tile = SyntheticTileOverride::new(0, coding);
    tile.cod = true;
    tile.qcd = true;
    spec.tile_overrides = vec![tile];
}

/// The samples of `rect` in a plane `width` samples wide.
fn cropped(plane: &[i64], width: usize, [x0, y0, x1, y1]: [usize; 4]) -> Vec<i64> {
    (y0..y1)
        .flat_map(|y| plane[y * width + x0..y * width + x1].to_vec())
        .collect()
}

#[track_caller]
pub(crate) fn assert_decodes(
    spec: &SyntheticSpec,
    components: &[SyntheticComponent],
    context: &str,
) {
    let input = encode(spec, components);
    assert_eq!(input[6] & 0x80, 0x80, "{context}");
    let decoded = decode(&input);
    let codings = spec.tile_overrides.iter().map(|tile| &tile.coding);
    let codings = codings.chain(spec.component_coding.iter().map(|(_, coding)| coding));
    let irreversible = codings.chain([spec]).any(|coding| coding.irreversible);
    let tolerance = i64::from(irreversible);
    for (coded, decoded) in components.iter().zip(&decoded) {
        assert_eq!(coded.samples.len(), decoded.len());
        for (at, (sample, decoded)) in coded.samples.iter().zip(decoded).enumerate() {
            assert!(
                (sample - decoded).abs() <= tolerance,
                "{context}: {at}: {sample} {decoded}"
            );
        }
    }
    let threaded = decode_request(&input, GeneralPart1Request::default(), 3).unwrap();
    assert_eq!(threaded, decoded, "{context}");
    // A region at an odd offset holds the samples of the whole image.
    let (left, top) = spec.image_origin;
    let (width, height) = (spec.width, spec.height);
    if width > 8 && height > 8 && spec.sampling.is_empty() {
        let request = GeneralPart1Request {
            components: Some(&[2, 0]),
            region: Some(
                ReferenceGridRect::new(left + 3, top + 5, left + width - 2, top + height - 3)
                    .unwrap(),
            ),
            ..GeneralPart1Request::default()
        };
        let part = decode_request(&input, request, 1).unwrap();
        let rect = [3, 5, width as usize - 2, height as usize - 3];
        for (part, index) in part.iter().zip([2, 0]) {
            assert_eq!(
                *part,
                cropped(&decoded[index], width as usize, rect),
                "{context}"
            );
        }
    }
}

/// Both transforms and block coders reproduce the samples coded, in every
/// packet order, with precincts, tiles at odd origins and wide samples.
#[test]
fn images_decode_to_the_samples_that_were_coded() {
    type Change = fn(&mut SyntheticSpec);
    let changes: [(&str, Change); 15] = [
        ("plain", |_| {}),
        ("rlcp", |spec| spec.progression = ProgressionOrder::Rlcp),
        ("rpcl", |spec| spec.progression = ProgressionOrder::Rpcl),
        ("pcrl", |spec| spec.progression = ProgressionOrder::Pcrl),
        ("cprl", |spec| spec.progression = ProgressionOrder::Cprl),
        ("termination and causal contexts", |spec| {
            spec.code_block_style = 0x3c
        }),
        ("bypass", |spec| spec.code_block_style = 0x01),
        ("HT", |spec| spec.code_block_style = 0x40),
        ("mixed", |spec| {
            spec.code_block_style = 0xc0;
            spec.part15_population = 0xc000;
            spec.mixed_classic_blocks = true;
        }),
        ("component transform", |spec| {
            spec.component_transform = true
        }),
        ("subsampling", |spec| {
            spec.progression = ProgressionOrder::Pcrl;
            spec.sampling = vec![(1, 1), (2, 1), (1, 2)];
        }),
        ("markers", |spec| {
            spec.sop = true;
            spec.eph = true;
            spec.tile_parts = 3;
        }),
        ("packed headers", |spec| {
            spec.packet_headers = SyntheticPacketHeaders::Ppm;
        }),
        ("steps for each component", |spec| spec.component_qcc = true),
        ("precincts of the image", |spec| spec.precincts = None),
    ];
    for irreversible in [false, true] {
        for bits in [8, 15] {
            for (name, change) in &changes {
                let (spec, components) = image((77, 59), bits, |spec| {
                    spec.image_origin = (5, 3);
                    spec.tile_size = Some((48, 64));
                    spec.irreversible = irreversible;
                    spec.layers = 2;
                    spec.code_block_exponents = (3, 3);
                    // The lowest resolution level first.
                    spec.precincts = Some(vec![(3, 4), (4, 5), (5, 4), (5, 5)]);
                    change(spec);
                    structured(spec);
                });
                let context = alloc::format!("{name}, {bits} bits, 9-7 {irreversible}");
                assert_decodes(&spec, &components, &context);
            }
        }
    }
}

/// A small generator of structures, to reach combinations that no case
/// above names.
struct Random(u32);

impl Random {
    fn below(&mut self, limit: u32) -> u32 {
        self.0 = self.0.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (self.0 >> 16) % limit
    }

    /// A band with `depth` further sub-levels at most.
    fn band(&mut self, depth: u8) -> Tree {
        if depth == 0 {
            return Coded;
        }
        let element = self.below(4) as u8;
        self.split(element, 0, depth)
    }

    /// A band split by `element`, whose parts from `first` on are listed.
    fn split(&mut self, element: u8, first: usize, depth: u8) -> Tree {
        let count = [0, 4, 2, 2][usize::from(element)] - first.min(usize::from(element));
        let parts = (0..count).map(|_| self.band(depth - 1)).collect();
        match element {
            0 => Coded,
            1 => Joint(parts),
            2 => Across(parts),
            _ => Down(parts),
        }
    }
}

/// Append the elements of `band`, `depth` sub-levels below the band of its
/// level, whose depth is `limit`: the highest part first.
fn elements(band: &Tree, depth: u8, limit: u8, output: &mut Vec<u8>) {
    let (element, parts) = match band {
        Coded => (0, &[][..]),
        Joint(parts) => (1, &parts[..]),
        Across(parts) => (2, &parts[..]),
        Down(parts) => (3, &parts[..]),
    };
    if depth > 0 && depth < limit {
        output.push(element);
    }
    for part in parts.iter().rev() {
        elements(part, depth + 1, limit, output);
    }
}

/// Structures of up to five levels, whose strings a writer that knows only
/// the trees gives.
#[test]
fn structures_drawn_at_random_decode() {
    let mut random = Random(0x1234_5678);
    for case in 0..48 {
        let levels = 1 + random.below(5) as usize;
        let depths = (0..levels)
            .map(|_| 1 + random.below(3) as u8)
            .collect::<Vec<_>>();
        let splits = (0..levels)
            .map(|_| 1 + random.below(3) as u8)
            .collect::<Vec<_>>();
        let trees = depths
            .iter()
            .zip(&splits)
            .map(|(depth, split)| random.split(*split, 1, *depth))
            .collect::<Vec<_>>();
        let mut strings = Vec::new();
        for (tree, depth) in trees.iter().zip(&depths) {
            elements(tree, 0, *depth, &mut strings);
        }
        let first = splits
            .iter()
            .map(|split| match split {
                1 => Joint(vec![Coded; 3]),
                2 => Across(vec![Coded]),
                _ => Down(vec![Coded]),
            })
            .collect::<Vec<_>>();
        let size = (20 + random.below(60), 20 + random.below(60));
        let (spec, components) = image(size, 8, |spec| {
            spec.image_origin = (case % 7, case % 5);
            spec.irreversible = case % 2 == 1;
            spec.code_block_style = if case % 3 == 0 { 0x40 } else { 0 };
            spec.code_block_exponents = (3, 2);
            spec.precincts = (case % 4 != 0).then(|| vec![(5, 4); levels + 1]);
            spec.progression = [
                ProgressionOrder::Lrcp,
                ProgressionOrder::Rpcl,
                ProgressionOrder::Pcrl,
                ProgressionOrder::Cprl,
            ][case as usize % 4];
            spec.decomposition_segments = vec![dfs(9, &splits)];
            spec.decompose(0x89, first.clone());
            let mut coding = spec.clone();
            coding.decomposition_segments = vec![ads(127, &depths, &strings)];
            coding.decompose(0xff, trees.clone());
            let mut tile = SyntheticTileOverride::new(0, coding);
            tile.cod = true;
            tile.qcd = true;
            spec.tile_overrides = vec![tile];
        });
        // A string without an element stands for full depth.
        if strings.is_empty() && depths.iter().any(|depth| *depth > 1) {
            continue;
        }
        let context = alloc::format!("{case}: {splits:?} {depths:?} {strings:?}");
        assert_decodes(&spec, &components, &context);
    }
}

#[test]
fn dfs_widths_decode_with_component_and_tile_styles() {
    for wide in [0, 1] {
        let (mut spec, components) = image((37, 27), 8, |spec| {
            spec.decomposition_segments = vec![dfs(1, &SPLITS), dfs(2, &[3])];
            spec.decomposition_segments[wide].1.insert(0, 0);
            spec.decompose(0x81, first_splits());
        });
        let mut second = spec.clone();
        second.decompose(0x82, vec![Down(vec![Coded])]);
        spec.component_coding = vec![(1, second)];
        assert_decodes(&spec, &components, "DFS in COD and COC");
    }

    let (mut spec, components) = image((37, 27), 8, structured);
    spec.decomposition_segments[0].1.insert(0, 0);
    assert_decodes(&spec, &components, "wide DFS with tile ADS");
}

#[test]
fn dfs_width_does_not_depend_on_which_style_is_named() {
    let named = |index: u8, splits: &[u8]| {
        Headers::new(0x8020)
            .main(COD, cod(0, 0, 0, 0x80 | index, 1))
            .main(fixture::QCD, [0x40, 64, 72])
            .main(DFS_CODE, join(&[0], &dfs(index, splits).1))
            .bytes()
    };
    assert!(open(&named(15, &[2])).is_ok());
    // Even a reference to index 5 cannot decide the width of this segment.
    assert_eq!(
        refused(&named(5, &[2])).0,
        crate::UnsupportedConstruct::Part2Capabilities
    );
    for splits in [&[][..], &[1; 33]] {
        assert!(rejected(&named(15, splits)).contains("between one and 32"));
    }
    assert!(rejected(&named(15, &[0])).contains("selects no split"));
}

/// A tile's COD takes the number of levels of each component from the main
/// header, and one that holds a number of levels, or none, leaves Annex F
/// or keeps the main header's decomposition.
#[test]
fn coding_styles_apply_in_the_order_of_part_1() {
    let quarters = || Joint(vec![Coded; 4]);
    for irreversible in [false, true] {
        let (mut spec, components) = image((60, 40), 8, |spec| {
            spec.tile_size = Some((20, 40));
            spec.irreversible = irreversible;
        });
        spec.decomposition_segments = vec![
            dfs(1, &SPLITS),
            dfs(2, &[1]),
            // Every band both ways to two sub-levels.
            ads(1, &[2], &[]),
        ];
        spec.decompose(0x81, first_splits());
        let mut second = spec.clone();
        second.decomposition = None;
        second.decomposition_levels = 1;
        spec.component_coding = vec![(1, second)];

        let mut coding = spec.clone();
        coding.component_coding = Vec::new();
        coding.decomposition_segments = Vec::new();
        coding.decompose(
            0x81,
            vec![
                Across(vec![quarters()]),
                Joint(vec![quarters(), quarters(), quarters()]),
                Down(vec![quarters()]),
            ],
        );
        coding.decomposition.as_mut().unwrap().components =
            vec![(1, vec![Joint(vec![quarters(), quarters(), quarters()])])];
        let mut tile = SyntheticTileOverride::new(0, coding.clone());
        tile.cod = true;
        tile.qcc = true;
        spec.tile_overrides.push(tile);
        // Two joint levels for every component of the next tile.
        coding.decomposition = None;
        coding.decomposition_levels = 2;
        let mut tile = SyntheticTileOverride::new(1, coding);
        tile.cod = true;
        tile.qcd = true;
        spec.tile_overrides.push(tile);
        assert_decodes(&spec, &components, "precedence");
    }
}

/// Packed headers may come before the progression changes of later tile-parts
/// that have no data (ISO/IEC 15444-1 A.6.6 and A.7.5), whether DFS alone or
/// ADS too gives the tile's structure.
#[test]
fn packed_headers_come_before_progression_changes_without_data() {
    for headers_first in [false, true] {
        for noise in 0..8 {
            let (mut spec, mut components) = image((60, 40), 8, |spec| {
                spec.tile_size = Some((30, 40));
                spec.layers = 2;
                spec.packet_headers = SyntheticPacketHeaders::Ppt;
                spec.ppt_in_first_tile_part = headers_first;
                structured(spec);
            });
            let mut plain = spec.clone();
            plain.tile_overrides = Vec::new();
            plain.decomposition_segments = Vec::new();
            spec.tile_overrides
                .push(SyntheticTileOverride::new(1, plain));
            // A tile-part for the packets of each component.
            for tile in &mut spec.tile_overrides {
                tile.poc_segments = (1..=3)
                    .map(|component_end| {
                        vec![SyntheticPoc {
                            resolution_start: 0,
                            component_start: 0,
                            layer_end: 2,
                            resolution_end: 4,
                            component_end,
                            progression: ProgressionOrder::Rlcp,
                        }]
                    })
                    .collect();
            }
            for (index, component) in components.iter_mut().enumerate() {
                if noise >> index & 1 == 0 {
                    // Mid-grey, whose packets have no data.
                    let grey = if component.signed { 0 } else { 128 };
                    component.samples.fill(grey);
                }
            }
            assert_decodes(&spec, &components, &alloc::format!("{noise:03b}"));
        }
    }
}

/// A tile's ADS marker segment replaces that of the main header with the
/// same index.
#[test]
fn an_ads_marker_segment_of_the_tile_comes_first() {
    let (spec, components) = image((40, 40), 8, |spec| {
        structured(spec);
        spec.decomposition_segments.push(ads(2, &[3], &[]));
    });
    assert_decodes(&spec, &components, "tile ADS");
}

/// Derived steps where every sub-band is a whole number of levels deep, and
/// the refusal where one is not.
#[test]
fn derived_steps_decode_or_are_refused_by_name() {
    let build = |splits: &[u8], levels: Vec<Tree>| {
        let (spec, components) = image((50, 30), 8, |spec| {
            spec.irreversible = true;
            spec.quantisation = SyntheticQuantisation::Derived;
            spec.decomposition_segments = vec![dfs(1, splits)];
            spec.decompose(0x81, levels.clone());
        });
        (encode(&spec, &components), spec, components)
    };
    let (_, mut spec, components) = build(&[1, 1], vec![Joint(vec![Coded; 3]); 2]);
    let mut coding = spec.clone();
    coding.decomposition_segments = vec![ads(1, &[2, 1], &[0, 0, 1])];
    coding.decompose(
        0x81,
        vec![
            Joint(vec![Joint(vec![Coded; 4]), Coded, Coded]),
            Joint(vec![Coded; 3]),
        ],
    );
    let mut tile = SyntheticTileOverride::new(0, coding);
    tile.cod = true;
    spec.tile_overrides = vec![tile];
    assert_decodes(&spec, &components, "derived steps");

    // Beside a component with the decomposition of Part 1 the same.
    let plain = SyntheticSpec {
        decomposition: None,
        decomposition_segments: Vec::new(),
        decomposition_levels: 3,
        tile_overrides: Vec::new(),
        ..spec.clone()
    };
    let mut expounded = plain.clone();
    expounded.quantisation = SyntheticQuantisation::Expounded;
    let mut mixed = spec.clone();
    mixed.tile_overrides = Vec::new();
    mixed.component_coding = vec![(1, plain), (2, expounded)];
    assert_decodes(&mixed, &components, "derived steps beside Part 1 levels");

    let (input, ..) = build(&[2, 3], vec![Across(vec![Coded]), Down(vec![Coded])]);
    let (_, message) = refused(&input);
    assert!(message.contains("derived"), "{message}");
}

/// Each joint level from the highest resolution level down halves an image
/// both ways, and a request that reaches another is refused.
#[test]
fn reductions_are_served_through_joint_levels() {
    for irreversible in [false, true] {
        let (mut spec, components) = image((61, 47), 8, |spec| {
            spec.image_origin = (3, 1);
            spec.irreversible = irreversible;
            spec.decomposition_segments = vec![dfs(1, &[1, 1, 2])];
            spec.decompose(
                0x81,
                vec![
                    Joint(vec![Coded; 3]),
                    Joint(vec![Coded; 3]),
                    Across(vec![Coded]),
                ],
            );
        });
        let mut coding = spec.clone();
        coding.decomposition_segments = vec![ads(1, &[2, 1], &[3, 2, 0])];
        coding.decompose(
            0x81,
            vec![
                Joint(vec![
                    Coded,
                    Across(vec![Coded, Coded]),
                    Down(vec![Coded, Coded]),
                ]),
                Joint(vec![Coded; 3]),
                Across(vec![Coded]),
            ],
        );
        let mut tile = SyntheticTileOverride::new(0, coding);
        tile.cod = true;
        tile.qcd = true;
        spec.tile_overrides = vec![tile];
        let input = encode(&spec, &components);
        let source = open(&input).unwrap();
        let levels = crate::general_part1_decomposition_levels(
            source.header_bytes(),
            source.codestream(),
            source.admission(),
            GeneralPart1Request::default(),
        );
        // The levels that a request can discard, and those that there are.
        assert_eq!(levels, Ok(2));
        let limit = crate::general_part1_reduction_limit(
            source.header_bytes(),
            source.codestream(),
            source.admission(),
            GeneralPart1Request::default(),
        )
        .unwrap();
        assert_eq!((limit.levels, limit.decomposition_levels), (2, 3));
        let mut plain = spec.clone();
        plain.decomposition = None;
        plain.tile_overrides = Vec::new();
        for discard_levels in 1..=2 {
            let request = GeneralPart1Request {
                discard_levels,
                ..GeneralPart1Request::default()
            };
            let decoded = decode_request(&input, request, 1).unwrap();
            let reference = reduced_reference(&plain, &components, discard_levels, false);
            for ((decoded, reference), component) in decoded.iter().zip(&reference).zip(&components)
            {
                assert_eq!(decoded.len(), reference.len());
                let (low, high) = if component.signed {
                    (-128.0, 127.0)
                } else {
                    (0.0, 255.0)
                };
                let shift = if component.signed { 0.0 } else { 128.0 };
                for (decoded, reference) in decoded.iter().zip(reference) {
                    let reference = (reference + shift).clamp(low, high);
                    let difference = (*decoded as f64 - reference).abs();
                    let tolerance = if irreversible { 1.0 } else { 0.0 };
                    assert!(difference <= tolerance, "{decoded} {reference}");
                }
            }
        }
        let request = GeneralPart1Request {
            discard_levels: 3,
            ..GeneralPart1Request::default()
        };
        match decode_request(&input, request, 1) {
            Err(CodestreamError::Unsupported { message, .. }) => {
                assert!(message.contains("unequally"), "{message}");
            }
            other => panic!("{other:?}"),
        }
    }
}

/// Quality layers, deadzone adjustments, the trellis, DC offsets and point
/// transforms take the sub-bands of an arbitrary decomposition as they take
/// others.
#[test]
fn other_extensions_combine_with_a_decomposition() {
    let coded = |change: fn(&mut SyntheticSpec)| {
        let (spec, components) = image((45, 38), 8, |spec| {
            spec.irreversible = true;
            change(spec);
            structured(spec);
        });
        assert_decodes(&spec, &components, "extension");
        encode(&spec, &components)
    };
    let trellis = coded(|spec| spec.trellis = true);
    assert_eq!(trellis[6..8], [0x80, 0x24]);
    let deadzones = coded(|spec| spec.deadzones = vec![700]);
    assert_eq!(deadzones[6..8], [0x80, 0x22]);
    // One for each of the tile's 15 sub-bands, far apart from the next.
    let (mut spec, components) = image((45, 38), 8, |spec| {
        spec.irreversible = true;
        structured(spec);
    });
    spec.tile_overrides[0].coding.deadzones = (0..15)
        .map(|band| band % 2 * 60_000 - 30_000)
        .map(|zone| zone as i16)
        .collect();
    assert_decodes(&spec, &components, "deadzones");

    let shifted = coded(|spec| {
        spec.irreversible = false;
        spec.rois.push(SyntheticRoi {
            tile: None,
            component: 1,
            shift: 17,
        });
    });
    assert_eq!(shifted[6..8], [0x80, 0x20]);

    let plain = coded(|spec| spec.irreversible = false);
    let whole = decode(&plain);
    let moved = with_dc_offsets(&plain, &[dco(Offsets::I16(&[148, 0, 128]))], &[]);
    let expected = whole[0].iter().map(|sample| (sample + 20).min(255));
    assert_eq!(decode(&moved)[0], expected.collect::<Vec<_>>());
    let table = nlt(Some(0), (8, false), NEGATIVE);
    let negative = with_point_transforms(&plain, &[table], &[]);
    let expected = whole[0].iter().map(|sample| 255 - sample);
    assert_eq!(decode(&negative)[0], expected.collect::<Vec<_>>());

    let layered = coded(|spec| spec.layers = 6);
    let error = |max_layers| {
        let request = GeneralPart1Request {
            max_layers: Some(max_layers),
            ..GeneralPart1Request::default()
        };
        let decoded = decode_request(&layered, request, 1).unwrap();
        let pairs = decoded[0].iter().zip(&whole[0]);
        pairs.map(|(a, b)| (a - b).pow(2)).sum::<i64>()
    };
    assert!(error(1) > error(4) && error(4) > error(6));
}

/// Images one sample wide or high, whose sub-bands are empty or hold one
/// sample at an odd or even coordinate.
#[test]
fn single_rows_and_columns_decode() {
    for (size, origin) in [
        ((1, 40), (0, 0)),
        ((1, 40), (1, 1)),
        ((40, 1), (3, 5)),
        ((40, 1), (2, 2)),
        ((1, 1), (7, 7)),
    ] {
        for irreversible in [false, true] {
            let (spec, components) = image(size, 8, |spec| {
                spec.image_origin = origin;
                spec.irreversible = irreversible;
                structured(spec);
            });
            assert_decodes(&spec, &components, "one line");
        }
    }
}

/// A style that names an undefined or misplaced index, or a structure that
/// does not fit, is invalid, and what Annex F leaves open is refused.
#[test]
fn headers_that_do_not_fit_are_rejected() {
    let plain = |count: usize| join(&[0x40, 64], &vec![72; count - 1]);
    let headers = |style: &[u8], splits: &[u8], count: usize| {
        Headers::new(0x8020)
            .main(COD, style)
            .main(fixture::QCD, plain(count))
            .main(DFS_CODE, dfs(1, splits).1)
    };
    let named = cod(0, 0, 0, 0x81, 1);
    let valid = headers(&named, &[1, 2], 5);
    assert!(open(&valid.bytes()).is_ok());
    let sized = |sizes: &[u8]| join(&cod(1, 0, 0, 0x81, 1), sizes);
    assert!(open(&headers(&sized(&[0x77; 3]), &[1, 2], 5).bytes()).is_ok());

    for (headers, expected) in [
        (headers(&named, &[1, 2], 4), "subband"),
        (headers(&cod(0, 0, 0, 0x82, 1), &[1, 2], 5), "index"),
        // One precinct size more and one less than the resolution levels.
        (headers(&sized(&[0x77; 4]), &[1, 2], 5), "precinct sizes"),
        (headers(&sized(&[0x77; 2]), &[1, 2], 5), "precinct sizes"),
        (headers(&named, &[], 1), "between one and 32"),
        (headers(&named, &[1; 33], 100), "between one and 32"),
        (headers(&named, &[1, 0], 4), "selects no split"),
    ] {
        let message = rejected(&headers.bytes());
        assert!(message.contains(expected), "{message}");
    }
    // Precincts of the size of a code-block, 64, in a level that leaves
    // their rows whole.
    let (_, message) = refused(&headers(&sized(&[0x77, 0x67, 0x77]), &[1, 2], 5).bytes());
    assert!(message.contains("leaves whole"), "{message}");

    let styled = |style: &[u8], depths: &[u8], splits: &[u8], count: usize| {
        valid
            .clone()
            .tile(ADS_CODE, ads(3, depths, splits).1)
            .tile(COD, style)
            .tile(fixture::QCD, plain(count))
            .bytes()
    };
    let with_tile = |depths: &[u8], splits: &[u8], count: usize| {
        styled(&cod(0, 0, 0, 0x83, 1), depths, splits, count)
    };
    // A precinct two samples high, which two sub-levels quarter.
    let low = |size: u8| join(&cod(1, 0, 0, 0x83, 1), &[0x77, 0x77, size]);
    assert!(open(&styled(&low(0x27), &[2, 1], &[0, 1, 1], 11)).is_ok());
    let message = rejected(&styled(&low(0x17), &[2, 1], &[0, 1, 1], 11));
    assert!(message.contains("less than the sub-levels"), "{message}");
    // Level 1 leaves its HH and splits the others both ways.
    assert!(open(&with_tile(&[2, 1], &[0, 1, 1], 11)).is_ok());
    assert!(rejected(&with_tile(&[2, 1], &[0, 1, 1], 10)).contains("subband"));
    assert!(rejected(&with_tile(&[2, 1], &[0, 1], 7)).contains("ends inside"));
    assert!(rejected(&with_tile(&[1], &[0], 5)).contains("more elements"));
    let (_, message) = refused(&with_tile(&[1, 0], &[], 5));
    assert!(message.contains("without sub-levels"), "{message}");
}

/// Only a tile-part header can name an ADS, so a main header can hold the
/// steps of a tile with more sub-bands than its own style gives.
#[test]
fn main_header_steps_serve_the_tile_with_the_most_sub_bands() {
    // Seven sub-bands of level 1 and four of level 2.
    let strings: (&[u8], &[u8]) = (&[2, 1], &[0, 0, 1]);
    let tile = |headers: Headers| {
        headers
            .tile(ADS_CODE, ads(3, strings.0, strings.1).1)
            .tile(COD, cod(0, 0, 0, 0x83, 1))
    };
    let main = |count: usize| {
        Headers::new(0x8020)
            .main(COD, cod(0, 0, 0, 0x81, 1))
            .main(fixture::QCD, join(&[0x40, 64], &vec![72; count - 1]))
            .main(DFS_CODE, dfs(1, &[1, 1]).1)
    };
    let with_qcc = |count: usize, qcc: usize| {
        let steps = join(&[1, 0x40, 64], &vec![72; qcc - 1]);
        main(count).main(fixture::QCC, steps)
    };
    assert!(open(&main(7).bytes()).is_ok());
    assert!(open(&tile(main(10)).bytes()).is_ok());
    assert!(open(&tile(with_qcc(10, 10)).bytes()).is_ok());
    // A last component with fewer sub-bands leaves the others to use them.
    let fewer = tile(main(10)).tile(fixture::COC, vec![2, 0, 0, 4, 4, 0, 1]);
    assert!(open(&fewer.bytes()).is_ok());
    for headers in [
        main(10),
        tile(main(11)),
        tile(with_qcc(10, 11)),
        with_qcc(7, 10),
        // The tile brings steps of its own.
        tile(main(10)).tile(fixture::QCD, join(&[0x40, 64], &[72; 9])),
    ] {
        let message = rejected(&headers.bytes());
        assert!(message.contains("more steps than any"), "{message}");
    }
    assert!(rejected(&main(6).bytes()).contains("per subband"));
    assert!(rejected(&tile(main(7)).bytes()).contains("does not provide"));

    for (irreversible, trellis, deadzone) in [
        (false, false, None),
        (true, false, None),
        (true, true, None),
        (true, false, Some(700)),
    ] {
        let (spec, components) = image((50, 30), 8, |spec| {
            spec.irreversible = irreversible;
            spec.trellis = trellis;
            spec.deadzones = deadzone.into_iter().collect();
            spec.decomposition_segments = vec![dfs(1, &[1, 1]), ads(3, strings.0, strings.1)];
            let joint = Joint(vec![Coded; 3]);
            let split = Joint(vec![Joint(vec![Coded; 4]), Coded, Coded]);
            spec.decompose(0x83, vec![split, joint.clone()]);
            let mut coding = spec.clone();
            coding.decomposition_segments.clear();
            spec.decompose(0x81, vec![joint; 2]);
            let mut tile = SyntheticTileOverride::new(0, coding);
            tile.cod = true;
            spec.tile_overrides = vec![tile];
        });
        assert_decodes(&spec, &components, "main steps");
    }
}

/// The structures of a codestream are counted against one bound, however many
/// components its few bytes give them to.
#[test]
fn sub_bands_are_counted_against_one_bound() {
    let depths = vec![3];
    let sub_levels = SubLevels {
        depths,
        splits: Vec::new(),
    };
    let splits = [1; 32];
    let structure = Structure {
        levels: Levels::Downsampled(&splits),
        sub_levels: Some(&sub_levels),
    };
    let counter = Counter::new(None);
    let fits = MAX_COUNTED_SUBBANDS / 1537;
    counter.remaining.set(1537 * 2 + 5);
    assert_eq!(counter.count(structure).unwrap(), 1537);
    assert_eq!(counter.count(structure).unwrap(), 1537);
    assert!(matches!(
        counter.count(structure),
        Err(CodestreamError::Unsupported { .. })
    ));
    assert!(fits > 1 << 14, "one structure for every component");
}

/// `tiles` tiles of `components` components without a coded sample. Every
/// component of a tile has one sample or none, and 1,537 sub-bands in 32
/// levels.
pub(crate) fn empty_tiles(tiles: u8, components: u16, ht: bool) -> Vec<u8> {
    let style = |index| {
        let mut style = cod(0, 0, 0, index, 1);
        style[8] = if ht { 0x40 } else { 0 };
        style
    };
    let mut headers = Headers::new(if ht { 0xc020 } else { 0x8020 });
    headers.components = vec![7; usize::from(components)];
    if ht {
        headers = headers.main(0xff50, [0, 2, 0, 0, 0x08, 9]);
    }
    let (dfs, ads) = (dfs(1, &[1; 32]), ads(3, &[3], &[]));
    let mut bytes = headers
        .main(COD, style(0x81))
        .main(fixture::QCD, join(&[0x40], &[72; 1537]))
        .main(dfs.0, dfs.1)
        .main(ads.0, ads.1)
        .tile(COD, style(0x83))
        .bytes();
    // A column of tiles of one sample in place of the image.
    let siz = 2;
    for (at, value) in [(6, 1), (10, u32::from(tiles)), (22, 1), (26, 1)] {
        bytes[siz + at..siz + at + 4].copy_from_slice(&value.to_be_bytes());
    }
    let sot = bytes
        .windows(4)
        .position(|marker| marker == [0xff, 0x90, 0, 10])
        .unwrap();
    // Every resolution level of the first tile has one packet.
    let mut tile_part = bytes[sot..bytes.len() - 3].to_vec();
    tile_part.extend(vec![0; 33 * usize::from(components)]);
    let length = tile_part.len() as u32;
    tile_part[6..10].copy_from_slice(&length.to_be_bytes());
    bytes.truncate(sot);
    for tile in 0..tiles {
        tile_part[5] = tile;
        bytes.extend(&tile_part);
    }
    bytes.extend([0xff, 0xd9]);
    bytes
}

/// The bound on a tile's packet state covers every sub-band: a tile that it
/// refuses would be within it with the sub-bands of Part 1.
#[test]
fn packet_state_is_bounded_by_the_sub_bands_of_the_structure() {
    let request = GeneralPart1Request {
        components: Some(&[1]),
        ..GeneralPart1Request::default()
    };
    for ht in [false, true] {
        for threads in [1, 2] {
            let decode =
                |components| decode_request(&empty_tiles(1, components, ht), request, threads);
            assert_eq!(decode(2).unwrap(), [[128]]);
            let refusal = decode(1 << 13).unwrap_err();
            assert!(
                matches!(
                    refusal,
                    CodestreamError::Unsupported { message, .. }
                        if message == "a tile's packet state is bounded to 2 GiB"
                ),
                "{refusal:?}"
            );
        }
    }
}

/// The walks that classify an HTJ2K codestream do not enter one with an
/// arbitrary decomposition, whether a tile uses it or only the main header
/// describes it, so its sub-bands cost them nothing.
#[test]
fn classification_leaves_the_packets_to_the_decode() {
    let mut style = cod(0, 0, 0, 0x81, 1);
    style[8] = 0x40;
    let main = Headers::new(0xc020)
        .main(0xff50, [0, 2, 0, 0, 0, 9])
        .main(COD, style)
        .main(DFS_CODE, dfs(1, &[1, 1]).1)
        .main(fixture::QCD, join(&[0x40], &[72; 7]));
    for input in [main.bytes(), empty_tiles(1, 1 << 13, true)] {
        let source = open(&input).unwrap();
        let parsed = source.codestream();
        crate::validate_part15_packet_signalling(&input, parsed).unwrap();
        assert!(!crate::is_htj2k_native_component_grid_profile(
            &input, parsed
        ));
        let (construct, _) =
            crate::htj2k_lossless_profile_unsupported_construct(&input, parsed).unwrap();
        assert_eq!(construct, crate::UnsupportedConstruct::Part2Capabilities);
    }

    // Packets with two HT sets, where Ccap^15 allows one. The walk finds them
    // until a DFS segment joins them, and the decode finds them then too.
    let mut input = crate::encode_htj2k_two_layer_multiple_set_test_fixture(true).unwrap();
    let parsed = crate::parse(&input).unwrap();
    assert!(crate::validate_part15_packet_signalling(&input, &parsed).is_err());
    input[6..8].copy_from_slice(&0xc020_u16.to_be_bytes());
    let qcd = input.windows(2).position(|two| two == [0xff, 0x5c]);
    input.splice(
        qcd.unwrap()..qcd.unwrap(),
        [0xff, 0x72, 0, 5, 1, 1, 0b0100_0000],
    );
    let source = open(&input).unwrap();
    crate::validate_part15_packet_signalling(&input, source.codestream()).unwrap();
    assert!(matches!(
        decode_request(&input, GeneralPart1Request::default(), 1),
        Err(CodestreamError::InvalidMarker {
            marker: Some(crate::Marker::Cap),
            ..
        })
    ));
}

/// Altered headers and packets decode or fail, within the time of a test.
#[test]
fn altered_codestreams_do_not_panic() {
    let (spec, components) = image((33, 29), 8, |spec| {
        spec.precincts = Some(vec![(4, 4), (4, 4), (5, 5), (5, 5)]);
        spec.code_block_exponents = (3, 3);
        structured(spec);
    });
    let input = encode(&spec, &components);
    let data = input
        .windows(2)
        .position(|pair| pair == [0xff, 0x93])
        .unwrap();
    let mut decoded = 0;
    for at in 2..data + 40 {
        for value in [0x00, 0x01, 0x42, 0x7f, 0x81, 0xff, input[at] ^ 1] {
            let mut altered = input.clone();
            altered[at] = value;
            // Sizes that the image can have make for slow requests.
            if (8..40).contains(&at) {
                let _ = open(&altered);
                continue;
            }
            decoded +=
                usize::from(decode_request(&altered, GeneralPart1Request::default(), 1).is_ok());
        }
    }
    assert!(decoded > 0);
    for length in 0..input.len() {
        let _ = decode_request(&input[..length], GeneralPart1Request::default(), 1);
    }
}
