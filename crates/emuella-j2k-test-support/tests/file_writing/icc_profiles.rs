//! The bytes of ICC profiles as the facade reads them back. The expected boxes
//! are worked by hand from ISO/IEC 15444-1 I.5.3.3.

use super::*;
use emuella_j2k::{
    CodestreamSource, FileColorInfo, FileMetadataLimits, SliceSource, inspect_file_color,
    read_file_icc_profiles, read_source_file_icc_profiles,
};

/// A profile's specification, whether it is restricted, and its bytes.
type Found = (usize, bool, Vec<u8>);

fn in_memory(file: &[u8], limits: &FileMetadataLimits) -> Result<Vec<Found>, J2kError> {
    Ok(read_file_icc_profiles(file, limits)?
        .iter()
        .map(|each| (each.specification, each.restricted, each.profile.to_vec()))
        .collect())
}

fn as_needed(
    source: &dyn CodestreamSource,
    limits: &FileMetadataLimits,
) -> Result<Vec<Found>, J2kError> {
    Ok(read_source_file_icc_profiles(source, limits)?
        .profiles()?
        .iter()
        .map(|each| (each.specification, each.restricted, each.profile.to_vec()))
        .collect())
}

/// What both readings give, which must be alike.
#[track_caller]
fn read(file: &[u8]) -> Result<Vec<Found>, J2kError> {
    let limits = FileMetadataLimits::default();
    let read = in_memory(file, &limits);
    assert_eq!(as_needed(&SliceSource::new(file), &limits), read);
    read
}

/// A JP2 file of 3 by 2 grey samples with these contents of its Colour
/// Specification boxes.
fn file_of(specifications: &[&[u8]]) -> Vec<u8> {
    let codestream = Picture::new(3, 2, &[8]).codestream(&classic());
    let mut header = boxed(b"ihdr", &[0, 0, 0, 2, 0, 0, 0, 3, 0, 1, 7, 7, 0, 0]);
    for contents in specifications {
        header.extend(boxed(b"colr", contents));
    }
    [
        JP2_START,
        &boxed(b"jp2h", &header),
        &boxed(b"xml ", b"<a/>"),
        &boxed(b"jp2c", &codestream),
    ]
    .concat()
}

const GREY: &[u8] = &[1, 0, 0, 0, 0, 0, 17];

#[test]
fn a_written_profile_comes_back_byte_for_byte() {
    let grey = profile(b"scnr", b"GRAY", &grey_tags());
    let rgb = profile(b"mntr", b"RGB ", &rgb_tags());
    let one = Picture::new(3, 2, &[8]);
    let three = Picture::new(3, 2, &[8, 8, 8]);
    for (picture, format, encoding, color, info, expected) in [
        (
            &one,
            FileFormat::Jp2,
            classic(),
            FileColor::RestrictedIccProfile(&grey),
            FileColorInfo::RestrictedIccProfile,
            (0, true, grey.clone()),
        ),
        (
            &three,
            FileFormat::Jph,
            high_throughput(),
            FileColor::AnyIccProfile(&rgb),
            FileColorInfo::AnyIccProfile,
            (0, false, rgb.clone()),
        ),
    ] {
        let options = FileWriteOptions::new(format, color);
        let file = picture.file(&encoding, &options).unwrap();
        assert_eq!(read(&file), Ok(vec![expected]));
        assert_eq!(inspect_file_color(&file), Ok(Some(info)));
    }
}

/// Each profile says which Colour Specification box holds it. Nothing says that
/// the bytes are a profile, and there may be none.
#[test]
fn every_specification_is_read_and_no_profile_is_judged() {
    let file = file_of(&[
        GREY,
        &[2, 0, 0, 9, 8, 7],
        // Another method, and an empty box of the other kind of profile.
        &[4, 0, 0, 1],
        &[3, 255, 1],
        &[2, 1, 0, 6],
    ]);
    let expected = vec![
        (1, true, vec![9, 8, 7]),
        (3, false, vec![]),
        (4, true, vec![6]),
    ];
    assert_eq!(read(&file), Ok(expected));
    assert_eq!(
        read(&file_of(&[&[2, 0, 0, 9]])),
        Ok(vec![(0, true, vec![9])])
    );
}

#[test]
fn a_file_without_a_profile_has_an_empty_list() {
    assert_eq!(read(&file_of(&[GREY])), Ok(vec![]));
    let unspecified = Picture::new(3, 2, &[8]).file(
        &high_throughput(),
        &FileWriteOptions::new(FileFormat::Jph, FileColor::Unspecified),
    );
    assert_eq!(read(&unspecified.unwrap()), Ok(vec![]));
}

#[test]
fn what_has_no_profiles_to_read_is_refused() {
    let raw = Picture::new(3, 2, &[8]).codestream(&classic());
    let limits = FileMetadataLimits::default();
    for result in [
        in_memory(&raw, &limits),
        as_needed(&SliceSource::new(&raw), &limits),
    ] {
        assert!(matches!(
            result,
            Err(J2kError::Unsupported {
                feature: UnsupportedFeature::InputFormat,
                ..
            })
        ));
    }
    // A File Type box of JPX alone.
    let mut jpx = file_of(&[&[2, 0, 0, 9]]);
    for at in [20, 28] {
        jpx[at..at + 4].copy_from_slice(b"jpx ");
    }
    assert!(matches!(read(&jpx), Err(J2kError::Unsupported { .. })));
    // A box without its three fields, and one whose length passes the header.
    for damaged in [file_of(&[&[2, 0]]), file_of(&[GREY, &[2]])] {
        assert!(matches!(read(&damaged), Err(J2kError::InvalidInput { .. })));
    }
    let mut long = file_of(&[&[2, 0, 0, 9]]);
    let at = long.windows(4).position(|name| name == b"colr").unwrap() - 4;
    long[at + 3] = 200;
    assert!(read(&long).is_err());
}

/// Each limit at the least that serves and one below, in memory and over a
/// source, which counts all that it keeps or passes over.
#[test]
fn a_reading_is_bounded() {
    let file = file_of(&[GREY, &[2, 0, 0, 9, 8], &[3, 0, 0]]);
    let source = SliceSource::new(&file);
    // The boxes of the two profiles hold 5 and 3 bytes. The file has 5 boxes, 4
    // in its header and one brand. It holds 4 bytes of signature, 12 of the File
    // Type box and 22 + 15 + 13 + 11 of the JP2 Header box.
    for (over_source, boxes, bytes) in [(false, 2, 8), (true, 10, 77)] {
        let reading = |limits: &FileMetadataLimits| {
            if over_source {
                as_needed(&source, limits)
            } else {
                in_memory(&file, limits)
            }
        };
        let enough = FileMetadataLimits::default()
            .with_max_boxes(boxes)
            .with_max_bytes(bytes);
        assert_eq!(reading(&enough).unwrap().len(), 2);
        for (limits, limit) in [
            (enough.with_max_boxes(boxes - 1), "max_boxes"),
            (enough.with_max_boxes(0), "max_boxes"),
            (enough.with_max_bytes(bytes - 1), "max_bytes"),
            (enough.with_max_bytes(0), "max_bytes"),
        ] {
            match reading(&limits) {
                Err(J2kError::LimitExceeded { limit: found, .. }) => assert_eq!(found, limit),
                other => panic!("{limits:?}: {other:?}"),
            }
        }
    }
}

/// Wherever a file is cut or changed, the readings admit what inspection of its
/// colour admits, and return only bytes that the file has.
#[test]
fn hostile_files_are_read_where_their_boxes_parse() {
    let file = file_of(&[GREY, &[2, 0, 0, 9, 8, 7], &[3, 0, 0, 5]]);
    let judge = |hostile: &[u8]| {
        let inspected = inspect_file_color(hostile);
        let limits = FileMetadataLimits::default();
        let read = in_memory(hostile, &limits);
        assert_eq!(read.is_ok(), inspected.is_ok(), "{read:?} {inspected:?}");
        let over_source = as_needed(&SliceSource::new(hostile), &limits);
        assert_eq!(over_source.ok(), read.clone().ok());
        for (_, _, bytes) in read.unwrap_or_default() {
            assert!(bytes.len() < hostile.len());
        }
    };
    for length in 0..file.len() {
        judge(&file[..length]);
    }
    let mut hostile = file.clone();
    for at in 0..file.len() {
        for value in [
            0,
            1,
            2,
            3,
            7,
            8,
            0x7f,
            0xff,
            file[at] ^ 1,
            file[at].wrapping_add(1),
        ] {
            hostile[at] = value;
            judge(&hostile);
        }
        hostile[at] = file[at];
    }
}
