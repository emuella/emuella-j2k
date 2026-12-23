//! The pictures that the compositing layers of a JPX file make together, one
//! at a time, by the instructions of its Composition box.
//!
//! Clauses are of ISO/IEC 15444-2:2021 (retrieval revision
//! `cfb91bb6371f797e23b4a589faa555746fef4be6`), with PDF pages. `docs/jpx.md`
//! has the contract, and each reading chosen where the text is unclear.

use super::layer::{admit_options, render_layer};
use super::map_error;
use crate::*;
use alloc::collections::BTreeMap;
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
    /// profiles and for each of its channels in each of its colour
    /// specifications; and for each instruction, those that it draws. Defaults
    /// to 2^30.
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
    pub duration: Option<u64>,
}

/// The pictures that the Composition box of `file` makes of its compositing
/// layers, in order. Each is rendered when the iterator is asked for it.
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
///   [`JpxRule`], and for options that ask for less than a whole layer.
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
    let Some(composition) = &file.composition else {
        return Err(J2kError::InvalidParameter {
            parameter: "file",
            message: "the file has no Composition box",
        });
    };
    container::jpx::admit_samples(file).map_err(map_error)?;
    let samples = u64::from(composition.width)
        .saturating_mul(composition.height.into())
        .saturating_mul(CHANNELS as u64);
    check_output_sample_limit(Some(samples), admit_options(options)?)?;
    let samples = usize::try_from(samples).map_err(|_| sample_size_overflow())?;
    // Only a picture that leaves the background as it was needs a copy of it.
    let restores = composition
        .instruction_sets
        .iter()
        .flat_map(JpxInstructionSet::instructions)
        .any(|one| !one.persist && one.life != Some(0));
    Ok(JpxFrames {
        file,
        composition,
        options: options.clone(),
        limits: *limits,
        format: canvas_format(file),
        canvas: transparent(samples)?,
        background: restores.then(|| transparent(samples)).transpose()?,
        restore: false,
        place: Place::default(),
        executed: 0,
        next_layer: 0,
        reuses: BTreeMap::new(),
        held: BTreeMap::new(),
        held_samples: 0,
        ended: false,
    })
}

fn transparent(samples: usize) -> Result<Vec<u16>> {
    let mut canvas = Vec::new();
    canvas
        .try_reserve_exact(samples)
        .map_err(|_| sample_size_overflow())?;
    canvas.resize(samples, 0);
    Ok(canvas)
}

/// Samples of 8 bits, unless the file states any of more.
fn canvas_format(file: &JpxFile<'_>) -> SampleFormat {
    let fine = |format: &JpxSampleFormat| format.bits_per_sample > 8;
    let header = |header: &JpxCodestreamHeader<'_>| {
        let image = header.image.and_then(|image| image.sample_format);
        let components = header.component_formats.iter().flatten();
        let columns = header.palette.iter().flat_map(|palette| &palette.columns);
        image.iter().chain(components).chain(columns).any(fine)
    };
    if header(&file.default_codestream_header) || file.codestream_headers.iter().any(header) {
        SampleFormat::U16_LE
    } else {
        SampleFormat::U8
    }
}

/// The pictures of a composition. [`compose_jpx`] makes it.
pub struct JpxFrames<'f, 'a> {
    file: &'f JpxFile<'a>,
    composition: &'f JpxComposition<'a>,
    options: DecodeOptions,
    limits: JpxFrameLimits,
    format: SampleFormat,
    /// Red, green, blue and opacity of each pixel, not premultiplied.
    canvas: Vec<u16>,
    /// What the canvas was before the last picture, when any needs it.
    background: Option<Vec<u16>>,
    /// Whether the last picture is not part of the background of the next.
    restore: bool,
    place: Place,
    /// Instructions so far.
    executed: u64,
    /// The first layer that no instruction has had.
    next_layer: usize,
    /// The layer that an instruction is to use again, by the number of the
    /// instruction.
    reuses: BTreeMap<u64, usize>,
    /// Layers that have been decoded and are to be used again.
    held: BTreeMap<usize, Image>,
    held_samples: u64,
    ended: bool,
}

impl core::fmt::Debug for JpxFrames<'_, '_> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("JpxFrames")
            .field("composition", self.composition)
            .field("executed", &self.executed)
            .field("ended", &self.ended)
            .finish_non_exhaustive()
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
    fn next(&mut self, composition: &JpxComposition<'_>) -> Option<(JpxInstruction, u32)> {
        loop {
            let set = composition.instruction_sets.get(self.set)?;
            if let Some(instruction) = set.instruction(self.index) {
                self.index += 1;
                return Some((instruction, set.tick));
            }
            let again = match set.repeats {
                _ if set.is_empty() => false,
                Some(repeats) if self.repetitions == repeats => false,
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

impl Iterator for JpxFrames<'_, '_> {
    type Item = Result<JpxFrame>;

    fn next(&mut self) -> Option<Self::Item> {
        if self.ended {
            return None;
        }
        let frame = self.frame().transpose();
        if !matches!(frame, Some(Ok(_))) {
            self.ended = true;
        }
        frame
    }
}

impl core::iter::FusedIterator for JpxFrames<'_, '_> {}

impl JpxFrames<'_, '_> {
    /// Execute instructions until one has a life, or the end (M.5.3.2, pages
    /// 166 and 167).
    fn frame(&mut self) -> Result<Option<JpxFrame>> {
        if let Some(background) = &mut self.background {
            if self.restore {
                self.canvas.copy_from_slice(background);
            } else {
                background.copy_from_slice(&self.canvas);
            }
        }
        self.restore = false;
        let mut samples = 0;
        let mut drawn = false;
        for executed in 1.. {
            let Some((instruction, tick)) = self.place.next(self.composition) else {
                break;
            };
            within(
                "max_frame_instructions",
                executed,
                self.limits.max_frame_instructions,
            )?;
            let number = self.executed;
            self.executed += 1;
            let Some(layer) = self.reuses.remove(&number).or_else(|| {
                let layer = self.next_layer;
                self.next_layer += 1;
                (layer < self.file.layers).then_some(layer)
            }) else {
                break;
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
            if instruction.life == Some(0) && !instruction.persist {
                if instruction.next_use == 0 {
                    let held = self.held.remove(&layer);
                    self.held_samples -= held.as_ref().map_or(0, sample_count);
                }
                continue;
            }
            self.show(layer, &instruction, &mut samples)?;
            drawn = true;
            if instruction.life == Some(0) {
                continue;
            }
            self.restore = !instruction.persist;
            let duration = instruction
                .life
                .map(|life| u64::from(life) * u64::from(tick));
            return Ok(Some(self.picture(duration)?));
        }
        // The end closes what no instruction has closed.
        self.ended = true;
        drawn.then(|| self.picture(Some(0))).transpose()
    }

    /// Draw `layer` as `instruction` says. `samples` are those worked on for
    /// the picture so far.
    fn show(
        &mut self,
        layer: usize,
        instruction: &JpxInstruction,
        samples: &mut u64,
    ) -> Result<()> {
        let mut charge = |more: u64| {
            *samples = samples.saturating_add(more);
            within("max_frame_samples", *samples, self.limits.max_frame_samples)
        };
        let held = self.held.remove(&layer);
        self.held_samples -= held.as_ref().map_or(0, sample_count);
        let image = match held {
            Some(image) => image,
            None => {
                let options = DecodeOptions {
                    target_layout: ComponentLayout::Planar,
                    ..self.options.clone()
                };
                render_layer(self.file, layer, &options, &mut charge)?
            }
        };
        let drawing = Drawing::new(
            &image,
            instruction,
            self.composition,
            layer,
            maximum(self.format),
            &mut charge,
        )?;
        if let Some(drawing) = drawing {
            drawing.draw(&mut self.canvas, self.composition.width as usize);
        }
        if instruction.next_use != 0 {
            self.held_samples += sample_count(&image);
            within(
                "max_held_samples",
                self.held_samples,
                self.limits.max_held_samples,
            )?;
            self.held.insert(layer, image);
        }
        Ok(())
    }

    /// The canvas as an image.
    fn picture(&self, duration: Option<u64>) -> Result<JpxFrame> {
        let bytes = self.format.bytes_per_sample();
        let layout = self.options.target_layout;
        let info = ImageInfo::new(
            self.composition.width,
            self.composition.height,
            CHANNELS as u16,
            self.format,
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
                ImageData::Interleaved(stored(&mut self.canvas.iter())?)
            }
            ComponentLayout::Planar => ImageData::Planes(
                (0..CHANNELS)
                    .map(|channel| stored(&mut self.canvas.iter().skip(channel).step_by(CHANNELS)))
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
