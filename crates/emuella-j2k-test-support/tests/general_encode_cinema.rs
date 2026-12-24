//! The digital cinema profiles of the general encoder, whole.
//!
//! [`broken`] reads a codestream by itself and names each constraint of
//! ISO/IEC 15444-1:2024 Table A.46 (PDF pages 65 to 69) that it breaks. It was
//! written from the table and Annex A, and shares nothing with the encoder.

use emuella_j2k_codestream::ProgressionOrder;
use emuella_j2k_codestream::general_encode::{
    GeneralEncodeBlockCoder, GeneralEncodeCodeBlockStyle, GeneralEncodeCoding,
    GeneralEncodeComment, GeneralEncodeComponent, GeneralEncodeControl, GeneralEncodeDcOffsets,
    GeneralEncodeError, GeneralEncodeFrameRate, GeneralEncodeHtPasses, GeneralEncodeImage,
    GeneralEncodeLayers, GeneralEncodeMarkers, GeneralEncodeOptions, GeneralEncodePacketHeaders,
    GeneralEncodePart2, GeneralEncodeProfile, GeneralEncodeQuantization, GeneralEncodeRegion,
    GeneralEncodeStep, GeneralEncodeTileParts, GeneralEncodeTileProgression, GeneralEncodeVolume,
    MAXIMUM_PRECINCTS, encode_with_control, encode_with_markers, requirements,
};
use emuella_j2k_core::{
    ComponentLayout, DecodeMode, DecodeOptions, ImageData, PartialDecodeOptions, ResolutionLevel,
    decode, decode_partial,
};

fn be(bytes: &[u8]) -> u64 {
    bytes
        .iter()
        .fold(0, |sum, byte| (sum << 8) | u64::from(*byte))
}

/// Take a number of so many bytes from the start.
fn take(bytes: &mut &[u8], count: usize) -> u64 {
    let (number, rest) = bytes.split_at(count);
    *bytes = rest;
    be(number)
}

/// Marker segments up to and without `end`, each with what follows its length.
fn segments<'a>(bytes: &mut &'a [u8], end: u64) -> Vec<(u64, &'a [u8])> {
    let mut found = Vec::new();
    while be(&bytes[..2]) != end {
        let marker = take(bytes, 2);
        let length = be(&bytes[..2]) as usize;
        found.push((marker, &bytes[2..length]));
        *bytes = &bytes[length..];
    }
    found
}

/// The items of a PLT marker segment (Table A.36, PDF page 58).
fn packet_lengths(segment: &[u8]) -> Vec<u64> {
    let mut lengths = vec![0];
    for byte in &segment[1..] {
        *lengths.last_mut().unwrap() = lengths.last().unwrap() << 7 | u64::from(byte & 0x7f);
        if byte & 0x80 == 0 {
            lengths.push(0);
        }
    }
    assert_eq!(lengths.pop(), Some(0), "a length goes on past its segment");
    lengths
}

const SIZ: u64 = 0xff51;
const COD: u64 = 0xff52;
const COC: u64 = 0xff53;
const TLM: u64 = 0xff55;
const PLT: u64 = 0xff58;
const QCD: u64 = 0xff5c;
const QCC: u64 = 0xff5d;
const POC: u64 = 0xff5f;
const COM: u64 = 0xff64;
const SOT: u64 = 0xff90;
const SOD: u64 = 0xff93;

/// What SPcod or SPcoc says.
struct Coding {
    declares_precincts: bool,
    levels: u64,
    reversible: bool,
}

/// Check the fields that COD and COC share.
fn coding(style: u64, mut fields: &[u8], broken: &mut Vec<&'static str>) -> Coding {
    let mut require = |kept: bool, name| {
        if !kept {
            broken.push(name);
        }
    };
    let levels = take(&mut fields, 1);
    // Table A.18: less two.
    require(take(&mut fields, 2) == 0x0303, "code_block_exponents");
    let blocks = take(&mut fields, 1);
    require(blocks & 0xc0 == 0, "block_coder");
    require(blocks & 0x3f == 0, "code_block_style");
    let reversible = take(&mut fields, 1) == 1;
    let declares_precincts = style & 1 == 1;
    let precincts = fields;
    let kept = declares_precincts
        && precincts.len() as u64 == levels + 1
        && precincts[0] == 0x77
        && precincts[1..].iter().all(|size| *size == 0x88);
    require(kept, "precinct_exponents");
    Coding {
        declares_precincts,
        levels,
        reversible,
    }
}

/// The constraints that a codestream breaks of the 2K profile, or the 4K one,
/// at `frames` in so many `seconds`.
fn broken(codestream: &[u8], is_4k: bool, (frames, seconds): (u64, u64)) -> Vec<&'static str> {
    let mut broken = Vec::new();
    let mut rest = codestream;
    assert_eq!(take(&mut rest, 2), 0xff4f);
    let main = segments(&mut rest, SOT);
    let find = |marker| main.iter().filter(move |(found, _)| *found == marker);
    macro_rules! require {
        ($kept:expr, $name:expr) => {
            if !$kept {
                broken.push($name);
            }
        };
    }

    let (first, mut siz) = main[0];
    assert_eq!(first, SIZ);
    require!(take(&mut siz, 2) == if is_4k { 4 } else { 3 }, "profile");
    let [x, y, left, top, tile_x, tile_y, tile_left, tile_top] =
        [(); 8].map(|()| take(&mut siz, 4));
    let (most_x, most_y) = if is_4k { (4096, 2160) } else { (2048, 1080) };
    require!(x <= most_x && y <= most_y, "image size");
    require!((left, top, tile_left, tile_top) == (0, 0, 0, 0), "origin");
    require!(
        tile_x + tile_left >= x && tile_y + tile_top >= y,
        "tile_size"
    );
    let components = take(&mut siz, 2);
    require!(components == 3, "component count");
    for component in siz.chunks(3) {
        require!(component[0] & 0x7f == 11, "bits_per_sample");
        require!(component[0] & 0x80 == 0, "signed");
        require!(component[1..] == [1, 1], "separation");
    }

    let known = [SIZ, COD, COC, QCD, QCC, POC, TLM, COM];
    for (marker, _) in &main {
        match marker {
            0xff5e => broken.push("region of interest"),
            0xff60 => broken.push("packet_headers"),
            0xff50 => broken.push("block_coder"),
            0xff70 => broken.push("part2"),
            _ => assert!(known.contains(marker), "{marker:x}"),
        }
    }
    let cod: Vec<_> = find(COD).collect();
    assert_eq!((cod.len(), find(QCD).count()), (1, 1));
    let mut cod = cod[0].1;
    let style = take(&mut cod, 1);
    require!(take(&mut cod, 1) == 4, "progression");
    require!(take(&mut cod, 2) == 1, "quality_layers");
    let _transform = take(&mut cod, 1);
    let default = coding(style, cod, &mut broken);
    let mut codings = vec![default];
    for (_, segment) in find(COC) {
        // The component, and its own style.
        codings.push(coding(segment[1].into(), &segment[2..], &mut broken));
    }
    let levels = codings[0].levels;
    let range = if is_4k { 1..=6 } else { 0..=5 };
    require!(
        codings
            .iter()
            .all(|coding| range.contains(&coding.levels) && coding.levels == levels),
        "decomposition_levels"
    );
    require!(
        codings
            .iter()
            .all(|coding| coding.reversible == codings[0].reversible),
        "quantization"
    );
    assert!(
        codings
            .iter()
            .all(|coding| { coding.declares_precincts || broken.contains(&"precinct_exponents") })
    );

    let changes: Vec<_> = find(POC).map(|(_, segment)| *segment).collect();
    let end = levels as u8;
    // RS, CS, LYE in two bytes, RE, CE and the order: twice.
    let volumes = [
        [0, 0, 0, 1, end, 3, 4],
        [end, 0, 0, 1, end.wrapping_add(1), 3, 4],
    ];
    let expected: &[&[u8]] = if is_4k {
        &[volumes.as_flattened()]
    } else {
        &[]
    };
    require!(changes == expected, "progression_volumes");

    let mut parts = Vec::new();
    let mut counts = Vec::new();
    while take(&mut &rest[..2], 2) == SOT {
        let whole = rest;
        take(&mut rest, 2);
        assert_eq!(take(&mut rest, 2), 10);
        let [tile, length, part, count] = [2, 4, 1, 1].map(|bytes| take(&mut rest, bytes));
        counts.push(count);
        let header = segments(&mut rest, SOD);
        let mut lengths = Vec::new();
        for (marker, segment) in &header {
            match *marker {
                PLT => lengths.extend(packet_lengths(segment)),
                POC => broken.push("tile_progressions"),
                0xff61 => broken.push("packet_headers"),
                other => panic!("{other:x} in a tile-part header"),
            }
        }
        let header = whole.len() - rest.len() + 2;
        let data = length as usize - header;
        if !lengths.is_empty() {
            assert_eq!(lengths.iter().sum::<u64>(), data as u64);
        }
        parts.push((tile, part, length, lengths.len() as u64));
        rest = &whole[length as usize..];
    }
    assert_eq!(rest, [0xff, 0xd9]);
    // TNsot of each tile-part counts those of its tile.
    for (part, count) in parts.iter().zip(counts) {
        let own = parts.iter().filter(|other| other.0 == part.0).count();
        assert_eq!(count, own as u64);
    }
    let numbered: Vec<_> = parts.iter().map(|part| (part.0, part.1)).collect();
    let count = if is_4k { 6 } else { 3 };
    require!(
        numbered == (0..count).map(|part| (0, part)).collect::<Vec<_>>(),
        "tile_parts"
    );
    // The precincts of the resolution levels that a tile-part is to have.
    let precincts = |levels: core::ops::Range<u64>| -> u64 {
        levels
            .map(|resolution| {
                let shift = codings[0].levels - resolution;
                let side = if resolution == 0 { 128 } else { 256 };
                let cells = |length: u64| length.div_ceil(1 << shift).div_ceil(side);
                cells(x) * cells(y)
            })
            .sum()
    };
    if broken.is_empty() && parts.iter().any(|part| part.3 > 0) {
        for (number, part) in parts.iter().enumerate() {
            let own = match (is_4k, number) {
                (false, _) => 0..levels + 1,
                (true, ..3) => 0..levels,
                (true, _) => levels..levels + 1,
            };
            require!(part.3 == precincts(own), "tile_parts");
        }
    }

    // Table A.34 (PDF page 57): indices of no, one or two bytes, and lengths of two or four.
    let mut listed = Vec::new();
    for (_, segment) in find(TLM) {
        let mut segment = &segment[1..];
        let sizes = take(&mut segment, 1);
        let (index, length) = (sizes >> 4 & 3, if sizes & 0x40 != 0 { 4 } else { 2 });
        while !segment.is_empty() {
            take(&mut segment, index as usize);
            listed.push(take(&mut segment, length));
        }
    }
    let lengths: Vec<_> = parts.iter().map(|part| part.2).collect();
    require!(listed == lengths, "tile_part_lengths");

    // Equation A-8, without its division.
    let kept = |bytes: u64, bits: u64| bytes * 8 * frames <= bits * seconds;
    require!(kept(codestream.len() as u64, 250_000_000), "frame bytes");
    require!(
        lengths
            .iter()
            .take(3)
            .all(|bytes| kept(*bytes, 200_000_000)),
        "component bytes"
    );
    broken
}

/// One component of a frame.
#[derive(Clone)]
struct Plane {
    bits: u8,
    signed: bool,
    separation: (u8, u8),
    quantization: GeneralEncodeQuantization<'static>,
    coding: Option<GeneralEncodeCoding>,
    region: Option<GeneralEncodeRegion<'static>>,
    samples: Option<Vec<u8>>,
}

/// Something to encode, whose parts a test changes.
#[derive(Clone)]
struct Frame {
    size: (u32, u32),
    origin: (u32, u32),
    planes: Vec<Plane>,
    options: GeneralEncodeOptions,
    volumes: Vec<GeneralEncodeVolume>,
    tile_volumes: Vec<GeneralEncodeVolume>,
    markers: GeneralEncodeMarkers<'static>,
}

const RATE: GeneralEncodeFrameRate = GeneralEncodeFrameRate::new(24, 1);

fn precincts() -> [(u8, u8); 33] {
    let mut precincts = [(8, 8); 33];
    precincts[0] = (7, 7);
    precincts
}

fn volumes(levels: u8) -> Vec<GeneralEncodeVolume> {
    let volume = GeneralEncodeVolume::new(ProgressionOrder::Cprl);
    vec![
        volume.with_resolutions(0, levels),
        volume.with_resolutions(levels, levels + 1),
    ]
}

impl Frame {
    /// A frame that keeps every constraint.
    fn new(is_4k: bool, size: (u32, u32), levels: u8) -> Self {
        let plane = Plane {
            bits: 12,
            signed: false,
            separation: (1, 1),
            quantization: GeneralEncodeQuantization::Reversible,
            coding: None,
            region: None,
            samples: None,
        };
        Self {
            size,
            origin: (0, 0),
            planes: vec![plane; 3],
            options: GeneralEncodeOptions::default()
                .with_decomposition_levels(levels)
                .with_code_block_exponents(5, 5)
                .with_precinct_exponents(precincts())
                .with_progression(ProgressionOrder::Cprl)
                .with_tile_parts(GeneralEncodeTileParts::ByComponent)
                .with_profile(profile(is_4k, RATE)),
            volumes: if is_4k { volumes(levels) } else { Vec::new() },
            tile_volumes: Vec::new(),
            markers: GeneralEncodeMarkers::default().with_tile_part_lengths(true),
        }
    }

    /// Hand over the frame as the encoder takes it. Planes without samples of
    /// their own get a texture.
    fn with<T>(
        &self,
        each: impl FnOnce(&GeneralEncodeImage<'_>, &GeneralEncodeMarkers<'_>) -> T,
    ) -> T {
        let texture = |number: u32, plane: &Plane| -> Vec<u8> {
            let (x, y) = (
                self.size.0.div_ceil(plane.separation.0.into()),
                self.size.1.div_ceil(plane.separation.1.into()),
            );
            let mut state = 0x9e37_79b9 ^ number;
            let bits = u32::from(plane.bits);
            (0..x * y)
                .flat_map(|index| {
                    state ^= state << 13;
                    state ^= state >> 17;
                    state ^= state << 5;
                    let slope = (index % x + index / x * (number + 1)) << bits >> 9;
                    let value = (slope + state % 16) % (1 << (bits - u32::from(plane.signed)));
                    let bytes = bits.div_ceil(8) as usize;
                    value.to_le_bytes().into_iter().take(bytes)
                })
                .collect()
        };
        let samples: Vec<_> = (0..)
            .zip(&self.planes)
            .map(|(number, plane)| {
                let own = plane.samples.clone();
                own.unwrap_or_else(|| texture(number, plane))
            })
            .collect();
        let components: Vec<_> = self
            .planes
            .iter()
            .zip(&samples)
            .map(|(plane, samples)| {
                let width = self.size.0.div_ceil(plane.separation.0.into()) as usize;
                let row = width * usize::from(plane.bits.div_ceil(8));
                let (x, y) = plane.separation;
                let mut component =
                    GeneralEncodeComponent::new(plane.bits, plane.signed, samples, row)
                        .with_separation(x, y)
                        .with_quantization(plane.quantization);
                component.region = plane.region;
                match &plane.coding {
                    Some(coding) => component.with_coding(coding),
                    None => component,
                }
            })
            .collect();
        let own = [GeneralEncodeTileProgression::new(0, &self.tile_volumes)];
        let markers = self
            .markers
            .with_progression_volumes(&self.volumes)
            .with_tile_progressions(if self.tile_volumes.is_empty() {
                &[]
            } else {
                &own
            });
        let image = GeneralEncodeImage::new(self.size.0, self.size.1, &components)
            .with_origin(self.origin.0, self.origin.1);
        each(&image, &markers)
    }

    fn encode(&self) -> Result<Vec<u8>, GeneralEncodeError> {
        self.with(|image, markers| encode_with_markers(image, &self.options, markers))
    }

    /// The same without a profile but in its declaration.
    fn encode_unchecked(&self, is_4k: bool) -> Vec<u8> {
        let options = self
            .options
            .with_profile(GeneralEncodeProfile::Unrestricted);
        let mut codestream = self
            .with(|image, markers| encode_with_markers(image, &options, markers))
            .unwrap();
        codestream[7] = if is_4k { 4 } else { 3 };
        codestream
    }
}

fn profile(is_4k: bool, rate: GeneralEncodeFrameRate) -> GeneralEncodeProfile {
    match is_4k {
        true => GeneralEncodeProfile::Cinema4k(rate),
        false => GeneralEncodeProfile::Cinema2k(rate),
    }
}

const DERIVED: GeneralEncodeQuantization<'static> =
    GeneralEncodeQuantization::ScalarDerived(match GeneralEncodeStep::new(12, 300) {
        Ok(step) => step,
        Err(_) => unreachable!(),
    });

/// Every constraint, broken alone: the encoder refuses it by its name before
/// it looks at the samples, and the checker finds it in what the encoder
/// writes without the profile.
#[test]
fn a_broken_constraint_is_refused_by_its_name() {
    type Change = Box<dyn Fn(&mut Frame)>;
    let options = |change: fn(GeneralEncodeOptions) -> GeneralEncodeOptions| -> Change {
        Box::new(move |frame| frame.options = change(frame.options))
    };
    let markers =
        |change: fn(GeneralEncodeMarkers<'static>) -> GeneralEncodeMarkers<'static>| -> Change {
            Box::new(move |frame| frame.markers = change(frame.markers))
        };
    let plane = |number: usize, change: fn(&mut Plane)| -> Change {
        Box::new(move |frame| change(&mut frame.planes[number]))
    };
    let own = |number: usize, change: fn(GeneralEncodeCoding) -> GeneralEncodeCoding| -> Change {
        Box::new(move |frame| {
            frame.planes[number].coding = Some(change(frame.options.coding()));
        })
    };
    let style = |style| -> Change {
        Box::new(move |frame| frame.options = frame.options.with_code_block_style(style))
    };
    for is_4k in [false, true] {
        // The parameter, the component at fault, what the checker calls it if
        // not the same, and the change.
        let mut cases: Vec<(&str, Option<u16>, Option<&str>, Change)> = vec![
            (
                "image origin",
                None,
                Some("origin"),
                Box::new(|frame| frame.origin = (1, 0)),
            ),
            (
                "image origin",
                None,
                Some("origin"),
                Box::new(|frame| {
                    frame.origin = (0, 9);
                    frame.options = frame.options.with_tile_origin(0, 9);
                }),
            ),
            (
                "tile_size",
                None,
                None,
                options(|options| options.with_tile_size(69, 50)),
            ),
            (
                "tile_size",
                None,
                None,
                options(|options| options.with_tile_size(4096, 49)),
            ),
            (
                "component count",
                None,
                None,
                Box::new(|frame| frame.planes.truncate(2)),
            ),
            (
                "component count",
                None,
                None,
                Box::new(|frame| frame.planes.push(frame.planes[0].clone())),
            ),
            (
                "separation",
                Some(1),
                None,
                plane(1, |plane| plane.separation = (2, 1)),
            ),
            (
                "separation",
                Some(2),
                None,
                plane(2, |plane| plane.separation = (1, 2)),
            ),
            (
                "bits_per_sample",
                Some(0),
                None,
                plane(0, |plane| plane.bits = 11),
            ),
            (
                "bits_per_sample",
                Some(2),
                None,
                plane(2, |plane| plane.bits = 13),
            ),
            (
                "signed",
                Some(1),
                None,
                plane(1, |plane| plane.signed = true),
            ),
            (
                "region",
                Some(1),
                Some("region of interest"),
                plane(1, |plane| {
                    plane.region = Some(GeneralEncodeRegion::Rectangle {
                        x: 0,
                        y: 0,
                        width: 1,
                        height: 1,
                    });
                }),
            ),
            // Even one that has no samples, as RGN is written for it.
            (
                "region",
                Some(2),
                Some("region of interest"),
                plane(2, |plane| {
                    plane.region = Some(GeneralEncodeRegion::Mask {
                        samples: &[0; 128 * 128],
                        stride_bytes: 128,
                    });
                }),
            ),
            (
                "decomposition_levels",
                Some(1),
                None,
                own(1, |coding| coding.with_decomposition_levels(1)),
            ),
            (
                "block_coder",
                Some(0),
                None,
                options(|options| {
                    options.with_block_coder(GeneralEncodeBlockCoder::HighThroughput(
                        GeneralEncodeHtPasses::Cleanup,
                    ))
                }),
            ),
            (
                "block_coder",
                Some(2),
                None,
                own(2, |coding| {
                    coding.with_block_coder(GeneralEncodeBlockCoder::Mixed(
                        GeneralEncodeHtPasses::Refinement,
                    ))
                }),
            ),
            (
                "code_block_exponents",
                Some(0),
                None,
                options(|options| options.with_code_block_exponents(6, 5)),
            ),
            (
                "code_block_exponents",
                Some(1),
                None,
                own(1, |coding| coding.with_code_block_exponents(5, 4)),
            ),
            (
                "precinct_exponents",
                Some(0),
                None,
                options(|options| options.with_precinct_exponents(MAXIMUM_PRECINCTS)),
            ),
            (
                "precinct_exponents",
                Some(0),
                None,
                options(|options| options.with_precinct_exponents([(8, 8); 33])),
            ),
            (
                "precinct_exponents",
                Some(2),
                None,
                own(2, |coding| {
                    let mut precincts = precincts();
                    precincts[2] = (8, 7);
                    coding.with_precinct_exponents(precincts)
                }),
            ),
            (
                "quantization",
                Some(1),
                None,
                plane(1, |plane| plane.quantization = DERIVED),
            ),
            (
                "quantization",
                Some(1),
                None,
                plane(0, |plane| plane.quantization = DERIVED),
            ),
            (
                "tile_parts",
                None,
                None,
                options(|options| options.with_tile_parts(GeneralEncodeTileParts::Single)),
            ),
            (
                "tile_parts",
                None,
                None,
                options(|options| options.with_tile_parts(GeneralEncodeTileParts::ByResolution)),
            ),
            (
                "tile_progressions",
                None,
                None,
                Box::new(|frame| {
                    frame.tile_volumes = vec![GeneralEncodeVolume::new(ProgressionOrder::Cprl)];
                }),
            ),
            (
                "packet_headers",
                None,
                None,
                markers(|markers| {
                    markers.with_packet_headers(GeneralEncodePacketHeaders::MainHeader)
                }),
            ),
            (
                "packet_headers",
                None,
                None,
                markers(|markers| {
                    markers.with_packet_headers(GeneralEncodePacketHeaders::TilePartHeaders)
                }),
            ),
            (
                "tile_part_lengths",
                None,
                None,
                markers(|markers| markers.with_tile_part_lengths(false)),
            ),
            (
                "quality_layers",
                None,
                None,
                markers(|markers| {
                    markers.with_quality_layers(GeneralEncodeLayers::Passes(&[4, 255]))
                }),
            ),
        ];
        for each in [
            GeneralEncodeCodeBlockStyle::BYPASS,
            GeneralEncodeCodeBlockStyle::RESET_CONTEXTS,
            GeneralEncodeCodeBlockStyle::TERMINATE_EACH_PASS,
            GeneralEncodeCodeBlockStyle::VERTICALLY_CAUSAL,
            GeneralEncodeCodeBlockStyle::PREDICTABLE_TERMINATION,
            GeneralEncodeCodeBlockStyle::SEGMENTATION_SYMBOLS,
        ] {
            cases.push(("code_block_style", Some(0), None, style(each)));
        }
        for order in [
            ProgressionOrder::Lrcp,
            ProgressionOrder::Rlcp,
            ProgressionOrder::Rpcl,
            ProgressionOrder::Pcrl,
        ] {
            cases.push((
                "progression",
                None,
                None,
                Box::new(move |frame| frame.options = frame.options.with_progression(order)),
            ));
            if is_4k {
                for number in 0..2 {
                    cases.push((
                        "progression_volumes",
                        None,
                        None,
                        Box::new(move |frame| frame.volumes[number].progression = order),
                    ));
                }
            }
        }
        let sizes = match is_4k {
            true => [(4097, 1), (1, 2161)],
            false => [(2049, 1), (1, 1081)],
        };
        for size in sizes {
            cases.push((
                "image size",
                None,
                None,
                Box::new(move |frame| frame.size = size),
            ));
        }
        for levels in if is_4k { [0, 7] } else { [6, 7] } {
            cases.push((
                "decomposition_levels",
                Some(0),
                None,
                Box::new(move |frame| {
                    frame.options = frame.options.with_decomposition_levels(levels);
                    if is_4k {
                        frame.volumes = vec![GeneralEncodeVolume::new(ProgressionOrder::Cprl)];
                    }
                }),
            ));
        }
        cases.push((
            "part2",
            None,
            None,
            markers(|markers| {
                let offsets = GeneralEncodeDcOffsets::Unsigned8(&[7; 3]);
                markers.with_part2(GeneralEncodePart2::default().with_dc_offsets(offsets))
            }),
        ));
        let whole = || GeneralEncodeVolume::new(ProgressionOrder::Cprl);
        let unlike: Vec<Vec<GeneralEncodeVolume>> = match is_4k {
            false => vec![vec![whole()], volumes(2)],
            true => vec![
                vec![],
                vec![whole()],
                // Another level to part at, though as many tile-parts.
                vec![
                    whole().with_resolutions(0, 1),
                    whole().with_resolutions(1, 3),
                ],
                vec![volumes(2)[1], volumes(2)[0]],
                [volumes(2), vec![whole()]].concat(),
                vec![volumes(2)[0], whole()],
                vec![
                    volumes(2)[0].with_components(0, 2),
                    volumes(2)[1],
                    volumes(2)[0],
                ],
            ],
        };
        for volumes in unlike {
            cases.push((
                "progression_volumes",
                None,
                None,
                Box::new(move |frame| frame.volumes.clone_from(&volumes)),
            ));
        }

        let kept = Frame::new(is_4k, (70, 50), 2);
        assert_eq!(broken(&kept.encode().unwrap(), is_4k, (24, 1)), [""; 0]);
        for (number, (parameter, component, found, change)) in cases.iter().enumerate() {
            let mut frame = kept.clone();
            change(&mut frame);
            let refused = |result| match result {
                Err(GeneralEncodeError::InvalidParameter {
                    parameter,
                    component,
                    message,
                }) => {
                    assert!(message.starts_with("a cinema profile "), "{message}");
                    (parameter, component)
                }
                other => panic!("{number} {parameter}: {other:?}"),
            };
            let expected = (*parameter, *component);
            assert_eq!(refused(frame.encode().map(|_| ())), expected, "{number}");
            // Before any sample is read.
            for plane in &mut frame.planes {
                plane.samples = Some(Vec::new());
            }
            let required =
                frame.with(|image, markers| requirements(image, &frame.options, markers));
            assert_eq!(refused(required.map(|_| ())), expected, "{number}");
            for plane in &mut frame.planes {
                plane.samples = None;
            }

            let written = broken(&frame.encode_unchecked(is_4k), is_4k, (24, 1));
            let name = found.unwrap_or(parameter);
            assert!(written.contains(&name), "{number} {name}: {written:?}");
        }
    }
}

/// The highest rate of each profile is taken, also as a fraction, and nothing
/// above it.
#[test]
fn frame_rates_are_limited() {
    for (is_4k, most) in [(false, 60), (true, 30)] {
        let mut frame = Frame::new(is_4k, (9, 5), 1);
        let mut attempt = |frames, seconds| {
            let rate = GeneralEncodeFrameRate::new(frames, seconds);
            frame.options = frame.options.with_profile(profile(is_4k, rate));
            match frame.encode() {
                Ok(codestream) => {
                    let rate = (frames.into(), seconds.into());
                    assert_eq!(broken(&codestream, is_4k, rate), [""; 0]);
                    true
                }
                Err(GeneralEncodeError::InvalidParameter {
                    parameter: "frame_rate",
                    component: None,
                    ..
                }) => false,
                Err(other) => panic!("{other:?}"),
            }
        };
        for (frames, seconds) in [(most, 1), (24_000, 1001), (1, 1), (7 * most, 7), (1, 1000)] {
            assert!(attempt(frames, seconds), "{frames} {seconds}");
        }
        for (frames, seconds) in [
            (most + 1, 1),
            (7 * most + 1, 7),
            (u32::MAX, 1),
            (0, 1),
            (24, 0),
            (0, 0),
        ] {
            assert!(!attempt(frames, seconds), "{frames} {seconds}");
        }
    }
}

/// Decode, without the highest resolution level if that is asked.
fn decoded(codestream: &[u8], discard_levels: u8) -> Vec<Vec<u8>> {
    let image = if discard_levels == 0 {
        let options = DecodeOptions::default()
            .with_mode(DecodeMode::Components)
            .with_target_layout(ComponentLayout::Planar);
        decode(codestream, &options)
    } else {
        let options = PartialDecodeOptions::default()
            .with_target_layout(ComponentLayout::Planar)
            .with_resolution(ResolutionLevel::Reduced { discard_levels });
        decode_partial(codestream, &options)
    };
    match image.unwrap().data {
        ImageData::Planes(planes) => planes,
        ImageData::Interleaved(_) => panic!("planes were asked for"),
    }
}

/// Where the first SOT is.
fn first_tile_part(codestream: &[u8]) -> usize {
    let mut markers = codestream.windows(2);
    markers.position(|marker| marker == [0xff, 0x90]).unwrap()
}

/// The first three tile-parts of a 4K frame, and a fourth of nothing but empty
/// packets, each with the marker that ends its header if `end`.
fn half(codestream: &[u8], size: (u32, u32), end: bool) -> Vec<u8> {
    let packets = 3 * size.0.div_ceil(256) * size.1.div_ceil(256);
    let packet: &[u8] = if end { &[0, 0xff, 0x92] } else { &[0] };
    let data = packet.repeat(packets as usize);
    let length = (14 + data.len()) as u32;

    let start = first_tile_part(codestream);
    // TLM, which comes last in the main header, tells of all six.
    let mut markers = codestream[..start].windows(2);
    let main = markers.rposition(|marker| marker == [0xff, 0x55]).unwrap();
    let mut half = codestream[..main].to_vec();
    let mut place = start;
    for _ in 0..3 {
        let length = be(&codestream[place + 6..place + 10]) as usize;
        let part = half.len();
        half.extend(&codestream[place..place + length]);
        // TNsot.
        half[part + 11] = 4;
        place += length;
    }
    half.extend([0xff, 0x90, 0, 10, 0, 0]);
    half.extend(length.to_be_bytes());
    half.extend([3, 4, 0xff, 0x93]);
    half.extend(data);
    half.extend([0xff, 0xd9]);
    half
}

/// Everything that a profile leaves open, over frames of a sample to the
/// widest: the codestream keeps the constraints, says so, differs from one
/// without a profile in that alone, and decodes. The first three tile-parts of
/// a 4K frame hold the frame of half the size.
#[test]
fn frames_of_every_kind_keep_their_profile() {
    let comments = [GeneralEncodeComment::Latin(b"frame")];
    let comments: &'static [GeneralEncodeComment<'static>] = Box::leak(Box::new(comments));
    for is_4k in [false, true] {
        let widest = if is_4k { (4096, 3) } else { (2048, 3) };
        let tallest = if is_4k { (3, 2160) } else { (3, 1080) };
        let sizes = [(1, 1), (300, 20), (33, 270), widest, tallest];
        for (turn, size) in sizes.into_iter().cycle().take(30).enumerate() {
            let levels = turn as u8 % 6 + u8::from(is_4k);
            let mut frame = Frame::new(is_4k, size, levels);
            let bit = |number: usize| turn >> number & 1 == 1;
            let lossless = !bit(2);
            let end = turn / 5 % 2 == 0;
            for plane in &mut frame.planes {
                if !lossless {
                    plane.quantization = DERIVED;
                }
                // A coding of its own that says the same.
                plane.coding = bit(1).then(|| frame.options.coding());
            }
            frame.options = frame.options.with_component_transform(bit(0));
            if bit(3) {
                frame.options = frame.options.with_tile_size(u32::MAX, u32::MAX);
            }
            frame.markers = frame
                .markers
                .with_start_of_packet(turn / 5 % 3 == 0)
                .with_end_of_packet_header(end)
                .with_packet_lengths(turn % 4 != 0)
                .with_comments(if bit(4) { comments } else { &[] })
                .with_quality_layers(match turn % 7 {
                    0 => GeneralEncodeLayers::Bytes(&[u64::MAX]),
                    1 => GeneralEncodeLayers::Passes(&[255]),
                    2 => GeneralEncodeLayers::PsnrMillidecibels(&[40_000]),
                    _ => GeneralEncodeLayers::One,
                });
            if is_4k && bit(1) {
                // Ends as the marker segment has them.
                for volume in &mut frame.volumes {
                    *volume = volume.with_components(0, 3).with_end_layer(1);
                }
            }
            let codestream = frame.encode().unwrap();
            assert_eq!(broken(&codestream, is_4k, (24, 1)), [""; 0], "{turn}");
            assert!(codestream == frame.encode_unchecked(is_4k), "{turn}");

            let planes = decoded(&codestream, 0);
            if lossless && turn % 7 != 2 {
                frame.with(|image, _| {
                    for (component, plane) in image.components.iter().zip(&planes) {
                        assert!(component.samples == plane, "{turn}");
                    }
                });
            }
            if is_4k {
                assert!(decoded(&half(&codestream, size, end), 1) == decoded(&codestream, 1));
            }
        }
    }
}

/// Full-scale noise.
fn noise(count: usize, seed: u32) -> impl Iterator<Item = u32> {
    let mut state = seed;
    (0..count).map(move |_| {
        state ^= state << 13;
        state ^= state >> 17;
        state ^= state << 5;
        state >> 20
    })
}

fn packed(samples: impl Iterator<Item = u32>) -> Vec<u8> {
    samples
        .flat_map(|sample| (sample as u16).to_le_bytes())
        .collect()
}

/// A plane whose reversible decomposition is noise in the lowest sub-band and
/// nothing in the others: every odd sample is the mean of its neighbours
/// (F.4.8.1).
fn smooth(width: usize, height: usize, seed: u32) -> Vec<u8> {
    let (half_x, half_y) = (width / 2, height / 2);
    let noise: Vec<_> = noise(half_x * half_y, seed).collect();
    let mean = |line: &dyn Fn(usize) -> u32, at: usize, half: usize| match at % 2 {
        0 => line(at / 2),
        _ => (line(at / 2) + line((at / 2 + 1).min(half - 1))) / 2,
    };
    packed((0..height * width).map(|index| {
        let row = |y: usize| mean(&|x| noise[y * half_x + x], index % width, half_x);
        mean(&row, index / width, half_y)
    }))
}

fn limit_error(result: Result<Vec<u8>, GeneralEncodeError>) -> (&'static str, u64, u64) {
    match result {
        Err(GeneralEncodeError::LimitExceeded {
            resource,
            requested,
            limit,
        }) => (resource, requested, limit),
        other => panic!("{:?}", other.map(|codestream| codestream.len())),
    }
}

fn flat(count: usize) -> Vec<u8> {
    packed((0..count).map(|_| 2000))
}

/// Check that a frame that holds more than its profile allows at its highest
/// rate, by its largest component or as a whole, is refused if it is to be
/// whole, and cut to just what is allowed if it is to be of a size. `kinds` is
/// how many kinds of target of a size to try.
fn frame_is_cut(is_4k: bool, size: (u32, u32), planes: [Vec<u8>; 3], whole: bool, kinds: usize) {
    let mut frame = Frame::new(is_4k, size, 1);
    let frames = if is_4k { 30 } else { 60 };
    let profile = profile(is_4k, GeneralEncodeFrameRate::new(frames, 1));
    frame.options = frame.options.with_profile(profile);
    for (plane, samples) in frame.planes.iter_mut().zip(planes) {
        plane.samples = Some(samples);
    }
    let (resource, limit, name) = if whole {
        let limit = profile.max_frame_bytes();
        ("cinema frame bytes", limit.unwrap(), "frame bytes")
    } else {
        let limit = profile.max_component_bytes();
        ("cinema component bytes", limit.unwrap(), "component bytes")
    };
    let rate = (frames.into(), 1);

    frame.markers = frame.markers.with_packet_lengths(true);
    let (refused, requested, at) = limit_error(frame.encode());
    assert_eq!((refused, at), (resource, limit));
    assert!(requested > limit);
    let written = frame.encode_unchecked(is_4k);
    let found = broken(&written, is_4k, rate);
    assert!(found.contains(&name) && !found.contains(&"tile_parts"));

    for layers in [
        GeneralEncodeLayers::Bytes(&[u64::MAX]),
        GeneralEncodeLayers::MillibitsPerSample(&[u32::MAX]),
    ]
    .into_iter()
    .take(kinds)
    {
        frame.markers = frame.markers.with_quality_layers(layers);
        let codestream = frame.encode().unwrap();
        assert_eq!(broken(&codestream, is_4k, rate), [""; 0]);
        let mut place = first_tile_part(&codestream);
        let mut parts = Vec::new();
        for _ in 0..3 {
            parts.push(be(&codestream[place + 6..place + 10]));
            place += *parts.last().unwrap() as usize;
        }
        let used = match resource {
            "cinema frame bytes" => codestream.len() as u64,
            _ => *parts.iter().max().unwrap(),
        };
        assert!(used <= limit && limit - used < 200, "{used} {limit}");
        // It is still an image: noise cut by a few of its 12 bits.
        let given: Vec<_> = frame.with(|image, _| {
            let samples = image.components.iter().map(|plane| plane.samples.to_vec());
            samples.collect()
        });
        let value = |bytes: &[u8]| i32::from(u16::from_le_bytes([bytes[0], bytes[1]]));
        for (plane, given) in decoded(&codestream, 0).iter().zip(&given) {
            let error = plane
                .chunks(2)
                .zip(given.chunks(2))
                .map(|(got, given)| (value(got) - value(given)).abs())
                .max();
            assert!(error < Some(100), "{error:?}");
        }

        let threads = frame.with(|image, markers| {
            let control = GeneralEncodeControl::default().with_max_threads(4);
            encode_with_control(image, &frame.options, markers, &control).unwrap()
        });
        assert!(threads == codestream);
    }

    // Layers that do not bend to a size do not bend to the profile.
    for layers in [
        GeneralEncodeLayers::Passes(&[255]),
        GeneralEncodeLayers::PsnrMillidecibels(&[u32::MAX]),
    ]
    .into_iter()
    .take(kinds - 1)
    {
        frame.markers = frame.markers.with_quality_layers(layers);
        assert_eq!(limit_error(frame.encode()).0, resource);
    }
    frame.markers = frame
        .markers
        .with_quality_layers(GeneralEncodeLayers::PsnrMillidecibels(&[30_000]));
    assert_eq!(broken(&frame.encode().unwrap(), is_4k, rate), [""; 0]);
}

#[test]
fn a_component_is_cut_to_its_limit() {
    let count = 540 * 540;
    let planes = [flat(count), packed(noise(count, 1)), flat(count)];
    frame_is_cut(false, (540, 540), planes, false, 2);
}

#[test]
fn a_frame_is_cut_to_its_limit() {
    let planes = [1, 2, 3].map(|seed| packed(noise(350 * 350, seed)));
    frame_is_cut(false, (350, 350), planes, true, 2);
}

/// The limit of a component is of the part of a 4K frame that is a 2K one.
#[test]
fn a_component_of_4k_is_cut_to_its_limit() {
    let count = 2048 * 1072;
    let planes = [smooth(2048, 1072, 1), flat(count), flat(count)];
    frame_is_cut(true, (2048, 1072), planes, false, 1);
}
