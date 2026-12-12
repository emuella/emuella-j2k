//! The default thread budget of a general Part 1 decode. In a build with the
//! `parallel` feature it follows the rayon pool the call runs in, as the
//! other routes' parallelism does, capped at
//! `DecodeLimits::BUILT_IN_MAX_THREADS`; without the feature it is one. A
//! budget set with `DecodeLimits::with_max_threads` is honoured exactly,
//! whatever the pool. Either way the decoded image is the serial one.
use std::collections::HashSet;
use std::sync::Mutex;
use std::thread::ThreadId;

use emuella_j2k_codestream::general_part1_fixture::{SyntheticSpec, encode, synthetic_component};
use emuella_j2k_codestream::parallel_worker_count;
use emuella_j2k_codestream::source::{CodestreamSource, SliceSource, SourceError};
use emuella_j2k_core::{DecodeLimits, Image, PartialDecodeOptions, SourceDecoder};

/// A source that records each thread that reads it.
struct Readers<'a> {
    bytes: SliceSource<'a>,
    threads: Mutex<HashSet<ThreadId>>,
}

impl CodestreamSource for Readers<'_> {
    fn len(&self) -> Result<u64, SourceError> {
        self.bytes.len()
    }

    fn read_exact_at(&self, offset: u64, destination: &mut [u8]) -> Result<(), SourceError> {
        self.threads
            .lock()
            .unwrap()
            .insert(std::thread::current().id());
        self.bytes.read_exact_at(offset, destination)
    }
}

/// A 64 by 48 three-component image with a component transform, in an
/// 8 by 6 tile grid, so that a decode has more tiles than threads.
fn tiled() -> Vec<u8> {
    let mut spec = SyntheticSpec::new(64, 48);
    spec.tile_size = Some((8, 6));
    spec.component_transform = true;
    let components = (0..3)
        .map(|index| {
            let (width, height) = spec.component_dimensions(index);
            synthetic_component(8, false, width, height, index as u32 + 1)
        })
        .collect::<Vec<_>>();
    encode(&spec, &components)
}

fn pool(threads: usize) -> rayon::ThreadPool {
    rayon::ThreadPoolBuilder::new()
        .num_threads(threads)
        .build()
        .unwrap()
}

/// The default budget in a pool of `threads`.
fn default_in(threads: usize) -> usize {
    if parallel_worker_count().is_some() {
        threads.min(DecodeLimits::BUILT_IN_MAX_THREADS)
    } else {
        1
    }
}

/// Decodes the whole of `bytes` under `limits` through a `SourceDecoder`,
/// returning the image and how many threads read tile data.
fn decode(bytes: &[u8], limits: DecodeLimits) -> (Image, usize) {
    let source = Readers {
        bytes: SliceSource::new(bytes),
        threads: Mutex::new(HashSet::new()),
    };
    let decoder = SourceDecoder::open(&source).unwrap();
    source.threads.lock().unwrap().clear();
    let image = decoder
        .decode(&PartialDecodeOptions::default().with_limits(limits))
        .unwrap();
    let readers = source.threads.lock().unwrap().len();
    (image, readers)
}

#[test]
fn the_default_budget_follows_the_pool_and_a_set_budget_is_exact() {
    for threads in [1, 2, 3, 8, DecodeLimits::BUILT_IN_MAX_THREADS + 36] {
        pool(threads).install(|| {
            assert_eq!(
                DecodeLimits::default().decode_threads(),
                default_in(threads),
                "pool of {threads}"
            );
            for set in [1, 2, 5, DecodeLimits::BUILT_IN_MAX_THREADS] {
                assert_eq!(
                    DecodeLimits::default()
                        .with_max_threads(set)
                        .decode_threads(),
                    set,
                    "pool of {threads}"
                );
            }
        });
    }
}

#[test]
fn default_and_set_budgets_decode_the_serial_image_within_their_threads() {
    let bytes = tiled();
    let (serial, readers) = decode(&bytes, DecodeLimits::default().with_max_threads(1));
    assert_eq!(readers, 1);
    for threads in [1, 2, 4] {
        pool(threads).install(|| {
            let (image, readers) = decode(&bytes, DecodeLimits::default());
            assert_eq!(image, serial, "pool of {threads}");
            assert!(readers <= default_in(threads), "pool of {threads}");
            let (image, readers) = decode(&bytes, DecodeLimits::default().with_max_threads(1));
            assert_eq!(image, serial, "pool of {threads}");
            assert_eq!(readers, 1, "pool of {threads}");
            let (image, readers) = decode(&bytes, DecodeLimits::default().with_max_threads(3));
            assert_eq!(image, serial, "pool of {threads}");
            assert!(readers <= 3, "pool of {threads}");
        });
    }
}
