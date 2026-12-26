// Project-authored general-path inputs and requests, shared through `include!`
// by the native fixture generator, the C ABI unit tests and the Python binding
// fixture generator. The native tests in `general.h` mirror `GENERAL_CASES` in
// the same order.

/// A synthetic raw codestream that only the general Part 1 path admits.
pub struct GeneralFixture {
    pub name: &'static str,
    pub bytes: Vec<u8>,
}

/// One general request: a window, a reduction, a component selection, a
/// layer limit, a component domain and a thread bound.
pub struct GeneralCase {
    pub region: Option<(u32, u32, u32, u32)>,
    pub tile: Option<(u32, u32)>,
    pub discard_levels: u8,
    pub components: &'static [u16],
    pub max_quality_layers: u16,
    pub codestream_domain: bool,
    pub max_threads: u32,
}

const WHOLE_IMAGE: GeneralCase = GeneralCase {
    region: None,
    tile: None,
    discard_levels: 0,
    components: &[],
    max_quality_layers: 0,
    codestream_domain: false,
    max_threads: 0,
};

pub const GENERAL_CASES: [GeneralCase; 5] = [
    WHOLE_IMAGE,
    GeneralCase {
        region: Some((2, 3, 11, 9)),
        discard_levels: 1,
        components: &[2, 0],
        max_quality_layers: 1,
        ..WHOLE_IMAGE
    },
    GeneralCase {
        tile: Some((1, 1)),
        components: &[1],
        ..WHOLE_IMAGE
    },
    GeneralCase {
        max_threads: 4,
        ..WHOLE_IMAGE
    },
    GeneralCase {
        components: &[0],
        codestream_domain: true,
        ..WHOLE_IMAGE
    },
];

impl GeneralCase {
    /// The facade request this case describes, built without the C ABI.
    pub fn options(&self) -> emuella_j2k::PartialDecodeOptions {
        let mut limits = emuella_j2k::DecodeLimits::default();
        if self.max_threads != 0 {
            limits = limits.with_max_threads(self.max_threads as usize);
        }
        emuella_j2k::PartialDecodeOptions::default()
            .with_region(
                self.region
                    .map(|(x, y, width, height)| emuella_j2k::Region {
                        x,
                        y,
                        width,
                        height,
                    }),
            )
            .with_tile(
                self.tile
                    .map(|(tile_x, tile_y)| emuella_j2k::TileSelection { tile_x, tile_y }),
            )
            .with_resolution(if self.discard_levels == 0 {
                emuella_j2k::ResolutionLevel::Full
            } else {
                emuella_j2k::ResolutionLevel::Reduced {
                    discard_levels: self.discard_levels,
                }
            })
            .with_components(if self.components.is_empty() {
                emuella_j2k::ComponentSelection::All
            } else {
                emuella_j2k::ComponentSelection::Indices(self.components.to_vec())
            })
            .with_max_quality_layers((self.max_quality_layers != 0).then_some(self.max_quality_layers))
            .with_component_domain(if self.codestream_domain {
                emuella_j2k::ComponentDomain::Codestream
            } else {
                emuella_j2k::ComponentDomain::Image
            })
            .with_limits(limits)
    }
}

/// A multi-tile Part 1 codestream with odd origins, subsampling, the
/// irreversible transforms, two layers, CPRL and 12- and 20-bit components.
fn general_part1_fixture() -> GeneralFixture {
    use emuella_j2k_codestream::general_part1_fixture::{SyntheticSpec, encode, synthetic_component};
    let mut spec = SyntheticSpec::new(37, 29);
    spec.image_origin = (3, 5);
    spec.tile_origin = (1, 2);
    spec.tile_size = Some((16, 12));
    spec.irreversible = true;
    spec.component_transform = true;
    spec.layers = 2;
    spec.progression = emuella_j2k_codestream::ProgressionOrder::Cprl;
    spec.sampling = vec![(2, 1), (2, 1), (2, 1), (1, 3)];
    let components = (0..4)
        .map(|index| {
            let (width, height) = spec.component_dimensions(index);
            let (bits, signed) = if index == 3 { (20, true) } else { (12, false) };
            synthetic_component(bits, signed, width, height, index as u32 + 1)
        })
        .collect::<Vec<_>>();
    GeneralFixture {
        name: "general-part1",
        bytes: encode(&spec, &components),
    }
}

/// An HTONLY HTJ2K codestream with tiles, precincts, SOP and EPH, PCRL, two
/// layers, the reversible component transform and 10-bit components.
fn general_ht_fixture() -> GeneralFixture {
    use emuella_j2k_codestream::general_part1_fixture::{SyntheticSpec, encode, synthetic_component};
    let mut spec = SyntheticSpec::new(23, 17);
    spec.code_block_style = 0x40;
    spec.tile_size = Some((8, 6));
    spec.layers = 2;
    spec.sop = true;
    spec.eph = true;
    spec.progression = emuella_j2k_codestream::ProgressionOrder::Pcrl;
    spec.precincts = Some(vec![(3, 3), (3, 3), (4, 4)]);
    spec.component_transform = true;
    let components = (0..3)
        .map(|index| {
            let (width, height) = spec.component_dimensions(index);
            synthetic_component(10, false, width, height, index as u32 + 11)
        })
        .collect::<Vec<_>>();
    GeneralFixture {
        name: "general-ht",
        bytes: encode(&spec, &components),
    }
}

/// A Part 2 codestream whose array-based component transform makes three
/// image components of two that are coded. It serves the cases of
/// [`GENERAL_CASES`] but the last, whose codestream component is refused. The
/// native fixture generator leaves it out.
#[allow(dead_code)]
pub fn component_transform_fixture() -> GeneralFixture {
    use emuella_j2k_codestream::general_part1_fixture::{SyntheticSpec, encode, synthetic_component};
    use emuella_j2k_codestream::part2_fixture::{
        CBD, Collection, DECORRELATION, Elements, MCC, MCO, MCT, OFFSET, cbd, mcc, mco, mct,
        with_component_transforms,
    };
    let mut spec = SyntheticSpec::new(37, 29);
    spec.tile_size = Some((16, 12));
    spec.layers = 2;
    let components = (0..2)
        .map(|index| synthetic_component(9, true, 37, 29, index + 21))
        .collect::<Vec<_>>();
    let matrix = [1.0, 0.5, 0.25, -1.0, 1.0, 1.0];
    let main = [
        (CBD, cbd(&[(8, false), (12, true), (10, false)])),
        (MCT, mct(DECORRELATION, 1, Elements::F64(&matrix))),
        (MCT, mct(OFFSET, 1, Elements::I16(&[128, 0, 512]))),
        (
            MCC,
            mcc(1, &[Collection::irreversible(&[0, 1], &[0, 1, 2], 1, 1)]),
        ),
        (MCO, mco(&[1])),
    ];
    GeneralFixture {
        name: "component-transform",
        bytes: with_component_transforms(&encode(&spec, &components), &main, &[]),
    }
}

/// A Part 2 codestream whose three components each take a non-linear point
/// transform: a gamma curve and a table that change the depth, and the
/// conversion to sign-magnitude. It serves the cases that
/// [`component_transform_fixture`] does.
#[allow(dead_code)]
pub fn point_transform_fixture() -> GeneralFixture {
    use emuella_j2k_codestream::general_part1_fixture::{SyntheticSpec, encode, synthetic_component};
    use emuella_j2k_codestream::part2_fixture::{NonLinearity, nlt, with_point_transforms};
    let mut spec = SyntheticSpec::new(37, 29);
    spec.tile_size = Some((16, 12));
    spec.layers = 2;
    let components = [(8, false), (12, true), (9, true)]
        .into_iter()
        .zip(31..)
        .map(|((bits, signed), seed)| synthetic_component(bits, signed, 37, 29, seed))
        .collect::<Vec<_>>();
    let gamma = NonLinearity::Gamma([0x2_0000, 0x4_0000, 0x1000, 0x1_1000, 0x1000]);
    let table = NonLinearity::LookUpTable(1 << 28, 3 << 30, 10, &[1000, 700, 30, 500]);
    let main = [
        nlt(Some(0), (12, false), gamma),
        nlt(Some(1), (8, true), table),
        nlt(None, (9, true), NonLinearity::SignMagnitude),
    ];
    GeneralFixture {
        name: "point-transform",
        bytes: with_point_transforms(&encode(&spec, &components), &main, &[]),
    }
}

/// A Part 2 codestream with variable DC offsets, adjusted deadzones and
/// precinct lengths. It serves the cases that [`component_transform_fixture`]
/// does.
#[allow(dead_code)]
pub fn offset_and_deadzone_fixture() -> GeneralFixture {
    use emuella_j2k_codestream::ProgressionOrder;
    use emuella_j2k_codestream::general_part1_fixture::{
        SyntheticPacketLengths, SyntheticSpec, encode, synthetic_component,
    };
    use emuella_j2k_codestream::part2_fixture::{
        Offsets, dco, with_dc_offsets, with_precinct_lengths,
    };
    let mut spec = SyntheticSpec::new(37, 29);
    spec.tile_size = Some((16, 12));
    spec.layers = 2;
    spec.irreversible = true;
    spec.deadzones = vec![20_000, -20_000, 9_000, 0, -32_768, 15_000, 32_767];
    spec.progression = ProgressionOrder::Rpcl;
    spec.packet_lengths = SyntheticPacketLengths::Plt;
    let components = [(8, false), (12, true), (9, true)]
        .into_iter()
        .zip(51..)
        .map(|((bits, signed), seed)| synthetic_component(bits, signed, 37, 29, seed))
        .collect::<Vec<_>>();
    let bytes = with_precinct_lengths(&encode(&spec, &components), 2, false);
    let main = [dco(Offsets::F32(&[100.25, -300.0, 17.5]))];
    GeneralFixture {
        name: "offset-and-deadzone",
        bytes: with_dc_offsets(&bytes, &main, &[]),
    }
}

/// A codestream whose only extension of Part 2 is precinct lengths, in the two
/// tile-parts of every tile. It serves the cases that
/// [`component_transform_fixture`] does.
#[allow(dead_code)]
pub fn precinct_length_fixture() -> GeneralFixture {
    use emuella_j2k_codestream::ProgressionOrder;
    use emuella_j2k_codestream::general_part1_fixture::{
        SyntheticPacketLengths, SyntheticSpec, encode, synthetic_component,
    };
    use emuella_j2k_codestream::part2_fixture::with_precinct_lengths_in_tile_parts;
    let mut spec = SyntheticSpec::new(37, 29);
    spec.tile_size = Some((16, 12));
    spec.precincts = Some(vec![(2, 2), (2, 2), (3, 3)]);
    spec.code_block_exponents = (2, 2);
    spec.layers = 2;
    spec.progression = ProgressionOrder::Pcrl;
    spec.packet_lengths = SyntheticPacketLengths::Plt;
    let components = [(8, false), (12, true), (9, true)]
        .into_iter()
        .zip(61..)
        .map(|((bits, signed), seed)| synthetic_component(bits, signed, 37, 29, seed))
        .collect::<Vec<_>>();
    GeneralFixture {
        name: "precinct-lengths",
        bytes: with_precinct_lengths_in_tile_parts(&encode(&spec, &components), 2),
    }
}

/// A Part 2 codestream with trellis coded quantisation. It serves the cases
/// that [`component_transform_fixture`] does, whose quality-layer limits leave
/// approximate reconstructions.
#[allow(dead_code)]
pub fn trellis_fixture() -> GeneralFixture {
    use emuella_j2k_codestream::general_part1_fixture::{
        SyntheticSpec, encode, synthetic_component,
    };
    let mut spec = SyntheticSpec::new(37, 29);
    spec.tile_size = Some((16, 12));
    spec.layers = 2;
    spec.irreversible = true;
    spec.trellis = true;
    let components = [(8, false), (12, true), (9, true)]
        .into_iter()
        .zip(71..)
        .map(|((bits, signed), seed)| synthetic_component(bits, signed, 37, 29, seed))
        .collect::<Vec<_>>();
    GeneralFixture {
        name: "trellis",
        bytes: encode(&spec, &components),
    }
}

pub fn general_fixtures() -> [GeneralFixture; 2] {
    [general_part1_fixture(), general_ht_fixture()]
}

/// Two tiles with two empty packets each. Remove the last packet, keep
/// Psot consistent and leave EOC intact. Discovery can still succeed.
#[allow(dead_code)]
pub fn write_missing_packets(directory: &std::path::Path) {
    use emuella_j2k::{
        DecodeOptions, J2kError, PartialDecodeOptions, SliceSource, SourceDecoder, decode,
        decode_shape,
    };
    use emuella_j2k_codestream::general_part1_fixture::{
        SyntheticSpec, encode, synthetic_component,
    };
    let mut spec = SyntheticSpec::new(8, 4);
    spec.tile_size = Some((4, 4));
    spec.decomposition_levels = 0;
    spec.layers = 2;
    let mut plane = synthetic_component(8, false, 8, 4, 1);
    plane.samples.fill(128);
    let mut bytes = encode(&spec, &[plane]);
    let options = DecodeOptions::default();
    decode(&bytes, &options).unwrap();
    let sot = bytes
        .windows(2)
        .rposition(|pair| pair == [0xff, 0x90])
        .unwrap();
    assert_eq!(&bytes[sot + 12..], &[0xff, 0x93, 0, 0, 0xff, 0xd9]);
    bytes.remove(sot + 15);
    bytes[sot + 6..sot + 10].copy_from_slice(&15_u32.to_be_bytes());
    decode_shape(&bytes, &options).unwrap();
    let source = SourceDecoder::open(SliceSource::new(&bytes)).unwrap();
    for result in [
        decode(&bytes, &options),
        source.decode(&PartialDecodeOptions::default()),
    ] {
        let Err(J2kError::InvalidInput {
            offset: None,
            message,
        }) = result
        else {
            panic!("expected invalid input, got {result:?}");
        };
        assert!(
            message.contains("missing packets") && message.contains("tile 1"),
            "{message}"
        );
        assert!(!message.contains("overflow"));
    }
    std::fs::write(directory.join("missing-packets.j2k"), &bytes).unwrap();
}

/// A Part 2 codestream with an arbitrary decomposition: DFS splits its second
/// level across alone, and in one tile ADS splits HL of the first down. It
/// serves the cases that [`component_transform_fixture`] does.
#[allow(dead_code)]
pub fn decomposition_fixture() -> GeneralFixture {
    use emuella_j2k_codestream::general_part1_fixture::SyntheticBand::{
        Across, Coded, Down, Joint,
    };
    use emuella_j2k_codestream::general_part1_fixture::{
        SyntheticSpec, SyntheticTileOverride, encode, synthetic_component,
    };
    use emuella_j2k_codestream::part2_fixture::{ADS, DFS};
    let mut spec = SyntheticSpec::new(37, 29);
    spec.tile_size = Some((16, 12));
    spec.layers = 2;
    // Two-bit elements: d_R is 1 and 2.
    spec.decomposition_segments = vec![(DFS, vec![1, 2, 0x60])];
    spec.decompose(0x81, vec![Joint(vec![Coded; 3]), Across(vec![Coded])]);
    let mut coding = spec.clone();
    // d_theta is 2 and 1, and d_S 0, 0 and 3.
    coding.decomposition_segments = vec![(ADS, vec![2, 2, 0x90, 3, 0x0c])];
    coding.decompose(
        0x82,
        vec![
            Joint(vec![Down(vec![Coded, Coded]), Coded, Coded]),
            Across(vec![Coded]),
        ],
    );
    let mut tile = SyntheticTileOverride::new(4, coding);
    tile.cod = true;
    tile.qcd = true;
    spec.tile_overrides = vec![tile];
    let components = [(8, false), (12, true), (9, true)]
        .into_iter()
        .zip(81..)
        .map(|((bits, signed), seed)| synthetic_component(bits, signed, 37, 29, seed))
        .collect::<Vec<_>>();
    GeneralFixture {
        name: "decomposition",
        bytes: encode(&spec, &components),
    }
}

/// A Part 2 codestream whose main COD names a reversible wavelet kernel of
/// ATK, and whose fifth tile names an irreversible one of its own. It serves
/// the cases that [`component_transform_fixture`] does.
#[allow(dead_code)]
pub fn kernel_fixture() -> GeneralFixture {
    use emuella_j2k_codestream::general_part1_fixture::{
        SyntheticKernel, SyntheticNumbers, SyntheticSpec, SyntheticStep, SyntheticTileOverride,
        encode, synthetic_component,
    };
    let step = |coefficients: &[f64], offset, exponent| SyntheticStep {
        coefficients: coefficients.to_vec(),
        offset,
        exponent,
    };
    let reversible = SyntheticKernel {
        index: 2,
        starts_odd: false,
        scale: None,
        steps: vec![step(&[-7.0, 3.0], 3.0, 3), step(&[3.0], 1.0, 2)],
    };
    let irreversible = SyntheticKernel {
        index: 3,
        starts_odd: true,
        scale: Some(1.25),
        steps: vec![step(&[0.25, -0.125], 0.0, 0), step(&[-0.375], 0.0, 0)],
    };
    let mut spec = SyntheticSpec::new(37, 29);
    spec.tile_size = Some((16, 12));
    spec.layers = 2;
    spec.transform_with(&reversible);
    let mut coding = spec.clone();
    spec.decomposition_segments = vec![reversible.segment(SyntheticNumbers::I8)];
    coding.transform_with(&irreversible);
    coding.decomposition_segments = vec![irreversible.segment(SyntheticNumbers::F32)];
    let mut tile = SyntheticTileOverride::new(4, coding);
    tile.cod = true;
    tile.qcd = true;
    spec.tile_overrides = vec![tile];
    let components = [(8, false), (12, true), (9, true)]
        .into_iter()
        .zip(91..)
        .map(|((bits, signed), seed)| synthetic_component(bits, signed, 37, 29, seed))
        .collect::<Vec<_>>();
    GeneralFixture {
        name: "kernel",
        bytes: encode(&spec, &components),
    }
}

/// A Part 2 codestream with a bypass from the second bit-plane and steps for
/// single precincts, in the main header and in that of the fifth tile. It
/// serves the cases that [`component_transform_fixture`] does.
#[allow(dead_code)]
pub fn precinct_fixture() -> GeneralFixture {
    use emuella_j2k_codestream::general_part1_fixture::{
        SyntheticPrecinctQuantiser, SyntheticSpec, encode, synthetic_component,
    };
    let mut spec = SyntheticSpec::new(37, 29);
    spec.tile_size = Some((16, 12));
    spec.layers = 2;
    spec.irreversible = true;
    spec.precincts = Some(vec![(2, 2), (2, 2), (3, 3)]);
    spec.code_block_style = 1;
    spec.bypass_start = Some(1);
    let main = SyntheticPrecinctQuantiser::new(2, 1);
    let mut tile = main.clone();
    tile.tile = Some(4);
    tile.component = Some(1);
    tile.finer_steps = 2;
    spec.precinct_quantisers = vec![main, tile];
    let components = [(8, false), (12, true), (9, true)]
        .into_iter()
        .zip(101..)
        .map(|((bits, signed), seed)| synthetic_component(bits, signed, 37, 29, seed))
        .collect::<Vec<_>>();
    GeneralFixture {
        name: "precinct",
        bytes: encode(&spec, &components),
    }
}

/// A Part 2 codestream with visual masking of every component, and other
/// masking of the second in the fifth tile. It serves the cases that
/// [`component_transform_fixture`] does.
#[allow(dead_code)]
pub fn masking_fixture() -> GeneralFixture {
    use emuella_j2k_codestream::general_part1_fixture::{
        SyntheticMasking, SyntheticSpec, encode, synthetic_component,
    };
    use emuella_j2k_codestream::part2_fixture::with_visual_masking;
    let main = SyntheticMasking {
        tile: None,
        component: None,
        minimum_level: 1,
        respect_block_boundaries: false,
        window_width: 2,
        bits_retained: 9,
        alpha: 100,
        beta: 64,
    };
    let tile = SyntheticMasking {
        tile: Some(4),
        component: Some(1),
        respect_block_boundaries: true,
        beta: 40,
        ..main
    };
    let mut spec = SyntheticSpec::new(37, 29);
    spec.tile_size = Some((16, 12));
    spec.layers = 2;
    spec.irreversible = true;
    spec.guard_bits = 4;
    spec.finer_steps = 3;
    spec.visual_masking = vec![tile, main];
    let components = [(8, false), (12, true), (9, true)]
        .into_iter()
        .zip(121..)
        .map(|((bits, signed), seed)| synthetic_component(bits, signed, 37, 29, seed))
        .collect::<Vec<_>>();
    GeneralFixture {
        name: "masking",
        bytes: with_visual_masking(
            &encode(&spec, &components),
            &[main.segment()],
            &[(4, vec![tile.segment()])],
        ),
    }
}
