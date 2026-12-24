//! Presentation threads, and the layers of Compositing Layer Extensions boxes.

use super::super::super::layer::tests::registration;
use super::*;

pub(super) const SEEN: u8 = OFFSET | TIMING;
pub(super) const O: i64 = -1;

/// The LIFE of a layer that stays.
pub(super) const fn stay(ticks: u32) -> u32 {
    PERSIST | ticks
}

/// A Compositing Layer Extensions box with a codestream header for each layer.
/// Each group has a number of layers, and its instructions.
pub(super) fn extension(
    repetitions: u32,
    frames: u32,
    start: u32,
    groups: &[(u32, Vec<u8>)],
) -> Vec<u8> {
    let count = groups.iter().map(|(layers, _)| layers).sum::<u32>();
    let threads = groups.iter().filter(|(_, sets)| !sets.is_empty()).count() as u32;
    let mut fields = vec![repetitions, count, count, threads, frames];
    if threads != 0 {
        fields.push(start);
    }
    let mut contents = boxed(
        b"jlxi",
        &fields
            .iter()
            .flat_map(|one| one.to_be_bytes())
            .collect::<Vec<_>>(),
    );
    contents.extend(boxed(b"jpch", &[]).repeat(count as usize));
    for (layers, sets) in groups {
        contents.extend(boxed(b"jplh", &[]).repeat(*layers as usize));
        contents.extend(sets);
    }
    boxed(b"jclx", &contents)
}

/// A file whose codestreams have one grey sample each. The first `top` have
/// headers at the top level.
fn extended(composition: &[Vec<u8>], top: usize, extensions: &[Vec<u8>], greys: &[i64]) -> Vec<u8> {
    let streams = greys
        .iter()
        .map(|&one| Stream::new((1, 1), &[plane(8, &[one])]));
    let streams = streams.collect::<Vec<_>>();
    let header = [&streams[0].image[..], &space(17)].concat();
    let mut file = [start(1, &[1, 2, 9]), boxed(b"jp2h", &header)].concat();
    file.extend(boxed(b"jpch", &[]).repeat(top));
    file.extend(boxed(b"jplh", &[]).repeat(top));
    file.extend(boxed(b"comp", &composition.concat()));
    file.extend(extensions.concat());
    for stream in streams {
        file.extend(boxed(b"jp2c", &stream.bytes));
    }
    file
}

pub(super) fn thread(file: &[u8], thread: usize) -> Result<Vec<JpxFrame>> {
    let jpx = read_jpx(file, &JpxLimits::default())?;
    let (options, limits) = (DecodeOptions::default(), JpxFrameLimits::default());
    compose_jpx_thread(&jpx, thread, &options, &limits)?
        .take(64)
        .collect()
}

/// The start of each picture, its time and its grey samples.
#[track_caller]
pub(super) fn runs(frames: &[JpxFrame], expected: &[(u64, u64, &[i64])]) {
    let starts = frames.iter().map(|frame| frame.start).collect::<Vec<_>>();
    let times = expected.iter().map(|&(start, ..)| Some(start));
    assert_eq!(starts, times.collect::<Vec<_>>());
    let expected = expected.iter();
    let expected = expected.map(|&(_, duration, samples)| (Some(duration), samples));
    plays(frames, &expected.collect::<Vec<_>>());
}

/// Page 224: a thread has the group of its number, with that group's layers of
/// each repetition, over what the Composition box leaves.
#[test]
fn a_thread_has_its_group_of_every_repetition() {
    let composition = [copt((4, 1), 0), inst(SEEN, &[&[0, 0, stay(10), 0]])];
    let first = inst(SEEN, &[&[1, 0, stay(5), 0], &[2, 0, stay(6), 0]]);
    let second = inst(SEEN, &[&[3, 0, 7, 0], &[1, 0, stay(8), 0]]);
    let one = extension(2, 2, 30, &[(1, first), (1, second)]);
    let file = extended(&composition, 1, &[one], &[1, 11, 12, 21, 22]);
    let primary = (0, 10, &[1, O, O, O][..]);
    runs(&play(&file).unwrap(), &[primary]);
    runs(&thread(&file, 0).unwrap(), &[primary]);
    runs(
        &thread(&file, 1).unwrap(),
        &[primary, (30, 5, &[1, 11, O, O]), (35, 6, &[1, 11, 21, O])],
    );
    runs(
        &thread(&file, 2).unwrap(),
        &[primary, (30, 7, &[1, O, O, 12]), (37, 8, &[1, 22, O, O])],
    );
    let jpx = read_jpx(&file, &JpxLimits::default()).unwrap();
    assert_eq!(jpx.presentation_threads(), 2);
    for beyond in [3, usize::MAX] {
        let refused = thread(&file, beyond).unwrap_err();
        let expected = "no presentation thread";
        assert!(
            matches!(refused, J2kError::InvalidParameter { parameter: "thread", message } if message.contains(expected))
        );
    }
    // The layers are there without any composition.
    for (layer, sample) in [1, 11, 12, 21, 22].into_iter().enumerate() {
        let image = decode_jpx_layer(&jpx, layer, &DecodeOptions::default()).unwrap();
        assert_eq!(samples(&image), [[sample]]);
    }
    let beyond = decode_jpx_layer(&jpx, 5, &DecodeOptions::default());
    assert!(matches!(beyond, Err(J2kError::InvalidParameter { .. })));
}

/// Page 224: a thread beyond those of a box has its last one, a box without
/// instructions has none, and nothing of a thread is in the next box.
#[test]
fn each_box_starts_from_the_composition() {
    let composition = [copt((3, 1), 0), inst(SEEN, &[&[0, 0, stay(10), 0]])];
    let at = |x| inst(SEEN, &[&[x, 0, stay(5), 0]]);
    let extensions = [
        extension(1, 1, 10, &[(1, at(1)), (1, at(2))]),
        extension(1, 0, 0, &[(1, vec![])]),
        extension(1, 1, 20, &[(1, at(2))]),
        extension(1, 1, 40, &[(1, at(1)), (1, at(0)), (2, at(2))]),
    ];
    let file = extended(&composition, 1, &extensions, &[1, 2, 3, 4, 5, 6, 7, 8, 9]);
    let primary = (0, 10, &[1, O, O][..]);
    let third = (20, 5, &[1, O, 5][..]);
    for (number, expected) in [
        (1, [(10, 5, &[1, 2, O][..]), third, (40, 5, &[1, 6, O])]),
        (2, [(10, 5, &[1, O, 3]), third, (40, 5, &[7, O, O])]),
        (3, [(10, 5, &[1, O, 3]), third, (40, 5, &[1, O, 8])]),
    ] {
        let expected = [&[primary][..], &expected].concat();
        runs(&thread(&file, number).unwrap(), &expected);
    }
}

/// Page 225: no picture is there once a later box starts, and what is left out
/// of the Composition box is still under those of the box.
#[test]
fn pictures_end_when_a_later_box_starts() {
    let life = |fields: &[[u32; 2]]| {
        let set = fields.iter().map(|&[x, life]| [x, 0, life, 0]);
        let set = set.collect::<Vec<_>>();
        inst(SEEN, &set.iter().map(|one| &one[..]).collect::<Vec<_>>())
    };
    let played = |composition: &[[u32; 2]], extensions: &[Vec<u8>]| {
        let greys = [1, 2, 3, 4, 5, 6, 7, 8];
        let used = composition.len();
        let layers = |one: &Vec<u8>| one.windows(4).filter(|one| one == b"jpch").count();
        let count = used + extensions.iter().map(layers).sum::<usize>();
        let composition = [copt((4, 1), 0), life(composition)];
        let file = extended(&composition, used, extensions, &greys[..count]);
        thread(&file, 1).unwrap()
    };
    let one = |start| extension(1, 1, start, &[(1, life(&[[3, stay(9)]]))]);
    // Shorter, and left out; the box starts during the second or the first.
    let three = [[0, stay(10)], [1, stay(10)], [2, stay(10)]];
    runs(
        &played(&three, &[one(15)]),
        &[
            (0, 10, &[1, O, O, O]),
            (10, 5, &[1, 2, O, O]),
            (15, 9, &[1, 2, 3, 4]),
        ],
    );
    runs(
        &played(&three, &[one(10)]),
        &[(0, 10, &[1, O, O, O]), (10, 9, &[1, 2, 3, 4])],
    );
    runs(&played(&three, &[one(0)]), &[(0, 9, &[1, 2, 3, 4])]);
    // The last picture is not part of what is under the box, unless it stays.
    runs(
        &played(&[[0, stay(10)], [1, 10]], &[one(5)]),
        &[(0, 5, &[1, O, O, O]), (5, 9, &[1, O, O, 3])],
    );
    // One that waits for the user does so until then.
    runs(
        &played(&[[0, stay(PAUSE)], [1, stay(3)]], &[one(50)]),
        &[(0, 50, &[1, O, O, O]), (50, 9, &[1, 2, O, 3])],
    );
    // A sequence that nothing closes is a picture, and ends with its box.
    runs(
        &played(&[[0, stay(4)], [1, stay(0)]], &[one(50)]),
        &[
            (0, 4, &[1, O, O, O]),
            (4, 0, &[1, 2, O, O]),
            (50, 9, &[1, 2, O, 3]),
        ],
    );
    // A box ends for the first of those after it, whichever that is.
    let late = extension(
        1,
        3,
        10,
        &[(3, life(&[[1, stay(6)], [2, stay(PAUSE)], [0, stay(1)]]))],
    );
    runs(
        &played(&[[0, stay(1)]], &[late.clone(), one(40), one(20)]),
        &[
            (0, 1, &[1, O, O, O]),
            (10, 6, &[1, 2, O, O]),
            (16, 4, &[1, 2, 3, O]),
            (20, 9, &[1, O, O, 6]),
        ],
    );
    // After the wait for the user in the last box, no time is known.
    let frames = played(&[[0, stay(1)]], &[late]);
    let times = frames.iter().map(|one| (one.start, one.duration));
    assert_eq!(
        times.collect::<Vec<_>>(),
        [
            (Some(0), Some(1)),
            (Some(10), Some(6)),
            (Some(16), None),
            (None, Some(1))
        ]
    );
}

/// A repeated set goes on through the layers of every repetition, and a layer
/// is kept for an instruction of the same group.
#[test]
fn instructions_run_through_the_repetitions() {
    let composition = [copt((2, 1), 0), inst(SEEN, &[&[0, 0, 1, 0]])];
    // Each pair has two new layers, the second of which is there once more.
    let sets = repeated(
        SEEN,
        0xffff,
        1,
        &[&[0, 0, stay(0), 0], &[1, 0, 1, 1], &[0, 0, 1, 0]],
    );
    let one = extension(3, 0, 5, &[(2, sets)]);
    let file = extended(&composition, 1, &[one], &[1, 2, 3, 4, 5, 6, 7]);
    runs(
        &thread(&file, 1).unwrap(),
        &[
            (0, 1, &[1, O]),
            (5, 1, &[2, 3]),
            (6, 1, &[3, O]),
            (7, 1, &[4, 5]),
            (8, 1, &[5, O]),
            (9, 1, &[6, 7]),
            (10, 1, &[7, O]),
        ],
    );
    // Its instructions end when its layers do, or earlier, and the next group
    // has none of the layers that were kept.
    let keeps = inst(SEEN, &[&[0, 0, stay(1), 2]]);
    let next = inst(
        SEEN,
        &[
            &[1, 0, stay(1), 0],
            &[0, 0, stay(1), 0],
            &[1, 0, stay(1), 0],
        ],
    );
    let extensions = [
        extension(1, 1, 5, &[(2, keeps)]),
        extension(1, 2, 8, &[(2, next)]),
    ];
    let file = extended(&composition, 1, &extensions, &[1, 2, 3, 4, 5]);
    runs(
        &thread(&file, 1).unwrap(),
        &[
            (0, 1, &[1, O]),
            (5, 1, &[2, O]),
            (8, 1, &[O, 4]),
            (9, 1, &[5, 4]),
        ],
    );
}

#[test]
fn a_group_has_the_pictures_that_its_box_states() {
    let composition = [copt((1, 1), 0), inst(SEEN, &[&[0, 0, 1, 0]])];
    let two = || inst(SEEN, &[&[0, 0, 1, 0], &[0, 0, 0, 0], &[0, 0, 1, 0]]);
    let play = |frames, count| {
        let one = extension(1, frames, 5, &[(count, two())]);
        let greys = &[1, 2, 3, 4][..count as usize + 1];
        let file = extended(&composition, 1, &[one], greys);
        // The primary presentation does not depend on it.
        assert_eq!(play(&file).unwrap().len(), 1);
        thread(&file, 1)
    };
    let number = |result: Result<Vec<JpxFrame>>| result.unwrap().len();
    assert_eq!((number(play(2, 3)), number(play(0, 3))), (3, 3));
    assert_eq!((number(play(1, 2)), number(play(0, 1))), (2, 2));
    for (frames, count) in [(1, 3), (3, 3), (2, 2), (u32::MAX, 3)] {
        invalid_by(play(frames, count), "as many pictures as");
    }
}

/// What the instructions reserve is refused where they are played, and nowhere
/// else.
#[test]
fn reserved_instructions_are_refused_where_they_are_played() {
    let good = || inst(SEEN, &[&[0, 0, 1, 0]]);
    let rotation = || inst(ROTATION, &[&[5]]);
    let unknown = || inst(4, &[&[1]]);
    let file = |primary: Vec<u8>, group: Vec<u8>| {
        let one = extension(1, 0, 5, &[(1, group), (1, good())]);
        extended(&[copt((1, 1), 0), primary], 1, &[one], &[1, 2, 3])
    };
    let layer = |file: &[u8], layer| {
        let jpx = read_jpx(file, &JpxLimits::default()).unwrap();
        samples(&decode_jpx_layer(&jpx, layer, &DecodeOptions::default()).unwrap())
    };
    for (reserved, expected) in [
        (rotation(), "a reserved rotation"),
        (unknown(), "parameters that are reserved"),
        (
            repeated(4, 0xffff, 0, &[&[1]]),
            "parameters that are reserved",
        ),
    ] {
        let primary = file(reserved.clone(), good());
        for number in 0..3 {
            unsupported_by(thread(&primary, number), expected);
        }
        unsupported_by(play(&primary), expected);
        assert_eq!(
            (layer(&primary, 0), layer(&primary, 2)),
            (vec![vec![1]], vec![vec![3]])
        );
        let extended = file(good(), reserved);
        assert_eq!(play(&extended).unwrap().len(), 1);
        unsupported_by(thread(&extended, 1), expected);
        assert_eq!(thread(&extended, 2).unwrap().len(), 2);
    }
}

/// A box can have codestreams of more precision than the primary presentation.
#[test]
fn a_thread_has_the_precision_of_its_codestreams() {
    let coarse = Stream::new((1, 1), &[plane(8, &[1])]);
    let fine = Stream::new((1, 1), &[plane(12, &[4095])]);
    let set = inst(SEEN, &[&[0, 0, stay(1), 0]]);
    let header = [&coarse.image[..], &space(17)].concat();
    // With `top` layers at the top level, of which one has a header there for its
    // codestream.
    let file = |top: usize| {
        let info = [1, top as u32, 1, 1, 1, 5].map(u32::to_be_bytes).concat();
        let extension = [
            boxed(b"jlxi", &info),
            boxed(b"jpch", &fine.image).repeat(top),
            boxed(b"jplh", &[]),
            set.clone(),
        ];
        let file = [
            start(1, &[1, 2, 9]),
            boxed(b"jp2h", &header),
            boxed(b"jpch", &[]),
            boxed(b"jplh", &[]).repeat(top),
            boxed(b"comp", &[copt((1, 1), 0), set.clone()].concat()),
            boxed(b"jclx", &extension.concat()),
            boxed(b"jp2c", &coarse.bytes),
            boxed(b"jp2c", &fine.bytes).repeat(top),
        ];
        file.concat()
    };
    let pictures = |top, number| {
        let frames = thread(&file(top), number).unwrap();
        let pictures = frames.iter().map(|frame| samples(&frame.image)[0][0]);
        (
            frames[0].image.info.sample_format,
            pictures.collect::<Vec<_>>(),
        )
    };
    assert_eq!(pictures(1, 0), (SampleFormat::U8, vec![1]));
    assert_eq!(pictures(1, 1), (SampleFormat::U16_LE, vec![257, 65535]));
    // The second layer of the primary presentation has a header of the box.
    assert_eq!(pictures(2, 0), (SampleFormat::U16_LE, vec![257]));
}

/// A registration in a box is of that repetition's codestreams (page 224).
#[test]
fn a_repeated_layer_is_of_its_own_codestreams() {
    let streams = [10, 20, 30, 40, 50, 60].map(|one| Stream::new((1, 1), &[plane(8, &[one])]));
    let image = &streams[0].image;
    let whole = |number| (number, [1, 1, 0, 0]);
    let colour = |numbers: [u16; 3]| {
        let registration = registration((1, 1), &numbers.map(whole));
        boxed(b"jplh", &[colours(&[space(16)]), registration].concat())
    };
    let info = |fields: [u32; 5]| boxed(b"jlxi", &fields.map(u32::to_be_bytes).concat());
    let header = || boxed(b"jpch", image);
    let first = [info([2, 2, 1, 0, 0]), header(), header(), colour([2, 0, 1])];
    let file = |last: [u16; 3]| {
        let last = [info([1, 1, 1, 0, 0]), header(), colour(last)];
        let mut file = [
            start(1, &[1, 2, 9]),
            boxed(b"jp2h", &[&image[..], &space(17)].concat()),
            header(),
            boxed(b"jplh", &registration((1, 1), &[whole(0)])),
            boxed(b"comp", &[copt((1, 1), 0), inst(0, &[])].concat()),
            boxed(b"jclx", &first.concat()),
            boxed(b"jclx", &last.concat()),
        ]
        .concat();
        for stream in &streams {
            file.extend(boxed(b"jp2c", &stream.bytes));
        }
        file
    };
    let layer = |file: &[u8], layer| {
        let jpx = read_jpx(file, &JpxLimits::default()).unwrap();
        decode_jpx_layer(&jpx, layer, &DecodeOptions::default()).map(|one| samples(&one))
    };
    let certain = file([0, 0, 0]);
    assert_eq!(layer(&certain, 0).unwrap(), [[10]]);
    assert_eq!(layer(&certain, 1).unwrap(), [[30], [10], [20]]);
    assert_eq!(layer(&certain, 2).unwrap(), [[50], [10], [40]]);
    assert_eq!(layer(&certain, 3).unwrap(), [[10], [10], [10]]);
    for number in [1, 5] {
        let unclear = file([0, number, 0]);
        assert_eq!(layer(&unclear, 2).unwrap(), [[50], [10], [40]]);
        unsupported_by(layer(&unclear, 3), "gives two meanings");
    }
}

/// Billions of repetitions, and instructions without end, are played one
/// picture at a time.
#[test]
fn a_thread_without_end_is_bounded() {
    let grey = Stream::new((1, 1), &[plane(8, &[7])]);
    let header = [&grey.image[..], &space(17)].concat();
    let layer = boxed(b"jplh", &registration((1, 1), &[(0, [1, 1, 0, 0])]));
    let file = |primary: &[Vec<u8>], set: Vec<u8>| {
        let info = [u32::MAX, 0, 1, 1, 0, 9].map(u32::to_be_bytes).concat();
        let extension = [boxed(b"jlxi", &info), layer.clone(), set];
        [
            start(1, &[1, 2, 9]),
            boxed(b"jp2h", &header),
            boxed(b"jpch", &[]),
            layer.clone(),
            boxed(b"comp", &[&[copt((1, 1), 0)], primary].concat().concat()),
            boxed(b"jclx", &extension.concat()),
            boxed(b"jp2c", &grey.bytes),
        ]
        .concat()
    };
    let once = [inst(SEEN, &[&[0, 0, stay(1), 0]])];
    let endless = |instruction: [u32; 4]| repeated(SEEN, 0xffff, 1, &[&instruction]);
    let shown = file(&once, endless([0, 0, 2, 0]));
    let frames = thread(&shown, 1).unwrap();
    assert_eq!((frames.len(), frames[63].start), (64, Some(9 + 62 * 2)));
    let jpx = read_jpx(&shown, &JpxLimits::default()).unwrap();
    let last = jpx.layer_count() - 1;
    assert_eq!(last, u32::MAX as usize);
    let last = decode_jpx_layer(&jpx, last, &DecodeOptions::default()).unwrap();
    assert_eq!(samples(&last), [[7]]);

    let hidden = file(&once, endless([0, 0, 0, 0]));
    limited(thread(&hidden, 1), "max_frame_instructions", 65537);
    // The Composition box never leaves anything for the thread.
    let primary = [endless([0, 0, 5, 1])];
    let file = file(&primary, endless([0, 0, 2, 0]));
    assert_eq!(play(&file).unwrap().len(), 64);
    let jpx = read_jpx(&file, &JpxLimits::default()).unwrap();
    let limits = JpxFrameLimits::default();
    let play = |limits: &JpxFrameLimits| {
        let mut frames = compose_jpx_thread(&jpx, 1, &DecodeOptions::default(), limits).unwrap();
        let first = [frames.next(), frames.next()].map(|frame| frame.unwrap().unwrap());
        assert_eq!(
            first.map(|one| (one.start, one.duration)),
            [(Some(0), Some(5)), (Some(5), Some(4))]
        );
        let last = frames.next().unwrap();
        assert!(frames.next().is_none());
        last.map(|one| vec![one])
    };
    limited(play(&limits), "max_frame_instructions", 65537);
    // Four samples are drawn for each picture, and four are counted when it is
    // left out. The first alone would be 240 at the most.
    let limits = limits
        .with_max_frame_samples(400)
        .with_max_frame_instructions(60);
    let few = play(&limits);
    assert!(matches!(
        few,
        Err(J2kError::LimitExceeded {
            limit: "max_frame_samples",
            ..
        })
    ));
}

#[test]
fn every_truncation_and_changed_byte_is_an_answer() {
    let composition = [
        copt((2, 1), 0),
        inst(SEEN, &[&[0, 0, stay(4), 0], &[1, 0, 4, 0]]),
    ];
    let first = inst(
        SEEN | CROP | ROTATION,
        &[&[1, 0, stay(1), 1, 0, 0, 1, 1, 0x12]],
    );
    let second = repeated(SEEN, 0xffff, 1, &[&[0, 0, 3, 0]]);
    let extensions = [
        extension(2, 1, 6, &[(1, first), (1, second.clone())]),
        extension(1, 0, 20, &[(1, second)]),
    ];
    let file = extended(&composition, 2, &extensions, &[1, 2, 3, 4, 5, 6, 7]);
    let limits = JpxFrameLimits::default()
        .with_max_frame_instructions(64)
        .with_max_frame_samples(1 << 16);
    let options = DecodeOptions {
        limits: DecodeLimits::default().with_max_output_samples(1 << 12),
        ..DecodeOptions::default()
    };
    let exercise = |file: &[u8]| {
        let jpx = read_jpx(file, &JpxLimits::default())?;
        for layer in 0..jpx.layer_count().min(8) {
            let _ = decode_jpx_layer(&jpx, layer, &options);
        }
        let threads = jpx.presentation_threads();
        for number in 0..=threads.min(3) {
            let frames = compose_jpx_thread(&jpx, number, &options, &limits)?;
            frames.take(8).collect::<Result<Vec<_>>>()?;
        }
        Ok::<_, J2kError>(threads)
    };
    // The second group makes two pictures and not one.
    invalid_by(exercise(&file), "as many pictures as");
    for length in 0..file.len() {
        assert!(exercise(&file[..length]).is_err(), "{length} bytes");
    }
    let end = file.windows(4).position(|one| one == b"jp2c").unwrap();
    let mut changed = file.clone();
    for at in 0..end {
        for value in [0, 1, 0x7f, 0x80, 0xff, file[at] ^ 1] {
            changed[at] = value;
            let _ = exercise(&changed);
        }
        changed[at] = file[at];
    }
}
