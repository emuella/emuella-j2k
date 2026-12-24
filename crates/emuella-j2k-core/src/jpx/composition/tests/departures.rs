//! Files that break rules of Annex M and leave their pictures certain, by every
//! route that gives samples. `docs/jpx.md` has the clauses and the reasons.

use super::super::super::layer::tests::{requirements, words};
use super::threads::{O, SEEN, extension, runs, stay, thread};
use super::*;
use JpxRule::*;

/// Every rule, in the order in which a reading finds them.
const RULES: [JpxRule; 7] = [
    RequirementsAfterFileType,
    MinorVersion,
    CrossReferencePlace,
    ExtensionMetadataPlace,
    FragmentsListed,
    BaselineFragmentOrder,
    BaselineHeaderPosition,
];

/// A file of the baseline brand that breaks `rules` and no other. Its first
/// codestream is in two pieces, and its first layer has a colour of its own,
/// sYCC, for luminance alone. Two threads follow the composition.
fn breaks(rules: &[JpxRule]) -> Vec<u8> {
    let has = |rule| rules.contains(&rule);
    let streams = [[1, 128, 128], [11; 3], [12; 3], [21; 3], [22; 3]];
    let streams = streams.map(|one| {
        let planes = one.map(|sample| [sample]);
        Stream::new((1, 1), &planes.each_ref().map(|one| plane(8, one)))
    });
    let mut file = [
        boxed(b"jP  ", &[13, 10, 0x87, 10]),
        boxed(
            b"ftyp",
            &[
                &b"jpx \0\0\0"[..],
                &[u8::from(!has(MinorVersion))],
                b"jpx jpxb",
            ]
            .concat(),
        ),
    ]
    .concat();
    if has(RequirementsAfterFileType) {
        file.extend(boxed(b"free", b""));
    }
    // Pieces in order are feature 13, and out of order 14.
    let swapped = has(BaselineFragmentOrder);
    let used = if swapped { 14 } else { 13 };
    let listed = if has(FragmentsListed) {
        27 - used
    } else {
        used
    };
    file.extend(requirements(&[1, 2, 9, listed]));

    let header = boxed(b"jp2h", &[&streams[0].image[..], &space(16)].concat());
    let color = &space(18)[8..];
    let (head, tail) = streams[0].bytes.split_at(20);
    let pieces = if swapped { [tail, head] } else { [head, tail] };
    let data = boxed(b"mdat", &[color, pieces[0], pieces[1]].concat());
    let late = has(BaselineHeaderPosition);
    let at = file.len() + if late { 0 } else { header.len() } + 8;
    let order = if late { [data, header] } else { [header, data] };
    file.extend(order.concat());

    let list = |pieces: &[(usize, usize)]| {
        let mut list = words(&[pieces.len() as u16]);
        for (offset, length) in pieces {
            list.extend((*offset as u64).to_be_bytes());
            list.extend((*length as u32).to_be_bytes());
            list.extend([0, 0]);
        }
        boxed(b"flst", &list)
    };
    let own = if has(CrossReferencePlace) {
        let reference = [&b"colr"[..], &list(&[(at, color.len())])].concat();
        boxed(b"cref", &reference)
    } else {
        space(18)
    };
    file.extend(boxed(b"jpch", &[]));
    file.extend(boxed(b"jplh", &colours(&[own])));
    let composition = [copt((4, 1), 0), inst(SEEN, &[&[0, 0, stay(10), 0]])];
    file.extend(boxed(b"comp", &composition.concat()));
    let first = inst(SEEN, &[&[1, 0, stay(5), 0], &[2, 0, stay(6), 0]]);
    let second = inst(SEEN, &[&[3, 0, 7, 0], &[1, 0, stay(8), 0]]);
    let extension = extension(2, 2, 30, &[(1, first), (1, second)]);
    if has(ExtensionMetadataPlace) {
        // Before every box of the groups, and so in the middle of each.
        let label = boxed(b"lbl ", b"x");
        let mut contents = vec![];
        let mut rest = &extension[8..];
        while !rest.is_empty() {
            let length = u32::from_be_bytes(*rest.first_chunk().unwrap()) as usize;
            let (one, after) = rest.split_at(length);
            if matches!(&one[4..8], b"jplh" | b"inst") {
                contents.extend(&label);
            }
            contents.extend(one);
            rest = after;
        }
        file.extend(boxed(b"jclx", &contents));
    } else {
        file.extend(extension);
    }
    let start = at + color.len();
    let table = if swapped {
        [(start + tail.len(), head.len()), (start, tail.len())]
    } else {
        [(start, head.len()), (start + head.len(), tail.len())]
    };
    file.extend(boxed(b"ftbl", &list(&table)));
    for stream in &streams[1..] {
        file.extend(boxed(b"jp2c", &stream.bytes));
    }
    file
}

/// The samples of `file` by every route, and the rules that it breaks as the
/// one reading of it reports them.
#[track_caller]
fn gives_all(file: &[u8], rules: &[JpxRule]) {
    let jpx = read_jpx(file, &JpxLimits::default()).unwrap();
    let found = jpx.departures().iter().map(|one| one.rule);
    assert_eq!(found.collect::<Vec<_>>(), rules);
    assert!(jpx.departures().iter().all(|one| one.doubt.is_none()));

    let components = DecodeOptions::default().with_mode(DecodeMode::Components);
    let coded = [[1, 128, 128], [11; 3], [12; 3], [21; 3], [22; 3]];
    // sYCC with both colour differences at 128 is grey (Part 1, I.5.3.3).
    let rendered = [1, 11, 12, 21, 22];
    for (index, (coded, grey)) in coded.into_iter().zip(rendered).enumerate() {
        let bytes = read_jpx_codestream(&jpx, index).unwrap();
        let image = decode(&bytes, &components).unwrap();
        assert_eq!(samples(&image), coded.map(|one| [one]));
        let layer = decode_jpx_layer(&jpx, index, &DecodeOptions::default()).unwrap();
        assert_eq!(samples(&layer), [[grey]; 3]);
    }

    let primary = (0, 10, &[1, O, O, O][..]);
    runs(&play(file).unwrap(), &[primary]);
    runs(&thread(file, 0).unwrap(), &[primary]);
    runs(
        &thread(file, 1).unwrap(),
        &[primary, (30, 5, &[1, 11, O, O]), (35, 6, &[1, 11, 21, O])],
    );
    runs(
        &thread(file, 2).unwrap(),
        &[primary, (30, 7, &[1, O, O, 12]), (37, 8, &[1, 22, O, O])],
    );
}

#[test]
fn every_route_gives_the_same_samples_whatever_rules_are_broken() {
    gives_all(&breaks(&[]), &[]);
    for rule in RULES {
        gives_all(&breaks(&[rule]), &[rule]);
    }
    gives_all(&breaks(&RULES), &RULES);
}

/// Broken rules make nothing else pass: a file that is cut is refused as it
/// would be without them.
#[test]
fn a_cut_file_is_refused_with_its_rules_broken() {
    for rules in [&[][..], &RULES] {
        let file = breaks(rules);
        for end in 0..file.len() {
            assert!(read_jpx(&file[..end], &JpxLimits::default()).is_err());
        }
    }
}

/// M.11.4 (page 188): nothing says that a `comp` box has the box that a `cref`
/// box in it refers to, so no route gives a sample.
#[test]
fn a_composition_by_reference_is_refused_by_every_route() {
    let mut file = composed(&[copt((1, 1), 0)], &[grey((1, 1), &[7])]);
    let set = inst(0, &[&[]]);
    let at = file.len() as u64 + 8;
    file.extend(boxed(b"mdat", &set[8..]));
    let mut list = vec![0, 1];
    list.extend(at.to_be_bytes());
    list.extend((set.len() as u32 - 8).to_be_bytes());
    list.extend([0, 0]);
    let reference = [&b"inst"[..], &boxed(b"flst", &list)].concat();
    let own = boxed(b"comp", &copt((1, 1), 0));
    let start = file.windows(own.len()).position(|one| one == own).unwrap();
    let mut whole = boxed(
        b"comp",
        &[copt((1, 1), 0), boxed(b"cref", &reference)].concat(),
    );
    // The composition goes to the end, and a box as long is left in its place.
    file.splice(start..start + own.len(), boxed(b"free", &own[8..]));
    file.append(&mut whole);

    let jpx = read_jpx(&file, &JpxLimits::default()).unwrap();
    let [departure] = jpx.departures() else {
        panic!("{:?}", jpx.departures());
    };
    assert_eq!(departure.rule, CrossReferencePlace);
    assert_eq!(departure.doubt, Some(departure.offset));
    let (options, limits) = (DecodeOptions::default(), JpxFrameLimits::default());
    unsupported_by(read_jpx_codestream(&jpx, 0), "M.11.4");
    unsupported_by(decode_jpx_layer(&jpx, 0, &options), "M.11.4");
    unsupported_by(compose_jpx(&jpx, &options, &limits).map(|_| ()), "M.11.4");
    unsupported_by(
        compose_jpx_thread(&jpx, 0, &options, &limits).map(|_| ()),
        "M.11.4",
    );
}
