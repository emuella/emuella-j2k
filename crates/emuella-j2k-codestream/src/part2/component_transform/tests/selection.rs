//! What a request makes of the plans.

use super::*;

/// The codestream components that the image component `output` reads in the
/// first tile.
fn coded(source: &GeneralPart1Source<SliceSource<'_>>, outputs: &[u16]) -> Vec<u16> {
    let transforms = source.admission().admitted_tiles().transforms.unwrap();
    let selections = transforms.select(outputs, [0].into_iter()).unwrap();
    selections.selection(0).unwrap().coded().to_vec()
}

/// One stage of one collection over components of one sample.
fn stage(collection: Collection<'_>, array: Option<Segment>) -> Vec<u8> {
    let mut segments = main(
        &vec![(8, true); collection.outputs.len()],
        &[(MCC, mcc(1, &[collection])), (MCO, mco(&[1]))],
    );
    segments.extend(array);
    with_selected_component_transforms(
        &constants(&vec![0; collection.inputs.len()]),
        6,
        &segments,
        &[],
    )
}

#[track_caller]
fn assert_coded(bytes: &[u8], expected: &[(&[u16], &[u16])]) {
    let source = open(bytes).unwrap();
    for (outputs, inputs) in expected {
        assert_eq!(coded(&source, outputs), *inputs, "{outputs:?}");
    }
}

#[test]
fn an_output_needs_only_the_components_that_reach_it() {
    // Each output of a matrix reads the inputs that its row weighs.
    let matrix = stage(
        Collection::irreversible(&[3, 2, 1, 0], &[0, 1, 2], 1, 0),
        Some(matrix(
            1,
            &[1.0, 0.0, 0.0, 2.0, 0.0, 0.0, 0.0, 0.0, 0.0, -3.0, 0.0, 0.0],
        )),
    );
    assert_coded(
        &matrix,
        &[
            (&[0], &[0, 3]),
            (&[1], &[]),
            (&[2], &[2]),
            (&[2, 0], &[0, 2, 3]),
        ],
    );

    // A dependency reads the components before it that its row weighs, and
    // those that they need: 0, 1 after 0, 2 after 1, and 3 after 0 alone.
    let all = [0, 1, 2, 3];
    let chain: &[(&[u16], &[u16])] = &[
        (&[0], &[0]),
        (&[1], &[0, 1]),
        (&[2], &[0, 1, 2]),
        (&[3], &[0, 3]),
    ];
    assert_coded(
        &stage(
            Collection::irreversible(&all, &all, 1, 0).dependency(),
            Some((
                MCT,
                mct(
                    DEPENDENCY,
                    1,
                    Elements::F32(&[1.0, 0.0, 2.0, 1.0, 0.0, 0.0]),
                ),
            )),
        ),
        chain,
    );
    // The divisors weigh nothing.
    assert_coded(
        &stage(
            Collection::reversible(&all, &all, 1, 0).dependency(),
            Some((
                MCT,
                mct(DEPENDENCY, 1, Elements::I16(&[1, 4, 0, 2, 4, 1, 0, 0, 4])),
            )),
        ),
        chain,
    );

    // Three reversible steps leave components alone and one adds half of
    // component 0 to component 2.
    let all = [0, 1, 2];
    assert_coded(
        &stage(
            Collection::reversible(&all, &all, 1, 0),
            Some(integers(1, &[1, 0, 2, 0, 1, 0, 1, 0, 0, 0, 0, 1])),
        ),
        &[(&[0], &[0]), (&[1], &[1]), (&[2], &[0, 2])],
    );

    // One 5-3 level over coordinates 0 to 7, whose even ones are inputs 0 to
    // 3: an even coordinate reads the odd ones beside it, and an odd one the
    // even ones beside it with theirs.
    let all = [0, 1, 2, 3, 4, 5, 6, 7];
    assert_coded(
        &stage(Collection::wavelet(&all, 1, 1, 0), None),
        &[
            (&[0], &[0, 4]),
            (&[1], &[0, 1, 4, 5]),
            (&[4], &[2, 5, 6]),
            (&[7], &[3, 6, 7]),
        ],
    );
    // The steps of the 9-7 kernel reach four coordinates to either side of
    // an odd one, and three of an even one.
    assert_coded(
        &stage(Collection::wavelet(&all, 0, 1, 0), None),
        &[(&[0], &[0, 1, 4, 5]), (&[7], &[2, 3, 5, 6, 7])],
    );
}

/// Eight components that a dependency within each half, then a 5-3 wavelet
/// over components 0 to 3, bring together, with a null component at the end.
fn staged(spec: &SyntheticSpec) -> (Vec<u8>, Vec<u8>) {
    let components = (0..8)
        .map(|index| {
            let (width, height) = spec.component_dimensions(index);
            // Room for what a reduction adds to a sample.
            SyntheticComponent {
                bits_per_sample: 12,
                ..synthetic_component(9, true, width, height, 90 + index as u32)
            }
        })
        .collect::<Vec<_>>();
    let coded = encode(spec, &components);
    let (low, high) = ([0, 1, 2, 3], [4, 5, 6, 7]);
    let segments = main(
        &[(14, true); 9],
        &[
            (
                MCC,
                mcc(
                    1,
                    &[
                        Collection::reversible(&low, &low, 1, 0).dependency(),
                        Collection::reversible(&high, &high, 1, 2).dependency(),
                    ],
                ),
            ),
            (
                MCC,
                mcc(
                    2,
                    &[
                        Collection::wavelet(&low, 1, 1, 0),
                        Collection::null(&high, &high),
                    ],
                ),
            ),
            (MCO, mco(&[1, 2])),
            (
                MCT,
                mct(DEPENDENCY, 1, Elements::I16(&[3, 2, 0, -5, 4, 1, 0, 7, 8])),
            ),
            offsets(2, &[5, 6, 7, 8]),
        ],
    );
    let bytes = with_selected_component_transforms(&coded, 6, &segments, &[]);
    (coded, bytes)
}

/// The image components of [`staged`] at one position.
fn staged_samples(samples: &[i64]) -> Vec<i64> {
    let depend = |samples: &[i64], offsets: [i64; 4]| {
        let first = samples[0] + offsets[0];
        let second = (3 * first + 1).div_euclid(2) + samples[1] + offsets[1];
        let third = (-5 * second + 2).div_euclid(4) + samples[2] + offsets[2];
        let fourth = (first + 7 * third + 4).div_euclid(8) + samples[3] + offsets[3];
        [first, second, third, fourth]
    };
    // Coordinates 0 and 2 are the low band, 1 and 3 the high one.
    let [low, next, high, last] = depend(&samples[..4], [0; 4]);
    let zero = low - (2 * high + 2).div_euclid(4);
    let two = next - (high + last + 2).div_euclid(4);
    let one = high + (zero + two).div_euclid(2);
    let three = last + (2 * two).div_euclid(2);
    [
        &[zero, one, two, three][..],
        &depend(&samples[4..], [5, 6, 7, 8]),
        &[0],
    ]
    .concat()
}

/// A request decodes the code-blocks of the components it needs and no more,
/// and returns what the codestream components of the same request give.
#[test]
fn requests_decode_only_the_components_they_need() {
    let mut spec = SyntheticSpec::new(61, 47);
    spec.decomposition_levels = 2;
    spec.image_origin = (3, 5);
    spec.tile_origin = (2, 1);
    spec.tile_size = Some((32, 24));
    let (coded, bytes) = staged(&spec);
    let source = open(&bytes).unwrap();
    let plain = open(&coded).unwrap();
    let siz = source.admission().image_siz().clone();
    let all = [0, 1, 2, 3, 4, 5, 6, 7, 8];
    let region = |x0, y0, x1, y1| Some(ReferenceGridRect::new(x0, y0, x1, y1).unwrap());
    for (outputs, inputs) in [
        (&all[..], &all[..8]),
        (&[0], &[0, 1, 2]),
        (&[3], &[0, 1, 2, 3]),
        (&[4], &[4]),
        (&[6, 4], &[4, 5, 6]),
        (&[8, 5], &[4, 5]),
        (&[8], &[]),
    ] {
        for (discard_levels, region) in [
            (0, None),
            (1, None),
            (0, region(30, 20, 50, 30)),
            (2, region(9, 9, 40, 40)),
        ] {
            let request = GeneralPart1Request {
                components: Some(outputs),
                discard_levels,
                region,
                ..Default::default()
            };
            for threads in [1, 3] {
                let control = GeneralPart1Control {
                    threads,
                    ..Default::default()
                };
                let (image, work) = source.decode_with_work(request, control).unwrap().unwrap();
                let whole = GeneralPart1Request {
                    components: None,
                    ..request
                };
                let planes = values(
                    &plain.admission().image_siz().clone(),
                    None,
                    &plain.decode(whole, control).unwrap().unwrap(),
                );
                let expected = positions(&planes)
                    .map(|samples| {
                        let samples = staged_samples(&samples);
                        outputs
                            .iter()
                            .map(|output| samples[usize::from(*output)])
                            .collect::<Vec<_>>()
                    })
                    .collect::<Vec<_>>();
                let decoded = values(&siz, Some(outputs), &image);
                assert!(positions(&decoded).eq(expected), "{request:?}");
                let blocks = if inputs.is_empty() {
                    0
                } else {
                    let request = GeneralPart1Request {
                        components: Some(inputs),
                        ..request
                    };
                    let decoded = plain.decode_with_work(request, control).unwrap().unwrap();
                    decoded.1.code_blocks_decoded
                };
                assert_eq!(work.code_blocks_decoded, blocks, "{request:?}");
            }
        }
    }
}

/// Tiles choose their transforms, so that each decodes components of its own.
#[test]
fn each_tile_decodes_what_its_own_transform_needs() {
    let mut spec = SyntheticSpec::new(8, 4);
    spec.tile_size = Some((4, 4));
    spec.decomposition_levels = 0;
    let coded = encode(
        &spec,
        &[10, 20, 30].map(|sample| SyntheticComponent {
            bits_per_sample: 8,
            signed: true,
            samples: vec![sample; 32],
        }),
    );
    let all = [0, 1, 2];
    let segments = main(
        &[(8, true); 3],
        &[
            (MCC, mcc(1, &[Collection::null(&[1, 2, 0], &all)])),
            (
                MCC,
                mcc(
                    2,
                    &[Collection::irreversible(&all, &all, 1, 0).dependency()],
                ),
            ),
            (MCO, mco(&[1])),
            (MCT, mct(DEPENDENCY, 1, Elements::F32(&[1.0, 1.0, 1.0]))),
        ],
    );
    for (order, sample, blocks) in [(&[2][..], 70, 4), (&[], 30, 2)] {
        let tiles = [(1, vec![(MCO, mco(order))])];
        let bytes = with_component_transforms(&coded, &segments, &tiles);
        let source = open(&bytes).unwrap();
        let request = GeneralPart1Request {
            components: Some(&[2]),
            ..Default::default()
        };
        let (image, work) = source
            .decode_with_work(request, GeneralPart1Control::default())
            .unwrap()
            .unwrap();
        let siz = source.admission().image_siz().clone();
        assert_eq!(
            values(&siz, Some(&[2]), &image)[0][..8],
            [10, 10, 10, 10, sample, sample, sample, sample]
        );
        assert_eq!(work.code_blocks_decoded, blocks);
    }
}

/// A tile grid whose last tiles would end beyond the 32-bit reference grid,
/// at 2³² + 6, had the image area not ended before them.
#[test]
fn a_tile_grid_may_pass_the_end_of_the_reference_grid() {
    const END: u32 = u32::MAX;
    let mut spec = SyntheticSpec::new(27, 28);
    spec.decomposition_levels = 1;
    spec.image_origin = (END - 27, END - 28);
    spec.tile_origin = (END - 41, END - 41);
    spec.tile_size = Some((16, 16));
    let (coded, bytes) = staged(&spec);
    let source = open(&bytes).unwrap();
    let siz = source.admission().image_siz().clone();
    let last = ReferenceGridRect::new(END - 9, END - 9, END, END).unwrap();
    for (components, discard_levels, region) in [
        (None, 0, None),
        (None, 1, None),
        (None, 0, Some(last)),
        (Some(&[2_u16, 6][..]), 0, None),
        (Some(&[7, 8]), 1, Some(last)),
    ] {
        let request = GeneralPart1Request {
            components,
            discard_levels,
            region,
            ..Default::default()
        };
        let planes = decode_request(
            &coded,
            GeneralPart1Request {
                components: None,
                ..request
            },
        )
        .unwrap();
        let expected = positions(&planes).map(|samples| {
            let samples = staged_samples(&samples);
            match components {
                Some(outputs) => outputs
                    .iter()
                    .map(|output| samples[usize::from(*output)])
                    .collect(),
                None => samples,
            }
        });
        let image = source
            .decode(request, GeneralPart1Control::default())
            .unwrap()
            .unwrap();
        assert!(
            positions(&values(&siz, components, &image)).eq(expected),
            "{request:?}"
        );
    }

    // Each tile alone.
    let tiles = crate::tile_regions(&crate::parse(&coded).unwrap()).unwrap();
    assert_eq!(tiles.len(), 9);
    let whole = decode(&bytes).unwrap();
    for tile in tiles {
        let region = ReferenceGridRect::from_origin_and_size(
            END - 27 + tile.x,
            END - 28 + tile.y,
            tile.width,
            tile.height,
        );
        let request = GeneralPart1Request {
            region: Some(region.unwrap()),
            ..Default::default()
        };
        let part = decode_request(&bytes, request).unwrap();
        let expected = whole.iter().map(|plane| {
            (tile.y..tile.y + tile.height)
                .flat_map(|y| (tile.x..tile.x + tile.width).map(move |x| (y * 27 + x) as usize))
                .map(|at| plane[at])
                .collect::<Vec<_>>()
        });
        assert!(expected.eq(part));
    }
}

/// What a request may cost counts every element and lifting step that its
/// outputs need, for each stage.
#[test]
fn the_cost_of_a_request_counts_the_steps_it_needs() {
    const COMPONENTS: usize = 64;
    const STAGES: usize = 255;
    let coded = constants(&[0; COMPONENTS]);
    let all = (0..COMPONENTS as u16).collect::<Vec<_>>();
    let pairs = COMPONENTS * (COMPONENTS - 1) / 2;
    for (collection, elements, steps) in [
        (
            Collection::irreversible(&all, &all, 1, 0).dependency(),
            pairs,
            pairs,
        ),
        (
            Collection::reversible(&all, &all, 1, 0).dependency(),
            pairs + COMPONENTS - 1,
            pairs,
        ),
        // Two neighbours of each coordinate at one level of 5-3, and four
        // steps of 9-7 for two coordinates.
        (Collection::wavelet(&all, 1, 1, 0), 1, 2 * COMPONENTS),
        (Collection::wavelet(&all, 0, 1, 0), 1, 4 * COMPONENTS),
    ] {
        let segments = main(
            &[(8, true); COMPONENTS],
            &[
                (MCC, mcc(1, &[collection])),
                (MCO, mco(&[1; STAGES])),
                (MCT, mct(DEPENDENCY, 1, Elements::I16(&vec![1; elements]))),
            ],
        );
        let bytes = with_selected_component_transforms(&coded, 6, &segments, &[]);
        let source = open(&bytes).unwrap();
        let transforms = source.admission().admitted_tiles().transforms.unwrap();
        let cost = |outputs: &[u16]| {
            let selections = transforms.select(outputs, [0].into_iter()).unwrap();
            let selection = selections.selection(0).unwrap();
            assert_eq!(
                3 * selection.operations((1, 1), 1),
                selection.operations((1, 1), 3)
            );
            selection.operations((1, 1), 1)
        };
        let whole = cost(&all);
        let steps = (STAGES * steps) as u64;
        assert!(
            (steps..=3 * steps).contains(&whole),
            "{whole} is not {steps}"
        );
        assert!(cost(&[0]) < whole);
    }
}
