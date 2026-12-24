//! Writing Motion JPEG 2000 files, one frame or run of audio at a time, to a
//! writer of the caller's. The contract is `docs/c-abi-safety-contract.md`,
//! under "Writing Motion JPEG 2000 files".

use super::*;
use emuella_j2k::{
    FileFormat, Mj2AudioEncoding, Mj2AudioOptions, Mj2CleanAperture, Mj2Edit, Mj2EditContent,
    Mj2FieldCoding, Mj2FieldOrder, Mj2GraphicsMode, Mj2Matrix, Mj2OriginalFieldOrder,
    Mj2OriginalFormat, Mj2PixelAspectRatio, Mj2TrackOptions, Mj2VideoOptions, Mj2WriteOptions,
    Mj2Writer,
};
use std::mem;
use std::sync::PoisonError;

/// A Motion JPEG 2000 file that is being written, owned by the library. It holds
/// where each sample is, and no frame.
pub enum EmuellaJ2kMj2Writer {}

#[repr(C)]
#[derive(Clone, Copy, Default)]
/// What to say of the whole movie.
pub struct EmuellaJ2kMj2WriteOptionsV0 {
    pub struct_size: usize,
    pub abi_version: u32,
    pub reserved: u32,
    /// When the movie and its tracks were made and last changed, in seconds
    /// since the start of 1904 in UTC.
    pub creation_time: u64,
    /// Units per second of movie time, in which edits are measured. Not zero.
    pub timescale: u32,
    /// The transformation of the whole presentation, all zero without
    /// `has_matrix`, which is none.
    pub matrix: EmuellaJ2kMj2MatrixV0,
    /// The preferred volume, an 8.8 fixed-point number, zero without
    /// `has_volume`, which is full.
    pub volume: i16,
    pub has_matrix: u8,
    pub has_volume: u8,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
/// The place of a track in the movie. A null pointer to this structure is as one
/// with every field after `reserved` zero.
pub struct EmuellaJ2kMj2TrackOptionsV0 {
    pub struct_size: usize,
    pub abi_version: u32,
    pub reserved: u32,
    /// Tracks of one non-zero group are alternatives to each other.
    pub alternate_group: i16,
    /// The language of the media, three small letters of ISO 639-2, or all zero
    /// for one that is not stated (`und`).
    pub language: [u8; 3],
    /// One for a track that is to be treated as if it were not there.
    pub disabled: u8,
    /// One for a track that takes no part in the presentation, or in a preview
    /// of it.
    pub not_in_movie: u8,
    pub reserved_byte: u8,
}

#[repr(C)]
#[derive(Clone, Copy)]
/// What to say of a track of frames. The first frame gives the size and the
/// components of all.
pub struct EmuellaJ2kMj2VideoOptionsV0 {
    pub struct_size: usize,
    pub abi_version: u32,
    pub reserved: u32,
    /// The colour, palette, channels and resolution of each frame, as those of a
    /// JP2 file of it. Not null, `format` is `EMUELLA_J2K_FORMAT_JP2`, and there
    /// is no header and no metadata.
    pub file: *const EmuellaJ2kFileOptionsV0,
    /// The place of the track in the movie, or null.
    pub track: *const EmuellaJ2kMj2TrackOptionsV0,
    /// Units per second in which the frames' durations are given. Not zero.
    pub timescale: u32,
    /// The shape of a pixel, both zero without `has_pixel_aspect_ratio`.
    pub horizontal_spacing: u32,
    pub vertical_spacing: u32,
    /// Width and height at which to show the pictures, 16.16 fixed-point
    /// numbers, both zero without `has_display_size`, which is those of a frame.
    pub display_width: u32,
    pub display_height: u32,
    /// The part of the picture to show, all zero without `has_clean_aperture`.
    pub clean_aperture: EmuellaJ2kMj2CleanApertureV0,
    /// The transformation of the pictures, all zero without `has_matrix`, which
    /// is none.
    pub matrix: EmuellaJ2kMj2MatrixV0,
    /// How the pictures combine with those behind them, by its number in ISO/IEC
    /// 15444-3, 4.6. Zero without `has_graphics_mode`, which is the mode that
    /// the opacity among the channels calls for.
    pub graphics_mode: u16,
    /// The red, green and blue that the transparent mode leaves out. Zero for
    /// any other.
    pub opcolor: [u16; 3],
    /// Depth in the composition. Lower numbers are nearer the viewer.
    pub layer: i16,
    /// An `EMUELLA_J2K_MJ2_FIELDS_*` value: whether a frame is one codestream,
    /// or two of its fields.
    pub fields: u8,
    /// An `EMUELLA_J2K_MJ2_ORIGINAL_*` value: how the material was scanned.
    pub original_format: u8,
    pub has_graphics_mode: u8,
    pub has_pixel_aspect_ratio: u8,
    pub has_clean_aperture: u8,
    pub has_display_size: u8,
    pub has_matrix: u8,
    pub reserved_bytes: [u8; 11],
}

#[repr(C)]
#[derive(Clone, Copy)]
/// What to say of a track of uncompressed audio, whose timescale is its rate.
pub struct EmuellaJ2kMj2AudioOptionsV0 {
    pub struct_size: usize,
    pub abi_version: u32,
    pub reserved: u32,
    /// The place of the track in the movie, or null.
    pub track: *const EmuellaJ2kMj2TrackOptionsV0,
    /// Samples a second, from 1 to 65535.
    pub sample_rate: u32,
    /// Channels, whose values follow each other in every sample.
    pub channels: u16,
    /// 8 or 16.
    pub bits_per_sample: u16,
    /// Place in the stereo field, an 8.8 fixed-point number from -1 (left) to 1
    /// (right).
    pub balance: i16,
    /// Relative volume, an 8.8 fixed-point number, zero without `has_volume`,
    /// which is full.
    pub volume: i16,
    /// `EMUELLA_J2K_MJ2_FORMAT_OFFSET_BINARY` or
    /// `EMUELLA_J2K_MJ2_FORMAT_TWOS_COMPLEMENT`.
    pub format: u8,
    pub has_volume: u8,
    pub reserved_bytes: [u8; 2],
}

#[repr(C)]
#[derive(Clone, Copy)]
/// A codestream of a frame to write.
pub struct EmuellaJ2kMj2CodestreamV0 {
    /// One whole Part 1 or HTJ2K codestream, from its SOC marker to its EOC
    /// marker.
    pub data: *const u8,
    pub data_bytes: usize,
}

impl ForeignData for EmuellaJ2kMj2EditV0 {}
impl ForeignData for EmuellaJ2kMj2CodestreamV0 {}

input_structure!(EmuellaJ2kMj2WriteOptionsV0, "mj2_write_options", |_value| {
    true
});
input_structure!(EmuellaJ2kMj2TrackOptionsV0, "mj2_track_options", |value| {
    value.reserved_byte == 0
});
input_structure!(EmuellaJ2kMj2VideoOptionsV0, "mj2_video_options", |value| {
    value.reserved_bytes == [0; 11]
});
input_structure!(EmuellaJ2kMj2AudioOptionsV0, "mj2_audio_options", |value| {
    value.reserved_bytes == [0; 2]
});

/// A file that can go on, and how long it is.
struct OpenFile {
    file: Mj2Writer<'static>,
    length: u64,
}

/// What a handle has between two calls, and during one.
enum Slot {
    Open(Box<OpenFile>),
    /// A call has it.
    Taken,
    /// The caller's writer did not take all of what a call gave it, or a call
    /// panicked.
    Broken,
}

struct Mj2WriterState {
    slot: Mutex<Slot>,
}

/// A file for the time of one call. The slot is not locked meanwhile, since a
/// callback of the caller's runs in the call. Without [`Self::put_back`], as in a
/// panic, the file is broken.
struct Lease<'s> {
    state: &'s Mj2WriterState,
    put_back: Option<Box<OpenFile>>,
}

impl Mj2WriterState {
    fn put(&self, slot: Slot) -> Slot {
        // Each value of a slot is whole, also after a panic elsewhere.
        let mut held = self.slot.lock().unwrap_or_else(PoisonError::into_inner);
        mem::replace(&mut held, slot)
    }

    fn take(&self) -> Result<(Lease<'_>, Box<OpenFile>), AbiFailure> {
        match self.put(Slot::Taken) {
            Slot::Open(open) => {
                let (state, put_back) = (self, None);
                Ok((Lease { state, put_back }, open))
            }
            // Another call has it, and puts something in its place.
            Slot::Taken => Err(AbiFailure::invalid(
                "another call is writing with this mj2_writer",
            )),
            Slot::Broken => {
                self.put(Slot::Broken);
                Err(AbiFailure::invalid(
                    "the file is incomplete since an earlier call failed, and nothing can be added",
                ))
            }
        }
    }
}

impl Lease<'_> {
    /// Call `operation` with the file, which it leaves as it was where it fails,
    /// and pass what it appends to the writer.
    ///
    /// # Safety
    /// The caller supplies null, or a writer structure of the size that its
    /// prefix states, whose callback keeps the documented contract with a
    /// context that is valid for it.
    unsafe fn write(
        self,
        mut open: Box<OpenFile>,
        writer: *const EmuellaJ2kWriterV0,
        operation: impl FnOnce(&mut Mj2Writer<'static>, &mut Vec<u8>) -> Result<(), AbiFailure>,
    ) -> Result<(), AbiFailure> {
        // SAFETY: The caller supplies the writer structure.
        let result = unsafe { checked_writer(writer) }.and_then(|writer| {
            let mut bytes = Vec::new();
            operation(&mut open.file, &mut bytes)?;
            Ok((writer, bytes))
        });
        let (writer, bytes) = match result {
            Ok(given) => given,
            Err(failure) => {
                self.put_back(open);
                return Err(failure);
            }
        };
        // SAFETY: The caller supplies the callback contract and a valid context.
        unsafe { write_pieces(&writer, open.length, &bytes) }?;
        open.length += bytes.len() as u64;
        self.put_back(open);
        Ok(())
    }

    fn put_back(mut self, open: Box<OpenFile>) {
        self.put_back = Some(open);
    }
}

impl Drop for Lease<'_> {
    fn drop(&mut self) {
        self.state
            .put(self.put_back.take().map_or(Slot::Broken, Slot::Open));
    }
}

/// A writer that has a callback.
///
/// # Safety
/// The caller supplies null, or a writer structure of the size that its prefix
/// states.
unsafe fn checked_writer(
    writer: *const EmuellaJ2kWriterV0,
) -> Result<EmuellaJ2kWriterV0, AbiFailure> {
    // SAFETY: The caller supplies the writer structure.
    let writer = unsafe { versioned(writer) }?;
    require(writer.write.is_some(), || {
        "writer callback must be non-null".into()
    })?;
    Ok(writer)
}

/// A value where the caller says that there is one, and zeros where not.
fn given<T: Default + PartialEq>(
    has: u8,
    value: T,
    name: &'static str,
) -> Result<Option<T>, AbiFailure> {
    if flag(has, name)? {
        return Ok(Some(value));
    }
    require(value == T::default(), || {
        format!("a value without its {name} must be zero")
    })?;
    Ok(None)
}

fn read_matrix(
    has_matrix: u8,
    raw: EmuellaJ2kMj2MatrixV0,
) -> Result<Option<Mj2Matrix>, AbiFailure> {
    let matrix = given(has_matrix, raw, "has_matrix")?;
    Ok(matrix.map(|raw| Mj2Matrix::new([raw.a, raw.b, raw.c, raw.d], [raw.tx, raw.ty])))
}

/// # Safety
/// The caller supplies null, or a readable options structure of the size that
/// its prefix states.
unsafe fn track_options(
    options: *const EmuellaJ2kMj2TrackOptionsV0,
) -> Result<Mj2TrackOptions, AbiFailure> {
    // SAFETY: The caller supplies the options structure of a non-null pointer.
    let raw = unsafe { optional(options) }?.unwrap_or_default();
    let mut options = Mj2TrackOptions::new()
        .with_enabled(!flag(raw.disabled, "disabled")?)
        .with_in_movie(!flag(raw.not_in_movie, "not_in_movie")?)
        .with_alternate_group(raw.alternate_group);
    if raw.language != [0; 3] {
        options = options.with_language(raw.language);
    }
    Ok(options)
}

fn read_fields(fields: u8) -> Result<Mj2FieldCoding, AbiFailure> {
    Ok(match fields {
        EMUELLA_J2K_MJ2_FIELDS_WHOLE => Mj2FieldCoding::Whole,
        EMUELLA_J2K_MJ2_FIELDS_UNKNOWN_ORDER => Mj2FieldCoding::TwoFields(Mj2FieldOrder::Unknown),
        EMUELLA_J2K_MJ2_FIELDS_TOP_FIRST => Mj2FieldCoding::TwoFields(Mj2FieldOrder::TopFirst),
        EMUELLA_J2K_MJ2_FIELDS_BOTTOM_FIRST => {
            Mj2FieldCoding::TwoFields(Mj2FieldOrder::BottomFirst)
        }
        _ => return Err(unknown("fields")),
    })
}

fn read_original_format(format: u8) -> Result<Option<Mj2OriginalFormat>, AbiFailure> {
    let two_fields = |order| Some(Mj2OriginalFormat::TwoFields(order));
    Ok(match format {
        EMUELLA_J2K_MJ2_ORIGINAL_NOT_STATED => None,
        EMUELLA_J2K_MJ2_ORIGINAL_WHOLE => Some(Mj2OriginalFormat::Whole),
        EMUELLA_J2K_MJ2_ORIGINAL_UNKNOWN_ORDER => two_fields(Mj2OriginalFieldOrder::Unknown),
        EMUELLA_J2K_MJ2_ORIGINAL_TOP_EARLIER => two_fields(Mj2OriginalFieldOrder::TopEarlier),
        EMUELLA_J2K_MJ2_ORIGINAL_TOP_LATER => two_fields(Mj2OriginalFieldOrder::TopLater),
        _ => return Err(unknown("original_format")),
    })
}

fn read_graphics_mode(code: u16) -> Mj2GraphicsMode {
    [
        Mj2GraphicsMode::Copy,
        Mj2GraphicsMode::Transparent,
        Mj2GraphicsMode::Alpha,
        Mj2GraphicsMode::PremultipliedBlackAlpha,
        Mj2GraphicsMode::ComponentAlpha,
    ]
    .into_iter()
    .find(|mode| mode.code() == code)
    .unwrap_or(Mj2GraphicsMode::Other(code))
}

/// Call `operation` with the facade's options for a track of frames.
///
/// # Safety
/// As [`versioned`], for the options and the structures that they name.
unsafe fn with_video_options<R>(
    options: *const EmuellaJ2kMj2VideoOptionsV0,
    operation: impl FnOnce(&Mj2VideoOptions<'_>) -> Result<R, AbiFailure>,
) -> Result<R, AbiFailure> {
    let call = ForeignCall;
    // SAFETY: The caller supplies the options structure.
    let raw = unsafe { versioned(options) }?;
    // SAFETY: The caller supplies the track structure of a non-null pointer.
    let track = unsafe { track_options(raw.track) }?;
    // SAFETY: The caller supplies the file structure of a non-null pointer.
    let file = unsafe { read_file(&call, raw.file) }?
        .ok_or_else(|| AbiFailure::invalid("file must be non-null"))?;
    let fields = read_fields(raw.fields)?;
    let original_format = read_original_format(raw.original_format)?;
    let mode = given(
        raw.has_graphics_mode,
        (raw.graphics_mode, raw.opcolor),
        "has_graphics_mode",
    )?;
    let ratio = given(
        raw.has_pixel_aspect_ratio,
        (raw.horizontal_spacing, raw.vertical_spacing),
        "has_pixel_aspect_ratio",
    )?;
    let aperture = given(
        raw.has_clean_aperture,
        raw.clean_aperture,
        "has_clean_aperture",
    )?;
    let display_size = given(
        raw.has_display_size,
        (raw.display_width, raw.display_height),
        "has_display_size",
    )?;
    let matrix = read_matrix(raw.has_matrix, raw.matrix)?;
    file.with(|file| {
        require(
            file.format == FileFormat::Jp2 && file.header.is_none() && file.metadata.is_empty(),
            || "file must be of a JP2 file without a header or metadata".into(),
        )?;
        let mut options = Mj2VideoOptions::new(raw.timescale, file.color)
            .with_channels(file.channels)
            .with_fields(fields)
            .with_layer(raw.layer)
            .with_track(track);
        if let Some(palette) = file.palette {
            options = options.with_palette(palette);
        }
        if let Some(resolution) = file.resolution {
            options = options.with_resolution(resolution);
        }
        if let Some(format) = original_format {
            options = options.with_original_format(format);
        }
        if let Some((code, opcolor)) = mode {
            options = options.with_graphics_mode(read_graphics_mode(code), opcolor);
        }
        if let Some((horizontal, vertical)) = ratio {
            options =
                options.with_pixel_aspect_ratio(Mj2PixelAspectRatio::new(horizontal, vertical));
        }
        if let Some(raw) = aperture {
            options = options.with_clean_aperture(Mj2CleanAperture::new(
                [
                    [raw.width_numerator, raw.width_denominator],
                    [raw.height_numerator, raw.height_denominator],
                ],
                [
                    (
                        raw.horizontal_offset_numerator,
                        raw.horizontal_offset_denominator,
                    ),
                    (
                        raw.vertical_offset_numerator,
                        raw.vertical_offset_denominator,
                    ),
                ],
            ));
        }
        if let Some((width, height)) = display_size {
            options = options.with_display_size(width, height);
        }
        if let Some(matrix) = matrix {
            options = options.with_matrix(matrix);
        }
        operation(&options)
    })
}

/// # Safety
/// As [`versioned`], for the options and the track structure that they name.
unsafe fn audio_options(
    options: *const EmuellaJ2kMj2AudioOptionsV0,
) -> Result<Mj2AudioOptions, AbiFailure> {
    // SAFETY: The caller supplies the options structure.
    let raw = unsafe { versioned(options) }?;
    let encoding = match raw.format {
        EMUELLA_J2K_MJ2_FORMAT_OFFSET_BINARY => Mj2AudioEncoding::OffsetBinary,
        EMUELLA_J2K_MJ2_FORMAT_TWOS_COMPLEMENT => Mj2AudioEncoding::TwosComplement,
        _ => return Err(unknown("format")),
    };
    let options =
        Mj2AudioOptions::new(encoding, raw.channels, raw.bits_per_sample, raw.sample_rate)
            .with_balance(raw.balance)
            // SAFETY: The caller supplies the track structure of a non-null pointer.
            .with_track(unsafe { track_options(raw.track) }?);
    Ok(match given(raw.has_volume, raw.volume, "has_volume")? {
        Some(volume) => options.with_volume(volume),
        None => options,
    })
}

fn read_edit(raw: &EmuellaJ2kMj2EditV0) -> Result<Mj2Edit, AbiFailure> {
    require(raw.reserved_bytes == [0; 7], || {
        "edit reserved fields must be zero".into()
    })?;
    let content = match raw.kind {
        EMUELLA_J2K_MJ2_EDIT_EMPTY => {
            require(raw.media_time == 0, || {
                "an empty edit has no media_time".into()
            })?;
            Mj2EditContent::Empty
        }
        EMUELLA_J2K_MJ2_EDIT_MEDIA => Mj2EditContent::Media(raw.media_time),
        EMUELLA_J2K_MJ2_EDIT_DWELL => Mj2EditContent::Dwell(raw.media_time),
        _ => return Err(unknown("edit kind")),
    };
    Ok(Mj2Edit::new(raw.duration, content))
}

fn read_edits(raw: &[EmuellaJ2kMj2EditV0]) -> Result<Vec<Mj2Edit>, AbiFailure> {
    let mut edits = Vec::new();
    edits
        .try_reserve_exact(raw.len())
        .map_err(|_| AbiFailure::allocation("edit list allocation failed"))?;
    for one in raw {
        edits.push(read_edit(one)?);
    }
    Ok(edits)
}

/// # Safety
/// The caller supplies null or an exact live writer handle for the borrow.
unsafe fn take_file<'a>(
    mj2: *const EmuellaJ2kMj2Writer,
) -> Result<(Lease<'a>, Box<OpenFile>), AbiFailure> {
    // SAFETY: The caller keeps the matching handle live; null and alignment are checked.
    unsafe { handle_ref::<EmuellaJ2kMj2Writer, Mj2WriterState>(mj2, "mj2_writer") }?.take()
}

/// Add a track, whose number `add` gives, for an export that has the handle.
///
/// # Safety
/// The caller supplies null or an exact live writer handle, exclusive storage
/// for one number, and a valid optional error slot; `add` upholds its own pointer
/// obligations.
unsafe fn add_track(
    mj2: *const EmuellaJ2kMj2Writer,
    track_output: *mut u32,
    error_output: *mut *mut EmuellaJ2kError,
    add: impl FnOnce(&mut Mj2Writer<'static>) -> Result<u32, AbiFailure>,
) -> EmuellaJ2kStatus {
    let operation = || {
        // SAFETY: The caller supplies exclusive, disjoint output storage.
        unsafe { checked_write(track_output, 0, "track_output") }?;
        // SAFETY: The caller keeps the handle live.
        let (lease, mut open) = unsafe { take_file(mj2) }?;
        let track = add(&mut open.file);
        lease.put_back(open);
        // SAFETY: The caller supplies exclusive, disjoint output storage.
        unsafe { checked_write(track_output, track?, "track_output") }
    };
    // SAFETY: The caller reserves the error slot; the closure upholds pointer obligations.
    unsafe { boundary(error_output, ptr::null(), operation) }
}

#[unsafe(no_mangle)]
/// Start a Motion JPEG 2000 file, and pass the start of it to `writer`.
///
/// Every function that adds to the file takes a writer, and passes it what the
/// call adds, in pieces of at most its `max_piece_bytes`. The offsets are of the
/// whole file and go on from call to call without gaps, so nothing has to be
/// written twice or kept, and the writer may be a pipe. What is appended is what
/// the Rust facade's `Mj2Writer` appends. The callback runs on the calling
/// thread, after everything that the call checks or encodes.
///
/// A failure before the callback leaves the file as it was, and the caller may go
/// on. A callback that returns non-zero ends the call with `WRITER_IO`, and the
/// file with it: every later call but `emuella_j2k_mj2_writer_destroy` is
/// `INVALID_ARGUMENT`, and so it is after a panic. What the callback took is the
/// caller's to discard then. A file is whole only once
/// `emuella_j2k_mj2_writer_finish` has returned `OK`.
///
/// # Safety
/// `writer` and `options` must each provide a readable, initialised size/version
/// prefix and, when it advertises the full size, the complete initialised
/// structure, for this call and disjoint from writable outputs. The writer's
/// context must be valid for its callback throughout the call, and neither is
/// used after it. The callback must use the platform C calling convention, return
/// normally without unwinding, read no more than `length` bytes, and neither write
/// to them nor retain the pointer. `output` must provide writable storage for one
/// handle and a non-null `error_output` for one error pointer, disjoint from each
/// other and from the inputs. The handle belongs to the caller and must be
/// released exactly once with `emuella_j2k_mj2_writer_destroy`.
pub unsafe extern "C" fn emuella_j2k_mj2_writer_create(
    writer: *const EmuellaJ2kWriterV0,
    options: *const EmuellaJ2kMj2WriteOptionsV0,
    output: *mut *mut EmuellaJ2kMj2Writer,
    error_output: *mut *mut EmuellaJ2kError,
) -> EmuellaJ2kStatus {
    let operation = || {
        // SAFETY: The export supplies exclusive, disjoint output storage.
        unsafe { checked_write(output, ptr::null_mut(), "mj2_writer_output") }?;
        // SAFETY: The export supplies the options structure.
        let raw = unsafe { versioned(options) }?;
        let mut options = Mj2WriteOptions::new(raw.timescale).with_creation_time(raw.creation_time);
        if let Some(matrix) = read_matrix(raw.has_matrix, raw.matrix)? {
            options = options.with_matrix(matrix);
        }
        if let Some(volume) = given(raw.has_volume, raw.volume, "has_volume")? {
            options = options.with_volume(volume);
        }
        // SAFETY: The export supplies the writer structure.
        let writer = unsafe { checked_writer(writer) }?;
        let mut bytes = Vec::new();
        let file = Mj2Writer::new(&mut bytes, &options)?;
        // SAFETY: The export supplies the callback contract and a valid context.
        unsafe { write_pieces(&writer, 0, &bytes) }?;
        let mj2 = Box::into_raw(Box::new(Mj2WriterState {
            slot: Mutex::new(Slot::Open(Box::new(OpenFile {
                file,
                length: bytes.len() as u64,
            }))),
        }));
        // SAFETY: The export supplies exclusive, disjoint output storage for the new handle.
        unsafe {
            checked_write(
                output,
                mj2.cast::<EmuellaJ2kMj2Writer>(),
                "mj2_writer_output",
            )
        }
    };
    // SAFETY: The export reserves the error slot; the closure upholds pointer obligations.
    unsafe { boundary(error_output, ptr::null(), operation) }
}

#[unsafe(no_mangle)]
/// Add a track of frames, and give the number that identifies it here and in the
/// file. Tracks count from 1, in the order in which they are added.
///
/// What `options` names is copied. An option that is out of its range or
/// contradicts another is `INVALID_ARGUMENT`, and a graphics mode that ISO/IEC
/// 15444-3 does not define `UNSUPPORTED`. What the options say of the frames is
/// checked with the first frame.
///
/// One call at a time may use a handle. A call that finds another in progress is
/// `INVALID_ARGUMENT`, in every function that takes one, and so is a call that a
/// writer callback makes with the handle that it is called for.
///
/// # Safety
/// `mj2` must be null or an exact live handle from this library, kept alive for
/// the call. `options`, and each structure that it names and that is not null,
/// must provide a readable, initialised size/version prefix and, when it
/// advertises the full size, the complete initialised structure, and every pointer
/// with a non-zero count must name that many readable, initialised values, all for
/// this call and disjoint from writable outputs. `track_output` must provide
/// writable storage for one number and a non-null `error_output` for one error
/// pointer, disjoint from each other and from the handle.
pub unsafe extern "C" fn emuella_j2k_mj2_writer_add_video_track(
    mj2: *const EmuellaJ2kMj2Writer,
    options: *const EmuellaJ2kMj2VideoOptionsV0,
    track_output: *mut u32,
    error_output: *mut *mut EmuellaJ2kError,
) -> EmuellaJ2kStatus {
    let add = |file: &mut Mj2Writer<'static>| {
        let add = |options: &Mj2VideoOptions<'_>| {
            file.add_video_track_owned(options)
                .map_err(AbiFailure::from)
        };
        // SAFETY: The export supplies the options and what they name.
        unsafe { with_video_options(options, add) }
    };
    // SAFETY: The export keeps the handle live and reserves both outputs.
    unsafe { add_track(mj2, track_output, error_output, add) }
}

#[unsafe(no_mangle)]
/// Add a track of uncompressed audio, and give the number that identifies it, as
/// `emuella_j2k_mj2_writer_add_video_track` does.
///
/// A sample size other than 8 or 16 bits and a rate above 65535 samples a second
/// are `UNSUPPORTED`.
///
/// # Safety
/// As `emuella_j2k_mj2_writer_add_video_track`.
pub unsafe extern "C" fn emuella_j2k_mj2_writer_add_audio_track(
    mj2: *const EmuellaJ2kMj2Writer,
    options: *const EmuellaJ2kMj2AudioOptionsV0,
    track_output: *mut u32,
    error_output: *mut *mut EmuellaJ2kError,
) -> EmuellaJ2kStatus {
    let add = |file: &mut Mj2Writer<'static>| {
        // SAFETY: The export supplies the options and what they name.
        let options = unsafe { audio_options(options) }?;
        file.add_audio_track(&options).map_err(AbiFailure::from)
    };
    // SAFETY: The export keeps the handle live and reserves both outputs.
    unsafe { add_track(mj2, track_output, error_output, add) }
}

#[unsafe(no_mangle)]
/// Add a frame that is already encoded, to be shown after the last one of its
/// track for `duration` units of the track's timescale.
///
/// `codestreams` has one codestream of the whole frame, or two of its fields in
/// the order that the track states. Each is copied byte for byte, and its packets
/// are not decoded. A codestream that is damaged or has bytes after it is
/// `INVALID_INPUT`, and one that does not suit the track, or a duration of 0,
/// `INVALID_ARGUMENT`.
///
/// # Safety
/// `mj2` must be null or an exact live handle from this library, kept alive for
/// the call. The obligations of `emuella_j2k_mj2_writer_create` for `writer` and
/// `error_output` apply, and the callback must not destroy the handle.
/// `codestreams` must name `codestream_count` readable, initialised structures,
/// each naming `data_bytes` readable, initialised bytes, all unwritten throughout
/// the call.
pub unsafe extern "C" fn emuella_j2k_mj2_writer_write_frame(
    mj2: *const EmuellaJ2kMj2Writer,
    writer: *const EmuellaJ2kWriterV0,
    track: u32,
    codestreams: *const EmuellaJ2kMj2CodestreamV0,
    codestream_count: usize,
    duration: u32,
    error_output: *mut *mut EmuellaJ2kError,
) -> EmuellaJ2kStatus {
    let operation = || {
        // SAFETY: The export keeps the handle live.
        let (lease, open) = unsafe { take_file(mj2) }?;
        let write = |file: &mut Mj2Writer<'static>, output: &mut Vec<u8>| {
            let call = ForeignCall;
            // SAFETY: The export supplies `codestream_count` structures.
            let raw = unsafe { call.slice(codestreams, codestream_count, "codestreams") }?;
            let codestreams = raw
                .iter()
                // SAFETY: The export supplies the bytes that each structure counts.
                .map(|one| unsafe { call.slice(one.data, one.data_bytes, "codestream data") })
                .collect::<Result<Vec<_>, _>>()?;
            #[cfg(test)]
            if FORCE_DECODE_PANIC.with(|force| force.replace(false)) {
                panic!("C ABI Motion JPEG 2000 writer panic containment test");
            }
            file.write_frame(output, track, &codestreams, duration)
                .map_err(AbiFailure::from)
        };
        // SAFETY: The export supplies the writer, its callback contract and its context.
        unsafe { lease.write(open, writer, write) }
    };
    // SAFETY: The export reserves the error slot; the closure upholds pointer obligations.
    unsafe { boundary(error_output, ptr::null(), operation) }
}

#[unsafe(no_mangle)]
/// Encode a frame as `emuella_j2k_encode_cancellable` does and add it, to be
/// shown after the last one of its track for `duration` units of the track's
/// timescale.
///
/// `image` is the whole frame. For a track of two fields, every other line of each
/// component goes in each field, and `options`, `markers` and `control` apply to
/// each. `options`, `markers`, `control` and `cancel` may be null. A failure, or a
/// request to cancel, passes nothing to the writer and leaves the file as it was.
///
/// # Safety
/// The obligations of `emuella_j2k_mj2_writer_write_frame` for `mj2`, `writer` and
/// `error_output` apply, and those of `emuella_j2k_encode_cancellable` for
/// `image`, `options`, `markers`, `control` and `cancel`.
#[allow(clippy::too_many_arguments, reason = "the C signature")]
pub unsafe extern "C" fn emuella_j2k_mj2_writer_encode_frame(
    mj2: *const EmuellaJ2kMj2Writer,
    writer: *const EmuellaJ2kWriterV0,
    track: u32,
    image: *const EmuellaJ2kEncodeImageV0,
    options: *const EmuellaJ2kEncodeOptionsV0,
    markers: *const EmuellaJ2kEncodeMarkersV0,
    control: *const EmuellaJ2kEncodeControlV0,
    cancel: *const EmuellaJ2kCancel,
    duration: u32,
    error_output: *mut *mut EmuellaJ2kError,
) -> EmuellaJ2kStatus {
    let operation = || {
        // SAFETY: The export keeps the handle live.
        let (lease, open) = unsafe { take_file(mj2) }?;
        let encode = |file: &mut Mj2Writer<'static>, output: &mut Vec<u8>| {
            let call = ForeignCall;
            // SAFETY: The export supplies the image and what it names.
            let image = unsafe { read_image(&call, image, true) }?;
            // SAFETY: The export supplies the options and what they name.
            let options = unsafe { read_options(&call, options) }?;
            // SAFETY: The export supplies the markers and what they name.
            let markers = unsafe { read_markers(&call, markers) }?;
            // SAFETY: The export supplies the control structure.
            let mut control = unsafe { read_control(control) }?;
            // SAFETY: The export keeps a non-null cancellation handle live for this call.
            if let Some(stop) = unsafe { stop_flag(cancel) }? {
                control = control.with_stop(stop);
            }
            image.with(|image| {
                MarkersInput::with(markers.as_ref(), |markers| {
                    file.encode_frame(output, track, image, &options, markers, &control, duration)
                        .map_err(AbiFailure::from)
                })
            })
        };
        // SAFETY: The export supplies the writer, its callback contract and its context.
        unsafe { lease.write(open, writer, encode) }
    };
    // SAFETY: The export reserves the error slot; the closure upholds pointer obligations.
    unsafe { boundary(error_output, ptr::null(), operation) }
}

#[unsafe(no_mangle)]
/// Add samples of audio, copied byte for byte, to be heard after the last ones of
/// their track.
///
/// A sample has one value for each channel in turn, each of one byte or, for 16
/// bits, two with the most significant first. A long track is best given in parts,
/// since the file has a box and an entry in a table for each call. Bytes that are
/// not one or more whole samples are `INVALID_ARGUMENT`.
///
/// # Safety
/// The obligations of `emuella_j2k_mj2_writer_write_frame` for `mj2`, `writer` and
/// `error_output` apply. `samples` must provide `sample_bytes` readable,
/// initialised bytes, unwritten throughout the call.
pub unsafe extern "C" fn emuella_j2k_mj2_writer_write_audio(
    mj2: *const EmuellaJ2kMj2Writer,
    writer: *const EmuellaJ2kWriterV0,
    track: u32,
    samples: *const u8,
    sample_bytes: usize,
    error_output: *mut *mut EmuellaJ2kError,
) -> EmuellaJ2kStatus {
    let operation = || {
        // SAFETY: The export keeps the handle live.
        let (lease, open) = unsafe { take_file(mj2) }?;
        let write = |file: &mut Mj2Writer<'static>, output: &mut Vec<u8>| {
            let call = ForeignCall;
            // SAFETY: The export supplies `sample_bytes` initialised bytes for the call.
            let samples = unsafe { call.slice(samples, sample_bytes, "samples") }?;
            file.write_audio(output, track, samples)
                .map_err(AbiFailure::from)
        };
        // SAFETY: The export supplies the writer, its callback contract and its context.
        unsafe { lease.write(open, writer, write) }
    };
    // SAFETY: The export reserves the error slot; the closure upholds pointer obligations.
    unsafe { boundary(error_output, ptr::null(), operation) }
}

#[unsafe(no_mangle)]
/// Set the edit list of a track, which says when its media is shown, in place of
/// any that it had. Without one, or with none in it, the whole media starts with
/// the movie.
///
/// The edits are copied. They may be given before the media that they show, so
/// `emuella_j2k_mj2_writer_finish` checks them.
///
/// # Safety
/// `mj2` must be null or an exact live handle from this library, kept alive for
/// the call. `edits` must name `edit_count` readable, initialised structures, or
/// may be null for none. A non-null `error_output` must provide writable, disjoint
/// storage for one error pointer.
pub unsafe extern "C" fn emuella_j2k_mj2_writer_set_edits(
    mj2: *const EmuellaJ2kMj2Writer,
    track: u32,
    edits: *const EmuellaJ2kMj2EditV0,
    edit_count: usize,
    error_output: *mut *mut EmuellaJ2kError,
) -> EmuellaJ2kStatus {
    let operation = || {
        // SAFETY: The export keeps the handle live.
        let (lease, mut open) = unsafe { take_file(mj2) }?;
        let call = ForeignCall;
        // SAFETY: The export supplies `edit_count` structures.
        let set = unsafe { call.slice(edits, edit_count, "edits") }
            .and_then(read_edits)
            .and_then(|edits| {
                let set = open.file.set_edits(track, &edits);
                set.map_err(AbiFailure::from)
            });
        lease.put_back(open);
        set
    };
    // SAFETY: The export reserves the error slot; the closure upholds pointer obligations.
    unsafe { boundary(error_output, ptr::null(), operation) }
}

#[unsafe(no_mangle)]
/// End the file with the box that describes the movie. Nothing can be added after
/// that, and the handle has only to be destroyed.
///
/// A file without a track of frames, a track without samples, and an edit that
/// lasts no time, shows media that its track does not have or is an empty one at
/// the end are `INVALID_ARGUMENT`. The caller may put that right and call this
/// again.
///
/// # Safety
/// The obligations of `emuella_j2k_mj2_writer_write_frame` for `mj2`, `writer` and
/// `error_output` apply.
pub unsafe extern "C" fn emuella_j2k_mj2_writer_finish(
    mj2: *const EmuellaJ2kMj2Writer,
    writer: *const EmuellaJ2kWriterV0,
    error_output: *mut *mut EmuellaJ2kError,
) -> EmuellaJ2kStatus {
    let operation = || {
        // SAFETY: The export keeps the handle live.
        let (lease, open) = unsafe { take_file(mj2) }?;
        let finish = |file: &mut Mj2Writer<'static>, output: &mut Vec<u8>| {
            file.finish(output).map_err(AbiFailure::from)
        };
        // SAFETY: The export supplies the writer, its callback contract and its context.
        unsafe { lease.write(open, writer, finish) }
    };
    // SAFETY: The export reserves the error slot; the closure upholds pointer obligations.
    unsafe { boundary(error_output, ptr::null(), operation) }
}

#[unsafe(no_mangle)]
/// Destroy a file that was being written. Nothing is passed to a writer: without
/// `emuella_j2k_mj2_writer_finish`, what was written is no Motion JPEG 2000 file.
///
/// # Safety
/// `mj2` must be null or the exact live handle returned by this library. A
/// non-null handle transfers ownership back exactly once, after every call using it
/// has returned, and must not be used again or destroyed concurrently.
pub unsafe extern "C" fn emuella_j2k_mj2_writer_destroy(mj2: *mut EmuellaJ2kMj2Writer) {
    let _ = catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: The caller transfers this matching handle exactly once after all uses have
        // quiesced.
        unsafe { destroy_handle::<EmuellaJ2kMj2Writer, Mj2WriterState>(mj2) }
    }));
}

// Handles go from thread to thread, which the exports cannot check.
const _: () = {
    const fn shared<T: Send + Sync>() {}
    shared::<Mj2WriterState>();
};

#[cfg(test)]
mod tests;
