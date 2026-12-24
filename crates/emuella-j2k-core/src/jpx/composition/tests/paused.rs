//! Pictures of a file that is let go of and read again between them.

use super::*;

/// At most `count` pictures of `thread`, which are the same, up to the error
/// that ends them, when the file is read again before each.
#[track_caller]
pub(super) fn played(
    file: &[u8],
    thread: usize,
    count: usize,
    options: &DecodeOptions,
    limits: &JpxFrameLimits,
) -> Result<Vec<JpxFrame>> {
    let jpx = read_jpx(file, &JpxLimits::default())?;
    let whole = compose_jpx_thread(&jpx, thread, options, limits)?;
    let mut paused = compose_jpx_thread(&jpx, thread, options, limits)?.pause();
    let mut frames = vec![];
    for frame in whole.take(count) {
        let jpx = read_jpx(file, &JpxLimits::default()).unwrap();
        let mut resumed = paused.resume(&jpx).unwrap();
        assert_eq!(resumed.next().as_ref(), Some(&frame));
        paused = resumed.pause();
        frames.push(frame?);
    }
    if frames.len() < count {
        let mut resumed = paused.resume(&jpx).unwrap();
        assert!(resumed.next().is_none());
        // What has ended does not start again.
        assert!(resumed.pause().resume(&jpx).unwrap().next().is_none());
    }
    Ok(frames)
}

fn first_of(file: &[u8]) -> JpxPausedFrames {
    let jpx = read_jpx(file, &JpxLimits::default()).unwrap();
    let mut frames =
        compose_jpx(&jpx, &DecodeOptions::default(), &JpxFrameLimits::default()).unwrap();
    frames.next().unwrap().unwrap();
    frames.pause()
}

#[test]
fn another_file_is_refused() {
    let layers = || [grey((1, 1), &[1]), grey((1, 1), &[2])];
    let set = |persist| inst(TIMING, &[&[persist | 5, 0], &[persist | 5, 0]]);
    let file = |size, persist, layers: &[Layer]| composed(&[copt(size, 0), set(persist)], layers);
    let own = file((2, 1), PERSIST, &layers());
    let resumed = |other: &[u8]| {
        let jpx = read_jpx(other, &JpxLimits::default()).unwrap();
        first_of(&own).resume(&jpx).map(|mut frames| frames.next())
    };
    let next = resumed(&own).unwrap().unwrap().unwrap();
    shows(&samples(&next.image), &[2, -1]);

    let fine = (Stream::new((1, 1), &[plane(9, &[1])]), vec![]);
    let [first, second] = layers();
    for other in [
        file((1, 2), PERSIST, &layers()),
        file((2, 2), PERSIST, &layers()),
        // One of whose pictures does not stay.
        file((2, 1), 0, &layers()),
        file((2, 1), PERSIST, &[fine, second]),
        file((2, 1), PERSIST, &[first]),
    ] {
        assert!(matches!(
            resumed(&other),
            Err(J2kError::InvalidParameter {
                parameter: "file",
                ..
            })
        ));
    }
}

/// Whatever a file has become, going on with it is an answer.
#[test]
fn every_changed_byte_is_an_answer() {
    let file = everything();
    let options = DecodeOptions {
        limits: DecodeLimits::default().with_max_output_samples(4096),
        ..DecodeOptions::default()
    };
    let limits = JpxFrameLimits::default()
        .with_max_frame_instructions(64)
        .with_max_frame_samples(1 << 16)
        .with_max_held_samples(1 << 12);
    let own = read_jpx(&file, &JpxLimits::default()).unwrap();
    let mut others = 0;
    for at in 0..file.len() {
        for value in [0, 1, 2, 0x7f, 0x80, 0xff] {
            let mut changed = file.clone();
            changed[at] = value;
            let Ok(jpx) = read_jpx(&changed, &JpxLimits::default()) else {
                continue;
            };
            let mut frames = compose_jpx(&own, &options, &limits).unwrap();
            assert!(frames.next().is_some_and(|frame| frame.is_ok()));
            if let Ok(resumed) = frames.pause().resume(&jpx) {
                others += usize::from(changed != file);
                for frame in resumed.take(8).flatten() {
                    assert_eq!((frame.image.info.width, frame.image.info.height), (4, 3));
                }
            }
        }
    }
    assert!(others > 100, "{others}");
}
