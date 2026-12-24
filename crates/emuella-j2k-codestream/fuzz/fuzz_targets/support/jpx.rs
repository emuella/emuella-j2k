//! What must hold of any JPX file that is read, whatever made it.

use emuella_j2k_core::{
    ColorModel, DecodeLimits, DecodeOptions, IccRenderingIntent, Image, ImageData, J2kError,
    JpxCodestream, JpxFile, JpxFrameLimits, JpxLimits, JpxMetadata, JpxMetadataPlace, compose_jpx,
    compose_jpx_thread, decode_jpx_layer, read_jpx, read_jpx_codestream,
};

/// How many are asked for of what a hostile file can have any number of. Of
/// the layers and codestreams these are the first and the last.
const MOST_CODESTREAMS: usize = 16;
const MOST_LAYERS: usize = 4;
const MOST_THREADS: usize = 3;
const MOST_FRAMES: usize = 6;
const MOST_NUMBERS: usize = 64;
const MOST_BOXES: usize = 1 << 10;
const MOST_BYTES: u64 = 1 << 20;
const MOST_OUTPUT_SAMPLES: u64 = 1 << 14;

/// Reads a file, and what is in it where it is one.
pub fn walk(bytes: &[u8]) {
    let limits = JpxLimits::default()
        .with_max_boxes(MOST_BOXES)
        .with_max_bytes(MOST_BYTES);
    let Ok(file) = read_jpx(bytes, &limits) else {
        return;
    };
    codestreams(bytes, &file);
    layers(&file);
    numbers(&file);
    pictures(&file);
}

/// The first and the last of `count`, `most` together.
fn ends(count: usize, most: usize) -> impl Iterator<Item = usize> {
    let half = (most / 2).min(count);
    (0..half).chain(count.saturating_sub(most / 2).max(half)..count)
}

/// Whether no broken rule leaves a picture of the file in doubt.
fn certain(file: &JpxFile<'_>) -> bool {
    file.departures().iter().all(|one| one.doubt.is_none())
}

/// Each codestream is the bytes that the file says, and those of a file that
/// leaves a picture in doubt are refused.
fn codestreams(bytes: &[u8], file: &JpxFile<'_>) {
    let count = file.codestreams.len();
    assert!((1..=count).contains(&file.top_level_codestreams));
    for index in ends(count, MOST_CODESTREAMS) {
        let Ok(codestream) = read_jpx_codestream(file, index) else {
            continue;
        };
        assert!(certain(file));
        let piece = |offset: u64, length: u64| {
            let start = usize::try_from(offset).expect("a place in the file");
            &bytes[start..start + usize::try_from(length).expect("a length in the file")]
        };
        let expected = match &file.codestreams[index] {
            JpxCodestream::Contiguous { offset, length } => piece(*offset, *length).to_vec(),
            JpxCodestream::Fragmented(fragments) => fragments
                .iter()
                .flat_map(|one| piece(one.offset, one.length.into()))
                .copied()
                .collect(),
            _ => panic!("another way to hold a codestream"),
        };
        assert!(codestream == expected, "codestream {index}");
    }
    let past = read_jpx_codestream(file, count);
    assert!(matches!(past, Err(J2kError::InvalidParameter { .. })));
}

/// A layer is of codestreams that the file has, and has the samples that it
/// says.
fn layers(file: &JpxFile<'_>) {
    let count = file.layer_count();
    assert!(file.layers <= count);
    for index in ends(count, MOST_LAYERS) {
        let streams = file.layer_codestreams(index);
        assert!(!streams.is_empty(), "layer {index} of {count}");
        assert!(streams.iter().all(|one| *one < file.codestreams.len()));
        match decode_jpx_layer(file, index, &options()) {
            Ok(image) => {
                assert!(certain(file));
                assert_samples(&image);
            }
            Err(error) => assert_sound(&error),
        }
    }
    assert!(file.layer_codestreams(count).is_empty());
    assert!(decode_jpx_layer(file, count, &options()).is_err());
}

pub fn options() -> DecodeOptions {
    let limits = DecodeLimits::default()
        .with_max_output_samples(MOST_OUTPUT_SAMPLES)
        .with_max_threads(1);
    let mut options = DecodeOptions::default().with_limits(limits);
    options.any_icc_profile = Some(IccRenderingIntent::MediaRelativeColorimetric);
    options
}

/// No file, and no request for a part of it, is a fault of the library.
pub fn assert_sound(error: &J2kError) {
    assert!(
        !matches!(error, J2kError::InternalInvariant { .. }),
        "{error}"
    );
}

/// Every plane has the samples of the whole image, none beyond its precision.
fn assert_samples(image: &Image) {
    let ImageData::Planes(planes) = &image.data else {
        panic!("a layer is given in planes");
    };
    let channels = match image.info.color_model {
        ColorModel::Grayscale => 1,
        ColorModel::Rgb => 3,
        ColorModel::Rgba | ColorModel::RgbaPremultiplied | ColorModel::Cmyk => 4,
        other => panic!("a layer in {other:?}"),
    };
    assert_eq!(
        (planes.len(), image.component_info.len()),
        (channels, channels)
    );
    let points = image.info.width as usize * image.info.height as usize;
    assert!((points * channels) as u64 <= MOST_OUTPUT_SAMPLES);
    for (plane, info) in planes.iter().zip(&image.component_info) {
        let format = info.sample_format;
        let bytes = usize::from(format.bits_per_sample.div_ceil(8));
        assert_eq!((plane.len(), format.signed), (points * bytes, false));
        let most = u32::MAX >> (32 - u32::from(format.bits_per_sample));
        for sample in plane.chunks_exact(bytes) {
            let sample = sample
                .iter()
                .rev()
                .fold(0, |all, byte| all << 8 | u32::from(*byte));
            assert!(sample <= most, "{sample} in {format:?}");
        }
    }
}

/// The numbers of a list are there for each repetition, and for no other. Those
/// of what is not repeated stay as they are.
fn numbers(file: &JpxFile<'_>) {
    for (index, one) in file.metadata.iter().enumerate().take(MOST_NUMBERS) {
        let JpxMetadata::NumberList(list) = &one.contents else {
            assert_eq!(file.entities(index, 0), None);
            continue;
        };
        let repetitions = match one.place {
            JpxMetadataPlace::LayerExtension(extension)
            | JpxMetadataPlace::ExtensionCodestreamHeader { extension, .. }
            | JpxMetadataPlace::ExtensionLayerHeader { extension, .. } => {
                file.extensions[extension].repetitions
            }
            _ => {
                assert_eq!(file.entities(index, 0).as_ref(), Some(list));
                1
            }
        };
        assert_eq!(file.entities(index, repetitions), None);
        for repetition in [0, repetitions - 1] {
            if let Some(entities) = file.entities(index, repetition) {
                assert_eq!(entities.len(), list.len());
            }
        }
    }
}

/// The pictures of a thread are all of one form and follow each other in time.
/// One is there until the next at least, unless a later box ends it.
fn pictures(file: &JpxFile<'_>) {
    let limits = JpxFrameLimits::default()
        .with_max_frame_instructions(1 << 8)
        .with_max_frame_samples(1 << 18)
        .with_max_held_samples(1 << 16);
    let options = options();
    let threads = file.presentation_threads();
    assert!(compose_jpx_thread(file, threads + 1, &options, &limits).is_err());
    let Some(composition) = &file.composition else {
        assert!(compose_jpx(file, &options, &limits).is_err());
        return;
    };
    let size = (composition.width, composition.height);
    for thread in ends(threads + 1, MOST_THREADS + 1) {
        let mut frames = match compose_jpx_thread(file, thread, &options, &limits) {
            Ok(frames) => frames,
            Err(error) => {
                assert_sound(&error);
                continue;
            }
        };
        assert!(certain(file));
        // When the next one can start at the earliest.
        let mut earliest = Some(0);
        let mut formats = None;
        for frame in frames.by_ref().take(MOST_FRAMES) {
            let frame = match frame {
                Ok(frame) => frame,
                Err(error) => {
                    assert_sound(&error);
                    assert!(frames.next().is_none(), "a picture after an error");
                    break;
                }
            };
            assert_eq!(frame.image.info.color_model, ColorModel::Rgba);
            assert_eq!((frame.image.info.width, frame.image.info.height), size);
            assert_samples(&frame.image);
            let info = frame.image.component_info;
            assert_eq!(*formats.get_or_insert_with(|| info.clone()), info);
            if let (Some(start), Some(earliest)) = (frame.start, earliest) {
                assert!(start >= earliest, "a picture at {start}, before {earliest}");
            }
            // The clock of the player stops at its end too.
            let end = frame.start.zip(frame.duration);
            earliest = end.map(|(start, duration)| start.saturating_add(duration));
        }
    }
}
