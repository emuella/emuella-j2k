//! Files built by hand, box by box. The builder shares nothing with the
//! reader, and the expected values are worked from the numbers in the files.

use super::*;
use crate::{ColorSpecificationMethod, ContainerKind, EnumeratedColorSpace};
use core::fmt;

fn bx(kind: &[u8; 4], contents: &[&[u8]]) -> Vec<u8> {
    let contents = contents.concat();
    [
        &(contents.len() as u32 + 8).to_be_bytes()[..],
        kind,
        &contents,
    ]
    .concat()
}

/// A box with a version and flags.
fn full(kind: &[u8; 4], version_and_flags: u32, contents: &[&[u8]]) -> Vec<u8> {
    bx(
        kind,
        &[&version_and_flags.to_be_bytes(), &contents.concat()],
    )
}

fn words(values: &[u32]) -> Vec<u8> {
    values
        .iter()
        .flat_map(|value| value.to_be_bytes())
        .collect()
}

fn halves(values: &[u16]) -> Vec<u8> {
    values
        .iter()
        .flat_map(|value| value.to_be_bytes())
        .collect()
}

const VERSION_1: u32 = 1 << 24;
const ONE: u32 = 0x0001_0000;
const UNITY: [u32; 9] = [ONE, 0, 0, 0, ONE, 0, 0, 0, 0x4000_0000];

/// Each box of a track, to be replaced by a test.
#[derive(Clone)]
struct TrackBoxes {
    tkhd: Vec<u8>,
    edts: Vec<u8>,
    mdhd: Vec<u8>,
    hdlr: Vec<u8>,
    /// `vmhd` or `smhd`.
    header: Vec<u8>,
    dinf: Vec<u8>,
    stsd: Vec<u8>,
    /// Every box of the sample table after `stsd`.
    stts: Vec<u8>,
    ctts: Vec<u8>,
    sizes: Vec<u8>,
    stsc: Vec<u8>,
    chunks: Vec<u8>,
}

impl TrackBoxes {
    fn trak(&self) -> Vec<u8> {
        let stbl = bx(
            b"stbl",
            &[
                &self.stsd,
                &self.stts,
                &self.ctts,
                &self.sizes,
                &self.stsc,
                &self.chunks,
            ],
        );
        let minf = bx(b"minf", &[&self.header, &self.dinf, &stbl]);
        let mdia = bx(b"mdia", &[&self.mdhd, &self.hdlr, &minf]);
        bx(b"trak", &[&self.tkhd, &self.edts, &mdia])
    }
}

fn tkhd(id: u32) -> Vec<u8> {
    let fields = [
        &words(&[11, 12, id, 0, 90, 0, 0])[..],
        &halves(&[0xffff, 3, 0x0100, 0]),
        &words(&[ONE, 2, 0, 3, 4 * ONE, 0, 5, 6, 0x4000_0000]),
        &words(&[640 << 16, 480 << 16]),
    ];
    full(b"tkhd", 0b0011, &fields)
}

fn mdhd(timescale: u32) -> Vec<u8> {
    // The language is `eng`: letters 5, 14 and 7 of the alphabet.
    let language = (5 << 10) | (14 << 5) | 7;
    full(
        b"mdhd",
        0,
        &[&words(&[1, 2, timescale, 2502]), &halves(&[language, 0])],
    )
}

fn hdlr(handler: &[u8; 4]) -> Vec<u8> {
    full(b"hdlr", 0, &[&[0; 4], handler, &[0; 12], b"a name\0"])
}

fn dinf(entries: &[Vec<u8>]) -> Vec<u8> {
    let dref = full(
        b"dref",
        0,
        &[&words(&[entries.len() as u32]), &entries.concat()],
    );
    bx(b"dinf", &[&dref])
}

fn in_this_file() -> Vec<u8> {
    full(b"url ", 1, &[])
}

fn stsd(entries: &[Vec<u8>]) -> Vec<u8> {
    full(
        b"stsd",
        0,
        &[&words(&[entries.len() as u32]), &entries.concat()],
    )
}

fn jp2h(width: u32, height: u32) -> Vec<u8> {
    let ihdr = bx(
        b"ihdr",
        &[&words(&[height, width]), &halves(&[3]), &[7, 7, 0, 0]],
    );
    let colr = bx(b"colr", &[&[1, 0, 0], &words(&[18])]);
    bx(b"jp2h", &[&ihdr, &colr])
}

/// The fields of a video sample entry of 40 by 31 pixels.
fn video_fields() -> Vec<u8> {
    [
        &[0; 6][..],
        &halves(&[1]),
        &[0; 16],
        &halves(&[40, 31]),
        &words(&[72 << 16, 36 << 16, 0]),
        &halves(&[1]),
        &[0; 32],
        &halves(&[0x18, 0xffff]),
    ]
    .concat()
}

fn mjp2(boxes: &[Vec<u8>]) -> Vec<u8> {
    bx(b"mjp2", &[&video_fields(), &boxes.concat()])
}

fn stsz(sizes: &[u32]) -> Vec<u8> {
    full(
        b"stsz",
        0,
        &[&words(&[0, sizes.len() as u32]), &words(sizes)],
    )
}

/// A table of a count and then its entries, as words.
fn table(kind: &[u8; 4], entries: &[&[u32]]) -> Vec<u8> {
    full(
        kind,
        0,
        &[&words(&[entries.len() as u32]), &words(&entries.concat())],
    )
}

/// Three frames in two chunks, for the media of [`media`] at byte 40.
fn video() -> TrackBoxes {
    TrackBoxes {
        tkhd: tkhd(7),
        edts: bx(
            b"edts",
            &[&table(
                b"elst",
                &[&[10, u32::MAX, ONE], &[80, 1001, ONE], &[5, 2002, 0]],
            )],
        ),
        mdhd: mdhd(30_000),
        hdlr: hdlr(b"vide"),
        header: full(b"vmhd", 1, &[&halves(&[0x24, 1, 2, 3])]),
        dinf: dinf(&[in_this_file()]),
        stsd: stsd(&[mjp2(&[jp2h(40, 31)])]),
        stts: table(b"stts", &[&[2, 1001], &[1, 500]]),
        ctts: table(b"ctts", &[&[1, 2002], &[2, 0]]),
        sizes: stsz(&[11, 22, 13]),
        stsc: table(b"stsc", &[&[1, 2, 1], &[2, 1, 1]]),
        chunks: table(b"stco", &[&[40], &[78]]),
    }
}

/// Six samples of four bytes in one chunk at byte 91.
fn audio() -> TrackBoxes {
    TrackBoxes {
        tkhd: tkhd(8),
        edts: Vec::new(),
        mdhd: mdhd(8000),
        hdlr: hdlr(b"soun"),
        header: full(b"smhd", 0, &[&halves(&[0xff80, 0])]),
        dinf: dinf(&[in_this_file()]),
        stsd: stsd(&[pcm(b"twos")]),
        stts: table(b"stts", &[&[6, 1]]),
        ctts: Vec::new(),
        sizes: full(b"stsz", 0, &[&words(&[4, 6])]),
        stsc: table(b"stsc", &[&[1, 6, 1]]),
        chunks: table(b"stco", &[&[91]]),
    }
}

fn pcm(format: &[u8; 4]) -> Vec<u8> {
    bx(
        format,
        &[
            &[0; 6],
            &halves(&[1]),
            &[0; 8],
            &halves(&[2, 16, 0, 0]),
            &words(&[8000 << 16]),
        ],
    )
}

/// The media: 11, 22 and 13 bytes of frames, with 5 of nothing before the
/// third, and then 24 of audio.
fn media() -> Vec<u8> {
    let open_ended = [&[0; 4][..], b"jp2c", &[4, 5, 6, 7]].concat();
    [
        bx(b"jp2c", &[&[1, 2, 3]]),
        bx(b"free", &[&[9, 9]]),
        open_ended,
        vec![0xee; 5],
        bx(b"jp2c", &[&[10, 11, 12, 13, 14]]),
        (0..24).collect(),
    ]
    .concat()
}

fn start() -> Vec<u8> {
    [
        bx(b"jP  ", &[&[0x0d, 0x0a, 0x87, 0x0a]]),
        bx(b"ftyp", &[b"mjp2", &[0; 4], b"mjp2"]),
    ]
    .concat()
}

fn mvhd() -> Vec<u8> {
    full(
        b"mvhd",
        0,
        &[
            &words(&[21, 22, 600, 90, 2 * ONE]),
            &halves(&[0x0080]),
            &[0; 10],
            &words(&UNITY),
            &[0; 24],
            &words(&[9]),
        ],
    )
}

fn moov(tracks: &[TrackBoxes]) -> Vec<u8> {
    let tracks: Vec<_> = tracks.iter().flat_map(TrackBoxes::trak).collect();
    bx(b"moov", &[&mvhd(), &tracks])
}

/// Media first, so that a test may change the movie box without moving it.
fn file_with(movie: &[u8], media: &[u8]) -> Vec<u8> {
    [&start()[..], &bx(b"mdat", &[media]), movie].concat()
}

fn file(tracks: &[TrackBoxes]) -> Vec<u8> {
    file_with(&moov(tracks), &media())
}

/// A file whose one track differs from [`video`].
fn video_with(change: impl FnOnce(&mut TrackBoxes)) -> Vec<u8> {
    let mut track = video();
    change(&mut track);
    file(&[track])
}

/// A file whose audio track differs from [`audio`].
fn audio_with(change: impl FnOnce(&mut TrackBoxes)) -> Vec<u8> {
    let mut track = audio();
    change(&mut track);
    file(&[video(), track])
}

fn invalid_box(input: &[u8], kind: &[u8; 4], says: &str) {
    match Movie::read(input) {
        Err(ContainerError::InvalidBox {
            box_type: Some(FourCc(found)),
            message,
            ..
        }) => {
            assert_eq!(found, *kind, "{message}");
            assert!(message.contains(says), "{message}");
        }
        other => panic!("{says}: {other:?}"),
    }
}

fn unsupported<T: fmt::Debug>(result: Result<T>, kind: &[u8; 4]) {
    match result {
        Err(ContainerError::Unsupported {
            box_type: Some(FourCc(found)),
            ..
        }) => assert_eq!(found, *kind),
        other => panic!("{:?}: {other:?}", FourCc(*kind)),
    }
}

fn description<'t, 'a>(movie: &'t Movie<'a>) -> &'t FrameDescription<'a> {
    let Media::Video { descriptions, .. } = &movie.tracks[0].media else {
        panic!("not a video track");
    };
    let VideoDescription::MotionJpeg2000(description) = &descriptions[0] else {
        panic!("not Motion JPEG 2000");
    };
    description
}

#[test]
fn the_fields_of_every_box_are_reported() {
    let input = file(&[video(), audio()]);
    let movie = Movie::read(&input).unwrap();
    assert_eq!(movie.file_type.brand, MJP2);
    assert_eq!(movie.creation_time, 21);
    assert_eq!(movie.modification_time, 22);
    assert_eq!(movie.timescale, 600);
    assert_eq!(movie.duration, Some(90));
    assert_eq!(movie.rate, 0x2_0000);
    assert_eq!(movie.volume, 0x80);
    let one = 0x1_0000;
    assert_eq!(
        movie.matrix,
        Matrix {
            a: one,
            b: 0,
            c: 0,
            d: one,
            tx: 0,
            ty: 0
        }
    );
    assert_eq!(movie.tracks.len(), 2);

    let track = movie.track(7).unwrap();
    assert_eq!(track.id, 7);
    assert!(track.enabled && track.in_movie);
    assert!(!track.in_preview && !track.size_is_aspect_ratio);
    assert_eq!((track.creation_time, track.modification_time), (11, 12));
    assert_eq!(track.duration, Some(90));
    assert_eq!((track.layer, track.alternate_group), (-1, 3));
    assert_eq!(track.volume, 0x100);
    assert_eq!(
        track.matrix,
        Matrix {
            a: one,
            b: 2,
            c: 3,
            d: 4 * one,
            tx: 5,
            ty: 6
        }
    );
    assert_eq!((track.width, track.height), (640 << 16, 480 << 16));
    assert_eq!(track.timescale, 30_000);
    assert_eq!(track.media_duration, Some(2502));
    assert_eq!(&track.language, b"eng");
    assert_eq!(track.handler, VIDEO_HANDLER);
    assert_eq!(
        track.edits,
        [
            Edit {
                duration: 10,
                content: EditContent::Empty
            },
            Edit {
                duration: 80,
                content: EditContent::Media(1001)
            },
            Edit {
                duration: 5,
                content: EditContent::Dwell(2002)
            },
        ]
    );
    let Media::Video {
        graphics_mode,
        opcolor,
        ..
    } = &track.media
    else {
        panic!("not a video track");
    };
    assert_eq!(*graphics_mode, GraphicsMode::Transparent);
    assert_eq!(*opcolor, [1, 2, 3]);

    let entry = description(&movie);
    assert_eq!((entry.width, entry.height, entry.depth), (40, 31, 0x18));
    assert_eq!(entry.horizontal_resolution, 72 << 16);
    assert_eq!(entry.vertical_resolution, 36 << 16);
    assert_eq!(entry.jp2_header, &jp2h(40, 31)[8..]);
    assert_eq!(
        (entry.image_header.width, entry.image_header.height),
        (40, 31)
    );
    assert_eq!(entry.image_header.components, 3);
    assert_eq!(entry.bits_per_component, None);
    assert_eq!(
        entry.color_specification.method,
        ColorSpecificationMethod::Enumerated
    );
    assert_eq!(
        entry.color_specification.enumerated_color_space,
        Some(EnumeratedColorSpace::SYcc)
    );
    assert_eq!(entry.fields, FieldCoding::Whole);
    assert_eq!(entry.original_format, None);
    assert_eq!(entry.profiles, None);
    assert_eq!(entry.prefix, b"");
    assert_eq!(entry.subsampling, None);
    assert_eq!(entry.pixel_aspect_ratio, None);
    assert_eq!(entry.clean_aperture, None);

    let track = movie.track(8).unwrap();
    assert!(track.edits.is_empty());
    assert_eq!(
        track.media,
        Media::Audio {
            balance: -128,
            descriptions: vec![AudioDescription::TwosComplement(PcmDescription {
                channels: 2,
                bits_per_sample: 16,
                sample_rate: 8000 << 16,
                sampling_rate: None,
            })],
        }
    );
    assert!(movie.track(9).is_none());
}

#[test]
fn a_frame_and_its_time_are_found_by_index() {
    let input = file(&[video()]);
    let movie = Movie::read(&input).unwrap();
    let track = &movie.tracks[0];
    assert_eq!(track.sample_count(), Some(3));
    // Twice 1001 and once 500.
    assert_eq!(track.sample_duration(), Some(2502));

    let media = media();
    // Offset, length, decoding time, duration, composition time, codestream.
    type Expected<'a> = (u64, usize, u64, u32, u64, &'a [u8]);
    let expected: [Expected<'_>; 3] = [
        (40, 11, 0, 1001, 2002, &[1, 2, 3]),
        (51, 22, 1001, 1001, 1001, &[4, 5, 6, 7]),
        (78, 13, 2002, 500, 2002, &[10, 11, 12, 13, 14]),
    ];
    for (index, (offset, len, decode_time, duration, composition_time, body)) in (0..).zip(expected)
    {
        let frame = track.frame(index).unwrap().unwrap();
        let start = offset as usize - 40;
        assert_eq!(
            frame.sample,
            Sample {
                index,
                offset,
                data: &media[start..start + len],
                description: 0,
                decode_time,
                duration,
                composition_time,
            }
        );
        assert_eq!(frame.first, Codestream { prefix: b"", body });
        assert_eq!(frame.second, None);
        // Nothing is copied.
        assert!(input.as_ptr_range().contains(&frame.first.body.as_ptr()));
    }
    assert_eq!(track.frame(3), Ok(None));
    assert_eq!(track.frame(u32::MAX), Ok(None));
    assert_eq!(track.samples().unwrap().size_hint(), (3, Some(3)));
    assert_eq!(track.frames_from(2).unwrap().count(), 1);
}

#[test]
fn samples_of_one_size_need_no_table() {
    let input = file(&[video(), audio()]);
    let movie = Movie::read(&input).unwrap();
    let track = movie.track(8).unwrap();
    let samples: Vec<_> = track.samples().unwrap().collect();
    assert_eq!(samples.len(), 6);
    // The audio starts at byte 91 and counts up from zero.
    assert_eq!(samples[0].offset, 91);
    assert_eq!(samples[4].offset, 107);
    assert_eq!(samples[4].data, [16, 17, 18, 19]);
    assert_eq!(samples[4].decode_time, 4);
    assert_eq!(samples[4].composition_time, 4);
    assert_eq!(track.sample(4), Ok(Some(samples[4])));
    unsupported(track.frame(0), b"soun");
}

/// Ten samples of 1 to 10 bytes in six chunks of 1, 1, 3, 3, 1 and 1 samples,
/// with two sample entries.
fn many_runs(sizes: Vec<u8>) -> Vec<u8> {
    let mut track = video();
    track.stsd = stsd(&[mjp2(&[jp2h(40, 31)]), mjp2(&[jp2h(40, 31)])]);
    // Entries for no samples are passed over.
    track.stts = table(
        b"stts",
        &[&[0, 0], &[4, 10], &[0, 5], &[5, 3], &[1, 0], &[0, 0]],
    );
    track.ctts = table(b"ctts", &[&[3, 0], &[0, 7], &[7, 2]]);
    track.sizes = sizes;
    track.stsc = table(b"stsc", &[&[1, 1, 1], &[3, 3, 2], &[5, 1, 1]]);
    // Not in file order.
    track.chunks = table(b"stco", &[&[100], &[90], &[40], &[60], &[101], &[41]]);
    file_with(&moov(&[track]), &[0; 80])
}

#[test]
fn every_way_to_store_sizes_finds_the_same_samples() {
    let packed = |bits: u32, sizes: &[u8]| full(b"stz2", 0, &[&words(&[bits, 10]), sizes]);
    let tables = [
        stsz(&[1, 2, 3, 4, 5, 6, 7, 8, 9, 10]),
        packed(4, &[0x12, 0x34, 0x56, 0x78, 0x9a]),
        packed(8, &[1, 2, 3, 4, 5, 6, 7, 8, 9, 10]),
        packed(16, &halves(&[1, 2, 3, 4, 5, 6, 7, 8, 9, 10])),
    ];
    // Offset, length, description, decoding, composition.
    let expected = [
        (100, 1, 0, 0, 0),
        (90, 2, 0, 10, 10),
        (40, 3, 1, 20, 20),
        (43, 4, 1, 30, 32),
        (47, 5, 1, 40, 42),
        (60, 6, 1, 43, 45),
        (66, 7, 1, 46, 48),
        (73, 8, 1, 49, 51),
        (101, 9, 0, 52, 54),
        (41, 10, 0, 55, 57),
    ];
    for sizes in tables {
        let input = many_runs(sizes);
        let movie = Movie::read(&input).unwrap();
        let track = &movie.tracks[0];
        let seen: Vec<_> = track.samples().unwrap().collect();
        let seen_fields: Vec<_> = seen
            .iter()
            .map(|sample| {
                (
                    sample.offset,
                    sample.data.len(),
                    sample.description,
                    sample.decode_time,
                    sample.composition_time,
                )
            })
            .collect();
        assert_eq!(seen_fields, expected);
        assert_eq!(seen[9].duration, 0);
        assert_eq!(track.sample_duration(), Some(55));
        for start in 0..=10 {
            let rest: Vec<_> = track.samples_from(start).unwrap().collect();
            assert_eq!(rest, seen[start as usize..], "from {start}");
        }
    }
}

#[test]
fn an_odd_number_of_half_byte_sizes_fills_its_last_byte() {
    let input = video_with(|track| {
        track.sizes = full(b"stz2", 0, &[&words(&[4, 3]), &[0xb9, 0xdf]]);
        track.stsc = table(b"stsc", &[&[1, 3, 1]]);
        track.chunks = table(b"stco", &[&[40]]);
    });
    let movie = Movie::read(&input).unwrap();
    let samples: Vec<_> = movie.tracks[0]
        .samples()
        .unwrap()
        .map(|sample| (sample.offset, sample.data.len()))
        .collect();
    assert_eq!(samples, [(40, 11), (51, 9), (60, 13)]);
}

#[test]
fn wide_boxes_say_the_same_as_narrow_ones() {
    let longs = |values: &[u64]| -> Vec<u8> {
        values
            .iter()
            .flat_map(|value| value.to_be_bytes())
            .collect()
    };
    let mut track = video();
    track.tkhd = full(
        b"tkhd",
        VERSION_1 | 0b1101,
        &[
            &longs(&[1 << 33, 1 << 34]),
            &words(&[7, 0]),
            &longs(&[u64::MAX, 0]),
            &halves(&[0; 4]),
            &words(&UNITY),
            &words(&[0, 0]),
        ],
    );
    track.mdhd = full(
        b"mdhd",
        VERSION_1,
        &[&longs(&[1, 2]), &words(&[90]), &longs(&[1 << 35]), &[0; 4]],
    );
    let entry = |duration: u64, time: i64| {
        [&longs(&[duration])[..], &time.to_be_bytes(), &words(&[ONE])].concat()
    };
    track.edts = bx(
        b"edts",
        &[&full(
            b"elst",
            VERSION_1,
            &[&words(&[2]), &entry(1 << 40, -1), &entry(3, 1 << 41)],
        )],
    );
    track.chunks = full(b"co64", 0, &[&words(&[2]), &longs(&[40 + 8, 78 + 8])]);
    let mvhd = full(
        b"mvhd",
        VERSION_1,
        &[
            &longs(&[1 << 36, 1 << 37]),
            &words(&[600]),
            &longs(&[1 << 38]),
            &words(&[ONE]),
            &[0; 12],
            &words(&UNITY),
            &[0; 28],
        ],
    );
    let movie = bx(b"moov", &[&mvhd, &track.trak()]);
    // Both boxes at the top level have 64-bit lengths, so all is 8 later.
    let long = |kind: &[u8; 4], contents: &[u8]| {
        [
            &words(&[1])[..],
            kind,
            &longs(&[contents.len() as u64 + 16]),
            contents,
        ]
        .concat()
    };
    let input = [start(), long(b"mdat", &media()), long(b"moov", &movie[8..])].concat();

    let movie = Movie::read(&input).unwrap();
    assert_eq!(movie.creation_time, 1 << 36);
    assert_eq!(movie.modification_time, 1 << 37);
    assert_eq!(movie.duration, Some(1 << 38));
    let track = &movie.tracks[0];
    assert_eq!(track.creation_time, 1 << 33);
    assert_eq!(track.modification_time, 1 << 34);
    assert_eq!(track.duration, None);
    assert!(track.enabled && !track.in_movie);
    assert!(track.in_preview && track.size_is_aspect_ratio);
    assert_eq!((track.timescale, track.media_duration), (90, Some(1 << 35)));
    assert_eq!(track.edits[0].duration, 1 << 40);
    assert_eq!(track.edits[0].content, EditContent::Empty);
    assert_eq!(track.edits[1].content, EditContent::Media(1 << 41));
    let bodies: Vec<_> = track
        .frames()
        .unwrap()
        .map(|frame| frame.unwrap().first.body)
        .collect();
    assert_eq!(
        bodies,
        [&[1, 2, 3][..], &[4, 5, 6, 7], &[10, 11, 12, 13, 14]]
    );
}

#[test]
fn a_duration_of_all_ones_is_not_known() {
    let mut track = video();
    // After the box header, version and flags, two times and the timescale.
    track.mdhd[24..28].copy_from_slice(&[0xff; 4]);
    let input = file(&[track]);
    assert_eq!(Movie::read(&input).unwrap().tracks[0].media_duration, None);
}

#[test]
fn the_optional_boxes_of_the_sample_entry_are_reported() {
    let input = video_with(|track| {
        track.stsd = stsd(&[mjp2(&[
            bx(b"fiel", &[&[1, 99]]),
            bx(b"orfo", &[&[2, 16]]),
            full(b"jp2p", 0, &[b"abcdefgh"]),
            bx(b"jp2x", &[&[0xff, 0x4f]]),
            bx(b"jsub", &[&[2, 1, 0, 4]]),
            bx(b"pasp", &[&words(&[10, 11])]),
            bx(b"clap", &[&words(&[38, 1, 30, 1, u32::MAX, 2, 1, 2])]),
            bx(b"colr", &[b"nclx", &[0; 7]]),
            jp2h(40, 31),
        ])]);
    });
    let movie = Movie::read(&input).unwrap();
    let entry = description(&movie);
    // The order says nothing of one field.
    assert_eq!(entry.fields, FieldCoding::Whole);
    assert_eq!(
        entry.original_format,
        Some(OriginalFormat::TwoFields(OriginalFieldOrder::TopLater))
    );
    assert_eq!(entry.profiles, Some(&[*b"abcd", *b"efgh"][..]));
    assert_eq!(
        entry.subsampling,
        Some(Subsampling {
            horizontal: 2,
            vertical: 1,
            horizontal_offset: 0,
            vertical_offset: 4,
        })
    );
    assert_eq!(
        entry.pixel_aspect_ratio,
        Some(PixelAspectRatio {
            horizontal_spacing: 10,
            vertical_spacing: 11,
        })
    );
    assert_eq!(
        entry.clean_aperture,
        Some(CleanAperture {
            width: [38, 1],
            height: [30, 1],
            horizontal_offset: (-1, 2),
            vertical_offset: (1, 2),
        })
    );
    // The prefix goes before what the sample holds.
    let frame = movie.tracks[0].frame(0).unwrap().unwrap();
    assert_eq!(
        frame.first,
        Codestream {
            prefix: &[0xff, 0x4f],
            body: &[1, 2, 3],
        }
    );
}

#[test]
fn a_sample_of_two_fields_has_two_codestreams() {
    // 9 + 10 + 11 bytes, of which the second box is not a codestream and the
    // last has no length.
    let sample = [
        bx(b"jp2c", &[&[1]]),
        bx(b"free", &[&[0, 0]]),
        [&[0; 4][..], b"jp2c", &[2, 3, 4]].concat(),
    ]
    .concat();
    let with = |field_box: &[u8], sample: &[u8]| {
        let mut track = video();
        track.stsd = stsd(&[mjp2(&[
            jp2h(40, 31),
            bx(b"jp2x", &[&[0xaa]]),
            field_box.to_vec(),
        ])]);
        track.stts = table(b"stts", &[&[1, 1]]);
        track.ctts = Vec::new();
        track.sizes = stsz(&[sample.len() as u32]);
        track.stsc = table(b"stsc", &[&[1, 1, 1]]);
        track.chunks = table(b"stco", &[&[40]]);
        file_with(&moov(&[track]), sample)
    };
    for (order, expected) in [
        (0, FieldOrder::Unknown),
        (1, FieldOrder::TopFirst),
        (6, FieldOrder::BottomFirst),
    ] {
        let input = with(&bx(b"fiel", &[&[2, order]]), &sample);
        let movie = Movie::read(&input).unwrap();
        assert_eq!(description(&movie).fields, FieldCoding::TwoFields(expected));
        let frame = movie.tracks[0].frame(0).unwrap().unwrap();
        assert_eq!(
            frame.first,
            Codestream {
                prefix: &[0xaa],
                body: &[1]
            }
        );
        assert_eq!(
            frame.second,
            Some(Codestream {
                prefix: &[0xaa],
                body: &[2, 3, 4]
            })
        );
    }

    // The number of codestreams is the number of fields.
    let two = bx(b"fiel", &[&[2, 1]]);
    let one = bx(b"jp2c", &[&[1]]);
    for (field_box, sample) in [
        (&two[..], one.clone()),
        (&two[..], one.repeat(3)),
        (&[][..], one.repeat(2)),
        (&[][..], bx(b"free", &[])),
        (&[][..], Vec::new()),
    ] {
        let input = with(field_box, &sample);
        let movie = Movie::read(&input).unwrap();
        assert!(matches!(
            movie.tracks[0].frame(0),
            Err(ContainerError::InvalidBox {
                box_type: Some(boxes::CONTIGUOUS_CODESTREAM),
                offset: Some(40),
                ..
            })
        ));
    }
    // A box in a sample does not reach past it, whatever follows in the file.
    let input = with(&[], &[0, 0, 0, 12, b'j', b'p', b'2', b'c', 1, 2, 3]);
    let movie = Movie::read(&input).unwrap();
    assert_eq!(
        movie.tracks[0].frame(0),
        Err(ContainerError::TruncatedInput {
            offset: 40,
            needed: 12,
            remaining: 11
        })
    );

    for undefined in [[2, 2], [3, 1], [0, 0]] {
        let input = with(&bx(b"fiel", &[&undefined]), &sample);
        invalid_box(&input, b"fiel", "undefined");
    }
}

#[test]
fn a_file_may_be_a_still_image_too() {
    let codestream = bx(b"jp2c", &[&[1, 2]]);
    let input = [
        bx(b"jP  ", &[&[0x0d, 0x0a, 0x87, 0x0a]]),
        bx(b"ftyp", &[b"mjp2", &[0; 4], b"mjp2jp2 "]),
        jp2h(40, 31),
        bx(b"mdat", &[&media()]),
        codestream,
    ]
    .concat();
    // Before the media, this file has another brand and a JP2 Header box more.
    let shift = jp2h(40, 31).len() as u32 + 4;
    let mut track = video();
    track.chunks = table(b"stco", &[&[40 + shift], &[78 + shift]]);
    let input = [input, moov(&[track])].concat();
    let still = crate::parse(&input).unwrap();
    assert_eq!(still.kind, ContainerKind::Jp2);
    assert_eq!(still.primary_codestream(&input), Ok(Some(&[1, 2][..])));
    let movie = Movie::read(&input).unwrap();
    let frame = movie.tracks[0].frame(0).unwrap().unwrap();
    assert_eq!(frame.first.body, [1, 2, 3]);
}

#[test]
fn other_tracks_do_not_stop_a_file_from_being_read() {
    // Nothing but the headers of these is looked at, so the rest may be of a
    // kind that would be refused in a track that is read.
    let mut hint = video();
    hint.tkhd = tkhd(8);
    hint.hdlr = hdlr(b"hint");
    hint.header = Vec::new();
    hint.dinf = Vec::new();
    hint.stsd = Vec::new();
    hint.edts = bx(b"edts", &[&full(b"elst", 1, &[&words(&[0])])]);
    let mut compressed = audio();
    compressed.tkhd = tkhd(9);
    compressed.stsd = stsd(&[bx(b"mp4a", &[&[0; 8]])]);
    compressed.dinf = dinf(&[full(b"url ", 0, &[b"elsewhere\0"])]);
    let mut encrypted = video();
    encrypted.tkhd = tkhd(10);
    encrypted.stsd = stsd(&[bx(b"encv", &[&video_fields()])]);
    let input = file(&[video(), hint, compressed, encrypted]);
    let movie = Movie::read(&input).unwrap();
    assert!(movie.tracks[0].frame(0).unwrap().is_some());
    for (id, kind, formats) in [
        (8, b"hint", &[][..]),
        (9, b"mp4a", &[FourCc(*b"mp4a")]),
        (10, b"encv", &[FourCc(*b"encv")]),
    ] {
        let track = movie.track(id).unwrap();
        assert_eq!(
            track.media,
            Media::Other {
                formats: formats.to_vec()
            }
        );
        assert!(track.edits.is_empty());
        assert_eq!(track.sample_count(), None);
        assert_eq!(track.sample_duration(), None);
        unsupported(track.sample(0), kind);
        unsupported(track.frame(0), kind);
    }
}

#[test]
fn a_track_may_mix_formats() {
    let input = video_with(|track| {
        track.stsd = stsd(&[mjp2(&[jp2h(40, 31)]), bx(b"mp4v", &[&[0; 6], &[0, 1]])]);
        track.stsc = table(b"stsc", &[&[1, 2, 1], &[2, 1, 2]]);
    });
    let movie = Movie::read(&input).unwrap();
    let track = &movie.tracks[0];
    assert!(track.frame(1).unwrap().is_some());
    assert_eq!(track.sample(2).unwrap().unwrap().description, 1);
    unsupported(track.frame(2), b"mp4v");
}

#[test]
fn every_truncation_is_an_error() {
    let movie_first = {
        // The movie comes before its media, so chunks are that much later.
        let mut tracks = [video(), audio()];
        let shift = moov(&tracks).len() as u32;
        tracks[0].chunks = table(b"stco", &[&[40 + shift], &[78 + shift]]);
        tracks[1].chunks = table(b"stco", &[&[91 + shift]]);
        [start(), moov(&tracks), bx(b"mdat", &[&media()])].concat()
    };
    for input in [file(&[video(), audio()]), movie_first] {
        assert!(Movie::read(&input).is_ok());
        for len in 0..input.len() {
            assert!(Movie::read(&input[..len]).is_err(), "{len} bytes");
        }
    }
}

/// Reads everything that a hostile file still allows to be read.
fn exercise(input: &[u8]) {
    let Ok(movie) = Movie::read(input) else {
        return;
    };
    for track in &movie.tracks {
        if let Ok(samples) = track.samples() {
            for sample in samples.take(16) {
                assert_eq!(track.sample(sample.index), Ok(Some(sample)));
            }
            let last = track.sample_count().unwrap().saturating_sub(1);
            assert!(track.samples_from(last).unwrap().count() <= 1);
        }
        if let Ok(frames) = track.frames() {
            assert!(frames.take(16).filter(Result::is_ok).count() <= 16);
        }
    }
}

#[test]
fn no_word_of_a_file_can_make_the_reader_fail_badly() {
    let input = file(&[video(), audio()]);
    for offset in 0..input.len() - 3 {
        for word in [0, 1, 2, 7, 8, 9, 0x7fff_ffff, 0x8000_0000, u32::MAX] {
            let mut hostile = input.clone();
            hostile[offset..offset + 4].copy_from_slice(&word.to_be_bytes());
            exercise(&hostile);
        }
    }
}

#[test]
fn a_box_that_is_cut_short_in_its_parent_is_an_error() {
    /// The place of every box in a part of a file, with those inside it.
    fn places(input: &[u8], start: usize, end: usize, found: &mut Vec<(usize, usize)>) {
        let mut offset = start;
        while offset < end {
            let len = u32::from_be_bytes(input[offset..offset + 4].try_into().unwrap()) as usize;
            found.push((offset, len));
            let inside = match &input[offset + 4..offset + 8] {
                b"moov" | b"trak" | b"mdia" | b"minf" | b"dinf" | b"stbl" | b"edts" | b"jp2h" => 8,
                b"dref" | b"stsd" => 16,
                b"mjp2" => 86,
                _ => len,
            };
            places(input, offset + inside, offset + len, found);
            offset += len;
        }
    }
    let input = file(&[video(), audio()]);
    let mut found = Vec::new();
    places(&input, 0, input.len(), &mut found);
    assert!(found.len() > 40, "{}", found.len());
    for (offset, len) in found {
        for wrong in [0, 2, 7, len + 1, len + 4, 0x7fff_ffff, u32::MAX as usize] {
            let mut hostile = input.clone();
            hostile[offset..offset + 4].copy_from_slice(&(wrong as u32).to_be_bytes());
            // The movie box ends the file, so it alone may be open-ended.
            if wrong == 0 && &input[offset + 4..offset + 8] == b"moov" {
                assert!(Movie::read(&hostile).is_ok());
            } else {
                assert!(Movie::read(&hostile).is_err(), "{wrong} at {offset}");
            }
        }
    }
}

#[test]
fn a_count_is_checked_before_it_is_used() {
    // Each replaces the first count of a table, after 8 bytes of header and 4
    // of version and flags, and any fields before the count.
    type Field = fn(&mut TrackBoxes) -> &mut Vec<u8>;
    let tables: [(&[u8; 4], usize, Field); 7] = [
        (b"stts", 12, |track| &mut track.stts),
        (b"ctts", 12, |track| &mut track.ctts),
        (b"stsz", 16, |track| &mut track.sizes),
        (b"stsc", 12, |track| &mut track.stsc),
        (b"stco", 12, |track| &mut track.chunks),
        (b"elst", 20, |track| &mut track.edts),
        (b"stsd", 12, |track| &mut track.stsd),
    ];
    for (kind, at, field) in tables {
        for count in [4, 0x1000_0000, 0x2000_0001, u32::MAX] {
            let input = video_with(|track| {
                field(track)[at..at + 4].copy_from_slice(&count.to_be_bytes());
            });
            match kind {
                b"stsd" => assert!(matches!(
                    Movie::read(&input),
                    Err(ContainerError::TruncatedInput { .. })
                )),
                _ => invalid_box(&input, kind, "too short"),
            }
        }
    }
    let input = video_with(|track| {
        track.dinf[20..24].copy_from_slice(&u32::MAX.to_be_bytes());
    });
    assert!(matches!(
        Movie::read(&input),
        Err(ContainerError::TruncatedInput { .. })
    ));
}

#[test]
fn samples_without_a_table_are_bounded_by_the_file() {
    // Four thousand million samples of one byte, in one chunk.
    let many = audio_with(|track| {
        track.sizes = full(b"stsz", 0, &[&words(&[1, u32::MAX])]);
        track.stts = table(b"stts", &[&[u32::MAX, u32::MAX]]);
        track.stsc = table(b"stsc", &[&[1, u32::MAX, 1]]);
    });
    invalid_box(&many, b"stco", "not wholly in the file");
    // One more byte than there is after the offset.
    let len = file(&[video(), audio()]).len() as u32;
    for (offset, fits) in [(len - 24, true), (len - 23, false), (u32::MAX, false)] {
        let input = audio_with(|track| track.chunks = table(b"stco", &[&[offset]]));
        assert_eq!(Movie::read(&input).is_ok(), fits, "{offset}");
    }
    let input = audio_with(|track| {
        track.chunks = full(b"co64", 0, &[&words(&[1]), &[0xff; 8]]);
    });
    invalid_box(&input, b"co64", "not wholly in the file");
    // Chunks may share bytes, so a count may pass the length of the file.
    let chunks = 1000;
    let input = audio_with(|track| {
        track.sizes = full(b"stsz", 0, &[&words(&[1, 100 * chunks])]);
        track.stts = table(b"stts", &[&[100 * chunks, u32::MAX]]);
        track.stsc = table(b"stsc", &[&[1, 100, 1]]);
        let offsets = words(&vec![0; chunks as usize]);
        track.chunks = full(b"stco", 0, &[&words(&[chunks]), &offsets]);
    });
    let movie = Movie::read(&input).unwrap();
    let track = movie.track(8).unwrap();
    assert_eq!(track.sample_count(), Some(100_000));
    assert_eq!(track.sample_duration(), Some(100_000 * 0xffff_ffff));
    let last = track.sample(99_999).unwrap().unwrap();
    assert_eq!((last.offset, last.decode_time), (99, 99_999 * 0xffff_ffff));
}

#[test]
fn tables_that_disagree_are_errors() {
    type Change = fn(&mut TrackBoxes);
    let cases: [(&[u8; 4], &str, Change); 25] = [
        (b"stts", "every sample", |t| {
            t.stts = table(b"stts", &[&[2, 1]]);
        }),
        (b"stts", "more samples", |t| {
            t.stts = table(b"stts", &[&[4, 1]]);
        }),
        (b"stts", "more samples", |t| {
            t.stts = table(b"stts", &[&[2, 1], &[u32::MAX, 1]]);
        }),
        (b"stts", "no duration", |t| {
            t.stts = table(b"stts", &[&[1, 0], &[2, 1]]);
        }),
        (b"stts", "no duration", |t| {
            t.stts = table(b"stts", &[&[1, 1], &[2, 0]]);
        }),
        (b"ctts", "every sample", |t| {
            t.ctts = table(b"ctts", &[&[2, 1]]);
        }),
        (b"ctts", "more samples", |t| {
            t.ctts = table(b"ctts", &[&[2, 1], &[2, 1]]);
        }),
        (b"stsc", "every sample", |t| {
            t.stsc = table(b"stsc", &[&[1, 1, 1]]);
        }),
        (b"stsc", "more samples", |t| {
            t.stsc = table(b"stsc", &[&[1, 2, 1]]);
        }),
        (b"stsc", "every sample", |t| t.stsc = table(b"stsc", &[])),
        (b"stsc", "first chunk", |t| {
            t.stsc = table(b"stsc", &[&[2, 3, 1]]);
        }),
        (b"stsc", "first chunk", |t| {
            t.stsc = table(b"stsc", &[&[0, 3, 1]]);
        }),
        (b"stsc", "in order", |t| {
            t.stsc = table(b"stsc", &[&[1, 1, 1], &[1, 2, 1]]);
        }),
        (b"stsc", "in order", |t| {
            t.stsc = table(b"stsc", &[&[1, 1, 1], &[0, 2, 1]]);
        }),
        (b"stsc", "in order", |t| {
            t.stsc = table(b"stsc", &[&[1, 1, 1], &[3, 1, 1]]);
        }),
        (b"stsc", "in order", |t| {
            t.stsc = table(b"stsc", &[&[1, 1, 1], &[u32::MAX, 1, 1]]);
        }),
        (b"stsc", "hold a sample", |t| {
            t.stsc = table(b"stsc", &[&[1, 0, 1], &[2, 3, 1]]);
        }),
        (b"stsc", "sample entry", |t| {
            t.stsc = table(b"stsc", &[&[1, 2, 0], &[2, 1, 1]]);
        }),
        (b"stsc", "sample entry", |t| {
            t.stsc = table(b"stsc", &[&[1, 2, 1], &[2, 1, 2]]);
        }),
        (b"stco", "chunk 2", |t| {
            t.chunks = table(b"stco", &[&[40], &[0xffff]]);
        }),
        (b"stbl", "sample sizes", |t| t.sizes = Vec::new()),
        (b"stbl", "sample sizes", |t| {
            t.sizes
                .extend(full(b"stz2", 0, &[&words(&[8, 3]), &[11, 22, 13]]));
        }),
        (b"stz2", "4, 8 or 16", |t| {
            t.sizes = full(b"stz2", 0, &[&words(&[32, 3]), &[0; 12]]);
        }),
        (b"stbl", "chunk offsets", |t| t.chunks = Vec::new()),
        (b"stbl", "chunk offsets", |t| {
            t.chunks.extend(full(b"co64", 0, &[&words(&[0])]));
        }),
    ];
    for (kind, says, change) in cases {
        invalid_box(&video_with(change), kind, says);
    }
    // No samples at all agree with each other.
    let input = video_with(|t| {
        t.stts = table(b"stts", &[]);
        t.ctts = Vec::new();
        t.sizes = stsz(&[]);
        t.stsc = table(b"stsc", &[]);
        t.chunks = table(b"stco", &[]);
    });
    let movie = Movie::read(&input).unwrap();
    assert_eq!(movie.tracks[0].sample_count(), Some(0));
    assert_eq!(movie.tracks[0].frame(0), Ok(None));
}

#[test]
fn boxes_that_are_not_read_are_refused_by_name() {
    let file_and = |kind: &[u8; 4]| {
        let mut input = file(&[video()]);
        input.extend(bx(kind, &[&[0; 8]]));
        input
    };
    for kind in [b"moof", b"!mov", b"!mof"] {
        unsupported(Movie::read(&file_and(kind)), kind);
    }
    assert!(Movie::read(&file_and(b"meta")).is_ok());
    let extended = bx(b"moov", &[&mvhd(), &bx(b"mvex", &[]), &video().trak()]);
    unsupported(Movie::read(&file_with(&extended, &media())), b"mvex");

    type Change = fn(&mut TrackBoxes);
    let changes: [(&[u8; 4], Change); 14] = [
        (b"url ", |t| {
            t.dinf = dinf(&[full(b"url ", 0, &[b"file:elsewhere\0"])]);
        }),
        (b"urn ", |t| {
            t.dinf = dinf(&[full(b"urn ", 0, &[b"urn:elsewhere\0"])]);
        }),
        (b"imdt", |t| t.dinf = dinf(&[full(b"imdt", 1, &[&[0; 4]])])),
        (b"elst", |t| t.edts[16..20].copy_from_slice(&[0, 0, 0, 1])),
        (b"elst", |t| t.edts[16..20].copy_from_slice(&[2, 0, 0, 0])),
        (b"elst", |t| {
            t.edts = bx(b"edts", &[&table(b"elst", &[&[1, 0, 2 * ONE]])]);
        }),
        (b"elst", |t| {
            t.edts = bx(b"edts", &[&table(b"elst", &[&[1, 0, ONE + 1]])]);
        }),
        (b"elst", |t| {
            t.edts = bx(b"edts", &[&table(b"elst", &[])]);
        }),
        (b"ctts", |t| t.ctts[8] = 1),
        (b"tkhd", |t| t.tkhd[8] = 2),
        (b"stts", |t| t.stts[8] = 1),
        (b"stsd", |t| t.stsd[8] = 2),
        // The frame count of the sample entry: 16 bytes into `stsd`, 8 of the
        // entry's header and 40 of its fields.
        (b"mjp2", |t| t.stsd[16 + 8 + 41] = 2),
        (b"encv", |t| t.stsd[20..24].copy_from_slice(b"encv")),
    ];
    for (kind, change) in changes {
        unsupported(Movie::read(&video_with(change)), kind);
    }
    // A newer version of the list is needed for a newer audio entry only.
    let input = audio_with(|t| t.stsd[8] = 1);
    unsupported(Movie::read(&input), b"twos");
    assert!(Movie::read(&video_with(|t| t.stsd[8] = 1)).is_ok());
    // A reference that nothing uses may be of another file.
    let input = video_with(|t| {
        t.dinf = dinf(&[in_this_file(), full(b"url ", 0, &[b"elsewhere\0"])]);
    });
    assert!(Movie::read(&input).is_ok());
}

#[test]
fn a_structure_that_the_text_does_not_allow_is_an_error() {
    let movie = moov(&[video()]);
    let after_start = &file(&[video()])[32..];
    let with_start = |start: &[Vec<u8>]| [&start.concat()[..], after_start].concat();
    let signature = bx(b"jP  ", &[&[0x0d, 0x0a, 0x87, 0x0a]]);
    let brand = |brand: &[u8], list: &[u8]| bx(b"ftyp", &[brand, &[0; 4], list]);
    let mjp2_brand = brand(b"mjp2", b"mjp2");
    invalid_box(
        &[&mjp2_brand[..], after_start].concat(),
        b"ftyp",
        "first box",
    );
    let wrong = bx(b"jP  ", &[&[0x0d, 0x0a, 0x87, 0x0d]]);
    invalid_box(&with_start(&[wrong]), b"jP  ", "magic");
    invalid_box(
        &with_start(&[signature.clone(), bx(b"free", &[]), mjp2_brand.clone()]),
        b"free",
        "second box",
    );
    for (major, list) in [(b"mjp2", b"mj2s"), (b"jp2 ", b"mjp2")] {
        let input = with_start(&[signature.clone(), brand(major, list)]);
        invalid_box(&input, b"ftyp", "`mjp2`");
    }
    for (extra, kind) in [
        (&signature, b"jP  "),
        (&mjp2_brand, b"ftyp"),
        (&movie, b"moov"),
    ] {
        let input = [file(&[video()]), extra.clone()].concat();
        invalid_box(&input, kind, "once");
    }
    invalid_box(&start(), b"moov", "no movie box");

    let no_header = bx(b"moov", &[&video().trak()]);
    invalid_box(&file_with(&no_header, &media()), b"moov", "`mvhd`");
    let two_headers = bx(b"moov", &[&mvhd(), &mvhd(), &video().trak()]);
    invalid_box(&file_with(&two_headers, &media()), b"mvhd", "once");
    invalid_box(&file(&[]), b"moov", "no Motion JPEG 2000");
    invalid_box(&file(&[audio()]), b"moov", "no Motion JPEG 2000");
    invalid_box(&file(&[video(), video()]), b"trak", "same identifier");

    type Change = fn(&mut TrackBoxes);
    let cases: [(&[u8; 4], &str, Change); 24] = [
        (b"tkhd", "zero", |t| t.tkhd = tkhd(0)),
        (b"tkhd", "projective", |t| t.tkhd[8 + 40 + 11] = 1),
        (b"trak", "`tkhd`", |t| t.tkhd = Vec::new()),
        (b"tkhd", "once", |t| t.tkhd = t.tkhd.repeat(2)),
        (b"mdhd", "timescale", |t| t.mdhd = mdhd(0)),
        (b"mdia", "`mdhd`", |t| t.mdhd = Vec::new()),
        (b"mdia", "`hdlr`", |t| t.hdlr = Vec::new()),
        (b"minf", "`vmhd`", |t| t.header = Vec::new()),
        (b"minf", "`dinf`", |t| t.dinf = Vec::new()),
        (b"dinf", "`dref`", |t| t.dinf = bx(b"dinf", &[])),
        (b"mjp2", "data reference", |t| t.dinf = dinf(&[])),
        (b"mjp2", "data reference", |t| t.stsd[16 + 15] = 0),
        (b"mjp2", "data reference", |t| t.stsd[16 + 15] = 2),
        (b"stbl", "`stsd`", |t| t.stsd = Vec::new()),
        (b"stbl", "`stts`", |t| t.stts = Vec::new()),
        (b"stbl", "`stsc`", |t| t.stsc = Vec::new()),
        (b"mjp2", "`jp2h`", |t| t.stsd = stsd(&[mjp2(&[])])),
        (b"mjp2", "different sizes", |t| {
            t.stsd = stsd(&[mjp2(&[jp2h(41, 31)])]);
        }),
        (b"mjp2", "different sizes", |t| {
            t.stsd = stsd(&[mjp2(&[jp2h(40, 16)])]);
        }),
        (b"jp2p", "four bytes", |t| {
            t.stsd = stsd(&[mjp2(&[jp2h(40, 31), full(b"jp2p", 0, &[&[0; 5]])])]);
        }),
        (b"jsub", "zero", |t| {
            t.stsd = stsd(&[mjp2(&[jp2h(40, 31), bx(b"jsub", &[&[1, 0, 0, 0]])])]);
        }),
        (b"pasp", "zero", |t| {
            t.stsd = stsd(&[mjp2(&[jp2h(40, 31), bx(b"pasp", &[&words(&[1, 0])])])]);
        }),
        (b"elst", "last edit", |t| {
            t.edts = bx(b"edts", &[&table(b"elst", &[&[1, u32::MAX, ONE]])]);
        }),
        (b"elst", "below zero", |t| {
            t.edts = bx(b"edts", &[&table(b"elst", &[&[1, u32::MAX - 1, ONE]])]);
        }),
    ];
    for (kind, says, change) in cases {
        invalid_box(&video_with(change), kind, says);
    }
    // The size of an image that its 16-bit fields cannot hold.
    let input = video_with(|t| t.stsd = stsd(&[mjp2(&[jp2h(65_536, 31)])]));
    assert_eq!(
        description(&Movie::read(&input).unwrap())
            .image_header
            .width,
        65_536
    );
}

#[test]
fn a_clean_aperture_needs_positive_sizes_and_denominators() {
    let with = |fields: &[u32; 8]| {
        let clap = bx(b"clap", &[&words(fields)]);
        video_with(|t| t.stsd = stsd(&[mjp2(&[jp2h(40, 31), clap.clone()])]))
    };
    let most = i32::MAX as u32;
    let least = 1_u32 << 31;
    let input = with(&[most, 1, 1, most, least, 1, 0, most]);
    assert_eq!(
        description(&Movie::read(&input).unwrap()).clean_aperture,
        Some(CleanAperture {
            width: [most, 1],
            height: [1, most],
            horizontal_offset: (i32::MIN, 1),
            vertical_offset: (0, most),
        })
    );
    // All but the numerators of the two offsets.
    for field in [0, 1, 2, 3, 5, 7] {
        for value in [0, u32::MAX, least, least + 1] {
            let mut fields = [1; 8];
            fields[field] = value;
            invalid_box(&with(&fields), b"clap", "above zero");
        }
    }
}

#[test]
fn a_box_in_the_movie_cannot_be_open_ended() {
    // The JP2 Header box ends the input here, and so does its last child.
    let colour = bx(b"colr", &[&[1, 0, 0], &words(&[17])]);
    let mut input = [jp2h(1, 1), bx(b"jp2h", &[&jp2h(1, 1)[8..30], &colour])].concat();
    let end = input.len();
    input[end - 15..end - 11].copy_from_slice(&[0; 4]);
    let record = BoxRecord {
        box_type: boxes::JP2_HEADER,
        header_offset: 45,
        data_offset: 53,
        data_len: end - 53,
        total_len: end - 45,
    };
    let result = crate::parse_jp2_header(ContainerKind::Jp2, &input, &record);
    assert!(matches!(
        result.map(|_| ()),
        Err(ContainerError::InvalidBox {
            box_type: Some(boxes::COLOR_SPECIFICATION),
            ..
        })
    ));
}

#[test]
fn a_rate_above_what_the_entry_can_hold_is_in_its_own_box() {
    let entry = |boxes: &[Vec<u8>]| {
        let mut entry = pcm(b"raw ");
        entry.extend(boxes.concat());
        let len = entry.len() as u32;
        entry[..4].copy_from_slice(&len.to_be_bytes());
        entry
    };
    let input = audio_with(|t| {
        let rate = full(b"srat", 0, &[&words(&[192_000])]);
        t.stsd = stsd(&[entry(&[bx(b"free", &[&[1]]), rate])]);
    });
    let movie = Movie::read(&input).unwrap();
    let Media::Audio { descriptions, .. } = &movie.tracks[1].media else {
        panic!("not an audio track");
    };
    let [AudioDescription::OffsetBinary(description)] = descriptions[..] else {
        panic!("not offset binary");
    };
    assert_eq!(description.sample_rate, 8000 << 16);
    assert_eq!(description.sampling_rate, Some(192_000));

    let with = |boxes: &[Vec<u8>]| audio_with(|t| t.stsd = stsd(&[entry(boxes)]));
    invalid_box(&with(&[full(b"srat", 0, &[&words(&[0])])]), b"srat", "zero");
    let rate = full(b"srat", 0, &[&words(&[1])]);
    invalid_box(&with(&[rate.clone(), rate]), b"srat", "once");
    let later = with(&[full(b"srat", VERSION_1, &[&words(&[1])])]);
    unsupported(Movie::read(&later), b"srat");
    let short = with(&[full(b"srat", 0, &[&[0; 3]])]);
    assert!(Movie::read(&short).is_err());
}

/// What a track shows at a time: the edit, the media time and the sample.
type Shown = Option<(Option<usize>, u64, u32)>;

fn shown(input: &[u8], time: u64, timescale: u32) -> Result<Shown> {
    let movie = Movie::read(input)?;
    let shown = movie.tracks[0].sample_at(time, timescale.try_into().unwrap())?;
    Ok(shown.map(|shown| (shown.edit, shown.media_time, shown.sample.index)))
}

/// The movie counts 600 to the second and the media 30 000, so 50 of the media
/// to one of the movie.
#[test]
fn media_without_edits_starts_with_the_movie() {
    let input = video_with(|t| {
        t.edts = Vec::new();
        t.ctts = Vec::new();
    });
    // Samples start at 0, 1001 and 2002, and the last ends at 2502.
    let expected: [(u64, u32, Shown); 11] = [
        (0, 600, Some((None, 0, 0))),
        // 20 and 21 of the movie are 1000 and 1050 of the media.
        (20, 600, Some((None, 1000, 0))),
        (21, 600, Some((None, 1050, 1))),
        (40, 600, Some((None, 2000, 1))),
        (41, 600, Some((None, 2050, 2))),
        (50, 600, Some((None, 2500, 2))),
        (51, 600, None),
        // In units of the media, the first and last of a sample are exact.
        (1000, 30_000, Some((None, 1000, 0))),
        (1001, 30_000, Some((None, 1001, 1))),
        (2502, 30_000, None),
        (u64::MAX, u32::MAX, None),
    ];
    for (time, timescale, expected) in expected {
        assert_eq!(
            shown(&input, time, timescale).unwrap(),
            expected,
            "{time}/{timescale}"
        );
    }
    // Rounded down: 1/29 of a second is 1034 and 14/29.
    assert_eq!(shown(&input, 1, 29).unwrap(), Some((None, 1034, 1)));
}

/// An edit list that starts late, plays a part twice as long as a sample from
/// its middle, holds one, and then plays another part.
#[test]
fn edits_move_repeat_and_hold_the_media() {
    let edits: [&[u32]; 5] = [
        &[12, u32::MAX, ONE],
        &[30, 500, ONE],
        &[0, 77, ONE],
        &[6, 2100, 0],
        &[10, 1, ONE],
    ];
    let input = video_with(|t| {
        t.edts = bx(b"edts", &[&table(b"elst", &edits)]);
        t.ctts = Vec::new();
    });
    // The edits start at 0, 12, 42, 42 and 48 of the movie, and end at 58. The
    // third has no duration, so nothing is in it.
    let expected: [(u64, u32, Shown); 13] = [
        (0, 600, None),
        (11, 600, None),
        (12, 600, Some((Some(1), 500, 0))),
        // 500 and 50 for each of ten.
        (22, 600, Some((Some(1), 1000, 0))),
        (23, 600, Some((Some(1), 1050, 1))),
        (41, 600, Some((Some(1), 1950, 1))),
        (42, 600, Some((Some(3), 2100, 2))),
        (47, 600, Some((Some(3), 2100, 2))),
        (48, 600, Some((Some(4), 1, 0))),
        (57, 600, Some((Some(4), 451, 0))),
        (58, 600, None),
        // 11.98 of the movie is before the media starts, and 12.04 is 2 of the
        // media after.
        (599, 30_000, None),
        (602, 30_000, Some((Some(1), 502, 0))),
    ];
    for (time, timescale, expected) in expected {
        assert_eq!(
            shown(&input, time, timescale).unwrap(),
            expected,
            "{time}/{timescale}"
        );
    }
}

/// Four samples of 7 that are decoded in one order and shown in another. Their
/// decoding times are 0, 7, 14 and 21.
fn reordered(offsets: &[&[u32]]) -> Vec<u8> {
    video_with(|t| {
        t.edts = Vec::new();
        t.stts = table(b"stts", &[&[4, 7]]);
        t.ctts = table(b"ctts", offsets);
        t.sizes = stsz(&[1, 1, 1, 1]);
        t.stsc = table(b"stsc", &[&[1, 4, 1]]);
        t.chunks = table(b"stco", &[&[40]]);
    })
}

#[test]
fn samples_are_found_by_when_they_are_shown() {
    // Shown at 21, 7, 14 and 28.
    let input = reordered(&[&[1, 21], &[2, 0], &[1, 7]]);
    let expected = [
        (6, None),
        (7, Some(1)),
        (13, Some(1)),
        (14, Some(2)),
        (20, Some(2)),
        (21, Some(0)),
        (27, Some(0)),
        (28, Some(3)),
        (34, Some(3)),
        (35, None),
    ];
    for (time, index) in expected {
        let shown = shown(&input, time, 30_000).unwrap();
        assert_eq!(shown, index.map(|index| (None, time, index)), "{time}");
    }
}

#[test]
fn a_time_that_can_be_read_in_two_ways_is_refused_by_name() {
    // Shown at 0, 7, 19 and 26: nothing is shown from 14 to 18.
    let gap = reordered(&[&[2, 0], &[2, 5]]);
    assert_eq!(shown(&gap, 13, 30_000).unwrap(), Some((None, 13, 1)));
    unsupported(shown(&gap, 14, 30_000), b"ctts");
    unsupported(shown(&gap, 18, 30_000), b"ctts");
    unsupported(shown(&gap, 37, 60_000), b"ctts");
    assert_eq!(shown(&gap, 19, 30_000).unwrap(), Some((None, 19, 2)));
    assert_eq!(shown(&gap, 33, 30_000).unwrap(), None);

    // Shown at 0, 12, 14 and 21: two are shown from 14 to 18.
    let overlap = reordered(&[&[1, 0], &[1, 5], &[2, 0]]);
    assert_eq!(shown(&overlap, 13, 30_000).unwrap(), Some((None, 13, 1)));
    unsupported(shown(&overlap, 14, 30_000), b"ctts");
    unsupported(shown(&overlap, 18, 30_000), b"ctts");
    unsupported(shown(&overlap, 37, 60_000), b"ctts");
    assert_eq!(shown(&overlap, 19, 30_000).unwrap(), Some((None, 19, 2)));

    // The last sample starts at 2002, and lasts for a time that is not stated.
    let no_end = video_with(|t| {
        t.edts = Vec::new();
        t.ctts = Vec::new();
        t.stts = table(b"stts", &[&[2, 1001], &[1, 0]]);
    });
    assert_eq!(shown(&no_end, 2001, 30_000).unwrap(), Some((None, 2001, 1)));
    assert_eq!(shown(&no_end, 2002, 30_000).unwrap(), Some((None, 2002, 2)));
    unsupported(shown(&no_end, 2003, 30_000), b"stts");
    assert_eq!(shown(&no_end, 4003, 60_000).unwrap(), Some((None, 2001, 1)));
    assert_eq!(shown(&no_end, 4004, 60_000).unwrap(), Some((None, 2002, 2)));
    unsupported(shown(&no_end, 4005, 60_000), b"stts");
    unsupported(shown(&no_end, 4006, 60_000), b"stts");
    unsupported(shown(&no_end, u64::MAX, 1), b"stts");

    // A composition offset puts the first sample at the start of the last.
    // At that instant both cover it. Afterwards the last has no known end.
    let overlap = video_with(|t| {
        t.edts = Vec::new();
        t.stts = table(b"stts", &[&[2, 1001], &[1, 0]]);
    });
    unsupported(shown(&overlap, 4004, 60_000), b"ctts");
    unsupported(shown(&overlap, 4005, 60_000), b"stts");

    // The last edit starts at 10 of the movie, and likewise.
    let no_end = video_with(|t| {
        t.edts = bx(
            b"edts",
            &[&table(b"elst", &[&[10, u32::MAX, ONE], &[0, 0, ONE]])],
        );
    });
    assert_eq!(shown(&no_end, 9, 600).unwrap(), None);
    unsupported(shown(&no_end, 10, 600), b"elst");
}

#[test]
fn a_dwell_holds_the_exact_start_that_normal_play_passes() {
    let input = video_with(|t| {
        let edits: [&[u32]; 3] = [&[10, u32::MAX, ONE], &[30, 1008, ONE], &[10, 2009, 0]];
        t.edts = bx(b"edts", &[&table(b"elst", &edits)]);
        t.stts = table(b"stts", &[&[2, 1001], &[1, 0]]);
        t.ctts = table(b"ctts", &[&[3, 7]]);
    });
    // After 10 movie units, play from 1008. The last sample starts at
    // 2002 + 7, exactly 1001 media units later. The dwell begins at 40.
    let at = |time| shown(&input, time, 60_000);
    assert_eq!(at(999).unwrap(), None);
    assert_eq!(at(1001).unwrap(), Some((Some(1), 1008, 1)));
    assert_eq!(at(3001).unwrap(), Some((Some(1), 2008, 1)));
    assert_eq!(at(3002).unwrap(), Some((Some(1), 2009, 2)));
    unsupported(at(3003), b"stts");
    unsupported(at(3999), b"stts");
    for time in [4000, 4001, 4999] {
        assert_eq!(at(time).unwrap(), Some((Some(2), 2009, 2)));
    }
    assert_eq!(at(5000).unwrap(), None);
}

#[test]
fn even_the_smallest_fraction_after_a_large_offset_is_ambiguous() {
    let input = video_with(|t| {
        t.edts = Vec::new();
        t.mdhd = mdhd(1);
        t.stts = table(b"stts", &[&[2, 1], &[1, 0]]);
        t.ctts = table(b"ctts", &[&[3, u32::MAX - 2]]);
    });
    let last = u64::from(u32::MAX);
    let start = last * last;
    let at = |time| shown(&input, time, u32::MAX);
    assert_eq!(at(start - 1).unwrap(), Some((None, last - 1, 1)));
    assert_eq!(at(start).unwrap(), Some((None, last, 2)));
    unsupported(at(start + 1), b"stts");
}

/// Times and durations of all 64 bits, for which no sum is too large.
#[test]
fn the_latest_times_are_mapped_without_a_wrap() {
    let longest = |media_time: u64| {
        video_with(|t| {
            let [first, second] = [(u64::MAX - 1).to_be_bytes(), media_time.to_be_bytes()];
            let edits = [&words(&[1])[..], &first, &second, &words(&[ONE])].concat();
            t.edts = bx(b"edts", &[&full(b"elst", VERSION_1, &[&edits])]);
        })
    };
    let last = i64::MAX as u64;
    let mut maximum = video();
    maximum.edts = Vec::new();
    maximum.mdhd = mdhd(u32::MAX);
    let mut header = mvhd();
    header[20..24].copy_from_slice(&u32::MAX.to_be_bytes());
    let input = file_with(&bx(b"moov", &[&header, &maximum.trak()]), &media());
    assert_eq!(shown(&input, u64::MAX, u32::MAX).unwrap(), None);
    assert_eq!(shown(&input, u64::MAX, 1).unwrap(), None);
    assert_eq!(shown(&longest(last), u64::MAX, 600).unwrap(), None);
    assert_eq!(shown(&longest(last), u64::MAX, u32::MAX).unwrap(), None);
    assert_eq!(
        shown(&longest(1001), 0, 600).unwrap(),
        Some((Some(0), 1001, 1))
    );
}

#[test]
fn a_track_that_is_not_read_has_no_sample_at_a_time() {
    let mut other = video();
    other.tkhd = tkhd(9);
    other.stsd = stsd(&[bx(b"avc1", &[&video_fields()])]);
    let input = file(&[video(), other]);
    let movie = Movie::read(&input).unwrap();
    let second = 600.try_into().unwrap();
    unsupported(movie.tracks[1].sample_at(0, second), b"avc1");
}
