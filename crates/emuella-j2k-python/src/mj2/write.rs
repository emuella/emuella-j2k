//! Writing Motion JPEG 2000 files from Python, a frame at a time.
//!
//! Every operation calls the facade's `Mj2Writer`, which appends the bytes of
//! one call to a buffer. They then go to the file, so nothing that was written
//! is held here.

mod options;
mod output;

use std::sync::{Mutex, MutexGuard, PoisonError};

use emuella_j2k_core::{
    Mj2FieldCoding, Mj2WriteOptions, Mj2Writer as Writer, Result as CodecResult,
};
use pyo3::prelude::*;
use pyo3::pybacked::PyBackedBytes;
use pyo3::types::{PyDict, PyTuple};

use crate::encode::file::FileOptions;
use crate::encode::samples::Picture;
use crate::encode::{CancelFlag, Encoder};
use crate::general::{codec_error, invalid};
use options::{AudioTrack, Matrix, Place, VideoTrack, matrix, read_edit};
use output::Output;

/// A file that can go on.
struct OpenFile {
    file: Writer<'static>,
    output: Output,
    /// Whether the frames of each track have two fields.
    two_fields: Vec<bool>,
    finished: bool,
}

/// What the writer has between two calls, and during one.
enum Slot {
    Open(Box<OpenFile>),
    /// A call has it.
    Taken,
    /// The file did not take all of what a call gave it, or a call panicked.
    Broken,
    Discarded,
}

/// The file for the time of one call. The slot is not locked meanwhile, since a
/// method of a file object runs in the call. Without [`Self::put_back`], as in a
/// panic, the file is broken.
struct Lease<'w> {
    slot: &'w Mutex<Slot>,
    put_back: Option<Box<OpenFile>>,
}

fn lock(slot: &Mutex<Slot>) -> MutexGuard<'_, Slot> {
    // Each value of a slot is whole, also after a panic elsewhere.
    slot.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Drop for Lease<'_> {
    fn drop(&mut self) {
        *lock(self.slot) = self.put_back.take().map_or(Slot::Broken, Slot::Open);
    }
}

fn busy() -> PyErr {
    invalid("another call is writing with this Mj2Writer")
}

/// Writes a Motion JPEG 2000 file, a frame at a time.
///
/// `file` is a path, or a binary file object with `write`. `timescale` is the
/// units per second of the movie's durations. Tracks are added in any order, and
/// what follows is appended to them. `finish` writes the description of it all,
/// without which there is no movie.
///
/// A path gets its file when `finish` returns, in place of any that it had. Until
/// then the frames go to a temporary file beside it, which `discard`, an
/// exception in a `with` block, and the end of an unfinished writer all remove.
/// The writer neither seeks in a file object nor closes it, and what was written
/// to one stays there.
///
/// ```text
/// with emuella_j2k.Mj2Writer("film.mj2", 600) as film:
///     track = film.add_video_track(24, emuella_j2k.FileOptions("srgb"))
///     for picture in pictures:
///         film.encode_frame(track, picture, encoder, 1)
/// ```
///
/// A refused call changes nothing, and the file can go on. When a write fails,
/// it cannot. One thread at a time may call; another one is refused and does not
/// wait.
#[pyclass(frozen, module = "emuella_j2k")]
pub(crate) struct Mj2Writer {
    slot: Mutex<Slot>,
}

impl Mj2Writer {
    fn take(&self) -> PyResult<(Lease<'_>, Box<OpenFile>)> {
        let mut slot = lock(&self.slot);
        match std::mem::replace(&mut *slot, Slot::Taken) {
            Slot::Open(open) => Ok((
                Lease {
                    slot: &self.slot,
                    put_back: None,
                },
                open,
            )),
            Slot::Taken => Err(busy()),
            Slot::Broken => {
                *slot = Slot::Broken;
                Err(invalid(
                    "the file is incomplete since an earlier call failed, and nothing can be added",
                ))
            }
            Slot::Discarded => {
                *slot = Slot::Discarded;
                Err(invalid("the file was discarded, and nothing can be added"))
            }
        }
    }

    /// Call `operation` with the file, which it leaves as it was where it fails,
    /// and write what it appends.
    fn append<T>(
        &self,
        py: Python<'_>,
        operation: impl FnOnce(&mut OpenFile, &mut Vec<u8>) -> PyResult<T>,
    ) -> PyResult<T> {
        let (mut lease, mut open) = self.take()?;
        let mut bytes = Vec::new();
        let result = operation(&mut open, &mut bytes);
        if result.is_ok() {
            open.output.write(py, &bytes)?;
        }
        lease.put_back = Some(open);
        result
    }

    /// [`Self::append`] for a call of the facade that needs no Python object.
    fn append_detached<T: Send>(
        &self,
        py: Python<'_>,
        operation: impl FnOnce(&mut Writer<'static>, &mut Vec<u8>) -> CodecResult<T> + Send,
    ) -> PyResult<T> {
        self.append(py, |open, output| {
            py.detach(|| operation(&mut open.file, output))
                .map_err(|error| codec_error(py, error))
        })
    }

    /// Whether a clean end of a `with` block has a file to finish or to refuse.
    fn is_pending(&self) -> bool {
        match &*lock(&self.slot) {
            Slot::Open(open) => !open.finished,
            Slot::Taken | Slot::Broken => true,
            Slot::Discarded => false,
        }
    }
}

#[pymethods]
impl Mj2Writer {
    /// `creation_time` is in seconds since the start of 1904 in UTC. `matrix`
    /// transforms the whole presentation and `volume` is its preferred volume,
    /// both as `Mj2Movie.info` has them.
    #[new]
    #[pyo3(signature = (file, timescale, *, creation_time=0, matrix=None, volume=None))]
    fn new(
        file: &Bound<'_, PyAny>,
        timescale: u32,
        creation_time: u64,
        matrix: Option<Matrix>,
        volume: Option<i16>,
    ) -> PyResult<Self> {
        let py = file.py();
        let mut options = Mj2WriteOptions::new(timescale).with_creation_time(creation_time);
        if let Some(matrix) = matrix {
            options = options.with_matrix(self::matrix(matrix));
        }
        if let Some(volume) = volume {
            options = options.with_volume(volume);
        }
        let mut bytes = Vec::new();
        let writer = Writer::new(&mut bytes, &options).map_err(|error| codec_error(py, error))?;
        let mut output = Output::open(file)?;
        output.write(py, &bytes)?;
        Ok(Self {
            slot: Mutex::new(Slot::Open(Box::new(OpenFile {
                file: writer,
                output,
                two_fields: Vec::new(),
                finished: false,
            }))),
        })
    }

    /// Add a track of frames and return its number, 1 for the first of the file.
    ///
    /// `timescale` is the units per second of the frames' durations. `file` has
    /// the colour, palette, channels and resolutions of the frames, and is that
    /// of a JP2 file without a header or metadata. The other arguments are what
    /// `Mj2Movie.track` and its `descriptions` say, in the same form, and
    /// `display_size` is their `(width, height)`.
    #[allow(clippy::too_many_arguments)]
    #[pyo3(signature = (timescale, file, *, fields="whole", original_format=None,
        graphics_mode=None, opcolor=None, pixel_aspect_ratio=None, clean_aperture=None,
        display_size=None, matrix=None, layer=0, enabled=true, in_movie=true, alternate_group=0,
        language="und"))]
    fn add_video_track(
        &self,
        py: Python<'_>,
        timescale: u32,
        file: &Bound<'_, FileOptions>,
        fields: &str,
        original_format: Option<&str>,
        graphics_mode: Option<u16>,
        opcolor: Option<(u16, u16, u16)>,
        pixel_aspect_ratio: Option<(u32, u32)>,
        clean_aperture: Option<Bound<'_, PyDict>>,
        display_size: Option<(u32, u32)>,
        matrix: Option<Matrix>,
        layer: i16,
        enabled: bool,
        in_movie: bool,
        alternate_group: i16,
        language: &str,
    ) -> PyResult<u32> {
        let track = VideoTrack {
            timescale,
            fields: options::fields(fields)?,
            original_format: original_format.map(options::original_format).transpose()?,
            graphics_mode: options::graphics_mode(graphics_mode, opcolor)?,
            pixel_aspect_ratio,
            clean_aperture: clean_aperture
                .as_ref()
                .map(options::clean_aperture)
                .transpose()?,
            display_size,
            matrix: matrix.map(self::matrix),
            layer,
            place: Place {
                enabled,
                in_movie,
                alternate_group,
                language,
            }
            .options()?,
        };
        track.with(file.get(), |options| {
            self.append(py, |open, _| {
                let number = open.file.add_video_track_owned(options);
                let number = number.map_err(|error| codec_error(py, error))?;
                open.two_fields.push(track.fields != Mj2FieldCoding::Whole);
                Ok(number)
            })
        })
    }

    /// Add a track of uncompressed audio and return its number.
    ///
    /// `encoding` is `"offset_binary"` or `"twos_complement"`, and
    /// `sample_rate`, in samples per second, is also the track's timescale. The
    /// other arguments are what `Mj2Movie.track` says.
    #[allow(clippy::too_many_arguments)]
    #[pyo3(signature = (encoding, channels, bits_per_sample, sample_rate, *, balance=0,
        volume=None, enabled=true, in_movie=true, alternate_group=0, language="und"))]
    fn add_audio_track(
        &self,
        py: Python<'_>,
        encoding: &str,
        channels: u16,
        bits_per_sample: u16,
        sample_rate: u32,
        balance: i16,
        volume: Option<i16>,
        enabled: bool,
        in_movie: bool,
        alternate_group: i16,
        language: &str,
    ) -> PyResult<u32> {
        let track = AudioTrack {
            encoding: options::encoding(encoding)?,
            channels,
            bits_per_sample,
            sample_rate,
            balance,
            volume,
            place: Place {
                enabled,
                in_movie,
                alternate_group,
                language,
            }
            .options()?,
        };
        self.append(py, |open, _| {
            let number = open.file.add_audio_track(&track.options());
            let number = number.map_err(|error| codec_error(py, error))?;
            open.two_fields.push(false);
            Ok(number)
        })
    }

    /// Append a frame that is encoded, to be shown for `duration` units of the
    /// track's timescale after the last one of its track.
    ///
    /// `codestreams` is the `bytes` of its codestream, or a list or tuple of
    /// those of its two fields, in the order that the track's `fields` states.
    fn write_frame(
        &self,
        py: Python<'_>,
        track: u32,
        codestreams: &Bound<'_, PyAny>,
        duration: u32,
    ) -> PyResult<()> {
        let codestreams: Vec<PyBackedBytes> = match codestreams.extract() {
            Ok(whole) => Vec::from([whole]),
            Err(_) => codestreams.extract()?,
        };
        let codestreams: Vec<&[u8]> = codestreams.iter().map(AsRef::as_ref).collect();
        self.append_detached(py, |file, output| {
            file.write_frame(output, track, &codestreams, duration)
        })
    }

    /// Encode an image with an `Encoder` and append it as `write_frame` does.
    ///
    /// `image` and the arguments after `duration` are those of `Encoder.encode`.
    /// Of a track with two fields, the image is the whole frame, whose lines go
    /// in the two in turn, and the encoder's limits apply to each field.
    #[allow(clippy::too_many_arguments)]
    #[pyo3(signature = (track, image, encoder, duration, *, layout="HWC", precision=None,
        size=None, origin=(0, 0), cancel=None))]
    fn encode_frame(
        &self,
        py: Python<'_>,
        track: u32,
        image: &Bound<'_, PyAny>,
        encoder: &Bound<'_, Encoder>,
        duration: u32,
        layout: &str,
        precision: Option<u8>,
        size: Option<(u32, u32)>,
        origin: (u32, u32),
        cancel: Option<Bound<'_, CancelFlag>>,
    ) -> PyResult<()> {
        let picture = Picture::new(image, layout, precision, size, origin)?;
        let cancel = cancel.as_ref().map(Bound::get);
        let encoder = encoder.get();
        self.append(py, |open, output| {
            // Tracks count from 1. The facade refuses one that is not there.
            let index = (track as usize).wrapping_sub(1);
            let two_fields = open.two_fields.get(index).copied().unwrap_or(false);
            encoder.check(py, &picture, two_fields)?;
            let file = &mut open.file;
            encoder.on_copies(py, &picture, cancel, |image, options, markers, control| {
                file.encode_frame(output, track, image, options, markers, control, duration)
            })
        })
    }

    /// Append `bytes` of audio, one or more whole samples: a value for each
    /// channel in turn, those of 16 bits with the most significant byte first.
    /// The file has a box and an entry in a table for each call, so give many
    /// samples at once.
    fn write_audio(&self, py: Python<'_>, track: u32, samples: PyBackedBytes) -> PyResult<()> {
        self.append_detached(py, |file, output| file.write_audio(output, track, &samples))
    }

    /// Set the edits of a track, which say when its media is shown, in place of
    /// any that it had. They have the form of the `edits` of `Mj2Movie.track`.
    /// `finish` checks them.
    fn set_edits(&self, py: Python<'_>, track: u32, edits: Vec<Bound<'_, PyDict>>) -> PyResult<()> {
        let edits = edits.iter().map(read_edit).collect::<PyResult<Vec<_>>>()?;
        self.append(py, |open, _| {
            open.file
                .set_edits(track, &edits)
                .map_err(|error| codec_error(py, error))
        })
    }

    /// Write the description of the movie, which ends the file, and give a path
    /// its file. Nothing can be added after that.
    ///
    /// Edits and tracks that do not make a movie are refused, and can be put
    /// right.
    fn finish(&self, py: Python<'_>) -> PyResult<()> {
        let (mut lease, mut open) = self.take()?;
        let mut bytes = Vec::new();
        let finished = py
            .detach(|| open.file.finish(&mut bytes))
            .map_err(|error| codec_error(py, error));
        if finished.is_ok() {
            open.output.write(py, &bytes)?;
            open.output.finish(py)?;
            open.finished = true;
        }
        lease.put_back = Some(open);
        finished
    }

    /// Give up an unfinished file, and remove the temporary one of a path. This
    /// does nothing to a file that is finished.
    fn discard(&self) -> PyResult<()> {
        let mut slot = lock(&self.slot);
        let open = match &*slot {
            Slot::Taken => return Err(busy()),
            Slot::Open(open) if open.finished => return Ok(()),
            _ => std::mem::replace(&mut *slot, Slot::Discarded),
        };
        // To let go of a file object may run Python code, so the lock goes
        // first.
        drop(slot);
        drop(open);
        Ok(())
    }

    fn __enter__(this: Py<Self>) -> Py<Self> {
        this
    }

    /// Finish the file, or discard it after an exception.
    #[pyo3(signature = (*exception))]
    fn __exit__(&self, py: Python<'_>, exception: &Bound<'_, PyTuple>) -> PyResult<bool> {
        let clean = exception.get_item(0).is_ok_and(|kind| kind.is_none());
        let finished = if clean && self.is_pending() {
            self.finish(py)
        } else {
            Ok(())
        };
        finished.and(self.discard())?;
        Ok(false)
    }
}
