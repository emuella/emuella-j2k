//! The C interface as a C program sees it: every call goes through an exported
//! function, with storage of exactly the size that the call may use, so that
//! AddressSanitizer reports a byte beyond it.
//!
//! The interface is built from its source here. Its package would bring the
//! generator of its header into this workspace.

use std::ffi::c_void;
use std::mem::{size_of, zeroed};
use std::ptr;
use std::sync::atomic::{AtomicPtr, AtomicU32, Ordering::Relaxed};

#[path = "../../../../emuella-j2k-capi/src/lib.rs"]
#[allow(
    dead_code,
    unused_imports,
    private_bounds,
    private_interfaces,
    clippy::all
)]
mod capi;
pub use capi::*;

/// What fills storage before a call, and stays where the call writes nothing.
pub const UNWRITTEN: u8 = 0xa5;
/// The status that a callback of these targets fails with.
const CALLBACK_FAILURE: u32 = 28;

/// What a target draws from the first bytes of its input. Zeros follow them.
pub struct Choices<'a>(pub &'a [u8]);

impl Choices<'_> {
    pub fn byte(&mut self) -> u8 {
        let (first, rest) = self.0.split_first().unwrap_or((&0, &[]));
        self.0 = rest;
        *first
    }

    pub fn below(&mut self, count: u8) -> u8 {
        self.byte() % count
    }

    /// True once in `count` times, and not once the bytes have ended.
    pub fn once_in(&mut self, count: u8) -> bool {
        self.below(count) == count - 1
    }

    /// A number up to `most`, and at times one beyond it.
    pub fn up_to(&mut self, most: u32) -> u32 {
        let (scale, byte) = (self.below(16), u32::from(self.byte()));
        match scale {
            0..=9 => (u64::from(most) * u64::from(byte) / 255) as u32,
            10..=12 => most.saturating_sub(byte % 4),
            13 => most.saturating_add(1 + byte % 2),
            14 => u32::MAX - byte,
            _ => 0,
        }
    }
}

/// A structure of the interface that begins with its size and version.
pub trait Stated: Copy {
    fn stated() -> Self;
}

macro_rules! stated {
    ($($name:ident),* $(,)?) => {
        $(impl Stated for $name {
            fn stated() -> Self {
                // SAFETY: Each is plain data for which zeros are a value.
                let mut value: Self = unsafe { zeroed() };
                value.struct_size = size_of::<Self>();
                value.abi_version = EMUELLA_J2K_ABI_VERSION;
                value
            }
        })*
    };
}

stated!(
    EmuellaJ2kBoxLimitsV0,
    EmuellaJ2kContainerDecodeRequestV0,
    EmuellaJ2kContainerOptionsV0,
    EmuellaJ2kDecodeComponentsRequestV0,
    EmuellaJ2kDecodeRequestV0,
    EmuellaJ2kEncodeCodingV0,
    EmuellaJ2kEncodeComponentV0,
    EmuellaJ2kEncodeControlV0,
    EmuellaJ2kEncodeDecompositionV0,
    EmuellaJ2kEncodeGammaV0,
    EmuellaJ2kEncodeImageV0,
    EmuellaJ2kEncodeKernelV0,
    EmuellaJ2kEncodeMarkersV0,
    EmuellaJ2kEncodeOptionsV0,
    EmuellaJ2kEncodePart2ComponentV0,
    EmuellaJ2kEncodePart2V0,
    EmuellaJ2kEncodePointTableV0,
    EmuellaJ2kFileImageHeaderV0,
    EmuellaJ2kFileOptionsV0,
    EmuellaJ2kFilePaletteV0,
    EmuellaJ2kGeneralDecodeRequestV0,
    EmuellaJ2kIccOptionsV0,
    EmuellaJ2kJpxCodestreamHeaderV0,
    EmuellaJ2kJpxCompositionV0,
    EmuellaJ2kJpxContentsV0,
    EmuellaJ2kJpxDecodeOptionsV0,
    EmuellaJ2kJpxExtensionSourceV0,
    EmuellaJ2kJpxFileOptionsV0,
    EmuellaJ2kJpxFrameOptionsV0,
    EmuellaJ2kJpxLayerHeaderV0,
    EmuellaJ2kMj2AudioOptionsV0,
    EmuellaJ2kMj2TrackOptionsV0,
    EmuellaJ2kMj2VideoOptionsV0,
    EmuellaJ2kMj2WriteOptionsV0,
    EmuellaJ2kSourceIndexOptionsV0,
    EmuellaJ2kSourceV0,
    EmuellaJ2kWriterV0,
);

/// A value that a call is to write.
pub fn blank<T: Copy>() -> T {
    // SAFETY: This is used for the plain data of the interface, for which zeros
    // are a value.
    unsafe { zeroed() }
}

/// What a failed call said.
#[derive(Debug, PartialEq, Eq)]
pub struct Failure {
    pub status: EmuellaJ2kStatus,
    pub message: String,
}

pub type Outcome<T> = Result<T, Failure>;

/// A handle of the library, destroyed once.
pub struct Handle<T> {
    pointer: *mut T,
    destroy: unsafe extern "C" fn(*mut T),
}

impl<T> Handle<T> {
    pub fn get(&self) -> *const T {
        self.pointer
    }
}

impl<T> Drop for Handle<T> {
    fn drop(&mut self) {
        // SAFETY: This is the only owner of a handle that a call published.
        unsafe { (self.destroy)(self.pointer) }
    }
}

/// Makes one call, and checks what every call promises of its status and error.
#[track_caller]
pub fn call(operation: impl FnOnce(*mut *mut EmuellaJ2kError) -> EmuellaJ2kStatus) -> Outcome<()> {
    let mut error = ptr::dangling_mut::<EmuellaJ2kError>();
    let status = operation(&mut error);
    if status == EMUELLA_J2K_STATUS_OK {
        assert!(error.is_null(), "an error of a call that succeeded");
        return Ok(());
    }
    assert!(!error.is_null(), "status {status} without an error");
    let error = Handle {
        pointer: error,
        destroy: emuella_j2k_error_destroy,
    };
    let (mut length, mut feature, mut storage) = (0, 0, UNWRITTEN);
    // SAFETY: The handle is live, and each destination has the size given.
    let message = unsafe {
        assert_eq!(emuella_j2k_error_status(error.get()), status);
        let ok = EMUELLA_J2K_STATUS_OK;
        assert_eq!(emuella_j2k_error_message_size(error.get(), &mut length), ok);
        let mut message = vec![UNWRITTEN; length].into_boxed_slice();
        let copied = emuella_j2k_error_message_copy(error.get(), message.as_mut_ptr(), length);
        assert_eq!(copied, ok);
        assert_eq!(
            emuella_j2k_error_unsupported_feature(error.get(), &mut feature),
            ok
        );
        let copied = emuella_j2k_error_allocation_failed(error.get(), &mut storage);
        assert_eq!(copied, ok);
        message
    };
    let message = String::from_utf8(message.into_vec()).expect("a message in UTF-8");
    assert!(!message.is_empty());
    // The limits refuse what is too large before any storage is asked for.
    assert_eq!(storage, 0, "{message}");
    assert!(
        !matches!(
            status,
            EMUELLA_J2K_STATUS_INTERNAL | EMUELLA_J2K_STATUS_PANIC
        ),
        "{message}"
    );
    assert!(feature == EMUELLA_J2K_FEATURE_NONE || status == EMUELLA_J2K_STATUS_UNSUPPORTED);
    Err(Failure { status, message })
}

/// Makes a call that publishes a handle, which is null if it fails.
#[track_caller]
pub fn publish<T>(
    destroy: unsafe extern "C" fn(*mut T),
    operation: impl FnOnce(*mut *mut T, *mut *mut EmuellaJ2kError) -> EmuellaJ2kStatus,
) -> Outcome<Handle<T>> {
    let mut pointer = ptr::dangling_mut();
    let outcome = call(|error| operation(&mut pointer, error));
    assert_eq!(outcome.is_ok(), !pointer.is_null());
    outcome.map(|()| Handle { pointer, destroy })
}

/// The refusal of what no caller may ask for.
#[track_caller]
pub fn refused<T>(outcome: Outcome<T>) {
    let status = outcome.err().map(|failure| failure.status);
    assert_eq!(status, Some(EMUELLA_J2K_STATUS_INVALID_ARGUMENT));
}

/// Copies `length` bytes by a function that takes a destination and its size,
/// after a copy to too little storage, which writes nothing.
#[track_caller]
pub fn copied(
    length: usize,
    copy: impl Fn(*mut u8, usize, *mut *mut EmuellaJ2kError) -> EmuellaJ2kStatus,
) -> Outcome<Box<[u8]>> {
    let mut bytes = vec![UNWRITTEN; length].into_boxed_slice();
    if length > 0 {
        let short = &mut bytes[..length - 1];
        let outcome = call(|error| copy(short.as_mut_ptr(), short.len(), error));
        assert!(outcome.is_err());
        assert!(bytes.iter().all(|byte| *byte == UNWRITTEN));
    }
    call(|error| copy(bytes.as_mut_ptr(), length, error)).map(|()| bytes)
}

/// The bytes of encoded data, by both ways to have them.
pub fn encoded_bytes(encoded: &Handle<EmuellaJ2kEncoded>, choices: &mut Choices<'_>) -> Box<[u8]> {
    let handle = encoded.get();
    let mut length = 0;
    // SAFETY: The handle is live and each destination has the size given.
    let bytes = unsafe {
        call(|error| emuella_j2k_encoded_size(handle, &mut length, error)).expect("a size");
        copied(length, |to, size, error| {
            emuella_j2k_encoded_copy(handle, to, size, error)
        })
    }
    .expect("the bytes");
    if choices.once_in(4) {
        let mut sink = Sink {
            refuse_at: choices.once_in(3).then_some(length / 2),
            ..Sink::default()
        };
        let writer = sink.writer(1 + usize::from(choices.byte()));
        // SAFETY: The writer and its context live until the call returns.
        let outcome = call(|error| unsafe { emuella_j2k_encoded_write(handle, &writer, error) });
        match sink.refuse_at {
            Some(_) if length > 0 => {
                let failure = outcome.expect_err("a writer that fails");
                assert_eq!(failure.status, EMUELLA_J2K_STATUS_WRITER_IO);
                assert!(bytes.starts_with(&sink.bytes));
            }
            _ => {
                outcome.expect("a writer that takes all");
                assert!(*bytes == *sink.bytes);
            }
        }
    }
    bytes
}

/// Where a writer callback puts a file.
#[derive(Default)]
pub struct Sink {
    pub bytes: Vec<u8>,
    /// The piece with this byte is refused.
    pub refuse_at: Option<usize>,
    most: usize,
}

impl Sink {
    /// A writer to this, for one call.
    pub fn writer(&mut self, most: usize) -> EmuellaJ2kWriterV0 {
        self.most = most;
        let mut writer = EmuellaJ2kWriterV0::stated();
        writer.context = ptr::from_mut(self).cast();
        writer.write = Some(write);
        writer.max_piece_bytes = most;
        writer
    }
}

unsafe extern "C" fn write(
    context: *mut c_void,
    offset: u64,
    bytes: *const u8,
    length: usize,
) -> EmuellaJ2kStatus {
    // SAFETY: The context is the `Sink` of a call that has not returned, which
    // calls this in turn, and the piece has the length given.
    let (sink, piece) = unsafe {
        let piece = std::slice::from_raw_parts(bytes, length);
        (&mut *context.cast::<Sink>(), piece)
    };
    assert_eq!(offset, sink.bytes.len() as u64);
    assert!((1..=sink.most).contains(&length));
    if sink
        .refuse_at
        .is_some_and(|at| at < sink.bytes.len() + length)
    {
        return CALLBACK_FAILURE;
    }
    sink.bytes.extend_from_slice(piece);
    EMUELLA_J2K_STATUS_OK
}

/// A source over bytes, that can fail or ask for a cancellation at one read.
pub struct Source {
    bytes: Box<[u8]>,
    /// What the source says that its length is.
    length: u64,
    reads: AtomicU32,
    fail_at: AtomicU32,
    pub cancel_at: AtomicU32,
    pub cancel: AtomicPtr<EmuellaJ2kCancel>,
}

impl Source {
    pub fn new(bytes: &[u8]) -> Self {
        Self {
            bytes: bytes.into(),
            length: bytes.len() as u64,
            reads: AtomicU32::new(0),
            fail_at: AtomicU32::new(u32::MAX),
            cancel_at: AtomicU32::new(u32::MAX),
            cancel: AtomicPtr::new(ptr::null_mut()),
        }
    }

    /// At times a source that fails, or is said to be longer than it is.
    pub fn drawn(bytes: &[u8], choices: &mut Choices<'_>) -> Self {
        let mut source = Self::new(bytes);
        match choices.below(32) {
            30 => source.fail_at = u32::from(choices.byte()).into(),
            31 => source.length += 1 + u64::from(choices.byte()),
            _ => {}
        }
        source
    }

    pub fn is_whole(&self) -> bool {
        self.fail_at.load(Relaxed) == u32::MAX && self.length == self.bytes.len() as u64
    }

    pub fn bytes(&self) -> &[u8] {
        &self.bytes
    }

    /// The structure that names this, which must live as long as it is used.
    pub fn stated(&self) -> EmuellaJ2kSourceV0 {
        let mut source = EmuellaJ2kSourceV0::stated();
        source.length = self.length;
        source.context = ptr::from_ref(self).cast_mut().cast();
        source.read_at = Some(read_at);
        source
    }

    /// Requests `cancel` at the read that comes `after` more.
    pub fn cancel_after(&self, after: u32, cancel: *const EmuellaJ2kCancel) {
        self.cancel.store(cancel.cast_mut(), Relaxed);
        self.cancel_at
            .store(self.reads.load(Relaxed) + after, Relaxed);
    }

    pub fn cancel_no_more(&self) {
        self.cancel_at.store(u32::MAX, Relaxed);
    }
}

unsafe extern "C" fn read_at(
    context: *mut c_void,
    offset: u64,
    destination: *mut u8,
    length: usize,
) -> EmuellaJ2kStatus {
    // SAFETY: The context is a `Source` that outlives every handle made from it,
    // and is only shared.
    let source = unsafe { &*context.cast::<Source>() };
    let read = source.reads.fetch_add(1, Relaxed);
    if read == source.cancel_at.load(Relaxed) {
        // SAFETY: The handle outlives the operation that this read serves.
        let status = unsafe { emuella_j2k_cancel_request(source.cancel.load(Relaxed)) };
        assert_eq!(status, EMUELLA_J2K_STATUS_OK);
    }
    let end = offset
        .checked_add(length as u64)
        .expect("a range of 64 bits");
    assert!(length > 0 && end <= source.length, "{length} from {offset}");
    let Some(piece) = usize::try_from(offset)
        .ok()
        .and_then(|start| source.bytes.get(start..start + length))
        .filter(|_| read < source.fail_at.load(Relaxed))
    else {
        return CALLBACK_FAILURE;
    };
    // SAFETY: The library gives writable storage of `length` bytes of its own.
    unsafe { ptr::copy_nonoverlapping(piece.as_ptr(), destination, length) };
    EMUELLA_J2K_STATUS_OK
}

/// What an image holds, all of which a caller can read.
#[derive(PartialEq, Eq)]
pub struct Picture {
    pub shapes: Vec<Shape>,
    pub samples: Vec<Box<[u8]>>,
    pub color_model: u8,
}

/// The size, place and format of one component.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Shape {
    pub source: u16,
    pub bits: u8,
    pub signed: u8,
    pub separation: (u8, u8),
    pub size: (u32, u32),
    pub origin: (u32, u32),
}

fn shape(info: &EmuellaJ2kComponentInfoV0) -> Shape {
    Shape {
        source: info.source_component,
        bits: info.bits_per_sample,
        signed: info.is_signed,
        separation: (info.horizontal_separation, info.vertical_separation),
        size: (info.width, info.height),
        origin: (info.x_origin, info.y_origin),
    }
}

/// Reads an image by every function for one, and destroys it.
pub fn picture(image: Handle<EmuellaJ2kImage>, choices: &mut Choices<'_>) -> Picture {
    let handle = image.get();
    let mut info: EmuellaJ2kImageInfoV0 = blank();
    let mut color_model = 0;
    let mut first: EmuellaJ2kComponentInfoV0 = blank();
    let mut work: EmuellaJ2kDecodeWorkV0 = blank();
    // SAFETY: The handle is live and each output has the type that is written.
    unsafe {
        call(|error| emuella_j2k_image_info(handle, &mut info, error)).expect("an image");
        call(|error| emuella_j2k_image_color_model(handle, &mut color_model, error))
            .expect("a colour model");
        call(|error| emuella_j2k_image_component_info(handle, &mut first, error))
            .expect("a component");
        let _ = call(|error| emuella_j2k_image_decode_work(handle, &mut work, error));
    }
    let count = info.component_count;
    let padding = usize::from(choices.below(4));
    let (mut shapes, mut samples) = (Vec::new(), Vec::new());
    for index in 0..count {
        let mut component: EmuellaJ2kComponentInfoV0 = blank();
        // SAFETY: As above.
        call(|error| unsafe {
            emuella_j2k_image_component_info_at(handle, index, &mut component, error)
        })
        .expect("a component");
        let row = component.width as usize * usize::from(component.bits_per_sample).div_ceil(8);
        let (rows, stride) = (component.height as usize, row + padding);
        let length = (stride * rows).saturating_sub(padding);
        // SAFETY: Each destination has the size given.
        let plane = copied(length, |to, size, error| unsafe {
            emuella_j2k_image_copy_component(handle, index, to, size, stride, error)
        })
        .expect("the samples");
        if index == 0 {
            assert_eq!(shape(&first), shape(&component));
            // SAFETY: As above.
            let again = copied(length, |to, size, error| unsafe {
                emuella_j2k_image_copy(handle, to, size, stride, error)
            });
            assert!(again.expect("the samples") == plane);
        }
        let mut whole = Vec::with_capacity(row * rows);
        for line in plane.chunks(stride.max(1)) {
            let (line, beyond) = line.split_at(row);
            assert!(beyond.iter().all(|byte| *byte == UNWRITTEN));
            whole.extend_from_slice(line);
        }
        shapes.push(shape(&component));
        samples.push(whole.into());
    }
    let mut past: EmuellaJ2kComponentInfoV0 = blank();
    // SAFETY: As above.
    refused(call(|error| unsafe {
        emuella_j2k_image_component_info_at(handle, count, &mut past, error)
    }));
    Picture {
        shapes,
        samples,
        color_model,
    }
}

/// The components that an inspection describes, and destroys it.
pub fn inspected(inspection: &Handle<EmuellaJ2kInspection>, most: u16) -> (u32, u32, Vec<Shape>) {
    let handle = inspection.get();
    let mut info: EmuellaJ2kImageInfoV0 = blank();
    // SAFETY: The handle is live and each output has the type that is written.
    call(|error| unsafe { emuella_j2k_inspection_image_info(handle, &mut info, error) })
        .expect("an image");
    let one = |index| {
        let mut component: EmuellaJ2kComponentInfoV0 = blank();
        // SAFETY: As above.
        call(|error| unsafe {
            emuella_j2k_inspection_component_info(handle, index, &mut component, error)
        })
        .map(|()| shape(&component))
    };
    let shapes = (0..info.component_count.min(most))
        .map(|index| one(index).expect("a component"))
        .collect();
    refused(one(info.component_count));
    (info.width, info.height, shapes)
}

/// A cancellation handle.
pub fn cancellation() -> Handle<EmuellaJ2kCancel> {
    // SAFETY: The outputs have the types that are written.
    publish(emuella_j2k_cancel_destroy, |output, error| unsafe {
        emuella_j2k_cancel_create(output, error)
    })
    .expect("a cancellation handle")
}

/// All `count` entries of a list, then ranges of it that the choices give.
/// Those within the list are had, and those beyond it refused.
#[track_caller]
pub fn list<T: Copy>(
    count: usize,
    choices: &mut Choices<'_>,
    read: impl Fn(usize, usize, *mut T, *mut *mut EmuellaJ2kError) -> EmuellaJ2kStatus,
) -> Vec<T> {
    let range = |first, length| {
        let mut entries = vec![blank::<T>(); length];
        call(|error| read(first, length, entries.as_mut_ptr(), error)).map(|()| entries)
    };
    refused(range(count, 1));
    let first = usize::from(choices.byte());
    let length = usize::from(choices.below(4));
    if first + length <= count {
        assert!(range(first, length).is_ok());
    } else {
        refused(range(first, length));
    }
    range(0, count).expect("a list of the length that was said")
}
