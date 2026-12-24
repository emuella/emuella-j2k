//! A decode stops when it is asked to, from anywhere, and its decoder goes on.

use super::*;
use crate::files::tests::{decode_with, positioned_create};
use crate::tests::{
    TestSource, container_create, described_file, general_create, general_source, take_refusal,
};
use static_assertions::assert_impl_all;
use std::sync::atomic::AtomicUsize;

assert_impl_all!(CancelState: Send, Sync);

const STOPPED: [u8; 2] = [EMUELLA_J2K_STATUS_CANCELLED as u8, 0];

struct Flag(*mut EmuellaJ2kCancel);

impl Flag {
    fn new() -> Self {
        let mut cancel = ptr::null_mut();
        let mut error = ptr::null_mut();
        // SAFETY: The outputs are local storage.
        let status = unsafe { emuella_j2k_cancel_create(&mut cancel, &mut error) };
        assert_eq!(status, EMUELLA_J2K_STATUS_OK);
        assert!(!cancel.is_null() && error.is_null());
        Self(cancel)
    }

    fn request(&self) {
        // SAFETY: The handle is live until dropped.
        assert_eq!(unsafe { emuella_j2k_cancel_request(self.0) }, 0);
    }

    fn reset(&self) {
        // SAFETY: The handle is live until dropped.
        assert_eq!(unsafe { emuella_j2k_cancel_reset(self.0) }, 0);
    }
}

impl Drop for Flag {
    fn drop(&mut self) {
        // SAFETY: Every call that has the handle has returned.
        unsafe { emuella_j2k_cancel_destroy(self.0) };
    }
}

fn decode_general(
    decoder: *const EmuellaJ2kGeneralDecoder,
    request: &EmuellaJ2kGeneralDecodeRequestV0,
    cancel: *const EmuellaJ2kCancel,
) -> Result<Vec<Vec<u8>>, [u8; 2]> {
    let mut image = ptr::dangling_mut();
    let mut error = ptr::null_mut();
    // SAFETY: The tests keep the handles live; the rest is disjoint local storage.
    unsafe {
        let status = emuella_j2k_general_decode_cancellable(
            decoder, request, cancel, &mut image, &mut error,
        );
        if status != EMUELLA_J2K_STATUS_OK {
            assert!(image.is_null());
            return Err(take_refusal(error));
        }
        let state = handle_ref::<EmuellaJ2kImage, ImageState>(image, "image");
        let data = state.map(|state| state.image.data.clone()).ok().unwrap();
        emuella_j2k_image_destroy(image);
        let ImageData::Planes(planes) = data else {
            panic!("planar output")
        };
        Ok(planes)
    }
}

fn general_request_of_threads(max_threads: u32) -> EmuellaJ2kGeneralDecodeRequestV0 {
    EmuellaJ2kGeneralDecodeRequestV0 {
        struct_size: size_of::<EmuellaJ2kGeneralDecodeRequestV0>(),
        abi_version: EMUELLA_J2K_ABI_VERSION,
        max_threads,
        ..Default::default()
    }
}

/// The codestream of the described file: nine tiles of three components.
fn codestream() -> Vec<u8> {
    let file = described_file();
    let at = file.windows(4).position(|kind| kind == b"jp2c").unwrap();
    let length = u32::from_be_bytes(file[at - 4..at].try_into().unwrap()) as usize;
    file[at + 4..at - 4 + length].to_vec()
}

#[test]
fn a_general_decode_stops_before_it_starts() {
    let mut source = general_source(&codestream());
    // SAFETY: The source outlives the decoder, which is destroyed below.
    let (status, decoder) = unsafe { general_create(&mut source, None) };
    assert_eq!(status, EMUELLA_J2K_STATUS_OK);
    source.reads.lock().unwrap().clear();
    let cancel = Flag::new();
    let request = general_request_of_threads(0);
    let expected = decode_general(decoder, &request, ptr::null()).unwrap();
    assert_eq!(
        decode_general(decoder, &request, cancel.0),
        Ok(expected.clone())
    );
    source.reads.lock().unwrap().clear();
    cancel.request();
    for threads in [0, 1, 4] {
        let request = general_request_of_threads(threads);
        assert_eq!(decode_general(decoder, &request, cancel.0), Err(STOPPED));
    }
    assert!(source.reads.lock().unwrap().is_empty());
    // A request that is refused says why.
    let wrong = EmuellaJ2kGeneralDecodeRequestV0 {
        window: 9,
        ..request
    };
    assert_eq!(
        decode_general(decoder, &wrong, cancel.0),
        Err([EMUELLA_J2K_STATUS_INVALID_ARGUMENT as u8, 0])
    );
    cancel.reset();
    assert_eq!(decode_general(decoder, &request, cancel.0), Ok(expected));
    // SAFETY: Every call has returned.
    unsafe { emuella_j2k_general_decoder_destroy(decoder) };
}

/// A source whose callback asks the operation that reads it to stop, once it
/// has read so many times.
struct StoppingSource {
    inner: Box<TestSource>,
    cancel: *mut EmuellaJ2kCancel,
    left: AtomicUsize,
    reads: AtomicUsize,
}

unsafe extern "C" fn stopping_read_at(
    context: *mut c_void,
    offset: u64,
    destination: *mut u8,
    length: usize,
) -> EmuellaJ2kStatus {
    // SAFETY: The test keeps its source live until the decoder is destroyed,
    // and passes the writable destination on as it came.
    unsafe {
        let source = &*context.cast::<StoppingSource>();
        source.reads.fetch_add(1, Ordering::Relaxed);
        if source.left.fetch_sub(1, Ordering::Relaxed) == 1 {
            assert_eq!(emuella_j2k_cancel_request(source.cancel), 0);
        }
        let inner = ptr::from_ref(&*source.inner).cast_mut().cast();
        crate::tests::test_read_at(inner, offset, destination, length)
    }
}

#[test]
fn a_decode_stops_from_its_source_callback() {
    let cancel = Flag::new();
    let bytes = codestream();
    let source = StoppingSource {
        inner: general_source(&bytes),
        cancel: cancel.0,
        left: AtomicUsize::new(usize::MAX),
        reads: AtomicUsize::new(0),
    };
    let descriptor = EmuellaJ2kSourceV0 {
        struct_size: size_of::<EmuellaJ2kSourceV0>(),
        abi_version: EMUELLA_J2K_ABI_VERSION,
        reserved: 0,
        length: bytes.len() as u64,
        context: ptr::from_ref(&source).cast_mut().cast(),
        read_at: Some(stopping_read_at),
    };
    let mut decoder = ptr::null_mut();
    // SAFETY: The source outlives the decoder, which is destroyed below.
    let status = unsafe {
        emuella_j2k_general_decoder_create(&descriptor, ptr::null(), &mut decoder, ptr::null_mut())
    };
    assert_eq!(status, EMUELLA_J2K_STATUS_OK);
    let request = general_request_of_threads(1);
    source.reads.store(0, Ordering::Relaxed);
    let expected = decode_general(decoder, &request, cancel.0).unwrap();
    let all = source.reads.swap(0, Ordering::Relaxed);
    assert!(all >= 9, "{all} reads of nine tiles");
    source.left.store(2, Ordering::Relaxed);
    assert_eq!(decode_general(decoder, &request, cancel.0), Err(STOPPED));
    let some = source.reads.load(Ordering::Relaxed);
    assert!((2..all).contains(&some), "{some} of {all} reads");
    cancel.reset();
    assert_eq!(decode_general(decoder, &request, cancel.0), Ok(expected));
    // SAFETY: Every call has returned.
    unsafe { emuella_j2k_general_decoder_destroy(decoder) };
}

#[test]
fn a_decode_stops_from_another_thread() {
    let mut source = general_source(&codestream());
    // SAFETY: The source outlives the decoder, which is destroyed below.
    let (status, decoder) = unsafe { general_create(&mut source, None) };
    assert_eq!(status, EMUELLA_J2K_STATUS_OK);
    let cancel = Flag::new();
    let addresses = (decoder.expose_provenance(), cancel.0.expose_provenance());
    let started = std::sync::Barrier::new(4);
    std::thread::scope(|scope| {
        // One handle stops every operation that has it.
        let running: Vec<_> = (0..3)
            .map(|_| {
                let started = &started;
                scope.spawn(move || {
                    let decoder = ptr::with_exposed_provenance(addresses.0);
                    let cancel = ptr::with_exposed_provenance(addresses.1);
                    let request = general_request_of_threads(1);
                    started.wait();
                    // Until the request is seen, each decode is whole.
                    loop {
                        if let Err(refusal) = decode_general(decoder, &request, cancel) {
                            return refusal;
                        }
                    }
                })
            })
            .collect();
        started.wait();
        std::thread::sleep(std::time::Duration::from_millis(20));
        cancel.request();
        for running in running {
            assert_eq!(running.join().unwrap(), STOPPED);
        }
    });
    // SAFETY: Every call has returned.
    unsafe { emuella_j2k_general_decoder_destroy(decoder) };
}

#[test]
fn a_file_decode_stops_and_its_decoder_goes_on() {
    let mut source = general_source(&described_file());
    let cancel = Flag::new();
    // SAFETY: The source outlives both decoders, which are destroyed below.
    let decoders = unsafe {
        [
            container_create(&mut source, None),
            positioned_create(&mut source, None, None),
        ]
    };
    let icc = EmuellaJ2kIccOptionsV0 {
        struct_size: size_of::<EmuellaJ2kIccOptionsV0>(),
        abi_version: EMUELLA_J2K_ABI_VERSION,
        any_profile_intent: EMUELLA_J2K_ICC_INTENT_PERCEPTUAL,
        ..Default::default()
    };
    for (status, decoder, _) in decoders {
        assert_eq!(status, EMUELLA_J2K_STATUS_OK);
        for (mode, icc) in [
            (EMUELLA_J2K_DECODE_MODE_RENDERED, Some(&icc)),
            (EMUELLA_J2K_DECODE_MODE_COMPONENTS, None),
        ] {
            let request = EmuellaJ2kContainerDecodeRequestV0 {
                struct_size: size_of::<EmuellaJ2kContainerDecodeRequestV0>(),
                abi_version: EMUELLA_J2K_ABI_VERSION,
                mode,
                ..Default::default()
            };
            let expected = decode_with(decoder, &request, icc, cancel.0).unwrap();
            cancel.request();
            assert_eq!(decode_with(decoder, &request, icc, cancel.0), Err(STOPPED));
            assert_eq!(
                decode_with(decoder, &request, icc, ptr::null()).as_ref(),
                Ok(&expected)
            );
            cancel.reset();
            assert_eq!(decode_with(decoder, &request, icc, cancel.0), Ok(expected));
        }
        // SAFETY: Every call has returned.
        unsafe { emuella_j2k_container_decoder_destroy(decoder) };
    }
}

#[test]
fn null_handles_are_refused() {
    let invalid = EMUELLA_J2K_STATUS_INVALID_ARGUMENT;
    // SAFETY: Null pointers are refused before access, and destroying one does nothing.
    unsafe {
        assert_eq!(emuella_j2k_cancel_request(ptr::null()), invalid);
        assert_eq!(emuella_j2k_cancel_reset(ptr::null()), invalid);
        let status = emuella_j2k_cancel_create(ptr::null_mut(), ptr::null_mut());
        assert_eq!(status, invalid);
        emuella_j2k_cancel_destroy(ptr::null_mut());
    }
}

#[test]
fn a_panic_stays_inside_the_library() {
    let mut source = general_source(&codestream());
    let mut file = general_source(&described_file());
    let cancel = Flag::new();
    // SAFETY: The sources outlive the decoders, which are destroyed below.
    let (general, container) = unsafe {
        (
            general_create(&mut source, None).1,
            positioned_create(&mut file, None, None).1,
        )
    };
    let request = EmuellaJ2kContainerDecodeRequestV0 {
        struct_size: size_of::<EmuellaJ2kContainerDecodeRequestV0>(),
        abi_version: EMUELLA_J2K_ABI_VERSION,
        mode: EMUELLA_J2K_DECODE_MODE_COMPONENTS,
        ..Default::default()
    };
    let panicked = [EMUELLA_J2K_STATUS_PANIC as u8, 0];
    FORCE_DECODE_PANIC.with(|force| force.set(true));
    let actual = decode_general(general, &general_request_of_threads(0), cancel.0);
    assert_eq!(actual, Err(panicked));
    FORCE_DECODE_PANIC.with(|force| force.set(true));
    let actual = decode_with(container, &request, None, cancel.0);
    assert_eq!(actual, Err(panicked));
    decode_general(general, &general_request_of_threads(0), cancel.0).unwrap();
    decode_with(container, &request, None, cancel.0).unwrap();
    // SAFETY: Every call has returned.
    unsafe {
        emuella_j2k_general_decoder_destroy(general);
        emuella_j2k_container_decoder_destroy(container);
    }
}
