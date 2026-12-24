//! Metadata-bins become the boxes around the codestream.

use super::super::metadata::{boxed, codestream, first_boxes, long_boxed, moved, streamed};
use super::*;

/// What a client holds of a file that is served, or that a test wrote.
fn rebuild(client: &Client) -> Result<DataBinRebuild> {
    let limits = DataBinRebuildLimits::default();
    rebuild_file(&|bin| client.get(bin), DataBinForm::Precincts, &limits)
}

/// The codestream as every file here has it again.
fn plain(client: &Client) -> Vec<u8> {
    rebuilt(client.rebuild(DataBinForm::Precincts)).bytes
}

fn header(name: &[u8; 4], contents: usize) -> Vec<u8> {
    boxed(name, &vec![0; contents])[..8].to_vec()
}

/// A client with the codestream, and with `root` for metadata-bin 0.
fn client(root: &[Vec<u8>]) -> Client {
    let bytes = codestream();
    let index = DataBinIndex::open(SliceSource::new(&bytes)).unwrap();
    let mut client = Client::whole(&index, DataBinForm::Precincts);
    client.set(DataBin::Metadata(0), &root.concat(), true);
    client
}

/// The placeholder of the codestream, whose length no one checks.
fn stream_box() -> Vec<u8> {
    streamed(&header(b"jp2c", 1))
}

#[test]
fn a_served_file_is_made_again() {
    let codestream = codestream();
    let large = boxed(b"xml ", &[b'y'; 300]);
    let list = boxed(b"ulst", &[&[0, 1][..], &[3; 16]].concat());
    let mut boxes = first_boxes(&boxed(b"free", &[6; 300]));
    boxes.extend([
        large.clone(),
        boxed(b"jp2c", &codestream),
        long_boxed(b"uinf", &[list, boxed(b"url ", &[b'u'; 300])].concat()),
        boxed(b"xml ", b"<a/>"),
    ]);
    let file = boxes.concat();
    let index = DataBinIndex::open(SliceSource::new(&file)).unwrap();
    for form in FORMS {
        let mut client = Client::whole(&index, form);
        let limits = DataBinRebuildLimits::default();
        let rebuild = |client: &Client| rebuild_file(&|bin| client.get(bin), form, &limits);
        assert_eq!(
            rebuild(&client),
            Ok(DataBinRebuild::Waiting(DataBin::Metadata(0)))
        );
        for number in 0..4 {
            let bin = DataBin::Metadata(number);
            client.set(bin, &whole(&index, bin, 1 << 20), true);
        }
        let mut expected = boxes.clone();
        expected[4] = boxed(b"jp2c", &plain_of(&client, form));
        let image = rebuilt(rebuild(&client));
        assert_eq!(image.bytes, expected.concat());
        assert!(image.is_complete());
        let decode = |bytes: &[u8]| crate::decode(bytes, &DecodeOptions::default());
        assert_eq!(decode(&image.bytes).unwrap(), decode(&file).unwrap());

        // The header is waited for, and the others are left out.
        let mut without = client.clone();
        without.cut(DataBin::Metadata(1), 299);
        assert_eq!(
            rebuild(&without),
            Ok(DataBinRebuild::Waiting(DataBin::Metadata(1)))
        );
        let mut without = client.clone();
        without.cut(DataBin::Metadata(2), 299);
        without.cut(DataBin::Metadata(3), 0);
        let image = rebuilt(rebuild(&without));
        expected.remove(5);
        expected.remove(3);
        assert_eq!(image.bytes, expected.concat());
        assert_eq!((image.absent_boxes, image.absent_packets), (2, 0));
        assert!(!image.is_complete());

        // Packets that are absent are so in a file too.
        without.set(DataBin::Precinct(0), &[], false);
        without.set(DataBin::Tile(0), &[], false);
        let image = rebuilt(rebuild(&without));
        assert!(image.absent_packets > 0);
        assert!(crate::decode(&image.bytes, &DecodeOptions::default()).is_ok());
        without.cut(DataBin::MainHeader, 9);
        assert_eq!(
            rebuild(&without),
            Ok(DataBinRebuild::Waiting(DataBin::MainHeader))
        );
    }

    // The boxes leave less room for the codestream.
    let mut client = Client::whole(&index, DataBinForm::Precincts);
    for number in 0..4 {
        let bin = DataBin::Metadata(number);
        client.set(bin, &whole(&index, bin, 1 << 20), true);
    }
    let length = rebuilt(rebuild(&client)).bytes.len() as u64;
    for (most, enough) in [(length + 8, true), (length - 1, false), (400, false)] {
        let limits = DataBinRebuildLimits::default().with_max_bytes(most);
        let result = rebuild_file(&|bin| client.get(bin), DataBinForm::Precincts, &limits);
        assert_eq!(result.is_ok(), enough, "{most}");
        assert!(enough || matches!(result, Err(J2kError::LimitExceeded { .. })));
    }
}

fn plain_of(client: &Client, form: DataBinForm) -> Vec<u8> {
    rebuilt(client.rebuild(form)).bytes
}

#[test]
fn an_empty_root_is_that_of_a_raw_codestream() {
    let client = client(&[]);
    assert_eq!(rebuilt(rebuild(&client)).bytes, plain(&client));
}

/// Placeholders where another server may put them.
#[test]
fn placeholders_are_replaced_wherever_they_are() {
    let [signature, file_type, image_header]: [Vec<u8>; 3] = first_boxes(&[]).try_into().unwrap();
    // The contents of the JP2 Header box: ihdr of 22 bytes, then colr of 15.
    let (size, colour) = image_header[8..].split_at(22);
    let profile = [2, 0, 0, 9, 9, 9, 9];
    let second = moved(7, &header(b"colr", 7));
    let inside = [size, &moved(6, &colour[..8]), &second].concat();
    let whole = [size, colour, &boxed(b"colr", &profile)].concat();
    let (note, end) = (boxed(b"uuid", &[b'n'; 21]), boxed(b"free", &[4; 3]));
    let root = |image_header: Vec<u8>| {
        [
            signature.clone(),
            file_type.clone(),
            note.clone(),
            image_header,
            end.clone(),
            stream_box(),
            end.clone(),
        ]
    };
    let mut client = client(&root(moved(5, &header(b"jp2h", whole.len()))));
    client.set(DataBin::Metadata(5), &inside, true);
    let waiting = |number| Ok(DataBinRebuild::Waiting(DataBin::Metadata(number)));
    // The first colour specification governs. The second may be absent.
    assert_eq!(rebuild(&client), waiting(6));
    client.set(DataBin::Metadata(6), &colour[8..], true);
    let stream = boxed(b"jp2c", &plain(&client));
    let image = rebuilt(rebuild(&client));
    let file = |header: &[u8]| {
        let mut boxes = root(boxed(b"jp2h", header));
        boxes[5].clone_from(&stream);
        boxes.concat()
    };
    assert_eq!(image.bytes, file(&whole[..37]));
    assert_eq!(image.absent_boxes, 1);
    client.set(DataBin::Metadata(7), &profile, true);
    let image = rebuilt(rebuild(&client));
    assert_eq!(image.bytes, file(&whole));
    assert!(image.is_complete());
    // Not so any other box of the JP2 Header box, wherever it is.
    let inside = [&inside[..], &moved(8, &header(b"cdef", 8))].concat();
    client.set(DataBin::Metadata(5), &inside, true);
    assert_eq!(rebuild(&client), waiting(8));
    // A box has the length that its header gave.
    client.set(DataBin::Metadata(8), &[0; 7], true);
    refused(rebuild(&client));

    // The equivalent of a box serves where the box is not held.
    let equivalent = |flags: u8, original: u8| {
        let fields = [
            &[0, 0, 0, flags, 0, 0, 0, 0, 0, 0, 0, original][..],
            &header(b"uuid", 44),
            &[0, 0, 0, 0, 0, 0, 0, 5],
            &image_header[..8],
        ];
        boxed(b"phld", &fields.concat())
    };
    for (flags, original) in [(2, 0), (3, 9)] {
        let mut client = self::client(&root(equivalent(flags, original)));
        assert_eq!(rebuild(&client), waiting(5));
        client.set(DataBin::Metadata(5), &image_header[8..], true);
        let image = rebuilt(rebuild(&client));
        assert_eq!(image.bytes, file(&image_header[8..]));
    }
}

/// Boxes that would tell of places in the original file.
#[test]
fn boxes_of_file_places_are_left_out() {
    let mut boxes = first_boxes(&[]);
    boxes.push(stream_box());
    let expected = client(&boxes);
    let expected = rebuilt(rebuild(&expected)).bytes;
    let inside = boxed(
        b"asoc",
        &[boxed(b"nlst", &[0; 4]), boxed(b"cref", &[0; 22])].concat(),
    );
    for one in [
        boxed(b"cidx", &[0; 9]),
        boxed(b"iptr", &[0; 16]),
        boxed(b"moov", &[0; 12]),
        inside,
    ] {
        let mut boxes = boxes.clone();
        boxes.insert(3, one);
        let image = rebuilt(rebuild(&client(&boxes)));
        assert_eq!(image.bytes, expected);
        assert_eq!(image.absent_boxes, 1);
    }
    // One that a picture needs is not left out.
    let mut boxes = first_boxes(&boxed(b"cref", &[0; 22]));
    boxes.push(stream_box());
    let result = rebuild(&client(&boxes));
    assert!(matches!(result, Err(J2kError::Unsupported { .. })));
}

#[test]
fn a_file_has_one_codestream() {
    let bytes = codestream();
    let boxes = first_boxes(&[]);
    let with = |more: &[Vec<u8>]| rebuild(&client(&[&boxes[..], more].concat()));
    // The codestream's own box, in place or in a metadata-bin, needs no other
    // data-bin.
    let own = boxed(b"jp2c", &bytes);
    let image = rebuilt(with(&[own.clone()]));
    assert_eq!(image.bytes, [boxes.concat(), own.clone()].concat());
    let mut client = client(&[&boxes[..], &[moved(12, &own[..8])]].concat());
    let waiting = Ok(DataBinRebuild::Waiting(DataBin::Metadata(12)));
    assert_eq!(rebuild(&client), waiting);
    client.set(DataBin::Metadata(12), &bytes, true);
    assert_eq!(rebuilt(rebuild(&client)).bytes, image.bytes);

    // Codestream 1, two codestreams and a box that is no codestream.
    let mut other = stream_box();
    other[51] = 1;
    let mut two = [&stream_box()[..], &[0, 0, 0, 2]].concat();
    (two[3], two[11]) = (56, 12);
    let table = streamed(&header(b"stco", 8));
    for more in [
        vec![],
        vec![own.clone(), stream_box()],
        vec![stream_box(), stream_box()],
        vec![other],
        vec![two.clone()],
        vec![table],
        vec![boxed(b"asoc", &own)],
    ] {
        let result = with(&more);
        assert!(
            matches!(result, Err(J2kError::Unsupported { .. })),
            "{result:?}"
        );
    }
    // The number of them does not count without its flag.
    two[11] = 4;
    rebuilt(with(&[two]));
    // A fragment table of one codestream becomes that codestream's box.
    let table = streamed(&header(b"ftbl", 40));
    let image = rebuilt(with(&[table]));
    assert_eq!(image.bytes, rebuilt(with(&[stream_box()])).bytes);
}

#[test]
fn boxes_that_are_damaged_or_endless_are_refused() {
    let mut boxes = first_boxes(&[]);
    boxes.push(stream_box());
    let with = |one: Vec<u8>| {
        let mut boxes = boxes.clone();
        boxes.push(one);
        client(&boxes)
    };
    for one in [
        vec![0; 7],
        vec![0, 0, 0, 7, b'x', b'm', b'l', b' '],
        vec![0, 0, 0, 20, b'x', b'm', b'l', b' '],
        boxed(b"phld", &[0; 11]),
        boxed(
            b"phld",
            &[&[0, 0, 0, 4], &[0; 8][..], &header(b"jp2c", 1)].concat(),
        ),
        moved(1, &[0, 0, 0, 1, b'x', b'm', b'l', b' ']),
        // A placeholder is only at the top level of a metadata-bin.
        boxed(b"asoc", &moved(1, &header(b"free", 1))),
        boxed(b"asoc", &stream_box()),
    ] {
        refused(rebuild(&with(one)));
    }

    // A box in itself, once in each and twice in each.
    let limit = |client: &Client| match rebuild(client) {
        Err(J2kError::LimitExceeded { limit, .. }) => limit,
        other => panic!("{other:?}"),
    };
    let endless = moved(1, &header(b"asoc", 40));
    let mut client = with(endless.clone());
    client.set(DataBin::Metadata(1), &endless, true);
    assert_eq!(limit(&client), "box_depth");

    // Each metadata-bin twice in the one before it.
    let twice = |bin| {
        // A length of 0 is not checked.
        moved(bin, &[0, 0, 0, 0, b'a', b's', b'o', b'c']).repeat(2)
    };
    let mut client = with(twice(1));
    for bin in 1..30 {
        client.set(DataBin::Metadata(u64::from(bin)), &twice(bin + 1), true);
    }
    client.set(DataBin::Metadata(30), &boxed(b"free", &[]), true);
    assert_eq!(limit(&client), "max_boxes");

    // Every box that is read counts, also those of a box that is left out for
    // the first of them. Here are 4 boxes, the 2 in the JP2 Header box, and then
    // 10 for each of 5 placeholders: itself and 9 in the metadata-bin.
    let limited = |client: &Client, most| {
        let limits = DataBinRebuildLimits::default().with_max_boxes(most);
        rebuild_file(&|bin| client.get(bin), DataBinForm::Precincts, &limits)
    };
    let mut many = boxes.clone();
    many.extend(vec![moved(1, &header(b"asoc", 0)); 5]);
    let mut client = self::client(&many);
    let mut held = moved(2, &header(b"free", 1));
    held.extend(boxed(b"free", &[]).repeat(8));
    client.set(DataBin::Metadata(1), &held, true);
    let all = 4 + 2 + 5 * 10;
    assert_eq!(rebuilt(limited(&client, all)).absent_boxes, 5);
    for most in [0, 8, 10, 30, all - 1] {
        assert_eq!(
            limited(&client, most),
            Err(J2kError::LimitExceeded {
                limit: "max_boxes",
                requested: most as u64 + 1,
                maximum: most as u64,
            })
        );
    }

    // What is left out counts as written too: each of 300 boxes has 1 MiB that
    // is held and a box that is not.
    let mut boxes = boxes.clone();
    boxes.extend(vec![moved(1, &header(b"asoc", 0)); 300]);
    let mut client = self::client(&boxes);
    let held = [
        moved(2, &header(b"free", 1 << 20)),
        moved(3, &header(b"free", 1)),
    ]
    .concat();
    client.set(DataBin::Metadata(1), &held, true);
    client.set(DataBin::Metadata(2), &vec![0; 1 << 20], true);
    assert_eq!(limit(&client), "max_bytes");
}

/// A JPX file with one codestream. This crate does not serve one, but another
/// server may.
#[test]
fn a_jpx_file_is_made_again() {
    let source = JpxCodestreamSource::new(codestream());
    let contents = JpxContents::new(vec![source], JpxColorSpecification::enumerated(17));
    let file = write_jpx(&contents).unwrap();
    let show = |bytes: &[u8]| {
        let jpx = read_jpx(bytes, &JpxLimits::default()).unwrap();
        assert_eq!(jpx.departures(), []);
        decode_jpx_layer(&jpx, 0, &DecodeOptions::default()).unwrap()
    };
    // The boxes of the file, with the Reader Requirements in a metadata-bin.
    let (mut root, mut requirements) = (Vec::new(), Vec::new());
    let mut rest = &file[..];
    while !rest.is_empty() {
        let length = u32::from_be_bytes(rest[..4].try_into().unwrap()) as usize;
        let (one, after) = rest.split_at(length);
        root.push(match &one[4..8] {
            b"rreq" => {
                requirements = one[8..].to_vec();
                moved(4, &one[..8])
            }
            b"jp2c" => streamed(&one[..8]),
            _ => one.to_vec(),
        });
        rest = after;
    }
    let mut client = client(&root);
    let waiting = Ok(DataBinRebuild::Waiting(DataBin::Metadata(4)));
    assert_eq!(rebuild(&client), waiting);
    client.set(DataBin::Metadata(4), &requirements, true);
    let image = rebuilt(rebuild(&client));
    assert!(image.is_complete());
    assert_eq!(show(&image.bytes), show(&file));

    // Without a packet it is still a JPX file, and shows another picture.
    client.set(DataBin::Precinct(0), &[], false);
    let image = rebuilt(rebuild(&client));
    assert!(image.absent_packets > 0);
    assert_ne!(show(&image.bytes), show(&file));
}
