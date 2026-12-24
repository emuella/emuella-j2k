//! What is written through the ABI is what the facade writes, and a call that
//! fails says whether the file can go on.

use super::*;
use crate::encode::tests::{
    Pieces, Refusal, cancel, component, control, file, image, options, take_error, take_piece,
};
use crate::tests::{Mj2AudioStep, Mj2Film, Mj2Place, Mj2Step, Mj2Still, Mj2VideoStep};
use crate::tests::{grey_icc_profile, jpx_hex, jpx_image_answer, mj2_films};
use emuella_j2k::{
    FileChannelAssociation, FileChannelSource, FileColor, J2kError, Mj2Movie, ResolutionInfo,
};
use static_assertions::assert_impl_all;
use std::sync::Barrier;
use std::sync::mpsc;

assert_impl_all!(Mj2WriterState: Send, Sync);

const BUSY: &str = "another call is writing with this mj2_writer";
const BROKEN: &str =
    "the file is incomplete since an earlier call failed, and nothing can be added";

/// A handle, which any thread can use, and the writer that its calls have.
struct Writing {
    handle: *mut EmuellaJ2kMj2Writer,
    pieces: Pieces,
    max_piece_bytes: usize,
}

impl Drop for Writing {
    fn drop(&mut self) {
        // SAFETY: Every call on the handle has returned.
        unsafe { emuella_j2k_mj2_writer_destroy(self.handle) };
    }
}

fn outcome(
    export: impl FnOnce(*mut *mut EmuellaJ2kError) -> EmuellaJ2kStatus,
) -> Result<(), Refusal> {
    let mut error = ptr::dangling_mut();
    let status = export(&mut error);
    if status == EMUELLA_J2K_STATUS_OK {
        assert!(error.is_null());
        return Ok(());
    }
    let refusal = take_error(error);
    assert_eq!(refusal.0, status);
    Err(refusal)
}

fn writer_of(pieces: &mut Pieces, max_piece_bytes: usize) -> EmuellaJ2kWriterV0 {
    EmuellaJ2kWriterV0 {
        struct_size: size_of::<EmuellaJ2kWriterV0>(),
        abi_version: EMUELLA_J2K_ABI_VERSION,
        reserved: 0,
        context: ptr::from_mut(pieces).cast(),
        write: Some(take_piece),
        max_piece_bytes,
    }
}

const fn matrix_of(one: Mj2Matrix) -> EmuellaJ2kMj2MatrixV0 {
    EmuellaJ2kMj2MatrixV0 {
        a: one.a,
        b: one.b,
        c: one.c,
        d: one.d,
        tx: one.tx,
        ty: one.ty,
    }
}

fn write_options(film: &Mj2Film) -> EmuellaJ2kMj2WriteOptionsV0 {
    EmuellaJ2kMj2WriteOptionsV0 {
        struct_size: size_of::<EmuellaJ2kMj2WriteOptionsV0>(),
        abi_version: EMUELLA_J2K_ABI_VERSION,
        reserved: 0,
        creation_time: film.creation_time,
        timescale: film.timescale,
        matrix: film.matrix.map(matrix_of).unwrap_or_default(),
        volume: film.volume.unwrap_or(0),
        has_matrix: film.matrix.is_some().into(),
        has_volume: film.volume.is_some().into(),
    }
}

fn place(one: &Mj2Place) -> EmuellaJ2kMj2TrackOptionsV0 {
    EmuellaJ2kMj2TrackOptionsV0 {
        struct_size: size_of::<EmuellaJ2kMj2TrackOptionsV0>(),
        abi_version: EMUELLA_J2K_ABI_VERSION,
        reserved: 0,
        alternate_group: one.alternate_group,
        // Saying nothing is saying that the language is not stated.
        language: if &one.language == b"und" {
            [0; 3]
        } else {
            one.language
        },
        disabled: (!one.enabled).into(),
        not_in_movie: (!one.in_movie).into(),
        reserved_byte: 0,
    }
}

/// A track of frames that says no more than it has to.
fn video(file: &EmuellaJ2kFileOptionsV0) -> EmuellaJ2kMj2VideoOptionsV0 {
    EmuellaJ2kMj2VideoOptionsV0 {
        struct_size: size_of::<EmuellaJ2kMj2VideoOptionsV0>(),
        abi_version: EMUELLA_J2K_ABI_VERSION,
        reserved: 0,
        file,
        track: ptr::null(),
        timescale: 25_000,
        horizontal_spacing: 0,
        vertical_spacing: 0,
        display_width: 0,
        display_height: 0,
        clean_aperture: EmuellaJ2kMj2CleanApertureV0::default(),
        matrix: EmuellaJ2kMj2MatrixV0::default(),
        graphics_mode: 0,
        opcolor: [0; 3],
        layer: 0,
        fields: EMUELLA_J2K_MJ2_FIELDS_WHOLE,
        original_format: EMUELLA_J2K_MJ2_ORIGINAL_NOT_STATED,
        has_graphics_mode: 0,
        has_pixel_aspect_ratio: 0,
        has_clean_aperture: 0,
        has_display_size: 0,
        has_matrix: 0,
        reserved_bytes: [0; 11],
    }
}

fn audio() -> EmuellaJ2kMj2AudioOptionsV0 {
    EmuellaJ2kMj2AudioOptionsV0 {
        struct_size: size_of::<EmuellaJ2kMj2AudioOptionsV0>(),
        abi_version: EMUELLA_J2K_ABI_VERSION,
        reserved: 0,
        track: ptr::null(),
        sample_rate: 8000,
        channels: 1,
        bits_per_sample: 8,
        balance: 0,
        volume: 0,
        format: EMUELLA_J2K_MJ2_FORMAT_OFFSET_BINARY,
        has_volume: 0,
        reserved_bytes: [0; 2],
    }
}

fn grid(one: emuella_j2k::GridResolution) -> EmuellaJ2kGridResolutionV0 {
    EmuellaJ2kGridResolutionV0 {
        vertical_numerator: one.vertical_numerator,
        vertical_denominator: one.vertical_denominator,
        horizontal_numerator: one.horizontal_numerator,
        horizontal_denominator: one.horizontal_denominator,
        vertical_exponent: one.vertical_exponent,
        horizontal_exponent: one.horizontal_exponent,
        reserved_bytes: [0; 6],
    }
}

/// Call `operation` with the structures that say what a step says.
fn with_video<R>(
    step: &Mj2VideoStep,
    operation: impl FnOnce(&EmuellaJ2kMj2VideoOptionsV0) -> R,
) -> R {
    let (color, profile): (_, &[u8]) = match step.file.color {
        FileColor::Grayscale => (EMUELLA_J2K_FILE_COLOR_GRAYSCALE, &[]),
        FileColor::Srgb => (EMUELLA_J2K_FILE_COLOR_SRGB, &[]),
        FileColor::Sycc => (EMUELLA_J2K_FILE_COLOR_SYCC, &[]),
        FileColor::RestrictedIccProfile(profile) => {
            (EMUELLA_J2K_FILE_COLOR_RESTRICTED_ICC, profile)
        }
        _ => unreachable!(),
    };
    let mut file = file(EMUELLA_J2K_FORMAT_JP2, color);
    if !profile.is_empty() {
        (file.icc_profile, file.icc_profile_bytes) = (profile.as_ptr(), profile.len());
    }
    let channels = step.file.channels.iter();
    let channels: Vec<_> = channels
        .map(|one| EmuellaJ2kFileChannelDefinitionV0 {
            channel: one.channel,
            kind: if one.kind == emuella_j2k::FileChannelKind::Color {
                EMUELLA_J2K_CHANNEL_KIND_COLOR
            } else {
                EMUELLA_J2K_CHANNEL_KIND_OPACITY
            },
            association: match one.association {
                FileChannelAssociation::Color(color) => color,
                _ => EMUELLA_J2K_CHANNEL_ASSOCIATION_IMAGE,
            },
        })
        .collect();
    if !channels.is_empty() {
        (file.channels, file.channel_count) = (channels.as_ptr(), channels.len() as _);
    }
    let columns = [EmuellaJ2kSampleFormatV0 {
        bits_per_sample: 8,
        is_signed: 0,
    }; 3];
    let palette = step.file.palette.map(|palette| {
        assert_eq!(palette.columns, [emuella_j2k::SampleFormat::U8; 3]);
        let sources = palette.mapping.iter();
        let sources = sources.map(|one| {
            let FileChannelSource::Palette { component, column } = *one else {
                unreachable!()
            };
            EmuellaJ2kFileChannelSourceV0 {
                component,
                column: column.into(),
                kind: EMUELLA_J2K_CHANNEL_SOURCE_PALETTE,
                reserved_byte: 0,
            }
        });
        let sources: Vec<_> = sources.collect();
        let raw = EmuellaJ2kFilePaletteV0 {
            struct_size: size_of::<EmuellaJ2kFilePaletteV0>(),
            abi_version: EMUELLA_J2K_ABI_VERSION,
            reserved: 0,
            columns: columns.as_ptr(),
            values: palette.values.as_ptr(),
            channels: sources.as_ptr(),
            value_count: palette.values.len() as _,
            column_count: 3,
            channel_count: sources.len() as _,
            reserved_word: 0,
        };
        (raw, sources)
    });
    if let Some((palette, _)) = &palette {
        file.palette = palette;
    }
    if let Some(ResolutionInfo {
        capture,
        default_display,
        ..
    }) = step.file.resolution
    {
        file.has_capture_resolution = capture.is_some().into();
        file.capture = capture.map_or(file.capture, grid);
        file.has_display_resolution = default_display.is_some().into();
        file.display = default_display.map_or(file.display, grid);
    }
    let track = place(&step.place);
    let mut raw = video(&file);
    raw.track = &track;
    raw.timescale = step.timescale;
    raw.layer = step.layer;
    raw.fields = match step.fields {
        Mj2FieldCoding::Whole => EMUELLA_J2K_MJ2_FIELDS_WHOLE,
        Mj2FieldCoding::TwoFields(Mj2FieldOrder::Unknown) => EMUELLA_J2K_MJ2_FIELDS_UNKNOWN_ORDER,
        Mj2FieldCoding::TwoFields(Mj2FieldOrder::TopFirst) => EMUELLA_J2K_MJ2_FIELDS_TOP_FIRST,
        _ => EMUELLA_J2K_MJ2_FIELDS_BOTTOM_FIRST,
    };
    raw.original_format = match step.original_format {
        None => EMUELLA_J2K_MJ2_ORIGINAL_NOT_STATED,
        Some(Mj2OriginalFormat::Whole) => EMUELLA_J2K_MJ2_ORIGINAL_WHOLE,
        Some(Mj2OriginalFormat::TwoFields(Mj2OriginalFieldOrder::Unknown)) => {
            EMUELLA_J2K_MJ2_ORIGINAL_UNKNOWN_ORDER
        }
        Some(Mj2OriginalFormat::TwoFields(Mj2OriginalFieldOrder::TopEarlier)) => {
            EMUELLA_J2K_MJ2_ORIGINAL_TOP_EARLIER
        }
        _ => EMUELLA_J2K_MJ2_ORIGINAL_TOP_LATER,
    };
    if let Some((mode, opcolor)) = step.graphics_mode {
        (raw.has_graphics_mode, raw.graphics_mode, raw.opcolor) = (1, mode.code(), opcolor);
    }
    if let Some((horizontal, vertical)) = step.pixel_aspect_ratio {
        raw.has_pixel_aspect_ratio = 1;
        (raw.horizontal_spacing, raw.vertical_spacing) = (horizontal, vertical);
    }
    if let Some(one) = step.clean_aperture {
        raw.has_clean_aperture = 1;
        raw.clean_aperture = EmuellaJ2kMj2CleanApertureV0 {
            width_numerator: one.width[0],
            width_denominator: one.width[1],
            height_numerator: one.height[0],
            height_denominator: one.height[1],
            horizontal_offset_numerator: one.horizontal_offset.0,
            horizontal_offset_denominator: one.horizontal_offset.1,
            vertical_offset_numerator: one.vertical_offset.0,
            vertical_offset_denominator: one.vertical_offset.1,
        };
    }
    if let Some((width, height)) = step.display_size {
        raw.has_display_size = 1;
        (raw.display_width, raw.display_height) = (width, height);
    }
    if let Some(matrix) = step.matrix {
        (raw.has_matrix, raw.matrix) = (1, matrix_of(matrix));
    }
    operation(&raw)
}

fn edit_of(one: &Mj2Edit) -> EmuellaJ2kMj2EditV0 {
    let (kind, media_time) = match one.content {
        Mj2EditContent::Media(time) => (EMUELLA_J2K_MJ2_EDIT_MEDIA, time),
        Mj2EditContent::Dwell(time) => (EMUELLA_J2K_MJ2_EDIT_DWELL, time),
        _ => (EMUELLA_J2K_MJ2_EDIT_EMPTY, 0),
    };
    EmuellaJ2kMj2EditV0 {
        duration: one.duration,
        media_time,
        kind,
        reserved_bytes: [0; 7],
    }
}

impl Writing {
    fn start(
        options: &EmuellaJ2kMj2WriteOptionsV0,
        mut pieces: Pieces,
        max_piece_bytes: usize,
    ) -> Result<Self, Refusal> {
        let writer = writer_of(&mut pieces, max_piece_bytes);
        let mut handle = ptr::dangling_mut();
        // SAFETY: The structures and the context are live for the call.
        let created = outcome(|error| unsafe {
            emuella_j2k_mj2_writer_create(&writer, options, &mut handle, error)
        });
        assert_eq!(created.is_ok(), !handle.is_null());
        created.map(|()| Self {
            handle,
            pieces,
            max_piece_bytes,
        })
    }

    fn new(max_piece_bytes: usize) -> Self {
        let film = &mj2_films(&grey_icc_profile())[0];
        Self::start(&write_options(film), Pieces::default(), max_piece_bytes).unwrap()
    }

    /// One with a track of grey frames.
    fn with_track() -> Self {
        let mut writing = Self::new(0);
        let grey = file(EMUELLA_J2K_FORMAT_JP2, EMUELLA_J2K_FILE_COLOR_GRAYSCALE);
        assert_eq!(writing.add_video(&video(&grey)), Ok(1));
        writing
    }

    /// Call an export that takes the writer.
    fn call(
        &mut self,
        export: impl FnOnce(
            *const EmuellaJ2kMj2Writer,
            *const EmuellaJ2kWriterV0,
            *mut *mut EmuellaJ2kError,
        ) -> EmuellaJ2kStatus,
    ) -> Result<(), Refusal> {
        let writer = writer_of(&mut self.pieces, self.max_piece_bytes);
        outcome(|error| export(self.handle, &writer, error))
    }

    fn add_video(&mut self, options: *const EmuellaJ2kMj2VideoOptionsV0) -> Result<u32, Refusal> {
        let mut track = 77;
        // SAFETY: The handle and what the options name are live for the call.
        let added = outcome(|error| unsafe {
            emuella_j2k_mj2_writer_add_video_track(self.handle, options, &mut track, error)
        });
        assert_eq!(added.is_ok(), track != 0);
        added.map(|()| track)
    }

    fn add_audio(&mut self, options: *const EmuellaJ2kMj2AudioOptionsV0) -> Result<u32, Refusal> {
        let mut track = 77;
        // SAFETY: As in `add_video`.
        let added = outcome(|error| unsafe {
            emuella_j2k_mj2_writer_add_audio_track(self.handle, options, &mut track, error)
        });
        assert_eq!(added.is_ok(), track != 0);
        added.map(|()| track)
    }

    fn frame(&mut self, track: u32, streams: &[&[u8]], duration: u32) -> Result<(), Refusal> {
        let raw: Vec<_> = streams
            .iter()
            .map(|one| EmuellaJ2kMj2CodestreamV0 {
                data: one.as_ptr(),
                data_bytes: one.len(),
            })
            .collect();
        // SAFETY: The handle, writer and codestreams are live for the call.
        self.call(|handle, writer, error| unsafe {
            emuella_j2k_mj2_writer_write_frame(
                handle,
                writer,
                track,
                raw.as_ptr(),
                raw.len(),
                duration,
                error,
            )
        })
    }

    fn encode(
        &mut self,
        track: u32,
        picture: &Mj2Still,
        duration: u32,
        cancel: *const EmuellaJ2kCancel,
    ) -> Result<(), Refusal> {
        let components = picture.planes.iter().map(|(across, down, samples)| {
            let stride = picture.width.div_ceil((*across).into()) as usize;
            EmuellaJ2kEncodeComponentV0 {
                horizontal_separation: *across,
                vertical_separation: *down,
                ..component(samples, stride, 8)
            }
        });
        let components: Vec<_> = components.collect();
        let image = image(picture.width, picture.height, &components);
        let coding = one_level();
        let options = EmuellaJ2kEncodeOptionsV0 {
            coding: &coding,
            ..options()
        };
        let control = control();
        let none = ptr::null();
        // SAFETY: The handle, the writer and what the image names are live for the call.
        self.call(|handle, writer, error| unsafe {
            emuella_j2k_mj2_writer_encode_frame(
                handle, writer, track, &image, &options, none, &control, cancel, duration, error,
            )
        })
    }

    fn sound(&mut self, track: u32, samples: &[u8]) -> Result<(), Refusal> {
        // SAFETY: The handle, writer and samples are live for the call.
        self.call(|handle, writer, error| unsafe {
            let (data, length) = (samples.as_ptr(), samples.len());
            emuella_j2k_mj2_writer_write_audio(handle, writer, track, data, length, error)
        })
    }

    fn edits(&mut self, track: u32, edits: &[EmuellaJ2kMj2EditV0]) -> Result<(), Refusal> {
        // SAFETY: The handle and edits are live for the call.
        outcome(|error| unsafe {
            let (data, count) = (edits.as_ptr(), edits.len());
            emuella_j2k_mj2_writer_set_edits(self.handle, track, data, count, error)
        })
    }

    fn finish(&mut self) -> Result<(), Refusal> {
        // SAFETY: The handle and writer are live for the call.
        self.call(|handle, writer, error| unsafe {
            emuella_j2k_mj2_writer_finish(handle, writer, error)
        })
    }

    fn step(&mut self, step: &Mj2Step) -> Result<(), Refusal> {
        match step {
            Mj2Step::Video(step) => with_video(step, |options| self.add_video(options)).map(|_| ()),
            Mj2Step::Audio(step) => self.add_audio_step(step).map(|_| ()),
            Mj2Step::Frame {
                track,
                codestreams,
                duration,
            } => {
                let streams: Vec<_> = codestreams.iter().map(Vec::as_slice).collect();
                self.frame(*track, &streams, *duration)
            }
            Mj2Step::Encode {
                track,
                picture,
                duration,
            } => self.encode(*track, picture, *duration, ptr::null()),
            Mj2Step::Sound { track, samples } => self.sound(*track, samples),
            Mj2Step::Edits { track, edits } => {
                let edits: Vec<_> = edits.iter().map(edit_of).collect();
                self.edits(*track, &edits)
            }
        }
    }

    fn add_audio_step(&mut self, step: &Mj2AudioStep) -> Result<u32, Refusal> {
        let track = place(&step.place);
        self.add_audio(&EmuellaJ2kMj2AudioOptionsV0 {
            track: &track,
            sample_rate: step.sample_rate,
            channels: step.channels,
            bits_per_sample: step.bits_per_sample,
            balance: step.balance,
            volume: step.volume.unwrap_or(0),
            format: match step.encoding {
                Mj2AudioEncoding::OffsetBinary => EMUELLA_J2K_MJ2_FORMAT_OFFSET_BINARY,
                _ => EMUELLA_J2K_MJ2_FORMAT_TWOS_COMPLEMENT,
            },
            has_volume: step.volume.is_some().into(),
            ..audio()
        })
    }

    /// What was written, whose pieces follow each other and have no more bytes
    /// than was asked for.
    fn bytes(&self) -> Vec<u8> {
        let mut bytes = Vec::new();
        for (offset, piece) in &self.pieces.taken {
            assert_eq!(*offset, bytes.len() as u64);
            assert!(!piece.is_empty());
            assert!(self.max_piece_bytes == 0 || piece.len() <= self.max_piece_bytes);
            bytes.extend(piece);
        }
        bytes
    }
}

/// The coding that the films ask for.
fn one_level() -> EmuellaJ2kEncodeCodingV0 {
    EmuellaJ2kEncodeCodingV0 {
        struct_size: size_of::<EmuellaJ2kEncodeCodingV0>(),
        abi_version: EMUELLA_J2K_ABI_VERSION,
        reserved: 0,
        decomposition_levels: 1,
        code_block_width_exponent: 6,
        code_block_height_exponent: 6,
        code_block_style: 0,
        block_coder: 0,
        ht_passes: 0,
        precinct_count: 0,
        precincts: ptr::null(),
    }
}

/// The refusal of a facade call, as the ABI gives it.
fn facade_refusal<T: std::fmt::Debug>(result: Result<T, J2kError>) -> Refusal {
    let failure = AbiFailure::from(result.unwrap_err());
    (failure.status, failure.feature, failure.message)
}

fn grey(number: u32) -> Vec<u8> {
    Mj2Still::new(7, 5, &[(1, 1)], number).encode()
}

fn invalid(message: &str) -> Refusal {
    (EMUELLA_J2K_STATUS_INVALID_ARGUMENT, 0, message.into())
}

#[test]
fn a_film_is_what_the_facade_writes() {
    for film in mj2_films(&grey_icc_profile()) {
        let expected = film.write().unwrap();
        for max_piece_bytes in [0, 1, 7, 64, usize::MAX] {
            let options = write_options(&film);
            let mut writing = Writing::start(&options, Pieces::default(), max_piece_bytes).unwrap();
            for step in &film.steps {
                // What each call adds is there when it returns, and options add none.
                let before = writing.bytes().len();
                writing.step(step).unwrap();
                let added = writing.bytes().len() > before;
                let has_media = matches!(
                    step,
                    Mj2Step::Frame { .. } | Mj2Step::Encode { .. } | Mj2Step::Sound { .. }
                );
                assert_eq!(added, has_media);
            }
            writing.finish().unwrap();
            assert!(
                writing.bytes() == expected,
                "{} {max_piece_bytes}",
                film.name
            );
            let again = writing.finish().unwrap_err();
            assert_eq!(again.0, EMUELLA_J2K_STATUS_INVALID_ARGUMENT);
            assert_eq!(writing.bytes().len(), expected.len());
        }
    }
}

/// Every value that the ABI has for a field and mode, and HT frames.
#[test]
fn every_choice_reaches_the_facade() {
    let film = &mj2_films(&grey_icc_profile())[0];
    let Mj2Step::Video(plain) = &film.steps[0] else {
        unreachable!()
    };
    let orders = [
        Mj2FieldCoding::Whole,
        Mj2FieldCoding::TwoFields(Mj2FieldOrder::Unknown),
        Mj2FieldCoding::TwoFields(Mj2FieldOrder::TopFirst),
        Mj2FieldCoding::TwoFields(Mj2FieldOrder::BottomFirst),
    ];
    let originals = [
        None,
        Some(Mj2OriginalFormat::Whole),
        Some(Mj2OriginalFormat::TwoFields(Mj2OriginalFieldOrder::Unknown)),
        Some(Mj2OriginalFormat::TwoFields(
            Mj2OriginalFieldOrder::TopEarlier,
        )),
        Some(Mj2OriginalFormat::TwoFields(
            Mj2OriginalFieldOrder::TopLater,
        )),
    ];
    let modes = [
        None,
        Some((Mj2GraphicsMode::Copy, [0; 3])),
        Some((Mj2GraphicsMode::Transparent, [1, 2, 3])),
        Some((Mj2GraphicsMode::Alpha, [0; 3])),
        Some((Mj2GraphicsMode::PremultipliedBlackAlpha, [0; 3])),
        Some((Mj2GraphicsMode::ComponentAlpha, [0; 3])),
        Some((Mj2GraphicsMode::Other(9), [0; 3])),
        Some((Mj2GraphicsMode::Copy, [9, 0, 0])),
    ];
    let still = Mj2Still::new(7, 5, &[(1, 1)], 1);
    let halves = [0, 1].map(|first| still.field(first).encode());
    let mut outcomes = [0; 2];
    for fields in orders {
        for original_format in originals {
            for graphics_mode in modes {
                let step = Mj2VideoStep {
                    fields,
                    original_format,
                    graphics_mode,
                    ..(**plain).clone()
                };
                let codestreams = match fields {
                    Mj2FieldCoding::Whole => vec![grey(1)],
                    Mj2FieldCoding::TwoFields(Mj2FieldOrder::BottomFirst) => {
                        vec![halves[1].clone(), halves[0].clone()]
                    }
                    _ => halves.to_vec(),
                };
                let film = Mj2Film {
                    steps: vec![
                        Mj2Step::Video(step.into()),
                        Mj2Step::Frame {
                            track: 1,
                            codestreams,
                            duration: 5,
                        },
                    ],
                    name: "",
                    timescale: 1000,
                    creation_time: 0,
                    matrix: None,
                    volume: None,
                };
                let mut writing = Writing::new(0);
                let mut steps = film.steps.iter();
                let written = steps.try_for_each(|step| writing.step(step));
                let written = written.and_then(|()| writing.finish());
                match film.write() {
                    Ok(expected) => {
                        outcomes[0] += 1;
                        assert_eq!(written, Ok(()));
                        assert!(writing.bytes() == expected);
                    }
                    Err(error) => {
                        outcomes[1] += 1;
                        assert_eq!(written, Err(facade_refusal::<()>(Err(error))));
                    }
                }
            }
        }
    }
    assert!(outcomes.iter().all(|&count| count >= 40), "{outcomes:?}");
}

#[test]
fn high_throughput_frames_are_what_the_facade_writes() {
    let picture = Mj2Still::new(7, 5, &[(1, 1)], 3);
    let mut writing = Writing::with_track();
    let samples = component(&picture.planes[0].2, 7, 8);
    let image = image(7, 5, std::slice::from_ref(&samples));
    let coding = EmuellaJ2kEncodeCodingV0 {
        block_coder: 1,
        ..one_level()
    };
    let options = EmuellaJ2kEncodeOptionsV0 {
        coding: &coding,
        ..options()
    };
    // SAFETY: The handle, the writer and what the image names are live for the call.
    let encoded = writing.call(|handle, writer, error| unsafe {
        emuella_j2k_mj2_writer_encode_frame(
            handle,
            writer,
            1,
            &image,
            &options,
            ptr::null(),
            ptr::null(),
            ptr::null(),
            8,
            error,
        )
    });
    encoded.unwrap();
    writing.finish().unwrap();
    let bytes = writing.bytes();
    let movie = Mj2Movie::read(&bytes).unwrap();
    let frame = movie.tracks[0].frame(0).unwrap().unwrap();
    let planar = DecodeOptions::default().with_target_layout(ComponentLayout::Planar);
    let decoded = jpx_image_answer(&frame.decode(emuella_j2k::Mj2Picture::Frame, &planar));
    let samples = jpx_hex(&picture.planes[0].2);
    assert!(decoded.starts_with("image ") && decoded.contains(&samples));
    let coder = emuella_j2k::GeneralEncodeBlockCoder::HighThroughput(
        emuella_j2k::GeneralEncodeHtPasses::Cleanup,
    );
    let components = picture.components();
    let expected = emuella_j2k::encode_general(
        &emuella_j2k::GeneralEncodeImage::new(7, 5, &components),
        &Mj2Still::options().with_block_coder(coder),
    );
    let expected = expected.unwrap();
    assert!(bytes.windows(expected.len()).any(|one| one == expected));
}

/// Nothing that a refused call would have written is there, and the file is
/// afterwards what it would have been without the call.
#[test]
fn a_refused_call_leaves_the_file_as_it_was() {
    let film = &mj2_films(&grey_icc_profile())[0];
    let expected = film.write().unwrap();
    let mut writing = Writing::new(5);
    let still = grey(1);
    let small = Mj2Still::new(6, 5, &[(1, 1)], 1);
    let edit = |duration, kind, media_time| EmuellaJ2kMj2EditV0 {
        duration,
        media_time,
        kind,
        reserved_bytes: [0; 7],
    };
    for step in &film.steps {
        writing.step(step).unwrap();
        let before = writing.bytes();
        let refusals = [
            writing.frame(0, &[&still], 1),
            writing.frame(2, &[&still], 1),
            writing.frame(1, &[&still], 0),
            writing.frame(1, &[], 1),
            writing.frame(1, &[&still, &still], 1),
            writing.frame(1, &[&[]], 1),
            writing.frame(1, &[&still[..20]], 1),
            writing.frame(1, &[&[&still[..], b"\0"].concat()], 1),
            writing.encode(7, &small, 1, ptr::null()),
            writing.sound(1, &[1]),
            writing.sound(3, &[1]),
            writing.edits(2, &[]),
        ];
        for refusal in refusals {
            let (status, _, message) = refusal.unwrap_err();
            assert!(
                [
                    EMUELLA_J2K_STATUS_INVALID_ARGUMENT,
                    EMUELLA_J2K_STATUS_INVALID_INPUT
                ]
                .contains(&status),
                "{message}"
            );
        }
        assert!(writing.bytes() == before);
    }
    // The size of all frames is that of the first.
    writing.encode(1, &small, 1, ptr::null()).unwrap_err();
    // An end that is refused can be put right.
    for wrong in [
        edit(0, EMUELLA_J2K_MJ2_EDIT_MEDIA, 0),
        edit(5, EMUELLA_J2K_MJ2_EDIT_MEDIA, 2500),
        edit(5, EMUELLA_J2K_MJ2_EDIT_EMPTY, 0),
    ] {
        let before = writing.bytes();
        writing.edits(1, &[wrong]).unwrap();
        let (status, ..) = writing.finish().unwrap_err();
        assert_eq!(status, EMUELLA_J2K_STATUS_INVALID_ARGUMENT);
        assert!(writing.bytes() == before);
    }
    writing.edits(1, &[]).unwrap();
    writing.finish().unwrap();
    assert!(writing.bytes() == expected);
}

#[test]
fn options_are_validated() {
    let grey = file(EMUELLA_J2K_FORMAT_JP2, EMUELLA_J2K_FILE_COLOR_GRAYSCALE);
    let place = place(&Mj2Place {
        enabled: true,
        in_movie: true,
        alternate_group: 0,
        language: *b"und",
    });
    let mut writing = Writing::new(0);
    macro_rules! refused {
        ($add:ident, $text:literal, $base:expr, {$($field:ident: $value:expr),+}) => {{
            let mut wrong = $base;
            $(wrong.$field = $value;)+
            let (status, _, message) = writing.$add(&wrong).unwrap_err();
            assert_eq!(status, EMUELLA_J2K_STATUS_INVALID_ARGUMENT, "{message}");
            assert!(message.contains($text), "{message}");
        }};
    }
    let plain = video(&grey);
    refused!(add_video, "smaller", plain, { struct_size: 8 });
    refused!(add_video, "ABI version", plain, { abi_version: 9 });
    refused!(add_video, "reserved", plain, { reserved: 1 });
    refused!(add_video, "reserved", plain, { reserved_bytes: [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1] });
    refused!(add_video, "file must be non-null", plain, { file: ptr::null() });
    refused!(add_video, "timescale", plain, { timescale: 0 });
    refused!(add_video, "fields", plain, { fields: 4 });
    refused!(add_video, "original_format", plain, { original_format: 5 });
    refused!(add_video, "has_graphics_mode", plain, { has_graphics_mode: 2 });
    refused!(add_video, "has_graphics_mode", plain, { graphics_mode: 1 });
    refused!(add_video, "has_graphics_mode", plain, { opcolor: [0, 0, 1] });
    refused!(add_video, "has_pixel_aspect_ratio", plain, { vertical_spacing: 1 });
    refused!(add_video, "has_clean_aperture", plain, { has_clean_aperture: 255 });
    refused!(add_video, "has_clean_aperture", plain, {
        clean_aperture: EmuellaJ2kMj2CleanApertureV0 {
            vertical_offset_denominator: 1,
            ..Default::default()
        }
    });
    refused!(add_video, "clean_aperture", plain, { has_clean_aperture: 1 });
    refused!(add_video, "has_display_size", plain, { display_width: 1 << 16 });
    refused!(add_video, "has_matrix", plain, {
        matrix: EmuellaJ2kMj2MatrixV0 { a: 1, ..Default::default() }
    });
    for wrong in [
        file(EMUELLA_J2K_FORMAT_JPH, EMUELLA_J2K_FILE_COLOR_GRAYSCALE),
        EmuellaJ2kFileOptionsV0 { color: 99, ..grey },
        EmuellaJ2kFileOptionsV0 {
            struct_size: 8,
            ..grey
        },
    ] {
        refused!(add_video, "", plain, { file: &wrong });
    }
    let metadata = EmuellaJ2kFileMetadataV0 {
        data: ptr::null(),
        data_bytes: 0,
        ids: ptr::null(),
        id_count: 0,
        kind: EMUELLA_J2K_METADATA_XML,
        reserved_bytes: [0; 3],
    };
    let wrong = EmuellaJ2kFileOptionsV0 {
        metadata: &metadata,
        metadata_count: 1,
        ..grey
    };
    refused!(add_video, "without a header or metadata", plain, { file: &wrong });
    for wrong in [
        EmuellaJ2kMj2TrackOptionsV0 {
            struct_size: 8,
            ..place
        },
        EmuellaJ2kMj2TrackOptionsV0 {
            reserved_byte: 1,
            ..place
        },
        EmuellaJ2kMj2TrackOptionsV0 {
            disabled: 2,
            ..place
        },
        EmuellaJ2kMj2TrackOptionsV0 {
            not_in_movie: 2,
            ..place
        },
        EmuellaJ2kMj2TrackOptionsV0 {
            language: *b"ENG",
            ..place
        },
        EmuellaJ2kMj2TrackOptionsV0 {
            language: *b"en\0",
            ..place
        },
    ] {
        refused!(add_video, "", plain, { track: &wrong });
        refused!(add_audio, "", audio(), { track: &wrong });
    }
    refused!(add_audio, "smaller", audio(), { struct_size: 8 });
    refused!(add_audio, "reserved", audio(), { reserved_bytes: [1, 0] });
    refused!(add_audio, "format", audio(), { format: 0 });
    refused!(add_audio, "format", audio(), { format: 3 });
    refused!(add_audio, "channels", audio(), { channels: 0 });
    refused!(add_audio, "sample_rate", audio(), { sample_rate: 0 });
    refused!(add_audio, "balance", audio(), { balance: 0x101 });
    refused!(add_audio, "has_volume", audio(), { volume: 5 });
    refused!(add_audio, "has_volume", audio(), { has_volume: 7 });
    let unsupported = [
        writing.add_audio(&EmuellaJ2kMj2AudioOptionsV0 {
            bits_per_sample: 24,
            ..audio()
        }),
        writing.add_audio(&EmuellaJ2kMj2AudioOptionsV0 {
            sample_rate: 96_000,
            ..audio()
        }),
        writing.add_video(&EmuellaJ2kMj2VideoOptionsV0 {
            has_graphics_mode: 1,
            graphics_mode: 9,
            ..plain
        }),
    ];
    for refusal in unsupported {
        assert_eq!(refusal.unwrap_err().0, EMUELLA_J2K_STATUS_UNSUPPORTED);
    }
    // No refused track has a number.
    assert_eq!(writing.add_video(&plain), Ok(1));
    assert_eq!(writing.add_audio(&audio()), Ok(2));
    let edit = EmuellaJ2kMj2EditV0 {
        duration: 1,
        ..Default::default()
    };
    for (wrong, text) in [
        (EmuellaJ2kMj2EditV0 { kind: 3, ..edit }, "edit kind"),
        (
            EmuellaJ2kMj2EditV0 {
                media_time: 1,
                ..edit
            },
            "media_time",
        ),
        (
            EmuellaJ2kMj2EditV0 {
                reserved_bytes: [0, 0, 0, 0, 0, 0, 1],
                ..edit
            },
            "reserved",
        ),
    ] {
        let (status, _, message) = writing.edits(1, &[edit, wrong]).unwrap_err();
        assert_eq!(status, EMUELLA_J2K_STATUS_INVALID_ARGUMENT);
        assert!(message.contains(text), "{message}");
    }

    let film = &mj2_films(&grey_icc_profile())[0];
    let options = write_options(film);
    let matrix = EmuellaJ2kMj2MatrixV0 {
        ty: 1,
        ..Default::default()
    };
    for (wrong, text) in [
        (
            EmuellaJ2kMj2WriteOptionsV0 {
                struct_size: 8,
                ..options
            },
            "smaller",
        ),
        (
            EmuellaJ2kMj2WriteOptionsV0 {
                reserved: 1,
                ..options
            },
            "reserved",
        ),
        (
            EmuellaJ2kMj2WriteOptionsV0 {
                timescale: 0,
                ..options
            },
            "timescale",
        ),
        (
            EmuellaJ2kMj2WriteOptionsV0 { matrix, ..options },
            "has_matrix",
        ),
        (
            EmuellaJ2kMj2WriteOptionsV0 {
                has_matrix: 2,
                ..options
            },
            "has_matrix",
        ),
        (
            EmuellaJ2kMj2WriteOptionsV0 {
                volume: 1,
                ..options
            },
            "has_volume",
        ),
    ] {
        let refusal = Writing::start(&wrong, Pieces::default(), 0).err().unwrap();
        assert_eq!(refusal.0, EMUELLA_J2K_STATUS_INVALID_ARGUMENT);
        assert!(refusal.2.contains(text), "{}", refusal.2);
    }
}

#[test]
fn pointers_are_validated() {
    let mut writing = Writing::with_track();
    let film = &mj2_films(&grey_icc_profile())[0];
    let options = write_options(film);
    let grey = file(EMUELLA_J2K_FORMAT_JP2, EMUELLA_J2K_FILE_COLOR_GRAYSCALE);
    let (video, audio, still) = (video(&grey), audio(), self::grey(1));
    let codestream = EmuellaJ2kMj2CodestreamV0 {
        data: still.as_ptr(),
        data_bytes: still.len(),
    };
    let none = ptr::null::<u8>;
    let before = writing.bytes();
    let mut pieces = Pieces::default();
    let writer = writer_of(&mut pieces, 0);
    let mute = EmuellaJ2kWriterV0 {
        write: None,
        ..writer
    };
    let mut to = ptr::dangling_mut();
    let mut track = 9;
    let mj2 = writing.handle;
    let gone = ptr::null();
    let cancel: *const EmuellaJ2kCancel = ptr::null();
    let nothing = EmuellaJ2kMj2CodestreamV0 {
        data: ptr::null(),
        data_bytes: 1,
    };
    let long = EmuellaJ2kMj2CodestreamV0 {
        data: still.as_ptr(),
        data_bytes: usize::MAX,
    };
    // SAFETY: Null pointers and lengths that no allocation has are refused before access,
    // and the rest is live for each call.
    let refusals = unsafe {
        [
            outcome(|e| emuella_j2k_mj2_writer_create(ptr::null(), &options, &mut to, e)),
            outcome(|e| emuella_j2k_mj2_writer_create(&mute, &options, &mut to, e)),
            outcome(|e| emuella_j2k_mj2_writer_create(&writer, ptr::null(), &mut to, e)),
            outcome(|e| emuella_j2k_mj2_writer_create(&writer, &options, ptr::null_mut(), e)),
            outcome(|e| emuella_j2k_mj2_writer_add_video_track(gone, &video, &mut track, e)),
            outcome(|e| emuella_j2k_mj2_writer_add_video_track(mj2, ptr::null(), &mut track, e)),
            outcome(|e| emuella_j2k_mj2_writer_add_video_track(mj2, &video, ptr::null_mut(), e)),
            outcome(|e| emuella_j2k_mj2_writer_add_audio_track(gone, &audio, &mut track, e)),
            outcome(|e| emuella_j2k_mj2_writer_add_audio_track(mj2, ptr::null(), &mut track, e)),
            outcome(|e| emuella_j2k_mj2_writer_write_frame(gone, &writer, 1, &codestream, 1, 1, e)),
            outcome(|e| emuella_j2k_mj2_writer_write_frame(mj2, &mute, 1, &codestream, 1, 1, e)),
            outcome(|e| {
                emuella_j2k_mj2_writer_write_frame(mj2, ptr::null(), 1, &codestream, 1, 1, e)
            }),
            outcome(|e| emuella_j2k_mj2_writer_write_frame(mj2, &writer, 1, ptr::null(), 1, 1, e)),
            outcome(|e| emuella_j2k_mj2_writer_write_frame(mj2, &writer, 1, &nothing, 1, 1, e)),
            outcome(|e| emuella_j2k_mj2_writer_write_frame(mj2, &writer, 1, &long, 1, 1, e)),
            outcome(|e| {
                let (image, none) = (ptr::null(), none());
                let (options, markers, control) = (none.cast(), none.cast(), none.cast());
                emuella_j2k_mj2_writer_encode_frame(
                    mj2, &writer, 1, image, options, markers, control, cancel, 1, e,
                )
            }),
            outcome(|e| emuella_j2k_mj2_writer_write_audio(mj2, &writer, 1, none(), 1, e)),
            outcome(|e| emuella_j2k_mj2_writer_set_edits(mj2, 1, ptr::null(), 1, e)),
            outcome(|e| emuella_j2k_mj2_writer_set_edits(gone, 1, ptr::null(), 0, e)),
            outcome(|e| emuella_j2k_mj2_writer_finish(gone, &writer, e)),
            outcome(|e| emuella_j2k_mj2_writer_finish(mj2, ptr::null(), e)),
        ]
    };
    for (index, refusal) in refusals.into_iter().enumerate() {
        let (status, _, message) = refusal.unwrap_err();
        assert_eq!(
            status, EMUELLA_J2K_STATUS_INVALID_ARGUMENT,
            "{index} {message}"
        );
    }
    assert!(to.is_null() && track == 0 && pieces.taken.is_empty());
    assert!(writing.bytes() == before);
    // SAFETY: Null is no handle, and nothing is done with it.
    unsafe { emuella_j2k_mj2_writer_destroy(ptr::null_mut()) };
    writing.frame(1, &[&still], 1).unwrap();
    writing.finish().unwrap();
}

/// A callback that fails at any piece ends the file, and says where.
#[test]
fn a_file_ends_with_a_failure_of_its_writer() {
    let film = &mj2_films(&grey_icc_profile())[0];
    let options = write_options(film);
    let failure = |offset| {
        let message = format!("writer callback returned status 37 at offset {offset}");
        Err((EMUELLA_J2K_STATUS_WRITER_IO, 0, message))
    };
    let refuse = |count| Pieces {
        refusal: Some((count, 37)),
        ..Default::default()
    };
    let start = Writing::start(&options, refuse(1), 9).map(|_| ());
    assert_eq!(start, failure(9));

    let whole = film.write().unwrap().len();
    let pieces = {
        let mut writing = Writing::start(&options, Pieces::default(), 100).unwrap();
        film.steps
            .iter()
            .for_each(|step| writing.step(step).unwrap());
        writing.finish().unwrap();
        writing.pieces.taken.len()
    };
    for count in 1..pieces {
        let mut writing = Writing::start(&options, refuse(count), 100).unwrap();
        let mut steps = film.steps.iter();
        let written = steps.try_for_each(|step| writing.step(step));
        let written = written.and_then(|()| writing.finish());
        let length = writing.bytes().len();
        assert_eq!(written, failure(length));
        assert!(length < whole);
        writing.pieces.refusal = None;
        let broken = Err(invalid(BROKEN));
        for _ in 0..2 {
            assert_eq!(writing.frame(1, &[&grey(1)], 1), broken);
            assert_eq!(writing.sound(1, &[1]), broken);
            assert_eq!(writing.edits(1, &[]), broken);
            assert_eq!(writing.add_audio(&audio()).map(|_| ()), broken);
            assert_eq!(writing.finish(), broken);
        }
        assert_eq!(writing.bytes().len(), length);
    }
}

#[test]
fn a_panic_is_contained_and_ends_the_file() {
    let mut writing = Writing::with_track();
    writing.frame(1, &[&grey(1)], 1).unwrap();
    let before = writing.bytes();
    FORCE_DECODE_PANIC.with(|force| force.set(true));
    let (status, ..) = writing.frame(1, &[&grey(1)], 1).unwrap_err();
    assert_eq!(status, EMUELLA_J2K_STATUS_PANIC);
    assert_eq!(writing.finish(), Err(invalid(BROKEN)));
    assert!(writing.bytes() == before);
}

#[test]
fn an_encode_that_is_cancelled_adds_nothing() {
    let mut writing = Writing::with_track();
    let picture = Mj2Still::new(7, 5, &[(1, 1)], 1);
    let before = writing.bytes();
    let cancel = cancel();
    // SAFETY: The handle is live until it is destroyed below.
    assert_eq!(unsafe { emuella_j2k_cancel_request(cancel) }, 0);
    let (status, ..) = writing.encode(1, &picture, 9, cancel).unwrap_err();
    assert_eq!(status, EMUELLA_J2K_STATUS_CANCELLED);
    assert!(writing.bytes() == before);
    // SAFETY: As above.
    assert_eq!(unsafe { emuella_j2k_cancel_reset(cancel) }, 0);
    writing.encode(1, &picture, 9, cancel).unwrap();
    // SAFETY: No call uses it any more.
    unsafe { emuella_j2k_cancel_destroy(cancel) };
    writing.finish().unwrap();
    let bytes = writing.bytes();
    assert_eq!(
        Mj2Movie::read(&bytes).unwrap().tracks[0].sample_count(),
        Some(1)
    );
}

/// A callback that calls with the handle that it is called for.
struct Again {
    handle: *const EmuellaJ2kMj2Writer,
    refusals: Vec<Refusal>,
    taken: usize,
}

unsafe extern "C" fn call_again(
    context: *mut c_void,
    _offset: u64,
    _bytes: *const u8,
    length: usize,
) -> EmuellaJ2kStatus {
    // SAFETY: The test passes a live `Again` that nothing else uses during the call.
    let again = unsafe { &mut *context.cast::<Again>() };
    again.taken += length;
    let mut track = 0;
    // SAFETY: The handle is live throughout the call that this one is part of.
    let refused = outcome(|error| unsafe {
        emuella_j2k_mj2_writer_add_audio_track(again.handle, &audio(), &mut track, error)
    });
    again.refusals.push(refused.unwrap_err());
    EMUELLA_J2K_STATUS_OK
}

#[test]
fn a_callback_cannot_use_the_handle_of_its_call() {
    let mut writing = Writing::with_track();
    let still = grey(1);
    let codestream = EmuellaJ2kMj2CodestreamV0 {
        data: still.as_ptr(),
        data_bytes: still.len(),
    };
    let mut again = Again {
        handle: writing.handle,
        refusals: Vec::new(),
        taken: 0,
    };
    let writer = EmuellaJ2kWriterV0 {
        context: (&raw mut again).cast(),
        write: Some(call_again),
        ..writer_of(&mut writing.pieces, 50)
    };
    // SAFETY: The handle, the writer, its context and the codestream are live for the call.
    let written = outcome(|error| unsafe {
        emuella_j2k_mj2_writer_write_frame(writing.handle, &writer, 1, &codestream, 1, 3, error)
    });
    written.unwrap();
    assert!(again.refusals.len() > 1);
    assert!(again.refusals.iter().all(|one| *one == invalid(BUSY)));
    // The call went on, and the handle is free again.
    let mut whole = writing.bytes();
    let start = whole.len();
    whole.resize(start + again.taken, 0);
    writing.pieces = Pieces::default();
    writing.finish().unwrap();
    let (offset, _) = writing.pieces.taken[0];
    assert_eq!(offset, whole.len() as u64);
}

/// The context of `wait`: a sender that says that the callback runs, and a
/// receiver that lets it go on.
struct Wait(mpsc::Sender<()>, mpsc::Receiver<()>);

unsafe extern "C" fn wait(
    context: *mut c_void,
    _offset: u64,
    _bytes: *const u8,
    _length: usize,
) -> EmuellaJ2kStatus {
    // SAFETY: The test passes a live `Wait` that nothing else uses during the call.
    let Wait(runs, go_on) = unsafe { &*context.cast::<Wait>() };
    runs.send(()).unwrap();
    go_on.recv().unwrap();
    EMUELLA_J2K_STATUS_OK
}

#[test]
fn another_thread_is_told_that_a_call_is_in_progress() {
    let mut writing = Writing::with_track();
    let handle = writing.handle.expose_provenance();
    let still = grey(1);
    let ((runs, running), (go, go_on)) = (mpsc::channel(), mpsc::channel());
    std::thread::scope(|scope| {
        let first = scope.spawn(move || {
            let mut context = Wait(runs, go_on);
            let writer = EmuellaJ2kWriterV0 {
                context: (&raw mut context).cast(),
                write: Some(wait),
                ..writer_of(&mut Pieces::default(), 0)
            };
            let codestream = EmuellaJ2kMj2CodestreamV0 {
                data: still.as_ptr(),
                data_bytes: still.len(),
            };
            // SAFETY: The handle outlives the scope, and the rest is live for the call.
            outcome(|error| unsafe {
                let handle = ptr::with_exposed_provenance(handle);
                emuella_j2k_mj2_writer_write_frame(handle, &writer, 1, &codestream, 1, 3, error)
            })
        });
        running.recv().unwrap();
        assert_eq!(writing.finish(), Err(invalid(BUSY)));
        assert_eq!(writing.edits(1, &[]), Err(invalid(BUSY)));
        go.send(()).unwrap();
        first.join().unwrap().unwrap();
    });
    writing.finish().unwrap();
}

/// Files are apart from each other, and one can go from thread to thread.
#[test]
fn files_are_written_at_once_and_on_any_thread() {
    let films = mj2_films(&grey_icc_profile());
    let start = Barrier::new(films.len());
    std::thread::scope(|scope| {
        for film in &films {
            let start = &start;
            scope.spawn(move || {
                start.wait();
                let mut writing =
                    Writing::start(&write_options(film), Pieces::default(), 33).unwrap();
                for step in &film.steps {
                    let address = &raw mut writing;
                    let address = address.expose_provenance();
                    std::thread::scope(|scope| {
                        scope.spawn(move || {
                            // SAFETY: This thread alone uses it, until the scope ends.
                            let writing = unsafe {
                                &mut *ptr::with_exposed_provenance_mut::<Writing>(address)
                            };
                            writing.step(step).unwrap();
                        });
                    });
                }
                writing.finish().unwrap();
                assert!(writing.bytes() == film.write().unwrap());
            });
        }
    });
}
