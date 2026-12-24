//! The Motion JPEG 2000 files of `mj2_fixtures.rs`, and what the facade says of
//! each: the movie, its tracks, their samples, what they show at some times and
//! the pictures of their frames, or the refusal of any of them. The films among
//! them also have the calls that write them. Bytes are an object of their
//! hexadecimal digits, and what an adapter has as a tuple is an array.

use std::path::Path;

use emuella_j2k::{
    ComponentLayout, DecodeOptions, FileChannelAssociation, FileChannelDefinition, FileChannelKind,
    FileChannelSource, FileColor, FilePalette, FileWriteOptions, Mj2AudioDescription,
    Mj2AudioEncoding, Mj2CleanAperture, Mj2Edit, Mj2EditContent, Mj2FieldCoding, Mj2FieldOrder,
    Mj2FrameDescription, Mj2Matrix, Mj2Media, Mj2Movie, Mj2OriginalFieldOrder, Mj2OriginalFormat,
    Mj2PcmDescription, Mj2Presented, Mj2Sample, Mj2Track, Mj2VideoDescription, ResolutionInfo,
};
use serde_json::{Value, json};

use super::capi::{
    MJ2_ANSWER_CASES, MJ2_ANSWER_PICTURES, MJ2_ANSWER_TIMES, Mj2AudioStep, Mj2Film, Mj2Place,
    Mj2Step, Mj2Still, Mj2VideoStep, mj2_films, mj2_fixtures,
};
use super::jpx::{bytes, grey_profile};

/// The names of `MJ2_ANSWER_PICTURES`, in their order.
const PICTURES: [&str; 5] = [
    "frame",
    "first_field",
    "second_field",
    "top_field",
    "bottom_field",
];

fn matrix(one: Mj2Matrix) -> Value {
    json!([one.a, one.b, one.c, one.d, one.tx, one.ty])
}

fn info(movie: &Mj2Movie<'_>) -> Value {
    let brands = movie.compatible_brands.iter().map(|brand| bytes(brand));
    let tracks = movie.tracks.iter().map(|track| track.id);
    json!({
        "compatible_brands": brands.collect::<Value>(),
        "timescale": movie.timescale,
        "duration": movie.duration,
        "creation_time": movie.creation_time,
        "modification_time": movie.modification_time,
        "rate": movie.rate,
        "volume": movie.volume,
        "matrix": matrix(movie.matrix),
        "tracks": tracks.collect::<Value>(),
    })
}

fn edit(one: &Mj2Edit) -> Value {
    let content = match one.content {
        Mj2EditContent::Empty => json!(["empty"]),
        Mj2EditContent::Media(time) => json!(["media", time]),
        Mj2EditContent::Dwell(time) => json!(["dwell", time]),
        _ => panic!("an edit without a name"),
    };
    json!({"duration": one.duration, "content": content})
}

fn fields(one: Mj2FieldCoding) -> &'static str {
    match one {
        Mj2FieldCoding::Whole => "whole",
        Mj2FieldCoding::TwoFields(Mj2FieldOrder::Unknown) => "unknown_order",
        Mj2FieldCoding::TwoFields(Mj2FieldOrder::TopFirst) => "top_first",
        Mj2FieldCoding::TwoFields(Mj2FieldOrder::BottomFirst) => "bottom_first",
        _ => panic!("fields without a name"),
    }
}

fn original_format(one: Mj2OriginalFormat) -> &'static str {
    match one {
        Mj2OriginalFormat::Whole => "whole",
        Mj2OriginalFormat::TwoFields(Mj2OriginalFieldOrder::Unknown) => "unknown_order",
        Mj2OriginalFormat::TwoFields(Mj2OriginalFieldOrder::TopEarlier) => "top_earlier",
        Mj2OriginalFormat::TwoFields(Mj2OriginalFieldOrder::TopLater) => "top_later",
        _ => panic!("a format without a name"),
    }
}

fn clean_aperture(one: Mj2CleanAperture) -> Value {
    json!({
        "width": one.width,
        "height": one.height,
        "horizontal_offset": one.horizontal_offset,
        "vertical_offset": one.vertical_offset,
    })
}

fn frames(one: &Mj2FrameDescription<'_>) -> Value {
    let profiles = one
        .profiles
        .map(|profiles| profiles.iter().map(|profile| bytes(profile)));
    let subsampling = one.subsampling.map(|one| {
        json!({
            "horizontal": one.horizontal,
            "vertical": one.vertical,
            "horizontal_offset": one.horizontal_offset,
            "vertical_offset": one.vertical_offset,
        })
    });
    let ratio = one.pixel_aspect_ratio;
    json!({
        "format": "motion_jpeg_2000",
        "width": one.width,
        "height": one.height,
        "components": one.components,
        "depth": one.depth,
        "horizontal_resolution": one.horizontal_resolution,
        "vertical_resolution": one.vertical_resolution,
        "fields": fields(one.fields),
        "original_format": one.original_format.map(original_format),
        "pixel_aspect_ratio": ratio.map(|one| [one.horizontal_spacing, one.vertical_spacing]),
        "clean_aperture": one.clean_aperture.map(clean_aperture),
        "subsampling": subsampling,
        "profiles": profiles.map(Iterator::collect::<Value>),
        "jp2_header": bytes(one.jp2_header),
        "prefix": bytes(one.prefix),
    })
}

fn pcm(format: &str, one: &Mj2PcmDescription) -> Value {
    json!({
        "format": format,
        "channels": one.channels,
        "bits_per_sample": one.bits_per_sample,
        "sample_rate": one.sample_rate,
        "sampling_rate": one.sampling_rate,
    })
}

fn other(format: &[u8; 4]) -> Value {
    json!({"format": "other", "other_format": bytes(format)})
}

fn track_info(track: &Mj2Track<'_>) -> Value {
    let (media, descriptions): (_, Value) = match &track.media {
        Mj2Media::Video { descriptions, .. } => (
            "video",
            descriptions
                .iter()
                .map(|one| match one {
                    Mj2VideoDescription::MotionJpeg2000(one) => frames(one),
                    Mj2VideoDescription::Other(format) => other(format),
                    _ => panic!("a description without a name"),
                })
                .collect(),
        ),
        Mj2Media::Audio { descriptions, .. } => (
            "audio",
            descriptions
                .iter()
                .map(|one| match one {
                    Mj2AudioDescription::OffsetBinary(one) => pcm("offset_binary", one),
                    Mj2AudioDescription::TwosComplement(one) => pcm("twos_complement", one),
                    Mj2AudioDescription::Other(format) => other(format),
                    _ => panic!("a description without a name"),
                })
                .collect(),
        ),
        Mj2Media::Other { formats, .. } => ("other", formats.iter().map(other).collect()),
        _ => panic!("media without a name"),
    };
    let mut answer = json!({
        "id": track.id,
        "media": media,
        "handler": bytes(&track.handler),
        "language": std::str::from_utf8(&track.language).unwrap(),
        "enabled": track.enabled,
        "in_movie": track.in_movie,
        "in_preview": track.in_preview,
        "size_is_aspect_ratio": track.size_is_aspect_ratio,
        "creation_time": track.creation_time,
        "modification_time": track.modification_time,
        "duration": track.duration,
        "timescale": track.timescale,
        "media_duration": track.media_duration,
        "layer": track.layer,
        "alternate_group": track.alternate_group,
        "volume": track.volume,
        "matrix": matrix(track.matrix),
        "width": track.width,
        "height": track.height,
        "sample_count": track.sample_count(),
        "sample_duration": track.sample_duration(),
        "edits": track.edits.iter().map(edit).collect::<Value>(),
        "descriptions": descriptions,
    });
    match &track.media {
        Mj2Media::Video {
            graphics_mode,
            opcolor,
            ..
        } => {
            answer["graphics_mode"] = json!(graphics_mode.code());
            answer["opcolor"] = json!(opcolor);
        }
        Mj2Media::Audio { balance, .. } => answer["balance"] = json!(balance),
        _ => {}
    }
    answer
}

fn sample(one: &Mj2Sample<'_>) -> Value {
    json!({
        "index": one.index,
        "description": one.description,
        "offset": one.offset,
        "length": one.data.len(),
        "decode_time": one.decode_time,
        "composition_time": one.composition_time,
        "duration": one.duration,
    })
}

fn presented(one: &Mj2Presented<'_>) -> Value {
    json!({
        "sample": sample(&one.sample),
        "media_time": one.media_time,
        "edit": one.edit,
    })
}

/// The pictures of a frame: for each, the answers to `MJ2_ANSWER_CASES`.
fn pictures(track: &Mj2Track<'_>, index: u32, destination: &Path, name: &str) -> Value {
    let planar = DecodeOptions::default().with_target_layout(ComponentLayout::Planar);
    let pictures = MJ2_ANSWER_PICTURES.into_iter().zip(PICTURES);
    let pictures = pictures.map(|(picture, picture_name)| {
        let cases = MJ2_ANSWER_CASES.iter().enumerate().map(|(number, case)| {
            let options = case.partial_options();
            let image = track.frame(index).and_then(|frame| {
                let frame = frame.unwrap();
                match (case.rendered, case.region) {
                    (false, _) => frame.decode_partial(picture, &options),
                    (true, None) => frame.decode(picture, &planar),
                    (true, Some(_)) => frame.decode_rendered_partial(picture, &options),
                }
            });
            let name = format!("{name}-{}-{index}-{picture_name}-{number}.planes", track.id);
            super::decoded(image, destination, &name)
        });
        (picture_name.to_owned(), cases.collect::<Value>())
    });
    Value::Object(pictures.collect())
}

fn track_answers(track: &Mj2Track<'_>, destination: &Path, name: &str) -> Value {
    let samples = track.samples_from(0).map(Iterator::collect::<Vec<_>>);
    let (samples, data) = match &samples {
        Ok(samples) => {
            let data: Vec<_> = samples.iter().map(|one| one.data).collect();
            (samples.iter().map(sample).collect(), bytes(&data.concat()))
        }
        Err(error) => (super::refusal(error), super::refusal(error)),
    };
    let (count, step, timescale) = MJ2_ANSWER_TIMES;
    let shown = (0..count).map(|index| match track.sample_at(index * step, timescale) {
        Ok(shown) => shown.as_ref().map_or(Value::Null, presented),
        Err(error) => super::refusal(&error),
    });
    let frames = match &track.media {
        Mj2Media::Video { .. } => track.sample_count().unwrap(),
        _ => 0,
    };
    let frames = (0..frames).map(|index| pictures(track, index, destination, name));
    json!({
        "info": track_info(track),
        "samples": samples,
        "data": data,
        "shown": shown.collect::<Value>(),
        "frames": frames.collect::<Value>(),
    })
}

fn color(color: FileColor<'_>) -> Value {
    match color {
        FileColor::Grayscale => json!("grayscale"),
        FileColor::Srgb => json!("srgb"),
        FileColor::Sycc => json!("sycc"),
        FileColor::RestrictedIccProfile(profile) => json!(["restricted_icc", bytes(profile)]),
        _ => panic!("a colour that no film has"),
    }
}

fn palette(palette: &FilePalette<'_>) -> Value {
    let columns = palette.columns.iter();
    let columns = columns.map(|one| json!([one.bits_per_sample, one.signed]));
    let mapping = palette.mapping.iter().map(|one| match one {
        FileChannelSource::Component(component) => json!(component),
        FileChannelSource::Palette { component, column } => json!([component, column]),
        _ => panic!("a channel from elsewhere"),
    });
    json!({
        "columns": columns.collect::<Value>(),
        "entries": palette.values.chunks(palette.columns.len()).collect::<Vec<_>>(),
        "mapping": mapping.collect::<Value>(),
    })
}

fn channel(one: &FileChannelDefinition) -> Value {
    let kind = match one.kind {
        FileChannelKind::Color => "color",
        FileChannelKind::Opacity => "opacity",
        _ => panic!("a channel that no film has"),
    };
    let association = match one.association {
        FileChannelAssociation::Color(color) => json!(color),
        FileChannelAssociation::Image => json!("image"),
        _ => panic!("an association that no film has"),
    };
    json!([one.channel, kind, association])
}

fn file(file: &FileWriteOptions<'_>) -> Value {
    let mut answer = json!({"color": color(file.color)});
    if let Some(one) = &file.palette {
        answer["palette"] = palette(one);
    }
    if !file.channels.is_empty() {
        answer["channels"] = file.channels.iter().map(channel).collect();
    }
    if let Some(ResolutionInfo {
        capture,
        default_display,
        ..
    }) = &file.resolution
    {
        answer["capture_resolution"] = super::grid(capture.as_ref());
        answer["display_resolution"] = super::grid(default_display.as_ref());
    }
    answer
}

/// Say where a track is in the movie, where that is not what a caller who says
/// nothing gets.
fn place(arguments: &mut Value, place: &Mj2Place) {
    if !place.enabled {
        arguments["enabled"] = json!(false);
    }
    if !place.in_movie {
        arguments["in_movie"] = json!(false);
    }
    if place.alternate_group != 0 {
        arguments["alternate_group"] = json!(place.alternate_group);
    }
    if &place.language != b"und" {
        arguments["language"] = json!(std::str::from_utf8(&place.language).unwrap());
    }
}

fn video_step(video: &Mj2VideoStep) -> Value {
    let mut arguments = json!({"timescale": video.timescale, "file": file(&video.file)});
    if video.fields != Mj2FieldCoding::Whole {
        arguments["fields"] = json!(fields(video.fields));
    }
    if let Some(format) = video.original_format {
        arguments["original_format"] = json!(original_format(format));
    }
    if let Some((mode, opcolor)) = video.graphics_mode {
        arguments["graphics_mode"] = json!(mode.code());
        arguments["opcolor"] = json!(opcolor);
    }
    if let Some(ratio) = video.pixel_aspect_ratio {
        arguments["pixel_aspect_ratio"] = json!(ratio);
    }
    if let Some(aperture) = video.clean_aperture {
        arguments["clean_aperture"] = clean_aperture(aperture);
    }
    if let Some(size) = video.display_size {
        arguments["display_size"] = json!(size);
    }
    if let Some(one) = video.matrix {
        arguments["matrix"] = matrix(one);
    }
    if video.layer != 0 {
        arguments["layer"] = json!(video.layer);
    }
    place(&mut arguments, &video.place);
    arguments
}

fn audio_step(audio: &Mj2AudioStep) -> Value {
    let mut arguments = json!({
        "encoding": match audio.encoding {
            Mj2AudioEncoding::OffsetBinary => "offset_binary",
            Mj2AudioEncoding::TwosComplement => "twos_complement",
            _ => panic!("an encoding without a name"),
        },
        "channels": audio.channels,
        "bits_per_sample": audio.bits_per_sample,
        "sample_rate": audio.sample_rate,
    });
    if audio.balance != 0 {
        arguments["balance"] = json!(audio.balance);
    }
    if let Some(volume) = audio.volume {
        arguments["volume"] = json!(volume);
    }
    place(&mut arguments, &audio.place);
    arguments
}

/// A picture: its size, and for each component the separations of its samples
/// and the samples.
fn still(picture: &Mj2Still) -> Value {
    let planes = picture.planes.iter();
    let planes = planes.map(
        |(across, down, samples)| json!({"separation": [across, down], "samples": bytes(samples)}),
    );
    json!({
        "size": [picture.width, picture.height],
        "planes": planes.collect::<Value>(),
    })
}

/// A call, as the name of the writer's method and its arguments. `levels` is
/// the number of decomposition levels of an encode.
fn step(step: &Mj2Step) -> Value {
    let (method, arguments) = match step {
        Mj2Step::Video(video) => ("add_video_track", video_step(video)),
        Mj2Step::Audio(audio) => ("add_audio_track", audio_step(audio)),
        Mj2Step::Frame {
            track,
            codestreams,
            duration,
        } => {
            let codestreams = codestreams.iter().map(|one| bytes(one));
            (
                "write_frame",
                json!({
                    "track": track,
                    "codestreams": codestreams.collect::<Value>(),
                    "duration": duration,
                }),
            )
        }
        Mj2Step::Encode {
            track,
            picture,
            duration,
        } => (
            "encode_frame",
            json!({
                "track": track,
                "image": still(picture),
                "levels": Mj2Still::options().decomposition_levels,
                "duration": duration,
            }),
        ),
        Mj2Step::Sound { track, samples } => (
            "write_audio",
            json!({"track": track, "samples": bytes(samples)}),
        ),
        Mj2Step::Edits { track, edits } => (
            "set_edits",
            json!({"track": track, "edits": edits.iter().map(edit).collect::<Value>()}),
        ),
    };
    json!([method, arguments])
}

fn film(film: &Mj2Film) -> Value {
    let mut options = json!({"timescale": film.timescale});
    if film.creation_time != 0 {
        options["creation_time"] = json!(film.creation_time);
    }
    if let Some(one) = film.matrix {
        options["matrix"] = matrix(one);
    }
    if let Some(volume) = film.volume {
        options["volume"] = json!(volume);
    }
    json!({
        "name": film.name,
        "options": options,
        "steps": film.steps.iter().map(step).collect::<Value>(),
    })
}

/// Write the files, and `mj2.json` with the answers of each and the calls of the
/// films.
pub fn write(destination: &Path) {
    let profile = grey_profile();
    let fixtures = mj2_fixtures(&profile);
    let fixtures = fixtures.iter().map(|fixture| {
        let name = fixture.name;
        std::fs::write(destination.join(format!("{name}.mj2")), &fixture.bytes).unwrap();
        let mut answer = match Mj2Movie::read(&fixture.bytes) {
            Ok(movie) => {
                let tracks = movie.tracks.iter();
                let tracks = tracks.map(|track| track_answers(track, destination, name));
                json!({"info": info(&movie), "tracks": tracks.collect::<Value>()})
            }
            Err(error) => super::refusal(&error),
        };
        answer["name"] = json!(name);
        answer
    });
    let (count, step, timescale) = MJ2_ANSWER_TIMES;
    let cases = MJ2_ANSWER_CASES.iter().map(|case| {
        json!({
            "mode": if case.rendered { "rendered" } else { "components" },
            "region": case.region,
            "reduce": case.discard_levels,
        })
    });
    let answers = json!({
        "fixtures": fixtures.collect::<Value>(),
        "films": mj2_films(&profile).iter().map(film).collect::<Value>(),
        "times": {"count": count, "step": step, "timescale": timescale},
        "cases": cases.collect::<Value>(),
    });
    let answers = serde_json::to_string(&answers).unwrap();
    std::fs::write(destination.join("mj2.json"), answers).unwrap();
}
