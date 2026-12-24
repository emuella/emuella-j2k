//! Motion JPEG 2000 files for `info` and `decode`: reading one, and the frames
//! and the sound in it.

mod describe;

use emuella_j2k_core::{Mj2Frame, Mj2Media, Mj2Movie, Mj2Picture, Mj2Track};
use std::io::Write;

pub(crate) use describe::{json, text};

/// The most frames that `--frame all` writes, as of a JPX file.
const MAX_FRAMES: u32 = 65_536;

/// Which frames of a track `decode` takes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Frames {
    /// The frame of an index, or all of them.
    Index(Option<u32>),
    /// The one that the movie shows at `time / timescale` seconds.
    At { time: u64, timescale: u32 },
}

pub(crate) fn read(bytes: &[u8]) -> Result<Mj2Movie<'_>, String> {
    Mj2Movie::read(bytes).map_err(|error| error.to_string())
}

/// What to add to the refusal of a file by a command that was not told that it
/// is a Motion JPEG 2000 file, when it is one.
pub(crate) fn hint(bytes: &[u8], advice: &str) -> String {
    match Mj2Movie::read(bytes) {
        Ok(_) => format!("; {advice}"),
        Err(_) => String::new(),
    }
}

pub(crate) fn track<'m, 'a>(movie: &'m Mj2Movie<'a>, id: u32) -> Result<&'m Mj2Track<'a>, String> {
    movie.track(id).ok_or_else(|| {
        let tracks = movie.tracks.iter().take(16).map(|one| one.id.to_string());
        let mut tracks = tracks.collect::<Vec<_>>().join(", ");
        if movie.tracks.len() > 16 {
            tracks += " and more";
        }
        format!("there is no track {id}, only {tracks}")
    })
}

/// The frame of a track at an index.
pub(crate) fn frame<'t, 'a>(
    track: &'t Mj2Track<'a>,
    index: u32,
) -> Result<Mj2Frame<'t, 'a>, String> {
    let frame = track
        .frame(index)
        .map_err(|error| format!("frame {index}: {error}"))?;
    frame.ok_or_else(|| {
        let count = track.sample_count().unwrap_or(0);
        format!(
            "track {} has {count} {}, counted from 0",
            track.id,
            crate::info::plural(count, "frame")
        )
    })
}

/// The frame that a track shows at a time.
pub(crate) fn frame_at<'t, 'a>(
    track: &'t Mj2Track<'a>,
    time: u64,
    timescale: u32,
) -> Result<Mj2Frame<'t, 'a>, String> {
    let shown = track
        .sample_at(time, timescale)
        .map_err(|error| error.to_string())?
        .ok_or_else(|| format!("track {} shows nothing at that time", track.id))?;
    frame(track, shown.sample.index)
}

/// Every frame of a track in turn, each with its index.
pub(crate) fn frames<'t, 'a>(
    track: &'t Mj2Track<'a>,
) -> Result<impl Iterator<Item = Result<(usize, Mj2Frame<'t, 'a>), String>>, String> {
    let frames = track.frames_from(0).map_err(|error| error.to_string())?;
    if let Some(count) = track.sample_count().filter(|count| *count > MAX_FRAMES) {
        return Err(format!(
            "track {} has {count} frames, of which --frame all writes at most {MAX_FRAMES}; --frame takes one",
            track.id
        ));
    }
    Ok(frames.enumerate().map(|(index, frame)| match frame {
        Ok(frame) => Ok((index, frame)),
        Err(error) => Err(format!("frame {index}: {error}")),
    }))
}

/// Refuse to take the sound of a track of frames.
pub(crate) fn check_sound(track: &Mj2Track<'_>) -> Result<(), String> {
    match track.media {
        Mj2Media::Video { .. } => Err(format!(
            "track {} has frames, of which --frame or --time takes one",
            track.id
        )),
        _ => Ok(()),
    }
}

/// Write the samples of a track as they are in the file, one after another.
/// `file_bytes` is the size of the file, which they do not exceed unless some
/// bytes of it are in several samples.
pub(crate) fn write_sound(
    track: &Mj2Track<'_>,
    file_bytes: usize,
    out: &mut dyn Write,
) -> Result<(), String> {
    let mut left = file_bytes;
    for sample in track.samples_from(0).map_err(|error| error.to_string())? {
        left = left
            .checked_sub(sample.data.len())
            .ok_or("its samples lie over one another and are more than the whole file")?;
        out.write_all(sample.data)
            .map_err(|error| error.to_string())?;
    }
    Ok(())
}

/// The picture that `--field` asks for.
pub(crate) fn field(value: &str, name: &str) -> Result<Mj2Picture, String> {
    match value {
        "first" => Ok(Mj2Picture::FirstField),
        "second" => Ok(Mj2Picture::SecondField),
        "top" => Ok(Mj2Picture::TopField),
        "bottom" => Ok(Mj2Picture::BottomField),
        _ => Err(format!(
            "{name}: {value:?} is not first, second, top or bottom"
        )),
    }
}

/// A time in seconds, `N`, `N.N` or `N/D`, as a number of units and how many of
/// them are a second. Nothing is rounded.
pub(crate) fn time(value: &str, name: &str) -> Result<(u64, u32), String> {
    let wrong = || {
        format!(
            "{name}: {value:?} is not seconds, as in 12, 12.5 with at most nine decimals, or 1001/24000"
        )
    };
    let whole = |digits: &str| -> Result<u64, String> {
        let digits_alone = !digits.is_empty() && digits.bytes().all(|byte| byte.is_ascii_digit());
        digits_alone
            .then(|| digits.parse().ok())
            .flatten()
            .ok_or_else(wrong)
    };
    if let Some((units, second)) = value.split_once('/') {
        let second = u32::try_from(whole(second)?).map_err(|_| wrong())?;
        if second == 0 {
            return Err(wrong());
        }
        return Ok((whole(units)?, second));
    }
    let Some((seconds, decimals)) = value.split_once('.') else {
        return Ok((whole(value)?, 1));
    };
    if decimals.len() > 9 {
        return Err(wrong());
    }
    let second = 10_u32.pow(decimals.len() as u32);
    whole(seconds)?
        .checked_mul(second.into())
        .and_then(|units| units.checked_add(whole(decimals).ok()?))
        .map(|units| (units, second))
        .ok_or_else(wrong)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_time_is_exact() {
        for (value, expected) in [
            ("0", (0, 1)),
            ("12", (12, 1)),
            ("12.5", (125, 10)),
            ("0.040", (40, 1000)),
            ("1.000000001", (1_000_000_001, 1_000_000_000)),
            ("1001/24000", (1001, 24_000)),
            ("18446744073709551615/4294967295", (u64::MAX, u32::MAX)),
        ] {
            assert_eq!(time(value, "--time"), Ok(expected), "{value}");
        }
        for value in [
            "",
            "-1",
            "+1",
            "1e3",
            ".5",
            "1.",
            "1.0000000001",
            "1/0",
            "1/4294967296",
            "1/",
            "/2",
            "1.5/2",
            "18446744073709551615.0",
            "18446744073709551616",
        ] {
            let error = time(value, "--time").unwrap_err();
            assert!(error.contains("is not seconds"), "{value}: {error}");
        }
    }
}
