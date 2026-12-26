// Project-authored JP2 and JPH inputs and requests, shared through `include!`
// by the native fixture generator, the C ABI unit tests and the Python binding
// fixture generator. The native tests in `container.h` mirror
// `CONTAINER_FIXTURES` and `CONTAINER_CASES` in the same order. Codestreams come
// from the project's synthetic general-path encoder; the boxes follow ISO/IEC
// 15444-1 Annex I and ISO/IEC 15444-15 Annex D.

/// A synthetic JP2 or JPH file and the rendered colour model its whole-image
/// rendered request has, or `None` when the facade refuses rendering.
pub struct ContainerFixture {
    pub name: &'static str,
    pub extension: &'static str,
    pub bytes: Vec<u8>,
    pub rendered: Option<emuella_j2k::ColorModel>,
}

/// One container request: a mode, a window, a reduction, a component
/// selection, a layer limit, a component domain and a thread bound.
pub struct ContainerCase {
    pub rendered: bool,
    pub region: Option<(u32, u32, u32, u32)>,
    pub discard_levels: u8,
    pub components: &'static [u16],
    pub max_quality_layers: u16,
    pub codestream_domain: bool,
    pub max_threads: u32,
}

const RENDERED_IMAGE: ContainerCase = ContainerCase {
    rendered: true,
    region: None,
    discard_levels: 0,
    components: &[],
    max_quality_layers: 0,
    codestream_domain: false,
    max_threads: 0,
};

pub const CONTAINER_CASES: [ContainerCase; 8] = [
    RENDERED_IMAGE,
    ContainerCase {
        max_threads: 4,
        ..RENDERED_IMAGE
    },
    ContainerCase {
        rendered: false,
        ..RENDERED_IMAGE
    },
    ContainerCase {
        rendered: false,
        region: Some((1, 2, 9, 4)),
        discard_levels: 1,
        components: &[0],
        max_quality_layers: 1,
        ..RENDERED_IMAGE
    },
    ContainerCase {
        rendered: false,
        components: &[0],
        codestream_domain: true,
        ..RENDERED_IMAGE
    },
    ContainerCase {
        region: Some((1, 2, 9, 4)),
        ..RENDERED_IMAGE
    },
    ContainerCase {
        max_quality_layers: 1,
        ..RENDERED_IMAGE
    },
    ContainerCase {
        region: Some((1, 2, 9, 4)),
        discard_levels: 1,
        ..RENDERED_IMAGE
    },
];

impl ContainerCase {
    pub fn partial_options(&self) -> emuella_j2k::PartialDecodeOptions {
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
            .with_resolution(if self.discard_levels == 0 {
                emuella_j2k::ResolutionLevel::Full
            } else {
                emuella_j2k::ResolutionLevel::Reduced {
                    discard_levels: self.discard_levels,
                }
            })
            .with_components(self.selection())
            .with_max_quality_layers((self.max_quality_layers != 0).then_some(self.max_quality_layers))
            .with_component_domain(if self.codestream_domain {
                emuella_j2k::ComponentDomain::Codestream
            } else {
                emuella_j2k::ComponentDomain::Image
            })
            .with_limits(limits)
    }

    pub fn selection(&self) -> emuella_j2k::ComponentSelection {
        if self.components.is_empty() {
            emuella_j2k::ComponentSelection::All
        } else {
            emuella_j2k::ComponentSelection::Indices(self.components.to_vec())
        }
    }

    /// The facade's answer to this case, built without the C ABI: native
    /// components through `decode_partial`, the whole rendered image through
    /// `decode`, and a rendered window through `decode_rendered_partial`.
    pub fn facade(&self, input: &[u8]) -> emuella_j2k::Result<emuella_j2k::Image> {
        if !self.rendered {
            return emuella_j2k::decode_partial(input, &self.partial_options());
        }
        if self.region.is_some() || self.discard_levels != 0 {
            return emuella_j2k::decode_rendered_partial(input, &self.partial_options());
        }
        let mut limits = emuella_j2k::DecodeLimits::default();
        if self.max_threads != 0 {
            limits = limits.with_max_threads(self.max_threads as usize);
        }
        emuella_j2k::decode(
            input,
            &emuella_j2k::DecodeOptions::default()
                .with_mode(emuella_j2k::DecodeMode::Rendered)
                .with_requested_components(self.selection())
                .with_max_quality_layers(
                    (self.max_quality_layers != 0).then_some(self.max_quality_layers),
                )
                .with_limits(limits),
        )
    }
}

/// The C status and feature numbers a facade error should report, spelt out
/// here rather than through the ABI conversion under test.
pub fn expected_refusal(error: &emuella_j2k::J2kError) -> [u8; 2] {
    use emuella_j2k::{J2kError, UnsupportedFeature};
    let status = match error {
        J2kError::InvalidParameter { .. } | J2kError::BufferTooSmall { .. } => 1,
        J2kError::InvalidInput { .. } | J2kError::TruncatedInput { .. } => 2,
        J2kError::Unsupported { .. } => 3,
        J2kError::Source { .. } => 4,
        J2kError::LimitExceeded { .. } => 5,
        _ => 6,
    };
    let feature = match error {
        J2kError::Unsupported { feature, .. } => match feature {
            UnsupportedFeature::InputFormat => 1,
            UnsupportedFeature::OutputFormat => 2,
            UnsupportedFeature::ContainerBox => 3,
            UnsupportedFeature::MarkerSegment => 4,
            UnsupportedFeature::ProgressionOrder => 5,
            UnsupportedFeature::WaveletTransform => 6,
            UnsupportedFeature::EntropyCoder => 7,
            UnsupportedFeature::ColorModel => 8,
            UnsupportedFeature::ComponentLayout => 9,
            UnsupportedFeature::PartialDecodeMode => 10,
            UnsupportedFeature::IncrementalInput => 11,
            _ => 255,
        },
        _ => 0,
    };
    [status, feature]
}

/// The colour model number the C ABI should report for `model`.
pub fn expected_color_model(model: emuella_j2k::ColorModel) -> u8 {
    match model {
        emuella_j2k::ColorModel::Grayscale => 1,
        emuella_j2k::ColorModel::Rgb => 2,
        emuella_j2k::ColorModel::Rgba => 3,
        emuella_j2k::ColorModel::RgbaPremultiplied => 4,
        emuella_j2k::ColorModel::YCbCr => 5,
        emuella_j2k::ColorModel::Cmyk => 6,
        _ => 0,
    }
}

const CONTAINER_WIDTH: u32 = 13;
const CONTAINER_HEIGHT: u32 = 7;

/// Two quality layers in PCRL order with SOP and EPH markers, which only the
/// general Part 1 path decodes.
fn container_spec(ht: bool) -> emuella_j2k_codestream::general_part1_fixture::SyntheticSpec {
    let mut spec = emuella_j2k_codestream::general_part1_fixture::SyntheticSpec::new(
        CONTAINER_WIDTH,
        CONTAINER_HEIGHT,
    );
    spec.layers = 2;
    spec.progression = emuella_j2k_codestream::ProgressionOrder::Pcrl;
    spec.sop = true;
    spec.eph = true;
    if ht {
        spec.code_block_style = 0x40;
    }
    spec
}

/// A codestream of components with the given (precision, signed) pairs.
fn container_codestream(ht: bool, formats: &[(u8, bool)], seed: u32) -> Vec<u8> {
    let components = formats
        .iter()
        .enumerate()
        .map(|(index, &(bits, signed))| {
            emuella_j2k_codestream::general_part1_fixture::synthetic_component(
                bits,
                signed,
                CONTAINER_WIDTH,
                CONTAINER_HEIGHT,
                seed + index as u32,
            )
        })
        .collect::<Vec<_>>();
    emuella_j2k_codestream::general_part1_fixture::encode(&container_spec(ht), &components)
}

fn container_box(kind: &[u8; 4], payload: &[u8]) -> Vec<u8> {
    emuella_j2k_test_support::native_planes::jp2_box(*kind, payload)
}

/// An enumerated colour specification (METH 1) for `colourspace`.
fn enumerated_colr(colourspace: u32) -> Vec<u8> {
    let mut colr = vec![1, 0, 0];
    colr.extend(colourspace.to_be_bytes());
    colr
}

/// A colour specification of the parameterised method (METH 5) with the code
/// points of Rec. ITU-T H.273 for ColourPrimaries, TransferCharacteristics,
/// MatrixCoefficients and VideoFullRangeFlag.
fn code_points_colr(points: [u16; 3], full_range: bool) -> Vec<u8> {
    let mut colr = vec![5, 0, 0];
    colr.extend(points.map(u16::to_be_bytes).concat());
    colr.push(u8::from(full_range) << 7);
    colr
}

/// A JP2-family file of `brand` holding `colr` and then `extra` header boxes.
fn container_file(
    brand: &[u8; 4],
    codestream: &[u8],
    formats: &[(u8, bool)],
    colr: &[u8],
    extra: &[Vec<u8>],
) -> Vec<u8> {
    let depth = |(bits, signed): (u8, bool)| (bits - 1) | (u8::from(signed) << 7);
    let uniform = formats.iter().all(|&format| depth(format) == depth(formats[0]));
    let mut ihdr = Vec::new();
    ihdr.extend(CONTAINER_HEIGHT.to_be_bytes());
    ihdr.extend(CONTAINER_WIDTH.to_be_bytes());
    ihdr.extend((formats.len() as u16).to_be_bytes());
    ihdr.extend([if uniform { depth(formats[0]) } else { 255 }, 7, 0, 0]);
    let mut header = container_box(b"ihdr", &ihdr);
    if !uniform {
        let depths = formats.iter().map(|&format| depth(format)).collect::<Vec<_>>();
        header.extend(container_box(b"bpcc", &depths));
    }
    header.extend(container_box(b"colr", colr));
    header.extend(extra.concat());
    let mut ftyp = brand.to_vec();
    ftyp.extend([0; 4]);
    ftyp.extend(brand);
    let mut bytes = container_box(b"jP  ", &[13, 10, 135, 10]);
    bytes.extend(container_box(b"ftyp", &ftyp));
    bytes.extend(container_box(b"jp2h", &header));
    bytes.extend(container_box(b"jp2c", codestream));
    bytes
}

/// A palette of `entries` rows whose columns have the given precisions, with
/// deterministic unsigned values stored big-endian in whole bytes.
fn container_pclr(entries: u16, precisions: &[u8]) -> Vec<u8> {
    let mut bytes = entries.to_be_bytes().to_vec();
    bytes.push(precisions.len() as u8);
    bytes.extend(precisions.iter().map(|&bits| bits - 1));
    for entry in 0..u64::from(entries) {
        for (column, &bits) in precisions.iter().enumerate() {
            let value = (entry * 37 + column as u64 * 101 + 5) % (1_u64 << bits);
            let width = usize::from(bits).div_ceil(8);
            bytes.extend(&value.to_be_bytes()[8 - width..]);
        }
    }
    container_box(b"pclr", &bytes)
}

/// Channel definitions as (channel, type, association).
fn container_cdef(entries: &[(u16, u16, u16)]) -> Vec<u8> {
    let mut bytes = (entries.len() as u16).to_be_bytes().to_vec();
    for &(channel, kind, association) in entries {
        bytes.extend(channel.to_be_bytes());
        bytes.extend(kind.to_be_bytes());
        bytes.extend(association.to_be_bytes());
    }
    container_box(b"cdef", &bytes)
}

/// A Resolution box with capture and default display resolutions: vertical
/// and horizontal numerator and denominator, then the two exponents.
fn container_res() -> Vec<u8> {
    let grid = |values: [u16; 4], exponents: [i8; 2]| {
        let mut bytes = Vec::new();
        for value in values {
            bytes.extend(value.to_be_bytes());
        }
        bytes.extend(exponents.map(|exponent| exponent as u8));
        bytes
    };
    let mut res = container_box(b"resc", &grid([300, 1, 254, 2], [2, -1]));
    res.extend(container_box(b"resd", &grid([72, 5, 96, 7], [0, 3])));
    container_box(b"res ", &res)
}

/// The (1, 2) crop starts at reference point (5, 5), or (3, 3) after one
/// reduction. Both fall between chroma samples on the 4:2:0 grid.
fn subsampled_sycc() -> Vec<u8> {
    use emuella_j2k_codestream::general_part1_fixture::{encode, synthetic_component};
    let mut spec = container_spec(false);
    spec.image_origin = (4, 3);
    spec.sampling = vec![(1, 1), (2, 2), (2, 2)];
    let ycc = [0, 1, 2].map(|index| {
        let (width, height) = spec.component_dimensions(index);
        synthetic_component(8, false, width, height, 81 + index as u32)
    });
    container_file(
        b"jp2 ",
        &encode(&spec, &ycc),
        &[(8, false); 3],
        &enumerated_colr(18),
        &[],
    )
}

pub fn container_fixtures() -> Vec<ContainerFixture> {
    use emuella_j2k::ColorModel;
    const SRGB: u32 = 16;
    const GREY: u32 = 17;
    let rgb = [(10, false), (10, false), (10, false)];
    let alpha = [(12, false), (8, false), (8, false), (8, false)];
    let alpha_codestream = container_codestream(false, &alpha, 41);
    let alpha_file = |kind: u16| {
        // Component 0 is opacity for the whole image; components 1 to 3 are
        // colours 3, 2 and 1, so rendering reorders them (I.5.3.6).
        container_file(
            b"jp2 ",
            &alpha_codestream,
            &alpha,
            &enumerated_colr(SRGB),
            &[container_cdef(&[(0, kind, 0), (1, 0, 3), (2, 0, 2), (3, 0, 1)])],
        )
    };
    let mut icc = vec![2, 0, 0];
    icc.extend([0; 128]);
    vec![
        ContainerFixture {
            name: "container-grey",
            extension: "jp2",
            bytes: container_file(
                b"jp2 ",
                &container_codestream(false, &[(8, false)], 11),
                &[(8, false)],
                &enumerated_colr(GREY),
                &[container_res()],
            ),
            rendered: Some(ColorModel::Grayscale),
        },
        ContainerFixture {
            name: "container-rgb",
            extension: "jp2",
            bytes: container_file(
                b"jp2 ",
                &container_codestream(false, &rgb, 21),
                &rgb,
                &enumerated_colr(SRGB),
                &[],
            ),
            rendered: Some(ColorModel::Rgb),
        },
        ContainerFixture {
            // A 4-bit index through a palette of 8-, 10- and 8-bit columns
            // (I.5.3.4, I.5.3.5): rendered channels differ in precision.
            name: "container-palette",
            extension: "jp2",
            bytes: container_file(
                b"jp2 ",
                &container_codestream(false, &[(4, false)], 31),
                &[(4, false)],
                &enumerated_colr(SRGB),
                &[
                    container_pclr(16, &[8, 10, 8]),
                    container_box(b"cmap", &[0, 0, 1, 0, 0, 0, 1, 1, 0, 0, 1, 2]),
                ],
            ),
            rendered: Some(ColorModel::Rgb),
        },
        ContainerFixture {
            name: "container-alpha",
            extension: "jp2",
            bytes: alpha_file(1),
            rendered: Some(ColorModel::Rgba),
        },
        ContainerFixture {
            name: "container-premultiplied",
            extension: "jp2",
            bytes: alpha_file(2),
            rendered: Some(ColorModel::RgbaPremultiplied),
        },
        ContainerFixture {
            name: "container-jph",
            extension: "jph",
            bytes: container_file(
                b"jph ",
                &container_codestream(true, &[(8, false), (8, false), (8, false)], 51),
                &[(8, false), (8, false), (8, false)],
                &enumerated_colr(SRGB),
                &[],
            ),
            rendered: Some(ColorModel::Rgb),
        },
        ContainerFixture {
            // A malformed restricted ICC profile (METH 2), 128 zero bytes,
            // is not rendered; its components still decode.
            name: "container-icc",
            extension: "jp2",
            bytes: container_file(
                b"jp2 ",
                &container_codestream(false, &[(8, false), (8, false), (8, false)], 61),
                &[(8, false), (8, false), (8, false)],
                &icc,
                &[],
            ),
            rendered: None,
        },
        ContainerFixture {
            // Luma and two differences in the narrow range, of primaries that
            // are not those of sRGB, so rendering converts every sample.
            name: "container-code-points",
            extension: "jph",
            bytes: container_file(
                b"jph ",
                &container_codestream(true, &rgb, 71),
                &rgb,
                &code_points_colr([9, 14, 9], false),
                &[],
            ),
            rendered: Some(ColorModel::Rgb),
        },
        ContainerFixture {
            name: "container-sycc",
            extension: "jp2",
            bytes: subsampled_sycc(),
            rendered: Some(ColorModel::Rgb),
        },
    ]
}
