// What the facade says of a Motion JPEG 2000 file, in the numbers of the C ABI:
// a line for each structure that the ABI fills in, with its fields after the
// prefix in their order, and a line for each result or refusal. `mj2.h` and the
// Rust tests write the same lines from what the ABI gives, and the two texts must
// agree. Images, refusals and bytes have the lines of `jpx_answers.rs`.

/// The times at which each track is asked what it shows: this many, each this
/// many units after the last, with this many units to the second.
pub const MJ2_ANSWER_TIMES: (u64, u64, u32) = (15, 10, 600);

/// The pictures of a frame, in the order of their numbers in the ABI.
pub const MJ2_ANSWER_PICTURES: [emuella_j2k::Mj2Picture; 5] = [
    emuella_j2k::Mj2Picture::Frame,
    emuella_j2k::Mj2Picture::FirstField,
    emuella_j2k::Mj2Picture::SecondField,
    emuella_j2k::Mj2Picture::TopField,
    emuella_j2k::Mj2Picture::BottomField,
];

/// The requests for each picture: components and rendered, each whole and a part,
/// the first of the two at half the resolution.
pub const MJ2_ANSWER_CASES: [ContainerCase; 4] = [
    ContainerCase {
        rendered: false,
        ..RENDERED_IMAGE
    },
    ContainerCase {
        rendered: false,
        region: Some((1, 0, 3, 2)),
        discard_levels: 1,
        ..RENDERED_IMAGE
    },
    RENDERED_IMAGE,
    ContainerCase {
        region: Some((1, 0, 3, 2)),
        ..RENDERED_IMAGE
    },
];

fn mj2_matrix_answer(one: emuella_j2k::Mj2Matrix) -> String {
    format!("{} {} {} {} {} {}", one.a, one.b, one.c, one.d, one.tx, one.ty)
}

fn mj2_track_answer(track: &emuella_j2k::Mj2Track<'_>, descriptions: usize) -> String {
    use emuella_j2k::Mj2Media;
    let (media, balance, mode, color) = match &track.media {
        Mj2Media::Video {
            graphics_mode,
            opcolor,
            ..
        } => (0, 0, graphics_mode.code(), *opcolor),
        Mj2Media::Audio { balance, .. } => (1, *balance, 0, [0; 3]),
        _ => (2, 0, 0, [0; 3]),
    };
    format!(
        "track {} {descriptions} {} {} {} {} {} {} {} {} {} {} {} {} {} {} {balance} {mode} {} {} {} \
         {} {} {media} {} {} {} {} {} {} {}\n",
        track.edits.len(),
        track.creation_time,
        track.modification_time,
        track.duration.unwrap_or(0),
        track.media_duration.unwrap_or(0),
        track.sample_duration().unwrap_or(0),
        track.id,
        track.timescale,
        track.sample_count().unwrap_or(0),
        track.width,
        track.height,
        mj2_matrix_answer(track.matrix),
        track.layer,
        track.alternate_group,
        track.volume,
        color[0],
        color[1],
        color[2],
        jpx_hex(&track.handler),
        jpx_hex(&track.language),
        u8::from(track.enabled),
        u8::from(track.in_movie),
        u8::from(track.in_preview),
        u8::from(track.size_is_aspect_ratio),
        u8::from(track.duration.is_some()),
        u8::from(track.media_duration.is_some()),
        u8::from(track.sample_count().is_some()),
    )
}

fn mj2_frames_answer(one: &emuella_j2k::Mj2FrameDescription<'_>) -> String {
    use emuella_j2k::{
        Mj2FieldCoding, Mj2FieldOrder, Mj2OriginalFieldOrder, Mj2OriginalFormat,
    };
    let fields = match one.fields {
        Mj2FieldCoding::Whole => 0,
        Mj2FieldCoding::TwoFields(Mj2FieldOrder::Unknown) => 1,
        Mj2FieldCoding::TwoFields(Mj2FieldOrder::TopFirst) => 2,
        Mj2FieldCoding::TwoFields(Mj2FieldOrder::BottomFirst) => 3,
        _ => panic!("an order without a number"),
    };
    let original = match one.original_format {
        None => 0,
        Some(Mj2OriginalFormat::Whole) => 1,
        Some(Mj2OriginalFormat::TwoFields(Mj2OriginalFieldOrder::Unknown)) => 2,
        Some(Mj2OriginalFormat::TwoFields(Mj2OriginalFieldOrder::TopEarlier)) => 3,
        Some(Mj2OriginalFormat::TwoFields(Mj2OriginalFieldOrder::TopLater)) => 4,
        Some(_) => panic!("a format without a number"),
    };
    let ratio = one.pixel_aspect_ratio;
    let ratio = ratio.map_or([0; 2], |one| [one.horizontal_spacing, one.vertical_spacing]);
    let aperture = one.clean_aperture.map_or("0 0 0 0 0 0 0 0".into(), |one| {
        let ([wide, across], [high, down]) = (one.width, one.height);
        let (right, below) = (one.horizontal_offset, one.vertical_offset);
        format!(
            "{wide} {across} {high} {down} {} {} {} {}",
            right.0, right.1, below.0, below.1
        )
    });
    let chroma = one.subsampling.map_or([0; 4], |one| {
        [one.horizontal, one.vertical, one.horizontal_offset, one.vertical_offset]
    });
    let profiles = one.profiles.unwrap_or_default().as_flattened();
    format!(
        "description {} {} {} {} {} {} {} {} {} {aperture} 0 0 {} {} 0 0 {} 0 {fields} {original} \
         {} {} {} {} {} {} {} {} 0\ndata {} {} {}\n",
        one.jp2_header.len(),
        one.prefix.len(),
        profiles.len(),
        one.width,
        one.height,
        one.horizontal_resolution,
        one.vertical_resolution,
        ratio[0],
        ratio[1],
        one.components,
        one.depth,
        jpx_hex(&[0; 4]),
        chroma[0],
        chroma[1],
        chroma[2],
        chroma[3],
        u8::from(one.profiles.is_some()),
        u8::from(one.subsampling.is_some()),
        u8::from(one.pixel_aspect_ratio.is_some()),
        u8::from(one.clean_aperture.is_some()),
        jpx_hex(one.jp2_header),
        jpx_hex(one.prefix),
        jpx_hex(profiles),
    )
}

fn mj2_other_answer(format: u8, name: [u8; 4], sound: [u32; 5]) -> String {
    let [rate, own_rate, channels, bits, has_own_rate] = sound;
    format!(
        "description 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 {rate} {own_rate} 0 0 {channels} {bits} {} \
         {format} 0 0 0 0 0 0 0 0 0 0 {has_own_rate}\n",
        jpx_hex(&name),
    )
}

fn mj2_description_answers(track: &emuella_j2k::Mj2Track<'_>) -> Vec<String> {
    use emuella_j2k::{Mj2AudioDescription, Mj2Media, Mj2VideoDescription};
    let sound = |format, one: &emuella_j2k::Mj2PcmDescription| {
        let own_rate = one.sampling_rate;
        let numbers = [
            one.sample_rate,
            own_rate.unwrap_or(0),
            one.channels.into(),
            one.bits_per_sample.into(),
            own_rate.is_some().into(),
        ];
        mj2_other_answer(format, [0; 4], numbers)
    };
    let other = |name: &[u8; 4]| mj2_other_answer(3, *name, [0; 5]);
    match &track.media {
        Mj2Media::Video { descriptions, .. } => descriptions
            .iter()
            .map(|one| match one {
                Mj2VideoDescription::MotionJpeg2000(one) => mj2_frames_answer(one),
                Mj2VideoDescription::Other(name) => other(name),
                _ => panic!("a description without a number"),
            })
            .collect(),
        Mj2Media::Audio { descriptions, .. } => descriptions
            .iter()
            .map(|one| match one {
                Mj2AudioDescription::OffsetBinary(one) => sound(1, one),
                Mj2AudioDescription::TwosComplement(one) => sound(2, one),
                Mj2AudioDescription::Other(name) => other(name),
                _ => panic!("a description without a number"),
            })
            .collect(),
        Mj2Media::Other { formats, .. } => formats.iter().map(other).collect(),
        _ => panic!("media without a number"),
    }
}

fn mj2_sample_answer(one: &emuella_j2k::Mj2Sample<'_>) -> String {
    format!(
        "{} {} {} {} {} {} {}",
        one.offset,
        one.decode_time,
        one.composition_time,
        one.description,
        one.index,
        one.duration,
        one.data.len(),
    )
}

/// What a track shows at a time.
pub fn mj2_shown_answer(track: &emuella_j2k::Mj2Track<'_>, time: u64, timescale: u32) -> String {
    match track.sample_at(time, timescale) {
        Err(error) => jpx_refused(&error),
        Ok(None) => "shown 0 0 0 0 0 0 0 0 0 0 0\n".into(),
        Ok(Some(one)) => format!(
            "shown {} {} {} 1 {}\n",
            one.media_time,
            one.edit.unwrap_or(0),
            mj2_sample_answer(&one.sample),
            u8::from(one.edit.is_some()),
        ),
    }
}

fn mj2_samples_answer(track: &emuella_j2k::Mj2Track<'_>) -> String {
    let samples = match track.samples_from(0) {
        Ok(samples) => samples.collect::<Vec<_>>(),
        Err(error) => return jpx_refused(&error),
    };
    let lines = samples.iter().map(|one| format!("sample {}\n", mj2_sample_answer(one)));
    let mut text = lines.collect::<String>();
    let bytes: Vec<_> = samples.iter().map(|one| one.data).collect();
    text += &format!("bytes {}\n", jpx_hex(&bytes.concat()));
    let (count, step, timescale) = MJ2_ANSWER_TIMES;
    for index in 0..count {
        text += &mj2_shown_answer(track, index * step, timescale);
    }
    text
}

/// A picture of a frame, for one of `MJ2_ANSWER_CASES`.
pub fn mj2_picture_answer(
    track: &emuella_j2k::Mj2Track<'_>,
    index: u32,
    picture: emuella_j2k::Mj2Picture,
    case: &ContainerCase,
) -> String {
    let options = case.partial_options();
    let planar = emuella_j2k::DecodeOptions::default()
        .with_target_layout(emuella_j2k::ComponentLayout::Planar);
    let image = track.frame(index).and_then(|frame| {
        let frame = frame.unwrap();
        match (case.rendered, case.region) {
            (false, _) => frame.decode_partial(picture, &options),
            (true, None) => frame.decode(picture, &planar),
            (true, Some(_)) => frame.decode_rendered_partial(picture, &options),
        }
    });
    jpx_image_answer(&image)
}

/// What the facade says of a file: the movie, and for each track itself, its
/// edits, sample entries and samples, what it shows at some times, and every
/// picture of its frames.
pub fn mj2_answers(bytes: &[u8]) -> String {
    use emuella_j2k::{Mj2EditContent, Mj2Media};
    let movie = match emuella_j2k::Mj2Movie::read(bytes) {
        Ok(movie) => movie,
        Err(error) => return jpx_refused(&error),
    };
    let mut text = format!(
        "movie {} {} {} {} {} {} {} {} {} {} {}\n",
        movie.compatible_brands.len(),
        movie.tracks.len(),
        movie.duration.unwrap_or(0),
        movie.creation_time,
        movie.modification_time,
        movie.timescale,
        movie.rate,
        mj2_matrix_answer(movie.matrix),
        movie.volume,
        u8::from(movie.duration.is_some()),
        jpx_hex(movie.compatible_brands.as_flattened()),
    );
    for track in &movie.tracks {
        let descriptions = mj2_description_answers(track);
        text += &mj2_track_answer(track, descriptions.len());
        for one in &track.edits {
            let (kind, time) = match one.content {
                Mj2EditContent::Empty => (0, 0),
                Mj2EditContent::Media(time) => (1, time),
                Mj2EditContent::Dwell(time) => (2, time),
                _ => panic!("an edit without a number"),
            };
            text += &format!("edit {} {time} {kind}\n", one.duration);
        }
        text += &descriptions.concat();
        text += &mj2_samples_answer(track);
        if !matches!(track.media, Mj2Media::Video { .. }) {
            continue;
        }
        for index in 0..track.sample_count().unwrap() {
            for picture in MJ2_ANSWER_PICTURES {
                for case in &MJ2_ANSWER_CASES {
                    text += &mj2_picture_answer(track, index, picture, case);
                }
            }
        }
    }
    text
}
