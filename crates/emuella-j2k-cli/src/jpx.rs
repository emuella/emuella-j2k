//! JPX files for `info` and `decode`: reading one, telling which rules it
//! breaks, and the pictures in it.

mod describe;

use emuella_j2k_core::{
    DecodeOptions, Image, J2kError, JpxDeparture, JpxFile, JpxFrameLimits, JpxFrames, JpxLimits,
    compose_jpx_thread, read_jpx,
};
use std::io::Write;
use std::path::Path;

pub(crate) use describe::{check as check_description, json, text};

/// The most pictures that `--frame all` writes: a composition can go on without
/// end.
pub(crate) const MAX_FRAMES: usize = 65_536;

/// What `decode` takes from a JPX file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Part {
    Codestream(usize),
    Layer(usize),
    /// Of a presentation thread, one picture, or all of them.
    Frames {
        thread: usize,
        frame: Option<usize>,
    },
}

/// The limits of the library, with another number of boxes when one is given.
pub(crate) fn limits(max_boxes: Option<usize>) -> JpxLimits {
    let limits = JpxLimits::default();
    match max_boxes {
        Some(maximum) => limits.with_max_boxes(maximum),
        None => limits,
    }
}

/// Read a JPX file, and tell on standard error which rules it breaks.
pub(crate) fn read<'a>(
    bytes: &'a [u8],
    limits: &JpxLimits,
    name: &Path,
) -> Result<JpxFile<'a>, String> {
    let file = read_jpx(bytes, limits).map_err(|error| error.to_string())?;
    let mut errors = std::io::stderr().lock();
    for departure in file.departures() {
        // Without a standard error there is nobody to tell.
        let _ = writeln!(
            errors,
            "emuella-j2k: warning: {} {}",
            name.display(),
            breaks(departure)
        );
    }
    Ok(file)
}

/// How a file breaks a rule.
fn breaks(departure: &JpxDeparture) -> String {
    let rule = departure.rule;
    let mut text = format!(
        "breaks {} of ISO/IEC 15444-2: {rule}, at byte {}",
        rule.clause(),
        departure.offset
    );
    if let Some(doubt) = departure.doubt {
        text += &format!("; byte {doubt} leaves its pictures in doubt, so none is given");
    }
    text
}

/// `advice` to add to the refusal of a file that the readers of codestreams and
/// of JP2 and JPH files do not take, when it is a JPX file.
pub(crate) fn hint(bytes: &[u8], advice: &str) -> String {
    match read_jpx(bytes, &JpxLimits::default()) {
        Ok(_) => format!("; {advice}"),
        Err(_) => String::new(),
    }
}

/// The pictures of a presentation thread, within the default limits of each.
pub(crate) fn frames<'f, 'a>(
    file: &'f JpxFile<'a>,
    thread: usize,
    options: &DecodeOptions,
) -> Result<JpxFrames<'f, 'a>, J2kError> {
    compose_jpx_thread(file, thread, options, &JpxFrameLimits::default())
}

/// Picture `index` of a presentation thread. Those before it are made first.
pub(crate) fn frame(
    file: &JpxFile<'_>,
    thread: usize,
    index: usize,
    options: &DecodeOptions,
) -> Result<Image, String> {
    let mut made = 0;
    for frame in frames(file, thread, options).map_err(|error| error.to_string())? {
        let frame = frame.map_err(|error| format!("picture {made}: {error}"))?;
        if made == index {
            return Ok(frame.image);
        }
        made += 1;
    }
    Err(format!(
        "presentation thread {thread} has {made} {}, counted from 0",
        if made == 1 { "picture" } else { "pictures" }
    ))
}
