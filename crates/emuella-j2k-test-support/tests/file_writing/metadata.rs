//! XML, UUID, UUID Info and Intellectual Property boxes. The expected boxes are
//! worked by hand from ISO/IEC 15444-1 I.5.3.1, I.6 and I.7.

use super::*;
use emuella_j2k::{
    FileMetadata as Metadata, FileMetadataLimits, FileMetadataPlace as Place, InspectOptions,
    PartialDecodeOptions, Region, decode_partial, inspect, read_file_metadata,
};

const IDS: [[u8; 16]; 2] = [*b"first of the two", [0xff; 16]];

/// One of each kind, two of some, in an order of no significance to a reader.
fn every_kind() -> [Metadata<'static>; 7] {
    [
        Metadata::Xml(b"<a/>"),
        Metadata::Uuid {
            id: IDS[1],
            data: &[1, 2, 3],
        },
        Metadata::IntellectualProperty(&[0, 255]),
        Metadata::UuidInfo {
            ids: &IDS,
            url: "a%20b.html",
        },
        // What is empty is still written, and nothing is said of whether XML
        // is well formed.
        Metadata::Uuid {
            id: IDS[0],
            data: &[],
        },
        Metadata::Xml(&[]),
        Metadata::UuidInfo { ids: &[], url: "" },
    ]
}

/// The bytes of those boxes.
fn every_box() -> Vec<u8> {
    let parts: &[&[u8]] = &[
        b"\0\0\0\x0cxml <a/>",
        b"\0\0\0\x1buuid",
        &[0xff; 16],
        &[1, 2, 3],
        b"\0\0\0\x0ajp2i\0\xff",
        // 8 + 42 + 23 bytes: NU and two UUIDs, then VERS, FLAG and LOC.
        b"\0\0\0\x49uinf",
        b"\0\0\0\x2aulst\0\x02first of the two",
        &[0xff; 16],
        b"\0\0\0\x17url \0\0\0\0a%20b.html\0",
        b"\0\0\0\x18uuidfirst of the two",
        b"\0\0\0\x08xml ",
        // 8 + 10 + 13 bytes.
        b"\0\0\0\x1fuinf\0\0\0\x0aulst\0\0\0\0\0\x0durl \0\0\0\0\0",
    ];
    parts.concat()
}

fn read(file: &[u8]) -> Result<Vec<(Place, Metadata<'_>)>, J2kError> {
    let boxes = read_file_metadata(file, &FileMetadataLimits::default())?;
    Ok(boxes
        .iter()
        .map(|each| (each.place, each.metadata))
        .collect())
}

fn at(place: Place, metadata: &[Metadata<'static>]) -> Vec<(Place, Metadata<'static>)> {
    metadata.iter().map(|&each| (place, each)).collect()
}

fn grey_header(property: u8) -> Vec<u8> {
    [
        boxed(b"ihdr", &[0, 0, 0, 2, 0, 0, 0, 3, 0, 1, 7, 7, 0, property]),
        boxed(b"colr", &[1, 0, 0, 0, 0, 0, 17]),
    ]
    .concat()
}

/// A JP2 file of 3 by 2 grey samples with these bytes inside its JP2 header,
/// before its codestream and after it.
fn file_with(header: &[u8], before: &[u8], after: &[u8]) -> Vec<u8> {
    let codestream = Picture::new(3, 2, &[8]).codestream(&classic());
    [
        JP2_START,
        &boxed(b"jp2h", &[&grey_header(0)[..], header].concat()),
        before,
        &boxed(b"jp2c", &codestream),
        after,
    ]
    .concat()
}

/// Between the JP2 header and the codestream, in the order given, and read
/// back as given. IPR of the image header says that there is a jp2i box.
#[test]
fn metadata_is_written_in_order_before_the_codestream() {
    let picture = Picture::new(3, 2, &[8]);
    let metadata = every_kind();
    for (format, encoding, start) in [
        (FileFormat::Jp2, classic(), JP2_START),
        (FileFormat::Jph, high_throughput(), JPH_START),
    ] {
        let codestream = picture.codestream(&encoding);
        let plain = FileWriteOptions::new(format, FileColor::Grayscale);
        let options = plain.with_metadata(&metadata);
        let expected = [
            start,
            &boxed(b"jp2h", &grey_header(1)),
            &every_box(),
            &boxed(b"jp2c", &codestream),
        ]
        .concat();
        let file = wrap_codestream(&codestream, &options).unwrap();
        assert_eq!(file, expected);
        assert_eq!(picture.file(&encoding, &options).unwrap(), expected);
        assert_eq!(read(&file).unwrap(), at(Place::File, &metadata));

        // The other boxes leave IPR zero.
        let options = plain.with_metadata(&metadata[..2]);
        let file = picture.file(&encoding, &options).unwrap();
        assert_eq!(
            file[start.len()..][..8 + 37],
            boxed(b"jp2h", &grey_header(0))
        );
        let file = picture.file(&encoding, &plain).unwrap();
        assert_eq!(read(&file).unwrap(), []);
    }
}

/// Inspection and every kind of decode answer as they do without the boxes.
#[test]
fn metadata_changes_nothing_that_is_decoded() {
    let metadata = every_kind();
    for (color, depths) in [
        (FileColor::Grayscale, &[8][..]),
        (FileColor::Srgb, &[8, 8, 8]),
        (FileColor::Sycc, &[8, 8, 8]),
        (FileColor::Srgb, &[12, 12, 12]),
    ] {
        let picture = Picture::new(40, 30, depths);
        for (format, encoding) in [
            (FileFormat::Jp2, classic()),
            (FileFormat::Jph, high_throughput()),
        ] {
            let options = FileWriteOptions::new(format, color);
            let plain = picture.file(&encoding, &options).unwrap();
            let file = picture
                .file(&encoding, &options.with_metadata(&metadata))
                .unwrap();
            for mode in [DecodeMode::Rendered, DecodeMode::Components] {
                let decoding = DecodeOptions::default().with_mode(mode);
                assert_eq!(decode(&file, &decoding), decode(&plain, &decoding));
                assert!(decode(&file, &decoding).is_ok());
            }
            let region = PartialDecodeOptions::default().with_region(Some(Region {
                x: 5,
                y: 7,
                width: 20,
                height: 11,
            }));
            assert_eq!(
                decode_partial(&file, &region),
                decode_partial(&plain, &region)
            );
            assert!(decode_partial(&file, &region).is_ok());

            let [mut with, without] =
                [&file, &plain].map(|file| inspect(file, &InspectOptions::default()).unwrap());
            let labels: Vec<_> = with
                .records
                .iter()
                .map(|record| record.label.as_deref().unwrap())
                .collect();
            assert_eq!(
                labels,
                ["xml ", "uuid", "jp2i", "uinf", "uuid", "xml ", "uinf"]
            );
            with.records.clear();
            assert_eq!(with, without);
        }
    }
}

#[test]
fn metadata_that_its_box_cannot_hold_is_refused() {
    let picture = Picture::new(3, 2, &[8]);
    let ids = vec![[0; 16]; 65_536];
    let jp2 = FileWriteOptions::new(FileFormat::Jp2, FileColor::Grayscale);
    let refused = |metadata: &[Metadata<'_>], message| {
        refuses(
            &picture,
            &classic(),
            &jp2.with_metadata(metadata),
            ("metadata", message),
        );
    };
    for url in ["caf\u{e9}", "a\0", "\0", "a\0b"] {
        refused(&[Metadata::UuidInfo { ids: &[], url }], "ASCII");
    }
    refused(&[Metadata::UuidInfo { ids: &ids, url: "" }], "65535");
    refused(&vec![Metadata::Xml(&[]); 65_537], "65536");
    // One box shared by many, so that nothing large is allocated.
    let part = vec![0; 1 << 20];
    let mut many = vec![Metadata::Xml(&part); 256];
    many.push(Metadata::Xml(&[0]));
    refused(&many, "256 MiB");

    let most = [
        Metadata::UuidInfo {
            ids: &ids[1..],
            url: "\u{1}~\u{7f}",
        },
        Metadata::Xml(&part),
    ];
    let file = picture.file(&classic(), &jp2.with_metadata(&most)).unwrap();
    assert_eq!(
        read(&file).unwrap(),
        [(Place::File, most[0]), (Place::File, most[1])]
    );
    // At the most boxes, every one is read by default.
    let empty = vec![Metadata::Xml(&[]); 65_536];
    let file = picture
        .file(&classic(), &jp2.with_metadata(&empty))
        .unwrap();
    assert_eq!(read(&file).unwrap().len(), empty.len());
}

/// Boxes that another writer may place where this one does not (I.7.1 and
/// I.7.2, PDF pages 181 and 182), with each form of length.
#[test]
fn metadata_is_read_wherever_a_file_may_have_it() {
    let extended = |kind: &[u8; 4], contents: &[u8]| {
        let mut bytes = b"\0\0\0\x01".to_vec();
        bytes.extend(kind);
        bytes.extend((contents.len() as u64 + 16).to_be_bytes());
        bytes.extend(contents);
        bytes
    };
    let mut to_the_end = boxed(b"uuid", b"first of the two, and the rest");
    to_the_end[..4].fill(0);
    let list = boxed(b"ulst", &[&[0, 1][..], &IDS[1]].concat());
    // A box that this reader does not know is skipped in a superbox too.
    let info = boxed(
        b"uinf",
        &[
            boxed(b"free", &[1]),
            list,
            boxed(b"free", &[]),
            extended(b"url ", b"\0\0\0\0x\0"),
            boxed(b"free", &[]),
        ]
        .concat(),
    );
    let file = file_with(
        &[boxed(b"xml ", b"in"), boxed(b"jp2i", b"header")].concat(),
        &[boxed(b"free", b"xml "), extended(b"xml ", b"before")].concat(),
        &[info, to_the_end].concat(),
    );
    assert_eq!(
        read(&file).unwrap(),
        [
            (Place::Jp2Header, Metadata::Xml(b"in")),
            (Place::Jp2Header, Metadata::IntellectualProperty(b"header")),
            (Place::File, Metadata::Xml(b"before")),
            (
                Place::File,
                Metadata::UuidInfo {
                    ids: &IDS[1..],
                    url: "x"
                }
            ),
            (
                Place::File,
                Metadata::Uuid {
                    id: IDS[0],
                    data: b", and the rest"
                }
            ),
        ]
    );
}

/// The two limits, each at the least that serves and one below.
#[test]
fn a_reading_is_bounded() {
    let file = file_with(&[], &every_box(), &[]);
    // Contents of 4, 19, 2, 65, 16, 0 and 23 bytes.
    let enough = FileMetadataLimits::default()
        .with_max_boxes(7)
        .with_max_bytes(129);
    assert_eq!(read_file_metadata(&file, &enough).unwrap().len(), 7);
    for (limits, limit, requested, maximum) in [
        (enough.with_max_boxes(6), "max_boxes", 7, 6),
        (enough.with_max_boxes(0), "max_boxes", 1, 0),
        (enough.with_max_bytes(128), "max_bytes", 129, 128),
        (enough.with_max_bytes(22), "max_bytes", 23, 22),
    ] {
        assert_eq!(
            read_file_metadata(&file, &limits),
            Err(J2kError::LimitExceeded {
                limit,
                requested,
                maximum
            })
        );
    }
}

#[track_caller]
fn is_malformed(file: &[u8], text: &str) {
    match read(file) {
        Err(J2kError::InvalidInput { message, .. }) if message.contains(text) => {}
        other => panic!("{text}: {other:?}"),
    }
}

#[test]
fn malformed_metadata_is_refused() {
    let list = boxed(b"ulst", &[&[0, 1][..], &IDS[0]].concat());
    let url = boxed(b"url ", b"\0\0\0\0x\0");
    let info = |parts: &[&[u8]]| boxed(b"uinf", &parts.concat());
    for (contents, text) in [
        (boxed(b"uuid", &[0; 15]), "16 bytes"),
        (boxed(b"uuid", &[]), "16 bytes"),
        (info(&[]), "UUID List box and a Data Entry"),
        (info(&[&list]), "UUID List box and a Data Entry"),
        (info(&[&url]), "one UUID List box and then one"),
        (info(&[&url, &list]), "one UUID List box and then one"),
        (
            info(&[&list, &list, &url]),
            "one UUID List box and then one",
        ),
        (info(&[&list, &url, &url]), "one UUID List box and then one"),
        (info(&[&boxed(b"ulst", &[]), &url]), "as many UUIDs"),
        (info(&[&boxed(b"ulst", &[0]), &url]), "as many UUIDs"),
        (info(&[&boxed(b"ulst", &[0, 1]), &url]), "as many UUIDs"),
        (info(&[&boxed(b"ulst", &[0; 18]), &url]), "as many UUIDs"),
        (
            info(&[&boxed(b"ulst", &[&[0, 1][..], &[0; 17]].concat()), &url]),
            "as many UUIDs",
        ),
        (
            info(&[&list, &boxed(b"url ", &[0, 0, 0])]),
            "version and flags",
        ),
        (
            info(&[&list, &boxed(b"url ", b"\x01\0\0\0x\0")]),
            "version and flags",
        ),
        (
            info(&[&list, &boxed(b"url ", b"\0\0\0\x01x\0")]),
            "version and flags",
        ),
        (info(&[&list, &boxed(b"url ", &[0; 4])]), "first NUL"),
        (info(&[&list, &boxed(b"url ", b"\0\0\0\0x")]), "first NUL"),
        (
            info(&[&list, &boxed(b"url ", b"\0\0\0\0x\0y\0")]),
            "first NUL",
        ),
        (
            info(&[&list, &boxed(b"url ", b"\0\0\0\0\xc3\xa9\0")]),
            "ASCII",
        ),
        (info(&[&list, &boxed(b"url ", b"\0\0\0\0\xff\0")]), "ASCII"),
    ] {
        let file = file_with(&[], &contents, &[]);
        is_malformed(&file, text);
        // It is still a file to look at: what is in these boxes is nothing to
        // the image.
        assert!(decode(&file, &DecodeOptions::default()).is_ok());
    }
    let sound = info(&[&list, &url]);
    assert_eq!(read(&file_with(&[], &sound, &[])).unwrap().len(), 1);
    is_malformed(&file_with(&sound, &[], &[]), "top level");

    // After the signature but before the file type box.
    let mut early = file_with(&[], &[], &[]);
    early.splice(12..12, boxed(b"xml ", b"<a/>"));
    is_malformed(&early, "before the file type box");

    // The rest of the file must be sound too.
    let file = file_with(&[], &every_box(), &[]);
    let codestream = file.len() - Picture::new(3, 2, &[8]).codestream(&classic()).len() - 8;
    assert!(read(&file[..codestream]).is_err());
    assert!(matches!(
        read(&Picture::new(3, 2, &[8]).codestream(&classic())),
        Err(J2kError::Unsupported {
            feature: UnsupportedFeature::InputFormat,
            ..
        })
    ));
}

/// Bytes that are not a JP2 or JPH file. Without the boxes of one, they are
/// refused by the box length that their first bytes happen to give.
#[test]
fn what_is_not_a_file_is_refused_by_kind() {
    let codestream = Picture::new(1, 1, &[8]).codestream(&classic());
    let mut other_brand = file_with(&[], &[], &[]);
    let brand = other_brand.windows(4).position(|at| at == b"jp2 ").unwrap();
    for at in [brand, brand + 8] {
        other_brand[at..at + 4].copy_from_slice(b"none");
    }
    for input in [&codestream[..], &[0xff, 0x4f], &other_brand] {
        assert!(
            matches!(read(input), Err(J2kError::Unsupported { .. })),
            "{input:?}"
        );
    }
    for input in [
        &b""[..],
        b"\xff",
        b"\0\0\0\x0c",
        b"\0\0\0\x0cjP  ",
        b"text, whose first bytes are a great length",
    ] {
        assert!(
            matches!(read(input), Err(J2kError::TruncatedInput { .. })),
            "{input:?}"
        );
    }
    for input in [
        &[0; 64][..],
        &[0, 0, 0, 7, 0, 0, 0, 0],
        &boxed(b"free", b""),
    ] {
        assert!(
            matches!(read(input), Err(J2kError::InvalidInput { .. })),
            "{input:?}"
        );
    }
}

/// Every truncation, and damage to every byte, is read or refused, and what
/// is read lies in the file. A truncation is read only where a box ends.
#[test]
fn a_damaged_file_is_read_or_refused_whole() {
    let file = file_with(&boxed(b"xml ", b"in"), &every_box(), &every_box());
    let total = read(&file).unwrap().len();
    assert_eq!(total, 15);
    let mut readable = 0;
    for length in 0..file.len() {
        if let Ok(boxes) = read(&file[..length]) {
            assert!((8..total).contains(&boxes.len()), "{length}");
            readable += 1;
        }
    }
    // After the codestream and each of the seven boxes but the last.
    assert_eq!(readable, 7);

    for at in 0..file.len() {
        for value in [0, 1, 0x7f, 0xff, file[at] ^ 1, file[at] ^ 0x20] {
            let mut damaged = file.clone();
            damaged[at] = value;
            let Ok(boxes) = read(&damaged) else { continue };
            assert!(boxes.len() <= total, "byte {at} as {value}");
            assert!(
                emuella_j2k_container::parse(&damaged).is_ok(),
                "byte {at} as {value}"
            );
        }
    }
}
