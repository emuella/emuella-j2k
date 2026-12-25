//! The general encoder's codestreams with extensions of ISO/IEC 15444-2, and
//! others with the precinct lengths that it does not write.

use super::*;
use alloc::collections::BTreeSet;

#[allow(dead_code)]
mod capi {
    use crate as emuella_j2k;
    use alloc::vec;
    use alloc::vec::Vec;
    include!("../../../../../emuella-j2k-capi/tests/native/general_fixtures.rs");
}

const SIZE: [u32; 2] = [45, 38];

/// A codestream of three components in four tiles and two layers, with its name
/// and the extensions that it uses.
struct Encoded {
    name: String,
    bytes: Vec<u8>,
    used: Vec<Part2Extension>,
}

/// How [`encoded`] codes, besides the extensions: the block coder, its style,
/// the passes of each layer and the progression order.
type Coding = (
    GeneralEncodeBlockCoder,
    GeneralEncodeCodeBlockStyle,
    [u8; 2],
    ProgressionOrder,
);

const CLASSIC: Coding = (
    GeneralEncodeBlockCoder::Classic,
    GeneralEncodeCodeBlockStyle::NONE,
    [5, 255],
    ProgressionOrder::Rpcl,
);
const BYPASS: Coding = (
    GeneralEncodeBlockCoder::Classic,
    GeneralEncodeCodeBlockStyle::BYPASS,
    [7, 255],
    ProgressionOrder::Pcrl,
);
const HIGH_THROUGHPUT: Coding = (
    GeneralEncodeBlockCoder::HighThroughput(GeneralEncodeHtPasses::Refinement),
    GeneralEncodeCodeBlockStyle::NONE,
    [1, 255],
    ProgressionOrder::Lrcp,
);

fn encoded(
    name: &str,
    (coder, style, layers, progression): Coding,
    quantizations: [GeneralEncodeQuantization<'_>; 3],
    part2: GeneralEncodePart2<'_>,
    used: &[Part2Extension],
) -> Encoded {
    let planes = [3_u32, 7, 12].map(|step| {
        (0..SIZE[1])
            .flat_map(|y| (0..SIZE[0]).map(move |x| (x * step + y * y / 5 + (x ^ y)) as u8))
            .collect::<Vec<_>>()
    });
    let components = [0, 1, 2].map(|component| {
        GeneralEncodeComponent::new(8, false, &planes[component], SIZE[0] as usize)
            .with_quantization(quantizations[component])
    });
    let options = GeneralEncodeOptions::default()
        .with_decomposition_levels(2)
        .with_code_block_exponents(3, 3)
        .with_precinct_exponents([(4, 4); 33])
        .with_tile_size(25, 21)
        .with_tile_parts(GeneralEncodeTileParts::ByResolution)
        .with_block_coder(coder)
        .with_code_block_style(style)
        .with_progression(progression);
    let markers = GeneralEncodeMarkers::default()
        .with_quality_layers(GeneralEncodeLayers::Passes(&layers))
        .with_part2(part2);
    let image = GeneralEncodeImage::new(SIZE[0], SIZE[1], &components);
    let name = format!("encoded Part 2, {name}");
    let bytes = encode_general_with(&image, &options, &markers, &Default::default())
        .unwrap_or_else(|error| panic!("{name}: {error}"));
    Encoded {
        name,
        bytes,
        used: used.to_vec(),
    }
}

fn streams() -> Vec<Encoded> {
    let step = GeneralEncodeStep::new(9, 700).unwrap();
    let derived = GeneralEncodeQuantization::ScalarDerived(step);
    let expounded = GeneralEncodeQuantization::ScalarExpounded(&[step; 7]);
    let reversible = GeneralEncodeQuantization::Reversible;
    let own = GeneralEncodePart2Component::default();
    let mut streams = Vec::new();

    // Curves, a deadzone, a trellis and DC offsets, each component with others.
    // The last component has no quantisation.
    let components = [
        own.with_point_transform(GeneralEncodePointTransform::Gamma(GeneralEncodeGamma::new(
            [30_000, 65_535, 0, 65_535, 0],
            10,
        )))
        .with_deadzone(GeneralEncodeDeadzone::Derived(-6000)),
        own.with_trellis(true),
        own.with_point_transform(GeneralEncodePointTransform::Table(
            GeneralEncodePointTable::new(8, &[0, 90, 170, 255], 9),
        )),
    ];
    let part2 = GeneralEncodePart2::default()
        .with_dc_offsets(GeneralEncodeDcOffsets::Signed16(&[400, 120, 260]))
        .with_components(&components);
    for (name, coding) in [("classic", CLASSIC), ("high throughput", HIGH_THROUGHPUT)] {
        streams.push(encoded(
            name,
            coding,
            [derived, expounded, reversible],
            part2,
            &[
                Part2Extension::NonLinearPointTransform,
                Part2Extension::VariableDcOffset,
                Part2Extension::VariableScalarQuantisation,
                Part2Extension::TrellisCodedQuantisation,
            ],
        ));
    }

    // Every component of the image is made of all three of the codestream.
    let collections = [
        GeneralEncodeComponentCollection::new(&[0, 1, 2], &[0, 1, 2])
            .with_array(GeneralEncodeArray::Signed16(&[4, 1, -2, 1, 5, 1, -1, 2, 6]))
            .with_offsets(GeneralEncodeArray::Signed16(&[110, 97, 140])),
    ];
    let stages = [GeneralEncodeComponentStage::new(&collections)];
    streams.push(encoded(
        "component stages",
        CLASSIC,
        [derived, expounded, derived],
        GeneralEncodePart2::default().with_component_stages(&stages),
        &[Part2Extension::MultipleComponentTransform],
    ));

    // One component splits its coarsest level across alone, which a reduction
    // by one level still leaves whole, one splits its high-pass parts again,
    // and one is as Part 1 has it.
    let across = [GeneralEncodeSplit::Both, GeneralEncodeSplit::Horizontal];
    let components = [
        own.with_decomposition(GeneralEncodeDecomposition::new(&across)),
        own.with_decomposition(
            GeneralEncodeDecomposition::new(&[GeneralEncodeSplit::Both; 2])
                .with_sub_levels(&[2], &[]),
        ),
        own,
    ];
    streams.push(encoded(
        "decompositions",
        HIGH_THROUGHPUT,
        [reversible, derived, expounded],
        GeneralEncodePart2::default().with_components(&components),
        &[Part2Extension::ArbitraryDecomposition],
    ));

    // A kernel of each kind, and 9-7.
    let steps = [
        GeneralEncodeReversibleStep::new(3, 0, &[-7, 3]),
        GeneralEncodeReversibleStep::new(3, 4, &[1, 1]),
    ];
    let components = [
        own.with_kernel(GeneralEncodeKernel::Reversible(
            GeneralEncodeReversibleKernel::new(false, &steps),
        )),
        own.with_kernel(GeneralEncodeKernel::Irreversible(
            GeneralEncodeIrreversibleKernel::new(false, 1.12, &[&[-0.4], &[0.25, 0.05]]),
        )),
        own,
    ];
    streams.push(encoded(
        "kernels",
        CLASSIC,
        [reversible, derived, expounded],
        GeneralEncodePart2::default().with_components(&components),
        &[Part2Extension::WholeSampleSymmetricKernel],
    ));

    // Raw bits from the third bit-plane. The first layer ends in the cleanup pass
    // of the second, before any of them.
    streams.push(encoded(
        "bypass start",
        BYPASS,
        [reversible, derived, expounded],
        GeneralEncodePart2::default().with_bypass_start(GeneralEncodeBypassStart::ThirdBitplane),
        &[Part2Extension::BlockCoderExtensions],
    ));
    for (fixture, used) in [
        (
            capi::offset_and_deadzone_fixture(),
            vec![
                Part2Extension::VariableDcOffset,
                Part2Extension::VariableScalarQuantisation,
                Part2Extension::PrecinctLengths,
            ],
        ),
        (
            capi::precinct_length_fixture(),
            vec![Part2Extension::PrecinctLengths],
        ),
    ] {
        streams.push(Encoded {
            name: format!("Part 2, {}", fixture.name),
            bytes: fixture.bytes,
            used,
        });
    }
    // CAP declares Part 2 as well, alone and beside Part 15.
    for high_throughput in [false, true] {
        let mut spec = spread(ProgressionOrder::Rpcl);
        (spec.tile_parts, spec.packet_lengths) = (1, Lengths::Plt);
        if high_throughput {
            (spec.irreversible, spec.code_block_style) = (true, 0x40);
        }
        let bytes = codestream::part2_fixture::with_precinct_lengths_in_tile_parts(
            &super::super::stream(&spec, 3),
            2,
        );
        streams.push(Encoded {
            name: format!("Part 2, precinct lengths and CAP, {high_throughput}"),
            bytes: with_part2_capability(&bytes),
            used: vec![Part2Extension::PrecinctLengths],
        });
    }
    streams.push(Encoded {
        name: "Part 2, bypass start of one tile".into(),
        bytes: bypass_start_of_one_tile(),
        used: vec![Part2Extension::BlockCoderExtensions],
    });
    streams
}

/// The marker segment of `code` in the main header of `bytes`, or where it
/// would follow SIZ.
fn main_segment(bytes: &[u8], code: u16) -> core::ops::Range<usize> {
    let word = |at: usize| u16::from_be_bytes([bytes[at], bytes[at + 1]]);
    let after = |at: usize| at + 2 + usize::from(word(at + 2));
    let mut at = 2;
    while word(at) != 0xff90 {
        if word(at) == code {
            return at..after(at);
        }
        at = after(at);
    }
    after(2)..after(2)
}

/// A codestream whose CAP, new or not, has bit 15 of Ccap^2 too: code-blocks
/// may be coded by the extensions of Annex P, though none is.
fn with_part2_capability(bytes: &[u8]) -> Vec<u8> {
    let cap = main_segment(bytes, 0xff50);
    let (mut pcap, mut values) = (1_u32 << 30, vec![0x80, 0x00]);
    if !cap.is_empty() {
        let old = &bytes[cap.clone()];
        pcap |= u32::from_be_bytes(old[4..8].try_into().unwrap());
        values.extend(&old[8..]);
    }
    let mut segment = vec![0xff, 0x50];
    segment.extend((values.len() as u16 + 6).to_be_bytes());
    segment.extend(pcap.to_be_bytes());
    segment.extend(values);
    let mut bytes = bytes.to_vec();
    bytes.splice(cap, segment);
    bytes[6] |= 0xc0;
    bytes
}

/// Four tiles, of which COD of the last alone has raw bits from the third
/// bit-plane.
fn bypass_start_of_one_tile() -> Vec<u8> {
    let quantization = [GeneralEncodeQuantization::Reversible; 3];
    let [plain, early] = [
        GeneralEncodePart2::default(),
        GeneralEncodePart2::default().with_bypass_start(GeneralEncodeBypassStart::ThirdBitplane),
    ]
    .map(|part2| encoded("", BYPASS, quantization, part2, &[]).bytes);
    let mut parts = [&plain, &early].map(|bytes| {
        let number = |at: usize| u32::from_be_bytes(bytes[at..at + 4].try_into().unwrap());
        let mut parts = Vec::new();
        let mut at = main_segment(bytes, 0xff90).start;
        while bytes[at..at + 2] != [0xff, 0x90] {
            at += 2 + usize::from(u16::from_be_bytes([bytes[at + 2], bytes[at + 3]]));
        }
        while bytes[at..at + 2] == [0xff, 0x90] {
            let end = at + number(at + 6) as usize;
            parts.push(bytes[at..end].to_vec());
            at = end;
        }
        parts
    });
    let [plain_parts, early_parts] = &mut parts;
    let mut output = plain[..plain.len() - 2 - plain_parts.concat().len()].to_vec();
    for (part, early_part) in plain_parts.iter().zip(early_parts) {
        if part[4..6] != [0, 3] {
            output.extend(part);
            continue;
        }
        if part[10] == 0 {
            let cod = main_segment(&early, 0xff52);
            early_part.splice(12..12, early[cod].iter().copied());
            let length = early_part.len() as u32;
            early_part[6..10].copy_from_slice(&length.to_be_bytes());
        }
        output.extend(&*early_part);
    }
    output.extend([0xff, 0xd9]);
    with_part2_capability(&output)
}

/// Each codestream with its name and its number of components.
pub(in crate::data_bins::tests) fn encoded_streams() -> Vec<(String, Vec<u8>, u16)> {
    let streams = streams().into_iter();
    streams.map(|own| (own.name, own.bytes, 3)).collect()
}

/// The codestream of a client that holds only some headers uses no more of
/// Part 2 than those do, and Rsiz says so. Held whole, it is as the original.
#[test]
fn rsiz_declares_what_the_held_headers_use() {
    let fixture = capi::precinct_length_fixture().bytes;
    let rsiz = |bytes: &[u8]| u16::from_be_bytes([bytes[6], bytes[7]]);
    let mut unused = stream(&spread(ProgressionOrder::Lrcp), 3);
    unused[6..8].copy_from_slice(&0x8001_u16.to_be_bytes());
    let refusal = SourceDecoder::open(SliceSource::new(&unused)).err();
    let refusal = refusal.expect("a codestream without what it declares");

    for form in FORMS {
        let bin = |tile| match form {
            DataBinForm::Tiles => DataBin::Tile(tile),
            _ => DataBin::TileHeader(tile),
        };
        let index = DataBinIndex::open(SliceSource::new(&fixture)).unwrap();
        let whole = Client::whole(&index, form);
        assert_eq!(rsiz(&fixture), 0x8000);
        assert_eq!(rsiz(&rebuilt(whole.rebuild(form)).bytes), 0);
        // Only the main header, and then the first tile without its lengths.
        let mut client = Client::default();
        let main = whole.get(DataBin::MainHeader).unwrap();
        client.set(DataBin::MainHeader, main.bytes, true);
        let image = rebuilt(client.rebuild(form));
        assert_eq!((rsiz(&image.bytes), image.packets), (0, 0));
        decode(&image.bytes, &planar());
        if form == DataBinForm::Precincts {
            client.set(bin(0), &[], true);
            let image = rebuilt(client.rebuild(form));
            assert_eq!(rsiz(&image.bytes), 0);
            decode(&image.bytes, &planar());
        }

        // What is there of an extension keeps what declares it.
        let bytes = capi::offset_and_deadzone_fixture().bytes;
        let index = DataBinIndex::open(SliceSource::new(&bytes)).unwrap();
        let image = rebuilt(Client::whole(&index, form).rebuild(form));
        assert_eq!(rsiz(&image.bytes), rsiz(&bytes));

        // A codestream that declares what it does not use is refused.
        let mut index = unused.clone();
        index[6..8].fill(0);
        let index = DataBinIndex::open(SliceSource::new(&index)).unwrap();
        let mut client = Client::whole(&index, form);
        let mut main = client.get(DataBin::MainHeader).unwrap().bytes.to_vec();
        main[6..8].copy_from_slice(&0x8001_u16.to_be_bytes());
        client.set(DataBin::MainHeader, &main, true);
        assert_eq!(client.rebuild(form).unwrap_err(), refusal);
    }
}

/// CAP goes with the bits of Rsiz: without its entry for Part 2, and only where
/// it has another.
#[test]
fn cap_declares_what_the_held_headers_use() {
    let streams = streams();
    let find = |name: &str| {
        let found = streams.iter().find(|own| own.name.ends_with(name));
        &found.unwrap().bytes
    };
    let declared = |bytes: &[u8]| {
        let cap = bytes[main_segment(bytes, 0xff50)].to_vec();
        (u16::from_be_bytes([bytes[6], bytes[7]]), cap)
    };
    let classic = find("CAP, false");
    let high_throughput = find("CAP, true");
    let one_tile = find("bypass start of one tile");
    let part2 = [0xff, 0x50, 0, 8, 0x40, 0, 0, 0, 0x80, 0];
    assert_eq!(declared(classic), (0xc000, part2.to_vec()));
    let (rsiz, both) = declared(high_throughput);
    assert_eq!(
        (rsiz, &both[..8]),
        (0xc000, &[0xff, 0x50, 0, 10, 0x40, 2, 0, 0][..])
    );
    let mut part15 = vec![0xff, 0x50, 0, 8, 0, 2, 0, 0];
    part15.extend(&both[10..]);
    assert_eq!(declared(one_tile), (0xc000, part2.to_vec()));

    for form in FORMS {
        let whole = |bytes: &[u8]| {
            Client::whole(&DataBinIndex::open(SliceSource::new(bytes)).unwrap(), form)
        };
        let rebuild = |client: &Client| rebuilt(client.rebuild(form)).bytes;
        assert_eq!(declared(&rebuild(&whole(classic))), (0, vec![]));
        assert_eq!(
            declared(&rebuild(&whole(high_throughput))),
            (0x4000, part15.clone())
        );
        // The extension comes with the header of the last tile.
        let mut client = whole(one_tile);
        assert_eq!(declared(&rebuild(&client)), (0xc000, part2.to_vec()));
        for bins in client.0.range_mut(1..=2).map(|(_, bins)| bins) {
            bins.remove(&3);
        }
        let image = rebuild(&client);
        assert_eq!(declared(&image), (0, vec![]));
        decode(&image, &planar());
    }
}

/// The extensions change samples and coefficients, never what a packet is. So
/// data-bins hold and rebuild these codestreams as they do any other.
#[test]
fn an_encoded_part_2_codestream_is_rebuilt() {
    for Encoded { name, bytes, used } in &streams() {
        let info = inspect(bytes, &InspectOptions::default()).unwrap();
        let part2 = info.codestream.unwrap().part2.unwrap();
        let expected: BTreeSet<_> = used.iter().map(|own| own.name()).collect();
        let found = part2.used.iter().map(|own| own.name());
        assert_eq!(found.collect::<BTreeSet<_>>(), expected, "{name}");

        let index = DataBinIndex::open(SliceSource::new(bytes)).unwrap();
        let original = decode(bytes, &planar());
        for form in FORMS {
            let image = rebuilt(Client::whole(&index, form).rebuild(form));
            assert!(image.is_complete(), "{name} {form:?}");
            assert_eq!(decode(&image.bytes, &planar()), original, "{name} {form:?}");
        }

        let form = DataBinForm::Precincts;
        let whole = Client::whole(&index, form);
        let mut client = whole.clone();
        keep_layers(&index, &mut client, |_| 1);
        let image = rebuilt(client.rebuild(form));
        assert!(image.absent_packets > 0, "{name}");
        let mut options = planar();
        options.max_quality_layers = Some(1);
        let expected = decode(bytes, &options);
        assert_ne!(expected, original, "{name}");
        assert_eq!(decode(&image.bytes, &planar()), expected, "{name}");

        let mut client = whole.clone();
        keep_layers(&index, &mut client, |place| {
            2 * u64::from(place.resolution < 2)
        });
        let image = rebuilt(client.rebuild(form));
        let mut options = planar();
        options.resolution = ResolutionLevel::Reduced { discard_levels: 1 };
        let expected = decode(bytes, &options);
        assert_eq!(decode(&image.bytes, &options), expected, "{name}");

        // One window, with what its plan names and no more.
        let window = DataBinWindow::new(0, [8, 6], [20, 17]);
        let mut client = Client::default();
        let plan = index.tiles().unwrap().plan(&window).unwrap();
        for step in plan.precinct_steps() {
            let held = whole.get(step.bin).unwrap();
            client.set(step.bin, held.bytes, held.complete);
        }
        let image = rebuilt(client.rebuild(form));
        assert!(image.absent_packets > 0, "{name}");
        let mut options = planar();
        options.region = Some(Region {
            x: 8,
            y: 6,
            width: 12,
            height: 11,
        });
        let expected = decode(bytes, &options);
        assert_eq!(decode(&image.bytes, &options), expected, "{name}");
    }
}
