//! Metadata-bins of files built here box by box. The placeholders are written
//! out from the fields of ISO/IEC 15444-9:2023 A.3.6.3.

use super::{Noted, stream, whole};
use crate::*;
use alloc::vec;
use alloc::vec::Vec;
use codestream::general_part1_fixture::SyntheticSpec;

pub(super) fn boxed(name: &[u8; 4], contents: &[u8]) -> Vec<u8> {
    [
        &(contents.len() as u32 + 8).to_be_bytes(),
        &name[..],
        contents,
    ]
    .concat()
}

pub(super) fn long_boxed(name: &[u8; 4], contents: &[u8]) -> Vec<u8> {
    let length = contents.len() as u64 + 16;
    [
        &1_u32.to_be_bytes(),
        &name[..],
        &length.to_be_bytes(),
        contents,
    ]
    .concat()
}

/// The boxes before the codestream, with `extra` between those that every JP2
/// Header box has.
pub(super) fn first_boxes(extra: &[u8]) -> Vec<Vec<u8>> {
    let mut header = boxed(b"ihdr", &[0, 0, 0, 9, 0, 0, 0, 12, 0, 1, 7, 7, 0, 0]);
    header.extend_from_slice(extra);
    header.extend(boxed(b"colr", &[1, 0, 0, 0, 0, 0, 17]));
    vec![
        boxed(b"jP  ", &[0x0d, 0x0a, 0x87, 0x0a]),
        boxed(b"ftyp", b"jp2 \0\0\0\0jp2 "),
        boxed(b"jp2h", &header),
    ]
}

pub(super) fn codestream() -> Vec<u8> {
    stream(&SyntheticSpec::new(12, 9), 1)
}

fn metadata(steps: &[DataBinStep]) -> Vec<(u64, Option<u64>)> {
    steps
        .iter()
        .map(|step| match (step.bin, step.amount) {
            (DataBin::Metadata(bin), DataBinAmount::Whole) => (bin, None),
            (DataBin::Metadata(bin), DataBinAmount::Bytes(bytes)) => (bin, Some(bytes)),
            _ => panic!("{step:?}"),
        })
        .collect()
}

/// A placeholder for a box whose contents are metadata-bin `bin`.
pub(super) fn moved(bin: u8, header: &[u8]) -> Vec<u8> {
    boxed(
        b"phld",
        &[&[0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, bin], header].concat(),
    )
}

/// The placeholder for the codestream of number 0: flags, no metadata-bin, the
/// box's header, no equivalent and its empty header, and the number.
pub(super) fn streamed(header: &[u8]) -> Vec<u8> {
    boxed(
        b"phld",
        &[
            &[0, 0, 0, 4],
            &[0; 8][..],
            header,
            &[0; 8],
            &[0; 8],
            &[0; 8],
        ]
        .concat(),
    )
}

#[test]
fn a_file_has_its_metadata_bins() {
    let codestream = codestream();
    let ids = [&[0, 1][..], &[3; 16]].concat();
    let information = [
        boxed(b"ulst", &ids),
        boxed(b"url ", &[&[0; 4][..], &[b'u'; 300], &[0]].concat()),
    ]
    .concat();
    let small = boxed(b"xml ", &[b'x'; 248]);
    let mut boxes = first_boxes(&[]);
    boxes.extend([
        small.clone(),
        boxed(b"xml ", &[b'y'; 249]),
        boxed(b"jp2c", &codestream),
        long_boxed(b"uinf", &information),
    ]);
    let file = boxes.concat();
    let index = DataBinIndex::open(Noted::new(&file)).unwrap();

    // A box of 256 bytes stays, and one of 257 goes.
    let codestream_header = (codestream.len() as u32 + 8).to_be_bytes();
    let information_header = &boxes[6][..16];
    let root = [
        boxes[..4].concat(),
        moved(1, &[0, 0, 1, 1, b'x', b'm', b'l', b' ']),
        streamed(&[&codestream_header[..], b"jp2c"].concat()),
        moved(2, information_header),
    ];
    let ends: Vec<u64> = root
        .iter()
        .scan(0, |end, part| {
            *end += part.len() as u64;
            Some(*end)
        })
        .collect();
    assert_eq!([root[1].len(), root[2].len(), root[3].len()], [28, 52, 36]);
    let root = root.concat();
    for piece in [1, 7, 90, 1000] {
        assert_eq!(whole(&index, DataBin::Metadata(0), piece), root);
        assert_eq!(whole(&index, DataBin::Metadata(1), piece), [b'y'; 249]);
        assert_eq!(whole(&index, DataBin::Metadata(2), piece), information);
    }
    assert_eq!(index.length(DataBin::Metadata(3)), None);
    assert_eq!(index.length(DataBin::Metadata(u64::MAX)), None);
    assert!(!index.read(DataBin::Metadata(3), 0, &mut []).unwrap());

    // The codestream's data-bins are those of the codestream alone.
    let raw = DataBinIndex::open(SliceSource::new(&codestream)).unwrap();
    for bin in [
        DataBin::MainHeader,
        DataBin::TileHeader(0),
        DataBin::Tile(0),
    ] {
        assert_eq!(whole(&index, bin, 50), whole(&raw, bin, 60));
    }
    let bins = [
        index.tiles().unwrap().bins(0).unwrap().unwrap(),
        raw.tiles().unwrap().bins(0).unwrap().unwrap(),
    ];
    let length = bins[0].layer_end(0, 1).unwrap() as usize;
    let mut contents = [vec![0; length], vec![1; length]];
    assert!(
        index
            .read_precinct(&bins[0], 0, 0, &mut contents[0])
            .unwrap()
    );
    assert!(raw.read_precinct(&bins[1], 0, 0, &mut contents[1]).unwrap());
    assert_eq!(contents[0], contents[1]);

    // Boundaries are the ends of the boxes at the top of each.
    let boundary = |bin, at| index.boundary(DataBin::Metadata(bin), at).unwrap();
    assert_eq!(boundary(0, 0), 0);
    assert_eq!(boundary(0, 11), 0);
    assert_eq!(boundary(0, 12), 12);
    assert_eq!(boundary(0, ends[1] - 1), ends[0]);
    assert_eq!(boundary(0, ends[1]), ends[1]);
    assert_eq!(boundary(0, 9999), ends[3]);
    assert_eq!([0, 248, 249].map(|at| boundary(1, at)), [0, 0, 249]);
    assert_eq!(
        [25, 26, 338, 339].map(|at| boundary(2, at)),
        [0, 26, 26, 339]
    );

    // Metadata-bin 0 has all of the JP2 Header box.
    assert_eq!(metadata(&index.window_boxes()), [(0, None)]);

    let ask = |request: DataBinBoxes| metadata(&index.box_steps(&[request]));
    let of = |name: &[u8; 4]| DataBinBoxes::new(Some(*name));
    // `ihdr` is the first box in `jp2h`, which follows 12 + 20 bytes.
    assert_eq!(ask(of(b"ihdr")), [(0, Some(12 + 20 + 8 + 22))]);
    assert_eq!(ask(of(b"ihdr").with_depth(Some(0))), []);
    assert_eq!(
        ask(of(b"ihdr").with_amount(DataBinBoxAmount::Bytes(3))),
        [(0, Some(12 + 20 + 8 + 8 + 3))]
    );
    let headers = DataBinBoxAmount::Headers;
    // The last header in `jp2h` is that of `colr`, after `ihdr`.
    assert_eq!(
        ask(of(b"jp2h").with_amount(headers)),
        [(0, Some(12 + 20 + 8 + 22 + 8))]
    );
    assert_eq!(
        ask(of(b"jp2h").with_amount(headers).with_depth(Some(0))),
        [(0, Some(12 + 20 + 8))]
    );
    // The second `xml ` needs its placeholder and its contents.
    assert_eq!(ask(of(b"xml ")), [(0, Some(ends[1])), (1, None)]);
    assert_eq!(
        ask(of(b"xml ").with_amount(DataBinBoxAmount::Bytes(10))),
        [(0, Some(ends[1])), (1, Some(10))]
    );
    assert_eq!(
        ask(of(b"xml ").with_amount(DataBinBoxAmount::Bytes(0))),
        [(0, Some(ends[1]))]
    );
    // The placeholder is all of the codestream's box.
    assert_eq!(ask(of(b"jp2c")), [(0, Some(ends[2]))]);
    // A box inside a moved one.
    assert_eq!(ask(of(b"ulst")), [(0, None), (2, Some(26))]);
    assert_eq!(ask(of(b"ulst").with_bin(2)), [(0, None), (2, Some(26))]);
    assert_eq!(
        ask(of(b"ulst").with_bin(2).with_depth(Some(0))),
        [(0, None), (2, Some(26))]
    );
    assert_eq!(
        ask(DataBinBoxes::new(None).with_bin(2).with_amount(headers)),
        [(0, None), (2, Some(26 + 8))]
    );
    assert_eq!(ask(of(b"uinf").with_bin(2)), []);
    assert_eq!(ask(of(b"uinf").with_bin(9)), []);
    assert_eq!(ask(of(b"none")), []);
    assert_eq!(
        ask(DataBinBoxes::new(None)),
        [(0, None), (1, None), (2, None)]
    );
    // Requests join.
    assert_eq!(
        metadata(&index.box_steps(&[of(b"ulst"), of(b"xml "), of(b"ihdr")])),
        [(0, None), (1, None), (2, Some(26))]
    );
    assert_eq!(index.box_steps(&[]), []);
}

/// A large JP2 Header box has a metadata-bin, which every window needs, and a
/// codestream's box may run to the end of the file.
#[test]
fn a_large_header_is_needed_by_every_window() {
    let codestream = codestream();
    let mut boxes = first_boxes(&boxed(b"uuid", &[0x5a; 16 + 271]));
    let header = boxes[2].clone();
    boxes.push([&[0, 0, 0, 0], &b"jp2c"[..], &codestream].concat());
    let file = boxes.concat();
    let index = DataBinIndex::open(SliceSource::new(&file)).unwrap();
    let root = [
        boxes[..2].concat(),
        moved(1, &header[..8]),
        streamed(b"\0\0\0\0jp2c"),
    ];
    assert_eq!(whole(&index, DataBin::Metadata(0), 64), root.concat());
    assert_eq!(whole(&index, DataBin::Metadata(1), 64), header[8..]);
    assert_eq!(metadata(&index.window_boxes()), [(0, None), (1, None)]);

    // The longer header makes a placeholder of 60 bytes.
    boxes[3] = long_boxed(b"jp2c", &codestream);
    let file = boxes.concat();
    let index = DataBinIndex::open(SliceSource::new(&file)).unwrap();
    let last = streamed(&boxes[3][..16]);
    assert_eq!(last.len(), 60);
    assert!(whole(&index, DataBin::Metadata(0), 5).ends_with(&last));
}

#[test]
fn a_raw_codestream_has_an_empty_metadata_bin() {
    let bytes = codestream();
    let index = DataBinIndex::open(SliceSource::new(&bytes)).unwrap();
    assert_eq!(index.length(DataBin::Metadata(0)), Some(0));
    assert_eq!(index.boundary(DataBin::Metadata(0), 5), Some(0));
    assert_eq!(metadata(&index.window_boxes()), [(0, None)]);
    assert_eq!(index.box_steps(&[DataBinBoxes::new(None)]), []);
}

#[test]
fn boxes_that_are_not_served_are_refused() {
    let codestream = codestream();
    let mut boxes = first_boxes(&[]);
    boxes.extend([boxed(b"jp2c", &codestream), boxed(b"jp2c", &codestream)]);
    let two = boxes.concat();
    assert!(matches!(
        DataBinIndex::open(SliceSource::new(&two)).err(),
        Some(J2kError::Unsupported {
            feature: UnsupportedFeature::ContainerBox,
            ..
        })
    ));

    // What is in `uinf` is not boxes, so it is one piece.
    boxes.pop();
    let odd = [&boxed(b"ulst", &[0, 0])[..], &[0, 0, 0, 5, 1, 2]].concat();
    boxes.push(boxed(b"asoc", &odd));
    let file = boxes.concat();
    let index = DataBinIndex::open(SliceSource::new(&file)).unwrap();
    assert_eq!(index.box_steps(&[DataBinBoxes::new(Some(*b"ulst"))]), []);
    assert_eq!(
        metadata(&index.box_steps(&[DataBinBoxes::new(Some(*b"asoc"))])),
        [(0, None)]
    );

    // The boxes inside others count: five at the top and those in `jp2h`,
    // with the two that `asoc` turns out not to have.
    let limits = |most| {
        SourceFileLimits::default().with_boxes(FileMetadataLimits::default().with_max_boxes(most))
    };
    let open = |most| DataBinIndex::open_with_limits(SliceSource::new(&file), limits(most));
    assert!(open(9).is_ok());
    assert_eq!(
        open(8).err(),
        Some(J2kError::LimitExceeded {
            limit: "max_boxes",
            requested: 9,
            maximum: 8,
        })
    );
    for length in 0..file.len() {
        if let Ok(index) = DataBinIndex::open(SliceSource::new(&file[..length])) {
            // The file ends between two boxes.
            assert_eq!(
                length,
                boxes[..4].concat().len(),
                "{:?}",
                index.length(DataBin::Metadata(0))
            );
        }
    }

    // Boxes inside one another as deep as the limit.
    let mut deep = Vec::new();
    for _ in 0..500 {
        deep = boxed(b"asoc", &deep);
    }
    boxes[4] = deep;
    let file = boxes.concat();
    let index = DataBinIndex::open(SliceSource::new(&file)).unwrap();
    let asked = DataBinBoxes::new(Some(*b"asoc")).with_amount(DataBinBoxAmount::Headers);
    let steps = metadata(&index.box_steps(&[asked]));
    assert_eq!(steps, [(0, None), (1, None)]);
}
