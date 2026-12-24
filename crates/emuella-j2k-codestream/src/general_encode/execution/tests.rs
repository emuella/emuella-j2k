use alloc::vec;
use alloc::vec::Vec;

use super::*;
use crate::ProgressionOrder;
use crate::general_encode::{
    GeneralEncodeBlockCoder, GeneralEncodeComment, GeneralEncodeComponent, GeneralEncodeHtPasses,
    GeneralEncodeImage, GeneralEncodeLayers, GeneralEncodeMarkers, GeneralEncodeOptions,
    GeneralEncodePacketHeaders, GeneralEncodeQuantization, GeneralEncodeStep,
    GeneralEncodeTileParts, MAX_COMMENT_BYTES, encode_into, encode_with_control,
    encode_with_markers, requirements,
};

const SIDE: usize = 40;

/// Three components of samples that vary in how much they code to.
fn samples() -> [Vec<u8>; 3] {
    core::array::from_fn(|component| {
        let mut state = component as u32 + 1;
        (0..SIDE * SIDE)
            .map(|index| {
                state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                let noise = (state >> 24) as u8;
                if index % SIDE < SIDE / 2 {
                    noise >> 5
                } else {
                    noise
                }
            })
            .collect()
    })
}

/// Options and markers that between them reach every path that shares work.
fn cases() -> Vec<(GeneralEncodeOptions, GeneralEncodeMarkers<'static>)> {
    let options = GeneralEncodeOptions::default()
        .with_decomposition_levels(2)
        .with_code_block_exponents(2, 2);
    let plain = GeneralEncodeMarkers::default();
    let indexed = plain
        .with_tile_part_lengths(true)
        .with_packet_lengths(true)
        .with_start_of_packet(true)
        .with_packet_headers(GeneralEncodePacketHeaders::MainHeader);
    let high_throughput = GeneralEncodeBlockCoder::HighThroughput(GeneralEncodeHtPasses::Cleanup);
    vec![
        (options, plain),
        (options.with_component_transform(true), indexed),
        (options.with_block_coder(high_throughput), plain),
        (
            options
                .with_block_coder(GeneralEncodeBlockCoder::Mixed(
                    GeneralEncodeHtPasses::Cleanup,
                ))
                .with_tile_size(25, 30),
            plain,
        ),
        (options.with_tile_size(9, 7), indexed),
        (
            options
                .with_tile_size(9, 7)
                .with_progression(ProgressionOrder::Rlcp)
                .with_tile_parts(GeneralEncodeTileParts::ByResolution)
                .with_component_transform(true),
            indexed.with_packet_headers(GeneralEncodePacketHeaders::TilePartHeaders),
        ),
        (options.with_tile_size(1, 1), indexed),
        (
            options.with_component_transform(true),
            indexed.with_quality_layers(GeneralEncodeLayers::Bytes(&[2000, 3500])),
        ),
        (
            options.with_tile_size(9, 7),
            plain.with_quality_layers(GeneralEncodeLayers::MillibitsPerSample(&[2500, 5000, 5100])),
        ),
    ]
}

fn with_images(mut each: impl FnMut(&GeneralEncodeImage<'_>)) {
    let samples = samples();
    let step = GeneralEncodeStep::new(8, 3).unwrap();
    for quantization in [
        GeneralEncodeQuantization::Reversible,
        GeneralEncodeQuantization::ScalarDerived(step),
    ] {
        let components = samples.each_ref().map(|samples| {
            GeneralEncodeComponent::new(8, false, samples, SIDE).with_quantization(quantization)
        });
        each(&GeneralEncodeImage::new(
            SIDE as u32,
            SIDE as u32,
            &components,
        ));
    }
}

#[test]
fn threads_do_not_change_the_codestream() {
    with_images(|image| {
        for (options, markers) in cases() {
            let serial = encode_with_markers(image, &options, &markers).unwrap();
            for threads in [1, 2, 3, 5, 8, 64, 1000] {
                let control = GeneralEncodeControl::default().with_max_threads(threads);
                assert!(
                    encode_with_control(image, &options, &markers, &control).unwrap() == serial,
                    "{threads} {options:?} {markers:?}"
                );
            }
        }
    });
}

/// The error of the first tile in order, whichever thread meets one first.
#[test]
fn threads_do_not_change_an_error() {
    let mut samples = vec![0_u8; 256 * 8];
    for column in [40, 100, 200] {
        samples[256 * 3 + column] = 0x80;
    }
    let component = [GeneralEncodeComponent::new(7, false, &samples, 256)];
    let image = GeneralEncodeImage::new(256, 8, &component);
    let options = GeneralEncodeOptions::default().with_tile_size(8, 8);
    for threads in 1..=8 {
        let control = GeneralEncodeControl::default().with_max_threads(threads);
        assert_eq!(
            encode_with_control(&image, &options, &GeneralEncodeMarkers::default(), &control),
            Err(GeneralEncodeError::SampleOutOfRange {
                component: 0,
                x: 40,
                y: 3
            })
        );
    }
}

/// The least working bytes with which `encode` succeeds.
fn least(encode: impl Fn(u64) -> Result<Vec<u8>>) -> u64 {
    let (mut low, mut high) = (0, 1 << 26);
    assert!(encode(high).is_ok());
    while high - low > 1 {
        let middle = low + (high - low) / 2;
        match encode(middle) {
            Ok(_) => high = middle,
            Err(GeneralEncodeError::LimitExceeded {
                resource: "working bytes",
                requested,
                limit,
            }) => {
                assert!(requested > limit && limit == middle);
                low = middle;
            }
            Err(other) => panic!("{other:?}"),
        }
    }
    high
}

/// What one thread can encode within a limit any number can, to the same
/// bytes, and what no thread could hold is refused before anything else.
#[test]
fn working_bytes_are_limited_alike_on_any_number_of_threads() {
    with_images(|image| {
        for (options, markers) in cases() {
            let attempt = |threads, bytes| {
                let control = GeneralEncodeControl::default()
                    .with_max_threads(threads)
                    .with_max_working_bytes(bytes);
                encode_with_control(image, &options, &markers, &control)
            };
            let serial = attempt(1, u64::MAX).unwrap();
            let needed = requirements(image, &options, &markers).unwrap();
            assert_eq!(needed.component_samples, 3 * (SIDE * SIDE) as u64);
            let fixed = needed.working_bytes;
            let refused = Err(GeneralEncodeError::LimitExceeded {
                resource: "working bytes",
                requested: fixed,
                limit: fixed - 1,
            });
            let least = least(|bytes| attempt(1, bytes));
            assert!(least > fixed);
            for threads in [1, 2, 5] {
                assert_eq!(attempt(threads, fixed - 1), refused);
                for bytes in [least, least + 1000, least + fixed, 3 * fixed + least] {
                    assert!(attempt(threads, bytes).as_ref() == Ok(&serial));
                }
            }
        }
    });
}

/// At its last length and one byte short of it, with the caller's own bytes
/// kept in both.
#[test]
fn output_bytes_are_limited_to_the_codestream() {
    with_images(|image| {
        for (options, markers) in cases() {
            let serial = encode_with_markers(image, &options, &markers).unwrap();
            for threads in [1, 3] {
                let attempt = |bytes| {
                    let control = GeneralEncodeControl::default()
                        .with_max_threads(threads)
                        .with_max_output_bytes(bytes as u64);
                    let mut output = vec![1, 2, 3];
                    let result = encode_into(image, &options, &markers, &control, &mut output);
                    (result, output)
                };
                let (result, output) = attempt(serial.len());
                assert_eq!(result, Ok(()));
                assert_eq!(output[..3], [1, 2, 3]);
                assert!(output[3..] == serial);
                assert!(output.capacity() <= 3 + serial.len());
                let (result, output) = attempt(serial.len() - 1);
                let limit = serial.len() as u64 - 1;
                assert_eq!(
                    result,
                    Err(GeneralEncodeError::LimitExceeded {
                        resource: "output bytes",
                        requested: limit + 1,
                        limit,
                    })
                );
                assert_eq!(output, [1, 2, 3]);
                assert!(matches!(
                    attempt(0).0,
                    Err(GeneralEncodeError::LimitExceeded {
                        resource: "output bytes",
                        limit: 0,
                        ..
                    })
                ));
            }
        }
    });
}

/// Many comments that borrow one buffer. What they come to is known before the
/// samples are read, and nothing but the codestream ever holds them.
#[test]
fn comments_that_share_their_bytes_are_limited_together() {
    static TEXT: [u8; MAX_COMMENT_BYTES] = [b'x'; MAX_COMMENT_BYTES];
    let many = [GeneralEncodeComment::Latin(&TEXT); 64];
    with_images(|image| {
        let options = GeneralEncodeOptions::default();
        let markers = |comments| GeneralEncodeMarkers {
            comments,
            ..GeneralEncodeMarkers::default()
        };
        let short = requirements(image, &options, &markers(&[])).unwrap();
        assert_eq!(requirements(image, &options, &markers(&many)), Ok(short));
        let marked = markers(&many);
        let bytes = (many.len() * (6 + MAX_COMMENT_BYTES)) as u64;
        let attempt = |control: GeneralEncodeControl<'_>| {
            encode_with_control(image, &options, &marked, &control)
        };
        let working = short.working_bytes + (1 << 16);
        let control = GeneralEncodeControl::default().with_max_working_bytes(working);
        for limit in [0, bytes - 1] {
            assert_eq!(
                attempt(control.with_max_output_bytes(limit)),
                Err(GeneralEncodeError::LimitExceeded {
                    resource: "output bytes",
                    requested: bytes,
                    limit,
                })
            );
        }
        // Storage that the codestream has already grows with no old storage to
        // hold beside it.
        let mut output = Vec::with_capacity(bytes as usize + (1 << 16));
        encode_into(image, &options, &marked, &control, &mut output).unwrap();
        assert_eq!(attempt(GeneralEncodeControl::default()), Ok(output));
    });
}

#[test]
fn a_set_flag_stops_the_encode() {
    let stop = AtomicBool::new(true);
    with_images(|image| {
        for (options, markers) in cases() {
            for threads in [1, 4] {
                let control = GeneralEncodeControl::default()
                    .with_max_threads(threads)
                    .with_stop(&stop);
                let mut output = vec![7];
                assert_eq!(
                    encode_into(image, &options, &markers, &control, &mut output),
                    Err(GeneralEncodeError::Cancelled)
                );
                assert_eq!(output, [7]);
            }
        }
    });
    let samples = samples();
    let component = [GeneralEncodeComponent::new(8, false, &samples[0], SIDE)];
    let image = GeneralEncodeImage::new(SIDE as u32, SIDE as u32, &component);
    let unset = AtomicBool::new(false);
    let control = GeneralEncodeControl::default().with_stop(&unset);
    let markers = GeneralEncodeMarkers::default();
    assert!(encode_with_control(&image, &Default::default(), &markers, &control).is_ok());
}

/// A flag set part of the way through stops the threads that are at work,
/// and none of them starts over.
#[test]
fn shared_work_stops_at_once() {
    let stop = AtomicBool::new(false);
    let control = GeneralEncodeControl::default().with_stop(&stop);
    let execution = Execution::new(&control).unwrap();
    let done = AtomicUsize::new(0);
    let result = share(&mut [(); 4], 10_000, |(), queue| {
        while let Some(item) = queue.take() {
            execution.check()?;
            done.fetch_add(1, Ordering::Relaxed);
            if item == 100 {
                stop.store(true, Ordering::Relaxed);
            }
        }
        Ok(())
    });
    assert_eq!(result, Err(GeneralEncodeError::Cancelled));
    assert!(done.into_inner() < 10_000);
}

#[test]
fn the_thread_budget_is_checked_and_capped() {
    let control = GeneralEncodeControl::default();
    let threads = |control: GeneralEncodeControl<'_>| control.encode_threads();
    assert_eq!(threads(control.with_max_threads(3)), 3);
    assert_eq!(threads(control.with_max_threads(64)), 64);
    assert_eq!(threads(control.with_max_threads(65)), 64);
    assert_eq!(threads(control.with_max_threads(0)), 1);
    assert_eq!(
        threads(control),
        crate::parallel_worker_count().unwrap_or(1).min(64)
    );
    assert!(matches!(
        Execution::new(&control.with_max_threads(0)),
        Err(GeneralEncodeError::InvalidParameter {
            parameter: "max_threads",
            component: None,
            ..
        })
    ));
}

/// Storage counts as held while it lives, old and new together while it
/// moves, and doubles only where there is room.
#[test]
fn stores_hold_what_they_reserve() {
    let control = GeneralEncodeControl::default().with_max_working_bytes(100);
    let execution = Execution::new(&control).unwrap();
    let held = || execution.working.load(Ordering::Relaxed);
    let mut store = Store::new(&execution);
    store.append(&[1_u32; 5]).unwrap();
    assert_eq!((store.capacity(), held()), (5, 20));
    store.append(&[2]).unwrap();
    assert_eq!((store.capacity(), held()), (10, 40));
    // Doubling to 80 besides the 40 does not fit; 11 items do.
    store.room(5).unwrap();
    assert_eq!((store.capacity(), held()), (11, 44));
    assert_eq!(
        store.room(9),
        Err(GeneralEncodeError::LimitExceeded {
            resource: "working bytes",
            requested: 104,
            limit: 100,
        })
    );
    assert_eq!(*store, [1, 1, 1, 1, 1, 2]);
    assert_eq!(execution.affordable(28, 5), 2);
    assert_eq!(execution.affordable(28, 1), 1);
    let charge = execution.hold(56).unwrap();
    assert!(execution.hold(1).is_err());
    drop(charge);
    drop(store);
    assert_eq!(held(), 0);
}
