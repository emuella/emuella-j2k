//! Codestreams of JPX files, decoded as they would be outside of one.

use super::part2_decode_tests::{HEIGHT, WIDTH, components, planes, point_stream, stream};
use super::*;

fn boxed(kind: &[u8; 4], contents: &[u8]) -> Vec<u8> {
    let length = (contents.len() as u32 + 8).to_be_bytes();
    [&length[..], kind, contents].concat()
}

/// A JPX file of the transformed codestreams of `ht`: one with three
/// components in one piece, one with a point transform in two pieces that are
/// out of order, and the first again inside a `j2cx` box.
fn file(ht: bool, minor_version: u8) -> Vec<u8> {
    let whole = stream(ht, &[(8, false); 3]).0;
    let split = point_stream(ht).0;
    let image = |depth: u8| {
        let size = [HEIGHT.to_be_bytes(), WIDTH.to_be_bytes()].concat();
        boxed(b"ihdr", &[&size[..], &[0, 3, depth, 7, 0, 0]].concat())
    };
    let own = [image(255), boxed(b"bpcc", &[0x86, 13, 0x86])].concat();
    let version = [0, 0, 0, minor_version];
    let mut file = [
        boxed(b"jP  ", &[13, 10, 0x87, 10]),
        boxed(b"ftyp", &[&b"jpx "[..], &version, b"jpx "].concat()),
        boxed(b"rreq", &[1, 0x80, 0x80, 0, 1, 0, 14, 0x80, 0, 0]),
        boxed(
            b"jp2h",
            &[image(7), boxed(b"colr", &[1, 0, 1, 0, 0, 0, 16])].concat(),
        ),
        boxed(b"jpch", &[]),
        boxed(b"jpch", &own),
        boxed(b"jpch", &[]),
        boxed(b"jp2c", &whole),
    ]
    .concat();
    let (head, tail) = split.split_at(split.len() / 3);
    let at = file.len() as u64 + 8;
    file.extend(boxed(b"mdat", &[tail, head].concat()));
    let mut list = vec![0, 2];
    for (offset, piece) in [(at + tail.len() as u64, head), (at, tail)] {
        list.extend(offset.to_be_bytes());
        list.extend((piece.len() as u32).to_be_bytes());
        list.extend([0, 0]);
    }
    file.extend(boxed(b"ftbl", &boxed(b"flst", &list)));
    let info = boxed(b"j2ci", &[0, 0, 0, 1, 0, 0, 0, 0]);
    file.extend(boxed(b"j2cx", &[info, boxed(b"jp2c", &whole)].concat()));
    file
}

#[test]
fn every_codestream_decodes_as_it_does_alone() {
    // M.8 (page 175): a minor version of 0 breaks a rule, and is reported.
    for (ht, minor_version) in [(false, 1), (true, 1), (false, 0)] {
        let (whole, whole_planes) = stream(ht, &[(8, false); 3]);
        let (split, split_planes) = point_stream(ht);
        let input = file(ht, minor_version);
        let jpx = read_jpx(&input, &JpxLimits::default()).unwrap();
        let rules = jpx.departures().iter().map(|one| one.rule);
        let broken = [JpxRule::MinorVersion];
        let expected = &broken[usize::from(minor_version)..];
        assert_eq!(rules.collect::<Vec<_>>(), expected);
        assert_eq!((jpx.codestreams.len(), jpx.top_level_codestreams), (3, 2));
        for (index, alone, expected) in [
            (0, &whole, &whole_planes),
            (1, &split, &split_planes),
            (2, &whole, &whole_planes),
        ] {
            let bytes = read_jpx_codestream(&jpx, index).unwrap();
            assert_eq!(&bytes[..], &alone[..]);
            let image = decode(&bytes, &components()).unwrap();
            assert_eq!(planes(&image), expected);
            // What the file says of the components is what they are.
            for (component, info) in image.component_info.iter().enumerate() {
                let format = jpx.component_format(index, component as u16).unwrap();
                assert_eq!(
                    (format.bits_per_sample, format.signed),
                    (
                        info.sample_format.bits_per_sample,
                        info.sample_format.signed
                    )
                );
            }
        }
    }
}

#[test]
fn what_is_not_read_is_refused_by_name() {
    let detail = |error| match error {
        J2kError::Unsupported { detail, .. } => detail,
        other => panic!("{other:?}"),
    };
    let input = file(false, 1);
    let limits = JpxLimits::default();
    let jpx = read_jpx(&input, &limits).unwrap();
    assert!(matches!(
        read_jpx_codestream(&jpx, 3),
        Err(J2kError::InvalidParameter {
            parameter: "index",
            ..
        })
    ));
    // Layers are not rendered, by any entry point that takes a whole file.
    let options = DecodeOptions::default();
    for refused in [
        inspect(&input, &InspectOptions::default()).map(|_| ()),
        decode(&input, &options).map(|_| ()),
        decode_shape(&input, &options).map(|_| ()),
        read_file_metadata(&input, &FileMetadataLimits::default()).map(|_| ()),
    ] {
        assert!(detail(refused.unwrap_err()).contains("compositing layers of a JPX file"));
    }
    let raw = stream(false, &[(8, false); 3]).0;
    assert!(detail(read_jpx(&raw, &limits).unwrap_err()).contains("raw codestream"));

    let few = limits.with_max_boxes(4);
    assert!(matches!(
        read_jpx(&input, &few),
        Err(J2kError::LimitExceeded {
            limit: "max_boxes",
            requested: 5,
            maximum: 4
        })
    ));
    assert!(matches!(
        read_jpx(&input[..input.len() - 1], &JpxLimits::default()),
        Err(J2kError::TruncatedInput { .. })
    ));
}
