//! A file that is read on demand gives what it gives in memory, and the options
//! and metadata of a file are the facade's.

use super::*;
use crate::tests::{
    CONTAINER_CASES, TestSource, colored_file, container_create, container_fixtures,
    container_request_for, described_file, described_options, expected_refusal, general_source,
    source_descriptor, take_refusal,
};
use emuella_j2k::{FileColor, FileFormat, decode, decode_rendered_partial, read_file_metadata};
use static_assertions::assert_impl_all;

assert_impl_all!(FileMetadataState: Send, Sync);

pub(crate) type Refusal = [u8; 2];

// SAFETY: the source must stay live and unchanged until the returned decoder
// is destroyed.
pub(crate) unsafe fn positioned_create(
    source: &mut TestSource,
    boxes: Option<&EmuellaJ2kBoxLimitsV0>,
    index: Option<&EmuellaJ2kSourceIndexOptionsV0>,
) -> (
    EmuellaJ2kStatus,
    *mut EmuellaJ2kContainerDecoder,
    *mut EmuellaJ2kError,
) {
    let descriptor = source_descriptor(source);
    let mut decoder = ptr::dangling_mut();
    let mut error = ptr::null_mut();
    // SAFETY: The caller keeps the source live; the rest is disjoint local storage.
    let status = unsafe {
        emuella_j2k_container_decoder_create_positioned(
            &descriptor,
            boxes.map_or(ptr::null(), ptr::from_ref),
            index.map_or(ptr::null(), ptr::from_ref),
            &mut decoder,
            &mut error,
        )
    };
    assert_eq!(status == EMUELLA_J2K_STATUS_OK, !decoder.is_null());
    (status, decoder, error)
}

/// Decoders of one file both ways, and the source that one of them reads.
struct Both {
    source: Box<TestSource>,
    memory: *mut EmuellaJ2kContainerDecoder,
    positioned: *mut EmuellaJ2kContainerDecoder,
}

impl Both {
    fn new(bytes: &[u8]) -> Self {
        let mut source = general_source(bytes);
        // SAFETY: The source stays in its box until both decoders are destroyed.
        let (memory, positioned) = unsafe {
            (
                container_create(&mut source, None),
                positioned_create(&mut source, None, None),
            )
        };
        assert_eq!((memory.0, positioned.0), (0, 0));
        Self {
            source,
            memory: memory.1,
            positioned: positioned.1,
        }
    }

    fn decoders(&self) -> [*mut EmuellaJ2kContainerDecoder; 2] {
        [self.memory, self.positioned]
    }
}

impl Drop for Both {
    fn drop(&mut self) {
        for decoder in self.decoders() {
            // SAFETY: Every call on the decoder has returned.
            unsafe { emuella_j2k_container_decoder_destroy(decoder) };
        }
    }
}

fn whole(mode: u8) -> EmuellaJ2kContainerDecodeRequestV0 {
    EmuellaJ2kContainerDecodeRequestV0 {
        struct_size: size_of::<EmuellaJ2kContainerDecodeRequestV0>(),
        abi_version: EMUELLA_J2K_ABI_VERSION,
        mode,
        ..Default::default()
    }
}

fn icc(intent: u8, compensation: u8) -> EmuellaJ2kIccOptionsV0 {
    EmuellaJ2kIccOptionsV0 {
        struct_size: size_of::<EmuellaJ2kIccOptionsV0>(),
        abi_version: EMUELLA_J2K_ABI_VERSION,
        reserved: 0,
        any_profile_intent: intent,
        black_point_compensation: compensation,
        reserved_bytes: [0; 6],
    }
}

pub(crate) fn box_limits_of(max_bytes: u64, max_boxes: u32) -> EmuellaJ2kBoxLimitsV0 {
    EmuellaJ2kBoxLimitsV0 {
        struct_size: size_of::<EmuellaJ2kBoxLimitsV0>(),
        abi_version: EMUELLA_J2K_ABI_VERSION,
        reserved: 0,
        max_bytes,
        max_boxes,
        reserved_word: 0,
    }
}

/// Decode, and take the image out of its handle.
pub(crate) fn decode_with(
    decoder: *const EmuellaJ2kContainerDecoder,
    request: &EmuellaJ2kContainerDecodeRequestV0,
    icc: Option<&EmuellaJ2kIccOptionsV0>,
    cancel: *const EmuellaJ2kCancel,
) -> Result<Image, Refusal> {
    let mut image = ptr::dangling_mut();
    let mut error = ptr::null_mut();
    // SAFETY: The tests keep the handles live; the rest is disjoint local storage.
    let status = unsafe {
        emuella_j2k_container_decode_with(
            decoder,
            request,
            icc.map_or(ptr::null(), ptr::from_ref),
            cancel,
            &mut image,
            &mut error,
        )
    };
    if status != EMUELLA_J2K_STATUS_OK {
        assert!(image.is_null());
        // SAFETY: A failed call publishes one live error handle.
        return Err(unsafe { take_refusal(error) });
    }
    assert!(error.is_null());
    // SAFETY: The image is live, and released once.
    unsafe {
        let state = handle_ref::<EmuellaJ2kImage, ImageState>(image, "image");
        let taken = state.map(|state| state.image.clone()).ok().unwrap();
        emuella_j2k_image_destroy(image);
        Ok(taken)
    }
}

/// Take a rendered description from its opaque handle as in `decode_with`.
fn describe_rendered(
    decoder: *const EmuellaJ2kContainerDecoder,
    request: &EmuellaJ2kContainerDecodeRequestV0,
    icc: Option<&EmuellaJ2kIccOptionsV0>,
) -> Result<(ImageInfo, Vec<ComponentInfo>), Refusal> {
    let mut inspection = ptr::dangling_mut();
    let mut error = ptr::null_mut();
    // SAFETY: The tests keep the decoder live. Other arguments use disjoint local storage.
    let status = unsafe {
        emuella_j2k_container_decoder_describe_rendered(
            decoder,
            request,
            icc.map_or(ptr::null(), ptr::from_ref),
            &mut inspection,
            &mut error,
        )
    };
    if status != EMUELLA_J2K_STATUS_OK {
        assert!(inspection.is_null());
        // SAFETY: A failed call publishes one live error handle.
        return Err(unsafe { take_refusal(error) });
    }
    assert!(error.is_null() && !inspection.is_null());
    // SAFETY: The inspection stays live until its contents have been copied.
    unsafe {
        let state = handle_ref::<EmuellaJ2kInspection, InspectionState>(inspection, "inspection")
            .ok()
            .unwrap();
        let answer = (state.image.clone(), state.components.clone());
        emuella_j2k_inspection_destroy(inspection);
        Ok(answer)
    }
}

#[test]
fn rendered_descriptions_match_the_facade_without_reading_packets() {
    for fixture in container_fixtures() {
        let both = Both::new(&fixture.bytes);
        both.source.reads.lock().unwrap().clear();
        for case in CONTAINER_CASES.iter().filter(|case| case.rendered) {
            let request = container_request_for(case);
            let expected = case
                .facade(&fixture.bytes)
                .map(|image| (image.info, image.component_info))
                .map_err(|error| expected_refusal(&error));
            for decoder in both.decoders() {
                assert_eq!(
                    describe_rendered(decoder, &request, None),
                    expected,
                    "{}",
                    fixture.name
                );
            }
        }
        assert!(both.source.reads.lock().unwrap().is_empty());
    }
}

#[test]
fn rendered_descriptions_enforce_mode_limits_and_request_validation() {
    let fixture = container_fixtures()
        .into_iter()
        .find(|item| item.name == "container-sycc")
        .unwrap();
    let both = Both::new(&fixture.bytes);
    both.source.reads.lock().unwrap().clear();
    for decoder in both.decoders() {
        let invalid = Err([EMUELLA_J2K_STATUS_INVALID_ARGUMENT as u8, 0]);
        assert_eq!(
            describe_rendered(decoder, &whole(EMUELLA_J2K_DECODE_MODE_COMPONENTS), None),
            invalid
        );
        for index in [0, 5, 7] {
            let mut request = container_request_for(&CONTAINER_CASES[index]);
            request.max_output_samples = 1;
            assert_eq!(
                describe_rendered(decoder, &request, None),
                Err([EMUELLA_J2K_STATUS_RESOURCE_LIMIT as u8, 0])
            );
            request.reserved = 1;
            assert_eq!(describe_rendered(decoder, &request, None), invalid);
        }
    }
    assert!(both.source.reads.lock().unwrap().is_empty());
}

fn shape_with(
    decoder: *const EmuellaJ2kContainerDecoder,
    icc: Option<&EmuellaJ2kIccOptionsV0>,
) -> Result<[u32; 5], Refusal> {
    let mut shape = EmuellaJ2kRenderedShapeV0::default();
    let mut error = ptr::null_mut();
    // SAFETY: As in `decode_with`.
    let status = unsafe {
        emuella_j2k_container_decoder_rendered_shape_with(
            decoder,
            icc.map_or(ptr::null(), ptr::from_ref),
            &mut shape,
            &mut error,
        )
    };
    if status != EMUELLA_J2K_STATUS_OK {
        // SAFETY: A failed call publishes one live error handle.
        return Err(unsafe { take_refusal(error) });
    }
    Ok([
        shape.width,
        shape.height,
        shape.codestream_components.into(),
        shape.output_components.into(),
        shape.color_model.into(),
    ])
}

const UNADMITTED: Refusal = [3, EMUELLA_J2K_FEATURE_COLOR_MODEL];

#[test]
fn icc_options_render_what_the_facade_does() {
    let profile = crate::tests::described_icc_profile();
    let any = Both::new(&described_file());
    let restricted = colored_file(FileFormat::Jp2, FileColor::RestrictedIccProfile(&profile));
    let restricted = Both::new(&restricted);
    let rendered = whole(EMUELLA_J2K_DECODE_MODE_RENDERED);
    let intents = [
        (
            EMUELLA_J2K_ICC_INTENT_PERCEPTUAL,
            IccRenderingIntent::Perceptual,
        ),
        (
            EMUELLA_J2K_ICC_INTENT_MEDIA_RELATIVE_COLORIMETRIC,
            IccRenderingIntent::MediaRelativeColorimetric,
        ),
        (
            EMUELLA_J2K_ICC_INTENT_SATURATION,
            IccRenderingIntent::Saturation,
        ),
        (
            EMUELLA_J2K_ICC_INTENT_ABSOLUTE_COLORIMETRIC,
            IccRenderingIntent::IccAbsoluteColorimetric,
        ),
    ];
    // A profile that Part 1 admits needs no option, and no option changes it.
    let admitted = decode(
        &restricted.source.bytes,
        &DecodeOptions::default().with_target_layout(ComponentLayout::Planar),
    )
    .unwrap();
    for decoder in restricted.decoders() {
        for icc in [None, Some(&icc(0, 0)), Some(&icc(1, 1))] {
            let image = decode_with(decoder, &rendered, icc, ptr::null());
            assert_eq!(image.as_ref(), Ok(&admitted));
        }
    }
    for decoder in any.decoders() {
        for icc in [None, Some(&icc(0, 0))] {
            assert_eq!(
                decode_with(decoder, &rendered, icc, ptr::null()),
                Err(UNADMITTED)
            );
            assert_eq!(shape_with(decoder, icc), Err(UNADMITTED));
            assert_eq!(describe_rendered(decoder, &rendered, icc), Err(UNADMITTED));
        }
        for (raw, intent) in intents {
            for compensation in [false, true] {
                let options = DecodeOptions::default()
                    .with_target_layout(ComponentLayout::Planar)
                    .with_any_icc_profile(Some(intent))
                    .with_icc_black_point_compensation(compensation);
                let expected = decode(&any.source.bytes, &options);
                // The facade has no black point for the ICC-absolute intent.
                let absolute = raw == EMUELLA_J2K_ICC_INTENT_ABSOLUTE_COLORIMETRIC;
                assert_eq!(expected.is_ok(), !(absolute && compensation), "{intent:?}");
                let icc = icc(raw, compensation.into());
                let actual = decode_with(decoder, &rendered, Some(&icc), ptr::null());
                let expected = expected.map_err(|error| expected_refusal(&error));
                assert_eq!(actual, expected, "{intent:?} {compensation}");
                assert_eq!(
                    describe_rendered(decoder, &rendered, Some(&icc)),
                    expected.map(|image| (image.info, image.component_info))
                );
                let shape = shape_with(decoder, Some(&icc));
                if actual.is_ok() {
                    let model = EMUELLA_J2K_COLOR_MODEL_RGB.into();
                    assert_eq!(shape, Ok([24, 20, 3, 3, model]));
                } else {
                    shape.unwrap_err();
                }
            }
        }
    }
}

#[test]
fn the_described_options_render() {
    let both = Both::new(&described_file());
    let expected = decode(&both.source.bytes, &described_options()).unwrap();
    let icc = icc(EMUELLA_J2K_ICC_INTENT_MEDIA_RELATIVE_COLORIMETRIC, 1);
    let rendered = whole(EMUELLA_J2K_DECODE_MODE_RENDERED);
    let actual = decode_with(both.positioned, &rendered, Some(&icc), ptr::null());
    assert_eq!(actual, Ok(expected));
}

#[test]
fn rendered_parts_take_the_icc_options() {
    let both = Both::new(&described_file());
    let rendered = whole(EMUELLA_J2K_DECODE_MODE_RENDERED);
    let window = EmuellaJ2kContainerDecodeRequestV0 {
        window: EMUELLA_J2K_WINDOW_REGION,
        x: 5,
        y: 3,
        width: 11,
        height: 9,
        ..rendered
    };
    let reduced = EmuellaJ2kContainerDecodeRequestV0 {
        discard_levels: 1,
        ..window
    };
    let part = PartialDecodeOptions::default()
        .with_target_layout(ComponentLayout::Planar)
        .with_region(Some(Region {
            x: 5,
            y: 3,
            width: 11,
            height: 9,
        }));
    let lower = part
        .clone()
        .with_resolution(ResolutionLevel::Reduced { discard_levels: 1 });
    for (request, options) in [(&window, part), (&reduced, lower)] {
        // The facade has no black point for the ICC-absolute intent, so its
        // refusal shows that both options arrive.
        for (raw, intent, compensation) in [
            (
                EMUELLA_J2K_ICC_INTENT_MEDIA_RELATIVE_COLORIMETRIC,
                IccRenderingIntent::MediaRelativeColorimetric,
                true,
            ),
            (
                EMUELLA_J2K_ICC_INTENT_ABSOLUTE_COLORIMETRIC,
                IccRenderingIntent::IccAbsoluteColorimetric,
                false,
            ),
            (
                EMUELLA_J2K_ICC_INTENT_ABSOLUTE_COLORIMETRIC,
                IccRenderingIntent::IccAbsoluteColorimetric,
                true,
            ),
        ] {
            let options = options
                .clone()
                .with_any_icc_profile(Some(intent))
                .with_icc_black_point_compensation(compensation);
            let expected = decode_rendered_partial(&both.source.bytes, &options);
            let absolute = raw == EMUELLA_J2K_ICC_INTENT_ABSOLUTE_COLORIMETRIC;
            assert_eq!(expected.is_ok(), !(absolute && compensation));
            let expected = expected.map_err(|error| expected_refusal(&error));
            for decoder in both.decoders() {
                let icc = icc(raw, compensation.into());
                let actual = decode_with(decoder, request, Some(&icc), ptr::null());
                assert_eq!(actual, expected, "{options:?}");
                assert_eq!(
                    describe_rendered(decoder, request, Some(&icc)),
                    expected
                        .clone()
                        .map(|image| (image.info, image.component_info))
                );
            }
        }
        for decoder in both.decoders() {
            for icc in [None, Some(&icc(0, 0))] {
                assert_eq!(
                    decode_with(decoder, request, icc, ptr::null()),
                    Err(UNADMITTED)
                );
            }
        }
    }
}

#[test]
fn icc_options_are_refused_where_nothing_uses_them() {
    let both = Both::new(&described_file());
    let invalid = Err([EMUELLA_J2K_STATUS_INVALID_ARGUMENT as u8, 0]);
    let rendered = whole(EMUELLA_J2K_DECODE_MODE_RENDERED);
    let given = icc(EMUELLA_J2K_ICC_INTENT_PERCEPTUAL, 0);
    for decoder in both.decoders() {
        for wrong in [
            icc(5, 0),
            icc(0, 1),
            icc(1, 2),
            EmuellaJ2kIccOptionsV0 {
                reserved_bytes: [0, 0, 0, 0, 0, 1],
                ..given
            },
            EmuellaJ2kIccOptionsV0 {
                reserved: 1,
                ..given
            },
            EmuellaJ2kIccOptionsV0 {
                abi_version: 1,
                ..given
            },
            EmuellaJ2kIccOptionsV0 {
                struct_size: size_of::<EmuellaJ2kIccOptionsV0>() - 1,
                ..given
            },
        ] {
            assert_eq!(
                decode_with(decoder, &rendered, Some(&wrong), ptr::null()),
                invalid
            );
            assert_eq!(
                describe_rendered(decoder, &rendered, Some(&wrong)),
                Err([1, 0])
            );
            assert_eq!(
                shape_with(decoder, Some(&wrong)),
                Err(invalid.clone().unwrap_err())
            );
        }
        let components = whole(EMUELLA_J2K_DECODE_MODE_COMPONENTS);
        assert_eq!(
            decode_with(decoder, &components, Some(&given), ptr::null()),
            invalid
        );
        // Options that ask for nothing are as none.
        assert!(decode_with(decoder, &components, Some(&icc(0, 0)), ptr::null()).is_ok());
    }
}

/// The described file with a box that no reader knows in front of its
/// codestream, larger than all the rest.
fn padded() -> Vec<u8> {
    let file = described_file();
    let at = file.windows(4).position(|kind| kind == b"jp2c").unwrap() - 4;
    let padding = 1_000_000_u32;
    [
        &file[..at],
        &(padding + 8).to_be_bytes(),
        b"free",
        &vec![9; padding as usize],
        &file[at..],
    ]
    .concat()
}

#[test]
fn a_positioned_decoder_reads_what_a_request_needs() {
    let file = padded();
    let mut source = general_source(&file);
    let read = |source: &TestSource| {
        let mut reads = source.reads.lock().unwrap();
        let bytes: usize = reads.iter().map(|(_, length)| length).sum();
        reads.clear();
        bytes
    };
    // SAFETY: The source outlives the decoder, which is destroyed below.
    let (status, decoder, _) = unsafe { positioned_create(&mut source, None, None) };
    assert_eq!(status, EMUELLA_J2K_STATUS_OK);
    let opened = read(&source);
    assert!(opened > 0 && opened < 4000, "{opened} bytes to open");

    let components = whole(EMUELLA_J2K_DECODE_MODE_COMPONENTS);
    let image = decode_with(decoder, &components, None, ptr::null()).unwrap();
    let all = read(&source);
    let tile = EmuellaJ2kContainerDecodeRequestV0 {
        window: EMUELLA_J2K_WINDOW_TILE,
        tile_x: 1,
        tile_y: 1,
        ..components
    };
    let part = decode_with(decoder, &tile, None, ptr::null()).unwrap();
    let one = read(&source);
    assert_eq!((image.info.width, part.info.width), (24, 8));
    assert!(
        one > 0 && one * 4 < all && all < 4000,
        "{one} of {all} bytes"
    );

    // A decode reports a source that fails, and then one that does not.
    source.fail_reads = true;
    assert_eq!(
        decode_with(decoder, &tile, None, ptr::null()),
        Err([EMUELLA_J2K_STATUS_SOURCE_IO as u8, 0])
    );
    source.fail_reads = false;
    assert_eq!(decode_with(decoder, &tile, None, ptr::null()), Ok(part));
    // SAFETY: Every call has returned.
    unsafe { emuella_j2k_container_decoder_destroy(decoder) };

    // The file in memory is bounded, and this one is not.
    let small = EmuellaJ2kContainerOptionsV0 {
        struct_size: size_of::<EmuellaJ2kContainerOptionsV0>(),
        abi_version: EMUELLA_J2K_ABI_VERSION,
        reserved: 0,
        max_file_bytes: 1_000_000,
    };
    // SAFETY: The source is live for the call, which publishes a live error.
    let refused = unsafe {
        let (status, decoder, error) = container_create(&mut source, Some(&small));
        assert!(decoder.is_null());
        (status, take_refusal(error))
    };
    assert_eq!(refused.0, EMUELLA_J2K_STATUS_RESOURCE_LIMIT);
}

type Outcome = Result<(Result<Image, Refusal>, Result<[u32; 5], Refusal>), Refusal>;

/// Open `bytes` both ways, and give the components and rendered shape of each.
fn outcomes(bytes: &[u8]) -> [Outcome; 2] {
    let mut source = general_source(bytes);
    // SAFETY: The source is live until the decoders are destroyed below.
    let opened = unsafe {
        [
            container_create(&mut source, None),
            positioned_create(&mut source, None, None),
        ]
    };
    opened.map(|(status, decoder, error)| {
        if status != EMUELLA_J2K_STATUS_OK {
            // SAFETY: A failed call publishes one live error handle.
            return Err(unsafe { take_refusal(error) });
        }
        let request = whole(EMUELLA_J2K_DECODE_MODE_COMPONENTS);
        let components = decode_with(decoder, &request, None, ptr::null());
        let shape = shape_with(decoder, Some(&icc(EMUELLA_J2K_ICC_INTENT_PERCEPTUAL, 0)));
        // SAFETY: Every call has returned.
        unsafe { emuella_j2k_container_decoder_destroy(decoder) };
        Ok((components, shape))
    })
}

/// Whether the components were decoded.
fn decodes(outcome: &Outcome) -> bool {
    outcome.as_ref().is_ok_and(|(image, _)| image.is_ok())
}

#[test]
fn truncated_and_damaged_files_fail_closed() {
    let file = described_file();
    let at = file.windows(4).position(|kind| kind == b"jp2c").unwrap() + 4;
    assert!(outcomes(&file).iter().all(decodes));
    for length in 0..file.len() {
        let [memory, positioned] = outcomes(&file[..length]);
        let context = format!("{length} of {} bytes", file.len());
        assert!(!decodes(&memory) && !decodes(&positioned), "{context}");
        for refusal in [&memory, &positioned]
            .into_iter()
            .filter_map(|all| all.as_ref().err())
        {
            assert_ne!(refusal[0], EMUELLA_J2K_STATUS_SOURCE_IO as u8, "{context}");
            assert_ne!(refusal[0], EMUELLA_J2K_STATUS_INTERNAL as u8, "{context}");
        }
    }
    for position in 0..at {
        for value in [0, 0xff] {
            let mut damaged = file.clone();
            damaged[position] = value;
            let [memory, positioned] = outcomes(&damaged);
            // What both open they decode alike, and what one refuses the other
            // does, for the same reason.
            assert_eq!(memory, positioned, "byte {position} as {value}");
        }
    }
}

/// Bytes of the four metadata boxes, in front of the codestream's box.
const METADATA_BYTES: usize = (8 + 4) + (8 + 16 + 5) + (8 + (8 + 2 + 32) + (8 + 4 + 25)) + (8 + 4);

/// What `max_boxes` counts in [`described_file`].
pub(crate) const LEAST_BOXES: u32 = 11;

#[test]
fn box_and_index_limits_hold() {
    let file = described_file();
    let mut source = general_source(&file);
    let mut open = |boxes: Option<EmuellaJ2kBoxLimitsV0>,
                    index: Option<EmuellaJ2kSourceIndexOptionsV0>| {
        // SAFETY: The source is live until the decoder is destroyed.
        unsafe {
            let (status, decoder, error) =
                positioned_create(&mut source, boxes.as_ref(), index.as_ref());
            emuella_j2k_container_decoder_destroy(decoder);
            if status == EMUELLA_J2K_STATUS_OK {
                Ok(())
            } else {
                Err(take_refusal(error))
            }
        }
    };
    let limited = Err([EMUELLA_J2K_STATUS_RESOURCE_LIMIT as u8, 0]);
    let invalid = Err([EMUELLA_J2K_STATUS_INVALID_ARGUMENT as u8, 0]);
    assert_eq!(open(Some(box_limits_of(0, 0)), None), Ok(()));
    // The signature, File Type, JP2 Header, codestream and four of metadata,
    // then a brand and two boxes in the JP2 Header box.
    assert_eq!(open(Some(box_limits_of(0, LEAST_BOXES)), None), Ok(()));
    assert_eq!(open(Some(box_limits_of(0, LEAST_BOXES - 1)), None), limited);
    assert_eq!(open(Some(box_limits_of(16, 0)), None), limited);
    assert_eq!(open(Some(box_limits_of(u64::MAX, u32::MAX)), None), Ok(()));
    for wrong in [
        EmuellaJ2kBoxLimitsV0 {
            reserved_word: 1,
            ..box_limits_of(0, 0)
        },
        EmuellaJ2kBoxLimitsV0 {
            reserved: 1,
            ..box_limits_of(0, 0)
        },
        EmuellaJ2kBoxLimitsV0 {
            struct_size: 16,
            ..box_limits_of(0, 0)
        },
    ] {
        assert_eq!(open(Some(wrong), None), invalid);
    }
    let index = EmuellaJ2kSourceIndexOptionsV0 {
        struct_size: size_of::<EmuellaJ2kSourceIndexOptionsV0>(),
        abi_version: EMUELLA_J2K_ABI_VERSION,
        reserved: 0,
        max_header_bytes: 4096,
        max_markers: 100,
        max_tile_parts: 9,
    };
    assert_eq!(open(None, Some(index)), Ok(()));
    let few = EmuellaJ2kSourceIndexOptionsV0 {
        max_tile_parts: 8,
        ..index
    };
    assert!(open(None, Some(few)).is_err());
    let none = EmuellaJ2kSourceIndexOptionsV0 {
        max_tile_parts: 0,
        ..index
    };
    assert_eq!(open(None, Some(none)), invalid);
}

#[test]
fn only_files_are_opened_and_null_is_refused() {
    let codestream = {
        let file = described_file();
        let at = file.windows(4).position(|kind| kind == b"jp2c").unwrap() + 4;
        file[at..].to_vec()
    };
    let [memory, positioned] = outcomes(&codestream);
    assert_eq!(memory, Err([3, EMUELLA_J2K_FEATURE_INPUT_FORMAT]));
    assert_eq!(positioned, memory);

    let mut decoder = ptr::dangling_mut();
    // SAFETY: Null pointers are refused before access; the outputs are local storage.
    unsafe {
        let invalid = EMUELLA_J2K_STATUS_INVALID_ARGUMENT;
        assert_eq!(
            emuella_j2k_container_decoder_create_positioned(
                ptr::null(),
                ptr::null(),
                ptr::null(),
                &mut decoder,
                ptr::null_mut(),
            ),
            invalid
        );
        assert!(decoder.is_null());
        let mut source = general_source(&described_file());
        let descriptor = source_descriptor(&mut source);
        assert_eq!(
            emuella_j2k_container_decoder_create_positioned(
                &descriptor,
                ptr::null(),
                ptr::null(),
                ptr::null_mut(),
                ptr::null_mut(),
            ),
            invalid
        );
        assert!(source.reads.lock().unwrap().is_empty());
    }
    let invalid = Err([EMUELLA_J2K_STATUS_INVALID_ARGUMENT as u8, 0]);
    let request = whole(EMUELLA_J2K_DECODE_MODE_COMPONENTS);
    assert_eq!(
        decode_with(ptr::null(), &request, None, ptr::null()),
        invalid
    );
}

#[test]
fn one_positioned_decoder_serves_concurrent_requests() {
    let both = Both::new(&described_file());
    let cases: Vec<_> = crate::tests::CONTAINER_CASES
        .iter()
        .map(container_request_for)
        .collect();
    let expected: Vec<_> = cases
        .iter()
        .map(|request| decode_with(both.memory, request, None, ptr::null()))
        .collect();
    assert!(expected.iter().filter(|result| result.is_ok()).count() > 1);
    let address = both.positioned.expose_provenance();
    std::thread::scope(|scope| {
        for thread in 0..4 {
            let (cases, expected) = (&cases, &expected);
            scope.spawn(move || {
                let decoder = ptr::with_exposed_provenance(address);
                for offset in 0..3 * cases.len() {
                    let at = (thread + offset) % cases.len();
                    let actual = decode_with(decoder, &cases[at], None, ptr::null());
                    assert_eq!(actual, expected[at], "case {at}");
                }
            });
        }
    });
}

fn read_metadata(
    bytes: &[u8],
    limits: Option<&EmuellaJ2kBoxLimitsV0>,
) -> Result<*mut EmuellaJ2kFileMetadata, Refusal> {
    let mut source = general_source(bytes);
    let descriptor = source_descriptor(&mut source);
    let mut metadata = ptr::dangling_mut();
    let mut error = ptr::null_mut();
    // SAFETY: The source is live for the call, after which nothing needs it.
    let status = unsafe {
        emuella_j2k_file_metadata_read(
            &descriptor,
            limits.map_or(ptr::null(), ptr::from_ref),
            &mut metadata,
            &mut error,
        )
    };
    if status == EMUELLA_J2K_STATUS_OK {
        return Ok(metadata);
    }
    assert!(metadata.is_null());
    // SAFETY: A failed call publishes one live error handle.
    Err(unsafe { take_refusal(error) })
}

/// A box as C sees it: the place, the kind, its identifiers and its data.
type SeenBox = (u8, u8, Vec<u8>, Vec<u8>);

/// Read every box out of a handle, and destroy it.
fn take_boxes(metadata: *mut EmuellaJ2kFileMetadata) -> Vec<SeenBox> {
    let none = ptr::null_mut();
    let mut count = usize::MAX;
    // SAFETY: The handle is live until destroyed here, and each output is local
    // storage of the size given.
    unsafe {
        assert_eq!(
            emuella_j2k_file_metadata_count(metadata, &mut count, none),
            0
        );
        let boxes = (0..count)
            .map(|index| {
                let mut info = EmuellaJ2kFileMetadataInfoV0::default();
                assert_eq!(
                    emuella_j2k_file_metadata_info(metadata, index, &mut info, none),
                    0
                );
                assert_eq!(
                    (
                        info.struct_size,
                        info.abi_version,
                        info.reserved,
                        info.reserved_bytes
                    ),
                    (
                        size_of::<EmuellaJ2kFileMetadataInfoV0>(),
                        EMUELLA_J2K_ABI_VERSION,
                        0,
                        [0; 2]
                    )
                );
                let mut data = vec![0xa5; info.data_bytes + 1];
                let mut ids = vec![0xa5; 16 * info.id_count as usize + 1];
                for (copy, bytes) in [
                    (
                        emuella_j2k_file_metadata_copy_data
                            as unsafe extern "C" fn(_, _, _, _, _) -> _,
                        &mut data,
                    ),
                    (emuella_j2k_file_metadata_copy_ids, &mut ids),
                ] {
                    let needed = bytes.len() - 1;
                    if needed > 0 {
                        let status = copy(metadata, index, bytes.as_mut_ptr(), needed - 1, none);
                        assert_eq!(status, EMUELLA_J2K_STATUS_INVALID_ARGUMENT);
                        assert!(bytes.iter().all(|byte| *byte == 0xa5));
                        let status = copy(metadata, index, ptr::null_mut(), needed, none);
                        assert_eq!(status, EMUELLA_J2K_STATUS_INVALID_ARGUMENT);
                    }
                    assert_eq!(
                        copy(metadata, index, bytes.as_mut_ptr(), needed + 1, none),
                        0
                    );
                    assert_eq!(bytes.pop(), Some(0xa5));
                }
                (info.place, info.kind, ids, data)
            })
            .collect();
        let mut info = EmuellaJ2kFileMetadataInfoV0::default();
        let mut byte = 0;
        let invalid = EMUELLA_J2K_STATUS_INVALID_ARGUMENT;
        for index in [count, usize::MAX] {
            assert_eq!(
                emuella_j2k_file_metadata_info(metadata, index, &mut info, none),
                invalid
            );
            assert_eq!(
                emuella_j2k_file_metadata_copy_data(metadata, index, &mut byte, 1, none),
                invalid
            );
            assert_eq!(
                emuella_j2k_file_metadata_copy_ids(metadata, index, &mut byte, 1, none),
                invalid
            );
        }
        assert_eq!(
            emuella_j2k_file_metadata_count(ptr::null(), &mut count, none),
            invalid
        );
        assert_eq!(
            emuella_j2k_file_metadata_count(metadata, ptr::null_mut(), none),
            invalid
        );
        emuella_j2k_file_metadata_destroy(metadata);
        emuella_j2k_file_metadata_destroy(ptr::null_mut());
        boxes
    }
}

/// What the facade reads, in the form that C sees.
fn facade_boxes(file: &[u8]) -> Vec<SeenBox> {
    read_file_metadata(file, &FileMetadataLimits::default())
        .unwrap()
        .iter()
        .map(|found| {
            let place = u8::from(found.place == FileMetadataPlace::Jp2Header);
            let (kind, ids, data) = match found.metadata {
                FileMetadata::Xml(data) => (0, vec![], data),
                FileMetadata::Uuid { id, data } => (1, id.to_vec(), data),
                FileMetadata::UuidInfo { ids, url } => (2, ids.concat(), url.as_bytes()),
                FileMetadata::IntellectualProperty(data) => (3, vec![], data),
                _ => unreachable!("every kind has a number"),
            };
            (place, kind, ids, data.to_vec())
        })
        .collect()
}

#[test]
fn metadata_boxes_are_those_of_the_facade() {
    let file = described_file();
    let boxes = take_boxes(read_metadata(&file, None).unwrap());
    assert_eq!(boxes, facade_boxes(&file));
    let kinds: Vec<_> = boxes
        .iter()
        .map(|(place, kind, ..)| (*place, *kind))
        .collect();
    assert_eq!(kinds, [(0, 0), (0, 1), (0, 2), (0, 3)]);
    assert_eq!(boxes[2].2, [[7; 16], [9; 16]].concat());
    assert_eq!(boxes[1].3, b"seven");

    // One in the JP2 Header box, whose length grows by it.
    let header = file.windows(4).position(|kind| kind == b"jp2h").unwrap() - 4;
    let length = u32::from_be_bytes(file[header..header + 4].try_into().unwrap());
    let xml = b"\0\0\0\x0cxml <b/>";
    let end = header + length as usize;
    let inside = [
        &file[..header],
        &(length + 12).to_be_bytes(),
        &file[header + 4..end],
        xml,
        &file[end..],
    ]
    .concat();
    let boxes = take_boxes(read_metadata(&inside, None).unwrap());
    assert_eq!(boxes, facade_boxes(&inside));
    assert_eq!(
        boxes[0],
        (
            EMUELLA_J2K_METADATA_PLACE_JP2_HEADER,
            0,
            vec![],
            b"<b/>".to_vec()
        )
    );
    assert_eq!(boxes.len(), 5);

    // A file without any gives a handle to none. Its header no longer says that
    // it has intellectual property information.
    let codestream = file.windows(4).position(|kind| kind == b"jp2c").unwrap() - 4;
    let mut plain = [&file[..codestream - METADATA_BYTES], &file[codestream..]].concat();
    let header = plain.windows(4).position(|kind| kind == b"ihdr").unwrap() + 4;
    assert_eq!(std::mem::take(&mut plain[header + 13]), 1);
    assert_eq!(take_boxes(read_metadata(&plain, None).unwrap()), []);
}

#[test]
fn metadata_is_bounded_and_damage_is_refused() {
    let file = described_file();
    let limited = Err([EMUELLA_J2K_STATUS_RESOURCE_LIMIT as u8, 0]);
    let count = |bytes: &[u8], limits: Option<&EmuellaJ2kBoxLimitsV0>| {
        read_metadata(bytes, limits).map(|metadata| take_boxes(metadata).len())
    };
    assert_eq!(count(&file, Some(&box_limits_of(0, LEAST_BOXES))), Ok(4));
    let fewer = box_limits_of(0, LEAST_BOXES - 1);
    assert_eq!(count(&file, Some(&fewer)), limited);
    assert_eq!(count(&file, Some(&box_limits_of(16, 0))), limited);
    let wrong = EmuellaJ2kBoxLimitsV0 {
        abi_version: 1,
        ..box_limits_of(0, 0)
    };
    assert_eq!(
        count(&file, Some(&wrong)),
        Err([EMUELLA_J2K_STATUS_INVALID_ARGUMENT as u8, 0])
    );
    for length in 0..=file.len() {
        let expected = read_file_metadata(&file[..length], &FileMetadataLimits::default())
            .map(|boxes| boxes.len())
            .map_err(|error| {
                let failure = AbiFailure::from(error);
                [failure.status as u8, failure.feature]
            });
        assert_eq!(count(&file[..length], None), expected, "{length} bytes");
    }

    let mut source = general_source(&file);
    source.fail_reads = true;
    let descriptor = source_descriptor(&mut source);
    let mut metadata = ptr::dangling_mut();
    // SAFETY: The source is live for the call; the output is local storage.
    let status = unsafe {
        emuella_j2k_file_metadata_read(&descriptor, ptr::null(), &mut metadata, ptr::null_mut())
    };
    assert_eq!(status, EMUELLA_J2K_STATUS_SOURCE_IO);
    assert!(metadata.is_null());
}
