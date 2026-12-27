#![no_main]

use libfuzzer_sys::fuzz_target;
use std::ptr::null;

#[path = "support/c_api.rs"]
#[allow(dead_code)]
mod c_api;
#[path = "support/c_jpx.rs"]
mod c_jpx;
#[path = "support/c_mj2.rs"]
mod c_mj2;

use c_api::*;

/// What the first bytes of the input are for; the rest are a file.
const DRAWN: usize = 32;
const MOST_COMPONENTS: u16 = 8;
const MOST_SIDE: u32 = 96;
const MOST_OUTPUT_SAMPLES: u64 = 1 << 14;

// Any bytes as a file or codestream, given to each decoder of the C interface
// through a source that may fail, and what a caller may do with it: requests in
// and out of range, by one thread or two and with a cancellation, and handles
// released in any order that the contract allows.
fuzz_target!(|data: &[u8]| {
    let Some((drawn, file)) = data.split_at_checked(DRAWN) else {
        return;
    };
    let mut choices = Choices(drawn);
    let operation = choices.below(6);
    let source = Source::drawn(file, &mut choices);
    let choices = &mut choices;
    match operation {
        0 => codestream_components(&source, choices),
        1 => general(&source, choices),
        2 => container(&source, choices),
        3 => file_metadata(&source, choices),
        4 => c_jpx::walk(&source, choices),
        _ => c_mj2::walk(&source, choices),
    }
});

/// Limits on a codestream's index, or none.
fn index_options(choices: &mut Choices<'_>) -> Option<EmuellaJ2kSourceIndexOptionsV0> {
    let mut limits = EmuellaJ2kSourceIndexOptionsV0::stated();
    let small = choices.below(4);
    (small != 0).then(|| {
        limits.max_header_bytes = if small == 1 {
            choices.byte().into()
        } else {
            1 << 16
        };
        limits.max_markers = if small == 2 {
            choices.byte().into()
        } else {
            1 << 12
        };
        limits.max_tile_parts = if small == 3 {
            choices.byte().into()
        } else {
            1 << 12
        };
        limits
    })
}

fn or_null<T>(value: Option<&T>) -> *const T {
    value.map_or(null(), std::ptr::from_ref)
}

/// The decoder of regions of components.
fn codestream_components(source: &Source, choices: &mut Choices<'_>) {
    let limits = index_options(choices);
    let stated = source.stated();
    // SAFETY: Here and below, each input lives until its call returns, and the
    // source until the decoder is destroyed. Each output has the type that is
    // written.
    let decoder = publish(emuella_j2k_decoder_destroy, |output, error| unsafe {
        match &limits {
            Some(limits) => emuella_j2k_decoder_create_indexed(&stated, limits, output, error),
            None => emuella_j2k_decoder_create(&stated, output, error),
        }
    });
    let Ok(decoder) = decoder else {
        return;
    };
    let inspection = publish(emuella_j2k_inspection_destroy, |output, error| unsafe {
        emuella_j2k_decoder_inspect(decoder.get(), output, error)
    });
    let Ok(inspection) = inspection else {
        return;
    };
    let (width, height, shapes) = inspected(&inspection, MOST_COMPONENTS);
    drop(inspection);
    let workspace = publish(emuella_j2k_workspace_destroy, |output, error| unsafe {
        emuella_j2k_workspace_create(output, error)
    })
    .expect("a workspace");
    let mut images = Vec::new();
    for _ in 0..3 {
        let (x, y) = (choices.up_to(width), choices.up_to(height));
        let size = [width, height].map(|side| choices.up_to(side).min(MOST_SIDE));
        let discard_levels = choices.below(4);
        let max_quality_layers = choices.below(4).into();
        let image = if choices.once_in(2) {
            let mut request = EmuellaJ2kDecodeComponentsRequestV0::stated();
            request.component_count = choices.below(6).into();
            for component in &mut request.components {
                *component = choices.below(shapes.len() as u8 + 1).into();
            }
            (request.x, request.y) = (x, y);
            [request.width, request.height] = size;
            request.discard_levels = discard_levels;
            request.max_quality_layers = max_quality_layers;
            request.collect_work = choices.below(3);
            publish(emuella_j2k_image_destroy, |output, error| unsafe {
                let (decoder, workspace) = (decoder.get(), workspace.get());
                emuella_j2k_decode_components_region(decoder, workspace, &request, output, error)
            })
        } else {
            let mut request = EmuellaJ2kDecodeRequestV0::stated();
            request.component = choices.below(shapes.len() as u8 + 1).into();
            (request.x, request.y) = (x, y);
            [request.width, request.height] = size;
            request.discard_levels = discard_levels;
            request.max_quality_layers = max_quality_layers;
            publish(emuella_j2k_image_destroy, |output, error| unsafe {
                let (decoder, workspace) = (decoder.get(), workspace.get());
                emuella_j2k_decode_component_region(decoder, workspace, &request, output, error)
            })
        };
        images.extend(image);
    }
    // An image needs neither its decoder nor the workspace.
    drop((decoder, workspace));
    for image in images {
        picture(image, choices);
    }
}

/// The values of a request that the general and container decoders share.
struct Asked {
    window: u8,
    discard_levels: u8,
    component_domain: u8,
    component_count: u16,
    max_quality_layers: u16,
    components: [u16; 16],
    region: [u32; 4],
    tile: (u32, u32),
    max_threads: u32,
}

impl Asked {
    /// Of an image of the size given, all in turn, its components among them.
    fn drawn(choices: &mut Choices<'_>, (width, height): (u32, u32)) -> Self {
        let window = choices.below(8) % 4;
        let count = if choices.once_in(4) {
            choices.below(18)
        } else {
            0
        };
        let mut components = [0; 16];
        for component in components.iter_mut().take(count.into()) {
            *component = choices.below(5).into();
        }
        Self {
            window,
            discard_levels: if choices.once_in(3) {
                choices.below(5)
            } else {
                0
            },
            component_domain: u8::from(choices.once_in(4)) + u8::from(choices.once_in(32)),
            component_count: count.into(),
            max_quality_layers: if choices.once_in(4) {
                choices.below(4).into()
            } else {
                0
            },
            components,
            region: if window == EMUELLA_J2K_WINDOW_REGION {
                [width, height, width, height].map(|side| choices.up_to(side))
            } else {
                [0; 4]
            },
            tile: if window == EMUELLA_J2K_WINDOW_TILE {
                (choices.below(3).into(), choices.below(3).into())
            } else {
                (0, 0)
            },
            max_threads: choices.below(3).into(),
        }
    }
}

macro_rules! request {
    ($name:ident, $asked:expr) => {{
        let (asked, mut request) = (&$asked, $name::stated());
        request.window = asked.window;
        request.discard_levels = asked.discard_levels;
        request.component_domain = asked.component_domain;
        request.component_count = asked.component_count;
        request.max_quality_layers = asked.max_quality_layers;
        request.components = asked.components;
        [request.x, request.y, request.width, request.height] = asked.region;
        (request.tile_x, request.tile_y) = asked.tile;
        request.max_threads = asked.max_threads;
        request.max_output_samples = MOST_OUTPUT_SAMPLES;
        request
    }};
}

/// Decodes by `decode`, then again as the choices say: at the same time in
/// another thread, or with a cancellation before the call or during a read.
/// Whatever the way, the result is that of the first decode.
fn repeated(
    source: &Source,
    choices: &mut Choices<'_>,
    decode: impl Fn(*const EmuellaJ2kCancel) -> Outcome<Handle<EmuellaJ2kImage>> + Sync,
) -> Outcome<Picture> {
    let first = decode(null()).map(|image| picture(image, choices));
    // The reads of a source that fails at one of them are not the same twice.
    if !source.is_whole() {
        return first;
    }
    let same = |other: Outcome<Handle<EmuellaJ2kImage>>| {
        let other = other.map(|image| picture(image, &mut Choices(&[])));
        match (&first, &other) {
            (Ok(first), Ok(other)) => assert!(first == other),
            (Err(first), Err(other)) => assert_eq!(first, other),
            _ => panic!("one of two decodes failed"),
        }
    };
    match choices.below(8) {
        0 => std::thread::scope(|scope| {
            let threads = [(); 2].map(|()| {
                scope.spawn(|| decode(null()).map(|image| picture(image, &mut Choices(&[]))))
            });
            for thread in threads {
                let other = thread.join().expect("a thread that ends");
                match (&first, &other) {
                    (Ok(first), Ok(other)) => assert!(first == other),
                    (Err(first), Err(other)) => assert_eq!(first, other),
                    _ => panic!("one of two decodes failed"),
                }
            }
        }),
        1 => {
            let cancel = cancellation();
            // SAFETY: The handle is live.
            assert_eq!(unsafe { emuella_j2k_cancel_request(cancel.get()) }, 0);
            let stopped = decode(cancel.get()).err().map(|failure| failure.status);
            let expected = match &first {
                Ok(_) => EMUELLA_J2K_STATUS_CANCELLED,
                Err(failure) => failure.status,
            };
            assert!(stopped == Some(EMUELLA_J2K_STATUS_CANCELLED) || stopped == Some(expected));
            // SAFETY: As above.
            assert_eq!(unsafe { emuella_j2k_cancel_reset(cancel.get()) }, 0);
            same(decode(cancel.get()));
        }
        2 => {
            let cancel = cancellation();
            source.cancel_after(choices.below(4).into(), cancel.get());
            let stopped = decode(cancel.get());
            source.cancel_no_more();
            match stopped {
                Err(failure) if failure.status == EMUELLA_J2K_STATUS_CANCELLED => {}
                other => same(other),
            }
            same(decode(null()));
        }
        _ => {}
    }
    first
}

/// What an inspection says of a request, against the picture that it gives.
fn as_described(
    described: Outcome<Handle<EmuellaJ2kInspection>>,
    decoded: &Outcome<Picture>,
    source: &Source,
) {
    match (described, decoded) {
        (Ok(described), Ok(decoded)) => {
            let (.., shapes) = inspected(&described, u16::MAX);
            assert_eq!(shapes, decoded.shapes);
        }
        (Err(failure), Ok(_)) if source.is_whole() => panic!("not described: {failure:?}"),
        _ => {}
    }
}

/// The size of the image that a codestream says it has.
fn codestream_size(file: &[u8]) -> (u32, u32) {
    let number = |at: usize| {
        let bytes = file.get(at..at + 4)?;
        Some(u32::from_be_bytes(bytes.try_into().ok()?))
    };
    let start = file
        .windows(4)
        .position(|bytes| bytes == [0xff, 0x4f, 0xff, 0x51]);
    let side = |at| Some(number(start? + at)?.wrapping_sub(number(start? + at + 8)?));
    (side(8).unwrap_or(1), side(12).unwrap_or(1))
}

fn general(source: &Source, choices: &mut Choices<'_>) {
    let (limits, stated) = (index_options(choices), source.stated());
    // SAFETY: As in `codestream_components`.
    let decoder = publish(
        emuella_j2k_general_decoder_destroy,
        |output, error| unsafe {
            emuella_j2k_general_decoder_create(&stated, or_null(limits.as_ref()), output, error)
        },
    );
    let Ok(decoder) = decoder else {
        return;
    };
    let size = codestream_size(source.bytes());
    for with_work in [false, true] {
        let request = request!(
            EmuellaJ2kGeneralDecodeRequestV0,
            Asked::drawn(choices, size)
        );
        // The address, because a thread takes no raw pointer.
        let handle = decoder.get() as usize;
        let decoded = repeated(source, choices, |cancel| {
            let decoder = handle as *const EmuellaJ2kGeneralDecoder;
            publish(emuella_j2k_image_destroy, |output, error| unsafe {
                if with_work {
                    // Each caller owns its report. Even a cancellation must leave
                    // it alone when the decoder publishes no image.
                    let before = EmuellaJ2kGeneralDecodeWorkV0 {
                        code_blocks_decoded: u64::MAX,
                        ..Default::default()
                    };
                    let mut work = before;
                    let status = emuella_j2k_general_decode_with_work(
                        decoder, &request, cancel, output, &mut work, error,
                    );
                    if status == EMUELLA_J2K_STATUS_OK {
                        assert_eq!(work.struct_size, size_of_val(&work));
                        assert_eq!(work.abi_version, EMUELLA_J2K_ABI_VERSION);
                        assert_eq!(work.reserved, 0);
                    } else {
                        assert_eq!(work, before);
                    }
                    status
                } else if cancel.is_null() {
                    emuella_j2k_general_decode(decoder, &request, output, error)
                } else {
                    emuella_j2k_general_decode_cancellable(decoder, &request, cancel, output, error)
                }
            })
        });
        let described = publish(emuella_j2k_inspection_destroy, |output, error| unsafe {
            emuella_j2k_general_decoder_describe(decoder.get(), &request, output, error)
        });
        as_described(described, &decoded, source);
    }
}

fn container(source: &Source, choices: &mut Choices<'_>) {
    let stated = source.stated();
    let positioned = choices.once_in(2);
    // SAFETY: As in `codestream_components`.
    let decoder = if positioned {
        let index = index_options(choices);
        let boxes = choices.once_in(4).then(|| {
            let mut limits = EmuellaJ2kBoxLimitsV0::stated();
            limits.max_bytes = u64::from(choices.byte()) << 4;
            limits.max_boxes = choices.byte().into();
            limits
        });
        publish(
            emuella_j2k_container_decoder_destroy,
            |output, error| unsafe {
                let (boxes, index) = (or_null(boxes.as_ref()), or_null(index.as_ref()));
                emuella_j2k_container_decoder_create_positioned(
                    &stated, boxes, index, output, error,
                )
            },
        )
    } else {
        let options = choices.once_in(4).then(|| {
            let mut options = EmuellaJ2kContainerOptionsV0::stated();
            options.max_file_bytes = u64::from(choices.byte()) << 4;
            options
        });
        publish(
            emuella_j2k_container_decoder_destroy,
            |output, error| unsafe {
                let options = or_null(options.as_ref());
                emuella_j2k_container_decoder_create(&stated, options, output, error)
            },
        )
    };
    let Ok(decoder) = decoder else {
        return;
    };
    let mut info: EmuellaJ2kContainerInfoV0 = blank();
    call(|error| unsafe { emuella_j2k_container_decoder_info(decoder.get(), &mut info, error) })
        .expect("a file that was opened");
    assert!(matches!(
        info.format,
        EMUELLA_J2K_FORMAT_JP2 | EMUELLA_J2K_FORMAT_JPH
    ));

    let mut file_type = EmuellaJ2kContainerFileTypeV0::default();
    // SAFETY: The handle is live, with a local descriptor and disjoint
    // destination storage of the stated capacity for each copy.
    call(|error| unsafe {
        emuella_j2k_container_decoder_file_type(decoder.get(), &mut file_type, error)
    })
    .expect("the file type");
    let length = file_type.compatible_brand_count.checked_mul(4).unwrap();
    assert!(length <= source.bytes().len());
    copied(length, |bytes, capacity, error| unsafe {
        emuella_j2k_container_decoder_copy_compatible_brands(decoder.get(), bytes, capacity, error)
    })
    .expect("four bytes per brand");

    let icc = choices.once_in(2).then(|| {
        let mut icc = EmuellaJ2kIccOptionsV0::stated();
        icc.any_profile_intent = choices.below(6);
        icc.black_point_compensation = choices.below(8) % 3;
        icc
    });
    let mut shape: EmuellaJ2kRenderedShapeV0 = blank();
    let shaped = call(|error| unsafe {
        match &icc {
            Some(icc) => emuella_j2k_container_decoder_rendered_shape_with(
                decoder.get(),
                icc,
                &mut shape,
                error,
            ),
            None => emuella_j2k_container_decoder_rendered_shape(decoder.get(), &mut shape, error),
        }
    });

    let size = codestream_size(source.bytes());
    for _ in 0..2 {
        let asked = Asked::drawn(choices, size);
        let mut request = request!(EmuellaJ2kContainerDecodeRequestV0, asked);
        request.mode = choices.below(8) % 3;
        let handle = decoder.get() as usize;
        let decoded = repeated(source, choices, |cancel| {
            let decoder = handle as *const EmuellaJ2kContainerDecoder;
            publish(emuella_j2k_image_destroy, |output, error| unsafe {
                if cancel.is_null() && icc.is_none() {
                    emuella_j2k_container_decode(decoder, &request, output, error)
                } else {
                    let icc = or_null(icc.as_ref());
                    emuella_j2k_container_decode_with(decoder, &request, icc, cancel, output, error)
                }
            })
        });
        let described = publish(emuella_j2k_inspection_destroy, |output, error| unsafe {
            emuella_j2k_container_decoder_describe(decoder.get(), &request, output, error)
        });
        if request.mode == EMUELLA_J2K_DECODE_MODE_RENDERED {
            assert!(described.is_err());
            // SAFETY: The same decoder, request and ICC options as for the
            // decode remain live. Each call gets private output storage.
            let rendered = publish(emuella_j2k_inspection_destroy, |output, error| unsafe {
                emuella_j2k_container_decoder_describe_rendered(
                    decoder.get(),
                    &request,
                    or_null(icc.as_ref()),
                    output,
                    error,
                )
            });
            if let (Ok(description), Ok(image)) = (&rendered, &decoded) {
                let mut model = UNWRITTEN;
                call(|error| unsafe {
                    emuella_j2k_inspection_color_model(description.get(), &mut model, error)
                })
                .expect("the rendered colour model");
                assert_eq!(model, image.color_model);
            }
            as_described(rendered, &decoded, source);
            let whole = asked.window == EMUELLA_J2K_WINDOW_IMAGE
                && asked.discard_levels == 0
                && asked.component_count == 0;
            if let (Ok(()), Ok(decoded), true) = (&shaped, &decoded, whole) {
                assert_eq!(decoded.shapes.len(), usize::from(shape.output_components));
                assert_eq!(decoded.color_model, shape.color_model);
                assert_eq!(decoded.shapes[0].size, (shape.width, shape.height));
            }
        } else {
            as_described(described, &decoded, source);
        }
    }
}

fn file_metadata(source: &Source, choices: &mut Choices<'_>) {
    let limits = choices.once_in(3).then(|| {
        let mut limits = EmuellaJ2kBoxLimitsV0::stated();
        limits.max_bytes = u64::from(choices.byte()) << 2;
        limits.max_boxes = choices.byte().into();
        limits
    });
    file_icc_profiles(source, limits.as_ref());
    let stated = source.stated();
    // SAFETY: As in `codestream_components`.
    let metadata = publish(emuella_j2k_file_metadata_destroy, |output, error| unsafe {
        emuella_j2k_file_metadata_read(&stated, or_null(limits.as_ref()), output, error)
    });
    let Ok(metadata) = metadata else {
        return;
    };
    let handle = metadata.get();
    let mut count = 0;
    call(|error| unsafe { emuella_j2k_file_metadata_count(handle, &mut count, error) })
        .expect("a count");
    let mut kept = 0;
    for index in 0..count {
        let mut info: EmuellaJ2kFileMetadataInfoV0 = blank();
        call(|error| unsafe { emuella_j2k_file_metadata_info(handle, index, &mut info, error) })
            .expect("a box");
        let data = copied(info.data_bytes, |to, size, error| unsafe {
            emuella_j2k_file_metadata_copy_data(handle, index, to, size, error)
        });
        let ids = copied(info.id_count as usize * 16, |to, size, error| unsafe {
            emuella_j2k_file_metadata_copy_ids(handle, index, to, size, error)
        });
        kept += data.expect("the data").len() + ids.expect("the identifiers").len();
    }
    assert!(kept <= source.bytes().len());
    if let Some(limits) = limits {
        assert!(kept as u64 <= limits.max_bytes && count <= limits.max_boxes as usize);
    }
    let mut past: EmuellaJ2kFileMetadataInfoV0 = blank();
    refused(call(|error| unsafe {
        emuella_j2k_file_metadata_info(handle, count, &mut past, error)
    }));
}

/// The ICC profiles of the same file, by the same limits.
fn file_icc_profiles(source: &Source, limits: Option<&EmuellaJ2kBoxLimitsV0>) {
    let stated = source.stated();
    // SAFETY: As in `codestream_components`.
    let profiles = publish(
        emuella_j2k_file_icc_profiles_destroy,
        |output, error| unsafe {
            emuella_j2k_file_icc_profiles_read(&stated, or_null(limits), output, error)
        },
    );
    let Ok(profiles) = profiles else {
        return;
    };
    let handle = profiles.get();
    let mut count = 0;
    call(|error| unsafe { emuella_j2k_file_icc_profiles_count(handle, &mut count, error) })
        .expect("a count");
    let mut kept = 0;
    for index in 0..count {
        let mut info: EmuellaJ2kFileIccProfileInfoV0 = blank();
        call(|error| unsafe {
            emuella_j2k_file_icc_profiles_info(handle, index, &mut info, error)
        })
        .expect("a profile");
        let data = copied(info.data_bytes, |to, size, error| unsafe {
            emuella_j2k_file_icc_profiles_copy_data(handle, index, to, size, error)
        });
        kept += data.expect("the profile's bytes").len();
    }
    assert!(kept <= source.bytes().len());
    if let Some(limits) = limits {
        assert!(kept as u64 <= limits.max_bytes && count <= limits.max_boxes as usize);
    }
    let mut past: EmuellaJ2kFileIccProfileInfoV0 = blank();
    refused(call(|error| unsafe {
        emuella_j2k_file_icc_profiles_info(handle, count, &mut past, error)
    }));
}
