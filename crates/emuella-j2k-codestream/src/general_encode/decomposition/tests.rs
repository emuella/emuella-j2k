//! Marker segments, sub-bands and refusals of `decomposition.rs`, against
//! values worked by hand from Annexes A, F and G of ISO/IEC 15444-2:2021. No
//! decomposition or kernel is one of the standard's examples. Round trips are
//! in `emuella-j2k-test-support`.

use alloc::vec;
use alloc::vec::Vec;
use core::sync::atomic::Ordering;

use super::GeneralEncodeSplit::{Both, Horizontal, None as Whole, Vertical};
use super::*;
use crate::general_encode::{
    GeneralEncodeBlockCoder, GeneralEncodeHtPasses, GeneralEncodeMarkers,
    GeneralEncodePart2Component, GeneralEncodeStep, encode_with_markers,
};

/// Three steps that leave the low-pass band alone on a constant.
const ROUNDED: GeneralEncodeKernel<'static> =
    GeneralEncodeKernel::Reversible(GeneralEncodeReversibleKernel::new(
        true,
        &[
            GeneralEncodeReversibleStep::new(2, 3, &[-3, 1]),
            GeneralEncodeReversibleStep::new(3, -1, &[2, 1]),
            GeneralEncodeReversibleStep::new(4, 5, &[1, -1]),
        ],
    ));
/// Two, by G.2.1.2 of a scale of 1 + 2 * 0.5 * (1 - 2 * 0.75) = 0.5.
const REAL: GeneralEncodeKernel<'static> = GeneralEncodeKernel::Irreversible(
    GeneralEncodeIrreversibleKernel::new(false, 0.5, &[&[-0.75], &[0.5]]),
);

fn step(exponent: u8) -> GeneralEncodeStep {
    GeneralEncodeStep::new(exponent, 0).unwrap()
}

fn plane(bits: u8) -> GeneralEncodeComponent<'static> {
    GeneralEncodeComponent::new(bits, true, &[0; 64], 16)
}

fn options(levels: u8) -> GeneralEncodeOptions {
    GeneralEncodeOptions::default().with_decomposition_levels(levels)
}

fn split<'a>(splits: &'a [GeneralEncodeSplit]) -> GeneralEncodePart2Component<'a> {
    GeneralEncodePart2Component::default()
        .with_decomposition(GeneralEncodeDecomposition::new(splits))
}

/// Encode 4 by 4 samples of zero in each of `components`.
fn encode(
    components: &[GeneralEncodeComponent<'_>],
    options: &GeneralEncodeOptions,
    own: &[GeneralEncodePart2Component<'_>],
) -> Result<Vec<u8>> {
    encode_with_markers(
        &GeneralEncodeImage::new(4, 4, components),
        options,
        &GeneralEncodeMarkers::default()
            .with_part2(GeneralEncodePart2::default().with_components(own)),
    )
}

/// The marker segments after SIZ up to the first SOT, and those after it up to
/// SOD, each with its marker.
fn segments(codestream: &[u8]) -> [Vec<&[u8]>; 2] {
    let mut lists = [Vec::new(), Vec::new()];
    let mut place = 2;
    let mut list = 0;
    loop {
        let marker = &codestream[place..place + 2];
        match marker {
            [0xff, 0x90] => list = 1,
            [0xff, 0x93] => break lists,
            _ => {}
        }
        let length = usize::from(u16::from_be_bytes([
            codestream[place + 2],
            codestream[place + 3],
        ]));
        if !matches!(marker, [0xff, 0x51 | 0x90]) {
            lists[list].push(&codestream[place..place + 2 + length]);
        }
        place += 2 + length;
    }
}

/// Every field of what four components say, one each with first splits, with
/// further splits, and with a kernel of either kind (Tables A.2, A.7, A.9 and
/// A.25 to A.32).
#[test]
fn segments_follow_annex_a() {
    let three = options(3).coding();
    let steps = [step(8), step(9), step(9), step(10)];
    let components = [
        plane(8).with_coding(&three),
        plane(8),
        plane(8),
        plane(8).with_quantization(GeneralEncodeQuantization::ScalarExpounded(&steps)),
    ];
    let none = GeneralEncodePart2Component::default();
    let own = [
        split(&[Horizontal, Both, Vertical]),
        none.with_decomposition(
            GeneralEncodeDecomposition::new(&[Both])
                .with_sub_levels(&[2], &[Both, Whole, Horizontal]),
        ),
        none.with_kernel(ROUNDED),
        none.with_kernel(REAL),
    ];
    let codestream = encode(&components, &options(1), &own).unwrap();
    // Part 2, with arbitrary decompositions and symmetric kernels.
    assert_eq!(codestream[6..8], [0x80, 0xa0]);
    let [main, tile] = segments(&codestream);
    let expected: [&[u8]; 12] = [
        // Component 0 has the levels of DFS 1.
        &[0xff, 0x52, 0, 12, 0, 0, 0, 1, 0, 0x81, 4, 4, 0, 1],
        // The eight sub-bands of component 1, with an exponent of the bits and
        // the logarithm of the gain, which is how many high-pass halvings each
        // has: 0; 1 and 2 from HL; 1 of LH; and 2, 3, 3 and 4 from HH.
        &[0xff, 0x5c, 0, 11, 0x40, 64, 72, 80, 72, 80, 88, 88, 96],
        // LL and LH, then HL, LH and HH, and then HL.
        &[0xff, 0x5d, 0, 10, 0, 0x40, 64, 72, 72, 72, 80, 72],
        // Component 1 has one level here, and ADS 1 in the tile. The next two
        // have ATK 2 and 3 for a transform.
        &[0xff, 0x53, 0, 9, 1, 0, 1, 4, 4, 0, 1],
        &[0xff, 0x53, 0, 9, 2, 0, 1, 4, 4, 0, 2],
        // The low-pass filter of component 2 takes no more than twice the
        // samples in either direction, so LL four times them and a little more
        // for rounding, which is three guard bits.
        &[0xff, 0x5d, 0, 8, 2, 0x60, 64, 72, 72, 80],
        &[0xff, 0x53, 0, 9, 3, 0, 1, 4, 4, 0, 3],
        // That of component 3 takes (0.25 + 0.75 + 1) / 0.5 = 4 times them, so
        // LL sixteen times, which is five.
        &[0xff, 0x5d, 0, 12, 3, 0xa2, 64, 0, 72, 0, 72, 0, 80, 0],
        // Three elements: 2, 1 and 3.
        &[0xff, 0x72, 0, 5, 1, 3, 0b10_01_11_00],
        // One depth of 2, and three elements: 1, 0 and 2.
        &[0xff, 0x73, 0, 7, 1, 1, 0b10_00_00_00, 3, 0b01_00_10_00],
        // Index 2, of 8 bits, whole samples, the last step on odd samples.
        &[
            0xff, 0x79, 0, 20, 0x78, 2, 3, 2, 3, 2, 0xfd, 1, 3, 0xff, 2, 2, 1, 4, 5, 2, 1, 0xff,
        ],
        // Index 3, of 32 bits. K is 1/2, and the steps -3/4 and 1/2.
        &[
            0xff, 0x79, 0, 19, 0x4a, 3, 0x3f, 0, 0, 0, 2, 1, 0xbf, 0x40, 0, 0, 1, 0x3f, 0, 0, 0,
        ],
    ];
    assert_eq!(main, expected);
    let expected: [&[u8]; 1] = [&[0xff, 0x53, 0, 9, 1, 0, 0x81, 4, 4, 0, 1]];
    assert_eq!(tile, expected);
}

/// Wider numbers, long strings, precincts and Part 15 beside them.
#[test]
fn longer_segments_follow_annex_a() {
    let steps: Vec<_> = (0..4).map(|_| step(9)).collect();
    let quantization = GeneralEncodeQuantization::ScalarExpounded(&steps);
    let none = GeneralEncodePart2Component::default();
    // A tenth has no end in binary. The gain is 1 - 0.2 * 0.8 = 0.84.
    let tenth = none.with_kernel(GeneralEncodeKernel::Irreversible(
        GeneralEncodeIrreversibleKernel::new(false, 0.84, &[&[-0.1], &[-0.1]]),
    ));
    let components = [plane(8).with_quantization(quantization)];
    let codestream = encode(&components, &options(1), &[tenth]).unwrap();
    assert_eq!(codestream[6..8], [0x80, 0x80]);
    let [main, _] = segments(&codestream);
    let mut expected = vec![0xff, 0x79, 0, 31, 0x4b, 2];
    expected.extend(0.84_f64.to_be_bytes());
    expected.push(2);
    for _ in 0..2 {
        expected.push(1);
        expected.extend((-0.1_f64).to_be_bytes());
    }
    assert_eq!(main.last(), Some(&expected.as_slice()));

    // One coefficient of 300 takes 16 bits for all, and for the residues.
    let steps = [GeneralEncodeReversibleStep::new(9, -2, &[300, -300])];
    let wide = GeneralEncodeKernel::Reversible(GeneralEncodeReversibleKernel::new(false, &steps));
    // Five levels, whose fifth element starts another byte.
    let splits = [Vertical, Both, Both, Both, Vertical];
    // The second level splits HH across and both parts of it, and HL down and
    // the lower part of it.
    let structure = [Horizontal, Both, Vertical, Whole, Vertical, Both, Whole];
    let own = [GeneralEncodePart2Component::default()
        .with_decomposition(
            GeneralEncodeDecomposition::new(&splits).with_sub_levels(&[1, 3, 3], &structure),
        )
        .with_kernel(wide)];
    let mut precincts = [(15, 15); 33];
    precincts[5] = (6, 7);
    let options = options(5)
        .with_precinct_exponents(precincts)
        .with_code_block_exponents(3, 4)
        .with_block_coder(GeneralEncodeBlockCoder::HighThroughput(
            GeneralEncodeHtPasses::Cleanup,
        ));
    let codestream = encode(&[plane(8)], &options, &own).unwrap();
    assert_eq!(codestream[6..8], [0xc0, 0xa0]);
    let [main, tile] = segments(&codestream);
    let expected: [&[u8]; 6] = [
        // Bit 11 of Ccap15: COD and COC are in a tile-part header too.
        &[0xff, 0x50, 0, 8, 0, 2, 0, 0, 0x08, main[0][9]],
        &[
            0xff, 0x52, 0, 18, 1, 0, 0, 1, 0, 0x81, 1, 2, 0x40, 2, 255, 255, 255, 255, 255, 0x76,
        ],
        main[2],
        &[0xff, 0x72, 0, 6, 1, 5, 0b11_01_01_01, 0b11_00_00_00],
        &[
            0xff,
            0x73,
            0,
            8,
            1,
            3,
            0b01_11_11_00,
            7,
            0b10_01_11_00,
            0b11_01_00_00,
        ],
        &[
            0xff, 0x79, 0, 13, 0x59, 2, 1, 9, 0xff, 0xfe, 2, 1, 44, 0xfe, 0xd4,
        ],
    ];
    assert_eq!(main, expected);
    let expected: [&[u8]; 1] = [&[
        0xff, 0x53, 0, 15, 0, 1, 0x81, 1, 2, 0x40, 2, 255, 255, 255, 255, 255, 0x76,
    ]];
    assert_eq!(tile, expected);
}

/// A decomposition that comes to that of Part 1 is coded as it, whatever its
/// strings.
#[test]
fn the_decomposition_of_part_1_is_not_named() {
    let coding = options(2);
    let plain = encode(&[plane(8)], &coding, &[]).unwrap();
    let whole = [Whole; 6];
    for (depths, structure) in [(&[][..], &[][..]), (&[1, 1], &[]), (&[2], &whole[..3])] {
        let own = [GeneralEncodePart2Component::default().with_decomposition(
            GeneralEncodeDecomposition::new(&[Both; 2]).with_sub_levels(depths, structure),
        )];
        assert!(!own[0].decomposition.unwrap().is_used());
        assert_eq!(encode(&[plane(8)], &coding, &own).unwrap(), plain);
    }
}

/// The gains and halvings of the sub-bands in the order of F.2.4 (page 75).
#[test]
fn sub_bands_follow_annex_f() {
    // The finest level splits across, its high-pass part both ways, and of that
    // LL down and LH both ways. The coarser one splits both ways, its LH both
    // ways again and its HH down.
    let decomposition = GeneralEncodeDecomposition::new(&[Horizontal, Both]).with_sub_levels(
        &[3, 2],
        &[
            // The high-pass part, and its parts from the last one back.
            Both, Whole, Both, Whole, Vertical, //
            // HH, LH and HL.
            Vertical, Both, Whole,
        ],
    );
    assert_eq!(
        decomposition.sub_band_gains().unwrap(),
        [0, 1, 1, 2, 2, 3, 2, 3, 1, 2, 2, 2, 3, 3, 4, 3]
    );
    let tree = Tree::new(&decomposition).unwrap();
    let mut bands = Vec::new();
    tree.each_band(&mut |band| bands.push(band));
    let halvings = |axis: Axis| (axis.finer, axis.own, axis.high);
    let found: Vec<_> = bands
        .iter()
        .map(|band| (band.resolution, halvings(band.across), halvings(band.down)))
        .collect();
    assert_eq!(
        found,
        [
            (0, (2, 0, 0), (1, 0, 0)),
            // HL, then LH split both ways and HH split down.
            (1, (1, 1, 1), (0, 1, 0)),
            (1, (1, 2, 0b00), (0, 2, 0b01)),
            (1, (1, 2, 0b10), (0, 2, 0b01)),
            (1, (1, 2, 0b00), (0, 2, 0b11)),
            (1, (1, 2, 0b10), (0, 2, 0b11)),
            (1, (1, 1, 1), (0, 2, 0b01)),
            (1, (1, 1, 1), (0, 2, 0b11)),
            // LL of the high-pass part split down.
            (2, (0, 2, 0b01), (0, 2, 0b00)),
            (2, (0, 2, 0b01), (0, 2, 0b10)),
            // Its HL whole, its LH split both ways, and its HH whole.
            (2, (0, 2, 0b11), (0, 1, 0)),
            (2, (0, 3, 0b001), (0, 2, 0b01)),
            (2, (0, 3, 0b101), (0, 2, 0b01)),
            (2, (0, 3, 0b001), (0, 2, 0b11)),
            (2, (0, 3, 0b101), (0, 2, 0b11)),
            (2, (0, 2, 0b11), (0, 1, 1)),
        ]
    );
    // The contexts are those of the first split.
    let orientations: Vec<_> = bands.iter().map(|band| band.orientation).collect();
    assert_eq!(orientations[..2], [Orientation::Ll, Orientation::Hl]);
    assert_eq!(orientations[2..6], [Orientation::Lh; 4]);
    assert_eq!(orientations[6..8], [Orientation::Hh; 2]);
    assert_eq!(orientations[8..], [Orientation::Hl; 8]);
    // A level after the string is used up repeats it.
    let once =
        GeneralEncodeDecomposition::new(&[Both; 3]).with_sub_levels(&[2], &[Both, Whole, Both]);
    let thrice = [Both, Whole, Both, Both, Whole, Both, Both, Whole, Both];
    let thrice = once.with_sub_levels(&[2, 2, 2], &thrice);
    assert_eq!(once.sub_band_gains(), thrice.sub_band_gains());
    assert_eq!(once.sub_band_gains().unwrap().len(), 1 + 3 * 9);
}

/// Like requests share a marker segment, and each kind has its own indices.
#[test]
fn like_requests_share_their_segments() {
    let none = GeneralEncodePart2Component::default();
    let splits = [Vertical];
    let deep = GeneralEncodeDecomposition::new(&splits).with_sub_levels(&[2], &[Both]);
    let own = [
        split(&splits),
        none.with_decomposition(deep).with_kernel(ROUNDED),
        none,
        split(&[Horizontal]),
        split(&splits).with_kernel(ROUNDED),
        none.with_decomposition(deep),
    ];
    let components = [plane(8); 6];
    let codestream = encode(&components, &options(1), &own).unwrap();
    let [main, tile] = segments(&codestream);
    let of = |list: &[&[u8]], marker: u8| -> Vec<Vec<u8>> {
        list.iter()
            .filter(|segment| segment[1] == marker)
            .map(|segment| segment.to_vec())
            .collect()
    };
    assert_eq!(
        of(&main, 0x72),
        [
            [0xff, 0x72, 0, 5, 1, 1, 0xc0],
            [0xff, 0x72, 0, 5, 2, 1, 0x80]
        ]
    );
    assert_eq!(of(&main, 0x73).len(), 1);
    assert_eq!(of(&main, 0x79).len(), 1);
    // The levels and the transform of each component after the first.
    let named = |list: &[&[u8]]| -> Vec<_> {
        of(list, 0x53)
            .iter()
            .map(|segment| (segment[4], segment[6], segment[10]))
            .collect()
    };
    assert_eq!(
        named(&main),
        [(1, 0x81, 2), (2, 1, 1), (3, 0x82, 1), (4, 0x81, 2)]
    );
    // Component 5 has the fields of COD there.
    assert_eq!(named(&tile), [(1, 0x81, 2), (5, 0x81, 1)]);

    // Sixteen lists of first splits are one too many, and 128 structures.
    let lists: Vec<Vec<_>> = (0..16_u8)
        .map(|index| {
            (0..4)
                .map(|bit| {
                    if index >> bit & 1 == 1 {
                        Vertical
                    } else {
                        Horizontal
                    }
                })
                .collect()
        })
        .collect();
    let own: Vec<_> = lists.iter().map(|splits| split(splits)).collect();
    let components = [plane(8); 128];
    assert!(encode(&components[..15], &options(4), &own[..15]).is_ok());
    assert_eq!(
        encode(&components[..16], &options(4), &own),
        Err(GeneralEncodeError::InvalidParameter {
            parameter: "decomposition",
            component: Some(15),
            message: "a codestream can describe 15 different lists of first splits",
        })
    );
    let kinds = [Whole, Vertical, Both, Horizontal];
    let lists: Vec<_> = (0..128_usize)
        .map(|index| {
            let kind = |place: usize| kinds[index >> (2 * place) & 3];
            // The last one is always split.
            [Both, kind(0), kind(1), kind(2), Both, kind(3)]
        })
        .collect();
    let own: Vec<_> = lists
        .iter()
        .map(|structure| {
            none.with_decomposition(
                GeneralEncodeDecomposition::new(&[Both; 2]).with_sub_levels(&[2], structure),
            )
        })
        .collect();
    assert!(encode(&components[..127], &options(2), &own[..127]).is_ok());
    assert_eq!(
        encode(&components, &options(2), &own),
        Err(GeneralEncodeError::InvalidParameter {
            parameter: "decomposition",
            component: Some(127),
            message: "a codestream can describe 127 different structures of sub-levels",
        })
    );
}

/// What has no form or no meaning is refused by name, before any sample is
/// read.
#[test]
fn what_annexes_f_and_g_do_not_allow_is_refused() {
    fn refusal(
        component: GeneralEncodeComponent<'_>,
        own: GeneralEncodePart2Component<'_>,
        options: &GeneralEncodeOptions,
    ) -> (&'static str, &'static str) {
        let own = [GeneralEncodePart2Component::default(), own];
        match encode(&[plane(8), component], options, &own) {
            Err(GeneralEncodeError::InvalidParameter {
                parameter,
                component: Some(1),
                message,
            }) => (parameter, message),
            other => panic!("{other:?}"),
        }
    }
    let splits = |splits: &[_], depths: &[u8], structure: &[_], levels| {
        let own = GeneralEncodePart2Component::default().with_decomposition(
            GeneralEncodeDecomposition::new(splits).with_sub_levels(depths, structure),
        );
        let (parameter, message) = refusal(plane(8), own, &options(levels));
        assert_eq!(parameter, "decomposition");
        message
    };
    let found = [
        splits(&[Both; 33], &[], &[], 3),
        splits(&[Both], &[1, 1], &[], 1),
        splits(&[Both], &[0], &[], 1),
        splits(&[Both], &[4], &[], 1),
        splits(&[Both], &[2], &[Whole; 256], 1),
        splits(&[Both, Whole], &[], &[], 2),
        splits(&[Both], &[2], &[Both, Whole], 1),
        splits(&[Both], &[1], &[Both], 1),
        splits(&[Both], &[2], &[Whole, Whole, Both, Both], 1),
        splits(&[Horizontal], &[], &[], 2),
    ];
    let expected = [
        "at most 32 decomposition levels are allowed",
        "there are more depths than decomposition levels",
        "a decomposition level splits one to three times",
        "a decomposition level splits one to three times",
        "a structure has at most 255 splits",
        "the first split of a decomposition level divides something",
        "the structure ends inside a decomposition level",
        "the structure has more splits than the decomposition levels use",
        "the structure has more splits than the decomposition levels use",
        "a decomposition has one first split for each of the component's decomposition levels",
    ];
    assert_eq!(found, expected);

    // Beside the coding of the component.
    let mut precincts = [(15, 15); 33];
    precincts[1] = (1, 9);
    let small = options(1).with_precinct_exponents(precincts);
    let deep = GeneralEncodeDecomposition::new(&[Both]).with_sub_levels(&[2], &[]);
    let deep = GeneralEncodePart2Component::default().with_decomposition(deep);
    let (parameter, message) = refusal(plane(8), deep, &small);
    assert_eq!(parameter, "decomposition");
    assert!(message.contains("below the depth"));
    precincts[1] = (9, 4);
    let same = options(1)
        .with_precinct_exponents(precincts)
        .with_code_block_exponents(6, 4);
    let (parameter, message) = refusal(plane(8), split(&[Horizontal]), &same);
    assert_eq!(parameter, "decomposition");
    assert!(message.contains("a code-block must be smaller"));
    precincts[1] = (9, 5);
    let larger = same.with_precinct_exponents(precincts);
    assert!(encode(&[plane(8)], &larger, &[split(&[Horizontal])]).is_ok());
    let derived = plane(8).with_quantization(GeneralEncodeQuantization::ScalarDerived(step(8)));
    let (parameter, message) = refusal(derived, split(&[Horizontal]), &options(1));
    assert_eq!(parameter, "decomposition");
    assert!(message.contains("a derived step"));
    // Horizontal and vertical halvings that only the lowest band shares.
    let uneven = split(&[Horizontal, Vertical]);
    assert!(
        refusal(derived, uneven, &options(2))
            .1
            .contains("a derived step")
    );
    // An exponent that a deeper sub-band takes past 31.
    let last = plane(8).with_quantization(GeneralEncodeQuantization::ScalarDerived(step(31)));
    let (parameter, _) = refusal(last, deep, &options(1));
    assert_eq!(parameter, "quantization");
}

/// A kernel must have a form, a finite size, and the low-pass gain that G.2.1
/// asks for.
#[test]
fn kernels_that_annex_g_does_not_allow_are_refused() {
    let steps = [step(9); 4];
    let refusal = |kernel: GeneralEncodeKernel<'_>| {
        let component = if kernel.is_reversible() {
            plane(8)
        } else {
            plane(8).with_quantization(GeneralEncodeQuantization::ScalarExpounded(&steps))
        };
        let own = GeneralEncodePart2Component::default().with_kernel(kernel);
        encode(&[component], &options(1), &[own]).map_or_else(
            |error| match error {
                GeneralEncodeError::InvalidParameter {
                    parameter: "kernel",
                    component: Some(0),
                    message,
                } => message,
                other => panic!("{other:?}"),
            },
            |_| "",
        )
    };
    let real = |starts_odd, scale, steps: &[&[f64]]| {
        refusal(GeneralEncodeKernel::Irreversible(
            GeneralEncodeIrreversibleKernel::new(starts_odd, scale, steps),
        ))
    };
    let rounded = |starts_odd, steps: &[GeneralEncodeReversibleStep<'_>]| {
        refusal(GeneralEncodeKernel::Reversible(
            GeneralEncodeReversibleKernel::new(starts_odd, steps),
        ))
    };
    assert_eq!(real(false, 1.0, &[]), "");
    assert_eq!(rounded(true, &[]), "");
    let zero = "the scale of a kernel must not be zero";
    assert_eq!(real(false, 0.0, &[]), zero);
    let finite = "every number of a kernel must be finite";
    for number in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        assert_eq!(real(false, number, &[]), finite);
        assert_eq!(real(false, 1.0, &[&[0.5], &[0.0, number]]), finite);
    }
    // 64 steps and coefficients, and one more.
    let many = [0.0; 64];
    assert_eq!(real(false, 1.0, &[&many[..63]]), "");
    let count = "a kernel may have 64 lifting steps and coefficients together";
    assert_eq!(real(false, 1.0, &[&many]), count);
    assert_eq!(real(false, 1.0, &[&[] as &[f64]; 64]), "");
    assert_eq!(real(false, 1.0, &[&[] as &[f64]; 65]), count);
    // Even samples come last: the gain is 1 + 2 * 0.5 * (1 - 2 * 0.75) = 0.5.
    // If odd ones do, it is 1 - 2 * 0.75 = -0.5 after the first step.
    let own: [&[f64]; 2] = [&[-0.75], &[0.5]];
    let gain = real(true, 0.5, &own);
    assert!(gain.contains("G.2.1"));
    assert_eq!(real(false, 0.5, &own), "");
    assert_eq!(real(false, 0.5 + 0.5 / 1025.0, &own), "");
    assert_eq!(real(false, 0.5 + 0.5 / 1000.0, &own), gain);
    assert_eq!(real(false, f64::MAX, &[&[f64::MAX], &[f64::MAX]]), gain);
    // The first step leaves nothing of a constant, so that the gain is one
    // whatever the second, f, takes of it. The inverse makes of a unit in the
    // high-pass band 1 - 1.75 f in its place, and to either side -f, -f / 2 and
    // 0.375 f, whose squares add up to 5.84375 f^2 - 3.5 f + 1. In HH, whose
    // coefficients cover four samples, that is squared: 2^42 is the most, for
    // an f of 599.
    let bounded =
        "the lifting steps and the scale of a kernel must not make numbers far beyond the samples";
    for (factor, expected) in [
        (599.0, ""),
        (600.0, bounded),
        (-598.0, ""),
        (-599.0, bounded),
        (1e100, bounded),
        (1e300, bounded),
        (-1e300, bounded),
    ] {
        assert_eq!(
            real(false, 1.0, &[&[-0.875, 0.375], &[factor]]),
            expected,
            "{factor}"
        );
    }
    // Nor do steps that cancel out hide one another.
    assert_eq!(
        real(false, 1.0, &[&[1e300, -1e300], &[1e300, -1e300]]),
        bounded
    );
    // K divides the high-pass band, and multiplies the low-pass one.
    let scaled = |scale: f64| real(false, scale, &[&[], &[(scale - 1.0) / 2.0]]);
    assert_eq!([1e3, 1e-3].map(scaled), [""; 2]);
    assert_eq!([1e9, -1e9, 1e-9].map(scaled), [bounded; 3]);
    let half = GeneralEncodeReversibleStep::new(3, 0, &[-7, 3]);
    let quarter = GeneralEncodeReversibleStep::new(5, 0, &[7, 1]);
    assert_eq!(rounded(false, &[half, quarter]), "");
    assert_eq!(rounded(true, &[half, quarter]), gain);
    assert_eq!(rounded(true, &[half, quarter, quarter]), "");
    // Reversible kernels have 1e-9 of leeway, for the check's own rounding.
    let nearly = GeneralEncodeReversibleStep::new(24, 0, &[1]);
    assert_eq!(rounded(false, &[nearly]), gain);
    let kinds = "a reversible kernel goes without quantisation, and an irreversible one with it";
    let own = [GeneralEncodePart2Component::default().with_kernel(REAL)];
    assert!(matches!(
        encode(&[plane(8)], &options(1), &own),
        Err(GeneralEncodeError::InvalidParameter { parameter: "kernel", message, .. })
            if message == kinds
    ));
}

/// Two kernels are one where their numbers have the same bits, in steps of the
/// same lengths.
#[test]
fn kernels_are_equal_when_their_bits_are() {
    let kernel =
        |steps: &'static [&'static [f64]]| GeneralEncodeIrreversibleKernel::new(false, 1.0, steps);
    assert_eq!(kernel(&[&[0.7, 0.2]]), kernel(&[&[0.7, 0.2]]));
    assert_ne!(kernel(&[&[0.7, 0.2]]), kernel(&[&[0.7], &[0.2]]));
    assert_ne!(kernel(&[&[0.0]]), kernel(&[&[-0.0]]));
    let nan: &[&[f64]] = &[&[f64::NAN]];
    assert_eq!(kernel(nan), kernel(nan));
}

/// Resolving the requests looks at the stop flag, between components and
/// while the sub-band weights are found.
#[test]
fn resolving_can_be_stopped() {
    let own = [split(&[Both, Horizontal]).with_kernel(ROUNDED); 3];
    let part2 = GeneralEncodePart2::default().with_components(&own);
    let components = [plane(8); 3];
    let image = GeneralEncodeImage::new(4, 4, &components);
    let mut stops = 0;
    loop {
        let execution = Execution::unlimited();
        execution.checks.store(stops, Ordering::Relaxed);
        match Shapes::new(&image, &options(2), &part2, &execution) {
            Err(error) => assert_eq!(error, GeneralEncodeError::Cancelled),
            Ok(_) => break,
        }
        stops += 1;
    }
    // One for each component, and one for each halving of either search.
    assert_eq!(stops, 3 + 33 * 7 + 14 * 5);
}
