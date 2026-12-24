//! Compositing Layer Extensions boxes, made by hand.

use super::*;

/// A Compositing Layer Extensions Info box: repetitions, codestream headers,
/// layer headers, threads and pictures, and the time of the first.
fn info(counts: [u32; 5], start: Option<u32>) -> Vec<u8> {
    let fields = counts.into_iter().chain(start);
    let fields = fields.flat_map(u32::to_be_bytes).collect::<Vec<_>>();
    boxed(b"jlxi", &fields)
}

fn extension(counts: [u32; 5], start: Option<u32>, rest: &[Vec<u8>]) -> Vec<u8> {
    superbox(b"jclx", &[info(counts, start), rest.concat()])
}

fn codestreams(count: usize) -> Vec<u8> {
    boxed(b"jp2c", &stream(4, 3, 1, &[])).repeat(count)
}

fn registered(codestreams: &[u8]) -> Vec<u8> {
    let mut contents = vec![0, 1, 0, 1];
    for number in codestreams {
        contents.extend([0, *number, 1, 1, 0, 0]);
    }
    boxed(b"creg", &contents)
}

/// A header of a layer whose colourspace is this one.
fn layer(space: u8, rest: &[Vec<u8>]) -> Vec<u8> {
    let colours = superbox(b"cgrp", &[enumerated(space)]);
    superbox(b"jplh", &[colours, rest.concat()])
}

fn codestream(width: u8) -> Vec<u8> {
    superbox(b"jpch", &[ihdr(width, 3, 1, 7)])
}

/// A file with one codestream header and one layer header at its top level, and
/// so many codestreams.
fn extended(top: Vec<u8>, extensions: &[Vec<u8>], count: usize) -> Vec<u8> {
    let composition = superbox(b"comp", &[copt(0), inst(&[0; 8], &[])]);
    let boxes = [
        grey_header(),
        codestream(1),
        top,
        composition,
        extensions.concat(),
        codestreams(count),
    ];
    file(&[], &boxes)
}

fn set() -> Vec<u8> {
    inst(&[0, 1, 0, 0, 0, 0, 0, 0], &[1, 2])
}

/// The indices on page 224, each worked by hand. The last box leaves its
/// repetitions to the codestreams.
#[test]
fn headers_repeat_in_the_order_of_their_numbers() {
    let first = [codestream(5), codestream(6), layer(16, &[])];
    let second = [codestream(7), layer(18, &[])];
    let extensions = [
        extension([2, 2, 1, 0, 0], None, &first),
        extension([0, 1, 1, 0, 0], None, &second),
    ];
    let input = extended(layer(17, &[]), &extensions, 8);
    let file = read(&input).unwrap();
    assert_eq!((file.layers, file.layer_count()), (1, 6));
    assert_eq!((file.layer_extensions, file.extensions.len()), (2, 2));
    assert_eq!(
        (file.codestream_headers.len(), file.layer_headers.len()),
        (1, 1)
    );
    let places = file.extensions.iter();
    let places = places.map(|one| (one.repetitions, one.first_codestream, one.first_layer));
    assert_eq!(places.collect::<Vec<_>>(), [(2, 1, 1), (3, 5, 3)]);
    let mut widths = (0..9).map(|index| file.image_header(index).map(|one| one.width));
    let expected = [1, 5, 6, 5, 6, 7, 7, 7].map(Some);
    assert_eq!(widths.clone().take(8).collect::<Vec<_>>(), expected);
    assert_eq!(widths.next_back(), Some(None));
    let mut spaces = (0..7).map(|index| {
        let one = file.color_specifications(index).first()?;
        Some(matches!(
            one.method,
            JpxColorMethod::Enumerated { space: 16, .. }
        ))
    });
    let expected = [false, true, true, false, false, false].map(Some);
    assert_eq!(spaces.clone().take(6).collect::<Vec<_>>(), expected);
    assert_eq!(spaces.next_back(), Some(None));
    // Without registration, layer n is codestream n.
    assert_eq!(file.layer_codestreams(5), [5]);
    assert_eq!(file.layer_codestreams(6), [0; 0]);
    assert_eq!(file.presentation_threads(), 0);

    // Not a whole number of times, more layers than codestreams, and a stated
    // number that is not that of the codestreams.
    refused(
        &extended(layer(17, &[]), &extensions[..1], 4),
        "a jpch box for each codestream",
    );
    let odd = [extension([0, 2, 1, 0, 0], None, &first)];
    refused(&extended(layer(17, &[]), &odd, 4), "a jpch box for each");
    let layers = [codestream(5), layer(16, &[]), layer(16, &[])];
    let many = [extension([2, 1, 2, 0, 0], None, &layers)];
    refused(&extended(layer(17, &[]), &many, 3), "more layers than");
    // None at all.
    let input = extended(layer(17, &[]), &odd, 1);
    let file = read(&input).unwrap();
    assert_eq!((file.extensions[0].repetitions, file.layer_count()), (0, 1));
    assert!(file.image_header(1).is_none() && file.color_specifications(1).is_empty());
}

/// Cmap of page 224: numbers of the top level stay, and those after them are of
/// the headers of the box, for each repetition.
#[test]
fn a_registration_follows_the_repetition() {
    let top = || layer(17, &[registered(&[0])]);
    let headers = |numbers: &[u8]| {
        let own = superbox(b"jplh", &[registered(numbers)]);
        [codestream(5), codestream(6), own]
    };
    let mut extensions = vec![extension([2, 2, 1, 0, 0], None, &headers(&[2, 0, 1]))];
    let input = extended(top(), &extensions, 5);
    let file = read(&input).unwrap();
    assert_eq!(file.layer_count(), 3);
    assert_eq!(file.layer_codestreams(0), [0]);
    assert_eq!(file.layer_codestreams(1), [2, 0, 1]);
    assert_eq!(file.layer_codestreams(2), [4, 0, 3]);
    // The box itself is as it is.
    let registration = file.registration(2).unwrap();
    assert_eq!(registration.codestreams[0].codestream, 2);

    // After other headers the range that is stated and the mapping are not of
    // the same numbers, so only the top level is certain.
    let own = superbox(b"jplh", &[registered(&[0, 0])]);
    let certain = extension([2, 1, 1, 0, 0], None, &[codestream(7), own]);
    extensions.push(certain);
    let input = extended(top(), &extensions, 7);
    let file = read(&input).unwrap();
    assert_eq!(file.layer_codestreams(4), [0, 0]);
    for number in [1, 5] {
        let own = superbox(b"jplh", &[registered(&[0, number])]);
        extensions[1] = extension([2, 1, 1, 0, 0], None, &[codestream(7), own]);
        let input = extended(top(), &extensions, 7);
        let file = read(&input).unwrap();
        assert_eq!(file.layer_codestreams(3), [0; 0]);
        let refusal = refusal(layer_codestreams(&file, 3));
        assert!(refusal.starts_with("unsupported: the creg box of layer 3 names"));
        assert_eq!(layer_codestreams(&file, 2).unwrap(), [4, 0, 3]);
    }
    for number in [2, 4, 6] {
        let own = superbox(b"jplh", &[registered(&[0, number])]);
        extensions[1] = extension([2, 1, 1, 0, 0], None, &[codestream(7), own]);
        refused(&extended(top(), &extensions, 7), "that is not there");
    }

    let beyond = [extension([2, 2, 1, 0, 0], None, &headers(&[3]))];
    refused(&extended(top(), &beyond, 5), "that is not there");
    let own = [superbox(b"jplh", &[registered(&[1])])];
    let none = [extension([2, 0, 1, 0, 0], None, &own)];
    refused(&extended(top(), &none, 1), "that is not there");
    // All layers have a registration, or none.
    let own = headers(&[0]);
    let one = [extension([2, 2, 1, 0, 0], None, &own)];
    refused(&extended(layer(17, &[]), &one, 5), "no creg box");
    let one = [extension(
        [2, 1, 1, 0, 0],
        None,
        &[own[0].clone(), layer(17, &[])],
    )];
    refused(&extended(top(), &one, 3), "no creg box");
}

/// A few bytes state billions of layers, and nothing is held for each.
#[test]
fn repetitions_are_not_expanded() {
    let top = layer(17, &[registered(&[0])]);
    let own = superbox(b"jplh", &[registered(&[0])]);
    let label = boxed(b"lbl ", b"");
    let extension = |repetitions| {
        let boxes = [own.clone(), own.clone(), label.clone()];
        extension([repetitions, 0, 2, 0, 0], None, &boxes)
    };
    let many = vec![extension(u32::MAX); 3];
    let input = extended(top.clone(), &many, 1);
    let file = read(&input).unwrap();
    let count = 1 + 6 * (u32::MAX as usize);
    assert_eq!(file.layer_count(), count);
    assert_eq!(file.layer_codestreams(count - 1), [0]);
    assert!(file.registration(count).is_none());
    assert_eq!(file.metadata.len(), 3);
    // Only the last could leave it out, and only to codestream headers.
    refused(
        &extended(top, &[extension(0)], 1),
        "to jpch boxes that are not",
    );
    let one = [codestream(5), layer(17, &[])];
    let one = [super::extensions::extension(
        [u32::MAX, 1, 1, 0, 0],
        None,
        &one,
    )];
    refused(&extended(layer(17, &[]), &one, 2), "a jpch box for each");
}

#[test]
fn groups_are_layers_and_the_instructions_after_them() {
    let own = || layer(17, &[]);
    let rest = |last: &[Vec<u8>]| {
        let boxes = [
            codestream(5).repeat(5),
            own(),
            own(),
            set(),
            set(),
            own(),
            set(),
        ];
        [&boxes[..], last].concat()
    };
    let boxes = rest(&[own(), own()]);
    let one = extension([3, 5, 5, 2, 9], Some(70), &boxes);
    let input = extended(own(), &[one], 16);
    let file = read(&input).unwrap();
    let found = &file.extensions[0];
    assert_eq!(
        (found.threads, found.frames, found.start),
        (2, Some(9), Some(70))
    );
    assert_eq!(file.presentation_threads(), 2);
    let groups = found.groups.iter();
    let groups = groups.map(|one| (one.layer_headers.clone(), one.instruction_sets.len()));
    assert_eq!(
        groups.collect::<Vec<_>>(),
        [(0..2, 2), (2..3, 1), (3..5, 0)]
    );

    let refuse = |counts, start, boxes: &[Vec<u8>], count, expected: &str| {
        let one = extension(counts, start, boxes);
        refused(&extended(own(), &[one], count), expected);
    };
    let counts = "that its jlxi box counts";
    refuse([3, 4, 5, 2, 9], Some(70), &boxes, 16, counts);
    refuse([3, 5, 4, 2, 9], Some(70), &boxes, 16, counts);
    refuse([3, 5, 5, 3, 9], Some(70), &boxes, 16, counts);
    refuse([3, 5, 5, 1, 9], Some(70), &boxes, 16, counts);
    refuse([3, 5, 5, u32::MAX, 9], Some(70), &boxes, 16, counts);
    refuse([3, 5, 5, 2, 9], None, &boxes, 16, "shorter than its fields");
    let length = "the length of a jlxi box";
    refuse([3, 5, 5, 0, 9], Some(70), &boxes, 16, length);
    let one = [codestream(5), own()];
    refuse([1, 1, 1, 0, 0], Some(0), &one, 2, length);
    let mut one = vec![codestream(5), set(), own()];
    refuse([1, 1, 1, 1, 0], Some(0), &one, 2, "before the jplh boxes");
    one.swap(1, 2);
    one.push(codestream(5));
    refuse(
        [1, 2, 1, 1, 0],
        Some(0),
        &one,
        3,
        "after a box of another type",
    );
    let one = [codestream(5), boxed(b"lbl ", b""), codestream(5), own()];
    refuse(
        [1, 2, 1, 0, 0],
        None,
        &one,
        3,
        "after a box of another type",
    );
    refuse([1, 0, 0, 0, 0], None, &[], 1, "no jplh box");
    let one = [own(), info([1, 0, 1, 0, 0], None)];
    refuse([1, 0, 1, 0, 0], None, &one, 1, "jlxi box cannot be");
    let bare = superbox(b"jclx", &[own(), info([1, 0, 1, 0, 0], None)]);
    refused(
        &extended(own(), &[bare], 1),
        "does not begin with a jlxi box",
    );
    let empty = boxed(b"jclx", &[]);
    refused(
        &extended(own(), &[empty], 1),
        "does not begin with a jlxi box",
    );
    let short = superbox(b"jclx", &[boxed(b"jlxi", &[0; 19]), own()]);
    refused(&extended(own(), &[short], 1), "shorter than its fields");

    // What only the last box can leave out.
    let one = [codestream(5), own(), set()];
    let good = extension([1, 1, 1, 1, 1], Some(0), &one);
    for counts in [[0, 1, 1, 1, 1], [1, 1, 1, 1, 0]] {
        let open = extension(counts, Some(0), &one);
        assert!(read(&extended(own(), &[good.clone(), open.clone()], 3)).is_ok());
        let input = extended(own(), &[open, good.clone()], 3);
        refused(&input, "that is not the last does not state");
    }
    // Pictures without threads are not a contradiction that anything depends on.
    let one = extension([1, 1, 1, 0, 0], None, &one[..2]);
    assert!(read(&extended(own(), &[one.clone(), one], 3)).is_ok());
}

#[test]
fn an_extension_is_after_what_it_extends() {
    let own = || layer(17, &[]);
    let extension = extension([1, 1, 1, 0, 0], None, &[codestream(5), own()]);
    let mut boxes = vec![
        grey_header(),
        codestream(1),
        own(),
        superbox(b"comp", &[copt(0), inst(&[0; 8], &[])]),
        extension,
        codestreams(2),
    ];
    assert!(read(&file(&[], &boxes)).is_ok());
    for missing in 1..=3 {
        let mut boxes = boxes.clone();
        let late = boxes.remove(missing);
        boxes.push(late);
        refused(&file(&[], &boxes), "a jclx box cannot be before");
    }
    for late in [codestream(1), own()] {
        boxes.push(late);
        refused(&file(&[], &boxes), "after a jclx box");
        boxes.pop();
    }
    boxes.push(boxes[3].clone());
    refused(&file(&[], &boxes), "a second comp box");
    // It is not in another box.
    let inside = superbox(b"asoc", &[boxes[4].clone(), boxes[4].clone()]);
    let input = file(&[], &[grey_header(), inside, codestreams(1)]);
    refused(&input, "a jclx box cannot be");
}

/// A header that is repeated is checked as any other.
#[test]
fn a_repeated_header_that_contradicts_itself_is_refused() {
    let own = || layer(17, &[]);
    let with = |codestream: Vec<u8>, layer: Vec<u8>| {
        let one = extension([1, 1, 1, 0, 0], None, &[codestream, layer]);
        extended(own(), &[one], 2)
    };
    let mapping = superbox(b"jpch", &[boxed(b"cmap", &[0, 0, 1, 0])]);
    refused(&with(mapping, own()), "a cmap box uses");
    let twice = superbox(b"jpch", &[ihdr(1, 1, 1, 7), ihdr(1, 1, 1, 7)]);
    refused(&with(twice, own()), "a second ihdr box");
    let twice = superbox(b"jplh", &[boxed(b"opct", &[0]), boxed(b"opct", &[0])]);
    refused(&with(codestream(1), twice), "a second opct box");
}

/// Pages 224 and 225: a number of what is repeated follows the repetition.
#[test]
fn metadata_is_of_the_repetitions_that_it_is_in() {
    let list = |numbers: &[[u8; 2]]| {
        let entries = numbers
            .iter()
            .flat_map(|&[kind, number]| [kind, 0, 0, number]);
        boxed(b"nlst", &entries.collect::<Vec<_>>())
    };
    let label = |text: &[u8]| boxed(b"lbl ", text);
    // Codestreams 0, 1 and 2, layers 0 and 1, and the result.
    let all = || list(&[[1, 0], [1, 1], [1, 2], [2, 0], [2, 1], [0, 0]]);
    let first = [codestream(5), codestream(6), layer(17, &[])];
    let second = [
        superbox(b"jpch", &[label(b"a")]),
        codestream(5),
        superbox(b"asoc", &[all(), label(b"b")]),
        layer(17, &[superbox(b"asoc", &[all(), label(b"c")])]),
        label(b"d"),
    ];
    let top = layer(17, &[superbox(b"asoc", &[all(), label(b"e")])]);
    let extensions = [
        extension([2, 2, 1, 0, 0], None, &first),
        extension([3, 2, 1, 0, 0], None, &second),
    ];
    let input = extended(top, &extensions, 11);
    let file = read(&input).unwrap();
    let place = |text: &[u8]| {
        let found = |one: &JpxMetadataBox<'_>| match &one.contents {
            JpxMetadata::Label(label) => label.as_bytes() == text,
            _ => false,
        };
        file.metadata.iter().find(|one| found(one)).unwrap().place
    };
    let header =
        |extension, header| JpxMetadataPlace::ExtensionCodestreamHeader { extension, header };
    assert_eq!(place(b"a"), header(1, 0));
    assert_eq!(place(b"b"), JpxMetadataPlace::LayerExtension(1));
    let (extension, header) = (1, 0);
    let inside = JpxMetadataPlace::ExtensionLayerHeader { extension, header };
    assert_eq!(place(b"c"), inside);
    assert_eq!(place(b"d"), JpxMetadataPlace::LayerExtension(1));

    let lists = (0..file.metadata.len())
        .filter(|&index| matches!(file.metadata[index].contents, JpxMetadata::NumberList(_)))
        .collect::<Vec<_>>();
    assert_eq!(lists.len(), 3);
    let entities = |codestreams: [u32; 3], layers: [u32; 2]| {
        let mut list = codestreams.map(JpxEntity::Codestream).to_vec();
        list.extend(layers.map(JpxEntity::Layer));
        list.push(JpxEntity::RenderedResult);
        Some(list)
    };
    // The top level has 1 codestream and 1 layer, and the box before 4 and 2.
    assert_eq!(file.entities(lists[0], 0), entities([0, 1, 2], [0, 1]));
    assert_eq!(file.entities(lists[0], 1), None);
    for list in &lists[1..] {
        assert_eq!(file.entities(*list, 0), entities([0, 5, 6], [0, 3]));
        assert_eq!(file.entities(*list, 2), entities([0, 9, 10], [0, 5]));
        assert_eq!(file.entities(*list, 3), None);
    }
    assert_eq!(file.entities(lists[2] + 1, 0), None);
    assert_eq!(file.entities(file.metadata.len(), 0), None);
}

/// M.11.21 admits a Cross-Reference box beside the headers, for metadata that
/// is elsewhere, and none for what makes the box.
#[test]
fn a_cross_reference_is_only_for_metadata() {
    let own = || layer(17, &[]);
    let file = |kind: &'static [u8; 4], length: usize| {
        with_data(b"a label", |at| {
            let rest = [codestream(5), own(), cref(kind, &[(at, length, 0)])];
            vec![
                codestream(1),
                own(),
                superbox(b"comp", &[copt(0), inst(&[0; 8], &[])]),
                extension([1, 1, 1, 0, 0], None, &rest),
                codestreams(1),
            ]
        })
    };
    let input = file(b"lbl ", 7);
    let found = read(&input).unwrap();
    assert!(found.departures().is_empty());
    assert_eq!(
        found.metadata[0].contents,
        JpxMetadata::Label("a label".into())
    );
    assert_eq!(found.metadata[0].place, JpxMetadataPlace::LayerExtension(0));
    for kind in [b"jpch", b"jplh", b"inst", b"jlxi"] {
        refused(&file(kind, 0), "cannot be");
    }
}

/// Page 223: the groups follow the headers of the codestreams, and one another,
/// and metadata is after them. A Free box is anywhere.
#[test]
fn metadata_among_the_groups_is_a_departure() {
    let own = || layer(17, &[]);
    let good = [codestream(5).repeat(3), own(), own(), set(), set(), own()];
    let file = |at: usize, kind: &[u8; 4]| {
        let mut boxes = good.to_vec();
        boxes.insert(at, boxed(kind, b""));
        extended(own(), &[extension([1, 3, 3, 1, 1], Some(0), &boxes)], 4)
    };
    for at in 1..=good.len() {
        let input = file(at, b"lbl ");
        let found = read(&input).unwrap();
        assert_eq!(
            (found.metadata.len(), found.extensions[0].groups.len()),
            (1, 2)
        );
        if at == good.len() {
            assert!(found.departures().is_empty());
            continue;
        }
        let [departure] = found.departures() else {
            panic!("{at}: {:?}", found.departures());
        };
        let label = input.windows(4).position(|kind| kind == b"lbl ").unwrap();
        assert_eq!(departure.rule, JpxRule::ExtensionMetadataPlace);
        assert_eq!(departure.offset, label as u64 - 4);
        assert_eq!(departure.doubt, None);
        assert!(admit_samples(&found).is_ok());
        assert!(read(&file(at, b"free")).unwrap().departures().is_empty());
    }
}

/// A file with everything that this box can have.
fn rich_extension() -> Vec<u8> {
    let top = superbox(
        b"jplh",
        &[superbox(b"cgrp", &[enumerated(17)]), registered(&[0])],
    );
    let first = [
        codestream(5),
        superbox(
            b"jpch",
            &[
                ihdr(5, 3, 1, 255),
                boxed(b"bpcc", &[3]),
                boxed(b"lbl ", b"two"),
            ],
        ),
        superbox(b"jplh", &[registered(&[1, 0]), boxed(b"opct", &[2, 1, 7])]),
        inst(
            &[0, 0x6a, 0, 1, 0, 0, 0, 1],
            &[4, 5, 6, 1, 0, 0, 1, 1, 0x13],
        ),
        superbox(b"jplh", &[registered(&[2])]),
        set(),
        superbox(
            b"asoc",
            &[boxed(b"nlst", &[1, 0, 0, 1]), boxed(b"lbl ", b"a")],
        ),
    ];
    let second = [superbox(b"jplh", &[registered(&[0])]), set()];
    let extensions = [
        extension([2, 2, 2, 2, 2], Some(3), &first),
        extension([1, 0, 1, 1, 0], Some(9), &second),
    ];
    extended(top, &extensions, 5)
}

#[test]
fn every_truncation_is_refused() {
    let input = rich_extension();
    let file = read(&input).unwrap();
    assert!(file.departures().is_empty());
    assert_eq!((file.layer_count(), file.presentation_threads()), (6, 2));
    assert_eq!(file.layer_codestreams(4), [4]);
    for length in 0..input.len() {
        assert!(!exercise(&input[..length]), "{length} bytes");
    }
}

#[test]
fn no_changed_byte_panics() {
    let input = rich_extension();
    assert!(exercise(&input));
    let mut changed = input.clone();
    for at in 0..input.len() {
        for value in [
            0,
            1,
            0x7f,
            0x80,
            0xff,
            input[at] ^ 1,
            input[at].wrapping_add(8),
        ] {
            changed[at] = value;
            exercise(&changed);
        }
        changed[at] = input[at];
    }
}
