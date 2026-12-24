//! The pictures that the compositing layers of a JPX file make together, one
//! at a time, by the instructions of its Composition box and of its Compositing
//! Layer Extensions boxes.
//!
//! Clauses are of ISO/IEC 15444-2:2021 (retrieval revision
//! `cfb91bb6371f797e23b4a589faa555746fef4be6`), with PDF pages. `docs/jpx.md`
//! has the contract, and each reading chosen where the text is unclear.

use super::layer::{admit_options, render_layer};
use super::map_error;
use crate::*;
use alloc::collections::{BTreeMap, BTreeSet};
use alloc::format;
use container::jpx::{JpxComposition, JpxInstruction};

#[cfg(test)]
mod tests;

/// Red, green, blue and opacity.
const CHANNELS: usize = 4;
const OPACITY: usize = CHANNELS - 1;

/// What one picture of [`compose_jpx`] may take, beside the
/// [`DecodeLimits`] of the decode. An instruction can repeat without end, and
/// use a layer any number of times.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct JpxFrameLimits {
    /// The most instructions that are executed for one picture, those that show
    /// nothing included. Defaults to 65536.
    pub max_frame_instructions: u64,
    /// The most samples that are worked on for one picture: for each layer that
    /// is decoded for it, those of its codestreams' components and of its
    /// channels, with a sample for each byte of its codestreams and ICC
    /// profiles, for each of its channels and for each of its colour
    /// specifications; for each instruction, those that it draws; and for each
    /// picture that is left out before it, those of a picture. Defaults to 2^30.
    pub max_frame_samples: u64,
    /// The most samples of layers that are held at a time because a later
    /// instruction has them again. Defaults to 2^28.
    pub max_held_samples: u64,
}

impl JpxFrameLimits {
    /// Returns these limits with `max_frame_instructions` replaced.
    #[must_use]
    pub const fn with_max_frame_instructions(mut self, maximum: u64) -> Self {
        self.max_frame_instructions = maximum;
        self
    }

    /// Returns these limits with `max_frame_samples` replaced.
    #[must_use]
    pub const fn with_max_frame_samples(mut self, maximum: u64) -> Self {
        self.max_frame_samples = maximum;
        self
    }

    /// Returns these limits with `max_held_samples` replaced.
    #[must_use]
    pub const fn with_max_held_samples(mut self, maximum: u64) -> Self {
        self.max_held_samples = maximum;
        self
    }
}

impl Default for JpxFrameLimits {
    fn default() -> Self {
        Self {
            max_frame_instructions: 1 << 16,
            max_frame_samples: 1 << 30,
            max_held_samples: 1 << 28,
        }
    }
}

/// A picture of a composition, and how long it is to be shown.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct JpxFrame {
    /// The whole picture, in [`ColorModel::Rgba`].
    pub image: Image,
    /// The milliseconds until the next picture, or `None` to wait for the user.
    /// It is 0 for a last picture that the file gives no time.
    ///
    /// The picture stays until the next one starts. In a presentation thread
    /// that can be later than this says: see [`Self::start`].
    pub duration: Option<u64>,
    /// The milliseconds from the start of the first picture to that of this
    /// one, or `None` after a picture that waits for the user.
    pub start: Option<u64>,
}

/// The pictures that the Composition box of `file` makes of its compositing
/// layers, in order. Each is rendered when the iterator is asked for it.
///
/// This is the primary presentation. The instructions of Compositing Layer
/// Extensions boxes are not part of it, and [`compose_jpx_thread`] has them.
///
/// The iterator plays the composition once. It is to be repeated
/// [`JpxComposition::repeats`] times: each time is the same again, from another
/// call of this function. A set of instructions can repeat without end, and
/// then so do the pictures, for as long as there are layers for them.
///
/// Each layer is rendered as [`decode_jpx_layer`] does, and is then cropped,
/// turned, scaled and drawn over what is there, by M.11.10.2.1 (pages 210 to
/// 212) and Equation M-1 (page 166). Before the first the picture is
/// transparent, so what no layer covers has an opacity of 0. Scaling takes the
/// nearest sample. Instructions without time between them make one picture.
///
/// Pictures are in [`ColorModel::Rgba`] with opacity that is not premultiplied.
/// Their samples have 8 bits, or 16 when the file states a component or a
/// palette column of more than 8. Every sample is rounded to that, as the layer
/// is drawn and again when it is mixed.
///
/// Of `options`, the mode must be [`DecodeMode::Rendered`] with every component
/// and quality layer. [`DecodeLimits::max_output_samples`] bounds the samples
/// of the picture, and what it bounds for each layer. An error ends the
/// iterator.
///
/// ```
/// # use emuella_j2k_core::{
/// #     DecodeOptions, GeneralEncodeComponent, GeneralEncodeImage, GeneralEncodeOptions,
/// #     ImageData, JpxFrameLimits, JpxLimits, compose_jpx, encode_general, read_jpx,
/// # };
/// # let boxed = |kind: &[u8; 4], contents: &[u8]| {
/// #     [&(contents.len() as u32 + 8).to_be_bytes()[..], kind, contents].concat()
/// # };
/// # let grey = |sample: u8| {
/// #     let component = GeneralEncodeComponent::new(8, false, core::slice::from_ref(&sample), 1);
/// #     let image = GeneralEncodeImage::new(1, 1, core::slice::from_ref(&component));
/// #     encode_general(&image, &GeneralEncodeOptions::default()).unwrap()
/// # };
/// # let header = [
/// #     boxed(b"ihdr", &[0, 0, 0, 1, 0, 0, 0, 1, 0, 1, 7, 7, 0, 0]),
/// #     boxed(b"colr", &[1, 0, 1, 0, 0, 0, 17]),
/// # ];
/// # let composition = [
/// #     boxed(b"copt", &[0, 0, 0, 1, 0, 0, 0, 2, 0]),
/// #     boxed(b"inst", &[&[0, 9, 0, 0, 0, 0, 0, 10][..],
/// #         &[0; 8], &[0x80, 0, 0, 5, 0, 0, 0, 0],
/// #         &[0, 0, 0, 1, 0, 0, 0, 0], &[0x80, 0, 0, 2, 0, 0, 0, 0]].concat()),
/// # ];
/// # let file = [
/// #     boxed(b"jP  ", &[13, 10, 0x87, 10]),
/// #     boxed(b"ftyp", b"jpx \0\0\0\x01jpx "),
/// #     boxed(b"rreq", &[1, 0, 0, 0, 0, 0, 0]),
/// #     boxed(b"jp2h", &header.concat()),
/// #     boxed(b"comp", &composition.concat()),
/// #     boxed(b"jp2c", &grey(7)),
/// #     boxed(b"jp2c", &grey(9)),
/// # ]
/// # .concat();
/// // `file` shows a grey sample for 50 ms, and then another beside it.
/// let jpx = read_jpx(&file, &JpxLimits::default())?;
/// let frames = compose_jpx(&jpx, &DecodeOptions::default(), &JpxFrameLimits::default())?;
/// let frames = frames.collect::<Result<Vec<_>, _>>()?;
/// assert_eq!(frames[0].duration, Some(50));
/// let (grey, opacity) = (vec![7, 0], vec![255, 0]);
/// let planes = vec![grey.clone(), grey.clone(), grey, opacity];
/// assert_eq!(frames[0].image.data, ImageData::Planes(planes));
/// assert_eq!((frames.len(), frames[1].duration), (2, Some(20)));
/// # Ok::<(), emuella_j2k_core::J2kError>(())
/// ```
///
/// # Errors
/// - [`J2kError::InvalidParameter`] when the file has no Composition box.
/// - [`J2kError::Unsupported`], naming the rule, for a file that breaks one of
///   [`JpxRule`] in a way that leaves a picture in doubt
///   ([`JpxDeparture::doubt`]), while [`JpxFile::departures`] lists every rule
///   that the file breaks; for instructions of which [`JpxInstructionSet::reserved`] has
///   something to say; and for options that ask for less than a whole layer.
/// - [`J2kError::LimitExceeded`] when the picture has more samples than the
///   limits admit.
///
/// The iterator gives:
///
/// - the errors of [`decode_jpx_layer`];
/// - [`J2kError::Unsupported`] for a layer in CMYK, which has no place in a
///   picture of red, green and blue, and when two layers are to be used again by
///   one instruction;
/// - [`J2kError::InvalidInput`] for a crop that is not within its layer; and
/// - [`J2kError::LimitExceeded`], naming the field of [`JpxFrameLimits`], before
///   a picture takes more instructions or work than that admits, or once one more
///   layer would be held than it does.
pub fn compose_jpx<'f, 'a>(
    file: &'f JpxFile<'a>,
    options: &DecodeOptions,
    limits: &JpxFrameLimits,
) -> Result<JpxFrames<'f, 'a>> {
    compose_jpx_thread(file, 0, options, limits)
}

/// The pictures of presentation thread `thread` of `file`: those of
/// [`compose_jpx`], and then those that each Compositing Layer Extensions box
/// adds to that thread (M.11.21, pages 222 to 224).
///
/// Thread 0 is the primary presentation alone, as [`compose_jpx`] gives it. The
/// others are numbered from 1 to [`JpxFile::presentation_threads`]. A box adds
/// its compositing group of the thread's number, or its last group with
/// instructions when it has fewer. A box without instructions adds nothing.
///
/// Each group starts over what the Composition box leaves, and no group sees
/// what another has drawn. It starts at the time that its box states, which
/// [`JpxFrame::start`] gives. By then the pictures before it have ended: one
/// that would last longer is shorter, and one that would start then or later is
/// left out. A picture that ends earlier stays until then.
///
/// # Errors
/// Those of [`compose_jpx`], and [`J2kError::InvalidParameter`] when the file
/// has no thread of this number. The iterator gives the same errors too, and
/// [`J2kError::InvalidInput`] when a group does not make as many pictures as its
/// box states. A Composition box whose instructions do not end leaves nothing to
/// start over, and ends in [`J2kError::LimitExceeded`].
pub fn compose_jpx_thread<'f, 'a>(
    file: &'f JpxFile<'a>,
    thread: usize,
    options: &DecodeOptions,
    limits: &JpxFrameLimits,
) -> Result<JpxFrames<'f, 'a>> {
    let Admitted {
        composition,
        stages,
        samples,
        format,
        restores,
    } = admit(file, thread, options)?;
    // The last stage can have the canvas itself.
    let shared = stages.len() > 2;
    let state = State {
        thread,
        options: options.clone(),
        limits: *limits,
        format,
        stage: 0,
        finished: false,
        now: Some(0),
        made: 0,
        canvas: transparent(samples)?,
        background: restores.then(|| transparent(samples)).transpose()?,
        primary: shared.then(|| transparent(samples)).transpose()?,
        drawn: false,
        restore: false,
        walk: Walk::default(),
        held: BTreeMap::new(),
        held_samples: 0,
        ended: false,
    };
    Ok(JpxFrames {
        file,
        composition,
        stages,
        state,
    })
}

/// What a file has for the pictures of one of its threads, once they are not
/// refused.
struct Admitted<'f, 'a> {
    composition: &'f JpxComposition<'a>,
    stages: Vec<Stage<'f, 'a>>,
    /// Of a picture.
    samples: usize,
    format: SampleFormat,
    /// Whether any picture leaves the background as it was. Only then is a copy
    /// of it needed.
    restores: bool,
}

fn admit<'f, 'a>(
    file: &'f JpxFile<'a>,
    thread: usize,
    options: &DecodeOptions,
) -> Result<Admitted<'f, 'a>> {
    let Some(composition) = &file.composition else {
        return Err(J2kError::InvalidParameter {
            parameter: "file",
            message: "the file has no Composition box",
        });
    };
    container::jpx::admit_samples(file).map_err(map_error)?;
    if thread > file.presentation_threads() {
        return Err(J2kError::InvalidParameter {
            parameter: "thread",
            message: "the file has no presentation thread of this number",
        });
    }
    let stages = stages(file, composition, thread);
    let mut sets = stages.iter().flat_map(|stage| stage.sets);
    if let Some(reserved) = sets.clone().find_map(JpxInstructionSet::reserved) {
        return Err(unsupported(UnsupportedFeature::ContainerBox, reserved));
    }
    let samples = u64::from(composition.width)
        .saturating_mul(composition.height.into())
        .saturating_mul(CHANNELS as u64);
    check_output_sample_limit(Some(samples), admit_options(options)?)?;
    let samples = usize::try_from(samples).map_err(|_| sample_size_overflow())?;
    let restores = sets.any(|set| {
        let mut instructions = set.instructions();
        instructions.any(|one| !one.persist && one.life != Some(0))
    });
    Ok(Admitted {
        composition,
        stages,
        samples,
        format: canvas_format(file, thread),
        restores,
    })
}

/// Instructions that follow one another, with layers of their own.
struct Stage<'f, 'a> {
    sets: &'f [JpxInstructionSet<'a>],
    layers: Layers,
    /// Milliseconds from the start of the first picture of all.
    start: u64,
    /// When a later stage starts, the first of them.
    end: Option<u64>,
    /// The number of pictures, when it is stated.
    frames: Option<u32>,
}

/// The layers of a stage: `count` of them that follow one another, and again
/// `stride` after the first of these.
struct Layers {
    first: usize,
    count: usize,
    stride: usize,
    repetitions: u32,
}

impl Layers {
    fn get(&self, position: usize) -> Option<usize> {
        let repetition = position.checked_div(self.count)?;
        (repetition as u64 <= u64::from(self.repetitions).checked_sub(1)?)
            .then(|| self.first + repetition * self.stride + position % self.count)
    }
}

/// The instructions and layers of the Composition box.
fn primary_stage<'f, 'a>(file: &JpxFile<'a>, composition: &'f JpxComposition<'a>) -> Stage<'f, 'a> {
    Stage {
        sets: &composition.instruction_sets,
        layers: Layers {
            first: 0,
            count: file.layers,
            stride: 0,
            repetitions: 1,
        },
        start: 0,
        end: None,
        frames: None,
    }
}

/// Those of `group` of `extension`, when it has any.
fn extension_stage<'f, 'a>(
    extension: &JpxLayerExtension<'a>,
    group: &'f JpxCompositingGroup<'a>,
) -> Option<Stage<'f, 'a>> {
    Some(Stage {
        sets: &group.instruction_sets,
        layers: Layers {
            first: extension.first_layer + group.layer_headers.start,
            count: group.layer_headers.len(),
            stride: extension.layer_headers.len(),
            repetitions: extension.repetitions,
        },
        start: extension.start?.into(),
        end: None,
        frames: extension.frames,
    })
}

/// Give `visit` each instruction of `file` that draws, with the layer that it
/// draws: those of the Composition box, and of each group of each extension,
/// each in the order in which they are executed. False when there are more than
/// `maximum` instructions.
pub(super) fn drawings(
    file: &JpxFile<'_>,
    maximum: u64,
    visit: &mut dyn FnMut(&JpxInstruction, usize),
) -> Result<bool> {
    let Some(composition) = &file.composition else {
        return Ok(true);
    };
    let extensions = file.extensions.iter().flat_map(|extension| {
        let groups = extension.groups.iter();
        groups.filter_map(move |group| extension_stage(extension, group))
    });
    let mut count = 0_u64;
    for stage in core::iter::once(primary_stage(file, composition)).chain(extensions) {
        let mut walk = Walk::default();
        while let Some(step) = walk.next(&stage, &mut || Ok(()))? {
            count += 1;
            if count > maximum {
                return Ok(false);
            }
            if step.instruction.persist || step.instruction.life != Some(0) {
                visit(&step.instruction, step.layer);
            }
        }
    }
    Ok(true)
}

/// The Composition box, and the groups that make `thread`.
fn stages<'f, 'a>(
    file: &'f JpxFile<'a>,
    composition: &'f JpxComposition<'a>,
    thread: usize,
) -> Vec<Stage<'f, 'a>> {
    let mut stages = Vec::from([primary_stage(file, composition)]);
    if thread != 0 {
        stages.extend(file.extensions.iter().filter_map(|extension| {
            let group = thread.min(extension.threads).checked_sub(1)?;
            extension_stage(extension, extension.groups.get(group)?)
        }));
    }
    let mut end = None;
    for stage in stages.iter_mut().rev() {
        stage.end = end;
        end = Some(end.map_or(stage.start, |end: u64| end.min(stage.start)));
    }
    stages
}

fn transparent(samples: usize) -> Result<Vec<u16>> {
    let mut canvas = Vec::new();
    canvas
        .try_reserve_exact(samples)
        .map_err(|_| sample_size_overflow())?;
    canvas.resize(samples, 0);
    Ok(canvas)
}

/// Samples of 8 bits, unless the file states any of more. The headers in
/// extensions count for the threads that they add, and those of the codestreams
/// of a layer at the top level for all.
fn canvas_format(file: &JpxFile<'_>, thread: usize) -> SampleFormat {
    let fine = |format: &JpxSampleFormat| format.bits_per_sample > 8;
    let header = |header: &JpxCodestreamHeader<'_>| {
        let image = header.image.and_then(|image| image.sample_format);
        let components = header.component_formats.iter().flatten();
        let columns = header.palette.iter().flat_map(|palette| &palette.columns);
        image.iter().chain(components).chain(columns).any(fine)
    };
    let extended = if thread == 0 {
        // Each header once, whatever uses it.
        let numbers = (0..file.layers).flat_map(|layer| file.layer_codestreams(layer));
        let places = numbers.filter_map(|number| {
            let after = file
                .extensions
                .partition_point(|one| one.first_codestream <= number);
            let extension = after.checked_sub(1)?;
            let one = &file.extensions[extension];
            let position = number - one.first_codestream;
            Some((
                extension,
                position.checked_rem(one.codestream_headers.len())?,
            ))
        });
        places
            .collect::<BTreeSet<_>>()
            .into_iter()
            .any(|(extension, one)| header(&file.extensions[extension].codestream_headers[one]))
    } else {
        let mut headers = file
            .extensions
            .iter()
            .flat_map(|one| &one.codestream_headers);
        headers.any(header)
    };
    if header(&file.default_codestream_header)
        || file.codestream_headers.iter().any(header)
        || extended
    {
        SampleFormat::U16_LE
    } else {
        SampleFormat::U8
    }
}

/// The pictures of a composition. [`compose_jpx`] and [`compose_jpx_thread`]
/// make it.
pub struct JpxFrames<'f, 'a> {
    file: &'f JpxFile<'a>,
    composition: &'f JpxComposition<'a>,
    /// The Composition box first.
    stages: Vec<Stage<'f, 'a>>,
    state: State,
}

/// How far the pictures are, without what is borrowed from the file.
struct State {
    thread: usize,
    options: DecodeOptions,
    limits: JpxFrameLimits,
    format: SampleFormat,
    stage: usize,
    /// Whether the stage has no more instructions.
    finished: bool,
    /// When the next picture starts, in milliseconds, unless one before it in
    /// the stage waits for the user.
    now: Option<u64>,
    /// The pictures of the stage so far.
    made: u32,
    /// Red, green, blue and opacity of each pixel, not premultiplied.
    canvas: Vec<u16>,
    /// What the canvas was before the last picture, when any needs it.
    background: Option<Vec<u16>>,
    /// What the Composition box leaves, when more than one stage starts from it.
    primary: Option<Vec<u16>>,
    /// Whether the canvas is drawn on since it was as `background` is.
    drawn: bool,
    /// Whether the last picture is not part of the background of the next.
    restore: bool,
    walk: Walk,
    /// Layers that have been decoded and are to be used again.
    held: BTreeMap<usize, Image>,
    held_samples: u64,
    ended: bool,
}

impl core::fmt::Debug for JpxFrames<'_, '_> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("JpxFrames")
            .field("composition", self.composition)
            .field("executed", &self.state.walk.executed)
            .field("ended", &self.state.ended)
            .finish_non_exhaustive()
    }
}

/// The pictures of a composition between two of them, without the file.
///
/// [`JpxFrames`] borrows the [`JpxFile`], which borrows the bytes of the file. A
/// caller that cannot keep a borrow, such as one in another language, keeps this
/// and the bytes. It has the picture so far and the layers that are to be used
/// again, and so as much memory as the iterator has.
///
/// ```
/// # use emuella_j2k_core::{
/// #     DecodeOptions, GeneralEncodeComponent, GeneralEncodeImage, GeneralEncodeOptions,
/// #     JpxFrameLimits, JpxLimits, compose_jpx, encode_general, read_jpx,
/// # };
/// # let boxed = |kind: &[u8; 4], contents: &[u8]| {
/// #     [&(contents.len() as u32 + 8).to_be_bytes()[..], kind, contents].concat()
/// # };
/// # let component = GeneralEncodeComponent::new(8, false, &[7], 1);
/// # let image = GeneralEncodeImage::new(1, 1, core::slice::from_ref(&component));
/// # let grey = encode_general(&image, &GeneralEncodeOptions::default()).unwrap();
/// # let header = [
/// #     boxed(b"ihdr", &[0, 0, 0, 1, 0, 0, 0, 1, 0, 1, 7, 7, 0, 0]),
/// #     boxed(b"colr", &[1, 0, 1, 0, 0, 0, 17]),
/// # ];
/// # let composition = [
/// #     boxed(b"copt", &[0, 0, 0, 1, 0, 0, 0, 2, 0]),
/// #     boxed(b"inst", &[&[0, 9, 0, 0, 0, 0, 0, 10][..],
/// #         &[0; 8], &[0x80, 0, 0, 5, 0, 0, 0, 0],
/// #         &[0, 0, 0, 1, 0, 0, 0, 0], &[0x80, 0, 0, 2, 0, 0, 0, 0]].concat()),
/// # ];
/// # let file = [
/// #     boxed(b"jP  ", &[13, 10, 0x87, 10]),
/// #     boxed(b"ftyp", b"jpx \0\0\0\x01jpx "),
/// #     boxed(b"rreq", &[1, 0, 0, 0, 0, 0, 0]),
/// #     boxed(b"jp2h", &header.concat()),
/// #     boxed(b"comp", &composition.concat()),
/// #     boxed(b"jp2c", &grey),
/// #     boxed(b"jp2c", &grey),
/// # ]
/// # .concat();
/// // `file` shows two pictures, for 50 ms and for 20 ms.
/// let jpx = read_jpx(&file, &JpxLimits::default())?;
/// let frames = compose_jpx(&jpx, &DecodeOptions::default(), &JpxFrameLimits::default())?;
/// let mut paused = frames.pause();
///
/// let mut durations = vec![];
/// loop {
///     let jpx = read_jpx(&file, &JpxLimits::default())?;
///     let mut frames = paused.resume(&jpx)?;
///     let Some(frame) = frames.next() else { break };
///     durations.push(frame?.duration);
///     paused = frames.pause();
/// }
/// assert_eq!(durations, [Some(50), Some(20)]);
/// # Ok::<(), emuella_j2k_core::J2kError>(())
/// ```
pub struct JpxPausedFrames {
    /// Of a picture.
    size: (u32, u32),
    stages: usize,
    /// Of the file.
    codestreams: usize,
    state: State,
}

impl core::fmt::Debug for JpxPausedFrames {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("JpxPausedFrames")
            .field("size", &self.size)
            .field("executed", &self.state.walk.executed)
            .field("ended", &self.state.ended)
            .finish_non_exhaustive()
    }
}

impl JpxPausedFrames {
    /// Go on with the pictures. The next one is that which the iterator would
    /// have given, and an iterator that had ended still has.
    ///
    /// `file` is to be read again from the bytes that it was read from before. The
    /// instructions are looked through again, and nothing is decoded.
    ///
    /// # Errors
    /// Those of [`compose_jpx_thread`] for the file, and
    /// [`J2kError::InvalidParameter`] when its pictures are not of the size,
    /// precision and number of parts of those that were paused. That does not tell
    /// every other file: the pictures of one that is as alike are those of neither.
    pub fn resume<'f, 'a>(self, file: &'f JpxFile<'a>) -> Result<JpxFrames<'f, 'a>> {
        let Self {
            size,
            stages: count,
            codestreams,
            state,
        } = self;
        let Admitted {
            composition,
            stages,
            samples,
            format,
            restores,
        } = admit(file, state.thread, &state.options)?;
        let same = size == (composition.width, composition.height)
            && samples == state.canvas.len()
            && count == stages.len()
            && codestreams == file.codestreams.len()
            && format == state.format
            && restores == state.background.is_some();
        if !same {
            return Err(J2kError::InvalidParameter {
                parameter: "file",
                message: "the file is not the one whose pictures were paused",
            });
        }
        Ok(JpxFrames {
            file,
            composition,
            stages,
            state,
        })
    }
}

/// The next instruction to execute.
#[derive(Default)]
struct Place {
    set: usize,
    /// Of the set, that are done.
    repetitions: u16,
    index: usize,
}

impl Place {
    /// The instruction here, with the tick of its set, and move on.
    fn next(&mut self, sets: &[JpxInstructionSet<'_>]) -> Option<(JpxInstruction, u32)> {
        loop {
            let set = sets.get(self.set)?;
            if let Some(instruction) = set.instruction(self.index) {
                self.index += 1;
                return Some((instruction, set.tick));
            }
            let again = match set.repeats {
                _ if set.is_empty() => false,
                Some(repeats) if self.repetitions >= repeats => false,
                // The count is only for a set that ends.
                Some(_) => {
                    self.repetitions += 1;
                    true
                }
                None => true,
            };
            self.index = 0;
            if !again {
                self.repetitions = 0;
                self.set += 1;
            }
        }
    }
}

/// An instruction to execute.
struct Step {
    instruction: JpxInstruction,
    /// Of its set.
    tick: u32,
    /// The layer that it is of.
    layer: usize,
}

/// The instructions of a stage in turn, each with its layer.
#[derive(Default)]
struct Walk {
    place: Place,
    /// Instructions of the stage so far.
    executed: u64,
    /// The first layer of the stage that no instruction has had.
    next_layer: usize,
    /// The layer that an instruction is to use again, by the number of the
    /// instruction.
    reuses: BTreeMap<u64, usize>,
}

impl Walk {
    /// The next instruction of `stage`, up to the end of the instructions or of
    /// the layers. `charge` is told of each, and can refuse it.
    fn next(
        &mut self,
        stage: &Stage<'_, '_>,
        charge: &mut dyn FnMut() -> Result<()>,
    ) -> Result<Option<Step>> {
        let Some((instruction, tick)) = self.place.next(stage.sets) else {
            return Ok(None);
        };
        charge()?;
        let number = self.executed;
        self.executed += 1;
        let Some(layer) = self.reuses.remove(&number).or_else(|| {
            let layer = self.next_layer;
            self.next_layer += 1;
            stage.layers.get(layer)
        }) else {
            return Ok(None);
        };
        if instruction.next_use != 0 {
            let next = number + u64::from(instruction.next_use);
            if self.reuses.insert(next, layer).is_some() {
                return Err(unsupported(
                    UnsupportedFeature::ContainerBox,
                    "two compositing layers are to be used again by one instruction",
                ));
            }
        }
        Ok(Some(Step {
            instruction,
            tick,
            layer,
        }))
    }
}

/// What is done for one picture.
#[derive(Default)]
struct Work {
    instructions: u64,
    samples: u64,
}

impl Work {
    fn charge(&mut self, samples: u64, limits: &JpxFrameLimits) -> Result<()> {
        self.samples = self.samples.saturating_add(samples);
        within("max_frame_samples", self.samples, limits.max_frame_samples)
    }
}

impl Iterator for JpxFrames<'_, '_> {
    type Item = Result<JpxFrame>;

    fn next(&mut self) -> Option<Self::Item> {
        if self.state.ended {
            return None;
        }
        let frame = self.frame().transpose();
        if !matches!(frame, Some(Ok(_))) {
            self.state.ended = true;
        }
        frame
    }
}

impl core::iter::FusedIterator for JpxFrames<'_, '_> {}

impl JpxFrames<'_, '_> {
    /// Stop here, and let go of the file. [`JpxPausedFrames::resume`] goes on
    /// from the next picture.
    #[must_use]
    pub fn pause(self) -> JpxPausedFrames {
        JpxPausedFrames {
            size: (self.composition.width, self.composition.height),
            stages: self.stages.len(),
            codestreams: self.file.codestreams.len(),
            state: self.state,
        }
    }

    /// The next picture that is shown.
    fn frame(&mut self) -> Result<Option<JpxFrame>> {
        let mut work = Work::default();
        loop {
            let stage = &self.stages[self.state.stage];
            let over = |now: Option<u64>| {
                stage
                    .end
                    .is_some_and(|end| now.is_none_or(|now| now >= end))
            };
            // Later stages start from what the first one leaves, and so it is
            // executed to its end. No other is.
            if self.state.finished || self.state.stage != 0 && over(self.state.now) {
                if !self.next_stage() {
                    self.state.ended = true;
                    return Ok(None);
                }
                continue;
            }
            let (end, frames) = (stage.end, stage.frames);
            let made = self.execute(&mut work)?;
            self.state.made = self.state.made.saturating_add(made.is_some().into());
            if frames.is_some_and(|frames| {
                self.state.made > frames || self.state.finished && self.state.made != frames
            }) {
                return Err(J2kError::InvalidInput {
                    offset: None,
                    message: "a compositing group does not make as many pictures as its \
                              Compositing Layer Extensions box states"
                        .into(),
                });
            }
            let Some(duration) = made else {
                continue;
            };
            let start = self.state.now;
            self.state.now = start
                .zip(duration)
                .map(|(start, duration)| start.saturating_add(duration));
            // A picture ends when a later stage starts.
            let duration = match (start, end) {
                (_, None) => duration,
                (Some(start), Some(end)) if start < end => {
                    Some(duration.map_or(end - start, |duration| duration.min(end - start)))
                }
                _ => {
                    work.charge(self.state.canvas.len() as u64, &self.state.limits)?;
                    continue;
                }
            };
            return self.picture(start, duration).map(Some);
        }
    }

    /// Go on to the next stage, when there is one.
    fn next_stage(&mut self) -> bool {
        let Some(next) = self.stages.get(self.state.stage + 1) else {
            return false;
        };
        self.state.now = Some(next.start);
        if self.state.stage == 0 {
            self.settle();
            if let Some(primary) = &mut self.state.primary {
                primary.copy_from_slice(&self.state.canvas);
            }
        } else if self.state.made != 0
            && let Some(primary) = &self.state.primary
        {
            self.state.canvas.copy_from_slice(primary);
            if let Some(background) = &mut self.state.background {
                background.copy_from_slice(primary);
            }
            (self.state.drawn, self.state.restore) = (false, false);
        }
        self.state.stage += 1;
        self.state.finished = false;
        self.state.made = 0;
        self.state.walk = Walk::default();
        self.state.held.clear();
        self.state.held_samples = 0;
        true
    }

    /// Make the canvas the background of the next picture.
    fn settle(&mut self) {
        if let Some(background) = self.state.background.as_mut().filter(|_| self.state.drawn) {
            if self.state.restore {
                self.state.canvas.copy_from_slice(background);
            } else {
                background.copy_from_slice(&self.state.canvas);
            }
        }
        (self.state.drawn, self.state.restore) = (false, false);
    }

    /// Execute instructions of the stage until one has a life, which is given,
    /// or the end (M.5.3.2, pages 166 and 167).
    fn execute(&mut self, work: &mut Work) -> Result<Option<Option<u64>>> {
        self.settle();
        let maximum = self.state.limits.max_frame_instructions;
        while let Some(step) = self
            .state
            .walk
            .next(&self.stages[self.state.stage], &mut || {
                work.instructions += 1;
                within("max_frame_instructions", work.instructions, maximum)
            })?
        {
            let Step {
                instruction,
                tick,
                layer,
            } = step;
            if instruction.life == Some(0) && !instruction.persist {
                if instruction.next_use == 0 {
                    let held = self.state.held.remove(&layer);
                    self.state.held_samples -= held.as_ref().map_or(0, sample_count);
                }
                continue;
            }
            self.show(layer, &instruction, work)?;
            self.state.drawn = true;
            if instruction.life == Some(0) {
                continue;
            }
            self.state.restore = !instruction.persist;
            return Ok(Some(
                instruction
                    .life
                    .map(|life| u64::from(life) * u64::from(tick)),
            ));
        }
        // The end closes what no instruction has closed.
        self.state.finished = true;
        Ok(self.state.drawn.then_some(Some(0)))
    }

    /// Draw `layer` as `instruction` says.
    fn show(&mut self, layer: usize, instruction: &JpxInstruction, work: &mut Work) -> Result<()> {
        let mut charge = |more: u64| work.charge(more, &self.state.limits);
        let held = self.state.held.remove(&layer);
        self.state.held_samples -= held.as_ref().map_or(0, sample_count);
        let image = match held {
            Some(image) => image,
            None => {
                let options = DecodeOptions {
                    target_layout: ComponentLayout::Planar,
                    ..self.state.options.clone()
                };
                render_layer(self.file, layer, &options, &mut charge)?
            }
        };
        let drawing = Drawing::new(
            &image,
            instruction,
            self.composition,
            layer,
            maximum(self.state.format),
            &mut charge,
        )?;
        if let Some(drawing) = drawing {
            drawing.draw(&mut self.state.canvas, self.composition.width as usize);
        }
        if instruction.next_use != 0 {
            self.state.held_samples += sample_count(&image);
            within(
                "max_held_samples",
                self.state.held_samples,
                self.state.limits.max_held_samples,
            )?;
            self.state.held.insert(layer, image);
        }
        Ok(())
    }

    /// The canvas as an image.
    fn picture(&self, start: Option<u64>, duration: Option<u64>) -> Result<JpxFrame> {
        let bytes = self.state.format.bytes_per_sample();
        let layout = self.state.options.target_layout;
        let info = ImageInfo::new(
            self.composition.width,
            self.composition.height,
            CHANNELS as u16,
            self.state.format,
            ColorModel::Rgba,
            layout,
        )?;
        let stored = |samples: &mut dyn ExactSizeIterator<Item = &u16>| {
            let mut plane = Vec::new();
            plane
                .try_reserve_exact(samples.len() * bytes)
                .map_err(|_| sample_size_overflow())?;
            for sample in samples {
                plane.extend_from_slice(&sample.to_le_bytes()[..bytes]);
            }
            Ok(plane)
        };
        let data = match layout {
            ComponentLayout::Interleaved => {
                ImageData::Interleaved(stored(&mut self.state.canvas.iter())?)
            }
            ComponentLayout::Planar => ImageData::Planes(
                (0..CHANNELS)
                    .map(|channel| {
                        stored(&mut self.state.canvas.iter().skip(channel).step_by(CHANNELS))
                    })
                    .collect::<Result<_>>()?,
            ),
        };
        Ok(JpxFrame {
            image: Image {
                component_info: uniform_component_info(&info, false),
                info,
                data,
            },
            duration,
            start,
        })
    }
}

/// The greatest value of a sample of the canvas.
fn maximum(format: SampleFormat) -> u64 {
    (1 << format.bits_per_sample) - 1
}

fn sample_count(image: &Image) -> u64 {
    let info = &image.info;
    u64::from(info.width) * u64::from(info.height) * u64::from(info.components)
}

/// Refuse `requested` when it is above the field of [`JpxFrameLimits`] of the
/// given name.
fn within(limit: &'static str, requested: u64, maximum: u64) -> Result<()> {
    if requested > maximum {
        return Err(J2kError::LimitExceeded {
            limit,
            requested,
            maximum,
        });
    }
    Ok(())
}

/// What an instruction draws of a layer, in the order of page 212: a part of
/// it, turned and flipped, scaled, and placed.
struct Drawing<'i> {
    /// Of the first pixel in the picture: its column, and its row.
    corner: (usize, usize),
    /// For each column that is in the picture, and then for each row, a number
    /// of samples. The two together are the position in the layer's planes.
    across: Vec<usize>,
    down: Vec<usize>,
    /// Red, green, blue and any opacity.
    channels: Vec<Channel<'i>>,
    premultiplied: bool,
    maximum: u64,
}

impl<'i> Drawing<'i> {
    /// `None` when nothing of `image`, which is of layer `layer`, is in the
    /// picture. `charge` is told of the samples before they are drawn.
    fn new(
        image: &'i Image,
        instruction: &JpxInstruction,
        composition: &JpxComposition<'_>,
        layer: usize,
        maximum: u64,
        charge: &mut dyn FnMut(u64) -> Result<()>,
    ) -> Result<Option<Self>> {
        let ImageData::Planes(planes) = &image.data else {
            return Err(disagreement());
        };
        let planes = match (image.info.color_model, &planes[..]) {
            (ColorModel::Grayscale, [_]) => &[0, 0, 0][..],
            (ColorModel::Rgb, [_, _, _]) => &[0, 1, 2],
            (ColorModel::Rgba | ColorModel::RgbaPremultiplied, [_, _, _, _]) => &[0, 1, 2, 3],
            (ColorModel::Cmyk, _) => {
                return Err(unsupported(
                    UnsupportedFeature::ColorModel,
                    format!(
                        "compositing layer {layer} is in CMYK, which is not composed with the \
                         red, green and blue of a picture"
                    ),
                ));
            }
            _ => return Err(disagreement()),
        }
        .iter()
        .map(|&index| Channel::new(&planes[index], image.component_info[index].sample_format))
        .collect();

        let (columns, rows) = (image.info.width, image.info.height);
        let (left, top, width, height) = match instruction.crop {
            Some(crop) => (crop.x, crop.y, crop.width, crop.height),
            None => (0, 0, columns, rows),
        };
        let inside = |start: u32, size: u32, whole: u32| {
            start.checked_add(size).is_some_and(|end| end <= whole)
        };
        if !inside(left, width, columns) || !inside(top, height, rows) {
            return Err(J2kError::InvalidInput {
                offset: None,
                message: format!(
                    "an instruction crops compositing layer {layer} to an area that is not \
                     within it"
                ),
            });
        }

        let turns = instruction.rotation.quarter_turns;
        let sideways = turns % 2 == 1;
        let turned = if sideways {
            (height, width)
        } else {
            (width, height)
        };
        let size = instruction.size.unwrap_or(turned);
        // Clockwise by one or two quarters, the bottom or the right edge is on
        // the left, and by two or three the bottom or the right one at the top.
        let across = Axis {
            source: turned.0,
            scaled: size.0,
            offset: instruction.offset.0,
            reversed: matches!(turns, 1 | 2) != instruction.rotation.flipped,
        };
        let down = Axis {
            source: turned.1,
            scaled: size.1,
            offset: instruction.offset.1,
            reversed: matches!(turns, 2 | 3),
        };
        let stride = columns as usize;
        let column = |at: u32| left as usize + at as usize;
        let row = |at: u32| (top as usize + at as usize) * stride;
        let across = across.shown(composition.width);
        let down = down.shown(composition.height);
        let pixels = across.len() as u64 * down.len() as u64;
        if pixels == 0 {
            return Ok(None);
        }
        charge(pixels * CHANNELS as u64)?;
        let (across, down): (Vec<_>, Vec<_>) = if sideways {
            (across.map(row).collect(), down.map(column).collect())
        } else {
            (across.map(column).collect(), down.map(row).collect())
        };
        Ok(Some(Self {
            corner: (instruction.offset.0 as usize, instruction.offset.1 as usize),
            across,
            down,
            channels: planes,
            premultiplied: image.info.color_model == ColorModel::RgbaPremultiplied,
            maximum,
        }))
    }

    /// Draw over `canvas`, whose rows have `width` pixels.
    fn draw(&self, canvas: &mut [u16], width: usize) {
        let mut top = [0; CHANNELS];
        top[OPACITY] = self.maximum;
        for (row, down) in (self.corner.1..).zip(&self.down) {
            let start = (row * width + self.corner.0) * CHANNELS;
            let row = &mut canvas[start..][..self.across.len() * CHANNELS];
            for (pixel, across) in row
                .as_chunks_mut::<CHANNELS>()
                .0
                .iter_mut()
                .zip(&self.across)
            {
                for (value, channel) in top.iter_mut().zip(&self.channels) {
                    *value = channel.value(across + down, self.maximum);
                }
                *pixel = over(top, *pixel, self.premultiplied, self.maximum);
            }
        }
    }
}

/// One axis of what an instruction draws.
struct Axis {
    /// Samples of the layer, once it is cropped and turned.
    source: u32,
    /// Samples that they are scaled to.
    scaled: u32,
    /// To the first of these in the picture.
    offset: u32,
    /// Whether the samples of the layer run the other way.
    reversed: bool,
}

impl Axis {
    /// For each sample that is within the `whole` ones of the picture, the
    /// sample of the layer that it shows: the one whose middle is nearest to its
    /// own, and the first of two that are as near. Reversal is before scaling.
    fn shown(self, whole: u32) -> impl ExactSizeIterator<Item = u32> {
        let count = if self.source == 0 {
            0
        } else {
            self.scaled.min(whole.saturating_sub(self.offset))
        };
        (0..count).map(move |at| {
            let middle = (2 * u128::from(at) + 1) * u128::from(self.source);
            let nearest = middle.div_ceil(2 * u128::from(self.scaled)) as u32 - 1;
            if self.reversed {
                self.source - 1 - nearest
            } else {
                nearest
            }
        })
    }
}

/// A plane of a layer.
struct Channel<'i> {
    plane: &'i [u8],
    bytes: usize,
    maximum: u64,
}

impl<'i> Channel<'i> {
    fn new(plane: &'i [u8], format: SampleFormat) -> Self {
        Self {
            plane,
            bytes: format.bytes_per_sample(),
            maximum: maximum(format),
        }
    }

    /// The sample at `at`, on a scale to `maximum`.
    fn value(&self, at: usize, maximum: u64) -> u64 {
        let value = restricted_icc::native_unsigned(&self.plane[at * self.bytes..][..self.bytes]);
        if self.maximum == maximum {
            value
        } else {
            rounded(value * maximum, self.maximum)
        }
    }
}

/// The nearest integer to `value / by`, and the greater of two.
fn rounded(value: u64, by: u64) -> u64 {
    (value + by / 2) / by
}

/// The pixel `top` over `under`, by Equation M-1 (page 166). Samples run to
/// `maximum`, which has 16 bits at most, so that three together have 48.
fn over(
    top: [u64; CHANNELS],
    under: [u16; CHANNELS],
    premultiplied: bool,
    maximum: u64,
) -> [u16; CHANNELS] {
    let opacity = top[OPACITY];
    if opacity == 0 {
        return under;
    }
    if opacity == maximum {
        return top.map(|value| value as u16);
    }
    // The parts of the result that are of each, before they are divided by the
    // opacity that they have together.
    let rest = (maximum - opacity) * u64::from(under[OPACITY]);
    let whole = opacity * maximum + rest;
    let mut mixed = [0; CHANNELS];
    for ((mixed, top), under) in mixed.iter_mut().zip(top).zip(under) {
        let own = if premultiplied {
            // Colour is not more than all of what there is.
            top.min(opacity) * maximum
        } else {
            top * opacity
        };
        *mixed = rounded(own * maximum + rest * u64::from(under), whole) as u16;
    }
    mixed[OPACITY] = rounded(whole, maximum) as u16;
    mixed
}

fn disagreement() -> J2kError {
    J2kError::InternalInvariant {
        message: "a rendered compositing layer is not of its colour model".into(),
    }
}
