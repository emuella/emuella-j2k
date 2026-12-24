//! `encode` to a Motion JPEG 2000 file: a track of frames, each written out
//! before the next is read.

use super::{Request, encode_picture, jpx};
use crate::source::{self, Source};
use crate::{output, read_input};
use emuella_j2k_core::{Mj2FieldCoding, Mj2FieldOrder, Mj2WriteOptions, Mj2Writer};
use std::path::Path;

pub(super) const FIELDS: [(&str, Mj2FieldOrder); 3] = [
    ("top-first", Mj2FieldOrder::TopFirst),
    ("bottom-first", Mj2FieldOrder::BottomFirst),
    ("unknown", Mj2FieldOrder::Unknown),
];

/// The options of a command line that are of a movie alone.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Movie {
    /// Frames, in so many seconds.
    pub(super) rate: (u32, u32),
    pub(super) fields: Option<Mj2FieldOrder>,
}

/// An input: a codestream that is there already, or a picture.
struct Input {
    /// Empty when it is a picture.
    codestream: Vec<u8>,
    source: Source,
}

impl Input {
    fn read(path: &Path, request: &Request) -> Result<Self, String> {
        let bytes = read_input(path)?;
        if jpx::is_codestream(&bytes) {
            return Ok(Self {
                codestream: bytes,
                source: Source::unknown(),
            });
        }
        let source = source::read(bytes, &request.read)
            .map_err(|error| format!("cannot read {}: {error}", path.display()))?;
        Ok(Self {
            codestream: Vec::new(),
            source,
        })
    }

    fn is_picture(&self) -> bool {
        self.codestream.is_empty()
    }

    /// How many channels it has, of the file at `path`.
    fn channels(&self, path: &Path) -> Result<usize, String> {
        let components = match self.is_picture() {
            true => self.source.planes.len(),
            false => jpx::Shape::of(path, &self.codestream)?.components.into(),
        };
        Ok(self.source.channels(components))
    }
}

impl Movie {
    /// Write the movie of a request. `inputs` are all of the files that it
    /// reads.
    pub(super) fn write(&self, request: &Request, inputs: &[&Path]) -> Result<(), String> {
        let failed = |error: String| format!("cannot write {}: {error}", request.output.display());
        let comments = request.stream.read_files()?;
        let extensions = request.part2.read()?;
        let read = request.file.read_files()?;
        let described = || read.iter().map(Vec::as_slice);
        let (path, rest) = request.inputs.split_first().ok_or("there is no picture")?;
        // The first frame is kept, since it describes the track.
        let first = Input::read(path, request)?;
        let description = request
            .file
            .describe(&first.source, described())
            .map_err(failed)?;
        // Every other frame has as many, or is refused.
        description
            .check_channels(first.channels(path)?)
            .map_err(|error| failed(format!("{} {error}", path.display())))?;
        let (timescale, duration) = self.rate;
        let mut options = description.track(timescale);
        if let Some(order) = self.fields {
            options = options.with_fields(Mj2FieldCoding::TwoFields(order));
        }

        // What each call appends is written out before the next.
        let mut made = Vec::new();
        let mut writer = Mj2Writer::new(&mut made, &Mj2WriteOptions::new(timescale))
            .map_err(|error| failed(error.to_string()))?;
        let track = writer
            .add_video_track(&options)
            .map_err(|error| failed(error.to_string()))?;
        let add = |writer: &mut Mj2Writer<'_>, made: &mut Vec<u8>, input: &Input, path: &Path| {
            let cannot = |error: String| format!("cannot add {}: {error}", path.display());
            if !input.is_picture() {
                let frame = [input.codestream.as_slice()];
                return writer
                    .write_frame(made, track, &frame, duration)
                    .map_err(|error| cannot(error.to_string()));
            }
            let own = request.file.describe(&input.source, described());
            if !own.map_err(cannot)?.is_like(&description) {
                return Err(cannot(
                    "its colours, palette or channels are not those of the first frame, which a movie has once"
                        .to_owned(),
                ));
            }
            encode_picture(
                request,
                std::slice::from_ref(&input.source),
                request.file.rgb(input.source.kind),
                &comments,
                &extensions,
                |image, options, markers, control| {
                    writer.encode_frame(made, track, image, options, markers, control, duration)
                },
            )
            .map_err(cannot)
        };

        let mut files = output::Files::new(inputs, request.force);
        files.add(&request.output, |out| {
            let mut flush = |made: &mut Vec<u8>| {
                let written = out.write_all(made).map_err(|error| error.to_string());
                made.clear();
                written
            };
            add(&mut writer, &mut made, &first, path)?;
            flush(&mut made)?;
            let mut encoded = first.is_picture();
            for path in rest {
                let input = Input::read(path, request)?;
                add(&mut writer, &mut made, &input, path)?;
                flush(&mut made)?;
                encoded |= input.is_picture();
            }
            if !encoded {
                request.check_kept()?;
            }
            writer
                .finish(&mut made)
                .map_err(|error| error.to_string())?;
            flush(&mut made)
        })?;
        files.finish()
    }
}
