//! The Motion JPEG 2000 files of `movies.rs` in `movies`, and what the facade
//! says of each in `movies.json`: the samples of its tracks, its frames and their
//! fields decoded in several ways, what a track shows at a time, and damaged
//! copies. The files that the C and Python bindings share, which
//! `python_binding_fixtures` has written, have the same answers there.
//! What `info` of the command line says of the files is not here: its tests
//! have that written down, and those of the package read it there.

use std::path::Path;

use emuella_j2k::{
    DecodeOptions, J2kError, Mj2Frame, Mj2Media, Mj2Movie, Mj2Picture, Mj2Track,
    PartialDecodeOptions, Region, ResolutionLevel,
};
use serde_json::{Value, json};

use super::icc_profile::{element, illuminant, profile};
use super::movies::movie_fixtures;
use super::{MAX_OUTPUT_SAMPLES, answer, limits, refusal};

const PICTURES: [(&str, Mj2Picture); 5] = [
    ("frame", Mj2Picture::Frame),
    ("first_field", Mj2Picture::FirstField),
    ("second_field", Mj2Picture::SecondField),
    ("top_field", Mj2Picture::TopField),
    ("bottom_field", Mj2Picture::BottomField),
];

/// The profile that the tests of the command line have, a grey of gamma 2.
fn grey_profile() -> Vec<u8> {
    let curve = [&1_u32.to_be_bytes()[..], &[2, 0]].concat();
    let tags = [
        (b"wtpt", element(b"XYZ ", &illuminant())),
        (b"kTRC", element(b"curv", &curve)),
    ];
    profile(b"scnr", b"GRAY", &tags)
}

pub fn write(directory: &Path) {
    let profile = grey_profile();
    std::fs::create_dir_all(directory.join("movies")).unwrap();
    std::fs::write(directory.join("movies/profile.icc"), &profile).unwrap();
    let mut files = Vec::new();
    for fixture in movie_fixtures(&profile) {
        let file = format!("movies/{}.mj2", fixture.name);
        std::fs::write(directory.join(&file), &fixture.bytes).unwrap();
        files.push(file);
    }
    let shared = super::read(directory, "mj2.json");
    for fixture in shared["fixtures"].as_array().unwrap() {
        files.push(format!("{}.mj2", fixture["name"].as_str().unwrap()));
    }
    let movies = files.iter().map(|file| {
        let bytes = std::fs::read(directory.join(file)).unwrap();
        match Mj2Movie::read(&bytes) {
            Ok(movie) => {
                let tracks = movie.tracks.iter().map(track).collect::<Vec<_>>();
                json!({"file": file, "tracks": tracks})
            }
            Err(error) => json!({"file": file, "refusal": refusal(&error)}),
        }
    });
    let movies = movies.collect::<Vec<_>>();
    let film = std::fs::read(directory.join("movies/film.mj2")).unwrap();
    let answers = json!({
        "maxOutputSamples": MAX_OUTPUT_SAMPLES,
        "movies": movies,
        "damaged": {"file": "movies/film.mj2", "cases": damaged(&film)},
    });
    let answers = serde_json::to_string(&answers).unwrap();
    std::fs::write(directory.join("movies.json"), answers).unwrap();
}

fn track(track: &Mj2Track<'_>) -> Value {
    let count = track.sample_count();
    let last = count.unwrap_or(0).saturating_sub(1);
    // The first few, the last, and one that there is not.
    let samples = [0, 1, 2, last, last + 1].map(|index| {
        let answer = match track.sample(index) {
            Ok(None) => json!({
                "error": "InvalidArgumentError",
                "feature": null,
                "message": "the track has no sample of this number",
            }),
            Ok(Some(sample)) => json!({
                "index": sample.index,
                "offset": sample.offset,
                "length": sample.data.len(),
                "description": sample.description,
                "decodeTime": sample.decode_time,
                "duration": sample.duration,
                "compositionTime": sample.composition_time,
            }),
            Err(error) => refusal(&error),
        };
        json!({"index": index, "answer": answer})
    });
    let mut frames = Vec::new();
    if matches!(track.media, Mj2Media::Video { .. }) {
        for index in 0..count.unwrap() {
            frames.push(match track.frame(index) {
                Ok(frame) => json!({"index": index, "cases": pictures(&frame.unwrap())}),
                Err(error) => json!({"index": index, "refusal": refusal(&error)}),
            });
        }
    }
    let mut times = Vec::new();
    for timescale in [600, track.timescale, 7, 0] {
        for time in [0, 1, 59, 60, 65, 109, 110, 400, 410, 1001, 4004, u64::MAX] {
            let answer = match track.sample_at(time, timescale) {
                Ok(presented) => json!(presented.map(|presented| json!({
                    "edit": presented.edit,
                    "mediaTime": presented.media_time,
                    "sample": presented.sample.index,
                }))),
                Err(error) => refusal(&error),
            };
            // A number of JavaScript's could not have the largest.
            times.push(json!({
                "time": time.to_string(),
                "timescale": timescale,
                "answer": answer,
            }));
        }
    }
    json!({"id": track.id, "samples": samples, "frames": frames, "times": times})
}

fn pictures(frame: &Mj2Frame<'_, '_>) -> Vec<Value> {
    let partial = PartialDecodeOptions::default().with_limits(limits());
    let half = partial
        .clone()
        .with_resolution(ResolutionLevel::Reduced { discard_levels: 1 });
    let (x, y, width, height) = (3, 2, 9, 5);
    let windowed = partial.clone().with_region(Some(Region {
        x,
        y,
        width,
        height,
    }));
    let window = json!({"x": x, "y": y, "width": width, "height": height});
    let rendered = DecodeOptions::default().with_limits(limits());
    let mut cases = Vec::new();
    for (name, picture) in PICTURES {
        for (options, answered) in [
            (json!({}), frame.decode_partial(picture, &partial)),
            (json!({"reduce": 1}), frame.decode_partial(picture, &half)),
            (
                json!({"region": window}),
                frame.decode_partial(picture, &windowed),
            ),
            (
                json!({"mode": "rendered"}),
                frame.decode(picture, &rendered),
            ),
            (
                json!({"mode": "rendered", "region": window}),
                frame.decode_rendered_partial(picture, &windowed),
            ),
        ] {
            cases.push(json!({
                "picture": name,
                "options": options,
                "answer": answer(answered),
            }));
        }
    }
    cases
}

/// Copies cut short, and with one byte changed, most of those in the boxes
/// after the media.
fn damaged(whole: &[u8]) -> Vec<Value> {
    let mut cases = Vec::new();
    for part in 0..24 {
        let length = whole.len() * part / 24;
        cases.push(json!({"length": length, "answer": first_frame(&whole[..length])}));
    }
    let boxes = whole.windows(4).position(|four| four == b"moov").unwrap();
    // A linear congruential sequence chooses the bytes and their values.
    let mut state = 0x1357_9bdf_u32;
    let mut next = || {
        state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (state >> 8) as usize
    };
    for turn in 0..400 {
        let from = if turn % 4 == 0 { 0 } else { boxes };
        let offset = from + next() % (whole.len() - from);
        let value = whole[offset] ^ (1 + next() % 255) as u8;
        let mut bytes = whole.to_vec();
        bytes[offset] = value;
        cases.push(json!({"offset": offset, "value": value, "answer": first_frame(&bytes)}));
    }
    cases
}

/// The first frame of track 1, or what refuses it on the way there.
fn first_frame(bytes: &[u8]) -> Value {
    let absent = |message| J2kError::InvalidParameter {
        parameter: "movie",
        message,
    };
    let decoded = Mj2Movie::read(bytes).and_then(|movie| {
        let track = movie.track(1).ok_or(absent("no track"))?;
        let frame = track.frame(0)?.ok_or(absent("no frame"))?;
        let partial = PartialDecodeOptions::default().with_limits(limits());
        frame.decode_partial(Mj2Picture::Frame, &partial)
    });
    answer(decoded)
}
